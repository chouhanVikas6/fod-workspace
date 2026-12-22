#include "vision/preprocessor.hpp"

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstring>
#include <thread>

#ifdef VISION_HAS_OPENCV
#include <opencv2/imgcodecs.hpp>
#include <opencv2/imgproc.hpp>
#endif

namespace vision {

Preprocessor::Preprocessor(const PipelineConfig& config)
    : input_width_(config.input_width),
      input_height_(config.input_height),
      batch_size_(config.batch_size > 0 ? config.batch_size : 1),
      flush_timeout_ms_(config.batch_flush_timeout_ms),
      normalize_scale_(config.normalize_scale),
      roi_padding_px_(config.roi_crop_padding_px),
      encode_crop_jpeg_(config.encode_crop_jpeg),
      jpeg_quality_(config.jpeg_quality) {}

std::vector<Frame> Preprocessor::collect_batch(
    const std::vector<std::shared_ptr<RingBuffer<Frame>>>& rings,
    size_t& rr_cursor) const {
    std::vector<Frame> frames;
    if (rings.empty()) {
        return frames;
    }
    frames.reserve(batch_size_);

    const auto deadline = std::chrono::steady_clock::now() +
                          std::chrono::milliseconds(flush_timeout_ms_);

    while (frames.size() < batch_size_) {
        bool got_any = false;
        const size_t n = rings.size();
        for (size_t i = 0; i < n && frames.size() < batch_size_; ++i) {
            const size_t idx = (rr_cursor + i) % n;
            auto item = rings[idx]->try_pop();
            if (item.has_value()) {
                frames.push_back(std::move(*item));
                got_any = true;
            }
        }
        rr_cursor = (rr_cursor + 1) % n;

        if (frames.size() >= batch_size_) {
            break;
        }

        const auto now = std::chrono::steady_clock::now();
        if (now >= deadline) {
            break;
        }

        if (!got_any) {
            // Check if all rings are closed
            bool all_closed = true;
            for (const auto& r : rings) {
                if (!r->is_closed()) {
                    all_closed = false;
                    break;
                }
            }
            if (all_closed) {
                break;
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(1));
        }
    }

    return frames;
}

void Preprocessor::letterbox_single(const Frame& frame,
                                    float* dst_nchw_chw,
                                    LetterboxInfo& out_lb) const {
    out_lb.src_width = frame.meta.width;
    out_lb.src_height = frame.meta.height;
    out_lb.dst_width = input_width_;
    out_lb.dst_height = input_height_;

    const float scale_x = static_cast<float>(input_width_) / static_cast<float>(frame.meta.width);
    const float scale_y = static_cast<float>(input_height_) / static_cast<float>(frame.meta.height);
    const float scale = std::min(scale_x, scale_y);
    const uint32_t new_w = std::max(1U, static_cast<uint32_t>(std::round(frame.meta.width * scale)));
    const uint32_t new_h = std::max(1U, static_cast<uint32_t>(std::round(frame.meta.height * scale)));
    const int pad_x = static_cast<int>((input_width_ - new_w) / 2);
    const int pad_y = static_cast<int>((input_height_ - new_h) / 2);

    out_lb.scale = scale;
    out_lb.pad_x = pad_x;
    out_lb.pad_y = pad_y;

    const size_t plane_size = static_cast<size_t>(input_width_) * input_height_;
    const float pad_val = 114.0f * normalize_scale_;
    std::fill(dst_nchw_chw, dst_nchw_chw + plane_size * 3, pad_val);

#ifdef VISION_HAS_OPENCV
    const int cv_type = (frame.meta.channels == 1) ? CV_8UC1 : CV_8UC3;
    cv::Mat src(static_cast<int>(frame.meta.height),
                static_cast<int>(frame.meta.width),
                cv_type,
                const_cast<uint8_t*>(frame.data->data()));
    cv::Mat bgr;
    if (frame.meta.pixel_format == PixelFormat::BAYER_RG8) {
        cv::cvtColor(src, bgr, cv::COLOR_BayerRG2BGR);
    } else if (frame.meta.channels == 1) {
        cv::cvtColor(src, bgr, cv::COLOR_GRAY2BGR);
    } else {
        bgr = src;
    }

    cv::Mat resized;
    cv::resize(bgr, resized, cv::Size(static_cast<int>(new_w), static_cast<int>(new_h)),
               0, 0, cv::INTER_LINEAR);

    cv::Mat rgb;
    cv::cvtColor(resized, rgb, cv::COLOR_BGR2RGB);

    float* c0 = dst_nchw_chw;
    float* c1 = dst_nchw_chw + plane_size;
    float* c2 = dst_nchw_chw + plane_size * 2;

    for (uint32_t y = 0; y < new_h; ++y) {
        const uint8_t* row = rgb.ptr<uint8_t>(static_cast<int>(y));
        const size_t dst_row_off = static_cast<size_t>(y + pad_y) * input_width_ + pad_x;
        for (uint32_t x = 0; x < new_w; ++x) {
            c0[dst_row_off + x] = static_cast<float>(row[x * 3 + 0]) * normalize_scale_;
            c1[dst_row_off + x] = static_cast<float>(row[x * 3 + 1]) * normalize_scale_;
            c2[dst_row_off + x] = static_cast<float>(row[x * 3 + 2]) * normalize_scale_;
        }
    }
#else
    // Nearest-neighbor fallback when OpenCV is disabled
    const uint8_t* src_ptr = frame.data->data();
    const uint32_t ch = frame.meta.channels;
    float* c0 = dst_nchw_chw;
    float* c1 = dst_nchw_chw + plane_size;
    float* c2 = dst_nchw_chw + plane_size * 2;

    for (uint32_t y = 0; y < new_h; ++y) {
        const uint32_t sy = std::min(frame.meta.height - 1,
                                     static_cast<uint32_t>(y / scale));
        const size_t dst_row_off = static_cast<size_t>(y + pad_y) * input_width_ + pad_x;
        for (uint32_t x = 0; x < new_w; ++x) {
            const uint32_t sx = std::min(frame.meta.width - 1,
                                         static_cast<uint32_t>(x / scale));
            const size_t sidx = (static_cast<size_t>(sy) * frame.meta.width + sx) * ch;
            if (ch == 3) {
                // BGR -> RGB
                c0[dst_row_off + x] = static_cast<float>(src_ptr[sidx + 2]) * normalize_scale_;
                c1[dst_row_off + x] = static_cast<float>(src_ptr[sidx + 1]) * normalize_scale_;
                c2[dst_row_off + x] = static_cast<float>(src_ptr[sidx + 0]) * normalize_scale_;
            } else {
                const float v = static_cast<float>(src_ptr[sidx]) * normalize_scale_;
                c0[dst_row_off + x] = v;
                c1[dst_row_off + x] = v;
                c2[dst_row_off + x] = v;
            }
        }
    }
#endif
}

PreprocessedBatch Preprocessor::prepare_batch(std::vector<Frame> frames) const {
    PreprocessedBatch batch;
    batch.batch_size = static_cast<uint32_t>(frames.size());
    batch.input_width = input_width_;
    batch.input_height = input_height_;
    batch.created_at_ns = now_steady_ns();

    if (frames.empty()) {
        return batch;
    }

    const size_t single_tensor_elems = static_cast<size_t>(3) * input_width_ * input_height_;
    batch.tensor_nchw.resize(single_tensor_elems * frames.size());
    batch.letterboxes.resize(frames.size());

    for (size_t i = 0; i < frames.size(); ++i) {
        if (!frames[i].valid()) {
            continue;
        }
        letterbox_single(frames[i],
                         batch.tensor_nchw.data() + i * single_tensor_elems,
                         batch.letterboxes[i]);
    }

    batch.source_frames = std::move(frames);
    return batch;
}

BoundingBox Preprocessor::map_box_to_source(const BoundingBox& model_box,
                                            const LetterboxInfo& lb) {
    BoundingBox out;
    if (lb.scale <= 0.0f) {
        return out;
    }

    const float x1 = (model_box.x - static_cast<float>(lb.pad_x)) / lb.scale;
    const float y1 = (model_box.y - static_cast<float>(lb.pad_y)) / lb.scale;
    const float x2 = (model_box.x + model_box.width - static_cast<float>(lb.pad_x)) / lb.scale;
    const float y2 = (model_box.y + model_box.height - static_cast<float>(lb.pad_y)) / lb.scale;

    const float max_w = static_cast<float>(lb.src_width);
    const float max_h = static_cast<float>(lb.src_height);

    const float cx1 = std::clamp(x1, 0.0f, max_w);
    const float cy1 = std::clamp(y1, 0.0f, max_h);
    const float cx2 = std::clamp(x2, 0.0f, max_w);
    const float cy2 = std::clamp(y2, 0.0f, max_h);

    out.x = cx1;
    out.y = cy1;
    out.width = std::max(0.0f, cx2 - cx1);
    out.height = std::max(0.0f, cy2 - cy1);
    return out;
}

Frame Preprocessor::crop_roi(const Frame& frame, const BoundingBox& bbox) const {
    Frame crop;
    if (!frame.valid() || bbox.width <= 0.0f || bbox.height <= 0.0f) {
        return crop;
    }

    const int x1 = std::max(0, static_cast<int>(std::floor(bbox.x)) - roi_padding_px_);
    const int y1 = std::max(0, static_cast<int>(std::floor(bbox.y)) - roi_padding_px_);
    const int x2 = std::min(static_cast<int>(frame.meta.width),
                            static_cast<int>(std::ceil(bbox.x + bbox.width)) + roi_padding_px_);
    const int y2 = std::min(static_cast<int>(frame.meta.height),
                            static_cast<int>(std::ceil(bbox.y + bbox.height)) + roi_padding_px_);

    if (x2 <= x1 || y2 <= y1) {
        return crop;
    }

    const uint32_t w = static_cast<uint32_t>(x2 - x1);
    const uint32_t h = static_cast<uint32_t>(y2 - y1);
    const uint32_t ch = frame.meta.channels;
    auto buf = std::make_shared<std::vector<uint8_t>>(static_cast<size_t>(w) * h * ch);

    const uint8_t* src_ptr = frame.data->data();
    for (uint32_t row = 0; row < h; ++row) {
        const size_t src_off = (static_cast<size_t>(y1 + row) * frame.meta.width + x1) * ch;
        const size_t dst_off = static_cast<size_t>(row) * w * ch;
        std::memcpy(buf->data() + dst_off, src_ptr + src_off, static_cast<size_t>(w) * ch);
    }

    crop.meta = frame.meta;
    crop.meta.width = w;
    crop.meta.height = h;
    crop.meta.stride_bytes = w * ch;
    crop.data = std::move(buf);
    return crop;
}

std::vector<uint8_t> Preprocessor::encode_jpeg(const Frame& crop) const {
    if (!encode_crop_jpeg_ || !crop.valid()) {
        return {};
    }
#ifdef VISION_HAS_OPENCV
    const int cv_type = (crop.meta.channels == 1) ? CV_8UC1 : CV_8UC3;
    cv::Mat mat(static_cast<int>(crop.meta.height),
                static_cast<int>(crop.meta.width),
                cv_type,
                const_cast<uint8_t*>(crop.data->data()));
    std::vector<uint8_t> encoded;
    std::vector<int> params{cv::IMWRITE_JPEG_QUALITY, jpeg_quality_};
    if (cv::imencode(".jpg", mat, encoded, params)) {
        return encoded;
    }
#endif
    return {};
}

} // namespace vision
