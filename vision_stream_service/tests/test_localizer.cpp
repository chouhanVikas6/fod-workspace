#include "vision/spatial_localizer.hpp"

#include <cassert>
#include <cmath>
#include <iostream>

using namespace vision;

static bool approx(double a, double b, double eps = 1e-2) {
    return std::abs(a - b) <= eps;
}

static void test_forward_pitch_ground_intersection() {
    CameraConfig cam;
    cam.id = "cam-center";
    cam.width = 1920;
    cam.height = 1080;
    cam.intrinsics = {1000.0, 1000.0, 960.0, 540.0, {}};
    // Mounted 2.0m above ground, pitched 45 degrees downward, 0 roll, 0 yaw
    cam.extrinsics.translation_m = {1.0, 0.0, 2.0};
    cam.extrinsics.rotation_rpy_deg = {0.0, 45.0, 0.0};

    VehiclePose pose;
    pose.lat = 28.556162;
    pose.lon = 77.100281;
    pose.heading_deg = 0.0; // Facing North
    pose.sd_m = 0.15;

    SpatialLocalizer loc({cam}, 0.0, 0.25, 60.0, pose);

    // Principal point (960, 540) at 45 deg pitch from z=2m hits ground 2m ahead of camera => x = 1 + 2 = 3.0m, y = 0.0m
    double x_m = 0.0, y_m = 0.0;
    assert(loc.project_pixel_to_ground(cam, 960.0, 540.0, x_m, y_m));
    assert(approx(x_m, 3.0, 1e-3));
    assert(approx(y_m, 0.0, 1e-3));

    // Localize a bounding box whose bottom-center is at (960, 540)
    BoundingBox box{930.0f, 480.0f, 60.0f, 60.0f};
    auto res = loc.localize("cam-center", box);
    assert(res.valid);
    assert(approx(res.local_x_m, 3.0, 1e-3));
    assert(approx(res.local_y_m, 0.0, 1e-3));
    assert(res.estimated_size_m > 0.05 && res.estimated_size_m < 0.5);
    // Moving 3m North increases latitude slightly, longitude unchanged
    assert(res.lat > pose.lat);
    assert(approx(res.lon, pose.lon, 1e-7));
}

static void test_above_horizon_rejected() {
    CameraConfig cam;
    cam.id = "cam-level";
    cam.intrinsics = {1000.0, 1000.0, 960.0, 540.0, {}};
    cam.extrinsics.translation_m = {0.0, 0.0, 2.0};
    cam.extrinsics.rotation_rpy_deg = {0.0, 0.0, 0.0}; // Horizontal

    SpatialLocalizer loc({cam}, 0.0, 0.25, 60.0, VehiclePose{});
    double x_m = 0.0, y_m = 0.0;
    // Pixel above center (v=100) points into the sky -> must fail intersection
    assert(!loc.project_pixel_to_ground(cam, 960.0, 100.0, x_m, y_m));
}

int main() {
    test_forward_pitch_ground_intersection();
    test_above_horizon_rejected();
    std::cout << "[PASS] test_localizer\n";
    return 0;
}
