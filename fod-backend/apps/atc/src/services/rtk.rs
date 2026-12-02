use proto_defination::rtk::rtk_service_server::RtkService;
use proto_defination::rtk::{
    GetBaseStatusRequest, RtcmFrameChunk, RtkBaseStatusResponse, RtkCommandResponse,
    SetFixedBaseRequest, SetRtcmRateRequest, StartSurveyInRequest, StreamRtcmRequest,
    WatchBaseStatusRequest,
};
use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::{broadcast, oneshot};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::WatchStream;
use tonic::{Request, Response, Status};
use zoid_rtk::{RtkBaseState, RtkBaseStatus, RtkCommand, RtkHandle};

pub struct AtcRtkServiceImpl {
    handle: Option<Arc<RtkHandle>>,
}

impl AtcRtkServiceImpl {
    pub fn new(handle: Option<Arc<RtkHandle>>) -> Self {
        Self { handle }
    }
}

fn to_proto_status(s: &RtkBaseStatus, ntrip_endpoint: &str) -> RtkBaseStatusResponse {
    let state = match &s.state {
        RtkBaseState::Disconnected => "disconnected".to_string(),
        RtkBaseState::Connecting => "connecting".to_string(),
        RtkBaseState::Configuring => "configuring".to_string(),
        RtkBaseState::SurveyIn => "survey_in".to_string(),
        RtkBaseState::Streaming => "streaming".to_string(),
        RtkBaseState::Error(e) => format!("error:{}", e),
    };

    let rtcm_msg_counts: HashMap<u32, u64> = s
        .rtcm_msg_counts
        .iter()
        .map(|(&k, &v)| (u32::from(k), v))
        .collect();

    RtkBaseStatusResponse {
        state,
        port: s.port.clone().unwrap_or_default(),
        baud: s.baud,
        hardware: s.hardware.clone().unwrap_or_default(),
        firmware: s.firmware.clone().unwrap_or_default(),
        fix_type: u32::from(s.fix_type),
        num_sv: u32::from(s.num_sv),
        lat_deg: s.lat_deg,
        lon_deg: s.lon_deg,
        height_m: s.height_m,
        svin_active: s.svin_active,
        svin_valid: s.svin_valid,
        svin_dur_s: s.svin_dur_s,
        svin_mean_acc_m: s.svin_mean_acc_m,
        rtcm_frames_total: s.rtcm_frames_total,
        rtcm_bytes_total: s.rtcm_bytes_total,
        rtcm_msg_counts,
        last_rtcm_unix_ms: s.last_rtcm_unix_ms,
        connected_clients: s.connected_clients as u32,
        ntrip_endpoint: ntrip_endpoint.to_string(),
        updated_at_unix_ms: s.updated_at_unix_ms,
    }
}

fn disabled_status() -> RtkBaseStatusResponse {
    RtkBaseStatusResponse {
        state: "disabled".to_string(),
        updated_at_unix_ms: chrono::Utc::now().timestamp_millis(),
        ..Default::default()
    }
}

#[tonic::async_trait]
impl RtkService for AtcRtkServiceImpl {
    async fn get_base_status(
        &self,
        _request: Request<GetBaseStatusRequest>,
    ) -> Result<Response<RtkBaseStatusResponse>, Status> {
        let Some(handle) = &self.handle else {
            return Ok(Response::new(disabled_status()));
        };
        let snap = handle.status_rx.borrow().clone();
        Ok(Response::new(to_proto_status(&snap, &handle.ntrip_endpoint)))
    }

    type WatchBaseStatusStream = Pin<
        Box<dyn tokio_stream::Stream<Item = Result<RtkBaseStatusResponse, Status>> + Send + 'static>,
    >;

    async fn watch_base_status(
        &self,
        _request: Request<WatchBaseStatusRequest>,
    ) -> Result<Response<Self::WatchBaseStatusStream>, Status> {
        let Some(handle) = &self.handle else {
            let stream = tokio_stream::once(Ok(disabled_status()));
            return Ok(Response::new(Box::pin(stream)));
        };

        let rx = handle.status_rx.clone();
        let endpoint = handle.ntrip_endpoint.clone();
        let stream = WatchStream::new(rx).map(move |s| Ok(to_proto_status(&s, &endpoint)));
        Ok(Response::new(Box::pin(stream)))
    }

    type StreamRtcmStream =
        Pin<Box<dyn tokio_stream::Stream<Item = Result<RtcmFrameChunk, Status>> + Send + 'static>>;

    async fn stream_rtcm(
        &self,
        request: Request<StreamRtcmRequest>,
    ) -> Result<Response<Self::StreamRtcmStream>, Status> {
        let Some(handle) = &self.handle else {
            return Err(Status::unavailable("RTK Base Manager is disabled"));
        };

        let client_id = request.into_inner().client_id;
        tracing::info!("gRPC StreamRtcm client connected (client_id={})", client_id);

        let mut rx = handle.rtcm_tx.subscribe();
        let stream = async_stream::try_stream! {
            loop {
                match rx.recv().await {
                    Ok(frame) => {
                        let msg_type = if frame.len() >= 5 {
                            (((frame[3] as u32) << 4) | ((frame[4] as u32) >> 4)) & 0x0FFF
                        } else {
                            0
                        };
                        yield RtcmFrameChunk {
                            msg_type,
                            payload: frame.to_vec(),
                            timestamp_ms: chrono::Utc::now().timestamp_millis(),
                        };
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::debug!(
                            "gRPC StreamRtcm client {} lagged, skipped {} stale frames",
                            client_id,
                            skipped
                        );
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        };

        Ok(Response::new(Box::pin(stream)))
    }

    async fn set_fixed_base(
        &self,
        request: Request<SetFixedBaseRequest>,
    ) -> Result<Response<RtkCommandResponse>, Status> {
        let Some(handle) = &self.handle else {
            return Ok(Response::new(RtkCommandResponse {
                ok: false,
                message: "RTK Base Manager is disabled".to_string(),
            }));
        };

        let req = request.into_inner();
        let acc_mm = if req.acc_mm == 0 { 50 } else { req.acc_mm };
        let (tx, rx) = oneshot::channel();
        handle
            .cmd_tx
            .send(RtkCommand::SetFixedLlh {
                lat_deg: req.lat_deg,
                lon_deg: req.lon_deg,
                alt_m: req.alt_m,
                acc_mm,
                persist_bbr_flash: req.persist_bbr_flash,
                reply: tx,
            })
            .await
            .map_err(|_| Status::internal("RTK command channel closed"))?;

        match rx.await {
            Ok(Ok(message)) => Ok(Response::new(RtkCommandResponse { ok: true, message })),
            Ok(Err(message)) => Ok(Response::new(RtkCommandResponse { ok: false, message })),
            Err(_) => Err(Status::internal("RTK command reply dropped")),
        }
    }

    async fn start_survey_in(
        &self,
        request: Request<StartSurveyInRequest>,
    ) -> Result<Response<RtkCommandResponse>, Status> {
        let Some(handle) = &self.handle else {
            return Ok(Response::new(RtkCommandResponse {
                ok: false,
                message: "RTK Base Manager is disabled".to_string(),
            }));
        };

        let req = request.into_inner();
        let min_dur_s = if req.min_dur_s == 0 { 60 } else { req.min_dur_s };
        let acc_limit_mm = if req.acc_limit_mm == 0 {
            2000
        } else {
            req.acc_limit_mm
        };

        let (tx, rx) = oneshot::channel();
        handle
            .cmd_tx
            .send(RtkCommand::StartSurveyIn {
                min_dur_s,
                acc_limit_mm,
                reply: tx,
            })
            .await
            .map_err(|_| Status::internal("RTK command channel closed"))?;

        match rx.await {
            Ok(Ok(message)) => Ok(Response::new(RtkCommandResponse { ok: true, message })),
            Ok(Err(message)) => Ok(Response::new(RtkCommandResponse { ok: false, message })),
            Err(_) => Err(Status::internal("RTK command reply dropped")),
        }
    }

    async fn set_rtcm_rate(
        &self,
        request: Request<SetRtcmRateRequest>,
    ) -> Result<Response<RtkCommandResponse>, Status> {
        let Some(handle) = &self.handle else {
            return Ok(Response::new(RtkCommandResponse {
                ok: false,
                message: "RTK Base Manager is disabled".to_string(),
            }));
        };

        let rate_hz = request.into_inner().rate_hz.clamp(1, 5) as u8;
        let (tx, rx) = oneshot::channel();
        handle
            .cmd_tx
            .send(RtkCommand::SetRtcmRate { rate_hz, reply: tx })
            .await
            .map_err(|_| Status::internal("RTK command channel closed"))?;

        match rx.await {
            Ok(Ok(message)) => Ok(Response::new(RtkCommandResponse { ok: true, message })),
            Ok(Err(message)) => Ok(Response::new(RtkCommandResponse { ok: false, message })),
            Err(_) => Err(Status::internal("RTK command reply dropped")),
        }
    }
}
