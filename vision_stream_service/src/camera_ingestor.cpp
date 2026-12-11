#include "vision/camera_ingestor.hpp"

#include <chrono>
#include <cstring>
#include <iostream>

#ifdef VISION_HAS_ARENA_SDK
#include "ArenaApi.h"
#endif

namespace vision {

CameraIngestor::CameraIngestor(std::vector<CameraConfig> cameras,
                               PtpConfig ptp_cfg,
                               size_t ring_capacity,
                               bool mock_mode,
                               std::shared_ptr<MetricsRegistry> metrics)
    : cameras_(std::move(cameras)),
      ptp_cfg_(ptp_cfg),
      ring_capacity_(ring_capacity),
      mock_mode_(mock_mode),
      metrics_(std::move(metrics)) {
    for (const auto& cam : cameras_) {
        if (!cam.enabled) {
            continue;
        }
        rings_.emplace(cam.id, std::make_shared<RingBuffer<Frame>>(ring_capacity_));
        if (metrics_) {
            metrics_->register_camera(cam.id);
        }
    }
}

CameraIngestor::~CameraIngestor() {
    stop();
}

bool CameraIngestor::start() {
    if (running_.exchange(true)) {
        return true;
    }

    for (const auto& cam : cameras_) {
        if (!cam.enabled) {
            continue;
        }
        auto it = rings_.find(cam.id);
        if (it == rings_.end()) {
            continue;
        }
        auto ring = it->second;
        if (mock_mode_) {
            workers_.emplace_back(&CameraIngestor::run_mock_camera_loop, this, cam, ring);
        } else {
            workers_.emplace_back(&CameraIngestor::run_arena_camera_loop, this, cam, ring);
        }
    }
    return true;
}

void CameraIngestor::stop() {
    if (!running_.exchange(false)) {
        return;
    }
    for (auto& [_, ring] : rings_) {
        ring->close();
    }
    for (auto& t : workers_) {
        if (t.joinable()) {
            t.join();
        }
    }
    workers_.clear();
    for (const auto& cam : cameras_) {
        if (metrics_) {
            metrics_->set_camera_connected(cam.id, false);
        }
    }
}

std::vector<std::shared_ptr<RingBuffer<Frame>>> CameraIngestor::ring_buffers() const {
    std::vector<std::shared_ptr<RingBuffer<Frame>>> out;
    out.reserve(rings_.size());
    for (const auto& cam : cameras_) {
        auto it = rings_.find(cam.id);
        if (it != rings_.end()) {
            out.push_back(it->second);
        }
    }
    return out;
}

std::shared_ptr<RingBuffer<Frame>> CameraIngestor::ring_buffer_for(
    const std::string& cam_id) const {
    auto it = rings_.find(cam_id);
    return (it != rings_.end()) ? it->second : nullptr;
}

void CameraIngestor::run_mock_camera_loop(const CameraConfig& cam,
                                          std::shared_ptr<RingBuffer<Frame>> ring) {
    if (metrics_) {
        metrics_->set_camera_connected(cam.id, true);
    }

    const double fps = cam.fps > 0.1 ? cam.fps : 15.0;
    const auto frame_period = std::chrono::microseconds(
        static_cast<int64_t>(1'000'000.0 / fps));
    const uint32_t channels = (cam.pixel_format == PixelFormat::MONO8) ? 1U : 3U;
    const size_t byte_size = static_cast<size_t>(cam.width) * cam.height * channels;

    uint64_t seq = 0;
    while (running_.load(std::memory_order_relaxed)) {
        const auto loop_start = std::chrono::steady_clock::now();

        auto buf = std::make_shared<std::vector<uint8_t>>(byte_size, 42);
        // Embed a bright synthetic FOD patch near lower-center so mock/OpenCV paths have a real feature
        if (channels == 3 && cam.width >= 160 && cam.height >= 160) {
            const uint32_t cx = cam.width / 2 + static_cast<uint32_t>((seq * 17) % 120) - 60;
            const uint32_t cy = (cam.height * 2) / 3;
            for (uint32_t dy = 0; dy < 32 && (cy + dy) < cam.height; ++dy) {
                for (uint32_t dx = 0; dx < 32 && (cx + dx) < cam.width; ++dx) {
                    const size_t idx = (static_cast<size_t>(cy + dy) * cam.width + (cx + dx)) * 3;
                    (*buf)[idx + 0] = 20;
                    (*buf)[idx + 1] = 220;
                    (*buf)[idx + 2] = 240;
                }
            }
        }

        Frame frame;
        frame.meta.cam_id = cam.id;
        frame.meta.frame_id = ++seq;
        frame.meta.ptp_timestamp_ns = now_epoch_ns();
        frame.meta.ingest_timestamp_ns = now_steady_ns();
        frame.meta.width = cam.width;
        frame.meta.height = cam.height;
        frame.meta.channels = channels;
        frame.meta.stride_bytes = cam.width * channels;
        frame.meta.pixel_format = cam.pixel_format;
        frame.data = std::move(buf);

        const bool dropped = ring->push(std::move(frame));
        if (metrics_) {
            metrics_->record_frame_captured(cam.id);
            if (dropped) {
                metrics_->record_frame_dropped(cam.id);
            }
        }

        const auto elapsed = std::chrono::steady_clock::now() - loop_start;
        if (elapsed < frame_period) {
            std::this_thread::sleep_for(frame_period - elapsed);
        }
    }
}

void CameraIngestor::run_arena_camera_loop(const CameraConfig& cam,
                                           std::shared_ptr<RingBuffer<Frame>> ring) {
#ifdef VISION_HAS_ARENA_SDK
    Arena::ISystem* pSystem = nullptr;
    Arena::IDevice* pDevice = nullptr;
    try {
        pSystem = Arena::OpenSystem();
        pSystem->UpdateDevices(1000);
        auto devices = pSystem->GetDevices();

        for (const auto& info : devices) {
            if (info.IpAddressStr().c_str() == cam.ip ||
                info.SerialNumber().c_str() == cam.serial) {
                pDevice = pSystem->CreateDevice(info);
                break;
            }
        }

        if (!pDevice) {
            std::cerr << "[CameraIngestor] LUCID camera not found: " << cam.id
                      << " (" << cam.ip << ")\n";
            Arena::CloseSystem(pSystem);
            return;
        }

        auto* nodeMap = pDevice->GetNodeMap();
        Arena::SetNodeValue<GenICam::gcstring>(nodeMap, "PixelFormat", "BGR8");
        Arena::SetNodeValue<int64_t>(nodeMap, "GevSCPSPacketSize", cam.packet_size);
        if (ptp_cfg_.enabled) {
            Arena::SetNodeValue<bool>(nodeMap, "PtpEnable", true);
        }
        Arena::SetNodeValue<GenICam::gcstring>(
            pDevice->GetTLStreamNodeMap(), "StreamBufferHandlingMode", "NewestOnly");

        pDevice->StartStream();
        if (metrics_) {
            metrics_->set_camera_connected(cam.id, true);
        }

        uint64_t seq = 0;
        while (running_.load(std::memory_order_relaxed)) {
            Arena::IImage* pImage = pDevice->GetImage(1000);
            if (!pImage || pImage->IsIncomplete()) {
                if (pImage) {
                    pDevice->RequeueBuffer(pImage);
                }
                continue;
            }

            const size_t size = pImage->GetSizeFilled();
            auto buf = std::make_shared<std::vector<uint8_t>>(size);
            std::memcpy(buf->data(), pImage->GetData(), size);

            Frame frame;
            frame.meta.cam_id = cam.id;
            frame.meta.frame_id = ++seq;
            frame.meta.ptp_timestamp_ns = static_cast<int64_t>(pImage->GetTimestampNs());
            frame.meta.ingest_timestamp_ns = now_steady_ns();
            frame.meta.width = static_cast<uint32_t>(pImage->GetWidth());
            frame.meta.height = static_cast<uint32_t>(pImage->GetHeight());
            frame.meta.channels = 3;
            frame.meta.stride_bytes = frame.meta.width * 3;
            frame.meta.pixel_format = PixelFormat::BGR8;
            frame.data = std::move(buf);

            pDevice->RequeueBuffer(pImage);

            const bool dropped = ring->push(std::move(frame));
            if (metrics_) {
                metrics_->record_frame_captured(cam.id);
                if (dropped) {
                    metrics_->record_frame_dropped(cam.id);
                }
            }
        }

        pDevice->StopStream();
        pSystem->DestroyDevice(pDevice);
        Arena::CloseSystem(pSystem);
    } catch (const std::exception& ex) {
        std::cerr << "[CameraIngestor] Arena SDK error on " << cam.id
                  << ": " << ex.what() << "\n";
        if (pDevice && pSystem) {
            pSystem->DestroyDevice(pDevice);
        }
        if (pSystem) {
            Arena::CloseSystem(pSystem);
        }
    }
#else
    std::cerr << "[CameraIngestor] Built without VISION_ENABLE_ARENA_SDK; "
              << "falling back to mock mode for camera " << cam.id << "\n";
    run_mock_camera_loop(cam, std::move(ring));
#endif
}

} // namespace vision
