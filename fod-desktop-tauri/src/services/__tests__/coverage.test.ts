import test from 'node:test';
import assert from 'node:assert/strict';
import {
  calculateAreaSqM,
  calculatePlannedSurveyAreaSqM,
  checkGpsJumpMeters,
  footprintToPolygonFeature,
  unionCoverage,
  validateFootprint,
} from '../geometryService';
import { normalizeCameraFramePayload } from '../cameraFrameService';
import { coverageService } from '../coverageService';
import { store } from '../../store';
import type { CameraFootprintCorners, CoverageGeometry } from '../../types/coverage';

// Helper: ~10m x 10m footprint around [77.373, 28.510]
function makeRect(
  lon0: number,
  lat0: number,
  dLon = 0.0001,
  dLat = 0.0001
): CameraFootprintCorners {
  return {
    A: [lon0, lat0 + dLat],
    B: [lon0 + dLon, lat0 + dLat],
    C: [lon0, lat0],
    D: [lon0 + dLon, lat0],
  };
}

test('1. Single valid camera frame creates one closed Polygon (A->B->D->C->A)', () => {
  const fp = makeRect(77.373, 28.51);
  const val = validateFootprint(fp);
  assert.equal(val.valid, true);
  const poly = footprintToPolygonFeature(val.footprint!);
  assert.equal(poly.geometry.type, 'Polygon');
  const ring = poly.geometry.coordinates[0];
  assert.equal(ring.length, 5);
  assert.deepEqual(ring[0], fp.A);
  assert.deepEqual(ring[1], fp.B);
  assert.deepEqual(ring[2], fp.D);
  assert.deepEqual(ring[3], fp.C);
  assert.deepEqual(ring[4], fp.A);

  const res = unionCoverage(null, poly);
  assert.equal(res.ok, true);
  assert.equal(res.geometry?.type, 'Polygon');
  assert.ok(res.areaSqM > 80 && res.areaSqM < 150, `Expected ~109 m², got ${res.areaSqM}`);
});

test('2. Two overlapping frames merge into one Polygon with area < sum of individual areas', () => {
  const f1 = footprintToPolygonFeature(makeRect(77.373, 28.51, 0.0001, 0.0001));
  const f2 = footprintToPolygonFeature(makeRect(77.37305, 28.51, 0.0001, 0.0001)); // 50% overlap

  const u1 = unionCoverage(null, f1);
  assert.equal(u1.ok, true);
  const u2 = unionCoverage(u1.geometry, f2);
  assert.equal(u2.ok, true);
  assert.equal(u2.geometry?.type, 'Polygon');
  assert.ok(
    u2.areaSqM > u1.areaSqM * 1.3 && u2.areaSqM < u1.areaSqM * 1.7,
    `Expected ~1.5x area, got u1=${u1.areaSqM}, u2=${u2.areaSqM}`
  );
});

test('3. Multiple successive frames progressively expand coverage', () => {
  let geom: CoverageGeometry | null = null;
  let prevArea = 0;

  for (let i = 0; i < 5; i++) {
    const fp = makeRect(77.373 + i * 0.00008, 28.51, 0.0001, 0.0001);
    const poly = footprintToPolygonFeature(fp);
    const res = unionCoverage(geom, poly);
    assert.equal(res.ok, true);
    assert.ok(res.areaSqM > prevArea, `Frame ${i} did not expand area`);
    geom = res.geometry;
    prevArea = res.areaSqM;
  }
});

test('4. Disconnected frames produce MultiPolygon without filling gaps', () => {
  const f1 = footprintToPolygonFeature(makeRect(77.373, 28.51, 0.0001, 0.0001));
  const f2 = footprintToPolygonFeature(makeRect(77.375, 28.51, 0.0001, 0.0001)); // ~200m away

  const u1 = unionCoverage(null, f1);
  const u2 = unionCoverage(u1.geometry, f2);
  assert.equal(u2.ok, true);
  assert.equal(u2.geometry?.type, 'MultiPolygon');

  const expectedArea = calculateAreaSqM(f1.geometry) + calculateAreaSqM(f2.geometry);
  assert.ok(Math.abs(u2.areaSqM - expectedArea) < 1.0);
});

test('5. Invalid coordinates and missing corners are rejected', () => {
  assert.equal(validateFootprint(null).valid, false);
  assert.equal(validateFootprint({ A: [77.37, 28.51], B: [77.38, 28.51] }).valid, false);
  assert.equal(
    validateFootprint({
      A: [200, 28.51],
      B: [77.38, 28.51],
      C: [77.37, 28.50],
      D: [77.38, 28.50],
    }).valid,
    false
  );
  assert.equal(
    validateFootprint({
      A: [0, 0],
      B: [0, 0],
      C: [0, 0],
      D: [0, 0],
    }).valid,
    false
  );
});

test('6. GPS position jump is flagged', () => {
  const f1 = makeRect(77.373, 28.51);
  const f2 = makeRect(77.385, 28.51); // > 1 km away
  const c1 = checkGpsJumpMeters(null, f1);
  assert.equal(c1.isJump, false);

  const c2 = checkGpsJumpMeters(c1.nextCentroid, f2);
  assert.equal(c2.isJump, true);
  assert.ok(c2.distanceMeters > 500);
});

test('7. Planned survey area calculation and payload normalization', () => {
  const area = calculatePlannedSurveyAreaSqM([
    { lat: 28.5104, lon: 77.3726 },
    { lat: 28.5115, lon: 77.3726 },
    { lat: 28.5115, lon: 77.3739 },
    { lat: 28.5104, lon: 77.3739 },
  ]);
  assert.ok(area !== null && area > 10_000, `Expected >10000 m², got ${area}`);

  const norm = normalizeCameraFramePayload(
    {
      frame_id: 'f-001',
      captured_at_ms: 1700000000000,
      corners: makeRect(77.373, 28.51),
    },
    '42'
  );
  assert.equal(norm?.missionId, '42');
  assert.equal(norm?.frameId, 'f-001');
  assert.ok(norm?.footprint?.A);
});

test('8. Duplicate frame does not increase processed frame count in CoverageService', async () => {
  await coverageService.reset();
  const f1 = makeRect(77.373, 28.51, 0.0001, 0.0001);
  await coverageService.processFrame({
    missionId: '999',
    frameId: 'dup-1',
    timestamp: 1700000001000,
    footprint: f1,
  });
  await coverageService.processFrame({
    missionId: '999',
    frameId: 'dup-1',
    timestamp: 1700000002000,
    footprint: f1,
  });
  const state = store.getState().Coverage;
  assert.equal(state.processedFrames, 1);
  assert.equal(state.processedFrameIds.length, 1);
  assert.ok(state.coveredAreaSqM > 80);
});

test('9. Invalid frame after valid frame retains previous valid coverage', async () => {
  const prevState = store.getState().Coverage;
  const prevArea = prevState.coveredAreaSqM;
  await coverageService.processFrame({
    missionId: '999',
    frameId: 'bad-1',
    timestamp: 1700000003000,
    footprint: { A: [200, 28.51], B: [77.38, 28.51], C: [77.37, 28.5], D: [77.38, 28.5] },
  });
  const nextState = store.getState().Coverage;
  assert.equal(nextState.processedFrames, prevState.processedFrames);
  assert.equal(nextState.coveredAreaSqM, prevArea);
  assert.ok(nextState.coverageGeometry !== null);
  await coverageService.reset();
});
