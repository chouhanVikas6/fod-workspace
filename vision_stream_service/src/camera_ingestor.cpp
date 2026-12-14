#include "vision/camera_ingestor.hpp"

#include <algorithm>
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

void CameraIngestor::set_preview_callback(PreviewCallback cb) {
    std::lock_guard<std::mutex> lock(preview_cb_mu_);
    preview_cb_ = std::move(cb);
    has_preview_cb_.store(static_cast<bool>(preview_cb_), std::memory_order_release);
}

void CameraIngestor::notify_preview(const Frame& frame) {
    if (!has_preview_cb_.load(std::memory_order_acquire)) {
        return;
    }
    PreviewCallback cb;
    {
        std::lock_guard<std::mutex> lock(preview_cb_mu_);
        cb = preview_cb_;
    }
    if (cb) {
        cb(frame);
    }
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

        notify_preview(frame);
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
    while (running_.load(std::memory_order_relaxed)) {
        Arena::ISystem* pSystem = nullptr;
        Arena::IDevice* pDevice = nullptr;
        try {
            pSystem = Arena::OpenSystem();
            pSystem->UpdateDevices(1000);
            auto devices = pSystem->GetDevices();

            for (auto& info : devices) {
                const std::string dev_ip = info.IpAddressStr().c_str();
                const std::string dev_serial = info.SerialNumber().c_str();
                if ((!cam.ip.empty() && dev_ip == cam.ip) ||
                    (!cam.serial.empty() && dev_serial == cam.serial)) {
                    pDevice = pSystem->CreateDevice(info);
                    std::cout << "[CameraIngestor] Opened LUCID " << cam.id
                              << " (model=" << info.ModelName().c_str()
                              << ", serial=" << dev_serial
                              << ", ip=" << dev_ip << ")\n";
                    break;
                }
            }

            if (!pDevice) {
                std::cerr << "[CameraIngestor] LUCID camera not found or busy: " << cam.id
                          << " (serial=" << cam.serial << ", ip=" << cam.ip
                          << "); retrying in 2s...\n";
                Arena::CloseSystem(pSystem);
                for (int i = 0; i < 20 && running_.load(std::memory_order_relaxed); ++i) {
                    std::this_thread::sleep_for(std::chrono::milliseconds(100));
                }
                continue;
            }

            auto* nodeMap = pDevice->GetNodeMap();
            // Reset camera parameters to factory defaults before applying config
            try {
                Arena::SetNodeValue<GenICam::gcstring>(nodeMap, "UserSetSelector", "Default");
                Arena::ExecuteNode(nodeMap, "UserSetLoad");
            } catch (...) {}

            // Use 2x2 decimation when available (preserves Bayer color while reducing bandwidth 4x)
            try {
                Arena::SetNodeValue<int64_t>(nodeMap, "DecimationHorizontal", 2);
                Arena::SetNodeValue<int64_t>(nodeMap, "DecimationVertical", 2);
            } catch (...) {}

            // Prefer BayerRG8 (1 byte/px = 3x lower GigE bandwidth than BGR8)
            PixelFormat active_pf = PixelFormat::BAYER_RG8;
            uint32_t active_channels = 1;
            try {
                Arena::SetNodeValue<GenICam::gcstring>(nodeMap, "PixelFormat", "BayerRG8");
            } catch (...) {
                try {
                    Arena::SetNodeValue<GenICam::gcstring>(nodeMap, "PixelFormat", "BGR8");
                    active_pf = PixelFormat::BGR8;
                    active_channels = 3;
                } catch (...) {
                    const std::string cur_pf =
                        Arena::GetNodeValue<GenICam::gcstring>(nodeMap, "PixelFormat").c_str();
                    if (cur_pf == "BGR8") {
                        active_pf = PixelFormat::BGR8;
                        active_channels = 3;
                    } else if (cur_pf == "RGB8") {
                        active_pf = PixelFormat::RGB8;
                        active_channels = 3;
                    } else if (cur_pf == "Mono8") {
                        active_pf = PixelFormat::MONO8;
                        active_channels = 1;
                    }
                }
            }

            try {
                Arena::SetNodeValue<bool>(nodeMap, "AcquisitionFrameRateEnable", true);
                Arena::SetNodeValue<double>(nodeMap, "AcquisitionFrameRate",
                                            cam.fps > 1.0 ? std::min(cam.fps, 30.0) : 15.0);
            } catch (...) {}
            try {
                Arena::SetNodeValue<GenICam::gcstring>(nodeMap, "ExposureAuto", "Continuous");
            } catch (...) {}
            try {
                Arena::SetNodeValue<GenICam::gcstring>(nodeMap, "GainAuto", "Continuous");
            } catch (...) {}
            try {
                Arena::SetNodeValue<GenICam::gcstring>(nodeMap, "BalanceWhiteAuto", "Continuous");
            } catch (...) {}

            auto* tlStreamMap = pDevice->GetTLStreamNodeMap();
            try {
                Arena::SetNodeValue<bool>(tlStreamMap, "StreamAutoNegotiatePacketSize", true);
            } catch (...) {
                try {
                    Arena::SetNodeValue<int64_t>(nodeMap, "GevSCPSPacketSize", 1500);
                } catch (...) {}
            }
            try {
                Arena::SetNodeValue<bool>(tlStreamMap, "StreamPacketResendEnable", true);
            } catch (...) {}
            if (ptp_cfg_.enabled) {
                try {
                    Arena::SetNodeValue<bool>(nodeMap, "PtpEnable", true);
                } catch (...) {}
            }
            Arena::SetNodeValue<GenICam::gcstring>(
                tlStreamMap, "StreamBufferHandlingMode", "NewestOnly");

            pDevice->StartStream();
            if (metrics_) {
                metrics_->set_camera_connected(cam.id, true);
            }
            std::cout << "[CameraIngestor] Streaming started on " << cam.id
                      << " (pf=" << (active_pf == PixelFormat::BAYER_RG8 ? "BayerRG8"
                                     : active_pf == PixelFormat::BGR8 ? "BGR8"
                                     : active_pf == PixelFormat::RGB8 ? "RGB8" : "Mono8")
                      << ")\n";

            uint64_t seq = 0;
            uint64_t incomplete_count = 0;
            auto last_warn = std::chrono::steady_clock::now();
            while (running_.load(std::memory_order_relaxed)) {
                Arena::IImage* pImage = nullptr;
                try {
                    pImage = pDevice->GetImage(1000);
                } catch (const GenICam::TimeoutException&) {
                    continue;
                }
                if (!pImage) {
                    continue;
                }

                const bool incomplete = pImage->IsIncomplete();
                const uint32_t w = static_cast<uint32_t>(pImage->GetWidth());
                const uint32_t h = static_cast<uint32_t>(pImage->GetHeight());
                const size_t expected_size = static_cast<size_t>(w) * h * active_channels;
                const size_t filled_size = pImage->GetSizeFilled();

                if (incomplete) {
                    ++incomplete_count;
                    if (std::chrono::steady_clock::now() - last_warn >= std::chrono::seconds(3)) {
                        std::cerr << "[CameraIngestor] " << cam.id << " incomplete frames="
                                  << incomplete_count << " (filled=" << filled_size
                                  << "/" << expected_size << ")\n";
                        last_warn = std::chrono::steady_clock::now();
                    }
                }

                if (w == 0 || h == 0 || filled_size == 0) {
                    pDevice->RequeueBuffer(pImage);
                    continue;
                }

                auto buf = std::make_shared<std::vector<uint8_t>>(expected_size, 0);
                std::memcpy(buf->data(), pImage->GetData(), std::min(filled_size, expected_size));

                Frame frame;
                frame.meta.cam_id = cam.id;
                frame.meta.frame_id = ++seq;
                frame.meta.ptp_timestamp_ns = static_cast<int64_t>(pImage->GetTimestampNs());
                frame.meta.ingest_timestamp_ns = now_steady_ns();
                frame.meta.width = w;
                frame.meta.height = h;
                frame.meta.channels = active_channels;
                frame.meta.stride_bytes = w * active_channels;
                frame.meta.pixel_format = active_pf;
                frame.data = std::move(buf);

                pDevice->RequeueBuffer(pImage);

                if (!incomplete) {
                    notify_preview(frame);
                    const bool dropped = ring->push(std::move(frame));
                    if (metrics_) {
                        metrics_->record_frame_captured(cam.id);
                        if (dropped) {
                            metrics_->record_frame_dropped(cam.id);
                        }
                    }
                }
            }

            pDevice->StopStream();
            pSystem->DestroyDevice(pDevice);
            Arena::CloseSystem(pSystem);
            break;
        } catch (const GenICam::GenericException& ex) {
            std::cerr << "[CameraIngestor] Arena GenICam error on " << cam.id
                      << ": " << ex.what() << " (retrying in 2s)\n";
            if (pDevice && pSystem) {
                try { pSystem->DestroyDevice(pDevice); } catch (...) {}
            }
            if (pSystem) {
                try { Arena::CloseSystem(pSystem); } catch (...) {}
            }
            for (int i = 0; i < 20 && running_.load(std::memory_order_relaxed); ++i) {
                std::this_thread::sleep_for(std::chrono::milliseconds(100));
            }
        } catch (const std::exception& ex) {
            std::cerr << "[CameraIngestor] Arena SDK error on " << cam.id
                      << ": " << ex.what() << " (retrying in 2s)\n";
            if (pDevice && pSystem) {
                try { pSystem->DestroyDevice(pDevice); } catch (...) {}
            }
            if (pSystem) {
                try { Arena::CloseSystem(pSystem); } catch (...) {}
            }
            for (int i = 0; i < 20 && running_.load(std::memory_order_relaxed); ++i) {
                std::this_thread::sleep_for(std::chrono::milliseconds(100));
            }
        }
    }
#else
    std::cerr << "[CameraIngestor] Built without VISION_ENABLE_ARENA_SDK; "
              << "falling back to mock mode for camera " << cam.id << "\n";
    run_mock_camera_loop(cam, std::move(ring));
#endif
}

} // namespace vision
