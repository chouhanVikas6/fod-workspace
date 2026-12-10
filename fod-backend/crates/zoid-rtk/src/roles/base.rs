use crate::config::{BasePositionMode, RtkConfig};
use crate::device::{OutboundWrite, ReceiverProfile, SerialEvent, run_serial_supervisor};
use crate::protocol::{
    KEY_MSGOUT_NAV_PVT_UART1, KEY_MSGOUT_NAV_SVIN_UART1, KEY_MSGOUT_RTCM_1005_UART1,
    KEY_MSGOUT_RTCM_1074_UART1, KEY_MSGOUT_RTCM_1094_UART1, KEY_MSGOUT_RTCM_1124_UART1,
    KEY_RATE_MEAS, KEY_RATE_NAV, KEY_TMODE_FIXED_POS_ACC, KEY_TMODE_HEIGHT, KEY_TMODE_HEIGHT_HP,
    KEY_TMODE_LAT, KEY_TMODE_LAT_HP, KEY_TMODE_LON, KEY_TMODE_LON_HP, KEY_TMODE_MODE,
    KEY_TMODE_POS_TYPE, KEY_TMODE_SVIN_ACC_LIMIT, KEY_TMODE_SVIN_MIN_DUR, KEY_UART1INPROT_NMEA,
    KEY_UART1INPROT_RTCM3X, KEY_UART1INPROT_UBX, KEY_UART1OUTPROT_NMEA, KEY_UART1OUTPROT_RTCM3X,
    KEY_UART1OUTPROT_UBX, LAYER_BBR, LAYER_FLASH, LAYER_RAM, NavPvtInfo, NavSvinInfo, StreamFrame,
    ValValue, split_deg_hp, split_height_hp, ubx_cfg_valset,
};
use crate::status::{RtkBaseState, RtkBaseStatus};
use bytes::Bytes;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot, watch};

/// Runtime control commands sent to the live RTK Base Station manager (e.g. from gRPC).
#[derive(Debug)]
pub enum RtkCommand {
    SetFixedLlh {
        lat_deg: f64,
        lon_deg: f64,
        alt_m: f64,
        acc_mm: u32,
        persist_bbr_flash: bool,
        reply: oneshot::Sender<Result<String, String>>,
    },
    StartSurveyIn {
        min_dur_s: u32,
        acc_limit_mm: u32,
        reply: oneshot::Sender<Result<String, String>>,
    },
    SetRtcmRate {
        rate_hz: u8,
        reply: oneshot::Sender<Result<String, String>>,
    },
}

/// Shared mutable base config so runtime `RtkCommand`s also persist across serial reconnects.
pub struct BaseProfile {
    cfg: Arc<RwLock<RtkConfig>>,
}

impl BaseProfile {
    pub fn new(cfg: Arc<RwLock<RtkConfig>>) -> Self {
        Self { cfg }
    }
}

impl ReceiverProfile for BaseProfile {
    fn role_name(&self) -> &'static str {
        "base"
    }

    fn build_init_packets(&self) -> Vec<Vec<u8>> {
        let cfg = self.cfg.read().expect("base config lock poisoned");
        build_base_config_packets(&cfg)
    }
}

/// Build idempotent `UBX-CFG-VALSET` configuration packets for the ZED-X20P base.
pub fn build_base_config_packets(cfg: &RtkConfig) -> Vec<Vec<u8>> {
    build_base_config_packets_for_layers(cfg, LAYER_RAM)
}

pub fn build_base_config_packets_for_layers(cfg: &RtkConfig, layers: u8) -> Vec<Vec<u8>> {
    let mut packets = Vec::new();

    // 1. Port protocols & measurement/output rates (always keep UBX input enabled as safety guardrail!)
    let meas_ms: u16 = (1000u16 / u16::from(cfg.rtcm_rate_hz.max(1))).clamp(100, 1000);
    let arp_divider: u8 = (cfg.rtcm_rate_hz.max(1)).saturating_mul(5).min(255); // ~every 5s

    let core_entries = [
        (KEY_UART1INPROT_UBX, ValValue::Bool(true)),
        (KEY_UART1INPROT_NMEA, ValValue::Bool(true)),
        (KEY_UART1INPROT_RTCM3X, ValValue::Bool(true)),
        (KEY_UART1OUTPROT_UBX, ValValue::Bool(true)),
        (KEY_UART1OUTPROT_RTCM3X, ValValue::Bool(true)),
        (KEY_UART1OUTPROT_NMEA, ValValue::Bool(false)),
        (KEY_RATE_MEAS, ValValue::U2(meas_ms)),
        (KEY_RATE_NAV, ValValue::U2(1)),
        (KEY_MSGOUT_NAV_PVT_UART1, ValValue::U1(1)),
        (KEY_MSGOUT_NAV_SVIN_UART1, ValValue::U1(1)),
        (KEY_MSGOUT_RTCM_1005_UART1, ValValue::U1(arp_divider)),
        (KEY_MSGOUT_RTCM_1074_UART1, ValValue::U1(1)),
        (KEY_MSGOUT_RTCM_1094_UART1, ValValue::U1(1)),
        (KEY_MSGOUT_RTCM_1124_UART1, ValValue::U1(1)),
    ];
    packets.push(ubx_cfg_valset(layers, &core_entries));

    // 2. Optional Time Mode configuration (only if not `Keep`)
    match &cfg.base_mode {
        BasePositionMode::Keep => {}
        BasePositionMode::SurveyIn {
            min_dur_s,
            acc_limit_mm,
        } => {
            let acc_01mm = acc_limit_mm.saturating_mul(10);
            let tmode_entries = [
                (KEY_TMODE_MODE, ValValue::U1(1)),
                (KEY_TMODE_SVIN_MIN_DUR, ValValue::U4(*min_dur_s)),
                (KEY_TMODE_SVIN_ACC_LIMIT, ValValue::U4(acc_01mm)),
            ];
            packets.push(ubx_cfg_valset(layers, &tmode_entries));
        }
        BasePositionMode::FixedLlh {
            lat_deg,
            lon_deg,
            alt_m,
            acc_mm,
        } => {
            let (lat_i4, lat_hp) = split_deg_hp(*lat_deg);
            let (lon_i4, lon_hp) = split_deg_hp(*lon_deg);
            let (h_cm, h_hp) = split_height_hp(*alt_m);
            let acc_01mm = acc_mm.saturating_mul(10);

            let tmode_entries = [
                (KEY_TMODE_POS_TYPE, ValValue::U1(1)), // LLH
                (KEY_TMODE_LAT, ValValue::I4(lat_i4)),
                (KEY_TMODE_LON, ValValue::I4(lon_i4)),
                (KEY_TMODE_HEIGHT, ValValue::I4(h_cm)),
                (KEY_TMODE_LAT_HP, ValValue::I1(lat_hp)),
                (KEY_TMODE_LON_HP, ValValue::I1(lon_hp)),
                (KEY_TMODE_HEIGHT_HP, ValValue::I1(h_hp)),
                (KEY_TMODE_FIXED_POS_ACC, ValValue::U4(acc_01mm)),
                (KEY_TMODE_MODE, ValValue::U1(2)), // Fixed
            ];
            packets.push(ubx_cfg_valset(layers, &tmode_entries));
        }
    }

    packets
}

async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    let _ = rx.wait_for(|&v| v).await;
}

pub async fn run_base_supervisor(
    cfg: RtkConfig,
    rtcm_tx: broadcast::Sender<Bytes>,
    status_tx: watch::Sender<RtkBaseStatus>,
    connected_clients: Arc<AtomicUsize>,
    cmd_rx: mpsc::Receiver<RtkCommand>,
) {
    let (_tx, rx) = watch::channel(false);
    run_base_supervisor_with_shutdown(cfg, rtcm_tx, status_tx, connected_clients, cmd_rx, rx).await;
}

/// ATC Base Station role orchestrator built on the shared `device::run_serial_supervisor`.
pub async fn run_base_supervisor_with_shutdown(
    cfg: RtkConfig,
    rtcm_tx: broadcast::Sender<Bytes>,
    status_tx: watch::Sender<RtkBaseStatus>,
    connected_clients: Arc<AtomicUsize>,
    mut cmd_rx: mpsc::Receiver<RtkCommand>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let filter = cfg.device_filter();
    let configure = cfg.configure_base;
    let shared_cfg = Arc::new(RwLock::new(cfg));
    let profile: Arc<dyn ReceiverProfile> = Arc::new(BaseProfile::new(shared_cfg.clone()));

    let (outbound_tx, outbound_rx) = mpsc::channel::<OutboundWrite>(64);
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
            Some(evt) = event_rx.recv() => {
                handle_serial_event(evt, &shared_cfg, &rtcm_tx, &status_tx, &connected_clients);
                if last_log.elapsed() >= Duration::from_secs(30) {
                    let snap = status_tx.borrow().clone();
                    if matches!(snap.state, RtkBaseState::Streaming | RtkBaseState::SurveyIn) {
                        tracing::info!(
                            "RTK Base health: state={:?}, fix={}, sv={}, rtcm_frames={}, clients={}, types={:?}",
                            snap.state,
                            snap.fix_type,
                            snap.num_sv,
                            snap.rtcm_frames_total,
                            connected_clients.load(Ordering::Relaxed),
                            snap.rtcm_msg_counts
                        );
                    }
                    last_log = tokio::time::Instant::now();
                }
            }
            Some(cmd) = cmd_rx.recv() => {
                handle_runtime_command(&shared_cfg, &outbound_tx, cmd).await;
            }
            else => break,
        }
    }

    let _ = tokio::time::timeout(Duration::from_secs(2), serial_task).await;
    tracing::info!("RTK base supervisor stopped");
}

fn handle_serial_event(
    evt: SerialEvent,
    shared_cfg: &Arc<RwLock<RtkConfig>>,
    rtcm_tx: &broadcast::Sender<Bytes>,
    status_tx: &watch::Sender<RtkBaseStatus>,
    connected_clients: &Arc<AtomicUsize>,
) {
    match evt {
        SerialEvent::Connecting => {
            update_status(status_tx, connected_clients, |s| {
                s.state = RtkBaseState::Connecting;
            });
        }
        SerialEvent::Disconnected => {
            update_status(status_tx, connected_clients, |s| {
                s.state = RtkBaseState::Disconnected;
                s.port = None;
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
                "RTK base discovered on {} @ {} bps (hw={}, fw={})",
                discovered.port_name,
                discovered.baud,
                hw_label,
                fw_label
            );

            update_status(status_tx, connected_clients, |s| {
                s.state = RtkBaseState::Configuring;
                s.port = Some(discovered.port_name);
                s.baud = discovered.baud;
                s.hardware = Some(hw_label);
                s.firmware = Some(fw_label);
            });
        }
        SerialEvent::Configured => {
            let cfg = shared_cfg.read().expect("base config lock poisoned");
            tracing::info!(
                "Applied ZED-X20P base config (mode={:?}, rtcm={}Hz)",
                cfg.base_mode,
                cfg.rtcm_rate_hz
            );
        }
        SerialEvent::Error(err) => {
            update_status(status_tx, connected_clients, |s| {
                s.state = RtkBaseState::Error(err);
            });
        }
        SerialEvent::Frame(frame) => match frame {
            StreamFrame::Rtcm3 { msg_type, raw } => {
                let byte_len = raw.len() as u64;
                let _ = rtcm_tx.send(raw);
                let now_ms = chrono::Utc::now().timestamp_millis();
                update_status(status_tx, connected_clients, |s| {
                    s.state = RtkBaseState::Streaming;
                    s.rtcm_frames_total = s.rtcm_frames_total.saturating_add(1);
                    s.rtcm_bytes_total = s.rtcm_bytes_total.saturating_add(byte_len);
                    *s.rtcm_msg_counts.entry(msg_type).or_insert(0) += 1;
                    s.last_rtcm_unix_ms = Some(now_ms);
                });
            }
            StreamFrame::Ubx { cls, id, payload } => match (cls, id) {
                (0x01, 0x07) => {
                    if let Some(pvt) = NavPvtInfo::parse(&payload) {
                        update_status(status_tx, connected_clients, |s| {
                            s.fix_type = pvt.fix_type;
                            s.num_sv = pvt.num_sv;
                            s.lat_deg = Some(pvt.lat_deg);
                            s.lon_deg = Some(pvt.lon_deg);
                            s.height_m = Some(pvt.height_m);
                        });
                    }
                }
                (0x01, 0x3B) => {
                    if let Some(svin) = NavSvinInfo::parse(&payload) {
                        update_status(status_tx, connected_clients, |s| {
                            s.svin_active = svin.active;
                            s.svin_valid = svin.valid;
                            s.svin_dur_s = svin.dur_s;
                            s.svin_mean_acc_m = svin.mean_acc_m;
                            if svin.active && !svin.valid {
                                s.state = RtkBaseState::SurveyIn;
                            }
                        });
                    }
                }
                (0x05, 0x00) => {
                    if payload.len() >= 2 {
                        tracing::warn!(
                            "UBX ACK-NAK for cls=0x{:02X} id=0x{:02X}",
                            payload[0],
                            payload[1]
                        );
                    }
                }
                _ => {}
            },
        },
    }
}

fn update_status<F>(tx: &watch::Sender<RtkBaseStatus>, clients: &Arc<AtomicUsize>, f: F)
where
    F: FnOnce(&mut RtkBaseStatus),
{
    tx.send_modify(|s| {
        f(s);
        s.connected_clients = clients.load(Ordering::Relaxed);
        s.updated_at_unix_ms = chrono::Utc::now().timestamp_millis();
    });
}

async fn handle_runtime_command(
    shared_cfg: &Arc<RwLock<RtkConfig>>,
    outbound_tx: &mpsc::Sender<OutboundWrite>,
    cmd: RtkCommand,
) {
    let (packets, ok_msg, reply) = match cmd {
        RtkCommand::SetFixedLlh {
            lat_deg,
            lon_deg,
            alt_m,
            acc_mm,
            persist_bbr_flash,
            reply,
        } => {
            let layers = if persist_bbr_flash {
                LAYER_RAM | LAYER_BBR | LAYER_FLASH
            } else {
                LAYER_RAM | LAYER_BBR
            };
            let packets = {
                let mut cfg = shared_cfg.write().expect("base config lock poisoned");
                cfg.base_mode = BasePositionMode::FixedLlh {
                    lat_deg,
                    lon_deg,
                    alt_m,
                    acc_mm,
                };
                build_base_config_packets_for_layers(&cfg, layers)
            };
            let msg = format!(
                "Fixed base set to ({:.8}, {:.8}, {:.2}m, acc={}mm)",
                lat_deg, lon_deg, alt_m, acc_mm
            );
            (packets, msg, reply)
        }
        RtkCommand::StartSurveyIn {
            min_dur_s,
            acc_limit_mm,
            reply,
        } => {
            let packets = {
                let mut cfg = shared_cfg.write().expect("base config lock poisoned");
                cfg.base_mode = BasePositionMode::SurveyIn {
                    min_dur_s,
                    acc_limit_mm,
                };
                build_base_config_packets_for_layers(&cfg, LAYER_RAM | LAYER_BBR)
            };
            let msg = format!(
                "Survey-In started (min_dur={}s, acc_limit={}mm)",
                min_dur_s, acc_limit_mm
            );
            (packets, msg, reply)
        }
        RtkCommand::SetRtcmRate { rate_hz, reply } => {
            let hz = rate_hz.clamp(1, 5);
            let packets = {
                let mut cfg = shared_cfg.write().expect("base config lock poisoned");
                cfg.rtcm_rate_hz = hz;
                build_base_config_packets_for_layers(&cfg, LAYER_RAM | LAYER_BBR)
            };
            let msg = format!("RTCM3 rate updated to {} Hz", hz);
            (packets, msg, reply)
        }
    };

    let (ack_tx, ack_rx) = oneshot::channel();
    if outbound_tx
        .send(OutboundWrite::with_ack(packets, ack_tx))
        .await
        .is_err()
    {
        let _ = reply.send(Err("RTK base serial supervisor is not running".to_string()));
        return;
    }

    match tokio::time::timeout(Duration::from_secs(3), ack_rx).await {
        Ok(Ok(Ok(()))) => {
            let _ = reply.send(Ok(ok_msg));
        }
        Ok(Ok(Err(e))) => {
            let _ = reply.send(Err(e));
        }
        Ok(Err(_)) => {
            let _ = reply.send(Err("RTK base serial write cancelled".to_string()));
        }
        Err(_) => {
            let _ = reply.send(Err("RTK base serial write timed out".to_string()));
        }
    }
}
