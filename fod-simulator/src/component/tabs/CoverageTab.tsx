import { useSimulatorStore } from '../../store';
import {
  Grid3x3,
  Play,
  RotateCcw,
  Send,
  StepForward,
  CheckCircle2,
  AlertTriangle,
  MapPin,
} from 'lucide-react';

export default function CoverageTab() {
  const {
    coverageConfig,
    coverageTelemetry,
    coverageBusy,
    telemetry,
    config,
    updateCoverageConfig,
    sendSingleCoverageFrame,
    stepCoverageForward,
    resetCoverageSimStats,
  } = useSimulatorStore();

  const numCams = Math.max(1, Math.min(26, coverageConfig.num_cameras));
  const scanWidthM = numCams * coverageConfig.grid_width_m;
  const perFrameAreaM2 = scanWidthM * coverageConfig.grid_length_m;

  return (
    <div className="flex flex-col gap-6 select-none">
      {/* Top Banner & Swath Config */}
      <div className="grid grid-cols-1 xl:grid-cols-3 gap-6">
        {/* Left 2 cols: Swath & Camera Grid Configuration */}
        <div className="xl:col-span-2 bg-white dark:bg-[#121721] border border-slate-200 dark:border-[#212a3b] rounded-xl p-5 shadow-sm flex flex-col gap-5">
          <div className="flex items-center justify-between flex-wrap gap-3">
            <div className="flex items-center gap-2.5">
              <div className="p-2 rounded-lg bg-emerald-500/10 text-emerald-600 dark:text-emerald-400">
                <Grid3x3 className="w-5 h-5" />
              </div>
              <div>
                <h2 className="text-sm font-bold text-slate-900 dark:text-white">
                  Per-Camera GeoPolygon Scan Generator
                </h2>
                <p className="text-xs text-slate-500 dark:text-slate-400">
                  Each camera scans a {coverageConfig.grid_width_m.toFixed(1)}m ×{' '}
                  {coverageConfig.grid_length_m.toFixed(1)}m grid per captured frame and sends polygons to Car backend.
                </p>
              </div>
            </div>

            {/* Auto-stream toggle */}
            <label className="flex items-center gap-2.5 px-3 py-2 rounded-lg border border-slate-200 dark:border-[#243045] bg-slate-50 dark:bg-[#171e2c] cursor-pointer">
              <input
                type="checkbox"
                checked={coverageConfig.enabled}
                onChange={(e) => updateCoverageConfig({ enabled: e.target.checked })}
                className="accent-emerald-500 w-4 h-4"
              />
              <span className="text-xs font-semibold text-slate-700 dark:text-slate-200 flex items-center gap-1.5">
                <Play className="w-3.5 h-3.5 text-emerald-500" />
                Auto-Stream with Simulation
              </span>
            </label>
          </div>

          {/* Camera Count Slider & Swath Summary */}
          <div className="bg-slate-50 dark:bg-[#0e131d] border border-slate-200 dark:border-[#1e2738] rounded-xl p-4 flex flex-col gap-3">
            <div className="flex items-center justify-between gap-4 flex-wrap">
              <div>
                <span className="text-xs font-semibold text-slate-700 dark:text-slate-200">
                  Active Scan Cameras (1m Grid per Camera)
                </span>
                <p className="text-[11px] text-slate-500 dark:text-slate-400 mt-0.5">
                  Scan Area Width = <strong className="text-emerald-600 dark:text-emerald-400 font-mono">{scanWidthM.toFixed(1)} m</strong>{' '}
                  ({numCams} × {coverageConfig.grid_width_m.toFixed(1)}m) ·{' '}
                  <strong className="font-mono">{perFrameAreaM2.toFixed(1)} m²</strong> per batch
                </p>
              </div>
              <div className="flex items-center gap-2">
                <input
                  type="number"
                  min={1}
                  max={26}
                  value={numCams}
                  onChange={(e) => {
                    const val = Math.max(1, Math.min(26, Number(e.target.value) || 1));
                    updateCoverageConfig({ num_cameras: val });
                  }}
                  className="w-16 px-2.5 py-1.5 text-center font-mono text-sm font-bold rounded-lg bg-white dark:bg-[#161e2e] border border-slate-300 dark:border-[#2a3852] text-slate-900 dark:text-white"
                />
                <span className="text-xs font-mono text-slate-500 dark:text-slate-400">/ 26 cams</span>
              </div>
            </div>

            <input
              type="range"
              min={1}
              max={26}
              step={1}
              value={numCams}
              onChange={(e) => updateCoverageConfig({ num_cameras: Number(e.target.value) })}
              className="w-full accent-emerald-500 cursor-pointer"
            />

            {/* Visual Swath Strip */}
            <div className="pt-1">
              <div className="text-[10px] uppercase tracking-wider font-semibold text-slate-400 mb-1.5 flex justify-between">
                <span>Left ({(-scanWidthM / 2).toFixed(1)}m)</span>
                <span>Vehicle Centerline (0.0m)</span>
                <span>Right (+{(scanWidthM / 2).toFixed(1)}m)</span>
              </div>
              <div className="flex items-center gap-1 w-full overflow-x-auto pb-1">
                {Array.from({ length: numCams }).map((_, idx) => (
                  <div
                    key={idx}
                    className="flex-1 min-w-[26px] h-8 rounded bg-emerald-500/20 border border-emerald-500/50 flex flex-col items-center justify-center text-[10px] font-mono text-emerald-700 dark:text-emerald-300"
                    title={`Camera #${idx + 1}: ${coverageConfig.grid_width_m.toFixed(1)}m × ${coverageConfig.grid_length_m.toFixed(1)}m`}
                  >
                    <span className="font-bold leading-none">C{idx + 1}</span>
                    <span className="text-[9px] opacity-80 leading-none mt-0.5">
                      {coverageConfig.grid_width_m.toFixed(0)}m
                    </span>
                  </div>
                ))}
              </div>
            </div>
          </div>

          {/* Numeric Parameters */}
          <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
            <label className="flex flex-col gap-1.5 text-xs">
              <span className="font-semibold text-slate-600 dark:text-slate-300">
                Frame Length (m)
              </span>
              <input
                type="number"
                min={0.5}
                max={5.0}
                step={0.25}
                value={coverageConfig.grid_length_m}
                onChange={(e) =>
                  updateCoverageConfig({
                    grid_length_m: Math.max(0.25, Math.min(10, Number(e.target.value) || 1)),
                  })
                }
                className="px-3 py-2 rounded-lg bg-slate-50 dark:bg-[#0e131d] border border-slate-200 dark:border-[#243045] font-mono text-slate-900 dark:text-white"
              />
            </label>

            <label className="flex flex-col gap-1.5 text-xs">
              <span className="font-semibold text-slate-600 dark:text-slate-300">
                Capture Rate (Hz)
              </span>
              <input
                type="number"
                min={0.5}
                max={10.0}
                step={0.5}
                value={coverageConfig.capture_hz}
                onChange={(e) =>
                  updateCoverageConfig({
                    capture_hz: Math.max(0.5, Math.min(10, Number(e.target.value) || 2)),
                  })
                }
                className="px-3 py-2 rounded-lg bg-slate-50 dark:bg-[#0e131d] border border-slate-200 dark:border-[#243045] font-mono text-slate-900 dark:text-white"
              />
            </label>

            <label className="flex flex-col gap-1.5 text-xs">
              <span className="font-semibold text-slate-600 dark:text-slate-300">
                Forward Offset (m)
              </span>
              <input
                type="number"
                min={-10}
                max={20}
                step={0.5}
                value={coverageConfig.forward_offset_m}
                onChange={(e) =>
                  updateCoverageConfig({ forward_offset_m: Number(e.target.value) || 0 })
                }
                className="px-3 py-2 rounded-lg bg-slate-50 dark:bg-[#0e131d] border border-slate-200 dark:border-[#243045] font-mono text-slate-900 dark:text-white"
              />
            </label>
          </div>

          {/* Manual Controls */}
          <div className="flex items-center justify-between flex-wrap gap-3 pt-2 border-t border-slate-200 dark:border-[#1e2738]">
            <div className="text-xs text-slate-500 dark:text-slate-400 flex items-center gap-1.5 font-mono">
              <MapPin className="w-3.5 h-3.5 text-indigo-400" />
              <span>
                Pose: {telemetry.current_lat.toFixed(6)}, {telemetry.current_lon.toFixed(6)} ·{' '}
                {telemetry.current_heading.toFixed(0)}°
              </span>
            </div>

            <div className="flex items-center gap-2.5 flex-wrap">
              <button
                type="button"
                disabled={coverageBusy}
                onClick={sendSingleCoverageFrame}
                className="flex items-center gap-1.5 px-3.5 py-2 rounded-lg text-xs font-semibold bg-emerald-600 hover:bg-emerald-500 disabled:opacity-50 text-white shadow-sm cursor-pointer transition-colors"
              >
                <Send className="w-3.5 h-3.5" />
                Capture &amp; Send 1 Frame
              </button>

              <button
                type="button"
                disabled={coverageBusy}
                onClick={() => stepCoverageForward(coverageConfig.grid_length_m || 1.0)}
                className="flex items-center gap-1.5 px-3.5 py-2 rounded-lg text-xs font-semibold bg-cyan-600 hover:bg-cyan-500 disabled:opacity-50 text-white shadow-sm cursor-pointer transition-colors"
              >
                <StepForward className="w-3.5 h-3.5" />
                Advance {coverageConfig.grid_length_m.toFixed(1)}m &amp; Send
              </button>

              <button
                type="button"
                onClick={resetCoverageSimStats}
                className="flex items-center gap-1.5 px-3 py-2 rounded-lg text-xs font-semibold bg-slate-100 hover:bg-slate-200 dark:bg-[#192130] dark:hover:bg-[#232f45] text-slate-700 dark:text-slate-200 border border-slate-200 dark:border-[#27354d] cursor-pointer transition-colors"
              >
                <RotateCcw className="w-3.5 h-3.5" />
                Reset Stats
              </button>
            </div>
          </div>
        </div>

        {/* Right col: Car Backend Merge Telemetry */}
        <div className="bg-white dark:bg-[#121721] border border-slate-200 dark:border-[#212a3b] rounded-xl p-5 shadow-sm flex flex-col justify-between gap-4">
          <div className="flex items-center justify-between">
            <h3 className="text-sm font-bold text-slate-900 dark:text-white">
              Car Backend Merge Status
            </h3>
            <span
              className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[11px] font-semibold ${
                coverageTelemetry.last_status === 'Committed'
                  ? 'bg-emerald-500/15 text-emerald-600 dark:text-emerald-400'
                  : coverageTelemetry.last_status === 'Idle'
                  ? 'bg-slate-500/15 text-slate-500 dark:text-slate-400'
                  : 'bg-rose-500/15 text-rose-600 dark:text-rose-400'
              }`}
            >
              {coverageTelemetry.last_status === 'Committed' ? (
                <CheckCircle2 className="w-3 h-3" />
              ) : coverageTelemetry.last_status !== 'Idle' ? (
                <AlertTriangle className="w-3 h-3" />
              ) : null}
              {coverageTelemetry.last_status}
            </span>
          </div>

          <div className="grid grid-cols-2 gap-3 text-xs">
            <div className="p-3 rounded-lg bg-slate-50 dark:bg-[#0e131d] border border-slate-200/80 dark:border-[#1e2738]">
              <div className="text-[11px] text-slate-500 dark:text-slate-400">Target Endpoint</div>
              <div className="font-mono font-semibold text-slate-800 dark:text-slate-200 truncate mt-0.5">
                {config.grpc_endpoint}
              </div>
            </div>

            <div className="p-3 rounded-lg bg-slate-50 dark:bg-[#0e131d] border border-slate-200/80 dark:border-[#1e2738]">
              <div className="text-[11px] text-slate-500 dark:text-slate-400">Active Mission</div>
              <div className="font-mono font-bold text-slate-900 dark:text-white mt-0.5">
                {coverageTelemetry.active_mission_id > 0
                  ? `#${coverageTelemetry.active_mission_id}`
                  : 'Auto (Active)'}
              </div>
            </div>

            <div className="p-3 rounded-lg bg-emerald-500/10 border border-emerald-500/30">
              <div className="text-[11px] text-emerald-700 dark:text-emerald-300">
                Merged Covered Area
              </div>
              <div className="font-mono text-base font-bold text-emerald-700 dark:text-emerald-300 mt-0.5">
                {coverageTelemetry.covered_area_sq_m.toFixed(1)} m²
              </div>
            </div>

            <div className="p-3 rounded-lg bg-slate-50 dark:bg-[#0e131d] border border-slate-200/80 dark:border-[#1e2738]">
              <div className="text-[11px] text-slate-500 dark:text-slate-400">
                Car Processed Polygons
              </div>
              <div className="font-mono text-base font-bold text-slate-900 dark:text-white mt-0.5">
                {coverageTelemetry.processed_frames}
              </div>
            </div>

            <div className="p-3 rounded-lg bg-slate-50 dark:bg-[#0e131d] border border-slate-200/80 dark:border-[#1e2738]">
              <div className="text-[11px] text-slate-500 dark:text-slate-400">Batches / Sent</div>
              <div className="font-mono font-semibold text-slate-800 dark:text-slate-200 mt-0.5">
                {coverageTelemetry.batches_sent} / {coverageTelemetry.polygons_sent}
              </div>
            </div>

            <div className="p-3 rounded-lg bg-slate-50 dark:bg-[#0e131d] border border-slate-200/80 dark:border-[#1e2738]">
              <div className="text-[11px] text-slate-500 dark:text-slate-400">
                Accepted / Dup / Rej
              </div>
              <div className="font-mono font-semibold text-slate-800 dark:text-slate-200 mt-0.5">
                {coverageTelemetry.polygons_accepted} / {coverageTelemetry.polygons_duplicate} /{' '}
                {coverageTelemetry.polygons_rejected}
              </div>
            </div>
          </div>

          {coverageTelemetry.last_error && (
            <div className="p-2.5 rounded-lg bg-rose-500/10 border border-rose-500/30 text-[11px] text-rose-600 dark:text-rose-300 break-words">
              {coverageTelemetry.last_error}
            </div>
          )}
        </div>
      </div>

      {/* Latest Batch Per-Camera Polygons Table */}
      <div className="bg-white dark:bg-[#121721] border border-slate-200 dark:border-[#212a3b] rounded-xl p-5 shadow-sm">
        <div className="flex items-center justify-between mb-3">
          <h3 className="text-sm font-bold text-slate-900 dark:text-white">
            Latest Generated Frame GeoPolygons ({coverageTelemetry.last_batch_footprints.length} cameras)
          </h3>
          {coverageTelemetry.last_updated_ms > 0 && (
            <span className="text-xs font-mono text-slate-500 dark:text-slate-400">
              {new Date(coverageTelemetry.last_updated_ms).toLocaleTimeString()}
            </span>
          )}
        </div>

        {coverageTelemetry.last_batch_footprints.length === 0 ? (
          <div className="py-8 text-center text-xs text-slate-500 dark:text-slate-400">
            No coverage frames sent yet. Click <strong>Capture &amp; Send 1 Frame</strong> or enable{' '}
            <strong>Auto-Stream with Simulation</strong> and start the simulator.
          </div>
        ) : (
          <div className="overflow-x-auto max-h-72 overflow-y-auto border border-slate-200 dark:border-[#1e2738] rounded-lg">
            <table className="w-full text-left text-xs">
              <thead className="bg-slate-50 dark:bg-[#0e131d] text-slate-500 dark:text-slate-400 uppercase text-[10px] sticky top-0">
                <tr>
                  <th className="px-3 py-2">Camera</th>
                  <th className="px-3 py-2">Frame ID</th>
                  <th className="px-3 py-2">GeoPolygon Ring ([lon, lat])</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-200 dark:divide-[#1e2738]">
                {coverageTelemetry.last_batch_footprints.map((fp) => (
                  <tr key={fp.frame_id} className="hover:bg-slate-50/70 dark:hover:bg-[#161e2e]">
                    <td className="px-3 py-2 font-mono font-bold text-emerald-600 dark:text-emerald-400 whitespace-nowrap">
                      {fp.cam_id}
                    </td>
                    <td className="px-3 py-2 font-mono text-slate-600 dark:text-slate-300 whitespace-nowrap">
                      {fp.frame_id}
                    </td>
                    <td className="px-3 py-2 font-mono text-[11px] text-slate-700 dark:text-slate-300">
                      {fp.ring
                        .slice(0, 4)
                        .map(([lon, lat]) => `[${lon.toFixed(6)}, ${lat.toFixed(6)}]`)
                        .join(' → ')}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>
    </div>
  );
}
