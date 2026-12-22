import { useEffect, useRef } from "react";
import { useSelector } from "react-redux";
import mapboxgl from "mapbox-gl";
import "mapbox-gl/dist/mapbox-gl.css";
import { RootState } from "@/store";

interface MarkerEntry {
  marker: mapboxgl.Marker;
  labelEl: HTMLSpanElement;
}

const OtherCollectorsLocation = ({ map }: { map: any }) => {
  const markersRef = useRef<Map<string, MarkerEntry>>(new Map());
  const collectors = useSelector(
    (state: RootState) => state.SystemHealth?.collectors ?? []
  );
  const selfCollectorId = useSelector(
    (state: RootState) => state.SystemHealth?.selfCollectorId ?? ""
  );
  const showOtherCollectors = useSelector(
    (state: RootState) =>
      state.MapReducer?.mapVisibility?.showOtherCollectors ?? true
  );
  const showLabels = useSelector(
    (state: RootState) => state.MapReducer?.mapVisibility?.showLabels ?? true
  );

  useEffect(() => {
    const clearAll = () => {
      markersRef.current.forEach(({ marker }) => {
        try {
          marker.remove();
        } catch {
          // ignore
        }
      });
      markersRef.current.clear();
    };

    if (!map?.current || !showOtherCollectors) {
      clearAll();
      return;
    }

    const activeIds = new Set<string>();

    for (const c of collectors) {
      if (!c || !c.collectorId || c.collectorId === selfCollectorId) continue;

      const lat = Number(c.lat);
      const lon = Number(c.lon);
      if (
        !Number.isFinite(lat) ||
        !Number.isFinite(lon) ||
        (lat === 0 && lon === 0) ||
        lat < -90 ||
        lat > 90 ||
        lon < -180 ||
        lon > 180
      ) {
        continue;
      }

      const heading =
        typeof c.heading === "number" && Number.isFinite(c.heading)
          ? c.heading
          : 0;
      const label = (c.label || c.collectorId || "Collector").trim();
      const fix = c.fix || "GPS";
      const title = `${label}: ${lat.toFixed(6)}, ${lon.toFixed(6)} (${fix})`;

      activeIds.add(c.collectorId);

      const existing = markersRef.current.get(c.collectorId);
      if (!existing) {
        const el = document.createElement("div");
        el.className = "other-collector-icon";
        el.title = title;

        const labelEl = document.createElement("span");
        labelEl.className = "map-marker-label map-marker-label-muted";
        labelEl.textContent = label;
        el.appendChild(labelEl);

        const marker = new mapboxgl.Marker(el);
        marker.setRotationAlignment("map");
        marker.setLngLat([lon, lat]).addTo(map.current);
        marker.setRotation(heading);
        labelEl.style.display = showLabels ? "" : "none";
        labelEl.style.transform = `translateX(-50%) rotate(${-heading}deg)`;

        markersRef.current.set(c.collectorId, { marker, labelEl });
      } else {
        existing.marker.getElement().title = title;
        existing.marker.setLngLat([lon, lat]);
        existing.marker.setRotation(heading);
        existing.labelEl.textContent = label;
        existing.labelEl.style.display = showLabels ? "" : "none";
        existing.labelEl.style.transform = `translateX(-50%) rotate(${-heading}deg)`;
      }
    }

    // Remove markers for collectors that are no longer available
    for (const [id, entry] of Array.from(markersRef.current.entries())) {
      if (!activeIds.has(id)) {
        try {
          entry.marker.remove();
        } catch {
          // ignore
        }
        markersRef.current.delete(id);
      }
    }
  }, [collectors, selfCollectorId, map, showOtherCollectors, showLabels]);

  useEffect(() => {
    return () => {
      markersRef.current.forEach(({ marker }) => {
        try {
          marker.remove();
        } catch {
          // ignore
        }
      });
      markersRef.current.clear();
    };
  }, []);

  return null;
};

export default OtherCollectorsLocation;
