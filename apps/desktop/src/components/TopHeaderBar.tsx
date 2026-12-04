import React from "react";
import {
  FileDiff,
  GitBranch,
  MonitorSmartphone,
  OctagonX,
  PanelLeft,
  ShieldAlert,
  TerminalSquare,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import type { ComputerUseSubstrateStatus } from "../lib/wireProtocol";

export type InspectorTab = "diff" | "terminal" | "rwi";

export interface TopHeaderBarProps {
  dict: Dictionary;
  sidebarCollapsed: boolean;
  sessionTitle: string;
  branchLabel: string;
  rwiModeEnabled: boolean;
  rwiStatus: ComputerUseSubstrateStatus | null;
  pendingApprovalCount: number;
  inspectorOpen: boolean;
  inspectorTab: InspectorTab;
  diffCount: number;
  onToggleSidebar: () => void;
  onEmergencyStopRwi: () => void;
  onOpenPendingApproval: () => void;
  onToggleInspectorTab: (tab: InspectorTab) => void;
}

export const TopHeaderBar: React.FC<TopHeaderBarProps> = ({
  dict,
  sidebarCollapsed,
  sessionTitle,
  branchLabel,
  rwiModeEnabled,
  rwiStatus,
  pendingApprovalCount,
  inspectorOpen,
  inspectorTab,
  diffCount,
  onToggleSidebar,
  onEmergencyStopRwi,
  onOpenPendingApproval,
  onToggleInspectorTab,
}) => {
  const activeLeaseCount = rwiStatus?.active_leases.length ?? 0;
  const showAmbientRwiHud = rwiModeEnabled || activeLeaseCount > 0;

  return (
    <header
      role="banner"
      className={`nx-topbar ${sidebarCollapsed ? "is-sidebar-collapsed" : ""}`}
      data-tauri-drag-region
      {...axProps("nx-topbar-banner-main", dict.topbar.bannerAria)}
    >
      <div className="nx-topbar-left" data-tauri-drag-region>
        <button
          type="button"
          className="nx-topbar-icon-btn"
          onClick={onToggleSidebar}
          title={sidebarCollapsed ? dict.sidebar.expandAria : dict.sidebar.collapseAria}
          {...axProps(
            "nx-topbar-btn-toggle-sidebar",
            sidebarCollapsed ? dict.sidebar.expandAria : dict.sidebar.collapseAria
          )}
        >
          <PanelLeft size={16} strokeWidth={1.75} aria-hidden="true" focusable="false" />
        </button>

        <h1 className="nx-topbar-title" data-tauri-drag-region>
          {sessionTitle || dict.topbar.untitledThread}
        </h1>

        <span className="nx-branch-badge" data-tauri-drag-region>
          <GitBranch size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
          <span>{branchLabel}</span>
        </span>
      </div>

      <div className="nx-topbar-right">
        {/* Ambient HUD RWI Pill — shown ONLY when RWI mode is enabled or leases are active */}
        {showAmbientRwiHud && (
          <div
            role="status"
            className="nx-ambient-rwi-hud"
            {...axProps("nx-topbar-hud-rwi", dict.topbar.rwiControlActive)}
          >
            <span className="nx-ambient-dot" aria-hidden="true" />
            <span className="nx-ambient-label">
              {activeLeaseCount > 0
                ? dict.topbar.rwiLeaseCount(activeLeaseCount)
                : dict.topbar.rwiControlActive}
            </span>
            <button
              type="button"
              className="nx-ambient-stop-btn"
              onClick={onEmergencyStopRwi}
              {...axProps("nx-topbar-btn-rwi-stop", dict.topbar.rwiEmergencyStopAria)}
            >
              <OctagonX size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              <span>{dict.topbar.rwiEmergencyStop}</span>
            </button>
          </div>
        )}

        {/* Pending L1 Approval pill — shown ONLY when approvals are awaiting human confirmation */}
        {pendingApprovalCount > 0 && (
          <button
            type="button"
            className="nx-approval-pill"
            onClick={onOpenPendingApproval}
            {...axProps(
              "nx-topbar-btn-approval-alert",
              dict.topbar.pendingApprovalAria(pendingApprovalCount)
            )}
          >
            <ShieldAlert size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.topbar.pendingApprovalBadge(pendingApprovalCount)}</span>
          </button>
        )}

        <div className="nx-topbar-drawer-toggles">
          <button
            type="button"
            aria-pressed={inspectorOpen && inspectorTab === "diff"}
            className={`nx-topbar-toggle-btn ${
              inspectorOpen && inspectorTab === "diff" ? "is-active" : ""
            }`}
            onClick={() => onToggleInspectorTab("diff")}
            {...axProps("nx-topbar-btn-inspector-diff", dict.topbar.toggleDiffAria)}
          >
            <FileDiff size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.topbar.toggleDiff}</span>
            {diffCount > 0 && <span className="nx-count-badge">{diffCount}</span>}
          </button>

          <button
            type="button"
            aria-pressed={inspectorOpen && inspectorTab === "terminal"}
            className={`nx-topbar-toggle-btn ${
              inspectorOpen && inspectorTab === "terminal" ? "is-active" : ""
            }`}
            onClick={() => onToggleInspectorTab("terminal")}
            {...axProps("nx-topbar-btn-inspector-terminal", dict.topbar.toggleTerminalAria)}
          >
            <TerminalSquare size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.topbar.toggleTerminal}</span>
          </button>

          <button
            type="button"
            aria-pressed={inspectorOpen && inspectorTab === "rwi"}
            className={`nx-topbar-toggle-btn ${
              inspectorOpen && inspectorTab === "rwi" ? "is-active" : ""
            }`}
            onClick={() => onToggleInspectorTab("rwi")}
            {...axProps("nx-topbar-btn-inspector-rwi", dict.topbar.toggleRwiAria)}
          >
            <MonitorSmartphone size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.topbar.toggleRwi}</span>
          </button>
        </div>
      </div>
    </header>
  );
};
