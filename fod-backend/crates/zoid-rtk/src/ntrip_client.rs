use crate::protocol::{StreamDemux, StreamFrame};
use base64::Engine;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;
use tokio_serial::SerialPortBuilderExt;

/// Configuration for an NTRIP Rover bridge (e.g. inside `apps/car`),
/// pulling validated RTCM3 corrections from ATC's NTRIP caster and writing them
/// to a local rover GNSS serial port.
#[derive(Debug, Clone)]
pub struct NtripClientConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub mountpoint: String,
    pub user: Option<String>,
    pub pass: Option<String>,
    /// Rover GNSS serial port (e.g. `"COM6"` on Windows, `"/dev/ttyUSB0"` on Ubuntu).
    pub rover_port: String,
    pub rover_baud: u32,
}

impl Default for NtripClientConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: "127.0.0.1".to_string(),
            port: 2101,
            mountpoint: "BASE".to_string(),
            user: None,
            pass: None,
            rover_port: String::new(),
            rover_baud: 115200,
        }
    }
}

impl NtripClientConfig {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();

        if let Ok(v) = std::env::var("RTK_ROVER_ENABLED") {
            cfg.enabled =
                matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on");
        }
        if let Ok(v) = std::env::var("RTK_NTRIP_HOST") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                cfg.host = trimmed.to_string();
            }
        }
        if let Ok(v) = std::env::var("RTK_NTRIP_PORT") {
            if let Ok(p) = v.trim().parse::<u16>() {
                cfg.port = p;
            }
        }
        if let Ok(v) = std::env::var("RTK_NTRIP_MOUNTPOINT") {
            let trimmed = v.trim().trim_start_matches('/');
            if !trimmed.is_empty() {
                cfg.mountpoint = trimmed.to_string();
            }
        }
        if let Ok(v) = std::env::var("RTK_NTRIP_USER") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                cfg.user = Some(trimmed.to_string());
            }
        }
        if let Ok(v) = std::env::var("RTK_NTRIP_PASS") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                cfg.pass = Some(trimmed.to_string());
            }
        }
        if let Ok(v) = std::env::var("RTK_ROVER_PORT") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                cfg.rover_port = trimmed.to_string();
            }
        }
        if let Ok(v) = std::env::var("RTK_ROVER_BAUD") {
            if let Ok(b) = v.trim().parse::<u32>() {
                cfg.rover_baud = b;
            }
        }

        cfg
    }
}

/// Spawn a supervised background task that bridges ATC's NTRIP caster -> local rover serial port.
pub fn spawn_ntrip_rover_bridge(cfg: NtripClientConfig) -> JoinHandle<()> {
    tokio::spawn(run_ntrip_rover_bridge(cfg))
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

pub async fn run_ntrip_rover_bridge(cfg: NtripClientConfig) {
    if cfg.rover_port.is_empty() {
        tracing::warn!("RTK_ROVER_ENABLED=true but RTK_ROVER_PORT is empty; rover bridge idle");
        return;
    }

    let mut backoff_s = 1u64;
    loop {
        tracing::info!(
            "Connecting RTK rover bridge: http://{}:{}/{} -> {} @ {} bps",
            cfg.host,
            cfg.port,
            cfg.mountpoint,
            cfg.rover_port,
            cfg.rover_baud
        );

        match run_bridge_session(&cfg).await {
            Ok(()) => tracing::warn!("RTK rover bridge session ended; reconnecting..."),
            Err(e) => tracing::warn!("RTK rover bridge error ({}); retrying in {}s", e, backoff_s),
        }

        tokio::time::sleep(Duration::from_secs(backoff_s)).await;
        backoff_s = (backoff_s * 2).min(5);
    }
}

async fn run_bridge_session(cfg: &NtripClientConfig) -> anyhow::Result<()> {
    let (mut tcp, leftover) = connect_ntrip_stream(
        &cfg.host,
        cfg.port,
        &cfg.mountpoint,
        cfg.user.as_deref(),
        cfg.pass.as_deref(),
    )
    .await?;

    let mut serial = tokio_serial::new(&cfg.rover_port, cfg.rover_baud)
        .timeout(Duration::from_millis(200))
        .open_native_async()?;

    let mut demux = StreamDemux::new();
    let mut frames_forwarded: u64 = 0;
    let mut bytes_forwarded: u64 = 0;
    let mut last_log = tokio::time::Instant::now();

    if !leftover.is_empty() {
        forward_valid_rtcm(&mut demux, &leftover, &mut serial, &mut frames_forwarded, &mut bytes_forwarded).await?;
    }

    let mut buf = [0u8; 2048];
    loop {
        let n = match tokio::time::timeout(Duration::from_secs(15), tcp.read(&mut buf)).await {
            Ok(Ok(0)) => anyhow::bail!("NTRIP caster disconnected (EOF)"),
            Ok(Ok(n)) => n,
            Ok(Err(e)) => anyhow::bail!("NTRIP TCP read error: {}", e),
            Err(_) => anyhow::bail!("NTRIP watchdog timeout: no RTCM data for 15s"),
        };

        forward_valid_rtcm(&mut demux, &buf[..n], &mut serial, &mut frames_forwarded, &mut bytes_forwarded).await?;

        if last_log.elapsed() >= Duration::from_secs(30) {
            tracing::info!(
                "RTK rover bridge active: forwarded {} RTCM3 frames ({} bytes) to {}",
                frames_forwarded,
                bytes_forwarded,
                cfg.rover_port
            );
            last_log = tokio::time::Instant::now();
        }
    }
}

async fn forward_valid_rtcm(
    demux: &mut StreamDemux,
    chunk: &[u8],
    serial: &mut tokio_serial::SerialStream,
    frames_forwarded: &mut u64,
    bytes_forwarded: &mut u64,
) -> anyhow::Result<()> {
    for frame in demux.push(chunk) {
        if let StreamFrame::Rtcm3 { raw, .. } = frame {
            tokio::time::timeout(Duration::from_secs(2), serial.write_all(&raw)).await??;
            *frames_forwarded = frames_forwarded.saturating_add(1);
            *bytes_forwarded = bytes_forwarded.saturating_add(raw.len() as u64);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ntrip::{NtripCasterConfig, run_ntrip_caster_on_listener};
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
        let bad = connect_ntrip_stream("127.0.0.1", addr.port(), "BASE", Some("car1"), Some("wrong")).await;
        assert!(bad.is_err());

        // Valid credentials should succeed and deliver validated RTCM3 frame
        let (mut tcp, leftover) =
            connect_ntrip_stream("127.0.0.1", addr.port(), "BASE", Some("car1"), Some("secret"))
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
