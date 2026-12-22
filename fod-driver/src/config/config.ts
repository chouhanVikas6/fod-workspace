import type { Coordinate } from '@/types/driver';

export interface DriverConfig {
  carThresholds: {
    maxSpeed: number;
    minSpeed: number;
    maxDeviation: number;
  };
  map: {
    initialCenter: [number, number];
    initialZoom: number;
    pathThreshold: number;
    pathGap: number;
    boundingBoxPadding: number;
  };
  ReferenceLine: {
    start: [number, number];
    end: [number, number];
  };
  boundaryPoints: Coordinate[];
  lateraldistance: number;
  lateralShiftThreshold: number;
  OFFSET: number;
}

export const config: DriverConfig = {
  carThresholds: {
    maxSpeed: 35,
    minSpeed: 10,
    maxDeviation: 10,
  },
  map: {
    initialCenter: [76.27092493108721, 9.951369012695945],
    initialZoom: 20,
    pathThreshold: 100,
    pathGap: 1,
    boundingBoxPadding: 5,
  },
  ReferenceLine: {
    start: [76.27092493108721, 9.951369012695945],
    end: [76.2734582486097, 9.939217707203637],
  },
  boundaryPoints: [
    { lat: 9.95138333, lon: 76.27098611 },
    { lat: 9.93920278, lon: 76.27339722 },
    { lat: 9.93929722, lon: 76.27378333 },
    { lat: 9.95129167, lon: 76.27059444 },
  ],
  lateraldistance: 8, // in meters
  lateralShiftThreshold: 5,
  OFFSET: 3,
};
