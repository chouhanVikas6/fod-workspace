import React, { useState, useEffect, useRef, useMemo } from "react";
import { useDispatch } from "react-redux";
import { toast } from "react-toastify";
import { Route, GripVertical } from "lucide-react";
import mapboxgl from "mapbox-gl";
import "mapbox-gl/dist/mapbox-gl.css";
import * as turf from "@turf/turf";
import {
  RxLayers,
  RxPencil2,
  RxPlay,
  RxCross2,
  RxCheck,
  RxReload,
  RxTrash,
  RxBookmark,
  RxReset,
  RxChevronDown,
} from "react-icons/rx";
import RestPath from "@/constants/apiPaths";
import { start_Mission } from "@/store/slices/missionState-slice";
import axiosClient from "@/utils/axios";
import { config } from "@/config/clientConfig";
import { mapArea } from "@/helper/mapHelper";
import { extractWaypointsFromPathLines } from "@/utils/waypointProgress";

mapboxgl.accessToken =
  config.map.mapboxToken ||
  (import.meta as any).env?.VITE_MAPBOX_TOKEN ||
  (import.meta as any).env?.NEXT_PUBLIC_MAPBOX_TOKEN ||
  process.env.NEXT_PUBLIC_MAPBOX_TOKEN ||
  "";

const SPEED_RANGE = { min: 5, max: 45, default: 20 };
const PASS_RANGE = { min: 1, max: 3, default: 1 };
const OVERLAP_RANGE = { min: 10, max: 50, default: 20 };

const SAVED_TEMPLATES_KEY = "ZOID_SAVED_TEMPLATES";
const TEMPLATES_MIGRATED_KEY = "ZOID_TEMPLATES_MIGRATED_V1";

export interface BoundaryPoint {
  lat: number;
  lon: number;
  /** Editor-only vertex number; travels with the point when reordered. */
  label?: number;
}

const vertexLabel = (p: BoundaryPoint, idx: number) => p.label ?? idx + 1;
const nextVertexLabel = (points: BoundaryPoint[]) =>
  points.reduce((max, p, i) => Math.max(max, vertexLabel(p, i)), 0) + 1;

export interface MissionTemplateItem {
  id: string;
  name: string;
  description: string;
  type: "RUNWAY" | "TAXIWAY" | "APRON" | "CUSTOM";
  speed: number;
  pass: number;
  overlap: number;
  direction?: "LENGTHWISE" | "CROSSWISE";
  primaryWaypoint?: number;
  reverse?: boolean;
  boundaryPoints: BoundaryPoint[];
  isCustom?: boolean;
}

const DEFAULT_TEMPLATES: MissionTemplateItem[] = [
  {
    id: "tmpl-runway-09-27",
    name: "Runway 09/27 (Main)",
    description: "Standard primary runway inspection sweep with dual-pass coverage.",
    type: "RUNWAY",
    speed: 25,
    pass: 2,
    overlap: 20,
    direction: "LENGTHWISE",
    reverse: false,
    boundaryPoints: [
      { lat: 28.5104, lon: 77.3726 },
      { lat: 28.5115, lon: 77.3726 },
      { lat: 28.5115, lon: 77.3739 },
      { lat: 28.5104, lon: 77.3739 },
    ],
  },
  {
    id: "tmpl-taxiway-alpha",
    name: "Taxiway Alpha Sweep",
    description: "Rapid single-pass scan along high-speed taxiway connecting main apron.",
    type: "TAXIWAY",
    speed: 20,
    pass: 1,
    overlap: 25,
    direction: "LENGTHWISE",
    reverse: false,
    boundaryPoints: [
      { lat: 28.5096, lon: 77.3718 },
      { lat: 28.5104, lon: 77.3718 },
      { lat: 28.5104, lon: 77.3726 },
      { lat: 28.5096, lon: 77.3726 },
    ],
  },
  {
    id: "tmpl-apron-central",
    name: "Apron Central Grid",
    description: "High-density multi-angle inspection grid of aircraft parking bays.",
    type: "APRON",
    speed: 15,
    pass: 1,
    overlap: 30,
    direction: "LENGTHWISE",
    reverse: false,
    boundaryPoints: [
      { lat: 28.5108, lon: 77.3739 },
      { lat: 28.5118, lon: 77.3739 },
      { lat: 28.5118, lon: 77.3749 },
      { lat: 28.5108, lon: 77.3749 },
    ],
  },
];

interface MissionTemplateProps {
  stopTemplateView: () => void;
}

const MissionTemplate: React.FC<MissionTemplateProps> = ({ stopTemplateView }) => {
  const dispatch = useDispatch();
  const [activeTab, setActiveTab] = useState<"PE" | "CN" | "FR">("PE");
  const [apiLoading, setApiLoading] = useState<boolean>(false);

  // Template Storage
  const [templates, setTemplates] = useState<MissionTemplateItem[]>(() => {
    try {
      const stored = localStorage.getItem(SAVED_TEMPLATES_KEY);
      if (stored) {
        const parsed = JSON.parse(stored);
        if (Array.isArray(parsed) && parsed.length > 0) {
          return parsed;
        }
      }
    } catch (e) {
      console.warn("Failed to load saved templates from localStorage:", e);
    }
    return DEFAULT_TEMPLATES;
  });

  // Selected Pre-existing template
  const [selectedTemplateId, setSelectedTemplateId] = useState<string>(
    DEFAULT_TEMPLATES[0].id
  );

  // Fetch synced templates from backend, migrate any legacy localStorage custom templates once, and poll for changes from other devices
  useEffect(() => {
    let cancelled = false;

    const fetchSyncedTemplates = async (runMigration: boolean) => {
      try {
        const res = await axiosClient({
          method: "GET",
          url: RestPath.MISSION_TEMPLATES,
        });
        let serverTemplates: MissionTemplateItem[] = Array.isArray(res?.data) ? res.data : [];

        if (runMigration && !localStorage.getItem(TEMPLATES_MIGRATED_KEY)) {
          try {
            const raw = localStorage.getItem(SAVED_TEMPLATES_KEY);
            if (raw) {
              const localParsed: MissionTemplateItem[] = JSON.parse(raw);
              if (Array.isArray(localParsed)) {
                const existingIds = new Set(serverTemplates.map((t) => t.id));
                const toMigrate = localParsed.filter(
                  (t) => t && t.id && t.isCustom && !existingIds.has(t.id)
                );
                for (const tmpl of toMigrate) {
                  await axiosClient({
                    method: "POST",
                    url: RestPath.MISSION_TEMPLATES,
                    data: tmpl,
                  }).catch(() => {});
                }
                if (toMigrate.length > 0) {
                  const refreshed = await axiosClient({
                    method: "GET",
                    url: RestPath.MISSION_TEMPLATES,
                  });
                  if (Array.isArray(refreshed?.data)) {
                    serverTemplates = refreshed.data;
                  }
                }
              }
            }
            localStorage.setItem(TEMPLATES_MIGRATED_KEY, "1");
          } catch (e) {
            console.warn("Legacy template migration warning:", e);
          }
        }

        if (!cancelled && serverTemplates.length > 0) {
          setTemplates(serverTemplates);
          try {
            localStorage.setItem(SAVED_TEMPLATES_KEY, JSON.stringify(serverTemplates));
          } catch {}
          setSelectedTemplateId((prev) =>
            serverTemplates.some((t) => t.id === prev) ? prev : serverTemplates[0].id
          );
        }
      } catch (e) {
        // Offline / backend not ready yet — keep cached templates
      }
    };

    fetchSyncedTemplates(true);
    const interval = setInterval(() => {
      fetchSyncedTemplates(false);
    }, 3000);

    return () => {
      cancelled = true;
      clearInterval(interval);
    };
  }, []);

  // Creator state
  const [creatorName, setCreatorName] = useState<string>("Runway Extension Scan");
  const [creatorType] = useState<"RUNWAY" | "TAXIWAY" | "APRON" | "CUSTOM">("RUNWAY");
  const [primaryWaypointIdx, setPrimaryWaypointIdx] = useState<number>(0);
  // Start with no polygon; the user draws or enters vertices.
  const [creatorPoints, setCreatorPoints] = useState<BoundaryPoint[]>([]);
  const [dragIdx, setDragIdx] = useState<number | null>(null);

  // Move a vertex while keeping the primary-waypoint selection on the same vertex.
  const moveVertex = (from: number, to: number) => {
    if (from === to) return;
    setCreatorPoints((prev) => {
      const next = [...prev];
      const [item] = next.splice(from, 1);
      next.splice(to, 0, item);
      return next;
    });
    setPrimaryWaypointIdx((prev) => {
      if (prev === from) return to;
      if (from < to && prev > from && prev <= to) return prev - 1;
      if (from > to && prev >= to && prev < from) return prev + 1;
      return prev;
    });
    setDragIdx(to);
  };

  const dragStartYRef = useRef(0);
  const [dragOffset, setDragOffset] = useState(0);

  const handleVertexDragMove = (e: React.PointerEvent) => {
    if (dragIdx === null) return;
    const container = (e.currentTarget as HTMLElement).closest("[data-vertex-list]");
    const rows = container
      ? Array.from(container.querySelectorAll<HTMLElement>("[data-vertex-idx]"))
      : [];
    const cur = rows[dragIdx];
    const next = rows[dragIdx + 1];
    const prev = rows[dragIdx - 1];
    if (cur && next) {
      const r = next.getBoundingClientRect();
      if (e.clientY > r.top + r.height / 2) {
        // Passed the row below: swap and re-anchor so the lifted row doesn't jump.
        dragStartYRef.current += next.offsetTop - cur.offsetTop;
        moveVertex(dragIdx, dragIdx + 1);
      }
    }
    if (cur && prev) {
      const r = prev.getBoundingClientRect();
      if (e.clientY < r.top + r.height / 2) {
        dragStartYRef.current -= cur.offsetTop - prev.offsetTop;
        moveVertex(dragIdx, dragIdx - 1);
      }
    }
    const offsetY = e.clientY - dragStartYRef.current;
    setDragOffset(offsetY);
  };

  const [manualLat, setManualLat] = useState<string>("");
  const [manualLon, setManualLon] = useState<string>("");

  const handleAddManualPoint = () => {
    const lat = Number(manualLat.trim());
    const lon = Number(manualLon.trim());
    if (
      !manualLat.trim() ||
      !manualLon.trim() ||
      !Number.isFinite(lat) ||
      !Number.isFinite(lon) ||
      lat < -90 ||
      lat > 90 ||
      lon < -180 ||
      lon > 180
    ) {
      toast.error("Enter valid latitude (-90 to 90) and longitude (-180 to 180).");
      return;
    }
    setCreatorPoints((prev) => [...prev, { lat, lon, label: nextVertexLabel(prev) }]);
    setManualLat("");
    setManualLon("");
  };
  const [speed, setSpeed] = useState<number>(SPEED_RANGE.default);
  const [pass, setPass] = useState<number>(PASS_RANGE.default);
  const [overlap, setOverlap] = useState<number>(OVERLAP_RANGE.default);
  const [direction, setDirection] = useState<"LENGTHWISE" | "CROSSWISE">("LENGTHWISE");
  const [reversePath, setReversePath] = useState<boolean>(false);
  const [showAdvanced, setShowAdvanced] = useState<boolean>(false);

  // Free Run parameters
  const [freeRunSpeed, setFreeRunSpeed] = useState<number>(20);

  // Map references
  const mapContainer = useRef<HTMLDivElement>(null);
  const map = useRef<mapboxgl.Map | null>(null);
  const vertexMarkersRef = useRef<mapboxgl.Marker[]>([]);
  const waypointMarkersRef = useRef<mapboxgl.Marker[]>([]);
  const [mapLoaded, setMapLoaded] = useState<boolean>(false);

  // Active template reference
  const currentTemplate = useMemo(() => {
    return (
      templates.find((t) => t.id === selectedTemplateId) ||
      templates[0] ||
      DEFAULT_TEMPLATES[0]
    );
  }, [templates, selectedTemplateId]);

  useEffect(() => {
    setPrimaryWaypointIdx((prev) =>
      creatorPoints.length === 0 ? 0 : Math.min(prev, creatorPoints.length - 1)
    );
  }, [creatorPoints.length]);

  // Synchronize parameters when pre-existing template selection changes
  useEffect(() => {
    if (activeTab === "PE" && currentTemplate) {
      setSpeed(currentTemplate.speed);
      setPass(currentTemplate.pass);
      setOverlap(currentTemplate.overlap);
      setDirection(currentTemplate.direction || "LENGTHWISE");
      setReversePath(currentTemplate.reverse || false);
    } else if (activeTab === "CN") {
      setPass(1);
    }
  }, [selectedTemplateId, activeTab]);

  // Active boundary points based on current view
  const activeBoundaryPoints = useMemo(() => {
    if (activeTab === "CN") return creatorPoints;
    if (activeTab === "PE" && currentTemplate) return currentTemplate.boundaryPoints;
    return [];
  }, [activeTab, creatorPoints, currentTemplate]);

  // Calculate generated path lines based on boundary, overlap, direction, and reverse
  const calculatedPathLines = useMemo(() => {
    if (activeBoundaryPoints.length < 3) return [];
    try {
      const baseWidth = 10; // Base camera FOV swath in meters
      const effectiveLateralDistance = Math.max(
        3,
        baseWidth * (1 - (overlap || 20) / 100)
      );
      return mapArea(
        activeBoundaryPoints,
        effectiveLateralDistance,
        2,
        direction,
        reversePath
      );
    } catch (e) {
      console.warn("Failed to generate path lines:", e);
      return [];
    }
  }, [activeBoundaryPoints, overlap, direction, reversePath]);

  // Metrics computation (Area, Path Distance, Duration)
  const stats = useMemo(() => {
    let areaM2 = 0;
    if (activeBoundaryPoints.length >= 3) {
      try {
        const coords = activeBoundaryPoints.map((p) => [p.lon, p.lat]);
        coords.push(coords[0]);
        const poly = turf.polygon([coords]);
        areaM2 = Math.round(turf.area(poly));
      } catch (e) {}
    }

    let totalDistM = 0;
    try {
      calculatedPathLines.forEach((segment) => {
        if (segment.length >= 2) {
          const line = turf.lineString(segment);
          totalDistM += turf.length(line, { units: "meters" });
        }
      });
    } catch (e) {}

    totalDistM = Math.round(totalDistM * pass);
    const speedMS = ((speed || 20) * 1000) / 3600;
    const durationSec = speedMS > 0 ? Math.round(totalDistM / speedMS) : 0;
    const mins = Math.floor(durationSec / 60);
    const secs = durationSec % 60;

    return {
      areaM2,
      areaFormatted:
        areaM2 > 10000
          ? `${(areaM2 / 10000).toFixed(2)} ha`
          : `${areaM2.toLocaleString()} m\u00B2`,
      totalDistM,
      distFormatted:
        totalDistM > 1000
          ? `${(totalDistM / 1000).toFixed(2)} km`
          : `${totalDistM} m`,
      durationFormatted: `${mins}m ${secs.toString().padStart(2, "0")}s`,
      sweepsCount: calculatedPathLines.length,
    };
  }, [activeBoundaryPoints, calculatedPathLines, speed, pass]);

  // Initialize Mapbox map once on mount
  useEffect(() => {
    if (!mapContainer.current || map.current) return;

    const initialCenter =
      activeBoundaryPoints.length > 0
        ? [activeBoundaryPoints[0].lon, activeBoundaryPoints[0].lat]
        : [77.373276, 28.510936];

    const m = new mapboxgl.Map({
      container: mapContainer.current,
      minZoom: 1,
      maxZoom: 22,
      style: {
        version: 8,
        sources: {
          satellite: {
            type: "raster",
            tiles: ["/satellite/{z}/{x}/{y}.jpg"],
            tileSize: 256,
            minzoom: 0,
            maxzoom: 20,
          },
          "satellite-kochi-hi": {
            type: "raster",
            tiles: ["/satellite/{z}/{x}/{y}.jpg"],
            tileSize: 256,
            minzoom: 21,
            maxzoom: 22,
            bounds: [76.265, 9.935, 76.285, 9.955],
          },
        },
        layers: [
          {
            id: "background-dark",
            type: "background",
            paint: { "background-color": "#22262B" },
          },
          {
            id: "satellite",
            type: "raster",
            source: "satellite",
          },
          {
            id: "satellite-kochi-hi",
            type: "raster",
            source: "satellite-kochi-hi",
          },
        ],
        center: initialCenter as [number, number],
        zoom: 17,
      },
      attributionControl: false,
    });

    m.setMaxPitch(0);
    m.setMinPitch(0);

    const kickResize = () => {
      try {
        m.resize();
      } catch {}
    };

    m.on("load", () => {
      setMapLoaded(true);
      kickResize();
    });

    map.current = m;

    const ro = typeof ResizeObserver !== "undefined" ? new ResizeObserver(kickResize) : null;
    if (ro && mapContainer.current) ro.observe(mapContainer.current);

    const t1 = setTimeout(kickResize, 150);
    const t2 = setTimeout(kickResize, 500);

    return () => {
      clearTimeout(t1);
      clearTimeout(t2);
      if (ro) ro.disconnect();
      vertexMarkersRef.current.forEach((mk) => mk.remove());
      vertexMarkersRef.current = [];
      waypointMarkersRef.current.forEach((mk) => mk.remove());
      waypointMarkersRef.current = [];
      try {
        m.remove();
      } catch {}
      map.current = null;
      setMapLoaded(false);
    };
  }, []);

  // Resize map when activeTab changes
  useEffect(() => {
    if (map.current) {
      const timer = setTimeout(() => {
        try {
          map.current?.resize();
        } catch {}
      }, 60);
      return () => clearTimeout(timer);
    }
  }, [activeTab]);

  // Click on map to add boundary point in Creator Mode
  useEffect(() => {
    if (!map.current || !mapLoaded || activeTab !== "CN") return;

    const handleMapClick = (e: mapboxgl.MapMouseEvent) => {
      const newPt: BoundaryPoint = {
        lat: Number(e.lngLat.lat.toFixed(7)),
        lon: Number(e.lngLat.lng.toFixed(7)),
      };

      setCreatorPoints((prev) => [...prev, { ...newPt, label: nextVertexLabel(prev) }]);
    };

    map.current.on("click", handleMapClick);
    return () => {
      map.current?.off("click", handleMapClick);
    };
  }, [mapLoaded, activeTab]);

  // Update Map Layers (Boundary polygon, Path lines, Vertex markers)
  useEffect(() => {
    if (!map.current || !mapLoaded) return;
    const m = map.current;

    // 1. Boundary Polygon GeoJSON
    const hasPolygon = activeBoundaryPoints.length >= 3;
    const polyCoords = hasPolygon
      ? [[...activeBoundaryPoints.map((p) => [p.lon, p.lat]), [activeBoundaryPoints[0].lon, activeBoundaryPoints[0].lat]]]
      : [];

    const polygonData: any = {
      type: "FeatureCollection",
      features: hasPolygon
        ? [
            {
              type: "Feature",
              geometry: { type: "Polygon", coordinates: polyCoords },
            },
          ]
        : [],
    };

    if (m.getSource("boundary-source")) {
      (m.getSource("boundary-source") as mapboxgl.GeoJSONSource).setData(polygonData);
    } else {
      m.addSource("boundary-source", { type: "geojson", data: polygonData });
      m.addLayer({
        id: "boundary-fill",
        type: "fill",
        source: "boundary-source",
        paint: {
          "fill-color": "#4C9FE8",
          "fill-opacity": 0.18,
        },
      });
      m.addLayer({
        id: "boundary-line",
        type: "line",
        source: "boundary-source",
        paint: {
          "line-color": "#4C9FE8",
          "line-width": 2.5,
          "line-dasharray": [3, 2],
        },
      });
    }

    // 2. Scan Path Lines GeoJSON
    const pathFeatures: any[] = calculatedPathLines.map((lineCoords, idx) => ({
      type: "Feature",
      properties: { index: idx },
      geometry: { type: "LineString", coordinates: lineCoords },
    }));

    const pathData: any = {
      type: "FeatureCollection",
      features: pathFeatures,
    };

    if (m.getSource("path-source")) {
      (m.getSource("path-source") as mapboxgl.GeoJSONSource).setData(pathData);
    } else {
      m.addSource("path-source", { type: "geojson", data: pathData });
      m.addLayer({
        id: "path-layer",
        type: "line",
        source: "path-source",
        layout: {
          "line-join": "round",
          "line-cap": "round",
        },
        paint: {
          "line-color": "#E5A12B",
          "line-width": 2.5,
          "line-dasharray": [2, 2],
        },
      });
    }

    // 3. Vertex Points GeoJSON & V1..Vn Markers
    const pointsFeatures = activeBoundaryPoints.map((p, idx) => ({
      type: "Feature",
      properties: { label: `V${vertexLabel(p, idx)}` },
      geometry: { type: "Point", coordinates: [p.lon, p.lat] },
    }));

    const pointsData: any = {
      type: "FeatureCollection",
      features: pointsFeatures,
    };

    if (m.getSource("points-source")) {
      (m.getSource("points-source") as mapboxgl.GeoJSONSource).setData(pointsData);
    } else {
      m.addSource("points-source", { type: "geojson", data: pointsData });
      m.addLayer({
        id: "points-circle",
        type: "circle",
        source: "points-source",
        paint: {
          "circle-radius": 7,
          "circle-color": "#4C9FE8",
          "circle-stroke-width": 2,
          "circle-stroke-color": "#ffffff",
        },
      });
    }

    vertexMarkersRef.current.forEach((mk) => mk.remove());
    vertexMarkersRef.current = activeBoundaryPoints.map((p, idx) => {
      const el = document.createElement("div");
      el.className =
        "px-1.5 py-0.5 rounded-full bg-[#0F172A]/90 text-white text-[10px] font-bold font-mono leading-none border border-[#60A5FA] shadow-md pointer-events-none select-none";
      el.textContent = `V${vertexLabel(p, idx)}`;
      return new mapboxgl.Marker({ element: el, anchor: "bottom", offset: [0, -10] })
        .setLngLat([p.lon, p.lat])
        .addTo(m);
    });

    // 4. Waypoints GeoJSON & W1..Wn Markers
    const waypoints = extractWaypointsFromPathLines(calculatedPathLines);
    const waypointsData: any = {
      type: "FeatureCollection",
      features: waypoints.map((wp, idx) => ({
        type: "Feature",
        properties: { label: `W${idx + 1}` },
        geometry: { type: "Point", coordinates: [wp.lon, wp.lat] },
      })),
    };

    if (m.getSource("waypoints-source")) {
      (m.getSource("waypoints-source") as mapboxgl.GeoJSONSource).setData(waypointsData);
    } else {
      m.addSource("waypoints-source", { type: "geojson", data: waypointsData });
      m.addLayer({
        id: "waypoints-circle",
        type: "circle",
        source: "waypoints-source",
        paint: {
          "circle-radius": 3.5,
          "circle-color": "#F59E0B",
          "circle-stroke-width": 1.5,
          "circle-stroke-color": "#ffffff",
        },
      });
    }

    waypointMarkersRef.current.forEach((mk) => mk.remove());
    waypointMarkersRef.current = waypoints.map((wp, idx) => {
      const el = document.createElement("div");
      el.className =
        "px-1 py-0.5 rounded bg-[#F59E0B] text-slate-950 text-[9px] font-bold font-mono leading-none border border-white/80 shadow-sm pointer-events-none select-none";
      el.textContent = `W${idx + 1}`;
      return new mapboxgl.Marker({ element: el, anchor: "left", offset: [7, 0] })
        .setLngLat([wp.lon, wp.lat])
        .addTo(m);
    });

    // Fit map bounds to active boundary if available
    if (activeBoundaryPoints.length >= 2) {
      try {
        const bounds = new mapboxgl.LngLatBounds();
        activeBoundaryPoints.forEach((p) => bounds.extend([p.lon, p.lat]));
        m.fitBounds(bounds, { padding: 45, maxZoom: 18.5, duration: 400 });
      } catch (e) {}
    }
  }, [mapLoaded, activeBoundaryPoints, calculatedPathLines]);

  // Save new custom template to backend (synced across Car, ATC, and all devices)
  const handleSaveTemplate = async () => {
    if (creatorPoints.length < 3) {
      toast.error("Please define at least 3 points for the mission boundary.");
      return;
    }

    const newTemplate: MissionTemplateItem = {
      id: `tmpl-custom-${Date.now()}`,
      name: creatorName.trim() || "Custom Scan Template",
      description: `Custom ${creatorType.toLowerCase()} boundary with ${creatorPoints.length} coordinates, ${direction.toLowerCase()} sweeps, and ${overlap}% overlap.`,
      type: creatorType,
      speed,
      pass,
      overlap,
      direction,
      reverse: reversePath,
      boundaryPoints: creatorPoints.map(({ lat, lon }) => ({ lat, lon })),
      primaryWaypoint: primaryWaypointIdx,
      isCustom: true,
    };

    const updated = [newTemplate, ...templates];
    setTemplates(updated);
    setSelectedTemplateId(newTemplate.id);
    setActiveTab("PE");
    try {
      localStorage.setItem(SAVED_TEMPLATES_KEY, JSON.stringify(updated));
    } catch {}

    try {
      await axiosClient({
        method: "POST",
        url: RestPath.MISSION_TEMPLATES,
        data: newTemplate,
      });
      toast.success(`Template "${newTemplate.name}" saved and synced!`);
    } catch (e) {
      toast.error("Saved locally, but failed to sync template to backend.");
    }
  };

  // Delete a custom template (synced across Car, ATC, and all devices)
  const handleDeleteTemplate = async (id: string, e: React.MouseEvent) => {
    e.stopPropagation();
    const updated = templates.filter((t) => t.id !== id);
    setTemplates(updated);
    if (selectedTemplateId === id && updated.length > 0) {
      setSelectedTemplateId(updated[0].id);
    }
    try {
      localStorage.setItem(SAVED_TEMPLATES_KEY, JSON.stringify(updated));
    } catch {}

    try {
      await axiosClient({
        method: "DELETE",
        url: RestPath.DELETE_MISSION_TEMPLATE(id),
      });
      toast.info("Template deleted.");
    } catch (e) {
      toast.error("Failed to delete template on backend.");
    }
  };

  // Launch the Mission
  const handleLaunchMission = async (opts?: {
    isFreeRun?: boolean;
    customSpeed?: number;
  }) => {
    const launchSpeed = opts?.isFreeRun
      ? freeRunSpeed
      : Math.min(SPEED_RANGE.max, Math.max(SPEED_RANGE.min, Number(speed) || 20));
    const launchPass = opts?.isFreeRun
      ? 1
      : Math.min(PASS_RANGE.max, Math.max(PASS_RANGE.min, Number(pass) || 1));

    if (!opts?.isFreeRun && activeBoundaryPoints.length < 3) {
      toast.error("Define a valid boundary with at least 3 points before launching.");
      return;
    }

    setApiLoading(true);

    try {
      // Sync boundary and lateral spacing into clientConfig for live map tracking
      if (!opts?.isFreeRun && activeBoundaryPoints.length >= 3) {
        config.map.boundaryPoints = activeBoundaryPoints;
        const baseWidth = 10;
        const effectiveLateral = Math.max(
          3,
          Math.round(baseWidth * (1 - (overlap || 20) / 100))
        );
        config.map.lateraldistance = effectiveLateral;
        config.map.pathDirection = direction;
        config.map.reversePath = reversePath;
      }

      const res = await axiosClient({
        method: "POST",
        url: RestPath.LOADNEWMISSION,
        data: {
          speed: launchSpeed,
          pass: launchPass,
        },
      });

      if (res?.data?.id) {
        toast.success(`Mission #${res.data.displayId ?? res.data.id} launched successfully!`);
        const missionWaypoints = opts?.isFreeRun
          ? []
          : extractWaypointsFromPathLines(calculatedPathLines);
        dispatch(
          start_Mission({
            ...res.data,
            displayId: res.data.displayId ?? null,
            isActive: true,
            isFreeRun: Boolean(opts?.isFreeRun),
            waypoints: missionWaypoints,
            duration: res.data.timer ?? 0,
          })
        );
        stopTemplateView();
      } else {
        toast.error(res?.data?.error || res?.data?.message || "Failed to start mission");
      }
    } catch (err: any) {
      toast.error(
        err?.data?.error ||
          err?.data?.message ||
          "Failed to start mission — is the vehicle connected?"
      );
    } finally {
      setApiLoading(false);
    }
  };

  const getTypeBadgeClass = (type: string) => {
    if (type === "RUNWAY") return "bg-[#4C9FE8]/15 text-[#4C9FE8] border border-[#4C9FE8]/30";
    if (type === "TAXIWAY") return "bg-[#E5A12B]/15 text-[#E5A12B] border border-[#E5A12B]/30";
    if (type === "APRON") return "bg-[#01B656]/15 text-[#01B656] border border-[#01B656]/30";
    return "bg-slate-200/70 dark:bg-[#353A42] text-slate-600 dark:text-slate-300 border border-slate-300/60 dark:border-[#454B53]";
  };

  return (
    <div className="w-full h-full flex flex-col bg-[#F8FAFC] dark:bg-[#22262B] text-slate-800 dark:text-slate-100 overflow-hidden select-none transition-colors duration-200">
      {/* Top Header & Tab Navigation */}
      <div className="flex flex-wrap items-center justify-between gap-2 px-4 py-2.5 bg-white dark:bg-[#292D33] border-b border-slate-200 dark:border-[#373C43] shrink-0">
        <div className="flex items-center space-x-3 min-w-0">
          <div className="w-8 h-8 rounded-lg bg-[#4C9FE8]/15 text-[#4C9FE8] border border-[#4C9FE8]/30 flex items-center justify-center shrink-0">
            <Route className="w-4 h-4" />
          </div>
          <div className="min-w-0">
            <h1 className="text-sm sm:text-base font-extrabold text-slate-900 dark:text-white tracking-tight leading-tight truncate">
              Mission Planner &amp; Templates
            </h1>
          </div>
        </div>

        {/* Right: Tab Pills + Close Button */}
        <div className="flex items-center gap-2 shrink-0 ml-auto">
          <div className="flex items-center space-x-1 p-1 bg-slate-100 dark:bg-[#22262B] rounded-xl border border-slate-200 dark:border-[#373C43]">
            <button
              type="button"
              onClick={() => setActiveTab("PE")}
              className={`flex items-center space-x-1.5 px-2.5 sm:px-3 py-1.5 rounded-lg text-xs font-bold transition-all cursor-pointer whitespace-nowrap ${
                activeTab === "PE"
                  ? "bg-white dark:bg-[#292D33] text-[#4C9FE8] border border-slate-200/80 dark:border-[#4C9FE8]/40 shadow-xs"
                  : "border border-transparent text-slate-600 dark:text-[#8C939C] hover:text-slate-900 dark:hover:text-white hover:bg-slate-200/60 dark:hover:bg-[#353A42]/60"
              }`}
            >
              <RxLayers className="w-3.5 h-3.5 shrink-0" />
              <span>Saved Templates</span>
            </button>

            <button
              type="button"
              onClick={() => setActiveTab("CN")}
              className={`flex items-center space-x-1.5 px-2.5 sm:px-3 py-1.5 rounded-lg text-xs font-bold transition-all cursor-pointer whitespace-nowrap ${
                activeTab === "CN"
                  ? "bg-white dark:bg-[#292D33] text-[#4C9FE8] border border-slate-200/80 dark:border-[#4C9FE8]/40 shadow-xs"
                  : "border border-transparent text-slate-600 dark:text-[#8C939C] hover:text-slate-900 dark:hover:text-white hover:bg-slate-200/60 dark:hover:bg-[#353A42]/60"
              }`}
            >
              <RxPencil2 className="w-3.5 h-3.5 shrink-0" />
              <span>Create New Template</span>
            </button>

            <button
              type="button"
              onClick={() => setActiveTab("FR")}
              className={`flex items-center space-x-1.5 px-2.5 sm:px-3 py-1.5 rounded-lg text-xs font-bold transition-all cursor-pointer whitespace-nowrap ${
                activeTab === "FR"
                  ? "bg-white dark:bg-[#292D33] text-[#4C9FE8] border border-slate-200/80 dark:border-[#4C9FE8]/40 shadow-xs"
                  : "border border-transparent text-slate-600 dark:text-[#8C939C] hover:text-slate-900 dark:hover:text-white hover:bg-slate-200/60 dark:hover:bg-[#353A42]/60"
              }`}
            >
              <RxPlay className="w-3.5 h-3.5 shrink-0" />
              <span>Free Run</span>
            </button>
          </div>

          <button
            type="button"
            onClick={stopTemplateView}
            title="Close Mission Planner"
            className="w-8 h-8 rounded-lg border border-slate-200 dark:border-[#373C43] bg-white dark:bg-[#292D33] text-slate-500 dark:text-[#8C939C] hover:text-slate-900 dark:hover:text-white hover:bg-slate-100 dark:hover:bg-[#373C43] active:scale-95 transition-all flex items-center justify-center cursor-pointer shrink-0"
          >
            <RxCross2 className="w-4 h-4" />
          </button>
        </div>
      </div>

      {/* Main Content Area */}
      <div className="flex-1 min-h-0 flex flex-col md:flex-row overflow-hidden">
        {/* ========================================================================= */}
        {/* COLUMN 1 (LEFT): PRE-EXISTING TEMPLATES LIST (Only in PE mode)            */}
        {/* ========================================================================= */}
        {activeTab === "PE" && (
          <div className="w-full md:w-[250px] lg:w-[270px] max-h-[170px] md:max-h-none border-b md:border-b-0 md:border-r border-slate-200 dark:border-[#373C43] bg-white dark:bg-[#292D33] p-3 flex flex-col gap-2.5 overflow-y-auto shrink-0">
            <div className="flex items-center justify-between px-1 shrink-0">
              <span className="text-[11px] font-bold uppercase tracking-wider text-slate-500 dark:text-[#8C939C]">
                Available Templates
              </span>
              <span className="font-mono text-xs font-bold text-[#4C9FE8]">
                {String(templates.length).padStart(2, "0")}
              </span>
            </div>

            <div className="flex md:flex-col gap-2 overflow-x-auto md:overflow-x-visible pb-1 md:pb-0">
              {templates.map((tmpl) => {
                const isSelected = selectedTemplateId === tmpl.id;
                return (
                  <div
                    key={tmpl.id}
                    onClick={() => setSelectedTemplateId(tmpl.id)}
                    className={`min-w-[230px] md:min-w-0 p-2.5 rounded-xl border transition-all cursor-pointer relative select-none ${
                      isSelected
                        ? "bg-[#4C9FE8]/[0.08] dark:bg-[#4C9FE8]/[0.14] border-[#4C9FE8] ring-1 ring-[#4C9FE8] shadow-xs"
                        : "bg-slate-50/70 dark:bg-[#22262B] border-slate-200 dark:border-[#373C43] hover:border-[#4C9FE8]/60 hover:bg-slate-100/60 dark:hover:bg-[#262B31]"
                    }`}
                  >
                    <div className="flex items-center justify-between gap-1.5">
                      <span className="font-bold text-xs text-slate-900 dark:text-white tracking-tight truncate">
                        {tmpl.name}
                      </span>
                      <div className="flex items-center space-x-1 shrink-0">
                        <span className={`px-1.5 py-0.5 rounded text-[9px] font-bold uppercase ${getTypeBadgeClass(tmpl.type)}`}>
                          {tmpl.type}
                        </span>
                        {tmpl.isCustom && (
                          <button
                            type="button"
                            onClick={(e) => handleDeleteTemplate(tmpl.id, e)}
                            title="Delete template"
                            className="text-slate-400 hover:text-[#D51F32] p-0.5 cursor-pointer"
                          >
                            <RxTrash className="w-3.5 h-3.5" />
                          </button>
                        )}
                      </div>
                    </div>

                    <p className="text-[11px] text-slate-500 dark:text-[#8C939C] mt-1 line-clamp-2 leading-snug">
                      {tmpl.description}
                    </p>

                    <div className="grid grid-cols-4 gap-1 mt-2 pt-2 border-t border-slate-200/80 dark:border-[#373C43] text-[10px]">
                      <div>
                        <span className="block text-[9px] text-slate-400 dark:text-[#8C939C]">Speed</span>
                        <span className="font-bold text-slate-800 dark:text-slate-200 font-mono">{tmpl.speed}km/h</span>
                      </div>
                      <div>
                        <span className="block text-[9px] text-slate-400 dark:text-[#8C939C]">Pass</span>
                        <span className="font-bold text-slate-800 dark:text-slate-200 font-mono">{tmpl.pass}x</span>
                      </div>
                      <div>
                        <span className="block text-[9px] text-slate-400 dark:text-[#8C939C]">Overlap</span>
                        <span className="font-bold text-slate-800 dark:text-slate-200 font-mono">{tmpl.overlap}%</span>
                      </div>
                      <div>
                        <span className="block text-[9px] text-slate-400 dark:text-[#8C939C]">Path</span>
                        <span className="font-bold text-[#4C9FE8] font-mono">{tmpl.direction === "CROSSWISE" ? "Cross" : "Length"}</span>
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        )}

        {/* ========================================================================= */}
        {/* COLUMN 2 (CENTER): SHARED UNIFIED MAP CANVAS (Maximized)                  */}
        {/* ========================================================================= */}
        <div className="flex-1 min-w-0 min-h-0 flex flex-col p-2 sm:p-2.5 gap-2.5 bg-[#F1F5F9] dark:bg-[#22262B] overflow-hidden">
          {/* Map Canvas */}
          <div className="flex-1 min-h-0 relative rounded-xl overflow-hidden border border-slate-200 dark:border-[#373C43] shadow-xs bg-[#22262B]">
            <div
              ref={mapContainer}
              className={`w-full h-full ${activeTab === "CN" ? "cursor-crosshair" : ""}`}
            />

            {/* Overlays for PE: Top-Left Preview Pill & Top-Right Rotate/Reverse */}
            {activeTab === "PE" && (
              <>
                <div className="absolute top-3 left-3 bg-white/95 dark:bg-[#1E2228]/90 backdrop-blur-md px-3 py-1.5 rounded-xl border border-slate-200/90 dark:border-white/15 shadow-sm flex items-center space-x-2 text-xs font-semibold text-slate-700 dark:text-slate-200">
                  <div className="w-2 h-2 rounded-full bg-[#4C9FE8] animate-pulse shrink-0" />
                  <span className="truncate max-w-[220px] sm:max-w-none">
                    Preview: <strong className="text-slate-900 dark:text-white">{currentTemplate.name}</strong>
                  </span>
                </div>

                <div className="absolute top-3 right-3 flex items-center space-x-2">
                  <button
                    type="button"
                    onClick={() => setDirection((prev) => (prev === "LENGTHWISE" ? "CROSSWISE" : "LENGTHWISE"))}
                    className="bg-white/95 dark:bg-[#1E2228]/90 backdrop-blur-md hover:bg-[#4C9FE8]/10 text-[#4C9FE8] font-bold text-xs px-3 py-1.5 rounded-xl border border-[#4C9FE8]/40 shadow-sm active:scale-95 transition-all flex items-center space-x-1.5 cursor-pointer"
                    title={"Rotate sweep path direction 90\u00B0"}
                  >
                    <RxReload className="w-3.5 h-3.5" />
                    <span>Rotate 90&deg;</span>
                  </button>

                </div>
              </>
            )}

            {/* Overlays for CN */}
            {activeTab === "CN" && (
              <>
                <div className="absolute top-3 left-3 right-3 flex flex-wrap items-center gap-2">

                  {creatorPoints.length > 0 && (
                    <button
                      type="button"
                      onClick={() => setCreatorPoints((prev) => prev.slice(0, -1))}
                      className="bg-white/95 dark:bg-[#1E2228]/90 backdrop-blur-md hover:bg-slate-100 dark:hover:bg-white/10 text-slate-700 dark:text-slate-200 font-semibold text-xs px-2.5 py-1.5 rounded-xl border border-slate-200/90 dark:border-white/15 shadow-sm active:scale-95 transition-all cursor-pointer"
                      title="Undo last point"
                    >
                      Undo
                    </button>
                  )}

                  {creatorPoints.length > 0 && (
                    <button
                      type="button"
                      onClick={() => setCreatorPoints([])}
                      className="bg-white/95 dark:bg-[#1E2228]/90 backdrop-blur-md hover:bg-[#D51F32]/15 text-[#D51F32] font-semibold text-xs px-2.5 py-1.5 rounded-xl border border-[#D51F32]/30 shadow-sm active:scale-95 transition-all cursor-pointer"
                      title="Clear all points"
                    >
                      Clear
                    </button>
                  )}

                  <button
                    type="button"
                    onClick={() => setDirection((prev) => (prev === "LENGTHWISE" ? "CROSSWISE" : "LENGTHWISE"))}
                    className="bg-white/95 dark:bg-[#1E2228]/90 backdrop-blur-md hover:bg-[#4C9FE8]/10 text-[#4C9FE8] font-bold text-xs px-3 py-1.5 rounded-xl border border-[#4C9FE8]/40 shadow-sm active:scale-95 transition-all flex items-center space-x-1.5 cursor-pointer"
                    title={"Rotate sweep path direction 90\u00B0"}
                  >
                    <RxReload className="w-3.5 h-3.5" />
                    <span>Rotate 90&deg;</span>
                  </button>

                </div>

                {/* Path Legend */}
                <div className="absolute bottom-3 left-3 bg-white/95 dark:bg-[#1E2228]/90 backdrop-blur-md px-3 py-1.5 rounded-xl border border-slate-200/90 dark:border-white/15 text-[11px] font-medium text-slate-600 dark:text-slate-300 flex items-center space-x-4 shadow-sm">
                  <div className="flex items-center space-x-1.5">
                    <div className="w-3.5 h-0.5 border-t-2 border-dashed border-[#4C9FE8]" />
                    <span>Boundary</span>
                  </div>
                  <div className="flex items-center space-x-1.5">
                    <div className="w-3.5 h-0.5 border-t-2 border-dashed border-[#E5A12B]" />
                    <span>Scan Path ({stats.sweepsCount} sweeps)</span>
                  </div>
                </div>
              </>
            )}

            {/* Overlays for FR */}
            {activeTab === "FR" && (
              <div className="absolute top-3 left-3 flex items-center space-x-2">
                <div className="bg-white/95 dark:bg-[#1E2228]/90 backdrop-blur-md px-3.5 py-2 rounded-xl border border-slate-200/90 dark:border-white/15 shadow-sm flex items-center space-x-2.5 text-xs font-bold text-slate-700 dark:text-slate-200">
                  <span className="w-2.5 h-2.5 rounded-full bg-[#01B656] animate-pulse" />
                  <span>Free Run Scanning Mode - Full Airfield Free Roam</span>
                </div>
              </div>
            )}
          </div>

          {/* Bottom Control Bar in PE (Compact single-row matching reference) */}
          {activeTab === "PE" && (
            <div className="bg-white dark:bg-[#292D33] rounded-xl px-3.5 py-2.5 border border-slate-200 dark:border-[#373C43] shadow-xs flex flex-wrap items-center justify-between gap-4 sm:gap-6 shrink-0">
              {/* Left: Sliders & Telemetry */}
              <div className="flex flex-wrap items-center gap-4 sm:gap-6 lg:gap-8 xl:gap-10">
                {/* Inspection Speed */}
                <div className="flex flex-col space-y-1">
                  <div className="flex items-center justify-between gap-3">
                    <span className="text-[10px] font-bold text-slate-500 dark:text-[#8C939C] uppercase tracking-wider">
                      Inspection Speed
                    </span>
                    <span className="text-xs font-bold text-slate-900 dark:text-white font-mono">
                      {speed} km/h
                    </span>
                  </div>
                  <input
                    type="range"
                    min={SPEED_RANGE.min}
                    max={SPEED_RANGE.max}
                    value={speed}
                    onChange={(e) => setSpeed(Number(e.target.value))}
                    className="w-28 sm:w-32 lg:w-36 accent-[#4C9FE8] cursor-pointer"
                  />
                </div>

                {/* Swath Overlap */}
                <div className="flex flex-col space-y-1">
                  <div className="flex items-center justify-between gap-3">
                    <span className="text-[10px] font-bold text-slate-500 dark:text-[#8C939C] uppercase tracking-wider">
                      Swath Overlap
                    </span>
                    <span className="text-xs font-bold text-slate-900 dark:text-white font-mono">
                      {overlap}%
                    </span>
                  </div>
                  <input
                    type="range"
                    min={OVERLAP_RANGE.min}
                    max={OVERLAP_RANGE.max}
                    value={overlap}
                    onChange={(e) => setOverlap(Number(e.target.value))}
                    className="w-28 sm:w-32 lg:w-36 accent-[#4C9FE8] cursor-pointer"
                  />
                </div>

                {/* Telemetry Stats */}
                <div className="hidden xl:flex items-center gap-5 2xl:gap-7 pl-5 border-l border-slate-200 dark:border-[#373C43] text-xs">
                  <div>
                    <span className="text-slate-400 dark:text-[#8C939C] block text-[10px] uppercase font-bold">Area</span>
                    <span className="font-bold font-mono text-slate-800 dark:text-white">{stats.areaFormatted}</span>
                  </div>
                  <div>
                    <span className="text-slate-400 dark:text-[#8C939C] block text-[10px] uppercase font-bold">Distance</span>
                    <span className="font-bold font-mono text-slate-800 dark:text-white">{stats.distFormatted}</span>
                  </div>
                  <div>
                    <span className="text-slate-400 dark:text-[#8C939C] block text-[10px] uppercase font-bold">Est. Time</span>
                    <span className="font-bold font-mono text-slate-800 dark:text-white">{stats.durationFormatted}</span>
                  </div>
                </div>
              </div>

              {/* Right: Primary Launch Button */}
              <button
                type="button"
                onClick={() => handleLaunchMission()}
                disabled={apiLoading}
                className="ml-auto px-5 py-2.5 bg-[#4C9FE8] hover:bg-[#3B91DC] text-white font-bold text-xs sm:text-sm rounded-lg shadow active:scale-[0.98] transition-all flex items-center space-x-2 cursor-pointer disabled:opacity-50 shrink-0"
              >
                <RxPlay className="w-4 h-4" />
                <span>{apiLoading ? "Launching..." : "Launch Mission"}</span>
              </button>
            </div>
          )}
        </div>
        {/* ========================================================================= */}
        {/* COLUMN 3 (RIGHT): CREATOR PARAMETERS (When in CN mode)                    */}
        {/* ========================================================================= */}
        {activeTab === "CN" && (
          <div className="w-full md:w-[320px] lg:w-[344px] max-h-[45%] md:max-h-none bg-white dark:bg-[#292D33] border-t md:border-t-0 md:border-l border-slate-200 dark:border-[#373C43] flex flex-col overflow-hidden shrink-0">
            {/* Scrollable Body */}
            <div className="flex-1 overflow-y-auto px-3.5 py-3 space-y-3 [scrollbar-width:thin] [scrollbar-color:rgba(148,163,184,0.35)_transparent] [&::-webkit-scrollbar]:w-1.5 [&::-webkit-scrollbar-thumb]:rounded-full [&::-webkit-scrollbar-thumb]:bg-slate-300/70 dark:[&::-webkit-scrollbar-thumb]:bg-slate-600/60">

              {/* Template Name */}
              <div className="space-y-1.5">
                <label className="block text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8C939C]">
                  Template Name
                </label>
                <input
                  type="text"
                  value={creatorName}
                  onChange={(e) => setCreatorName(e.target.value)}
                  placeholder="e.g. Runway 09 East Extension"
                  className="w-full px-3 py-2 text-xs font-medium bg-slate-50 dark:bg-[#22262B] border border-slate-200 dark:border-[#373C43] text-slate-900 dark:text-slate-100 rounded-xl focus:border-[#4C9FE8] focus:bg-white dark:focus:bg-[#1E2228] focus:outline-none transition-colors"
                />
              </div>

              {/* Boundary Vertices */}
              <div className="p-3 bg-slate-50/90 dark:bg-[#22262B] border border-slate-200/80 dark:border-[#373C43] rounded-xl space-y-2.5">
                <div className="flex items-center justify-between">
                  <span className="text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8C939C]">
                    Polygon Vertices ({creatorPoints.length})
                  </span>
                  <span
                    className={`inline-flex items-center gap-1 text-[10px] px-2 py-0.5 rounded-full font-semibold ${
                      creatorPoints.length >= 3
                        ? "bg-[#01B656]/12 text-[#01B656] border border-[#01B656]/25"
                        : "bg-[#E5A12B]/12 text-[#E5A12B] border border-[#E5A12B]/25"
                    }`}
                  >
                    {creatorPoints.length >= 3 ? "Valid Polygon" : "Needs 3+ points"}
                  </span>
                </div>

                <div data-vertex-list className="space-y-1.5 text-[11px] font-mono max-h-40 overflow-y-auto [scrollbar-width:none] [-ms-overflow-style:none] [&::-webkit-scrollbar]:hidden">
                  {creatorPoints.length === 0 ? (
                    <p className="text-slate-400 dark:text-[#8C939C] font-sans text-[11px] italic py-3 text-center bg-white/60 dark:bg-[#1E2228]/60 rounded-lg border border-dashed border-slate-200 dark:border-[#373C43]">
                      Click the map or enter lat/lon below to add vertices.
                    </p>
                  ) : (
                    creatorPoints.map((p, idx) => {
                      const isPrimary = idx === primaryWaypointIdx;
                      return (
                        <div
                          key={idx}
                          data-vertex-idx={idx}
                          style={
                            dragIdx === idx
                              ? {
                                  transform: `translateY(${dragOffset}px) scale(1.03)`,
                                  zIndex: 20,
                                  position: "relative",
                                }
                              : undefined
                          }
                          className={`group flex items-center py-1.5 px-2 rounded-lg border gap-2 ${
                            dragIdx === idx
                              ? "shadow-xl ring-1 ring-[#4C9FE8]/60 bg-white dark:bg-[#272C33] "
                              : "transition-all "
                          }${
                            isPrimary
                              ? "bg-[#4C9FE8]/[0.07] dark:bg-[#4C9FE8]/[0.12] border-[#4C9FE8]/40 border-l-[3px] border-l-[#4C9FE8]"
                              : "bg-white dark:bg-[#1E2228] border-slate-200/70 dark:border-[#373C43]/80 hover:border-slate-300 dark:hover:border-slate-600"
                          }`}
                        >
                          <span
                            className={`px-1.5 py-0.5 rounded text-[10px] font-bold shrink-0 ${
                              isPrimary
                                ? "bg-[#4C9FE8] text-white"
                                : "bg-[#4C9FE8]/12 text-[#4C9FE8]"
                            }`}
                          >
                            V{vertexLabel(p, idx)}
                          </span>
                          <span className="ml-auto text-slate-700 dark:text-slate-200 tabular-nums text-[11px]">
                            {p.lat.toFixed(5)}, {p.lon.toFixed(5)}
                          </span>
                          {creatorPoints.length > 1 && (
                            <span
                              role="button"
                              aria-label={`Drag to reorder V${vertexLabel(p, idx)}`}
                              title="Hold and drag to reorder"
                              onClick={(e) => e.stopPropagation()}
                              onPointerDown={(e) => {
                                e.stopPropagation();
                                e.currentTarget.setPointerCapture(e.pointerId);
                                dragStartYRef.current = e.clientY;
                                setDragOffset(0);
                                setDragIdx(idx);
                              }}
                              onPointerMove={handleVertexDragMove}
                              onPointerUp={() => {
                                setDragIdx(null);
                                setDragOffset(0);
                              }}
                              onPointerCancel={() => {
                                setDragIdx(null);
                                setDragOffset(0);
                              }}
                              style={{ touchAction: "none" }}
                              className={`shrink-0 p-0.5 rounded text-slate-400 dark:text-slate-500 hover:text-[#4C9FE8] ${
                                dragIdx === idx ? "cursor-grabbing text-[#4C9FE8]" : "cursor-grab"
                              }`}
                            >
                              <GripVertical className="w-3.5 h-3.5" />
                            </span>
                          )}
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              setCreatorPoints((prev) => prev.filter((_, i) => i !== idx));
                            }}
                            className="text-slate-300 dark:text-slate-600 group-hover:text-slate-400 hover:!text-[#D51F32] p-0.5 rounded font-sans cursor-pointer transition-colors"
                            title={`Remove V${vertexLabel(p, idx)}`}
                          >
                            <RxCross2 className="w-3.5 h-3.5" />
                          </button>
                        </div>
                      );
                    })
                  )}
                </div>

                {/* Manual Lat / Lon Add Row */}
                <div className="flex items-center gap-1.5 pt-0.5">
                  <div className="flex-1 min-w-0 grid grid-cols-2 bg-white dark:bg-[#1E2228] border border-slate-200 dark:border-[#373C43] rounded-lg overflow-hidden focus-within:border-[#4C9FE8] transition-colors">
                    <input
                      type="text"
                      inputMode="decimal"
                      value={manualLat}
                      onChange={(e) => setManualLat(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") {
                          e.preventDefault();
                          handleAddManualPoint();
                        }
                      }}
                      placeholder="Lat"
                      aria-label="Manual latitude"
                      className="w-full min-w-0 px-2.5 py-1.5 text-[11px] font-mono bg-transparent text-slate-800 dark:text-white placeholder:text-slate-400 focus:outline-none border-r border-slate-200 dark:border-[#373C43]"
                    />
                    <input
                      type="text"
                      inputMode="decimal"
                      value={manualLon}
                      onChange={(e) => setManualLon(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") {
                          e.preventDefault();
                          handleAddManualPoint();
                        }
                      }}
                      placeholder="Lon"
                      aria-label="Manual longitude"
                      className="w-full min-w-0 px-2.5 py-1.5 text-[11px] font-mono bg-transparent text-slate-800 dark:text-white placeholder:text-slate-400 focus:outline-none"
                    />
                  </div>
                  <button
                    type="button"
                    onClick={handleAddManualPoint}
                    className="px-3 py-1.5 bg-[#4C9FE8] hover:bg-[#3B91DC] active:scale-95 text-white text-[11px] font-semibold rounded-lg shrink-0 cursor-pointer transition-all shadow-xs"
                  >
                    + Add
                  </button>
                </div>
              </div>

              {/* Primary Waypoint Box */}
              <div className="p-3 bg-slate-50/80 dark:bg-[#22262B] border border-slate-200/80 dark:border-[#373C43] rounded-xl space-y-1.5">
                <label className="block text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8C939C]">
                  Primary Waypoint
                </label>
                <div className="relative w-full">
                  <select
                    value={creatorPoints.length > 0 ? primaryWaypointIdx : ""}
                    onChange={(e) => setPrimaryWaypointIdx(Number(e.target.value))}
                    disabled={creatorPoints.length === 0}
                    className="w-full appearance-none pl-3 pr-8 py-1.5 text-[11px] font-semibold font-mono bg-white dark:bg-[#1E2228] border border-slate-200 dark:border-[#373C43] text-slate-800 dark:text-slate-100 rounded-lg focus:border-[#4C9FE8] focus:outline-none disabled:opacity-50 cursor-pointer transition-colors"
                  >
                    {creatorPoints.length === 0 ? (
                      <option value="">No vertices added yet</option>
                    ) : (
                      creatorPoints.map((p, idx) => (
                        <option key={idx} value={idx}>
                          V{vertexLabel(p, idx)} ({p.lat.toFixed(5)}, {p.lon.toFixed(5)})
                        </option>
                      ))
                    )}
                  </select>
                  <RxChevronDown className="pointer-events-none w-3.5 h-3.5 absolute right-2.5 top-1/2 -translate-y-1/2 text-slate-400 dark:text-slate-500" />
                </div>
              </div>

              <div className="p-3 bg-slate-50/80 dark:bg-[#22262B] border border-slate-200/80 dark:border-[#373C43] rounded-xl space-y-3">
                {/* Passes */}
                <div className="space-y-1.5">
                  <div className="flex justify-between items-center text-xs">
                    <span className="font-medium text-slate-700 dark:text-slate-200">Pass Count</span>
                    <span className="font-mono text-[#4C9FE8] font-semibold">{pass}x</span>
                  </div>
                  <div className="grid grid-cols-3 gap-1 p-1 rounded-lg bg-slate-200/70 dark:bg-[#1B1F24]">
                    {[1, 2, 3].map((p) => (
                      <button
                        key={p}
                        type="button"
                        onClick={() => setPass(p)}
                        className={`py-1 text-xs font-semibold rounded-md transition-all cursor-pointer ${
                          pass === p
                            ? "bg-[#4C9FE8] text-white shadow-xs"
                            : "text-slate-600 dark:text-slate-300 hover:text-slate-900 dark:hover:text-white"
                        }`}
                      >
                        {p}x
                      </button>
                    ))}
                  </div>
                </div>

                {/* Sweep Path Orientation */}
                <div className="space-y-1.5">
                  <span className="block text-xs font-medium text-slate-700 dark:text-slate-200">
                    Sweep Path Orientation
                  </span>
                  <div className="grid grid-cols-2 gap-1 p-1 rounded-lg bg-slate-200/70 dark:bg-[#1B1F24]">
                    <button
                      type="button"
                      onClick={() => setDirection("LENGTHWISE")}
                      className={`py-1.5 px-2 text-xs font-semibold rounded-md transition-all cursor-pointer ${
                        direction === "LENGTHWISE"
                          ? "bg-[#4C9FE8] text-white shadow-xs"
                          : "text-slate-600 dark:text-slate-300 hover:text-slate-900 dark:hover:text-white"
                      }`}
                    >
                      Lengthwise
                    </button>
                    <button
                      type="button"
                      onClick={() => setDirection("CROSSWISE")}
                      className={`py-1.5 px-2 text-xs font-semibold rounded-md transition-all cursor-pointer ${
                        direction === "CROSSWISE"
                          ? "bg-[#4C9FE8] text-white shadow-xs"
                          : "text-slate-600 dark:text-slate-300 hover:text-slate-900 dark:hover:text-white"
                      }`}
                    >
                      Crosswise
                    </button>
                  </div>
                </div>
              </div>

              {/* Calculated Metrics Card */}
              <div className="p-3 bg-slate-50/80 dark:bg-[#22262B] border border-slate-200/80 dark:border-[#373C43] rounded-xl space-y-2">
                <span className="block text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8C939C]">
                  Sweep Telemetry
                </span>
                <div className="grid grid-cols-2 gap-2 text-xs">
                  <div className="px-2.5 py-1.5 rounded-lg bg-white dark:bg-[#1E2228] border border-slate-200/70 dark:border-[#373C43]">
                    <span className="text-slate-400 dark:text-[#8C939C] block text-[10px]">Total Area</span>
                    <span className="font-semibold font-mono text-slate-800 dark:text-white">{stats.areaFormatted}</span>
                  </div>
                  <div className="px-2.5 py-1.5 rounded-lg bg-white dark:bg-[#1E2228] border border-slate-200/70 dark:border-[#373C43]">
                    <span className="text-slate-400 dark:text-[#8C939C] block text-[10px]">Path Length</span>
                    <span className="font-semibold font-mono text-slate-800 dark:text-white">{stats.distFormatted}</span>
                  </div>
                  <div className="px-2.5 py-1.5 rounded-lg bg-white dark:bg-[#1E2228] border border-slate-200/70 dark:border-[#373C43]">
                    <span className="text-slate-400 dark:text-[#8C939C] block text-[10px]">Sweeps</span>
                    <span className="font-semibold font-mono text-slate-800 dark:text-white">{stats.sweepsCount}</span>
                  </div>
                  <div className="px-2.5 py-1.5 rounded-lg bg-white dark:bg-[#1E2228] border border-slate-200/70 dark:border-[#373C43]">
                    <span className="text-slate-400 dark:text-[#8C939C] block text-[10px]">Est. Time</span>
                    <span className="font-semibold font-mono text-slate-800 dark:text-white">{stats.durationFormatted}</span>
                  </div>
                </div>
              </div>

              {/* Advanced Settings (collapsed by default) */}
              <div className="bg-slate-50/80 dark:bg-[#22262B] border border-slate-200/80 dark:border-[#373C43] rounded-xl overflow-hidden">
                <button
                  type="button"
                  onClick={() => setShowAdvanced((prev) => !prev)}
                  aria-expanded={showAdvanced}
                  className="w-full flex items-center justify-between px-3 py-2.5 text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8C939C] hover:text-slate-800 dark:hover:text-white transition-colors cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-[#388AEB]/50"
                >
                  <span>Advanced Settings</span>
                  <RxChevronDown
                    className={`w-3.5 h-3.5 transition-transform duration-200 ${showAdvanced ? "rotate-180" : ""}`}
                  />
                </button>

                {showAdvanced && (
                  <div className="px-3 pb-3 pt-3 space-y-3 border-t border-slate-200/80 dark:border-[#373C43]">
                {/* Speed */}
                <div className="space-y-1">
                  <div className="flex justify-between items-center text-xs">
                    <span className="font-medium text-slate-700 dark:text-slate-200">Inspection Speed</span>
                    <span className="font-mono text-[#4C9FE8] font-semibold">{speed} km/h</span>
                  </div>
                  <input
                    type="range"
                    min={SPEED_RANGE.min}
                    max={SPEED_RANGE.max}
                    value={speed}
                    onChange={(e) => setSpeed(Number(e.target.value))}
                    className="w-full accent-[#4C9FE8] cursor-pointer"
                  />
                  <div className="flex justify-between text-[10px] text-slate-400 dark:text-[#8C939C]">
                    <span>{SPEED_RANGE.min} km/h</span>
                    <span>{SPEED_RANGE.max} km/h</span>
                  </div>
                </div>

                {/* Overlap */}
                <div className="space-y-1">
                  <div className="flex justify-between items-center text-xs">
                    <span className="font-medium text-slate-700 dark:text-slate-200">Swath Overlap</span>
                    <span className="font-mono text-[#4C9FE8] font-semibold">{overlap}%</span>
                  </div>
                  <input
                    type="range"
                    min={OVERLAP_RANGE.min}
                    max={OVERLAP_RANGE.max}
                    value={overlap}
                    onChange={(e) => setOverlap(Number(e.target.value))}
                    className="w-full accent-[#4C9FE8] cursor-pointer"
                  />
                  <div className="flex justify-between text-[10px] text-slate-400 dark:text-[#8C939C]">
                    <span>{OVERLAP_RANGE.min}% (Wide)</span>
                    <span>{OVERLAP_RANGE.max}% (Dense)</span>
                  </div>
                </div>
                  </div>
                )}
              </div>
            </div>

            {/* Pinned Save Footer */}
            <div className="px-3.5 py-3 border-t border-slate-200/80 dark:border-[#373C43] bg-white dark:bg-[#292D33] shrink-0">
              <button
                type="button"
                onClick={handleSaveTemplate}
                disabled={creatorPoints.length < 3}
                className="w-full py-2.5 px-4 bg-[#4C9FE8] hover:bg-[#3B91DC] text-white font-bold text-xs sm:text-sm rounded-lg shadow active:scale-[0.98] transition-all flex items-center justify-center space-x-2 disabled:opacity-50 cursor-pointer"
              >
                <RxBookmark className="w-4 h-4" />
                <span>Save Template</span>
              </button>
            </div>
          </div>
        )}
        {/* ========================================================================= */}
        {/* COLUMN 3 (RIGHT): FREE RUN PARAMETERS (When in FR mode)                   */}
        {/* ========================================================================= */}
        {activeTab === "FR" && (
          <div className="w-full md:w-[320px] lg:w-[340px] max-h-[45%] md:max-h-none bg-white dark:bg-[#292D33] border-t md:border-t-0 md:border-l border-slate-200 dark:border-[#373C43] p-3 sm:p-4 flex flex-col gap-2.5 sm:gap-3 overflow-y-auto shrink-0">
            <div className="flex items-center space-x-3 pb-2.5 border-b border-slate-200 dark:border-[#373C43] shrink-0">
              <div className="w-9 h-9 rounded-lg bg-[#01B656]/15 text-[#01B656] border border-[#01B656]/30 flex items-center justify-center shrink-0">
                <RxPlay className="w-4 h-4" />
              </div>
              <div>
                <h2 className="text-sm sm:text-base font-bold text-slate-900 dark:text-white tracking-tight leading-tight">Free Run Scanning</h2>
                <p className="text-[11px] text-slate-500 dark:text-[#8C939C] mt-0.5 leading-tight">
                  Manual inspection drive with live AI detection
                </p>
              </div>
            </div>

            <div className="p-2.5 sm:p-3 bg-[#01B656]/10 border border-[#01B656]/30 rounded-xl space-y-1.5 shrink-0">
              <span className="text-[11px] font-bold text-[#01B656] uppercase tracking-wide block">
                Autonomous Scanning Telemetry
              </span>
              <ul className="text-[11px] sm:text-xs text-slate-700 dark:text-slate-200 space-y-1 leading-snug list-disc list-inside">
                <li>Continuous 26-camera vision stream and neural FOD detection</li>
                <li>Real-time vehicle RTK centimeter positioning &amp; trail logging</li>
                <li>Unrestricted drive boundary for ad-hoc tarmac inspections</li>
                <li>Instant alert broadcasts on hazard identification</li>
              </ul>
            </div>

            {/* Speed Control */}
            <div className="space-y-1 shrink-0">
              <div className="flex justify-between items-center text-xs font-bold text-slate-700 dark:text-slate-200">
                <span>Target Inspection Speed</span>
                <span className="text-[#01B656] font-mono text-sm">{freeRunSpeed} km/h</span>
              </div>
              <input
                type="range"
                min={SPEED_RANGE.min}
                max={SPEED_RANGE.max}
                value={freeRunSpeed}
                onChange={(e) => setFreeRunSpeed(Number(e.target.value))}
                className="w-full accent-[#01B656] cursor-pointer"
              />
              <div className="flex justify-between text-[10px] text-slate-400 dark:text-[#8C939C]">
                <span>5 km/h (Precision sweep)</span>
                <span>45 km/h (Rapid transit)</span>
              </div>
            </div>

            <div className="mt-auto pt-1 shrink-0">
              <button
                type="button"
                onClick={() => handleLaunchMission({ isFreeRun: true })}
                disabled={apiLoading}
                className="w-full py-2.5 px-4 bg-[#01B656] hover:bg-[#009E48] text-white font-bold text-xs sm:text-sm rounded-lg shadow active:scale-[0.98] transition-all flex items-center justify-center space-x-2 disabled:opacity-50 cursor-pointer"
              >
                <RxPlay className="w-4 h-4" />
                <span>{apiLoading ? "Starting Vehicle..." : "Launch Free Run Mission"}</span>
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
};

export default MissionTemplate;