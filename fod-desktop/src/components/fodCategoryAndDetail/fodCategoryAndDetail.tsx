
import React, { useEffect, useMemo, useRef, useState } from "react";
import { useSelector, useDispatch } from "react-redux";
import { RxCross1 } from "react-icons/rx";
import { FiX } from "react-icons/fi";
import { HiOutlineCheck } from "react-icons/hi";
import { GiCardPickup } from "react-icons/gi";
import FodListcard from "./fodListCard";
import FodDetail from "./fodDetail";
import {
  close_SideBarFodDetail,
  setSideBarVisibility,
} from "@/store/slices/selectedFod-slice";
import { RootState } from "@/store";

const SIDEBAR_PAGE_SIZE = 60;
const DRAWER_WIDTH = 320;
const SWIPE_THRESHOLD = 40;
const DRAG_SLOP = 6;

const FodCategoryAndDetail = () => {
  const dispatch = useDispatch();
  const [selectedList, setSelectedList] = useState<string>("ACCEPTED");
  const [visibleLimit, setVisibleLimit] = useState<number>(SIDEBAR_PAGE_SIZE);
  const [dragTranslateX, setDragTranslateX] = useState<number | null>(null);

  const dragCleanupRef = useRef<(() => void) | null>(null);
  const suppressClickRef = useRef(false);

  useEffect(() => {
    return () => {
      dragCleanupRef.current?.();
    };
  }, []);

  const fods = useSelector((state: RootState) => state.FodReducer.fods);
  const selectedFod = useSelector((state: RootState) => state.SelectedFod);
  const { isSidebarVisible, isSidebarFodDetailVisible } = selectedFod;

  const setList = (listName: string) => {
    setSelectedList(listName);
    setVisibleLimit(SIDEBAR_PAGE_SIZE);
  };

  const padZero = (n: number | string) => {
    const num = Number(n);
    if (!isNaN(num) && num < 10) return `0${num}`;
    return String(n);
  };

  const listLength = useMemo(() => {
    const total = {
      ACCEPTED: 0,
      REJECTED: 0,
      CLEARED: 0,
    };

    for (let i = 0; i < fods.length; i++) {
      const st = fods[i].groupStatus;
      if (st === "ACCEPTED") total.ACCEPTED++;
      else if (st === "REJECTED") total.REJECTED++;
      else if (st === "CLEARED") total.CLEARED++;
    }

    return total;
  }, [fods]);

  const selectedListTitle = () => {
    if (selectedList === "ACCEPTED")
      return `Accepted Alerts (${padZero(listLength.ACCEPTED)})`;
    if (selectedList === "REJECTED")
      return `Rejected Alerts (${padZero(listLength.REJECTED)})`;
    if (selectedList === "CLEARED")
      return `Cleared Alerts (${padZero(listLength.CLEARED)})`;
    return "Alert List";
  };

  const currentItems = useMemo(() => {
    if (!isSidebarVisible || isSidebarFodDetailVisible) return [];
    return fods.filter((fod) => fod.groupStatus === selectedList);
  }, [fods, selectedList, isSidebarVisible, isSidebarFodDetailVisible]);

  const handleListScroll = (e: React.UIEvent<HTMLDivElement>) => {
    const el = e.currentTarget;
    if (el.scrollTop + el.clientHeight >= el.scrollHeight - 300) {
      setVisibleLimit((prev) =>
        prev < currentItems.length ? prev + SIDEBAR_PAGE_SIZE : prev,
      );
    }
  };

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.pointerType === "mouse" && e.button !== 0) return;

    dragCleanupRef.current?.();
    suppressClickRef.current = false;

    const pointerId = e.pointerId;
    const startX = e.clientX;
    const startY = e.clientY;
    const baseX = isSidebarVisible ? 0 : DRAWER_WIDTH;
    let axis: "pending" | "horizontal" | "vertical" = "pending";
    let lastDx = 0;

    const cleanup = () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
      window.removeEventListener("pointercancel", onPointerCancel);
      dragCleanupRef.current = null;
    };

    const onPointerMove = (moveEvent: PointerEvent) => {
      if (moveEvent.pointerId !== pointerId) return;
      const dx = moveEvent.clientX - startX;
      const dy = moveEvent.clientY - startY;

      if (axis === "pending") {
        if (Math.abs(dx) < DRAG_SLOP && Math.abs(dy) < DRAG_SLOP) return;
        if (Math.abs(dy) > Math.abs(dx)) {
          axis = "vertical";
          cleanup();
          return;
        }
        axis = "horizontal";
        suppressClickRef.current = true;
      }

      lastDx = dx;
      const nextX = Math.max(0, Math.min(DRAWER_WIDTH, baseX + dx));
      setDragTranslateX(nextX);
    };

    const finishDrag = (commit: boolean) => {
      cleanup();
      if (axis === "horizontal") {
        if (commit) {
          if (lastDx <= -SWIPE_THRESHOLD) {
            dispatch(setSideBarVisibility(true));
          } else if (lastDx >= SWIPE_THRESHOLD) {
            dispatch(setSideBarVisibility(false));
          }
        }
        setDragTranslateX(null);
        setTimeout(() => {
          suppressClickRef.current = false;
        }, 0);
      }
    };

    const onPointerUp = (upEvent: PointerEvent) => {
      if (upEvent.pointerId !== pointerId) return;
      finishDrag(true);
    };

    const onPointerCancel = (cancelEvent: PointerEvent) => {
      if (cancelEvent.pointerId !== pointerId) return;
      finishDrag(false);
    };

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    window.addEventListener("pointercancel", onPointerCancel);
    dragCleanupRef.current = cleanup;
  };

  const handleClickCapture = (e: React.MouseEvent<HTMLDivElement>) => {
    if (suppressClickRef.current) {
      e.stopPropagation();
      e.preventDefault();
      suppressClickRef.current = false;
    }
  };

  const isDragging = dragTranslateX !== null;

  return (
    <div
      onPointerDown={handlePointerDown}
      onClickCapture={handleClickCapture}
      style={
        isDragging
          ? { transform: `translateX(${dragTranslateX}px)` }
          : undefined
      }
      className={`absolute top-0 bottom-0 right-0 h-full flex z-30 pointer-events-none overscroll-none ${
        isDragging ? "" : "transition-transform duration-300 ease-in-out"
      } ${
        isDragging
          ? ""
          : isSidebarVisible
            ? "translate-x-0"
            : "translate-x-[320px]"
      }`}
    >
      {/* Floating vertical pill counter */}
      <div className="h-full flex items-center pr-2">
        <div className="w-[48px] py-4 rounded-2xl bg-white dark:bg-[#181D25] border border-slate-200 dark:border-[#2B3542] shadow-[0_8px_24px_rgba(15,23,42,0.12)] dark:shadow-2xl flex flex-col items-center gap-3.5 pointer-events-auto select-none cursor-grab active:cursor-grabbing touch-pan-y transition-colors">
          {[
            {
              key: "ACCEPTED",
              title: "Accepted Alerts",
              count: listLength.ACCEPTED,
              activeClass: "text-[#00B957] scale-105",
              hoverClass: "hover:text-[#00B957]",
              textColor: "text-[#00B957]",
              icon: <HiOutlineCheck className="w-4 h-4 stroke-[2.5] text-[#00B957]" />,
            },
            {
              key: "REJECTED",
              title: "Rejected Alerts",
              count: listLength.REJECTED,
              activeClass: "text-[#D51F32] scale-105",
              hoverClass: "hover:text-[#D51F32]",
              textColor: "text-[#D51F32]",
              icon: <RxCross1 className="w-3.5 h-3.5 stroke-[1.5] text-[#D51F32]" />,
            },
            {
              key: "CLEARED",
              title: "Cleared Alerts",
              count: listLength.CLEARED,
              activeClass: "text-[#4C9FE8] scale-105",
              hoverClass: "hover:text-[#4C9FE8]",
              textColor: "text-[#4C9FE8]",
              icon: <GiCardPickup className="w-4 h-4 text-[#4C9FE8]" />,
            },
          ].map((item, idx) => (
            <React.Fragment key={item.key}>
              {idx > 0 && (
                <div className="w-5 h-px bg-slate-200 dark:bg-[#2B3542]" />
              )}
              <button
                type="button"
                title={item.title}
                className={`w-full flex flex-col items-center justify-center gap-0.5 py-1 transition-all ${
                  selectedList === item.key
                    ? item.activeClass
                    : `text-slate-500 dark:text-slate-400 ${item.hoverClass}`
                }`}
                onClick={(e) => {
                  e.stopPropagation();
                  setList(item.key);
                  dispatch(setSideBarVisibility(true));
                  dispatch(close_SideBarFodDetail());
                }}
              >
                {item.icon}
                <span className={`text-[11px] font-mono font-bold ${item.textColor}`}>
                  {padZero(item.count)}
                </span>
              </button>
            </React.Fragment>
          ))}
        </div>
      </div>

      {/* Slideout Content Drawer */}
      <div className="w-[320px] h-full bg-white dark:bg-[#181C23] border-l border-slate-200 dark:border-[#2B3542] flex flex-col pointer-events-auto shadow-2xl transition-colors duration-200">
        {isSidebarFodDetailVisible ? (
          <FodDetail />
        ) : (
          <div className="h-full flex flex-col">
            {/* Drawer Header */}
            <div className="h-12 px-4 flex items-center justify-between border-b border-slate-200 dark:border-[#252B35] bg-slate-50 dark:bg-[#181C23] shrink-0">
              <span className="text-sm font-bold text-slate-900 dark:text-white tracking-wide uppercase">
                {selectedListTitle()}
              </span>

              <button
                type="button"
                title="Close drawer"
                className="w-7 h-7 rounded-md flex items-center justify-center text-slate-500 dark:text-slate-400 hover:text-slate-900 dark:hover:text-white hover:bg-slate-200 dark:hover:bg-white/10 transition-colors"
                onPointerDown={(e) => e.stopPropagation()}
                onClick={() => dispatch(setSideBarVisibility(false))}
              >
                <FiX className="w-[18px] h-[18px]" />
              </button>
            </div>

            {/* List */}
            <div
              onScroll={handleListScroll}
              className="flex-1 overflow-y-auto overscroll-contain py-2 bg-white dark:bg-[#181C23]"
            >
              {currentItems.length === 0 ? (
                <div className="h-40 flex items-center justify-center text-slate-500 dark:text-slate-500 text-xs font-medium">
                  No alerts in this category
                </div>
              ) : (
                currentItems
                  .slice(0, visibleLimit)
                  .map((fod, index) => (
                    <FodListcard key={fod.id ?? index} fod={fod} />
                  ))
              )}
            </div>
          </div>
        )}
      </div>
    </div>
  );
};

export default FodCategoryAndDetail;
