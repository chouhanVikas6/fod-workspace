import React, { useState } from "react";
import { useSelector } from "react-redux";

import { RootState } from "@/store";
import FodPanel from "@/components/fodPanel/fodPanel";
import { useWaypointProgress } from "@/hooks/useWaypointProgress";
import { formatWaypointDistance } from "@/utils/waypointProgress";
import { Auth, getUserDisplayName } from "@/utils/auth";
import MissionCoveragePanel from "@/components/mission/MissionCoveragePanel";

type MobileTab = "fod" | "mission" | "alerts";

const HomeDashboard = () => {
  const [activeTab, setActiveTab] = useState<MobileTab>("fod");

  const isDark = useSelector(
    (state: RootState) => state.theme.theme === "dark"
  );

  const missionNumber = useSelector(
    (state: RootState) => state.MissionState?.missionNumber
  );
  const missionDisplayId = useSelector(
    (state: RootState) => state.MissionState?.displayId
  );
  const operationalAlerts = useSelector(
    (state: RootState) => state.MissionState?.operationalAlerts || []
  );
  const missionLabel = missionDisplayId ? `#${missionDisplayId}` : missionNumber || "—";
  const currentUser = Auth.getCurrentUser();
  const currentUsername =
    currentUser?.userName ||
    currentUser?.username ||
    getUserDisplayName(currentUser) ||
    "Operator";

  // Nearest waypoint progress based on live vehicle location
  const waypointStatus = useWaypointProgress();
  const waypointDistanceLabel = formatWaypointDistance(
    waypointStatus.distanceMeters
  );

  // Live FOD data from Redux
  const fods = useSelector((state: RootState) => state.FodReducer.fods);

  // Live FOD counters
  const fodDetected = fods.length;

  const fodLeft = fods.filter((fod) => fod.groupStatus === "NEW").length;

  const fodFound = fods.filter((fod) => fod.groupStatus === "ACCEPTED").length;

  const fodRejected = fods.filter(
    (fod) => fod.groupStatus === "REJECTED"
  ).length;

  const fodCleared = fods.filter((fod) => fod.groupStatus === "CLEARED").length;

  // Theme styles
  const panelBg = isDark ? "bg-[#292D33]" : "bg-white";
  const headerBg = isDark ? "bg-[#353A42]" : "bg-[#F0F1F3]";
  const cardBg = isDark ? "bg-[#22262B]" : "bg-[#F7F8F9]";

  const borderColor = isDark ? "border-[#454B53]" : "border-[#E1E3E6]";

  const primaryText = isDark ? "text-[#D9DDE2]" : "text-[#252A31]";

  const secondaryText = isDark ? "text-[#A8B0BA]" : "text-[#737B85]";

  const Stat = ({
    label,
    value,
    color,
  }: {
    label: string;
    value: string | number;
    color?: string;
  }) => (
    <div className="flex items-center justify-between gap-3 py-2.5">
      <p className={`text-xs font-medium ${secondaryText}`}>{label}</p>
      <p className={`text-lg font-bold leading-none tabular-nums ${color || primaryText}`}>
        {value}
      </p>
    </div>
  );

  return (
    <div
      className={`flex flex-col h-full w-full min-h-0 min-w-0 overflow-hidden p-2.5 sm:p-3 ${primaryText}`}
    >
      {/* MOBILE / GETAC TABLET (< 1400px): Top Summary & Segmented Tab Navigation */}
      <div className="mb-2.5 flex flex-col gap-2 shrink-0 min-[1400px]:hidden">
        {/* Compact Live Status Strip */}
        <div
          className={`flex flex-wrap items-center justify-between gap-2 rounded-lg border px-3 py-2 ${panelBg} ${borderColor}`}
        >
          <div className="flex items-center gap-2">
            <span className={`text-[11px] uppercase font-medium ${secondaryText}`}>
              Mission:
            </span>
            <span className="text-xs font-bold tabular-nums" title={missionNumber ? `ID: ${missionNumber}` : undefined}>
              {missionLabel}
            </span>
          </div>

          <div className="flex items-center gap-3 text-xs tabular-nums">
            <div className="flex items-center gap-1">
              <span className="h-2 w-2 rounded-full bg-[#E5A12B]" />
              <span className={secondaryText}>Detected:</span>
              <span className="font-semibold text-[#E5A12B]">{fodDetected}</span>
            </div>
            <div className="flex items-center gap-1">
              <span className="h-2 w-2 rounded-full bg-[#4C9FE8]" />
              <span className={secondaryText}>Left:</span>
              <span className="font-semibold text-[#4C9FE8]">{fodLeft}</span>
            </div>
            <div className="flex items-center gap-1">
              <span className="h-2 w-2 rounded-full bg-[#00B957]" />
              <span className={secondaryText}>Cleared:</span>
              <span className="font-semibold text-[#00B957]">{fodCleared}</span>
            </div>
          </div>
        </div>

        {/* Clickable Segmented Tabs */}
        <div
          className={`grid grid-cols-3 gap-1 rounded-lg border p-1 ${
            isDark ? "bg-[#1E2227] border-[#454B53]" : "bg-[#EBEDF0] border-[#E1E3E6]"
          }`}
        >
          <button
            type="button"
            onClick={() => setActiveTab("fod")}
            className={`flex items-center justify-center gap-1.5 rounded-md py-2 px-2 text-xs font-semibold transition-all cursor-pointer ${
              activeTab === "fod"
                ? `${panelBg} ${primaryText} shadow-sm`
                : `${secondaryText} hover:${primaryText}`
            }`}
          >
            <span>FOD Overview</span>
            {fodLeft > 0 && (
              <span className="rounded-full bg-[#4C9FE8]/20 px-1.5 py-0.2 text-[10px] font-bold text-[#4C9FE8]">
                {fodLeft}
              </span>
            )}
          </button>

          <button
            type="button"
            onClick={() => setActiveTab("mission")}
            className={`flex items-center justify-center gap-1.5 rounded-md py-2 px-2 text-xs font-semibold transition-all cursor-pointer ${
              activeTab === "mission"
                ? `${panelBg} ${primaryText} shadow-sm`
                : `${secondaryText} hover:${primaryText}`
            }`}
          >
            <span>Mission Control</span>
          </button>

          <button
            type="button"
            onClick={() => setActiveTab("alerts")}
            className={`flex items-center justify-center gap-1.5 rounded-md py-2 px-2 text-xs font-semibold transition-all cursor-pointer ${
              activeTab === "alerts"
                ? `${panelBg} ${primaryText} shadow-sm`
                : `${secondaryText} hover:${primaryText}`
            }`}
          >
            <span>Notifications</span>
            <span className="h-1.5 w-1.5 rounded-full bg-[#E5A12B]" />
          </button>
        </div>
      </div>

      {/* MAIN CONTENT GRID */}
      <div className="grid flex-1 min-h-0 min-w-0 grid-cols-1 gap-3 min-[1400px]:grid-cols-[300px_minmax(0,1fr)_300px]">
        {/* LEFT: Mission overview */}
        <section
          className={`${
            activeTab === "mission" ? "flex" : "hidden"
          } min-[1400px]:flex flex-col min-h-0 min-w-0 overflow-hidden rounded-lg border ${panelBg} ${borderColor}`}
        >
          <div
            className={`hidden min-[1400px]:block shrink-0 border-b px-4 py-3 ${headerBg} ${borderColor}`}
          >
            <h2 className="text-sm font-semibold">MISSION CONTROL</h2>
          </div>

          <div className="flex-1 overflow-y-auto space-y-4 p-4">
            {/* Active mission & Total Alerts Detected */}
            <div className={`space-y-3 rounded-lg border px-3.5 py-3 ${cardBg} ${borderColor}`}>
              <div className="flex items-center justify-between gap-2">
                <p className={`text-xs font-medium ${secondaryText}`}>Active Mission</p>
                <p className="text-base font-semibold leading-none" title={missionNumber ? `ID: ${missionNumber}` : undefined}>
                  {missionLabel}
                </p>
              </div>

              <div className="flex items-center justify-between gap-2">
                <p className={`text-xs font-medium ${secondaryText}`}>Total Alerts Detected</p>
                <p className="text-base font-semibold leading-none text-[#E5A12B] tabular-nums">
                  {fodDetected}
                </p>
              </div>
            </div>

            {/* Alert statistics (stacked list) */}
            <div className={`divide-y rounded-lg border px-3.5 ${borderColor} ${isDark ? "divide-[#454B53]" : "divide-[#E1E3E6]"}`}>
              <Stat label="Unchecked Alerts" value={fodLeft} color="text-[#4C9FE8]" />
              <Stat label="Accepted Alerts" value={fodFound} color="text-[#00B957]" />
              <Stat label="Rejected Alerts" value={fodRejected} color="text-[#D51F32]" />
              <Stat label="Cleared Alerts" value={fodCleared} color="text-[#00B957]" />
            </div>

            <MissionCoveragePanel />
            {/* Mission progress */}
            <div className={`rounded-lg border px-3.5 py-3.5 ${borderColor}`}>
              <h3 className={`mb-3 text-[11px] font-bold uppercase tracking-wider ${secondaryText}`}>Mission Progress</h3>

              <div className="flex items-center justify-between text-xs">
                <span className={secondaryText}>Waypoints completed</span>
                <span
                  className="font-mono font-semibold tabular-nums"
                  title={
                    waypointStatus.currentWaypoint != null && waypointDistanceLabel
                      ? `Nearest waypoint: WP ${waypointStatus.currentWaypoint} (${waypointDistanceLabel} away)`
                      : waypointStatus.totalWaypoints > 0
                        ? "Waiting for car GPS location"
                        : "No waypoints defined"
                  }
                >
                  {waypointStatus.totalWaypoints > 0
                    ? `${waypointStatus.currentWaypoint ?? "—"} / ${waypointStatus.totalWaypoints}`
                    : "— / —"}
                </span>
              </div>

              <div
                className={`mt-2.5 h-2 overflow-hidden rounded-full ${
                  isDark ? "bg-[#454B53]" : "bg-[#E5E7EB]"
                }`}
              >
                <div
                  className="h-full rounded-full bg-[#00B957] transition-all duration-300"
                  style={{ width: `${waypointStatus.progressPercent}%` }}
                />
              </div>

              {waypointStatus.currentWaypoint != null && (
                <div className={`mt-3 flex items-center justify-between text-[11px] ${secondaryText}`}>
                  <span>Nearest: WP #{waypointStatus.currentWaypoint}</span>
                  {waypointDistanceLabel && (
                    <span className="font-mono tabular-nums">{waypointDistanceLabel}</span>
                  )}
                </div>
              )}

              <div className="mt-3 flex items-center justify-between text-xs">
                <span className={secondaryText}>Mission duration</span>
                <span className="font-mono font-medium">—</span>
              </div>
            </div>

            {/* Connected devices */}
            <div className={`rounded-lg border px-3.5 py-3.5 ${borderColor}`}>
              <h3 className={`mb-3 text-[11px] font-bold uppercase tracking-wider ${secondaryText}`}>Connected Devices</h3>

              <div className="space-y-2.5 text-xs">
                {["Car", "Camera"].map((device) => (
                  <div key={device} className="flex items-center justify-between gap-2">
                    <span className={`font-medium ${primaryText}`}>{device}</span>
                    <span className="inline-flex items-center gap-1.5 rounded-full bg-slate-500/10 px-2.5 py-0.5 text-[11px] font-semibold text-slate-500 dark:text-[#A8B0BA]">
                      <span className="h-1.5 w-1.5 rounded-full bg-slate-400" />
                      Not connected
                    </span>
                  </div>
                ))}
              </div>
            </div>
          </div>
        </section>

        {/* CENTRE: FOD overview */}
        <section
          className={`${
            activeTab === "fod" ? "flex" : "hidden"
          } min-[1400px]:flex min-h-0 min-w-0 flex-col overflow-hidden rounded-lg border ${panelBg} ${borderColor}`}
        >
          <div
            className={`hidden min-[1400px]:block shrink-0 border-b px-4 py-3 ${headerBg} ${borderColor}`}
          >
            <h2 className="text-sm font-semibold">ALERTS OVERVIEW</h2>
          </div>

          {/* Existing FOD panel */}
          <div className="flex-1 min-h-0 min-w-0 overflow-hidden">
            <FodPanel open={true} />
          </div>
        </section>

        {/* RIGHT: Operational alerts */}
        <section
          className={`${
            activeTab === "alerts" ? "flex" : "hidden"
          } min-[1400px]:flex flex-col min-h-0 min-w-0 overflow-hidden rounded-lg border ${panelBg} ${borderColor}`}
        >
          <div
            className={`hidden min-[1400px]:block shrink-0 border-b px-4 py-3 ${headerBg} ${borderColor}`}
          >
            <h2 className="text-sm font-semibold">OPERATIONAL ALERTS</h2>
          </div>

          <div className="flex-1 overflow-y-auto space-y-3 p-3">
            {operationalAlerts.length === 0 ? (
              <div
                className={`rounded-md border-l-2 border-[#4C9FE8] p-3 ${cardBg}`}
              >
                <p className="text-xs font-semibold text-[#4C9FE8]">
                  LIVE GROUP ACTIONS
                </p>
                <p className={`mt-1 text-xs ${primaryText}`}>
                  FOD group status changes from Car, ATC, or operators will appear here in real time.
                </p>
                <p className={`mt-2 text-[10px] ${secondaryText}`}>Listening</p>
              </div>
            ) : (
              operationalAlerts.map((alert: any) => {
                const st = String(alert.status || "NEW").toUpperCase();
                const style =
                  st === "ACCEPTED"
                    ? { border: "border-[#00B957]", text: "text-[#00B957]", title: "ALERT CONFIRMED" }
                    : st === "REJECTED"
                    ? { border: "border-[#D51F32]", text: "text-[#D51F32]", title: "ALERT REJECTED" }
                    : st === "CLEARED"
                    ? { border: "border-[#4C9FE8]", text: "text-[#4C9FE8]", title: "ALERT CLEARED" }
                    : { border: "border-[#E5A12B]", text: "text-[#E5A12B]", title: "ALERT STATUS UPDATED" };
                const timeStr = alert.timestampMs
                  ? new Date(alert.timestampMs).toLocaleTimeString([], {
                      hour: "2-digit",
                      minute: "2-digit",
                      second: "2-digit",
                    })
                  : "";

                return (
                  <div
                    key={alert.id}
                    className={`rounded-md border-l-2 ${style.border} p-3 ${cardBg}`}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <p className={`text-xs font-semibold ${style.text}`}>
                        {style.title}
                      </p>
                      {timeStr && (
                        <span className={`text-[10px] font-mono ${secondaryText}`}>
                          {timeStr}
                        </span>
                      )}
                    </div>
                    <p className={`mt-1 text-xs ${primaryText}`}>
                      Alert Id #{alert.groupId} marked as{" "}
                      <span className="font-semibold">{st}</span>
                    </p>
                    <p className={`mt-1.5 text-[10px] ${secondaryText}`}>
                      By {alert.updatedBy && alert.updatedBy !== "Operator" ? alert.updatedBy : currentUsername}
                    </p>
                  </div>
                );
              })
            )}
          </div>
        </section>
      </div>
    </div>
  );
};

export default HomeDashboard;