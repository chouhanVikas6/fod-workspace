use crate::protocol::NavPvtInfo;
use serde::Serialize;
use std::collections::BTreeMap;

/// Normalized GNSS fix quality shared by both Base and Rover consumers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FixQuality {
    NoFix,
    Gps,
    RtkFloat,
    RtkFixed,
}

impl FixQuality {
    /// Map to the string taxonomy used by `zoid.bite.GpsSensorData.fix` (`"RTK"`, `"GPS"`, `"NO_GPS"`).
    pub fn as_bite_str(self) -> &'static str {
        match self {
            FixQuality::RtkFixed | FixQuality::RtkFloat => "RTK",
            FixQuality::Gps => "GPS",
            FixQuality::NoFix => "NO_GPS",
        }
    }
}

/// Pure domain GNSS fix emitted by a rover receiver (decoupled from gRPC/BITE protos).
#[derive(Debug, Clone, Copy, Serialize)]
pub struct GnssFix {
    pub fix_quality: FixQuality,
    pub fix_type: u8,
    pub num_sv: u8,
    pub lat_deg: f64,
    pub lon_deg: f64,
    pub height_m: f64,
    pub h_acc_m: f64,
    pub speed_mps: f64,
    pub heading_deg: f64,
    pub timestamp_ms: i64,
}

impl From<&NavPvtInfo> for GnssFix {
    fn from(pvt: &NavPvtInfo) -> Self {
        let fix_quality = if !pvt.gnss_fix_ok || pvt.fix_type < 2 {
            FixQuality::NoFix
        } else {
            match pvt.carr_soln {
                2 => FixQuality::RtkFixed,
                1 => FixQuality::RtkFloat,
                _ => FixQuality::Gps,
            }
        };

        Self {
            fix_quality,
            fix_type: pvt.fix_type,
            num_sv: pvt.num_sv,
            lat_deg: pvt.lat_deg,
            lon_deg: pvt.lon_deg,
            height_m: pvt.height_m,
            h_acc_m: pvt.h_acc_m,
            speed_mps: pvt.ground_speed_mps,
            heading_deg: pvt.heading_deg,
            timestamp_ms: chrono::Utc::now().timestamp_millis(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RtkBaseState {
    Disconnected,
    Connecting,
    Configuring,
    SurveyIn,
    Streaming,
    Error(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct RtkBaseStatus {
    pub state: RtkBaseState,
    pub port: Option<String>,
    pub baud: u32,
    pub hardware: Option<String>,
    pub firmware: Option<String>,
    pub fix_type: u8,
    pub num_sv: u8,
    pub lat_deg: Option<f64>,
    pub lon_deg: Option<f64>,
    pub height_m: Option<f64>,
    pub svin_active: bool,
    pub svin_valid: bool,
    pub svin_dur_s: u32,
    pub svin_mean_acc_m: f64,
    pub rtcm_frames_total: u64,
    pub rtcm_bytes_total: u64,
    pub rtcm_msg_counts: BTreeMap<u16, u64>,
    pub last_rtcm_unix_ms: Option<i64>,
    pub connected_clients: usize,
    pub updated_at_unix_ms: i64,
}

impl Default for RtkBaseStatus {
    fn default() -> Self {
        Self {
            state: RtkBaseState::Disconnected,
            port: None,
            baud: 0,
            hardware: None,
            firmware: None,
            fix_type: 0,
            num_sv: 0,
            lat_deg: None,
            lon_deg: None,
            height_m: None,
            svin_active: false,
            svin_valid: false,
            svin_dur_s: 0,
            svin_mean_acc_m: 0.0,
            rtcm_frames_total: 0,
            rtcm_bytes_total: 0,
            rtcm_msg_counts: BTreeMap::new(),
            last_rtcm_unix_ms: None,
            connected_clients: 0,
            updated_at_unix_ms: chrono::Utc::now().timestamp_millis(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RtkRoverState {
    Disconnected,
    Connecting,
    Configuring,
    Running,
    Error(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct RtkRoverStatus {
    pub state: RtkRoverState,
    pub port: Option<String>,
    pub baud: u32,
    pub hardware: Option<String>,
    pub firmware: Option<String>,
    pub latest_fix: Option<GnssFix>,
    pub ntrip_connected: bool,
    pub rtcm_frames_forwarded: u64,
    pub rtcm_bytes_forwarded: u64,
    pub updated_at_unix_ms: i64,
}

impl Default for RtkRoverStatus {
    fn default() -> Self {
        Self {
            state: RtkRoverState::Disconnected,
            port: None,
            baud: 0,
            hardware: None,
            firmware: None,
            latest_fix: None,
            ntrip_connected: false,
            rtcm_frames_forwarded: 0,
            rtcm_bytes_forwarded: 0,
            updated_at_unix_ms: chrono::Utc::now().timestamp_millis(),
        }
    }
}
