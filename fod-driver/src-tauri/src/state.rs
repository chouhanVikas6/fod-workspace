use std::sync::Arc;

use proto_defination::bite::{BiteState, GpsSensorData};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tokio::sync::RwLock;

use crate::config::DriverConfig;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CarTelemetryDto {
    pub id: String,
    pub utc: i64,
    pub lat: f64,
    pub lon: f64,
    pub heading: f64,
    pub vel: f64,
    pub sd: f64,
    pub fix: String,
    pub fps: u32,
    pub timestamp: i64,
    pub base_connected: bool,
}

impl Default for CarTelemetryDto {
    fn default() -> Self {
        Self {
            id: "PRIMARY".to_string(),
            utc: -1,
            lat: 9.954105,
            lon: 76.270029,
            heading: 168.0,
            vel: 0.0,
            sd: 0.04,
            fix: "NO_GPS".to_string(),
            fps: 10,
            timestamp: -1,
            base_connected: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BoundaryPointDto {
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MissionTemplateDto {
    pub id: String,
    pub name: String,
    pub boundary_points: Vec<BoundaryPointDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MissionStateDto {
    pub active: bool,
    pub mission_id: Option<i64>,
    pub display_id: Option<i64>,
    pub scan_status: String,
    pub speed: Option<i32>,
    pub pass: Option<i32>,
    pub templates: Vec<MissionTemplateDto>,
}

impl Default for MissionStateDto {
    fn default() -> Self {
        Self {
            active: false,
            mission_id: None,
            display_id: None,
            scan_status: "STOP".to_string(),
            speed: None,
            pass: None,
            templates: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DriverTelemetryEvent {
    pub connected: bool,
    pub ping_ms: u32,
    pub has_valid_gps: bool,
    pub car_data: CarTelemetryDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DriverSnapshot {
    pub connected: bool,
    pub ping_ms: u32,
    pub has_valid_gps: bool,
    pub car_backend_url: String,
    pub car_data: CarTelemetryDto,
    pub mission: MissionStateDto,
}

impl DriverSnapshot {
    pub fn new(car_backend_url: String) -> Self {
        Self {
            connected: false,
            ping_ms: 0,
            has_valid_gps: false,
            car_backend_url,
            car_data: CarTelemetryDto::default(),
            mission: MissionStateDto::default(),
        }
    }
}

#[derive(Clone)]
pub struct DriverState {
    pub cfg: Arc<DriverConfig>,
    pub snapshot: Arc<RwLock<DriverSnapshot>>,
    app_handle: Arc<RwLock<Option<AppHandle>>>,
}

impl DriverState {
    pub fn new(cfg: DriverConfig) -> Self {
        let snapshot = DriverSnapshot::new(cfg.car_backend_url.clone());
        Self {
            cfg: Arc::new(cfg),
            snapshot: Arc::new(RwLock::new(snapshot)),
            app_handle: Arc::new(RwLock::new(None)),
        }
    }

    pub async fn set_app_handle(&self, handle: AppHandle) {
        let mut guard = self.app_handle.write().await;
        *guard = Some(handle);
    }

    pub async fn emit_event<T: Serialize>(&self, event: &str, payload: &T) {
        let guard = self.app_handle.read().await;
        if let Some(handle) = guard.as_ref() {
            if let Err(err) = handle.emit(event, payload) {
                tracing::debug!(event, error = %err, "Failed to emit Tauri event");
            }
        }
    }
}

pub fn is_valid_gps(lat: f64, lon: f64) -> bool {
    lat.is_finite()
        && lon.is_finite()
        && lat.abs() <= 90.0
        && lon.abs() <= 180.0
        && (lat != 0.0 || lon != 0.0)
}

fn select_gps(bite: &BiteState) -> Option<(&'static str, &GpsSensorData, bool)> {
    if let Some(p) = bite.primary_gps.as_ref() {
        if is_valid_gps(p.lat, p.lon) {
            return Some(("PRIMARY", p, true));
        }
    }
    if let Some(s) = bite.secondary_gps.as_ref() {
        if is_valid_gps(s.lat, s.lon) {
            return Some(("SECONDARY", s, true));
        }
    }
    if let Some(p) = bite.primary_gps.as_ref() {
        return Some(("PRIMARY", p, false));
    }
    if let Some(s) = bite.secondary_gps.as_ref() {
        return Some(("SECONDARY", s, false));
    }
    None
}

pub fn apply_bite_gps(
    snapshot: &mut DriverSnapshot,
    bite: &BiteState,
    ping_ms: u32,
) -> DriverTelemetryEvent {
    let now_ms = if bite.timestamp > 0 {
        bite.timestamp
    } else {
        chrono::Utc::now().timestamp_millis()
    };
    let resolved_ping = if ping_ms > 0 {
        ping_ms
    } else {
        bite.ping_latency_ms.max(0) as u32
    };

    snapshot.connected = true;
    snapshot.ping_ms = resolved_ping;
    snapshot.car_data.base_connected = true;
    snapshot.car_data.timestamp = now_ms;
    snapshot.car_data.utc = now_ms / 1000;

    if let Some((source_id, gps, valid)) = select_gps(bite) {
        snapshot.car_data.id = source_id.to_string();
        snapshot.car_data.fix = if gps.fix.is_empty() {
            if valid {
                "RTK".to_string()
            } else {
                "NO_GPS".to_string()
            }
        } else {
            gps.fix.clone()
        };
        snapshot.car_data.vel = gps.velocity;
        snapshot.car_data.sd = if gps.sd < 0.0 { 0.1 } else { gps.sd };

        if valid {
            snapshot.car_data.lat = gps.lat;
            snapshot.car_data.lon = gps.lon;
            snapshot.car_data.heading = gps.heading;
            snapshot.has_valid_gps = true;
        }
    }

    DriverTelemetryEvent {
        connected: snapshot.connected,
        ping_ms: snapshot.ping_ms,
        has_valid_gps: snapshot.has_valid_gps,
        car_data: snapshot.car_data.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proto_defination::bite::GpsSensorData;

    fn make_bite(primary: Option<GpsSensorData>, secondary: Option<GpsSensorData>) -> BiteState {
        BiteState {
            timestamp: 1_700_000_000_000,
            primary_gps: primary,
            secondary_gps: secondary,
            cameras: Vec::new(),
            pc_nodes: std::collections::HashMap::new(),
            ping_latency_ms: 15,
            connected: true,
            available_devices: vec!["car_01".to_string()],
        }
    }

    #[test]
    fn valid_primary_gps_updates_all_fields() {
        let mut snap = DriverSnapshot::new("http://127.0.0.1:50051".to_string());
        let bite = make_bite(
            Some(GpsSensorData {
                fix: "RTK".to_string(),
                sd: 0.02,
                lat: 28.5109,
                lon: 77.3732,
                heading: 92.5,
                velocity: 24.3,
            }),
            None,
        );

        let evt = apply_bite_gps(&mut snap, &bite, 12);
        assert!(evt.connected);
        assert!(evt.has_valid_gps);
        assert_eq!(evt.ping_ms, 12);
        assert_eq!(evt.car_data.id, "PRIMARY");
        assert!((evt.car_data.lat - 28.5109).abs() < 1e-6);
        assert!((evt.car_data.lon - 77.3732).abs() < 1e-6);
        assert!((evt.car_data.heading - 92.5).abs() < 1e-6);
        assert!((evt.car_data.vel - 24.3).abs() < 1e-6);
        assert_eq!(evt.car_data.fix, "RTK");
        assert!(evt.car_data.base_connected);
    }

    #[test]
    fn no_gps_zero_coords_preserves_last_valid_position() {
        let mut snap = DriverSnapshot::new("http://127.0.0.1:50051".to_string());
        let valid_bite = make_bite(
            Some(GpsSensorData {
                fix: "RTK".to_string(),
                sd: 0.03,
                lat: 9.9512,
                lon: 76.2710,
                heading: 170.0,
                velocity: 26.0,
            }),
            None,
        );
        apply_bite_gps(&mut snap, &valid_bite, 10);

        let lost_bite = make_bite(
            Some(GpsSensorData {
                fix: "NO_GPS".to_string(),
                sd: -1.0,
                lat: 0.0,
                lon: 0.0,
                heading: 0.0,
                velocity: 0.0,
            }),
            None,
        );
        let evt = apply_bite_gps(&mut snap, &lost_bite, 20);
        assert!(evt.has_valid_gps);
        assert!((evt.car_data.lat - 9.9512).abs() < 1e-6);
        assert!((evt.car_data.lon - 76.2710).abs() < 1e-6);
        assert!((evt.car_data.heading - 170.0).abs() < 1e-6);
        assert_eq!(evt.car_data.fix, "NO_GPS");
        assert!((evt.car_data.vel - 0.0).abs() < 1e-6);
    }

    #[test]
    fn falls_back_to_secondary_gps_when_primary_is_zero() {
        let mut snap = DriverSnapshot::new("http://127.0.0.1:50051".to_string());
        let bite = make_bite(
            Some(GpsSensorData {
                fix: "NO_GPS".to_string(),
                sd: -1.0,
                lat: 0.0,
                lon: 0.0,
                heading: 0.0,
                velocity: 0.0,
            }),
            Some(GpsSensorData {
                fix: "GPS".to_string(),
                sd: 0.4,
                lat: 28.5111,
                lon: 77.3735,
                heading: 45.0,
                velocity: 18.0,
            }),
        );

        let evt = apply_bite_gps(&mut snap, &bite, 0);
        assert!(evt.has_valid_gps);
        assert_eq!(evt.car_data.id, "SECONDARY");
        assert_eq!(evt.car_data.fix, "GPS");
        assert_eq!(evt.ping_ms, 15);
        assert!((evt.car_data.lat - 28.5111).abs() < 1e-6);
        assert!((evt.car_data.lon - 77.3735).abs() < 1e-6);
        assert!((evt.car_data.vel - 18.0).abs() < 1e-6);
    }
}
