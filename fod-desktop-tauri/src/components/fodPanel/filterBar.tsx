
import React, { useEffect, useState, useMemo, useRef } from "react";
import { useSelector, useDispatch } from "react-redux";
import { SlidersHorizontal } from "lucide-react";

import {
  set_Class_Size,
  set_SortBy,
  setDashboardStatus,
} from "@/store/slices/fodReducer-slice";

import { RootState } from "@/store";
import { useTranslations } from "@/hooks/useTranslations";
import { FiltersCheck } from "@/utils/FiltersCheck";
import { RxChevronDown } from "react-icons/rx";

const FilterBar = () => {
  return (
    <div className="w-full min-w-0 flex flex-wrap items-center justify-between gap-2 mb-3 xl:mb-4 text-slate-700 dark:text-slate-200 select-none shrink-0">
      <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5 sm:gap-2 xl:gap-4">
        <SortBy />
        <FodStatusTabs />
      </div>
      <Filters />
    </div>
  );
};

export default FilterBar;

// Close a popover on outside click or Escape
const useDismiss = (
  ref: React.RefObject<HTMLElement>,
  isOpen: boolean,
  close: () => void,
) => {
  useEffect(() => {
    if (!isOpen) return;

    const onPointerDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) close();
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };

    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [isOpen, ref, close]);
};

// Shared width so the Sort and Filter popovers always match (and never overflow small screens).
const POPOVER_WIDTH = "w-60 max-w-[calc(100vw-32px)]";

const TRIGGER_BASE =
  "bg-white dark:bg-[#181D24] border rounded-lg px-2.5 py-1 xl:px-3 xl:py-1.5 text-[11px] xl:text-xs font-semibold cursor-pointer shadow-xs transition-colors flex items-center gap-2 focus:outline-none focus-visible:ring-2 focus-visible:ring-[#388AEB]/50";
const TRIGGER_OPEN =
  "border-[#388AEB] text-[#287FC5] dark:text-[#4CA5FF]";
const TRIGGER_CLOSED =
  "border-slate-300 dark:border-[#2B323D] text-slate-800 dark:text-white hover:border-slate-400 dark:hover:border-[#3E4755]";

// CUSTOM DROPDOWN COMPONENT
const CustomDropdown = ({ options, value, onChange, label }: any) => {
  const [isOpen, setIsOpen] = useState(false);
  const dropdownRef = useRef<HTMLDivElement>(null);
  const close = React.useCallback(() => setIsOpen(false), []);

  useDismiss(dropdownRef, isOpen, close);

  return (
    <div className="flex items-center gap-2 shrink-0">
      {label && (
        <span className="hidden xl:inline text-xs font-medium text-slate-500 dark:text-[#A8B0BA]">
          {label}
        </span>
      )}

      <div className="relative" ref={dropdownRef}>
        <button
          onClick={() => setIsOpen(!isOpen)}
          className={`${TRIGGER_BASE} justify-between min-w-[116px] ${
            isOpen ? TRIGGER_OPEN : TRIGGER_CLOSED
          }`}
          type="button"
          aria-haspopup="listbox"
          aria-expanded={isOpen}
        >
          <span className="truncate">{value}</span>
          <RxChevronDown
            className={`w-3.5 h-3.5 transition-transform duration-200 ${
              isOpen ? "rotate-180" : ""
            }`}
          />
        </button>

        {isOpen && (
          <div className={`absolute left-0 top-full mt-2 ${POPOVER_WIDTH} bg-white dark:bg-[#1C222A] border border-slate-200 dark:border-[#454B53] text-slate-800 dark:text-white rounded-xl shadow-2xl p-4 z-50 animate-in fade-in duration-150`}>
            <div className="pb-1.5 mb-3 border-b border-slate-200 dark:border-[#454B53]">
              <h3 className="text-xs font-bold text-slate-900 dark:text-[#D9DDE2] uppercase tracking-wider">
                Sort Alerts
              </h3>
            </div>

            <ul role="listbox" className="list-none m-0 p-0 space-y-1.5">
              {options.map((option: any) => {
                const selected = value === option.label;
                return (
                  <li key={option.value} role="presentation">
                    <button
                      type="button"
                      role="option"
                      aria-selected={selected}
                      onClick={() => {
                        onChange(option.value);
                        setIsOpen(false);
                      }}
                      className={`w-full flex items-center rounded-lg py-2 px-2.5 text-xs font-medium text-left whitespace-nowrap cursor-pointer transition-colors focus:outline-none focus-visible:ring-2 focus-visible:ring-[#388AEB]/50 ${
                        selected
                          ? "bg-[#EAF4FF] dark:bg-[#13273D] text-[#287FC5] dark:text-[#4CA5FF] border border-[#4C9FE8]/40"
                          : "bg-slate-100 dark:bg-[#222832] text-slate-600 dark:text-[#A8B0BA] border border-transparent hover:bg-slate-200 dark:hover:bg-[#2A313C]"
                      }`}
                    >
                      <span
                        className={`w-3.5 h-3.5 border rounded mr-2 shrink-0 flex items-center justify-center ${
                          selected
                            ? "bg-[#4C9FE8] border-[#4C9FE8] text-white text-[9px] font-bold"
                            : "border-slate-400 dark:border-slate-500"
                        }`}
                      >
                        {selected ? "✓" : ""}
                      </span>
                      <span>{option.label}</span>
                    </button>
                  </li>
                );
              })}
            </ul>
          </div>
        )}
      </div>
    </div>
  );
};

// SORT BY
const SortBy = () => {
  const dispatch = useDispatch();
  const t = useTranslations("fod");

  const { sortby } = useSelector(
    (state: RootState) => state.FodReducer.filters,
  );

  const sortOptions = [
    { value: "latest", label: t("latest") },
    { value: "oldest", label: t("oldest") },
    { value: "riskHighToLow", label: t("risk-highest") },
    { value: "riskLowToHigh", label: t("risk-lowest") },
    { value: "biggestTosmallest", label: t("size-largest") },
    { value: "smallestTobiggest", label: t("size-smallest") },
    { value: "nearestFirst", label: t("distance-nearest") },
  ];

  const currentLabel =
    sortOptions.find((opt) => opt.value === sortby)?.label || t("latest");

  return (
    <CustomDropdown
      options={sortOptions}
      value={currentLabel}
      onChange={(value: string) => dispatch(set_SortBy(value))}
      label={t("sort-by")}
    />
  );
};

// FOD STATUS TABS
const FodStatusTabs = () => {
  const dispatch = useDispatch();
  const t = useTranslations("fod");

  const { groupStatus } = useSelector(
    (state: RootState) => state.FodReducer.filters,
  );

  const fods = useSelector((state: RootState) => state.FodReducer.fods);

  const { leftCount, foundCount, rejectedCount, clearedCount } = useMemo(() => {
    let left = 0;
    let found = 0;
    let rejected = 0;
    let cleared = 0;

    for (let i = 0; i < fods.length; i++) {
      const status = fods[i].groupStatus;

      if (status === "NEW") {
        left++;
      } else if (status === "ACCEPTED") {
        found++;
      } else if (status === "REJECTED") {
        rejected++;
      } else if (status === "CLEARED") {
        cleared++;
      }
    }

    return {
      leftCount: left,
      foundCount: found,
      rejectedCount: rejected,
      clearedCount: cleared,
    };
  }, [fods]);

  const activeStatus = groupStatus || "NEW";

  const activeTabStyle =
    "border border-[#4C9FE8]/40 bg-[#4C9FE8]/15 text-[#287FC5] dark:text-[#4CA5FF] shadow-xs";

  const inactiveTabStyle =
    "border border-slate-300 dark:border-[#454B53] bg-white dark:bg-transparent text-slate-600 dark:text-[#A8B0BA] hover:bg-slate-100 dark:hover:bg-[#353A42] hover:text-slate-900 dark:hover:text-[#D9DDE2]";

  const tabs = [
    { status: "NEW", label: t("fod-left"), count: leftCount },
    { status: "ACCEPTED", label: t("fod-found"), count: foundCount },
    { status: "REJECTED", label: "Rejected Alerts", count: rejectedCount },
    { status: "CLEARED", label: "Cleared Alerts", count: clearedCount },
  ];

  return (
    <div className="flex flex-wrap items-center gap-1">
      {tabs.map((tab) => (
        <button
          key={tab.status}
          type="button"
          onClick={() => dispatch(setDashboardStatus(tab.status))}
          className={`px-2 py-1 xl:px-3 xl:py-1.5 rounded-lg text-[11px] xl:text-xs font-semibold transition-all cursor-pointer whitespace-nowrap ${
            activeStatus === tab.status ? activeTabStyle : inactiveTabStyle
          }`}
        >
          {tab.label} ({String(tab.count).padStart(2, "0")})
        </button>
      ))}
    </div>
  );
};

// FILTERS
const Filters = () => {
  const dispatch = useDispatch();
  const t = useTranslations("fod");
  const fods = useSelector((state: RootState) => state.FodReducer.fods) as any[];

  const { groupStatus } = useSelector(
    (state: RootState) => state.FodReducer.filters,
  );

  const fodSizeBounds = useMemo(() => {
    let maxVal = 0;
    for (let i = 0; i < fods.length; i++) {
      const sz = Number(fods[i]?.size);
      if (Number.isFinite(sz) && sz > maxVal) {
        maxVal = sz;
      }
    }
    return {
      minSize: 0,
      maxSize: Math.max(30, Math.ceil(maxVal)),
    };
  }, [fods]);

  const [formData, setFormData] = useState({
    Metallic: true,
    "Rocks/Ashpalt": true,
    Organic: true,
    "Non-Metallic": true,
  });

  const [isToolTipOpen, setToolTipVisibility] = useState(false);
  const [rangeValue, setRangeValue] = useState<number>(fodSizeBounds.minSize);
  const [hasCustomSize, setHasCustomSize] = useState(false);

  useEffect(() => {
    if (!hasCustomSize) {
      setRangeValue(fodSizeBounds.minSize);
    } else {
      setRangeValue((prev) =>
        Math.min(fodSizeBounds.maxSize, Math.max(fodSizeBounds.minSize, prev))
      );
    }
  }, [fodSizeBounds.minSize, fodSizeBounds.maxSize, hasCustomSize]);

  const classes = [
    { name: "Metallic Objects", value: "Metallic" },
    { name: "Rocks/Ashpalt Chunks", value: "Rocks/Ashpalt" },
    { name: "Organic Objects", value: "Organic" },
    { name: "Non-metallic objects", value: "Non-Metallic" },
  ];

  const matchingCount = useMemo(() => {
    const selectedClasses = Object.entries(formData)
      .filter(([_, value]) => value)
      .map(([key]) => key);
    const pendingFilters = {
      classes: selectedClasses,
      size: { min: rangeValue },
    };
    let count = 0;
    for (let i = 0; i < fods.length; i++) {
      if (
        fods[i]?.groupStatus === groupStatus &&
        FiltersCheck(fods[i], pendingFilters)
      ) {
        count++;
      }
    }
    return count;
  }, [fods, groupStatus, formData, rangeValue]);

  const handleRangeChange = (nextVal: number) => {
    if (!Number.isFinite(nextVal)) return;
    setHasCustomSize(true);
    setRangeValue(nextVal);
  };

  const handleChange = (e: any) => {
    const { value, checked } = e.target;

    setFormData((prevState) => ({
      ...prevState,
      [value]: checked,
    }));
  };

  const applyFilters = (e: any) => {
    e.preventDefault();

    const selectedClasses = Object.entries(formData)
      .filter(([_, value]) => value)
      .map(([key]) => key);

    dispatch(
      set_Class_Size({
        classes: selectedClasses,
        minSize: rangeValue,
      }),
    );

    setToolTipVisibility(false);
  };

  const filterRef = useRef<HTMLDivElement>(null);
  const closeFilters = React.useCallback(() => setToolTipVisibility(false), []);
  useDismiss(filterRef, isToolTipOpen, closeFilters);

  return (
    <div className="relative shrink-0" ref={filterRef}>
      <button
        type="button"
        onClick={() => setToolTipVisibility(!isToolTipOpen)}
        aria-haspopup="dialog"
        aria-expanded={isToolTipOpen}
        className={`${TRIGGER_BASE} ${
          isToolTipOpen ? TRIGGER_OPEN : TRIGGER_CLOSED
        }`}
      >
        <SlidersHorizontal
          size={14}
          strokeWidth={2.2}
          className="shrink-0"
        />
        <span>{t("filter")}</span>
      </button>

      {isToolTipOpen && (
        <div role="dialog" aria-label="Filter alert classes" className={`absolute right-0 top-full mt-2 ${POPOVER_WIDTH} bg-white dark:bg-[#1C222A] border border-slate-200 dark:border-[#454B53] text-slate-800 dark:text-white rounded-xl shadow-2xl p-4 z-50 animate-in fade-in duration-150`}>
          <ClassForm
            classes={classes}
            formData={formData}
            handleChange={handleChange}
            handleApply={applyFilters}
            handleReset={() => {
              const defaultClasses = {
                Metallic: true,
                "Rocks/Ashpalt": true,
                Organic: true,
                "Non-Metallic": true,
              };

              setFormData(defaultClasses);
              setHasCustomSize(false);
              setRangeValue(fodSizeBounds.minSize);

              dispatch(
                set_Class_Size({
                  classes: Object.keys(defaultClasses),
                  minSize: fodSizeBounds.minSize,
                }),
              );

              setToolTipVisibility(false);
            }}
            rangeValue={rangeValue}
            sizeBounds={fodSizeBounds}
            handleRangeChange={handleRangeChange}
            matchingCount={matchingCount}
          />
        </div>
      )}
    </div>
  );
};

// FILTER FORM
const ClassForm = ({
  rangeValue,
  sizeBounds,
  handleRangeChange,
  classes,
  formData,
  handleChange,
  handleApply,
  handleReset,
  matchingCount,
}: any) => {
  const minBound = sizeBounds?.minSize ?? 0;
  const maxBound = sizeBounds?.maxSize ?? 30;
  const clampedValue = Math.min(maxBound, Math.max(minBound, Number(rangeValue) || minBound));

  return (
    <form onSubmit={handleApply} className="w-full space-y-3">
      <div className="flex items-center justify-between pb-1.5 border-b border-slate-200 dark:border-[#454B53]">
        <h3 className="text-xs font-bold text-slate-900 dark:text-[#D9DDE2] uppercase tracking-wider">
          Filter Alert Classes
        </h3>
      </div>

      <div className="py-1 space-y-1.5">
        <div className="flex items-center justify-between text-[11px]">
          <span className="font-medium text-slate-600 dark:text-slate-300">
            Minimum Alert Size
          </span>
          <span className="font-mono font-semibold text-[#287FC5] dark:text-[#4CA5FF]">
            {clampedValue} mm
          </span>
        </div>
        <input
          type="range"
          min={minBound}
          max={maxBound}
          step={1}
          value={clampedValue}
          onChange={(e) => handleRangeChange(Number(e.target.value))}
          className="w-full accent-[#4C9FE8] cursor-pointer"
        />
        <div className="flex justify-between text-[10px] font-mono text-slate-400 dark:text-slate-500">
          <span>{minBound} mm</span>
          <span>{maxBound} mm</span>
        </div>
      </div>

      <ul className="list-none m-0 p-0 space-y-1.5">
        {classes.map((classData: any, index: number) => (
          <li
            key={index}
            className={`flex items-center rounded-lg py-2 px-2.5 text-xs font-medium cursor-pointer transition-colors ${
              formData[classData.value]
                ? "bg-[#EAF4FF] dark:bg-[#13273D] text-[#287FC5] dark:text-[#4CA5FF] border border-[#4C9FE8]/40"
                : "bg-slate-100 dark:bg-[#222832] text-slate-600 dark:text-[#A8B0BA] border border-transparent"
            }`}
          >
            <input
              id={classData.value}
              type="checkbox"
              value={classData.value}
              checked={formData[classData.value]}
              onChange={handleChange}
              className="hidden"
            />

            <label
              htmlFor={classData.value}
              className="flex items-center cursor-pointer w-full"
            >
              <span
                className={`w-3.5 h-3.5 border rounded mr-2 flex items-center justify-center ${
                  formData[classData.value]
                    ? "bg-[#4C9FE8] border-[#4C9FE8] text-white text-[9px] font-bold"
                    : "border-slate-400 dark:border-slate-500"
                }`}
              >
                {formData[classData.value] ? "✓" : ""}
              </span>

              <span>{classData.name}</span>
            </label>
          </li>
        ))}
      </ul>

      <div className="flex gap-2 justify-end pt-1">
        <button
          type="button"
          className="border border-slate-300 dark:border-[#384250] text-slate-600 dark:text-[#A8B0BA] hover:text-slate-900 dark:hover:text-white hover:bg-slate-100 dark:hover:bg-[#252C36] rounded-lg py-1.5 px-3 text-xs font-semibold transition-all active:scale-95 cursor-pointer"
          onClick={handleReset}
        >
          Reset
        </button>

        <button
          type="submit"
          className="bg-[#4C9FE8] hover:bg-[#398BD5] text-white font-bold rounded-lg py-1.5 px-3.5 text-xs shadow transition-all active:scale-95 cursor-pointer"
        >
          Apply({matchingCount})
        </button>
      </div>
    </form>
  );
};
