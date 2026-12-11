use crate::config::NtripClientConfig;
use crate::device::OutboundWrite;
use crate::protocol::{StreamDemux, StreamFrame};
use base64::Engine;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};

/// Live telemetry reported by the pure-network NTRIP client.
#[derive(Debug, Clone, Default)]
pub struct NtripClientStats {
    pub connected: bool,
    pub frames_forwarded: u64,
    pub bytes_forwarded: u64,
}

async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    let _ = rx.wait_for(|&v| v).await;
}

/// Connect to an NTRIP v1/v2 caster, validate the 200 OK header, and return the live stream +
/// any initial RTCM3 bytes that arrived in the same TCP segment as the HTTP header.
pub async fn connect_ntrip_stream(
    host: &str,
    port: u16,
    mountpoint: &str,
    user: Option<&str>,
    pass: Option<&str>,
) -> anyhow::Result<(TcpStream, Vec<u8>)> {
    let addr = format!("{}:{}", host, port);
    let mut tcp = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(&addr)).await??;
    let _ = tcp.set_nodelay(true);

    let mut req = format!(
        "GET /{} HTTP/1.1\r\nHost: {}\r\nNtrip-Version: Ntrip/2.0\r\nUser-Agent: ZOID-CAR-NTRIP/1.0\r\n",
        mountpoint.trim_start_matches('/'),
        host
    );
    if let (Some(u), Some(p)) = (user, pass) {
        let token = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", u, p));
        req.push_str(&format!("Authorization: Basic {}\r\n", token));
    }
    req.push_str("\r\n");

    tcp.write_all(req.as_bytes()).await?;
    tcp.flush().await?;

    let mut hdr_buf = Vec::with_capacity(512);
    let mut tmp = [0u8; 512];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let header_end_pos;

    loop {
        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
        if rem.is_zero() {
            anyhow::bail!("NTRIP response header timeout");
        }
        let n = tokio::time::timeout(rem, tcp.read(&mut tmp)).await??;
        if n == 0 {
            anyhow::bail!("NTRIP caster closed connection before header");
        }
        hdr_buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = hdr_buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end_pos = pos + 4;
            break;
        }
        if hdr_buf.len() >= 4096 {
            anyhow::bail!("NTRIP response header too large");
        }
    }

    let hdr_str = String::from_utf8_lossy(&hdr_buf[..header_end_pos]);
    let status_line = hdr_str.lines().next().unwrap_or("");
    if !status_line.contains("200 OK") {
        anyhow::bail!("NTRIP caster rejected connection: {}", status_line);
    }

    let leftover = hdr_buf[header_end_pos..].to_vec();
    Ok((tcp, leftover))
}

/// Pure-network NTRIP client supervisor that forwards validated RTCM3 frames into `sink`.
///
/// Decoupled from serial port ownership (SRP/ISP): if the caster disconnects, the rover's
/// serial reader keeps producing standalone GPS fixes while this task retries in the background.
pub async fn run_ntrip_client_with_shutdown(
    cfg: NtripClientConfig,
    sink: mpsc::Sender<OutboundWrite>,
    stats_tx: watch::Sender<NtripClientStats>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut backoff_s = 1u64;

    loop {
        if *shutdown_rx.borrow() {
            break;
        }

        tracing::info!(
            "Connecting NTRIP client to http://{}:{}/{}",
            cfg.host,
            cfg.port,
            cfg.mountpoint
        );

        let res = run_ntrip_session(&cfg, &sink, &stats_tx, &mut shutdown_rx).await;
        stats_tx.send_modify(|s| s.connected = false);

        if *shutdown_rx.borrow() {
            break;
        }

        match res {
            Ok(()) => tracing::warn!("NTRIP client session ended; reconnecting..."),
            Err(e) => tracing::warn!("NTRIP client error ({}); retrying in {}s", e, backoff_s),
        }

        tokio::select! {
            biased;
            _ = wait_shutdown(&mut shutdown_rx) => break,
            _ = tokio::time::sleep(Duration::from_secs(backoff_s)) => {}
        }
        backoff_s = (backoff_s * 2).min(5);
    }

    tracing::info!("RTK NTRIP client stopped");
}

async fn run_ntrip_session(
    cfg: &NtripClientConfig,
    sink: &mpsc::Sender<OutboundWrite>,
    stats_tx: &watch::Sender<NtripClientStats>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let (mut tcp, leftover) = tokio::select! {
        biased;
        _ = wait_shutdown(shutdown_rx) => return Ok(()),
        res = connect_ntrip_stream(
            &cfg.host,
            cfg.port,
            &cfg.mountpoint,
            cfg.user.as_deref(),
            cfg.pass.as_deref(),
        ) => res?,
    };

    stats_tx.send_modify(|s| s.connected = true);

    let mut demux = StreamDemux::new();
    let mut last_log = tokio::time::Instant::now();

    if !leftover.is_empty() {
        forward_valid_rtcm(&mut demux, &leftover, sink, stats_tx);
    }

    let mut buf = [0u8; 2048];
    loop {
        let n = tokio::select! {
            biased;
            _ = wait_shutdown(shutdown_rx) => return Ok(()),
            read_res = tokio::time::timeout(Duration::from_secs(15), tcp.read(&mut buf)) => {
                match read_res {
                    Ok(Ok(0)) => anyhow::bail!("NTRIP caster disconnected (EOF)"),
                    Ok(Ok(n)) => n,
                    Ok(Err(e)) => anyhow::bail!("NTRIP TCP read error: {}", e),
                    Err(_) => anyhow::bail!("NTRIP watchdog timeout: no RTCM data for 15s"),
                }
            }
        };

        forward_valid_rtcm(&mut demux, &buf[..n], sink, stats_tx);

        if last_log.elapsed() >= Duration::from_secs(30) {
            let snap = stats_tx.borrow().clone();
            tracing::info!(
                "NTRIP client active: forwarded {} RTCM3 frames ({} bytes)",
                snap.frames_forwarded,
                snap.bytes_forwarded
            );
            last_log = tokio::time::Instant::now();
        }
    }
}

fn forward_valid_rtcm(
    demux: &mut StreamDemux,
    chunk: &[u8],
    sink: &mpsc::Sender<OutboundWrite>,
    stats_tx: &watch::Sender<NtripClientStats>,
) {
    for frame in demux.push(chunk) {
        if let StreamFrame::Rtcm3 { raw, .. } = frame {
            let len = raw.len() as u64;
            // Non-blocking try_send ensures a temporarily disconnected rover serial link
            // never back-pressures or stalls the NTRIP reader.
            if sink.try_send(OutboundWrite::fire_and_forget(raw)).is_ok() {
                stats_tx.send_modify(|s| {
                    s.frames_forwarded = s.frames_forwarded.saturating_add(1);
                    s.bytes_forwarded = s.bytes_forwarded.saturating_add(len);
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ntrip::caster::{NtripCasterConfig, run_ntrip_caster_on_listener};
    use crate::protocol::rtcm3_crc24q;
    use crate::status::RtkBaseStatus;
    use bytes::Bytes;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    use tokio::net::TcpListener;
    use tokio::sync::{broadcast, watch};

    #[tokio::test]
    async fn ntrip_caster_to_client_with_auth_and_crc_validation() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let (rtcm_tx, _) = broadcast::channel::<Bytes>(16);
        let (status_tx, _) = watch::channel(RtkBaseStatus::default());
        let clients = Arc::new(AtomicUsize::new(0));

        let caster_cfg = NtripCasterConfig {
            bind_addr: addr,
            mountpoint: "BASE".to_string(),
            user: Some("car1".to_string()),
            pass: Some("secret".to_string()),
        };

        let caster = tokio::spawn(run_ntrip_caster_on_listener(
            listener,
            caster_cfg,
            rtcm_tx.clone(),
            status_tx,
            clients,
        ));

        // Wrong password should fail
        let bad = connect_ntrip_stream(
            "127.0.0.1",
            addr.port(),
            "BASE",
            Some("car1"),
            Some("wrong"),
        )
        .await;
        assert!(bad.is_err());

        // Valid credentials should succeed and deliver validated RTCM3 frame
        let (mut tcp, leftover) = connect_ntrip_stream(
            "127.0.0.1",
            addr.port(),
            "BASE",
            Some("car1"),
            Some("secret"),
        )
        .await
        .unwrap();

        let payload = vec![0x43, 0x20, 0x11, 0x22, 0x33, 0x44]; // msg_type 1074 = 0x432
        let mut rtcm = vec![0xD3, 0x00, payload.len() as u8];
        rtcm.extend_from_slice(&payload);
        let crc = rtcm3_crc24q(&rtcm);
        rtcm.push(((crc >> 16) & 0xFF) as u8);
        rtcm.push(((crc >> 8) & 0xFF) as u8);
        rtcm.push((crc & 0xFF) as u8);

        rtcm_tx.send(Bytes::from(rtcm.clone())).unwrap();

        let mut demux = StreamDemux::new();
        let mut received = demux.push(&leftover);
        let mut buf = [0u8; 256];
        if received.is_empty() {
            let n = tokio::time::timeout(Duration::from_secs(2), tcp.read(&mut buf))
                .await
                .unwrap()
                .unwrap();
            received = demux.push(&buf[..n]);
        }

        assert_eq!(received.len(), 1);
        match &received[0] {
            StreamFrame::Rtcm3 { msg_type, raw } => {
                assert_eq!(*msg_type, 1074);
                assert_eq!(raw.as_ref(), rtcm.as_slice());
            }
            _ => panic!("expected RTCM3 frame"),
        }

        caster.abort();
    }
}
