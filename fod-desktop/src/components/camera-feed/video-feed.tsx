import React, { useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { useSelector } from 'react-redux';
import { RootState } from '@/store';
import { config } from '@/config/clientConfig';

interface CameraPreviewFrameEvent {
  cam_id: string;
  data_b64: string;
  timestamp_ms: number;
}

interface CameraPreviewStatsEvent {
  cam_id: string;
  kbps: number;
}

interface CameraPreviewEndedEvent {
  cam_id: string;
  reason: string;
}

interface VideoComponentProps {
  currentLocation?: any;
  selectedCam?: number;
  activeStreamCamId?: string | null;
  isStreaming?: boolean;
  streamError?: string | null;
  onStreamEnded?: (reason: string) => void;
}

function decodeBase64ToBytes(b64: string): Uint8Array {
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) {
    bytes[i] = bin.charCodeAt(i);
  }
  return bytes;
}

export default function VideoComponent({
  currentLocation,
  selectedCam = 1,
  activeStreamCamId = null,
  isStreaming = false,
  streamError = null,
  onStreamEnded,
}: VideoComponentProps) {
  const imgRef = useRef<HTMLImageElement | null>(null);
  const lastUrlRef = useRef<string | null>(null);
  const onStreamEndedRef = useRef(onStreamEnded);
  onStreamEndedRef.current = onStreamEnded;

  const [statusText, setStatusText] = useState<string>('Idle');
  const [kbps, setKbps] = useState<number>(0);
  const [hasFrame, setHasFrame] = useState<boolean>(false);

  const camName =
    activeStreamCamId || Object.keys(config.cameraMap)[selectedCam - 1] || `CAM_${selectedCam}`;
  const fixedLocations = useSelector((state: RootState) => state.SystemHealth.camera);
  const parsedFixed = fixedLocations
    ? JSON.parse(typeof fixedLocations === 'string' ? fixedLocations : JSON.stringify(fixedLocations))
    : {};
  const camLocation = parsedFixed[camName] || [-1, -1];

  useEffect(() => {
    if (!isStreaming || !activeStreamCamId) {
      setStatusText('Idle');
      setKbps(0);
      setHasFrame(false);
      if (lastUrlRef.current) {
        URL.revokeObjectURL(lastUrlRef.current);
        lastUrlRef.current = null;
      }
      if (imgRef.current) {
        imgRef.current.removeAttribute('src');
      }
      return;
    }

    let cancelled = false;
    setStatusText('Connecting to AI Core...');
    setHasFrame(false);

    const unlistenFrame = listen<CameraPreviewFrameEvent>('camera-preview-frame', (event) => {
      if (cancelled) return;
      const payload = event.payload;
      if (!payload || payload.cam_id.toLowerCase() !== activeStreamCamId.toLowerCase()) {
        return;
      }
      const bytes = decodeBase64ToBytes(payload.data_b64);
      const blob = new Blob([bytes as BlobPart], { type: 'image/jpeg' });
      const nextUrl = URL.createObjectURL(blob);
      const prevUrl = lastUrlRef.current;
      lastUrlRef.current = nextUrl;

      if (imgRef.current) {
        imgRef.current.src = nextUrl;
      }
      if (prevUrl) {
        URL.revokeObjectURL(prevUrl);
      }
      setHasFrame(true);
      setStatusText('LIVE');
    });

    const unlistenStats = listen<CameraPreviewStatsEvent>('camera-preview-stats', (event) => {
      if (cancelled) return;
      if (event.payload?.cam_id?.toLowerCase() === activeStreamCamId.toLowerCase()) {
        setKbps(event.payload.kbps || 0);
      }
    });

    const unlistenEnd = listen<CameraPreviewEndedEvent>('camera-preview-ended', (event) => {
      if (cancelled) return;
      if (event.payload?.cam_id?.toLowerCase() === activeStreamCamId.toLowerCase()) {
        setStatusText(`Ended (${event.payload.reason || 'stopped'})`);
        onStreamEndedRef.current?.(event.payload.reason || 'stopped');
      }
    });

    return () => {
      cancelled = true;
      unlistenFrame.then((fn) => fn()).catch(() => {});
      unlistenStats.then((fn) => fn()).catch(() => {});
      unlistenEnd.then((fn) => fn()).catch(() => {});
      if (lastUrlRef.current) {
        URL.revokeObjectURL(lastUrlRef.current);
        lastUrlRef.current = null;
      }
    };
  }, [isStreaming, activeStreamCamId]);

  const lat = Number.isFinite(parseFloat(currentLocation?.data?.lat))
    ? parseFloat(currentLocation.data.lat).toFixed(6)
    : '—';
  const lon = Number.isFinite(parseFloat(currentLocation?.data?.lon))
    ? parseFloat(currentLocation.data.lon).toFixed(6)
    : '—';

  return (
    <div className="relative w-full h-full min-h-[340px] bg-black flex items-center justify-center overflow-hidden">
      <img
        ref={imgRef}
        alt={camName}
        className={`w-full max-h-[450px] object-contain ${isStreaming && hasFrame ? 'block' : 'hidden'}`}
      />

      {(!isStreaming || !hasFrame) && (
        <div className="flex flex-col items-center justify-center text-center px-6 py-12 text-slate-400">
          <svg
            className="w-12 h-12 mb-3 text-slate-600"
            fill="none"
            viewBox="0 0 24 24"
            stroke="currentColor"
            strokeWidth={1.5}
          >
            <path
              strokeLinecap="round"
              strokeLinejoin="round"
              d="M15.75 10.5l4.72-4.72a.75.75 0 011.28.53v11.38a.75.75 0 01-1.28.53l-4.72-4.72M4.5 18.75h9a2.25 2.25 0 002.25-2.25v-9a2.25 2.25 0 00-2.25-2.25h-9A2.25 2.25 0 002.25 7.5v9a2.25 2.25 0 002.25 2.25z"
            />
          </svg>
          <p className="text-sm font-medium text-slate-300">
            {isStreaming
              ? statusText
              : streamError
                ? streamError
                : 'Live camera preview is stopped'}
          </p>
          <p className="text-xs text-slate-500 mt-1">
            {isStreaming
              ? 'Decoding 30 FPS VP8 stream from AI Core...'
              : 'Select a connected AI Core camera below and click Start Stream (available when no mission is active).'}
          </p>
        </div>
      )}

      {/* Top-Left Live HUD */}
      <div className="absolute top-3 left-3 flex items-center gap-2 pointer-events-none">
        <span
          className={`px-2 py-0.5 rounded text-[11px] font-mono font-semibold flex items-center gap-1.5 backdrop-blur-sm ${
            isStreaming && statusText === 'LIVE'
              ? 'bg-emerald-500/20 text-emerald-300 border border-emerald-500/40'
              : isStreaming
                ? 'bg-amber-500/20 text-amber-300 border border-amber-500/40'
                : 'bg-slate-900/70 text-slate-400 border border-slate-700'
          }`}
        >
          <span
            className={`w-2 h-2 rounded-full ${
              isStreaming && statusText === 'LIVE'
                ? 'bg-emerald-400 animate-pulse'
                : isStreaming
                  ? 'bg-amber-400 animate-pulse'
                  : 'bg-slate-500'
            }`}
          />
          {camName} · {statusText}
        </span>
        {isStreaming && kbps > 0 && (
          <span className="px-2 py-0.5 rounded text-[11px] font-mono bg-slate-900/70 text-cyan-300 border border-slate-700">
            VP8 · 30 FPS · {kbps} kbps
          </span>
        )}
      </div>

      {/* Bottom-Left Compact Telemetry Overlay */}
      <div className="absolute bottom-2.5 left-3 px-2.5 py-1 rounded bg-slate-900/75 border border-slate-700/70 text-[11px] font-mono text-slate-300 flex items-center gap-3 pointer-events-none">
        <span>Lat: {lat}</span>
        <span>Lon: {lon}</span>
        {camLocation[0] !== -1 && (
          <span>
            Cam Ref: {camLocation[0]}, {camLocation[1]}
          </span>
        )}
      </div>
    </div>
  );
}
