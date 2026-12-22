use std::time::Duration;

use proto_defination::common::{MissionScanStatus, MissionStatus};
use proto_defination::mission::mission_service_client::MissionServiceClient;
use proto_defination::mission::{GetActiveMissionRequest, ListMissionTemplatesRequest};
use proto_defination::mission_control::mission_control_service_client::MissionControlServiceClient;
use proto_defination::mission_control::mission_event::Event;
use proto_defination::mission_control::{
    GetScanStatusRequest, MissionEvent, MissionSubscriptionRequest,
};
use tokio_stream::StreamExt;
use tonic::Request;

use crate::state::{BoundaryPointDto, DriverState, MissionStateDto, MissionTemplateDto, is_valid_gps};

pub fn spawn(state: DriverState) {
    tokio::spawn(async move {
        let mut backoff = Duration::from_secs(1);

        loop {
            let endpoint_str = state.cfg.car_backend_url.clone();
            tracing::info!(endpoint = %endpoint_str, "Connecting to Car MissionControlService");

            let endpoint = match tonic::transport::Endpoint::from_shared(endpoint_str.clone()) {
                Ok(ep) => ep
                    .connect_timeout(Duration::from_millis(3000))
                    .tcp_nodelay(true)
                    .tcp_keepalive(Some(Duration::from_secs(10)))
                    .http2_keep_alive_interval(Duration::from_secs(10))
                    .keep_alive_timeout(Duration::from_secs(20))
                    .keep_alive_while_idle(true),
                Err(err) => {
                    tracing::warn!(endpoint = %endpoint_str, error = %err, "Invalid CAR_BACKEND_URL for mission stream");
                    mark_mission_stopped(&state).await;
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(10));
                    continue;
                }
            };

            match endpoint.connect().await {
                Ok(channel) => {
                    backoff = Duration::from_secs(1);
                    let mut ctrl_client = MissionControlServiceClient::new(channel.clone());
                    let mut mission_client = MissionServiceClient::new(channel);

                    sync_initial_mission_state(&state, &mut mission_client, &mut ctrl_client).await;

                    match ctrl_client
                        .stream_mission_events(Request::new(MissionSubscriptionRequest {
                            mission_id: 0,
                        }))
                        .await
                    {
                        Ok(resp) => {
                            tracing::info!(endpoint = %endpoint_str, "Subscribed to StreamMissionEvents");
                            let mut stream = resp.into_inner();
                            while let Some(item) = stream.next().await {
                                match item {
                                    Ok(event) => {
                                        handle_mission_event(&state, event).await;
                                    }
                                    Err(err) => {
                                        tracing::warn!(error = %err, "StreamMissionEvents stream error");
                                        break;
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "Failed to subscribe to StreamMissionEvents");
                        }
                    }

                    mark_mission_stopped(&state).await;
                }
                Err(err) => {
                    tracing::debug!(error = %err, endpoint = %endpoint_str, "MissionControlService connect failed");
                    mark_mission_stopped(&state).await;
                }
            }

            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(10));
        }
    });
}

async fn sync_initial_mission_state(
    state: &DriverState,
    mission_client: &mut MissionServiceClient<tonic::transport::Channel>,
    ctrl_client: &mut MissionControlServiceClient<tonic::transport::Channel>,
) {
    let active_res = tokio::time::timeout(
        Duration::from_secs(5),
        mission_client.get_active_mission(Request::new(GetActiveMissionRequest {})),
    )
    .await;

    let scan_res = tokio::time::timeout(
        Duration::from_secs(5),
        ctrl_client.get_scan_status(Request::new(GetScanStatusRequest {})),
    )
    .await;

    let templates_res = tokio::time::timeout(
        Duration::from_secs(5),
        mission_client.list_mission_templates(Request::new(ListMissionTemplatesRequest {})),
    )
    .await;

    let mission_snapshot = {
        let mut snap = state.snapshot.write().await;

        if let Ok(Ok(resp)) = active_res {
            match resp.into_inner().active_mission {
                Some(m) if m.status == MissionStatus::Active as i32 => {
                    snap.mission.active = true;
                    snap.mission.mission_id = Some(m.id);
                    snap.mission.display_id = m.display_id;
                    snap.mission.speed = m.speed;
                    snap.mission.pass = m.pass;
                    snap.mission.scan_status =
                        if m.scan_status == MissionScanStatus::Play as i32 {
                            "PLAY".to_string()
                        } else {
                            "PAUSE".to_string()
                        };
                }
                _ => {
                    snap.mission.active = false;
                    snap.mission.mission_id = None;
                    snap.mission.display_id = None;
                    snap.mission.speed = None;
                    snap.mission.pass = None;
                    snap.mission.scan_status = "STOP".to_string();
                }
            }
        }

        if snap.mission.active {
            if let Ok(Ok(scan)) = scan_res {
                let s = scan.into_inner().scan_status;
                snap.mission.scan_status = if s == MissionScanStatus::Play as i32 {
                    "PLAY".to_string()
                } else {
                    "PAUSE".to_string()
                };
            }
        }

        if let Ok(Ok(tmpl_resp)) = templates_res {
            let parsed_templates: Vec<MissionTemplateDto> = tmpl_resp
                .into_inner()
                .templates
                .into_iter()
                .filter(|t| !t.is_deleted)
                .filter_map(|t| {
                    let pts: Vec<BoundaryPointDto> =
                        serde_json::from_str(&t.boundary_points_json).ok()?;
                    let valid_pts: Vec<BoundaryPointDto> = pts
                        .into_iter()
                        .filter(|p| is_valid_gps(p.lat, p.lon))
                        .collect();
                    if valid_pts.len() >= 4 {
                        Some(MissionTemplateDto {
                            id: t.id,
                            name: t.name,
                            boundary_points: valid_pts,
                        })
                    } else {
                        None
                    }
                })
                .collect();

            if !parsed_templates.is_empty() {
                snap.mission.templates = parsed_templates;
            }
        }

        snap.mission.clone()
    };

    state.emit_event("driver:mission", &mission_snapshot).await;
}

async fn handle_mission_event(state: &DriverState, event: MissionEvent) {
    let mid = event.mission_id;
    let display_id = event.display_id;

    let updated: Option<MissionStateDto> = {
        let mut snap = state.snapshot.write().await;
        match event.event {
            Some(Event::StatusChanged(st)) => {
                if st == MissionStatus::Active as i32 {
                    snap.mission.active = true;
                    snap.mission.mission_id = Some(mid);
                    if display_id.is_some() {
                        snap.mission.display_id = display_id;
                    }
                    snap.mission.scan_status = "PLAY".to_string();
                    Some(snap.mission.clone())
                } else if st == MissionStatus::Terminated as i32
                    || st == MissionStatus::Inactive as i32
                {
                    snap.mission.active = false;
                    snap.mission.scan_status = "STOP".to_string();
                    Some(snap.mission.clone())
                } else {
                    None
                }
            }
            Some(Event::RawCommand(cmd)) => {
                if cmd.starts_with("terminate") {
                    snap.mission.active = false;
                    snap.mission.scan_status = "STOP".to_string();
                    Some(snap.mission.clone())
                } else if cmd.starts_with("start") {
                    snap.mission.active = true;
                    snap.mission.mission_id = Some(mid);
                    if display_id.is_some() {
                        snap.mission.display_id = display_id;
                    }
                    snap.mission.scan_status = "PLAY".to_string();
                    Some(snap.mission.clone())
                } else {
                    None
                }
            }
            Some(Event::ScanChanged(sc)) => {
                if sc == MissionScanStatus::Play as i32 {
                    snap.mission.active = true;
                    if mid > 0 {
                        snap.mission.mission_id = Some(mid);
                    }
                    snap.mission.scan_status = "PLAY".to_string();
                } else {
                    snap.mission.scan_status = if snap.mission.active {
                        "PAUSE".to_string()
                    } else {
                        "STOP".to_string()
                    };
                }
                Some(snap.mission.clone())
            }
            _ => None,
        }
    };

    if let Some(mission) = updated {
        state.emit_event("driver:mission", &mission).await;
    }
}

async fn mark_mission_stopped(state: &DriverState) {
    let mission = {
        let mut snap = state.snapshot.write().await;
        snap.mission.active = false;
        snap.mission.scan_status = "STOP".to_string();
        snap.mission.clone()
    };
    state.emit_event("driver:mission", &mission).await;
}
