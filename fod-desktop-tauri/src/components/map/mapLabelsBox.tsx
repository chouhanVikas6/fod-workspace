import React from "react";
import {
  MapLayerVisibility,
  toggle_mapVisibility,
} from "@/store/slices/mapReducer-slice";
import { useSelector, useDispatch } from "react-redux";
import Selected from "@/assets/images/svg/map/selected.svg";
import { RootState } from "@/store";
import Image from "next/image";

function Tickbox({ color = "bg-[#4C9FE8]" }) {
  return (
    <div
      className={`w-4 h-4 shrink-0 ${color} flex items-center justify-center overflow-hidden rounded-[4px]`}
    >
      <Image src={Selected} alt="" width={11} height={11} />
    </div>
  );
}

const DEFAULT_VISIBILITY: MapLayerVisibility = {
  showCollectors: true,
  showOtherCollectors: true,
  showVehicle: true,
  showCoverage: true,
  showLabels: true,
};

const LABEL_OPTIONS: Array<{
  key: keyof MapLayerVisibility;
  label: string;
  boxColor: string;
  textColor: string;
}> = [
  {
    key: "showCollectors",
    label: "My Location",
    boxColor: "bg-[#017ED7]",
    textColor: "text-[#017ED7]",
  },
  {
    key: "showOtherCollectors",
    label: "Other Collectors",
    boxColor: "bg-[#38BDF8]",
    textColor: "text-[#0284C7] dark:text-[#7DD3FC]",
  },
  {
    key: "showVehicle",
    label: "Vehicle",
    boxColor: "bg-[#10B981]",
    textColor: "text-[#10B981]",
  },
  {
    key: "showCoverage",
    label: "Scanned Area",
    boxColor: "bg-[#059669]",
    textColor: "text-[#059669]",
  },
  {
    key: "showLabels",
    label: "Marker Labels",
    boxColor: "bg-[#6366F1]",
    textColor: "text-[#6366F1]",
  },
];

export default function MapLabelsBox() {
  const dispatch = useDispatch();
  const mapVisibility =
    useSelector((state: RootState) => state.MapReducer?.mapVisibility) ??
    DEFAULT_VISIBILITY;
  const collectors = useSelector(
    (state: RootState) => state.SystemHealth?.collectors ?? []
  );
  const selfCollectorId = useSelector(
    (state: RootState) => state.SystemHealth?.selfCollectorId ?? ""
  );
  const otherCollectorsCount = collectors.filter(
    (c) =>
      c &&
      c.collectorId &&
      c.collectorId !== selfCollectorId &&
      typeof c.lat === "number" &&
      typeof c.lon === "number" &&
      Number.isFinite(c.lat) &&
      Number.isFinite(c.lon) &&
      (c.lat !== 0 || c.lon !== 0)
  ).length;

  return (
    <div className="absolute bottom-full right-0 mb-2.5 z-50">
      <div className="w-[208px] rounded-xl bg-white/95 dark:bg-[#1E2228]/95 backdrop-blur-md border border-slate-200/90 dark:border-white/15 shadow-xl p-1.5 flex flex-col gap-0.5">
        <div className="px-2.5 py-1 text-[10px] font-bold uppercase tracking-wider text-slate-400 dark:text-slate-500 border-b border-slate-200/70 dark:border-white/10 mb-0.5">
          Map Labels &amp; Layers
        </div>
        {LABEL_OPTIONS.map((opt) => {
          const isSelected = mapVisibility[opt.key] ?? true;
          return (
            <button
              key={opt.key}
              type="button"
              onClick={() => dispatch(toggle_mapVisibility(opt.key))}
              className="w-full flex items-center justify-between gap-2 px-2.5 py-2 rounded-lg text-xs font-semibold tracking-normal whitespace-nowrap hover:bg-slate-100/80 dark:hover:bg-white/10 transition-colors cursor-pointer text-left"
            >
              <span className="flex items-center gap-2.5 min-w-0">
                {isSelected ? (
                  <Tickbox color={opt.boxColor} />
                ) : (
                  <div className="w-4 h-4 shrink-0 border border-slate-300 dark:border-white/25 rounded-[4px]" />
                )}
                <span
                  className={`text-xs font-semibold leading-none ${
                    isSelected
                      ? opt.textColor
                      : "text-slate-500 dark:text-slate-400"
                  }`}
                >
                  {opt.label}
                </span>
              </span>
              {opt.key === "showOtherCollectors" && (
                <span className="px-1.5 py-0.5 rounded-full text-[10px] font-mono font-semibold bg-sky-500/15 text-sky-600 dark:text-sky-300">
                  {otherCollectorsCount}
                </span>
              )}
            </button>
          );
        })}
      </div>
    </div>
  );
}
