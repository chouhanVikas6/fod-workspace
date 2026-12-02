use std::net::SocketAddr;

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
    pub fn from_env() -> Self {
        let mut cfg = Self::default();

        if let Ok(v) = std::env::var("RTK_ENABLED") {
            cfg.enabled = matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on");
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
            cfg.configure_base =
                matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on");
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
                let lat = std::env::var("RTK_FIXED_LAT").ok().and_then(|s| s.trim().parse().ok());
                let lon = std::env::var("RTK_FIXED_LON").ok().and_then(|s| s.trim().parse().ok());
                let alt = std::env::var("RTK_FIXED_ALT_M").ok().and_then(|s| s.trim().parse().ok());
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
