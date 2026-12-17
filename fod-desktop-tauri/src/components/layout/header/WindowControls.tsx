import React from "react";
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
