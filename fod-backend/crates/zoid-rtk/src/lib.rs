pub mod config;
pub mod device;
pub mod ntrip;
pub mod protocol;
pub mod roles;
pub mod status;

pub use config::{BasePositionMode, DeviceFilter, NtripClientConfig, RoverConfig, RtkConfig};
pub use roles::base::RtkCommand;
pub use roles::rover::{RtkRoverHandle, spawn_rtk_rover};
pub use status::{FixQuality, GnssFix, RtkBaseState, RtkBaseStatus, RtkRoverState, RtkRoverStatus};

use bytes::Bytes;
use ntrip::NtripCasterConfig;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;

/// Handle to the running ATC RTK Base Station manager & NTRIP Caster.
pub struct RtkHandle {
    pub rtcm_tx: broadcast::Sender<Bytes>,
    pub status_rx: watch::Receiver<RtkBaseStatus>,
    pub cmd_tx: mpsc::Sender<RtkCommand>,
    pub ntrip_endpoint: String,
    pub base_task: JoinHandle<()>,
    pub ntrip_task: JoinHandle<()>,
    shutdown_tx: watch::Sender<bool>,
}

impl RtkHandle {
    /// Signal the RTK base supervisor and NTRIP caster to shut down, wait up to
    /// `timeout` for them to exit cleanly, and abort any remaining tasks.
    pub async fn shutdown(&self, timeout: Duration) {
        let _ = self.shutdown_tx.send(true);
        let deadline = tokio::time::Instant::now() + timeout;
        while (!self.base_task.is_finished() || !self.ntrip_task.is_finished())
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        if !self.base_task.is_finished() {
            self.base_task.abort();
        }
        if !self.ntrip_task.is_finished() {
            self.ntrip_task.abort();
        }
    }
}

/// Spawn the ATC RTK Base Station supervisor and built-in NTRIP v1/v2 caster.
pub fn spawn_rtk_base(config: RtkConfig) -> RtkHandle {
    let (rtcm_tx, _) = broadcast::channel::<Bytes>(256);
    let (status_tx, status_rx) = watch::channel(RtkBaseStatus::default());
    let (cmd_tx, cmd_rx) = mpsc::channel::<RtkCommand>(32);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let connected_clients = Arc::new(AtomicUsize::new(0));

    let ntrip_endpoint = format!("http://{}/{}", config.ntrip_bind, config.ntrip_mountpoint);
    let ntrip_cfg = NtripCasterConfig {
        bind_addr: config.ntrip_bind,
        mountpoint: config.ntrip_mountpoint.clone(),
        user: config.ntrip_user.clone(),
        pass: config.ntrip_pass.clone(),
    };

    let base_task = tokio::spawn(roles::base::run_base_supervisor_with_shutdown(
        config,
        rtcm_tx.clone(),
        status_tx.clone(),
        connected_clients.clone(),
        cmd_rx,
        shutdown_rx.clone(),
    ));

    let ntrip_task = tokio::spawn(ntrip::run_ntrip_caster_with_shutdown(
        ntrip_cfg,
        rtcm_tx.clone(),
        status_tx,
        connected_clients,
        shutdown_rx,
    ));

    RtkHandle {
        rtcm_tx,
        status_rx,
        cmd_tx,
        ntrip_endpoint,
        base_task,
        ntrip_task,
        shutdown_tx,
    }
}

/// Backward-compatible helper that spawns a Car RTK Rover using an `NtripClientConfig`.
/// Prefer `spawn_rtk_rover(RoverConfig)` for new callers.
pub fn spawn_ntrip_rover_bridge(cfg: NtripClientConfig) -> RtkRoverHandle {
    let rover_cfg = RoverConfig {
        enabled: cfg.enabled,
        port: if cfg.rover_port.is_empty() {
            "auto".to_string()
        } else {
            cfg.rover_port.clone()
        },
        usb_serial: None,
        baud: cfg.rover_baud,
        configure_rover: true,
        nav_rate_hz: 5,
        ntrip: Some(cfg),
    };
    spawn_rtk_rover(rover_cfg)
}
