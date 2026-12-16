import React, { useEffect, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

const INTERACTIVE_SELECTOR =
  'button, a, input, select, textarea, [role="button"], [data-no-drag]';

function isInteractiveTarget(target: EventTarget | null): boolean {
  return target instanceof HTMLElement && Boolean(target.closest(INTERACTIVE_SELECTOR));
}

/**
 * Starts native Tauri window dragging when pressing primary mouse button
 * on a non-interactive region of a custom frameless header.
 */
export function handleWindowDragMouseDown(e: React.MouseEvent<HTMLElement>): void {
  if (!isTauri() || e.button !== 0 || isInteractiveTarget(e.target)) return;
  getCurrentWindow()
    .startDragging()
    .catch(() => {});
}

/**
 * Toggles maximize/restore when double-clicking a non-interactive header region.
 */
export function handleWindowHeaderDoubleClick(e: React.MouseEvent<HTMLElement>): void {
  if (!isTauri() || isInteractiveTarget(e.target)) return;
  getCurrentWindow()
    .toggleMaximize()
    .catch(() => {});
}

interface WindowControlsProps {
  /** Force light-surface styling (e.g. on the always-light login screen). */
  lightOnly?: boolean;
}

const WindowControls: React.FC<WindowControlsProps> = ({ lightOnly = false }) => {
  const [isMaximized, setIsMaximized] = useState(false);
  const inTauri = isTauri();

  useEffect(() => {
    if (!inTauri) return;
    const appWindow = getCurrentWindow();
    let unlisten: (() => void) | undefined;
    let mounted = true;

    const syncMaximized = () => {
      appWindow
        .isMaximized()
        .then((max) => {
          if (mounted) setIsMaximized(max);
        })
        .catch(() => {});
    };

    syncMaximized();
    appWindow
      .onResized(() => {
        syncMaximized();
      })
      .then((fn) => {
        if (mounted) unlisten = fn;
        else fn();
      })
      .catch(() => {});

    return () => {
      mounted = false;
      if (unlisten) unlisten();
    };
  }, [inTauri]);

  if (!inTauri) return null;

  const appWindow = getCurrentWindow();

  const btnBase = lightOnly
    ? "w-8 h-8 flex items-center justify-center rounded-md text-slate-600 hover:bg-slate-200/80 hover:text-slate-900 active:bg-slate-300/80 transition-colors focus:outline-none cursor-pointer"
    : "w-8 h-8 flex items-center justify-center rounded-md text-slate-600 dark:text-slate-300 hover:bg-slate-200/80 dark:hover:bg-[#373C43] hover:text-slate-900 dark:hover:text-white active:bg-slate-300/80 dark:active:bg-[#434952] transition-colors focus:outline-none cursor-pointer";

  const closeBtnBase = lightOnly
    ? "w-8 h-8 flex items-center justify-center rounded-md text-slate-600 hover:bg-rose-500 hover:text-white active:bg-rose-600 transition-colors focus:outline-none cursor-pointer"
    : "w-8 h-8 flex items-center justify-center rounded-md text-slate-600 dark:text-slate-300 hover:bg-rose-500 hover:text-white active:bg-rose-600 transition-colors focus:outline-none cursor-pointer";

  return (
    <div
      data-no-drag
      onMouseDown={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      className="flex items-center gap-0.5 pl-1.5 ml-1 border-l border-slate-200 dark:border-[#383D44] shrink-0"
    >
      <button
        type="button"
        onClick={() => appWindow.minimize().catch(() => {})}
        className={btnBase}
        title="Minimize"
        aria-label="Minimize window"
      >
        <svg className="w-3.5 h-3.5" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5">
          <line x1="2" y1="6" x2="10" y2="6" />
        </svg>
      </button>

      <button
        type="button"
        onClick={() => appWindow.toggleMaximize().catch(() => {})}
        className={btnBase}
        title={isMaximized ? "Restore" : "Maximize"}
        aria-label={isMaximized ? "Restore window" : "Maximize window"}
      >
        {isMaximized ? (
          <svg className="w-3.5 h-3.5" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.3">
            <rect x="2" y="4" width="6" height="6" rx="0.75" />
            <path d="M4 4V2.75A.75.75 0 0 1 4.75 2H9.25a.75.75 0 0 1 .75.75V7.25a.75.75 0 0 1-.75.75H8" />
          </svg>
        ) : (
          <svg className="w-3.5 h-3.5" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.3">
            <rect x="2.25" y="2.25" width="7.5" height="7.5" rx="0.75" />
          </svg>
        )}
      </button>

      <button
        type="button"
        onClick={() => appWindow.close().catch(() => {})}
        className={closeBtnBase}
        title="Close"
        aria-label="Close window"
      >
        <svg className="w-3.5 h-3.5" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
          <line x1="2.5" y1="2.5" x2="9.5" y2="9.5" />
          <line x1="9.5" y1="2.5" x2="2.5" y2="9.5" />
        </svg>
      </button>
    </div>
  );
};

export default WindowControls;
