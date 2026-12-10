mod engine;
mod geo_engine;
mod grpc_client;
mod image_feeder;
mod models;
mod ublox_bus;

use engine::{resolve_local_tiles_dir, SimulatorEngine};
use grpc_client::GrpcClientManager;
use models::{
    CameraConfig, CommandLogEntry, CompiledRoutePreview, CoverageSimConfig, CoverageSimTelemetry,
    CustomPayloadConfig, FullStateResponse, HealthConfig, ImageFolderItem, LocalTilesInfo,
    LocationConfig, RandomizationConfig, SimulatorConfig,
};
use ublox_bus::{GpsBusConfig, GpsBusStatus};
use std::sync::Arc;
use tauri::{Manager, State};

#[tauri::command]
async fn start_simulation(engine: State<'_, Arc<SimulatorEngine>>) -> Result<(), String> {
    engine.start().await
}

#[tauri::command]
async fn pause_simulation(engine: State<'_, Arc<SimulatorEngine>>) -> Result<(), String> {
    engine.pause();
    engine.emit_current_telemetry().await;
    Ok(())
}

#[tauri::command]
async fn resume_simulation(engine: State<'_, Arc<SimulatorEngine>>) -> Result<(), String> {
    engine.resume();
    engine.emit_current_telemetry().await;
    Ok(())
}

#[tauri::command]
async fn stop_simulation(engine: State<'_, Arc<SimulatorEngine>>) -> Result<(), String> {
    engine.stop();
    engine.disconnect_all().await;
    engine.emit_current_telemetry().await;
    Ok(())
}

#[tauri::command]
async fn step_single_fod(engine: State<'_, Arc<SimulatorEngine>>) -> Result<(), String> {
    engine.step_single_fod().await
}

#[tauri::command]
async fn burst_fods(engine: State<'_, Arc<SimulatorEngine>>, count: u32) -> Result<(), String> {
    engine.burst_fods(count).await
}

#[tauri::command]
async fn update_config(
    engine: State<'_, Arc<SimulatorEngine>>,
    config: SimulatorConfig,
) -> Result<(), String> {
    *engine.config.write().await = config;
    Ok(())
}

#[tauri::command]
async fn update_camera_config(
    engine: State<'_, Arc<SimulatorEngine>>,
    cameras: Vec<CameraConfig>,
) -> Result<(), String> {
    *engine.cameras.write().await = cameras;
    engine.send_immediate_telemetry().await;
    Ok(())
}

#[tauri::command]
async fn update_location_config(
    engine: State<'_, Arc<SimulatorEngine>>,
    location: LocationConfig,
) -> Result<CompiledRoutePreview, String> {
    *engine.location_config.write().await = location;
    let preview = engine.notify_location_updated().await;
    engine.send_immediate_telemetry().await;
    Ok(preview)
}

#[tauri::command]
async fn get_compiled_route(
    engine: State<'_, Arc<SimulatorEngine>>,
) -> Result<CompiledRoutePreview, String> {
    let geo = engine.get_geo_engine().await;
    Ok(geo.compiled_preview())
}

#[tauri::command]
async fn reset_vehicle_position(engine: State<'_, Arc<SimulatorEngine>>) -> Result<(), String> {
    engine.reset_vehicle_position().await;
    Ok(())
}

#[tauri::command]
async fn set_vehicle_progress(
    engine: State<'_, Arc<SimulatorEngine>>,
    progress_pct: f64,
) -> Result<(), String> {
    engine.set_vehicle_progress(progress_pct).await;
    Ok(())
}

#[tauri::command]
async fn get_local_tiles_info() -> Result<LocalTilesInfo, String> {
    let available = resolve_local_tiles_dir().is_some();
    Ok(LocalTilesInfo {
        available,
        base_url: "http://127.0.0.1:50055/tiles".to_string(),
        min_zoom: 0,
        max_zoom: 22,
    })
}

#[tauri::command]
async fn update_health_config(
    engine: State<'_, Arc<SimulatorEngine>>,
    health: HealthConfig,
) -> Result<(), String> {
    *engine.health_config.write().await = health;
    engine.send_immediate_telemetry().await;
    Ok(())
}

#[tauri::command]
async fn update_random_config(
    engine: State<'_, Arc<SimulatorEngine>>,
    random: RandomizationConfig,
) -> Result<(), String> {
    *engine.random_config.write().await = random;
    Ok(())
}

#[tauri::command]
async fn update_custom_config(
    engine: State<'_, Arc<SimulatorEngine>>,
    custom: CustomPayloadConfig,
) -> Result<(), String> {
    *engine.custom_config.write().await = custom;
    Ok(())
}

#[tauri::command]
async fn scan_images_folder(
    engine: State<'_, Arc<SimulatorEngine>>,
    folder_path: String,
) -> Result<Vec<ImageFolderItem>, String> {
    engine.image_feeder.scan_folder(&folder_path)
}

#[tauri::command]
async fn inject_mock_command(
    engine: State<'_, Arc<SimulatorEngine>>,
    raw_cmd: String,
) -> Result<CommandLogEntry, String> {
    Ok(engine.handle_incoming_command(&raw_cmd).await)
}

#[tauri::command]
async fn get_all_state(
    engine: State<'_, Arc<SimulatorEngine>>,
) -> Result<FullStateResponse, String> {
    let config = engine.config.read().await.clone();
    let cameras = engine.cameras.read().await.clone();
    let location = engine.location_config.read().await.clone();
    let health = engine.health_config.read().await.clone();
    let random = engine.random_config.read().await.clone();
    let custom = engine.custom_config.read().await.clone();
    let command_logs = engine.command_logs.read().await.clone();

    Ok(FullStateResponse {
        config,
        cameras,
        location,
        health,
        random,
        custom,
        command_logs,
    })
}

#[tauri::command]
async fn test_grpc_connection(endpoint: String) -> Result<bool, String> {
    GrpcClientManager::test_connection(&endpoint).await
}

#[tauri::command]
async fn update_coverage_config(
    engine: State<'_, Arc<SimulatorEngine>>,
    coverage: CoverageSimConfig,
) -> Result<(), String> {
    *engine.coverage_config.write().await = coverage;
    Ok(())
}

#[tauri::command]
async fn get_coverage_state(
    engine: State<'_, Arc<SimulatorEngine>>,
) -> Result<(CoverageSimConfig, CoverageSimTelemetry), String> {
    let cfg = engine.coverage_config.read().await.clone();
    let tel = engine.coverage_telemetry.read().await.clone();
    Ok((cfg, tel))
}

#[tauri::command]
async fn send_single_coverage_frame(
    engine: State<'_, Arc<SimulatorEngine>>,
) -> Result<CoverageSimTelemetry, String> {
    Ok(engine.send_single_coverage_frame().await)
}

#[tauri::command]
async fn step_coverage_forward(
    engine: State<'_, Arc<SimulatorEngine>>,
    meters: f64,
) -> Result<CoverageSimTelemetry, String> {
    Ok(engine.step_coverage_forward(meters).await)
}

#[tauri::command]
async fn reset_coverage_sim_stats(
    engine: State<'_, Arc<SimulatorEngine>>,
) -> Result<CoverageSimTelemetry, String> {
    Ok(engine.reset_coverage_sim_stats().await)
}

#[tauri::command]
async fn get_gps_bus_state(
    engine: State<'_, Arc<SimulatorEngine>>,
) -> Result<(GpsBusConfig, GpsBusStatus), String> {
    let cfg = engine.ublox_bus.config.read().await.clone();
    let st = engine.ublox_bus.status.read().await.clone();
    Ok((cfg, st))
}

#[tauri::command]
async fn update_gps_bus_config(
    engine: State<'_, Arc<SimulatorEngine>>,
    gps_bus: GpsBusConfig,
) -> Result<GpsBusStatus, String> {
    *engine.ublox_bus.config.write().await = gps_bus;
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    Ok(engine.ublox_bus.status.read().await.clone())
}

#[tauri::command]
async fn close_splashscreen(window: tauri::Window) {
    if let Some(splashscreen) = window.get_webview_window("splashscreen") {
        let _ = splashscreen.close();
    }
    if let Some(main_window) = window.get_webview_window("main") {
        let _ = main_window.show();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let engine = Arc::new(SimulatorEngine::new(app.handle().clone()));
            engine.ublox_bus.spawn();
            engine.spawn_mission_event_listener();
            engine.spawn_local_command_server(50055);
            app.manage(engine);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            close_splashscreen,
            start_simulation,
            pause_simulation,
            resume_simulation,
            stop_simulation,
            step_single_fod,
            burst_fods,
            update_config,
            update_camera_config,
            update_location_config,
            get_compiled_route,
            reset_vehicle_position,
            set_vehicle_progress,
            get_local_tiles_info,
            update_health_config,
            update_random_config,
            update_custom_config,
            scan_images_folder,
            inject_mock_command,
            get_all_state,
            test_grpc_connection,
            update_coverage_config,
            get_coverage_state,
            send_single_coverage_frame,
            step_coverage_forward,
            reset_coverage_sim_stats,
            get_gps_bus_state,
            update_gps_bus_config,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(|app_handle, event| {
        if matches!(event, tauri::RunEvent::Exit | tauri::RunEvent::ExitRequested { .. }) {
            if let Some(engine) = app_handle.try_state::<Arc<SimulatorEngine>>() {
                engine.ublox_bus.shutdown();
            }
        }
    });
}
