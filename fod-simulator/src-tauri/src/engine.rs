use crate::geo_engine::{GeoEngine, VehiclePosition};
use crate::grpc_client::{CumulativeCounters, DeviceConnection, GrpcClientManager};
use crate::image_feeder::ImageFeeder;
use crate::models::{
    default_cameras, device_identity, CameraConfig, CommandLogEntry, CompiledRoutePreview,
    CoverageSimConfig, CoverageSimTelemetry, CustomPayloadConfig, DeviceStreamStatus,
    GeneratedCameraFootprint, HealthConfig, LocationConfig, LoopMode, RandomizationConfig,
    SimulatorConfig, SimulatorTelemetry,
};
use crate::ublox_bus::{GpsBusRole, LiveVehicleFix, UbloxBusManager};
use futures::future::{join_all, try_join_all};
use proto_defination::ingest::{
    telemetry_frame::Kind, CameraCoveragePolygon, CameraHealth, CameraHealthBatch, CarData,
    CoveragePolygonBatch, Detection, DetectionBatch, GeoCoord, GpsFix, IngestStatus, PcHealth,
    TelemetryFrame,
};
use proto_defination::mission_control::mission_control_service_client::MissionControlServiceClient;
use proto_defination::mission_control::{MissionEvent, MissionSubscriptionRequest};
use rand::distributions::WeightedIndex;
use rand::prelude::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::sync::{Mutex, RwLock};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct SimPathState {
    pub distance_m: f64,
    pub sim_time_secs: f64,
    pub direction_forward: bool,
    pub lap_count: u32,
    pub completed: bool,
}

impl Default for SimPathState {
    fn default() -> Self {
        Self {
            distance_m: 0.0,
            sim_time_secs: 0.0,
            direction_forward: true,
            lap_count: 0,
            completed: false,
        }
    }
}

pub fn resolve_local_tiles_dir() -> Option<PathBuf> {
    if let Ok(env_dir) = std::env::var("FOD_TILES_DIR") {
        let p = PathBuf::from(env_dir);
        if p.is_dir() {
            return Some(p);
        }
    }

    let mut candidates = vec![
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fod-desktop-tauri/public/satellite"),
        PathBuf::from("../fod-desktop-tauri/public/satellite"),
        PathBuf::from("../../fod-desktop-tauri/public/satellite"),
    ];

    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.join("satellite"));
        }
    }

    candidates.into_iter().find(|p| p.is_dir())
}

async fn resolve_cached_geo(
    loc_arc: &Arc<RwLock<LocationConfig>>,
    version_arc: &Arc<AtomicU64>,
    cached_arc: &Arc<RwLock<(u64, Arc<GeoEngine>)>>,
) -> Arc<GeoEngine> {
    let target_ver = version_arc.load(Ordering::SeqCst);
    {
        let guard = cached_arc.read().await;
        if guard.0 == target_ver {
            return Arc::clone(&guard.1);
        }
    }

    let loc_cfg = loc_arc.read().await.clone();
    let fresh = Arc::new(GeoEngine::new(&loc_cfg));
    let mut guard = cached_arc.write().await;
    if guard.0 != target_ver {
        *guard = (target_ver, Arc::clone(&fresh));
        fresh
    } else {
        Arc::clone(&guard.1)
    }
}

fn advance_path_state(ps: &mut SimPathState, geo: &GeoEngine, dt: f64) -> VehiclePosition {
    let total = geo.total_length_m();
    if ps.completed || dt <= 0.0 || total <= 1e-3 {
        let mut pos = geo.sample_at_distance(ps.distance_m, ps.sim_time_secs, ps.direction_forward);
        if ps.completed {
            pos.speed_kmh = 0.0;
        }
        return pos;
    }

    let cur_pos = geo.sample_at_distance(ps.distance_m, ps.sim_time_secs, ps.direction_forward);
    let speed_ms = (cur_pos.speed_kmh * 1000.0) / 3600.0;
    let delta = speed_ms * dt;
    ps.sim_time_secs += dt;

    match geo.loop_mode {
        LoopMode::Loop => {
            let next = ps.distance_m + delta;
            if next >= total {
                ps.lap_count = ps.lap_count.saturating_add((next / total).floor() as u32);
                ps.distance_m = next % total;
            } else {
                ps.distance_m = next;
            }
            ps.direction_forward = true;
        }
        LoopMode::PingPong => {
            let mut rem = delta;
            while rem > 1e-6 {
                if ps.direction_forward {
                    let space = (total - ps.distance_m).max(0.0);
                    if rem >= space {
                        ps.distance_m = total;
                        ps.direction_forward = false;
                        rem -= space;
                    } else {
                        ps.distance_m += rem;
                        rem = 0.0;
                    }
                } else {
                    let space = ps.distance_m.max(0.0);
                    if rem >= space {
                        ps.distance_m = 0.0;
                        ps.direction_forward = true;
                        ps.lap_count = ps.lap_count.saturating_add(1);
                        rem -= space;
                    } else {
                        ps.distance_m -= rem;
                        rem = 0.0;
                    }
                }
            }
        }
        LoopMode::Once => {
            let next = ps.distance_m + delta;
            if next >= total {
                ps.distance_m = total;
                ps.completed = true;
            } else {
                ps.distance_m = next;
            }
            ps.direction_forward = true;
        }
    }

    let mut next_pos = geo.sample_at_distance(ps.distance_m, ps.sim_time_secs, ps.direction_forward);
    if ps.completed {
        next_pos.speed_kmh = 0.0;
    }
    next_pos
}

pub struct SimulatorEngine {
    app_handle: AppHandle,
    pub config: Arc<RwLock<SimulatorConfig>>,
    pub cameras: Arc<RwLock<Vec<CameraConfig>>>,
    pub location_config: Arc<RwLock<LocationConfig>>,
    pub health_config: Arc<RwLock<HealthConfig>>,
    pub random_config: Arc<RwLock<RandomizationConfig>>,
    pub custom_config: Arc<RwLock<CustomPayloadConfig>>,
    pub coverage_config: Arc<RwLock<CoverageSimConfig>>,
    pub coverage_telemetry: Arc<RwLock<CoverageSimTelemetry>>,
    pub ublox_bus: Arc<UbloxBusManager>,
    pub image_feeder: ImageFeeder,
    pub command_logs: Arc<RwLock<Vec<CommandLogEntry>>>,

    path_state: Arc<RwLock<SimPathState>>,
    location_version: Arc<AtomicU64>,
    cached_geo: Arc<RwLock<(u64, Arc<GeoEngine>)>>,

    running: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    total_sent: Arc<AtomicU64>,
    next_device_cursor: Arc<AtomicU64>,
    coverage_batch_seq: Arc<AtomicU64>,
    coverage_channel: Arc<Mutex<Option<(String, tonic::transport::Channel)>>>,
    cumulative: CumulativeCounters,
    grpc_connections: Arc<Mutex<Vec<DeviceConnection>>>,
}

async fn ensure_device_connections(
    connections_lock: &Arc<Mutex<Vec<DeviceConnection>>>,
    endpoint: &str,
    base_sysid: &str,
    desired_count: usize,
    cumulative: &CumulativeCounters,
) -> Result<Vec<DeviceConnection>, String> {
    let target = desired_count.clamp(1, 32);
    let existing = {
        let guard = connections_lock.lock().await;
        guard.clone()
    };

    let mut slots: Vec<Option<DeviceConnection>> = vec![None; target];
    let mut missing = Vec::new();

    for idx in 0..target {
        let (expected_id, expected_node) = device_identity(base_sysid, idx, target);
        if let Some(conn) = existing
            .iter()
            .find(|c| c.device_index == idx && c.device_id == expected_id && c.handle.is_connected())
        {
            slots[idx] = Some(conn.clone());
        } else {
            missing.push((idx, expected_id, expected_node));
        }
    }

    if !missing.is_empty() {
        let futs = missing.into_iter().map(|(idx, dev_id, node_name)| {
            let ep = endpoint.to_string();
            let cum = cumulative.clone();
            async move {
                let handle = GrpcClientManager::start_streams(&ep, Some(cum)).await?;
                Ok::<DeviceConnection, String>(DeviceConnection {
                    device_index: idx,
                    device_id: dev_id,
                    node_name,
                    handle,
                })
            }
        });
        let newly_connected = try_join_all(futs).await?;
        for conn in newly_connected {
            let idx = conn.device_index;
            slots[idx] = Some(conn);
        }
    }

    let final_conns: Vec<DeviceConnection> = slots.into_iter().flatten().collect();
    *connections_lock.lock().await = final_conns.clone();
    Ok(final_conns)
}

fn build_device_statuses(connections: &[DeviceConnection]) -> Vec<DeviceStreamStatus> {
    connections
        .iter()
        .map(|c| DeviceStreamStatus {
            device_id: c.device_id.clone(),
            node_name: c.node_name.clone(),
            connected: c.handle.is_connected(),
            sent: c.handle.sent_count.load(Ordering::Relaxed),
            accepted: c.handle.accepted_count.load(Ordering::Relaxed),
            rejected: c.handle.rejected_count.load(Ordering::Relaxed),
            duplicate: c.handle.duplicate_count.load(Ordering::Relaxed),
        })
        .collect()
}

async fn send_telemetry_to_devices(
    connections: &[DeviceConnection],
    h_cfg: &HealthConfig,
    car_pos: &VehiclePosition,
    cam_health_list: Vec<CameraHealth>,
    include_car_gps: bool,
) {
    let now = chrono::Utc::now().timestamp_millis();
    let futs = connections.iter().enumerate().map(|(pos, dev)| {
        let h_cfg = h_cfg.clone();
        let cam_list = if pos == 0 {
            Some(cam_health_list.clone())
        } else {
            None
        };
        let car_data = if pos == 0 && include_car_gps {
            Some(CarData {
                primary: Some(GpsFix {
                    fix: h_cfg.gnss_fix.clone(),
                    sd: h_cfg.gnss_sd,
                    lat: car_pos.lat,
                    lon: car_pos.lon,
                    heading: car_pos.heading_deg,
                }),
                secondary: Some(GpsFix {
                    fix: h_cfg.gnss_fix.clone(),
                    sd: h_cfg.gnss_sd,
                    lat: car_pos.lat,
                    lon: car_pos.lon,
                    heading: car_pos.heading_deg,
                }),
                velocity: car_pos.speed_kmh,
            })
        } else {
            None
        };

        async move {
            if let Some(cd) = car_data {
                let _ = dev
                    .handle
                    .send_telemetry(TelemetryFrame {
                        sampled_at_ms: now,
                        kind: Some(Kind::Car(cd)),
                    })
                    .await;
            }
            if let Some(cams) = cam_list {
                let _ = dev
                    .handle
                    .send_telemetry(TelemetryFrame {
                        sampled_at_ms: now,
                        kind: Some(Kind::Cameras(CameraHealthBatch { cameras: cams })),
                    })
                    .await;
            }
            let pc_health = PcHealth {
                node: dev.node_name.clone(),
                cpu_pct: h_cfg.cpu_pct,
                mem_pct: h_cfg.mem_pct,
                disk_pct: h_cfg.disk_pct,
                temp_c: h_cfg.temp_c,
            };
            let _ = dev
                .handle
                .send_telemetry(TelemetryFrame {
                    sampled_at_ms: now,
                    kind: Some(Kind::Pc(pc_health)),
                })
                .await;
        }
    });

    join_all(futs).await;
}

pub fn make_camera_health_list(cams: &[CameraConfig]) -> Vec<CameraHealth> {
    let now = chrono::Utc::now().timestamp_millis();
    cams.iter()
        .map(|c| {
            let is_active = c.enabled && c.connected;
            let is_paused = c.paused || !c.enabled;
            let fps = if is_active && !is_paused { c.intr_fps } else { 0.0 };
            let vg = if is_active && !is_paused { c.vg_fps } else { 0.0 };
            let ms = if is_active && !is_paused { c.ms_fps } else { 0.0 };
            CameraHealth {
                cam_id: c.cam_id.clone(),
                connected: is_active,
                intr_fps: fps,
                paused: is_paused,
                vg_fps: vg,
                ms_fps: ms,
                timestamp: now,
            }
        })
        .collect()
}

impl SimulatorEngine {
    pub fn new(app_handle: AppHandle) -> Self {
        let default_loc = LocationConfig::default();
        let initial_geo = Arc::new(GeoEngine::new(&default_loc));
        let initial_pos = initial_geo.sample_at_distance(0.0, 0.0, true);
        let ublox_bus = Arc::new(UbloxBusManager::new());
        ublox_bus.update_live_vehicle(LiveVehicleFix {
            lat: initial_pos.lat,
            lon: initial_pos.lon,
            alt_m: 12.5,
            heading_deg: initial_pos.heading_deg,
            speed_kmh: initial_pos.speed_kmh,
        });
        Self {
            app_handle,
            config: Arc::new(RwLock::new(SimulatorConfig::default())),
            cameras: Arc::new(RwLock::new(default_cameras())),
            location_config: Arc::new(RwLock::new(default_loc)),
            health_config: Arc::new(RwLock::new(HealthConfig::default())),
            random_config: Arc::new(RwLock::new(RandomizationConfig::default())),
            custom_config: Arc::new(RwLock::new(CustomPayloadConfig::default())),
            coverage_config: Arc::new(RwLock::new(CoverageSimConfig::default())),
            coverage_telemetry: Arc::new(RwLock::new(CoverageSimTelemetry::default())),
            ublox_bus,
            image_feeder: ImageFeeder::new(),
            command_logs: Arc::new(RwLock::new(Vec::new())),
            path_state: Arc::new(RwLock::new(SimPathState::default())),
            location_version: Arc::new(AtomicU64::new(0)),
            cached_geo: Arc::new(RwLock::new((0, initial_geo))),
            running: Arc::new(AtomicBool::new(false)),
            paused: Arc::new(AtomicBool::new(false)),
            total_sent: Arc::new(AtomicU64::new(0)),
            next_device_cursor: Arc::new(AtomicU64::new(0)),
            coverage_batch_seq: Arc::new(AtomicU64::new(1)),
            coverage_channel: Arc::new(Mutex::new(None)),
            cumulative: CumulativeCounters {
                accepted: Arc::new(AtomicU64::new(0)),
                rejected: Arc::new(AtomicU64::new(0)),
                duplicate: Arc::new(AtomicU64::new(0)),
            },
            grpc_connections: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub async fn get_geo_engine(&self) -> Arc<GeoEngine> {
        resolve_cached_geo(&self.location_config, &self.location_version, &self.cached_geo).await
    }

    pub async fn notify_location_updated(&self) -> CompiledRoutePreview {
        let new_ver = self.location_version.fetch_add(1, Ordering::SeqCst) + 1;
        let loc_cfg = self.location_config.read().await.clone();
        let fresh = Arc::new(GeoEngine::new(&loc_cfg));
        {
            let mut guard = self.cached_geo.write().await;
            *guard = (new_ver, Arc::clone(&fresh));
        }

        let new_total = fresh.total_length_m();
        {
            let mut ps = self.path_state.write().await;
            ps.distance_m = ps.distance_m.clamp(0.0, new_total);
            if ps.distance_m < new_total || fresh.loop_mode != LoopMode::Once {
                ps.completed = false;
            }
        }

        fresh.compiled_preview()
    }

    pub async fn reset_vehicle_position(&self) {
        {
            let mut ps = self.path_state.write().await;
            *ps = SimPathState::default();
        }
        self.send_immediate_telemetry().await;
    }

    pub async fn set_vehicle_progress(&self, progress_pct: f64) {
        let geo = self.get_geo_engine().await;
        let total = geo.total_length_m();
        let clamped_pct = progress_pct.clamp(0.0, 100.0);
        {
            let mut ps = self.path_state.write().await;
            ps.distance_m = (clamped_pct / 100.0) * total;
            ps.direction_forward = true;
            ps.completed = geo.loop_mode == LoopMode::Once && clamped_pct >= 99.99;
        }
        self.send_immediate_telemetry().await;
    }

    pub async fn current_vehicle_position(&self) -> (VehiclePosition, u32) {
        let geo = self.get_geo_engine().await;
        let ps = self.path_state.read().await.clone();
        let mut pos = geo.sample_at_distance(ps.distance_m, ps.sim_time_secs, ps.direction_forward);
        if ps.completed {
            pos.speed_kmh = 0.0;
        }
        (pos, ps.lap_count)
    }

    pub async fn start(&self) -> Result<(), String> {
        if self.running.load(Ordering::SeqCst) {
            self.paused.store(false, Ordering::SeqCst);
            return Ok(());
        }

        let cfg = self.config.read().await.clone();
        ensure_device_connections(
            &self.grpc_connections,
            &cfg.grpc_endpoint,
            &cfg.sysid,
            cfg.device_count,
            &self.cumulative,
        )
        .await?;

        self.running.store(true, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);

        let running_flag = self.running.clone();
        let paused_flag = self.paused.clone();
        let config_arc = self.config.clone();
        let cameras_arc = self.cameras.clone();
        let loc_arc = self.location_config.clone();
        let path_state_arc = self.path_state.clone();
        let loc_version_arc = self.location_version.clone();
        let cached_geo_arc = self.cached_geo.clone();
        let health_arc = self.health_config.clone();
        let rand_arc = self.random_config.clone();
        let custom_arc = self.custom_config.clone();
        let cov_cfg_arc = self.coverage_config.clone();
        let cov_tel_arc = self.coverage_telemetry.clone();
        let cov_seq_arc = self.coverage_batch_seq.clone();
        let cov_ch_arc = self.coverage_channel.clone();
        let feeder = self.image_feeder.clone();
        let grpc_lock = self.grpc_connections.clone();
        let total_sent_counter = self.total_sent.clone();
        let device_cursor = self.next_device_cursor.clone();
        let cumulative = self.cumulative.clone();
        let ublox_bus_arc = self.ublox_bus.clone();
        let app = self.app_handle.clone();

        tauri::async_runtime::spawn(async move {
            let start_time = Instant::now();
            let mut last_step_instant = Instant::now();
            let mut last_grpc_telemetry_tick = Instant::now();
            let mut last_ui_telemetry_tick = Instant::now();
            let mut last_coverage_tick = Instant::now();
            let mut last_coverage_emit = Instant::now();
            let mut rate_epoch = Instant::now();
            let mut epoch_dispatched: u64 = 0;
            let mut last_target_rate: f64 = -1.0;

            while running_flag.load(Ordering::SeqCst) {
                let is_paused = paused_flag.load(Ordering::SeqCst);

                let cfg = config_arc.read().await.clone();
                let geo_engine = resolve_cached_geo(&loc_arc, &loc_version_arc, &cached_geo_arc).await;

                // Check quota limit
                if let Some(target) = cfg.total_target_count {
                    if total_sent_counter.load(Ordering::Relaxed) >= target {
                        running_flag.store(false, Ordering::SeqCst);
                        let _ = app.emit("simulator-quota-reached", target);
                        break;
                    }
                }

                let hz = cfg.throughput_hz.clamp(0.1, 2000.0);
                let batch_size = cfg.batch_size.clamp(1, 100);
                let target_rate = hz * (batch_size as f64);

                if is_paused || (target_rate - last_target_rate).abs() > 0.01 {
                    rate_epoch = Instant::now();
                    epoch_dispatched = 0;
                    last_target_rate = target_rate;
                }

                let raw_dt = last_step_instant.elapsed().as_secs_f64().min(0.25);
                last_step_instant = Instant::now();
                let dt = if is_paused { 0.0 } else { raw_dt };

                let (car_pos, lap_count) = {
                    let mut ps = path_state_arc.write().await;
                    let pos = advance_path_state(&mut ps, &geo_engine, dt);
                    (pos, ps.lap_count)
                };

                ublox_bus_arc.update_live_vehicle(LiveVehicleFix {
                    lat: car_pos.lat,
                    lon: car_pos.lon,
                    alt_m: 12.5,
                    heading_deg: car_pos.heading_deg,
                    speed_kmh: car_pos.speed_kmh,
                });

                // Collect active cameras
                let active_cameras: Vec<CameraConfig> = {
                    let cams = cameras_arc.read().await;
                    cams.iter()
                        .filter(|c| c.enabled && c.connected && !c.paused)
                        .cloned()
                        .collect()
                };

                let rand_cfg = rand_arc.read().await.clone();
                let custom_cfg = custom_arc.read().await.clone();

                if !is_paused && !active_cameras.is_empty() {
                    let epoch_elapsed = rate_epoch.elapsed().as_secs_f64();
                    let expected_batches = (epoch_elapsed * hz).floor() as u64 + 1;
                    let expected_detections = expected_batches.saturating_mul(batch_size as u64);
                    let mut to_send = expected_detections.saturating_sub(epoch_dispatched) as usize;

                    if let Some(target) = cfg.total_target_count {
                        let current_sent = total_sent_counter.load(Ordering::Relaxed);
                        let remaining = target.saturating_sub(current_sent) as usize;
                        to_send = to_send.min(remaining);
                    }

                    // Cap catch-up burst per tick to avoid huge single allocations if paused/lagged
                    let max_per_tick = (target_rate as usize).clamp(batch_size, 1800);
                    to_send = to_send.min(max_per_tick);

                    if to_send > 0 {
                        if let Ok(connections) = ensure_device_connections(
                            &grpc_lock,
                            &cfg.grpc_endpoint,
                            &cfg.sysid,
                            cfg.device_count,
                            &cumulative,
                        )
                        .await
                        {
                            let num_devices = connections.len();
                            if num_devices > 0 {
                                let chunk_limit = batch_size.max(50);
                                let base_sent = total_sent_counter.load(Ordering::Relaxed) as usize;
                                let start_cursor =
                                    device_cursor.fetch_add(to_send as u64, Ordering::Relaxed)
                                        as usize;

                                let mut per_device_dets: Vec<Vec<Detection>> =
                                    (0..num_devices).map(|_| Vec::new()).collect();

                                {
                                    let mut rng = rand::thread_rng();
                                    let weights = [
                                        rand_cfg.weight_metallic.max(1.0),
                                        rand_cfg.weight_non_metallic.max(1.0),
                                        rand_cfg.weight_organic.max(1.0),
                                        rand_cfg.weight_rock.max(1.0),
                                    ];
                                    let dist = WeightedIndex::new(&weights).unwrap_or_else(|_| {
                                        WeightedIndex::new([1.0, 1.0, 1.0, 1.0]).unwrap()
                                    });
                                    let class_names =
                                        ["Metallic", "Non-Metallic", "Organic", "Rocks/Asphalt"];
                                    let captured_at_ms = chrono::Utc::now().timestamp_millis();

                                    for offset in 0..to_send {
                                        let dev_idx = (start_cursor + offset) % num_devices;
                                        let dev_id = &connections[dev_idx].device_id;
                                        let cam = active_cameras.choose(&mut rng).unwrap();
                                        let class_name = if let Some(ref c) = custom_cfg.custom_class
                                        {
                                            c.clone()
                                        } else {
                                            class_names[dist.sample(&mut rng)].to_string()
                                        };

                                        let size = rng
                                            .gen_range(rand_cfg.min_size_cm..=rand_cfg.max_size_cm);
                                        let confidence = rng.gen_range(
                                            rand_cfg.min_confidence..=rand_cfg.max_confidence,
                                        );

                                        let (det_lat, det_lon) = if custom_cfg.force_invalid_coords
                                        {
                                            (-1.0, -1.0)
                                        } else {
                                            let forward_jitter = rng.gen_range(-1.0..=4.0);
                                            let (cand_lat, cand_lon) = GeoEngine::offset_coordinate(
                                                car_pos.lat,
                                                car_pos.lon,
                                                car_pos.heading_deg,
                                                cam.lateral_offset_m,
                                                forward_jitter,
                                            );
                                            if geo_engine.is_inside_boundary(cand_lat, cand_lon) {
                                                (cand_lat, cand_lon)
                                            } else {
                                                geo_engine.clamp_to_boundary(
                                                    cand_lat,
                                                    cand_lon,
                                                    car_pos.lat,
                                                    car_pos.lon,
                                                )
                                            }
                                        };

                                        let sample_idx = base_sent + offset;
                                        let (crop_jpeg, _sha) = feeder
                                            .get_sample_frame(sample_idx, custom_cfg.corrupt_image);

                                        let uid = if let Some(ref dup) = custom_cfg.duplicate_uuid {
                                            dup.clone()
                                        } else {
                                            Uuid::new_v4().to_string()
                                        };

                                        per_device_dets[dev_idx].push(Detection {
                                            uid,
                                            cam_id: cam.cam_id.clone(),
                                            lat: det_lat,
                                            lon: det_lon,
                                            sd: 0.015,
                                            confidence,
                                            class_name,
                                            velocity: car_pos.speed_kmh,
                                            size,
                                            captured_at_ms,
                                            crop_jpeg,
                                            sysid: dev_id.clone(),
                                        });
                                    }
                                }

                                let send_futs = connections
                                    .into_iter()
                                    .zip(per_device_dets.into_iter())
                                    .filter(|(_, dets)| !dets.is_empty())
                                    .map(|(dev, dets)| async move {
                                        let mut sent_for_dev = 0u64;
                                        for chunk in dets.chunks(chunk_limit) {
                                            let count = chunk.len() as u64;
                                            let batch = DetectionBatch {
                                                producer_id: dev.device_id.clone(),
                                                batch_seq: dev.handle.next_batch_seq(),
                                                detections: chunk.to_vec(),
                                            };
                                            if dev.handle.send_detection_batch(batch).await.is_ok()
                                            {
                                                sent_for_dev += count;
                                            } else {
                                                break;
                                            }
                                        }
                                        sent_for_dev
                                    });

                                let results = join_all(send_futs).await;
                                let total_dispatched: u64 = results.into_iter().sum();
                                total_sent_counter.fetch_add(total_dispatched, Ordering::Relaxed);
                                epoch_dispatched += total_dispatched;
                            }
                        }
                    }
                }

                // Per-camera geopolygon coverage stream to Car backend
                let cov_cfg = cov_cfg_arc.read().await.clone();
                if cov_cfg.enabled && !is_paused {
                    let cov_interval = Duration::from_secs_f64(1.0 / cov_cfg.capture_hz.clamp(0.5, 10.0));
                    if last_coverage_tick.elapsed() >= cov_interval {
                        last_coverage_tick = Instant::now();
                        let cams_snapshot = cameras_arc.read().await.clone();
                        let seq = cov_seq_arc.fetch_add(1, Ordering::Relaxed);
                        let tel = dispatch_coverage_frame(
                            &cov_ch_arc,
                            &cfg.grpc_endpoint,
                            &cfg.sysid,
                            cfg.mission_id,
                            &car_pos,
                            &cams_snapshot,
                            &cov_cfg,
                            seq,
                            &cov_tel_arc,
                        )
                        .await;
                        if last_coverage_emit.elapsed() >= Duration::from_millis(500) {
                            last_coverage_emit = Instant::now();
                            let _ = app.emit("simulator-coverage-telemetry", tel);
                        }
                    }
                }

                // 1 Hz gRPC Telemetry broadcast to backend
                if last_grpc_telemetry_tick.elapsed() >= Duration::from_secs(1) {
                    last_grpc_telemetry_tick = Instant::now();

                    let h_cfg = health_arc.read().await.clone();
                    let cam_health_list: Vec<CameraHealth> = {
                        let cams = cameras_arc.read().await;
                        make_camera_health_list(&cams)
                    };

                    if let Ok(connections) = ensure_device_connections(
                        &grpc_lock,
                        &cfg.grpc_endpoint,
                        &cfg.sysid,
                        cfg.device_count,
                        &cumulative,
                    )
                    .await
                    {
                        let bus_cfg = ublox_bus_arc.config.read().await;
                        let include_car_gps = !(bus_cfg.enabled
                            && bus_cfg.disable_grpc_car_telemetry
                            && matches!(bus_cfg.role, GpsBusRole::Rover | GpsBusRole::Both));
                        drop(bus_cfg);
                        send_telemetry_to_devices(
                            &connections,
                            &h_cfg,
                            &car_pos,
                            cam_health_list,
                            include_car_gps,
                        )
                        .await;
                    }
                }

                // 5 Hz UI Telemetry broadcast for smooth map vehicle gliding
                if last_ui_telemetry_tick.elapsed() >= Duration::from_millis(200) {
                    last_ui_telemetry_tick = Instant::now();

                    let current_conns = {
                        let guard = grpc_lock.lock().await;
                        guard.clone()
                    };
                    let devices = build_device_statuses(&current_conns);
                    let connected_devices = devices.iter().filter(|d| d.connected).count();

                    let status_str = if !running_flag.load(Ordering::SeqCst) {
                        "Idle".to_string()
                    } else if is_paused {
                        "Paused".to_string()
                    } else {
                        "Streaming".to_string()
                    };

                    let telemetry_ui = SimulatorTelemetry {
                        running: running_flag.load(Ordering::SeqCst),
                        paused: is_paused,
                        total_sent: total_sent_counter.load(Ordering::Relaxed),
                        total_accepted: cumulative.accepted.load(Ordering::Relaxed),
                        total_rejected: cumulative.rejected.load(Ordering::Relaxed),
                        total_duplicate: cumulative.duplicate.load(Ordering::Relaxed),
                        current_hz: hz,
                        current_lat: car_pos.lat,
                        current_lon: car_pos.lon,
                        current_heading: car_pos.heading_deg,
                        current_speed_kmh: car_pos.speed_kmh,
                        active_camera_count: active_cameras.len(),
                        last_status: status_str,
                        uptime_secs: start_time.elapsed().as_secs(),
                        connected_devices,
                        devices,
                        active_path_index: car_pos.active_path_index,
                        active_path_name: car_pos.active_path_name.clone(),
                        route_progress_pct: car_pos.route_progress_pct,
                        route_distance_m: car_pos.route_distance_m,
                        total_route_length_m: car_pos.total_route_length_m,
                        lap_count,
                    };

                    let _ = app.emit("simulator-telemetry", telemetry_ui);
                }

                let sleep_micros = ((1_000_000.0 / hz) as u64).clamp(2_000, 50_000);
                tokio::time::sleep(Duration::from_micros(sleep_micros)).await;
            }
        });

        Ok(())
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
    }

    pub async fn disconnect_all(&self) {
        self.grpc_connections.lock().await.clear();
    }

    pub async fn emit_current_telemetry(&self) {
        let running = self.running.load(Ordering::SeqCst);
        let paused = self.paused.load(Ordering::SeqCst);
        let total_sent = self.total_sent.load(Ordering::Relaxed);
        let hz = self.config.read().await.throughput_hz;
        let cams = self.cameras.read().await;
        let active_count = cams.iter().filter(|c| c.enabled && c.connected && !c.paused).count();

        let current_conns = {
            let guard = self.grpc_connections.lock().await;
            guard.clone()
        };
        let devices = build_device_statuses(&current_conns);
        let connected_devices = devices.iter().filter(|d| d.connected).count();

        let last_status = if !running {
            "Idle".to_string()
        } else if paused {
            "Paused".to_string()
        } else {
            "Streaming".to_string()
        };

        let (car_pos, lap_count) = self.current_vehicle_position().await;

        let telemetry_ui = SimulatorTelemetry {
            running,
            paused,
            total_sent,
            total_accepted: self.cumulative.accepted.load(Ordering::Relaxed),
            total_rejected: self.cumulative.rejected.load(Ordering::Relaxed),
            total_duplicate: self.cumulative.duplicate.load(Ordering::Relaxed),
            current_hz: hz,
            current_lat: car_pos.lat,
            current_lon: car_pos.lon,
            current_heading: car_pos.heading_deg,
            current_speed_kmh: car_pos.speed_kmh,
            active_camera_count: active_count,
            last_status,
            uptime_secs: 0,
            connected_devices,
            devices,
            active_path_index: car_pos.active_path_index,
            active_path_name: car_pos.active_path_name,
            route_progress_pct: car_pos.route_progress_pct,
            route_distance_m: car_pos.route_distance_m,
            total_route_length_m: car_pos.total_route_length_m,
            lap_count,
        };

        let _ = self.app_handle.emit("simulator-telemetry", telemetry_ui);
    }

    pub async fn send_single_coverage_frame(&self) -> CoverageSimTelemetry {
        let cfg = self.config.read().await.clone();
        let cov_cfg = self.coverage_config.read().await.clone();
        let cams = self.cameras.read().await.clone();
        let (car_pos, _) = self.current_vehicle_position().await;
        let seq = self.coverage_batch_seq.fetch_add(1, Ordering::Relaxed);
        let tel = dispatch_coverage_frame(
            &self.coverage_channel,
            &cfg.grpc_endpoint,
            &cfg.sysid,
            cfg.mission_id,
            &car_pos,
            &cams,
            &cov_cfg,
            seq,
            &self.coverage_telemetry,
        )
        .await;
        let _ = self.app_handle.emit("simulator-coverage-telemetry", tel.clone());
        tel
    }

    pub async fn step_coverage_forward(&self, meters: f64) -> CoverageSimTelemetry {
        let geo = self.get_geo_engine().await;
        let step_m = meters.clamp(0.1, 100.0);
        {
            let mut ps = self.path_state.write().await;
            let cur_pos = geo.sample_at_distance(ps.distance_m, ps.sim_time_secs, ps.direction_forward);
            let speed_ms = ((cur_pos.speed_kmh * 1000.0) / 3600.0).max(0.1);
            let dt = step_m / speed_ms;
            let _ = advance_path_state(&mut ps, &geo, dt);
        }
        self.emit_current_telemetry().await;
        self.send_single_coverage_frame().await
    }

    pub async fn reset_coverage_sim_stats(&self) -> CoverageSimTelemetry {
        let mut tel = self.coverage_telemetry.write().await;
        *tel = CoverageSimTelemetry::default();
        let out = tel.clone();
        drop(tel);
        let _ = self.app_handle.emit("simulator-coverage-telemetry", out.clone());
        out
    }

    pub async fn send_immediate_telemetry(&self) {
        let cfg = self.config.read().await.clone();
        if let Ok(connections) = ensure_device_connections(
            &self.grpc_connections,
            &cfg.grpc_endpoint,
            &cfg.sysid,
            cfg.device_count,
            &self.cumulative,
        )
        .await
        {
            let h_cfg = self.health_config.read().await.clone();
            let (car_pos, _) = self.current_vehicle_position().await;
            self.ublox_bus.update_live_vehicle(LiveVehicleFix {
                lat: car_pos.lat,
                lon: car_pos.lon,
                alt_m: 12.5,
                heading_deg: car_pos.heading_deg,
                speed_kmh: car_pos.speed_kmh,
            });
            let cam_health_list = {
                let cams = self.cameras.read().await;
                make_camera_health_list(&cams)
            };
            let bus_cfg = self.ublox_bus.config.read().await;
            let include_car_gps = !(bus_cfg.enabled
                && bus_cfg.disable_grpc_car_telemetry
                && matches!(bus_cfg.role, GpsBusRole::Rover | GpsBusRole::Both));
            drop(bus_cfg);
            send_telemetry_to_devices(
                &connections,
                &h_cfg,
                &car_pos,
                cam_health_list,
                include_car_gps,
            )
            .await;
        }

        self.emit_current_telemetry().await;
    }

    pub async fn step_single_fod(&self) -> Result<(), String> {
        let cfg = self.config.read().await.clone();
        let connections = ensure_device_connections(
            &self.grpc_connections,
            &cfg.grpc_endpoint,
            &cfg.sysid,
            cfg.device_count,
            &self.cumulative,
        )
        .await?;
        let dev_idx = (self.next_device_cursor.fetch_add(1, Ordering::Relaxed) as usize)
            % connections.len();
        let dev = &connections[dev_idx];

        let (car_pos, _) = self.current_vehicle_position().await;

        let cams = self.cameras.read().await.clone();
        let cam = cams
            .iter()
            .find(|c| c.enabled && c.connected)
            .ok_or_else(|| "No active camera enabled".to_string())?;

        let sample_idx = self.total_sent.load(Ordering::Relaxed) as usize;
        let (crop_jpeg, _) = self.image_feeder.get_sample_frame(sample_idx, false);

        let detection = Detection {
            uid: Uuid::new_v4().to_string(),
            cam_id: cam.cam_id.clone(),
            lat: car_pos.lat,
            lon: car_pos.lon,
            sd: 0.01,
            confidence: 0.95,
            class_name: "Metallic".to_string(),
            velocity: car_pos.speed_kmh,
            size: 5.5,
            captured_at_ms: chrono::Utc::now().timestamp_millis(),
            crop_jpeg,
            sysid: dev.device_id.clone(),
        };

        let batch = DetectionBatch {
            producer_id: dev.device_id.clone(),
            batch_seq: dev.handle.next_batch_seq(),
            detections: vec![detection],
        };

        dev.handle.send_detection_batch(batch).await?;
        self.total_sent.fetch_add(1, Ordering::Relaxed);
        self.emit_current_telemetry().await;
        Ok(())
    }

    pub async fn burst_fods(&self, count: u32) -> Result<(), String> {
        let cfg = self.config.read().await.clone();
        let connections = ensure_device_connections(
            &self.grpc_connections,
            &cfg.grpc_endpoint,
            &cfg.sysid,
            cfg.device_count,
            &self.cumulative,
        )
        .await?;

        let geo_engine = self.get_geo_engine().await;
        let (car_pos, _) = self.current_vehicle_position().await;
        let cams = self.cameras.read().await.clone();
        let active_cams: Vec<_> = cams
            .iter()
            .filter(|c| c.enabled && c.connected)
            .cloned()
            .collect();

        if active_cams.is_empty() {
            return Err("No active cameras enabled for burst".to_string());
        }

        let num_devices = connections.len();
        let total = count as usize;
        let start_cursor = self
            .next_device_cursor
            .fetch_add(total as u64, Ordering::Relaxed) as usize;

        // Generate per-device detections in scoped block so RNG doesn't cross await
        let per_device_dets = {
            let mut per_dev: Vec<Vec<Detection>> = (0..num_devices).map(|_| Vec::new()).collect();
            let mut rng = rand::thread_rng();
            let captured_at_ms = chrono::Utc::now().timestamp_millis();
            let base_idx = self.total_sent.load(Ordering::Relaxed) as usize;

            for idx in 0..total {
                let dev_idx = (start_cursor + idx) % num_devices;
                let dev_id = &connections[dev_idx].device_id;
                let cam = active_cams.choose(&mut rng).unwrap();
                let (crop_jpeg, _) = self.image_feeder.get_sample_frame(base_idx + idx, false);
                let (burst_lat, burst_lon) = geo_engine.random_point_in_boundary(&mut rng);

                per_dev[dev_idx].push(Detection {
                    uid: Uuid::new_v4().to_string(),
                    cam_id: cam.cam_id.clone(),
                    lat: burst_lat,
                    lon: burst_lon,
                    sd: 0.01,
                    confidence: rng.gen_range(0.85..=0.99),
                    class_name: "Metallic".to_string(),
                    velocity: car_pos.speed_kmh,
                    size: rng.gen_range(2.0..=15.0),
                    captured_at_ms,
                    crop_jpeg,
                    sysid: dev_id.clone(),
                });
            }

            per_dev
        };

        let chunk_size = 50usize;
        let send_futs = connections
            .into_iter()
            .zip(per_device_dets.into_iter())
            .filter(|(_, dets)| !dets.is_empty())
            .map(|(dev, dets)| async move {
                let mut sent_for_dev = 0u64;
                for chunk in dets.chunks(chunk_size) {
                    let len = chunk.len() as u64;
                    let batch = DetectionBatch {
                        producer_id: dev.device_id.clone(),
                        batch_seq: dev.handle.next_batch_seq(),
                        detections: chunk.to_vec(),
                    };
                    dev.handle.send_detection_batch(batch).await?;
                    sent_for_dev += len;
                }
                Ok::<u64, String>(sent_for_dev)
            });

        let results = try_join_all(send_futs).await?;
        let total_dispatched: u64 = results.into_iter().sum();
        self.total_sent
            .fetch_add(total_dispatched, Ordering::Relaxed);
        self.emit_current_telemetry().await;
        Ok(())
    }

    pub async fn handle_incoming_command(&self, raw: &str) -> CommandLogEntry {
        let trimmed = raw.trim();
        let lower = trimmed.to_ascii_lowercase();
        let mut cmd_type = "unknown".to_string();
        let mut target_cam = None;
        let mut mission_id = None;
        let mut status = "ACK".to_string();
        let auto_react = self.config.read().await.auto_react;
        let mut auto_reacted = false;

        if lower == "pause" || lower == "pause_all" || lower == "pause_mission" || lower == "stop_scan" {
            cmd_type = "pause".to_string();
            target_cam = Some("all".to_string());
            if auto_react {
                self.pause();
                {
                    let mut cams = self.cameras.write().await;
                    for c in cams.iter_mut() {
                        c.paused = true;
                    }
                }
                auto_reacted = true;
                self.send_immediate_telemetry().await;
            }
        } else if lower.starts_with("pause_") || lower.starts_with("pausevideo_") {
            cmd_type = "pause".to_string();
            let cam = if lower.starts_with("pause_") {
                trimmed.strip_prefix("pause_").unwrap_or("")
            } else {
                trimmed.strip_prefix("pauseVideo_").or_else(|| trimmed.strip_prefix("pausevideo_")).unwrap_or("")
            };
            if cam.eq_ignore_ascii_case("all") {
                target_cam = Some("all".to_string());
                if auto_react {
                    self.pause();
                    {
                        let mut cams = self.cameras.write().await;
                        for c in cams.iter_mut() {
                            c.paused = true;
                        }
                    }
                    auto_reacted = true;
                    self.send_immediate_telemetry().await;
                }
            } else {
                target_cam = Some(cam.to_string());
                if auto_react {
                    {
                        let mut cams = self.cameras.write().await;
                        if let Some(c) = cams.iter_mut().find(|c| c.cam_id.eq_ignore_ascii_case(cam)) {
                            c.paused = true;
                            auto_reacted = true;
                        }
                    }
                    self.send_immediate_telemetry().await;
                }
            }
        } else if lower == "resume" || lower == "play" || lower == "resume_all" || lower == "play_all" || lower == "start_scan" {
            cmd_type = "resume".to_string();
            target_cam = Some("all".to_string());
            if auto_react {
                if !self.running.load(Ordering::SeqCst) {
                    let _ = self.start().await;
                } else {
                    self.resume();
                }
                {
                    let mut cams = self.cameras.write().await;
                    for c in cams.iter_mut() {
                        c.paused = false;
                    }
                }
                auto_reacted = true;
                self.send_immediate_telemetry().await;
            }
        } else if lower.starts_with("resume_") || lower.starts_with("play_") || lower.starts_with("playvideo_") {
            cmd_type = "resume".to_string();
            let cam = if lower.starts_with("resume_") {
                trimmed.strip_prefix("resume_").unwrap_or("")
            } else if lower.starts_with("play_") {
                trimmed.strip_prefix("play_").unwrap_or("")
            } else {
                trimmed.strip_prefix("playVideo_").or_else(|| trimmed.strip_prefix("playvideo_")).unwrap_or("")
            };
            if cam.eq_ignore_ascii_case("all") {
                target_cam = Some("all".to_string());
                if auto_react {
                    if !self.running.load(Ordering::SeqCst) {
                        let _ = self.start().await;
                    } else {
                        self.resume();
                    }
                    {
                        let mut cams = self.cameras.write().await;
                        for c in cams.iter_mut() {
                            c.paused = false;
                        }
                    }
                    auto_reacted = true;
                    self.send_immediate_telemetry().await;
                }
            } else {
                target_cam = Some(cam.to_string());
                if auto_react {
                    {
                        let mut cams = self.cameras.write().await;
                        if let Some(c) = cams.iter_mut().find(|c| c.cam_id.eq_ignore_ascii_case(cam)) {
                            c.paused = false;
                            auto_reacted = true;
                        }
                    }
                    self.send_immediate_telemetry().await;
                }
            }
        } else if lower.starts_with("start") {
            cmd_type = "start".to_string();
            let parts: Vec<&str> = trimmed.split('_').collect();
            if parts.len() >= 3 {
                mission_id = parts[1].parse::<i64>().ok();
                target_cam = Some(parts[2].to_string());
            } else if parts.len() == 2 {
                mission_id = parts[1].parse::<i64>().ok();
            }

            if auto_react {
                if !self.running.load(Ordering::SeqCst) {
                    let _ = self.start().await;
                } else {
                    self.resume();
                }
                if let Some(ref cam_name) = target_cam {
                    let mut cams = self.cameras.write().await;
                    if let Some(c) = cams.iter_mut().find(|c| c.cam_id.eq_ignore_ascii_case(cam_name)) {
                        c.paused = false;
                        auto_reacted = true;
                    }
                } else {
                    let mut cams = self.cameras.write().await;
                    for c in cams.iter_mut() {
                        c.paused = false;
                    }
                    auto_reacted = true;
                }
                self.emit_current_telemetry().await;
            }
        } else if lower.starts_with("stop") || lower.starts_with("terminate") {
            cmd_type = "stop".to_string();
            let parts: Vec<&str> = trimmed.split('_').collect();
            if parts.len() > 1 {
                let second = parts[1];
                if let Ok(mid) = second.parse::<i64>() {
                    mission_id = Some(mid);
                } else if second.eq_ignore_ascii_case("all") {
                    target_cam = Some("all".to_string());
                } else {
                    target_cam = Some(second.to_string());
                }
            }

            if auto_react {
                if target_cam.is_none() || target_cam.as_deref() == Some("all") || mission_id.is_some() {
                    self.stop();
                    auto_reacted = true;
                } else if let Some(ref cam) = target_cam {
                    let mut cams = self.cameras.write().await;
                    if let Some(c) = cams.iter_mut().find(|c| c.cam_id.eq_ignore_ascii_case(cam)) {
                        c.paused = true;
                        auto_reacted = true;
                    }
                }
                self.emit_current_telemetry().await;
            }
        } else {
            status = "IGNORED".to_string();
        }

        let entry = CommandLogEntry {
            id: Uuid::new_v4().to_string(),
            timestamp: chrono::Utc::now().timestamp_millis(),
            raw_command: raw.to_string(),
            command_type: cmd_type,
            target_cam,
            mission_id,
            status,
            auto_reacted,
        };

        {
            let mut logs = self.command_logs.write().await;
            logs.insert(0, entry.clone());
            if logs.len() > 100 {
                logs.truncate(100);
            }
        }

        let _ = self.app_handle.emit("command-event", entry.clone());
        entry
    }

    pub fn spawn_mission_event_listener(self: &Arc<Self>) {
        let engine = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            loop {
                let endpoint = engine.config.read().await.grpc_endpoint.clone();
                match MissionControlServiceClient::connect(endpoint.clone()).await {
                    Ok(mut client) => {
                        eprintln!("[fod-simulator] Subscribed to MissionControlService at {}", endpoint);
                        match client.stream_mission_events(tonic::Request::new(MissionSubscriptionRequest { mission_id: 0 })).await {
                            Ok(response) => {
                                let mut stream = response.into_inner();
                                while let Ok(Some(event)) = stream.message().await {
                                    engine.process_mission_event(event).await;
                                }
                                eprintln!("[fod-simulator] MissionControlService stream disconnected, will reconnect...");
                            }
                            Err(e) => {
                                eprintln!("[fod-simulator] stream_mission_events error: {}", e);
                            }
                        }
                    }
                    Err(_) => {
                        // Backend might be offline; retry quietly
                    }
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        });
    }

    pub async fn process_mission_event(&self, event: MissionEvent) {
        if let Some(ev) = event.event {
            match ev {
                proto_defination::mission_control::mission_event::Event::RawCommand(raw) => {
                    self.handle_incoming_command(&raw).await;
                }
                proto_defination::mission_control::mission_event::Event::CameraCommand(cmd) => {
                    let verb = cmd.command.to_ascii_lowercase();
                    if cmd.cam_ids.is_empty() || cmd.cam_ids.len() > 1 {
                        self.handle_incoming_command(&format!("{}_all", verb)).await;
                    } else {
                        self.handle_incoming_command(&format!("{}_{}", verb, cmd.cam_ids[0])).await;
                    }
                }
                proto_defination::mission_control::mission_event::Event::ScanChanged(status) => {
                    if status == proto_defination::common::MissionScanStatus::Play as i32 {
                        self.handle_incoming_command("resume").await;
                    } else if status == proto_defination::common::MissionScanStatus::Pause as i32 {
                        self.handle_incoming_command("pause").await;
                    }
                }
                proto_defination::mission_control::mission_event::Event::StatusChanged(status) => {
                    if status == proto_defination::common::MissionStatus::Active as i32 {
                        self.handle_incoming_command(&format!("start_{}", event.mission_id)).await;
                    } else if status == proto_defination::common::MissionStatus::Terminated as i32 {
                        self.handle_incoming_command(&format!("terminate_{}", event.mission_id)).await;
                    }
                }
                _ => {}
            }
        }
    }

    pub fn spawn_local_command_server(self: &Arc<Self>, port: u16) {
        let engine = Arc::clone(self);
        let tiles_root = Arc::new(resolve_local_tiles_dir());
        tauri::async_runtime::spawn(async move {
            let addr = format!("127.0.0.1:{}", port);
            if let Ok(listener) = tokio::net::TcpListener::bind(&addr).await {
                eprintln!("[fod-simulator] Local command HTTP listener on {}", addr);
                while let Ok((mut socket, _)) = listener.accept().await {
                    let engine_clone = Arc::clone(&engine);
                    let tiles_dir = Arc::clone(&tiles_root);
                    tauri::async_runtime::spawn(async move {
                        use tokio::io::{AsyncReadExt, AsyncWriteExt};
                        let mut buf = [0u8; 4096];
                        if let Ok(n) = socket.read(&mut buf).await {
                            if n > 0 {
                                let req = String::from_utf8_lossy(&buf[..n]);
                                let first_line = req.lines().next().unwrap_or("");
                                let mut line_parts = first_line.split_whitespace();
                                let method = line_parts.next().unwrap_or("");
                                let raw_path = line_parts.next().unwrap_or("/");
                                let req_path = raw_path.split('?').next().unwrap_or(raw_path);

                                if method == "GET" && req_path == "/tiles/status" {
                                    let body = serde_json::json!({
                                        "available": tiles_dir.is_some(),
                                        "min_zoom": 0,
                                        "max_zoom": 22
                                    })
                                    .to_string();
                                    let resp = format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\n\r\n{}",
                                        body.len(),
                                        body
                                    );
                                    let _ = socket.write_all(resp.as_bytes()).await;
                                    let _ = socket.shutdown().await;
                                    return;
                                }

                                if method == "GET" && req_path.starts_with("/tiles/") {
                                    let rest = req_path.strip_prefix("/tiles/").unwrap_or("");
                                    let segs: Vec<&str> = rest.split('/').collect();
                                    let mut served = false;
                                    if segs.len() == 3 {
                                        let z_str = segs[0];
                                        let x_str = segs[1];
                                        let file_str = segs[2];
                                        let (y_str, content_type, ext) = if let Some(s) = file_str.strip_suffix(".jpg") {
                                            (s, "image/jpeg", "jpg")
                                        } else if let Some(s) = file_str.strip_suffix(".png") {
                                            (s, "image/png", "png")
                                        } else {
                                            ("", "", "")
                                        };
                                        let valid_digits = !z_str.is_empty()
                                            && !x_str.is_empty()
                                            && !y_str.is_empty()
                                            && z_str.bytes().all(|b| b.is_ascii_digit())
                                            && x_str.bytes().all(|b| b.is_ascii_digit())
                                            && y_str.bytes().all(|b| b.is_ascii_digit())
                                            && z_str.parse::<u32>().is_ok()
                                            && x_str.parse::<u32>().is_ok()
                                            && y_str.parse::<u32>().is_ok();

                                        if valid_digits && !ext.is_empty() {
                                            if let Some(root) = tiles_dir.as_ref() {
                                                let tile_path = root
                                                    .join(z_str)
                                                    .join(x_str)
                                                    .join(format!("{}.{}", y_str, ext));
                                                if let Ok(bytes) = tokio::fs::read(&tile_path).await {
                                                    let header = format!(
                                                        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nCache-Control: public, max-age=86400\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\n\r\n",
                                                        content_type,
                                                        bytes.len()
                                                    );
                                                    let _ = socket.write_all(header.as_bytes()).await;
                                                    let _ = socket.write_all(&bytes).await;
                                                    let _ = socket.shutdown().await;
                                                    served = true;
                                                }
                                            }
                                        }
                                    }

                                    if !served {
                                        let resp = "HTTP/1.1 404 Not Found\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: 0\r\n\r\n";
                                        let _ = socket.write_all(resp.as_bytes()).await;
                                        let _ = socket.shutdown().await;
                                    }
                                    return;
                                }

                                let mut cmd = String::new();
                                if let Some(q_idx) = req.find("?cmd=") {
                                    let sub = &req[q_idx + 5..];
                                    let end = sub.find(|c| c == ' ' || c == '&' || c == '\r' || c == '\n').unwrap_or(sub.len());
                                    cmd = sub[..end].to_string();
                                } else if let Some(body_idx) = req.find("\r\n\r\n") {
                                    let body = &req[body_idx + 4..];
                                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(body) {
                                        if let Some(c) = val.get("command").and_then(|v| v.as_str()) {
                                            cmd = c.to_string();
                                        }
                                    }
                                }
                                if req.starts_with("GET /logs") {
                                    let logs = engine_clone.command_logs.read().await.clone();
                                    let body = serde_json::to_string(&logs).unwrap_or_else(|_| "[]".to_string());
                                    let resp = format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\n\r\n{}",
                                        body.len(),
                                        body
                                    );
                                    let _ = socket.write_all(resp.as_bytes()).await;
                                    let _ = socket.shutdown().await;
                                    return;
                                }
                                if req.starts_with("GET /status") || req.starts_with("GET /state") {
                                    let running = engine_clone.running.load(Ordering::SeqCst);
                                    let paused = engine_clone.paused.load(Ordering::SeqCst);
                                    let body = serde_json::json!({
                                        "running": running,
                                        "paused": paused,
                                        "status": if !running { "Idle" } else if paused { "Paused" } else { "Streaming" }
                                    }).to_string();
                                    let resp = format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\n\r\n{}",
                                        body.len(),
                                        body
                                    );
                                    let _ = socket.write_all(resp.as_bytes()).await;
                                    let _ = socket.shutdown().await;
                                    return;
                                }

                                let mut handled_entry = None;
                                if !cmd.is_empty() {
                                    handled_entry = Some(engine_clone.handle_incoming_command(&cmd).await);
                                }
                                let body = serde_json::json!({
                                    "status": "ok",
                                    "command": cmd,
                                    "entry": handled_entry
                                }).to_string();
                                let resp = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\n\r\n{}",
                                    body.len(),
                                    body
                                );
                                let _ = socket.write_all(resp.as_bytes()).await;
                                let _ = socket.shutdown().await;
                            }
                        }
                    });
                }
            }
        });
    }
}

pub fn build_camera_grid_polygons(
    car_pos: &VehiclePosition,
    cameras: &[CameraConfig],
    cov_cfg: &CoverageSimConfig,
    batch_seq: u64,
    now_ms: i64,
) -> (Vec<CameraCoveragePolygon>, Vec<GeneratedCameraFootprint>) {
    let n = cov_cfg.num_cameras.clamp(1, 26);
    let w = cov_cfg.grid_width_m.clamp(0.25, 10.0);
    let len = cov_cfg.grid_length_m.clamp(0.25, 10.0);
    let total_width = (n as f64) * w;
    let fwd_back = cov_cfg.forward_offset_m - len / 2.0;
    let fwd_front = cov_cfg.forward_offset_m + len / 2.0;

    let mut protos = Vec::with_capacity(n as usize);
    let mut footprints = Vec::with_capacity(n as usize);

    for i in 0..n {
        let lat_left = -total_width / 2.0 + (i as f64) * w;
        let lat_right = lat_left + w;

        let c1 = GeoEngine::offset_coordinate(
            car_pos.lat,
            car_pos.lon,
            car_pos.heading_deg,
            lat_left,
            fwd_front,
        );
        let c2 = GeoEngine::offset_coordinate(
            car_pos.lat,
            car_pos.lon,
            car_pos.heading_deg,
            lat_right,
            fwd_front,
        );
        let c3 = GeoEngine::offset_coordinate(
            car_pos.lat,
            car_pos.lon,
            car_pos.heading_deg,
            lat_right,
            fwd_back,
        );
        let c4 = GeoEngine::offset_coordinate(
            car_pos.lat,
            car_pos.lon,
            car_pos.heading_deg,
            lat_left,
            fwd_back,
        );

        let cam_id = cameras
            .get(i as usize)
            .map(|c| c.cam_id.clone())
            .unwrap_or_else(|| format!("cam_{:02}", i));
        let frame_id = format!("sim-cov-{}-{}-{}", batch_seq, cam_id, now_ms);

        let ring_arr = vec![
            [c1.1, c1.0],
            [c2.1, c2.0],
            [c3.1, c3.0],
            [c4.1, c4.0],
            [c1.1, c1.0],
        ];
        let ring_proto = ring_arr
            .iter()
            .map(|&[lon, lat]| GeoCoord { lon, lat })
            .collect();

        protos.push(CameraCoveragePolygon {
            frame_id: frame_id.clone(),
            cam_id: cam_id.clone(),
            captured_at_ms: now_ms,
            ring: ring_proto,
        });
        footprints.push(GeneratedCameraFootprint {
            cam_id,
            frame_id,
            ring: ring_arr,
        });
    }

    (protos, footprints)
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_coverage_frame(
    channel_cache: &Arc<Mutex<Option<(String, tonic::transport::Channel)>>>,
    endpoint: &str,
    sysid: &str,
    _mission_id: i64,
    car_pos: &VehiclePosition,
    cameras: &[CameraConfig],
    cov_cfg: &CoverageSimConfig,
    batch_seq: u64,
    telemetry_arc: &Arc<RwLock<CoverageSimTelemetry>>,
) -> CoverageSimTelemetry {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let (polygons, footprints) =
        build_camera_grid_polygons(car_pos, cameras, cov_cfg, batch_seq, now_ms);
    let sent_count = polygons.len() as u64;

    let batch = CoveragePolygonBatch {
        producer_id: sysid.to_string(),
        batch_seq,
        mission_id: 0,
        polygons,
    };

    let res = GrpcClientManager::send_coverage_batch(channel_cache, endpoint, batch).await;

    let mut tel = telemetry_arc.write().await;
    tel.batches_sent += 1;
    tel.polygons_sent += sent_count;
    tel.last_updated_ms = now_ms;
    tel.last_batch_footprints = footprints;

    match res {
        Ok(ack) => {
            tel.active_mission_id = ack.mission_id;
            tel.polygons_accepted += ack.accepted as u64;
            tel.polygons_duplicate += ack.duplicates as u64;
            tel.polygons_rejected += ack.rejected as u64;
            tel.covered_area_sq_m = ack.covered_area_sq_m;
            tel.processed_frames = ack.processed_frames;
            if ack.status == IngestStatus::NoActiveMission as i32 {
                tel.last_status = "No Active Mission".to_string();
                tel.last_error = Some("No active mission on Car backend".to_string());
            } else if ack.status == IngestStatus::RejectedInvalid as i32 {
                tel.last_status = "Rejected".to_string();
                tel.last_error = Some("Car backend rejected coverage batch".to_string());
            } else {
                tel.last_status = "Committed".to_string();
                tel.last_error = None;
            }
        }
        Err(err) => {
            tel.last_status = "Error".to_string();
            tel.last_error = Some(err);
        }
    }

    tel.clone()
}
