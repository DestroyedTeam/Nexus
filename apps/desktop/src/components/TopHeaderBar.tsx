import React, { useEffect, useRef, useState } from "react";
import {
  Activity,
  AlertTriangle,
  CalendarClock,
  FileDiff,
  GitBranch,
  GitFork,
  Globe,
  Info,
  Layers,
  MessageCircleQuestion,
  MessageSquareWarning,
  MonitorSmartphone,
  MoreHorizontal,
  OctagonX,
  PanelLeftOpen,
  PanelRight,
  ScanEye,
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
import type { InspectorTab } from "../lib/types";

export type { InspectorTab };

export interface TopHeaderBarProps {
  dict: Dictionary;
  sidebarCollapsed: boolean;
  sessionTitle: string;
  branchLabel: string;
  rwiModeEnabled: boolean;
  rwiStatus: ComputerUseSubstrateStatus | null;
  rwiTurnActive?: boolean;
  pendingApprovalCount: number;
  inspectorOpen: boolean;
  inspectorTab: InspectorTab;
  terminalActive?: boolean;
  diffCount: number;
  artifactCount: number;
  subagentCount?: number;
  contextPopoverOpen: boolean;
  contextBreakdown: ContextWindowBreakdown | null;
  sessionCost: SessionCostSummary | null;
  selectedModel: string;
  btwOpen: boolean;
  gitChangedCount?: number;
  worktreeCount?: number;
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
  onOpenGitPanel?: () => void;
  onOpenScheduledTasks?: () => void;
  onOpenPromptXRay?: () => void;
  pendingRestartCount?: number;
  onOpenRestartSettings?: () => void;
  onOpenFeedback?: () => void;
  onOpenAbout?: () => void;
  locale?: "zh-CN" | "en-US";
}

const RING_RADIUS = 5.5;
const RING_CIRCUMFERENCE = 2 * Math.PI * RING_RADIUS;

export const TopHeaderBar: React.FC<TopHeaderBarProps> = ({
  dict,
  sidebarCollapsed,
  sessionTitle,
  branchLabel,
  rwiModeEnabled,
  rwiStatus,
  rwiTurnActive = false,
  pendingApprovalCount,
  inspectorOpen,
  inspectorTab,
  terminalActive,
  diffCount,
  artifactCount,
  subagentCount = 0,
  contextPopoverOpen,
  contextBreakdown,
  sessionCost,
  selectedModel,
  btwOpen,
  gitChangedCount,
  worktreeCount,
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
  onOpenGitPanel,
  onOpenScheduledTasks,
  onOpenPromptXRay,
  pendingRestartCount = 0,
  onOpenRestartSettings,
  onOpenFeedback,
  onOpenAbout,
  locale = "zh-CN",
}) => {
  const [moreMenuOpen, setMoreMenuOpen] = useState(false);
  const moreMenuRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!moreMenuOpen) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        setMoreMenuOpen(false);
      }
    };
    const onPointerDown = (event: PointerEvent) => {
      if (event.target instanceof Node && !moreMenuRef.current?.contains(event.target)) {
        setMoreMenuOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    document.addEventListener("pointerdown", onPointerDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      document.removeEventListener("pointerdown", onPointerDown);
    };
  }, [moreMenuOpen]);

  const activeLeaseCount = rwiStatus?.active_leases.length ?? 0;
  const showAmbientRwiHud = rwiModeEnabled || activeLeaseCount > 0;
  const hasLiveRwiActivity = activeLeaseCount > 0 || Boolean(rwiTurnActive);
  const ctxPct =
    contextBreakdown !== null && contextBreakdown !== undefined
      ? Math.max(0, Math.min(100, Math.round(contextBreakdown.utilization_pct)))
      : 0;
  const ringOffset = RING_CIRCUMFERENCE * (1 - ctxPct / 100);
  const effectiveGitChanges = gitChangedCount ?? diffCount;
  const hasSecondaryActive =
    btwOpen ||
    (inspectorOpen &&
      (inspectorTab === "subagents" ||
        inspectorTab === "artifacts" ||
        inspectorTab === "preview" ||
        inspectorTab === "diff" ||
        inspectorTab === "rwi" ||
        inspectorTab === "trace"));

  const handleOpenGit = () => {
    if (onOpenGitPanel) {
      onOpenGitPanel();
    } else {
      onToggleInspectorTab("git");
    }
  };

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

        <button
          type="button"
          className="nx-branch-badge is-clickable"
          onClick={handleOpenGit}
          title={dict.topbar.branchSwitchAria}
          {...axProps("nx-topbar-btn-branch-pill", dict.topbar.branchSwitchAria)}
        >
          <GitBranch size={11} strokeWidth={1.85} aria-hidden="true" focusable="false" />
          <span>{branchLabel}</span>
          {typeof worktreeCount === "number" && worktreeCount > 1 && (
            <span className="nx-branch-wt-badge">{worktreeCount}w</span>
          )}
        </button>
      </div>

      <div className="nx-topbar-right">
        {showAmbientRwiHud && (
          <div
            role="status"
            className={`nx-ambient-rwi-hud ${hasLiveRwiActivity ? "is-active" : "is-standby"}`}
            {...axProps(
              "nx-topbar-hud-rwi",
              hasLiveRwiActivity ? dict.topbar.rwiControlActive : dict.topbar.rwiReadyLabel
            )}
          >
            <span className="nx-ambient-dot" aria-hidden="true" />
            <span className="nx-ambient-label">
              {activeLeaseCount > 0
                ? dict.topbar.rwiLeaseCount(activeLeaseCount)
                : hasLiveRwiActivity
                  ? dict.topbar.rwiControlActive
                  : dict.topbar.rwiReadyLabel}
            </span>
            {hasLiveRwiActivity && (
              <button
                type="button"
                className="nx-ambient-stop-btn"
                onClick={onEmergencyStopRwi}
                {...axProps("nx-topbar-btn-rwi-stop", dict.topbar.rwiEmergencyStopAria)}
              >
                <OctagonX size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                <span>{dict.topbar.rwiEmergencyStop}</span>
              </button>
            )}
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

        {pendingRestartCount > 0 && (
          <button
            type="button"
            className="nx-topbar-restart-pill"
            onClick={onOpenRestartSettings}
            title={
              locale === "en-US"
                ? `${pendingRestartCount} settings require daemon restart`
                : `${pendingRestartCount} 项冷启动配置需重启守护进程生效`
            }
            {...axProps(
              "nx-topbar-btn-restart-required",
              locale === "en-US"
                ? `Restart (${pendingRestartCount})`
                : `需重启 (${pendingRestartCount})`
            )}
          >
            <AlertTriangle size={12} strokeWidth={2} aria-hidden="true" focusable="false" />
            <span>
              {locale === "en-US"
                ? `Restart (${pendingRestartCount})`
                : `需重启 (${pendingRestartCount})`}
            </span>
          </button>
        )}

        <div className="nx-topbar-drawer-toggles">
          {/* 1. Compact Context Budget Capsule */}
          <div className="nx-context-trigger-wrap">
            <button
              type="button"
              aria-expanded={contextPopoverOpen}
              className={`nx-topbar-capsule-btn nx-context-pill-btn ${
                contextPopoverOpen ? "is-active" : ""
              } ${ctxPct >= 80 ? "is-warn" : ""}`}
              onClick={onToggleContextPopover}
              title={dict.v3.contextBtnAria}
              {...axProps("nx-topbar-btn-context-budget", dict.v3.contextBtnAria)}
            >
              <svg
                width="14"
                height="14"
                viewBox="0 0 14 14"
                className="nx-context-ring"
                aria-hidden="true"
                focusable="false"
              >
                <circle
                  cx="7"
                  cy="7"
                  r={RING_RADIUS}
                  fill="none"
                  stroke="currentColor"
                  strokeOpacity="0.2"
                  strokeWidth="1.6"
                />
                <circle
                  cx="7"
                  cy="7"
                  r={RING_RADIUS}
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="1.6"
                  strokeLinecap="round"
                  strokeDasharray={RING_CIRCUMFERENCE}
                  strokeDashoffset={ringOffset}
                  transform="rotate(-90 7 7)"
                />
              </svg>
              <span className="nx-context-pct-text">{ctxPct}%</span>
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

          {/* 2. Git & Worktree Capsule */}
          <button
            type="button"
            className={`nx-topbar-capsule-btn ${
              inspectorOpen && inspectorTab === "git" ? "is-active" : ""
            }`}
            onClick={handleOpenGit}
            title={dict.topbar.gitCapsuleAria}
            {...axProps("nx-topbar-btn-git", dict.topbar.gitCapsuleAria)}
          >
            <GitBranch size={13} strokeWidth={1.8} aria-hidden="true" focusable="false" />
            <span>{dict.topbar.gitCapsuleLabel}</span>
            {effectiveGitChanges > 0 && (
              <span className="nx-count-badge">{effectiveGitChanges}</span>
            )}
          </button>

          {/* 3. Shared Multi-Tab Terminal Capsule */}
          <button
            type="button"
            aria-pressed={terminalActive ?? (inspectorOpen && inspectorTab === "terminal")}
            className={`nx-topbar-capsule-btn ${
              (terminalActive ?? (inspectorOpen && inspectorTab === "terminal")) ? "is-active" : ""
            }`}
            onClick={() => onToggleInspectorTab("terminal")}
            title={dict.topbar.toggleTerminalAria}
            {...axProps("nx-topbar-btn-inspector-terminal", dict.topbar.toggleTerminalAria)}
          >
            <TerminalSquare size={13} strokeWidth={1.8} aria-hidden="true" focusable="false" />
            <span>{dict.topbar.toggleTerminal}</span>
          </button>

          {/* 4. More Workbench Panels Popover + Right Inspector Collapse (⌘J) */}
          <div className="nx-topbar-more-wrap" ref={moreMenuRef}>
            <button
              type="button"
              aria-expanded={moreMenuOpen}
              className={`nx-topbar-icon-btn ${moreMenuOpen || hasSecondaryActive ? "is-active" : ""}`}
              onClick={() => setMoreMenuOpen((open) => !open)}
              title={dict.topbar.morePanelsAria}
              {...axProps("nx-topbar-btn-more-panels", dict.topbar.morePanelsAria)}
            >
              <MoreHorizontal size={15} strokeWidth={1.8} aria-hidden="true" focusable="false" />
            </button>

            <div
              className={`nx-topbar-more-popover ${moreMenuOpen ? "is-open" : ""}`}
              role="group"
              aria-label={dict.topbar.morePanelsAria}
            >
              <div className="nx-topbar-more-section">
                <div className="nx-topbar-more-heading">{dict.topbar.moreGroupDrawers}</div>
                <button
                  type="button"
                  aria-pressed={btwOpen}
                  className={`nx-topbar-more-item ${btwOpen ? "is-active" : ""}`}
                  onClick={() => {
                    onToggleBtw();
                    setMoreMenuOpen(false);
                  }}
                  {...axProps("nx-topbar-btn-btw", dict.v3.btwBtnAria)}
                >
                  <MessageCircleQuestion size={13} strokeWidth={1.8} aria-hidden="true" focusable="false" />
                  <span className="nx-topbar-more-label">/btw {dict.v3.btwBtnLabel}</span>
                </button>

                {onOpenScheduledTasks && (
                  <button
                    type="button"
                    className="nx-topbar-more-item"
                    onClick={() => {
                      onOpenScheduledTasks();
                      setMoreMenuOpen(false);
                    }}
                    {...axProps("nx-topbar-btn-scheduled-tasks", dict.canvas.scheduledTasks)}
                  >
                    <CalendarClock size={13} strokeWidth={1.8} aria-hidden="true" focusable="false" />
                    <span className="nx-topbar-more-label">{dict.canvas.scheduledTasks}</span>
                  </button>
                )}

                {onOpenPromptXRay && (
                  <button
                    type="button"
                    className="nx-topbar-more-item"
                    onClick={() => {
                      onOpenPromptXRay();
                      setMoreMenuOpen(false);
                    }}
                    {...axProps("nx-topbar-btn-prompt-xray", dict.canvas.promptXRay)}
                  >
                    <ScanEye size={13} strokeWidth={1.8} aria-hidden="true" focusable="false" />
                    <span className="nx-topbar-more-label">{dict.canvas.promptXRay}</span>
                  </button>
                )}
              </div>

              <div className="nx-topbar-more-divider" role="separator" />

              <div className="nx-topbar-more-section">
                <div className="nx-topbar-more-heading">{dict.topbar.moreGroupInspector}</div>
                <button
                  type="button"
                  aria-pressed={inspectorOpen && inspectorTab === "subagents"}
                  className={`nx-topbar-more-item ${
                    inspectorOpen && inspectorTab === "subagents" ? "is-active" : ""
                  }`}
                  onClick={() => {
                    onToggleInspectorTab("subagents");
                    setMoreMenuOpen(false);
                  }}
                  {...axProps("nx-topbar-btn-inspector-subagents", dict.topbar.toggleSubagentsAria)}
                >
                  <GitFork size={13} strokeWidth={1.8} aria-hidden="true" focusable="false" />
                  <span className="nx-topbar-more-label">{dict.topbar.toggleSubagents}</span>
                  {subagentCount > 0 && <span className="nx-count-badge">{subagentCount}</span>}
                </button>

                <button
                  type="button"
                  aria-pressed={inspectorOpen && inspectorTab === "artifacts"}
                  className={`nx-topbar-more-item ${
                    inspectorOpen && inspectorTab === "artifacts" ? "is-active" : ""
                  }`}
                  onClick={() => {
                    onToggleInspectorTab("artifacts");
                    setMoreMenuOpen(false);
                  }}
                  {...axProps("nx-topbar-btn-inspector-artifacts", dict.inspector.tabArtifacts)}
                >
                  <Layers size={13} strokeWidth={1.8} aria-hidden="true" focusable="false" />
                  <span className="nx-topbar-more-label">{dict.topbar.toggleArtifacts}</span>
                  {artifactCount > 0 && <span className="nx-count-badge">{artifactCount}</span>}
                </button>

                <button
                  type="button"
                  aria-pressed={inspectorOpen && inspectorTab === "preview"}
                  className={`nx-topbar-more-item ${
                    inspectorOpen && inspectorTab === "preview" ? "is-active" : ""
                  }`}
                  onClick={() => {
                    onToggleInspectorTab("preview");
                    setMoreMenuOpen(false);
                  }}
                  {...axProps("nx-topbar-btn-inspector-preview", dict.inspector.tabPreview)}
                >
                  <Globe size={13} strokeWidth={1.8} aria-hidden="true" focusable="false" />
                  <span className="nx-topbar-more-label">{dict.topbar.togglePreview}</span>
                </button>

                <button
                  type="button"
                  aria-pressed={inspectorOpen && inspectorTab === "diff"}
                  className={`nx-topbar-more-item ${
                    inspectorOpen && inspectorTab === "diff" ? "is-active" : ""
                  }`}
                  onClick={() => {
                    onToggleInspectorTab("diff");
                    setMoreMenuOpen(false);
                  }}
                  {...axProps("nx-topbar-btn-inspector-diff", dict.topbar.toggleDiffAria)}
                >
                  <FileDiff size={13} strokeWidth={1.8} aria-hidden="true" focusable="false" />
                  <span className="nx-topbar-more-label">{dict.topbar.toggleDiff}</span>
                  {diffCount > 0 && <span className="nx-count-badge">{diffCount}</span>}
                </button>

                <button
                  type="button"
                  aria-pressed={inspectorOpen && inspectorTab === "rwi"}
                  className={`nx-topbar-more-item ${
                    inspectorOpen && inspectorTab === "rwi" ? "is-active" : ""
                  }`}
                  onClick={() => {
                    onToggleInspectorTab("rwi");
                    setMoreMenuOpen(false);
                  }}
                  {...axProps("nx-topbar-btn-inspector-rwi", dict.topbar.toggleRwiAria)}
                >
                  <MonitorSmartphone size={13} strokeWidth={1.8} aria-hidden="true" focusable="false" />
                  <span className="nx-topbar-more-label">{dict.topbar.toggleRwi}</span>
                </button>

                <button
                  type="button"
                  aria-pressed={inspectorOpen && inspectorTab === "trace"}
                  className={`nx-topbar-more-item ${
                    inspectorOpen && inspectorTab === "trace" ? "is-active" : ""
                  }`}
                  onClick={() => {
                    onToggleInspectorTab("trace");
                    setMoreMenuOpen(false);
                  }}
                  {...axProps("nx-topbar-btn-inspector-trace", dict.inspector.tabTrace)}
                >
                  <Activity size={13} strokeWidth={1.8} aria-hidden="true" focusable="false" />
                  <span className="nx-topbar-more-label">{dict.topbar.toggleTrace}</span>
                </button>
              </div>

              {(onOpenFeedback || onOpenAbout) && (
                <>
                  <div className="nx-topbar-more-divider" role="separator" />
                  <div className="nx-topbar-more-section">
                    <div className="nx-topbar-more-heading">
                      {locale === "en-US" ? "Help & About" : "帮助与关于"}
                    </div>
                    {onOpenFeedback && (
                      <button
                        type="button"
                        className="nx-topbar-more-item"
                        onClick={() => {
                          onOpenFeedback();
                          setMoreMenuOpen(false);
                        }}
                        {...axProps(
                          "nx-topbar-btn-feedback",
                          locale === "en-US" ? "Feedback / Report Issue" : "问题反馈 / 提 Issue"
                        )}
                      >
                        <MessageSquareWarning
                          size={13}
                          strokeWidth={1.8}
                          aria-hidden="true"
                          focusable="false"
                        />
                        <span className="nx-topbar-more-label">
                          {locale === "en-US" ? "Feedback / Report Issue" : "问题反馈 / 提 Issue"}
                        </span>
                      </button>
                    )}

                    {onOpenAbout && (
                      <button
                        type="button"
                        className="nx-topbar-more-item"
                        onClick={() => {
                          onOpenAbout();
                          setMoreMenuOpen(false);
                        }}
                        {...axProps(
                          "nx-topbar-btn-about",
                          locale === "en-US" ? "About Nexus" : "关于 Nexus"
                        )}
                      >
                        <Info size={13} strokeWidth={1.8} aria-hidden="true" focusable="false" />
                        <span className="nx-topbar-more-label">
                          {locale === "en-US" ? "About Nexus" : "关于 Nexus"}
                        </span>
                      </button>
                    )}
                  </div>
                </>
              )}
            </div>
          </div>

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
