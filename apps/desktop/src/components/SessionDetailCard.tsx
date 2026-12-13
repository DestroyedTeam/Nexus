import React, { useEffect, useRef, useState } from "react";
import {
  Activity,
  CalendarClock,
  Check,
  ChevronDown,
  Clock,
  Coins,
  Copy,
  Cpu,
  Folder,
  FolderGit2,
  GitBranch,
  Layers,
  Terminal,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import { nexusBridge } from "../lib/tauriBridge";
import { formatDetailedDateTime, formatFullDateTime } from "../lib/timeFormat";
import type {
  ContextWindowBreakdown,
  SessionCostSummary,
  SessionStatus,
} from "../lib/wireProtocol";

export interface SessionDetailCardProps {
  dict: Dictionary;
  sessionId: string;
  sessionStatus: SessionStatus;
  selectedModelLabel: string;
  reasoningEffort: string;
  serviceTier?: string;
  projectName: string;
  branchLabel: string;
  worktreePath?: string | null;
  projectRootPath?: string | null;
  turnCount: number;
  toolCallCount: number;
  totalToolDurationMs: number;
  estimatedTokens: number;
  contextBudget?: ContextWindowBreakdown | null;
  sessionCost?: SessionCostSummary | null;
  sessionUpdatedAtMs?: number;
  sessionCreatedAtMs?: number;
  onCopySessionId?: (sessionId: string) => void;
  onOpenGitPanel?: () => void;
  onOpenBottomTerminal?: () => void;
}

function formatDurationMs(ms: number): string {
  if (ms < 1000) return `${ms}ms`;
  const sec = ms / 1000;
  if (sec < 60) return `${sec.toFixed(1)}s`;
  const mins = Math.floor(sec / 60);
  const rem = Math.round(sec % 60);
  return `${mins}m ${rem}s`;
}

function formatCompactModelLabel(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "";
  return trimmed.replace(/^(?:group|auto|codex|ollama|openai|anthropic)\//i, "");
}

function formatReasoningEffortLabel(raw: string, isEn: boolean): string {
  const lower = raw.trim().toLowerCase();
  if (isEn) {
    if (lower === "xhigh") return "xhigh";
    return lower || raw;
  }
  switch (lower) {
    case "low":
      return "低";
    case "medium":
      return "中";
    case "high":
      return "高";
    case "xhigh":
      return "极高";
    default:
      return raw;
  }
}

function normalizeFsPath(raw: string | null | undefined): string | null {
  const trimmed = raw?.trim();
  if (!trimmed) return null;
  const cleaned = trimmed.replace(/[\\/]+$/, "");
  return cleaned || "/";
}

function detectIsolatedWorktree(
  worktreePath: string | null,
  projectRootPath: string | null
): boolean {
  if (!worktreePath) return false;
  if (projectRootPath && worktreePath !== projectRootPath) {
    return true;
  }
  return /([/\\]\.?worktrees?[/\\]|-wt-|worktree)/i.test(worktreePath);
}

export const SessionDetailCard: React.FC<SessionDetailCardProps> = ({
  dict,
  sessionId,
  sessionStatus,
  selectedModelLabel,
  reasoningEffort,
  serviceTier,
  projectName,
  branchLabel,
  worktreePath = null,
  projectRootPath = null,
  turnCount,
  toolCallCount,
  totalToolDurationMs,
  estimatedTokens,
  contextBudget = null,
  sessionCost = null,
  sessionUpdatedAtMs = 0,
  sessionCreatedAtMs = 0,
  onCopySessionId,
  onOpenGitPanel,
  onOpenBottomTerminal,
}) => {
  const [isOpen, setIsOpen] = useState(false);
  const [copiedId, setCopiedId] = useState(false);
  const [fetchedBudget, setFetchedBudget] = useState<ContextWindowBreakdown | null>(null);
  const [fetchedCost, setFetchedCost] = useState<SessionCostSummary | null>(null);

  const anchorRef = useRef<HTMLDivElement | null>(null);

  const effectiveBudget = contextBudget ?? fetchedBudget;
  const effectiveCost = sessionCost ?? fetchedCost;

  useEffect(() => {
    setFetchedBudget(null);
    setFetchedCost(null);
  }, [sessionId]);

  useEffect(() => {
    if (!isOpen || !sessionId) return;
    let cancelled = false;
    if (!contextBudget) {
      void nexusBridge
        .getContextBudget(sessionId)
        .then((res) => {
          if (!cancelled && res.kind === "context_budget_report") {
            setFetchedBudget(res.breakdown);
          }
        })
        .catch(() => {});
    }
    if (!sessionCost) {
      void nexusBridge
        .getSessionCost(sessionId)
        .then((res) => {
          if (!cancelled && res.kind === "session_cost_report") {
            setFetchedCost(res.cost);
          }
        })
        .catch(() => {});
    }
    return () => {
      cancelled = true;
    };
  }, [isOpen, sessionId, contextBudget, sessionCost]);

  useEffect(() => {
    if (!isOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setIsOpen(false);
      }
    };
    const onPointerDown = (e: PointerEvent) => {
      if (e.target instanceof Node && !anchorRef.current?.contains(e.target)) {
        setIsOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    document.addEventListener("pointerdown", onPointerDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      document.removeEventListener("pointerdown", onPointerDown);
    };
  }, [isOpen]);

  if (!sessionId) return null;

  const statusTone =
    sessionStatus === "running"
      ? "is-running"
      : sessionStatus === "interrupted_awaiting_approval" || sessionStatus === "paused"
        ? "is-waiting"
        : "is-idle";

  const statusLabel =
    sessionStatus === "running"
      ? dict.sessionDetail.statusRunning
      : sessionStatus === "interrupted_awaiting_approval" || sessionStatus === "paused"
        ? dict.sessionDetail.statusWaiting
        : dict.sessionDetail.statusIdle;

  const shortSessionId =
    sessionId.length > 18 ? `${sessionId.slice(0, 10)}…${sessionId.slice(-6)}` : sessionId;

  const totalCostTokens = effectiveCost
    ? effectiveCost.total_input_tokens + effectiveCost.total_output_tokens
    : 0;
  const utilizationPct = effectiveBudget
    ? Math.min(100, Math.max(0, effectiveBudget.utilization_pct))
    : null;

  const handleCopyId = () => {
    if (onCopySessionId) {
      onCopySessionId(sessionId);
    } else if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(sessionId).catch(() => {});
    }
    setCopiedId(true);
    window.setTimeout(() => setCopiedId(false), 1500);
  };

  const isEn = dict.sessionDetail.title === "Session Details";
  const locale = isEn ? "en-US" : "zh-CN";
  const compactModelLabel = formatCompactModelLabel(selectedModelLabel);
  const localizedEffortLabel = formatReasoningEffortLabel(reasoningEffort, isEn);
  const normalizedWorktreePath = normalizeFsPath(worktreePath);
  const normalizedProjectRoot = normalizeFsPath(projectRootPath);
  const displayWorkspacePath = normalizedWorktreePath ?? normalizedProjectRoot;
  const isIsolatedWorktree = detectIsolatedWorktree(
    normalizedWorktreePath,
    normalizedProjectRoot
  );

  return (
    <div
      ref={anchorRef}
      className={`nx-session-detail-anchor nx-session-detail-safe-band ${isOpen ? "is-open" : ""}`}
    >
      <button
        type="button"
        className={`nx-session-detail-pill ${isOpen ? "is-open" : ""}`}
        aria-expanded={isOpen}
        aria-haspopup="dialog"
        onClick={() => {
          setIsOpen((v) => !v);
        }}
        {...axProps("nx-session-detail-trigger", dict.sessionDetail.pillAria)}
      >
        <span className={`nx-status-dot ${statusTone}`} aria-hidden="true" />
        <span className="nx-session-detail-pill-model" title={`${selectedModelLabel} · ${reasoningEffort}`}>
          {compactModelLabel} · {localizedEffortLabel}
        </span>
        <span className="nx-session-detail-pill-sep" aria-hidden="true">
          ·
        </span>
        <span className="nx-session-detail-pill-stat">
          {dict.sessionDetail.turnsToolsSummary(turnCount, toolCallCount)}
        </span>
        <ChevronDown
          size={11}
          strokeWidth={1.9}
          className={`nx-session-detail-caret ${isOpen ? "is-open" : ""}`}
          aria-hidden="true"
        />
      </button>

      {isOpen && (
        <section
          className="nx-session-detail-popover"
          role="dialog"
          aria-label={dict.sessionDetail.popoverAria}
        >
          <header className="nx-session-detail-head">
            <div className="nx-session-detail-title">
              <Activity size={13} strokeWidth={1.9} aria-hidden="true" />
              <span>{dict.sessionDetail.title}</span>
            </div>
            <span className={`nx-session-detail-status-badge ${statusTone}`}>
              <span className={`nx-status-dot ${statusTone}`} aria-hidden="true" />
              <span>{statusLabel}</span>
            </span>
          </header>

          <dl className="nx-session-detail-grid">
            <div className="nx-session-detail-row">
              <dt>
                <Cpu size={12} strokeWidth={1.85} aria-hidden="true" />
                <span>{dict.sessionDetail.modelLabel}</span>
              </dt>
              <dd>
                <span>{compactModelLabel}</span>
                <span className="nx-session-detail-tag">{localizedEffortLabel}</span>
                {serviceTier === "priority" && (
                  <span className="nx-session-detail-tag is-accent">
                    {dict.canvas.serviceTierPriority}
                  </span>
                )}
              </dd>
            </div>

            <div className="nx-session-detail-row">
              <dt>
                <GitBranch size={12} strokeWidth={1.85} aria-hidden="true" />
                <span>{dict.sessionDetail.workspaceLabel}</span>
              </dt>
              <dd className="nx-mono-path">
                <span>{projectName}</span>
                <span className="nx-session-detail-branch">{branchLabel}</span>
              </dd>
            </div>

            {displayWorkspacePath && (
              <div className="nx-session-detail-row">
                <dt>
                  {isIsolatedWorktree ? (
                    <FolderGit2 size={12} strokeWidth={1.85} aria-hidden="true" />
                  ) : (
                    <Folder size={12} strokeWidth={1.85} aria-hidden="true" />
                  )}
                  <span>
                    {isIsolatedWorktree
                      ? isEn
                        ? "Worktree"
                        : "隔离工作树"
                      : isEn
                        ? "Workspace"
                        : "工作目录"}
                  </span>
                </dt>
                <dd
                  className={`nx-mono-path nx-session-detail-worktree ${
                    isIsolatedWorktree ? "is-isolated-worktree" : "is-main-workspace"
                  }`}
                  title={displayWorkspacePath}
                >
                  {displayWorkspacePath}
                </dd>
              </div>
            )}

            <div className="nx-session-detail-row">
              <dt>
                <Layers size={12} strokeWidth={1.85} aria-hidden="true" />
                <span>{dict.sessionDetail.activityLabel}</span>
              </dt>
              <dd>{dict.sessionDetail.turnsAndTools(turnCount, toolCallCount)}</dd>
            </div>

            <div className="nx-session-detail-row is-usage">
              <dt>
                <Clock size={12} strokeWidth={1.85} aria-hidden="true" />
                <span>{dict.sessionDetail.usageLabel}</span>
              </dt>
              <dd>
                {effectiveBudget && utilizationPct !== null ? (
                  <div className="nx-session-detail-usage-col">
                    <span>
                      {dict.sessionDetail.contextRatio(
                        utilizationPct,
                        effectiveBudget.total_used_tokens,
                        effectiveBudget.max_context_tokens
                      )}
                    </span>
                    <div className="nx-session-detail-meter" aria-hidden="true">
                      <span
                        className={`nx-session-detail-meter-fill ${
                          utilizationPct >= 80 ? "is-warn" : ""
                        }`}
                        style={{ width: `${Math.max(4, utilizationPct)}%` }}
                      />
                    </div>
                  </div>
                ) : (
                  <span>
                    {dict.sessionDetail.estimatedTokens(
                      totalCostTokens > 0 ? totalCostTokens : estimatedTokens
                    )}
                  </span>
                )}
                {totalToolDurationMs > 0 && (
                  <span className="nx-session-detail-tag">
                    {dict.sessionDetail.durationLabel} {formatDurationMs(totalToolDurationMs)}
                  </span>
                )}
              </dd>
            </div>

            {effectiveCost && (
              <div className="nx-session-detail-row">
                <dt>
                  <Coins size={12} strokeWidth={1.85} aria-hidden="true" />
                  <span>{isEn ? "Est. Cost" : "预估费用"}</span>
                </dt>
                <dd className="nx-session-detail-cost">
                  <strong className="nx-rwi-mono">
                    ${effectiveCost.estimated_cost_usd.toFixed(4)}
                  </strong>
                  <span className="nx-session-detail-tag">
                    {effectiveCost.total_input_tokens.toLocaleString()} /{" "}
                    {effectiveCost.total_output_tokens.toLocaleString()}
                  </span>
                </dd>
              </div>
            )}

            {typeof sessionUpdatedAtMs === "number" && sessionUpdatedAtMs > 0 && (
              <div className="nx-session-detail-row">
                <dt>
                  <Clock size={12} strokeWidth={1.85} aria-hidden="true" />
                  <span>{dict.sessionDetail.lastActiveLabel ?? (isEn ? "Last active" : "最近活动")}</span>
                </dt>
                <dd className="nx-mono-path nx-session-detail-time">
                  <time
                    dateTime={new Date(sessionUpdatedAtMs).toISOString()}
                    title={formatFullDateTime(sessionUpdatedAtMs)}
                  >
                    {formatDetailedDateTime(sessionUpdatedAtMs, locale)}
                  </time>
                </dd>
              </div>
            )}

            {typeof sessionCreatedAtMs === "number" && sessionCreatedAtMs > 0 && (
              <div className="nx-session-detail-row">
                <dt>
                  <CalendarClock size={12} strokeWidth={1.85} aria-hidden="true" />
                  <span>{dict.sessionDetail.createdAtLabel ?? (isEn ? "Created" : "创建时间")}</span>
                </dt>
                <dd className="nx-mono-path nx-session-detail-time">
                  <time
                    dateTime={new Date(sessionCreatedAtMs).toISOString()}
                    title={formatFullDateTime(sessionCreatedAtMs)}
                  >
                    {formatDetailedDateTime(sessionCreatedAtMs, locale)}
                  </time>
                </dd>
              </div>
            )}

            <div className="nx-session-detail-row">
              <dt>
                <span>{dict.sessionDetail.sessionIdLabel}</span>
              </dt>
              <dd className="nx-mono-path" title={sessionId}>
                {shortSessionId}
              </dd>
            </div>
          </dl>

          <div className="nx-session-detail-actions">
            <button
              type="button"
              className="nx-session-detail-action-btn"
              onClick={handleCopyId}
            >
              {copiedId ? (
                <Check size={12} strokeWidth={2} aria-hidden="true" />
              ) : (
                <Copy size={12} strokeWidth={1.85} aria-hidden="true" />
              )}
              <span>
                {copiedId ? dict.sessionDetail.copiedSessionId : dict.sessionDetail.copySessionId}
              </span>
            </button>

            <button
              type="button"
              className="nx-session-detail-action-btn"
              disabled={!onOpenGitPanel}
              onClick={() => {
                onOpenGitPanel?.();
                setIsOpen(false);
              }}
            >
              <GitBranch size={12} strokeWidth={1.85} aria-hidden="true" />
              <span>{dict.sessionDetail.openGitPanel}</span>
            </button>

            <button
              type="button"
              className="nx-session-detail-action-btn"
              disabled={!onOpenBottomTerminal}
              onClick={() => {
                onOpenBottomTerminal?.();
                setIsOpen(false);
              }}
            >
              <Terminal size={12} strokeWidth={1.85} aria-hidden="true" />
              <span>{dict.sessionDetail.openBottomTerminal}</span>
            </button>
          </div>
        </section>
      )}
    </div>
  );
};
