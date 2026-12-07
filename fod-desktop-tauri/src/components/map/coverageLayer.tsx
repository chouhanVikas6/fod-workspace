import { useEffect, useRef } from 'react';
import { useSelector } from 'react-redux';
import type { FeatureCollection } from 'geojson';
import type mapboxgl from 'mapbox-gl';
import type { RootState } from '@/store';
import type { CoverageGeometry } from '@/types/coverage';

const SOURCE_ID = 'mission-coverage-source';
const FILL_LAYER_ID = 'mission-coverage-fill';
const OUTLINE_LAYER_ID = 'mission-coverage-outline';

const EMPTY_COLLECTION: FeatureCollection = {
  type: 'FeatureCollection',
  features: [],
};

function toFeatureCollection(geometry: CoverageGeometry | null): FeatureCollection {
  if (!geometry) return EMPTY_COLLECTION;
  return {
    type: 'FeatureCollection',
    features: [
      {
        type: 'Feature',
        properties: {},
        geometry,
      },
    ],
  };
}

interface CoverageLayerProps {
  map: React.MutableRefObject<mapboxgl.Map | null>;
  geometry?: CoverageGeometry | null;
}

const CoverageLayer = ({ map, geometry: propGeometry }: CoverageLayerProps) => {
  const reduxGeometry = useSelector(
    (state: RootState) => state.Coverage?.coverageGeometry ?? null
  );
  const showCoverage = useSelector(
    (state: RootState) => state.MapReducer?.mapVisibility?.showCoverage ?? true
  );
  const geometry = propGeometry !== undefined ? propGeometry : reduxGeometry;
  const rafRef = useRef<number | null>(null);
  const latestGeomRef = useRef<CoverageGeometry | null>(geometry);
  latestGeomRef.current = geometry;
  const latestVisibleRef = useRef<boolean>(showCoverage);
  latestVisibleRef.current = showCoverage;
  const lastSyncedGeomRef = useRef<CoverageGeometry | null | undefined>(undefined);
  const lastSyncedVisRef = useRef<string | null>(null);

  const ensureLayersAndSync = useRef((force = false) => {
    const mapInstance = map.current;
    if (!mapInstance) return;
    try {
      if (!mapInstance.getStyle()) return;
      const geom = latestGeomRef.current;
      const visibility = latestVisibleRef.current ? 'visible' : 'none';
      const existingSource = mapInstance.getSource(SOURCE_ID) as
        | mapboxgl.GeoJSONSource
        | undefined;

      if (!existingSource) {
        mapInstance.addSource(SOURCE_ID, {
          type: 'geojson',
          data: toFeatureCollection(geom),
        });
        lastSyncedGeomRef.current = geom;
      } else if (force || geom !== lastSyncedGeomRef.current) {
        existingSource.setData(toFeatureCollection(geom));
        lastSyncedGeomRef.current = geom;
      }

      if (!mapInstance.getLayer(FILL_LAYER_ID)) {
        mapInstance.addLayer({
          id: FILL_LAYER_ID,
          type: 'fill',
          source: SOURCE_ID,
          layout: {
            visibility,
          },
          paint: {
            'fill-color': '#10b981',
            'fill-opacity': 0.38,
          },
        });
      } else if (force || visibility !== lastSyncedVisRef.current) {
        mapInstance.setLayoutProperty(FILL_LAYER_ID, 'visibility', visibility);
      }

      if (!mapInstance.getLayer(OUTLINE_LAYER_ID)) {
        mapInstance.addLayer({
          id: OUTLINE_LAYER_ID,
          type: 'line',
          source: SOURCE_ID,
          layout: {
            visibility,
          },
          paint: {
            'line-color': '#34d399',
            'line-width': 2.5,
            'line-opacity': 0.9,
          },
        });
      } else if (force || visibility !== lastSyncedVisRef.current) {
        mapInstance.setLayoutProperty(OUTLINE_LAYER_ID, 'visibility', visibility);
      }

      lastSyncedVisRef.current = visibility;
    } catch (err) {
      console.debug('[CoverageLayer] Map sync deferred:', err);
    }
  });

  useEffect(() => {
    const mapInstance = map.current;
    if (!mapInstance) return;

    const onStyleLoad = () => ensureLayersAndSync.current(true);
    mapInstance.on('styledata', onStyleLoad);
    mapInstance.on('style.load', onStyleLoad);
    mapInstance.on('load', onStyleLoad);
    mapInstance.on('idle', onStyleLoad);

    return () => {
      try {
        mapInstance.off('styledata', onStyleLoad);
        mapInstance.off('style.load', onStyleLoad);
        mapInstance.off('load', onStyleLoad);
        mapInstance.off('idle', onStyleLoad);
      } catch {}
    };
  }, [map]);

  useEffect(() => {
    if (!map.current) return;
    if (rafRef.current !== null) {
      cancelAnimationFrame(rafRef.current);
    }
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      ensureLayersAndSync.current(false);
    });

    return () => {
      if (rafRef.current !== null) {
        cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
    };
  }, [map, geometry, showCoverage]);

  return null;
};

export default CoverageLayer;
