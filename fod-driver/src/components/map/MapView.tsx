import React, { useEffect, useRef, useState } from 'react';
import 'mapbox-gl/dist/mapbox-gl.css';
import mapboxgl from 'mapbox-gl';

import { arrowImage, selectedImage } from '@/assets/images/base64Images';
import { config } from '@/config/config';
import type { CarTelemetry, Coordinate, RouteLine } from '@/types/driver';
import CarLocation from '../CarLocation';
import ArrowPointer from '../NavigationArrow';

mapboxgl.accessToken =
  (config.map as any)?.mapboxToken ||
  (import.meta as any).env?.VITE_MAPBOX_TOKEN ||
  '';

interface MapViewProps {
  carData: CarTelemetry;
  boundaryPoints: Coordinate[];
  refrenceIndex: number;
  linesCoordinatesData: RouteLine[];
  setRefrenceIndex: (index: number) => void;
}

const MapView: React.FC<MapViewProps> = ({
  carData,
  boundaryPoints,
  refrenceIndex,
  setRefrenceIndex,
  linesCoordinatesData,
}) => {
  const mapContainerRef = useRef<HTMLDivElement | null>(null);
  const [map, setMap] = useState<mapboxgl.Map | null>(null);
  const previousClickedLine = useRef<string | null>(null);
  const initialCarCenterRef = useRef<[number, number]>(
    carData.lat !== 0 || carData.lon !== 0
      ? [carData.lon, carData.lat]
      : config.map.initialCenter || [76.270029, 9.954105]
  );
  if (carData.lat !== 0 || carData.lon !== 0) {
    initialCarCenterRef.current = [carData.lon, carData.lat];
  }
  const { boundingBoxPadding } = config.map;

  const setRefrenceLine = (id: number) => {
    setRefrenceIndex(id);
    previousClickedLine.current = `route${id}`;
  };

  useEffect(() => {
    if (!mapContainerRef.current) return;

    let isMounted = true;

    const mapInstance = new mapboxgl.Map({
      container: mapContainerRef.current,
      center: initialCarCenterRef.current,
      zoom: config.map.initialZoom || 19,
      interactive: false,
      style: {
        version: 8,
        sources: {
          satellite: {
            type: 'raster',
            tiles: [
              'https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}',
            ],
            tileSize: 256,
            maxzoom: 19,
          },
        },
        layers: [
          {
            id: 'satellite',
            type: 'raster',
            source: 'satellite',
          },
        ],
      },
    });

    const height = mapContainerRef.current.clientHeight || 600;
    const topPad = Math.min(Math.floor(height * 0.4), height - 150);
    mapInstance.setPadding({
      top: Math.max(0, topPad),
      bottom: 0,
      left: 0,
      right: 0,
    });

    mapInstance.on('load', () => {
      if (!isMounted) return;

      mapInstance.loadImage(selectedImage, (error, image) => {
        if (!isMounted) return;
        if (error || !image) {
          console.error('Error loading selected image:', error);
          return;
        }
        if (!mapInstance.hasImage('selectedImage')) {
          mapInstance.addImage('selectedImage', image);
        }
      });

      if (boundaryPoints.length >= 3) {
        const coordinates = boundaryPoints.map((point) => [point.lon, point.lat]);
        coordinates.push(coordinates[0]);

        if (!mapInstance.getLayer('polygon')) {
          mapInstance.addLayer({
            id: 'polygon',
            type: 'line',
            source: {
              type: 'geojson',
              data: {
                type: 'Feature',
                properties: {},
                geometry: {
                  type: 'Polygon',
                  coordinates: [coordinates],
                },
              },
            },
            paint: {
              'line-color': 'red',
              'line-width': 1,
            },
          });
        }
      }

      linesCoordinatesData.forEach((lineCoordinates, index) => {
        const sourceId = `route${index}`;
        const imageId = `arrow${index}`;

        if (!mapInstance.getSource(sourceId)) {
          mapInstance.addSource(sourceId, {
            type: 'geojson',
            data: {
              type: 'LineString',
              coordinates: lineCoordinates,
            },
          });
        }

        mapInstance.loadImage(arrowImage, (error, image) => {
          if (!isMounted) return;
          if (error || !image) {
            console.error('Error loading arrow image:', error);
            return;
          }
          if (!mapInstance.hasImage(imageId)) {
            mapInstance.addImage(imageId, image);
          }

          if (!mapInstance.getLayer(sourceId)) {
            mapInstance.addLayer({
              id: sourceId,
              type: 'line',
              source: sourceId,
              paint: {
                'line-opacity': 1,
                'line-color': 'gray',
                'line-width': [
                  'interpolate',
                  ['linear'],
                  ['zoom'],
                  13,
                  0,
                  14,
                  0.5,
                  15,
                  1,
                  16,
                  2,
                  17,
                  3,
                  18,
                  7,
                  19,
                  20,
                  20,
                  25,
                  21,
                  30,
                  22,
                  40,
                ],
                'line-pattern': imageId,
              },
            });
          }
        });
      });

      mapInstance.on('click', (e) => {
        const activeLayers = linesCoordinatesData
          .map((_, index) => `route${index}`)
          .filter((layerId) => Boolean(mapInstance.getLayer(layerId)));

        if (activeLayers.length === 0) return;

        const bbox: [mapboxgl.PointLike, mapboxgl.PointLike] = [
          [e.point.x - boundingBoxPadding, e.point.y - boundingBoxPadding],
          [e.point.x + boundingBoxPadding, e.point.y + boundingBoxPadding],
        ];

        const features = mapInstance.queryRenderedFeatures(bbox, {
          layers: activeLayers,
        });

        if (features.length && features[0].layer?.id) {
          setRefrenceLine(parseInt(features[0].layer.id.split('route')[1], 10));
        }
      });
    });

    setMap(mapInstance);

    return () => {
      isMounted = false;
      setMap(null);
      mapInstance.remove();
    };
  }, [boundaryPoints, linesCoordinatesData, boundingBoxPadding]);

  useEffect(() => {
    if (refrenceIndex === null || !map) return;

    const layerId = `route${refrenceIndex}`;
    let opacity = 1;
    const blinkInterval = setInterval(() => {
      if (!map.getLayer(layerId)) return;
      opacity = opacity === 1 ? 0 : 1;
      map.setPaintProperty(layerId, 'line-opacity', opacity);
    }, 200);

    return () => {
      clearInterval(blinkInterval);
      if (map.getLayer(layerId)) {
        map.setPaintProperty(layerId, 'line-opacity', 1);
      }
    };
  }, [refrenceIndex, map]);

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'ArrowLeft') {
        if (refrenceIndex > 0) {
          setRefrenceLine(refrenceIndex - 1);
        }
      } else if (event.key === 'ArrowRight') {
        if (refrenceIndex < linesCoordinatesData.length - 1) {
          setRefrenceLine(refrenceIndex + 1);
        }
      }
    };

    window.addEventListener('keydown', handleKeyDown);
    return () => {
      window.removeEventListener('keydown', handleKeyDown);
    };
  }, [refrenceIndex, linesCoordinatesData.length]);

  return (
    <>
      <div ref={mapContainerRef} id="map" className="relative border-black w-full h-full" />
      {map && (
        <div className="w-8 bg-black">
          <CarLocation location={carData} map={map}>
            <ArrowPointer />
          </CarLocation>
        </div>
      )}
    </>
  );
};

export default MapView;
