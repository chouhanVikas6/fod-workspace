import { useEffect, useState, useCallback } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Radio, Satellite, Cpu, Activity, RefreshCw, AlertTriangle } from 'lucide-react';

export type GpsBusRole = 'base' | 'rover' | 'both';
export type GpsScenario = 'no_fix' | 'gnss2d3d' | 'rtk_float' | 'rtk_fixed';

export interface GpsBusConfig {
  enabled: boolean;
  role: GpsBusRole;
  scenario: GpsScenario;
  dgps_mode: boolean;
  auto_rtcm_upgrade: boolean;
  rate_hz: number;
  emit_nmea: boolean;
  emit_ubx: boolean;
  use_custom_hdop: boolean;
  custom_hdop: number;
  use_custom_error_m: boolean;
  custom_error_m: number;
  satellites: number;
  follow_sim_route: boolean;
  static_lat: number;
  static_lon: number;
  static_alt_m: number;
  static_heading_deg: number;
  static_speed_kmh: number;
  base_lat: number;
  base_lon: number;
  base_alt_m: number;
  base_survey_in: boolean;
  base_rtcm_rate_hz: number;
}

export interface GpsBusStatus {
  running: boolean;
  role: GpsBusRole;
  base_port_path: string | null;
  rover_port_path: string | null;
  tablet_port_path: string | null;
  base_pty_target: string | null;
  rover_pty_target: string | null;
  tablet_pty_target: string | null;
  effective_scenario: GpsScenario;
  current_lat: number;
  current_lon: number;
  current_alt_m: number;
  current_hdop: number;
  current_error_m: number;
  satellites: number;
  last_gga: string;
  last_rmc: string;
  ubx_frames_sent: number;
  nmea_sentences_sent: number;
  rtcm_frames_sent: number;
  rtcm_frames_received: number;
  mon_ver_replies: number;
  cfg_acks_sent: number;
  error: string | null;
}

const SCENARIO_PRESETS: Array<{
  id: GpsScenario;
  label: string;
  gga: string;
  rmc: string;
  hdop: string;
  error: string;
  accent: string;
}> = [
  {
    id: 'no_fix',
    label: 'No Fix',
    gga: 'Quality 0',
    rmc: 'Mode V (Void)',
    hdop: '99.9',
    error: 'Invalid / stale',
    accent: 'rose',
  },
  {
    id: 'gnss2d3d',
    label: '2D / 3D GNSS (DGPS)',
    gga: 'Quality 1 or 2',
    rmc: 'Mode A / D',
    hdop: '1.8 – 3.5',
    error: '~1.5 m – 5.0 m',
    accent: 'amber',
  },
  {
    id: 'rtk_float',
    label: 'RTK Float',
    gga: 'Quality 5',
    rmc: 'Mode F',
    hdop: '0.9 – 1.4',
    error: '~0.2 m – 0.8 m',
    accent: 'sky',
  },
  {
    id: 'rtk_fixed',
    label: 'RTK Fixed',
    gga: 'Quality 4',
    rmc: 'Mode R',
    hdop: '0.5 – 0.7',
    error: '1 – 3 cm',
    accent: 'emerald',
  },
];

export default function GpsBusTab() {
  const [cfg, setCfg] = useState<GpsBusConfig | null>(null);
  const [status, setStatus] = useState<GpsBusStatus | null>(null);

  const pollState = useCallback(async () => {
    try {
      const [c, s] = await invoke<[GpsBusConfig, GpsBusStatus]>('get_gps_bus_state');
      setCfg((prev) => prev ?? c);
      setStatus(s);
    } catch (e) {
      console.error('Failed to poll GPS bus state:', e);
    }
  }, []);

  useEffect(() => {
    pollState();
    const id = setInterval(pollState, 500);
    return () => clearInterval(id);
  }, [pollState]);

  const applyConfig = async (next: GpsBusConfig) => {
    setCfg(next);
    try {
      const updated = await invoke<GpsBusStatus>('update_gps_bus_config', { gpsBus: next });
      setStatus(updated);
    } catch (e) {
      console.error('Failed to update GPS bus config:', e);
    }
  };

  if (!cfg || !status) {
    return (
      <div className="flex items-center justify-center h-48 text-xs text-slate-400">
        Loading virtual u-blox ZED-X20P bus state...
      </div>
    );
  }

  const showBase = cfg.role === 'base' || cfg.role === 'both';
  const showRover = cfg.role === 'rover' || cfg.role === 'both';

  return (
    <div className="space-y-6 max-w-6xl mx-auto">
      {/* Top Status & Role Bar */}
      <div className="bg-white dark:bg-[#0f1623] border border-slate-200 dark:border-[#1e293b] rounded-xl p-5 shadow-sm">
        <div className="flex flex-wrap items-center justify-between gap-4">
          <div className="flex items-center gap-3">
            <div className="p-2.5 rounded-lg bg-cyan-500/10 border border-cyan-500/30">
              <Satellite className="w-5 h-5 text-cyan-600 dark:text-cyan-400" />
            </div>
            <div>
              <div className="flex items-center gap-2">
                <h2 className="text-sm font-bold text-slate-800 dark:text-slate-100">
                  Virtual u-blox ZED-X20P Serial Bus
                </h2>
                <span
                  className={`text-[10px] font-mono px-2 py-0.5 rounded-full border ${
                    status.running
                      ? 'bg-emerald-500/10 text-emerald-600 dark:text-emerald-400 border-emerald-500/30'
                      : 'bg-slate-200 dark:bg-slate-800 text-slate-500 border-slate-300 dark:border-slate-700'
                  }`}
                >
                  {status.running ? 'CASTING ON VIRTUAL USB' : 'STOPPED'}
                </span>
              </div>
              <p className="text-xs text-slate-500 dark:text-slate-400 mt-0.5">
                Emulates real ZED-X20P hardware over raw PTY symlinks. Close simulator &amp; plug in real USB in production.
              </p>
            </div>
          </div>

          <div className="flex items-center gap-3">
            <label className="flex items-center gap-2 text-xs font-semibold cursor-pointer">
              <input
                type="checkbox"
                checked={cfg.enabled}
                onChange={(e) => applyConfig({ ...cfg, enabled: e.target.checked })}
                className="w-4 h-4 accent-cyan-500 rounded cursor-pointer"
              />
              <span>Bus Active</span>
            </label>
          </div>
        </div>

        {status.error && (
          <div className="mt-3 p-2.5 rounded-lg bg-rose-500/10 border border-rose-500/30 text-xs text-rose-600 dark:text-rose-300 flex items-center gap-2">
            <AlertTriangle className="w-4 h-4 shrink-0" />
            <span>{status.error}</span>
          </div>
        )}

        {/* Role Selector & Active Bus Paths */}
        <div className="grid grid-cols-1 md:grid-cols-3 gap-3 mt-4">
          {(
            [
              {
                id: 'base' as GpsBusRole,
                title: 'RTK Base (ATC)',
                desc: 'Casts UBX + RTCM3 (1005/1074/1094/1124) on /tmp/zoid-rtk-base',
              },
              {
                id: 'rover' as GpsBusRole,
                title: 'RTK Rover (Car + Tablet)',
                desc: 'Casts UBX NAV-PVT + $GNGGA/$GNRMC on /tmp/zoid-rtk-rover (Car) and /tmp/zoid-rtk-tablet (Desktop)',
              },
              {
                id: 'both' as GpsBusRole,
                title: 'Both (Base + Rover)',
                desc: 'Runs both virtual buses simultaneously for single-PC testing',
              },
            ] as const
          ).map((item) => {
            const active = cfg.role === item.id;
            return (
              <button
                key={item.id}
                onClick={() => applyConfig({ ...cfg, role: item.id })}
                className={`text-left p-3 rounded-lg border transition-all cursor-pointer ${
                  active
                    ? 'border-cyan-500 bg-cyan-50/70 dark:bg-cyan-950/30 text-slate-900 dark:text-white'
                    : 'border-slate-200 dark:border-[#1e293b] hover:border-slate-300 dark:hover:border-slate-700 text-slate-600 dark:text-slate-300'
                }`}
              >
                <div className="text-xs font-bold flex items-center gap-1.5">
                  <Radio className="w-3.5 h-3.5 text-cyan-500" />
                  {item.title}
                </div>
                <div className="text-[11px] text-slate-500 dark:text-slate-400 mt-1">{item.desc}</div>
              </button>
            );
          })}
        </div>

        {/* Active Virtual Port Readout */}
        <div className="grid grid-cols-1 md:grid-cols-3 gap-3 mt-4 font-mono text-[11px]">
          <div className="p-2.5 rounded-lg bg-slate-50 dark:bg-[#080c14] border border-slate-200 dark:border-[#1e293b] flex items-center justify-between gap-2">
            <span className="text-slate-500 shrink-0">Base Bus (ATC):</span>
            <span className={status.base_port_path ? 'text-emerald-600 dark:text-emerald-400 truncate' : 'text-slate-400'}>
              {status.base_port_path
                ? `${status.base_port_path} → ${status.base_pty_target ?? ''}`
                : 'inactive'}
            </span>
          </div>
          <div className="p-2.5 rounded-lg bg-slate-50 dark:bg-[#080c14] border border-slate-200 dark:border-[#1e293b] flex items-center justify-between gap-2">
            <span className="text-slate-500 shrink-0">Rover Bus (Car):</span>
            <span className={status.rover_port_path ? 'text-emerald-600 dark:text-emerald-400 truncate' : 'text-slate-400'}>
              {status.rover_port_path
                ? `${status.rover_port_path} → ${status.rover_pty_target ?? ''}`
                : 'inactive'}
            </span>
          </div>
          <div className="p-2.5 rounded-lg bg-slate-50 dark:bg-[#080c14] border border-slate-200 dark:border-[#1e293b] flex items-center justify-between gap-2">
            <span className="text-slate-500 shrink-0">Tablet Bus (Collector):</span>
            <span className={status.tablet_port_path ? 'text-emerald-600 dark:text-emerald-400 truncate' : 'text-slate-400'}>
              {status.tablet_port_path
                ? `${status.tablet_port_path} → ${status.tablet_pty_target ?? ''}`
                : 'inactive'}
            </span>
          </div>
        </div>
      </div>

      {/* Rover Fix Scenario Selector */}
      {showRover && (
        <div className="bg-white dark:bg-[#0f1623] border border-slate-200 dark:border-[#1e293b] rounded-xl p-5 shadow-sm space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h3 className="text-xs font-bold uppercase tracking-wider text-slate-500 dark:text-slate-400">
              Rover GNSS / RTK Fix Scenario
            </h3>
            <div className="flex items-center gap-4 text-xs">
              <label className="flex items-center gap-1.5 cursor-pointer">
                <input
                  type="checkbox"
                  checked={cfg.auto_rtcm_upgrade}
                  onChange={(e) => applyConfig({ ...cfg, auto_rtcm_upgrade: e.target.checked })}
                  className="accent-cyan-500"
                />
                <span>Auto-upgrade when RTCM3 received</span>
              </label>
              <label className="flex items-center gap-1.5 cursor-pointer">
                <input
                  type="checkbox"
                  checked={cfg.dgps_mode}
                  onChange={(e) => applyConfig({ ...cfg, dgps_mode: e.target.checked })}
                  className="accent-amber-500"
                />
                <span>DGPS (Quality 2 / Mode D)</span>
              </label>
            </div>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3">
            {SCENARIO_PRESETS.map((sc) => {
              const selected = cfg.scenario === sc.id;
              const effective = status.effective_scenario === sc.id;
              return (
                <button
                  key={sc.id}
                  onClick={() => applyConfig({ ...cfg, scenario: sc.id })}
                  className={`text-left p-3.5 rounded-lg border transition-all cursor-pointer ${
                    selected
                      ? 'border-cyan-500 bg-cyan-50/70 dark:bg-cyan-950/30 ring-1 ring-cyan-500/40'
                      : 'border-slate-200 dark:border-[#1e293b] hover:border-slate-300 dark:hover:border-slate-700'
                  }`}
                >
                  <div className="flex items-center justify-between">
                    <span className="text-xs font-bold text-slate-800 dark:text-slate-100">{sc.label}</span>
                    {effective && (
                      <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-emerald-500/15 text-emerald-600 dark:text-emerald-400">
                        ACTIVE
                      </span>
                    )}
                  </div>
                  <div className="mt-2 space-y-0.5 text-[11px] font-mono text-slate-500 dark:text-slate-400">
                    <div>$GNGGA: {sc.gga}</div>
                    <div>$GNRMC: {sc.rmc}</div>
                    <div>HDOP: {sc.hdop}</div>
                    <div>Error: {sc.error}</div>
                  </div>
                </button>
              );
            })}
          </div>

          {/* Dynamic Parameters */}
          <div className="grid grid-cols-1 md:grid-cols-3 gap-4 pt-2 border-t border-slate-200 dark:border-[#1e293b]">
            <div className="space-y-3">
              <div>
                <div className="flex justify-between text-xs mb-1">
                  <span className="text-slate-500">Output Rate</span>
                  <span className="font-mono font-semibold">{cfg.rate_hz.toFixed(0)} Hz</span>
                </div>
                <input
                  type="range"
                  min={1}
                  max={10}
                  step={1}
                  value={cfg.rate_hz}
                  onChange={(e) => applyConfig({ ...cfg, rate_hz: Number(e.target.value) })}
                  className="w-full accent-cyan-500"
                />
              </div>

              <div>
                <div className="flex justify-between text-xs mb-1">
                  <span className="text-slate-500">Satellites (SV)</span>
                  <span className="font-mono font-semibold">{cfg.satellites}</span>
                </div>
                <input
                  type="range"
                  min={0}
                  max={32}
                  step={1}
                  value={cfg.satellites}
                  onChange={(e) => applyConfig({ ...cfg, satellites: Number(e.target.value) })}
                  className="w-full accent-cyan-500"
                />
              </div>
            </div>

            <div className="space-y-3">
              <div>
                <label className="flex items-center justify-between text-xs mb-1 cursor-pointer">
                  <span className="flex items-center gap-1.5">
                    <input
                      type="checkbox"
                      checked={cfg.use_custom_hdop}
                      onChange={(e) => applyConfig({ ...cfg, use_custom_hdop: e.target.checked })}
                      className="accent-cyan-500"
                    />
                    <span className="text-slate-500">Custom HDOP</span>
                  </span>
                  <span className="font-mono font-semibold">{cfg.custom_hdop.toFixed(2)}</span>
                </label>
                <input
                  type="range"
                  min={0.4}
                  max={10.0}
                  step={0.1}
                  disabled={!cfg.use_custom_hdop}
                  value={cfg.custom_hdop}
                  onChange={(e) => applyConfig({ ...cfg, custom_hdop: Number(e.target.value) })}
                  className="w-full accent-cyan-500 disabled:opacity-40"
                />
              </div>

              <div>
                <label className="flex items-center justify-between text-xs mb-1 cursor-pointer">
                  <span className="flex items-center gap-1.5">
                    <input
                      type="checkbox"
                      checked={cfg.use_custom_error_m}
                      onChange={(e) => applyConfig({ ...cfg, use_custom_error_m: e.target.checked })}
                      className="accent-cyan-500"
                    />
                    <span className="text-slate-500">Custom Pos Error (m)</span>
                  </span>
                  <span className="font-mono font-semibold">{cfg.custom_error_m.toFixed(3)} m</span>
                </label>
                <input
                  type="range"
                  min={0.005}
                  max={10.0}
                  step={0.01}
                  disabled={!cfg.use_custom_error_m}
                  value={cfg.custom_error_m}
                  onChange={(e) => applyConfig({ ...cfg, custom_error_m: Number(e.target.value) })}
                  className="w-full accent-cyan-500 disabled:opacity-40"
                />
              </div>
            </div>

            <div className="space-y-2 text-xs">
              <label className="flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={cfg.emit_nmea}
                  onChange={(e) => applyConfig({ ...cfg, emit_nmea: e.target.checked })}
                  className="accent-cyan-500"
                />
                <span>Emit NMEA ($GNGGA + $GNRMC)</span>
              </label>
              <label className="flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={cfg.emit_ubx}
                  onChange={(e) => applyConfig({ ...cfg, emit_ubx: e.target.checked })}
                  className="accent-cyan-500"
                />
                <span>Emit UBX Binary (NAV-PVT)</span>
              </label>
              <label className="flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={cfg.follow_sim_route}
                  onChange={(e) => applyConfig({ ...cfg, follow_sim_route: e.target.checked })}
                  className="accent-cyan-500"
                />
                <span>Follow Location Tab Route</span>
              </label>
            </div>
          </div>

          {/* Static Rover Coordinates (when not following route) */}
          {!cfg.follow_sim_route && (
            <div className="grid grid-cols-2 sm:grid-cols-5 gap-3 pt-3 border-t border-slate-200 dark:border-[#1e293b] text-xs">
              {(
                [
                  ['Static Lat', 'static_lat'],
                  ['Static Lon', 'static_lon'],
                  ['Alt (m)', 'static_alt_m'],
                  ['Heading (°)', 'static_heading_deg'],
                  ['Speed (km/h)', 'static_speed_kmh'],
                ] as const
              ).map(([label, key]) => (
                <label key={key} className="block">
                  <span className="text-[11px] text-slate-500">{label}</span>
                  <input
                    type="number"
                    step="any"
                    value={cfg[key]}
                    onChange={(e) => applyConfig({ ...cfg, [key]: Number(e.target.value) })}
                    className="mt-1 w-full px-2 py-1.5 rounded bg-slate-50 dark:bg-[#080c14] border border-slate-200 dark:border-[#1e293b] font-mono text-xs"
                  />
                </label>
              ))}
            </div>
          )}
        </div>
      )}

      {/* Base Station Settings (ATC) */}
      {showBase && (
        <div className="bg-white dark:bg-[#0f1623] border border-slate-200 dark:border-[#1e293b] rounded-xl p-5 shadow-sm space-y-3">
          <div className="flex items-center justify-between">
            <h3 className="text-xs font-bold uppercase tracking-wider text-slate-500 dark:text-slate-400">
              ATC Base Station Emulation (ZED-X20P + RTCM3)
            </h3>
            <label className="flex items-center gap-2 text-xs cursor-pointer">
              <input
                type="checkbox"
                checked={cfg.base_survey_in}
                onChange={(e) => applyConfig({ ...cfg, base_survey_in: e.target.checked })}
                className="accent-cyan-500"
              />
              <span>Simulate 60s Survey-In</span>
            </label>
          </div>
          <div className="grid grid-cols-2 sm:grid-cols-4 gap-3 text-xs">
            {(
              [
                ['Base Lat', 'base_lat'],
                ['Base Lon', 'base_lon'],
                ['Base Alt (m)', 'base_alt_m'],
                ['RTCM3 Rate (Hz)', 'base_rtcm_rate_hz'],
              ] as const
            ).map(([label, key]) => (
              <label key={key} className="block">
                <span className="text-[11px] text-slate-500">{label}</span>
                <input
                  type="number"
                  step={key === 'base_rtcm_rate_hz' ? 1 : 'any'}
                  min={key === 'base_rtcm_rate_hz' ? 1 : undefined}
                  max={key === 'base_rtcm_rate_hz' ? 5 : undefined}
                  value={cfg[key]}
                  onChange={(e) => applyConfig({ ...cfg, [key]: Number(e.target.value) })}
                  className="mt-1 w-full px-2 py-1.5 rounded bg-slate-50 dark:bg-[#080c14] border border-slate-200 dark:border-[#1e293b] font-mono text-xs"
                />
              </label>
            ))}
          </div>
        </div>
      )}

      {/* Live Stream Diagnostics & Raw NMEA Preview */}
      <div className="bg-white dark:bg-[#0f1623] border border-slate-200 dark:border-[#1e293b] rounded-xl p-5 shadow-sm space-y-4">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Activity className="w-4 h-4 text-emerald-500" />
            <h3 className="text-xs font-bold uppercase tracking-wider text-slate-500 dark:text-slate-400">
              Live Virtual Bus Diagnostics
            </h3>
          </div>
          <button
            onClick={pollState}
            className="flex items-center gap-1 text-[11px] text-slate-500 hover:text-cyan-500 cursor-pointer"
          >
            <RefreshCw className="w-3 h-3" />
            Refresh
          </button>
        </div>

        <div className="grid grid-cols-2 sm:grid-cols-4 lg:grid-cols-6 gap-2.5 font-mono text-xs">
          <div className="p-2.5 rounded-lg bg-slate-50 dark:bg-[#080c14] border border-slate-200 dark:border-[#1e293b]">
            <div className="text-[10px] text-slate-500">LAT / LON</div>
            <div className="mt-0.5 font-semibold text-[11px]">
              {status.current_lat.toFixed(6)}, {status.current_lon.toFixed(6)}
            </div>
          </div>
          <div className="p-2.5 rounded-lg bg-slate-50 dark:bg-[#080c14] border border-slate-200 dark:border-[#1e293b]">
            <div className="text-[10px] text-slate-500">HDOP / ERR</div>
            <div className="mt-0.5 font-semibold">
              {status.current_hdop.toFixed(2)} / {status.current_error_m.toFixed(3)}m
            </div>
          </div>
          <div className="p-2.5 rounded-lg bg-slate-50 dark:bg-[#080c14] border border-slate-200 dark:border-[#1e293b]">
            <div className="text-[10px] text-slate-500">UBX / NMEA TX</div>
            <div className="mt-0.5 font-semibold">
              {status.ubx_frames_sent} / {status.nmea_sentences_sent}
            </div>
          </div>
          <div className="p-2.5 rounded-lg bg-slate-50 dark:bg-[#080c14] border border-slate-200 dark:border-[#1e293b]">
            <div className="text-[10px] text-slate-500">RTCM3 TX / RX</div>
            <div className="mt-0.5 font-semibold">
              {status.rtcm_frames_sent} / {status.rtcm_frames_received}
            </div>
          </div>
          <div className="p-2.5 rounded-lg bg-slate-50 dark:bg-[#080c14] border border-slate-200 dark:border-[#1e293b]">
            <div className="text-[10px] text-slate-500">MON-VER REPLIES</div>
            <div className="mt-0.5 font-semibold text-cyan-600 dark:text-cyan-400">
              {status.mon_ver_replies}
            </div>
          </div>
          <div className="p-2.5 rounded-lg bg-slate-50 dark:bg-[#080c14] border border-slate-200 dark:border-[#1e293b]">
            <div className="text-[10px] text-slate-500">CFG-VALSET ACKS</div>
            <div className="mt-0.5 font-semibold text-emerald-600 dark:text-emerald-400">
              {status.cfg_acks_sent}
            </div>
          </div>
        </div>

        <div className="p-3 rounded-lg bg-slate-950 text-emerald-400 font-mono text-[11px] space-y-1 overflow-x-auto border border-slate-800">
          <div className="text-[10px] text-slate-500 flex items-center gap-1.5">
            <Cpu className="w-3 h-3" />
            <span>LAST EMITTED NMEA-0183 SENTENCES</span>
          </div>
          <div>{status.last_gga || '(waiting for $GNGGA...)'}</div>
          <div>{status.last_rmc || '(waiting for $GNRMC...)'}</div>
        </div>
      </div>
    </div>
  );
}
