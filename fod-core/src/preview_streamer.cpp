#include "vision/preview_streamer.hpp"

#include <arpa/inet.h>
#include <netdb.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <signal.h>
#include <sys/socket.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <unistd.h>

#include <algorithm>
#include <chrono>
#include <cstring>
#include <iostream>
#include <sstream>

#ifdef VISION_HAS_OPENCV
#include <opencv2/imgproc.hpp>
#endif

namespace vision {

namespace {

constexpr uint8_t TCP_MSG_REGISTER = 0x01;
constexpr uint8_t TCP_MSG_CHUNK = 0x02;
constexpr uint8_t TCP_MSG_COMMAND = 0x03;

constexpr uint32_t MAX_PREVIEW_WIDTH = 1920;
constexpr uint32_t MAX_PREVIEW_HEIGHT = 1080;

bool write_all_fd(int fd, const uint8_t* data, size_t len) {
    size_t sent = 0;
    while (sent < len) {
        ssize_t n = ::write(fd, data + sent, len - sent);
        if (n < 0) {
            if (errno == EINTR) continue;
            return false;
        }
        if (n == 0) return false;
        sent += static_cast<size_t>(n);
    }
    return true;
}

bool read_exact_fd(int fd, uint8_t* buf, size_t len) {
    size_t got = 0;
    while (got < len) {
        ssize_t n = ::read(fd, buf + got, len - got);
        if (n < 0) {
            if (errno == EINTR) continue;
            return false;
        }
        if (n == 0) return false;
        got += static_cast<size_t>(n);
    }
    return true;
}

std::string json_escape(const std::string& s) {
    std::string out;
    out.reserve(s.size() + 4);
    for (char c : s) {
        if (c == '"' || c == '\\') {
            out.push_back('\\');
        }
        out.push_back(c);
    }
    return out;
}

// Tiny zero-dependency JSON field extractors for {"action":"START","cam_id":"cam-01","target_fps":30,"max_bitrate_kbps":1200}
std::string extract_json_string(const std::string& json, const std::string& key) {
    const std::string needle = "\"" + key + "\"";
    auto pos = json.find(needle);
    if (pos == std::string::npos) return "";
    pos = json.find(':', pos + needle.size());
    if (pos == std::string::npos) return "";
    pos = json.find('"', pos + 1);
    if (pos == std::string::npos) return "";
    auto end = json.find('"', pos + 1);
    if (end == std::string::npos) return "";
    return json.substr(pos + 1, end - pos - 1);
}

uint32_t extract_json_uint(const std::string& json, const std::string& key, uint32_t fallback) {
    const std::string needle = "\"" + key + "\"";
    auto pos = json.find(needle);
    if (pos == std::string::npos) return fallback;
    pos = json.find(':', pos + needle.size());
    if (pos == std::string::npos) return fallback;
    ++pos;
    while (pos < json.size() && (json[pos] == ' ' || json[pos] == '\t')) ++pos;
    uint32_t val = 0;
    bool any = false;
    while (pos < json.size() && json[pos] >= '0' && json[pos] <= '9') {
        val = val * 10 + static_cast<uint32_t>(json[pos] - '0');
        any = true;
        ++pos;
    }
    return any ? val : fallback;
}

bool parse_host_port(const std::string& addr, std::string& host, std::string& port) {
    auto colon = addr.rfind(':');
    if (colon == std::string::npos) return false;
    host = addr.substr(0, colon);
    port = addr.substr(colon + 1);
    return !host.empty() && !port.empty();
}

int connect_tcp(const std::string& addr) {
    std::string host, port;
    if (!parse_host_port(addr, host, port)) {
        return -1;
    }

    struct addrinfo hints {};
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;

    struct addrinfo* res = nullptr;
    if (::getaddrinfo(host.c_str(), port.c_str(), &hints, &res) != 0 || !res) {
        return -1;
    }

    int fd = -1;
    for (struct addrinfo* p = res; p != nullptr; p = p->ai_next) {
        fd = ::socket(p->ai_family, p->ai_socktype, p->ai_protocol);
        if (fd < 0) continue;
        if (::connect(fd, p->ai_addr, p->ai_addrlen) == 0) {
            int flag = 1;
            ::setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &flag, sizeof(flag));
            break;
        }
        ::close(fd);
        fd = -1;
    }
    ::freeaddrinfo(res);
    return fd;
}

void compute_output_dims(uint32_t in_w, uint32_t in_h, uint32_t& out_w, uint32_t& out_h) {
    out_w = in_w;
    out_h = in_h;
    if (out_w > MAX_PREVIEW_WIDTH || out_h > MAX_PREVIEW_HEIGHT) {
        const double sx = static_cast<double>(MAX_PREVIEW_WIDTH) / static_cast<double>(out_w);
        const double sy = static_cast<double>(MAX_PREVIEW_HEIGHT) / static_cast<double>(out_h);
        const double scale = std::min(sx, sy);
        out_w = static_cast<uint32_t>(out_w * scale);
        out_h = static_cast<uint32_t>(out_h * scale);
    }
    // H.264 requires even dimensions
    out_w = (out_w / 2) * 2;
    out_h = (out_h / 2) * 2;
    if (out_w < 64) out_w = 640;
    if (out_h < 64) out_h = 360;
}

void convert_frame_to_bgr24(const Frame& src,
                            uint32_t out_w,
                            uint32_t out_h,
                            std::vector<uint8_t>& out_buf) {
    out_buf.resize(static_cast<size_t>(out_w) * out_h * 3);
    if (!src.valid()) {
        std::fill(out_buf.begin(), out_buf.end(), 20);
        return;
    }

#ifdef VISION_HAS_OPENCV
    cv::Mat bgr;
    if (src.meta.pixel_format == PixelFormat::BAYER_RG8) {
        cv::Mat bayer(static_cast<int>(src.meta.height), static_cast<int>(src.meta.width),
                      CV_8UC1, const_cast<uint8_t*>(src.data->data()));
        cv::cvtColor(bayer, bgr, cv::COLOR_BayerRG2BGR);
    } else if (src.meta.pixel_format == PixelFormat::MONO8) {
        cv::Mat gray(static_cast<int>(src.meta.height), static_cast<int>(src.meta.width),
                     CV_8UC1, const_cast<uint8_t*>(src.data->data()));
        cv::cvtColor(gray, bgr, cv::COLOR_GRAY2BGR);
    } else if (src.meta.pixel_format == PixelFormat::RGB8) {
        cv::Mat rgb(static_cast<int>(src.meta.height), static_cast<int>(src.meta.width),
                    CV_8UC3, const_cast<uint8_t*>(src.data->data()));
        cv::cvtColor(rgb, bgr, cv::COLOR_RGB2BGR);
    } else {
        bgr = cv::Mat(static_cast<int>(src.meta.height), static_cast<int>(src.meta.width),
                      CV_8UC3, const_cast<uint8_t*>(src.data->data()));
    }

    if (static_cast<uint32_t>(bgr.cols) == out_w && static_cast<uint32_t>(bgr.rows) == out_h) {
        if (bgr.isContinuous()) {
            std::memcpy(out_buf.data(), bgr.data, out_buf.size());
        } else {
            cv::Mat dst(static_cast<int>(out_h), static_cast<int>(out_w), CV_8UC3, out_buf.data());
            bgr.copyTo(dst);
        }
    } else {
        cv::Mat dst(static_cast<int>(out_h), static_cast<int>(out_w), CV_8UC3, out_buf.data());
        cv::resize(bgr, dst, cv::Size(static_cast<int>(out_w), static_cast<int>(out_h)), 0, 0,
                   cv::INTER_LINEAR);
    }
#else
    if (src.meta.width == out_w && src.meta.height == out_h && src.meta.channels == 3 &&
        src.data->size() >= out_buf.size()) {
        std::memcpy(out_buf.data(), src.data->data(), out_buf.size());
    } else {
        std::fill(out_buf.begin(), out_buf.end(), 32);
    }
#endif
}

} // namespace

PreviewStreamer::PreviewStreamer(std::string node_id,
                                 std::vector<std::string> cam_ids,
                                 std::string car_stream_addr)
    : node_id_(std::move(node_id)),
      cam_ids_(std::move(cam_ids)),
      car_stream_addr_(std::move(car_stream_addr)) {}

PreviewStreamer::~PreviewStreamer() {
    stop();
}

bool PreviewStreamer::start() {
    if (running_.exchange(true)) {
        return true;
    }
    ::signal(SIGPIPE, SIG_IGN);
    conn_thread_ = std::thread(&PreviewStreamer::run_connection_loop, this);
    return true;
}

void PreviewStreamer::stop() {
    if (!running_.exchange(false)) {
        return;
    }
    stop_encoding_session();
    {
        std::lock_guard<std::mutex> lock(sock_mu_);
        if (sock_fd_ >= 0) {
            ::shutdown(sock_fd_, SHUT_RDWR);
            ::close(sock_fd_);
            sock_fd_ = -1;
        }
    }
    if (conn_thread_.joinable()) {
        conn_thread_.join();
    }
}

void PreviewStreamer::on_frame(const Frame& frame) {
    if (!streaming_active_.load(std::memory_order_acquire)) {
        return;
    }
    std::lock_guard<std::mutex> lock(frame_mu_);
    if (!active_cam_id_.empty() && frame.meta.cam_id == active_cam_id_) {
        latest_frame_ = frame;
    }
}

bool PreviewStreamer::send_tcp_packet(uint8_t msg_type, const uint8_t* payload, size_t len) {
    std::lock_guard<std::mutex> lock(sock_mu_);
    if (sock_fd_ < 0) return false;

    uint8_t header[5];
    header[0] = msg_type;
    const uint32_t be_len = htonl(static_cast<uint32_t>(len));
    std::memcpy(header + 1, &be_len, 4);

    if (!write_all_fd(sock_fd_, header, 5)) return false;
    if (len > 0 && !write_all_fd(sock_fd_, payload, len)) return false;
    return true;
}

bool PreviewStreamer::send_register_packet() {
    std::ostringstream oss;
    oss << "{\"node_id\":\"" << json_escape(node_id_) << "\",\"cam_ids\":[";
    for (size_t i = 0; i < cam_ids_.size(); ++i) {
        if (i > 0) oss << ",";
        oss << "\"" << json_escape(cam_ids_[i]) << "\"";
    }
    oss << "],\"mime_type\":\"video/webm; codecs=\\\"vp8\\\"\"}";
    const std::string json = oss.str();
    return send_tcp_packet(TCP_MSG_REGISTER,
                           reinterpret_cast<const uint8_t*>(json.data()),
                           json.size());
}

bool PreviewStreamer::send_video_chunk(const std::string& cam_id,
                                       bool is_init,
                                       bool is_keyframe,
                                       const uint8_t* data,
                                       size_t len) {
    std::vector<uint8_t> payload;
    payload.reserve(3 + cam_id.size() + len);
    const uint8_t flags = (is_init ? 0x01 : 0x00) | (is_keyframe ? 0x02 : 0x00);
    payload.push_back(flags);
    const uint16_t be_cam_len = htons(static_cast<uint16_t>(cam_id.size()));
    payload.push_back(static_cast<uint8_t>(be_cam_len & 0xFF));
    payload.push_back(static_cast<uint8_t>((be_cam_len >> 8) & 0xFF));
    payload.insert(payload.end(), cam_id.begin(), cam_id.end());
    payload.insert(payload.end(), data, data + len);

    return send_tcp_packet(TCP_MSG_CHUNK, payload.data(), payload.size());
}

void PreviewStreamer::run_connection_loop() {
    while (running_.load(std::memory_order_relaxed)) {
        int fd = connect_tcp(car_stream_addr_);
        if (fd < 0) {
            for (int i = 0; i < 20 && running_.load(std::memory_order_relaxed); ++i) {
                std::this_thread::sleep_for(std::chrono::milliseconds(100));
            }
            continue;
        }

        {
            std::lock_guard<std::mutex> lock(sock_mu_);
            sock_fd_ = fd;
        }

        std::cout << "[PreviewStreamer] Connected to Car camera broker at "
                  << car_stream_addr_ << " (" << cam_ids_.size() << " cameras registered)\n";

        if (!send_register_packet()) {
            stop_encoding_session();
            std::lock_guard<std::mutex> lock(sock_mu_);
            ::close(sock_fd_);
            sock_fd_ = -1;
            continue;
        }

        uint8_t header[5];
        while (running_.load(std::memory_order_relaxed)) {
            if (!read_exact_fd(fd, header, 5)) {
                break;
            }
            const uint8_t msg_type = header[0];
            uint32_t be_len = 0;
            std::memcpy(&be_len, header + 1, 4);
            const uint32_t payload_len = ntohl(be_len);
            if (payload_len > 1024 * 1024) {
                break;
            }
            std::string payload(payload_len, '\0');
            if (payload_len > 0 &&
                !read_exact_fd(fd, reinterpret_cast<uint8_t*>(payload.data()), payload_len)) {
                break;
            }

            if (msg_type == TCP_MSG_COMMAND) {
                const std::string action = extract_json_string(payload, "action");
                const std::string cam_id = extract_json_string(payload, "cam_id");
                const uint32_t fps = extract_json_uint(payload, "target_fps", 30);
                const uint32_t bitrate = extract_json_uint(payload, "max_bitrate_kbps", 1200);

                if (action == "START" && !cam_id.empty()) {
                    start_encoding_session(cam_id, fps, bitrate);
                } else if (action == "STOP") {
                    stop_encoding_session();
                }
            }
        }

        std::cout << "[PreviewStreamer] Disconnected from Car camera broker; reconnecting...\n";
        stop_encoding_session();
        {
            std::lock_guard<std::mutex> lock(sock_mu_);
            if (sock_fd_ >= 0) {
                ::close(sock_fd_);
                sock_fd_ = -1;
            }
        }
    }
}

void PreviewStreamer::start_encoding_session(const std::string& cam_id,
                                             uint32_t target_fps,
                                             uint32_t max_bitrate_kbps) {
    stop_encoding_session();

    std::lock_guard<std::mutex> lock(session_mu_);
    const uint32_t fps = std::clamp(target_fps, 5U, 60U);
    const uint32_t bitrate = std::clamp(max_bitrate_kbps, 200U, 8000U);

    {
        std::lock_guard<std::mutex> flock(frame_mu_);
        active_cam_id_ = cam_id;
        latest_frame_ = Frame{};
    }
    streaming_active_.store(true, std::memory_order_release);

    // Wait briefly (up to 1.5s) for the first frame so we know the camera's exact resolution
    uint32_t src_w = 1920;
    uint32_t src_h = 1080;
    for (int i = 0; i < 30; ++i) {
        {
            std::lock_guard<std::mutex> flock(frame_mu_);
            if (latest_frame_.valid()) {
                src_w = latest_frame_.meta.width;
                src_h = latest_frame_.meta.height;
                break;
            }
        }
        std::this_thread::sleep_for(std::chrono::milliseconds(50));
    }

    uint32_t out_w = 1280;
    uint32_t out_h = 720;
    compute_output_dims(src_w, src_h, out_w, out_h);

    int in_pipe[2] = {-1, -1};
    int out_pipe[2] = {-1, -1};
    if (::pipe(in_pipe) != 0 || ::pipe(out_pipe) != 0) {
        std::cerr << "[PreviewStreamer] Failed to create encoder pipes\n";
        if (in_pipe[0] >= 0) { ::close(in_pipe[0]); ::close(in_pipe[1]); }
        if (out_pipe[0] >= 0) { ::close(out_pipe[0]); ::close(out_pipe[1]); }
        streaming_active_.store(false, std::memory_order_release);
        return;
    }

    pid_t pid = ::fork();
    if (pid < 0) {
        ::close(in_pipe[0]); ::close(in_pipe[1]);
        ::close(out_pipe[0]); ::close(out_pipe[1]);
        streaming_active_.store(false, std::memory_order_release);
        return;
    }

    if (pid == 0) {
        // Child: wire stdin/stdout and exec gst-launch-1.0 H.264 fMP4 pipeline
        ::dup2(in_pipe[0], STDIN_FILENO);
        ::dup2(out_pipe[1], STDOUT_FILENO);
        ::close(in_pipe[0]); ::close(in_pipe[1]);
        ::close(out_pipe[0]); ::close(out_pipe[1]);

        const std::string w_arg = "width=" + std::to_string(out_w);
        const std::string h_arg = "height=" + std::to_string(out_h);
        const std::string fps_arg = "framerate=" + std::to_string(fps) + "/1";
        const std::string br_arg = "target-bitrate=" + std::to_string(bitrate * 1000);
        const std::string gop_arg = "keyframe-max-dist=" + std::to_string(fps);

        std::vector<const char*> args = {
            "gst-launch-1.0", "-q",
            "fdsrc", "fd=0", "!",
            "rawvideoparse", "format=bgr", w_arg.c_str(), h_arg.c_str(), fps_arg.c_str(), "!",
            "videoconvert", "!",
            "video/x-raw,format=I420", "!",
            "vp8enc", "deadline=1", "cpu-used=8",
            br_arg.c_str(), gop_arg.c_str(), "!",
            "webmmux", "streamable=true", "!",
            "fdsink", "fd=1", "sync=false",
            nullptr
        };
        ::execvp("gst-launch-1.0", const_cast<char* const*>(args.data()));
        _exit(127);
    }

    // Parent
    ::close(in_pipe[0]);
    ::close(out_pipe[1]);
    gst_stdin_fd_ = in_pipe[1];
    gst_stdout_fd_ = out_pipe[0];
    gst_pid_ = pid;
    session_running_.store(true, std::memory_order_release);

    std::cout << "[PreviewStreamer] Started VP8 WebM stream for " << cam_id
              << " (" << out_w << "x" << out_h << " @ " << fps << "fps, "
              << bitrate << " kbps)\n";

    // Feeder thread: pushes latest BGR24 frame at target_fps into GStreamer stdin
    feeder_thread_ = std::thread([this, out_w, out_h, fps] {
        const auto period = std::chrono::microseconds(1'000'000 / fps);
        std::vector<uint8_t> bgr_buf(static_cast<size_t>(out_w) * out_h * 3, 24);
        while (session_running_.load(std::memory_order_acquire)) {
            const auto t0 = std::chrono::steady_clock::now();
            Frame snap;
            {
                std::lock_guard<std::mutex> flock(frame_mu_);
                snap = latest_frame_;
            }
            if (snap.valid()) {
                convert_frame_to_bgr24(snap, out_w, out_h, bgr_buf);
            }
            if (!write_all_fd(gst_stdin_fd_, bgr_buf.data(), bgr_buf.size())) {
                break;
            }
            const auto elapsed = std::chrono::steady_clock::now() - t0;
            if (elapsed < period) {
                std::this_thread::sleep_for(period - elapsed);
            }
        }
    });

    // Reader thread: reads WebM stream chunks from GStreamer stdout and sends them to Car
    reader_thread_ = std::thread([this, cam_id] {
        std::vector<uint8_t> buf(64 * 1024);
        bool first_chunk = true;
        while (session_running_.load(std::memory_order_acquire)) {
            ssize_t n = ::read(gst_stdout_fd_, buf.data(), buf.size());
            if (n < 0) {
                if (errno == EINTR) continue;
                break;
            }
            if (n == 0) {
                break;
            }
            if (!send_video_chunk(cam_id, first_chunk, true, buf.data(), static_cast<size_t>(n))) {
                break;
            }
            first_chunk = false;
        }
    });
}

void PreviewStreamer::stop_encoding_session() {
    std::lock_guard<std::mutex> lock(session_mu_);
    session_running_.store(false, std::memory_order_release);
    streaming_active_.store(false, std::memory_order_release);

    {
        std::lock_guard<std::mutex> flock(frame_mu_);
        active_cam_id_.clear();
        latest_frame_ = Frame{};
    }

    if (gst_stdin_fd_ >= 0) {
        ::close(gst_stdin_fd_);
        gst_stdin_fd_ = -1;
    }
    if (gst_stdout_fd_ >= 0) {
        ::close(gst_stdout_fd_);
        gst_stdout_fd_ = -1;
    }
    if (gst_pid_ > 0) {
        ::kill(gst_pid_, SIGTERM);
        int status = 0;
        ::waitpid(gst_pid_, &status, 0);
        gst_pid_ = -1;
    }
    if (feeder_thread_.joinable()) {
        feeder_thread_.join();
    }
    if (reader_thread_.joinable()) {
        reader_thread_.join();
    }
}

} // namespace vision
