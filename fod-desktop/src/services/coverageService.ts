import axiosClient from '@/utils/axios';
import { config } from '@/config/clientConfig';
import { store } from '@/store';
import {
  applyCoverageUpdate,
  recordCoverageError,
  recordCoverageWarning,
  resetCoverage,
  restoreCoverageState,
  setCoverageMission,
  setCoverageStatus,
} from '@/store/slices/coverage-slice';
import {
  calculatePlannedSurveyAreaSqM,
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
  PersistedCoveragePayload,
} from '@/types/coverage';
import type {
  CoverageWorkerRequest,
  CoverageWorkerResponse,
} from '@/workers/coverageWorker.worker';

class CoverageService {
  private worker: Worker | null = null;
  private reqCounter = 0;
  private pending = new Map<string, (res: CoverageWorkerResponse) => void>();
  private queue: Promise<void> = Promise.resolve();

  // Throttled / coalesced server-sync state to keep Mapbox rendering smooth
  private readonly MIN_UI_REFRESH_MS = 1500;
  private lastUiSyncAt = 0;
  private lastSyncedKey = '';
  private pendingSyncPayload: {
    missionId: string;
    coverageGeometry: CoverageGeometry | null;
    coveredAreaSqM: number;
    processedFrames: number;
    lastUpdated: number | null;
  } | null = null;
  private syncFlushTimer: ReturnType<typeof setTimeout> | null = null;
  private refreshInterval: ReturnType<typeof setInterval> | null = null;
  private activeRefreshMissionId: string | null = null;
  private lastPushReceivedAt = 0;

  // Fallback in-memory state when Web Worker is unavailable
  private fallbackMissionId: string | null = null;
  private fallbackGeom: CoverageGeometry | null = null;
  private fallbackAreaSqM = 0;
  private fallbackIds = new Set<string>();
  private fallbackLastCentroid: LngLat | null = null;

  private ensureWorker(): Worker | null {
    if (this.worker) return this.worker;
    if (typeof Worker === 'undefined') return null;

    try {
      this.worker = new Worker(
        new URL('../workers/coverageWorker.worker.ts', import.meta.url),
        { type: 'module' }
      );
      this.worker.onmessage = (event: MessageEvent<CoverageWorkerResponse>) => {
        const res = event.data;
        if (!res?.requestId) return;
        const resolver = this.pending.get(res.requestId);
        if (resolver) {
          this.pending.delete(res.requestId);
          resolver(res);
        }
      };
      this.worker.onerror = (err) => {
        console.error('[CoverageService] Worker error:', err);
        store.dispatch(recordCoverageError('Coverage worker error'));
      };
      return this.worker;
    } catch {
      return null;
    }
  }

  private sendToWorker(req: CoverageWorkerRequest): Promise<CoverageWorkerResponse> {
    const worker = this.ensureWorker();
    if (!worker) {
      return Promise.resolve(this.runFallback(req));
    }
    return new Promise((resolve) => {
      this.pending.set(req.requestId, resolve);
      worker.postMessage(req);
    });
  }

  private runFallback(req: CoverageWorkerRequest): CoverageWorkerResponse {
    if (req.type === 'RESET') {
      this.fallbackMissionId = null;
      this.fallbackGeom = null;
      this.fallbackAreaSqM = 0;
      this.fallbackIds.clear();
      this.fallbackLastCentroid = null;
      return { type: 'RESET_DONE', requestId: req.requestId };
    }
    if (req.type === 'INIT_MISSION') {
      this.fallbackMissionId = req.missionId;
      this.fallbackGeom = req.coverageGeometry;
      this.fallbackAreaSqM = req.coveredAreaSqM;
      this.fallbackIds = new Set(req.processedFrameIds);
      this.fallbackLastCentroid = null;
      return { type: 'INIT_DONE', requestId: req.requestId, missionId: req.missionId };
    }
    const { frame } = req;
    const missionId = String(frame.missionId ?? '');
    const frameId = String(frame.frameId ?? '');
    if (this.fallbackMissionId !== missionId) {
      this.fallbackMissionId = missionId;
      this.fallbackGeom = null;
      this.fallbackAreaSqM = 0;
      this.fallbackIds.clear();
      this.fallbackLastCentroid = null;
    }
    if (this.fallbackIds.has(frameId)) {
      return {
        type: 'FRAME_RESULT',
        requestId: req.requestId,
        missionId,
        frameId,
        accepted: false,
        duplicate: true,
        coverageGeometry: this.fallbackGeom,
        coveredAreaSqM: this.fallbackAreaSqM,
        processedFrames: this.fallbackIds.size,
        lastUpdated: null,
      };
    }
    const validation = validateFootprint(frame.footprint);
    if (!validation.valid || !validation.footprint) {
      return {
        type: 'FRAME_RESULT',
        requestId: req.requestId,
        missionId,
        frameId,
        accepted: false,
        duplicate: false,
        coverageGeometry: this.fallbackGeom,
        coveredAreaSqM: this.fallbackAreaSqM,
        processedFrames: this.fallbackIds.size,
        lastUpdated: null,
        error: validation.reason,
      };
    }
    let warning: CoverageWarning | undefined;
    const jump = checkGpsJumpMeters(this.fallbackLastCentroid, validation.footprint);
    if (jump.isJump) {
      warning = {
        frameId,
        code: 'GPS_JUMP',
        message: `GPS jump of ${Math.round(jump.distanceMeters)} m detected`,
        timestamp: Date.now(),
      };
    }
    const unionRes = unionCoverage(
      this.fallbackGeom,
      footprintToPolygonFeature(validation.footprint)
    );
    if (!unionRes.ok || !unionRes.geometry) {
      return {
        type: 'FRAME_RESULT',
        requestId: req.requestId,
        missionId,
        frameId,
        accepted: false,
        duplicate: false,
        coverageGeometry: this.fallbackGeom,
        coveredAreaSqM: this.fallbackAreaSqM,
        processedFrames: this.fallbackIds.size,
        lastUpdated: null,
        error: unionRes.error,
      };
    }
    this.fallbackGeom = unionRes.geometry;
    this.fallbackAreaSqM = unionRes.areaSqM;
    this.fallbackIds.add(frameId);
    this.fallbackLastCentroid = jump.nextCentroid;
    return {
      type: 'FRAME_RESULT',
      requestId: req.requestId,
      missionId,
      frameId,
      accepted: true,
      duplicate: false,
      coverageGeometry: this.fallbackGeom,
      coveredAreaSqM: this.fallbackAreaSqM,
      processedFrames: this.fallbackIds.size,
      lastUpdated: frame.timestamp || Date.now(),
      warning,
    };
  }

  private nextReqId(): string {
    this.reqCounter += 1;
    return `cov-${this.reqCounter}`;
  }

  public getPlannedSurveyAreaSqM(): number | null {
    return calculatePlannedSurveyAreaSqM(config.map?.boundaryPoints);
  }

  public applySyncedCoverage(payload: {
    missionId: string | number;
    coverageGeometry: CoverageGeometry | null;
    coveredAreaSqM: number;
    processedFrames: number;
    lastUpdated: number | null;
  }): void {
    if (!payload || payload.missionId == null) return;
    const idStr = String(payload.missionId);
    const key = `${idStr}:${payload.lastUpdated ?? 0}:${payload.processedFrames ?? 0}`;
    if (key === this.lastSyncedKey) return;

    this.lastPushReceivedAt = Date.now();
    this.pendingSyncPayload = {
      missionId: idStr,
      coverageGeometry: payload.coverageGeometry ?? null,
      coveredAreaSqM: Number(payload.coveredAreaSqM) || 0,
      processedFrames: Number(payload.processedFrames) || 0,
      lastUpdated: payload.lastUpdated ?? null,
    };

    const elapsed = Date.now() - this.lastUiSyncAt;
    if (elapsed >= this.MIN_UI_REFRESH_MS) {
      this.flushSyncedCoverage();
    } else if (this.syncFlushTimer === null) {
      this.syncFlushTimer = setTimeout(
        () => this.flushSyncedCoverage(),
        this.MIN_UI_REFRESH_MS - elapsed
      );
    }
  }

  private flushSyncedCoverage(): void {
    if (this.syncFlushTimer !== null) {
      clearTimeout(this.syncFlushTimer);
      this.syncFlushTimer = null;
    }
    const p = this.pendingSyncPayload;
    this.pendingSyncPayload = null;
    if (!p) return;

    const currentMissionId = store.getState().Coverage?.missionId;
    if (currentMissionId && currentMissionId !== p.missionId) return;

    const key = `${p.missionId}:${p.lastUpdated ?? 0}:${p.processedFrames}`;
    if (key === this.lastSyncedKey) return;

    this.lastSyncedKey = key;
    this.lastUiSyncAt = Date.now();

    const plannedSurveyAreaSqM = this.getPlannedSurveyAreaSqM();
    store.dispatch(
      restoreCoverageState({
        missionId: p.missionId,
        coverageGeometry: p.coverageGeometry,
        coveredAreaSqM: p.coveredAreaSqM,
        processedFrames: p.processedFrames,
        processedFrameIds: store.getState().Coverage?.processedFrameIds ?? [],
        lastUpdated: p.lastUpdated,
        plannedSurveyAreaSqM,
      })
    );
  }

  public startCoverageRefresh(missionId: string | number): void {
    const idStr = String(missionId);
    this.stopCoverageRefresh();
    this.activeRefreshMissionId = idStr;
    this.lastSyncedKey = '';
    void this.loadMissionCoverage(idStr);

    this.refreshInterval = setInterval(async () => {
      if (this.activeRefreshMissionId !== idStr) return;
      if (Date.now() - this.lastPushReceivedAt < 3500) return;

      try {
        const res = await axiosClient({
          method: 'GET',
          url: `/api/mission/coverage/${encodeURIComponent(idStr)}`,
        });
        const data = res?.data as PersistedCoveragePayload | undefined;
        if (data?.coverageGeometry) {
          this.applySyncedCoverage({
            missionId: idStr,
            coverageGeometry: data.coverageGeometry,
            coveredAreaSqM: Number(data.coveredAreaSqM) || 0,
            processedFrames: Number(data.processedFrames) || 0,
            lastUpdated: data.lastUpdated ?? null,
          });
        }
      } catch {
        // Silent fallback: background sync retries automatically
      }
    }, 4000);
  }

  public stopCoverageRefresh(): void {
    this.activeRefreshMissionId = null;
    if (this.refreshInterval !== null) {
      clearInterval(this.refreshInterval);
      this.refreshInterval = null;
    }
    if (this.syncFlushTimer !== null) {
      clearTimeout(this.syncFlushTimer);
      this.syncFlushTimer = null;
    }
    this.pendingSyncPayload = null;
  }

  public async loadMissionCoverage(missionId: string | number): Promise<void> {
    const idStr = String(missionId);
    const plannedSurveyAreaSqM = this.getPlannedSurveyAreaSqM();
    store.dispatch(
      setCoverageMission({
        missionId: idStr,
        plannedSurveyAreaSqM,
        status: 'processing',
      })
    );

    try {
      const res = await axiosClient({
        method: 'GET',
        url: `/api/mission/coverage/${encodeURIComponent(idStr)}`,
      });
      const data = res?.data as PersistedCoveragePayload | undefined;
      const geometry = data?.coverageGeometry ?? null;
      const coveredAreaSqM = Number(data?.coveredAreaSqM) || 0;
      const processedFrames = Number(data?.processedFrames) || 0;
      const processedFrameIds = Array.isArray(data?.processedFrameIds)
        ? data.processedFrameIds.map(String)
        : [];
      const lastUpdated = data?.lastUpdated ?? null;

      await this.sendToWorker({
        type: 'INIT_MISSION',
        requestId: this.nextReqId(),
        missionId: idStr,
        coverageGeometry: geometry,
        processedFrameIds,
        coveredAreaSqM,
      });

      store.dispatch(
        restoreCoverageState({
          missionId: idStr,
          coverageGeometry: geometry,
          coveredAreaSqM,
          processedFrames,
          processedFrameIds,
          lastUpdated,
          plannedSurveyAreaSqM,
        })
      );
    } catch (err: any) {
      console.error('[CoverageService] Failed to load mission coverage:', err);
      store.dispatch(
        recordCoverageError(err?.message || 'Failed to restore mission coverage')
      );
    }
  }

  public processFrame(frame: CameraFrameInput): Promise<void> {
    this.queue = this.queue.then(() => this.processFrameInternal(frame)).catch((err) => {
      console.error('[CoverageService] Frame queue error:', err);
    });
    return this.queue;
  }

  private async processFrameInternal(frame: CameraFrameInput): Promise<void> {
    const missionId = String(frame.missionId ?? '');
    if (!missionId) return;

    const currentState = store.getState().Coverage;
    if (currentState.missionId && currentState.missionId !== missionId) {
      return;
    }

    if (currentState.processedFrameIds.includes(String(frame.frameId))) {
      return;
    }

    store.dispatch(setCoverageStatus('processing'));

    const res = await this.sendToWorker({
      type: 'PROCESS_FRAME',
      requestId: this.nextReqId(),
      frame,
    });

    if (res.type !== 'FRAME_RESULT') return;

    if (res.duplicate) {
      store.dispatch(
        setCoverageStatus(res.coverageGeometry ? 'ready' : 'awaiting_footprints')
      );
      return;
    }

    if (!res.accepted) {
      if (res.warning) {
        store.dispatch(recordCoverageWarning(res.warning));
      }
      if (res.error) {
        store.dispatch(recordCoverageError(res.error));
      }
      return;
    }

    const updatedAt = res.lastUpdated ?? Date.now();
    store.dispatch(
      applyCoverageUpdate({
        missionId: res.missionId,
        frameId: res.frameId,
        coverageGeometry: res.coverageGeometry,
        coveredAreaSqM: res.coveredAreaSqM,
        processedFrames: res.processedFrames,
        lastUpdated: updatedAt,
        warning: res.warning,
      })
    );

    try {
      await axiosClient({
        method: 'POST',
        url: `/api/mission/coverage/${encodeURIComponent(res.missionId)}/frame`,
        data: {
          frameId: res.frameId,
          timestampMs: frame.timestamp || updatedAt,
          footprint: frame.footprint,
          coverageGeometry: res.coverageGeometry,
          coveredAreaSqM: res.coveredAreaSqM,
          processedFrames: res.processedFrames,
          lastUpdated: updatedAt,
        },
      });
    } catch (err: any) {
      console.error('[CoverageService] Failed to persist coverage frame:', err);
      store.dispatch(
        recordCoverageError(err?.message || 'Failed to persist coverage to SQLite')
      );
    }
  }

  public async reset(): Promise<void> {
    this.stopCoverageRefresh();
    this.lastSyncedKey = '';
    await this.sendToWorker({
      type: 'RESET',
      requestId: this.nextReqId(),
    });
    store.dispatch(resetCoverage());
  }
}

export const coverageService = new CoverageService();
