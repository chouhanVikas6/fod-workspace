import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  CarTelemetry,
  DriverSnapshot,
  DriverTelemetryEvent,
  MissionState,
} from '@/types/driver';

const DEFAULT_CAR_DATA: CarTelemetry = {
  id: 'PRIMARY',
  utc: -1,
  lat: 9.954105,
  lon: 76.270029,
  heading: 168,
  vel: 0,
  sd: 0.04,
  fix: 'NO_GPS',
  fps: 10,
  timestamp: -1,
  base_connected: false,
};

const DEFAULT_MISSION: MissionState = {
  active: false,
  missionId: null,
  displayId: null,
  scanStatus: 'STOP',
  speed: null,
  pass: null,
  templates: [],
};

export interface DriverTelemetryState {
  connected: boolean;
  pingMs: number;
  hasValidGps: boolean;
  carData: CarTelemetry;
  mission: MissionState;
}

function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

export function useDriverTelemetry(): DriverTelemetryState {
  const [connected, setConnected] = useState<boolean>(false);
  const [pingMs, setPingMs] = useState<number>(0);
  const [hasValidGps, setHasValidGps] = useState<boolean>(false);
  const [carData, setCarData] = useState<CarTelemetry>(DEFAULT_CAR_DATA);
  const [mission, setMission] = useState<MissionState>(DEFAULT_MISSION);

  useEffect(() => {
    if (!isTauriRuntime()) {
      return;
    }

    let isMounted = true;
    const unlisteners: UnlistenFn[] = [];

    const setup = async () => {
      try {
        const snapshot = await invoke<DriverSnapshot>('get_driver_snapshot');
        if (!isMounted) return;
        setConnected(snapshot.connected);
        setPingMs(snapshot.pingMs);
        setHasValidGps(snapshot.hasValidGps);
        setCarData(snapshot.carData);
        setMission(snapshot.mission);
      } catch (err) {
        console.warn('Failed to fetch initial driver snapshot:', err);
      }

      try {
        const unlistenTelemetry = await listen<DriverTelemetryEvent>(
          'driver:telemetry',
          (event) => {
            if (!isMounted) return;
            const payload = event.payload;
            setConnected(payload.connected);
            setPingMs(payload.pingMs);
            setHasValidGps(payload.hasValidGps);
            setCarData(payload.carData);
          }
        );

        if (!isMounted) {
          unlistenTelemetry();
          return;
        }
        unlisteners.push(unlistenTelemetry);

        const unlistenMission = await listen<MissionState>(
          'driver:mission',
          (event) => {
            if (!isMounted) return;
            setMission(event.payload);
          }
        );

        if (!isMounted) {
          unlistenMission();
          return;
        }
        unlisteners.push(unlistenMission);
      } catch (err) {
        console.warn('Failed to subscribe to driver Tauri events:', err);
      }
    };

    void setup();

    return () => {
      isMounted = false;
      for (const unlisten of unlisteners) {
        unlisten();
      }
    };
  }, []);

  return {
    connected,
    pingMs,
    hasValidGps,
    carData,
    mission,
  };
}
