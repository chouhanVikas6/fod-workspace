#pragma once

#include <atomic>
#include <cstdint>
#include <mutex>
#include <string>
#include <unordered_map>
#include <vector>

namespace vision {

struct CameraMetricsSnapshot {
    std::string cam_id;
    bool connected{false};
    double capture_fps{0.0};
    uint64_t frames_captured{0};
    uint64_t frames_dropped{0};
    uint64_t detections_emitted{0};
};

struct MetricsSnapshot {
    int64_t uptime_ms{0};
    double avg_preprocess_ms{0.0};
    double avg_inference_ms{0.0};
    double avg_localize_ms{0.0};
    double avg_e2e_ms{0.0};
    uint64_t total_batches_inferred{0};
    uint64_t total_detections_emitted{0};
    uint64_t grpc_batches_sent{0};
    uint64_t grpc_batches_dropped{0};
    uint64_t active_subscribers{0};
    std::vector<CameraMetricsSnapshot> cameras;
};

class MetricsRegistry {
public:
    MetricsRegistry();

    void register_camera(const std::string& cam_id);
    void set_camera_connected(const std::string& cam_id, bool connected);
    void record_frame_captured(const std::string& cam_id);
    void record_frame_dropped(const std::string& cam_id);
    void record_detections(const std::string& cam_id, uint64_t count);

    void record_preprocess_latency_ms(double ms);
    void record_inference_latency_ms(double ms);
    void record_localize_latency_ms(double ms);
    void record_e2e_latency_ms(double ms);
    void record_batch_inferred();

    void record_grpc_batch_sent();
    void record_grpc_batch_dropped();
    void set_active_subscribers(uint64_t count);

    [[nodiscard]] MetricsSnapshot snapshot();
    void log_summary();

private:
    struct CameraCounters {
        bool connected{false};
        uint64_t frames_captured{0};
        uint64_t frames_dropped{0};
        uint64_t detections_emitted{0};
        uint64_t last_fps_frames{0};
        int64_t last_fps_ts_ns{0};
        double last_fps{0.0};
    };

    struct MovingAverage {
        double sum{0.0};
        uint64_t count{0};
        void add(double v) {
            sum += v;
            ++count;
        }
        [[nodiscard]] double avg() const noexcept {
            return count > 0 ? (sum / static_cast<double>(count)) : 0.0;
        }
    };

    int64_t started_at_ns_{0};
    mutable std::mutex mutex_;
    std::unordered_map<std::string, CameraCounters> cameras_;
    MovingAverage preprocess_ms_;
    MovingAverage inference_ms_;
    MovingAverage localize_ms_;
    MovingAverage e2e_ms_;
    std::atomic<uint64_t> total_batches_inferred_{0};
    std::atomic<uint64_t> total_detections_emitted_{0};
    std::atomic<uint64_t> grpc_batches_sent_{0};
    std::atomic<uint64_t> grpc_batches_dropped_{0};
    std::atomic<uint64_t> active_subscribers_{0};
};

} // namespace vision
