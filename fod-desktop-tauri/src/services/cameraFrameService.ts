import { coverageService } from '@/services/coverageService';
import { validateFootprint } from '@/services/geometryService';
import type { CameraFootprintCorners, CameraFrameInput } from '@/types/coverage';

/**
 * Normalizes and validates incoming camera frame payloads before forwarding
 * to CoverageService. Never fabricates ground corner coordinates if missing.
 */
export function normalizeCameraFramePayload(
  raw: any,
  fallbackMissionId?: string | number | null
): CameraFrameInput | null {
  if (!raw || typeof raw !== 'object') return null;

  const missionId = String(raw.missionId ?? raw.mission_id ?? fallbackMissionId ?? '').trim();
  const frameId = String(raw.frameId ?? raw.frame_id ?? raw.uid ?? raw.id ?? '').trim();
  if (!missionId || !frameId) return null;

  const timestamp = Number(raw.timestamp ?? raw.timestampMs ?? raw.captured_at_ms ?? Date.now());
  const camId = raw.camId ?? raw.cam_id;

  const rawFootprint = raw.footprint ?? raw.corners ?? raw.groundFootprint ?? null;
  const footprint: Partial<CameraFootprintCorners> | null =
    rawFootprint && typeof rawFootprint === 'object'
      ? {
          A: rawFootprint.A ?? rawFootprint.a ?? rawFootprint.topLeft ?? rawFootprint.top_left,
          B: rawFootprint.B ?? rawFootprint.b ?? rawFootprint.topRight ?? rawFootprint.top_right,
          C: rawFootprint.C ?? rawFootprint.c ?? rawFootprint.bottomLeft ?? rawFootprint.bottom_left,
          D: rawFootprint.D ?? rawFootprint.d ?? rawFootprint.bottomRight ?? rawFootprint.bottom_right,
        }
      : null;

  return {
    missionId,
    frameId,
    timestamp: Number.isFinite(timestamp) ? timestamp : Date.now(),
    camId: camId ? String(camId) : undefined,
    footprint,
  };
}

export async function handleIncomingCameraFrame(
  raw: any,
  fallbackMissionId?: string | number | null
): Promise<{ accepted: boolean; reason?: string }> {
  const normalized = normalizeCameraFramePayload(raw, fallbackMissionId);
  if (!normalized) {
    return { accepted: false, reason: 'Missing missionId or frameId' };
  }

  const check = validateFootprint(normalized.footprint);
  if (!check.valid) {
    // Reject frames lacking valid 4-corner ground coordinates without fabricating geometry
    console.warn(
      `[cameraFrameService] Rejected frame ${normalized.frameId}: ${check.reason}`
    );
    await coverageService.processFrame(normalized);
    return { accepted: false, reason: check.reason };
  }

  await coverageService.processFrame(normalized);
  return { accepted: true };
}
