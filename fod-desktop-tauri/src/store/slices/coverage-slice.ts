import { createSlice, PayloadAction } from '@reduxjs/toolkit';
import type {
  CoverageGeometry,
  CoverageProcessingStatus,
  CoverageState,
  CoverageWarning,
} from '@/types/coverage';

// const initialState: CoverageState = {
//   missionId: null,
//   processedFrameIds: [],
//   processedFrames: 0,
//   coverageGeometry: null,
//   coveredAreaSqM: 0,
//   plannedSurveyAreaSqM: null,
//   lastUpdated: null,
//   status: 'idle',
//   lastError: null,
//   warnings: [],
// };

const initialState: CoverageState = {
  missionId: "1795786833930",

  processedFrameIds: [
    "FRAME-C1-001",
    "FRAME-C2-001",
    "FRAME-C3-001",
    "FRAME-C4-001",
  ],

  processedFrames: 4,

  coverageGeometry: {
    type: "MultiPolygon",
    coordinates: [
      // C1 footprint (NW of initialCenter)
      [[
        [77.37280, 28.51100],
        [77.37315, 28.51100],
        [77.37315, 28.51130],
        [77.37280, 28.51130],
        [77.37280, 28.51100],
      ]],

      // C2 footprint (NE of initialCenter)
      [[
        [77.37330, 28.51100],
        [77.37365, 28.51100],
        [77.37365, 28.51130],
        [77.37330, 28.51130],
        [77.37330, 28.51100],
      ]],

      // C3 footprint (SW of initialCenter)
      [[
        [77.37280, 28.51060],
        [77.37315, 28.51060],
        [77.37315, 28.51090],
        [77.37280, 28.51090],
        [77.37280, 28.51060],
      ]],

      // C4 footprint (SE of initialCenter)
      [[
        [77.37330, 28.51060],
        [77.37365, 28.51060],
        [77.37365, 28.51090],
        [77.37330, 28.51090],
        [77.37330, 28.51060],
      ]],
    ],
  },

  coveredAreaSqM: 46700,
  plannedSurveyAreaSqM: 100000,

  lastUpdated: null,
  status: "idle",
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
        missionId: string | null;
        plannedSurveyAreaSqM?: number | null;
        status?: CoverageProcessingStatus;
      }>
    ) => {
      const { missionId, plannedSurveyAreaSqM = null, status = 'awaiting_footprints' } = action.payload;
      if (state.missionId !== missionId) {
        const keepDemo = state.missionId === 'DEMO-MISSION-001' && state.coverageGeometry !== null;
        state.missionId = missionId;
        if (!keepDemo) {
          state.processedFrameIds = [];
          state.processedFrames = 0;
          state.coverageGeometry = null;
          state.coveredAreaSqM = 0;
        }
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
      state.missionId = p.missionId;
      if (p.coverageGeometry !== null) {
        state.coverageGeometry = p.coverageGeometry;
        state.coveredAreaSqM = p.coveredAreaSqM;
        state.processedFrames = p.processedFrames;
        state.processedFrameIds = p.processedFrameIds;
      } else if (state.coverageGeometry === null) {
        state.coverageGeometry = initialState.coverageGeometry;
        state.coveredAreaSqM = initialState.coveredAreaSqM;
        state.processedFrames = initialState.processedFrames;
        state.processedFrameIds = initialState.processedFrameIds;
      }
      state.lastUpdated = p.lastUpdated;
      if (p.plannedSurveyAreaSqM !== undefined) {
        state.plannedSurveyAreaSqM = p.plannedSurveyAreaSqM;
      }
      state.status = state.processedFrames > 0 ? 'ready' : 'awaiting_footprints';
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
