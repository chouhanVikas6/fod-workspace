import * as turf from '@turf/turf';
import type { Feature, MultiPolygon, Polygon } from 'geojson';
import type {
  CameraFootprintCorners,
  CoverageGeometry,
  LngLat,
} from '@/types/coverage';

const MAX_VERTICES_BEFORE_SIMPLIFY = 4000;
const SIMPLIFY_TOLERANCE_DEG = 0.000001; // ~0.11 m at equator
const GPS_JUMP_WARNING_METERS = 500;

export interface FootprintValidationResult {
  valid: boolean;
  reason?: string;
  footprint?: CameraFootprintCorners;
}

export function isValidLngLat(coord: unknown): coord is LngLat {
  if (!Array.isArray(coord) || coord.length < 2) return false;
  const lon = Number(coord[0]);
  const lat = Number(coord[1]);
  if (!Number.isFinite(lon) || !Number.isFinite(lat)) return false;
  if (lon < -180 || lon > 180 || lat < -90 || lat > 90) return false;
  if (lon === 0 && lat === 0) return false;
  return true;
}

export function validateFootprint(
  raw: Partial<CameraFootprintCorners> | null | undefined
): FootprintValidationResult {
  if (!raw || typeof raw !== 'object') {
    return { valid: false, reason: 'Missing footprint object' };
  }

  const { A, B, C, D } = raw;
  if (!isValidLngLat(A)) return { valid: false, reason: 'Invalid or missing corner A' };
  if (!isValidLngLat(B)) return { valid: false, reason: 'Invalid or missing corner B' };
  if (!isValidLngLat(C)) return { valid: false, reason: 'Invalid or missing corner C' };
  if (!isValidLngLat(D)) return { valid: false, reason: 'Invalid or missing corner D' };

  const normalized: CameraFootprintCorners = {
    A: [Number(A[0]), Number(A[1])],
    B: [Number(B[0]), Number(B[1])],
    C: [Number(C[0]), Number(C[1])],
    D: [Number(D[0]), Number(D[1])],
  };

  // Build closed ring A -> B -> D -> C -> A
  const ring: LngLat[] = [
    normalized.A,
    normalized.B,
    normalized.D,
    normalized.C,
    normalized.A,
  ];

  try {
    const poly = turf.polygon([ring]);
    const areaSqM = turf.area(poly);
    if (!Number.isFinite(areaSqM) || areaSqM <= 0.01) {
      return { valid: false, reason: 'Degenerate zero-area footprint polygon' };
    }
    const kinks = turf.kinks(poly);
    if (kinks.features.length > 0) {
      return { valid: false, reason: 'Self-intersecting footprint polygon' };
    }
    if (!turf.booleanValid(poly)) {
      return { valid: false, reason: 'Invalid GeoJSON polygon geometry' };
    }
  } catch (err: any) {
    return { valid: false, reason: err?.message || 'Polygon validation failed' };
  }

  return { valid: true, footprint: normalized };
}

/**
 * Generates a closed GeoJSON Polygon feature from validated corners in A -> B -> D -> C -> A order.
 */
export function footprintToPolygonFeature(
  footprint: CameraFootprintCorners
): Feature<Polygon> {
  const ring: LngLat[] = [
    footprint.A,
    footprint.B,
    footprint.D,
    footprint.C,
    footprint.A,
  ];
  return turf.polygon([ring]);
}

export function getFootprintCentroid(footprint: CameraFootprintCorners): LngLat {
  const lon = (footprint.A[0] + footprint.B[0] + footprint.C[0] + footprint.D[0]) / 4;
  const lat = (footprint.A[1] + footprint.B[1] + footprint.C[1] + footprint.D[1]) / 4;
  return [lon, lat];
}

export function checkGpsJumpMeters(
  prevCentroid: LngLat | null,
  nextFootprint: CameraFootprintCorners
): { isJump: boolean; distanceMeters: number; nextCentroid: LngLat } {
  const nextCentroid = getFootprintCentroid(nextFootprint);
  if (!prevCentroid) {
    return { isJump: false, distanceMeters: 0, nextCentroid };
  }
  const distanceMeters = turf.distance(
    turf.point(prevCentroid),
    turf.point(nextCentroid),
    { units: 'meters' }
  );
  return {
    isJump: Number.isFinite(distanceMeters) && distanceMeters > GPS_JUMP_WARNING_METERS,
    distanceMeters,
    nextCentroid,
  };
}

function countVertices(geom: CoverageGeometry): number {
  if (geom.type === 'Polygon') {
    return geom.coordinates.reduce((sum, ring) => sum + ring.length, 0);
  }
  return geom.coordinates.reduce(
    (sum, poly) => sum + poly.reduce((s, ring) => s + ring.length, 0),
    0
  );
}

/**
 * Computes geodesic ground area in square meters on WGS84.
 */
export function calculateAreaSqM(geometry: CoverageGeometry | null): number {
  if (!geometry) return 0;
  try {
    const area = turf.area(turf.feature(geometry));
    return Number.isFinite(area) && area > 0 ? area : 0;
  } catch {
    return 0;
  }
}

/**
 * Computes planned survey area in square meters from boundary points.
 */
export function calculatePlannedSurveyAreaSqM(
  boundaryPoints?: Array<{ lat: number; lon: number }> | null
): number | null {
  if (!Array.isArray(boundaryPoints) || boundaryPoints.length < 3) return null;
  const coords: LngLat[] = boundaryPoints
    .map((p) => [Number(p.lon), Number(p.lat)] as LngLat)
    .filter((c) => isValidLngLat(c));
  if (coords.length < 3) return null;

  const first = coords[0];
  const last = coords[coords.length - 1];
  if (first[0] !== last[0] || first[1] !== last[1]) {
    coords.push([first[0], first[1]]);
  }

  try {
    const poly = turf.polygon([coords]);
    const area = turf.area(poly);
    return Number.isFinite(area) && area > 0 ? area : null;
  } catch {
    return null;
  }
}

export interface UnionResult {
  ok: boolean;
  geometry: CoverageGeometry | null;
  areaSqM: number;
  simplified: boolean;
  error?: string;
}

/**
 * Incrementally merges a new footprint polygon into existing coverage using Turf union.
 * Never discards existing valid coverage if union fails.
 */
export function unionCoverage(
  existing: CoverageGeometry | null,
  newFootprint: Feature<Polygon>
): UnionResult {
  if (!existing) {
    const geom = newFootprint.geometry;
    return {
      ok: true,
      geometry: geom,
      areaSqM: calculateAreaSqM(geom),
      simplified: false,
    };
  }

  try {
    const existingFeature: Feature<Polygon | MultiPolygon> = turf.feature(existing);
    const merged = turf.union(turf.featureCollection([existingFeature, newFootprint]));

    if (!merged || !merged.geometry) {
      return {
        ok: false,
        geometry: existing,
        areaSqM: calculateAreaSqM(existing),
        simplified: false,
        error: 'Union returned empty geometry',
      };
    }

    let resultGeom = merged.geometry as CoverageGeometry;
    let simplified = false;

    if (countVertices(resultGeom) > MAX_VERTICES_BEFORE_SIMPLIFY) {
      try {
        const simp = turf.simplify(turf.feature(resultGeom), {
          tolerance: SIMPLIFY_TOLERANCE_DEG,
          highQuality: false,
          mutate: false,
        });
        if (simp?.geometry && turf.booleanValid(simp)) {
          resultGeom = simp.geometry as CoverageGeometry;
          simplified = true;
        }
      } catch {
        // Keep unsimplified valid geometry
      }
    }

    return {
      ok: true,
      geometry: resultGeom,
      areaSqM: calculateAreaSqM(resultGeom),
      simplified,
    };
  } catch (err: any) {
    return {
      ok: false,
      geometry: existing,
      areaSqM: calculateAreaSqM(existing),
      simplified: false,
      error: err?.message || 'Union operation failed',
    };
  }
}
