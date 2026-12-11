#pragma once

#include "vision/types.hpp"

#include <mutex>
#include <string>
#include <unordered_map>
#include <vector>

namespace vision {

/**
 * Projects 2D image bounding boxes from calibrated cameras onto the runway
 * ground plane in vehicle-local coordinates, then transforms to WGS84 (lat, lon)
 * using the latest vehicle RTK pose.
 */
class SpatialLocalizer {
public:
    SpatialLocalizer(const std::vector<CameraConfig>& cameras,
                     double ground_plane_z_m,
                     double default_sd_m,
                     double max_range_m,
                     VehiclePose initial_pose);

    void update_vehicle_pose(const VehiclePose& pose);
    [[nodiscard]] VehiclePose current_vehicle_pose() const;

    /**
     * Project a 2D detection bounding box from cam_id to vehicle-local 3D
     * and WGS84 lat/lon coordinates.
     */
    [[nodiscard]] Localization localize(const std::string& cam_id,
                                        const BoundingBox& bbox) const;

    /**
     * Pure geometric helper: project a single pixel (u, v) to the ground plane
     * in vehicle body frame (x=forward, y=left, z=ground_plane_z_m).
     */
    [[nodiscard]] bool project_pixel_to_ground(const CameraConfig& cam,
                                               double u,
                                               double v,
                                               double& out_x_m,
                                               double& out_y_m) const;

    /**
     * Convert vehicle-local (x=forward, y=left) offset at a given VehiclePose
     * to WGS84 (lat, lon) in degrees.
     */
    static void local_to_wgs84(const VehiclePose& pose,
                               double local_x_m,
                               double local_y_m,
                               double& out_lat,
                               double& out_lon) noexcept;

private:
    std::unordered_map<std::string, CameraConfig> cameras_;
    double ground_plane_z_m_{0.0};
    double default_sd_m_{0.25};
    double max_range_m_{60.0};

    mutable std::mutex pose_mutex_;
    VehiclePose vehicle_pose_;
};

} // namespace vision
