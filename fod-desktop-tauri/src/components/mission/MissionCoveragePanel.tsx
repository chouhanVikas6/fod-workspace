import React from 'react';
import { useSelector } from 'react-redux';
import type { RootState } from '@/store';
import type { CoverageState } from '@/types/coverage';

function formatArea(areaSqM: number): string {
  if (!Number.isFinite(areaSqM) || areaSqM <= 0) return '0 m²';
  if (areaSqM >= 10_000) {
    return `${(areaSqM / 10_000).toFixed(2)} ha (${Math.round(areaSqM).toLocaleString()} m²)`;
  }
  return `${areaSqM.toFixed(1)} m²`;
}

function formatTimestamp(ts: number | null): string {
  if (!ts || !Number.isFinite(ts)) return '—';
  return new Date(ts).toLocaleTimeString([], {
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
  });
}

const STATUS_LABEL: Record<CoverageState['status'], { text: string; cls: string }> = {
  idle: { text: 'Idle', cls: 'text-slate-400' },
  awaiting_footprints: { text: 'Awaiting Footprints', cls: 'text-amber-400' },
  processing: { text: 'Processing', cls: 'text-sky-400' },
  ready: { text: 'Live', cls: 'text-emerald-400' },
  error: { text: 'Error', cls: 'text-rose-400' },
};

interface MissionCoveragePanelProps {
  compact?: boolean;
}

const MissionCoveragePanel = ({ compact = false }: MissionCoveragePanelProps) => {
  const isDark = useSelector((state: RootState) => state.theme.theme === 'dark');
  const coverage = useSelector((state: RootState) => state.Coverage);

  const panelBg = isDark ? 'bg-[#292D33]' : 'bg-white';
  const cardBg = isDark ? 'bg-[#22262B]' : 'bg-[#F7F8F9]';
  const borderColor = isDark ? 'border-[#454B53]' : 'border-[#E1E3E6]';
  const primaryText = isDark ? 'text-[#D9DDE2]' : 'text-[#252A31]';
  const secondaryText = isDark ? 'text-[#A8B0BA]' : 'text-[#737B85]';

  const statusMeta = STATUS_LABEL[coverage?.status ?? 'idle'];
  const areaSqM = coverage?.coveredAreaSqM ?? 0;
  const plannedSqM = coverage?.plannedSurveyAreaSqM ?? null;
  const coveragePct =
    plannedSqM && plannedSqM > 0
      ? Math.min(100, (areaSqM / plannedSqM) * 100)
      : null;

  const latestWarning = coverage?.warnings?.[0];

  if (compact) {
    return (
      <div
        className={`flex flex-wrap items-center justify-between gap-2 rounded-lg border px-3 py-1.5 text-xs ${panelBg} ${borderColor} ${primaryText}`}
      >
        <div className="flex items-center gap-2">
          <span className={`font-semibold ${secondaryText}`}>Coverage:</span>
          <span className="font-mono font-semibold tabular-nums">
            {formatArea(areaSqM)}
          </span>
          {coveragePct !== null && (
            <span className="font-mono text-emerald-500 font-semibold tabular-nums">
              ({coveragePct.toFixed(1)}%)
            </span>
          )}
        </div>
        <div className="flex items-center gap-3 tabular-nums">
          <span className={secondaryText}>
            Frames: <strong className={primaryText}>{coverage?.processedFrames ?? 0}</strong>
          </span>
          <span className={`font-medium ${statusMeta.cls}`}>{statusMeta.text}</span>
        </div>
      </div>
    );
  }

  return (
    <div
      className={`rounded-lg border p-3.5 ${panelBg} ${borderColor} ${primaryText}`}
    >
      <div className="flex items-center justify-between gap-2 mb-3">
        <span className={`text-[11px] font-bold uppercase tracking-wider whitespace-nowrap ${secondaryText}`}>
          Mission Coverage
        </span>
        <span className={`rounded-full bg-slate-500/10 px-2 py-0.5 text-[11px] font-semibold whitespace-nowrap ${statusMeta.cls}`}>
          {statusMeta.text}
        </span>
      </div>

      <div className="grid grid-cols-2 gap-2.5">
        <div className={`rounded-lg p-3 ${cardBg}`}>
          <p className={`text-xs font-medium ${secondaryText}`}>Covered Area</p>
          <p className="mt-1 text-base font-bold tabular-nums">
            {formatArea(areaSqM)}
          </p>
        </div>

        <div className={`rounded-lg p-3 ${cardBg}`}>
          <p className={`text-xs font-medium ${secondaryText}`}>Frames Processed</p>
          <p className="mt-1 text-base font-bold tabular-nums">
            {coverage?.processedFrames ?? 0}
          </p>
        </div>

        <div className={`rounded-lg p-3 ${cardBg}`}>
          <p className={`text-xs font-medium ${secondaryText}`}>Survey Coverage</p>
          <p className="mt-1 text-base font-bold tabular-nums">
            {coveragePct !== null ? `${coveragePct.toFixed(1)}%` : '—'}
          </p>
        </div>

        <div className={`rounded-lg p-3 ${cardBg}`}>
          <p className={`text-xs font-medium ${secondaryText}`}>Last Updated</p>
          <p className="mt-1 text-base font-bold tabular-nums">
            {formatTimestamp(coverage?.lastUpdated ?? null)}
          </p>
        </div>
      </div>

      {latestWarning && (
        <p className="mt-2 text-[11px] text-amber-400 truncate" title={latestWarning.message}>
          {latestWarning.code}: {latestWarning.message}
        </p>
      )}
      {coverage?.lastError && (
        <p className="mt-1 text-[11px] text-rose-400 truncate" title={coverage.lastError}>
          {coverage.lastError}
        </p>
      )}
    </div>
  );
};

export default MissionCoveragePanel;
