use crate::coverage_merger::CoverageMerger;
use chrono::{DateTime, Utc};
use futures::StreamExt;
use proto_defination::fod_group::FodGroupEntity;
use proto_defination::ingest::ingest_service_server::IngestService;
use proto_defination::ingest::{
    CoverageIngestAck, CoveragePolygonBatch, DetectionBatch, IngestAck, IngestStatus,
    TelemetryFrame, TelemetrySummary,
};
use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::{Mutex, broadcast};
use tonic::{Request, Response, Status, Streaming};
use uuid::Uuid;
use zoid_bite::BiteAggregator;
use zoid_db::Db;
use zoid_db::models::FodRow;
use zoid_storage::FrameStorage;
use zoid_tracker::Tracker;

pub struct IngestServiceImpl {
    db: Db,
    storage: Arc<FrameStorage>,
    tracker: Arc<Mutex<Tracker>>,
    bite: Arc<BiteAggregator>,
    group_tx: broadcast::Sender<FodGroupEntity>,
    coverage_merger: Arc<CoverageMerger>,
}

impl IngestServiceImpl {
    pub fn new(
        db: Db,
        storage: Arc<FrameStorage>,
        tracker: Arc<Mutex<Tracker>>,
        bite: Arc<BiteAggregator>,
        group_tx: broadcast::Sender<FodGroupEntity>,
        coverage_merger: Arc<CoverageMerger>,
    ) -> Self {
        Self {
            db,
            storage,
            tracker,
            bite,
            group_tx,
            coverage_merger,
        }
    }
}

#[tonic::async_trait]
impl IngestService for IngestServiceImpl {
    type StreamDetectionsStream =
        Pin<Box<dyn tokio_stream::Stream<Item = Result<IngestAck, Status>> + Send + 'static>>;

    async fn stream_detections(
        &self,
        request: Request<Streaming<DetectionBatch>>,
    ) -> Result<Response<Self::StreamDetectionsStream>, Status> {
        let mut in_stream = request.into_inner();
        let db = self.db.clone();
        let storage = self.storage.clone();
        let tracker = self.tracker.clone();
        let group_tx = self.group_tx.clone();

        let output_stream = async_stream::try_stream! {
            while let Some(batch_res) = in_stream.next().await {
                let batch = batch_res.map_err(|e| Status::internal(e.to_string()))?;
                let batch_seq = batch.batch_seq;

                // Check active mission
                let active_mission = match db.get_active_mission().await {
                    Ok(Some(m)) => m,
                    Ok(None) => {
                        yield IngestAck {
                            batch_seq,
                            accepted: 0,
                            duplicates: 0,
                            rejected: batch.detections.len() as u32,
                            status: IngestStatus::NoActiveMission as i32,
                        };
                        continue;
                    }
                    Err(_e) => {
                        yield IngestAck {
                            batch_seq,
                            accepted: 0,
                            duplicates: 0,
                            rejected: batch.detections.len() as u32,
                            status: IngestStatus::RejectedInvalid as i32,
                        };
                        continue;
                    }
                };

                let mut rej_count = 0;
                let mut fod_rows = Vec::with_capacity(batch.detections.len());
                let mut batch_jpegs: HashMap<Uuid, Vec<u8>> = HashMap::with_capacity(batch.detections.len());
                let mut batch_fods: HashMap<Uuid, FodRow> = HashMap::with_capacity(batch.detections.len());
                let created_at = Utc::now();

                for det in batch.detections {
                    let fod_id = if let Ok(u) = Uuid::parse_str(&det.uid) {
                        u
                    } else {
                        Uuid::new_v4()
                    };

                    // Save crop jpeg to CAS
                    let (sha256, frame_size) = if !det.crop_jpeg.is_empty() {
                        match storage.save_frame(&det.crop_jpeg).await {
                            Ok(hash) => (Some(hash), Some(det.crop_jpeg.len() as i32)),
                            Err(_) => (None, None),
                        }
                    } else {
                        (None, None)
                    };

                    // Tracker assign group
                    let now_ms = if det.captured_at_ms > 0 {
                        det.captured_at_ms
                    } else {
                        chrono::Utc::now().timestamp_millis()
                    };

                    let group_id = {
                        let mut trk = tracker.lock().await;
                        trk.process_packet(det.lat, det.lon, now_ms)
                    };

                    if group_id <= 0 {
                        rej_count += 1;
                        continue;
                    }

                    let captured_at = DateTime::from_timestamp_millis(now_ms)
                        .unwrap_or_else(Utc::now);

                    let frame_missing = det.crop_jpeg.is_empty();
                    if !frame_missing {
                        batch_jpegs.insert(fod_id, det.crop_jpeg);
                    }

                    let row = FodRow {
                        id: fod_id,
                        mission_id: active_mission.id,
                        group_id,
                        sysid: if det.sysid.is_empty() { None } else { Some(det.sysid) },
                        cam_id: if det.cam_id.is_empty() { None } else { Some(det.cam_id) },
                        lat: det.lat,
                        lon: det.lon,
                        sd: det.sd,
                        confidence: Some(det.confidence),
                        class: if det.class_name.is_empty() { None } else { Some(det.class_name) },
                        velocity: det.velocity,
                        size: det.size,
                        image_sha256: sha256,
                        image_size: frame_size,
                        frame_missing,
                        captured_at,
                        created_at,
                    };
                    batch_fods.insert(fod_id, row.clone());
                    fod_rows.push(row);
                }

                let (accepted_count, dup_count) = if fod_rows.is_empty() {
                    (0, 0)
                } else {
                    match db.ingest_fod_batch(active_mission.id, &fod_rows).await {
                        Ok((acc, dup, updated_groups)) => {
                            for group in updated_groups {
                                let mut g_proto = group.to_proto();
                                let primary = if let Some(bid) = group.biggest_fod {
                                    if let Some(in_mem) = batch_fods.get(&bid) {
                                        let mut f_proto = in_mem.to_proto();
                                        if let Some(jpeg) = batch_jpegs.get(&bid) {
                                            f_proto.frame_jpeg = jpeg.clone();
                                        }
                                        Some(f_proto)
                                    } else if let Ok(Some(db_fod)) = db.get_fod(bid).await {
                                        let mut f_proto = db_fod.to_proto();
                                        if !f_proto.frame_missing && !f_proto.image_sha256.is_empty() {
                                            if let Ok(bytes) = storage.read_frame(&f_proto.image_sha256, false).await {
                                                f_proto.frame_jpeg = bytes;
                                            }
                                        }
                                        Some(f_proto)
                                    } else {
                                        None
                                    }
                                } else {
                                    None
                                };
                                g_proto.primary_fod = primary;
                                let _ = group_tx.send(g_proto);
                            }
                            (acc, dup)
                        }
                        Err(e) => {
                            tracing::error!("Failed to ingest FOD batch {}: {}", batch_seq, e);
                            rej_count += fod_rows.len() as u32;
                            (0, 0)
                        }
                    }
                };

                yield IngestAck {
                    batch_seq,
                    accepted: accepted_count,
                    duplicates: dup_count,
                    rejected: rej_count,
                    status: IngestStatus::Committed as i32,
                };
            }
        };

        Ok(Response::new(Box::pin(output_stream)))
    }

    async fn stream_telemetry(
        &self,
        request: Request<Streaming<TelemetryFrame>>,
    ) -> Result<Response<TelemetrySummary>, Status> {
        let mut stream = request.into_inner();
        let mut count: u64 = 0;

        while let Some(frame_res) = stream.next().await {
            let frame = frame_res.map_err(|e| Status::internal(e.to_string()))?;
            count += 1;

            match frame.kind {
                Some(proto_defination::ingest::telemetry_frame::Kind::Cameras(batch)) => {
                    let now = chrono::Utc::now().timestamp_millis();
                    let bite_entries: Vec<proto_defination::bite::CameraBiteEntry> = batch
                        .cameras
                        .into_iter()
                        .map(|c| proto_defination::bite::CameraBiteEntry {
                            cam_id: c.cam_id,
                            camera_connection: c.connected,
                            intr_fps: c.intr_fps,
                            pause: c.paused,
                            vg_fps: c.vg_fps,
                            ms_fps: c.ms_fps,
                            timestamp: if c.timestamp > 0 { c.timestamp } else { now },
                        })
                        .collect();
                    self.bite.update_cameras(bite_entries).await;
                }
                Some(proto_defination::ingest::telemetry_frame::Kind::Car(car)) => {
                    let primary = car.primary.map(|p| proto_defination::bite::GpsSensorData {
                        fix: p.fix,
                        sd: p.sd,
                        lat: p.lat,
                        lon: p.lon,
                        heading: p.heading,
                        velocity: car.velocity,
                    });
                    let secondary = car
                        .secondary
                        .map(|s| proto_defination::bite::GpsSensorData {
                            fix: s.fix,
                            sd: s.sd,
                            lat: s.lat,
                            lon: s.lon,
                            heading: s.heading,
                            velocity: car.velocity,
                        });
                    self.bite.update_car_data(primary, secondary).await;
                }
                Some(proto_defination::ingest::telemetry_frame::Kind::Pc(pc)) => {
                    self.bite
                        .update_pc_health(
                            pc.node,
                            proto_defination::bite::PcHealthMetrics {
                                cpu_usage_percent: pc.cpu_pct,
                                memory_usage_percent: pc.mem_pct,
                                disk_usage_percent: pc.disk_pct,
                                temperature_c: pc.temp_c,
                            },
                        )
                        .await;
                }
                None => {}
            }
        }

        Ok(Response::new(TelemetrySummary {
            frames_received: count,
        }))
    }

    async fn ingest_coverage_polygons(
        &self,
        request: Request<CoveragePolygonBatch>,
    ) -> Result<Response<CoverageIngestAck>, Status> {
        let batch = request.into_inner();
        let batch_seq = batch.batch_seq;

        let mission_opt = if batch.mission_id > 0 {
            match self.db.get_mission(batch.mission_id).await {
                Ok(Some(m)) => Ok(Some(m)),
                Ok(None) => self.db.get_active_mission().await,
                Err(e) => Err(e),
            }
        } else {
            self.db.get_active_mission().await
        };

        let mission = match mission_opt {
            Ok(Some(m)) => m,
            Ok(None) => {
                tracing::warn!(
                    batch_seq,
                    requested_mission_id = batch.mission_id,
                    "Coverage batch rejected: no active mission found"
                );
                return Ok(Response::new(CoverageIngestAck {
                    batch_seq,
                    mission_id: batch.mission_id,
                    accepted: 0,
                    duplicates: 0,
                    rejected: batch.polygons.len() as u32,
                    covered_area_sq_m: 0.0,
                    processed_frames: 0,
                    status: IngestStatus::NoActiveMission as i32,
                }));
            }
            Err(e) => {
                tracing::error!("Failed to resolve mission for coverage ingest: {e}");
                return Ok(Response::new(CoverageIngestAck {
                    batch_seq,
                    mission_id: batch.mission_id,
                    accepted: 0,
                    duplicates: 0,
                    rejected: batch.polygons.len() as u32,
                    covered_area_sq_m: 0.0,
                    processed_frames: 0,
                    status: IngestStatus::RejectedInvalid as i32,
                }));
            }
        };

        let mission_id = mission.id;
        let now_ms = chrono::Utc::now().timestamp_millis();

        if let Ok(Some(existing)) = self.db.get_mission_coverage(mission_id).await {
            self.coverage_merger.hydrate_if_missing(&existing).await;
        }

        let mut frame_meta: Vec<(String, Option<String>, i64)> =
            Vec::with_capacity(batch.polygons.len());
        let mut valid_inputs: Vec<(String, Vec<(f64, f64)>)> =
            Vec::with_capacity(batch.polygons.len());
        let mut invalid_count = 0u32;

        for poly in batch.polygons {
            let frame_id = poly.frame_id.trim().to_string();
            if frame_id.is_empty() || poly.ring.len() < 3 {
                invalid_count += 1;
                continue;
            }
            let cam_id = if poly.cam_id.trim().is_empty() {
                None
            } else {
                Some(poly.cam_id)
            };
            let ts = if poly.captured_at_ms > 0 {
                poly.captured_at_ms
            } else {
                now_ms
            };
            let ring: Vec<(f64, f64)> = poly.ring.into_iter().map(|c| (c.lon, c.lat)).collect();
            frame_meta.push((frame_id.clone(), cam_id, ts));
            valid_inputs.push((frame_id, ring));
        }

        let inserted_ids = self
            .db
            .insert_coverage_frame_ids(mission_id, &frame_meta)
            .await
            .map_err(|e| Status::internal(e.to_string()))?;

        let mut dup_count = 0u32;
        let mut new_rings: Vec<Vec<(f64, f64)>> = Vec::with_capacity(valid_inputs.len());
        for (fid, ring) in valid_inputs {
            if inserted_ids.contains(&fid) {
                new_rings.push(ring);
            } else {
                dup_count += 1;
            }
        }

        let outcome = self
            .coverage_merger
            .merge_batch(mission_id, &new_rings, now_ms)
            .await;

        if outcome.accepted_polygons > 0 {
            self.db
                .upsert_mission_coverage(&outcome.row)
                .await
                .map_err(|e| Status::internal(e.to_string()))?;
            tracing::info!(
                mission_id,
                accepted = outcome.accepted_polygons,
                covered_area_sq_m = outcome.row.covered_area_sq_m,
                processed_frames = outcome.row.processed_frames,
                "Merged coverage polygons"
            );
        }

        Ok(Response::new(CoverageIngestAck {
            batch_seq,
            mission_id,
            accepted: outcome.accepted_polygons,
            duplicates: dup_count,
            rejected: invalid_count + outcome.rejected_polygons,
            covered_area_sq_m: outcome.row.covered_area_sq_m,
            processed_frames: outcome.row.processed_frames,
            status: IngestStatus::Committed as i32,
        }))
    }
}
