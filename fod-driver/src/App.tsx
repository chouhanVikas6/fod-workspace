import React, { useEffect, useMemo, useState } from 'react';
import { getDistance, getDistanceFromLine } from 'geolib';

import Dial from '@/components/Dial';
import DirectionIndicators from '@/components/DirectionIndicators';
import GoBadge from '@/components/GoBadge';
import MapView from '@/components/map/MapView';
import SpeedoMeter from '@/components/SpeedoMeter';
import StopBadge from '@/components/StopBadge';
import { config } from '@/config/config';
import { mapArea } from '@/helpers/mapHelpers';
import { useDriverTelemetry } from '@/hooks/useDriverTelemetry';
import type { Coordinate } from '@/types/driver';

function computeCentroid(points: Coordinate[]): Coordinate {
  const sum = points.reduce(
    (acc, p) => ({ lat: acc.lat + p.lat, lon: acc.lon + p.lon }),
    { lat: 0, lon: 0 }
  );
  return {
    lat: sum.lat / points.length,
    lon: sum.lon / points.length,
  };
}

function App() {
  const { connected, hasValidGps, carData, mission } = useDriverTelemetry();
  const [refrenceIndex, setRefrenceIndex] = useState<number>(0);

  const activeBoundaryPoints = useMemo(() => {
    if (!hasValidGps || mission.templates.length === 0) {
      return config.boundaryPoints;
    }

    const carPoint = { latitude: carData.lat, longitude: carData.lon };
    const defaultCentroid = computeCentroid(config.boundaryPoints);
    const distFromDefault = getDistance(carPoint, {
      latitude: defaultCentroid.lat,
      longitude: defaultCentroid.lon,
    });

    if (distFromDefault <= 2000) {
      return config.boundaryPoints;
    }

    let closestTemplate: Coordinate[] | null = null;
    let closestDist = 2000;
    for (const tmpl of mission.templates) {
      if (tmpl.boundaryPoints.length < 4) continue;
      const centroid = computeCentroid(tmpl.boundaryPoints);
      const dist = getDistance(carPoint, {
        latitude: centroid.lat,
        longitude: centroid.lon,
      });
      if (dist <= closestDist) {
        closestDist = dist;
        closestTemplate = tmpl.boundaryPoints;
      }
    }

    return closestTemplate ?? config.boundaryPoints;
  }, [hasValidGps, carData.lat, carData.lon, mission.templates]);

  const linesCoordinatesData = useMemo(() => {
    return mapArea(activeBoundaryPoints, config.lateraldistance, config.OFFSET);
  }, [activeBoundaryPoints]);

  const safeReferenceIndex = useMemo(() => {
    if (linesCoordinatesData.length === 0) return 0;
    return Math.min(refrenceIndex, linesCoordinatesData.length - 1);
  }, [refrenceIndex, linesCoordinatesData.length]);

  useEffect(() => {
    if (safeReferenceIndex !== refrenceIndex) {
      setRefrenceIndex(safeReferenceIndex);
    }
  }, [safeReferenceIndex, refrenceIndex]);

  const lateralShift = useMemo(() => {
    if (
      carData?.lat &&
      linesCoordinatesData &&
      linesCoordinatesData[safeReferenceIndex]
    ) {
      const lineStart = {
        latitude: linesCoordinatesData[safeReferenceIndex][0][1],
        longitude: linesCoordinatesData[safeReferenceIndex][0][0],
      };
      const lineEnd = {
        latitude: linesCoordinatesData[safeReferenceIndex][1][1],
        longitude: linesCoordinatesData[safeReferenceIndex][1][0],
      };
      const rawDist = getDistanceFromLine(
        { latitude: carData.lat, longitude: carData.lon },
        lineStart,
        lineEnd,
        0.001
      );
      if (isNaN(rawDist)) return 0;

      // Determine sign using cross product. Right (West) is positive, Left (East) is negative.
      const dx = lineEnd.longitude - lineStart.longitude;
      const dy = lineEnd.latitude - lineStart.latitude;
      const cx = carData.lon - lineStart.longitude;
      const cy = carData.lat - lineStart.latitude;
      const cross = dx * cy - dy * cx;
      const sign = cross < 0 ? 1 : -1;

      let bin = Math.round(sign * 100 * rawDist);
      bin = Math.min(Math.max(bin, -500), 500);
      return bin;
    }

    return 0;
  }, [safeReferenceIndex, linesCoordinatesData, carData]);

  return (
    <div className="w-full h-[100vh] relative overflow-hidden">
      <MapView
        boundaryPoints={activeBoundaryPoints}
        refrenceIndex={safeReferenceIndex}
        setRefrenceIndex={setRefrenceIndex}
        carData={carData}
        linesCoordinatesData={linesCoordinatesData}
      />

      {/* Top Telemetry Dashboard */}
      <div className="fixed top-0 w-full h-48 bg-white/95 backdrop-blur shadow-md flex justify-between items-center z-40">
        {/* Speedometer Section */}
        <div className="flex flex-col items-center justify-center w-1/4 h-full text-black">
          <div className="w-full text-black text-xl font-semibold text-center my-auto border-b-2 border-black">
            Speed
          </div>
          <div className="relative w-full h-full overflow-hidden flex items-center justify-center">
            <SpeedoMeter
              speed={Math.floor(carData?.vel) || 0}
              maxSpeed={80}
              minSpeed={0}
              breakpoints={[25, 40]}
            />
          </div>
        </div>

        {/* Path Indicator (Road Area Scanner) */}
        <div className="relative w-2/4 h-full flex flex-col justify-between overflow-hidden border-x-2 border-black">
          <div className="w-full h-full border-b-2 border-black text-black text-xl font-semibold text-center my-auto">
            Lateral Shift
          </div>
          <div className="w-full h-[46%] py-2 border">
            <div className="flex w-full justify-around text-2xl">
              {lateralShift < -1 * config.lateralShiftThreshold ? (
                <DirectionIndicators direction="left" />
              ) : (
                <div className="w-full" />
              )}
              <div className="flex items-center justify-around w-full h-22">
                <p className="text-black text-center my-auto text-6xl font-bold">
                  {lateralShift}cm
                </p>
              </div>
              {lateralShift > config.lateralShiftThreshold ? (
                <DirectionIndicators direction="right" />
              ) : (
                <div className="w-full" />
              )}
            </div>
          </div>
          <div className="relative flex items-center w-full h-[40%] justify-around">
            <div className="absolute z-50 w-3 h-16 border-2 rounded-b-xl border-red-600 bg-red-300 bg-opacity-30" />
            <Dial min={-100} max={100} step={2} value={lateralShift} />
          </div>
        </div>

        {/* Go/Stop Mission Status */}
        <div className="flex flex-col w-1/4 h-full">
          <div className="w-full text-black text-xl font-semibold text-center my-auto border-b-2 border-black">
            Mission
          </div>

          <div className="flex h-full">
            <div className="flex items-center justify-center w-1/2">
              <h3 className="text-xl font-bold text-black">
                <span className="flex flex-col">
                  <span className="text-blue-500 text-6xl font-bold">
                    {safeReferenceIndex + 1}
                  </span>
                  <hr className="w-16 h-1 bg-gray-300 transform -rotate-45 my-1" />
                  <span className="text-gray-500 text-6xl font-bold ml-auto">
                    {linesCoordinatesData.length}
                  </span>
                </span>
              </h3>
            </div>
            <div className="w-1/2 h-full flex justify-center items-center">
              {mission.scanStatus === 'PLAY' ? <GoBadge /> : <StopBadge />}
            </div>
          </div>
        </div>
      </div>

      {/* Bottom-left Live Connection Status Pill */}
      <div className="fixed bottom-3 left-3 bg-black/70 text-white text-xs px-3 py-1.5 rounded-full backdrop-blur flex items-center gap-2 z-40">
        <span
          className={`h-2 w-2 rounded-full ${
            connected ? 'bg-emerald-400' : 'bg-red-500'
          }`}
        />
        <span className="font-semibold tracking-wide">
          {connected ? 'CAR LIVE' : 'CAR OFFLINE'}
        </span>
        <span className="px-1.5 py-0.5 rounded bg-white/15 font-mono text-[11px]">
          {carData.fix || 'NO_GPS'}
        </span>
        {mission.active && (
          <span className="px-1.5 py-0.5 rounded bg-emerald-500/25 text-emerald-200 font-mono text-[11px]">
            Mission #{mission.displayId ?? mission.missionId}
          </span>
        )}
      </div>
    </div>
  );
}

export default App;
