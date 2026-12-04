import React from "react";
import {
  Activity,
  FileDiff,
  Gauge,
  GitBranch,
  Globe,
  Layers,
  MessageCircleQuestion,
  MonitorSmartphone,
  OctagonX,
  PanelLeftOpen,
  PanelRight,
  ShieldAlert,
  TerminalSquare,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import type {
  ComputerUseSubstrateStatus,
  ContextWindowBreakdown,
  SessionCostSummary,
} from "../lib/wireProtocol";
import { ContextBudgetPopover } from "./ContextBudgetPopover";

export type InspectorTab = "artifacts" | "preview" | "diff" | "terminal" | "rwi" | "trace";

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
  artifactCount: number;
  contextPopoverOpen: boolean;
  contextBreakdown: ContextWindowBreakdown | null;
  sessionCost: SessionCostSummary | null;
  selectedModel: string;
  btwOpen: boolean;
  onToggleSidebar: () => void;
  onToggleInspector: () => void;
  onEmergencyStopRwi: () => void;
  onOpenPendingApproval: () => void;
  onToggleInspectorTab: (tab: InspectorTab) => void;
  onToggleContextPopover: () => void;
  onCloseContextPopover: () => void;
  onCompactSession: () => Promise<void>;
  onSwitchSessionModel: (modelId: string) => Promise<void>;
  onToggleBtw: () => void;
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
  artifactCount,
  contextPopoverOpen,
  contextBreakdown,
  sessionCost,
  selectedModel,
  btwOpen,
  onToggleSidebar,
  onToggleInspector,
  onEmergencyStopRwi,
  onOpenPendingApproval,
  onToggleInspectorTab,
  onToggleContextPopover,
  onCloseContextPopover,
  onCompactSession,
  onSwitchSessionModel,
  onToggleBtw,
}) => {
  const activeLeaseCount = rwiStatus?.active_leases.length ?? 0;
  const showAmbientRwiHud = rwiModeEnabled || activeLeaseCount > 0;
  const ctxPct = Math.round(contextBreakdown?.utilization_pct ?? 9);

  return (
    <header
      role="banner"
      className={`nx-topbar ${sidebarCollapsed ? "is-sidebar-collapsed" : ""}`}
      data-tauri-drag-region
      {...axProps("nx-topbar-banner-main", dict.topbar.bannerAria)}
    >
      <div className="nx-topbar-left" data-tauri-drag-region>
        {sidebarCollapsed && (
          <button
            type="button"
            className="nx-topbar-icon-btn"
            onClick={onToggleSidebar}
            title={dict.sidebar.expandAria}
            {...axProps("nx-topbar-btn-toggle-sidebar", dict.sidebar.expandAria)}
          >
            <PanelLeftOpen size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />
          </button>
        )}

        <h1 className="nx-topbar-title" data-tauri-drag-region>
          {sessionTitle || dict.topbar.untitledThread}
        </h1>

        <span className="nx-branch-badge" data-tauri-drag-region>
          <GitBranch size={11} strokeWidth={1.75} aria-hidden="true" focusable="false" />
          <span>{branchLabel}</span>
        </span>
      </div>

      <div className="nx-topbar-right">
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
            <ShieldAlert size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.topbar.pendingApprovalBadge(pendingApprovalCount)}</span>
          </button>
        )}

        <div className="nx-topbar-drawer-toggles">
          <div className="nx-context-trigger-wrap">
            <button
              type="button"
              aria-expanded={contextPopoverOpen}
              className={`nx-topbar-toggle-btn nx-context-pill-btn ${
                contextPopoverOpen ? "is-active" : ""
              } ${ctxPct >= 80 ? "is-warn" : ""}`}
              onClick={onToggleContextPopover}
              {...axProps("nx-topbar-btn-context-budget", dict.v3.contextBtnAria)}
            >
              <Gauge size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              <span>{dict.v3.contextBtnLabel}</span>
              <span className="nx-count-badge">{ctxPct}%</span>
            </button>

            <ContextBudgetPopover
              open={contextPopoverOpen}
              dict={dict}
              breakdown={contextBreakdown}
              cost={sessionCost}
              selectedModel={selectedModel}
              onClose={onCloseContextPopover}
              onCompact={onCompactSession}
              onSwitchModel={onSwitchSessionModel}
            />
          </div>

          <button
            type="button"
            aria-pressed={btwOpen}
            className={`nx-topbar-toggle-btn ${btwOpen ? "is-active" : ""}`}
            onClick={onToggleBtw}
            {...axProps("nx-topbar-btn-btw", dict.v3.btwBtnAria)}
          >
            <MessageCircleQuestion size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.v3.btwBtnLabel}</span>
          </button>

          <button
            type="button"
            aria-pressed={inspectorOpen && inspectorTab === "artifacts"}
            className={`nx-topbar-toggle-btn ${
              inspectorOpen && inspectorTab === "artifacts" ? "is-active" : ""
            }`}
            onClick={() => onToggleInspectorTab("artifacts")}
            {...axProps("nx-topbar-btn-inspector-artifacts", dict.inspector.tabArtifacts)}
          >
            <Layers size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.topbar.toggleArtifacts}</span>
            {artifactCount > 0 && <span className="nx-count-badge">{artifactCount}</span>}
          </button>

          <button
            type="button"
            aria-pressed={inspectorOpen && inspectorTab === "preview"}
            className={`nx-topbar-toggle-btn ${
              inspectorOpen && inspectorTab === "preview" ? "is-active" : ""
            }`}
            onClick={() => onToggleInspectorTab("preview")}
            {...axProps("nx-topbar-btn-inspector-preview", dict.inspector.tabPreview)}
          >
            <Globe size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.topbar.togglePreview}</span>
          </button>

          <button
            type="button"
            aria-pressed={inspectorOpen && inspectorTab === "diff"}
            className={`nx-topbar-toggle-btn ${
              inspectorOpen && inspectorTab === "diff" ? "is-active" : ""
            }`}
            onClick={() => onToggleInspectorTab("diff")}
            {...axProps("nx-topbar-btn-inspector-diff", dict.topbar.toggleDiffAria)}
          >
            <FileDiff size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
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
            <TerminalSquare size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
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
            <MonitorSmartphone size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.topbar.toggleRwi}</span>
          </button>

          <button
            type="button"
            aria-pressed={inspectorOpen && inspectorTab === "trace"}
            className={`nx-topbar-toggle-btn ${
              inspectorOpen && inspectorTab === "trace" ? "is-active" : ""
            }`}
            onClick={() => onToggleInspectorTab("trace")}
            {...axProps("nx-topbar-btn-inspector-trace", dict.inspector.tabTrace)}
          >
            <Activity size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.topbar.toggleTrace}</span>
          </button>

          <button
            type="button"
            className={`nx-topbar-icon-btn ${inspectorOpen ? "is-active" : ""}`}
            title={`${dict.topbar.toggleInspectorAria} (⌘J)`}
            onClick={onToggleInspector}
            {...axProps("nx-topbar-btn-toggle-inspector", dict.topbar.toggleInspectorAria)}
          >
            <PanelRight size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />
          </button>
        </div>
      </div>
    </header>
  );
};
