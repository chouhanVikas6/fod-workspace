#pragma once

#include "vision/types.hpp"

#include <memory>
#include <string>
#include <vector>

namespace vision {

/**
 * Two-stage inference wrapper:
 *   1. Batched YOLO detector producing RawDetections per frame in the batch
 *   2. Secondary ROI classifier refining class_id / class_name / confidence
 *
 * Supports:
 *   - "mock"        (built-in deterministic FOD detector for bring-up & CI)
 *   - "opencv_dnn"  (ONNX YOLO via OpenCV DNN when VISION_HAS_OPENCV=1)
 *   - "onnxruntime" (when VISION_HAS_ONNXRUNTIME=1)
 *   - "tensorrt"    (when VISION_HAS_TENSORRT=1)
 */
class InferenceEngine {
public:
    explicit InferenceEngine(const PipelineConfig& config);
    ~InferenceEngine();

    InferenceEngine(const InferenceEngine&) = delete;
    InferenceEngine& operator=(const InferenceEngine&) = delete;

    bool initialize();

    /**
     * Run batched object detection.
     * Returns one vector of RawDetection (in original source image coordinates)
     * per frame in the PreprocessedBatch.
     */
    std::vector<std::vector<RawDetection>> detect_batch(const PreprocessedBatch& batch);

    /**
     * Run secondary classification on an extracted ROI crop.
     */
    Classification classify_roi(const Frame& roi_crop, const RawDetection& det);

    [[nodiscard]] std::string class_name_for(int32_t class_id) const;
    [[nodiscard]] const std::string& backend_name() const noexcept { return backend_; }

    /**
     * Utility: IoU between two bounding boxes.
     */
    static float compute_iou(const BoundingBox& a, const BoundingBox& b) noexcept;

    /**
     * Utility: Class-aware Non-Maximum Suppression.
     */
    static std::vector<RawDetection> apply_nms(std::vector<RawDetection> dets,
                                               float iou_threshold);

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;

    std::string backend_;
    std::string detector_model_path_;
    std::string classifier_model_path_;
    float det_conf_thresh_{0.35f};
    float det_nms_iou_thresh_{0.45f};
    float cls_conf_thresh_{0.50f};
    std::vector<std::string> class_names_;
    bool initialized_{false};
};

} // namespace vision
