import {
  checkGpsJumpMeters,
  footprintToPolygonFeature,
  unionCoverage,
  validateFootprint,
} from '@/services/geometryService';
import type {
  CameraFrameInput,
  CoverageGeometry,
  CoverageWarning,
  LngLat,
} from '@/types/coverage';

export type CoverageWorkerRequest =
  | {
      type: 'INIT_MISSION';
      requestId: string;
      missionId: string;
      coverageGeometry: CoverageGeometry | null;
      processedFrameIds: string[];
      coveredAreaSqM: number;
    }
  | {
      type: 'RESET';
      requestId: string;
    }
  | {
      type: 'PROCESS_FRAME';
      requestId: string;
      frame: CameraFrameInput;
    };

export type CoverageWorkerResponse =
  | {
      type: 'INIT_DONE';
      requestId: string;
      missionId: string;
    }
  | {
      type: 'RESET_DONE';
      requestId: string;
    }
  | {
      type: 'FRAME_RESULT';
      requestId: string;
      missionId: string;
      frameId: string;
      accepted: boolean;
      duplicate: boolean;
      coverageGeometry: CoverageGeometry | null;
      coveredAreaSqM: number;
      processedFrames: number;
      lastUpdated: number | null;
      warning?: CoverageWarning;
      error?: string;
    };

let currentMissionId: string | null = null;
let currentGeometry: CoverageGeometry | null = null;
let currentAreaSqM = 0;
let processedIds = new Set<string>();
let lastCentroid: LngLat | null = null;

self.onmessage = (event: MessageEvent<CoverageWorkerRequest>) => {
  const msg = event.data;
  if (!msg) return;

  if (msg.type === 'RESET') {
    currentMissionId = null;
    currentGeometry = null;
    currentAreaSqM = 0;
    processedIds = new Set<string>();
    lastCentroid = null;
    const res: CoverageWorkerResponse = { type: 'RESET_DONE', requestId: msg.requestId };
    self.postMessage(res);
    return;
  }

  if (msg.type === 'INIT_MISSION') {
    currentMissionId = String(msg.missionId);
    currentGeometry = msg.coverageGeometry ?? null;
    currentAreaSqM = Number(msg.coveredAreaSqM) || 0;
    processedIds = new Set((msg.processedFrameIds || []).map(String));
    lastCentroid = null;
    const res: CoverageWorkerResponse = {
      type: 'INIT_DONE',
      requestId: msg.requestId,
      missionId: currentMissionId,
    };
    self.postMessage(res);
    return;
  }

  if (msg.type === 'PROCESS_FRAME') {
    const { frame, requestId } = msg;
    const missionId = String(frame.missionId ?? '');
    const frameId = String(frame.frameId ?? '');

    if (!missionId || !frameId) {
      self.postMessage({
        type: 'FRAME_RESULT',
        requestId,
        missionId,
        frameId,
        accepted: false,
        duplicate: false,
        coverageGeometry: currentGeometry,
        coveredAreaSqM: currentAreaSqM,
        processedFrames: processedIds.size,
        lastUpdated: null,
        error: 'Missing missionId or frameId',
      } satisfies CoverageWorkerResponse);
      return;
    }

    if (currentMissionId !== missionId) {
      currentMissionId = missionId;
      currentGeometry = null;
      currentAreaSqM = 0;
      processedIds = new Set<string>();
      lastCentroid = null;
    }

    if (processedIds.has(frameId)) {
      self.postMessage({
        type: 'FRAME_RESULT',
        requestId,
        missionId,
        frameId,
        accepted: false,
        duplicate: true,
        coverageGeometry: currentGeometry,
        coveredAreaSqM: currentAreaSqM,
        processedFrames: processedIds.size,
        lastUpdated: null,
      } satisfies CoverageWorkerResponse);
      return;
    }

    const validation = validateFootprint(frame.footprint);
    if (!validation.valid || !validation.footprint) {
      self.postMessage({
        type: 'FRAME_RESULT',
        requestId,
        missionId,
        frameId,
        accepted: false,
        duplicate: false,
        coverageGeometry: currentGeometry,
        coveredAreaSqM: currentAreaSqM,
        processedFrames: processedIds.size,
        lastUpdated: null,
        warning: {
          frameId,
          code: 'INVALID_FRAME',
          message: validation.reason || 'Invalid camera footprint',
          timestamp: Date.now(),
        },
        error: validation.reason || 'Invalid camera footprint',
      } satisfies CoverageWorkerResponse);
      return;
    }

    let warning: CoverageWarning | undefined;
    const jumpCheck = checkGpsJumpMeters(lastCentroid, validation.footprint);
    if (jumpCheck.isJump) {
      warning = {
        frameId,
        code: 'GPS_JUMP',
        message: `GPS jump of ${Math.round(jumpCheck.distanceMeters)} m detected`,
        timestamp: Date.now(),
      };
    }

    const polyFeature = footprintToPolygonFeature(validation.footprint);
    const unionRes = unionCoverage(currentGeometry, polyFeature);

    if (!unionRes.ok || !unionRes.geometry) {
      // Retain previous valid coverage on union failure
      self.postMessage({
        type: 'FRAME_RESULT',
        requestId,
        missionId,
        frameId,
        accepted: false,
        duplicate: false,
        coverageGeometry: currentGeometry,
        coveredAreaSqM: currentAreaSqM,
        processedFrames: processedIds.size,
        lastUpdated: null,
        warning: {
          frameId,
          code: 'UNION_FALLBACK',
          message: unionRes.error || 'Union failed; retained previous coverage',
          timestamp: Date.now(),
        },
        error: unionRes.error || 'Union failed',
      } satisfies CoverageWorkerResponse);
      return;
    }

    currentGeometry = unionRes.geometry;
    currentAreaSqM = unionRes.areaSqM;
    processedIds.add(frameId);
    lastCentroid = jumpCheck.nextCentroid;

    if (!warning && unionRes.simplified) {
      warning = {
        frameId,
        code: 'SIMPLIFIED',
        message: 'Coverage polygon simplified to maintain rendering performance',
        timestamp: Date.now(),
      };
    }

    self.postMessage({
      type: 'FRAME_RESULT',
      requestId,
      missionId,
      frameId,
      accepted: true,
      duplicate: false,
      coverageGeometry: currentGeometry,
      coveredAreaSqM: currentAreaSqM,
      processedFrames: processedIds.size,
      lastUpdated: frame.timestamp || Date.now(),
      warning,
    } satisfies CoverageWorkerResponse);
  }
};
