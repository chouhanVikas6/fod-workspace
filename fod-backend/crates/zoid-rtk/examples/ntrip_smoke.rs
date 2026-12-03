use std::collections::BTreeMap;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use zoid_rtk::protocol::{StreamDemux, StreamFrame};
use zoid_rtk::{BasePositionMode, RtkConfig, spawn_rtk_base};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut cfg = RtkConfig::from_env();
    cfg.base_mode = BasePositionMode::Keep; // preserve existing receiver TMODE
    cfg.configure_base = false; // read-only smoke test
    cfg.ntrip_bind = "127.0.0.1:2109".parse()?;

    let handle = spawn_rtk_base(cfg.clone());

    // Wait up to 6s for base discovery & RTCM stream
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while tokio::time::Instant::now() < deadline {
        let s = handle.status_rx.borrow().clone();
        if s.rtcm_frames_total > 0 {
            println!(
                "Base connected: port={:?}, baud={}, hw={:?}, fw={:?}, fix={}, sv={}",
                s.port, s.baud, s.hardware, s.firmware, s.fix_type, s.num_sv
            );
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // Connect as an NTRIP v2 client to /BASE and collect 3 seconds of RTCM3 frames
    let mut client = TcpStream::connect(cfg.ntrip_bind).await?;
    let req = format!(
        "GET /{} HTTP/1.1\r\nHost: 127.0.0.1\r\nNtrip-Version: Ntrip/2.0\r\nUser-Agent: NTRIP SmokeTest\r\n\r\n",
        cfg.ntrip_mountpoint
    );
    client.write_all(req.as_bytes()).await?;

    let mut demux = StreamDemux::new();
    let mut rtcm_counts: BTreeMap<u16, u64> = BTreeMap::new();
    let mut total_bytes = 0usize;
    let mut buf = [0u8; 2048];
    let mut header_seen = false;

    let collect_end = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < collect_end {
        let rem = collect_end.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(rem, client.read(&mut buf)).await {
            Ok(Ok(n)) if n > 0 => {
                total_bytes += n;
                if !header_seen {
                    let s = String::from_utf8_lossy(&buf[..n]);
                    if s.contains("200 OK") {
                        header_seen = true;
                        println!("NTRIP client received 200 OK header");
                    }
                }
                for frame in demux.push(&buf[..n]) {
                    if let StreamFrame::Rtcm3 { msg_type, .. } = frame {
                        *rtcm_counts.entry(msg_type).or_insert(0) += 1;
                    }
                }
            }
            _ => break,
        }
    }

    println!(
        "NTRIP smoke result (3s): bytes={}, validated_rtcm_frames={:?}",
        total_bytes, rtcm_counts
    );

    handle.base_task.abort();
    handle.ntrip_task.abort();
    Ok(())
}
