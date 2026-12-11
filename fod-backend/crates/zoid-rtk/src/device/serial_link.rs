use crate::config::DeviceFilter;
use crate::device::ReceiverProfile;
use crate::device::discovery::{DiscoveredDevice, discover_device};
use crate::protocol::{StreamDemux, StreamFrame};
use bytes::Bytes;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_serial::SerialPortBuilderExt;

/// Outbound write request sent into the supervised serial link (e.g. RTCM3 frames or UBX config).
#[derive(Debug)]
pub struct OutboundWrite {
    pub packets: Vec<Bytes>,
    pub ack: Option<oneshot::Sender<Result<(), String>>>,
}

impl OutboundWrite {
    pub fn fire_and_forget(packet: Bytes) -> Self {
        Self {
            packets: vec![packet],
            ack: None,
        }
    }

    pub fn with_ack(packets: Vec<Vec<u8>>, ack: oneshot::Sender<Result<(), String>>) -> Self {
        Self {
            packets: packets.into_iter().map(Bytes::from).collect(),
            ack: Some(ack),
        }
    }
}

/// Lifecycle and data events emitted by the shared serial link supervisor.
#[derive(Debug)]
pub enum SerialEvent {
    Connecting,
    Connected(DiscoveredDevice),
    Configured,
    Frame(StreamFrame),
    Error(String),
    Disconnected,
}

async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    let _ = rx.wait_for(|&v| v).await;
}

/// Open a serial port with retry on transient Windows `PermissionDenied` immediately after probe.
async fn open_serial_with_retry(
    port_name: &str,
    baud: u32,
) -> anyhow::Result<tokio_serial::SerialStream> {
    let mut attempt = 0u8;
    loop {
        match tokio_serial::new(port_name, baud)
            .timeout(Duration::from_millis(200))
            .open_native_async()
        {
            Ok(s) => return Ok(s),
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
}

/// Generic bidirectional I/O session over any `AsyncRead + AsyncWrite` stream.
///
/// Decoupled from `tokio_serial` (Dependency Inversion) so unit tests can drive
/// both Base and Rover pipelines over `tokio::io::duplex` without USB hardware.
pub async fn run_io_session<S>(
    mut stream: S,
    init_packets: &[Vec<u8>],
    outbound_rx: &mut mpsc::Receiver<OutboundWrite>,
    event_tx: &mpsc::Sender<SerialEvent>,
    watchdog: Duration,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> anyhow::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    if !init_packets.is_empty() {
        for pkt in init_packets {
            stream.write_all(pkt).await?;
        }
        stream.flush().await?;
        let _ = event_tx.send(SerialEvent::Configured).await;
    }

    let mut demux = StreamDemux::new();
    let mut read_buf = [0u8; 4096];

    loop {
        tokio::select! {
            biased;
            _ = wait_shutdown(shutdown_rx) => {
                return Ok(());
            }
            read_res = tokio::time::timeout(watchdog, stream.read(&mut read_buf)) => {
                let n = match read_res {
                    Ok(Ok(0)) => anyhow::bail!("serial port EOF (unplugged)"),
                    Ok(Ok(n)) => n,
                    Ok(Err(e)) => anyhow::bail!("serial read error: {}", e),
                    Err(_) => anyhow::bail!("watchdog timeout: no data for {}s", watchdog.as_secs()),
                };

                for frame in demux.push(&read_buf[..n]) {
                    if event_tx.send(SerialEvent::Frame(frame)).await.is_err() {
                        return Ok(());
                    }
                }
            }
            Some(req) = outbound_rx.recv() => {
                let write_res: anyhow::Result<()> = async {
                    for pkt in &req.packets {
                        tokio::time::timeout(Duration::from_secs(2), stream.write_all(pkt)).await??;
                    }
                    tokio::time::timeout(Duration::from_secs(2), stream.flush()).await??;
                    Ok(())
                }.await;

                match write_res {
                    Ok(()) => {
                        if let Some(ack) = req.ack {
                            let _ = ack.send(Ok(()));
                        }
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        if let Some(ack) = req.ack {
                            let _ = ack.send(Err(msg));
                        }
                        return Err(e);
                    }
                }
            }
        }
    }
}

/// Long-running supervised serial link shared by both ATC Base and Car Rover roles.
pub async fn run_serial_supervisor(
    filter: DeviceFilter,
    profile: Arc<dyn ReceiverProfile>,
    configure: bool,
    mut outbound_rx: mpsc::Receiver<OutboundWrite>,
    event_tx: mpsc::Sender<SerialEvent>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let role = profile.role_name();
    let mut backoff_s = 1u64;

    loop {
        if *shutdown_rx.borrow() {
            break;
        }

        drain_disconnected_writes(&mut outbound_rx, role);
        let _ = event_tx.send(SerialEvent::Connecting).await;

        let discovered = tokio::select! {
            biased;
            _ = wait_shutdown(&mut shutdown_rx) => break,
            res = discover_device(&filter) => res,
        };

        let Some(discovered) = discovered else {
            tracing::warn!(
                "RTK {} receiver not found (port={}); retrying in {}s",
                role,
                filter.port,
                backoff_s
            );
            let _ = event_tx.send(SerialEvent::Disconnected).await;

            let sleep = tokio::time::sleep(Duration::from_secs(backoff_s));
            tokio::pin!(sleep);
            loop {
                tokio::select! {
                    biased;
                    _ = wait_shutdown(&mut shutdown_rx) => return,
                    _ = &mut sleep => break,
                    Some(req) = outbound_rx.recv() => {
                        if let Some(ack) = req.ack {
                            let _ = ack.send(Err(format!("RTK {} receiver is currently disconnected", role)));
                        }
                    }
                }
            }
            backoff_s = (backoff_s * 2).min(5);
            continue;
        };

        backoff_s = 1;
        let port_name = discovered.port_name.clone();
        let baud = discovered.baud;

        if event_tx.send(SerialEvent::Connected(discovered)).await.is_err() {
            break;
        }

        // Give Windows USB/FTDI drivers a moment to release the overlapped probe handle.
        tokio::select! {
            biased;
            _ = wait_shutdown(&mut shutdown_rx) => break,
            _ = tokio::time::sleep(Duration::from_millis(250)) => {}
        }

        let init_packets = if configure {
            profile.build_init_packets()
        } else {
            Vec::new()
        };

        match open_serial_with_retry(&port_name, baud).await {
            Ok(stream) => {
                if let Err(err) = run_io_session(
                    stream,
                    &init_packets,
                    &mut outbound_rx,
                    &event_tx,
                    Duration::from_secs(10),
                    &mut shutdown_rx,
                )
                .await
                {
                    tracing::warn!("RTK {} session ended ({}): reconnecting...", role, err);
                    let _ = event_tx.send(SerialEvent::Error(err.to_string())).await;
                }
            }
            Err(err) => {
                tracing::warn!("RTK {} failed to open {} ({}): reconnecting...", role, port_name, err);
                let _ = event_tx.send(SerialEvent::Error(err.to_string())).await;
            }
        }

        tokio::select! {
            biased;
            _ = wait_shutdown(&mut shutdown_rx) => break,
            _ = tokio::time::sleep(Duration::from_secs(backoff_s)) => {}
        }
        backoff_s = (backoff_s * 2).min(5);
    }

    tracing::info!("RTK {} serial supervisor stopped", role);
}

fn drain_disconnected_writes(outbound_rx: &mut mpsc::Receiver<OutboundWrite>, role: &str) {
    while let Ok(req) = outbound_rx.try_recv() {
        if let Some(ack) = req.ack {
            let _ = ack.send(Err(format!("RTK {} receiver is currently disconnected", role)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{rtcm3_crc24q, ubx_frame};

    #[tokio::test]
    async fn io_session_bidirectional_ubx_read_and_rtcm_write() {
        let (device_end, host_end) = tokio::io::duplex(4096);
        let (outbound_tx, mut outbound_rx) = mpsc::channel::<OutboundWrite>(16);
        let (event_tx, mut event_rx) = mpsc::channel::<SerialEvent>(16);
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        let session = tokio::spawn(async move {
            run_io_session(
                host_end,
                &[],
                &mut outbound_rx,
                &event_tx,
                Duration::from_secs(2),
                &mut shutdown_rx,
            )
            .await
        });

        let (mut dev_read, mut dev_write) = tokio::io::split(device_end);

        // 1. Device sends a UBX NAV-PVT frame -> host emits SerialEvent::Frame(Ubx)
        let mut pvt_payload = [0u8; 92];
        pvt_payload[20] = 3;
        pvt_payload[21] = 0x01 | (2 << 6);
        let ubx_pkt = ubx_frame(0x01, 0x07, &pvt_payload);
        dev_write.write_all(&ubx_pkt).await.unwrap();

        let evt = tokio::time::timeout(Duration::from_secs(2), event_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            evt,
            SerialEvent::Frame(StreamFrame::Ubx {
                cls: 0x01,
                id: 0x07,
                ..
            })
        ));

        // 2. Host injects an RTCM3 correction frame -> device receives exact bytes
        let payload = vec![0x43, 0x20, 0xAA, 0xBB];
        let mut rtcm = vec![0xD3, 0x00, payload.len() as u8];
        rtcm.extend_from_slice(&payload);
        let crc = rtcm3_crc24q(&rtcm);
        rtcm.push(((crc >> 16) & 0xFF) as u8);
        rtcm.push(((crc >> 8) & 0xFF) as u8);
        rtcm.push((crc & 0xFF) as u8);

        outbound_tx
            .send(OutboundWrite::fire_and_forget(Bytes::from(rtcm.clone())))
            .await
            .unwrap();

        let mut got = vec![0u8; rtcm.len()];
        tokio::time::timeout(Duration::from_secs(2), dev_read.read_exact(&mut got))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(got, rtcm);

        shutdown_tx.send(true).unwrap();
        session.await.unwrap().unwrap();
    }
}
