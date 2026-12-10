#pragma once

#include "vision/ring_buffer.hpp"
#include "vision/types.hpp"

#include <memory>
#include <optional>
#include <vector>

namespace vision {

class Preprocessor {
public:
    explicit Preprocessor(const PipelineConfig& config);

    /**
     * Collect up to batch_size frames round-robin across camera ring buffers,
     * waiting up to batch_flush_timeout_ms before flushing a partial batch.
     */
    std::vector<Frame> collect_batch(
        const std::vector<std::shared_ptr<RingBuffer<Frame>>>& rings,
        size_t& rr_cursor) const;

    /**
     * Letterbox-resize and normalize a batch of frames into a contiguous
     * NCHW float32 tensor [N, 3, input_height, input_width].
     */
    PreprocessedBatch prepare_batch(std::vector<Frame> frames) const;

    /**
     * Map a bounding box from letterboxed model input coordinates back to
     * original source frame pixel coordinates, clamped to image bounds.
     */
    static BoundingBox map_box_to_source(const BoundingBox& model_box,
                                         const LetterboxInfo& lb);

    /**
     * Extract a padded ROI crop (BGR8) from a source frame.
     */
    Frame crop_roi(const Frame& frame, const BoundingBox& bbox) const;

    /**
     * Encode a BGR8 frame/crop into JPEG bytes (uses OpenCV when available).
     */
    std::vector<uint8_t> encode_jpeg(const Frame& crop) const;

private:
    void letterbox_single(const Frame& frame,
                          float* dst_nchw_chw,
                          LetterboxInfo& out_lb) const;

    uint32_t input_width_{640};
    uint32_t input_height_{640};
    uint32_t batch_size_{8};
    uint32_t flush_timeout_ms_{15};
    float normalize_scale_{1.0f / 255.0f};
    int32_t roi_padding_px_{12};
    bool encode_crop_jpeg_{true};
    int32_t jpeg_quality_{82};
};

} // namespace vision
