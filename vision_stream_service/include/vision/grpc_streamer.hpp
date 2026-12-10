#pragma once

#include "vision/metrics.hpp"
#include "vision/ring_buffer.hpp"
#include "vision/types.hpp"

#include <atomic>
#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <unordered_map>
#include <vector>

namespace vision {

/**
 * Publishes localized, classified DetectionBatches to:
 *  1. Connected gRPC subscribers (bounded per-client RingBuffer queues, drop-oldest)
 *  2. Registered local sinks (e.g. fod-backend-car forwarder or test harnesses)
 *
 * Compiles with full gRPC server support when VISION_HAS_GRPC=1, and operates
 * cleanly in in-process/sink mode when gRPC libraries are not installed.
 */
class GrpcStreamer {
public:
    using SinkCallback = std::function<void(const DetectionBatch&)>;

    GrpcStreamer(const PipelineConfig& config,
                 std::shared_ptr<MetricsRegistry> metrics);
    ~GrpcStreamer();

    GrpcStreamer(const GrpcStreamer&) = delete;
    GrpcStreamer& operator=(const GrpcStreamer&) = delete;

    bool start();
    void stop();

    /**
     * Publish a batch to all active gRPC subscribers and local sinks.
     * Non-blocking: slow subscribers drop their oldest queued batch.
     */
    void publish(const DetectionBatch& batch);

    /**
     * Register a subscriber queue (returns subscriber_id and bounded ring).
     */
    std::pair<uint64_t, std::shared_ptr<RingBuffer<DetectionBatch>>> register_subscriber();
    void unregister_subscriber(uint64_t subscriber_id);

    /**
     * Register an in-process callback sink (e.g. for forwarding to fod-backend-car or tests).
     */
    void add_sink(SinkCallback cb);

    [[nodiscard]] bool is_running() const noexcept { return running_.load(); }
    [[nodiscard]] size_t subscriber_count() const;

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;

    std::string listen_address_;
    std::string backend_car_target_;
    bool forward_to_backend_car_{false};
    size_t max_client_queue_size_{64};
    std::shared_ptr<MetricsRegistry> metrics_;

    mutable std::mutex mutex_;
    uint64_t next_sub_id_{1};
    std::unordered_map<uint64_t, std::shared_ptr<RingBuffer<DetectionBatch>>> subscribers_;
    std::vector<SinkCallback> sinks_;
    std::atomic<bool> running_{false};
};

} // namespace vision
