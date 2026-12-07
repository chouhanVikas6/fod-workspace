use chrono::Utc;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use tokio::sync::Mutex;
use zoid_db::models::MissionCoverageRow;

pub const DEFAULT_CELL_SIZE_M: f64 = 0.5;
const METERS_PER_DEG_LAT: f64 = 111_139.0;
const MAX_LOCAL_SPAN_M: f64 = 500.0;
const MAX_RENDER_VERTICES: usize = 4_000;

#[derive(Debug, Clone)]
pub struct MissionGridState {
    pub origin_lat: f64,
    pub origin_lon: f64,
    pub cell_size_m: f64,
    pub cells: HashSet<(i32, i32)>,
    pub processed_frames: i64,
    pub last_updated_ms: i64,
    pub cached_geojson: String,
    pub covered_area_sq_m: f64,
}

#[derive(Debug, Clone)]
pub struct MergeOutcome {
    pub accepted_polygons: u32,
    pub rejected_polygons: u32,
    pub row: MissionCoverageRow,
}

pub struct CoverageMerger {
    missions: Mutex<HashMap<i64, MissionGridState>>,
}

impl CoverageMerger {
    pub fn new() -> Self {
        Self {
            missions: Mutex::new(HashMap::new()),
        }
    }

    pub async fn hydrate_if_missing(&self, row: &MissionCoverageRow) {
        let mut guard = self.missions.lock().await;
        if guard.contains_key(&row.mission_id) {
            return;
        }
        let (Some(origin_lat), Some(origin_lon)) = (row.origin_lat, row.origin_lon) else {
            return;
        };
        let cell_size_m = if row.cell_size_m > 0.05 {
            row.cell_size_m
        } else {
            DEFAULT_CELL_SIZE_M
        };
        let parsed_cells: Vec<[i32; 2]> =
            serde_json::from_str(&row.cells_json).unwrap_or_default();
        let cells: HashSet<(i32, i32)> = parsed_cells.into_iter().map(|c| (c[0], c[1])).collect();
        guard.insert(
            row.mission_id,
            MissionGridState {
                origin_lat,
                origin_lon,
                cell_size_m,
                cells,
                processed_frames: row.processed_frames,
                last_updated_ms: row.last_updated_ms,
                cached_geojson: row.coverage_geojson.clone(),
                covered_area_sq_m: row.covered_area_sq_m,
            },
        );
    }

    pub async fn merge_batch(
        &self,
        mission_id: i64,
        polygons: &[Vec<(f64, f64)>],
        now_ms: i64,
    ) -> MergeOutcome {
        let mut guard = self.missions.lock().await;

        let mut accepted = 0u32;
        let mut rejected = 0u32;

        for raw_ring in polygons {
            let Some(clean_ring) = sanitize_lon_lat_ring(raw_ring) else {
                rejected += 1;
                continue;
            };

            let state = guard.entry(mission_id).or_insert_with(|| {
                let (c_lon, c_lat) = ring_centroid(&clean_ring);
                MissionGridState {
                    origin_lat: c_lat,
                    origin_lon: c_lon,
                    cell_size_m: DEFAULT_CELL_SIZE_M,
                    cells: HashSet::new(),
                    processed_frames: 0,
                    last_updated_ms: 0,
                    cached_geojson: "null".to_string(),
                    covered_area_sq_m: 0.0,
                }
            });

            let local_ring: Vec<(f64, f64)> = clean_ring
                .iter()
                .map(|&(lon, lat)| to_local_m(lon, lat, state.origin_lon, state.origin_lat))
                .collect();

            if !local_span_valid(&local_ring) {
                rejected += 1;
                continue;
            }

            rasterize_polygon(&local_ring, state.cell_size_m, &mut state.cells);
            accepted += 1;
            state.processed_frames += 1;
        }

        let state = guard.entry(mission_id).or_insert_with(|| MissionGridState {
            origin_lat: 0.0,
            origin_lon: 0.0,
            cell_size_m: DEFAULT_CELL_SIZE_M,
            cells: HashSet::new(),
            processed_frames: 0,
            last_updated_ms: 0,
            cached_geojson: "null".to_string(),
            covered_area_sq_m: 0.0,
        });

        if accepted > 0 {
            let (geojson_str, area_sq_m) =
                build_multipolygon_geojson(&state.cells, state.cell_size_m, state.origin_lon, state.origin_lat);
            state.cached_geojson = geojson_str;
            state.covered_area_sq_m = area_sq_m;
            state.last_updated_ms = now_ms;
        }

        let cells_vec: Vec<[i32; 2]> = state.cells.iter().map(|&(gx, gy)| [gx, gy]).collect();
        let cells_json = serde_json::to_string(&cells_vec).unwrap_or_else(|_| "[]".to_string());

        let row = MissionCoverageRow {
            mission_id,
            coverage_geojson: state.cached_geojson.clone(),
            covered_area_sq_m: state.covered_area_sq_m,
            processed_frames: state.processed_frames,
            origin_lat: if state.cells.is_empty() {
                None
            } else {
                Some(state.origin_lat)
            },
            origin_lon: if state.cells.is_empty() {
                None
            } else {
                Some(state.origin_lon)
            },
            cell_size_m: state.cell_size_m,
            cells_json,
            last_updated_ms: state.last_updated_ms,
            updated_at: Utc::now(),
        };

        MergeOutcome {
            accepted_polygons: accepted,
            rejected_polygons: rejected,
            row,
        }
    }
}

fn sanitize_lon_lat_ring(ring: &[(f64, f64)]) -> Option<Vec<(f64, f64)>> {
    let mut pts: Vec<(f64, f64)> = ring
        .iter()
        .copied()
        .filter(|&(lon, lat)| {
            lon.is_finite()
                && lat.is_finite()
                && (-180.0..=180.0).contains(&lon)
                && (-90.0..=90.0).contains(&lat)
        })
        .collect();

    if pts.len() >= 2 {
        let first = pts[0];
        let last = *pts.last().unwrap();
        if (first.0 - last.0).abs() < 1e-11 && (first.1 - last.1).abs() < 1e-11 {
            pts.pop();
        }
    }

    if pts.len() < 3 {
        return None;
    }
    Some(pts)
}

fn ring_centroid(pts: &[(f64, f64)]) -> (f64, f64) {
    let n = pts.len() as f64;
    let (sx, sy) = pts.iter().fold((0.0, 0.0), |acc, &(x, y)| (acc.0 + x, acc.1 + y));
    (sx / n, sy / n)
}

fn to_local_m(lon: f64, lat: f64, origin_lon: f64, origin_lat: f64) -> (f64, f64) {
    let cos_lat = origin_lat.to_radians().cos().abs().max(0.01);
    let x = (lon - origin_lon) * METERS_PER_DEG_LAT * cos_lat;
    let y = (lat - origin_lat) * METERS_PER_DEG_LAT;
    (x, y)
}

fn to_lon_lat(x: f64, y: f64, origin_lon: f64, origin_lat: f64) -> [f64; 2] {
    let cos_lat = origin_lat.to_radians().cos().abs().max(0.01);
    let lon = origin_lon + x / (METERS_PER_DEG_LAT * cos_lat);
    let lat = origin_lat + y / METERS_PER_DEG_LAT;
    [lon, lat]
}

fn local_span_valid(local_ring: &[(f64, f64)]) -> bool {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &(x, y) in local_ring {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    (max_x - min_x) <= MAX_LOCAL_SPAN_M && (max_y - min_y) <= MAX_LOCAL_SPAN_M
}

fn point_in_polygon(px: f64, py: f64, ring: &[(f64, f64)]) -> bool {
    let mut inside = false;
    let n = ring.len();
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = ring[i];
        let (xj, yj) = ring[j];
        let intersects = ((yi > py) != (yj > py))
            && (px < (xj - xi) * (py - yi) / ((yj - yi) + 1e-18) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn rasterize_polygon(local_ring: &[(f64, f64)], cell_size_m: f64, cells: &mut HashSet<(i32, i32)>) {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &(x, y) in local_ring {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }

    let gx_min = (min_x / cell_size_m).floor() as i32 - 1;
    let gx_max = (max_x / cell_size_m).ceil() as i32 + 1;
    let gy_min = (min_y / cell_size_m).floor() as i32 - 1;
    let gy_max = (max_y / cell_size_m).ceil() as i32 + 1;

    let mut inserted_any = false;
    for gy in gy_min..=gy_max {
        let cy = (gy as f64 + 0.5) * cell_size_m;
        for gx in gx_min..=gx_max {
            let cx = (gx as f64 + 0.5) * cell_size_m;
            if point_in_polygon(cx, cy, local_ring) {
                cells.insert((gx, gy));
                inserted_any = true;
            }
        }
    }

    if !inserted_any {
        let (cx, cy) = ring_centroid(local_ring);
        cells.insert((
            (cx / cell_size_m).floor() as i32,
            (cy / cell_size_m).floor() as i32,
        ));
    }
}

fn extract_boundary_loops(cells: &HashSet<(i32, i32)>) -> Vec<Vec<(i32, i32)>> {
    let mut adj: HashMap<(i32, i32), Vec<(i32, i32)>> = HashMap::new();

    for &(gx, gy) in cells {
        if !cells.contains(&(gx, gy - 1)) {
            adj.entry((gx, gy)).or_default().push((gx + 1, gy));
        }
        if !cells.contains(&(gx + 1, gy)) {
            adj.entry((gx + 1, gy)).or_default().push((gx + 1, gy + 1));
        }
        if !cells.contains(&(gx, gy + 1)) {
            adj.entry((gx + 1, gy + 1)).or_default().push((gx, gy + 1));
        }
        if !cells.contains(&(gx - 1, gy)) {
            adj.entry((gx, gy + 1)).or_default().push((gx, gy));
        }
    }

    let mut loops = Vec::new();
    while let Some(&start) = adj.keys().min() {
        let Some(next) = pop_first(&mut adj, start) else {
            break;
        };
        let mut ring = vec![start];
        let mut prev = start;
        let mut curr = next;

        while curr != start {
            ring.push(curr);
            let in_dx = (curr.0 - prev.0).signum();
            let in_dy = (curr.1 - prev.1).signum();
            let Some(chosen) = pop_best_left_turn(&mut adj, curr, (in_dx, in_dy)) else {
                break;
            };
            prev = curr;
            curr = chosen;
        }

        if ring.len() >= 3 {
            loops.push(remove_collinear_grid(&ring));
        }
    }

    loops
}

fn pop_first(adj: &mut HashMap<(i32, i32), Vec<(i32, i32)>>, v: (i32, i32)) -> Option<(i32, i32)> {
    let list = adj.get_mut(&v)?;
    let next = list.remove(0);
    if list.is_empty() {
        adj.remove(&v);
    }
    Some(next)
}

fn pop_best_left_turn(
    adj: &mut HashMap<(i32, i32), Vec<(i32, i32)>>,
    curr: (i32, i32),
    in_dir: (i32, i32),
) -> Option<(i32, i32)> {
    let list = adj.get_mut(&curr)?;
    if list.len() == 1 {
        let next = list.remove(0);
        adj.remove(&curr);
        return Some(next);
    }

    let (dx, dy) = in_dir;
    let preferred_dirs = [
        (-dy, dx),   // sharpest left turn (keeps interior on left)
        (dx, dy),    // straight
        (dy, -dx),   // right turn
        (-dx, -dy),  // u-turn
    ];

    let mut chosen_idx = 0usize;
    let mut best_rank = usize::MAX;
    for (idx, &cand) in list.iter().enumerate() {
        let od = ((cand.0 - curr.0).signum(), (cand.1 - curr.1).signum());
        let rank = preferred_dirs
            .iter()
            .position(|&d| d == od)
            .unwrap_or(usize::MAX);
        if rank < best_rank {
            best_rank = rank;
            chosen_idx = idx;
        }
    }

    let next = list.remove(chosen_idx);
    if list.is_empty() {
        adj.remove(&curr);
    }
    Some(next)
}

fn remove_collinear_grid(ring: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let n = ring.len();
    if n < 3 {
        return ring.to_vec();
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let prev = ring[(i + n - 1) % n];
        let curr = ring[i];
        let next = ring[(i + 1) % n];
        let cross = (curr.0 - prev.0) * (next.1 - curr.1) - (curr.1 - prev.1) * (next.0 - curr.0);
        if cross != 0 {
            out.push(curr);
        }
    }
    if out.len() >= 3 {
        out
    } else {
        ring.to_vec()
    }
}

fn signed_area_m2(ring: &[(f64, f64)]) -> f64 {
    let n = ring.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let (x1, y1) = ring[i];
        let (x2, y2) = ring[(i + 1) % n];
        sum += x1 * y2 - x2 * y1;
    }
    0.5 * sum
}

fn perp_distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len_sq = dx * dx + dy * dy;
    if len_sq < 1e-12 {
        return ((p.0 - a.0).powi(2) + (p.1 - a.1).powi(2)).sqrt();
    }
    ((p.0 - a.0) * dy - (p.1 - a.1) * dx).abs() / len_sq.sqrt()
}

fn rdp_open(pts: &[(f64, f64)], eps: f64) -> Vec<(f64, f64)> {
    if pts.len() <= 2 {
        return pts.to_vec();
    }
    let first = pts[0];
    let last = pts[pts.len() - 1];
    let mut max_d = 0.0;
    let mut max_idx = 0;
    for (i, &p) in pts.iter().enumerate().take(pts.len() - 1).skip(1) {
        let d = perp_distance(p, first, last);
        if d > max_d {
            max_d = d;
            max_idx = i;
        }
    }
    if max_d > eps {
        let mut left = rdp_open(&pts[..=max_idx], eps);
        let right = rdp_open(&pts[max_idx..], eps);
        left.pop();
        left.extend(right);
        left
    } else {
        vec![first, last]
    }
}

fn simplify_closed_ring(ring: &[(f64, f64)], eps: f64) -> Vec<(f64, f64)> {
    if ring.len() <= 6 || eps <= 0.0 {
        return ring.to_vec();
    }
    let mut closed = Vec::with_capacity(ring.len() + 1);
    closed.extend_from_slice(ring);
    closed.push(ring[0]);
    let mut simplified = rdp_open(&closed, eps);
    if simplified.len() > 1 {
        simplified.pop();
    }
    if simplified.len() >= 3 {
        simplified
    } else {
        ring.to_vec()
    }
}

fn build_multipolygon_geojson(
    cells: &HashSet<(i32, i32)>,
    cell_size_m: f64,
    origin_lon: f64,
    origin_lat: f64,
) -> (String, f64) {
    let area_sq_m = (cells.len() as f64) * cell_size_m * cell_size_m;
    if cells.is_empty() {
        return ("null".to_string(), 0.0);
    }

    let grid_loops = extract_boundary_loops(cells);
    let raw_metric_loops: Vec<Vec<(f64, f64)>> = grid_loops
        .into_iter()
        .map(|loop_pts| {
            loop_pts
                .into_iter()
                .map(|(gx, gy)| (gx as f64 * cell_size_m, gy as f64 * cell_size_m))
                .collect()
        })
        .collect();

    let mut eps = 0.5 * cell_size_m;
    let mut metric_loops: Vec<Vec<(f64, f64)>> = raw_metric_loops
        .iter()
        .map(|r| simplify_closed_ring(r, eps))
        .collect();

    let total_verts: usize = metric_loops.iter().map(|r| r.len()).sum();
    if total_verts > MAX_RENDER_VERTICES {
        eps = 1.0 * cell_size_m;
        metric_loops = raw_metric_loops
            .iter()
            .map(|r| simplify_closed_ring(r, eps))
            .collect();
    }

    let mut outers: Vec<(f64, Vec<(f64, f64)>)> = Vec::new();
    let mut holes: Vec<Vec<(f64, f64)>> = Vec::new();

    for loop_pts in metric_loops {
        let area = signed_area_m2(&loop_pts);
        if area > 1e-6 {
            outers.push((area, loop_pts));
        } else if area < -1e-6 {
            holes.push(loop_pts);
        }
    }

    if outers.is_empty() {
        return ("null".to_string(), 0.0);
    }

    let mut polys_rings: Vec<Vec<Vec<(f64, f64)>>> =
        outers.iter().map(|(_, outer)| vec![outer.clone()]).collect();

    for hole in holes {
        let sample = hole[0];
        let mut best_idx: Option<usize> = None;
        let mut best_area = f64::INFINITY;
        for (idx, (area, outer)) in outers.iter().enumerate() {
            if *area < best_area && point_in_polygon(sample.0, sample.1, outer) {
                best_area = *area;
                best_idx = Some(idx);
            }
        }
        if let Some(idx) = best_idx {
            polys_rings[idx].push(hole);
        }
    }

    let coordinates: Vec<Vec<Vec<[f64; 2]>>> = polys_rings
        .into_iter()
        .map(|poly| {
            poly.into_iter()
                .map(|ring| {
                    let mut geo_ring: Vec<[f64; 2]> = ring
                        .into_iter()
                        .map(|(x, y)| to_lon_lat(x, y, origin_lon, origin_lat))
                        .collect();
                    if let Some(&first) = geo_ring.first() {
                        geo_ring.push(first);
                    }
                    geo_ring
                })
                .collect()
        })
        .collect();

    let geojson = json!({
        "type": "MultiPolygon",
        "coordinates": coordinates,
    });
    (geojson.to_string(), area_sq_m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn meter_box(origin_lon: f64, origin_lat: f64, x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<(f64, f64)> {
        let p1 = to_lon_lat(x0, y0, origin_lon, origin_lat);
        let p2 = to_lon_lat(x1, y0, origin_lon, origin_lat);
        let p3 = to_lon_lat(x1, y1, origin_lon, origin_lat);
        let p4 = to_lon_lat(x0, y1, origin_lon, origin_lat);
        vec![
            (p1[0], p1[1]),
            (p2[0], p2[1]),
            (p3[0], p3[1]),
            (p4[0], p4[1]),
            (p1[0], p1[1]),
        ]
    }

    #[tokio::test]
    async fn test_single_one_meter_polygon() {
        let merger = CoverageMerger::new();
        let poly = meter_box(77.373276, 28.510936, -0.5, -0.5, 0.5, 0.5);
        let out = merger.merge_batch(1, &[poly], 1000).await;

        assert_eq!(out.accepted_polygons, 1);
        assert_eq!(out.rejected_polygons, 0);
        assert!((out.row.covered_area_sq_m - 1.0).abs() < 0.05);

        let v: Value = serde_json::from_str(&out.row.coverage_geojson).unwrap();
        assert_eq!(v["type"], "MultiPolygon");
        let ring = v["coordinates"][0][0].as_array().unwrap();
        assert_eq!(ring.first(), ring.last());
        assert!(ring.len() >= 5);
    }

    #[tokio::test]
    async fn test_five_adjacent_camera_polygons_merge_into_one() {
        let merger = CoverageMerger::new();
        let polys: Vec<Vec<(f64, f64)>> = (0..5)
            .map(|i| {
                let x0 = -2.5 + (i as f64);
                meter_box(77.373276, 28.510936, x0, -0.5, x0 + 1.0, 0.5)
            })
            .collect();
        let out = merger.merge_batch(2, &polys, 2000).await;

        assert_eq!(out.accepted_polygons, 5);
        assert!((out.row.covered_area_sq_m - 5.0).abs() < 0.1);

        let v: Value = serde_json::from_str(&out.row.coverage_geojson).unwrap();
        assert_eq!(v["type"], "MultiPolygon");
        assert_eq!(v["coordinates"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn test_overlapping_passes_do_not_double_count() {
        let merger = CoverageMerger::new();
        let p1 = meter_box(77.373276, 28.510936, 0.0, 0.0, 2.0, 1.0);
        let p2 = meter_box(77.373276, 28.510936, 1.0, 0.0, 3.0, 1.0);
        let _ = merger.merge_batch(3, &[p1], 1000).await;
        let out = merger.merge_batch(3, &[p2], 2000).await;

        assert!((out.row.covered_area_sq_m - 3.0).abs() < 0.1);
        assert_eq!(out.row.processed_frames, 2);
    }

    #[tokio::test]
    async fn test_ring_with_hole_preserves_interior_ring() {
        let merger = CoverageMerger::new();
        let polys = vec![
            meter_box(77.373276, 28.510936, 0.0, 0.0, 3.0, 1.0),
            meter_box(77.373276, 28.510936, 2.0, 1.0, 3.0, 2.0),
            meter_box(77.373276, 28.510936, 0.0, 2.0, 3.0, 3.0),
            meter_box(77.373276, 28.510936, 0.0, 1.0, 1.0, 2.0),
        ];
        let out = merger.merge_batch(4, &polys, 3000).await;

        assert!((out.row.covered_area_sq_m - 8.0).abs() < 0.2);
        let v: Value = serde_json::from_str(&out.row.coverage_geojson).unwrap();
        let poly0 = v["coordinates"][0].as_array().unwrap();
        assert_eq!(poly0.len(), 2); // 1 outer ring + 1 hole ring
    }
}
