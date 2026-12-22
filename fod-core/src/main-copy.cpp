#include "vision/camera_ingestor.hpp"
#include "vision/grpc_streamer.hpp"
#include "vision/inference_engine.hpp"
#include "vision/metrics.hpp"
#include "vision/preprocessor.hpp"
#include "vision/preview_streamer.hpp"
#include "vision/spatial_localizer.hpp"
#include "vision/types.hpp"

#include <yaml-cpp/yaml.h>

#include <atomic>
#include <chrono>
#include <csignal>
#include <iomanip>
#include <iostream>
#include <sstream>
#include <string>
#include <thread>
#include <vector>

namespace {

std::atomic<bool> g_shutdown_requested{false};

void handle_signal(int /*sig*/) {
    g_shutdown_requested.store(true, std::memory_order_relaxed);
}

vision::PixelFormat parse_pixel_format(const std::string& s) {
    if (s == "RGB8") return vision::PixelFormat::RGB8;
    if (s == "MONO8") return vision::PixelFormat::MONO8;
    if (s == "BAYER_RG8") return vision::PixelFormat::BAYER_RG8;
    return vision::PixelFormat::BGR8;
}

std::string make_detection_uid(const std::string& producer_id,
                               const std::string& cam_id,
                               uint64_t frame_id,
                               size_t det_idx) {
    std::ostringstream oss;
    oss << producer_id << "-" << cam_id << "-" << frame_id << "-" << det_idx;
    return oss.str();
}

bool load_cameras_yaml(const std::string& path,
                       std::vector<vision::CameraConfig>& out_cameras,
                       vision::PtpConfig& out_ptp) {
    try {
        YAML::Node root = YAML::LoadFile(path);
        if (auto ptp = root["ptp"]) {
            out_ptp.enabled = ptp["enabled"].as<bool>(true);
            out_ptp.max_offset_ns = ptp["max_offset_ns"].as<uint64_t>(50000);
            out_ptp.sync_timeout_ms = ptp["sync_timeout_ms"].as<uint32_t>(5000);
        }

        vision::CameraConfig defaults;
        if (auto def = root["defaults"]) {
            defaults.width = def["width"].as<uint32_t>(1920);
            defaults.height = def["height"].as<uint32_t>(1080);
            defaults.pixel_format = parse_pixel_format(def["pixel_format"].as<std::string>("BGR8"));
            defaults.fps = def["fps"].as<double>(15.0);
            defaults.exposure_us = def["exposure_us"].as<double>(4000.0);
            defaults.gain_db = def["gain_db"].as<double>(0.0);
            defaults.packet_size = def["packet_size"].as<uint32_t>(9000);
            defaults.packet_delay_ns = def["packet_delay_ns"].as<uint32_t>(0);
        }

        if (auto cams = root["cameras"]; cams && cams.IsSequence()) {
            for (const auto& node : cams) {
                vision::CameraConfig cam = defaults;
                cam.id = node["id"].as<std::string>();
                cam.ip = node["ip"].as<std::string>("");
                cam.serial = node["serial"].as<std::string>("");
                cam.enabled = node["enabled"].as<bool>(true);
                if (node["width"]) cam.width = node["width"].as<uint32_t>();
                if (node["height"]) cam.height = node["height"].as<uint32_t>();
                if (node["fps"]) cam.fps = node["fps"].as<double>();

                if (auto intr = node["intrinsics"]) {
                    cam.intrinsics.fx = intr["fx"].as<double>(cam.intrinsics.fx);
                    cam.intrinsics.fy = intr["fy"].as<double>(cam.intrinsics.fy);
                    cam.intrinsics.cx = intr["cx"].as<double>(cam.intrinsics.cx);
                    cam.intrinsics.cy = intr["cy"].as<double>(cam.intrinsics.cy);
                }
                if (auto ext = node["extrinsics"]) {
                    if (auto t = ext["translation_m"]; t && t.IsSequence() && t.size() == 3) {
                        cam.extrinsics.translation_m = {
                            t[0].as<double>(), t[1].as<double>(), t[2].as<double>()
                        };
                    }
                    if (auto r = ext["rotation_rpy_deg"]; r && r.IsSequence() && r.size() == 3) {
                        cam.extrinsics.rotation_rpy_deg = {
                            r[0].as<double>(), r[1].as<double>(), r[2].as<double>()
                        };
                    }
                }
                out_cameras.push_back(std::move(cam));
            }
        }
        return true;
    } catch (const std::exception& ex) {
        std::cerr << "[Config] Failed to load cameras YAML '" << path << "': " << ex.what() << "\n";
        return false;
    }
}

bool load_pipeline_yaml(const std::string& path, vision::PipelineConfig& cfg) {
    try {
        YAML::Node root = YAML::LoadFile(path);
        if (auto svc = root["service"]) {
            cfg.producer_id = svc["producer_id"].as<std::string>(cfg.producer_id);
            cfg.sysid = svc["sysid"].as<std::string>(cfg.sysid);
            cfg.mock_camera_mode = svc["mock_camera_mode"].as<bool>(cfg.mock_camera_mode);
            cfg.health_log_interval_ms = svc["health_log_interval_ms"].as<uint32_t>(cfg.health_log_interval_ms);
        }
        if (auto rb = root["ring_buffer"]) {
            cfg.per_camera_ring_capacity = rb["per_camera_capacity"].as<size_t>(cfg.per_camera_ring_capacity);
        }
        if (auto pre = root["preprocessor"]) {
            cfg.input_width = pre["input_width"].as<uint32_t>(cfg.input_width);
            cfg.input_height = pre["input_height"].as<uint32_t>(cfg.input_height);
            cfg.batch_size = pre["batch_size"].as<uint32_t>(cfg.batch_size);
            cfg.batch_flush_timeout_ms = pre["batch_flush_timeout_ms"].as<uint32_t>(cfg.batch_flush_timeout_ms);
            cfg.normalize_scale = pre["normalize_scale"].as<float>(cfg.normalize_scale);
            cfg.roi_crop_padding_px = pre["roi_crop_padding_px"].as<int32_t>(cfg.roi_crop_padding_px);
            cfg.encode_crop_jpeg = pre["encode_crop_jpeg"].as<bool>(cfg.encode_crop_jpeg);
            cfg.jpeg_quality = pre["jpeg_quality"].as<int32_t>(cfg.jpeg_quality);
        }
        if (auto inf = root["inference"]) {
            cfg.inference_backend = inf["backend"].as<std::string>(cfg.inference_backend);
            cfg.detector_model_path = inf["detector_model_path"].as<std::string>(cfg.detector_model_path);
            cfg.classifier_model_path = inf["classifier_model_path"].as<std::string>(cfg.classifier_model_path);
            cfg.detector_conf_threshold = inf["detector_conf_threshold"].as<float>(cfg.detector_conf_threshold);
            cfg.detector_nms_iou_threshold = inf["detector_nms_iou_threshold"].as<float>(cfg.detector_nms_iou_threshold);
            cfg.classifier_conf_threshold = inf["classifier_conf_threshold"].as<float>(cfg.classifier_conf_threshold);
            if (auto classes = inf["class_names"]; classes && classes.IsSequence()) {
                cfg.class_names.clear();
                for (const auto& c : classes) {
                    cfg.class_names.push_back(c.as<std::string>());
                }
            }
        }
        if (auto loc = root["localization"]) {
            cfg.ground_plane_z_m = loc["ground_plane_z_m"].as<double>(cfg.ground_plane_z_m);
            cfg.default_sd_m = loc["default_sd_m"].as<double>(cfg.default_sd_m);
            cfg.max_range_m = loc["max_range_m"].as<double>(cfg.max_range_m);
            if (auto pose = loc["default_vehicle_pose"]) {
                cfg.default_vehicle_pose.lat = pose["lat"].as<double>(0.0);
                cfg.default_vehicle_pose.lon = pose["lon"].as<double>(0.0);
                cfg.default_vehicle_pose.heading_deg = pose["heading_deg"].as<double>(0.0);
                cfg.default_vehicle_pose.velocity_mps = pose["velocity_mps"].as<double>(0.0);
                cfg.default_vehicle_pose.sd_m = cfg.default_sd_m;
            }
        }
        if (auto grpc_node = root["grpc"]) {
            cfg.grpc_listen_address = grpc_node["listen_address"].as<std::string>(cfg.grpc_listen_address);
            cfg.max_client_queue_size = grpc_node["max_client_queue_size"].as<size_t>(cfg.max_client_queue_size);
            cfg.fod_backend_car_target = grpc_node["fod_backend_car_target"].as<std::string>(cfg.fod_backend_car_target);
            cfg.forward_to_backend_car = grpc_node["forward_to_backend_car"].as<bool>(cfg.forward_to_backend_car);
        }
        return true;
    } catch (const std::exception& ex) {
        std::cerr << "[Config] Failed to load pipeline YAML '" << path << "': " << ex.what() << "\n";
        return false;
    }
}

} // namespace

int main(int argc, char** argv) {
    std::string cameras_path = "config/cameras.yaml";
    std::string pipeline_path = "config/pipeline.yaml";
    int run_seconds = 0; // 0 = run until SIGINT/SIGTERM

    for (int i = 1; i < argc; ++i) {
        const std::string arg = argv[i];
        if ((arg == "--cameras" || arg == "-c") && i + 1 < argc) {
            cameras_path = argv[++i];
        } else if ((arg == "--pipeline" || arg == "-p") && i + 1 < argc) {
            pipeline_path = argv[++i];
        } else if (arg == "--run-seconds" && i + 1 < argc) {
            run_seconds = std::stoi(argv[++i]);
        }
    }

    std::vector<vision::CameraConfig> cameras;
    vision::PtpConfig ptp_cfg;
    vision::PipelineConfig pipeline_cfg;

    if (!load_cameras_yaml(cameras_path, cameras, ptp_cfg) ||
        !load_pipeline_yaml(pipeline_path, pipeline_cfg)) {
        return 1;
    }

    std::signal(SIGINT, handle_signal);
    std::signal(SIGTERM, handle_signal);

    auto metrics = std::make_shared<vision::MetricsRegistry>();
    vision::CameraIngestor ingestor(
        cameras, ptp_cfg, pipeline_cfg.per_camera_ring_capacity,
        pipeline_cfg.mock_camera_mode, metrics);
    vision::Preprocessor preprocessor(pipeline_cfg);
    vision::InferenceEngine inference(pipeline_cfg);
    vision::SpatialLocalizer localizer(
        cameras, pipeline_cfg.ground_plane_z_m, pipeline_cfg.default_sd_m,
        pipeline_cfg.max_range_m, pipeline_cfg.default_vehicle_pose);
    vision::GrpcStreamer streamer(pipeline_cfg, metrics);

    // Plug-and-play live camera preview provider (connects to Car backend TCP bridge)
    std::vector<std::string> enabled_cam_ids;
    for (const auto& c : cameras) {
        if (c.enabled) {
            enabled_cam_ids.push_back(c.id);
        }
    }
    const char* car_stream_env = std::getenv("CAR_CAMERA_STREAM_ADDR");
    const std::string car_stream_addr =
        (car_stream_env && *car_stream_env) ? std::string(car_stream_env) : "127.0.0.1:50056";
    vision::PreviewStreamer preview_streamer(
        pipeline_cfg.producer_id, std::move(enabled_cam_ids), car_stream_addr);
    ingestor.set_preview_callback([&preview_streamer](const vision::Frame& f) {
        preview_streamer.on_frame(f);
    });

    if (!inference.initialize()) {
        std::cerr << "[Main] Failed to initialize InferenceEngine\n";
        return 1;
    }
    if (!streamer.start()) {
        std::cerr << "[Main] Failed to start GrpcStreamer\n";
        return 1;
    }
    preview_streamer.start();
    if (!ingestor.start()) {
        std::cerr << "[Main] Failed to start CameraIngestor\n";
        return 1;
    }

    std::cout << "[Main] vision_stream_service started ("
              << cameras.size() << " cameras, backend=" << inference.backend_name()
              << ", mock_cameras=" << (pipeline_cfg.mock_camera_mode ? "true" : "false")
              << ")\n";

    std::thread health_thread([&] {
        uint32_t waited_ms = 0;
        while (!g_shutdown_requested.load(std::memory_order_relaxed)) {
            std::this_thread::sleep_for(std::chrono::milliseconds(100));
            waited_ms += 100;
            if (waited_ms >= pipeline_cfg.health_log_interval_ms) {
                waited_ms = 0;
                if (!g_shutdown_requested.load(std::memory_order_relaxed)) {
                    metrics->log_summary();
                }
            }
        }
    });

    const auto start_tp = std::chrono::steady_clock::now();
    const auto rings = ingestor.ring_buffers();
    size_t rr_cursor = 0;
    uint64_t batch_seq = 0;

    while (!g_shutdown_requested.load(std::memory_order_relaxed)) {
        if (run_seconds > 0) {
            const auto elapsed_s = std::chrono::duration_cast<std::chrono::seconds>(
                std::chrono::steady_clock::now() - start_tp).count();
            if (elapsed_s >= run_seconds) {
                break;
            }
        }

        auto frames = preprocessor.collect_batch(rings, rr_cursor);
        if (frames.empty()) {
            continue;
        }

        const int64_t t_pre_start = vision::now_steady_ns();
        auto batch = preprocessor.prepare_batch(std::move(frames));
        const int64_t t_pre_end = vision::now_steady_ns();
        metrics->record_preprocess_latency_ms(
            static_cast<double>(t_pre_end - t_pre_start) / 1e6);

        const int64_t t_inf_start = vision::now_steady_ns();
        auto dets_per_frame = inference.detect_batch(batch);
        const int64_t t_inf_end = vision::now_steady_ns();
        metrics->record_inference_latency_ms(
            static_cast<double>(t_inf_end - t_inf_start) / 1e6);
        metrics->record_batch_inferred();

        const int64_t t_loc_start = vision::now_steady_ns();
        vision::DetectionBatch out_batch;
        out_batch.producer_id = pipeline_cfg.producer_id;
        out_batch.batch_seq = ++batch_seq;
        out_batch.emitted_at_ms = vision::now_epoch_ms();

        const auto pose = localizer.current_vehicle_pose();

        for (size_t i = 0; i < batch.source_frames.size(); ++i) {
            const auto& frame = batch.source_frames[i];
            const auto& raw_dets = dets_per_frame[i];
            if (raw_dets.empty()) {
                continue;
            }

            uint64_t frame_emitted = 0;
            for (size_t d = 0; d < raw_dets.size(); ++d) {
                const auto& raw = raw_dets[d];
                auto roi = preprocessor.crop_roi(frame, raw.bbox);
                auto cls = inference.classify_roi(roi, raw);
                if (cls.confidence < pipeline_cfg.classifier_conf_threshold) {
                    continue;
                }

                auto loc = localizer.localize(frame.meta.cam_id, raw.bbox);
                if (!loc.valid) {
                    continue;
                }

                vision::Detection det;
                det.uid = make_detection_uid(
                    pipeline_cfg.producer_id, frame.meta.cam_id, frame.meta.frame_id, d);
                det.cam_id = frame.meta.cam_id;
                det.sysid = pipeline_cfg.sysid;
                det.frame_id = frame.meta.frame_id;
                det.captured_at_ns = frame.meta.ptp_timestamp_ns;
                det.captured_at_ms = frame.meta.ptp_timestamp_ns / 1'000'000;
                det.bbox = raw.bbox;
                det.detector_out = raw;
                det.classification = std::move(cls);
                det.localization = std::move(loc);
                det.velocity_mps = pose.velocity_mps;
                det.crop_jpeg = preprocessor.encode_jpeg(roi);

                out_batch.detections.push_back(std::move(det));
                ++frame_emitted;
            }

            metrics->record_detections(frame.meta.cam_id, frame_emitted);
            metrics->record_e2e_latency_ms(
                static_cast<double>(vision::now_steady_ns() - frame.meta.ingest_timestamp_ns) / 1e6);
        }

        const int64_t t_loc_end = vision::now_steady_ns();
        metrics->record_localize_latency_ms(
            static_cast<double>(t_loc_end - t_loc_start) / 1e6);

        if (!out_batch.detections.empty()) {
            streamer.publish(out_batch);
        }
    }

    g_shutdown_requested.store(true);
    ingestor.set_preview_callback(nullptr);
    preview_streamer.stop();
    ingestor.stop();
    streamer.stop();
    if (health_thread.joinable()) {
        health_thread.join();
    }
    metrics->log_summary();
    std::cout << "[Main] Shutdown complete.\n";
    return 0;
}
