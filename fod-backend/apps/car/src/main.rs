use proto_defination::bite::bite_service_server::BiteServiceServer;
use proto_defination::camera_stream::camera_stream_service_server::CameraStreamServiceServer;
use proto_defination::cleared_fod::cleared_fod_service_server::ClearedFodServiceServer;
use proto_defination::fod::fod_service_server::FodServiceServer;
use proto_defination::fod_group::fod_group_service_server::FodGroupServiceServer;
use proto_defination::image::image_service_server::ImageServiceServer;
use proto_defination::ingest::ingest_service_server::IngestServiceServer;
use proto_defination::mission::mission_service_server::MissionServiceServer;
use proto_defination::mission_control::mission_control_service_server::MissionControlServiceServer;
use proto_defination::replication::replication_service_server::ReplicationServiceServer;
use proto_defination::user::user_service_server::UserServiceServer;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{Mutex, broadcast};
use tonic::transport::Server;
use tracing_subscriber::EnvFilter;

mod coverage_merger;
mod services;

use coverage_merger::CoverageMerger;
use services::{
    BiteServiceImpl, CameraStreamBroker, CameraStreamServiceImpl, ClearedFodServiceImpl,
    FodGroupServiceImpl, FodServiceImpl, ImageServiceImpl, IngestServiceImpl,
    MissionControlServiceImpl, MissionServiceImpl, ReplicationServiceImpl, UserServiceImpl,
    spawn_tcp_provider_listener,
};
use zoid_bite::BiteAggregator;
use zoid_db::Db;
use zoid_storage::FrameStorage;
use zoid_tracker::Tracker;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let host = std::env::var("CAR_HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
    let port = std::env::var("CAR_PORT")
        .unwrap_or_else(|_| "50051".to_string())
        .parse::<u16>()?;
    let addr: SocketAddr = format!("{}:{}", host, port).parse()?;

    let db_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:1234@localhost:5432/zoid_car".to_string());
    let frames_dir = std::env::var("FRAMES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("./data/frames"));

    tracing::info!("Initializing Car daemon on {}", addr);
    tracing::info!("Frames directory: {:?}", frames_dir);

    let shutdown_tx = grpc_core::spawn_shutdown_listener("Car");

    // Initialize Database (generous pool so health/mission queries never starve behind ingest)
    let db = match Db::connect(&db_url, 32).await {
        Ok(db) => {
            tracing::info!("Connected to database at {}", db_url);
            db
        }
        Err(e) => {
            tracing::warn!(
                "Could not connect to database ({}): {}. Running with lazy pool if available.",
                db_url,
                e
            );
            // Re-attempt with minimum pool or return error if fatal
            Db::connect(&db_url, 2).await?
        }
    };

    let storage = Arc::new(FrameStorage::new(zoid_storage::StorageConfig {
        base_dir: frames_dir,
    }));
    let tracker = Arc::new(Mutex::new(Tracker::new(0, 60_000, 5.0, 15)));
    let bite = Arc::new(BiteAggregator::new());
    let coverage_merger = Arc::new(CoverageMerger::new());

    // Optional RTK Rover (Car GNSS serial reader + optional NTRIP corrections -> BiteAggregator)
    let rtk_rover_cfg = zoid_rtk::RoverConfig::from_env();
    let (rtk_rover_handle, rtk_bite_task) = if rtk_rover_cfg.enabled {
        tracing::info!(
            "Starting RTK Rover supervisor (port={}, baud={}, rate={}Hz, ntrip={})",
            rtk_rover_cfg.port,
            rtk_rover_cfg.baud,
            rtk_rover_cfg.nav_rate_hz,
            rtk_rover_cfg
                .ntrip
                .as_ref()
                .map(|n| format!("http://{}:{}/{}", n.host, n.port, n.mountpoint))
                .unwrap_or_else(|| "disabled".to_string()),
        );
        let handle = zoid_rtk::spawn_rtk_rover(rtk_rover_cfg);
        let mut fix_rx = handle.fix_rx.clone();
        let bite_for_rover = bite.clone();
        let bridge_task = tokio::spawn(async move {
            let no_gps = || proto_defination::bite::GpsSensorData {
                fix: "NO_GPS".to_string(),
                sd: -1.0,
                lat: 0.0,
                lon: 0.0,
                heading: 0.0,
                velocity: 0.0,
            };
            let mut has_live_fix = false;
            loop {
                match tokio::time::timeout(std::time::Duration::from_secs(3), fix_rx.changed()).await
                {
                    Ok(Ok(())) => {
                        let maybe_fix = *fix_rx.borrow();
                        if let Some(fix) = maybe_fix {
                            let primary = proto_defination::bite::GpsSensorData {
                                fix: fix.fix_quality.as_bite_str().to_string(),
                                sd: fix.h_acc_m,
                                lat: fix.lat_deg,
                                lon: fix.lon_deg,
                                heading: fix.heading_deg,
                                velocity: fix.speed_mps,
                            };
                            bite_for_rover.update_car_data(Some(primary), None).await;
                            has_live_fix = true;
                        } else if has_live_fix {
                            bite_for_rover.update_car_data(Some(no_gps()), None).await;
                            has_live_fix = false;
                        }
                    }
                    Ok(Err(_)) => break,
                    Err(_) => {
                        if has_live_fix {
                            bite_for_rover.update_car_data(Some(no_gps()), None).await;
                            has_live_fix = false;
                        }
                    }
                }
            }
        });
        (Some(handle), Some(bridge_task))
    } else {
        (None, None)
    };

    let (group_tx, _) = broadcast::channel(256);
    let (change_tx, _) = broadcast::channel(1000);

    // Instantiate Service Handlers
    let bite_svc = BiteServiceImpl::new(bite.clone(), group_tx.clone());
    let image_svc = ImageServiceImpl::new(storage.clone());
    let mission_ctrl_svc = MissionControlServiceImpl::new(db.clone());
    if let Ok(Some(active)) = db.get_active_mission().await {
        tracing::warn!(
            "Car was down; terminating leftover active mission {} on daemon startup",
            active.id
        );
        let _ = db.terminate_mission(active.id).await;
        let _ = db.append_change(1, &active.id.to_string()).await;
    }
    let timer_task = mission_ctrl_svc.start_timer_loop();
    let fod_group_svc = FodGroupServiceImpl::new(
        db.clone(),
        storage.clone(),
        group_tx.clone(),
        change_tx.clone(),
        "car-primary".to_string(),
    );
    let fod_svc = FodServiceImpl::new(db.clone(), storage.clone());
    let cleared_fod_svc =
        ClearedFodServiceImpl::new(db.clone(), storage.clone(), change_tx.clone());
    let mission_svc = MissionServiceImpl::new(db.clone(), storage.clone(), change_tx.clone());
    let ingest_svc = IngestServiceImpl::new(
        db.clone(),
        storage.clone(),
        tracker.clone(),
        bite.clone(),
        group_tx.clone(),
        coverage_merger.clone(),
    );
    let replication_svc = ReplicationServiceImpl::new(
        db.clone(),
        storage.clone(),
        "car-primary".to_string(),
        change_tx.clone(),
    );
    let user_svc = UserServiceImpl::new(db.clone(), change_tx.clone());

    // Plug-and-play live camera stream broker (AI Core providers -> Car -> Desktop)
    let cam_broker = CameraStreamBroker::new(db.clone(), mission_ctrl_svc.active_mission_id_handle());
    let cam_stream_svc = CameraStreamServiceImpl::new(cam_broker.clone());
    let cam_tcp_bind: SocketAddr = std::env::var("CAMERA_STREAM_TCP_BIND")
        .unwrap_or_else(|_| "0.0.0.0:50056".to_string())
        .parse()
        .unwrap_or_else(|_| "0.0.0.0:50056".parse().unwrap());
    let cam_tcp_task = spawn_tcp_provider_listener(
        cam_broker.clone(),
        cam_tcp_bind,
        shutdown_tx.subscribe(),
    );
    let cam_mission_guard_task = {
        let broker = cam_broker.clone();
        let mut mission_events = mission_ctrl_svc.subscribe_events();
        tokio::spawn(async move {
            while let Ok(_evt) = mission_events.recv().await {
                if broker.is_mission_active().await {
                    let _ = broker.stop_active_stream(None).await;
                }
            }
        })
    };

    // Health Reporting
    let (mut health_reporter, health_service) = tonic_health::server::health_reporter();
    health_reporter
        .set_serving::<BiteServiceServer<BiteServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<ImageServiceServer<ImageServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<MissionControlServiceServer<MissionControlServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<FodGroupServiceServer<FodGroupServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<FodServiceServer<FodServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<ClearedFodServiceServer<ClearedFodServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<MissionServiceServer<MissionServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<IngestServiceServer<IngestServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<ReplicationServiceServer<ReplicationServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<UserServiceServer<UserServiceImpl>>()
        .await;
    health_reporter
        .set_serving::<CameraStreamServiceServer<CameraStreamServiceImpl>>()
        .await;

    tracing::info!(
        "Starting gRPC server with tonic-web & permissive CORS on {}",
        addr
    );

    let mission_ctrl_shutdown = mission_ctrl_svc.clone();
    let db_shutdown = db.clone();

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
        .add_service(
            ImageServiceServer::new(image_svc)
                .max_decoding_message_size(32 * 1024 * 1024)
                .max_encoding_message_size(32 * 1024 * 1024),
        )
        .add_service(MissionControlServiceServer::new(mission_ctrl_svc))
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
        .add_service(MissionServiceServer::new(mission_svc))
        .add_service(
            IngestServiceServer::new(ingest_svc).max_decoding_message_size(16 * 1024 * 1024), // 16MB for batches with JPEG frames
        )
        .add_service(
            ReplicationServiceServer::new(replication_svc)
                .max_decoding_message_size(32 * 1024 * 1024)
                .max_encoding_message_size(32 * 1024 * 1024),
        )
        .add_service(UserServiceServer::new(user_svc))
        .add_service(
            CameraStreamServiceServer::new(cam_stream_svc)
                .max_decoding_message_size(16 * 1024 * 1024)
                .max_encoding_message_size(16 * 1024 * 1024),
        )
        .serve_with_shutdown(addr, async move {
            grpc_core::recv_shutdown(&mut shutdown_rx_server).await;
        });

    grpc_core::serve_until_shutdown(
        "Car",
        server_fut,
        shutdown_tx.subscribe(),
        std::time::Duration::from_secs(3),
    )
    .await;

    timer_task.abort();
    cam_tcp_task.abort();
    cam_mission_guard_task.abort();
    let _ = cam_broker.stop_active_stream(None).await;
    if let Some(handle) = rtk_rover_handle {
        handle.shutdown(std::time::Duration::from_secs(2)).await;
    }
    if let Some(task) = rtk_bite_task {
        task.abort();
    }

    // If car is shutting down/stopping, terminate any active mission immediately
    if let Some(active_id) = mission_ctrl_shutdown.terminate_active_mission().await {
        tracing::info!("Terminated active mission {active_id} on Car daemon shutdown");
    } else if let Ok(Some(active)) = db_shutdown.get_active_mission().await {
        tracing::info!(
            "Terminated active mission {} on Car daemon shutdown",
            active.id
        );
        let _ = db_shutdown.terminate_mission(active.id).await;
        let _ = db_shutdown.append_change(1, &active.id.to_string()).await;
    }

    db_shutdown.close().await;
    tracing::info!("Car daemon shutdown complete.");

    Ok(())
}
