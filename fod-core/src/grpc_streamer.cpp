#include "vision/grpc_streamer.hpp"

#include <iostream>
#include <thread>

#ifdef VISION_HAS_GRPC
#include <grpcpp/grpcpp.h>
#include "vision_stream.grpc.pb.h"
#endif

namespace vision {

#ifdef VISION_HAS_GRPC
namespace {

vision::stream::v1::DetectionBatchMessage to_proto_batch(
    const DetectionBatch& batch,
    const vision::stream::v1::SubscribeRequest& req) {
    vision::stream::v1::DetectionBatchMessage msg;
    msg.set_producer_id(batch.producer_id);
    msg.set_batch_seq(batch.batch_seq);
    msg.set_emitted_at_ms(batch.emitted_at_ms);

    for (const auto& det : batch.detections) {
        if (det.classification.confidence < req.min_confidence()) {
            continue;
        }
        if (req.camera_ids_size() > 0) {
            bool matched = false;
            for (const auto& cid : req.camera_ids()) {
                if (cid == det.cam_id) {
                    matched = true;
                    break;
                }
            }
            if (!matched) {
                continue;
            }
        }

        auto* out = msg.add_detections();
        out->set_uid(det.uid);
        out->set_cam_id(det.cam_id);
        out->set_sysid(det.sysid);
        out->set_frame_id(det.frame_id);
        out->set_captured_at_ns(det.captured_at_ns);
        out->set_captured_at_ms(det.captured_at_ms);

        auto* box = out->mutable_bbox();
        box->set_x(det.bbox.x);
        box->set_y(det.bbox.y);
        box->set_width(det.bbox.width);
        box->set_height(det.bbox.height);

        out->set_class_id(det.classification.class_id);
        out->set_class_name(det.classification.class_name);
        out->set_det_confidence(det.detector_out.confidence);
        out->set_cls_confidence(det.classification.confidence);

        auto* loc = out->mutable_location();
        loc->set_x_m(det.localization.local_x_m);
        loc->set_y_m(det.localization.local_y_m);
        loc->set_z_m(det.localization.local_z_m);
        loc->set_lat(det.localization.lat);
        loc->set_lon(det.localization.lon);
        loc->set_sd_m(det.localization.sd_m);

        out->set_size_m(det.localization.estimated_size_m);
        out->set_velocity_mps(det.velocity_mps);
        if (req.include_crop_jpeg() && !det.crop_jpeg.empty()) {
            out->set_crop_jpeg(det.crop_jpeg.data(), det.crop_jpeg.size());
        }
    }
    return msg;
}

class VisionStreamServiceImpl final : public vision::stream::v1::VisionStreamService::Service {
public:
    VisionStreamServiceImpl(GrpcStreamer* owner,
                            std::shared_ptr<MetricsRegistry> metrics)
        : owner_(owner), metrics_(std::move(metrics)) {}

    grpc::Status SubscribeDetections(
        grpc::ServerContext* context,
        const vision::stream::v1::SubscribeRequest* request,
        grpc::ServerWriter<vision::stream::v1::DetectionBatchMessage>* writer) override {
        auto [sub_id, queue] = owner_->register_subscriber();
        while (!context->IsCancelled() && owner_->is_running()) {
            auto batch = queue->pop_wait_for(std::chrono::milliseconds(100));
            if (!batch.has_value()) {
                continue;
            }
            auto proto_msg = to_proto_batch(*batch, *request);
            if (proto_msg.detections_size() == 0) {
                continue;
            }
            if (!writer->Write(proto_msg)) {
                break;
            }
        }
        owner_->unregister_subscriber(sub_id);
        return grpc::Status::OK;
    }

    grpc::Status GetHealth(
        grpc::ServerContext* /*context*/,
        const vision::stream::v1::HealthRequest* /*request*/,
        vision::stream::v1::HealthResponse* response) override {
        if (!metrics_) {
            return grpc::Status::OK;
        }
        const auto snap = metrics_->snapshot();
        response->set_uptime_ms(snap.uptime_ms);
        response->set_avg_preprocess_ms(snap.avg_preprocess_ms);
        response->set_avg_inference_ms(snap.avg_inference_ms);
        response->set_avg_localize_ms(snap.avg_localize_ms);
        response->set_avg_e2e_ms(snap.avg_e2e_ms);
        response->set_active_subscribers(snap.active_subscribers);
        for (const auto& cam : snap.cameras) {
            auto* c = response->add_cameras();
            c->set_cam_id(cam.cam_id);
            c->set_connected(cam.connected);
            c->set_capture_fps(cam.capture_fps);
            c->set_frames_captured(cam.frames_captured);
            c->set_frames_dropped(cam.frames_dropped);
            c->set_detections_emitted(cam.detections_emitted);
        }
        return grpc::Status::OK;
    }

private:
    GrpcStreamer* owner_;
    std::shared_ptr<MetricsRegistry> metrics_;
};

} // namespace
#endif

struct GrpcStreamer::Impl {
#ifdef VISION_HAS_GRPC
    std::unique_ptr<VisionStreamServiceImpl> service;
    std::unique_ptr<grpc::Server> server;
    std::thread server_thread;
#endif
};

GrpcStreamer::GrpcStreamer(const PipelineConfig& config,
                           std::shared_ptr<MetricsRegistry> metrics)
    : impl_(std::make_unique<Impl>()),
      listen_address_(config.grpc_listen_address),
      backend_car_target_(config.fod_backend_car_target),
      forward_to_backend_car_(config.forward_to_backend_car),
      max_client_queue_size_(config.max_client_queue_size > 0 ? config.max_client_queue_size : 16),
      metrics_(std::move(metrics)) {}

GrpcStreamer::~GrpcStreamer() {
    stop();
}

bool GrpcStreamer::start() {
    if (running_.exchange(true)) {
        return true;
    }

#ifdef VISION_HAS_GRPC
    impl_->service = std::make_unique<VisionStreamServiceImpl>(this, metrics_);
    grpc::ServerBuilder builder;
    builder.AddListeningPort(listen_address_, grpc::InsecureServerCredentials());
    builder.RegisterService(impl_->service.get());
    impl_->server = builder.BuildAndStart();
    if (!impl_->server) {
        std::cerr << "[GrpcStreamer] Failed to bind gRPC server on " << listen_address_ << "\n";
        running_.store(false);
        return false;
    }
    impl_->server_thread = std::thread([this] { impl_->server->Wait(); });
    std::cout << "[GrpcStreamer] gRPC VisionStreamService listening on "
              << listen_address_ << "\n";
#else
    std::cout << "[GrpcStreamer] Running in local/in-process mode (build with "
              << "-DVISION_ENABLE_GRPC=ON to bind " << listen_address_ << ")\n";
#endif
    return true;
}

void GrpcStreamer::stop() {
    if (!running_.exchange(false)) {
        return;
    }

    {
        std::lock_guard<std::mutex> lock(mutex_);
        for (auto& [_, q] : subscribers_) {
            q->close();
        }
        subscribers_.clear();
    }
    if (metrics_) {
        metrics_->set_active_subscribers(0);
    }

#ifdef VISION_HAS_GRPC
    if (impl_->server) {
        impl_->server->Shutdown();
    }
    if (impl_->server_thread.joinable()) {
        impl_->server_thread.join();
    }
    impl_->server.reset();
    impl_->service.reset();
#endif
}

std::pair<uint64_t, std::shared_ptr<RingBuffer<DetectionBatch>>> GrpcStreamer::register_subscriber() {
    auto queue = std::make_shared<RingBuffer<DetectionBatch>>(max_client_queue_size_);
    uint64_t id = 0;
    size_t count = 0;
    {
        std::lock_guard<std::mutex> lock(mutex_);
        id = next_sub_id_++;
        subscribers_.emplace(id, queue);
        count = subscribers_.size();
    }
    if (metrics_) {
        metrics_->set_active_subscribers(count);
    }
    return {id, queue};
}

void GrpcStreamer::unregister_subscriber(uint64_t subscriber_id) {
    size_t count = 0;
    {
        std::lock_guard<std::mutex> lock(mutex_);
        auto it = subscribers_.find(subscriber_id);
        if (it != subscribers_.end()) {
            it->second->close();
            subscribers_.erase(it);
        }
        count = subscribers_.size();
    }
    if (metrics_) {
        metrics_->set_active_subscribers(count);
    }
}

void GrpcStreamer::add_sink(SinkCallback cb) {
    std::lock_guard<std::mutex> lock(mutex_);
    sinks_.push_back(std::move(cb));
}

size_t GrpcStreamer::subscriber_count() const {
    std::lock_guard<std::mutex> lock(mutex_);
    return subscribers_.size();
}

void GrpcStreamer::publish(const DetectionBatch& batch) {
    if (batch.detections.empty()) {
        return;
    }

    std::vector<std::shared_ptr<RingBuffer<DetectionBatch>>> subs;
    std::vector<SinkCallback> sinks;
    {
        std::lock_guard<std::mutex> lock(mutex_);
        subs.reserve(subscribers_.size());
        for (const auto& [_, q] : subscribers_) {
            subs.push_back(q);
        }
        sinks = sinks_;
    }

    for (auto& q : subs) {
        const bool dropped = q->push(batch);
        if (metrics_) {
            if (dropped) {
                metrics_->record_grpc_batch_dropped();
            } else {
                metrics_->record_grpc_batch_sent();
            }
        }
    }

    for (const auto& cb : sinks) {
        cb(batch);
    }
}

} // namespace vision
