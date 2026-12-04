import React from "react";
import {
  Activity,
  GitBranch,
  Layers,
  Plus,
  ShieldAlert,
  Sparkles,
  Zap,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { ApprovalRequest, SessionSummary } from "../lib/wireProtocol";
import { INITIAL_WORKTREE_MAP, PROJECT_CATALOG } from "../data/workbenchCatalog";

export interface SidebarNavProps {
  sessions: SessionSummary[];
  activeSessionId: string;
  pendingApprovals: ApprovalRequest[];
  transportMode: "live_uds" | "loopback_wire";
  appliedStreamSeq: number;
  onSelectSession: (sessionId: string) => void;
  onCreateSession: () => void;
  onOpenApprovalModal: (approvalId: string) => void;
}

function slugifyId(raw: string): string {
  return raw.replace(/[^a-zA-Z0-9-]/g, "-").toLowerCase();
}

export const SidebarNav: React.FC<SidebarNavProps> = ({
  sessions,
  activeSessionId,
  pendingApprovals,
  transportMode,
  appliedStreamSeq,
  onSelectSession,
  onCreateSession,
  onOpenApprovalModal,
}) => {
  const hasMatchedSelection = sessions.some((s) => s.session_id === activeSessionId);

  const handleTreeKeyDown = (
    e: React.KeyboardEvent<HTMLLIElement>,
    idx: number,
    sessionId: string
  ) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      onSelectSession(sessionId);
    } else if (e.key === "ArrowDown" && idx + 1 < sessions.length) {
      e.preventDefault();
      const nextId = sessions[idx + 1].session_id;
      onSelectSession(nextId);
      const sibling = e.currentTarget.parentElement?.children.item(idx + 1) as HTMLElement | null;
      sibling?.focus();
    } else if (e.key === "ArrowUp" && idx > 0) {
      e.preventDefault();
      const prevId = sessions[idx - 1].session_id;
      onSelectSession(prevId);
      const sibling = e.currentTarget.parentElement?.children.item(idx - 1) as HTMLElement | null;
      sibling?.focus();
    }
  };

  return (
    <aside
      className="nx-sidebar"
      {...axProps("nx-sidebar-region-nav", "Workspace Projects and Long-Lived Sessions Sidebar")}
    >
      <div className="nx-sidebar-top" data-tauri-drag-region>
        <div className="nx-brand-cluster" data-tauri-drag-region>
          <span className="nx-brand-mark" aria-hidden="true">
            N
          </span>
          <div className="nx-brand-copy" data-tauri-drag-region>
            <span className="nx-brand-title nx-drag-passthrough">Nexus</span>
            <span className="nx-brand-sub nx-drag-passthrough">
              {transportMode === "live_uds" ? "UDS · Live" : "UDS · Loopback"}
            </span>
          </div>
        </div>
        <button
          type="button"
          className="nx-icon-btn"
          onClick={onCreateSession}
          {...axProps("nx-sidebar-btn-new-session", "Create New Long-Lived Session")}
        >
          <Plus size={15} aria-hidden="true" focusable="false" />
        </button>
      </div>

      <div className="nx-sidebar-section-header">
        <span className="nx-section-eyebrow">
          <Layers size={12} aria-hidden="true" focusable="false" />
          LONG-LIVED SESSIONS ({sessions.length})
        </span>
      </div>

      {/* Strict WebKit AXOutline -> direct AXOutlineRow (ul[role=tree] > li[role=treeitem]) */}
      <ul
        role="tree"
        className="nx-session-tree"
        {...axProps("nx-sidebar-tree-sessions", "Long-Lived Project Sessions")}
      >
        {sessions.map((session, idx) => {
          const isSelected =
            session.session_id === activeSessionId || (!hasMatchedSelection && idx === 0);
          const project =
            PROJECT_CATALOG[session.project_id] ?? {
              name: "nexus-workspace",
              repoRoot: "~/Projects/nexus",
            };
          const wtMeta = INITIAL_WORKTREE_MAP[session.title];
          const branch = session.branch ?? wtMeta?.branch ?? "feat/nexus-desktop";
          const sessionApprovals = pendingApprovals.filter(
            (a) => a.session_id === session.session_id
          );
          const itemKey = slugifyId(session.session_id);

          return (
            <li
              key={session.session_id}
              role="treeitem"
              aria-selected={isSelected}
              tabIndex={isSelected ? 0 : -1}
              className={`nx-session-item ${isSelected ? "is-selected" : ""}`}
              onClick={() => onSelectSession(session.session_id)}
              onKeyDown={(e) => handleTreeKeyDown(e, idx, session.session_id)}
              {...axProps(
                `nx-sidebar-session-${itemKey}`,
                `Session ${session.title}, project ${project.name}, branch ${branch}, status ${session.status}, pending approvals ${sessionApprovals.length}`
              )}
            >
              <div className="nx-session-row-top">
                <span
                  className={`nx-status-dot status-${session.status}`}
                  aria-hidden="true"
                />
                <span className="nx-session-project">{project.name}</span>
                <span className="nx-session-rev">rev #{session.state_rev}</span>
              </div>
              <div className="nx-session-title">{session.title}</div>
              <div className="nx-session-meta-row">
                <span className="nx-worktree-pill">
                  <GitBranch size={11} aria-hidden="true" focusable="false" />
                  {branch}
                </span>
                {sessionApprovals.length > 0 && (
                  <span className="nx-l1-badge">
                    <ShieldAlert size={11} aria-hidden="true" focusable="false" />
                    L1 · {sessionApprovals.length}
                  </span>
                )}
              </div>
            </li>
          );
        })}
      </ul>

      {pendingApprovals.length > 0 && (
        <div
          role="region"
          className="nx-sidebar-alert-strip"
          {...axProps("nx-sidebar-region-l1-queue", "Unhandled L1 Approval Queue")}
        >
          <button
            type="button"
            className="nx-l1-urgent-btn"
            onClick={() => onOpenApprovalModal(pendingApprovals[0].approval_id)}
            {...axProps(
              "nx-sidebar-btn-review-l1",
              `Sidebar Queue: Review ${pendingApprovals.length} Unhandled L1 Gate`
            )}
          >
            <ShieldAlert size={14} aria-hidden="true" focusable="false" />
            <span>Review {pendingApprovals.length} Pending L1 Gate</span>
            <kbd aria-hidden="true">⇧⌘A</kbd>
          </button>
        </div>
      )}

      <section
        role="region"
        className="nx-quota-capsule"
        {...axProps(
          "nx-sidebar-region-quota",
          "Subscription Pool Quota and KV Prompt Cache Telemetry"
        )}
      >
        <div className="nx-quota-header">
          <span className="nx-quota-label">
            <Zap size={12} aria-hidden="true" focusable="false" />
            Subscription Pool · Dual-Track
          </span>
          <span className="nx-quota-status">429 Failover Armed</span>
        </div>

        <div className="nx-quota-metrics">
          <div className="nx-metric-cell">
            <span className="nx-metric-k">KV Cache Hit</span>
            <span className="nx-metric-v nx-accent-text">92.6%</span>
          </div>
          <div className="nx-metric-cell">
            <span className="nx-metric-k">Pool Quota</span>
            <span className="nx-metric-v">84.0%</span>
          </div>
          <div className="nx-metric-cell">
            <span className="nx-metric-k">Wire Seq</span>
            <span className="nx-metric-v">#{appliedStreamSeq}</span>
          </div>
        </div>

        <div className="nx-quota-bar-track" aria-hidden="true">
          <div className="nx-quota-bar-fill" style={{ transform: "scaleX(0.926)" }} />
        </div>

        <div className="nx-quota-foot">
          <span>
            <Sparkles size={11} aria-hidden="true" focusable="false" /> Sticky Cache · &lt;3.8k
            Tool Budget
          </span>
          <span>
            <Activity size={11} aria-hidden="true" focusable="false" /> &lt;2ms Mux
          </span>
        </div>
      </section>
    </aside>
  );
};
