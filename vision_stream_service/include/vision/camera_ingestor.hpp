#pragma once

#include "vision/metrics.hpp"
#include "vision/ring_buffer.hpp"
#include "vision/types.hpp"

#include <atomic>
#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>

namespace vision {

struct PtpConfig {
    bool enabled{true};
    uint64_t max_offset_ns{50000};
    uint32_t sync_timeout_ms{5000};
};

/**
 * Manages acquisition from up to 30 LUCID GigE Vision cameras via Arena SDK,
 * or synthetic camera threads when mock_mode is enabled.
 *
 * Each camera owns an acquisition thread pushing frames into a bounded
 * per-camera RingBuffer<Frame> with drop-oldest semantics so GigE buffers
 * are always requeued promptly.
 */
class CameraIngestor {
public:
    CameraIngestor(std::vector<CameraConfig> cameras,
                   PtpConfig ptp_cfg,
                   size_t ring_capacity,
                   bool mock_mode,
                   std::shared_ptr<MetricsRegistry> metrics);
    ~CameraIngestor();

    CameraIngestor(const CameraIngestor&) = delete;
    CameraIngestor& operator=(const CameraIngestor&) = delete;

    bool start();
    void stop();

    [[nodiscard]] bool is_running() const noexcept { return running_.load(); }
    [[nodiscard]] const std::vector<CameraConfig>& cameras() const noexcept { return cameras_; }
    [[nodiscard]] std::vector<std::shared_ptr<RingBuffer<Frame>>> ring_buffers() const;
    [[nodiscard]] std::shared_ptr<RingBuffer<Frame>> ring_buffer_for(const std::string& cam_id) const;

    using PreviewCallback = std::function<void(const Frame&)>;
    void set_preview_callback(PreviewCallback cb);

private:
    void notify_preview(const Frame& frame);
    void run_mock_camera_loop(const CameraConfig& cam, std::shared_ptr<RingBuffer<Frame>> ring);
    void run_arena_camera_loop(const CameraConfig& cam, std::shared_ptr<RingBuffer<Frame>> ring);

    std::vector<CameraConfig> cameras_;
    PtpConfig ptp_cfg_;
    size_t ring_capacity_{8};
    bool mock_mode_{true};
    std::shared_ptr<MetricsRegistry> metrics_;

    std::unordered_map<std::string, std::shared_ptr<RingBuffer<Frame>>> rings_;
    std::vector<std::thread> workers_;
    std::atomic<bool> running_{false};

    std::atomic<bool> has_preview_cb_{false};
    std::mutex preview_cb_mu_;
    PreviewCallback preview_cb_;
};

} // namespace vision
