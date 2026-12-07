import { createSlice, PayloadAction } from '@reduxjs/toolkit';
import type {
  CoverageGeometry,
  CoverageProcessingStatus,
  CoverageState,
  CoverageWarning,
} from '@/types/coverage';

const initialState: CoverageState = {
  missionId: null,
  processedFrameIds: [],
  processedFrames: 0,
  coverageGeometry: null,
  coveredAreaSqM: 0,
  plannedSurveyAreaSqM: null,
  lastUpdated: null,
  status: 'idle',
  lastError: null,
  warnings: [],
};

const coverageSlice = createSlice({
  name: 'Coverage',
  initialState,
  reducers: {
    setCoverageMission: (
      state,
      action: PayloadAction<{
        missionId: string | null;+
        
        plannedSurveyAreaSqM?: number | null;
        status?: CoverageProcessingStatus;
      }>
    ) => {
      const { missionId, plannedSurveyAreaSqM = null, status = 'awaiting_footprints' } = action.payload;
      if (state.missionId !== missionId) {
        state.missionId = missionId;
        state.processedFrameIds = [];
        state.processedFrames = 0;
        state.coverageGeometry = null;
        state.coveredAreaSqM = 0;
        state.lastUpdated = null;
        state.lastError = null;
        state.warnings = [];
      }
      state.plannedSurveyAreaSqM = plannedSurveyAreaSqM;
      state.status = missionId ? status : 'idle';
    },

    restoreCoverageState: (
      state,
      action: PayloadAction<{
        missionId: string;
        coverageGeometry: CoverageGeometry | null;
        coveredAreaSqM: number;
        processedFrames: number;
        processedFrameIds: string[];
        lastUpdated: number | null;
        plannedSurveyAreaSqM?: number | null;
      }>
    ) => {
      const p = action.payload;
      if (
        state.missionId === p.missionId &&
        state.lastUpdated === p.lastUpdated &&
        state.processedFrames === p.processedFrames &&
        state.coverageGeometry !== null &&
        p.coverageGeometry !== null
      ) {
        return;
      }
      state.missionId = p.missionId;
      state.coverageGeometry = p.coverageGeometry;
      state.coveredAreaSqM = p.coveredAreaSqM;
      state.processedFrames = p.processedFrames;
      state.processedFrameIds = p.processedFrameIds;
      state.lastUpdated = p.lastUpdated;
      if (p.plannedSurveyAreaSqM !== undefined) {
        state.plannedSurveyAreaSqM = p.plannedSurveyAreaSqM;
      }
      state.status = p.processedFrames > 0 ? 'ready' : 'awaiting_footprints';
      state.lastError = null;
    },

    setCoverageStatus: (state, action: PayloadAction<CoverageProcessingStatus>) => {
      state.status = action.payload;
    },

    applyCoverageUpdate: (
      state,
      action: PayloadAction<{
        missionId: string;
        frameId: string;
        coverageGeometry: CoverageGeometry | null;
        coveredAreaSqM: number;
        processedFrames: number;
        lastUpdated: number;
        warning?: CoverageWarning;
      }>
    ) => {
      const p = action.payload;
      if (state.missionId && state.missionId !== p.missionId) return;
      state.missionId = p.missionId;
      if (!state.processedFrameIds.includes(p.frameId)) {
        state.processedFrameIds.push(p.frameId);
      }
      state.processedFrames = p.processedFrames;
      state.coverageGeometry = p.coverageGeometry;
      state.coveredAreaSqM = p.coveredAreaSqM;
      state.lastUpdated = p.lastUpdated;
      state.status = 'ready';
      state.lastError = null;
      if (p.warning) {
        state.warnings = [p.warning, ...state.warnings].slice(0, 20);
      }
    },

    recordCoverageWarning: (state, action: PayloadAction<CoverageWarning>) => {
      state.warnings = [action.payload, ...state.warnings].slice(0, 20);
    },

    recordCoverageError: (state, action: PayloadAction<string>) => {
      state.lastError = action.payload;
      state.status = state.coverageGeometry ? 'ready' : 'error';
    },

    resetCoverage: () => initialState,
  },
});

export const {
  setCoverageMission,
  restoreCoverageState,
  setCoverageStatus,
  applyCoverageUpdate,
  recordCoverageWarning,
  recordCoverageError,
  resetCoverage,
} = coverageSlice.actions;

export default coverageSlice.reducer;
