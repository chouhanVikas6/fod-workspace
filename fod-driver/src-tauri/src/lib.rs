pub mod config;
pub mod realtime;
pub mod state;

use crate::config::DriverConfig;
use crate::state::{DriverSnapshot, DriverState};

const EMBEDDED_ENV: &str = include_str!(concat!(env!("OUT_DIR"), "/embedded.env"));

#[tauri::command]
async fn get_driver_snapshot(state: tauri::State<'_, DriverState>) -> Result<DriverSnapshot, String> {
    Ok(state.snapshot.read().await.clone())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = dotenvy::dotenv();
    if !EMBEDDED_ENV.is_empty() {
        let _ = dotenvy::from_read(EMBEDDED_ENV.as_bytes());
    }

    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "fod_driver_tauri_lib=info".into()),
        )
        .try_init();

    let cfg = DriverConfig::load();
    let driver_state = DriverState::new(cfg);

    tauri::Builder::default()
        .manage(driver_state.clone())
        .invoke_handler(tauri::generate_handler![get_driver_snapshot])
        .setup(move |app| {
            let handle = app.handle().clone();
            let st = driver_state.clone();
            tauri::async_runtime::spawn(async move {
                st.set_app_handle(handle).await;
                realtime::car_telemetry::spawn(st.clone());
                realtime::mission_stream::spawn(st);
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Zoid FOD Driver");
}
