#pragma once

#include "vision/types.hpp"

#include <atomic>
#include <cstdint>
#include <mutex>
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>

namespace vision {

/**
 * Plug-and-play AI Core camera preview provider.
 *
 * Connects to Car Backend's TCP camera stream broker (default 127.0.0.1:50056),
 * registers all cameras owned by this AI Core node, and remains completely idle
 * (0% encoder CPU, 0 bytes/sec) until Car sends START(cam_id, fps, bitrate).
 *
 * When active, encodes the 1 selected camera to low-latency H.264 fragmented MP4
 * (30 FPS, tight bitrate cap) via GStreamer (`x264enc` + `mp4mux`) and streams
 * box-aligned fMP4 chunks to Car.
 */
class PreviewStreamer {
public:
    PreviewStreamer(std::string node_id,
                    std::vector<std::string> cam_ids,
                    std::string car_stream_addr = "127.0.0.1:50056");
    ~PreviewStreamer();

    PreviewStreamer(const PreviewStreamer&) = delete;
    PreviewStreamer& operator=(const PreviewStreamer&) = delete;

    bool start();
    void stop();

    /// Called from CameraIngestor worker threads whenever a new frame arrives.
    /// Fast no-op unless `frame.meta.cam_id` is the currently active preview camera.
    void on_frame(const Frame& frame);

private:
    void run_connection_loop();
    void start_encoding_session(const std::string& cam_id,
                                uint32_t target_fps,
                                uint32_t max_bitrate_kbps);
    void stop_encoding_session();

    bool send_tcp_packet(uint8_t msg_type, const uint8_t* payload, size_t len);
    bool send_register_packet();
    bool send_video_chunk(const std::string& cam_id,
                          bool is_init,
                          bool is_keyframe,
                          const uint8_t* data,
                          size_t len);

    std::string node_id_;
    std::vector<std::string> cam_ids_;
    std::string car_stream_addr_;

    std::atomic<bool> running_{false};
    std::thread conn_thread_;

    // Socket protected for concurrent writes from encoder reader thread
    std::mutex sock_mu_;
    int sock_fd_{-1};

    // Active preview target (only 1 camera at a time)
    std::mutex frame_mu_;
    std::string active_cam_id_;
    Frame latest_frame_;
    std::atomic<bool> streaming_active_{false};

    // Encoder subprocess & worker threads
    std::mutex session_mu_;
    std::atomic<bool> session_running_{false};
    int gst_stdin_fd_{-1};
    int gst_stdout_fd_{-1};
    int gst_pid_{-1};
    std::thread feeder_thread_;
    std::thread reader_thread_;
};

} // namespace vision
