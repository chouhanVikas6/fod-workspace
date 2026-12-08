use crate::status::RtkBaseStatus;
use base64::Engine;
use bytes::Bytes;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, watch};

#[derive(Debug, Clone)]
pub struct NtripCasterConfig {
    pub bind_addr: SocketAddr,
    pub mountpoint: String,
    pub user: Option<String>,
    pub pass: Option<String>,
}

async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    let _ = rx.wait_for(|&v| v).await;
}

/// Bind and run the built-in NTRIP v1/v2 caster.
pub async fn run_ntrip_caster(
    cfg: NtripCasterConfig,
    rtcm_tx: broadcast::Sender<Bytes>,
    status_tx: watch::Sender<RtkBaseStatus>,
    connected_clients: Arc<AtomicUsize>,
) {
    let (_tx, rx) = watch::channel(false);
    run_ntrip_caster_with_shutdown(cfg, rtcm_tx, status_tx, connected_clients, rx).await;
}

/// Bind and run the built-in NTRIP v1/v2 caster until `shutdown_rx` becomes `true`.
pub async fn run_ntrip_caster_with_shutdown(
    cfg: NtripCasterConfig,
    rtcm_tx: broadcast::Sender<Bytes>,
    status_tx: watch::Sender<RtkBaseStatus>,
    connected_clients: Arc<AtomicUsize>,
    shutdown_rx: watch::Receiver<bool>,
) {
    let listener = match TcpListener::bind(cfg.bind_addr).await {
        Ok(l) => l,
        Err(e) => {
            tracing::error!("Failed to bind NTRIP caster on {}: {}", cfg.bind_addr, e);
            return;
        }
    };
    tracing::info!(
        "RTK NTRIP Caster listening on http://{}/{}",
        cfg.bind_addr,
        cfg.mountpoint
    );
    run_ntrip_caster_on_listener_with_shutdown(
        listener,
        cfg,
        rtcm_tx,
        status_tx,
        connected_clients,
        shutdown_rx,
    )
    .await;
}

pub async fn run_ntrip_caster_on_listener(
    listener: TcpListener,
    cfg: NtripCasterConfig,
    rtcm_tx: broadcast::Sender<Bytes>,
    status_tx: watch::Sender<RtkBaseStatus>,
    connected_clients: Arc<AtomicUsize>,
) {
    let (_tx, rx) = watch::channel(false);
    run_ntrip_caster_on_listener_with_shutdown(
        listener,
        cfg,
        rtcm_tx,
        status_tx,
        connected_clients,
        rx,
    )
    .await;
}

pub async fn run_ntrip_caster_on_listener_with_shutdown(
    listener: TcpListener,
    cfg: NtripCasterConfig,
    rtcm_tx: broadcast::Sender<Bytes>,
    status_tx: watch::Sender<RtkBaseStatus>,
    connected_clients: Arc<AtomicUsize>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let cfg = Arc::new(cfg);

    loop {
        tokio::select! {
            biased;
            _ = wait_shutdown(&mut shutdown_rx) => {
                tracing::info!("RTK NTRIP Caster shutting down...");
                break;
            }
            accept_res = listener.accept() => {
                match accept_res {
                    Ok((socket, peer)) => {
                        let cfg = cfg.clone();
                        let rtcm_rx = rtcm_tx.subscribe();
                        let status_tx = status_tx.clone();
                        let clients = connected_clients.clone();
                        let client_shutdown = shutdown_rx.clone();
                        tokio::spawn(async move {
                            if let Err(e) = handle_client(
                                socket,
                                peer,
                                cfg,
                                rtcm_rx,
                                status_tx,
                                clients,
                                client_shutdown,
                            )
                            .await
                            {
                                tracing::debug!("NTRIP client {} disconnected: {}", peer, e);
                            }
                        });
                    }
                    Err(e) => {
                        tracing::warn!("NTRIP accept error: {}", e);
                        tokio::select! {
                            _ = wait_shutdown(&mut shutdown_rx) => break,
                            _ = tokio::time::sleep(Duration::from_millis(100)) => {}
                        }
                    }
                }
            }
        }
    }
}

async fn handle_client(
    mut socket: TcpStream,
    peer: SocketAddr,
    cfg: Arc<NtripCasterConfig>,
    mut rtcm_rx: broadcast::Receiver<Bytes>,
    status_tx: watch::Sender<RtkBaseStatus>,
    connected_clients: Arc<AtomicUsize>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let _ = socket.set_nodelay(true);

    // Read HTTP/NTRIP request header (up to 4 KB, 5s timeout)
    let mut req_buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 512];
    let header_deadline = tokio::time::Instant::now() + Duration::from_secs(5);

    loop {
        let rem = header_deadline.saturating_duration_since(tokio::time::Instant::now());
        if rem.is_zero() {
            anyhow::bail!("request header timeout");
        }
        let n = tokio::time::timeout(rem, socket.read(&mut tmp)).await??;
        if n == 0 {
            anyhow::bail!("EOF before header complete");
        }
        req_buf.extend_from_slice(&tmp[..n]);
        if req_buf.windows(4).any(|w| w == b"\r\n\r\n") || req_buf.len() >= 4096 {
            break;
        }
    }

    let req_str = String::from_utf8_lossy(&req_buf);
    let mut lines = req_str.lines();
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    if method != "GET" {
        let _ = socket
            .write_all(b"HTTP/1.1 405 Method Not Allowed\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    }

    let mut is_ntrip_v2 = false;
    let mut auth_header: Option<String> = None;
    for line in lines {
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("ntrip-version:") && lower.contains("2.0") {
            is_ntrip_v2 = true;
        } else if lower.starts_with("authorization:") {
            if let Some((_, val)) = line.split_once(':') {
                auth_header = Some(val.trim().to_string());
            }
        }
    }

    let target_mount = format!("/{}", cfg.mountpoint);
    if path == "/" || path.eq_ignore_ascii_case("/sourcetable") {
        let body = build_sourcetable(&cfg.mountpoint, cfg.user.is_some());
        let resp = format!(
            "SOURCETABLE 200 OK\r\nServer: ZOID-ATC-NTRIP/1.0\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(resp.as_bytes()).await?;
        return Ok(());
    }

    if path != target_mount {
        let body = build_sourcetable(&cfg.mountpoint, cfg.user.is_some());
        let resp = format!(
            "SOURCETABLE 200 OK\r\nServer: ZOID-ATC-NTRIP/1.0\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(resp.as_bytes()).await?;
        return Ok(());
    }

    // Optional Basic Auth check
    if let (Some(u), Some(p)) = (&cfg.user, &cfg.pass) {
        let expected_b64 = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", u, p));
        let expected = format!("Basic {}", expected_b64);
        if auth_header.as_deref() != Some(expected.as_str()) {
            let _ = socket
                .write_all(
                    b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"ZOID-RTK\"\r\nConnection: close\r\n\r\n",
                )
                .await;
            return Ok(());
        }
    }

    // Send NTRIP v2 or v1 stream header
    if is_ntrip_v2 {
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nNtrip-Version: Ntrip/2.0\r\nServer: ZOID-ATC-NTRIP/1.0\r\nContent-Type: gnss/data\r\nConnection: close\r\n\r\n",
            )
            .await?;
    } else {
        socket.write_all(b"ICY 200 OK\r\n\r\n").await?;
    }

    let count = connected_clients.fetch_add(1, Ordering::Relaxed) + 1;
    status_tx.send_modify(|s| s.connected_clients = count);
    tracing::info!(
        "NTRIP client {} subscribed to /{} (active={})",
        peer,
        cfg.mountpoint,
        count
    );

    struct ClientGuard {
        counter: Arc<AtomicUsize>,
        status_tx: watch::Sender<RtkBaseStatus>,
    }
    impl Drop for ClientGuard {
        fn drop(&mut self) {
            let left = self.counter.fetch_sub(1, Ordering::Relaxed).saturating_sub(1);
            self.status_tx.send_modify(|s| s.connected_clients = left);
        }
    }
    let _guard = ClientGuard {
        counter: connected_clients,
        status_tx,
    };

    let (mut reader, mut writer) = socket.into_split();
    let mut drain_buf = [0u8; 256];

    loop {
        tokio::select! {
            biased;
            _ = wait_shutdown(&mut shutdown_rx) => {
                let _ = writer.shutdown().await;
                break;
            }
            recv = rtcm_rx.recv() => {
                match recv {
                    Ok(frame) => {
                        tokio::time::timeout(Duration::from_secs(5), writer.write_all(&frame)).await??;
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::debug!("NTRIP client {} lagged, skipped {} stale RTCM frames", peer, skipped);
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            read_res = reader.read(&mut drain_buf) => {
                match read_res {
                    Ok(0) => break, // client closed socket
                    Ok(_) => {}     // discard periodic client GGA sentences
                    Err(_) => break,
                }
            }
        }
    }

    Ok(())
}

fn build_sourcetable(mountpoint: &str, auth_required: bool) -> String {
    let auth = if auth_required { "B" } else { "N" };
    format!(
        "STR;{};ZOID-RTK;RTCM 3.3;1005(5),1074(1),1094(1),1124(1);2;GPS+GAL+BDS;ZOID-ATC;IND;0.00;0.00;0;0;ZED-X20P;none;{};N;0;\r\nENDSOURCETABLE\r\n",
        mountpoint, auth
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ntrip_caster_sourcetable_and_rtcm_streaming() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let (rtcm_tx, _) = broadcast::channel::<Bytes>(16);
        let (status_tx, status_rx) = watch::channel(RtkBaseStatus::default());
        let clients = Arc::new(AtomicUsize::new(0));

        let cfg = NtripCasterConfig {
            bind_addr: addr,
            mountpoint: "BASE".to_string(),
            user: None,
            pass: None,
        };

        let caster = tokio::spawn(run_ntrip_caster_on_listener(
            listener,
            cfg,
            rtcm_tx.clone(),
            status_tx,
            clients.clone(),
        ));

        // 1. Fetch sourcetable
        {
            let mut c = TcpStream::connect(addr).await.unwrap();
            c.write_all(b"GET / HTTP/1.0\r\nUser-Agent: NTRIP Test\r\n\r\n")
                .await
                .unwrap();
            let mut resp = String::new();
            c.read_to_string(&mut resp).await.unwrap();
            assert!(resp.starts_with("SOURCETABLE 200 OK"));
            assert!(resp.contains("STR;BASE;"));
            assert!(resp.contains("ENDSOURCETABLE"));
        }

        // 2. Subscribe to /BASE and receive an RTCM3 frame
        {
            let mut c = TcpStream::connect(addr).await.unwrap();
            c.write_all(b"GET /BASE HTTP/1.1\r\nNtrip-Version: Ntrip/2.0\r\n\r\n")
                .await
                .unwrap();

            let mut hdr = vec![0u8; 256];
            let n = tokio::time::timeout(Duration::from_secs(2), c.read(&mut hdr))
                .await
                .unwrap()
                .unwrap();
            let hdr_str = String::from_utf8_lossy(&hdr[..n]);
            assert!(hdr_str.contains("HTTP/1.1 200 OK"));

            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(status_rx.borrow().connected_clients, 1);

            let sample = Bytes::from_static(&[0xD3, 0x00, 0x04, 0x3E, 0xD0, 0xAA, 0xBB, 0x11, 0x22, 0x33]);
            rtcm_tx.send(sample.clone()).unwrap();

            let mut got = vec![0u8; sample.len()];
            tokio::time::timeout(Duration::from_secs(2), c.read_exact(&mut got))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(got.as_slice(), sample.as_ref());
        }

        caster.abort();
    }

    #[tokio::test]
    async fn ntrip_caster_graceful_shutdown_releases_port() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (rtcm_tx, _) = broadcast::channel(16);
        let (status_tx, _) = watch::channel(RtkBaseStatus::default());
        let clients = Arc::new(AtomicUsize::new(0));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let cfg = NtripCasterConfig {
            bind_addr: addr,
            mountpoint: "BASE".to_string(),
            user: None,
            pass: None,
        };

        let caster = tokio::spawn(run_ntrip_caster_on_listener_with_shutdown(
            listener,
            cfg,
            rtcm_tx,
            status_tx,
            clients,
            shutdown_rx,
        ));

        // Connect an active streaming client
        let mut c = TcpStream::connect(addr).await.unwrap();
        c.write_all(b"GET /BASE HTTP/1.1\r\nNtrip-Version: Ntrip/2.0\r\n\r\n")
            .await
            .unwrap();
        let mut hdr = [0u8; 256];
        let n = tokio::time::timeout(Duration::from_secs(2), c.read(&mut hdr))
            .await
            .unwrap()
            .unwrap();
        assert!(String::from_utf8_lossy(&hdr[..n]).contains("200 OK"));

        // Trigger graceful shutdown
        shutdown_tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(2), caster)
            .await
            .unwrap()
            .unwrap();

        // Port must be immediately rebindable
        let rebind = TcpListener::bind(addr).await;
        assert!(rebind.is_ok(), "Port {} was not released on shutdown", addr);
    }
}
