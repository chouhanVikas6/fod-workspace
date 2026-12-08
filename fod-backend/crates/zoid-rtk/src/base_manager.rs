use crate::config::{BasePositionMode, RtkConfig};
use crate::discovery::discover_base;
use crate::protocol::{
    KEY_MSGOUT_NAV_PVT_UART1, KEY_MSGOUT_NAV_SVIN_UART1, KEY_MSGOUT_RTCM_1005_UART1,
    KEY_MSGOUT_RTCM_1074_UART1, KEY_MSGOUT_RTCM_1094_UART1, KEY_MSGOUT_RTCM_1124_UART1,
    KEY_RATE_MEAS, KEY_RATE_NAV, KEY_TMODE_FIXED_POS_ACC, KEY_TMODE_HEIGHT, KEY_TMODE_HEIGHT_HP,
    KEY_TMODE_LAT, KEY_TMODE_LAT_HP, KEY_TMODE_LON, KEY_TMODE_LON_HP, KEY_TMODE_MODE,
    KEY_TMODE_POS_TYPE, KEY_TMODE_SVIN_ACC_LIMIT, KEY_TMODE_SVIN_MIN_DUR, KEY_UART1INPROT_NMEA,
    KEY_UART1INPROT_RTCM3X, KEY_UART1INPROT_UBX, KEY_UART1OUTPROT_NMEA, KEY_UART1OUTPROT_RTCM3X,
    KEY_UART1OUTPROT_UBX, LAYER_BBR, LAYER_FLASH, LAYER_RAM, NavPvtInfo, NavSvinInfo, StreamDemux,
    StreamFrame, ValValue, ubx_cfg_valset,
};
use crate::status::{RtkBaseState, RtkBaseStatus};
use bytes::Bytes;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio_serial::SerialPortBuilderExt;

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

fn split_deg_hp(deg: f64) -> (i32, i8) {
    let scaled_1e7 = (deg * 1e7).trunc();
    let main = scaled_1e7 as i32;
    let rem_deg = deg - (main as f64) * 1e-7;
    let hp = (rem_deg * 1e9).round().clamp(-99.0, 99.0) as i8;
    (main, hp)
}

fn split_height_hp(alt_m: f64) -> (i32, i8) {
    let cm = (alt_m * 100.0).trunc();
    let main = cm as i32;
    let rem_m = alt_m - (main as f64) * 0.01;
    let hp = (rem_m * 10_000.0).round().clamp(-99.0, 99.0) as i8;
    (main, hp)
}

/// Long-running supervised task that owns the ZED-X20P serial link and broadcasts RTCM3 frames.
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

pub async fn run_base_supervisor_with_shutdown(
    mut cfg: RtkConfig,
    rtcm_tx: broadcast::Sender<Bytes>,
    status_tx: watch::Sender<RtkBaseStatus>,
    connected_clients: Arc<AtomicUsize>,
    mut cmd_rx: mpsc::Receiver<RtkCommand>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut backoff_s = 1u64;

    loop {
        if *shutdown_rx.borrow() {
            break;
        }

        // Drain any commands received while disconnected
        while let Ok(cmd) = cmd_rx.try_recv() {
            reply_disconnected(cmd);
        }

        update_status(&status_tx, &connected_clients, |s| {
            s.state = RtkBaseState::Connecting;
        });

        let discovered = tokio::select! {
            biased;
            _ = wait_shutdown(&mut shutdown_rx) => break,
            res = discover_base(&cfg) => res,
        };

        let Some(discovered) = discovered else {
            tracing::warn!(
                "RTK base receiver not found (port={}); retrying in {}s",
                cfg.port,
                backoff_s
            );
            update_status(&status_tx, &connected_clients, |s| {
                s.state = RtkBaseState::Disconnected;
                s.port = None;
            });
            let sleep = tokio::time::sleep(Duration::from_secs(backoff_s));
            tokio::pin!(sleep);
            loop {
                tokio::select! {
                    biased;
                    _ = wait_shutdown(&mut shutdown_rx) => return,
                    _ = &mut sleep => break,
                    Some(cmd) = cmd_rx.recv() => reply_disconnected(cmd),
                }
            }
            backoff_s = (backoff_s * 2).min(5);
            continue;
        };

        backoff_s = 1;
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

        update_status(&status_tx, &connected_clients, |s| {
            s.state = RtkBaseState::Configuring;
            s.port = Some(discovered.port_name.clone());
            s.baud = discovered.baud;
            s.hardware = Some(hw_label.clone());
            s.firmware = Some(fw_label.clone());
        });

        // Give Windows USB/FTDI drivers a moment to finish releasing the overlapped
        // handle closed by `discover_base` before reopening the port.
        tokio::select! {
            biased;
            _ = wait_shutdown(&mut shutdown_rx) => break,
            _ = tokio::time::sleep(Duration::from_millis(250)) => {}
        }

        tokio::select! {
            biased;
            _ = wait_shutdown(&mut shutdown_rx) => break,
            res = run_connected_session(
                &mut cfg,
                &discovered.port_name,
                discovered.baud,
                &rtcm_tx,
                &status_tx,
                &connected_clients,
                &mut cmd_rx,
            ) => {
                if let Err(err) = res {
                    tracing::warn!("RTK base session ended ({}): reconnecting...", err);
                    update_status(&status_tx, &connected_clients, |s| {
                        s.state = RtkBaseState::Error(err.to_string());
                    });
                }
            }
        }

        tokio::select! {
            biased;
            _ = wait_shutdown(&mut shutdown_rx) => break,
            _ = tokio::time::sleep(Duration::from_secs(backoff_s)) => {}
        }
        backoff_s = (backoff_s * 2).min(5);
    }

    tracing::info!("RTK base supervisor stopped");
}

fn reply_disconnected(cmd: RtkCommand) {
    let msg = "RTK base receiver is currently disconnected".to_string();
    match cmd {
        RtkCommand::SetFixedLlh { reply, .. }
        | RtkCommand::StartSurveyIn { reply, .. }
        | RtkCommand::SetRtcmRate { reply, .. } => {
            let _ = reply.send(Err(msg));
        }
    }
}

async fn run_connected_session(
    cfg: &mut RtkConfig,
    port_name: &str,
    baud: u32,
    rtcm_tx: &broadcast::Sender<Bytes>,
    status_tx: &watch::Sender<RtkBaseStatus>,
    connected_clients: &Arc<AtomicUsize>,
    cmd_rx: &mut mpsc::Receiver<RtkCommand>,
) -> anyhow::Result<()> {
    let mut stream = {
        let mut attempt = 0u8;
        loop {
            match tokio_serial::new(port_name, baud)
                .timeout(Duration::from_millis(200))
                .open_native_async()
            {
                Ok(s) => break s,
                Err(e)
                    if attempt < 5
                        && matches!(
                            e.kind,
                            tokio_serial::ErrorKind::Io(std::io::ErrorKind::PermissionDenied)
                        ) =>
                {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                Err(e) => return Err(e.into()),
            }
        }
    };

    if cfg.configure_base {
        let config_packets = build_base_config_packets(cfg);
        for pkt in config_packets {
            stream.write_all(&pkt).await?;
        }
        stream.flush().await?;
        tracing::info!(
            "Applied ZED-X20P base config on {} (mode={:?}, rtcm={}Hz)",
            port_name,
            cfg.base_mode,
            cfg.rtcm_rate_hz
        );
    }

    let mut demux = StreamDemux::new();
    let mut read_buf = [0u8; 4096];
    let mut last_log = tokio::time::Instant::now();

    loop {
        let n = tokio::select! {
            read_res = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut read_buf)) => {
                match read_res {
                    Ok(Ok(0)) => anyhow::bail!("serial port EOF (unplugged)"),
                    Ok(Ok(n)) => n,
                    Ok(Err(e)) => anyhow::bail!("serial read error: {}", e),
                    Err(_) => anyhow::bail!("watchdog timeout: no data for 10s"),
                }
            }
            Some(cmd) = cmd_rx.recv() => {
                handle_runtime_command(cfg, &mut stream, cmd).await;
                continue;
            }
        };

        let frames = demux.push(&read_buf[..n]);
        for frame in frames {
            match frame {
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
            }
        }

        if last_log.elapsed() >= Duration::from_secs(30) {
            let snap = status_tx.borrow().clone();
            tracing::info!(
                "RTK Base health: state={:?}, fix={}, sv={}, rtcm_frames={}, clients={}, types={:?}",
                snap.state,
                snap.fix_type,
                snap.num_sv,
                snap.rtcm_frames_total,
                connected_clients.load(Ordering::Relaxed),
                snap.rtcm_msg_counts
            );
            last_log = tokio::time::Instant::now();
        }
    }
}

fn update_status<F>(
    tx: &watch::Sender<RtkBaseStatus>,
    clients: &Arc<AtomicUsize>,
    f: F,
) where
    F: FnOnce(&mut RtkBaseStatus),
{
    tx.send_modify(|s| {
        f(s);
        s.connected_clients = clients.load(Ordering::Relaxed);
        s.updated_at_unix_ms = chrono::Utc::now().timestamp_millis();
    });
}

async fn handle_runtime_command(
    cfg: &mut RtkConfig,
    stream: &mut tokio_serial::SerialStream,
    cmd: RtkCommand,
) {
    match cmd {
        RtkCommand::SetFixedLlh {
            lat_deg,
            lon_deg,
            alt_m,
            acc_mm,
            persist_bbr_flash,
            reply,
        } => {
            cfg.base_mode = BasePositionMode::FixedLlh {
                lat_deg,
                lon_deg,
                alt_m,
                acc_mm,
            };
            let layers = if persist_bbr_flash {
                LAYER_RAM | LAYER_BBR | LAYER_FLASH
            } else {
                LAYER_RAM | LAYER_BBR
            };
            let packets = build_base_config_packets_for_layers(cfg, layers);
            let res = write_packets(stream, &packets).await;
            let _ = reply.send(
                res.map(|_| {
                    format!(
                        "Fixed base set to ({:.8}, {:.8}, {:.2}m, acc={}mm)",
                        lat_deg, lon_deg, alt_m, acc_mm
                    )
                })
                .map_err(|e| e.to_string()),
            );
        }
        RtkCommand::StartSurveyIn {
            min_dur_s,
            acc_limit_mm,
            reply,
        } => {
            cfg.base_mode = BasePositionMode::SurveyIn {
                min_dur_s,
                acc_limit_mm,
            };
            let packets = build_base_config_packets_for_layers(cfg, LAYER_RAM | LAYER_BBR);
            let res = write_packets(stream, &packets).await;
            let _ = reply.send(
                res.map(|_| {
                    format!(
                        "Survey-In started (min_dur={}s, acc_limit={}mm)",
                        min_dur_s, acc_limit_mm
                    )
                })
                .map_err(|e| e.to_string()),
            );
        }
        RtkCommand::SetRtcmRate { rate_hz, reply } => {
            let hz = rate_hz.clamp(1, 5);
            cfg.rtcm_rate_hz = hz;
            let packets = build_base_config_packets_for_layers(cfg, LAYER_RAM | LAYER_BBR);
            let res = write_packets(stream, &packets).await;
            let _ = reply.send(
                res.map(|_| format!("RTCM3 rate updated to {} Hz", hz))
                    .map_err(|e| e.to_string()),
            );
        }
    }
}

async fn write_packets(
    stream: &mut tokio_serial::SerialStream,
    packets: &[Vec<u8>],
) -> anyhow::Result<()> {
    for pkt in packets {
        stream.write_all(pkt).await?;
    }
    stream.flush().await?;
    Ok(())
}
