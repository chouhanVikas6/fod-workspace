
import React from "react";
import HealthBar from "./healthBar";
import SelfStatus from "./selfStatus";
import LoginInfo from "./loginInfo";
import {
  handleWindowDragMouseDown,
  handleWindowHeaderDoubleClick,
} from "./WindowControls";
import Zoid_logo from "@/assets/images/svg/zoid_logo.svg";

const Header = ({ onOpenSetup }: { onOpenSetup?: () => void }) => {
  return (
    <div
      data-tauri-drag-region
      onMouseDown={handleWindowDragMouseDown}
      onDoubleClick={handleWindowHeaderDoubleClick}
      className="header-native-theme relative flex items-center justify-between gap-2 sm:gap-4 px-4 sm:px-6 py-0 w-full h-full
      bg-white dark:bg-[#292D33]
      border-b border-slate-200 dark:border-[#252B35]
      transition-colors duration-200 select-none"
    >
      {/* Brand logo & title */}
      <div className="flex items-center h-full shrink-0">
        <div className="flex items-center space-x-2.5">
          <img
            src={Zoid_logo}
            alt="ZOID Logo"
            className="w-6 h-6 object-contain pointer-events-none"
          />

          <p className="text-slate-900 dark:text-white font-serif font-bold text-lg tracking-[0.05em]">
            ZOID
          </p>
        </div>
      </div>

      {/* Centered Health status */}
      <div className="flex-1 min-w-0 flex items-center justify-center lg:justify-end h-full px-1 sm:px-3 lg:pr-4">
        {/* HealthBar stays mounted (hidden) so its SSE/polling feeds keep running */}
        <HealthBar hidden />
        <SelfStatus />
      </div>

      {/* User info & Window controls */}
      <div className="flex items-center justify-end h-full shrink-0">
        <LoginInfo onOpenSetup={onOpenSetup} />
      </div>
    </div>
  );
};

export default Header;
