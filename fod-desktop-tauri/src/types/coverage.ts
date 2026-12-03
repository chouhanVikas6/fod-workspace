import type { Feature, MultiPolygon, Polygon } from 'geojson';

export type LngLat = [number, number]; // [longitude, latitude]

export interface CameraFootprintCorners {
  A: LngLat; // Top-left
  B: LngLat; // Top-right
  C: LngLat; // Bottom-left
  D: LngLat; // Bottom-right
}

export interface CameraFrameInput {
  missionId: string;
  frameId: string;
  timestamp: number;
  camId?: string;
  footprint?: Partial<CameraFootprintCorners> | null;
}

export type CoverageGeometry = Polygon | MultiPolygon;
export type CoverageFeature = Feature<CoverageGeometry>;

export type CoverageProcessingStatus =
  | 'idle'
  | 'processing'
  | 'ready'
  | 'error'
  | 'awaiting_footprints';

export interface CoverageWarning {
  frameId: string;
  code: 'GPS_JUMP' | 'UNION_FALLBACK' | 'SIMPLIFIED' | 'INVALID_FRAME';
  message: string;
  timestamp: number;
}

export interface CoverageState {
  missionId: string | null;
  processedFrameIds: string[];
  processedFrames: number;
  coverageGeometry: CoverageGeometry | null;
  coveredAreaSqM: number;
  plannedSurveyAreaSqM: number | null;
  lastUpdated: number | null;
  status: CoverageProcessingStatus;
  lastError: string | null;
  warnings: CoverageWarning[];
}

export interface PersistedFrameRecord {
  missionId: string;
  frameId: string;
  timestampMs: number;
  footprint: CameraFootprintCorners;
}

export interface PersistedCoveragePayload {
  missionId: string;
  coverageGeometry: CoverageGeometry | null;
  coveredAreaSqM: number;
  processedFrames: number;
  processedFrameIds: string[];
  lastUpdated: number | null;
}
