use futures::StreamExt;
use proto_defination::camera_stream::camera_stream_service_server::CameraStreamService;
use proto_defination::camera_stream::provider_message::Payload;
use proto_defination::camera_stream::stream_command::Action;
use proto_defination::camera_stream::{
    CameraProviderInfo, ListAvailableCamerasRequest, ListAvailableCamerasResponse,
    ProviderMessage, StopCameraStreamRequest, StopCameraStreamResponse, StreamCommand, VideoChunk,
    WatchCameraRequest,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc, RwLock};
use tonic::{Request, Response, Status, Streaming};
use zoid_db::Db;

const DEFAULT_MIME_TYPE: &str = r#"video/mp4; codecs="avc1.42E01E""#;
const DEFAULT_FPS: u32 = 30;
const DEFAULT_BITRATE_KBPS: u32 = 1200;

// Framed TCP bridge message types (Big-Endian: [u8 type][u32 len][payload])
const TCP_MSG_REGISTER: u8 = 0x01;
const TCP_MSG_CHUNK: u8 = 0x02;
const TCP_MSG_COMMAND: u8 = 0x03;

#[derive(Debug, Clone)]
struct ProviderHandle {
    node_id: String,
    cam_ids: Vec<String>,
    mime_type: String,
    cmd_tx: mpsc::Sender<StreamCommand>,
}

struct ActiveSession {
    session_id: u64,
    cam_id: String,
    provider_id: u64,
    mime_type: String,
    init_segment: Option<Vec<u8>>,
    chunk_tx: broadcast::Sender<VideoChunk>,
    viewer_count: usize,
}

#[derive(Default)]
struct BrokerState {
    providers: HashMap<u64, ProviderHandle>,
    /// Normalized lowercase cam_id -> (canonical cam_id, provider_id)
    cam_index: HashMap<String, (String, u64)>,
    active: Option<ActiveSession>,
}

/// Plug-and-play broker connecting AI Core camera providers to Desktop viewers.
///
/// Enforces:
/// - No streaming while a mission is active (and auto-stops on mission start)
/// - At most 1 active camera stream at a time
/// - Zero idle bandwidth: automatically sends STOP when the last viewer disconnects
#[derive(Clone)]
pub struct CameraStreamBroker {
    db: Db,
    active_mission_id: Arc<AtomicI64>,
    next_id: Arc<AtomicU64>,
    state: Arc<RwLock<BrokerState>>,
}

impl CameraStreamBroker {
    pub fn new(db: Db, active_mission_id: Arc<AtomicI64>) -> Self {
        Self {
            db,
            active_mission_id,
            next_id: Arc::new(AtomicU64::new(1)),
            state: Arc::new(RwLock::new(BrokerState::default())),
        }
    }

    fn alloc_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    pub async fn is_mission_active(&self) -> bool {
        if self.active_mission_id.load(Ordering::SeqCst) > 0 {
            return true;
        }
        matches!(self.db.get_active_mission().await, Ok(Some(_)))
    }

    /// Registers a provider node and the camera IDs it owns.
    pub async fn register_provider(
        &self,
        node_id: String,
        cam_ids: Vec<String>,
        mime_type: String,
        cmd_tx: mpsc::Sender<StreamCommand>,
    ) -> u64 {
        let provider_id = self.alloc_id();
        let effective_mime = if mime_type.trim().is_empty() {
            DEFAULT_MIME_TYPE.to_string()
        } else {
            mime_type
        };

        let mut guard = self.state.write().await;
        for cam in &cam_ids {
            let trimmed = cam.trim();
            if !trimmed.is_empty() {
                guard.cam_index.insert(
                    trimmed.to_ascii_lowercase(),
                    (trimmed.to_string(), provider_id),
                );
            }
        }
        guard.providers.insert(
            provider_id,
            ProviderHandle {
                node_id: node_id.clone(),
                cam_ids: cam_ids.clone(),
                mime_type: effective_mime,
                cmd_tx,
            },
        );
        tracing::info!(
            provider_id,
            node_id = %node_id,
            cameras = ?cam_ids,
            "AI Core camera provider registered"
        );
        provider_id
    }

    /// Unregisters a disconnected provider and cleans up any active stream it owned.
    pub async fn unregister_provider(&self, provider_id: u64) {
        let mut guard = self.state.write().await;
        if let Some(removed) = guard.providers.remove(&provider_id) {
            tracing::info!(
                provider_id,
                node_id = %removed.node_id,
                "AI Core camera provider disconnected"
            );
        }
        guard.cam_index.retain(|_, (_, pid)| *pid != provider_id);
        if guard
            .active
            .as_ref()
            .is_some_and(|a| a.provider_id == provider_id)
        {
            guard.active = None;
        }
    }

    /// Publishes an encoded video chunk from a provider into the active session.
    pub async fn publish_chunk(&self, provider_id: u64, mut chunk: VideoChunk) {
        let mut guard = self.state.write().await;
        if let Some(active) = guard.active.as_mut() {
            if active.provider_id != provider_id
                || !active.cam_id.eq_ignore_ascii_case(&chunk.cam_id)
            {
                return;
            }
            if chunk.mime_type.is_empty() {
                chunk.mime_type = active.mime_type.clone();
            }
            if chunk.is_init && !chunk.data.is_empty() {
                active.init_segment = Some(chunk.data.clone());
            }
            let _ = active.chunk_tx.send(chunk);
        }
    }

    pub async fn list_available(&self) -> ListAvailableCamerasResponse {
        let mission_active = self.is_mission_active().await;
        let guard = self.state.read().await;
        let active_cam = guard
            .active
            .as_ref()
            .map(|a| a.cam_id.clone())
            .unwrap_or_default();

        let mut cameras: Vec<CameraProviderInfo> = guard
            .cam_index
            .values()
            .filter_map(|(cam_id, pid)| {
                let p = guard.providers.get(pid)?;
                Some(CameraProviderInfo {
                    cam_id: cam_id.clone(),
                    node_id: p.node_id.clone(),
                    mime_type: p.mime_type.clone(),
                    streaming: !active_cam.is_empty() && active_cam.eq_ignore_ascii_case(cam_id),
                })
            })
            .collect();
        cameras.sort_by(|a, b| a.cam_id.cmp(&b.cam_id));

        ListAvailableCamerasResponse {
            cameras,
            mission_active,
            active_cam_id: active_cam,
        }
    }

    /// Starts (or joins) watching a single camera. Stops any previously active camera.
    pub async fn start_watch(
        &self,
        requested_cam: &str,
        target_fps: u32,
        max_bitrate_kbps: u32,
    ) -> Result<(u64, String, Option<VideoChunk>, broadcast::Receiver<VideoChunk>), Status> {
        if self.is_mission_active().await {
            return Err(Status::failed_precondition(
                "Cannot start live camera preview while a mission is active",
            ));
        }

        let key = requested_cam.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Err(Status::invalid_argument("cam_id is required"));
        }

        let fps = if target_fps == 0 {
            DEFAULT_FPS
        } else {
            target_fps.clamp(5, 60)
        };
        let bitrate = if max_bitrate_kbps == 0 {
            DEFAULT_BITRATE_KBPS
        } else {
            max_bitrate_kbps.clamp(200, 8000)
        };

        let mut prev_stop: Option<(mpsc::Sender<StreamCommand>, String)> = None;
        let start_cmd: Option<(mpsc::Sender<StreamCommand>, StreamCommand)>;

        let result = {
            let mut guard = self.state.write().await;
            let Some((canonical_cam, provider_id)) = guard.cam_index.get(&key).cloned() else {
                return Err(Status::not_found(format!(
                    "Camera '{}' is not registered by any connected AI Core instance",
                    requested_cam
                )));
            };

            let Some(provider) = guard.providers.get(&provider_id).cloned() else {
                return Err(Status::unavailable("Camera provider disconnected"));
            };

            // If already streaming this exact camera, attach another viewer to it
            if let Some(active) = guard.active.as_mut() {
                if active.provider_id == provider_id
                    && active.cam_id.eq_ignore_ascii_case(&canonical_cam)
                {
                    active.viewer_count += 1;
                    let init_chunk = active.init_segment.as_ref().map(|bytes| VideoChunk {
                        cam_id: active.cam_id.clone(),
                        mime_type: active.mime_type.clone(),
                        is_init: true,
                        is_keyframe: true,
                        timestamp_ms: chrono::Utc::now().timestamp_millis(),
                        data: bytes.clone(),
                    });
                    return Ok((
                        active.session_id,
                        active.cam_id.clone(),
                        init_chunk,
                        active.chunk_tx.subscribe(),
                    ));
                }
            }

            // Otherwise stop previous camera session (1 camera at a time)
            if let Some(old) = guard.active.take() {
                if let Some(old_provider) = guard.providers.get(&old.provider_id) {
                    prev_stop = Some((old_provider.cmd_tx.clone(), old.cam_id));
                }
            }

            let session_id = self.alloc_id();
            let (chunk_tx, chunk_rx) = broadcast::channel::<VideoChunk>(64);
            guard.active = Some(ActiveSession {
                session_id,
                cam_id: canonical_cam.clone(),
                provider_id,
                mime_type: provider.mime_type.clone(),
                init_segment: None,
                chunk_tx,
                viewer_count: 1,
            });

            start_cmd = Some((
                provider.cmd_tx.clone(),
                StreamCommand {
                    action: Action::Start as i32,
                    cam_id: canonical_cam.clone(),
                    target_fps: fps,
                    max_bitrate_kbps: bitrate,
                },
            ));

            Ok((session_id, canonical_cam, None, chunk_rx))
        };

        // Send STOP to previous provider and START to new provider outside the lock
        if let Some((tx, old_cam)) = prev_stop {
            let _ = tx
                .send(StreamCommand {
                    action: Action::Stop as i32,
                    cam_id: old_cam,
                    target_fps: 0,
                    max_bitrate_kbps: 0,
                })
                .await;
        }
        if let Some((tx, cmd)) = start_cmd {
            tracing::info!(
                cam_id = %cmd.cam_id,
                fps = cmd.target_fps,
                bitrate_kbps = cmd.max_bitrate_kbps,
                "Starting live camera preview stream"
            );
            let _ = tx.send(cmd).await;
        }

        result
    }

    /// Called when a viewer stream drops. Stops the provider if no viewers remain.
    pub async fn release_viewer(&self, session_id: u64) {
        let stop_info = {
            let mut guard = self.state.write().await;
            let mut stop_target: Option<(u64, String)> = None;
            if let Some(active) = guard.active.as_mut() {
                if active.session_id == session_id {
                    active.viewer_count = active.viewer_count.saturating_sub(1);
                    if active.viewer_count == 0 {
                        stop_target = Some((active.provider_id, active.cam_id.clone()));
                    }
                }
            }
            if let Some((pid, cam_id)) = stop_target {
                guard.active = None;
                guard
                    .providers
                    .get(&pid)
                    .map(|p| (p.cmd_tx.clone(), cam_id))
            } else {
                None
            }
        };

        if let Some((tx, cam_id)) = stop_info {
            tracing::info!(cam_id = %cam_id, "Last viewer disconnected; stopping camera stream");
            let _ = tx
                .send(StreamCommand {
                    action: Action::Stop as i32,
                    cam_id,
                    target_fps: 0,
                    max_bitrate_kbps: 0,
                })
                .await;
        }
    }

    /// Explicitly stops the active stream (optionally filtering by `cam_id`).
    pub async fn stop_active_stream(&self, cam_filter: Option<&str>) -> bool {
        let stop_info = {
            let mut guard = self.state.write().await;
            let matches = match (&guard.active, cam_filter) {
                (Some(a), Some(f)) if !f.trim().is_empty() => {
                    a.cam_id.eq_ignore_ascii_case(f.trim())
                }
                (Some(_), _) => true,
                (None, _) => false,
            };
            if !matches {
                return false;
            }
            let old = guard.active.take().unwrap();
            guard
                .providers
                .get(&old.provider_id)
                .map(|p| (p.cmd_tx.clone(), old.cam_id))
        };

        if let Some((tx, cam_id)) = stop_info {
            tracing::info!(cam_id = %cam_id, "Stopping active camera stream");
            let _ = tx
                .send(StreamCommand {
                    action: Action::Stop as i32,
                    cam_id,
                    target_fps: 0,
                    max_bitrate_kbps: 0,
                })
                .await;
        }
        true
    }
}

struct ViewerDropGuard {
    broker: CameraStreamBroker,
    session_id: u64,
}

impl Drop for ViewerDropGuard {
    fn drop(&mut self) {
        let broker = self.broker.clone();
        let session_id = self.session_id;
        tokio::spawn(async move {
            broker.release_viewer(session_id).await;
        });
    }
}

#[derive(Clone)]
pub struct CameraStreamServiceImpl {
    broker: CameraStreamBroker,
}

impl CameraStreamServiceImpl {
    pub fn new(broker: CameraStreamBroker) -> Self {
        Self { broker }
    }
}

#[tonic::async_trait]
impl CameraStreamService for CameraStreamServiceImpl {
    type ConnectProviderStream =
        Pin<Box<dyn tokio_stream::Stream<Item = Result<StreamCommand, Status>> + Send + 'static>>;
    type WatchCameraStream =
        Pin<Box<dyn tokio_stream::Stream<Item = Result<VideoChunk, Status>> + Send + 'static>>;

    async fn connect_provider(
        &self,
        request: Request<Streaming<ProviderMessage>>,
    ) -> Result<Response<Self::ConnectProviderStream>, Status> {
        let mut inbound = request.into_inner();
        let (cmd_tx, mut cmd_rx) = mpsc::channel::<StreamCommand>(16);
        let broker = self.broker.clone();

        tokio::spawn(async move {
            let mut provider_id: Option<u64> = None;
            while let Some(msg_res) = inbound.next().await {
                match msg_res {
                    Ok(msg) => match msg.payload {
                        Some(Payload::Register(reg)) => {
                            if let Some(old_id) = provider_id.take() {
                                broker.unregister_provider(old_id).await;
                            }
                            let pid = broker
                                .register_provider(
                                    reg.node_id,
                                    reg.cam_ids,
                                    reg.mime_type,
                                    cmd_tx.clone(),
                                )
                                .await;
                            provider_id = Some(pid);
                        }
                        Some(Payload::Chunk(chunk)) => {
                            if let Some(pid) = provider_id {
                                broker.publish_chunk(pid, chunk).await;
                            }
                        }
                        None => {}
                    },
                    Err(e) => {
                        tracing::warn!("gRPC camera provider stream error: {}", e);
                        break;
                    }
                }
            }
            if let Some(pid) = provider_id {
                broker.unregister_provider(pid).await;
            }
        });

        let out_stream = async_stream::try_stream! {
            while let Some(cmd) = cmd_rx.recv().await {
                yield cmd;
            }
        };

        Ok(Response::new(Box::pin(out_stream)))
    }

    async fn list_available_cameras(
        &self,
        _request: Request<ListAvailableCamerasRequest>,
    ) -> Result<Response<ListAvailableCamerasResponse>, Status> {
        Ok(Response::new(self.broker.list_available().await))
    }

    async fn watch_camera(
        &self,
        request: Request<WatchCameraRequest>,
    ) -> Result<Response<Self::WatchCameraStream>, Status> {
        let req = request.into_inner();
        let (session_id, _cam_id, init_chunk, mut rx) = self
            .broker
            .start_watch(&req.cam_id, req.target_fps, req.max_bitrate_kbps)
            .await?;

        let guard = ViewerDropGuard {
            broker: self.broker.clone(),
            session_id,
        };

        let out_stream = async_stream::try_stream! {
            let _guard = guard;
            if let Some(init) = init_chunk {
                yield init;
            }
            loop {
                match rx.recv().await {
                    Ok(chunk) => yield chunk,
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::debug!(skipped, "Camera stream viewer lagged; skipping to latest");
                        continue;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        };

        Ok(Response::new(Box::pin(out_stream)))
    }

    async fn stop_camera_stream(
        &self,
        request: Request<StopCameraStreamRequest>,
    ) -> Result<Response<StopCameraStreamResponse>, Status> {
        let req = request.into_inner();
        let filter = if req.cam_id.trim().is_empty() {
            None
        } else {
            Some(req.cam_id.as_str())
        };
        let stopped = self.broker.stop_active_stream(filter).await;
        let list = self.broker.list_available().await;
        Ok(Response::new(StopCameraStreamResponse {
            stopped,
            active_cam_id: list.active_cam_id,
        }))
    }
}

// ---------------------------------------------------------------------------
// Zero-dependency TCP Provider Bridge (for C++ AI Core / vision_stream_service)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct TcpRegisterMsg {
    node_id: String,
    cam_ids: Vec<String>,
    #[serde(default)]
    mime_type: String,
}

#[derive(Debug, Serialize)]
struct TcpCommandMsg {
    action: &'static str,
    cam_id: String,
    target_fps: u32,
    max_bitrate_kbps: u32,
}

/// Spawns a framed TCP listener (`CAMERA_STREAM_TCP_BIND`, default `0.0.0.0:50056`)
/// so C++ AI Core instances without `libgrpc++` plug straight into `CameraStreamBroker`.
pub fn spawn_tcp_provider_listener(
    broker: CameraStreamBroker,
    bind_addr: SocketAddr,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let listener = match TcpListener::bind(bind_addr).await {
            Ok(l) => {
                tracing::info!(
                    "Camera stream TCP provider bridge listening on {}",
                    bind_addr
                );
                l
            }
            Err(e) => {
                tracing::error!(
                    "Failed to bind camera stream TCP provider bridge on {}: {}",
                    bind_addr,
                    e
                );
                return;
            }
        };

        loop {
            tokio::select! {
                _ = grpc_core::recv_shutdown(&mut shutdown_rx) => break,
                accept_res = listener.accept() => {
                    match accept_res {
                        Ok((stream, peer)) => {
                            let _ = stream.set_nodelay(true);
                            tracing::info!(%peer, "AI Core TCP camera provider connected");
                            let b = broker.clone();
                            tokio::spawn(async move {
                                handle_tcp_provider(stream, b).await;
                            });
                        }
                        Err(e) => {
                            tracing::warn!("TCP camera provider accept error: {}", e);
                        }
                    }
                }
            }
        }
    })
}

async fn handle_tcp_provider(stream: TcpStream, broker: CameraStreamBroker) {
    let (mut reader, mut writer) = stream.into_split();
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<StreamCommand>(16);

    let write_task = tokio::spawn(async move {
        while let Some(cmd) = cmd_rx.recv().await {
            let action_str = if cmd.action == Action::Start as i32 {
                "START"
            } else {
                "STOP"
            };
            let msg = TcpCommandMsg {
                action: action_str,
                cam_id: cmd.cam_id,
                target_fps: cmd.target_fps,
                max_bitrate_kbps: cmd.max_bitrate_kbps,
            };
            let Ok(payload) = serde_json::to_vec(&msg) else {
                continue;
            };
            let mut header = [0u8; 5];
            header[0] = TCP_MSG_COMMAND;
            header[1..5].copy_from_slice(&(payload.len() as u32).to_be_bytes());
            if writer.write_all(&header).await.is_err()
                || writer.write_all(&payload).await.is_err()
            {
                break;
            }
            let _ = writer.flush().await;
        }
    });

    let mut provider_id: Option<u64> = None;
    let mut header = [0u8; 5];

    while reader.read_exact(&mut header).await.is_ok() {
        let msg_type = header[0];
        let payload_len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
        if payload_len > 16 * 1024 * 1024 {
            tracing::warn!(payload_len, "Dropping oversized TCP camera provider frame");
            break;
        }
        let mut payload = vec![0u8; payload_len];
        if reader.read_exact(&mut payload).await.is_err() {
            break;
        }

        match msg_type {
            TCP_MSG_REGISTER => {
                if let Ok(reg) = serde_json::from_slice::<TcpRegisterMsg>(&payload) {
                    if let Some(old_id) = provider_id.take() {
                        broker.unregister_provider(old_id).await;
                    }
                    let pid = broker
                        .register_provider(reg.node_id, reg.cam_ids, reg.mime_type, cmd_tx.clone())
                        .await;
                    provider_id = Some(pid);
                }
            }
            TCP_MSG_CHUNK => {
                if let Some(pid) = provider_id {
                    if payload.len() >= 3 {
                        let flags = payload[0];
                        let is_init = (flags & 0x01) != 0;
                        let is_keyframe = (flags & 0x02) != 0;
                        let cam_len = u16::from_be_bytes([payload[1], payload[2]]) as usize;
                        if payload.len() >= 3 + cam_len {
                            let cam_id =
                                String::from_utf8_lossy(&payload[3..3 + cam_len]).to_string();
                            let data = payload[3 + cam_len..].to_vec();
                            let chunk = VideoChunk {
                                cam_id,
                                mime_type: String::new(),
                                is_init,
                                is_keyframe,
                                timestamp_ms: chrono::Utc::now().timestamp_millis(),
                                data,
                            };
                            broker.publish_chunk(pid, chunk).await;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    write_task.abort();
    if let Some(pid) = provider_id {
        broker.unregister_provider(pid).await;
    }
}
