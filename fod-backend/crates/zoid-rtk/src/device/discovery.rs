use crate::config::DeviceFilter;
use crate::protocol::{MonVerInfo, StreamDemux, StreamFrame, ubx_frame};
use serialport::SerialPortType;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_serial::SerialPortBuilderExt;

/// FTDI USB-UART vendor ID (FT230X / FT231X / FT232R) and u-blox native USB VID.
const VID_FTDI: u16 = 0x0403;
const VID_UBLOX: u16 = 0x1546;

#[derive(Debug, Clone)]
pub struct DiscoveredDevice {
    pub port_name: String,
    pub baud: u32,
    pub mon_ver: MonVerInfo,
}

/// Candidate serial ports ordered by likelihood of being a u-blox RTK receiver.
pub fn list_candidate_ports(filter: &DeviceFilter) -> Vec<String> {
    if !filter.port.eq_ignore_ascii_case("auto") {
        return vec![filter.port.clone()];
    }

    let ports = match serialport::available_ports() {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!("Failed to enumerate serial ports: {}", e);
            Vec::new()
        }
    };

    let mut ranked: Vec<(u8, String)> = Vec::new();
    for p in ports {
        let priority = match &p.port_type {
            SerialPortType::UsbPort(usb) => {
                if let Some(target_sn) = &filter.usb_serial {
                    if usb
                        .serial_number
                        .as_deref()
                        .map(|sn| sn.eq_ignore_ascii_case(target_sn) || sn.starts_with(target_sn))
                        .unwrap_or(false)
                    {
                        0
                    } else {
                        continue; // user pinned a specific USB serial
                    }
                } else if usb.vid == VID_FTDI && usb.pid == 0x6015 {
                    1 // FT230X / FT231X (onboard USB-C)
                } else if usb.vid == VID_UBLOX {
                    2 // native u-blox USB
                } else if usb.vid == VID_FTDI {
                    3 // other FTDI
                } else {
                    4
                }
            }
            _ => {
                if filter.usb_serial.is_some() {
                    continue;
                }
                5
            }
        };
        ranked.push((priority, p.port_name));
    }

    // Append simulated u-blox virtual bus symlink as lowest priority so real USB hardware
    // always takes precedence when plugged in.
    if filter.usb_serial.is_none() {
        if let Some(vport) = &filter.virtual_port {
            if std::path::Path::new(vport).exists() {
                ranked.push((6, vport.clone()));
            }
        }
    }

    ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    ranked.into_iter().map(|(_, name)| name).collect()
}

/// Probe a specific port at `baud` by sending `UBX-MON-VER` and waiting up to `timeout`.
pub async fn probe_mon_ver(port_name: &str, baud: u32, timeout: Duration) -> Option<MonVerInfo> {
    let mut stream = tokio_serial::new(port_name, baud)
        .timeout(Duration::from_millis(200))
        .open_native_async()
        .ok()?;

    let poll = ubx_frame(0x0A, 0x04, &[]);
    if stream.write_all(&poll).await.is_err() {
        return None;
    }
    let _ = stream.flush().await;

    let mut demux = StreamDemux::new();
    let mut buf = [0u8; 1024];
    let deadline = tokio::time::Instant::now() + timeout;

    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, stream.read(&mut buf)).await {
            Ok(Ok(n)) if n > 0 => {
                for frame in demux.push(&buf[..n]) {
                    if let StreamFrame::Ubx {
                        cls: 0x0A,
                        id: 0x04,
                        payload,
                    } = frame
                    {
                        if let Some(info) = MonVerInfo::parse(&payload) {
                            return Some(info);
                        }
                    }
                }
            }
            _ => break,
        }
    }
    None
}

/// Discover and verify a u-blox receiver across candidate ports and baud rates.
pub async fn discover_device(filter: &DeviceFilter) -> Option<DiscoveredDevice> {
    let candidates = list_candidate_ports(filter);
    if candidates.is_empty() {
        return None;
    }

    let mut bauds = vec![filter.baud];
    for fallback in [115200u32, 38400, 921600] {
        if !bauds.contains(&fallback) {
            bauds.push(fallback);
        }
    }

    for port_name in candidates {
        for &baud in &bauds {
            tracing::debug!("Probing RTK candidate {} @ {} bps", port_name, baud);
            if let Some(mon_ver) = probe_mon_ver(&port_name, baud, Duration::from_millis(1200)).await
            {
                return Some(DiscoveredDevice {
                    port_name,
                    baud,
                    mon_ver,
                });
            }
        }
    }
    None
}
