#include "vision/camera_ingestor.hpp"
#include "vision/grpc_streamer.hpp"
#include "vision/inference_engine.hpp"
#include "vision/metrics.hpp"
#include "vision/preprocessor.hpp"
#include "vision/spatial_localizer.hpp"
#include "vision/types.hpp"

#include <atomic>
#include <cassert>
#include <chrono>
#include <iostream>
#include <thread>

using namespace vision;

int main() {
    PipelineConfig cfg;
    cfg.producer_id = "test-core";
    cfg.sysid = "car-test";
    cfg.mock_camera_mode = true;
    cfg.per_camera_ring_capacity = 4;
    cfg.input_width = 320;
    cfg.input_height = 320;
    cfg.batch_size = 4;
    cfg.batch_flush_timeout_ms = 20;
    cfg.inference_backend = "mock";
    cfg.default_vehicle_pose = {28.556162, 77.100281, 45.0, 5.0, 0.2, 0};

    std::vector<CameraConfig> cams;
    for (int i = 0; i < 2; ++i) {
        CameraConfig c;
        c.id = "cam-0" + std::to_string(i + 1);
        c.width = 640;
        c.height = 480;
        c.fps = 30.0;
        c.intrinsics = {600.0, 600.0, 320.0, 240.0, {}};
        c.extrinsics.translation_m = {1.5, i == 0 ? 0.5 : -0.5, 2.0};
        c.extrinsics.rotation_rpy_deg = {0.0, 30.0, 0.0};
        cams.push_back(c);
    }

    auto metrics = std::make_shared<MetricsRegistry>();
    CameraIngestor ingestor(cams, PtpConfig{}, cfg.per_camera_ring_capacity, true, metrics);
    Preprocessor preprocessor(cfg);
    InferenceEngine inference(cfg);
    SpatialLocalizer localizer(cams, 0.0, 0.25, 60.0, cfg.default_vehicle_pose);
    GrpcStreamer streamer(cfg, metrics);

    assert(inference.initialize());
    assert(streamer.start());
    assert(ingestor.start());

    auto [sub_id, sub_queue] = streamer.register_subscriber();
    std::atomic<uint64_t> sink_detections{0};
    streamer.add_sink([&](const DetectionBatch& b) {
        sink_detections.fetch_add(b.detections.size(), std::memory_order_relaxed);
    });

    const auto rings = ingestor.ring_buffers();
    size_t rr_cursor = 0;
    uint64_t batch_seq = 0;

    // Process up to 5 batches from live mock cameras
    int processed_batches = 0;
    for (int attempt = 0; attempt < 20 && processed_batches < 3; ++attempt) {
        auto frames = preprocessor.collect_batch(rings, rr_cursor);
        if (frames.empty()) {
            continue;
        }
        auto batch = preprocessor.prepare_batch(std::move(frames));
        auto dets_per_frame = inference.detect_batch(batch);
        metrics->record_batch_inferred();

        DetectionBatch out;
        out.producer_id = cfg.producer_id;
        out.batch_seq = ++batch_seq;
        out.emitted_at_ms = now_epoch_ms();

        for (size_t i = 0; i < batch.source_frames.size(); ++i) {
            const auto& frame = batch.source_frames[i];
            for (size_t d = 0; d < dets_per_frame[i].size(); ++d) {
                const auto& raw = dets_per_frame[i][d];
                auto roi = preprocessor.crop_roi(frame, raw.bbox);
                auto cls = inference.classify_roi(roi, raw);
                auto loc = localizer.localize(frame.meta.cam_id, raw.bbox);
                assert(loc.valid);

                Detection det;
                det.uid = frame.meta.cam_id + "-" + std::to_string(frame.meta.frame_id);
                det.cam_id = frame.meta.cam_id;
                det.sysid = cfg.sysid;
                det.frame_id = frame.meta.frame_id;
                det.captured_at_ns = frame.meta.ptp_timestamp_ns;
                det.captured_at_ms = frame.meta.ptp_timestamp_ns / 1'000'000;
                det.bbox = raw.bbox;
                det.detector_out = raw;
                det.classification = cls;
                det.localization = loc;
                det.crop_jpeg = preprocessor.encode_jpeg(roi);
                out.detections.push_back(std::move(det));
            }
        }

        if (!out.detections.empty()) {
            streamer.publish(out);
            ++processed_batches;
        }
    }

    assert(processed_batches >= 3);
    assert(sink_detections.load() >= 3);

    auto received = sub_queue->try_pop();
    assert(received.has_value());
    assert(!received->detections.empty());
    assert(received->detections[0].localization.valid);
#ifdef VISION_HAS_OPENCV
    assert(!received->detections[0].crop_jpeg.empty());
#endif

    streamer.unregister_subscriber(sub_id);
    ingestor.stop();
    streamer.stop();

    const auto snap = metrics->snapshot();
    assert(snap.total_batches_inferred >= 3);
    std::cout << "[PASS] test_pipeline_mock (detections=" << sink_detections.load() << ")\n";
    return 0;
}
