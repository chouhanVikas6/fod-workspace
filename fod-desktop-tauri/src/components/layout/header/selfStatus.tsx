import React, { useEffect, useState } from "react";
import { useSelector } from "react-redux";
import { RootState } from "@/store";
import axiosClient from "@/utils/axios";
import { Auth } from "@/utils/auth";
import { normalizeRole } from "@/utils/roles";

const hasLink = (list: any, prefix: string) =>
  Array.isArray(list) &&
  list.some((c: any) => String(c?.type || "").toLowerCase().startsWith(prefix));

const iconProps = {
  className: "w-[18px] h-[18px] shrink-0",
  viewBox: "0 0 24 24",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 2.2,
  strokeLinecap: "round" as const,
  strokeLinejoin: "round" as const,
};

const SignalIcon = () => (
  <svg className="w-[18px] h-[18px] shrink-0" viewBox="0 0 20 20" fill="currentColor">
    <rect x="2" y="13" width="2.5" height="4" rx="0.5" />
    <rect x="6.5" y="10" width="2.5" height="7" rx="0.5" />
    <rect x="11" y="6" width="2.5" height="11" rx="0.5" />
    <rect x="15.5" y="2" width="2.5" height="15" rx="0.5" />
  </svg>
);

const TabletIcon = () => (
  <svg {...iconProps}>
    <rect x="4" y="2" width="16" height="20" rx="3" />
    <line x1="12" y1="18" x2="12" y2="18.01" strokeWidth="2.5" />
  </svg>
);

const CarIcon = () => (
  <svg {...iconProps}>
    <path d="M19 17h2c.6 0 1-.4 1-1v-3c0-.9-.7-1.7-1.5-1.9C18.7 10.6 16 10 16 10s-1.3-1.4-2.2-2.3c-.5-.4-1.1-.7-1.8-.7H5c-.6 0-1.1.4-1.4.9l-1.4 2.9C2.1 11 2 11.5 2 12v4c0 .6.4 1 1 1h2" />
    <circle cx="7" cy="17" r="2" />
    <circle cx="17" cy="17" r="2" />
  </svg>
);

const StatusItem = ({
  label,
  icon,
  ok,
  text,
  mono,
}: {
  label: string;
  icon: React.ReactNode;
  ok: boolean;
  text: string;
  mono?: boolean;
}) => (
  <div
    className="group relative flex items-center gap-2.5 px-3 lg:px-6 whitespace-nowrap cursor-default"
    tabIndex={0}
    aria-label={`${label}: ${text}`}
  >
    <span className={ok ? "text-[#01B656]" : "text-[#EF4444]"}>{icon}</span>
    <span className="text-[10px] lg:text-[11px] font-bold uppercase tracking-wider text-slate-700 dark:text-slate-200">
      {label}
    </span>

    {/* Status shown on hover / keyboard focus */}
    <div
      role="tooltip"
      className="pointer-events-none absolute right-0 top-full mt-2 z-[100] opacity-0 translate-y-1 transition duration-150 group-hover:opacity-100 group-hover:translate-y-0 group-focus-visible:opacity-100 group-focus-visible:translate-y-0 rounded-lg border border-slate-200 dark:border-[#373C43] bg-white dark:bg-[#292D33] px-3 py-2 shadow-xl text-xs"
    >
      <div className="flex items-center gap-2">
        <span
          className={`h-2 w-2 shrink-0 rounded-full ${
            ok ? "bg-emerald-500 dark:bg-[#01B656]" : "bg-rose-500"
          }`}
        />
        <span
          className={`font-semibold ${
            ok ? "text-slate-800 dark:text-white" : "text-rose-600 dark:text-rose-400"
          } ${mono ? "font-mono tabular-nums" : ""}`}
        >
          {text}
        </span>
      </div>
    </div>
  </div>
);

const Divider = () => (
  <div className="h-4 w-px shrink-0 bg-slate-300 dark:bg-[#4A5059]" />
);

const SelfStatus = () => {
  const { latency, availableCommunication, RtkData } = useSelector(
    (state: RootState) => state.SystemHealth
  );
  const atcHealth = useSelector((state: RootState) => state.BiteState.atcData);
  const [atcPolled, setAtcPolled] = useState(false);
  const [role, setRole] = useState<string>(() =>
    normalizeRole(Auth.getCurrentUser()?.role)
  );
  const isCollector = role === "COLLECTOR";

  useEffect(() => {
    let mounted = true;
    Auth.fetchCurrentUser()
      .then((u) => {
        if (mounted && u?.role) setRole(normalizeRole(u.role));
      })
      .catch(() => {});
    return () => {
      mounted = false;
    };
  }, []);

  useEffect(() => {
    let alive = true;
    const check = () => {
      axiosClient({ method: "GET", url: "/api/health/atc-status" })
        .then((res) => alive && setAtcPolled(Boolean(res?.data?.connected)))
        .catch(() => alive && setAtcPolled(false));
    };
    check();
    const id = setInterval(check, 3000);
    return () => {
      alive = false;
      clearInterval(id);
    };
  }, []);

  const atcOk = Boolean(
    atcPolled || atcHealth?.connected || hasLink(availableCommunication, "atc")
  );
  const vehicleOk = Boolean(
    latency?.connected || hasLink(availableCommunication, "car")
  );

  const gps = (RtkData?.data as any) || {};
  const hasCoords =
    typeof gps.lat === "number" &&
    typeof gps.lon === "number" &&
    Number.isFinite(gps.lat) &&
    Number.isFinite(gps.lon);

  return (
    <div className="flex items-center justify-end h-full min-w-0 select-none">
      {/* Collector sees only the Tablet status */}
      {!isCollector && (
        <>
      <StatusItem
        label="ATC"
        icon={<SignalIcon />}
        ok={atcOk}
        text={atcOk ? "Connected" : "Not connected"}
      />
          <Divider />
        </>
      )}
      <StatusItem
        label="Tablet"
        icon={<TabletIcon />}
        ok={hasCoords}
        mono={hasCoords}
        text={
          hasCoords
            ? `${gps.lat.toFixed(6)}, ${gps.lon.toFixed(6)}`
            : "No GPS fix"
        }
      />
      {!isCollector && (
        <>
          <Divider />
      <StatusItem
        label="Vehicle"
        icon={<CarIcon />}
        ok={vehicleOk}
        text={vehicleOk ? "Connected" : "Not connected"}
      />
        </>
      )}
    </div>
  );
};

export default SelfStatus;
