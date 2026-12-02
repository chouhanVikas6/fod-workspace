import React, { useEffect, useRef, useState, startTransition } from "react";
import FilterBar from "./filterBar";
import FodDisplay from "./fodDisplay";
import { useDispatch, useSelector } from "react-redux";
import { syncFod, resetFods, setFodSyncStatus } from "@/store/slices/fodReducer-slice";
import { FodGridSkeleton } from "../commen/Skeleton";
import { RootState } from "@/store";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { config } from "@/config/clientConfig";

const INGEST_CHUNK_SIZE = 2000;
const DEBOUNCE_MS = 250;
const MAX_WAIT_MS = 500;
const CHUNK_FLUSH_DELAY_MS = 100;

/**
 * Keeps FOD groups synced for the active mission across view/tab switches.
 * Mounted once at the MissionControl level so toggling Home/Alerts never resets or re-syncs.
 */
export const useMissionFodSync = (missionNumber: number | string | null | undefined) => {
  const dispatch = useDispatch();
  const pendingMapRef = useRef<Map<string | number, any>>(new Map());
  const flushTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const firstQueuedAtRef = useRef<number>(0);

  useEffect(() => {
    if (!missionNumber) return;
    dispatch(resetFods());
    pendingMapRef.current.clear();
    firstQueuedAtRef.current = 0;
    let disposed = false;
    let unlistenFn: (() => void) | null = null;
    const subId = `fod-panel-${missionNumber}-${Date.now()}`;

    const clearFlushTimer = () => {
      if (flushTimerRef.current !== null) {
        clearTimeout(flushTimerRef.current);
        flushTimerRef.current = null;
      }
    };

    const flushPendingChunks = () => {
      flushTimerRef.current = null;
      if (disposed) return;

      const pending = pendingMapRef.current;
      if (pending.size === 0) {
        firstQueuedAtRef.current = 0;
        dispatch(setFodSyncStatus({ streamingCount: 0 }));
        return;
      }

      const chunk: any[] = [];
      for (const [key, value] of pending) {
        chunk.push(value);
        pending.delete(key);
        if (chunk.length >= INGEST_CHUNK_SIZE) break;
      }

      const remaining = pending.size;
      firstQueuedAtRef.current = remaining > 0 ? Date.now() : 0;

      startTransition(() => {
        dispatch(syncFod(chunk));
        dispatch(setFodSyncStatus({ fodsLoading: false, streamingCount: remaining }));
      });

      if (remaining > 0 && !disposed) {
        flushTimerRef.current = setTimeout(flushPendingChunks, CHUNK_FLUSH_DELAY_MS);
      }
    };

    const scheduleFlush = () => {
      if (disposed) return;
      const now = Date.now();
      if (firstQueuedAtRef.current === 0) {
        firstQueuedAtRef.current = now;
      }
      const elapsed = now - firstQueuedAtRef.current;
      const delay = elapsed >= MAX_WAIT_MS ? 0 : Math.min(DEBOUNCE_MS, MAX_WAIT_MS - elapsed);

      clearFlushTimer();
      flushTimerRef.current = setTimeout(flushPendingChunks, delay);
    };

    function getRealtimeData(data: any) {
      if (disposed) return;
      try {
        const rows = typeof data === "string" ? JSON.parse(data) : data;
        if (Array.isArray(rows)) {
          if (rows.length === 0) {
            dispatch(setFodSyncStatus({ fodsLoading: false }));
            return;
          }
          const maxPending = config?.FodListsLimit ?? 25000;
          const pending = pendingMapRef.current;
          for (let i = 0; i < rows.length; i++) {
            const row = rows[i];
            if (!row) continue;
            const key = row.groupId ?? row.id ?? `idx-${i}-${pending.size}`;
            if (pending.has(key) || pending.size < maxPending) {
              pending.set(key, row);
            }
          }
          scheduleFlush();
        }
      } catch (err) {
        console.error("Failed to parse IPC retrive-data:", err);
      }
    }

    listen(`sse:retrive-data:${subId}`, (event: any) => {
      const payload = event.payload;
      if (payload?.event === "update") {
        getRealtimeData(payload.data);
      }
    })
      .then((unlisten) => {
        if (disposed) {
          unlisten();
          return;
        }
        unlistenFn = unlisten;
        return invoke("start_retrive_stream", {
          subId,
          missionId: Number(missionNumber),
        });
      })
      .catch((err) => {
        console.error("IPC retrive-data stream error:", err);
      });

    return () => {
      disposed = true;
      pendingMapRef.current.clear();
      firstQueuedAtRef.current = 0;
      clearFlushTimer();
      if (unlistenFn) {
        unlistenFn();
      }
      invoke("stop_retrive_stream", { subId }).catch(() => {});
    };
  }, [dispatch, missionNumber]);
};

const FodPanel = ({ open, reserveRightMenu = false }: { open: boolean; reserveRightMenu?: boolean }) => {
  const fodLoading = useSelector((store: RootState) => store.FodReducer.fodsLoading);
  const streamingCount = useSelector((store: RootState) => store.FodReducer.streamingCount);
  const isMapOpen = useSelector((store: RootState) => store.MapReducer.isMapOpen);
  const [gridWidth, setGridWidth] = useState<number | null>(null);

  return (
    <div className={`relative h-full w-full flex flex-col overflow-hidden ${isMapOpen || !open ? "hidden" : ""}`}>
      <div
        className={`h-full w-full flex flex-col pt-3 pb-2 relative overflow-hidden ${
          reserveRightMenu
            ? "pl-4 pr-[68px] sm:pl-5 sm:pr-[72px]"
            : "px-4 sm:px-5"
        }`}
      >
        <div className="shrink-0 mb-2 w-full flex items-center justify-between gap-2 relative z-20">
          <div className="flex-1 min-w-0">
            <FilterBar />
          </div>
          {streamingCount > 0 && (
            <div className="shrink-0 mb-4 px-2.5 py-1 rounded-md bg-[#13273D] border border-[#1E90FF]/40 text-[#4CA5FF] text-[11px] font-mono font-semibold animate-pulse">
              Syncing +{streamingCount.toLocaleString()} alerts…
            </div>
          )}
        </div>
        <div className="flex-1 w-full min-h-0 relative">
          {fodLoading ? (
            <FodGridSkeleton />
          ) : (
            <div className="h-full w-full zoid-fade-slide">
              <FodDisplay onGridWidthChange={setGridWidth} />
            </div>
          )}
        </div>
      </div>
    
    </div>
  );
};

export default FodPanel;
