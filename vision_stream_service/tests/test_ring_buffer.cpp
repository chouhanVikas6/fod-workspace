#include "vision/ring_buffer.hpp"

#include <atomic>
#include <cassert>
#include <chrono>
#include <iostream>
#include <thread>
#include <vector>

using vision::RingBuffer;

static void test_fifo_and_drop_oldest() {
    RingBuffer<int> rb(3);
    assert(rb.empty());
    assert(!rb.push(10));
    assert(!rb.push(20));
    assert(!rb.push(30));
    assert(rb.size() == 3);
    assert(rb.dropped_count() == 0);

    // Pushing 40 must drop 10 (oldest)
    assert(rb.push(40));
    assert(rb.size() == 3);
    assert(rb.dropped_count() == 1);

    // Pushing 50 must drop 20
    assert(rb.push(50));
    assert(rb.dropped_count() == 2);

    auto a = rb.try_pop();
    auto b = rb.try_pop();
    auto c = rb.try_pop();
    auto d = rb.try_pop();
    assert(a.has_value() && *a == 30);
    assert(b.has_value() && *b == 40);
    assert(c.has_value() && *c == 50);
    assert(!d.has_value());
    assert(rb.empty());
}

static void test_drain_and_wait() {
    RingBuffer<int> rb(5);
    rb.push(1);
    rb.push(2);
    rb.push(3);
    auto batch = rb.drain_up_to(2);
    assert(batch.size() == 2);
    assert(batch[0] == 1 && batch[1] == 2);
    assert(rb.size() == 1);

    auto last = rb.pop_wait_for(std::chrono::milliseconds(10));
    assert(last.has_value() && *last == 3);

    auto timed_out = rb.pop_wait_for(std::chrono::milliseconds(5));
    assert(!timed_out.has_value());
}

static void test_concurrent_mpmc() {
    RingBuffer<int> rb(16);
    std::atomic<int> consumed{0};

    std::thread consumer([&] {
        while (!rb.is_closed() || !rb.empty()) {
            auto v = rb.pop_wait_for(std::chrono::milliseconds(5));
            if (v.has_value()) {
                consumed.fetch_add(1, std::memory_order_relaxed);
            }
        }
    });

    std::vector<std::thread> producers;
    for (int p = 0; p < 4; ++p) {
        producers.emplace_back([&, p] {
            for (int i = 0; i < 200; ++i) {
                rb.push(p * 1000 + i);
            }
        });
    }

    for (auto& t : producers) t.join();
    rb.close();
    consumer.join();

    // Every pushed item was either popped or accounted for as dropped
    assert(rb.pushed_count() == 800);
    assert(static_cast<uint64_t>(consumed.load()) + rb.dropped_count() == rb.pushed_count());
}

int main() {
    test_fifo_and_drop_oldest();
    test_drain_and_wait();
    test_concurrent_mpmc();
    std::cout << "[PASS] test_ring_buffer\n";
    return 0;
}
