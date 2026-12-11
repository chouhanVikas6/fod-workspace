use std::net::SocketAddr;

/// Default virtual serial bus paths created by `fod-simulator` on Unix systems.
pub const DEFAULT_VIRTUAL_BASE_PORT: &str = "/tmp/zoid-rtk-base";
pub const DEFAULT_VIRTUAL_ROVER_PORT: &str = "/tmp/zoid-rtk-rover";

/// Shared hardware discovery filter used by both Base and Rover serial supervisors.
#[derive(Debug, Clone)]
pub struct DeviceFilter {
    /// `"auto"` to auto-detect FTDI/u-blox USB port, or explicit e.g. `"COM5"` / `"/dev/ttyUSB0"`.
    pub port: String,
    /// Optional USB serial number to pin discovery (e.g. `"D20JILFZ"`).
    pub usb_serial: Option<String>,
    /// Target UART1 baud rate (default `115200`).
    pub baud: u32,
    /// Optional virtual bus symlink (e.g. `/tmp/zoid-rtk-base`) probed only if no real USB hardware is present.
    pub virtual_port: Option<String>,
}

impl Default for DeviceFilter {
    fn default() -> Self {
        Self {
            port: "auto".to_string(),
            usb_serial: None,
            baud: 115200,
            virtual_port: None,
        }
    }
}

/// Operating mode for the RTK base station's `CFG-TMODE-MODE`.
#[derive(Debug, Clone, PartialEq)]
pub enum BasePositionMode {
    /// Preserve whatever `CFG-TMODE-MODE` is already stored on the receiver.
    Keep,
    /// Run u-blox Survey-In (`CFG-TMODE-MODE = 1`).
    SurveyIn {
        min_dur_s: u32,
        /// Accuracy limit in millimeters (converted to 0.1 mm units for u-blox).
        acc_limit_mm: u32,
    },
    /// Fixed LLH coordinates (`CFG-TMODE-MODE = 2`, `CFG-TMODE-POS_TYPE = 1`).
    FixedLlh {
        lat_deg: f64,
        lon_deg: f64,
        alt_m: f64,
        /// Fixed position accuracy in millimeters.
        acc_mm: u32,
    },
}

/// Configuration for the ATC-managed RTK Base Station and NTRIP Caster.
#[derive(Debug, Clone)]
pub struct RtkConfig {
    pub enabled: bool,
    /// `"auto"` to auto-detect FTDI/u-blox USB port, or explicit e.g. `"COM5"` / `"/dev/rtk_base"`.
    pub port: String,
    /// Optional USB serial number to pin discovery (e.g. `"D20JILFZ"`).
    pub usb_serial: Option<String>,
    /// Target UART1 baud rate (default `115200`).
    pub baud: u32,
    /// Whether ATC pushes idempotent `CFG-VALSET` base settings on connect.
    pub configure_base: bool,
    /// Base position mode (`keep`, `survey_in`, or `fixed`).
    pub base_mode: BasePositionMode,
    /// Target RTCM3 MSM4 broadcast rate in Hz (default `1`).
    pub rtcm_rate_hz: u8,
    /// NTRIP caster bind address (default `0.0.0.0:2101`).
    pub ntrip_bind: SocketAddr,
    /// NTRIP mountpoint name without leading slash (default `"BASE"`).
    pub ntrip_mountpoint: String,
    /// Optional Basic Auth username/password for NTRIP clients.
    pub ntrip_user: Option<String>,
    pub ntrip_pass: Option<String>,
}

impl Default for RtkConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            port: "auto".to_string(),
            usb_serial: None,
            baud: 115200,
            configure_base: true,
            base_mode: BasePositionMode::Keep,
            rtcm_rate_hz: 1,
            ntrip_bind: "0.0.0.0:2101".parse().expect("valid default socket addr"),
            ntrip_mountpoint: "BASE".to_string(),
            ntrip_user: None,
            ntrip_pass: None,
        }
    }
}

impl RtkConfig {
    pub fn device_filter(&self) -> DeviceFilter {
        DeviceFilter {
            port: self.port.clone(),
            usb_serial: self.usb_serial.clone(),
            baud: self.baud,
            virtual_port: Some(DEFAULT_VIRTUAL_BASE_PORT.to_string()),
        }
    }

    pub fn from_env() -> Self {
        let mut cfg = Self::default();

        if let Ok(v) = std::env::var("RTK_ENABLED") {
            cfg.enabled = parse_bool(&v);
        }
        if let Ok(v) = std::env::var("RTK_PORT") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                cfg.port = trimmed.to_string();
            }
        }
        if let Ok(v) = std::env::var("RTK_USB_SERIAL") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                cfg.usb_serial = Some(trimmed.to_string());
            }
        }
        if let Ok(v) = std::env::var("RTK_BAUD") {
            if let Ok(b) = v.trim().parse::<u32>() {
                cfg.baud = b;
            }
        }
        if let Ok(v) = std::env::var("RTK_CONFIGURE_BASE") {
            cfg.configure_base = parse_bool(&v);
        }
        if let Ok(v) = std::env::var("RTK_RTCM_RATE_HZ") {
            if let Ok(hz) = v.trim().parse::<u8>() {
                if hz >= 1 {
                    cfg.rtcm_rate_hz = hz;
                }
            }
        }

        let mode_str = std::env::var("RTK_BASE_MODE")
            .unwrap_or_else(|_| "keep".to_string())
            .trim()
            .to_ascii_lowercase();
        cfg.base_mode = match mode_str.as_str() {
            "survey_in" | "surveyin" | "svin" => {
                let min_dur_s = std::env::var("RTK_SVIN_MIN_DUR_S")
                    .ok()
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(60);
                let acc_limit_mm = std::env::var("RTK_SVIN_ACC_LIMIT_MM")
                    .ok()
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(2000);
                BasePositionMode::SurveyIn {
                    min_dur_s,
                    acc_limit_mm,
                }
            }
            "fixed" => {
                let lat = std::env::var("RTK_FIXED_LAT")
                    .ok()
                    .and_then(|s| s.trim().parse().ok());
                let lon = std::env::var("RTK_FIXED_LON")
                    .ok()
                    .and_then(|s| s.trim().parse().ok());
                let alt = std::env::var("RTK_FIXED_ALT_M")
                    .ok()
                    .and_then(|s| s.trim().parse().ok());
                let acc_mm = std::env::var("RTK_FIXED_ACC_MM")
                    .ok()
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(50);
                match (lat, lon, alt) {
                    (Some(lat_deg), Some(lon_deg), Some(alt_m)) => BasePositionMode::FixedLlh {
                        lat_deg,
                        lon_deg,
                        alt_m,
                        acc_mm,
                    },
                    _ => {
                        tracing::warn!(
                            "RTK_BASE_MODE=fixed requires RTK_FIXED_LAT, RTK_FIXED_LON, RTK_FIXED_ALT_M; falling back to keep"
                        );
                        BasePositionMode::Keep
                    }
                }
            }
            _ => BasePositionMode::Keep,
        };

        if let Ok(v) = std::env::var("RTK_NTRIP_BIND") {
            if let Ok(addr) = v.trim().parse::<SocketAddr>() {
                cfg.ntrip_bind = addr;
            }
        }
        if let Ok(v) = std::env::var("RTK_NTRIP_MOUNTPOINT") {
            let trimmed = v.trim().trim_start_matches('/');
            if !trimmed.is_empty() {
                cfg.ntrip_mountpoint = trimmed.to_string();
            }
        }
        if let Ok(v) = std::env::var("RTK_NTRIP_USER") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                cfg.ntrip_user = Some(trimmed.to_string());
            }
        }
        if let Ok(v) = std::env::var("RTK_NTRIP_PASS") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                cfg.ntrip_pass = Some(trimmed.to_string());
            }
        }

        cfg
    }
}

/// Configuration for the NTRIP v1/v2 client pulling RTCM3 corrections from ATC.
#[derive(Debug, Clone)]
pub struct NtripClientConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub mountpoint: String,
    pub user: Option<String>,
    pub pass: Option<String>,
    /// Legacy rover serial port field kept for backward compatibility with `spawn_ntrip_rover_bridge`.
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
            rover_port: "auto".to_string(),
            rover_baud: 115200,
        }
    }
}

impl NtripClientConfig {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();

        if let Ok(v) = std::env::var("RTK_ROVER_ENABLED") {
            cfg.enabled = parse_bool(&v);
        }
        if let Ok(v) = std::env::var("RTK_NTRIP_ENABLED") {
            cfg.enabled = parse_bool(&v);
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

/// Configuration for the Car-side RTK Rover supervisor (GNSS serial reader + optional NTRIP corrections).
#[derive(Debug, Clone)]
pub struct RoverConfig {
    pub enabled: bool,
    /// `"auto"` to auto-detect FTDI/u-blox USB port, or explicit e.g. `"COM6"` / `"/dev/ttyUSB0"`.
    pub port: String,
    /// Optional USB serial number to pin discovery.
    pub usb_serial: Option<String>,
    /// Target UART1 baud rate (default `115200`).
    pub baud: u32,
    /// Whether Car pushes idempotent `CFG-VALSET` rover settings (`NAV-PVT` + `RTCM3X` in) on connect.
    pub configure_rover: bool,
    /// Target `UBX-NAV-PVT` update rate in Hz (default `5`, clamped `1..=10`).
    pub nav_rate_hz: u8,
    /// Optional NTRIP correction client (if `None` or `enabled == false`, rover runs standalone GPS).
    pub ntrip: Option<NtripClientConfig>,
}

impl Default for RoverConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: "auto".to_string(),
            usb_serial: None,
            baud: 115200,
            configure_rover: true,
            nav_rate_hz: 5,
            ntrip: None,
        }
    }
}

impl RoverConfig {
    pub fn device_filter(&self) -> DeviceFilter {
        DeviceFilter {
            port: self.port.clone(),
            usb_serial: self.usb_serial.clone(),
            baud: self.baud,
            virtual_port: Some(DEFAULT_VIRTUAL_ROVER_PORT.to_string()),
        }
    }

    pub fn from_env() -> Self {
        let mut cfg = Self::default();

        if let Ok(v) = std::env::var("RTK_ROVER_ENABLED") {
            cfg.enabled = parse_bool(&v);
        }
        if let Ok(v) = std::env::var("RTK_ROVER_PORT") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                cfg.port = trimmed.to_string();
            }
        }
        if let Ok(v) = std::env::var("RTK_ROVER_USB_SERIAL") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                cfg.usb_serial = Some(trimmed.to_string());
            }
        }
        if let Ok(v) = std::env::var("RTK_ROVER_BAUD") {
            if let Ok(b) = v.trim().parse::<u32>() {
                cfg.baud = b;
            }
        }
        if let Ok(v) = std::env::var("RTK_CONFIGURE_ROVER") {
            cfg.configure_rover = parse_bool(&v);
        }
        if let Ok(v) = std::env::var("RTK_ROVER_RATE_HZ") {
            if let Ok(hz) = v.trim().parse::<u8>() {
                cfg.nav_rate_hz = hz.clamp(1, 10);
            }
        }

        let ntrip_cfg = NtripClientConfig::from_env();
        let ntrip_enabled = std::env::var("RTK_NTRIP_ENABLED")
            .map(|v| parse_bool(&v))
            .unwrap_or(cfg.enabled);
        if ntrip_enabled {
            let mut n = ntrip_cfg;
            n.enabled = true;
            cfg.ntrip = Some(n);
        }

        cfg
    }
}

fn parse_bool(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}
