#include "vision/metrics.hpp"
#include "vision/types.hpp"

#include <algorithm>
#include <iomanip>
#include <iostream>
#include <sstream>

namespace vision {

MetricsRegistry::MetricsRegistry() : started_at_ns_(now_steady_ns()) {}

void MetricsRegistry::register_camera(const std::string& cam_id) {
    std::lock_guard<std::mutex> lock(mutex_);
    auto& c = cameras_[cam_id];
    c.last_fps_ts_ns = now_steady_ns();
}

void MetricsRegistry::set_camera_connected(const std::string& cam_id, bool connected) {
    std::lock_guard<std::mutex> lock(mutex_);
    cameras_[cam_id].connected = connected;
}

void MetricsRegistry::record_frame_captured(const std::string& cam_id) {
    std::lock_guard<std::mutex> lock(mutex_);
    auto& c = cameras_[cam_id];
    ++c.frames_captured;
    if (c.last_fps_ts_ns == 0) {
        c.last_fps_ts_ns = now_steady_ns();
    }
}

void MetricsRegistry::record_frame_dropped(const std::string& cam_id) {
    std::lock_guard<std::mutex> lock(mutex_);
    ++cameras_[cam_id].frames_dropped;
}

void MetricsRegistry::record_detections(const std::string& cam_id, uint64_t count) {
    if (count == 0) {
        return;
    }
    total_detections_emitted_.fetch_add(count, std::memory_order_relaxed);
    std::lock_guard<std::mutex> lock(mutex_);
    cameras_[cam_id].detections_emitted += count;
}

void MetricsRegistry::record_preprocess_latency_ms(double ms) {
    std::lock_guard<std::mutex> lock(mutex_);
    preprocess_ms_.add(ms);
}

void MetricsRegistry::record_inference_latency_ms(double ms) {
    std::lock_guard<std::mutex> lock(mutex_);
    inference_ms_.add(ms);
}

void MetricsRegistry::record_localize_latency_ms(double ms) {
    std::lock_guard<std::mutex> lock(mutex_);
    localize_ms_.add(ms);
}

void MetricsRegistry::record_e2e_latency_ms(double ms) {
    std::lock_guard<std::mutex> lock(mutex_);
    e2e_ms_.add(ms);
}

void MetricsRegistry::record_batch_inferred() {
    total_batches_inferred_.fetch_add(1, std::memory_order_relaxed);
}

void MetricsRegistry::record_grpc_batch_sent() {
    grpc_batches_sent_.fetch_add(1, std::memory_order_relaxed);
}

void MetricsRegistry::record_grpc_batch_dropped() {
    grpc_batches_dropped_.fetch_add(1, std::memory_order_relaxed);
}

void MetricsRegistry::set_active_subscribers(uint64_t count) {
    active_subscribers_.store(count, std::memory_order_relaxed);
}

MetricsSnapshot MetricsRegistry::snapshot() {
    MetricsSnapshot snap;
    const int64_t now_ns = now_steady_ns();
    snap.uptime_ms = (now_ns - started_at_ns_) / 1'000'000;
    snap.total_batches_inferred = total_batches_inferred_.load(std::memory_order_relaxed);
    snap.total_detections_emitted = total_detections_emitted_.load(std::memory_order_relaxed);
    snap.grpc_batches_sent = grpc_batches_sent_.load(std::memory_order_relaxed);
    snap.grpc_batches_dropped = grpc_batches_dropped_.load(std::memory_order_relaxed);
    snap.active_subscribers = active_subscribers_.load(std::memory_order_relaxed);

    std::lock_guard<std::mutex> lock(mutex_);
    snap.avg_preprocess_ms = preprocess_ms_.avg();
    snap.avg_inference_ms = inference_ms_.avg();
    snap.avg_localize_ms = localize_ms_.avg();
    snap.avg_e2e_ms = e2e_ms_.avg();

    snap.cameras.reserve(cameras_.size());
    for (auto& [cam_id, c] : cameras_) {
        const double dt_s = static_cast<double>(now_ns - c.last_fps_ts_ns) / 1e9;
        if (dt_s >= 0.5) {
            c.last_fps = static_cast<double>(c.frames_captured - c.last_fps_frames) / dt_s;
            c.last_fps_frames = c.frames_captured;
            c.last_fps_ts_ns = now_ns;
        }
        CameraMetricsSnapshot cs;
        cs.cam_id = cam_id;
        cs.connected = c.connected;
        cs.capture_fps = c.last_fps;
        cs.frames_captured = c.frames_captured;
        cs.frames_dropped = c.frames_dropped;
        cs.detections_emitted = c.detections_emitted;
        snap.cameras.push_back(std::move(cs));
    }

    std::sort(snap.cameras.begin(), snap.cameras.end(),
              [](const CameraMetricsSnapshot& a, const CameraMetricsSnapshot& b) {
                  return a.cam_id < b.cam_id;
              });
    return snap;
}

void MetricsRegistry::log_summary() {
    const auto snap = snapshot();
    std::ostringstream oss;
    oss << std::fixed << std::setprecision(2)
        << "[METRICS] uptime=" << (snap.uptime_ms / 1000.0) << "s"
        << " batches=" << snap.total_batches_inferred
        << " dets=" << snap.total_detections_emitted
        << " grpc_sent=" << snap.grpc_batches_sent
        << " grpc_drop=" << snap.grpc_batches_dropped
        << " subs=" << snap.active_subscribers
        << " lat(ms)[pre=" << snap.avg_preprocess_ms
        << " inf=" << snap.avg_inference_ms
        << " loc=" << snap.avg_localize_ms
        << " e2e=" << snap.avg_e2e_ms << "]";
    for (const auto& cam : snap.cameras) {
        oss << " | " << cam.cam_id << "(fps=" << cam.capture_fps
            << ",cap=" << cam.frames_captured
            << ",drop=" << cam.frames_dropped
            << ",det=" << cam.detections_emitted << ")";
    }
    std::cout << oss.str() << std::endl;
}

} // namespace vision
