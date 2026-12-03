pub mod base_manager;
pub mod config;
pub mod discovery;
pub mod ntrip;
pub mod ntrip_client;
pub mod protocol;
pub mod status;

pub use base_manager::RtkCommand;
pub use config::{BasePositionMode, RtkConfig};
pub use ntrip_client::{NtripClientConfig, spawn_ntrip_rover_bridge};
pub use status::{RtkBaseState, RtkBaseStatus};

use bytes::Bytes;
use ntrip::NtripCasterConfig;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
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
}

/// Spawn the RTK Base Station supervisor and built-in NTRIP v1/v2 caster.
pub fn spawn_rtk_base(config: RtkConfig) -> RtkHandle {
    let (rtcm_tx, _) = broadcast::channel::<Bytes>(256);
    let (status_tx, status_rx) = watch::channel(RtkBaseStatus::default());
    let (cmd_tx, cmd_rx) = mpsc::channel::<RtkCommand>(32);
    let connected_clients = Arc::new(AtomicUsize::new(0));

    let ntrip_endpoint = format!("http://{}/{}", config.ntrip_bind, config.ntrip_mountpoint);
    let ntrip_cfg = NtripCasterConfig {
        bind_addr: config.ntrip_bind,
        mountpoint: config.ntrip_mountpoint.clone(),
        user: config.ntrip_user.clone(),
        pass: config.ntrip_pass.clone(),
    };

    let base_task = tokio::spawn(base_manager::run_base_supervisor(
        config,
        rtcm_tx.clone(),
        status_tx.clone(),
        connected_clients.clone(),
        cmd_rx,
    ));

    let ntrip_task = tokio::spawn(ntrip::run_ntrip_caster(
        ntrip_cfg,
        rtcm_tx.clone(),
        status_tx,
        connected_clients,
    ));

    RtkHandle {
        rtcm_tx,
        status_rx,
        cmd_tx,
        ntrip_endpoint,
        base_task,
        ntrip_task,
    }
}
