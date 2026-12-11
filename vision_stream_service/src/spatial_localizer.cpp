#include "vision/spatial_localizer.hpp"

#include <array>
#include <cmath>

namespace vision {
namespace {

constexpr double kPi = 3.14159265358979323846;
constexpr double kDegToRad = kPi / 180.0;
constexpr double kEarthRadiusM = 6378137.0;

struct Vec3 {
    double x{0.0};
    double y{0.0};
    double z{0.0};
};

// Rotate a vector from standard optical camera frame (x=right, y=down, z=forward)
// into vehicle body frame (x=forward, y=left, z=up), then apply R_z(yaw) * R_y(pitch) * R_x(roll).
Vec3 camera_ray_to_vehicle(const Vec3& ray_cam, const std::array<double, 3>& rpy_deg) {
    // 1. Optical -> vehicle nominal alignment (0,0,0 rpy looks straight forward along +X):
    //    veh_x =  cam_z (forward)
    //    veh_y = -cam_x (left)
    //    veh_z = -cam_y (up)
    const double vx0 = ray_cam.z;
    const double vy0 = -ray_cam.x;
    const double vz0 = -ray_cam.y;

    const double r = rpy_deg[0] * kDegToRad;
    const double p = rpy_deg[1] * kDegToRad; // positive pitch = nose/camera tilted downward
    const double y = rpy_deg[2] * kDegToRad; // positive yaw = rotated left (CCW around +Z)

    const double cr = std::cos(r), sr = std::sin(r);
    const double cp = std::cos(p), sp = std::sin(p);
    const double cy = std::cos(y), sy = std::sin(y);

    // Rx(roll)
    const double x1 = vx0;
    const double y1 = cr * vy0 - sr * vz0;
    const double z1 = sr * vy0 + cr * vz0;

    // Ry(pitch): right-handed rotation around +Y tilts +X toward -Z when pitch > 0
    const double x2 = cp * x1 + sp * z1;
    const double y2 = y1;
    const double z2 = -sp * x1 + cp * z1;

    // Rz(yaw)
    return Vec3{
        cy * x2 - sy * y2,
        sy * x2 + cy * y2,
        z2
    };
}

} // namespace

SpatialLocalizer::SpatialLocalizer(const std::vector<CameraConfig>& cameras,
                                   double ground_plane_z_m,
                                   double default_sd_m,
                                   double max_range_m,
                                   VehiclePose initial_pose)
    : ground_plane_z_m_(ground_plane_z_m),
      default_sd_m_(default_sd_m),
      max_range_m_(max_range_m),
      vehicle_pose_(initial_pose) {
    for (const auto& cam : cameras) {
        cameras_.emplace(cam.id, cam);
    }
}

void SpatialLocalizer::update_vehicle_pose(const VehiclePose& pose) {
    std::lock_guard<std::mutex> lock(pose_mutex_);
    vehicle_pose_ = pose;
}

VehiclePose SpatialLocalizer::current_vehicle_pose() const {
    std::lock_guard<std::mutex> lock(pose_mutex_);
    return vehicle_pose_;
}

bool SpatialLocalizer::project_pixel_to_ground(const CameraConfig& cam,
                                               double u,
                                               double v,
                                               double& out_x_m,
                                               double& out_y_m) const {
    if (cam.intrinsics.fx <= 0.0 || cam.intrinsics.fy <= 0.0) {
        return false;
    }

    // Back-project pixel to unit-depth ray in optical camera frame
    const Vec3 ray_cam{
        (u - cam.intrinsics.cx) / cam.intrinsics.fx,
        (v - cam.intrinsics.cy) / cam.intrinsics.fy,
        1.0
    };

    const Vec3 dir = camera_ray_to_vehicle(ray_cam, cam.extrinsics.rotation_rpy_deg);

    const double cam_x = cam.extrinsics.translation_m[0];
    const double cam_y = cam.extrinsics.translation_m[1];
    const double cam_z = cam.extrinsics.translation_m[2];

    // Intersect P(t) = C + t * dir with plane z = ground_plane_z_m_
    if (std::abs(dir.z) < 1e-6) {
        return false;
    }
    const double t = (ground_plane_z_m_ - cam_z) / dir.z;
    if (t <= 0.0) {
        // Ray points above the horizon / behind camera
        return false;
    }

    out_x_m = cam_x + t * dir.x;
    out_y_m = cam_y + t * dir.y;

    const double range = std::hypot(out_x_m - cam_x, out_y_m - cam_y);
    return range <= max_range_m_;
}

void SpatialLocalizer::local_to_wgs84(const VehiclePose& pose,
                                      double local_x_m,
                                      double local_y_m,
                                      double& out_lat,
                                      double& out_lon) noexcept {
    // Vehicle heading: 0 deg = North, 90 deg = East (clockwise)
    // Vehicle frame: local_x = forward, local_y = left
    const double hdg_rad = pose.heading_deg * kDegToRad;
    const double north_m = local_x_m * std::cos(hdg_rad) + local_y_m * std::sin(hdg_rad);
    const double east_m = local_x_m * std::sin(hdg_rad) - local_y_m * std::cos(hdg_rad);

    const double dlat_rad = north_m / kEarthRadiusM;
    const double cos_lat = std::max(1e-6, std::cos(pose.lat * kDegToRad));
    const double dlon_rad = east_m / (kEarthRadiusM * cos_lat);

    out_lat = pose.lat + dlat_rad / kDegToRad;
    out_lon = pose.lon + dlon_rad / kDegToRad;
}

Localization SpatialLocalizer::localize(const std::string& cam_id,
                                        const BoundingBox& bbox) const {
    Localization loc;
    auto it = cameras_.find(cam_id);
    if (it == cameras_.end()) {
        return loc;
    }
    const CameraConfig& cam = it->second;

    // Ground contact point is the bottom-center of the bounding box
    const double u_contact = static_cast<double>(bbox.center_x());
    const double v_contact = static_cast<double>(bbox.bottom_center_y());

    double x_m = 0.0;
    double y_m = 0.0;
    if (!project_pixel_to_ground(cam, u_contact, v_contact, x_m, y_m)) {
        return loc;
    }

    // Estimate physical width on the ground plane using left & right bottom corners
    double xl = 0.0, yl = 0.0, xr = 0.0, yr = 0.0;
    double est_size_m = 0.0;
    if (project_pixel_to_ground(cam, bbox.x, v_contact, xl, yl) &&
        project_pixel_to_ground(cam, bbox.x + bbox.width, v_contact, xr, yr)) {
        est_size_m = std::hypot(xr - xl, yr - yl);
    }

    const VehiclePose pose = current_vehicle_pose();
    double lat = 0.0;
    double lon = 0.0;
    local_to_wgs84(pose, x_m, y_m, lat, lon);

    loc.local_x_m = x_m;
    loc.local_y_m = y_m;
    loc.local_z_m = ground_plane_z_m_;
    loc.lat = lat;
    loc.lon = lon;
    loc.sd_m = pose.sd_m > 0.0 ? pose.sd_m : default_sd_m_;
    loc.estimated_size_m = est_size_m;
    loc.valid = true;
    return loc;
}

} // namespace vision
