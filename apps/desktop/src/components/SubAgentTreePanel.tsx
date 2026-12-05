import React, { useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  Bot,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Clock,
  Copy,
  Cpu,
  FileText,
  GitFork,
  MessageSquare,
  RefreshCw,
  Send,
  ShieldAlert,
  SlidersHorizontal,
  Square,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";

export type SubAgentNodeStatus =
  | "queued"
  | "running"
  | "succeeded"
  | "completed"
  | "failed"
  | "cancelled"
  | string;

export interface SubAgentTreeNodeView {
  run_id: string;
  parent_run_id: string | null;
  depth: number;
  role: string;
  status: SubAgentNodeStatus;
  summary?: string | null;
  output_log?: string | null;
  outputLog?: string | null;
  error?: string | null;
  model_id?: string | null;
  token_usage_in: number;
  token_usage_out: number;
  tokenUsageIn?: number;
  tokenUsageOut?: number;
  created_at_ms: number;
  finished_at_ms: number | null;
  children: SubAgentTreeNodeView[];
}

export interface SubAgentGovernanceState {
  max_depth: number;
  max_concurrent_per_session: number;
  max_total_per_session: number;
}

export interface SubAgentTreePanelProps {
  dict: Dictionary;
  nodes: SubAgentTreeNodeView[];
  governance: SubAgentGovernanceState;
  activeCount: number;
  totalCount: number;
  onUpdateGovernance: (next: SubAgentGovernanceState) => Promise<void> | void;
  onKillNode: (runId: string, cascade: boolean) => Promise<void> | void;
  onMessageNode?: (runId: string, text: string) => Promise<void> | void;
  onRefresh?: () => Promise<void> | void;
}

function clampInt(value: number, min: number, max: number): number {
  if (!Number.isFinite(value)) return min;
  return Math.max(min, Math.min(max, Math.round(value)));
}

function isNodeActive(status: SubAgentNodeStatus): boolean {
  return status === "running" || status === "queued";
}

function countDescendants(node: SubAgentTreeNodeView): number {
  let count = 0;
  for (const child of node.children) {
    count += 1 + countDescendants(child);
  }
  return count;
}

function hasActiveInSubtree(node: SubAgentTreeNodeView): boolean {
  if (isNodeActive(node.status)) return true;
  return node.children.some((child) => hasActiveInSubtree(child));
}

function formatCompactTokens(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return "0";
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(1)}M`;
  if (value >= 1_000) return `${(value / 1_000).toFixed(1)}k`;
  return String(Math.round(value));
}

function formatSubAgentSummaryPreview(raw: string): string {
  if (!raw) return "";
  return raw
    .split(/\r?\n/)
    .map((line) => line.replace(/^\s*#{1,6}\s+/, "").trim())
    .filter(Boolean)
    .join(" · ");
}

function resolveStatusTone(status: SubAgentNodeStatus): "running" | "ok" | "danger" | "muted" {
  if (status === "running" || status === "queued") return "running";
  if (status === "succeeded" || status === "completed") return "ok";
  if (status === "failed" || status === "cancelled") return "danger";
  return "muted";
}

function resolveStatusLabel(status: SubAgentNodeStatus, dict: Dictionary): string {
  switch (status) {
    case "queued":
      return dict.subagents.statusQueued;
    case "running":
      return dict.subagents.statusRunning;
    case "succeeded":
    case "completed":
      return dict.subagents.statusSucceeded;
    case "failed":
      return dict.subagents.statusFailed;
    case "cancelled":
      return dict.subagents.statusCancelled;
    default:
      return status;
  }
}

interface SubAgentNodeBranchProps {
  node: SubAgentTreeNodeView;
  dict: Dictionary;
  isEn: boolean;
  nowMs: number;
  collapsedMap: Record<string, boolean>;
  killingMap: Record<string, boolean>;
  openMessageMap: Record<string, boolean>;
  openLogMap: Record<string, boolean>;
  copiedLogMap: Record<string, boolean>;
  messageDrafts: Record<string, string>;
  onToggleCollapse: (runId: string) => void;
  onKill: (runId: string, cascade: boolean) => Promise<void>;
  onToggleMessage: (runId: string) => void;
  onToggleLog: (runId: string) => void;
  onCopyLog: (runId: string, text: string) => void;
  onChangeDraft: (runId: string, text: string) => void;
  onSendMessage?: (runId: string) => Promise<void>;
  canMessage: boolean;
}

const SubAgentNodeBranch: React.FC<SubAgentNodeBranchProps> = ({
  node,
  dict,
  isEn,
  nowMs,
  collapsedMap,
  killingMap,
  openMessageMap,
  openLogMap,
  copiedLogMap,
  messageDrafts,
  onToggleCollapse,
  onKill,
  onToggleMessage,
  onToggleLog,
  onCopyLog,
  onChangeDraft,
  onSendMessage,
  canMessage,
}) => {
  const depthLevel = Math.max(1, node.depth);
  const depthTone = Math.min(5, depthLevel);
  const descendantCount = useMemo(() => countDescendants(node), [node]);
  const hasChildren = node.children.length > 0;
  const isCollapsed = Boolean(collapsedMap[node.run_id]);
  const active = isNodeActive(node.status);
  const subtreeActive = useMemo(() => hasActiveInSubtree(node), [node]);
  const statusTone = resolveStatusTone(node.status);
  const statusLabel = resolveStatusLabel(node.status, dict);
  const isKilling = Boolean(killingMap[node.run_id]);
  const isMessageOpen = Boolean(openMessageMap[node.run_id]);
  const isLogOpen = Boolean(openLogMap[node.run_id]);
  const isLogCopied = Boolean(copiedLogMap[node.run_id]);
  const draft = messageDrafts[node.run_id] ?? "";

  const tokensIn =
    Number.isFinite(node.token_usage_in) && node.token_usage_in > 0
      ? node.token_usage_in
      : Number.isFinite(node.tokenUsageIn) && (node.tokenUsageIn ?? 0) > 0
        ? (node.tokenUsageIn ?? 0)
        : 0;
  const tokensOut =
    Number.isFinite(node.token_usage_out) && node.token_usage_out > 0
      ? node.token_usage_out
      : Number.isFinite(node.tokenUsageOut) && (node.tokenUsageOut ?? 0) > 0
        ? (node.tokenUsageOut ?? 0)
        : 0;
  const totalTokens = tokensIn + tokensOut;

  const rawOutputLog = (node.output_log ?? node.outputLog ?? "").trim();
  const rawSummary = (node.summary ?? "").trim();
  const cleanSummaryPreview = formatSubAgentSummaryPreview(rawSummary);
  const rawError = (node.error ?? "").trim();
  const fullLogContent = [
    rawOutputLog || rawSummary,
    rawError ? `${isEn ? "Error" : "错误"}: ${rawError}` : "",
  ]
    .filter(Boolean)
    .join("\n\n");

  const durationMs =
    node.finished_at_ms !== null && node.finished_at_ms >= node.created_at_ms
      ? node.finished_at_ms - node.created_at_ms
      : Math.max(0, nowMs - node.created_at_ms);

  const shortId =
    node.run_id.length > 14 ? `${node.run_id.slice(0, 6)}…${node.run_id.slice(-4)}` : node.run_id;

  return (
    <div
      className={`nx-subagent-tree-branch is-depth-${depthTone} ${
        node.parent_run_id ? "is-child" : "is-root"
      }`}
      role="treeitem"
      aria-expanded={hasChildren ? !isCollapsed : undefined}
    >
      <article
        className={`nx-subagent-tree-node is-status-${statusTone} is-depth-${depthTone} ${
          isLogOpen ? "is-log-open" : ""
        }`}
        data-run-id={node.run_id}
      >
        <div className="nx-subagent-node-header">
          <div className="nx-subagent-node-ident">
            {hasChildren ? (
              <button
                type="button"
                className="nx-subagent-collapse-btn"
                onClick={() => onToggleCollapse(node.run_id)}
                aria-label={
                  isCollapsed
                    ? dict.subagents.expandChildrenAria
                    : dict.subagents.collapseChildrenAria
                }
              >
                {isCollapsed ? (
                  <ChevronRight size={13} strokeWidth={2} aria-hidden="true" />
                ) : (
                  <ChevronDown size={13} strokeWidth={2} aria-hidden="true" />
                )}
              </button>
            ) : (
              <span className="nx-subagent-leaf-dot" aria-hidden="true" />
            )}

            <span className={`nx-subagent-depth-badge is-depth-${depthTone}`}>
              {dict.subagents.depthBadge(depthLevel)}
            </span>

            <span className="nx-subagent-role-name" title={node.role}>
              {node.role}
            </span>

            <code className="nx-subagent-run-id" title={node.run_id}>
              {shortId}
            </code>
          </div>

          <div className="nx-subagent-status-wrap">
            {active && <span className="nx-subagent-pulse-dot" aria-hidden="true" />}
            <span className={`nx-subagent-status-pill is-${statusTone}`}>
              {statusTone === "ok" && (
                <CheckCircle2 size={11} strokeWidth={2.2} aria-hidden="true" />
              )}
              <span>{statusLabel}</span>
            </span>
          </div>
        </div>

        <div className="nx-subagent-metrics-row">
          <span
            className={`nx-subagent-metric-chip ${totalTokens > 0 ? "has-usage" : ""}`}
            title={dict.subagents.tokensLabel(tokensIn, tokensOut)}
          >
            <Cpu size={11} strokeWidth={1.8} aria-hidden="true" />
            <span>
              {formatCompactTokens(tokensIn)}↑ / {formatCompactTokens(tokensOut)}↓
            </span>
          </span>

          <span className="nx-subagent-metric-chip">
            <Clock size={11} strokeWidth={1.8} aria-hidden="true" />
            <span>
              {node.finished_at_ms !== null
                ? dict.subagents.durationLabel(durationMs)
                : dict.subagents.runningElapsedLabel(durationMs)}
            </span>
          </span>

          {hasChildren && (
            <span className="nx-subagent-metric-chip is-children">
              <GitFork size={11} strokeWidth={1.8} aria-hidden="true" />
              <span>{dict.subagents.childrenCountBadge(descendantCount)}</span>
            </span>
          )}

          {node.model_id && (
            <span className="nx-subagent-metric-chip is-model" title={node.model_id}>
              <span>{node.model_id}</span>
            </span>
          )}
        </div>

        <p
          className={`nx-subagent-summary is-clickable ${cleanSummaryPreview ? "" : "is-placeholder"}`}
          onClick={() => onToggleLog(node.run_id)}
          title={isEn ? "Click to expand full output log" : "点击展开完整子代理输出与日志"}
        >
          {cleanSummaryPreview || dict.subagents.noSummaryFallback}
        </p>

        <div className="nx-subagent-node-actions">
          <button
            type="button"
            className={`nx-mini-btn ${isLogOpen ? "is-active" : ""}`}
            aria-expanded={isLogOpen}
            onClick={() => onToggleLog(node.run_id)}
            {...axProps(
              `nx-subagent-btn-log-${node.run_id}`,
              isEn ? "View subagent output log" : "查看子代理日志"
            )}
          >
            <FileText size={11} strokeWidth={1.85} aria-hidden="true" />
            <span>
              {isLogOpen
                ? isEn
                  ? "Hide Log"
                  : "收起日志"
                : isEn
                  ? "View Log"
                  : "查看日志"}
            </span>
          </button>

          {canMessage && active && (
            <button
              type="button"
              className={`nx-mini-btn ${isMessageOpen ? "is-active" : ""}`}
              onClick={() => onToggleMessage(node.run_id)}
            >
              <MessageSquare size={11} strokeWidth={1.8} aria-hidden="true" />
              <span>{dict.subagents.messageToggleBtn}</span>
            </button>
          )}

          {(active || subtreeActive) && (
            <button
              type="button"
              className="nx-mini-btn is-danger"
              disabled={isKilling || !active}
              onClick={() => void onKill(node.run_id, false)}
              aria-label={dict.subagents.killCurrentAria}
            >
              <Square size={10} strokeWidth={2} aria-hidden="true" />
              <span>{dict.subagents.killCurrentBtn}</span>
            </button>
          )}

          {hasChildren && (active || subtreeActive) && (
            <button
              type="button"
              className="nx-subagent-cascade-btn"
              disabled={isKilling || !subtreeActive}
              onClick={() => void onKill(node.run_id, true)}
              aria-label={dict.subagents.killCascadeAria(descendantCount)}
            >
              <ShieldAlert size={11} strokeWidth={2} aria-hidden="true" />
              <span>{dict.subagents.killCascadeBtn(descendantCount)}</span>
            </button>
          )}
        </div>

        {isLogOpen && (
          <div
            className="nx-subagent-log-drawer"
            role="region"
            aria-label={isEn ? "Subagent output details" : "子代理日志与输出详情"}
          >
            <div className="nx-subagent-log-head">
              <div className="nx-subagent-log-meta">
                <span className="nx-subagent-log-title">
                  {isEn ? "Output & Telemetry" : "输出与日志详情"}
                </span>
                <span className="nx-subagent-log-tokens">
                  {tokensIn.toLocaleString()} in · {tokensOut.toLocaleString()} out
                </span>
              </div>
              <div className="nx-subagent-log-tools">
                <button
                  type="button"
                  className="nx-mini-btn"
                  disabled={!fullLogContent}
                  onClick={() => onCopyLog(node.run_id, fullLogContent)}
                >
                  {isLogCopied ? (
                    <Check size={11} strokeWidth={2.1} aria-hidden="true" />
                  ) : (
                    <Copy size={11} strokeWidth={1.85} aria-hidden="true" />
                  )}
                  <span>
                    {isLogCopied
                      ? isEn
                        ? "Copied"
                        : "已复制"
                      : isEn
                        ? "Copy"
                        : "复制输出"}
                  </span>
                </button>
                <button
                  type="button"
                  className="nx-mini-btn"
                  onClick={() => onToggleLog(node.run_id)}
                  aria-label={isEn ? "Close output drawer" : "关闭日志详情"}
                >
                  <X size={11} strokeWidth={2} aria-hidden="true" />
                </button>
              </div>
            </div>
            <pre className="nx-subagent-log-pre">
              {fullLogContent ||
                (isEn
                  ? "No detailed output captured for this subagent run yet."
                  : "该子代理暂无可展示的详细输出日志。")}
            </pre>
          </div>
        )}

        {canMessage && active && isMessageOpen && onSendMessage && (
          <form
            className="nx-subagent-message-form"
            onSubmit={(e) => {
              e.preventDefault();
              void onSendMessage(node.run_id);
            }}
          >
            <input
              type="text"
              className="nx-subagent-message-input"
              value={draft}
              placeholder={dict.subagents.messagePlaceholder}
              onChange={(e) => onChangeDraft(node.run_id, e.target.value)}
            />
            <button
              type="submit"
              className="nx-mini-btn is-primary"
              disabled={!draft.trim()}
            >
              <Send size={11} strokeWidth={1.9} aria-hidden="true" />
              <span>{dict.subagents.messageSendBtn}</span>
            </button>
          </form>
        )}
      </article>

      {hasChildren && !isCollapsed && (
        <div className="nx-subagent-children" role="group">
          {node.children.map((child) => (
            <SubAgentNodeBranch
              key={child.run_id}
              node={child}
              dict={dict}
              isEn={isEn}
              nowMs={nowMs}
              collapsedMap={collapsedMap}
              killingMap={killingMap}
              openMessageMap={openMessageMap}
              openLogMap={openLogMap}
              copiedLogMap={copiedLogMap}
              messageDrafts={messageDrafts}
              onToggleCollapse={onToggleCollapse}
              onKill={onKill}
              onToggleMessage={onToggleMessage}
              onToggleLog={onToggleLog}
              onCopyLog={onCopyLog}
              onChangeDraft={onChangeDraft}
              onSendMessage={onSendMessage}
              canMessage={canMessage}
            />
          ))}
        </div>
      )}
    </div>
  );
};

export const SubAgentTreePanel: React.FC<SubAgentTreePanelProps> = ({
  dict,
  nodes,
  governance,
  activeCount,
  totalCount,
  onUpdateGovernance,
  onKillNode,
  onMessageNode,
  onRefresh,
}) => {
  const [tuningOpen, setTuningOpen] = useState(false);
  const [draftGov, setDraftGov] = useState<SubAgentGovernanceState>({
    max_depth: clampInt(governance.max_depth, 1, 5),
    max_concurrent_per_session: clampInt(governance.max_concurrent_per_session, 1, 16),
    max_total_per_session: clampInt(governance.max_total_per_session, 1, 64),
  });
  const [savingGov, setSavingGov] = useState(false);
  const [savedFeedback, setSavedFeedback] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [collapsedMap, setCollapsedMap] = useState<Record<string, boolean>>({});
  const [killingMap, setKillingMap] = useState<Record<string, boolean>>({});
  const [openMessageMap, setOpenMessageMap] = useState<Record<string, boolean>>({});
  const [openLogMap, setOpenLogMap] = useState<Record<string, boolean>>({});
  const [copiedLogMap, setCopiedLogMap] = useState<Record<string, boolean>>({});
  const [messageDrafts, setMessageDrafts] = useState<Record<string, string>>({});
  const [nowMs, setNowMs] = useState(() => Date.now());

  const isEn = dict.language.toggleShort === "EN" || dict.subagents.quotaBarLabel === "SubAgent Quota";

  useEffect(() => {
    setDraftGov({
      max_depth: clampInt(governance.max_depth, 1, 5),
      max_concurrent_per_session: clampInt(governance.max_concurrent_per_session, 1, 16),
      max_total_per_session: clampInt(governance.max_total_per_session, 1, 64),
    });
  }, [
    governance.max_depth,
    governance.max_concurrent_per_session,
    governance.max_total_per_session,
  ]);

  useEffect(() => {
    if (activeCount <= 0) return;
    const timer = window.setInterval(() => {
      setNowMs(Date.now());
    }, 1000);
    return () => window.clearInterval(timer);
  }, [activeCount]);

  const concurrentRatio =
    governance.max_concurrent_per_session > 0
      ? Math.min(100, Math.round((activeCount / governance.max_concurrent_per_session) * 100))
      : 0;
  const totalRatio =
    governance.max_total_per_session > 0
      ? Math.min(100, Math.round((totalCount / governance.max_total_per_session) * 100))
      : 0;
  const pressureTone =
    concurrentRatio >= 100 || totalRatio >= 100
      ? "is-danger"
      : concurrentRatio >= 75 || totalRatio >= 75
        ? "is-warn"
        : "is-ok";

  const hasGovChanges =
    draftGov.max_depth !== governance.max_depth ||
    draftGov.max_concurrent_per_session !== governance.max_concurrent_per_session ||
    draftGov.max_total_per_session !== governance.max_total_per_session;

  const handleSaveGovernance = async (e: React.FormEvent) => {
    e.preventDefault();
    if (savingGov) return;
    setSavingGov(true);
    try {
      const sanitized: SubAgentGovernanceState = {
        max_depth: clampInt(draftGov.max_depth, 1, 5),
        max_concurrent_per_session: clampInt(draftGov.max_concurrent_per_session, 1, 16),
        max_total_per_session: clampInt(draftGov.max_total_per_session, 1, 64),
      };
      await onUpdateGovernance(sanitized);
      setSavedFeedback(true);
      window.setTimeout(() => setSavedFeedback(false), 1800);
    } finally {
      setSavingGov(false);
    }
  };

  const handleRefresh = async () => {
    if (!onRefresh || refreshing) return;
    setRefreshing(true);
    try {
      await onRefresh();
    } finally {
      setRefreshing(false);
    }
  };

  const handleKill = async (runId: string, cascade: boolean) => {
    setKillingMap((prev) => ({ ...prev, [runId]: true }));
    try {
      await onKillNode(runId, cascade);
    } finally {
      setKillingMap((prev) => {
        const next = { ...prev };
        delete next[runId];
        return next;
      });
    }
  };

  const handleSendMessage = async (runId: string) => {
    if (!onMessageNode) return;
    const text = (messageDrafts[runId] ?? "").trim();
    if (!text) return;
    setMessageDrafts((prev) => ({ ...prev, [runId]: "" }));
    await onMessageNode(runId, text);
  };

  const handleCopyLog = (runId: string, text: string) => {
    if (!text) return;
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(text).catch(() => {});
    }
    setCopiedLogMap((prev) => ({ ...prev, [runId]: true }));
    window.setTimeout(() => {
      setCopiedLogMap((prev) => {
        const next = { ...prev };
        delete next[runId];
        return next;
      });
    }, 1500);
  };

  return (
    <section
      className="nx-subagent-panel"
      {...axProps("nx-subagent-tree-panel", dict.subagents.panelAria)}
    >
      {/* Top Governance Quota Console */}
      <div className={`nx-subagent-quota-bar ${pressureTone}`}>
        <div className="nx-subagent-quota-head">
          <div className="nx-subagent-quota-title-group">
            <span className="nx-subagent-quota-icon" aria-hidden="true">
              {pressureTone === "is-danger" ? (
                <AlertTriangle size={13} strokeWidth={1.9} />
              ) : (
                <Bot size={13} strokeWidth={1.9} />
              )}
            </span>
            <div className="nx-subagent-quota-copy">
              <div className="nx-subagent-quota-label-row">
                <span className="nx-subagent-quota-title">{dict.subagents.quotaBarLabel}</span>
                {savedFeedback && (
                  <span className="nx-subagent-saved-pill">
                    <Check size={10} strokeWidth={2.2} aria-hidden="true" />
                    <span>{dict.subagents.quotaSavedHint}</span>
                  </span>
                )}
              </div>
              <div
                className="nx-subagent-quota-chips"
                aria-label={dict.subagents.quotaSummary(
                  activeCount,
                  governance.max_concurrent_per_session,
                  totalCount,
                  governance.max_total_per_session,
                  governance.max_depth
                )}
              >
                <span className="nx-subagent-quota-chip">
                  <span className="nx-subagent-quota-chip-key">
                    {isEn ? "Active" : "并发"}
                  </span>
                  <strong className="nx-subagent-quota-chip-val">
                    {activeCount}/{governance.max_concurrent_per_session}
                  </strong>
                </span>
                <span className="nx-subagent-quota-chip">
                  <span className="nx-subagent-quota-chip-key">
                    {isEn ? "Total" : "累计"}
                  </span>
                  <strong className="nx-subagent-quota-chip-val">
                    {totalCount}/{governance.max_total_per_session}
                  </strong>
                </span>
                <span className="nx-subagent-quota-chip">
                  <span className="nx-subagent-quota-chip-key">
                    {isEn ? "Max Depth" : "最大深度"}
                  </span>
                  <strong className="nx-subagent-quota-chip-val">
                    L{governance.max_depth}
                  </strong>
                </span>
              </div>
            </div>
          </div>

          <div className="nx-subagent-quota-actions">
            {onRefresh && (
              <button
                type="button"
                className="nx-mini-btn"
                onClick={() => void handleRefresh()}
                disabled={refreshing}
                {...axProps("nx-subagent-btn-refresh", dict.subagents.refreshAria)}
              >
                <RefreshCw
                  size={11}
                  strokeWidth={1.9}
                  className={refreshing ? "nx-spin" : undefined}
                  aria-hidden="true"
                />
                <span>{dict.subagents.refreshBtn}</span>
              </button>
            )}
            <button
              type="button"
              className={`nx-mini-btn ${tuningOpen ? "is-active" : ""}`}
              onClick={() => setTuningOpen((prev) => !prev)}
              aria-expanded={tuningOpen}
              {...axProps("nx-subagent-btn-tune-quota", dict.subagents.quotaEditBtn)}
            >
              {tuningOpen ? (
                <X size={11} strokeWidth={2} aria-hidden="true" />
              ) : (
                <SlidersHorizontal size={11} strokeWidth={1.9} aria-hidden="true" />
              )}
              <span>{tuningOpen ? dict.subagents.quotaCloseBtn : dict.subagents.quotaEditBtn}</span>
            </button>
          </div>
        </div>

        {/* Quota Utilization Micro-Meters */}
        <div className="nx-subagent-quota-meters" aria-hidden="true">
          <div className="nx-subagent-meter">
            <div
              className={`nx-subagent-meter-fill ${
                concurrentRatio >= 100 ? "is-danger" : concurrentRatio >= 75 ? "is-warn" : ""
              }`}
              style={{ width: `${concurrentRatio}%` }}
            />
          </div>
          <div className="nx-subagent-meter">
            <div
              className={`nx-subagent-meter-fill ${
                totalRatio >= 100 ? "is-danger" : totalRatio >= 75 ? "is-warn" : ""
              }`}
              style={{ width: `${totalRatio}%` }}
            />
          </div>
        </div>

        {/* Expandable Governance Tuning Drawer */}
        {tuningOpen && (
          <form
            className="nx-subagent-quota-editor"
            onSubmit={(e) => void handleSaveGovernance(e)}
          >
            <div className="nx-subagent-slider-row">
              <div className="nx-subagent-slider-head">
                <label htmlFor="nx-subagent-range-depth">{dict.subagents.quotaDepthLabel}</label>
                <span className="nx-subagent-slider-val">L{draftGov.max_depth}</span>
              </div>
              <input
                id="nx-subagent-range-depth"
                type="range"
                className="nx-uios-range"
                min={1}
                max={5}
                step={1}
                value={draftGov.max_depth}
                onChange={(e) =>
                  setDraftGov((prev) => ({
                    ...prev,
                    max_depth: clampInt(Number(e.target.value), 1, 5),
                  }))
                }
              />
            </div>

            <div className="nx-subagent-slider-row">
              <div className="nx-subagent-slider-head">
                <label htmlFor="nx-subagent-range-concurrent">
                  {dict.subagents.quotaConcurrentLabel}
                </label>
                <span className="nx-subagent-slider-val">
                  {draftGov.max_concurrent_per_session}
                </span>
              </div>
              <input
                id="nx-subagent-range-concurrent"
                type="range"
                className="nx-uios-range"
                min={1}
                max={16}
                step={1}
                value={draftGov.max_concurrent_per_session}
                onChange={(e) =>
                  setDraftGov((prev) => ({
                    ...prev,
                    max_concurrent_per_session: clampInt(Number(e.target.value), 1, 16),
                  }))
                }
              />
            </div>

            <div className="nx-subagent-slider-row">
              <div className="nx-subagent-slider-head">
                <label htmlFor="nx-subagent-range-total">{dict.subagents.quotaTotalLabel}</label>
                <span className="nx-subagent-slider-val">{draftGov.max_total_per_session}</span>
              </div>
              <input
                id="nx-subagent-range-total"
                type="range"
                className="nx-uios-range"
                min={1}
                max={64}
                step={1}
                value={draftGov.max_total_per_session}
                onChange={(e) =>
                  setDraftGov((prev) => ({
                    ...prev,
                    max_total_per_session: clampInt(Number(e.target.value), 1, 64),
                  }))
                }
              />
            </div>

            <div className="nx-subagent-quota-editor-footer">
              <button
                type="button"
                className="nx-mini-btn"
                disabled={!hasGovChanges || savingGov}
                onClick={() =>
                  setDraftGov({
                    max_depth: clampInt(governance.max_depth, 1, 5),
                    max_concurrent_per_session: clampInt(
                      governance.max_concurrent_per_session,
                      1,
                      16
                    ),
                    max_total_per_session: clampInt(governance.max_total_per_session, 1, 64),
                  })
                }
              >
                {dict.subagents.quotaResetBtn}
              </button>
              <button
                type="submit"
                className="nx-mini-btn is-primary"
                disabled={!hasGovChanges || savingGov}
                {...axProps("nx-subagent-btn-save-quota", dict.subagents.quotaSaveBtn)}
              >
                {savingGov ? dict.subagents.quotaSavingBtn : dict.subagents.quotaSaveBtn}
              </button>
            </div>
          </form>
        )}
      </div>

      {/* Recursive SubAgent Tree Body */}
      <div className="nx-subagent-tree-scroll">
        {nodes.length === 0 ? (
          <div className="nx-subagent-empty">
            <div className="nx-subagent-empty-icon" aria-hidden="true">
              <GitFork size={22} strokeWidth={1.6} />
            </div>
            <h4 className="nx-subagent-empty-title">{dict.subagents.emptyTitle}</h4>
            <p className="nx-subagent-empty-sub">{dict.subagents.emptySubtitle}</p>
          </div>
        ) : (
          <div className="nx-subagent-tree" role="tree" aria-label={dict.subagents.title}>
            {nodes.map((rootNode) => (
              <SubAgentNodeBranch
                key={rootNode.run_id}
                node={rootNode}
                dict={dict}
                isEn={isEn}
                nowMs={nowMs}
                collapsedMap={collapsedMap}
                killingMap={killingMap}
                openMessageMap={openMessageMap}
                openLogMap={openLogMap}
                copiedLogMap={copiedLogMap}
                messageDrafts={messageDrafts}
                onToggleCollapse={(runId) =>
                  setCollapsedMap((prev) => ({ ...prev, [runId]: !prev[runId] }))
                }
                onKill={handleKill}
                onToggleMessage={(runId) =>
                  setOpenMessageMap((prev) => ({ ...prev, [runId]: !prev[runId] }))
                }
                onToggleLog={(runId) =>
                  setOpenLogMap((prev) => ({ ...prev, [runId]: !prev[runId] }))
                }
                onCopyLog={handleCopyLog}
                onChangeDraft={(runId, text) =>
                  setMessageDrafts((prev) => ({ ...prev, [runId]: text }))
                }
                onSendMessage={onMessageNode ? handleSendMessage : undefined}
                canMessage={Boolean(onMessageNode)}
              />
            ))}
          </div>
        )}
      </div>
    </section>
  );
};
