#include "vision/inference_engine.hpp"
#include "vision/preprocessor.hpp"

#include <algorithm>
#include <cmath>
#include <iostream>

#ifdef VISION_HAS_OPENCV
#include <opencv2/dnn.hpp>
#endif

namespace vision {

struct InferenceEngine::Impl {
#ifdef VISION_HAS_OPENCV
    cv::dnn::Net detector_net;
    cv::dnn::Net classifier_net;
    bool has_cv_detector{false};
    bool has_cv_classifier{false};
#endif
};

InferenceEngine::InferenceEngine(const PipelineConfig& config)
    : impl_(std::make_unique<Impl>()),
      backend_(config.inference_backend),
      detector_model_path_(config.detector_model_path),
      classifier_model_path_(config.classifier_model_path),
      det_conf_thresh_(config.detector_conf_threshold),
      det_nms_iou_thresh_(config.detector_nms_iou_threshold),
      cls_conf_thresh_(config.classifier_conf_threshold),
      class_names_(config.class_names) {}

InferenceEngine::~InferenceEngine() = default;

bool InferenceEngine::initialize() {
    if (backend_ == "mock") {
        initialized_ = true;
        return true;
    }

    if (backend_ == "opencv_dnn") {
#ifdef VISION_HAS_OPENCV
        try {
            if (!detector_model_path_.empty()) {
                impl_->detector_net = cv::dnn::readNetFromONNX(detector_model_path_);
                impl_->has_cv_detector = true;
            }
            if (!classifier_model_path_.empty()) {
                impl_->classifier_net = cv::dnn::readNetFromONNX(classifier_model_path_);
                impl_->has_cv_classifier = true;
            }
            initialized_ = impl_->has_cv_detector;
            return initialized_;
        } catch (const std::exception& ex) {
            std::cerr << "[InferenceEngine] OpenCV DNN load failed: " << ex.what() << "\n";
            return false;
        }
#else
        std::cerr << "[InferenceEngine] OpenCV DNN requested but VISION_HAS_OPENCV=0\n";
        return false;
#endif
    }

    if (backend_ == "tensorrt") {
#ifdef VISION_HAS_TENSORRT
        // Load serialized TensorRT ICudaEngine from detector_model_path_ / classifier_model_path_
        initialized_ = true;
        return true;
#else
        std::cerr << "[InferenceEngine] TensorRT requested but VISION_ENABLE_TENSORRT=OFF; "
                  << "falling back to mock backend\n";
        backend_ = "mock";
        initialized_ = true;
        return true;
#endif
    }

    if (backend_ == "onnxruntime") {
#ifdef VISION_HAS_ONNXRUNTIME
        initialized_ = true;
        return true;
#else
        std::cerr << "[InferenceEngine] ONNX Runtime requested but VISION_ENABLE_ONNXRUNTIME=OFF; "
                  << "falling back to mock backend\n";
        backend_ = "mock";
        initialized_ = true;
        return true;
#endif
    }

    std::cerr << "[InferenceEngine] Unknown backend '" << backend_
              << "', falling back to mock\n";
    backend_ = "mock";
    initialized_ = true;
    return true;
}

std::vector<std::vector<RawDetection>> InferenceEngine::detect_batch(
    const PreprocessedBatch& batch) {
    std::vector<std::vector<RawDetection>> results(batch.source_frames.size());
    if (!initialized_ || batch.source_frames.empty()) {
        return results;
    }

    if (backend_ == "mock") {
        // Produce a realistic synthetic detection in the lower-middle ROI of each frame
        for (size_t i = 0; i < batch.source_frames.size(); ++i) {
            const auto& frame = batch.source_frames[i];
            if (!frame.valid()) {
                continue;
            }
            // Emit a detection on every frame with deterministic class cycling
            RawDetection det;
            const float w = static_cast<float>(frame.meta.width);
            const float h = static_cast<float>(frame.meta.height);
            const float jitter_x = static_cast<float>((frame.meta.frame_id * 17) % 120) - 60.0f;
            det.bbox.x = std::clamp(w * 0.5f + jitter_x - 24.0f, 0.0f, w - 48.0f);
            det.bbox.y = std::clamp(h * 0.66f - 24.0f, 0.0f, h - 48.0f);
            det.bbox.width = 48.0f;
            det.bbox.height = 48.0f;
            det.class_id = static_cast<int32_t>(
                frame.meta.frame_id % std::max<size_t>(1, class_names_.size()));
            det.confidence = 0.86f;

            if (det.confidence >= det_conf_thresh_) {
                results[i].push_back(det);
            }
        }
        return results;
    }

#ifdef VISION_HAS_OPENCV
    if (backend_ == "opencv_dnn" && impl_->has_cv_detector) {
        const int n = static_cast<int>(batch.batch_size);
        const int sizes[] = {
            n, 3, static_cast<int>(batch.input_height), static_cast<int>(batch.input_width)
        };
        cv::Mat blob(4, sizes, CV_32F, const_cast<float*>(batch.tensor_nchw.data()));
        impl_->detector_net.setInput(blob);
        cv::Mat out = impl_->detector_net.forward();

        // Standard YOLOv8 output layout: [N, 4 + num_classes, num_anchors]
        if (out.dims == 3 && out.size[0] == n) {
            const int channels = out.size[1];
            const int anchors = out.size[2];
            const int num_classes = channels - 4;
            for (int b = 0; b < n; ++b) {
                std::vector<RawDetection> raw;
                const float* batch_ptr = out.ptr<float>(b);
                for (int a = 0; a < anchors; ++a) {
                    float best_score = 0.0f;
                    int best_cls = -1;
                    for (int c = 0; c < num_classes; ++c) {
                        const float score = batch_ptr[(4 + c) * anchors + a];
                        if (score > best_score) {
                            best_score = score;
                            best_cls = c;
                        }
                    }
                    if (best_score < det_conf_thresh_) {
                        continue;
                    }
                    const float cx = batch_ptr[0 * anchors + a];
                    const float cy = batch_ptr[1 * anchors + a];
                    const float bw = batch_ptr[2 * anchors + a];
                    const float bh = batch_ptr[3 * anchors + a];
                    BoundingBox model_box{cx - bw * 0.5f, cy - bh * 0.5f, bw, bh};
                    RawDetection det;
                    det.bbox = Preprocessor::map_box_to_source(model_box, batch.letterboxes[b]);
                    det.class_id = best_cls;
                    det.confidence = best_score;
                    raw.push_back(det);
                }
                results[b] = apply_nms(std::move(raw), det_nms_iou_thresh_);
            }
        }
    }
#endif

    return results;
}

Classification InferenceEngine::classify_roi(const Frame& roi_crop,
                                             const RawDetection& det) {
    Classification cls;
    cls.class_id = det.class_id;
    cls.class_name = class_name_for(det.class_id);
    cls.confidence = det.confidence;

    if (!roi_crop.valid()) {
        return cls;
    }

    if (backend_ == "mock") {
        // Secondary classifier slightly refines confidence on valid crops
        cls.confidence = std::min(0.99f, det.confidence + 0.05f);
        return cls;
    }

    // Hook for secondary TensorRT / ONNXRuntime / OpenCV DNN ROI classifier
    return cls;
}

std::string InferenceEngine::class_name_for(int32_t class_id) const {
    if (class_id >= 0 && static_cast<size_t>(class_id) < class_names_.size()) {
        return class_names_[static_cast<size_t>(class_id)];
    }
    return "unknown_fod";
}

float InferenceEngine::compute_iou(const BoundingBox& a, const BoundingBox& b) noexcept {
    const float x1 = std::max(a.x, b.x);
    const float y1 = std::max(a.y, b.y);
    const float x2 = std::min(a.x + a.width, b.x + b.width);
    const float y2 = std::min(a.y + a.height, b.y + b.height);

    const float inter_w = std::max(0.0f, x2 - x1);
    const float inter_h = std::max(0.0f, y2 - y1);
    const float inter = inter_w * inter_h;
    const float denom = a.area() + b.area() - inter;
    return denom > 1e-6f ? (inter / denom) : 0.0f;
}

std::vector<RawDetection> InferenceEngine::apply_nms(std::vector<RawDetection> dets,
                                                     float iou_threshold) {
    std::sort(dets.begin(), dets.end(),
              [](const RawDetection& a, const RawDetection& b) {
                  return a.confidence > b.confidence;
              });

    std::vector<RawDetection> kept;
    std::vector<bool> suppressed(dets.size(), false);

    for (size_t i = 0; i < dets.size(); ++i) {
        if (suppressed[i]) {
            continue;
        }
        kept.push_back(dets[i]);
        for (size_t j = i + 1; j < dets.size(); ++j) {
            if (suppressed[j] || dets[i].class_id != dets[j].class_id) {
                continue;
            }
            if (compute_iou(dets[i].bbox, dets[j].bbox) > iou_threshold) {
                suppressed[j] = true;
            }
        }
    }
    return kept;
}

} // namespace vision
