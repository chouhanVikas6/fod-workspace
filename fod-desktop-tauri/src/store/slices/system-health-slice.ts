import { createSlice } from '@reduxjs/toolkit';

export interface CollectorLocationItem {
    collectorId: string;
    label: string;
    lat: number;
    lon: number;
    heading?: number;
    fix?: string;
    sd?: number;
    updatedAtMs?: number;
}

export interface SystemHealthStateType {
    carData:{
        data: {
            primary_data: Object,
            secondary_data: Object
        },
        eventStatus: boolean,
        dataStatus: boolean
    },
    RtkData: { data: Object, eventStatus: boolean, dataStatus: boolean },
    magnetometer?: { data: any, eventStatus: boolean, dataStatus: boolean },
    AiHealth: { data: Object[], eventStatus: boolean, dataStatus: boolean }, 
    latency:{
        ping:number,
        connected:boolean
    },
    availableCommunication:[],
    collectors?: CollectorLocationItem[],
    selfCollectorId?: string,
    camera:null,
    byteData?: {
        data: any,
        eventStatus: boolean,
        dataStatus: boolean
    }
}

const initialState: SystemHealthStateType = {
    carData: {
        data: {
            primary_data: {},
            secondary_data: {}
        },
        eventStatus: false,
        dataStatus: false
    },
    RtkData: { data: {}, eventStatus: false, dataStatus: false },
    magnetometer: { data: { connected: false }, eventStatus: false, dataStatus: false },
    AiHealth: { data: [], eventStatus: false, dataStatus: false },
    latency: {
        ping:5000,
        connected:false
    },
    availableCommunication:[],
    collectors: [],
    selfCollectorId: '',
    camera:null,
    byteData: {
        data: null,
        eventStatus: false,
        dataStatus: false
    }
};

const SystemHealthReducer = createSlice({
    name: 'SystemHealth',
    initialState,
    reducers: {
        update_SystemHealth: (state, action) => {
            // Payloads arrive from two sources (gui socket broadcast and the
            // bite-data SSE stream) — merge only the fields that are present so
            // a partial payload never wipes the other source's data.
            const { carData, RtkData, magnetometer, AiHealth, latency, availableCommunication, collectors, selfCollectorId, camera, byteData } = action.payload;
            if (carData) state.carData = carData;
            if (RtkData) state.RtkData = RtkData;
            if (magnetometer) state.magnetometer = magnetometer;
            if (AiHealth) {
                // Two sources feed AiHealth (gui socket + bite SSE). Don't let a
                // source with an empty camera list wipe out a populated one.
                const incoming = Array.isArray(AiHealth.data) ? AiHealth.data : [];
                const existing = Array.isArray(state.AiHealth?.data) ? state.AiHealth.data : [];
                if (incoming.length > 0 || existing.length === 0) {
                    state.AiHealth = AiHealth;
                }
            }
            if (latency) state.latency = latency;
            if (availableCommunication) state.availableCommunication = availableCommunication;
            if (Array.isArray(collectors)) state.collectors = collectors;
            if (typeof selfCollectorId === 'string' && selfCollectorId) state.selfCollectorId = selfCollectorId;
            if (camera !== undefined) state.camera = camera;
            if (byteData) {
                state.byteData = byteData;
            }
        },
    },
});

export const { update_SystemHealth } = SystemHealthReducer.actions;
export default SystemHealthReducer.reducer;