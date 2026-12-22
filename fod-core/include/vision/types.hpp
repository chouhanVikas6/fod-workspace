#pragma once

#include <array>
#include <chrono>
#include <cstdint>
#include <memory>
#include <optional>
#include <string>
#include <vector>

namespace vision {

enum class PixelFormat : uint8_t {
    BGR8 = 0,
    RGB8 = 1,
    MONO8 = 2,
    BAYER_RG8 = 3
};

struct CameraIntrinsics {
    double fx{1420.0};
    double fy{1420.0};
    double cx{960.0};
    double cy{540.0};
    std::array<double, 5> dist_coeffs{0.0, 0.0, 0.0, 0.0, 0.0};
};

struct CameraExtrinsics {
    // Camera optical center in vehicle body frame (x=forward, y=left, z=up from ground)
    std::array<double, 3> translation_m{0.0, 0.0, 2.0};
    // Euler angles (roll, pitch, yaw) in degrees: camera-to-vehicle orientation
    // Pitch > 0 tilts the camera downward toward the ground plane.
    std::array<double, 3> rotation_rpy_deg{0.0, 30.0, 0.0};
};

struct CameraConfig {
    std::string id;
    std::string ip;
    std::string serial;
    bool enabled{true};
    uint32_t width{1920};
    uint32_t height{1080};
    PixelFormat pixel_format{PixelFormat::BGR8};
    double fps{15.0};
    double exposure_us{4000.0};
    double gain_db{0.0};
    uint32_t packet_size{9000};
    uint32_t packet_delay_ns{0};
    CameraIntrinsics intrinsics;
    CameraExtrinsics extrinsics;
};

struct VehiclePose {
    double lat{0.0};
    double lon{0.0};
    double heading_deg{0.0}; // 0 = North, 90 = East (clockwise)
    double velocity_mps{0.0};
    double sd_m{0.25};
    int64_t timestamp_ms{0};
};

struct FrameMeta {
    std::string cam_id;
    uint64_t frame_id{0};
    int64_t ptp_timestamp_ns{0};
    int64_t ingest_timestamp_ns{0};
    uint32_t width{0};
    uint32_t height{0};
    uint32_t channels{3};
    uint32_t stride_bytes{0};
    PixelFormat pixel_format{PixelFormat::BGR8};
};

struct Frame {
    FrameMeta meta;
    std::shared_ptr<std::vector<uint8_t>> data;

    [[nodiscard]] bool valid() const noexcept {
        return data != nullptr && !data->empty() && meta.width > 0 && meta.height > 0;
    }
};

struct LetterboxInfo {
    float scale{1.0f};
    int pad_x{0};
    int pad_y{0};
    uint32_t src_width{0};
    uint32_t src_height{0};
    uint32_t dst_width{0};
    uint32_t dst_height{0};
};

struct PreprocessedBatch {
    std::vector<Frame> source_frames;
    std::vector<LetterboxInfo> letterboxes;
    // NCHW float32 contiguous tensor: [N, 3, dst_height, dst_width]
    std::vector<float> tensor_nchw;
    uint32_t batch_size{0};
    uint32_t input_width{0};
    uint32_t input_height{0};
    int64_t created_at_ns{0};
};

struct BoundingBox {
    float x{0.0f};      // top-left x in original frame pixels
    float y{0.0f};      // top-left y in original frame pixels
    float width{0.0f};  // pixels
    float height{0.0f}; // pixels

    [[nodiscard]] float center_x() const noexcept { return x + width * 0.5f; }
    [[nodiscard]] float center_y() const noexcept { return y + height * 0.5f; }
    [[nodiscard]] float bottom_center_y() const noexcept { return y + height; }
    [[nodiscard]] float area() const noexcept {
        return (width > 0.0f && height > 0.0f) ? (width * height) : 0.0f;
    }
};

struct RawDetection {
    BoundingBox bbox;
    int32_t class_id{-1};
    float confidence{0.0f};
};

struct Classification {
    int32_t class_id{-1};
    std::string class_name;
    float confidence{0.0f};
};

struct Localization {
    double local_x_m{0.0}; // forward in vehicle frame
    double local_y_m{0.0}; // left in vehicle frame
    double local_z_m{0.0}; // up from ground
    double lat{0.0};
    double lon{0.0};
    double sd_m{0.25};
    double estimated_size_m{0.0};
    bool valid{false};
};

struct Detection {
    std::string uid;
    std::string cam_id;
    std::string sysid;
    uint64_t frame_id{0};
    int64_t captured_at_ns{0};
    int64_t captured_at_ms{0};

    BoundingBox bbox;
    RawDetection detector_out;
    Classification classification;
    Localization localization;

    double velocity_mps{0.0};
    std::vector<uint8_t> crop_jpeg;
};

struct DetectionBatch {
    std::string producer_id;
    uint64_t batch_seq{0};
    int64_t emitted_at_ms{0};
    std::vector<Detection> detections;
};

struct PipelineConfig {
    std::string producer_id{"fod-core-01"};
    std::string sysid{"car-01"};
    bool mock_camera_mode{true};
    uint32_t health_log_interval_ms{5000};

    size_t per_camera_ring_capacity{8};

    // Preprocessor
    uint32_t input_width{640};
    uint32_t input_height{640};
    uint32_t batch_size{8};
    uint32_t batch_flush_timeout_ms{15};
    float normalize_scale{1.0f / 255.0f};
    int32_t roi_crop_padding_px{12};
    bool encode_crop_jpeg{true};
    int32_t jpeg_quality{82};

    // Inference
    std::string inference_backend{"mock"};
    std::string detector_model_path;
    std::string classifier_model_path;
    float detector_conf_threshold{0.35f};
    float detector_nms_iou_threshold{0.45f};
    float classifier_conf_threshold{0.50f};
    std::vector<std::string> class_names{
        "metal_debris", "bolt_nut", "rubber_tire",
        "plastic_fod", "stone_gravel", "tool_part"
    };

    // Localization
    double ground_plane_z_m{0.0};
    double default_sd_m{0.25};
    double max_range_m{60.0};
    VehiclePose default_vehicle_pose;

    // gRPC
    std::string grpc_listen_address{"0.0.0.0:50061"};
    size_t max_client_queue_size{64};
    std::string fod_backend_car_target{"127.0.0.1:50051"};
    bool forward_to_backend_car{true};
};

inline int64_t now_epoch_ns() noexcept {
    return std::chrono::duration_cast<std::chrono::nanoseconds>(
               std::chrono::system_clock::now().time_since_epoch())
        .count();
}

inline int64_t now_epoch_ms() noexcept {
    return std::chrono::duration_cast<std::chrono::milliseconds>(
               std::chrono::system_clock::now().time_since_epoch())
        .count();
}

inline int64_t now_steady_ns() noexcept {
    return std::chrono::duration_cast<std::chrono::nanoseconds>(
               std::chrono::steady_clock::now().time_since_epoch())
        .count();
}

} // namespace vision
