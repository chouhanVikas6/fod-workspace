import React, { useEffect, useMemo, useRef } from "react";
import { useSelector } from "react-redux";
import { RootState } from "@/store";
import { Auth } from "@/utils/auth";
import { config } from "@/config/clientConfig";
import Image from "@/mocks/next-image";
import { jsPDF } from "jspdf";
import { RxDownload } from "react-icons/rx";
import { toast } from "react-toastify";

function formatDuration(ms: number | null | undefined): string {
  if (typeof ms !== "number" || !isFinite(ms) || ms <= 0) return "—";
  const totalSec = Math.floor(ms / 1000);
  const h = Math.floor(totalSec / 3600);
  const m = Math.floor((totalSec % 3600) / 60);
  const s = totalSec % 60;
  if (h > 0) return `${h}h ${String(m).padStart(2, "0")}m ${String(s).padStart(2, "0")}s`;
  if (m > 0) return `${m}m ${String(s).padStart(2, "0")}s`;
  return `${s}s`;
}

function extractLatLon(fod: any): { lat: number; lon: number } | null {
  const loc = fod?._loc ?? fod?.location;
  if (!loc) return null;
  if (typeof loc.lat === "number" && typeof loc.lon === "number") {
    return { lat: loc.lat, lon: loc.lon };
  }
  if (Array.isArray(loc.coordinates) && loc.coordinates.length >= 2) {
    const [lon, lat] = loc.coordinates;
    if (typeof lat === "number" && typeof lon === "number") {
      return { lat, lon };
    }
  }
  return null;
}

function normalizeStatus(fod: any): "NEW" | "ACCEPTED" | "CLEARED" | "REJECTED" {
  const raw = String(fod?.groupStatus || fod?.status || "NEW").toUpperCase();
  if (raw === "ACCEPTED") return "ACCEPTED";
  if (raw === "CLEARED") return "CLEARED";
  if (raw === "REJECTED") return "REJECTED";
  return "NEW";
}

function statusMeta(st: string): { label: string; dot: string } {
  switch (st) {
    case "ACCEPTED":
      return { label: "Confirmed", dot: "bg-red-600" };
    case "CLEARED":
      return { label: "Cleared", dot: "bg-sky-600" };
    case "REJECTED":
      return { label: "False Positive", dot: "bg-slate-400" };
    default:
      return { label: "Pending", dot: "bg-amber-500" };
  }
}

interface MissionReportProps {
  fodsOverride?: any[];
  missionNumberOverride?: number | string;
  displayIdOverride?: number | string;
  durationOverride?: number | null;
  statusOverride?: string;
  onClose?: () => void;
}

const MissionReport: React.FC<MissionReportProps> = ({
  fodsOverride,
  missionNumberOverride,
  displayIdOverride,
  durationOverride,
  statusOverride,
  onClose,
}) => {
  const storeFods = useSelector((state: RootState) => state.FodReducer.fods) as any[];
  const missionState = useSelector((state: RootState) => state.MissionState);
  const isDark = useSelector((state: RootState) => state.theme.theme === "dark");

  const fods = fodsOverride ?? storeFods;
  const heatmapCanvasRef = useRef<HTMLCanvasElement | null>(null);

  const currentUser = Auth.getCurrentUser();
  const fullName = [currentUser?.firstName, currentUser?.lastName].filter(Boolean).join(" ");
  const preparedBy = currentUser?.username || currentUser?.userName || fullName || "Operator";
  const preparedRole = currentUser?.role ? String(currentUser.role).toUpperCase() : "ANALYST";

  const missionNumber = missionNumberOverride ?? missionState?.missionNumber;
  const displayId = displayIdOverride ?? missionState?.displayId;
  const durationMs = durationOverride !== undefined ? durationOverride : missionState?.duration;
  const missionTitle = displayId ? `Mission #${displayId}` : `Mission ${missionNumber ?? "—"}`;
  const generatedAt = useMemo(() => new Date(), []);

  const statusText = statusOverride
    ? statusOverride
    : missionState?.isActive
    ? missionState?.isPause
      ? "PAUSED"
      : "ACTIVE"
    : missionState?.isExplore
    ? "REVIEW"
    : "COMPLETED";

  const summary = useMemo(() => {
    let pending = 0;
    let accepted = 0;
    let cleared = 0;
    let rejected = 0;
    let sizeSum = 0;
    let sizeCount = 0;
    let minSize = Infinity;
    let maxSize = -Infinity;

    const classCounts: Record<string, number> = {};
    const points: Array<{ lat: number; lon: number; status: string }> = [];

    for (let i = 0; i < fods.length; i++) {
      const f = fods[i];
      const st = normalizeStatus(f);
      if (st === "ACCEPTED") accepted++;
      else if (st === "CLEARED") cleared++;
      else if (st === "REJECTED") rejected++;
      else pending++;

      const cls = String(f?.class || f?.className || f?.class_name || "Unknown");
      classCounts[cls] = (classCounts[cls] || 0) + 1;

      const sz = Number(f?.size);
      if (isFinite(sz) && sz > 0) {
        sizeSum += sz;
        sizeCount++;
        if (sz < minSize) minSize = sz;
        if (sz > maxSize) maxSize = sz;
      }

      const pt = extractLatLon(f);
      if (pt && isFinite(pt.lat) && isFinite(pt.lon) && (pt.lat !== 0 || pt.lon !== 0)) {
        points.push({ lat: pt.lat, lon: pt.lon, status: st });
      }
    }

    const total = fods.length;
    const reviewed = accepted + cleared + rejected;
    const reviewPct = total > 0 ? Math.round((reviewed / total) * 100) : 0;
    const confirmedTotal = accepted + cleared;
    const clearedOfConfirmedPct =
      confirmedTotal > 0 ? Math.round((cleared / confirmedTotal) * 100) : 0;

    const classEntries = Object.entries(classCounts).sort((a, b) => b[1] - a[1]);

    // Prioritize non-False-Positive FODs sorted by size desc, then fill up to 15 from remaining
    const bySizeDesc = (a: any, b: any) => (Number(b?.size) || 0) - (Number(a?.size) || 0);
    const activeOrCleared = fods.filter((f) => normalizeStatus(f) !== "REJECTED").sort(bySizeDesc);
    const rejectedSorted = fods.filter((f) => normalizeStatus(f) === "REJECTED").sort(bySizeDesc);
    const biggestFods = [...activeOrCleared, ...rejectedSorted].slice(0, 15);

    return {
      total,
      pending,
      accepted,
      cleared,
      rejected,
      reviewed,
      reviewPct,
      confirmedTotal,
      clearedOfConfirmedPct,
      avgSize: sizeCount > 0 ? sizeSum / sizeCount : 0,
      minSize: sizeCount > 0 ? minSize : 0,
      maxSize: sizeCount > 0 ? maxSize : 0,
      sizeCount,
      classEntries,
      points,
      biggestFods,
    };
  }, [fods]);

  // Spatial density grid
  const heatmapMeta = useMemo(() => {
    const pts = summary.points;
    if (pts.length === 0) {
      return {
        minLat: 0,
        maxLat: 0,
        minLon: 0,
        maxLon: 0,
        peakCount: 0,
        peakLat: 0,
        peakLon: 0,
        cols: 42,
        rows: 16,
        grid: undefined as Uint32Array | undefined,
      };
    }
    let minLat = Infinity,
      maxLat = -Infinity,
      minLon = Infinity,
      maxLon = -Infinity;
    for (const p of pts) {
      if (p.lat < minLat) minLat = p.lat;
      if (p.lat > maxLat) maxLat = p.lat;
      if (p.lon < minLon) minLon = p.lon;
      if (p.lon > maxLon) maxLon = p.lon;
    }
    const padLat = Math.max(1e-5, (maxLat - minLat) * 0.08);
    const padLon = Math.max(1e-5, (maxLon - minLon) * 0.08);
    const bMinLat = minLat - padLat;
    const bMaxLat = maxLat + padLat;
    const bMinLon = minLon - padLon;
    const bMaxLon = maxLon + padLon;

    const cols = 42;
    const rows = 16;
    const latSpan = Math.max(1e-6, bMaxLat - bMinLat);
    const lonSpan = Math.max(1e-6, bMaxLon - bMinLon);
    const grid = new Uint32Array(cols * rows);
    let peakCount = 0;
    let peakCol = 0;
    let peakRow = 0;

    for (const p of pts) {
      const cx = Math.min(cols - 1, Math.max(0, Math.floor(((p.lon - bMinLon) / lonSpan) * cols)));
      const cy = Math.min(rows - 1, Math.max(0, Math.floor(((bMaxLat - p.lat) / latSpan) * rows)));
      const idx = cy * cols + cx;
      grid[idx] += 1;
      if (grid[idx] > peakCount) {
        peakCount = grid[idx];
        peakCol = cx;
        peakRow = cy;
      }
    }

    const peakLon = bMinLon + ((peakCol + 0.5) / cols) * lonSpan;
    const peakLat = bMaxLat - ((peakRow + 0.5) / rows) * latSpan;

    return {
      minLat: bMinLat,
      maxLat: bMaxLat,
      minLon: bMinLon,
      maxLon: bMaxLon,
      peakCount,
      peakLat,
      peakLon,
      cols,
      rows,
      grid,
    };
  }, [summary.points]);

  // Print-style crisp heatmap canvas (restrained palette, clear gridlines)
  useEffect(() => {
    const canvas = heatmapCanvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const w = canvas.width;
    const h = canvas.height;
    ctx.clearRect(0, 0, w, h);

    ctx.fillStyle = isDark ? "#1E2228" : "#F8FAFC";
    ctx.fillRect(0, 0, w, h);

    // Coordinate grid
    ctx.strokeStyle = isDark ? "#30353D" : "#E2E8F0";
    ctx.lineWidth = 1;
    for (let i = 1; i < 6; i++) {
      const x = (w / 6) * i;
      ctx.beginPath();
      ctx.moveTo(x, 0);
      ctx.lineTo(x, h);
      ctx.stroke();
    }
    for (let i = 1; i < 4; i++) {
      const y = (h / 4) * i;
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.lineTo(w, y);
      ctx.stroke();
    }

    if (!heatmapMeta.grid || heatmapMeta.peakCount === 0) return;

    const { cols, rows, grid, peakCount, minLat, maxLat, minLon, maxLon } = heatmapMeta;
    const cellW = w / cols;
    const cellH = h / rows;

    // Restrained sequential cells: slate-blue -> amber -> crimson
    for (let r = 0; r < rows; r++) {
      for (let c = 0; c < cols; c++) {
        const val = grid[r * cols + c];
        if (val === 0) continue;
        const ratio = val / peakCount;
        let fill = "rgba(100, 149, 194, 0.35)";
        if (ratio > 0.75) fill = "rgba(185, 28, 28, 0.78)";
        else if (ratio > 0.45) fill = "rgba(217, 119, 6, 0.65)";
        else if (ratio > 0.2) fill = "rgba(59, 130, 180, 0.50)";

        ctx.fillStyle = fill;
        ctx.fillRect(
          c * cellW + 0.5,
          r * cellH + 0.5,
          Math.max(1, cellW - 1),
          Math.max(1, cellH - 1)
        );
      }
    }

    // Subtle crisp markers for Confirmed FODs
    const latSpan = Math.max(1e-6, maxLat - minLat);
    const lonSpan = Math.max(1e-6, maxLon - minLon);
    ctx.strokeStyle = "#FFFFFF";
    ctx.lineWidth = 1;
    for (let i = 0; i < summary.points.length; i++) {
      const p = summary.points[i];
      if (p.status !== "ACCEPTED") continue;
      const x = ((p.lon - minLon) / lonSpan) * w;
      const y = ((maxLat - p.lat) / latSpan) * h;
      ctx.fillStyle = "#B91C1C";
      ctx.beginPath();
      ctx.arc(x, y, 3.2, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
    }
  }, [heatmapMeta, summary.points, isDark]);

  const handleDownloadCsv = () => {
    try {
      const headers = [
        "Mission",
        "GroupID",
        "Status",
        "Class",
        "Size_mm",
        "Confidence_pct",
        "Latitude",
        "Longitude",
        "Timestamp",
      ];
      const rows = fods.map((f) => {
        const pt = extractLatLon(f);
        const st = normalizeStatus(f);
        const cls = String(f?.class || f?.className || f?.class_name || "Unknown");
        const szNum = Number(f?.size);
        const sz = isFinite(szNum) && szNum > 0 ? szNum.toFixed(1) : "";
        const rawConf = Number(f?.confidence);
        const conf =
          isFinite(rawConf) && rawConf > 0 ? (rawConf <= 1 ? rawConf * 100 : rawConf).toFixed(1) : "";
        const ts = f?.timestamp ? new Date(f.timestamp).toISOString() : "";
        return [
          `"${missionTitle}"`,
          f?.groupId ?? "",
          st,
          `"${cls.replace(/"/g, '""')}"`,
          sz,
          conf,
          pt ? pt.lat.toFixed(6) : "",
          pt ? pt.lon.toFixed(6) : "",
          ts,
        ].join(",");
      });
      const csv = [headers.join(","), ...rows].join("\n");
      const blob = new Blob([csv], { type: "text/csv;charset=utf-8;" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      const fileName = `mission-${displayId ?? missionNumber ?? "report"}-detections.csv`;
      a.href = url;
      a.download = fileName;
      a.click();
      URL.revokeObjectURL(url);
      toast.success(`CSV exported (${fods.length.toLocaleString()} rows)`);
    } catch (error) {
      console.error("Failed to export CSV:", error);
      toast.error("Failed to export CSV");
    }
  };

  const handleDownloadPdf = () => {
    try {
      const doc = new jsPDF({ orientation: "portrait", unit: "mm", format: "a4" });
      const pageW = doc.internal.pageSize.getWidth();
      const pageH = doc.internal.pageSize.getHeight();
      const margin = 15;
      const contentW = pageW - margin * 2;
      let y = 16;

      const ensureSpace = (needed: number) => {
        if (y + needed > pageH - 18) {
          doc.addPage();
          y = 16;
        }
      };

      // Formal monochrome masthead
      doc.setTextColor(100, 116, 139);
      doc.setFont("helvetica", "bold");
      doc.setFontSize(8);
      doc.text("ZOID AIRFIELD FOD INSPECTION REPORT", margin, y);
      y += 7;

      doc.setTextColor(15, 23, 42);
      doc.setFont("helvetica", "bold");
      doc.setFontSize(18);
      doc.text(missionTitle, margin, y);

      doc.setFont("helvetica", "normal");
      doc.setFontSize(8.5);
      doc.setTextColor(51, 65, 85);
      doc.text(`Status: ${statusText}   |   Duration: ${formatDuration(durationMs)}`, pageW - margin, y - 3, {
        align: "right",
      });
      doc.text(
        `Date: ${generatedAt.toLocaleString()}   |   Prepared By: ${preparedBy} (${preparedRole})`,
        pageW - margin,
        y + 2,
        { align: "right" }
      );
      y += 3;

      doc.setFontSize(8);
      doc.setTextColor(100, 116, 139);
      doc.text(`Mission ID: ${missionNumber ?? "—"}`, margin, y + 2);
      y += 5;

      doc.setDrawColor(15, 23, 42);
      doc.setLineWidth(0.6);
      doc.line(margin, y, pageW - margin, y);
      doc.setLineWidth(0.2);
      y += 8;

      // Section 1: Mission Summary
      doc.setTextColor(15, 23, 42);
      doc.setFont("helvetica", "bold");
      doc.setFontSize(10);
      doc.text("1. MISSION SUMMARY", margin, y);
      y += 3;

      const summaryRows: Array<[string, string, string, string]> = [
        ["Total Detections", summary.total.toLocaleString(), "Average Size", summary.avgSize > 0 ? `${summary.avgSize.toFixed(1)} mm` : "—"],
        ["Inspection Duration", formatDuration(durationMs), "Maximum Size", summary.maxSize > 0 ? `${summary.maxSize.toFixed(1)} mm` : "—"],
        [
          "Geo-located FODs",
          summary.points.length.toLocaleString(),
          "Size Range",
          summary.sizeCount > 0 ? `${summary.minSize.toFixed(1)} – ${summary.maxSize.toFixed(1)} mm` : "—",
        ],
      ];
      const cellW = contentW / 4;
      for (const [k1, v1, k2, v2] of summaryRows) {
        doc.setDrawColor(203, 213, 225);
        doc.setFillColor(248, 250, 252);
        doc.rect(margin, y, cellW, 7, "FD");
        doc.rect(margin + cellW * 2, y, cellW, 7, "FD");
        doc.setFillColor(255, 255, 255);
        doc.rect(margin + cellW, y, cellW, 7, "FD");
        doc.rect(margin + cellW * 3, y, cellW, 7, "FD");
        doc.setFontSize(8);
        doc.setFont("helvetica", "normal");
        doc.setTextColor(71, 85, 105);
        doc.text(k1, margin + 2.5, y + 4.7);
        doc.text(k2, margin + cellW * 2 + 2.5, y + 4.7);
        doc.setFont("helvetica", "bold");
        doc.setTextColor(15, 23, 42);
        doc.text(v1, margin + cellW + 2.5, y + 4.7);
        doc.text(v2, margin + cellW * 3 + 2.5, y + 4.7);
        y += 7;
      }
      y += 4;

      if (summary.classEntries.length > 0) {
        doc.setFont("helvetica", "bold");
        doc.setFontSize(8);
        doc.setTextColor(51, 65, 85);
        doc.setFillColor(241, 245, 249);
        doc.rect(margin, y, contentW, 6.5, "F");
        doc.text("Material Class", margin + 2.5, y + 4.4);
        doc.text("Detections", margin + 100, y + 4.4, { align: "right" });
        doc.text("Share", pageW - margin - 2.5, y + 4.4, { align: "right" });
        y += 6.5;

        doc.setFont("helvetica", "normal");
        for (const [cls, cnt] of summary.classEntries) {
          ensureSpace(6.5);
          const pct = summary.total > 0 ? ((cnt / summary.total) * 100).toFixed(1) : "0.0";
          doc.setTextColor(15, 23, 42);
          doc.text(cls, margin + 2.5, y + 4.4);
          doc.text(cnt.toLocaleString(), margin + 100, y + 4.4, { align: "right" });
          doc.text(`${pct}%`, pageW - margin - 2.5, y + 4.4, { align: "right" });
          doc.setDrawColor(226, 232, 240);
          doc.line(margin, y + 6, pageW - margin, y + 6);
          y += 6;
        }
      }
      y += 7;

      // Section 2: FOD Action
      ensureSpace(44);
      doc.setTextColor(15, 23, 42);
      doc.setFont("helvetica", "bold");
      doc.setFontSize(10);
      doc.text("2. FOD ACTION", margin, y);
      y += 3;

      doc.setFillColor(241, 245, 249);
      doc.rect(margin, y, contentW, 6.5, "F");
      doc.setFontSize(8);
      doc.setTextColor(51, 65, 85);
      doc.text("Action Status", margin + 2.5, y + 4.4);
      doc.text("Count", margin + 58, y + 4.4, { align: "right" });
      doc.text("Share", margin + 78, y + 4.4, { align: "right" });
      doc.text("Notes", margin + 86, y + 4.4);
      y += 6.5;

      const actionRows = [
        { label: "Confirmed", count: summary.accepted, note: "Action required — awaiting clearance" },
        { label: "Cleared", count: summary.cleared, note: "Removed from runway" },
        { label: "Pending Review", count: summary.pending, note: "Awaiting verification" },
        { label: "False Positive", count: summary.rejected, note: "Dismissed non-FOD" },
      ];
      doc.setFont("helvetica", "normal");
      for (const r of actionRows) {
        const pct = summary.total > 0 ? ((r.count / summary.total) * 100).toFixed(1) : "0.0";
        doc.setTextColor(15, 23, 42);
        doc.text(r.label, margin + 2.5, y + 4.4);
        doc.text(r.count.toLocaleString(), margin + 58, y + 4.4, { align: "right" });
        doc.text(`${pct}%`, margin + 78, y + 4.4, { align: "right" });
        doc.setTextColor(71, 85, 105);
        doc.text(r.note, margin + 86, y + 4.4);
        doc.setDrawColor(226, 232, 240);
        doc.line(margin, y + 6.2, pageW - margin, y + 6.2);
        y += 6.2;
      }

      doc.setFillColor(248, 250, 252);
      doc.rect(margin, y, contentW, 6.8, "F");
      doc.setFont("helvetica", "bold");
      doc.setTextColor(15, 23, 42);
      doc.text("Total", margin + 2.5, y + 4.6);
      doc.text(summary.total.toLocaleString(), margin + 58, y + 4.6, { align: "right" });
      doc.text("100.0%", margin + 78, y + 4.6, { align: "right" });
      doc.setFont("helvetica", "normal");
      doc.setTextColor(51, 65, 85);
      doc.text(
        `Reviewed: ${summary.reviewPct}%   |   Cleared of Confirmed: ${summary.clearedOfConfirmedPct}%`,
        margin + 86,
        y + 4.6
      );
      y += 13;

      // Section 3: Heatmap
      ensureSpace(64);
      doc.setTextColor(15, 23, 42);
      doc.setFont("helvetica", "bold");
      doc.setFontSize(10);
      doc.text("3. HEATMAP", margin, y);
      y += 3;

      const canvas = heatmapCanvasRef.current;
      if (canvas && summary.points.length > 0) {
        const imgData = canvas.toDataURL("image/png");
        const imgH = 48;
        doc.setDrawColor(203, 213, 225);
        doc.rect(margin, y, contentW, imgH);
        doc.addImage(imgData, "PNG", margin, y, contentW, imgH);
        y += imgH + 4;
        doc.setFont("helvetica", "normal");
        doc.setFontSize(7.5);
        doc.setTextColor(71, 85, 105);
        doc.text(
          `SW: ${heatmapMeta.minLat.toFixed(5)}, ${heatmapMeta.minLon.toFixed(5)}   |   NE: ${heatmapMeta.maxLat.toFixed(5)}, ${heatmapMeta.maxLon.toFixed(5)}`,
          margin,
          y
        );
        doc.text(
          `Peak Cell: ${heatmapMeta.peakCount} FODs @ ${heatmapMeta.peakLat.toFixed(5)}, ${heatmapMeta.peakLon.toFixed(5)}`,
          pageW - margin,
          y,
          { align: "right" }
        );
        y += 8;
      } else {
        doc.setFont("helvetica", "italic");
        doc.setFontSize(8.5);
        doc.setTextColor(100, 116, 139);
        doc.text("No geo-located FOD coordinates recorded for heatmap.", margin, y + 6);
        y += 12;
      }

      // Section 4: Biggest FODs (Top 15)
      ensureSpace(24);
      doc.setTextColor(15, 23, 42);
      doc.setFont("helvetica", "bold");
      doc.setFontSize(10);
      doc.text(`4. BIGGEST FODS (Top ${summary.biggestFods.length})`, margin, y);
      y += 3;

      const drawBiggestHeader = () => {
        doc.setFillColor(241, 245, 249);
        doc.rect(margin, y, contentW, 6.5, "F");
        doc.setFont("helvetica", "bold");
        doc.setFontSize(7.8);
        doc.setTextColor(51, 65, 85);
        doc.text("#", margin + 2.5, y + 4.4);
        doc.text("Group", margin + 12, y + 4.4);
        doc.text("Size", margin + 32, y + 4.4);
        doc.text("Class", margin + 54, y + 4.4);
        doc.text("Action", margin + 94, y + 4.4);
        doc.text("Coordinates (Lat, Lon)", margin + 126, y + 4.4);
        y += 6.5;
      };

      if (summary.biggestFods.length === 0) {
        doc.setFont("helvetica", "italic");
        doc.setFontSize(8.5);
        doc.setTextColor(100, 116, 139);
        doc.text("No FOD detections recorded.", margin, y + 6);
        y += 12;
      } else {
        drawBiggestHeader();
        doc.setFont("helvetica", "normal");
        summary.biggestFods.forEach((f, idx) => {
          if (y + 6 > pageH - 18) {
            doc.addPage();
            y = 16;
            drawBiggestHeader();
            doc.setFont("helvetica", "normal");
          }
          const pt = extractLatLon(f);
          const coords = pt ? `${pt.lat.toFixed(5)}, ${pt.lon.toFixed(5)}` : "—";
          const st = normalizeStatus(f);
          const cls = String(f?.class || f?.className || f?.class_name || "Unknown");
          const szNum = Number(f?.size);
          const sz = isFinite(szNum) && szNum > 0 ? `${szNum.toFixed(1)} mm` : "—";

          doc.setFontSize(7.8);
          doc.setTextColor(15, 23, 42);
          doc.text(String(idx + 1), margin + 2.5, y + 4.2);
          doc.text(`#${f?.groupId ?? "—"}`, margin + 12, y + 4.2);
          doc.setFont("helvetica", "bold");
          doc.text(sz, margin + 32, y + 4.2);
          doc.setFont("helvetica", "normal");
          doc.text(cls.slice(0, 20), margin + 54, y + 4.2);
          doc.text(statusMeta(st).label, margin + 94, y + 4.2);
          doc.text(coords, margin + 126, y + 4.2);
          doc.setDrawColor(226, 232, 240);
          doc.line(margin, y + 5.8, pageW - margin, y + 5.8);
          y += 5.8;
        });
      }

      // Sign-off block
      ensureSpace(22);
      y += 12;
      doc.setDrawColor(148, 163, 184);
      doc.line(margin, y, margin + 72, y);
      doc.line(pageW - margin - 72, y, pageW - margin, y);
      doc.setFont("helvetica", "normal");
      doc.setFontSize(8);
      doc.setTextColor(71, 85, 105);
      doc.text(`Prepared By: ${preparedBy} (${preparedRole})`, margin, y + 4.5);
      doc.text("Reviewed & Approved By (Senior Planner)", pageW - margin - 72, y + 4.5);

      const totalPages = doc.getNumberOfPages();
      for (let p = 1; p <= totalPages; p++) {
        doc.setPage(p);
        doc.setFontSize(7.5);
        doc.setTextColor(148, 163, 184);
        doc.text(
          `ZOID Airfield FOD Inspection Report · ${missionTitle} · Page ${p} of ${totalPages}`,
          pageW / 2,
          pageH - 7,
          { align: "center" }
        );
      }

      const fileName = `mission-${displayId ?? missionNumber ?? "report"}-report.pdf`;
      doc.save(fileName);
      toast.success(`Report downloaded (${fileName})`);
    } catch (error) {
      console.error("Failed to generate PDF report:", error);
      toast.error("Failed to download report");
    }
  };

  const borderCol = isDark ? "border-[#3A3F47]" : "border-slate-300";
  const softBorder = isDark ? "border-[#343942]" : "border-slate-200";
  const mutedText = isDark ? "text-slate-400" : "text-slate-500";
  const labelCell = isDark
    ? "bg-[#2C3138] text-slate-300"
    : "bg-slate-50 text-slate-600";
  const headRow = isDark
    ? "bg-[#2C3138] text-slate-300 border-[#3A3F47]"
    : "bg-slate-100 text-slate-700 border-slate-300";
  const sectionTitle = `text-[11px] font-bold uppercase tracking-[0.12em] pb-1.5 mb-3 border-b ${
    isDark ? "text-slate-200 border-[#3A3F47]" : "text-slate-900 border-slate-300"
  }`;

  const top10Biggest = summary.biggestFods.slice(0, 10);

  return (
    <div
      className={`h-full w-full overflow-y-auto px-4 py-4 sm:px-6 sm:py-5 transition-colors duration-200 ${
        isDark ? "bg-[#1C1F24] text-slate-100" : "bg-slate-100 text-slate-900"
      }`}
    >
      {/* Slim document toolbar */}
      <div className="max-w-[920px] mx-auto mb-3 flex items-center justify-between gap-2">
        <span className={`text-xs font-medium ${mutedText}`}>
          Inspection Report Preview
        </span>
        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={handleDownloadCsv}
            className={`inline-flex items-center gap-1.5 px-3 py-1.5 rounded text-xs font-medium border transition cursor-pointer ${
              isDark
                ? "bg-[#262A30] border-[#3A3F47] text-slate-200 hover:bg-[#2F343C]"
                : "bg-white border-slate-300 text-slate-700 hover:bg-slate-50"
            }`}
          >
            <RxDownload className="w-3.5 h-3.5" />
            Export CSV
          </button>
          <button
            type="button"
            onClick={handleDownloadPdf}
            className={`inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded text-xs font-medium transition cursor-pointer ${
              isDark
                ? "bg-slate-100 text-slate-900 hover:bg-white"
                : "bg-slate-900 text-white hover:bg-slate-800"
            }`}
          >
            <RxDownload className="w-3.5 h-3.5" />
            Download PDF
          </button>
          {onClose && (
            <button
              type="button"
              onClick={onClose}
              className={`px-3 py-1.5 rounded text-xs font-medium border transition cursor-pointer ${
                isDark
                  ? "bg-[#262A30] border-[#3A3F47] text-slate-200 hover:bg-[#2F343C]"
                  : "bg-white border-slate-300 text-slate-700 hover:bg-slate-50"
              }`}
            >
              Back
            </button>
          )}
        </div>
      </div>

      {/* Formal Report Sheet */}
      <article
        className={`max-w-[920px] mx-auto border shadow-sm p-6 sm:p-8 space-y-8 ${
          isDark
            ? "bg-[#262A30] border-[#3A3F47] text-slate-100"
            : "bg-white border-slate-300 text-slate-900"
        }`}
      >
        {/* Document Masthead */}
        <header
          className={`pb-5 border-b-2 flex flex-col sm:flex-row sm:items-end justify-between gap-4 ${
            isDark ? "border-slate-300" : "border-slate-900"
          }`}
        >
          <div>
            <div className={`text-[10px] font-bold uppercase tracking-[0.16em] ${mutedText}`}>
              ZOID Airfield FOD Inspection Report
            </div>
            <h1 className="text-[22px] font-bold leading-tight mt-1">
              {missionTitle}
            </h1>
            <div className={`text-xs font-mono mt-1 ${mutedText}`}>
              Mission ID: {missionNumber ?? "—"}
            </div>
          </div>

          <dl className="grid grid-cols-2 gap-x-6 gap-y-1 text-xs sm:text-right">
            <dt className={mutedText}>Status</dt>
            <dd className="font-semibold">{statusText}</dd>
            <dt className={mutedText}>Duration</dt>
            <dd className="font-mono font-semibold">{formatDuration(durationMs)}</dd>
            <dt className={mutedText}>Date</dt>
            <dd className="font-mono">{generatedAt.toLocaleString()}</dd>
            <dt className={mutedText}>Prepared By</dt>
            <dd className="font-medium">
              {preparedBy} ({preparedRole})
            </dd>
          </dl>
        </header>

        {/* 1. Mission Summary */}
        <section>
          <h2 className={sectionTitle}>1. Mission Summary</h2>
          <table className={`w-full border-collapse border text-xs ${borderCol}`}>
            <tbody>
              <tr>
                <th className={`w-1/4 text-left font-medium px-3 py-2 border ${softBorder} ${labelCell}`}>
                  Total Detections
                </th>
                <td className={`w-1/4 font-mono font-semibold px-3 py-2 border ${softBorder}`}>
                  {summary.total.toLocaleString()}
                </td>
                <th className={`w-1/4 text-left font-medium px-3 py-2 border ${softBorder} ${labelCell}`}>
                  Average Size
                </th>
                <td className={`w-1/4 font-mono font-semibold px-3 py-2 border ${softBorder}`}>
                  {summary.avgSize > 0 ? `${summary.avgSize.toFixed(1)} mm` : "—"}
                </td>
              </tr>
              <tr>
                <th className={`text-left font-medium px-3 py-2 border ${softBorder} ${labelCell}`}>
                  Inspection Duration
                </th>
                <td className={`font-mono font-semibold px-3 py-2 border ${softBorder}`}>
                  {formatDuration(durationMs)}
                </td>
                <th className={`text-left font-medium px-3 py-2 border ${softBorder} ${labelCell}`}>
                  Maximum Size
                </th>
                <td className={`font-mono font-semibold px-3 py-2 border ${softBorder}`}>
                  {summary.maxSize > 0 ? `${summary.maxSize.toFixed(1)} mm` : "—"}
                </td>
              </tr>
              <tr>
                <th className={`text-left font-medium px-3 py-2 border ${softBorder} ${labelCell}`}>
                  Geo-located FODs
                </th>
                <td className={`font-mono font-semibold px-3 py-2 border ${softBorder}`}>
                  {summary.points.length.toLocaleString()}
                </td>
                <th className={`text-left font-medium px-3 py-2 border ${softBorder} ${labelCell}`}>
                  Size Range
                </th>
                <td className={`font-mono font-semibold px-3 py-2 border ${softBorder}`}>
                  {summary.sizeCount > 0
                    ? `${summary.minSize.toFixed(1)} – ${summary.maxSize.toFixed(1)} mm`
                    : "—"}
                </td>
              </tr>
            </tbody>
          </table>

          {summary.classEntries.length > 0 && (
            <div className="mt-4">
              <div className={`text-[11px] font-semibold mb-1.5 ${mutedText}`}>
                Material Classification
              </div>
              <table className={`w-full border-collapse border text-xs ${borderCol}`}>
                <thead>
                  <tr className={`border-b ${headRow}`}>
                    <th className="text-left font-semibold px-3 py-2">Material Class</th>
                    <th className="text-right font-semibold px-3 py-2 w-28">Detections</th>
                    <th className="text-right font-semibold px-3 py-2 w-24">Share</th>
                    <th className="px-3 py-2 w-40 hidden sm:table-cell" />
                  </tr>
                </thead>
                <tbody className={`divide-y ${isDark ? "divide-[#343942]" : "divide-slate-200"}`}>
                  {summary.classEntries.map(([cls, cnt]) => {
                    const pct = summary.total > 0 ? (cnt / summary.total) * 100 : 0;
                    return (
                      <tr key={cls}>
                        <td className="px-3 py-2 font-medium">{cls}</td>
                        <td className="px-3 py-2 text-right font-mono">{cnt.toLocaleString()}</td>
                        <td className={`px-3 py-2 text-right font-mono ${mutedText}`}>
                          {pct.toFixed(1)}%
                        </td>
                        <td className="px-3 py-2 hidden sm:table-cell">
                          <div
                            className={`h-1.5 w-full ${
                              isDark ? "bg-[#343942]" : "bg-slate-200"
                            }`}
                          >
                            <div
                              className={`h-full ${isDark ? "bg-slate-300" : "bg-slate-700"}`}
                              style={{ width: `${Math.min(100, pct)}%` }}
                            />
                          </div>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </section>

        {/* 2. FOD Action */}
        <section>
          <h2 className={sectionTitle}>2. FOD Action</h2>
          <table className={`w-full border-collapse border text-xs ${borderCol}`}>
            <thead>
              <tr className={`border-b ${headRow}`}>
                <th className="text-left font-semibold px-3 py-2">Action Status</th>
                <th className="text-right font-semibold px-3 py-2 w-24">Count</th>
                <th className="text-right font-semibold px-3 py-2 w-24">Share</th>
                <th className="text-left font-semibold px-3 py-2">Notes</th>
              </tr>
            </thead>
            <tbody className={`divide-y ${isDark ? "divide-[#343942]" : "divide-slate-200"}`}>
              {[
                {
                  label: "Confirmed",
                  dot: "bg-red-600",
                  count: summary.accepted,
                  note: "Action required — awaiting clearance",
                },
                {
                  label: "Cleared",
                  dot: "bg-sky-600",
                  count: summary.cleared,
                  note: "Removed from runway",
                },
                {
                  label: "Pending Review",
                  dot: "bg-amber-500",
                  count: summary.pending,
                  note: "Awaiting verification",
                },
                {
                  label: "False Positive",
                  dot: "bg-slate-400",
                  count: summary.rejected,
                  note: "Dismissed non-FOD",
                },
              ].map((row) => {
                const pct = summary.total > 0 ? (row.count / summary.total) * 100 : 0;
                return (
                  <tr key={row.label}>
                    <td className="px-3 py-2 font-medium">
                      <span className="inline-flex items-center gap-2">
                        <span className={`h-2 w-2 rounded-full shrink-0 ${row.dot}`} />
                        {row.label}
                      </span>
                    </td>
                    <td className="px-3 py-2 text-right font-mono font-semibold">
                      {row.count.toLocaleString()}
                    </td>
                    <td className={`px-3 py-2 text-right font-mono ${mutedText}`}>
                      {pct.toFixed(1)}%
                    </td>
                    <td className={`px-3 py-2 ${mutedText}`}>{row.note}</td>
                  </tr>
                );
              })}
            </tbody>
            <tfoot>
              <tr className={`border-t font-semibold ${borderCol} ${labelCell}`}>
                <td className="px-3 py-2">Total</td>
                <td className="px-3 py-2 text-right font-mono">{summary.total.toLocaleString()}</td>
                <td className="px-3 py-2 text-right font-mono">100.0%</td>
                <td className={`px-3 py-2 font-normal ${mutedText}`}>
                  Reviewed: <span className="font-mono font-semibold">{summary.reviewPct}%</span>
                  <span className="mx-2">·</span>
                  Cleared of Confirmed:{" "}
                  <span className="font-mono font-semibold">{summary.clearedOfConfirmedPct}%</span>
                </td>
              </tr>
            </tfoot>
          </table>
        </section>

        {/* 3. Heatmap */}
        <section>
          <div className={`flex items-baseline justify-between gap-3 pb-1.5 mb-3 border-b ${borderCol}`}>
            <h2 className={`text-[11px] font-bold uppercase tracking-[0.12em] ${isDark ? "text-slate-200" : "text-slate-900"}`}>
              3. Heatmap
            </h2>
            <div className={`flex items-center gap-2 text-[10px] ${mutedText}`}>
              <span>Low</span>
              <span className="inline-flex h-2 w-20 border border-slate-300 dark:border-[#3A3F47]">
                <span className="flex-1 bg-[#6495C2]/40" />
                <span className="flex-1 bg-[#3B82B4]/60" />
                <span className="flex-1 bg-[#D97706]/70" />
                <span className="flex-1 bg-[#B91C1C]/85" />
              </span>
              <span>High</span>
            </div>
          </div>

          <div className={`relative w-full overflow-hidden border ${borderCol}`}>
            <canvas
              ref={heatmapCanvasRef}
              width={840}
              height={240}
              className="w-full h-auto block"
            />
            {summary.points.length === 0 && (
              <div className={`absolute inset-0 flex items-center justify-center text-xs italic ${mutedText}`}>
                No geo-located FOD coordinates available for heatmap.
              </div>
            )}
          </div>

          {summary.points.length > 0 && (
            <div className={`mt-2 flex flex-wrap justify-between gap-2 text-[11px] font-mono ${mutedText}`}>
              <span>
                SW: {heatmapMeta.minLat.toFixed(5)}, {heatmapMeta.minLon.toFixed(5)}
              </span>
              <span>
                Peak Cell: {heatmapMeta.peakCount} FODs @ {heatmapMeta.peakLat.toFixed(5)},{" "}
                {heatmapMeta.peakLon.toFixed(5)}
              </span>
              <span>
                NE: {heatmapMeta.maxLat.toFixed(5)}, {heatmapMeta.maxLon.toFixed(5)}
              </span>
            </div>
          )}
        </section>

        {/* 4. Biggest FODs */}
        <section>
          <div className={`flex items-baseline justify-between gap-3 pb-1.5 mb-3 border-b ${borderCol}`}>
            <h2 className={`text-[11px] font-bold uppercase tracking-[0.12em] ${isDark ? "text-slate-200" : "text-slate-900"}`}>
              4. Biggest FODs
            </h2>
            <span className={`text-[11px] font-mono ${mutedText}`}>
              Top {top10Biggest.length} by size
            </span>
          </div>

          {top10Biggest.length === 0 ? (
            <p className={`text-xs italic py-4 ${mutedText}`}>No FOD detections recorded.</p>
          ) : (
            <div className="overflow-x-auto">
              <table className={`w-full border-collapse border text-xs ${borderCol}`}>
                <thead>
                  <tr className={`border-b ${headRow}`}>
                    <th className="text-left font-semibold px-3 py-2 w-10">#</th>
                    <th className="text-left font-semibold px-3 py-2 w-24">Frame</th>
                    <th className="text-left font-semibold px-3 py-2 w-20">Group</th>
                    <th className="text-right font-semibold px-3 py-2 w-24">Size</th>
                    <th className="text-left font-semibold px-3 py-2">Class</th>
                    <th className="text-left font-semibold px-3 py-2 w-32">Action</th>
                    <th className="text-left font-semibold px-3 py-2">Coordinates</th>
                  </tr>
                </thead>
                <tbody className={`divide-y ${isDark ? "divide-[#343942]" : "divide-slate-200"}`}>
                  {top10Biggest.map((f, idx) => {
                    const st = normalizeStatus(f);
                    const sm = statusMeta(st);
                    const cls = String(f?.class || f?.className || f?.class_name || "Unknown");
                    const szNum = Number(f?.size);
                    const pt = extractLatLon(f);
                    const imgMission = missionNumber ?? f?.missionId;
                    const imgSrc =
                      imgMission != null && f?.groupId != null && f?.id
                        ? `${config.ImagesBase}/${imgMission}/${f.groupId}/${f.id}.jpg`
                        : "";
                    return (
                      <tr key={f?.id ?? `${f?.groupId}-${idx}`}>
                        <td className={`px-3 py-2 font-mono ${mutedText}`}>{idx + 1}</td>
                        <td className="px-3 py-2">
                          <div
                            className={`w-[76px] h-[52px] overflow-hidden rounded border ${softBorder} ${
                              isDark ? "bg-[#1C1F24]" : "bg-slate-100"
                            }`}
                          >
                            {imgSrc ? (
                              <Image
                                src={imgSrc}
                                localPath={f?.imagePath}
                                alt={`FOD #${f?.groupId ?? idx + 1}`}
                                width={76}
                                height={52}
                                className="w-[76px] h-[52px] object-cover block"
                              />
                            ) : (
                              <div className={`w-full h-full flex items-center justify-center text-[10px] ${mutedText}`}>
                                —
                              </div>
                            )}
                          </div>
                        </td>
                        <td className="px-3 py-2 font-mono font-medium">#{f?.groupId ?? "—"}</td>
                        <td className="px-3 py-2 text-right font-mono font-bold">
                          {isFinite(szNum) && szNum > 0 ? `${szNum.toFixed(1)} mm` : "—"}
                        </td>
                        <td className="px-3 py-2">{cls}</td>
                        <td className="px-3 py-2">
                          <span className="inline-flex items-center gap-1.5">
                            <span className={`h-2 w-2 rounded-full shrink-0 ${sm.dot}`} />
                            <span>{sm.label}</span>
                          </span>
                        </td>
                        <td className={`px-3 py-2 font-mono ${mutedText}`}>
                          {pt ? `${pt.lat.toFixed(5)}, ${pt.lon.toFixed(5)}` : "—"}
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </section>

        {/* Sign-off Footer */}
        <footer className={`pt-8 border-t grid grid-cols-1 sm:grid-cols-2 gap-8 text-xs ${softBorder}`}>
          <div>
            <div className={`border-b pb-6 mb-1.5 ${borderCol}`} />
            <div className={mutedText}>
              Prepared By: <span className={isDark ? "text-slate-200" : "text-slate-800"}>{preparedBy}</span> ({preparedRole})
            </div>
          </div>
          <div>
            <div className={`border-b pb-6 mb-1.5 ${borderCol}`} />
            <div className={mutedText}>
              Reviewed &amp; Approved By (Senior Planner)
            </div>
          </div>
        </footer>
      </article>
    </div>
  );
};

export default MissionReport;
