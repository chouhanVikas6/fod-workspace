use proto_defination::bite::bite_service_server::BiteServiceServer;
use proto_defination::cleared_fod::cleared_fod_service_server::ClearedFodServiceServer;
use proto_defination::fod::fod_service_server::FodServiceServer;
use proto_defination::fod_group::fod_group_service_server::FodGroupServiceServer;
use proto_defination::image::image_service_server::ImageServiceServer;
use proto_defination::mission::mission_service_server::MissionServiceServer;
use proto_defination::rtk::rtk_service_server::RtkServiceServer;
use proto_defination::user::user_service_server::UserServiceServer;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::broadcast;
use tonic::transport::Server;
use tracing_subscriber::EnvFilter;

mod services;
mod sync_client;

use services::{
    AtcBiteServiceImpl, AtcClearedFodServiceImpl, AtcFodGroupServiceImpl, AtcFodServiceImpl,
    AtcImageServiceImpl, AtcMissionServiceImpl, AtcRtkServiceImpl, AtcUserServiceImpl,
    spawn_health_collector,
};
use sync_client::SyncClient;
use zoid_bite::BiteAggregator;
use zoid_db::Db;
use zoid_storage::{FrameStorage, StorageConfig};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let host = std::env::var("ATC_HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
    let port = std::env::var("ATC_PORT")
        .unwrap_or_else(|_| "50052".to_string())
        .parse::<u16>()?;
    let addr: SocketAddr = format!("{}:{}", host, port).parse()?;

    let car_url = std::env::var("CAR_REPLICATION_URL")
        .unwrap_or_else(|_| "http://192.168.0.217:50051".to_string());
    let db_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:1234@localhost:5432/zoid_atc".to_string());
    let frames_dir = std::env::var("FRAMES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("./data/atc_frames"));
    let archives_dir = std::env::var("ARCHIVES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("./data/cold_archives"));
    let node_id = std::env::var("NODE_ID").unwrap_or_else(|_| "atc-tower-01".to_string());

    tracing::info!("Initializing ATC daemon on {}", addr);
    tracing::info!("Upstream Car replication endpoint: {}", car_url);

    let shutdown_tx = grpc_core::spawn_shutdown_listener("ATC");

    // Initialize Database
    let db = match Db::connect(&db_url, 10).await {
        Ok(db) => {
            tracing::info!("Connected to ATC replica database at {}", db_url);
            db
        }
        Err(e) => {
            tracing::warn!(
                "Could not connect to database ({}): {}. Running with lazy pool if available.",
                db_url,
                e
            );
            Db::connect(&db_url, 2).await?
        }
    };

    // Shared Storage
    let storage = Arc::new(FrameStorage::new(StorageConfig {
        base_dir: frames_dir,
    }));

    let (group_tx, _) = broadcast::channel(256);

    // Start Replication Sync Client in background
    let (
        sync_client,
        cmd_rx,
        user_rx,
        template_rx,
        group_push_rx,
        cleared_push_rx,
        storage_directive_rx,
    ) = SyncClient::new(
        car_url.clone(),
        db.clone(),
        storage.clone(),
        node_id.clone(),
        group_tx.clone(),
    );
    let group_push_tx = sync_client.group_push_sender();
    let cleared_push_tx = sync_client.cleared_push_sender();
    let user_tx = sync_client.user_sender();
    let template_tx = sync_client.template_sender();
    let storage_directive_tx = sync_client.storage_directive_sender();
    let sync_client_arc = Arc::new(sync_client);

    let sync_task = tokio::spawn(async move {
        sync_client_arc
            .run_replication_loop(
                cmd_rx,
                user_rx,
                template_rx,
                group_push_rx,
                cleared_push_rx,
                storage_directive_rx,
            )
            .await;
    });

    // BITE Health Aggregator (ATC host + replicated Car health)
    let bite = Arc::new(BiteAggregator::new());
    let health_task = spawn_health_collector(car_url.clone(), bite.clone());

    // RTK Base Station Manager & Built-in NTRIP Caster (non-fatal if no GPS attached)
    let rtk_config = zoid_rtk::RtkConfig::from_env();
    let rtk_handle = if rtk_config.enabled {
        tracing::info!(
            "Starting RTK Base Manager (port={}, ntrip=http://{}/{})",
            rtk_config.port,
            rtk_config.ntrip_bind,
            rtk_config.ntrip_mountpoint
        );
        Some(Arc::new(zoid_rtk::spawn_rtk_base(rtk_config)))
    } else {
        tracing::info!("RTK Base Manager disabled via RTK_ENABLED=false");
        None
    };

    let rtk_handle_shutdown = rtk_handle.clone();

    // Instantiate gRPC Services
    let bite_svc = AtcBiteServiceImpl::new(bite);
    let rtk_svc = AtcRtkServiceImpl::new(rtk_handle);
    let fod_group_svc = AtcFodGroupServiceImpl::new(
        db.clone(),
        storage.clone(),
        node_id.clone(),
        group_push_tx,
        group_tx,
    );
    let fod_svc = AtcFodServiceImpl::new(db.clone(), storage.clone());
    let cleared_fod_svc =
        AtcClearedFodServiceImpl::new(db.clone(), storage.clone(), cleared_push_tx);
    let mission_svc_arc = Arc::new(AtcMissionServiceImpl::new(
        db.clone(),
        storage.clone(),
        archives_dir,
        car_url,
        node_id,
        template_tx,
        storage_directive_tx,
    ));
    let auto_storage_task =
        services::mission::spawn_atc_auto_storage_daemon(mission_svc_arc.clone());
    let image_svc = AtcImageServiceImpl::new(storage);
    let user_svc = AtcUserServiceImpl::new(db.clone(), user_tx);

    // Health Reporting
    let (mut health_reporter, health_service) = tonic_health::server::health_reporter();
    health_reporter
        .set_serving::<FodGroupServiceServer<AtcFodGroupServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<FodServiceServer<AtcFodServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<ClearedFodServiceServer<AtcClearedFodServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<MissionServiceServer<AtcMissionServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<ImageServiceServer<AtcImageServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<BiteServiceServer<AtcBiteServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<UserServiceServer<AtcUserServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<RtkServiceServer<AtcRtkServiceImpl>>()
        .await;

    tracing::info!("Starting ATC gRPC server on {}", addr);

    let mut shutdown_rx_server = shutdown_tx.subscribe();
    let server_fut = Server::builder()
        .tcp_nodelay(true)
        .tcp_keepalive(Some(std::time::Duration::from_secs(10)))
        .http2_keepalive_interval(Some(std::time::Duration::from_secs(10)))
        .http2_keepalive_timeout(Some(std::time::Duration::from_secs(20)))
        .accept_http1(true)
        .layer(grpc_core::cors_layer())
        .layer(tonic_web::GrpcWebLayer::new())
        .add_service(health_service)
        .add_service(BiteServiceServer::new(bite_svc))
        .add_service(RtkServiceServer::new(rtk_svc))
        .add_service(
            FodGroupServiceServer::new(fod_group_svc)
                .max_decoding_message_size(32 * 1024 * 1024)
                .max_encoding_message_size(32 * 1024 * 1024),
        )
        .add_service(
            FodServiceServer::new(fod_svc)
                .max_decoding_message_size(32 * 1024 * 1024)
                .max_encoding_message_size(32 * 1024 * 1024),
        )
        .add_service(ClearedFodServiceServer::new(cleared_fod_svc))
        .add_service(MissionServiceServer::from_arc(mission_svc_arc))
        .add_service(
            ImageServiceServer::new(image_svc)
                .max_decoding_message_size(32 * 1024 * 1024)
                .max_encoding_message_size(32 * 1024 * 1024),
        )
        .add_service(UserServiceServer::new(user_svc))
        .serve_with_shutdown(addr, async move {
            grpc_core::recv_shutdown(&mut shutdown_rx_server).await;
        });

    grpc_core::serve_until_shutdown(
        "ATC",
        server_fut,
        shutdown_tx.subscribe(),
        std::time::Duration::from_secs(3),
    )
    .await;

    // Stop background tasks and release all ports & DB connections cleanly.
    sync_task.abort();
    health_task.abort();
    auto_storage_task.abort();

    if let Some(rtk) = rtk_handle_shutdown {
        tracing::info!("Stopping RTK Base Manager & NTRIP Caster...");
        rtk.shutdown(std::time::Duration::from_secs(2)).await;
    }

    db.close().await;
    tracing::info!("ATC daemon shutdown complete.");

    Ok(())
}
