#pragma once

#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstddef>
#include <mutex>
#include <optional>
#include <stdexcept>
#include <utility>
#include <vector>

namespace vision {

/**
 * Bounded thread-safe ring buffer with a drop-oldest policy on overflow.
 *
 * Designed for low-latency real-time camera pipelines where stale frames must
 * never stall acquisition (LUCID Arena SDK buffer requeue loop).
 * Supports both SPSC and MPMC access patterns safely.
 */
template <typename T>
class RingBuffer {
public:
    explicit RingBuffer(size_t capacity)
        : buffer_(capacity), capacity_(capacity) {
        if (capacity == 0) {
            throw std::invalid_argument("RingBuffer capacity must be > 0");
        }
    }

    RingBuffer(const RingBuffer&) = delete;
    RingBuffer& operator=(const RingBuffer&) = delete;

    /**
     * Push an item into the ring buffer.
     * If the buffer is full, drops the oldest item to make room.
     * @return true if an older item was dropped, false otherwise.
     */
    bool push(T item) {
        bool dropped = false;
        {
            std::lock_guard<std::mutex> lock(mutex_);
            if (closed_) {
                return false;
            }
            if (count_ == capacity_) {
                // Drop oldest slot
                head_ = (head_ + 1) % capacity_;
                --count_;
                ++dropped_count_;
                dropped = true;
            }
            buffer_[tail_] = std::move(item);
            tail_ = (tail_ + 1) % capacity_;
            ++count_;
            ++pushed_count_;
        }
        cv_not_empty_.notify_one();
        return dropped;
    }

    /**
     * Non-blocking pop of the oldest item.
     */
    std::optional<T> try_pop() {
        std::lock_guard<std::mutex> lock(mutex_);
        if (count_ == 0) {
            return std::nullopt;
        }
        T item = std::move(buffer_[head_]);
        head_ = (head_ + 1) % capacity_;
        --count_;
        ++popped_count_;
        return item;
    }

    /**
     * Blocking pop with timeout. Returns std::nullopt on timeout or when closed & empty.
     */
    template <typename Rep, typename Period>
    std::optional<T> pop_wait_for(const std::chrono::duration<Rep, Period>& timeout) {
        std::unique_lock<std::mutex> lock(mutex_);
        if (!cv_not_empty_.wait_for(lock, timeout, [this] { return count_ > 0 || closed_; })) {
            return std::nullopt;
        }
        if (count_ == 0) {
            return std::nullopt;
        }
        T item = std::move(buffer_[head_]);
        head_ = (head_ + 1) % capacity_;
        --count_;
        ++popped_count_;
        return item;
    }

    /**
     * Drain up to max_items without blocking.
     */
    std::vector<T> drain_up_to(size_t max_items) {
        std::vector<T> out;
        std::lock_guard<std::mutex> lock(mutex_);
        size_t n = (count_ < max_items) ? count_ : max_items;
        out.reserve(n);
        for (size_t i = 0; i < n; ++i) {
            out.push_back(std::move(buffer_[head_]));
            head_ = (head_ + 1) % capacity_;
            --count_;
            ++popped_count_;
        }
        return out;
    }

    void close() {
        {
            std::lock_guard<std::mutex> lock(mutex_);
            closed_ = true;
        }
        cv_not_empty_.notify_all();
    }

    void clear() {
        std::lock_guard<std::mutex> lock(mutex_);
        head_ = 0;
        tail_ = 0;
        count_ = 0;
    }

    [[nodiscard]] size_t size() const {
        std::lock_guard<std::mutex> lock(mutex_);
        return count_;
    }

    [[nodiscard]] size_t capacity() const noexcept { return capacity_; }

    [[nodiscard]] bool empty() const {
        std::lock_guard<std::mutex> lock(mutex_);
        return count_ == 0;
    }

    [[nodiscard]] bool is_closed() const {
        std::lock_guard<std::mutex> lock(mutex_);
        return closed_;
    }

    [[nodiscard]] uint64_t dropped_count() const {
        std::lock_guard<std::mutex> lock(mutex_);
        return dropped_count_;
    }

    [[nodiscard]] uint64_t pushed_count() const {
        std::lock_guard<std::mutex> lock(mutex_);
        return pushed_count_;
    }

    [[nodiscard]] uint64_t popped_count() const {
        std::lock_guard<std::mutex> lock(mutex_);
        return popped_count_;
    }

private:
    mutable std::mutex mutex_;
    std::condition_variable cv_not_empty_;
    std::vector<T> buffer_;
    size_t capacity_{0};
    size_t head_{0};
    size_t tail_{0};
    size_t count_{0};
    bool closed_{false};
    uint64_t pushed_count_{0};
    uint64_t popped_count_{0};
    uint64_t dropped_count_{0};
};

} // namespace vision
