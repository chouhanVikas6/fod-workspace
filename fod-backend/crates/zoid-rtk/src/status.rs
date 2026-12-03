use serde::Serialize;
use std::collections::BTreeMap;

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
