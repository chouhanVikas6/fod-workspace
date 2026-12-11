use crate::config::RoverConfig;
use crate::device::{OutboundWrite, ReceiverProfile, SerialEvent, run_serial_supervisor};
use crate::ntrip::{NtripClientStats, run_ntrip_client_with_shutdown};
use crate::protocol::{
    KEY_MSGOUT_NAV_PVT_UART1, KEY_RATE_MEAS, KEY_RATE_NAV, KEY_UART1INPROT_NMEA,
    KEY_UART1INPROT_RTCM3X, KEY_UART1INPROT_UBX, KEY_UART1OUTPROT_NMEA, KEY_UART1OUTPROT_RTCM3X,
    KEY_UART1OUTPROT_UBX, LAYER_RAM, NavPvtInfo, StreamFrame, ValValue, ubx_cfg_valset,
};
use crate::status::{GnssFix, RtkRoverState, RtkRoverStatus};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

/// Receiver configuration profile for a Car RTK Rover (enables RTCM3 input + `UBX-NAV-PVT` output).
pub struct RoverProfile {
    pub nav_rate_hz: u8,
}

impl ReceiverProfile for RoverProfile {
    fn role_name(&self) -> &'static str {
        "rover"
    }

    fn build_init_packets(&self) -> Vec<Vec<u8>> {
        build_rover_config_packets(self.nav_rate_hz)
    }
}

/// Build idempotent `UBX-CFG-VALSET` packets for a u-blox rover receiver.
pub fn build_rover_config_packets(nav_rate_hz: u8) -> Vec<Vec<u8>> {
    let hz = nav_rate_hz.clamp(1, 10);
    let meas_ms: u16 = (1000u16 / u16::from(hz)).clamp(100, 1000);

    let entries = [
        (KEY_UART1INPROT_UBX, ValValue::Bool(true)),
        (KEY_UART1INPROT_RTCM3X, ValValue::Bool(true)),
        (KEY_UART1INPROT_NMEA, ValValue::Bool(false)),
        (KEY_UART1OUTPROT_UBX, ValValue::Bool(true)),
        (KEY_UART1OUTPROT_RTCM3X, ValValue::Bool(false)),
        (KEY_UART1OUTPROT_NMEA, ValValue::Bool(false)),
        (KEY_RATE_MEAS, ValValue::U2(meas_ms)),
        (KEY_RATE_NAV, ValValue::U2(1)),
        (KEY_MSGOUT_NAV_PVT_UART1, ValValue::U1(1)),
    ];

    vec![ubx_cfg_valset(LAYER_RAM, &entries)]
}

/// Handle to the running Car RTK Rover supervisor (GNSS position reader + optional NTRIP client).
pub struct RtkRoverHandle {
    /// Latest parsed GNSS fix from the rover receiver (updated on every `UBX-NAV-PVT`).
    pub fix_rx: watch::Receiver<Option<GnssFix>>,
    /// Full rover hardware + NTRIP health status.
    pub status_rx: watch::Receiver<RtkRoverStatus>,
    pub rover_task: JoinHandle<()>,
    pub ntrip_task: Option<JoinHandle<()>>,
    shutdown_tx: watch::Sender<bool>,
}

impl RtkRoverHandle {
    /// Signal the rover supervisor and NTRIP client to shut down, wait up to `timeout`,
    /// and abort any remaining tasks.
    pub async fn shutdown(&self, timeout: Duration) {
        let _ = self.shutdown_tx.send(true);
        let deadline = tokio::time::Instant::now() + timeout;
        while (!self.rover_task.is_finished()
            || self
                .ntrip_task
                .as_ref()
                .is_some_and(|t| !t.is_finished()))
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        if !self.rover_task.is_finished() {
            self.rover_task.abort();
        }
        if let Some(t) = &self.ntrip_task {
            if !t.is_finished() {
                t.abort();
            }
        }
    }
}

async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    let _ = rx.wait_for(|&v| v).await;
}

/// Spawn the Car RTK Rover supervisor (shared serial link + optional NTRIP correction client).
///
/// The rover serial link runs independently of NTRIP, so standalone GPS fixes continue even
/// if the NTRIP caster is unreachable.
pub fn spawn_rtk_rover(cfg: RoverConfig) -> RtkRoverHandle {
    let (fix_tx, fix_rx) = watch::channel::<Option<GnssFix>>(None);
    let (status_tx, status_rx) = watch::channel(RtkRoverStatus::default());
    let (ntrip_stats_tx, ntrip_stats_rx) = watch::channel(NtripClientStats::default());
    let (outbound_tx, outbound_rx) = mpsc::channel::<OutboundWrite>(128);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let ntrip_task = cfg.ntrip.clone().filter(|n| n.enabled).map(|ntrip_cfg| {
        tokio::spawn(run_ntrip_client_with_shutdown(
            ntrip_cfg,
            outbound_tx.clone(),
            ntrip_stats_tx,
            shutdown_rx.clone(),
        ))
    });

    let rover_task = tokio::spawn(run_rover_orchestrator(
        cfg,
        outbound_rx,
        fix_tx,
        status_tx,
        ntrip_stats_rx,
        shutdown_rx,
    ));

    RtkRoverHandle {
        fix_rx,
        status_rx,
        rover_task,
        ntrip_task,
        shutdown_tx,
    }
}

async fn run_rover_orchestrator(
    cfg: RoverConfig,
    outbound_rx: mpsc::Receiver<OutboundWrite>,
    fix_tx: watch::Sender<Option<GnssFix>>,
    status_tx: watch::Sender<RtkRoverStatus>,
    mut ntrip_stats_rx: watch::Receiver<NtripClientStats>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let filter = cfg.device_filter();
    let configure = cfg.configure_rover;
    let profile: Arc<dyn ReceiverProfile> = Arc::new(RoverProfile {
        nav_rate_hz: cfg.nav_rate_hz,
    });

    let (event_tx, mut event_rx) = mpsc::channel::<SerialEvent>(256);

    let serial_task = tokio::spawn(run_serial_supervisor(
        filter,
        profile,
        configure,
        outbound_rx,
        event_tx,
        shutdown_rx.clone(),
    ));

    let mut last_log = tokio::time::Instant::now();

    loop {
        tokio::select! {
            biased;
            _ = wait_shutdown(&mut shutdown_rx) => break,
            Ok(()) = ntrip_stats_rx.changed() => {
                let stats = ntrip_stats_rx.borrow().clone();
                status_tx.send_modify(|s| {
                    s.ntrip_connected = stats.connected;
                    s.rtcm_frames_forwarded = stats.frames_forwarded;
                    s.rtcm_bytes_forwarded = stats.bytes_forwarded;
                    s.updated_at_unix_ms = chrono::Utc::now().timestamp_millis();
                });
            }
            Some(evt) = event_rx.recv() => {
                handle_rover_event(evt, &fix_tx, &status_tx);
                if last_log.elapsed() >= Duration::from_secs(30) {
                    let snap = status_tx.borrow().clone();
                    if let Some(fix) = snap.latest_fix {
                        tracing::info!(
                            "RTK Rover health: state={:?}, fix={:?}, sv={}, lat={:.7}, lon={:.7}, h_acc={:.3}m, ntrip={}, rtcm_fwd={}",
                            snap.state,
                            fix.fix_quality,
                            fix.num_sv,
                            fix.lat_deg,
                            fix.lon_deg,
                            fix.h_acc_m,
                            snap.ntrip_connected,
                            snap.rtcm_frames_forwarded
                        );
                    }
                    last_log = tokio::time::Instant::now();
                }
            }
            else => break,
        }
    }

    let _ = tokio::time::timeout(Duration::from_secs(2), serial_task).await;
    tracing::info!("RTK rover supervisor stopped");
}

fn handle_rover_event(
    evt: SerialEvent,
    fix_tx: &watch::Sender<Option<GnssFix>>,
    status_tx: &watch::Sender<RtkRoverStatus>,
) {
    let now_ms = chrono::Utc::now().timestamp_millis();
    match evt {
        SerialEvent::Connecting => {
            status_tx.send_modify(|s| {
                s.state = RtkRoverState::Connecting;
                s.updated_at_unix_ms = now_ms;
            });
        }
        SerialEvent::Disconnected => {
            let _ = fix_tx.send(None);
            status_tx.send_modify(|s| {
                s.state = RtkRoverState::Disconnected;
                s.port = None;
                s.latest_fix = None;
                s.updated_at_unix_ms = now_ms;
            });
        }
        SerialEvent::Connected(discovered) => {
            let hw_label = discovered
                .mon_ver
                .model_name()
                .unwrap_or_else(|| discovered.mon_ver.hw_version.clone());
            let fw_label = discovered
                .mon_ver
                .fw_version()
                .unwrap_or_else(|| discovered.mon_ver.sw_version.clone());

            tracing::info!(
                "RTK rover discovered on {} @ {} bps (hw={}, fw={})",
                discovered.port_name,
                discovered.baud,
                hw_label,
                fw_label
            );

            status_tx.send_modify(|s| {
                s.state = RtkRoverState::Configuring;
                s.port = Some(discovered.port_name);
                s.baud = discovered.baud;
                s.hardware = Some(hw_label);
                s.firmware = Some(fw_label);
                s.updated_at_unix_ms = now_ms;
            });
        }
        SerialEvent::Configured => {
            tracing::info!("Applied u-blox rover config (RTCM3 in + UBX-NAV-PVT out)");
            status_tx.send_modify(|s| {
                s.state = RtkRoverState::Running;
                s.updated_at_unix_ms = now_ms;
            });
        }
        SerialEvent::Error(err) => {
            status_tx.send_modify(|s| {
                s.state = RtkRoverState::Error(err);
                s.updated_at_unix_ms = now_ms;
            });
        }
        SerialEvent::Frame(StreamFrame::Ubx {
            cls: 0x01,
            id: 0x07,
            payload,
        }) => {
            if let Some(pvt) = NavPvtInfo::parse(&payload) {
                let fix = GnssFix::from(&pvt);
                let _ = fix_tx.send(Some(fix));
                status_tx.send_modify(|s| {
                    s.state = RtkRoverState::Running;
                    s.latest_fix = Some(fix);
                    s.updated_at_unix_ms = fix.timestamp_ms;
                });
            }
        }
        SerialEvent::Frame(StreamFrame::Ubx {
            cls: 0x05,
            id: 0x00,
            payload,
        }) => {
            if payload.len() >= 2 {
                tracing::warn!(
                    "Rover UBX ACK-NAK for cls=0x{:02X} id=0x{:02X}",
                    payload[0],
                    payload[1]
                );
            }
        }
        SerialEvent::Frame(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::FixQuality;

    #[test]
    fn rover_config_packets_valid_ubx_valset() {
        let pkts = build_rover_config_packets(5);
        assert_eq!(pkts.len(), 1);
        assert_eq!(&pkts[0][0..4], &[0xB5, 0x62, 0x06, 0x8A]);
    }

    #[test]
    fn rover_event_updates_fix_watch_and_status() {
        let (fix_tx, fix_rx) = watch::channel(None);
        let (status_tx, status_rx) = watch::channel(RtkRoverStatus::default());

        let mut payload = [0u8; 92];
        payload[20] = 3;
        payload[21] = 0x01 | (2 << 6); // gnssFixOK + RTK Fixed
        payload[23] = 20;
        payload[24..28].copy_from_slice(&(762_700_000i32).to_le_bytes());
        payload[28..32].copy_from_slice(&(99_540_000i32).to_le_bytes());
        payload[40..44].copy_from_slice(&(12u32).to_le_bytes());
        payload[60..64].copy_from_slice(&(4_200i32).to_le_bytes());
        payload[64..68].copy_from_slice(&(9_000_000i32).to_le_bytes());

        handle_rover_event(
            SerialEvent::Frame(StreamFrame::Ubx {
                cls: 0x01,
                id: 0x07,
                payload: payload.to_vec(),
            }),
            &fix_tx,
            &status_tx,
        );

        let fix = fix_rx.borrow().expect("fix should be published");
        assert_eq!(fix.fix_quality, FixQuality::RtkFixed);
        assert_eq!(fix.fix_quality.as_bite_str(), "RTK");
        assert!((fix.lat_deg - 9.954).abs() < 1e-6);
        assert!((fix.lon_deg - 76.27).abs() < 1e-6);
        assert!((fix.speed_mps - 4.2).abs() < 1e-6);
        assert!((fix.heading_deg - 90.0).abs() < 1e-5);
        assert_eq!(status_rx.borrow().state, RtkRoverState::Running);

        handle_rover_event(SerialEvent::Disconnected, &fix_tx, &status_tx);
        assert!(fix_rx.borrow().is_none());
        assert!(status_rx.borrow().latest_fix.is_none());
        assert_eq!(status_rx.borrow().state, RtkRoverState::Disconnected);
    }
}
