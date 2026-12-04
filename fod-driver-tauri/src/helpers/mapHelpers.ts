import * as turf from '@turf/turf';
import type { Coordinate, RouteLine } from '@/types/driver';

export interface CartesianPoint {
  x: number;
  y: number;
}

export function latLonToCartesian(lat: number, lon: number): CartesianPoint {
  const point = turf.point([lon, lat]);
  const projected = turf.toMercator(point);
  return { x: projected.geometry.coordinates[0], y: projected.geometry.coordinates[1] };
}

export function cartesianToLatLon(x: number, y: number): Coordinate {
  const point = turf.point([x, y]);
  const unprojected = turf.toWgs84(point);
  return { lat: unprojected.geometry.coordinates[1], lon: unprojected.geometry.coordinates[0] };
}

export function distance(point1: CartesianPoint, point2: CartesianPoint): number {
  return Math.sqrt(Math.pow(point2.x - point1.x, 2) + Math.pow(point2.y - point1.y, 2));
}

export function directionVector(point1: CartesianPoint, point2: CartesianPoint): CartesianPoint {
  const dist = distance(point1, point2);
  return { x: (point2.x - point1.x) / dist, y: (point2.y - point1.y) / dist };
}

export function pointsOnLine(
  P1: CartesianPoint,
  P4: CartesianPoint,
  spacing: number,
  offset = 0
): CartesianPoint[] {
  const direction = directionVector(P1, P4);
  const vP1 = {
    x: P1.x + (spacing * direction.x) / 2 + offset * direction.x,
    y: P1.y + (spacing * direction.y) / 2 + offset * direction.y,
  };
  const vP4 = {
    x: P4.x + (spacing * direction.x) / 2 + offset * direction.x,
    y: P4.y + (spacing * direction.y) / 2 + offset * direction.y,
  };
  const vecP1P4 = { x: vP4.x - vP1.x, y: vP4.y - vP1.y };
  const length = Math.sqrt(vecP1P4.x ** 2 + vecP1P4.y ** 2);
  const vecP1P4Normalized = { x: vecP1P4.x / length, y: vecP1P4.y / length };
  const numPoints = Math.floor(length / spacing) + 1;

  const points: CartesianPoint[] = [];
  for (let i = 0; i < numPoints; i++) {
    const newX = vP1.x + i * spacing * vecP1P4Normalized.x;
    const newY = vP1.y + i * spacing * vecP1P4Normalized.y;
    points.push({ x: newX, y: newY });
  }

  return points;
}

export function isWithinBoundary(point: CartesianPoint, boundaryPoints: CartesianPoint[]): boolean {
  const [p1, p2, p3, p4] = boundaryPoints;

  const isWithinX =
    point.x >= Math.min(p1.x, p2.x, p3.x, p4.x) &&
    point.x <= Math.max(p1.x, p2.x, p3.x, p4.x);
  const isWithinY =
    point.y >= Math.min(p1.y, p2.y, p3.y, p4.y) &&
    point.y <= Math.max(p1.y, p2.y, p3.y, p4.y);

  return isWithinX && isWithinY;
}

export function mapArea(
  boundaryPoints: Coordinate[],
  lateralDistance: number,
  offset: number
): RouteLine[] {
  const cartesianBoundaryPoints = boundaryPoints.map((p) => latLonToCartesian(p.lat, p.lon));
  const [p1, p2, p3, p4] = cartesianBoundaryPoints;

  const points1 = pointsOnLine(p1, p4, lateralDistance, offset);
  const points2 = pointsOnLine(p2, p3, lateralDistance, offset);

  const width = Math.min(distance(p2, p3), distance(p1, p4));
  const numSweeps = Math.ceil(width / lateralDistance);
  const count = Math.min(numSweeps, points1.length, points2.length);

  const linesCoordinatesData: RouteLine[] = [];

  for (let i = 0; i < count; i++) {
    const point1 = cartesianToLatLon(points1[i].x, points1[i].y);
    const point2 = cartesianToLatLon(points2[i].x, points2[i].y);
    if (i % 2 === 0) {
      linesCoordinatesData.push([
        [point1.lon, point1.lat],
        [point2.lon, point2.lat],
      ]);
    } else {
      linesCoordinatesData.push([
        [point2.lon, point2.lat],
        [point1.lon, point1.lat],
      ]);
    }
  }

  return linesCoordinatesData;
}
