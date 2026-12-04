export interface Coordinate {
  lat: number;
  lon: number;
}

export type ScanStatus = 'PLAY' | 'PAUSE' | 'STOP';

export interface CarTelemetry {
  id: string;
  utc: number;
  lat: number;
  lon: number;
  heading: number;
  vel: number;
  sd: number;
  fix: string;
  fps: number;
  timestamp: number;
  base_connected: boolean;
}

export type RouteLine = [[number, number], [number, number]];

export interface MissionTemplate {
  id: string;
  name: string;
  boundaryPoints: Coordinate[];
}

export interface MissionState {
  active: boolean;
  missionId: number | null;
  displayId: number | null;
  scanStatus: ScanStatus;
  speed: number | null;
  pass: number | null;
  templates: MissionTemplate[];
}

export interface DriverTelemetryEvent {
  connected: boolean;
  pingMs: number;
  hasValidGps: boolean;
  carData: CarTelemetry;
}

export interface DriverSnapshot {
  connected: boolean;
  pingMs: number;
  hasValidGps: boolean;
  carBackendUrl: string;
  carData: CarTelemetry;
  mission: MissionState;
}
