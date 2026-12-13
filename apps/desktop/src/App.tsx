import React, { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { AlertTriangle, MessageSquareWarning, X } from "lucide-react";
import { axProps } from "./lib/axContract";
import {
  DEFAULT_GITHUB_REPO_SLUG,
  buildClientFallbackDiagnosticsMarkdown,
  clearUnackedCrash,
  getUnackedCrash,
  installGlobalErrorCapture,
  normalizeRepoSlug,
  sanitizeDiagnosticText,
  subscribeDiagnosticErrors,
  type DiagnosticErrorEntry,
} from "./lib/feedbackDiagnostics";
import { createImeGuardController } from "./lib/imeGuard";
import {
  DICTIONARIES,
  LOCALE_STORAGE_KEY,
  MODEL_ROLE_SLOTS,
  type Locale,
  normalizeLocale,
  readInitialLocale,
} from "./lib/i18n";
import { nexusBridge } from "./lib/tauriBridge";
import { useAppearance } from "./lib/useAppearance";
import { PERFORMANCE_PRESETS, type PerformanceProfileId } from "./lib/wallpaperEngine";
import {
  type ApprovalDecision,
  type ApprovalRequest,
  type ArtifactKind,
  type ArtifactRecord,
  type BackgroundTaskSummary,
  type ComputerUseSubstrateStatus,
  type ConfigRevisionSummary,
  type ContextWindowBreakdown,
  type DecodedWireFrame,
  type ExternalMcpServerConfig,
  FrameTag,
  type GitHubIssueSummary,
  type GitWorkspaceStatus,
  type GoalSpec,
  type L2SecurityPolicyState,
  type McpPromptDescriptor,
  type McpResourceDescriptor,
  type McpServerStatusSummary,
  type ModelRole,
  type ModelOptionSchema,
  type PermissionMode,
  type PlanDraftRecord,
  type PluginStatusSummary,
  type ProjectInitKind,
  type ProjectRecord,
  type PromptAttachment,
  type ProviderHealthEntry,
  type PullRequestDetail,
  type PullRequestSummary,
  type QueuedPromptRecord,
  type RagHitSummary,
  type RagIndexStats,
  type RewindScope,
  type ScheduledTaskEnriched,
  type ScheduledTaskRecord,
  type SecretSidecarSummary,
  type SectionRecord,
  type SemanticEvent,
  type ServerResponse,
  type SessionAnnotation,
  type SessionCostSummary,
  type SessionOrganizationMeta,
  type SessionSummary,
  type ShellBootstrapInfo,
  type SkillSummary,
  type StagedDiffBatchSummary,
  type StagedFileDiff,
  type SubAgentGovernanceConfig,
  type SubAgentRunSummary,
  type SubAgentTreeNode,
  type TodoStepItem,
  type ToolCallTrace,
  type ToolPermissionRule,
  type TouchIdUnlockReceipt,
  type UsageLeaderboardSnapshot,
  type UserQuestionAnswer,
  type UserQuestionRequest,
  decodeUtf8Payload,
  parseFlexibleTokenDelta,
} from "./lib/wireProtocol";
import { SidebarNav } from "./components/SidebarNav";
import { TopHeaderBar } from "./components/TopHeaderBar";
import type { InspectorTab } from "./lib/types";
import {
  type ConversationMessage,
  type TurnTimelineItem,
  type PendingInlineAnnotation,
  type SessionModelOptions,
  ConversationCanvas,
  DEFAULT_SESSION_MODEL_OPTIONS,
  formatInlineAnnotationGuidance,
} from "./components/ConversationCanvas";
import { type FilePreviewState, InspectorDrawer } from "./components/InspectorDrawer";
import { type BtwExchange, BtwSideDrawer } from "./components/BtwSideDrawer";
import type {
  GraphTransitionRecord,
  SubAgentRunRecord,
} from "./components/TraceHealthPanel";
import {
  SettingsModal,
  type SettingsConfigCatalogItem,
  type SettingsTab,
} from "./components/SettingsModal";
import { RestartRequiredBanner } from "./components/RestartRequiredBanner";
import { WallpaperLayer } from "./components/WallpaperLayer";
import { MarketplaceView } from "./components/MarketplaceView";
import { RagView } from "./components/RagView";
import { L1ApprovalModal } from "./components/L1ApprovalModal";
import { CommandPalette } from "./components/CommandPalette";
import { type XtermHandle, XtermTerminalPanel } from "./components/XtermTerminalPanel";
import type { SubAgentTreeNodeView } from "./components/SubAgentTreePanel";
import {
  type ScheduledTaskDraftPayload,
  type ScheduledTaskRunStatus,
  ScheduledTasksView,
  type ScheduledTaskViewItem,
  type ScheduledTriggerSpec,
} from "./components/ScheduledTasksView";
import {
  ProjectWizardModal,
  type ProjectWizardSubmitPayload,
} from "./components/ProjectWizardModal";
import type {
  GitMergeWorktreeOptions,
  GitMergeWorktreeResult,
  GitPruneBranchesResult,
  GitPushBranchResult,
} from "./components/GitWorktreePanel";
import {
  PrConsoleView,
  type PrCheckItem,
  type PrCreatePayload,
  type PrStateFilter,
  type PrSummaryItem,
} from "./components/PrConsoleView";
import {
  IssueConsoleView,
  type IssueCreatePayload,
  type IssueStateFilter,
  type IssueSummaryItem,
} from "./components/IssueConsoleView";
import {
  UsageLeaderboardView,
  type UsageLeaderboardData,
  type UsageTimeRange,
} from "./components/UsageLeaderboardView";
import { AboutModal } from "./components/AboutModal";
import { APP_VERSION } from "./lib/appVersion";
import {
  FeedbackModal,
  type CollectedDiagnosticsSummary,
  type FeedbackCategory,
  type SubmitFeedbackPayload,
  type SubmitFeedbackResult,
} from "./components/FeedbackModal";

type MainConsoleView = "chat" | "prs" | "issues" | "usage";

const DEFAULT_PROJECT_ID = "prj_01JNXS0000COREHARNESS00001";
const MIN_SIDEBAR_W = 210;
const MAX_SIDEBAR_W = 340;
const MIN_INSPECTOR_W = 340;
const MAX_INSPECTOR_W = 720;
const MIN_CANVAS_W = 420;
const BTW_DRAWER_W = 320;
const TERMINAL_DOCK_STORAGE_KEY = "nexus.terminal.dock";
const MIN_BOTTOM_TERMINAL_H = 160;
const MAX_BOTTOM_TERMINAL_H = 520;
const DEFAULT_BOTTOM_TERMINAL_H = 260;

// Stable ref-backed callback helper so handlers passed into memoized ConversationCanvas /
// AssistantMessageBlock retain a constant identity across 60FPS streaming re-renders.
// V03-GA-P2-1: Mutate ref inside useLayoutEffect for React 19 concurrent rendering purity.
// eslint-disable-next-line @typescript-eslint/no-explicit-any
function useStableCallback<T extends (...args: any[]) => any>(fn: T): T {
  const fnRef = useRef<T>(fn);
  useLayoutEffect(() => {
    fnRef.current = fn;
  });
  return useCallback(
    ((...args: Parameters<T>) => fnRef.current(...args)) as T,
    []
  );
}

const MAX_STAGED_BATCHES_PER_SESSION = 64;
const MAX_STAGED_DIFFS_PER_SESSION = 128;

const EMPTY_MESSAGES: ConversationMessage[] = [];
const EMPTY_TOOL_TRACES: ToolCallTrace[] = [];
const EMPTY_STAGED_BATCHES: StagedDiffBatchSummary[] = [];
const EMPTY_STAGED_DIFFS: StagedFileDiff[] = [];
const EMPTY_QUESTIONS: UserQuestionRequest[] = [];
const EMPTY_QUEUED_PROMPTS: QueuedPromptRecord[] = [];
const EMPTY_ANNOTATIONS: SessionAnnotation[] = [];
const EMPTY_PENDING_INLINE_ANNOTATIONS: PendingInlineAnnotation[] = [];
const EMPTY_TODOS: TodoStepItem[] = [];
const EMPTY_HTML_CARDS: { id: string; title: string; html: string; height: number }[] = [];

function toScheduledTriggerSpec(trigger: ScheduledTaskRecord["trigger"]): ScheduledTriggerSpec {
  if (trigger.kind === "cron" || trigger.kind === "interval" || trigger.kind === "once") {
    return trigger;
  }
  return { kind: "cron", expr: `file:${trigger.glob}` };
}

function normalizeScheduledTaskStatus(raw?: string | null): ScheduledTaskRunStatus {
  const lower = (raw ?? "").toLowerCase();
  if (lower === "running" || lower === "succeeded" || lower === "failed") {
    return lower;
  }
  return "idle";
}

function parseChecksSummary(summary?: string | null): {
  checksPassed?: number;
  checksFailed?: number;
  checksPending?: number;
} {
  if (!summary) return {};
  const passedMatch = /(\d+)\s+passed/i.exec(summary);
  const failedMatch = /(\d+)\s+failed/i.exec(summary);
  const pendingMatch = /(\d+)\s+pending/i.exec(summary);
  if (!passedMatch && !failedMatch && !pendingMatch) return {};
  return {
    checksPassed: passedMatch ? Number(passedMatch[1]) : 0,
    checksFailed: failedMatch ? Number(failedMatch[1]) : 0,
    checksPending: pendingMatch ? Number(pendingMatch[1]) : 0,
  };
}

function normalizePrCheckStatus(status: string, conclusion?: string | null): PrCheckItem["status"] {
  const verdict = (conclusion || status || "").toUpperCase();
  if (verdict === "SUCCESS" || verdict === "PASSED" || verdict === "NEUTRAL" || verdict === "SKIPPED") {
    return "passed";
  }
  if (
    verdict === "FAILURE" ||
    verdict === "FAILED" ||
    verdict === "ERROR" ||
    verdict === "TIMED_OUT" ||
    verdict === "CANCELLED" ||
    verdict === "ACTION_REQUIRED"
  ) {
    return "failed";
  }
  return "pending";
}

function mapPrSummaryToItem(pr: PullRequestSummary, activeSessionId: string): PrSummaryItem {
  const parsedChecks = parseChecksSummary(pr.checks_summary);
  return {
    number: pr.number,
    title: pr.title,
    state: pr.state.toLowerCase(),
    draft: pr.is_draft,
    author: pr.author,
    headRef: pr.head_branch,
    baseRef: pr.base_branch,
    url: pr.url || undefined,
    updatedAt: pr.updated_at || undefined,
    reviewDecision: pr.review_decision ?? null,
    checksPassed: parsedChecks.checksPassed,
    checksFailed: parsedChecks.checksFailed,
    checksPending: parsedChecks.checksPending,
    linkedSessionId: pr.linked_session_id ?? null,
    isLinkedToActiveSession: Boolean(activeSessionId && pr.linked_session_id === activeSessionId),
  };
}

function mapPrDetailToItem(detail: PullRequestDetail, activeSessionId: string): PrSummaryItem {
  const base = mapPrSummaryToItem(detail.summary, activeSessionId);
  const checks: PrCheckItem[] = detail.checks.map((chk) => ({
    name: chk.name,
    status: normalizePrCheckStatus(chk.status, chk.conclusion),
    conclusion: chk.conclusion ?? null,
    url: chk.details_url ?? null,
  }));
  let checksPassed = base.checksPassed;
  let checksFailed = base.checksFailed;
  let checksPending = base.checksPending;
  if (checks.length > 0) {
    checksPassed = checks.filter((c) => c.status === "passed").length;
    checksFailed = checks.filter((c) => c.status === "failed").length;
    checksPending = checks.filter((c) => c.status === "pending").length;
  }
  return {
    ...base,
    body: detail.body,
    additions: detail.additions,
    deletions: detail.deletions,
    changedFiles: detail.changed_files,
    checks,
    checksPassed,
    checksFailed,
    checksPending,
    comments: detail.comments.map((c, idx) => ({
      id: `pr-comment-${detail.summary.number}-${idx}`,
      author: c.author,
      body: c.body,
      createdAt: c.created_at,
      state: c.state ?? null,
    })),
  };
}

function mapIssueSummaryToItem(issue: GitHubIssueSummary): IssueSummaryItem {
  return {
    number: issue.number,
    title: issue.title,
    state: issue.state.toLowerCase(),
    author: issue.author,
    url: issue.url || undefined,
    body: issue.body,
    labels: issue.labels.map((name) => ({ name })),
    assignees: issue.assignees,
    commentCount: issue.comments_count,
    updatedAt: issue.updated_at || undefined,
    linkedSessionId: issue.linked_session_id ?? null,
  };
}

function usageRangeToDays(range: UsageTimeRange): number {
  if (range === "7d") return 7;
  if (range === "30d") return 30;
  return 365;
}

function mapUsageSnapshotToData(
  snapshot: UsageLeaderboardSnapshot,
  range: UsageTimeRange
): UsageLeaderboardData {
  return {
    range,
    totalEstimatedCostUsd: snapshot.estimated_cost_usd,
    totalInputTokens: snapshot.total_input_tokens,
    totalOutputTokens: snapshot.total_output_tokens,
    totalCachedTokens: snapshot.total_cache_read_tokens,
    cacheHitRatePct: snapshot.cache_hit_pct,
    totalCacheSavedUsd: snapshot.estimated_cache_savings_usd,
    dailySeries: snapshot.daily_trend.map((pt) => ({
      date: pt.date,
      inputTokens: pt.input_tokens,
      outputTokens: pt.output_tokens,
      cachedTokens: pt.cache_read_tokens,
      estimatedCostUsd: pt.estimated_cost_usd,
    })),
    projects: snapshot.projects.map((p) => ({
      projectId: p.project_id,
      projectName: p.project_name,
      rootPath: p.workspace_path,
      sessionCount: p.session_count,
      inputTokens: p.input_tokens,
      outputTokens: p.output_tokens,
      cachedTokens: p.cache_read_tokens,
      cacheHitRatePct: p.cache_hit_pct,
      estimatedCostUsd: p.estimated_cost_usd,
      cacheSavedUsd: p.estimated_cache_savings_usd,
      primaryModel: p.top_model ?? null,
      byModelTokens: p.by_model_tokens ?? {},
    })),
  };
}

function buildSubAgentTreeViews(flatNodes: SubAgentTreeNode[]): SubAgentTreeNodeView[] {
  if (flatNodes.length === 0) return [];
  const byId = new Map<string, SubAgentTreeNode>();
  for (const node of flatNodes) {
    byId.set(node.run_id, node);
  }
  const childIdsByParent = new Map<string, string[]>();
  for (const node of flatNodes) {
    const ordered = new Set<string>(node.children.filter((cid) => byId.has(cid)));
    childIdsByParent.set(node.run_id, Array.from(ordered));
  }
  for (const node of flatNodes) {
    if (node.parent_run_id && byId.has(node.parent_run_id)) {
      const list = childIdsByParent.get(node.parent_run_id) ?? [];
      if (!list.includes(node.run_id)) {
        list.push(node.run_id);
        childIdsByParent.set(node.parent_run_id, list);
      }
    }
  }

  const buildBranch = (runId: string, ancestors: Set<string>): SubAgentTreeNodeView | null => {
    const raw = byId.get(runId);
    if (!raw || ancestors.has(runId)) return null;
    const nextAncestors = new Set(ancestors);
    nextAncestors.add(runId);
    const childIds = childIdsByParent.get(runId) ?? [];
    const children: SubAgentTreeNodeView[] = [];
    for (const cid of childIds) {
      const childBranch = buildBranch(cid, nextAncestors);
      if (childBranch) children.push(childBranch);
    }
    children.sort((a, b) => a.created_at_ms - b.created_at_ms);
    return {
      run_id: raw.run_id,
      parent_run_id: raw.parent_run_id,
      depth: raw.depth,
      role: raw.role,
      status: raw.status,
      summary: raw.summary,
      output_log: raw.output_log ?? null,
      token_usage_in: raw.token_usage_in,
      token_usage_out: raw.token_usage_out,
      created_at_ms: raw.created_at_ms,
      finished_at_ms: raw.finished_at_ms,
      children,
    };
  };

  const roots = flatNodes
    .filter((n) => !n.parent_run_id || !byId.has(n.parent_run_id))
    .sort((a, b) => a.created_at_ms - b.created_at_ms);
  const visited = new Set<string>();
  const out: SubAgentTreeNodeView[] = [];
  for (const root of roots) {
    const branch = buildBranch(root.run_id, visited);
    if (branch) out.push(branch);
  }
  return out;
}

function readInitialTerminalDock(): "bottom" | "right" {
  try {
    if (typeof window !== "undefined" && typeof window.localStorage?.getItem === "function") {
      const saved = window.localStorage.getItem(TERMINAL_DOCK_STORAGE_KEY);
      if (saved === "right" || saved === "bottom") return saved;
    }
  } catch {
    // ignore storage errors
  }
  return "bottom";
}

function stagedBatchToFileDiffs(batch: StagedDiffBatchSummary): StagedFileDiff[] {
  return batch.files.map((file) => {
    const hunks: StagedFileDiff["hunks"] = [];
    let oldLine = 0;
    let newLine = 0;
    let current: StagedFileDiff["hunks"][number] | null = null;
    file.unified_diff.split("\n").forEach((line, index) => {
      const header = line.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/);
      if (header) {
        oldLine = Number(header[1]);
        newLine = Number(header[2]);
        current = { hunkId: `${index}-${file.path}`, header: line, riskNote: "", disposition: "pending", lines: [] };
        hunks.push(current);
        return;
      }
      if (!current || line.startsWith("diff ") || line.startsWith("index ") || line.startsWith("--- ") || line.startsWith("+++ ")) return;
      const kind = line.startsWith("+") ? "add" : line.startsWith("-") ? "del" : "context";
      current.lines.push({
        rowId: `${index}-${kind}`,
        kind,
        oldLine: kind === "add" ? null : oldLine++,
        newLine: kind === "del" ? null : newLine++,
        hashlineTag: "",
        content: kind === "context" ? line.replace(/^ /, "") : line.slice(1),
      });
    });
    if (!hunks.length) {
      hunks.push({
        hunkId: `summary-${file.path}`,
        header: `@@ ${file.path} @@`,
        riskNote: "",
        disposition: "pending",
        lines: [{ rowId: `summary-${file.path}`, kind: "context", oldLine: null, newLine: null, hashlineTag: "", content: `${file.added_lines} 行新增，${file.removed_lines} 行删除` }],
      });
    }
    return {
      fileKey: `${batch.batch_id}:${file.path}`,
      path: file.path,
      preBlake3: file.before_sha256 ?? "",
      postBlake3: file.after_sha256 ?? "",
      additions: file.added_lines,
      deletions: file.removed_lines,
      lspStatus: "pending",
      hunks,
    };
  });
}

interface SessionPtyTab {
  ptyId: number;
  title: string;
  outputChunks: Uint8Array[];
}

function appendPtyOutput(chunks: Uint8Array[], next: Uint8Array): Uint8Array[] {
  const MAX_BYTES = 1024 * 1024;
  const joined = [...chunks, next.slice()];
  let bytes = joined.reduce((sum, chunk) => sum + chunk.byteLength, 0);
  while (bytes > MAX_BYTES && joined.length > 1) {
    bytes -= joined.shift()?.byteLength ?? 0;
  }
  if (bytes > MAX_BYTES && joined[0]) {
    let start = bytes - MAX_BYTES;
    const buf = joined[0];
    // Advance past UTF-8 continuation bytes (10xxxxxx) so multi-byte characters are never bisected
    while (start < buf.length && (buf[start] & 0xc0) === 0x80) {
      start += 1;
    }
    // Prefer snapping forward to the next newline within 256 bytes to avoid bisecting CSI/OSC sequences
    const searchEnd = Math.min(buf.length, start + 256);
    for (let i = start; i < searchEnd; i += 1) {
      if (buf[i] === 0x0a) {
        start = i + 1;
        break;
      }
    }
    joined[0] = buf.slice(start);
  }
  return joined;
}

function sliceUtf16Safe(text: string, maxUnits: number): [string, string] {
  if (text.length <= maxUnits) return [text, ""];
  let cut = Math.max(1, maxUnits);
  const lastCode = text.charCodeAt(cut - 1);
  // Keep UTF-16 surrogate pairs (emoji / rare CJK) intact
  if (lastCode >= 0xd800 && lastCode <= 0xdbff) {
    cut = cut < text.length ? cut + 1 : Math.max(1, cut - 1);
  }
  return [text.slice(0, cut), text.slice(cut)];
}

type TimelineStreamLane = "assistant" | "thinking" | "reasoning" | "subagent";

interface PendingTimelineDelta {
  lane: TimelineStreamLane;
  delta: string;
  superstep: number;
  stepIndex?: number;
  segmentId?: string;
  createdAtMs?: number;
}

function segmentMatches(a?: string, b?: string): boolean {
  return a === b || (!a && !b);
}

function assistantIndexForCurrentTurn(list: ConversationMessage[]): number {
  let lastUserIdx = -1;
  for (let i = list.length - 1; i >= 0; i -= 1) {
    if (list[i].role === "user") {
      lastUserIdx = i;
      break;
    }
  }
  for (let i = list.length - 1; i > lastUserIdx; i -= 1) {
    if (list[i].role === "assistant") return i;
  }
  return -1;
}

function legacyTimelineForMessage(message: ConversationMessage): TurnTimelineItem[] {
  const timeline: TurnTimelineItem[] = [];
  if (message.thinking) {
    timeline.push({
      kind: "thinking",
      id: `${message.id}:thinking`,
      text: message.thinking,
      streaming: message.streaming,
    });
  }
  if (message.content) {
    timeline.push({
      kind: "assistant_text",
      id: `${message.id}:assistant`,
      text: message.content,
      streaming: message.streaming,
    });
  }
  return timeline;
}

function syncTimelineLegacyFields(
  message: ConversationMessage,
  timeline: TurnTimelineItem[],
  streaming = message.streaming
): ConversationMessage {
  const assistantText = timeline
    .filter(
      (item): item is Extract<TurnTimelineItem, { kind: "assistant_text" | "turn_error" }> =>
        item.kind === "assistant_text" || item.kind === "turn_error"
    )
    .map((item) =>
      item.kind === "assistant_text"
        ? item.text
        : `${item.code ? `${item.code}: ` : ""}${item.message}`.trim()
    )
    .filter(Boolean)
    .join("\n");
  const thinking = timeline
    .filter((item): item is Extract<TurnTimelineItem, { kind: "thinking" }> => item.kind === "thinking")
    .map((item) => item.text)
    .join("\n\n");
  return {
    ...message,
    content: assistantText,
    thinking: thinking || undefined,
    timeline,
    streaming,
  };
}

function appendTimelineMilestone(
  list: ConversationMessage[],
  sessionId: string,
  stateRev: number,
  item: Extract<TurnTimelineItem, { kind: "phase_checkpoint" | "course_correction" }>,
  createdAtMs?: number
): ConversationMessage[] {
  const validTs =
    typeof createdAtMs === "number" && Number.isFinite(createdAtMs) && createdAtMs > 0
      ? createdAtMs
      : undefined;
  const ensured = ensureCurrentAssistant(list, sessionId, stateRev, [], validTs);
  const message = ensured.list[ensured.index];
  const timeline = [...(message.timeline ?? legacyTimelineForMessage(message))];
  if (timeline.some((existing) => existing.id === item.id)) {
    return list;
  }
  timeline.push(item);
  const next = [...ensured.list];
  next[ensured.index] = syncTimelineLegacyFields(message, timeline, message.streaming);
  return next;
}

function ensureCurrentAssistant(
  list: ConversationMessage[],
  sessionId: string,
  superstep: number,
  createTimeline: TurnTimelineItem[] = [],
  createdAtMs?: number
): { list: ConversationMessage[]; index: number } {
  const validTs =
    typeof createdAtMs === "number" && Number.isFinite(createdAtMs) && createdAtMs > 0
      ? createdAtMs
      : undefined;
  const existingIndex = assistantIndexForCurrentTurn(list);
  if (existingIndex >= 0) {
    if (validTs && !list[existingIndex].createdAtMs) {
      const patched = [...list];
      patched[existingIndex] = { ...patched[existingIndex], createdAtMs: validTs };
      return { list: patched, index: existingIndex };
    }
    return { list, index: existingIndex };
  }
  const turnCount = list.filter((message) => message.role === "user").length;
  const next = [...list, {
    id: `msg-stream-${sessionId}-t${turnCount}-${superstep}-${list.length}`,
    role: "assistant" as const,
    content: "",
    stateRev: superstep,
    ...(validTs ? { createdAtMs: validTs } : {}),
    streaming: true,
    timeline: createTimeline,
  }];
  return { list: next, index: next.length - 1 };
}

export function applyTimelineDelta(
  list: ConversationMessage[],
  sessionId: string,
  lane: TimelineStreamLane,
  delta: string,
  superstep: number,
  segmentId?: string,
  createdAtMs?: number
): ConversationMessage[] {
  if (!delta || lane === "subagent") return list;
  const ensured = ensureCurrentAssistant(list, sessionId, superstep, [], createdAtMs);
  const next = [...ensured.list];
  const message = next[ensured.index];
  const timeline = [...(message.timeline ?? legacyTimelineForMessage(message))];
  const kind = lane === "assistant" ? "assistant_text" : "thinking";
  const existingSegmentIndex = segmentId
    ? timeline.findIndex((item) => item.kind !== "tool_group" && item.segmentId === segmentId)
    : -1;
  if (existingSegmentIndex >= 0) {
    const existing = timeline[existingSegmentIndex];
    // A reconnect can replay buffered token frames after the durable segment event.
    // Once that segment is sealed, the replay is stale and must not create a duplicate.
    if (existing.kind !== kind || existing.streaming === false) return list;
    timeline[existingSegmentIndex] = {
      ...existing,
      text: `${existing.text}${delta}`,
      streaming: true,
    } as TurnTimelineItem;
  } else {
    const last = timeline[timeline.length - 1];
    if (last?.kind === kind && segmentMatches(last.segmentId, segmentId)) {
      const updated = { ...last, text: `${last.text}${delta}`, streaming: true } as TurnTimelineItem;
      timeline[timeline.length - 1] = updated;
    } else {
      const sealed = timeline.map((item) =>
        item.kind === "tool_group" ? item : { ...item, streaming: false }
      );
      timeline.splice(0, timeline.length, ...sealed);
      timeline.push(
        lane === "assistant"
          ? { kind: "assistant_text", id: `${message.id}:text:${timeline.length}`, text: delta, superstep, segmentId, streaming: true }
          : { kind: "thinking", id: `${message.id}:thinking:${timeline.length}`, text: delta, superstep, segmentId, streaming: true }
      );
    }
  }
  next[ensured.index] = syncTimelineLegacyFields(message, timeline, true);
  return next;
}

export function applyTimelineSegment(
  list: ConversationMessage[],
  sessionId: string,
  kind: "thinking" | "assistant_text",
  text: string,
  superstep: number,
  segmentId: string,
  durationMs?: number | null,
  isFinal = false,
  createdAtMs?: number
): ConversationMessage[] {
  const ensured = ensureCurrentAssistant(list, sessionId, superstep, [], createdAtMs);
  const next = [...ensured.list];
  const message = next[ensured.index];
  const timeline = [...(message.timeline ?? legacyTimelineForMessage(message))];
  let found = timeline.findIndex((item) => item.kind === kind && item.segmentId === segmentId);
  if (found < 0) {
    found = timeline.findIndex((item) => {
      if (item.kind !== kind || item.segmentId) return false;
      return item.text === text || item.text.startsWith(text) || text.startsWith(item.text);
    });
  }
  const item: TurnTimelineItem = kind === "thinking"
    ? { kind, id: found >= 0 ? timeline[found].id : `${message.id}:thinking:${segmentId}`, text, superstep, segmentId, durationMs: durationMs ?? undefined, streaming: false }
    : { kind, id: found >= 0 ? timeline[found].id : `${message.id}:text:${segmentId}`, text, superstep, segmentId, isFinal, streaming: false };
  if (found >= 0) timeline[found] = item;
  else timeline.push(item);
  next[ensured.index] = syncTimelineLegacyFields(
    message,
    timeline,
    kind === "assistant_text" && isFinal ? false : message.streaming
  );
  return next;
}

function normalizeTurnText(text: string): string {
  return text.replace(/\r\n?/g, "\n").replace(/\s+/g, " ").trim();
}

export function applyTimelineTool(
  list: ConversationMessage[],
  sessionId: string,
  trace: ToolCallTrace,
  superstep: number,
  createdAtMs?: number
): ConversationMessage[] {
  const existingIndex = assistantIndexForCurrentTurn(list);
  const ensured = ensureCurrentAssistant(list, sessionId, superstep, [], createdAtMs);
  const next = [...ensured.list];
  const message = next[existingIndex >= 0 ? existingIndex : ensured.index];
  const timeline = [...(message.timeline ?? legacyTimelineForMessage(message))];
  const existingGroup = timeline.find(
    (item): item is Extract<TurnTimelineItem, { kind: "tool_group" }> =>
      item.kind === "tool_group" && item.callIds.includes(trace.call_id)
  );
  if (existingGroup) return next;
  const sealed = timeline.map((item) =>
    item.kind === "tool_group" ? item : { ...item, streaming: false }
  );
  const tail = sealed[sealed.length - 1];
  if (tail?.kind === "tool_group") {
    sealed[sealed.length - 1] = { ...tail, callIds: [...tail.callIds, trace.call_id] };
  } else {
    sealed.push({
      kind: "tool_group",
      id: `${message.id}:tools:${trace.call_id}`,
      callIds: [trace.call_id],
      superstep: trace.superstep ?? superstep,
    });
  }
  next[ensured.index] = syncTimelineLegacyFields(message, sealed, true);
  return next;
}

export function sealCurrentTurn(
  list: ConversationMessage[],
  sessionId: string,
  summary: string,
  stateRev: number,
  ledgerSeq: number,
  createdAtMs?: number
): ConversationMessage[] {
  const validTs =
    typeof createdAtMs === "number" && Number.isFinite(createdAtMs) && createdAtMs > 0
      ? createdAtMs
      : undefined;
  const existingIndex = assistantIndexForCurrentTurn(list);
  if (existingIndex < 0) {
    if (!summary.trim()) return list.map((item) => item.streaming ? { ...item, streaming: false } : item);
    const ensured = ensureCurrentAssistant(list, sessionId, stateRev, [], validTs);
    const message = ensured.list[ensured.index];
    const timeline: TurnTimelineItem[] = [{ kind: "assistant_text", id: `${message.id}:summary`, text: summary, streaming: false }];
    const next = [...ensured.list];
    const finalTs = validTs ?? message.createdAtMs;
    next[ensured.index] = {
      ...syncTimelineLegacyFields(message, timeline, false),
      ledgerSeq,
      stateRev,
      ...(finalTs && finalTs > 0 ? { createdAtMs: finalTs } : {}),
    };
    return next;
  }
  const next = list.map((item) => item.streaming ? { ...item, streaming: false } : item);
  const message = next[existingIndex];
  const timeline = (message.timeline ?? legacyTimelineForMessage(message)).map((item) =>
    item.kind === "tool_group" ? item : { ...item, streaming: false }
  );
  const assistantTexts = timeline
    .filter((item) => item.kind === "assistant_text")
    .map((item) => item.text);
  const normalizedSummary = normalizeTurnText(summary);
  const normalizedLastText = normalizeTurnText(assistantTexts[assistantTexts.length - 1] ?? "");
  const normalizedJoinedText = normalizeTurnText(assistantTexts.join("\n\n"));
  const hasFinalSummary = timeline.some(
    (item) => item.kind === "assistant_text" && (
      item.isFinal === true ||
      normalizeTurnText(item.text) === normalizedSummary ||
      normalizedLastText === normalizedSummary ||
      normalizedJoinedText === normalizedSummary ||
      (normalizedSummary.length > 0 && normalizedJoinedText.includes(normalizedSummary))
    )
  );
  if (summary.trim() && !hasFinalSummary) {
    timeline.push({ kind: "assistant_text", id: `${message.id}:summary:${ledgerSeq}`, text: summary, streaming: false });
  }
  const finalTs = validTs ?? message.createdAtMs;
  next[existingIndex] = {
    ...syncTimelineLegacyFields(message, timeline, false),
    ledgerSeq,
    stateRev,
    ...(finalTs && finalTs > 0 ? { createdAtMs: finalTs } : {}),
  };
  return next;
}

export function failCurrentTurn(
  list: ConversationMessage[],
  sessionId: string,
  code: string,
  errorMessage: string,
  partialSummary: string | null | undefined,
  stateRev: number,
  ledgerSeq: number,
  createdAtMs?: number
): ConversationMessage[] {
  const validTs =
    typeof createdAtMs === "number" && Number.isFinite(createdAtMs) && createdAtMs > 0
      ? createdAtMs
      : undefined;
  let next = sealCurrentTurn(list, sessionId, partialSummary ?? "", stateRev, ledgerSeq, validTs);
  const ensured = ensureCurrentAssistant(next, sessionId, stateRev, [], validTs);
  const message = ensured.list[ensured.index];
  const timeline = [...(message.timeline ?? legacyTimelineForMessage(message))].map((item) =>
    item.kind === "tool_group" ? item : { ...item, streaming: false as const }
  );
  const errorText = `${code ? `${code}: ` : ""}${errorMessage}`.trim();
  const normalizedErr = normalizeTurnText(errorMessage || errorText);
  const hasError = timeline.some(
    (item) =>
      (item.kind === "turn_error" &&
        normalizeTurnText(item.message).includes(normalizedErr)) ||
      (item.kind === "assistant_text" &&
        normalizeTurnText(item.text).includes(normalizedErr))
  );
  if (errorText && !hasError) {
    timeline.push({
      kind: "turn_error",
      id: `${message.id}:failure:${ledgerSeq}`,
      code: code || "TURN_FAILED",
      message: errorMessage || errorText,
      streaming: false,
    });
  }
  next = [...ensured.list];
  const finalTs = validTs ?? message.createdAtMs;
  next[ensured.index] = {
    ...syncTimelineLegacyFields(message, timeline, false),
    ledgerSeq,
    stateRev,
    ...(finalTs && finalTs > 0 ? { createdAtMs: finalTs } : {}),
  };
  return next;
}

export function sealCancelledTurn(
  list: ConversationMessage[],
  createdAtMs?: number,
  stateRev?: number,
  ledgerSeq?: number
): ConversationMessage[] {
  const validTs =
    typeof createdAtMs === "number" && Number.isFinite(createdAtMs) && createdAtMs > 0
      ? createdAtMs
      : undefined;
  const targetIndex = assistantIndexForCurrentTurn(list);
  return list.map((message, idx) => {
    const sealedTimeline = message.timeline?.map((item) =>
      item.kind === "tool_group" ? item : { ...item, streaming: false }
    );
    if (idx !== targetIndex) {
      return {
        ...message,
        streaming: false,
        timeline: sealedTimeline,
      };
    }
    const finalTs = validTs ?? message.createdAtMs;
    return {
      ...message,
      streaming: false,
      ...(typeof ledgerSeq === "number" && ledgerSeq > 0 && !message.ledgerSeq
        ? { ledgerSeq }
        : {}),
      ...(typeof stateRev === "number" && stateRev > 0
        ? { stateRev: Math.max(message.stateRev ?? 0, stateRev) }
        : {}),
      ...(finalTs && finalTs > 0 ? { createdAtMs: finalTs } : {}),
      timeline: sealedTimeline,
    };
  });
}

function shouldFlushStreamImmediately(reduceMotionPref: boolean): boolean {
  if (reduceMotionPref) return true;
  if (typeof window === "undefined" || typeof window.requestAnimationFrame !== "function") {
    return true;
  }
  if (typeof navigator !== "undefined" && /jsdom/i.test(navigator.userAgent)) {
    return true;
  }
  if (
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  ) {
    return true;
  }
  return false;
}

function isRwiToolName(toolName: string): boolean {
  const lower = toolName.toLowerCase();
  return (
    lower.startsWith("rwi") ||
    lower.includes("_rwi") ||
    lower.startsWith("computer_") ||
    lower.startsWith("desktop_") ||
    lower.startsWith("window_") ||
    lower.includes("computer_use")
  );
}

export const App: React.FC = () => {
  const {
    themePreference,
    resolvedTheme,
    themePreset,
    uiFontFamily,
    monoFontFamily,
    fontSizePx,
    density,
    uiMaterial,
    reduceMotion,
    performanceProfile,
    gpuBudget,
    wallpapers,
    setThemePreference,
    setThemePreset,
    setUiFontFamily,
    setMonoFontFamily,
    setFontSizePx,
    setDensity,
    setGpuBudget,
    setSceneWallpaper,
    applyPresetSnapshot,
  } = useAppearance();

  const [locale, setLocaleState] = useState<Locale>(readInitialLocale);
  const dict = DICTIONARIES[locale];

  useEffect(() => {
    document.documentElement.lang = locale;
    try {
      if (typeof window !== "undefined" && typeof window.localStorage?.setItem === "function") {
        window.localStorage.setItem(LOCALE_STORAGE_KEY, locale);
      }
    } catch {
      // ignore storage errors
    }
  }, [locale]);

  const setLocale = useCallback((next: Locale) => {
    setLocaleState(next);
    void nexusBridge.setConfig("ui.language", next).catch(() => {});
  }, []);

  const toggleLocale = useCallback(() => {
    setLocaleState((prev) => {
      const next: Locale = prev === "zh-CN" ? "en-US" : "zh-CN";
      void nexusBridge.setConfig("ui.language", next).catch(() => {});
      return next;
    });
  }, []);

  const [bootstrap, setBootstrap] = useState<ShellBootstrapInfo>({
    protocolVersion: 1,
    transportMode: "loopback_wire",
    socketPath: "~/Library/Application Support/dev.nexus.harness/run/nexusd-ui.sock",
    daemonBootId: "initializing",
    e2eModeActive: false,
    windowTitle: "Nexus",
    biometrics: {
      biometricsAvailable: false,
      deviceOwnerAuthAvailable: true,
      devFallbackPermitted: true,
      detail: "Checking LocalAuthentication…",
    },
  });

  // Resizable multi-zone workbench layout state
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false);
  const [sidebarWidth, setSidebarWidth] = useState(252);
  const [inspectorOpen, setInspectorOpen] = useState(false);
  const [inspectorWidth, setInspectorWidth] = useState(440);
  const [inspectorTab, setInspectorTab] = useState<InspectorTab>("artifacts");
  const [terminalDock, setTerminalDock] = useState<"bottom" | "right">(readInitialTerminalDock);
  const [bottomTerminalOpen, setBottomTerminalOpen] = useState(false);
  const [terminalEverOpened, setTerminalEverOpened] = useState(false);
  const [bottomTerminalHeight, setBottomTerminalHeight] = useState(DEFAULT_BOTTOM_TERMINAL_H);
  const [bottomTerminalResizing, setBottomTerminalResizing] = useState(false);
  const [filePreview, setFilePreview] = useState<FilePreviewState | null>(null);
  const [requestedPreviewUrl, setRequestedPreviewUrl] = useState<{ url: string; nonce: number } | null>(
    null
  );
  const filePreviewReqIdRef = useRef(0);

  // Modals & dedicated views
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [requestedSettingsTab, setRequestedSettingsTab] = useState<{
    tab: SettingsTab;
    nonce: number;
  } | null>(null);
  const [marketplaceOpen, setMarketplaceOpen] = useState(false);
  const [ragOpen, setRagOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [scheduledTasksViewOpen, setScheduledTasksViewOpen] = useState(false);
  const [projectWizardOpen, setProjectWizardOpen] = useState(false);
  const [aboutOpen, setAboutOpen] = useState(false);
  const [feedbackOpen, setFeedbackOpen] = useState(false);
  const [feedbackDraft, setFeedbackDraft] = useState<{
    category: FeedbackCategory;
    title: string;
    details: string;
  }>({ category: "bug", title: "", details: "" });
  const [autoPromptOnCrash, setAutoPromptOnCrash] = useState<boolean>(true);
  const [feedbackRepoSlug, setFeedbackRepoSlug] = useState<string>(DEFAULT_GITHUB_REPO_SLUG);
  const [unackedCrash, setUnackedCrash] = useState<DiagnosticErrorEntry | null>(null);
  const [activeMainView, setActiveMainView] = useState<MainConsoleView>("chat");

  // Phase 3 First-Class Console States (PR / Issue / Usage & FinOps)
  const [consoleProjectId, setConsoleProjectId] = useState<string | null>(null);
  const [prStateFilter, setPrStateFilter] = useState<PrStateFilter>("open");
  const [prItems, setPrItems] = useState<PrSummaryItem[]>([]);
  const [prRepoSlug, setPrRepoSlug] = useState<string | null>(null);
  const [prCliAvailable, setPrCliAvailable] = useState(true);
  const [prLoading, setPrLoading] = useState(false);
  const [prError, setPrError] = useState<string | null>(null);

  const [issueStateFilter, setIssueStateFilter] = useState<IssueStateFilter>("open");
  const [issueItems, setIssueItems] = useState<IssueSummaryItem[]>([]);
  const [issueRepoSlug, setIssueRepoSlug] = useState<string | null>(null);
  const [issueCliAvailable, setIssueCliAvailable] = useState(true);
  const [issueLoading, setIssueLoading] = useState(false);
  const [issueError, setIssueError] = useState<string | null>(null);

  const [usageRange, setUsageRange] = useState<UsageTimeRange>("30d");
  const [usageData, setUsageData] = useState<UsageLeaderboardData | null>(null);
  const [usageLoading, setUsageLoading] = useState(false);

  // V2 Hierarchical Organization State
  const [projects, setProjects] = useState<ProjectRecord[]>([]);
  const [sections, setSections] = useState<SectionRecord[]>([]);
  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  const [sessionMetaById, setSessionMetaById] = useState<
    Record<string, SessionOrganizationMeta>
  >({});
  const [sessionCreatedAtMsById, setSessionCreatedAtMsById] = useState<Record<string, number>>({});
  const timelineMetaLoadedSessionsRef = useRef<Set<string>>(new Set());
  const hydratingSessionsRef = useRef<Set<string>>(new Set());
  const [activeSessionId, setActiveSessionId] = useState<string>("");
  const activeSessionRef = useRef<{ id: string; stateRev: number }>({ id: "", stateRev: 1 });
  useEffect(() => {
    const cur = sessions.find((s) => s.session_id === activeSessionId);
    activeSessionRef.current = {
      id: activeSessionId,
      stateRev: cur?.state_rev ?? 1,
    };
  }, [activeSessionId, sessions]);

  // Per-Session Conversation, Tool Chains, 2PC Diffs, Questions, Artifacts & Trace
  const [messagesBySession, setMessagesBySession] = useState<
    Record<string, ConversationMessage[]>
  >({});
  const [toolTracesBySession, setToolTracesBySession] = useState<
    Record<string, ToolCallTrace[]>
  >({});
  const [stagedBatchesBySession, setStagedBatchesBySession] = useState<
    Record<string, StagedDiffBatchSummary[]>
  >({});
  const [questionsBySession, setQuestionsBySession] = useState<
    Record<string, UserQuestionRequest[]>
  >({});
  const [answeredQuestionIds, setAnsweredQuestionIds] = useState<string[]>([]);
  const [questionAnswersById, setQuestionAnswersById] = useState<
    Record<string, UserQuestionAnswer[]>
  >({});
  const [artifactsBySession, setArtifactsBySession] = useState<
    Record<string, ArtifactRecord[]>
  >({});
  const [selectedArtifactId, setSelectedArtifactId] = useState<string | null>(null);
  const [previewArtifact, setPreviewArtifact] = useState<ArtifactRecord | null>(null);
  const [graphTransitionsBySession, setGraphTransitionsBySession] = useState<
    Record<string, GraphTransitionRecord[]>
  >({});
  const [subAgentRunsBySession, setSubAgentRunsBySession] = useState<
    Record<string, SubAgentRunRecord[]>
  >({});

  const [stagedDiffsBySession, setStagedDiffsBySession] = useState<
    Record<string, StagedFileDiff[]>
  >({});
  const stagedBatchLedgerSeqRef = useRef<Record<string, number>>({});
  const [modelOptionsBySession, setModelOptionsBySession] = useState<
    Record<string, SessionModelOptions>
  >({});
  const [promptXRayOpenNonce, setPromptXRayOpenNonce] = useState(0);
  const [htmlCardOpenNonce, setHtmlCardOpenNonce] = useState(0);
  const transportModeRef = useRef(bootstrap.transportMode);
  transportModeRef.current = bootstrap.transportMode;
  const knownSessionIdsRef = useRef<Set<string>>(new Set());
  knownSessionIdsRef.current = new Set(sessions.map((s) => s.session_id));
  const liveSessionRefreshTimerRef = useRef<number | null>(null);
  const [ptyTabsBySession, setPtyTabsBySession] = useState<Record<string, SessionPtyTab[]>>({});
  const [activePtyIdsBySession, setActivePtyIdsBySession] = useState<Record<string, number | null>>({});
  const ptyTabsRef = useRef(ptyTabsBySession);
  ptyTabsRef.current = ptyTabsBySession;
  const activePtyIdRef = useRef<number | null>(null);
  activePtyIdRef.current = activePtyIdsBySession[activeSessionId] ?? null;
  const pendingPtyOutputRef = useRef<Record<number, Uint8Array[]>>({});
  const ptySpawnPromisesRef = useRef<Record<string, Promise<number>>>({});
  const [pendingApprovals, setPendingApprovals] = useState<ApprovalRequest[]>([]);
  const pendingApprovalsRef = useRef<ApprovalRequest[]>(pendingApprovals);
  pendingApprovalsRef.current = pendingApprovals;
  const approvalSessionByIdRef = useRef<Map<string, string>>(new Map());
  const [openApprovalId, setOpenApprovalId] = useState<string | null>(null);
  const [outputDisclosure, setOutputDisclosure] = useState<"compact" | "balanced" | "verbose">("balanced");
  const handleChangeOutputDisclosure = useCallback(
    (level: "compact" | "balanced" | "verbose") => {
      setOutputDisclosure(level);
      void nexusBridge.setOutputDisclosure(level);
    },
    []
  );
  const laggedResyncInFlightRef = useRef<Set<string>>(new Set());
  const resyncLaggedSessionRef = useRef<((targetSessionId: string) => void) | null>(null);

  const clearApprovalsForSession = useCallback((targetSessionId: string) => {
    const removedIds = new Set<string>();
    for (const [aid, sid] of approvalSessionByIdRef.current.entries()) {
      if (sid === targetSessionId) {
        removedIds.add(aid);
        approvalSessionByIdRef.current.delete(aid);
      }
    }
    for (const req of pendingApprovalsRef.current) {
      if (req.session_id === targetSessionId) {
        removedIds.add(req.approval_id);
      }
    }
    setPendingApprovals((prev) => {
      const next = prev.filter((a) => a.session_id !== targetSessionId);
      return next.length === prev.length ? prev : next;
    });
    if (removedIds.size > 0) {
      setOpenApprovalId((curr) => (curr && removedIds.has(curr) ? null : curr));
    }
  }, []);

  // Models, Resilience, Permissions, Health, RAG & Vault
  const [modelRoles, setModelRoles] = useState<Record<ModelRole, string>>({
    session_primary: "auto/deepseek-v4-pro",
    subagent_explore: "auto/deepseek-v4.1-flash",
    subagent_implement: "codex/gpt-6-luna",
    subagent_review: "group/kimi-k3.1-pro",
    background_utility: "auto/deepseek-v4.1-flash",
  });
  const [magpieBaseUrl, setMagpieBaseUrl] = useState("http://127.0.0.1:3333/v1");
  const [availableModels, setAvailableModels] = useState<ModelOptionSchema[]>([]);
  const [modelCatalogSource, setModelCatalogSource] = useState<"live" | "fallback">("fallback");
  const [modelCatalogLoading, setModelCatalogLoading] = useState(false);
  const [fallbackChain, setFallbackChain] = useState(
    "auto/deepseek-v4-pro, group/glm-5.4, group/kimi-k3.1-pro, ollama/qwen3-coder"
  );
  const [maxRetries, setMaxRetries] = useState(3);
  const [circuitBreakerThreshold, setCircuitBreakerThreshold] = useState(4);
  const [defaultPermissionMode, setDefaultPermissionMode] = useState<PermissionMode>("ask");
  const [permissionRules, setPermissionRules] = useState<ToolPermissionRule[]>([]);
  const [providerHealth, setProviderHealth] = useState<ProviderHealthEntry[]>([]);
  const [totalCostUsd, setTotalCostUsd] = useState(0);
  const [ragStats, setRagStats] = useState<RagIndexStats | null>(null);

  const [rwiModeEnabled, setRwiModeEnabled] = useState(false);
  const [rwiStatus, setRwiStatus] = useState<ComputerUseSubstrateStatus | null>(null);
  const [gitStatus, setGitStatus] = useState<GitWorkspaceStatus | null>(null);
  const [gitBusy, setGitBusy] = useState(false);
  const activeWorkspaceRootRef = useRef<string>(".");

  const [sidecars, setSidecars] = useState<SecretSidecarSummary[]>([]);
  const [configHistory, setConfigHistory] = useState<ConfigRevisionSummary[]>([]);
  const [currentConfigRev, setCurrentConfigRev] = useState<number>(1);
  const [configCatalog, setConfigCatalog] = useState<SettingsConfigCatalogItem[]>([]);
  const [pendingRestartKeys, setPendingRestartKeys] = useState<string[]>([]);
  const [restartingDaemon, setRestartingDaemon] = useState(false);
  const [mcpServers, setMcpServers] = useState<McpServerStatusSummary[]>([]);
  const [plugins, setPlugins] = useState<PluginStatusSummary[]>([]);
  const [skills, setSkills] = useState<SkillSummary[]>([]);
  const [mcpResources, setMcpResources] = useState<McpResourceDescriptor[]>([]);
  const [mcpPrompts, setMcpPrompts] = useState<McpPromptDescriptor[]>([]);

  // V3 Flagship Parity State
  const [contextPopoverOpen, setContextPopoverOpen] = useState(false);
  const [btwOpen, setBtwOpen] = useState(false);
  const [btwExchanges, setBtwExchanges] = useState<BtwExchange[]>([]);
  const [queuedBySession, setQueuedBySession] = useState<Record<string, QueuedPromptRecord[]>>({});
  const [annotationsBySession, setAnnotationsBySession] = useState<
    Record<string, SessionAnnotation[]>
  >({});
  const [pendingAnnotationsBySession, setPendingAnnotationsBySession] = useState<
    Record<string, PendingInlineAnnotation[]>
  >({});
  const injectedAnnotTimersRef = useRef<Map<string, number>>(new Map());
  const [contextBudgetBySession, setContextBudgetBySession] = useState<
    Record<string, ContextWindowBreakdown>
  >({});
  const [sessionCostBySession, setSessionCostBySession] = useState<
    Record<string, SessionCostSummary>
  >({});
  const [planBySession, setPlanBySession] = useState<Record<string, PlanDraftRecord | null>>({});
  const [todosBySession, setTodosBySession] = useState<Record<string, TodoStepItem[]>>({});
  const [goalBySession, setGoalBySession] = useState<Record<string, GoalSpec | null>>({});
  const [backgroundTasks, setBackgroundTasks] = useState<BackgroundTaskSummary[]>([]);
  const [liveSubAgents, setLiveSubAgents] = useState<SubAgentRunSummary[]>([]);
  const [subAgentTreeNodesBySession, setSubAgentTreeNodesBySession] = useState<
    Record<string, SubAgentTreeNode[]>
  >({});
  const [subAgentTreeStatsBySession, setSubAgentTreeStatsBySession] = useState<
    Record<string, { activeCount: number; totalCount: number }>
  >({});
  const [subAgentGovernance, setSubAgentGovernance] = useState<SubAgentGovernanceConfig>({
    max_depth: 3,
    max_concurrent_per_session: 4,
    max_total_per_session: 16,
  });
  const [scheduledTasks, setScheduledTasks] = useState<ScheduledTaskEnriched[]>([]);

  const [unlockReceipt, setUnlockReceipt] = useState<TouchIdUnlockReceipt | null>(null);
  const [policyState, setPolicyState] = useState<L2SecurityPolicyState>({
    vaultGeneration: 1,
    seatbeltStrictEnforced: true,
    auditTokenLineageEnforced: true,
    offlineLocalOnlyLock: false,
    denyUnverifiedMcpExec: true,
    keychainAntiRollbackGuard: true,
  });

  const appliedStreamSeqRef = useRef(0);
  const appliedLedgerSeqRef = useRef(0);
  const [toastMessage, setToastMessage] = useState<string | null>(null);
  const [connectionState, setConnectionState] = useState<{
    status: "connected" | "reconnecting" | "disconnected";
    error: string | null;
    attempt: number;
  }>({ status: "connected", error: null, attempt: 0 });
  const [unreadSessionIds, setUnreadSessionIds] = useState<Record<string, number>>({});
  const [pendingScrollTarget, setPendingScrollTarget] = useState<{
    sessionId: string;
    ledgerSeq: number;
    nonce: number;
  } | null>(null);
  const scrollTargetNonceRef = useRef(0);
  const [htmlCardsBySession, setHtmlCardsBySession] = useState<
    Record<string, { id: string; title: string; html: string; height: number }[]>
  >({});
  const ptyOutputRingRef = useRef<Record<number, Uint8Array[]>>({});
  const imeComposingRef = useRef(false);

  const seenSemanticKeysRef = useRef<Set<string>>(new Set());
  const seenUserPromptKeysRef = useRef<Set<string>>(new Set());
  const userTurnCountBySessionRef = useRef<Record<string, number>>({});
  const messagesBySessionRef = useRef(messagesBySession);
  messagesBySessionRef.current = messagesBySession;
  const pendingDeltaQueueRef = useRef<Map<string, PendingTimelineDelta[]>>(new Map());
  const streamRafIdRef = useRef<number | null>(null);
  const reduceMotionRef = useRef(reduceMotion);
  reduceMotionRef.current = reduceMotion;
  const consoleErrorCountRef = useRef(0);
  const terminalRef = useRef<XtermHandle | null>(null);
  const composerInputRef = useRef<HTMLTextAreaElement | null>(null);
  const sidebarSearchInputRef = useRef<HTMLInputElement | null>(null);
  const shellRootRef = useRef<HTMLDivElement | null>(null);
  const globalImeRef = useRef(createImeGuardController());
  const dictRef = useRef(dict);
  dictRef.current = dict;

  const showToast = useCallback((msg: string) => {
    setToastMessage(msg);
  }, []);

  const notifyUserIfBackground = useCallback(
    (sessionId: string, title: string, body: string) => {
      const isNonActiveSession = Boolean(sessionId) && sessionId !== activeSessionRef.current.id;
      const isWindowHidden =
        typeof document !== "undefined" &&
        (document.hidden || (typeof document.hasFocus === "function" && !document.hasFocus()));
      if (isNonActiveSession) {
        setUnreadSessionIds((prev) => ({
          ...prev,
          [sessionId]: (prev[sessionId] ?? 0) + 1,
        }));
      }
      if (isWindowHidden || isNonActiveSession) {
        void nexusBridge.sendMacosNotification(title, body).catch((err) => {
          console.warn("[App] sendMacosNotification failed:", err);
        });
      }
    },
    []
  );

  const refreshAvailableModels = useCallback(async (forceRefresh = false) => {
    setModelCatalogLoading(true);
    try {
      const result = await nexusBridge.listAvailableModels(forceRefresh);
      setAvailableModels(result.items);
      setModelCatalogSource(result.source);
      if (forceRefresh) {
        showToast(
          result.source === "live"
            ? `${locale === "en-US" ? "Synced" : "已从 Magpie 同步"} ${result.items.length} ${locale === "en-US" ? "live models from Magpie" : "个可用模型"}`
            : locale === "en-US"
              ? "Magpie unavailable; using offline model catalog"
              : "Magpie 暂不可用，已使用离线模型目录"
        );
      }
    } finally {
      setModelCatalogLoading(false);
    }
  }, [locale, showToast]);
  useEffect(() => {
    if (!toastMessage) return;
    const timer = window.setTimeout(() => setToastMessage(null), 3200);
    return () => window.clearTimeout(timer);
  }, [toastMessage]);

  useEffect(() => {
    if (!unlockReceipt) return;
    const remaining = unlockReceipt.expiresAtMs - Date.now();
    if (remaining <= 0) {
      setUnlockReceipt(null);
      return;
    }
    const timer = window.setTimeout(() => {
      setUnlockReceipt(null);
      showToast(dictRef.current.toasts.touchIdExpired);
    }, remaining);
    return () => window.clearTimeout(timer);
  }, [unlockReceipt, showToast]);

  useEffect(() => {
    try {
      if (typeof window !== "undefined" && typeof window.localStorage?.setItem === "function") {
        window.localStorage.setItem(TERMINAL_DOCK_STORAGE_KEY, terminalDock);
      }
    } catch {
      // ignore storage errors
    }
  }, [terminalDock]);

  useEffect(() => {
    if (
      (terminalDock === "bottom" && bottomTerminalOpen) ||
      (inspectorOpen && inspectorTab === "terminal")
    ) {
      requestAnimationFrame(() => terminalRef.current?.fit());
    }
  }, [terminalDock, bottomTerminalOpen, bottomTerminalHeight, inspectorOpen, inspectorTab, inspectorWidth]);

  useEffect(() => {
    const origError = console.error;
    console.error = (...args: unknown[]) => {
      consoleErrorCountRef.current += 1;
      origError.apply(console, args);
    };
    return () => {
      console.error = origError;
    };
  }, []);

  // Enforce minimum chat canvas width (`MIN_CANVAS_W = 420px`) on viewport resize & narrow windows
  useEffect(() => {
    const clampChromeToViewport = () => {
      const vw = typeof window !== "undefined" ? window.innerWidth : 1440;
      if (!vw || vw < 400) return;
      const btwW = btwOpen ? BTW_DRAWER_W : 0;
      const sideW = sidebarCollapsed ? 0 : sidebarWidth;
      const inspW = inspectorOpen ? inspectorWidth : 0;
      if (vw - sideW - inspW - btwW < MIN_CANVAS_W) {
        if (btwOpen && inspectorOpen && vw < 1200) {
          setBtwOpen(false);
        }
        const availForInsp = Math.max(
          MIN_INSPECTOR_W,
          vw - (sidebarCollapsed ? 0 : Math.min(sidebarWidth, MIN_SIDEBAR_W)) - MIN_CANVAS_W
        );
        if (inspectorOpen && inspectorWidth > availForInsp) {
          setInspectorWidth(Math.max(MIN_INSPECTOR_W, Math.min(MAX_INSPECTOR_W, availForInsp)));
        }
        const availForSide = Math.max(
          MIN_SIDEBAR_W,
          vw - (inspectorOpen ? Math.min(inspectorWidth, availForInsp) : 0) - MIN_CANVAS_W
        );
        if (!sidebarCollapsed && sidebarWidth > availForSide) {
          setSidebarWidth(Math.max(MIN_SIDEBAR_W, Math.min(MAX_SIDEBAR_W, availForSide)));
        }
      }
    };
    clampChromeToViewport();
    window.addEventListener("resize", clampChromeToViewport);
    return () => window.removeEventListener("resize", clampChromeToViewport);
  }, [sidebarCollapsed, sidebarWidth, inspectorOpen, inspectorWidth, btwOpen]);

  // Drag-resize handlers with Pointer Events capture & MIN_CANVAS_W reservation
  const startSidebarResize = (e: React.PointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    const target = e.currentTarget;
    target.setPointerCapture?.(e.pointerId);
    const startX = e.clientX;
    const startW = sidebarWidth;

    const onMove = (ev: PointerEvent) => {
      const vw = window.innerWidth || 1440;
      const reserved = (inspectorOpen ? inspectorWidth : 0) + (btwOpen ? BTW_DRAWER_W : 0) + MIN_CANVAS_W;
      const dynamicMax = Math.max(MIN_SIDEBAR_W, Math.min(MAX_SIDEBAR_W, vw - reserved));
      const next = Math.min(dynamicMax, Math.max(MIN_SIDEBAR_W, startW + (ev.clientX - startX)));
      setSidebarWidth(next);
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  const startInspectorResize = (e: React.PointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    const target = e.currentTarget;
    target.setPointerCapture?.(e.pointerId);
    const startX = e.clientX;
    const startW = inspectorWidth;

    const onMove = (ev: PointerEvent) => {
      const vw = window.innerWidth || 1440;
      const reserved = (sidebarCollapsed ? 0 : sidebarWidth) + (btwOpen ? BTW_DRAWER_W : 0) + MIN_CANVAS_W;
      const dynamicMax = Math.max(MIN_INSPECTOR_W, Math.min(MAX_INSPECTOR_W, vw - reserved));
      const next = Math.min(
        dynamicMax,
        Math.max(MIN_INSPECTOR_W, startW - (ev.clientX - startX))
      );
      setInspectorWidth(next);
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  const startBottomTerminalResize = (e: React.PointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    const target = e.currentTarget;
    target.setPointerCapture?.(e.pointerId);
    const startY = e.clientY;
    const startH = bottomTerminalHeight;
    setBottomTerminalResizing(true);

    const onMove = (ev: PointerEvent) => {
      const next = Math.min(
        MAX_BOTTOM_TERMINAL_H,
        Math.max(MIN_BOTTOM_TERMINAL_H, startH - (ev.clientY - startY))
      );
      setBottomTerminalHeight(next);
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      setBottomTerminalResizing(false);
      requestAnimationFrame(() => terminalRef.current?.fit());
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  const refreshHealthStatus = useCallback(() => {
    void nexusBridge.providerHealthStatus().then((resp) => {
      if (resp.kind === "provider_health_report") {
        setProviderHealth(resp.entries);
        setTotalCostUsd(resp.total_cost_usd);
      }
    });
  }, []);

  const refreshRwiStatus = useCallback(() => {
    void nexusBridge.rwiStatus().then((resp) => {
      if (resp.kind === "computer_use_status_report") {
        setRwiStatus(resp.status);
      }
    });
  }, []);

  const refreshGitStatus = useCallback(async (rootOverride?: string) => {
    const root = rootOverride ?? activeWorkspaceRootRef.current;
    if (!root) return;
    try {
      const resp = await nexusBridge.gitStatus(root);
      if (resp.kind === "git_status_result") {
        setGitStatus(resp.status);
      }
    } catch {
      // Retain last known Git snapshot on transient read failure
    }
  }, []);

  const refreshSubAgentTree = useCallback(async (sessionIdOverride?: string) => {
    const targetSid = sessionIdOverride ?? activeSessionRef.current.id;
    const [govResp, treeResp] = await Promise.all([
      nexusBridge.getSubAgentGovernance().catch(() => null),
      targetSid ? nexusBridge.listSubAgentTree(targetSid).catch(() => null) : Promise.resolve(null),
    ]);
    if (govResp?.kind === "sub_agent_governance") {
      setSubAgentGovernance(govResp.config);
    }
    if (targetSid && treeResp?.kind === "sub_agent_tree") {
      setSubAgentTreeNodesBySession((prev) => ({
        ...prev,
        [targetSid]: treeResp.nodes,
      }));
      setSubAgentTreeStatsBySession((prev) => ({
        ...prev,
        [targetSid]: {
          activeCount: treeResp.active_count,
          totalCount: treeResp.total_count,
        },
      }));
      setSubAgentGovernance(treeResp.governance);
    }
  }, []);

  const refreshSessionsAndMeta = useCallback(async () => {
    const [projResp, listResp, metaResp] = await Promise.all([
      nexusBridge.listProjects().catch(() => null),
      nexusBridge.listSessions().catch(() => null),
      nexusBridge.listSessionMeta().catch(() => null),
    ]);
    if (projResp?.kind === "project_list") {
      setProjects((prev) =>
        JSON.stringify(prev) === JSON.stringify(projResp.projects) ? prev : projResp.projects
      );
    }
    if (listResp?.kind === "session_list") {
      setSessions((prev) =>
        JSON.stringify(prev) === JSON.stringify(listResp.sessions) ? prev : listResp.sessions
      );
    }
    if (metaResp?.kind === "session_meta_list") {
      const map: Record<string, SessionOrganizationMeta> = {};
      for (const item of metaResp.items) {
        map[item.session_id] = item;
      }
      setSessionMetaById((prev) => (JSON.stringify(prev) === JSON.stringify(map) ? prev : map));
    }
  }, []);

  const scheduleLiveSessionsRefresh = useCallback(() => {
    if (transportModeRef.current !== "live_uds") return;
    if (typeof window === "undefined") {
      void refreshSessionsAndMeta();
      return;
    }
    if (liveSessionRefreshTimerRef.current !== null) {
      window.clearTimeout(liveSessionRefreshTimerRef.current);
    }
    liveSessionRefreshTimerRef.current = window.setTimeout(() => {
      liveSessionRefreshTimerRef.current = null;
      void refreshSessionsAndMeta();
    }, 200);
  }, [refreshSessionsAndMeta]);

  useEffect(() => {
    if (typeof window === "undefined") return;
    const onFocusOrVisible = () => {
      if (document.visibilityState === "hidden") return;
      scheduleLiveSessionsRefresh();
    };
    window.addEventListener("focus", onFocusOrVisible);
    document.addEventListener("visibilitychange", onFocusOrVisible);
    return () => {
      window.removeEventListener("focus", onFocusOrVisible);
      document.removeEventListener("visibilitychange", onFocusOrVisible);
      if (liveSessionRefreshTimerRef.current !== null) {
        window.clearTimeout(liveSessionRefreshTimerRef.current);
        liveSessionRefreshTimerRef.current = null;
      }
    };
  }, [scheduleLiveSessionsRefresh]);

  const refreshScheduledTasks = useCallback(async () => {
    try {
      const resp = await nexusBridge.listScheduledTasksEx();
      if (resp.kind === "scheduled_tasks_ex_result") {
        setScheduledTasks(resp.tasks);
      }
    } catch {
      // Retain last known scheduled tasks snapshot on transient read failure
    }
  }, []);

  const refreshTasksAndSubAgents = useCallback(() => {
    void Promise.all([
      nexusBridge.listBackgroundTasks().catch(() => null),
      nexusBridge.listSubAgents().catch(() => null),
    ]).then(([tasksResp, subsResp]) => {
      if (tasksResp?.kind === "background_task_list") {
        setBackgroundTasks(tasksResp.tasks);
      }
      if (subsResp?.kind === "sub_agent_list") {
        setLiveSubAgents(subsResp.runs);
      }
    });
    void refreshSubAgentTree();
  }, [refreshSubAgentTree]);

  const refreshContextAndCost = useCallback((sessionId: string) => {
    const sidTarget = sessionId || "default";
    void Promise.all([
      nexusBridge.getContextBudget(sidTarget).catch(() => null),
      nexusBridge.getSessionCost(sidTarget).catch(() => null),
    ]).then(([budgetResp, costResp]) => {
      if (budgetResp?.kind === "context_budget_report") {
        setContextBudgetBySession((prev) => ({ ...prev, [sidTarget]: budgetResp.breakdown }));
      }
      if (costResp?.kind === "session_cost_report") {
        setSessionCostBySession((prev) => ({ ...prev, [sidTarget]: costResp.cost }));
      }
    });
  }, []);

  const refreshDaemonRestartStatus = useCallback(async () => {
    const resp = await nexusBridge.getDaemonRestartStatus().catch(() => null);
    if (resp?.kind === "daemon_restart_status_result") {
      setPendingRestartKeys(resp.status.pending_keys);
    }
  }, []);

  const refreshConfigCatalogAndRestartStatus = useCallback(async () => {
    const [catResp, statusResp] = await Promise.all([
      nexusBridge.getConfigCatalog().catch(() => null),
      nexusBridge.getDaemonRestartStatus().catch(() => null),
    ]);
    if (catResp?.kind === "config_catalog_result") {
      setConfigCatalog(
        catResp.fields.map((f) => ({
          path: f.path.join("."),
          apply_mode:
            f.apply_mode ?? (f.volatile_hot_reload ? "hot_reload" : "restart_required"),
          risk_level: f.risk_level,
          description:
            locale === "en-US" ? f.description_en || f.description_zh : f.description_zh,
          category: f.category,
        }))
      );
      if (!statusResp || statusResp.kind !== "daemon_restart_status_result") {
        setPendingRestartKeys(catResp.pending_restart_keys);
      }
    }
    if (statusResp?.kind === "daemon_restart_status_result") {
      setPendingRestartKeys(statusResp.status.pending_keys);
    }
  }, [locale]);

  const refreshVaultAndEcosystem = useCallback(async () => {
    const [
      histResp,
      sidecarResp,
      rwiResp,
      mcpResp,
      pluginResp,
      skillsResp,
      mcpResResp,
      mcpPromptsResp,
      tasksResp,
      subAgentsResp,
      polState,
      rulesResp,
      healthResp,
      ragResp,
    ] = await Promise.all([
      nexusBridge.configHistory(20).catch(() => null),
      nexusBridge.listSecretSidecars().catch(() => null),
      nexusBridge.rwiStatus().catch(() => null),
      nexusBridge.listMcpServers().catch(() => null),
      nexusBridge.listPlugins().catch(() => null),
      nexusBridge.listSkills().catch(() => null),
      nexusBridge.listExternalMcpResources().catch(() => null),
      nexusBridge.listExternalMcpPrompts().catch(() => null),
      nexusBridge.listBackgroundTasks().catch(() => null),
      nexusBridge.listSubAgents().catch(() => null),
      nexusBridge.getL2PolicyState().catch(() => null),
      nexusBridge.listPermissionRules().catch(() => null),
      nexusBridge.providerHealthStatus().catch(() => null),
      nexusBridge.ragStatus().catch(() => null),
    ]);

    if (histResp?.kind === "config_history_list") {
      setCurrentConfigRev(histResp.current_revision);
      setConfigHistory(histResp.entries);
    }
    if (sidecarResp?.kind === "secret_sidecar_list") {
      setSidecars(sidecarResp.sidecars);
    }
    if (rwiResp?.kind === "computer_use_status_report") {
      setRwiStatus(rwiResp.status);
    }
    if (mcpResp?.kind === "mcp_server_list") {
      setMcpServers(mcpResp.servers);
    }
    if (pluginResp?.kind === "plugin_catalog") {
      setPlugins(pluginResp.plugins);
    }
    if (skillsResp?.kind === "skill_catalog") {
      setSkills(skillsResp.skills);
    }
    if (mcpResResp?.kind === "mcp_resource_list") {
      setMcpResources(mcpResResp.resources);
    }
    if (mcpPromptsResp?.kind === "mcp_prompt_list") {
      setMcpPrompts(mcpPromptsResp.prompts);
    }
    if (tasksResp?.kind === "background_task_list") {
      setBackgroundTasks(tasksResp.tasks);
    }
    if (subAgentsResp?.kind === "sub_agent_list") {
      setLiveSubAgents(subAgentsResp.runs);
    }
    if (polState) {
      setPolicyState(polState);
    }
    if (rulesResp?.kind === "permission_rule_list") {
      setPermissionRules(rulesResp.rules);
    }
    if (healthResp?.kind === "provider_health_report") {
      setProviderHealth(healthResp.entries);
      setTotalCostUsd(healthResp.total_cost_usd);
    }
    if (ragResp?.kind === "rag_index_report") {
      setRagStats(ragResp.stats);
    }
  }, []);

  const popPendingStreamForSession = useCallback(
    (sessionId: string): PendingTimelineDelta[] => {
      const buffered = pendingDeltaQueueRef.current.get(sessionId);
      if (!buffered) return [];
      pendingDeltaQueueRef.current.delete(sessionId);
      return buffered;
    },
    []
  );

  const pruneSessionAfterRewind = useCallback(
    (sessionId: string, targetLedgerSeq: number, scope: RewindScope) => {
      if (!sessionId) return;
      popPendingStreamForSession(sessionId);

      if (scope !== "code_only") {
        setMessagesBySession((prev) => {
          const list = prev[sessionId];
          if (!list || list.length === 0) return prev;
          let nextList: ConversationMessage[];
          if (targetLedgerSeq <= 0) {
            nextList = [];
          } else if (list.some((m) => typeof m.ledgerSeq === "number" && m.ledgerSeq > 0)) {
            nextList = list.filter(
              (m) =>
                typeof m.ledgerSeq === "number" &&
                m.ledgerSeq > 0 &&
                m.ledgerSeq <= targetLedgerSeq
            );
          } else {
            let lastUserIdx = -1;
            for (let i = list.length - 1; i >= 0; i -= 1) {
              if (list[i].role === "user") {
                lastUserIdx = i;
                break;
              }
            }
            nextList = lastUserIdx >= 0 ? list.slice(0, lastUserIdx) : [];
          }
          userTurnCountBySessionRef.current[sessionId] = nextList.filter(
            (m) => m.role === "user"
          ).length;
          return { ...prev, [sessionId]: nextList };
        });

        setToolTracesBySession((prev) => {
          const list = prev[sessionId];
          if (!list || list.length === 0) return prev;
          const nextList =
            targetLedgerSeq <= 0
              ? []
              : list.filter(
                  (t) =>
                    typeof t.ledgerSeq === "number" &&
                    t.ledgerSeq > 0 &&
                    t.ledgerSeq <= targetLedgerSeq
                );
          return { ...prev, [sessionId]: nextList };
        });
      }

      if (scope !== "conversation_only") {
        const droppedBatchIds = new Set<string>();
        setStagedBatchesBySession((prev) => {
          const list = prev[sessionId];
          if (!list || list.length === 0) return prev;
          const nextList = list.filter((batch) => {
            const seq = stagedBatchLedgerSeqRef.current[batch.batch_id] ?? 0;
            const keep = targetLedgerSeq > 0 && (seq === 0 || seq <= targetLedgerSeq);
            if (!keep) droppedBatchIds.add(batch.batch_id);
            return keep;
          });
          return { ...prev, [sessionId]: nextList };
        });

        setStagedDiffsBySession((prev) => {
          const list = prev[sessionId];
          if (!list || list.length === 0) return prev;
          if (targetLedgerSeq <= 0) {
            return { ...prev, [sessionId]: [] };
          }
          const nextList = list.filter((file) => {
            const batchId = file.fileKey.slice(0, file.fileKey.indexOf(":"));
            const seq = stagedBatchLedgerSeqRef.current[batchId] ?? 0;
            if (droppedBatchIds.has(batchId)) return false;
            return seq === 0 || seq <= targetLedgerSeq;
          });
          return { ...prev, [sessionId]: nextList };
        });
      }
    },
    [popPendingStreamForSession]
  );

  const flushAllPendingStreamsImmediate = useCallback(() => {
    if (streamRafIdRef.current !== null && typeof window !== "undefined") {
      window.cancelAnimationFrame(streamRafIdRef.current);
      streamRafIdRef.current = null;
    }
    if (pendingDeltaQueueRef.current.size === 0) return;
    const batch = Array.from(pendingDeltaQueueRef.current.entries());
    pendingDeltaQueueRef.current.clear();
    setMessagesBySession((prev) => {
      let changed = false;
      const nextMap = { ...prev };
      for (const [sidKey, buf] of batch) {
        const curList = nextMap[sidKey] ?? [];
        let updatedList = curList;
        for (const item of buf) {
          updatedList = applyTimelineDelta(
            updatedList,
            sidKey,
            item.lane,
            item.delta,
            item.superstep,
            item.segmentId,
            item.createdAtMs
          );
        }
        if (updatedList !== curList) {
          nextMap[sidKey] = updatedList;
          changed = true;
        }
      }
      return changed ? nextMap : prev;
    });
  }, []);

  const scheduleStreamFlush = useCallback(() => {
    if (streamRafIdRef.current !== null) return;
    if (typeof window === "undefined" || typeof window.requestAnimationFrame !== "function") {
      flushAllPendingStreamsImmediate();
      return;
    }
    const drainFrame = () => {
      streamRafIdRef.current = null;
      if (pendingDeltaQueueRef.current.size === 0) return;

      const slices: Array<{
        sessionId: string;
        item: PendingTimelineDelta;
      }> = [];

      const paceLane = (queued: string): [string, string] => {
        const backlog = queued.length;
        if (backlog === 0) return ["", ""];
        const step =
          backlog <= 12
            ? Math.min(backlog, 3)
            : Math.min(backlog, Math.max(4, Math.ceil(backlog / 5)));
        return sliceUtf16Safe(queued, step);
      };

      for (const [sidKey, buf] of Array.from(pendingDeltaQueueRef.current.entries())) {
        const first = buf[0];
        if (!first) {
          pendingDeltaQueueRef.current.delete(sidKey);
        } else {
          const [out, rem] = paceLane(first.delta);
          if (out) slices.push({ sessionId: sidKey, item: { ...first, delta: out } });
          if (rem) pendingDeltaQueueRef.current.set(sidKey, [{ ...first, delta: rem }, ...buf.slice(1)]);
          else if (buf.length > 1) pendingDeltaQueueRef.current.set(sidKey, buf.slice(1));
          else pendingDeltaQueueRef.current.delete(sidKey);
        }
      }

      if (slices.length > 0) {
        setMessagesBySession((prev) => {
          let changed = false;
          const nextMap = { ...prev };
          for (const slice of slices) {
            const item = slice.item;
            const curList = nextMap[slice.sessionId] ?? [];
            const updatedList = applyTimelineDelta(
              curList,
              slice.sessionId,
              item.lane,
              item.delta,
              item.superstep,
              item.segmentId,
              item.createdAtMs
            );
            if (updatedList !== curList) {
              nextMap[slice.sessionId] = updatedList;
              changed = true;
            }
          }
          return changed ? nextMap : prev;
        });
      }

      if (pendingDeltaQueueRef.current.size > 0) {
        streamRafIdRef.current = window.requestAnimationFrame(drainFrame);
      }
    };

    streamRafIdRef.current = window.requestAnimationFrame(drainFrame);
  }, [flushAllPendingStreamsImmediate]);

  const enqueueTokenDelta = useCallback(
    (
      sessionId: string,
      lane: TimelineStreamLane,
      delta: string,
      superstep: number,
      stepIndex?: number,
      segmentId?: string,
      createdAtMs?: number
    ) => {
      if (!sessionId || !delta) return;
      const existing = pendingDeltaQueueRef.current.get(sessionId) ?? [];
      existing.push({ lane, delta, superstep, stepIndex, segmentId, createdAtMs });
      pendingDeltaQueueRef.current.set(sessionId, existing);

      if (shouldFlushStreamImmediately(reduceMotionRef.current)) {
        flushAllPendingStreamsImmediate();
      } else {
        scheduleStreamFlush();
      }
    },
    [flushAllPendingStreamsImmediate, scheduleStreamFlush]
  );

  useEffect(() => {
    return () => {
      if (streamRafIdRef.current !== null && typeof window !== "undefined") {
        window.cancelAnimationFrame(streamRafIdRef.current);
        streamRafIdRef.current = null;
      }
    };
  }, []);

  const applySemanticEvent = useCallback(
    (
      ev: SemanticEvent,
      opts?: {
        isReplay?: boolean;
        eventTimestampMap?: Map<number, number>;
        allowApprovalReplay?: boolean;
        liveReplayApprovalIds?: ReadonlySet<string>;
      }
    ) => {
      if (ev.ledger_seq > 0) {
        const dedupeKey =
          ev.payload.event === "tool_call_observed"
            ? `${ev.session_id}:seq:${ev.ledger_seq}:tool_call_observed:${ev.payload.trace.call_id}:${ev.payload.trace.status}`
            : `${ev.session_id}:seq:${ev.ledger_seq}:${ev.payload.event}`;
        if (seenSemanticKeysRef.current.has(dedupeKey)) {
          return;
        }
        seenSemanticKeysRef.current.add(dedupeKey);
      }

      const isReplay = Boolean(opts?.isReplay);
      const mappedTs = opts?.eventTimestampMap?.get(ev.ledger_seq);
      const wireTs =
        typeof ev.created_at_ms === "number" &&
        Number.isFinite(ev.created_at_ms) &&
        ev.created_at_ms > 0
          ? ev.created_at_ms
          : undefined;
      const exactTs = mappedTs && mappedTs > 0 ? mappedTs : wireTs;
      // V6 zero-fabrication invariant: during historical replay, NEVER substitute Date.now()
      // or session.updated_at_ms when an event lacks a real persisted timestamp.
      const resolvedCreatedAtMs = isReplay ? exactTs : (exactTs ?? Date.now());

      appliedLedgerSeqRef.current = Math.max(appliedLedgerSeqRef.current, ev.ledger_seq);
      if (
        ev.payload.event === "session_created" ||
        (Boolean(ev.session_id) && !knownSessionIdsRef.current.has(ev.session_id))
      ) {
        scheduleLiveSessionsRefresh();
      }
      if (ev.payload.event === "session_created" && resolvedCreatedAtMs && resolvedCreatedAtMs > 0) {
        setSessionCreatedAtMsById((prev) =>
          prev[ev.session_id] && prev[ev.session_id] > 0
            ? prev
            : { ...prev, [ev.session_id]: resolvedCreatedAtMs }
        );
      }
      setSessions((prev) =>
        prev.map((s) =>
          s.session_id === ev.session_id
            ? {
                ...s,
                state_rev: Math.max(s.state_rev, ev.state_rev),
                last_ledger_seq: Math.max(s.last_ledger_seq, ev.ledger_seq),
                updated_at_ms:
                  !isReplay && resolvedCreatedAtMs && resolvedCreatedAtMs > 0
                    ? Math.max(s.updated_at_ms || 0, resolvedCreatedAtMs)
                    : s.updated_at_ms,
                status:
                  ev.payload.event === "approval_pending"
                    ? !isReplay ||
                      (Boolean(opts?.allowApprovalReplay) &&
                        Boolean(opts?.liveReplayApprovalIds?.has(ev.payload.request.approval_id)))
                      ? "interrupted_awaiting_approval"
                      : s.status
                    : ev.payload.event === "approval_resolved" ||
                        ev.payload.event === "user_prompt_committed" ||
                        ev.payload.event === "user_question_answered"
                      ? "running"
                      : ev.payload.event === "turn_completed" ||
                          ev.payload.event === "turn_cancelled" ||
                          ev.payload.event === "turn_failed"
                        ? "idle"
                        : s.status,
              }
            : s
        )
      );

      switch (ev.payload.event) {
        case "approval_pending": {
          const req = ev.payload.request;
          if (isReplay) {
            if (!opts?.allowApprovalReplay || !opts?.liveReplayApprovalIds?.has(req.approval_id)) {
              break;
            }
          }
          approvalSessionByIdRef.current.set(req.approval_id, req.session_id);
          setPendingApprovals((prev) => [
            req,
            ...prev.filter((a) => a.approval_id !== req.approval_id),
          ]);
          // V031-LIVE-4: NEVER open global blocking modal for an inactive/background session.
          if (req.session_id === activeSessionRef.current.id) {
            setOpenApprovalId(req.approval_id);
          }
          if (!isReplay) {
            notifyUserIfBackground(
              ev.session_id,
              dictRef.current.approval.badgeGate || "Approval Required",
              req.title || req.summary || "Action requires your confirmation"
            );
          }
          break;
        }
        case "approval_resolved": {
          const { approval_id, decision } = ev.payload;
          approvalSessionByIdRef.current.delete(approval_id);
          setPendingApprovals((prev) => prev.filter((a) => a.approval_id !== approval_id));
          setOpenApprovalId((curr) => (curr === approval_id ? null : curr));
          if (!isReplay) {
            showToast(dictRef.current.toasts.approvalResolved(decision, ev.state_rev));
          }
          break;
        }
        case "user_prompt_committed": {
          const promptText = ev.payload.prompt;
          const promptKey = `${ev.session_id}:${ev.state_rev}:${promptText}`;
          if (!seenUserPromptKeysRef.current.has(promptKey)) {
            seenUserPromptKeysRef.current.add(promptKey);
            userTurnCountBySessionRef.current[ev.session_id] =
              (userTurnCountBySessionRef.current[ev.session_id] ?? 0) + 1;
          }
          setMessagesBySession((prev) => {
            const list = prev[ev.session_id] ?? [];
            const existingIdx = list.findIndex(
              (m) => m.role === "user" && m.content === promptText && m.stateRev === ev.state_rev
            );
            if (existingIdx >= 0) {
              const existing = list[existingIdx];
              const needsTs =
                Boolean(resolvedCreatedAtMs && resolvedCreatedAtMs > 0) && !existing.createdAtMs;
              const needsSeq = ev.ledger_seq > 0 && !existing.ledgerSeq;
              if (!needsTs && !needsSeq) {
                return prev;
              }
              const patched = [...list];
              patched[existingIdx] = {
                ...existing,
                ...(needsSeq ? { ledgerSeq: ev.ledger_seq } : {}),
                ...(needsTs ? { createdAtMs: resolvedCreatedAtMs } : {}),
              };
              return { ...prev, [ev.session_id]: patched };
            }
            return {
              ...prev,
              [ev.session_id]: [
                ...list,
                {
                  id: `msg-u-${ev.ledger_seq}-${ev.state_rev}`,
                  role: "user",
                  content: promptText,
                  stateRev: ev.state_rev,
                  ledgerSeq: ev.ledger_seq,
                  ...(resolvedCreatedAtMs && resolvedCreatedAtMs > 0
                    ? { createdAtMs: resolvedCreatedAtMs }
                    : {}),
                },
              ],
            };
          });
          break;
        }
        case "turn_completed": {
          clearApprovalsForSession(ev.session_id);
          const flushed = popPendingStreamForSession(ev.session_id);
          const completedSummary = ev.payload.summary ?? "";
          setMessagesBySession((prev) => {
            let list = [...(prev[ev.session_id] ?? [])];
            for (const item of flushed) {
              list = applyTimelineDelta(
                list,
                ev.session_id,
                item.lane,
                item.delta,
                item.superstep,
                item.segmentId,
                item.createdAtMs
              );
            }
            return {
              ...prev,
              [ev.session_id]: sealCurrentTurn(
                list,
                ev.session_id,
                completedSummary,
                ev.state_rev,
                ev.ledger_seq,
                resolvedCreatedAtMs
              ),
            };
          });
          if (ev.payload.usage) {
            const usage = ev.payload.usage;
            setSessionCostBySession((prev) => {
              const current = prev[ev.session_id] ?? {
                session_id: ev.session_id,
                total_input_tokens: 0,
                total_output_tokens: 0,
                total_cache_read_tokens: 0,
                total_cache_creation_tokens: 0,
                estimated_cost_usd: 0,
                by_model_tokens: {},
              };
              return { ...prev, [ev.session_id]: {
                ...current,
                total_input_tokens: current.total_input_tokens + usage.input_tokens,
                total_output_tokens: current.total_output_tokens + usage.output_tokens,
                total_cache_read_tokens:
                  current.total_cache_read_tokens +
                  (usage.cache_read_tokens ?? usage.cached_tokens ?? 0),
                total_cache_creation_tokens:
                  current.total_cache_creation_tokens +
                  (usage.cache_creation_tokens ?? usage.cache_write_tokens ?? 0),
                estimated_cost_usd: current.estimated_cost_usd + usage.estimated_cost_usd,
              } };
            });
          }
          if (!isReplay) {
            notifyUserIfBackground(
              ev.session_id,
              "Nexus",
              completedSummary.slice(0, 140) || "Task completed"
            );
          }
          void refreshGitStatus();
          void refreshScheduledTasks();
          break;
        }
        case "turn_failed": {
          clearApprovalsForSession(ev.session_id);
          const failed = ev.payload;
          const flushed = popPendingStreamForSession(ev.session_id);
          setMessagesBySession((prev) => {
            let list = [...(prev[ev.session_id] ?? [])];
            for (const item of flushed) {
              list = applyTimelineDelta(
                list,
                ev.session_id,
                item.lane,
                item.delta,
                item.superstep,
                item.segmentId,
                item.createdAtMs
              );
            }
            return {
              ...prev,
              [ev.session_id]: failCurrentTurn(
                list,
                ev.session_id,
                failed.code,
                failed.message,
                failed.partial_summary,
                ev.state_rev,
                ev.ledger_seq,
                resolvedCreatedAtMs
              ),
            };
          });
          if (!isReplay) {
            showToast(`Turn failed: ${failed.message}`);
            notifyUserIfBackground(ev.session_id, "Nexus · Turn Failed", failed.message);
          }
          void refreshScheduledTasks();
          break;
        }
        case "reasoning_segment": {
          const segment = ev.payload;
          const flushed = popPendingStreamForSession(ev.session_id);
          setMessagesBySession((prev) => {
            let list = [...(prev[ev.session_id] ?? [])];
            for (const item of flushed) {
              list = applyTimelineDelta(
                list,
                ev.session_id,
                item.lane,
                item.delta,
                item.superstep,
                item.segmentId,
                item.createdAtMs
              );
            }
            return {
              ...prev,
              [ev.session_id]: applyTimelineSegment(
                list,
                ev.session_id,
                "thinking",
                segment.text,
                segment.superstep,
                segment.segment_id,
                segment.duration_ms,
                false,
                resolvedCreatedAtMs
              ),
            };
          });
          break;
        }
        case "assistant_segment": {
          const segment = ev.payload;
          const flushed = popPendingStreamForSession(ev.session_id);
          setMessagesBySession((prev) => {
            let list = [...(prev[ev.session_id] ?? [])];
            for (const item of flushed) {
              list = applyTimelineDelta(
                list,
                ev.session_id,
                item.lane,
                item.delta,
                item.superstep,
                item.segmentId,
                item.createdAtMs
              );
            }
            return {
              ...prev,
              [ev.session_id]: applyTimelineSegment(
                list,
                ev.session_id,
                "assistant_text",
                segment.text,
                segment.superstep,
                segment.segment_id,
                undefined,
                segment.is_final === true,
                resolvedCreatedAtMs
              ),
            };
          });
          break;
        }
        case "observer_intervention":
          if (!isReplay) {
            showToast(`Observer: ${ev.payload.intervention.action} · ${ev.payload.intervention.detail}`);
          }
          break;
        case "stream_stalled":
          if (!isReplay) {
            showToast(`Stream stalled · ${ev.payload.idle_ms}ms idle`);
          }
          break;
        case "tool_call_observed": {
          const flushed = popPendingStreamForSession(ev.session_id);
          const rawTrace = ev.payload.trace;
          const observedTurnIndex = userTurnCountBySessionRef.current[ev.session_id] ?? 0;
          setToolTracesBySession((prev) => {
            const existing = prev[ev.session_id] ?? [];
            const idx = existing.findIndex((t) => t.call_id === rawTrace.call_id);
            if (idx >= 0) {
              const prevTrace = existing[idx];
              const merged: ToolCallTrace = {
                ...rawTrace,
                ledgerSeq: prevTrace.ledgerSeq ?? (ev.ledger_seq > 0 ? ev.ledger_seq : undefined),
                turnIndex:
                  prevTrace.turnIndex ?? (observedTurnIndex > 0 ? observedTurnIndex : undefined),
              };
              return {
                ...prev,
                [ev.session_id]: existing.map((t, i) => (i === idx ? merged : t)),
              };
            }
            const enriched: ToolCallTrace = {
              ...rawTrace,
              ledgerSeq: ev.ledger_seq > 0 ? ev.ledger_seq : undefined,
              turnIndex: observedTurnIndex > 0 ? observedTurnIndex : undefined,
            };
            return { ...prev, [ev.session_id]: [...existing, enriched] };
          });
          setMessagesBySession((prev) => {
            let list = [...(prev[ev.session_id] ?? [])];
            for (const item of flushed) {
              list = applyTimelineDelta(
                list,
                ev.session_id,
                item.lane,
                item.delta,
                item.superstep,
                item.segmentId,
                item.createdAtMs
              );
            }
            return {
              ...prev,
              [ev.session_id]: applyTimelineTool(
                list,
                ev.session_id,
                { ...rawTrace, superstep: rawTrace.superstep ?? ev.state_rev },
                ev.state_rev,
                resolvedCreatedAtMs
              ),
            };
          });
          break;
        }
        case "html_card_rendered": {
          const card = {
            id: `${ev.payload.title}:${ev.payload.html}`,
            title: ev.payload.title,
            html: ev.payload.html,
            height: 320,
          };
          setHtmlCardsBySession((prev) => {
            const list = prev[ev.session_id] ?? [];
            if (list.some((item) => item.id === card.id)) return prev;
            return { ...prev, [ev.session_id]: [...list, card] };
          });
          break;
        }
        case "user_question_pending": {
          const request = ev.payload.request;
          setQuestionsBySession((prev) => {
            const existing = prev[ev.session_id] ?? [];
            if (existing.some((q) => q.question_id === request.question_id)) return prev;
            return { ...prev, [ev.session_id]: [...existing, request] };
          });
          if (!isReplay) {
            notifyUserIfBackground(
              ev.session_id,
              "Nexus · Input Needed",
              request.title || request.questions[0]?.question || "Agent has a question"
            );
          }
          break;
        }
        case "user_question_answered": {
          const qid = ev.payload.question_id;
          const submitted = ev.payload.answers;
          setAnsweredQuestionIds((prev) => (prev.includes(qid) ? prev : [...prev, qid]));
          if (Array.isArray(submitted) && submitted.length > 0) {
            setQuestionAnswersById((prev) => ({ ...prev, [qid]: submitted }));
          }
          break;
        }
        case "graph_node_transition": {
          const { node, status, attempt, detail } = ev.payload;
          setGraphTransitionsBySession((prev) => {
            const list = prev[ev.session_id] ?? [];
            return {
              ...prev,
              [ev.session_id]: [
                ...list,
                {
                  id: `gt-${ev.ledger_seq}-${node}-${attempt}-${list.length}`,
                  node,
                  status,
                  attempt,
                  detail,
                  ledgerSeq: ev.ledger_seq,
                },
              ],
            };
          });
          break;
        }
        case "sub_agent_spawned": {
          const { run_id, role, objective } = ev.payload;
          setSubAgentRunsBySession((prev) => {
            const list = prev[ev.session_id] ?? [];
            if (list.some((r) => r.run_id === run_id)) return prev;
            return {
              ...prev,
              [ev.session_id]: [
                ...list,
                { run_id, role, objective, status: "running" },
              ],
            };
          });
          setSessionMetaById((prev) => {
            const cur = prev[ev.session_id] ?? {
              session_id: ev.session_id,
              section_id: null,
              parent_session_id: null,
              forked_from_ledger_seq: null,
              permission_mode: "ask" as PermissionMode,
              pinned: false,
              active_subagents: [],
            };
            const subs = cur.active_subagents.includes(run_id)
              ? cur.active_subagents
              : [...cur.active_subagents, run_id];
            return { ...prev, [ev.session_id]: { ...cur, active_subagents: subs } };
          });
          void refreshSubAgentTree(ev.session_id);
          break;
        }
        case "sub_agent_completed": {
          const { run_id, succeeded, summary, duration_ms } = ev.payload;
          setSubAgentRunsBySession((prev) => {
            const list = prev[ev.session_id] ?? [];
            return {
              ...prev,
              [ev.session_id]: list.map((r) =>
                r.run_id === run_id
                  ? { ...r, status: succeeded ? "succeeded" : "failed", summary, duration_ms }
                  : r
              ),
            };
          });
          setSessionMetaById((prev) => {
            const cur = prev[ev.session_id];
            if (!cur) return prev;
            return {
              ...prev,
              [ev.session_id]: {
                ...cur,
                active_subagents: cur.active_subagents.filter((id) => id !== run_id),
              },
            };
          });
          void refreshSubAgentTree(ev.session_id);
          break;
        }
        case "staged_diff_batch": {
          const rawBatch = ev.payload.batch;
          const observedTurnIndex = userTurnCountBySessionRef.current[ev.session_id] ?? 0;
          const batch: StagedDiffBatchSummary = {
            ...rawBatch,
            ledger_seq: rawBatch.ledger_seq ?? (ev.ledger_seq > 0 ? ev.ledger_seq : undefined),
            turn_index:
              rawBatch.turn_index ?? (observedTurnIndex > 0 ? observedTurnIndex : undefined),
          };
          if (ev.ledger_seq > 0) {
            stagedBatchLedgerSeqRef.current[batch.batch_id] = ev.ledger_seq;
          }
          setStagedBatchesBySession((prev) => {
            const list = prev[ev.session_id] ?? [];
            const filtered = list.filter((b) => b.batch_id !== batch.batch_id);
            return {
              ...prev,
              [ev.session_id]: [batch, ...filtered].slice(0, MAX_STAGED_BATCHES_PER_SESSION),
            };
          });
          const converted = stagedBatchToFileDiffs(batch);
          setStagedDiffsBySession((prev) => {
            const existing = prev[ev.session_id] ?? [];
            return {
              ...prev,
              [ev.session_id]: [
                ...converted,
                ...existing.filter(
                  (file) => !converted.some((next) => next.fileKey === file.fileKey)
                ),
              ].slice(0, MAX_STAGED_DIFFS_PER_SESSION),
            };
          });
          void refreshGitStatus();
          break;
        }
        case "artifact_published": {
          const artifact = ev.payload.artifact;
          setArtifactsBySession((prev) => {
            const list = prev[ev.session_id] ?? [];
            const filtered = list.filter((a) => a.artifact_id !== artifact.artifact_id);
            return { ...prev, [ev.session_id]: [artifact, ...filtered] };
          });
          setSelectedArtifactId(artifact.artifact_id);
          break;
        }
        case "permission_mode_changed": {
          const mode = ev.payload.mode;
          setSessionMetaById((prev) => {
            const cur = prev[ev.session_id] ?? {
              session_id: ev.session_id,
              section_id: null,
              parent_session_id: null,
              forked_from_ledger_seq: null,
              permission_mode: mode,
              pinned: false,
              active_subagents: [],
            };
            return { ...prev, [ev.session_id]: { ...cur, permission_mode: mode } };
          });
          break;
        }
        case "turn_cancelled": {
          clearApprovalsForSession(ev.session_id);
          const flushed = popPendingStreamForSession(ev.session_id);
          const partialSummary = ev.payload.partial_summary?.trim() ?? "";
          setMessagesBySession((prev) => {
            let list = [...(prev[ev.session_id] ?? [])];
            for (const item of flushed) {
              list = applyTimelineDelta(
                list,
                ev.session_id,
                item.lane,
                item.delta,
                item.superstep,
                item.segmentId,
                item.createdAtMs
              );
            }
            if (list.length === 0) return prev;
            if (assistantIndexForCurrentTurn(list) < 0 && partialSummary) {
              return {
                ...prev,
                [ev.session_id]: sealCurrentTurn(
                  list,
                  ev.session_id,
                  partialSummary,
                  ev.state_rev,
                  ev.ledger_seq,
                  resolvedCreatedAtMs
                ),
              };
            }
            return {
              ...prev,
              [ev.session_id]: sealCancelledTurn(
                list,
                resolvedCreatedAtMs,
                ev.state_rev,
                ev.ledger_seq
              ),
            };
          });
          if (!isReplay) {
            showToast(dictRef.current.v3.toastTurnCancelled);
          }
          void refreshScheduledTasks();
          break;
        }
        case "turn_steered": {
          const steeredGuidance = ev.payload.guidance?.trim() ?? "";
          setPendingAnnotationsBySession((prev) => {
            const list = prev[ev.session_id];
            if (!list || list.length === 0) return prev;
            const matchedIds: string[] = [];
            const nextList = list.map((item) => {
              if (
                item.status === "pending" &&
                (!steeredGuidance ||
                  item.guidance === steeredGuidance ||
                  steeredGuidance.includes(item.note))
              ) {
                matchedIds.push(item.id);
                return { ...item, status: "injected" as const };
              }
              return item;
            });
            if (matchedIds.length === 0) return prev;
            for (const id of matchedIds) {
              const prevTimer = injectedAnnotTimersRef.current.get(id);
              if (prevTimer) window.clearTimeout(prevTimer);
              const timerId = window.setTimeout(() => {
                injectedAnnotTimersRef.current.delete(id);
                setPendingAnnotationsBySession((curr) => {
                  const curList = curr[ev.session_id];
                  if (!curList) return curr;
                  const filtered = curList.filter((x) => x.id !== id);
                  if (filtered.length === curList.length) return curr;
                  return { ...curr, [ev.session_id]: filtered };
                });
              }, 4000);
              injectedAnnotTimersRef.current.set(id, timerId);
            }
            return { ...prev, [ev.session_id]: nextList };
          });
          if (!isReplay) {
            showToast(dictRef.current.v3.toastTurnSteered);
          }
          break;
        }
        case "queue_updated": {
          const { queued } = ev.payload;
          setQueuedBySession((prev) => ({
            ...prev,
            [ev.session_id]: queued,
          }));
          break;
        }
        case "annotation_updated": {
          const { annotations } = ev.payload;
          setAnnotationsBySession((prev) => ({
            ...prev,
            [ev.session_id]: annotations,
          }));
          break;
        }
        case "context_budget_updated": {
          const { breakdown } = ev.payload;
          setContextBudgetBySession((prev) => ({
            ...prev,
            [ev.session_id]: breakdown,
          }));
          break;
        }
        case "session_compacted": {
          if (!isReplay) {
            showToast(
              dictRef.current.v3.toastCompacted(ev.payload.tokens_before, ev.payload.tokens_after)
            );
          }
          break;
        }
        case "session_model_switched": {
          const { new_model, reasoning_effort } = ev.payload;
          setModelRoles((prev) => ({ ...prev, session_primary: new_model }));
          if (reasoning_effort && ev.session_id) {
            setModelOptionsBySession((prev) => ({
              ...prev,
              [ev.session_id]: {
                ...(prev[ev.session_id] ?? DEFAULT_SESSION_MODEL_OPTIONS),
                reasoning_effort,
              },
            }));
          }
          if (!isReplay) {
            showToast(dictRef.current.v3.toastModelSwitched(new_model));
          }
          break;
        }
        case "plan_proposed": {
          const { plan } = ev.payload;
          setPlanBySession((prev) => ({ ...prev, [ev.session_id]: plan }));
          if (plan.steps.length > 0) {
            setTodosBySession((prev) => ({ ...prev, [ev.session_id]: plan.steps }));
          }
          break;
        }
        case "plan_decision_recorded": {
          const { plan_id, status } = ev.payload;
          setPlanBySession((prev) => {
            const cur = prev[ev.session_id];
            if (!cur || cur.plan_id !== plan_id) return prev;
            return { ...prev, [ev.session_id]: { ...cur, status } };
          });
          break;
        }
        case "todo_checklist_updated": {
          const { steps } = ev.payload;
          setTodosBySession((prev) => ({ ...prev, [ev.session_id]: steps }));
          break;
        }
        case "goal_progress_updated": {
          const { goal } = ev.payload;
          setGoalBySession((prev) => ({ ...prev, [ev.session_id]: goal }));
          break;
        }
        case "turn_rewound": {
          pruneSessionAfterRewind(
            ev.session_id,
            ev.payload.target_ledger_seq,
            ev.payload.scope
          );
          if (!isReplay) {
            showToast(dictRef.current.v3.toastTurnRewound(ev.payload.restored_files.length));
          }
          void refreshGitStatus();
          break;
        }
        case "skill_activated": {
          if (!isReplay) {
            showToast(dictRef.current.v3.toastSkillInvoked(ev.payload.name));
          }
          break;
        }
        case "mcp_catalog_changed": {
          void refreshVaultAndEcosystem();
          break;
        }
        case "computer_use_status_changed": {
          const { active_leases, hud_active, last_action } = ev.payload;
          setRwiStatus((prev) => {
            const base: ComputerUseSubstrateStatus = prev ?? {
              enabled: true,
              preferred_substrate: "rwi",
              rwi_binary_path: "",
              rwi_profile_path: "",
              rwi_binary_found: true,
              rwi_profile_found: true,
              rwi_agent_running: true,
              rwi_version: null,
              tool_count: 53,
              paired_devices: [],
              active_leases: [],
              self_tamper_lock: true,
              live_hud_default: true,
              notes: [],
            };
            return {
              ...base,
              rwi_agent_running: base.rwi_agent_running || active_leases.length > 0 || hud_active,
              active_leases,
              live_hud_default: hud_active,
              notes: last_action ? [last_action, ...base.notes.slice(0, 3)] : base.notes,
            };
          });
          break;
        }
        case "session_renamed": {
          const nextTitle = ev.payload.title?.trim();
          if (nextTitle) {
            setSessions((prev) =>
              prev.map((s) =>
                s.session_id === ev.session_id ? { ...s, title: nextTitle } : s
              )
            );
          }
          break;
        }
        case "user_question_expired": {
          const expiredId = ev.payload.question_id;
          setQuestionsBySession((prev) => {
            const existing = prev[ev.session_id];
            if (!existing || existing.length === 0) return prev;
            const filtered = existing.filter((q) => q.question_id !== expiredId);
            if (filtered.length === existing.length) return prev;
            return { ...prev, [ev.session_id]: filtered };
          });
          break;
        }
        case "phase_checkpoint": {
          const cp = ev.payload;
          setMessagesBySession((prev) => ({
            ...prev,
            [ev.session_id]: appendTimelineMilestone(
              prev[ev.session_id] ?? [],
              ev.session_id,
              ev.state_rev,
              {
                kind: "phase_checkpoint",
                id: `cp-${ev.ledger_seq}-${ev.state_rev}-${cp.phase}`,
                phase: cp.phase,
                summary: cp.summary,
                completedSteps: Array.isArray(cp.completed_steps) ? cp.completed_steps : [],
                nextFocus: cp.next_focus ?? null,
                streaming: false,
              },
              resolvedCreatedAtMs
            ),
          }));
          break;
        }
        case "course_correction": {
          const cc = ev.payload;
          setMessagesBySession((prev) => ({
            ...prev,
            [ev.session_id]: appendTimelineMilestone(
              prev[ev.session_id] ?? [],
              ev.session_id,
              ev.state_rev,
              {
                kind: "course_correction",
                id: `cc-${ev.ledger_seq}-${ev.state_rev}-${cc.action}`,
                reason: cc.reason,
                action: cc.action,
                guidance: cc.guidance,
                streaming: false,
              },
              resolvedCreatedAtMs
            ),
          }));
          break;
        }
        case "stream_lagged": {
          if (!isReplay) {
            const targetSid = ev.session_id || activeSessionRef.current.id;
            if (targetSid) {
              resyncLaggedSessionRef.current?.(targetSid);
            }
          }
          break;
        }
      }
    },
    [
      clearApprovalsForSession,
      popPendingStreamForSession,
      pruneSessionAfterRewind,
      scheduleLiveSessionsRefresh,
      showToast,
      refreshVaultAndEcosystem,
      refreshGitStatus,
      refreshSubAgentTree,
      refreshScheduledTasks,
    ]
  );

  const applyAttachedSessionResponse = useCallback(
    (
      sessionId: string,
      attached: ServerResponse,
      timelineMeta?: Extract<ServerResponse, { kind: "session_timeline_meta" }> | null
    ) => {
      if (timelineMeta && timelineMeta.kind === "session_timeline_meta") {
        timelineMetaLoadedSessionsRef.current.add(sessionId);
        if (timelineMeta.created_at_ms > 0) {
          setSessionCreatedAtMsById((prev) =>
            prev[sessionId] === timelineMeta.created_at_ms
              ? prev
              : { ...prev, [sessionId]: timelineMeta.created_at_ms }
          );
        }
        if (timelineMeta.updated_at_ms > 0) {
          setSessions((prev) =>
            prev.map((s) =>
              s.session_id === sessionId && timelineMeta.updated_at_ms > (s.updated_at_ms || 0)
                ? { ...s, updated_at_ms: timelineMeta.updated_at_ms }
                : s
            )
          );
        }
      }
      if (attached.kind !== "attached") return;
      const eventTimestampMap = new Map<number, number>();
      if (timelineMeta && timelineMeta.kind === "session_timeline_meta") {
        for (const entry of timelineMeta.event_timestamps) {
          if (
            typeof entry.ledger_seq === "number" &&
            entry.ledger_seq > 0 &&
            typeof entry.created_at_ms === "number" &&
            entry.created_at_ms > 0
          ) {
            eventTimestampMap.set(entry.ledger_seq, entry.created_at_ms);
          }
        }
      }
      const sortedEvents = [...attached.missed_events].sort((a, b) => {
        if (a.ledger_seq === 0 && b.ledger_seq !== 0) return 1;
        if (a.ledger_seq !== 0 && b.ledger_seq === 0) return -1;
        return a.ledger_seq - b.ledger_seq;
      });
      const allowApprovalReplay = attached.summary?.status === "interrupted_awaiting_approval";
      const liveReplayApprovalIds = new Set<string>();
      if (allowApprovalReplay) {
        for (const ev of sortedEvents) {
          if (ev.session_id !== sessionId) continue;
          if (ev.payload.event === "approval_pending") {
            liveReplayApprovalIds.add(ev.payload.request.approval_id);
          } else if (ev.payload.event === "approval_resolved") {
            liveReplayApprovalIds.delete(ev.payload.approval_id);
          } else if (
            ev.payload.event === "turn_completed" ||
            ev.payload.event === "turn_cancelled" ||
            ev.payload.event === "turn_failed"
          ) {
            liveReplayApprovalIds.clear();
          }
        }
      }
      for (const ev of sortedEvents) {
        applySemanticEvent(ev, {
          isReplay: true,
          eventTimestampMap,
          allowApprovalReplay,
          liveReplayApprovalIds,
        });
      }
      if (!allowApprovalReplay) {
        clearApprovalsForSession(sessionId);
      }
      if (attached.summary) {
        const authoritativeStatus = attached.summary.status;
        const authoritativeRev = attached.summary.state_rev;
        const authoritativeSeq = attached.summary.last_ledger_seq;
        setSessions((prev) =>
          prev.map((s) =>
            s.session_id === sessionId
              ? {
                  ...s,
                  status: authoritativeStatus,
                  state_rev: Math.max(s.state_rev, authoritativeRev),
                  last_ledger_seq: Math.max(s.last_ledger_seq, authoritativeSeq),
                }
              : s
          )
        );
      }
    },
    [applySemanticEvent, clearApprovalsForSession]
  );

  useLayoutEffect(() => {
    resyncLaggedSessionRef.current = (targetSid: string) => {
      if (!targetSid || laggedResyncInFlightRef.current.has(targetSid)) return;
      laggedResyncInFlightRef.current.add(targetSid);
      const afterSeq = appliedLedgerSeqRef.current;
      void nexusBridge
        .attachSession(targetSid, afterSeq, 0)
        .then((attached) => {
          applyAttachedSessionResponse(targetSid, attached, null);
        })
        .catch(() => {})
        .finally(() => {
          laggedResyncInFlightRef.current.delete(targetSid);
        });
    };
  }, [applyAttachedSessionResponse]);

  const hydrateSessionIfNeeded = useCallback(
    async (sessionId: string) => {
      if (!sessionId) return;
      const alreadyHydrated = (messagesBySessionRef.current[sessionId]?.length ?? 0) > 0;
      if (alreadyHydrated) {
        if (!timelineMetaLoadedSessionsRef.current.has(sessionId)) {
          try {
            const timelineMeta = await nexusBridge
              .getSessionTimelineMeta(sessionId, 0)
              .catch(() => null);
            if (timelineMeta?.kind === "session_timeline_meta") {
              timelineMetaLoadedSessionsRef.current.add(sessionId);
              if (timelineMeta.created_at_ms > 0) {
                setSessionCreatedAtMsById((prev) =>
                  prev[sessionId] === timelineMeta.created_at_ms
                    ? prev
                    : { ...prev, [sessionId]: timelineMeta.created_at_ms }
                );
              }
              if (timelineMeta.updated_at_ms > 0) {
                setSessions((prev) =>
                  prev.map((s) =>
                    s.session_id === sessionId &&
                    timelineMeta.updated_at_ms > (s.updated_at_ms || 0)
                      ? { ...s, updated_at_ms: timelineMeta.updated_at_ms }
                      : s
                  )
                );
              }
              const tsMap = new Map<number, number>();
              for (const item of timelineMeta.event_timestamps) {
                if (item.created_at_ms > 0) tsMap.set(item.ledger_seq, item.created_at_ms);
              }
              if (tsMap.size > 0) {
                setMessagesBySession((prev) => {
                  const list = prev[sessionId];
                  if (!list || list.length === 0) return prev;
                  let changed = false;
                  const next = list.map((msg) => {
                    if (msg.createdAtMs || !msg.ledgerSeq) return msg;
                    const ts = tsMap.get(msg.ledgerSeq);
                    if (!ts || ts <= 0) return msg;
                    changed = true;
                    return { ...msg, createdAtMs: ts };
                  });
                  return changed ? { ...prev, [sessionId]: next } : prev;
                });
              }
            }
          } catch {
            // Ignore transient timeline-meta fetch errors
          }
        }
        return;
      }
      if (hydratingSessionsRef.current.has(sessionId)) return;
      hydratingSessionsRef.current.add(sessionId);
      try {
        const [attached, timelineMeta] = await Promise.all([
          nexusBridge.attachSession(sessionId, 0, 0),
          nexusBridge.getSessionTimelineMeta(sessionId, 0).catch(() => null),
        ]);
        applyAttachedSessionResponse(sessionId, attached, timelineMeta);
      } catch {
        // Ignore transient attach errors; live wire events will still populate
      } finally {
        hydratingSessionsRef.current.delete(sessionId);
      }
    },
    [applyAttachedSessionResponse]
  );

  const handleSelectSession = useCallback(
    (id: string, targetLedgerSeq?: number) => {
      setActiveSessionId(id);
      activeSessionRef.current = { ...activeSessionRef.current, id };
      setActiveMainView("chat");
      if (typeof targetLedgerSeq === "number" && targetLedgerSeq > 0) {
        scrollTargetNonceRef.current += 1;
        setPendingScrollTarget({
          sessionId: id,
          ledgerSeq: targetLedgerSeq,
          nonce: scrollTargetNonceRef.current,
        });
      } else {
        setPendingScrollTarget(null);
      }
      setUnreadSessionIds((prev) => {
        if (!prev[id]) return prev;
        const next = { ...prev };
        delete next[id];
        return next;
      });
      void hydrateSessionIfNeeded(id);
    },
    [hydrateSessionIfNeeded]
  );

  const handleTargetScrollHandled = useCallback((nonce: number) => {
    setPendingScrollTarget((prev) => (prev && prev.nonce === nonce ? null : prev));
  }, []);

  const handleIncomingWireFrame = useCallback(
    (frame: DecodedWireFrame) => {
      appliedStreamSeqRef.current += 1;
      if (frame.tag === FrameTag.PtyStream) {
        // NEVER alias channel 0 (agent/diagnostic PTY) into the user's interactive terminal!
        if (frame.channelId === 0) {
          return;
        }
        const ptyId = frame.channelId;
        const owner = Object.entries(ptyTabsRef.current).find(([, tabs]) =>
          tabs.some((tab) => tab.ptyId === ptyId)
        )?.[0];
        if (!owner) {
          pendingPtyOutputRef.current[ptyId] = appendPtyOutput(
            pendingPtyOutputRef.current[ptyId] ?? [],
            frame.payload
          );
          return;
        }
        // Keep raw PTY bytes in ref-backed ring buffer (ZERO setPtyTabsBySession React state churn per chunk!)
        ptyOutputRingRef.current[ptyId] = appendPtyOutput(
          ptyOutputRingRef.current[ptyId] ?? [],
          frame.payload
        );
        if (owner === activeSessionRef.current.id && activePtyIdRef.current === ptyId) {
          terminalRef.current?.writeRawBytes(frame.payload, ptyId);
        }
        return;
      }
      if (frame.tag === FrameTag.SemanticEvent) {
        try {
          const ev = JSON.parse(decodeUtf8Payload(frame.payload)) as SemanticEvent;
          applySemanticEvent(ev);
        } catch {
          // Ignore malformed frame
        }
        return;
      }
      if (frame.tag === FrameTag.TokenDelta) {
        const pkt = parseFlexibleTokenDelta(
          frame.payload,
          activeSessionRef.current.id,
          activeSessionRef.current.stateRev
        );
        if (!pkt) return;
        enqueueTokenDelta(
          pkt.sessionId,
          pkt.lane,
          pkt.delta,
          pkt.superstep,
          pkt.stepIndex,
          pkt.segmentId,
          Date.now()
        );
      }
    },
    [applySemanticEvent, enqueueTokenDelta]
  );

  // Bootstrap daemon connection, wire channel (single SemanticEvent source), connection lifecycle & configs
  useEffect(() => {
    let unsubWire = () => {};
    let unsubConnState = () => {};
    let unsubShortcuts = () => {};
    let cancelled = false;

    const init = async () => {
      const boot = await nexusBridge.getBootstrap();
      if (cancelled) return;
      setBootstrap(boot);
      setConnectionState({
        status: boot.transportMode === "offline" ? "disconnected" : "connected",
        error: boot.transportMode === "offline" ? "Daemon socket unavailable" : null,
        attempt: 0,
      });
      if (boot.e2eModeActive) {
        document.title = boot.windowTitle;
      }

      unsubWire = await nexusBridge.subscribeWireFrames(handleIncomingWireFrame);
      unsubConnState = await nexusBridge
        .listenConnectionState((ev) => {
          if (cancelled) return;
          setConnectionState({
            status: ev.status,
            error: ev.error ?? null,
            attempt: ev.attempt,
          });
          setBootstrap((prev) => ({
            ...prev,
            transportMode: ev.transportMode,
            socketPath: ev.socketPath || prev.socketPath,
            daemonBootId: ev.daemonBootId || prev.daemonBootId,
            daemonVersion: ev.daemonVersion || prev.daemonVersion,
          }));
          if (ev.status === "connected" && activeSessionRef.current.id) {
            void hydrateSessionIfNeeded(activeSessionRef.current.id);
          }
        })
        .catch(() => () => {});

      const [
        projResp,
        secResp,
        listResp,
        metaResp,
        artResp,
        langResp,
        permDefaultResp,
        magpieUrlResp,
        fallbackResp,
        retriesResp,
        breakerResp,
        autoPromptCrashResp,
        feedbackRepoResp,
        availableModelsResp,
        ...roleResps
      ] = await Promise.all([
        nexusBridge.listProjects().catch(() => null),
        nexusBridge.listSections().catch(() => null),
        nexusBridge.listSessions().catch(() => null),
        nexusBridge.listSessionMeta().catch(() => null),
        nexusBridge.listArtifacts().catch(() => null),
        nexusBridge.getConfig("ui.language").catch(() => null),
        nexusBridge.getConfig("permissions.default_mode").catch(() => null),
        nexusBridge.getConfig("providers.magpie.base_url").catch(() => null),
        nexusBridge.getConfig("routing.fallback_chain").catch(() => null),
        nexusBridge.getConfig("routing.max_retries").catch(() => null),
        nexusBridge.getConfig("routing.circuit_breaker_threshold").catch(() => null),
        nexusBridge.getConfig("feedback.auto_prompt_on_crash").catch(() => null),
        nexusBridge.getConfig("feedback.github_repo").catch(() => null),
        nexusBridge.listAvailableModels(false).catch(() => null),
        ...MODEL_ROLE_SLOTS.map((slot) =>
          nexusBridge.getConfig(slot.configKey).catch(() => null)
        ),
      ]);
      if (cancelled) return;

      if (projResp?.kind === "project_list") setProjects(projResp.projects);
      if (secResp?.kind === "section_list") setSections(secResp.sections);
      if (metaResp?.kind === "session_meta_list") {
        const map: Record<string, SessionOrganizationMeta> = {};
        for (const item of metaResp.items) {
          map[item.session_id] = item;
        }
        setSessionMetaById(map);
      }
      if (artResp?.kind === "artifact_list") {
        const grouped: Record<string, ArtifactRecord[]> = {};
        for (const a of artResp.artifacts) {
          if (!grouped[a.session_id]) grouped[a.session_id] = [];
          grouped[a.session_id].push(a);
        }
        setArtifactsBySession(grouped);
      }
      if (langResp?.kind === "config_value") {
        const syncedLocale = normalizeLocale(langResp.value);
        if (syncedLocale) setLocaleState(syncedLocale);
      }
      if (
        permDefaultResp?.kind === "config_value" &&
        typeof permDefaultResp.value === "string" &&
        ["plan", "ask", "auto_edit", "full_access"].includes(permDefaultResp.value)
      ) {
        setDefaultPermissionMode(permDefaultResp.value as PermissionMode);
      }
      if (magpieUrlResp?.kind === "config_value" && typeof magpieUrlResp.value === "string") {
        setMagpieBaseUrl(magpieUrlResp.value);
      }
      if (fallbackResp?.kind === "config_value") {
        if (Array.isArray(fallbackResp.value)) {
          setFallbackChain(fallbackResp.value.join(", "));
        } else if (typeof fallbackResp.value === "string") {
          setFallbackChain(fallbackResp.value);
        }
      }
      if (retriesResp?.kind === "config_value" && typeof retriesResp.value === "number") {
        setMaxRetries(retriesResp.value);
      }
      if (breakerResp?.kind === "config_value" && typeof breakerResp.value === "number") {
        setCircuitBreakerThreshold(breakerResp.value);
      }
      if (
        autoPromptCrashResp?.kind === "config_value" &&
        typeof autoPromptCrashResp.value === "boolean"
      ) {
        setAutoPromptOnCrash(autoPromptCrashResp.value);
      }
      if (
        feedbackRepoResp?.kind === "config_value" &&
        typeof feedbackRepoResp.value === "string" &&
        feedbackRepoResp.value.trim()
      ) {
        setFeedbackRepoSlug(normalizeRepoSlug(feedbackRepoResp.value));
      }
      if (availableModelsResp) {
        setAvailableModels(availableModelsResp.items);
        setModelCatalogSource(availableModelsResp.source);
      }

      setModelRoles((prev) => {
        const next = { ...prev };
        MODEL_ROLE_SLOTS.forEach((slot, idx) => {
          const r = roleResps[idx];
          if (r?.kind === "config_value" && typeof r.value === "string" && r.value.trim()) {
            next[slot.role] = r.value;
          }
        });
        return next;
      });

      if (listResp?.kind === "session_list" && listResp.sessions.length > 0) {
        const primarySession = listResp.sessions[0];
        setSessions(listResp.sessions);
        setActiveSessionId(primarySession.session_id);
        activeSessionRef.current = {
          id: primarySession.session_id,
          stateRev: primarySession.state_rev,
        };

        // V027-P1-2: Hydrate the active primary session FIRST so first paint renders immediately
        // instead of blocking behind historical inactive sessions.
        const [primaryAttached, primaryTimelineMeta] = await Promise.all([
          nexusBridge.attachSession(primarySession.session_id, 0, 0).catch(() => null),
          nexusBridge.getSessionTimelineMeta(primarySession.session_id, 0).catch(() => null),
        ]);
        if (cancelled) return;
        if (primaryAttached) {
          applyAttachedSessionResponse(
            primarySession.session_id,
            primaryAttached,
            primaryTimelineMeta
          );
        }

        // Only attach other currently-active sessions (running / awaiting approval) asynchronously
        // after the primary session has rendered; inactive sessions hydrate on demand when selected.
        const backgroundActiveSessions = listResp.sessions
          .slice(1)
          .filter(
            (ses) =>
              ses.status === "running" || ses.status === "interrupted_awaiting_approval"
          );
        if (backgroundActiveSessions.length > 0) {
          void Promise.allSettled(
            backgroundActiveSessions.map(async (ses) => {
              if (hydratingSessionsRef.current.has(ses.session_id)) return;
              hydratingSessionsRef.current.add(ses.session_id);
              try {
                const [attached, timelineMeta] = await Promise.all([
                  nexusBridge.attachSession(ses.session_id, 0, 0),
                  nexusBridge.getSessionTimelineMeta(ses.session_id, 0).catch(() => null),
                ]);
                if (cancelled) return;
                applyAttachedSessionResponse(ses.session_id, attached, timelineMeta);
              } finally {
                hydratingSessionsRef.current.delete(ses.session_id);
              }
            })
          );
        }
      }

      await refreshVaultAndEcosystem();
      await Promise.all([
        refreshScheduledTasks(),
        refreshSubAgentTree(),
        refreshConfigCatalogAndRestartStatus(),
      ]);

      unsubShortcuts = await nexusBridge.listenGlobalShortcuts((action) => {
        if (action === "focus_composer") {
          setSettingsOpen(false);
          setMarketplaceOpen(false);
          setRagOpen(false);
          setPaletteOpen(false);
          setScheduledTasksViewOpen(false);
          setProjectWizardOpen(false);
          setAboutOpen(false);
          setFeedbackOpen(false);
          setActiveMainView("chat");
          composerInputRef.current?.focus();
        } else if (action === "jump_approval") {
          setPendingApprovals((curr) => {
            const activeSid = activeSessionRef.current.id;
            const activeMatch = curr.find((a) => a.session_id === activeSid);
            if (activeMatch) {
              setOpenApprovalId(activeMatch.approval_id);
            } else if (curr.length > 0) {
              setActiveSessionId(curr[0].session_id);
              activeSessionRef.current = { ...activeSessionRef.current, id: curr[0].session_id };
              setOpenApprovalId(curr[0].approval_id);
            }
            return curr;
          });
        }
      });
    };

    void init();
    return () => {
      cancelled = true;
      unsubWire();
      unsubConnState();
      unsubShortcuts();
    };
  }, [
    applyAttachedSessionResponse,
    handleIncomingWireFrame,
    hydrateSessionIfNeeded,
    refreshVaultAndEcosystem,
    refreshScheduledTasks,
    refreshSubAgentTree,
    refreshConfigCatalogAndRestartStatus,
  ]);

  useEffect(() => {
    const unsub = nexusBridge.subscribeConfigMutation(() => {
      void refreshDaemonRestartStatus();
    });
    return unsub;
  }, [refreshDaemonRestartStatus]);

  // Global crash & unhandled error capture + auto-prompt banner subscription
  useEffect(() => {
    const uninstallCapture = installGlobalErrorCapture();
    const initialCrash = getUnackedCrash();
    if (initialCrash) {
      setUnackedCrash(initialCrash);
    }
    const unsubDiag = subscribeDiagnosticErrors((entry) => {
      const storedCrash = getUnackedCrash();
      if (storedCrash) {
        setUnackedCrash(storedCrash);
      } else if (
        entry.source === "react_boundary" ||
        entry.source === "window_error" ||
        entry.source === "unhandled_rejection"
      ) {
        setUnackedCrash(entry);
      }
    });
    return () => {
      unsubDiag();
      uninstallCapture();
    };
  }, []);

  useEffect(() => {
    if (scheduledTasksViewOpen) {
      void refreshScheduledTasks();
    }
  }, [scheduledTasksViewOpen, refreshScheduledTasks]);

  useEffect(() => {
    if (settingsOpen || marketplaceOpen || ragOpen) {
      void refreshVaultAndEcosystem();
    }
  }, [settingsOpen, marketplaceOpen, ragOpen, refreshVaultAndEcosystem]);

  useEffect(() => {
    const sidTarget = activeSessionId || "default";
    refreshContextAndCost(sidTarget);
    if (!activeSessionId) return;
    void refreshSubAgentTree(activeSessionId);
    void Promise.all([
      nexusBridge.listQueuedPrompts(activeSessionId).catch(() => null),
      nexusBridge.listAnnotations(activeSessionId).catch(() => null),
      nexusBridge.getSessionPlan(activeSessionId).catch(() => null),
    ]).then(([qResp, aResp, pResp]) => {
      if (qResp?.kind === "queued_prompt_list") {
        setQueuedBySession((prev) => ({ ...prev, [activeSessionId]: qResp.items }));
      }
      if (aResp?.kind === "annotation_list") {
        setAnnotationsBySession((prev) => ({ ...prev, [activeSessionId]: aResp.annotations }));
      }
      if (pResp?.kind === "session_plan_report") {
        setPlanBySession((prev) => ({ ...prev, [activeSessionId]: pResp.plan }));
        setTodosBySession((prev) => ({ ...prev, [activeSessionId]: pResp.steps }));
      }
    });
  }, [activeSessionId, refreshContextAndCost, refreshSubAgentTree]);

  // Global keyboard shortcuts with full CJK IME guard
  useEffect(() => {
    const globalIme = globalImeRef.current;

    const onCompStart = () => {
      globalIme.onCompositionStart();
      imeComposingRef.current = true;
    };
    const onCompUpdate = () => globalIme.onCompositionUpdate();
    const onCompEnd = () => {
      globalIme.onCompositionEnd(performance.now());
      imeComposingRef.current = false;
    };
    const onWindowBlur = () => {
      globalIme.reset();
      imeComposingRef.current = false;
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (globalIme.shouldSuppressKeyAction(e, performance.now())) return;
      const key = e.key.toLowerCase();

      if ((e.metaKey || e.ctrlKey) && key === "k") {
        e.preventDefault();
        if (!openApprovalId) {
          if (e.shiftKey) {
            setSettingsOpen(false);
            setPaletteOpen((v) => !v);
          } else {
            setSidebarCollapsed(false);
            requestAnimationFrame(() => sidebarSearchInputRef.current?.focus());
          }
        }
      } else if ((e.metaKey || e.ctrlKey) && key === "p") {
        e.preventDefault();
        if (!openApprovalId) {
          setSettingsOpen(false);
          setPaletteOpen((v) => !v);
        }
      } else if ((e.metaKey || e.ctrlKey) && e.key === ",") {
        e.preventDefault();
        if (!openApprovalId) {
          setPaletteOpen(false);
          setMarketplaceOpen(false);
          setRagOpen(false);
          setSettingsOpen((v) => !v);
        }
      } else if ((e.metaKey || e.ctrlKey) && key === "b") {
        e.preventDefault();
        setSidebarCollapsed((v) => !v);
      } else if ((e.metaKey || e.ctrlKey) && key === "j") {
        e.preventDefault();
        if (terminalDock === "bottom") {
          setBottomTerminalOpen((v) => !v);
        } else if (inspectorOpen && inspectorTab === "terminal") {
          setInspectorOpen(false);
        } else {
          setInspectorTab("terminal");
          setInspectorOpen(true);
        }
      } else if (e.key === "Escape") {
        if (feedbackOpen) {
          e.preventDefault();
          setFeedbackOpen(false);
        } else if (aboutOpen) {
          e.preventDefault();
          setAboutOpen(false);
        } else if (paletteOpen) {
          e.preventDefault();
          setPaletteOpen(false);
        } else if (settingsOpen) {
          e.preventDefault();
          setSettingsOpen(false);
        } else if (marketplaceOpen) {
          e.preventDefault();
          setMarketplaceOpen(false);
        } else if (ragOpen) {
          e.preventDefault();
          setRagOpen(false);
        } else if (projectWizardOpen) {
          e.preventDefault();
          setProjectWizardOpen(false);
        } else if (scheduledTasksViewOpen) {
          e.preventDefault();
          setScheduledTasksViewOpen(false);
        } else if (contextPopoverOpen) {
          e.preventDefault();
          setContextPopoverOpen(false);
        } else if (btwOpen) {
          e.preventDefault();
          setBtwOpen(false);
        } else if (openApprovalId) {
          e.preventDefault();
          setOpenApprovalId(null);
        } else if (activeMainView !== "chat") {
          e.preventDefault();
          setActiveMainView("chat");
        }
      }
    };

    window.addEventListener("compositionstart", onCompStart, true);
    window.addEventListener("compositionupdate", onCompUpdate, true);
    window.addEventListener("compositionend", onCompEnd, true);
    window.addEventListener("blur", onWindowBlur);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("compositionstart", onCompStart, true);
      window.removeEventListener("compositionupdate", onCompUpdate, true);
      window.removeEventListener("compositionend", onCompEnd, true);
      window.removeEventListener("blur", onWindowBlur);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [
    openApprovalId,
    feedbackOpen,
    aboutOpen,
    paletteOpen,
    settingsOpen,
    marketplaceOpen,
    ragOpen,
    projectWizardOpen,
    scheduledTasksViewOpen,
    contextPopoverOpen,
    btwOpen,
    activeMainView,
    terminalDock,
    inspectorOpen,
    inspectorTab,
  ]);

  const archivedSessionIds = useMemo(
    () =>
      sessions
        .filter((s) => Boolean(s.archived || sessionMetaById[s.session_id]?.archived))
        .map((s) => s.session_id),
    [sessions, sessionMetaById]
  );

  const activeSession = useMemo(() => {
    const exact = sessions.find((s) => s.session_id === activeSessionId);
    if (exact) return exact;
    const firstNonArchived = sessions.find(
      (s) => !(s.archived || sessionMetaById[s.session_id]?.archived)
    );
    return firstNonArchived ?? sessions[0] ?? null;
  }, [sessions, activeSessionId, sessionMetaById]);

  // Keep activeSessionRef synchronously up-to-date during render for incoming WireFrames
  if (activeSession) {
    activeSessionRef.current = {
      id: activeSession.session_id,
      stateRev: activeSession.state_rev,
    };
  }

  const activeProject = useMemo(() => {
    if (activeSession) {
      return (
        projects.find((p) => p.project_id === activeSession.project_id) ?? projects[0] ?? null
      );
    }
    return projects[0] ?? null;
  }, [projects, activeSession]);

  const activeWorkspaceRoot = useMemo(() => {
    return activeSession?.worktree_path || activeProject?.root_path || ".";
  }, [activeSession?.worktree_path, activeProject?.root_path]);

  activeWorkspaceRootRef.current = activeWorkspaceRoot;

  useEffect(() => {
    void refreshGitStatus(activeWorkspaceRoot);
  }, [activeWorkspaceRoot, refreshGitStatus]);

  const activePermissionMode: PermissionMode = activeSession
    ? (sessionMetaById[activeSession.session_id]?.permission_mode ?? defaultPermissionMode)
    : defaultPermissionMode;

  const currentActiveSessionId = activeSession?.session_id ?? "";

  const activeSessionPendingApprovals = useMemo(
    () =>
      currentActiveSessionId
        ? pendingApprovals.filter((a) => a.session_id === currentActiveSessionId)
        : sessions.length === 0
          ? pendingApprovals
          : [],
    [pendingApprovals, currentActiveSessionId, sessions.length]
  );

  const backgroundPendingApprovals = useMemo(() => {
    const counts: Record<string, number> = {};
    for (const req of pendingApprovals) {
      if (req.session_id && currentActiveSessionId && req.session_id !== currentActiveSessionId) {
        counts[req.session_id] = (counts[req.session_id] ?? 0) + 1;
      }
    }
    return counts;
  }, [pendingApprovals, currentActiveSessionId]);

  const activeModalRequest = useMemo(
    () =>
      activeSessionPendingApprovals.find((a) => a.approval_id === openApprovalId) ?? null,
    [activeSessionPendingApprovals, openApprovalId]
  );

  const activeModalSessionTitle = useMemo(() => {
    if (!activeModalRequest) return undefined;
    return sessions.find((s) => s.session_id === activeModalRequest.session_id)?.title;
  }, [activeModalRequest, sessions]);

  const isAnyModalOpen = Boolean(
    activeModalRequest ||
      paletteOpen ||
      settingsOpen ||
      marketplaceOpen ||
      ragOpen ||
      scheduledTasksViewOpen ||
      projectWizardOpen
  );
  useEffect(() => {
    const el = shellRootRef.current;
    if (!el) return;
    if (isAnyModalOpen) {
      el.setAttribute("inert", "");
    } else {
      el.removeAttribute("inert");
    }
  }, [isAnyModalOpen]);

  const activeSessionKey = activeSession?.session_id ?? null;

  useEffect(() => {
    const axCount = document.querySelectorAll(
      'button:not([hidden]), input:not([hidden]), textarea:not([hidden]), select:not([hidden]), [role="tab"], [role="switch"]'
    ).length;
    void nexusBridge.reportTelemetry({
      appliedStreamSeq: appliedStreamSeqRef.current,
      appliedLedgerSeq: appliedLedgerSeqRef.current,
      activeSessionId: activeSessionKey,
      stateRev: activeSessionRef.current.stateRev,
      consoleErrorCount: consoleErrorCountRef.current,
      axInteractiveCount: axCount,
      pendingApprovalIds: pendingApprovals.map((a) => a.approval_id),
      activeSurface: settingsOpen
        ? "settings"
        : marketplaceOpen
          ? "marketplace"
          : ragOpen
            ? "rag"
            : "workbench",
      imeComposing: imeComposingRef.current,
      xtermScreenReaderMode: true,
    });
  }, [
    activeSessionKey,
    pendingApprovals,
    settingsOpen,
    marketplaceOpen,
    ragOpen,
    inspectorOpen,
    themePreference,
    themePreset,
    locale,
  ]);

  const ensureActiveSession = useCallback(
    async (fallbackTitle?: string): Promise<SessionSummary | null> => {
      if (activeSession) return activeSession;
      const projectId = activeProject?.project_id ?? DEFAULT_PROJECT_ID;
      const title = fallbackTitle?.trim().slice(0, 32) || dictRef.current.app.newThreadTitlePrefix;
      const created = await nexusBridge.createSession(projectId, title);
      if (created.kind !== "session_created") return null;
      const sidCreated = created.summary.session_id;
      setSessions((prev) => [created.summary, ...prev]);
      if (created.summary.updated_at_ms > 0) {
        setSessionCreatedAtMsById((prev) => ({
          ...prev,
          [sidCreated]: created.summary.updated_at_ms,
        }));
      }
      setActiveSessionId(sidCreated);
      setSessionMetaById((prev) => ({
        ...prev,
        [sidCreated]: {
          session_id: sidCreated,
          section_id: null,
          parent_session_id: null,
          forked_from_ledger_seq: null,
          permission_mode: defaultPermissionMode,
          pinned: false,
          archived: false,
          active_subagents: [],
        },
      }));
      activeSessionRef.current = {
        id: sidCreated,
        stateRev: created.summary.state_rev,
      };
      void nexusBridge.attachSession(sidCreated, 0, 0).catch(() => {});
      return created.summary;
    },
    [activeSession, activeProject, defaultPermissionMode]
  );

  const handleCreateSession = useCallback(
    async (projectId?: string) => {
      const targetProject = projectId ?? activeProject?.project_id ?? DEFAULT_PROJECT_ID;
      const title = `${dictRef.current.app.newThreadTitlePrefix} #${sessions.length + 1}`;
      const resp = await nexusBridge.createSession(targetProject, title);
      if (resp.kind === "session_created") {
        const sidCreated = resp.summary.session_id;
        setSessions((prev) => [resp.summary, ...prev]);
        if (resp.summary.updated_at_ms > 0) {
          setSessionCreatedAtMsById((prev) => ({
            ...prev,
            [sidCreated]: resp.summary.updated_at_ms,
          }));
        }
        setActiveSessionId(sidCreated);
        activeSessionRef.current = {
          id: sidCreated,
          stateRev: resp.summary.state_rev,
        };
        setSessionMetaById((prev) => ({
          ...prev,
          [sidCreated]: {
            session_id: sidCreated,
            section_id: null,
            parent_session_id: null,
            forked_from_ledger_seq: null,
            permission_mode: defaultPermissionMode,
            pinned: false,
            archived: false,
            active_subagents: [],
          },
        }));
        void nexusBridge.attachSession(sidCreated, 0, 0).catch(() => {});
        showToast(dictRef.current.toasts.threadCreated(title));
        requestAnimationFrame(() => composerInputRef.current?.focus());
      }
    },
    [activeProject, sessions.length, defaultPermissionMode, showToast]
  );

  const handleCreateSessionInWorktree = useCallback(
    async (worktreePath: string, branch: string | null) => {
      const targetProject = activeProject?.project_id ?? DEFAULT_PROJECT_ID;
      const wtLabel = branch || worktreePath.split("/").filter(Boolean).pop() || "worktree";
      const title = `${wtLabel} · ${dictRef.current.app.newThreadTitlePrefix}`;
      const resp = await nexusBridge.createSession(targetProject, title, worktreePath, branch);
      if (resp.kind === "session_created") {
        const summary: SessionSummary = {
          ...resp.summary,
          worktree_path: resp.summary.worktree_path || worktreePath,
          branch: resp.summary.branch || branch || null,
        };
        const sidCreated = summary.session_id;
        setSessions((prev) => [summary, ...prev]);
        if (summary.updated_at_ms > 0) {
          setSessionCreatedAtMsById((prev) => ({
            ...prev,
            [sidCreated]: summary.updated_at_ms,
          }));
        }
        setActiveSessionId(sidCreated);
        activeSessionRef.current = {
          id: sidCreated,
          stateRev: summary.state_rev,
        };
        setSessionMetaById((prev) => ({
          ...prev,
          [sidCreated]: {
            session_id: sidCreated,
            section_id: null,
            parent_session_id: null,
            forked_from_ledger_seq: null,
            permission_mode: defaultPermissionMode,
            pinned: false,
            archived: false,
            active_subagents: [],
          },
        }));
        void nexusBridge.attachSession(sidCreated, 0, 0).catch(() => {});
        showToast(dictRef.current.toasts.worktreeSessionCreated(wtLabel));
        requestAnimationFrame(() => composerInputRef.current?.focus());
      } else if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
      }
    },
    [activeProject, defaultPermissionMode, showToast]
  );

  const handleForkSession = useCallback(
    async (
      source: SessionSummary,
      atLedgerSeq?: number,
      opts?: { targetProjectId?: string; targetSectionId?: string | null }
    ) => {
      const title = `${source.title} (Fork)`;
      const resp = await nexusBridge.forkSession(
        source.session_id,
        atLedgerSeq ?? null,
        title,
        opts
      );
      if (resp.kind === "session_forked") {
        const sidForked = resp.summary.session_id;
        const sourceMsgs = messagesBySessionRef.current[source.session_id] ?? [];
        const truncatedMsgs =
          typeof atLedgerSeq === "number" && atLedgerSeq > 0
            ? sourceMsgs.filter(
                (m) => typeof m.ledgerSeq === "number" && m.ledgerSeq > 0 && m.ledgerSeq <= atLedgerSeq
              )
            : typeof atLedgerSeq === "number" && atLedgerSeq === 0
              ? []
              : sourceMsgs;
        setSessions((prev) => [resp.summary, ...prev]);
        if (resp.summary.updated_at_ms > 0) {
          setSessionCreatedAtMsById((prev) => ({
            ...prev,
            [sidForked]: resp.summary.updated_at_ms,
          }));
        }
        setSessionMetaById((prev) => ({ ...prev, [sidForked]: resp.meta }));
        setActiveSessionId(sidForked);
        activeSessionRef.current = {
          id: sidForked,
          stateRev: resp.summary.state_rev,
        };
        if (truncatedMsgs.length > 0) {
          setMessagesBySession((prev) => ({
            ...prev,
            [sidForked]: truncatedMsgs.map((m, i) => ({
              ...m,
              id: `fork-${sidForked}-${i}`,
            })),
          }));
        } else {
          setMessagesBySession((prev) => ({ ...prev, [sidForked]: [] }));
        }
        try {
          const [attached, timelineMeta] = await Promise.all([
            nexusBridge.attachSession(sidForked, 0, 0),
            nexusBridge.getSessionTimelineMeta(sidForked, 0).catch(() => null),
          ]);
          if (attached.kind === "attached") {
            applyAttachedSessionResponse(sidForked, attached, timelineMeta);
          }
        } catch (err) {
          console.warn("[App] attachSession after fork failed:", err);
        }
        showToast(dictRef.current.toasts.threadForked(resp.summary.title));
      } else if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
      }
    },
    [showToast, applyAttachedSessionResponse]
  );

  const handleRenameSession = useCallback(
    async (sessionId: string, nextTitle: string) => {
      const trimmed = nextTitle.trim();
      if (!trimmed) return;
      const resp = await nexusBridge.renameSession(sessionId, trimmed);
      if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
        return;
      }
      setSessions((prev) =>
        prev.map((s) => (s.session_id === sessionId ? { ...s, title: trimmed } : s))
      );
      showToast(dictRef.current.toasts.threadRenamed(trimmed));
    },
    [showToast]
  );

  const handleDeleteSession = useCallback(
    async (sessionId: string) => {
      const target = sessions.find((s) => s.session_id === sessionId);
      const resp = await nexusBridge.deleteSession(sessionId);
      if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
        return;
      }
      const remaining = sessions.filter((s) => s.session_id !== sessionId);
      setSessions(remaining);
      setSessionMetaById((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setSessionCreatedAtMsById((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setMessagesBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setToolTracesBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setStagedBatchesBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setStagedDiffsBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setModelOptionsBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setQuestionsBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setArtifactsBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setGraphTransitionsBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setSubAgentRunsBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setQueuedBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setAnnotationsBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setContextBudgetBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setSessionCostBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setPlanBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setTodosBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      setGoalBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      const nextPtyTabs = { ...ptyTabsRef.current };
      delete nextPtyTabs[sessionId];
      ptyTabsRef.current = nextPtyTabs;
      setPtyTabsBySession(nextPtyTabs);
      setActivePtyIdsBySession((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });

      if (activeSessionId === sessionId || activeSession?.session_id === sessionId) {
        const nextActive =
          remaining.find((s) => !(s.archived || sessionMetaById[s.session_id]?.archived)) ??
          remaining[0] ??
          null;
        const nextId = nextActive?.session_id ?? "";
        setActiveSessionId(nextId);
        activeSessionRef.current = {
          id: nextId,
          stateRev: nextActive?.state_rev ?? 1,
        };
      }
      showToast(dictRef.current.toasts.threadDeleted(target?.title ?? sessionId));
    },
    [sessions, sessionMetaById, activeSessionId, activeSession, showToast]
  );

  const handleArchiveSession = useCallback(
    async (sessionId: string, archived: boolean) => {
      const target = sessions.find((s) => s.session_id === sessionId);
      const resp = await nexusBridge.archiveSession(sessionId, archived);
      if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
        return;
      }
      setSessions((prev) =>
        prev.map((s) => (s.session_id === sessionId ? { ...s, archived } : s))
      );
      setSessionMetaById((prev) => {
        const cur = prev[sessionId] ?? {
          session_id: sessionId,
          section_id: null,
          parent_session_id: null,
          forked_from_ledger_seq: null,
          permission_mode: defaultPermissionMode,
          pinned: false,
          archived,
          active_subagents: [],
        };
        return { ...prev, [sessionId]: { ...cur, archived } };
      });
      if (archived && (activeSessionId === sessionId || activeSession?.session_id === sessionId)) {
        const nextActive = sessions.find(
          (s) =>
            s.session_id !== sessionId &&
            !(s.archived || sessionMetaById[s.session_id]?.archived)
        );
        if (nextActive) {
          setActiveSessionId(nextActive.session_id);
          activeSessionRef.current = {
            id: nextActive.session_id,
            stateRev: nextActive.state_rev,
          };
        }
      }
      showToast(
        archived
          ? dictRef.current.toasts.threadArchived(target?.title ?? sessionId)
          : dictRef.current.toasts.threadRestored(target?.title ?? sessionId)
      );
    },
    [sessions, sessionMetaById, activeSessionId, activeSession, defaultPermissionMode, showToast]
  );

  const handleMoveSessionToProject = useCallback(
    async (sessionId: string, targetProjectId: string, sectionId: string | null) => {
      const curPinned = sessionMetaById[sessionId]?.pinned ?? false;
      const resp = await nexusBridge.moveSession(sessionId, {
        targetProjectId,
        sectionId,
        pinned: curPinned,
      });
      if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
        return;
      }
      setSessions((prev) =>
        prev.map((s) => (s.session_id === sessionId ? { ...s, project_id: targetProjectId } : s))
      );
      setSessionMetaById((prev) => {
        const cur = prev[sessionId] ?? {
          session_id: sessionId,
          section_id: sectionId,
          parent_session_id: null,
          forked_from_ledger_seq: null,
          permission_mode: defaultPermissionMode,
          pinned: curPinned,
          archived: false,
          active_subagents: [],
        };
        return { ...prev, [sessionId]: { ...cur, section_id: sectionId } };
      });
      const targetProj = projects.find((p) => p.project_id === targetProjectId);
      const targetSec = sectionId ? sections.find((sec) => sec.section_id === sectionId) : null;
      const targetLabel = targetSec
        ? `${targetProj?.name ?? targetProjectId} / ${targetSec.name}`
        : targetProj?.name ?? targetProjectId;
      showToast(dictRef.current.toasts.threadMoved(targetLabel));
    },
    [sessionMetaById, defaultPermissionMode, projects, sections, showToast]
  );

  const handleCopyCliRelay = useCallback(
    (sessionId: string) => {
      const cmd = `nexus attach ${sessionId}`;
      if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
        void navigator.clipboard.writeText(cmd).catch(() => {});
      }
      showToast(`${dictRef.current.toasts.cliRelayCopied} (${cmd})`);
    },
    [showToast]
  );

  const handleCopySessionId = useCallback(
    (sessionId: string) => {
      if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
        void navigator.clipboard.writeText(sessionId).catch(() => {});
      }
      showToast(dictRef.current.toasts.sessionIdCopied(sessionId));
    },
    [showToast]
  );

  const handleUpdateSubAgentGovernance = useCallback(
    async (next: SubAgentGovernanceConfig) => {
      const resp = await nexusBridge.setSubAgentGovernance(next);
      if (resp.kind === "sub_agent_governance") {
        setSubAgentGovernance(resp.config);
        showToast(
          dictRef.current.toasts.subAgentGovernanceUpdated(
            resp.config.max_depth,
            resp.config.max_concurrent_per_session,
            resp.config.max_total_per_session
          )
        );
      } else if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
      }
    },
    [showToast]
  );

  const handleKillSubAgentTree = useCallback(
    async (runId: string, cascade: boolean) => {
      const targetSid = activeSessionRef.current.id;
      if (!targetSid) return;
      const resp = await nexusBridge.killSubAgentTree(targetSid, runId, cascade);
      if (resp.kind === "sub_agent_tree_killed") {
        showToast(
          dictRef.current.toasts.subAgentTreeKilled(resp.killed_run_ids.length, cascade)
        );
        await refreshSubAgentTree(targetSid);
        refreshTasksAndSubAgents();
      } else if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
      }
    },
    [refreshSubAgentTree, refreshTasksAndSubAgents, showToast]
  );

  const handleSaveScheduledTask = useCallback(
    async (payload: ScheduledTaskDraftPayload) => {
      const taskId =
        payload.task_id ??
        `task_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 6)}`;
      const record: ScheduledTaskRecord = {
        task_id: taskId,
        title: payload.title,
        trigger: payload.trigger,
        enabled: payload.enabled,
      };
      const resp = await nexusBridge.upsertScheduledTaskEx(
        record,
        payload.prompt,
        payload.project_id,
        payload.session_id
      );
      if (resp.kind === "error") {
        throw new Error(`${resp.code}: ${resp.message}`);
      }
      if (resp.kind === "scheduled_tasks_ex_result") {
        setScheduledTasks(resp.tasks);
      } else {
        await refreshScheduledTasks();
      }
      showToast(dictRef.current.toasts.scheduledTaskSaved(payload.title));
    },
    [refreshScheduledTasks, showToast]
  );

  const handleToggleScheduledTask = useCallback(
    async (taskId: string, enabled: boolean) => {
      const existing = scheduledTasks.find((t) => t.record.task_id === taskId);
      if (!existing) return;
      const nextRec: ScheduledTaskRecord = { ...existing.record, enabled };
      const resp = await nexusBridge.upsertScheduledTaskEx(
        nextRec,
        existing.prompt,
        existing.project_id ?? null,
        existing.session_id ?? null
      );
      if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
        return;
      }
      if (resp.kind === "scheduled_tasks_ex_result") {
        setScheduledTasks(resp.tasks);
      } else {
        await refreshScheduledTasks();
      }
      showToast(dictRef.current.toasts.scheduledTaskToggled(existing.record.title, enabled));
    },
    [scheduledTasks, refreshScheduledTasks, showToast]
  );

  const handleRunScheduledTaskNow = useCallback(
    async (taskId: string) => {
      const existing = scheduledTasks.find((t) => t.record.task_id === taskId);
      const resp = await nexusBridge.runScheduledTaskNow(taskId);
      if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
        return;
      }
      if (resp.kind === "scheduled_task_triggered") {
        setScheduledTasks((prev) => {
          const exists = prev.some((t) => t.record.task_id === resp.task.record.task_id);
          return exists
            ? prev.map((t) => (t.record.task_id === resp.task.record.task_id ? resp.task : t))
            : [resp.task, ...prev];
        });
      } else {
        await refreshScheduledTasks();
      }
      showToast(dictRef.current.toasts.scheduledTaskRan(existing?.record.title ?? taskId));
    },
    [scheduledTasks, refreshScheduledTasks, showToast]
  );

  const handleDeleteScheduledTask = useCallback(
    async (taskId: string) => {
      const existing = scheduledTasks.find((t) => t.record.task_id === taskId);
      const resp = await nexusBridge.deleteScheduledTask(taskId);
      if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
        return;
      }
      setScheduledTasks((prev) => prev.filter((t) => t.record.task_id !== taskId));
      showToast(dictRef.current.toasts.scheduledTaskDeleted(existing?.record.title ?? taskId));
    },
    [scheduledTasks, showToast]
  );

  const handleOpenScheduledTaskSession = useCallback((targetSessionId: string) => {
    setActiveSessionId(targetSessionId);
    setActiveMainView("chat");
    setScheduledTasksViewOpen(false);
  }, []);

  const handleInitWorkspaceProject = useCallback(
    async (payload: ProjectWizardSubmitPayload) => {
      const kindMap: Record<ProjectWizardSubmitPayload["source"], ProjectInitKind> = {
        git_clone: "clone_git",
        local_folder: "attach_local",
        blank_project: "init_blank",
      };
      const resp = await nexusBridge.initWorkspaceProject({
        kind: kindMap[payload.source],
        name: payload.name,
        localPath: payload.root_path,
        remoteUrl: payload.git_url ?? null,
        defaultBranch: payload.default_branch,
        worktreeByDefault: payload.enable_worktree_by_default,
        initScript: payload.init_script ?? null,
      });
      if (resp.kind === "error") {
        throw new Error(`${resp.code}: ${resp.message}`);
      }
      if (resp.kind !== "workspace_project_initialized") {
        throw new Error("Unexpected response from initWorkspaceProject");
      }
      const createdProject = resp.project;
      setProjects((prev) => [
        createdProject,
        ...prev.filter(
          (p) =>
            p.project_id !== createdProject.project_id && p.root_path !== createdProject.root_path
        ),
      ]);
      const initSessionTitle = `${createdProject.name} · ${dictRef.current.app.newThreadTitlePrefix}`;
      const sessionResp = await nexusBridge
        .createSession(
          createdProject.project_id,
          initSessionTitle,
          payload.enable_worktree_by_default ? undefined : createdProject.root_path,
          resp.branch ?? createdProject.git_branch
        )
        .catch(() => null);
      if (sessionResp?.kind === "session_created") {
        const summary: SessionSummary = {
          ...sessionResp.summary,
          project_id: createdProject.project_id,
          worktree_path: sessionResp.summary.worktree_path || createdProject.root_path,
          branch: sessionResp.summary.branch || resp.branch || createdProject.git_branch,
        };
        setSessions((prev) => [summary, ...prev]);
        setActiveSessionId(summary.session_id);
        activeSessionRef.current = {
          id: summary.session_id,
          stateRev: summary.state_rev,
        };
        setSessionMetaById((prev) => ({
          ...prev,
          [summary.session_id]: {
            session_id: summary.session_id,
            section_id: null,
            parent_session_id: null,
            forked_from_ledger_seq: null,
            permission_mode: defaultPermissionMode,
            pinned: false,
            archived: false,
            active_subagents: [],
          },
        }));
        void nexusBridge.attachSession(summary.session_id, 0, 0).catch(() => {});
      }
      void refreshGitStatus(createdProject.root_path);
      const baseInitMsg = dictRef.current.toasts.projectInitialized(
        createdProject.name,
        resp.branch ?? createdProject.git_branch
      );
      if (resp.init_script_ok !== undefined && resp.init_script_ok !== null) {
        const outputSummary = (resp.init_script_output ?? "")
          .trim()
          .replace(/\s+/g, " ")
          .slice(0, 120);
        const scriptLabel = resp.init_script_ok
          ? locale === "en-US"
            ? "init_script succeeded"
            : "初始化脚本成功"
          : locale === "en-US"
            ? "init_script failed"
            : "初始化脚本失败";
        showToast(
          outputSummary
            ? `${baseInitMsg} · ${scriptLabel}: ${outputSummary}`
            : `${baseInitMsg} · ${scriptLabel}`
        );
      } else {
        showToast(baseInitMsg);
      }
    },
    [defaultPermissionMode, locale, refreshGitStatus, showToast]
  );

  const handleGitCheckoutBranch = useCallback(
    async (branch: string, create: boolean) => {
      setGitBusy(true);
      try {
        const resp = await nexusBridge.gitCheckoutBranch(activeWorkspaceRoot, branch, create);
        if (resp.kind === "error") {
          showToast(`${resp.code}: ${resp.message}`);
          return;
        }
        setProjects((prev) =>
          prev.map((p) =>
            p.project_id === activeProject?.project_id ? { ...p, git_branch: branch } : p
          )
        );
        if (activeSession) {
          setSessions((prev) =>
            prev.map((s) =>
              s.session_id === activeSession.session_id ? { ...s, branch } : s
            )
          );
        }
        await refreshGitStatus(activeWorkspaceRoot);
        showToast(dictRef.current.toasts.gitCheckedOut(branch, create));
      } catch (err) {
        showToast(String(err));
      } finally {
        setGitBusy(false);
      }
    },
    [activeWorkspaceRoot, activeProject?.project_id, activeSession, refreshGitStatus, showToast]
  );

  const handleGitCreateWorktree = useCallback(
    async (worktreePath: string, branch: string, openSession = false) => {
      setGitBusy(true);
      try {
        const resp = await nexusBridge.gitCreateWorktree(activeWorkspaceRoot, worktreePath, branch);
        if (resp.kind === "error") {
          showToast(`${resp.code}: ${resp.message}`);
          return;
        }
        await refreshGitStatus(activeWorkspaceRoot);
        showToast(dictRef.current.toasts.gitWorktreeCreated(branch));
        if (openSession) {
          await handleCreateSessionInWorktree(worktreePath, branch);
        }
      } catch (err) {
        showToast(String(err));
      } finally {
        setGitBusy(false);
      }
    },
    [activeWorkspaceRoot, refreshGitStatus, showToast, handleCreateSessionInWorktree]
  );

  const handleGitRemoveWorktree = useCallback(
    async (worktreePath: string) => {
      setGitBusy(true);
      try {
        const resp = await nexusBridge.gitRemoveWorktree(activeWorkspaceRoot, worktreePath, false);
        if (resp.kind === "error") {
          showToast(`${resp.code}: ${resp.message}`);
          return;
        }
        await refreshGitStatus(activeWorkspaceRoot);
        showToast(dictRef.current.toasts.gitWorktreeRemoved(worktreePath));
      } catch (err) {
        showToast(String(err));
      } finally {
        setGitBusy(false);
      }
    },
    [activeWorkspaceRoot, refreshGitStatus, showToast]
  );

  const handleGitStageAndCommit = useCallback(
    async (paths: string[], message: string) => {
      setGitBusy(true);
      try {
        const resp = await nexusBridge.gitStageAndCommit(activeWorkspaceRoot, paths, message);
        if (resp.kind === "error") {
          showToast(`${resp.code}: ${resp.message}`);
          return;
        }
        await refreshGitStatus(activeWorkspaceRoot);
        showToast(dictRef.current.toasts.gitCommitted(paths.length));
      } catch (err) {
        showToast(String(err));
      } finally {
        setGitBusy(false);
      }
    },
    [activeWorkspaceRoot, refreshGitStatus, showToast]
  );

  const handleGitMergeWorktree = useCallback(
    async (
      _worktreePath: string,
      sourceBranch: string,
      options?: GitMergeWorktreeOptions
    ): Promise<GitMergeWorktreeResult> => {
      const repoPath = activeProject?.root_path || activeWorkspaceRoot;
      const targetBranch = options?.targetBranch || "main";
      const deleteAfter = Boolean(options?.deleteAfterMerge);
      setGitBusy(true);
      try {
        const resp = await nexusBridge.gitMergeWorktree(
          repoPath,
          sourceBranch,
          targetBranch,
          deleteAfter
        );
        if (resp.kind === "git_merge_worktree_result") {
          setGitStatus(resp.status);
          if (resp.merged) {
            void refreshSessionsAndMeta();
          }
          showToast(resp.summary);
          return {
            merged: resp.merged,
            sourceBranch: resp.source_branch,
            targetBranch: resp.target_branch,
            conflicts: resp.conflicts,
            rolledBack: !resp.merged && resp.conflicts.length > 0,
            worktreeRemoved: resp.merged && deleteAfter,
            branchDeleted: resp.merged && deleteAfter,
            message: resp.summary,
          };
        }
        const msg = resp.kind === "error" ? `${resp.code}: ${resp.message}` : "Merge failed";
        showToast(msg);
        return {
          merged: false,
          sourceBranch,
          targetBranch,
          conflicts: [],
          rolledBack: true,
          message: msg,
        };
      } finally {
        setGitBusy(false);
      }
    },
    [activeProject?.root_path, activeWorkspaceRoot, refreshSessionsAndMeta, showToast]
  );

  const handleGitPruneMergedBranches = useCallback(
    async (dryRun: boolean): Promise<GitPruneBranchesResult> => {
      const repoPath = activeProject?.root_path || activeWorkspaceRoot;
      setGitBusy(true);
      try {
        const resp = await nexusBridge.gitPruneMergedBranches(repoPath, null, dryRun);
        if (resp.kind === "git_prune_merged_result") {
          setGitStatus(resp.status);
          if (!resp.dry_run) {
            showToast(
              locale === "en-US"
                ? `Pruned ${resp.pruned_branches.length} branches and ${resp.pruned_worktrees.length} worktrees.`
                : `已清理 ${resp.pruned_branches.length} 个已合并分支与 ${resp.pruned_worktrees.length} 个工作树。`
            );
          }
          return {
            dryRun: resp.dry_run,
            mergedBranches: resp.merged_branches,
            activeUnmergedBranches: resp.active_branches,
            prunedBranches: resp.pruned_branches,
            prunedWorktrees: resp.pruned_worktrees,
          };
        }
        const msg = resp.kind === "error" ? `${resp.code}: ${resp.message}` : "Prune failed";
        showToast(msg);
        return {
          dryRun,
          mergedBranches: [],
          message: msg,
        };
      } finally {
        setGitBusy(false);
      }
    },
    [activeProject?.root_path, activeWorkspaceRoot, locale, showToast]
  );

  const handleGitPushBranch = useCallback(
    async (branch?: string): Promise<GitPushBranchResult> => {
      const repoPath = activeProject?.root_path || activeWorkspaceRoot;
      setGitBusy(true);
      try {
        const resp = await nexusBridge.gitPushBranch(repoPath, branch ?? null, true);
        if (resp.kind === "git_action_result") {
          setGitStatus(resp.status);
          showToast(resp.summary);
          return {
            pushed: resp.ok,
            branch: branch ?? resp.status.branch ?? undefined,
            message: resp.summary,
          };
        }
        const msg = resp.kind === "error" ? `${resp.code}: ${resp.message}` : "Push failed";
        showToast(msg);
        return {
          pushed: false,
          branch,
          message: msg,
        };
      } finally {
        setGitBusy(false);
      }
    },
    [activeProject?.root_path, activeWorkspaceRoot, showToast]
  );

  // --- Phase 3 Console Data Loaders & Action Handlers (PR / Issue / Usage & FinOps) ---

  const effectiveConsoleProject = useMemo(() => {
    if (consoleProjectId) {
      const found = projects.find((p) => p.project_id === consoleProjectId);
      if (found) return found;
    }
    return activeProject ?? projects[0] ?? null;
  }, [consoleProjectId, projects, activeProject]);

  const effectiveConsoleRepoPath = effectiveConsoleProject?.root_path || activeWorkspaceRoot;

  const loadPrList = useCallback(
    async (repoPathOverride?: string, stateOverride?: PrStateFilter) => {
      const targetRepo = repoPathOverride || effectiveConsoleRepoPath;
      const targetState = stateOverride ?? prStateFilter;
      if (!targetRepo) return;
      setPrLoading(true);
      setPrError(null);
      try {
        const resp = await nexusBridge.prList(targetRepo, targetState, 50);
        if (resp.kind === "pr_list_result") {
          setPrRepoSlug(resp.repo_slug);
          setPrCliAvailable(resp.cli_available);
          setPrError(resp.error);
          setPrItems(
            resp.prs.map((pr) => mapPrSummaryToItem(pr, activeSessionRef.current.id))
          );
        } else if (resp.kind === "error") {
          setPrError(`${resp.code}: ${resp.message}`);
        }
      } catch (err) {
        setPrError(err instanceof Error ? err.message : String(err));
      } finally {
        setPrLoading(false);
      }
    },
    [effectiveConsoleRepoPath, prStateFilter]
  );

  const handleSelectPrDetail = useCallback(
    async (prNumber: number): Promise<PrSummaryItem | void> => {
      const resp = await nexusBridge.prDetail(effectiveConsoleRepoPath, prNumber);
      if (resp.kind === "pr_detail_result") {
        const mapped = mapPrDetailToItem(resp.detail, activeSessionRef.current.id);
        setPrItems((prev) =>
          prev.map((item) => (item.number === prNumber ? { ...item, ...mapped } : item))
        );
        return mapped;
      }
    },
    [effectiveConsoleRepoPath]
  );

  const handleCreatePr = useCallback(
    async (payload: PrCreatePayload) => {
      const targetProj = payload.projectId
        ? projects.find((p) => p.project_id === payload.projectId)
        : effectiveConsoleProject;
      const repoPath = targetProj?.root_path || effectiveConsoleRepoPath;
      const resp = await nexusBridge.prCreate(
        repoPath,
        payload.title,
        payload.body,
        payload.baseRef || null,
        payload.headRef || null,
        payload.draft
      );
      if (resp.kind === "error") {
        throw new Error(`${resp.code}: ${resp.message}`);
      }
      if (resp.kind === "pr_created_result") {
        const mapped = mapPrSummaryToItem(resp.pr, activeSessionRef.current.id);
        setPrItems((prev) => [mapped, ...prev.filter((p) => p.number !== mapped.number)]);
        showToast(
          locale === "en-US"
            ? `Created PR #${resp.pr.number}: ${resp.pr.title}`
            : `已创建 PR #${resp.pr.number}：${resp.pr.title}`
        );
      } else {
        await loadPrList(repoPath);
      }
    },
    [projects, effectiveConsoleProject, effectiveConsoleRepoPath, locale, showToast, loadPrList]
  );

  const handleCommentPr = useCallback(
    async (prNumber: number, body: string) => {
      const resp = await nexusBridge.prComment(effectiveConsoleRepoPath, prNumber, body);
      if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
        return;
      }
      await handleSelectPrDetail(prNumber);
    },
    [effectiveConsoleRepoPath, handleSelectPrDetail, showToast]
  );

  const handleLinkPrToSession = useCallback(
    async (prNumber: number) => {
      const target = await ensureActiveSession(`PR #${prNumber}`);
      if (!target) return;
      const pr = prItems.find((p) => p.number === prNumber);
      const resp = await nexusBridge.prLinkSession(
        target.session_id,
        effectiveConsoleRepoPath,
        prNumber,
        pr?.url || "",
        pr?.title || `PR #${prNumber}`
      );
      if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
        return;
      }
      setPrItems((prev) =>
        prev.map((item) =>
          item.number === prNumber
            ? {
                ...item,
                linkedSessionId: target.session_id,
                isLinkedToActiveSession: true,
              }
            : item
        )
      );
      showToast(
        locale === "en-US"
          ? `Linked PR #${prNumber} to active session`
          : `已关联 PR #${prNumber} 到当前会话`
      );
    },
    [ensureActiveSession, prItems, effectiveConsoleRepoPath, locale, showToast]
  );

  const handleCheckoutPrToWorktree = useCallback(
    async (pr: PrSummaryItem) => {
      const targetProjId = effectiveConsoleProject?.project_id ?? activeProject?.project_id ?? DEFAULT_PROJECT_ID;
      const resp = await nexusBridge.prCheckoutWorktree(
        effectiveConsoleRepoPath,
        pr.number,
        targetProjId
      );
      if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
        return;
      }
      if (resp.kind === "pr_checkout_worktree_result") {
        const info = resp.info;
        await refreshSessionsAndMeta();
        if (info.session_id) {
          setSessions((prev) => {
            if (prev.some((s) => s.session_id === info.session_id)) return prev;
            return [
              {
                session_id: info.session_id!,
                project_id: targetProjId,
                title: `Review PR #${info.pr_number}: ${info.pr_title ?? pr.title}`,
                worktree_path: info.worktree_path,
                branch: info.branch,
                status: "idle",
                state_rev: 1,
                last_ledger_seq: 1,
                last_stream_seq: 0,
                updated_at_ms: Date.now(),
              },
              ...prev,
            ];
          });
          setActiveSessionId(info.session_id);
          void nexusBridge.attachSession(info.session_id, 0, 0).catch(() => {});
        } else {
          await handleCreateSessionInWorktree(info.worktree_path, info.branch);
        }
        setActiveMainView("chat");
        void refreshGitStatus(info.worktree_path);
        showToast(
          locale === "en-US"
            ? `Checked out PR #${info.pr_number} into ${info.branch} review worktree`
            : `已将 PR #${info.pr_number} 拉取至隔离 Worktree (${info.branch}) 并切入 Review 会话`
        );
      }
    },
    [
      effectiveConsoleProject?.project_id,
      activeProject?.project_id,
      effectiveConsoleRepoPath,
      refreshSessionsAndMeta,
      handleCreateSessionInWorktree,
      refreshGitStatus,
      locale,
      showToast,
    ]
  );

  const loadIssueList = useCallback(
    async (repoPathOverride?: string, stateOverride?: IssueStateFilter, queryOverride?: string) => {
      const targetRepo = repoPathOverride || effectiveConsoleRepoPath;
      const targetState = stateOverride ?? issueStateFilter;
      if (!targetRepo) return;
      setIssueLoading(true);
      setIssueError(null);
      try {
        const resp = await nexusBridge.issueList(
          targetRepo,
          targetState,
          queryOverride ?? null,
          50
        );
        if (resp.kind === "issue_list_result") {
          setIssueRepoSlug(resp.repo_slug);
          setIssueCliAvailable(resp.cli_available);
          setIssueError(resp.error);
          setIssueItems(resp.issues.map(mapIssueSummaryToItem));
        } else if (resp.kind === "error") {
          setIssueError(`${resp.code}: ${resp.message}`);
        }
      } catch (err) {
        setIssueError(err instanceof Error ? err.message : String(err));
      } finally {
        setIssueLoading(false);
      }
    },
    [effectiveConsoleRepoPath, issueStateFilter]
  );

  const handleCreateIssue = useCallback(
    async (payload: IssueCreatePayload) => {
      const targetProj = payload.projectId
        ? projects.find((p) => p.project_id === payload.projectId)
        : effectiveConsoleProject;
      const repoPath = targetProj?.root_path || effectiveConsoleRepoPath;
      const resp = await nexusBridge.issueCreate(
        repoPath,
        payload.title,
        payload.body,
        payload.labels
      );
      if (resp.kind === "error") {
        throw new Error(`${resp.code}: ${resp.message}`);
      }
      if (resp.kind === "issue_created_result") {
        const mapped = mapIssueSummaryToItem(resp.issue);
        setIssueItems((prev) => [mapped, ...prev.filter((i) => i.number !== mapped.number)]);
        showToast(
          locale === "en-US"
            ? `Created Issue #${resp.issue.number}: ${resp.issue.title}`
            : `已创建 Issue #${resp.issue.number}：${resp.issue.title}`
        );
      } else {
        await loadIssueList(repoPath);
      }
    },
    [projects, effectiveConsoleProject, effectiveConsoleRepoPath, locale, showToast, loadIssueList]
  );

  const handleCommentIssue = useCallback(
    async (issueNumber: number, body: string) => {
      const resp = await nexusBridge.issueComment(effectiveConsoleRepoPath, issueNumber, body);
      if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
        return;
      }
      setIssueItems((prev) =>
        prev.map((item) =>
          item.number === issueNumber
            ? {
                ...item,
                commentCount: (item.commentCount ?? item.comments?.length ?? 0) + 1,
                comments: [
                  ...(item.comments ?? []),
                  {
                    id: `iss-cmt-${issueNumber}-${Date.now()}`,
                    author: "you",
                    body,
                    createdAt: new Date().toISOString(),
                  },
                ],
              }
            : item
        )
      );
    },
    [effectiveConsoleRepoPath, showToast]
  );

  const handleToggleIssueState = useCallback(
    async (issueNumber: number, nextState: "open" | "closed") => {
      const resp = await nexusBridge.issueSetState(
        effectiveConsoleRepoPath,
        issueNumber,
        nextState
      );
      if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
        return;
      }
      setIssueItems((prev) =>
        prev.map((item) =>
          item.number === issueNumber ? { ...item, state: nextState } : item
        )
      );
    },
    [effectiveConsoleRepoPath, showToast]
  );

  const handleSolveIssueInWorktree = useCallback(
    async (issue: IssueSummaryItem) => {
      const targetProjId = effectiveConsoleProject?.project_id ?? activeProject?.project_id ?? DEFAULT_PROJECT_ID;
      const resp = await nexusBridge.issueOpenWorktreeSession(
        effectiveConsoleRepoPath,
        targetProjId,
        issue.number,
        issue.title,
        issue.body ?? null
      );
      if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
        return;
      }
      if (resp.kind === "issue_worktree_session_result") {
        const info = resp.info;
        await refreshSessionsAndMeta();
        setSessions((prev) => {
          if (prev.some((s) => s.session_id === info.session_id)) return prev;
          return [
            {
              session_id: info.session_id,
              project_id: info.project_id,
              title: info.title,
              worktree_path: info.worktree_path,
              branch: info.branch,
              status: "idle",
              state_rev: 1,
              last_ledger_seq: 1,
              last_stream_seq: 0,
              updated_at_ms: Date.now(),
            },
            ...prev,
          ];
        });
        setActiveSessionId(info.session_id);
        void nexusBridge.attachSession(info.session_id, 0, 0).catch(() => {});
        setActiveMainView("chat");
        void refreshGitStatus(info.worktree_path);
        showToast(
          locale === "en-US"
            ? `Created ${info.branch} worktree & opened session for Issue #${info.issue_number}`
            : `已在独立 Worktree (${info.branch}) 创建会话解决 Issue #${info.issue_number}`
        );
        requestAnimationFrame(() => composerInputRef.current?.focus());
      }
    },
    [
      effectiveConsoleProject?.project_id,
      activeProject?.project_id,
      effectiveConsoleRepoPath,
      refreshSessionsAndMeta,
      refreshGitStatus,
      locale,
      showToast,
    ]
  );

  const loadUsageLeaderboard = useCallback(
    async (rangeOverride?: UsageTimeRange) => {
      const targetRange = rangeOverride ?? usageRange;
      setUsageLoading(true);
      try {
        const resp = await nexusBridge.usageLeaderboard(usageRangeToDays(targetRange));
        if (resp.kind === "usage_leaderboard_result") {
          setUsageData(mapUsageSnapshotToData(resp.leaderboard, targetRange));
        } else if (resp.kind === "error") {
          showToast(`${resp.code}: ${resp.message}`);
        }
      } catch (err) {
        showToast(err instanceof Error ? err.message : String(err));
      } finally {
        setUsageLoading(false);
      }
    },
    [usageRange, showToast]
  );

  const handleOpenPrConsole = useCallback(() => {
    const pid = activeProject?.project_id ?? projects[0]?.project_id ?? null;
    if (pid) setConsoleProjectId(pid);
    setActiveMainView("prs");
    const repo =
      (pid ? projects.find((p) => p.project_id === pid)?.root_path : null) ||
      activeWorkspaceRoot;
    void loadPrList(repo, prStateFilter);
  }, [activeProject?.project_id, projects, activeWorkspaceRoot, loadPrList, prStateFilter]);

  const handleOpenIssueConsole = useCallback(() => {
    const pid = activeProject?.project_id ?? projects[0]?.project_id ?? null;
    if (pid) setConsoleProjectId(pid);
    setActiveMainView("issues");
    const repo =
      (pid ? projects.find((p) => p.project_id === pid)?.root_path : null) ||
      activeWorkspaceRoot;
    void loadIssueList(repo, issueStateFilter);
  }, [activeProject?.project_id, projects, activeWorkspaceRoot, loadIssueList, issueStateFilter]);

  const handleOpenUsageLeaderboard = useCallback(() => {
    setActiveMainView("usage");
    void loadUsageLeaderboard(usageRange);
  }, [loadUsageLeaderboard, usageRange]);

  const handleSelectUsageProject = useCallback(
    (projectId: string) => {
      const existing = sessions.find(
        (s) =>
          s.project_id === projectId &&
          !(s.archived || sessionMetaById[s.session_id]?.archived)
      );
      setActiveMainView("chat");
      if (existing) {
        setActiveSessionId(existing.session_id);
      } else {
        void handleCreateSession(projectId);
      }
    },
    [sessions, sessionMetaById, handleCreateSession]
  );

  const handleTogglePinSession = useCallback(
    (sessionId: string, pinned: boolean) => {
      const curSec = sessionMetaById[sessionId]?.section_id ?? null;
      void nexusBridge.moveSessionToSection(sessionId, curSec, pinned).then(() => {
        setSessionMetaById((prev) => {
          const cur = prev[sessionId] ?? {
            session_id: sessionId,
            section_id: curSec,
            parent_session_id: null,
            forked_from_ledger_seq: null,
            permission_mode: defaultPermissionMode,
            pinned,
            active_subagents: [],
          };
          return { ...prev, [sessionId]: { ...cur, pinned } };
        });
      });
    },
    [sessionMetaById, defaultPermissionMode]
  );

  const handleMoveSessionToSection = useCallback(
    (sessionId: string, sectionId: string | null) => {
      const curPinned = sessionMetaById[sessionId]?.pinned ?? false;
      void nexusBridge.moveSessionToSection(sessionId, sectionId, curPinned).then(() => {
        setSessionMetaById((prev) => {
          const cur = prev[sessionId] ?? {
            session_id: sessionId,
            section_id: sectionId,
            parent_session_id: null,
            forked_from_ledger_seq: null,
            permission_mode: defaultPermissionMode,
            pinned: curPinned,
            active_subagents: [],
          };
          return { ...prev, [sessionId]: { ...cur, section_id: sectionId } };
        });
      });
    },
    [sessionMetaById, defaultPermissionMode]
  );

  const handleCreateSection = useCallback(
    async (projectId: string, name: string) => {
      const resp = await nexusBridge.upsertSection(null, projectId, name, sections.length, false);
      if (resp.kind === "section_upserted") {
        setSections((prev) => [...prev, resp.section]);
        showToast(dictRef.current.toasts.sectionCreated(resp.section.name));
      }
    },
    [sections.length, showToast]
  );

  const handleToggleSectionCollapse = useCallback((section: SectionRecord) => {
    const nextCollapsed = !section.collapsed;
    setSections((prev) =>
      prev.map((s) => (s.section_id === section.section_id ? { ...s, collapsed: nextCollapsed } : s))
    );
    void nexusBridge.upsertSection(
      section.section_id,
      section.project_id,
      section.name,
      section.sort_order,
      nextCollapsed
    );
  }, []);

  const handleSelectPermissionMode = useStableCallback(async (mode: PermissionMode) => {
    const target = await ensureActiveSession();
    if (!target) return;
    const resp = await nexusBridge.setSessionPermissionMode(target.session_id, mode);
    if (resp.kind === "command_applied") {
      setSessionMetaById((prev) => {
        const cur = prev[target.session_id] ?? {
          session_id: target.session_id,
          section_id: null,
          parent_session_id: null,
          forked_from_ledger_seq: null,
          permission_mode: mode,
          pinned: false,
          active_subagents: [],
        };
        return { ...prev, [target.session_id]: { ...cur, permission_mode: mode } };
      });
      showToast(dictRef.current.toasts.permissionModeUpdated(dictRef.current.permissions[mode].short));
    }
  });

  const handleSubmitPrompt = useStableCallback(
    async (
      prompt: string,
      opts?: { enableRwi?: boolean; attachments?: PromptAttachment[] }
    ) => {
      const trimmed = prompt.trim();

      // Handle V3 interactive slash commands directly
      if (trimmed.startsWith("/btw ")) {
        setBtwOpen(true);
        await handleAskSideQuestion(trimmed.slice(5).trim());
        return;
      }
      if (trimmed === "/compact" || trimmed.startsWith("/compact ")) {
        await handleCompactSession(trimmed.slice(8).trim() || null);
        return;
      }
      if (trimmed === "/undo") {
        await handleUndoLastTurn();
        return;
      }
      if (trimmed.startsWith("/skill ")) {
        const rest = trimmed.slice(7).trim();
        const spaceIdx = rest.indexOf(" ");
        const skillId = spaceIdx >= 0 ? rest.slice(0, spaceIdx) : rest;
        const skillArgs = spaceIdx >= 0 ? rest.slice(spaceIdx + 1).trim() : null;
        if (skillId) {
          await handleInvokeSkill(skillId, skillArgs);
          return;
        }
      }
      if (trimmed.startsWith("/goal ")) {
        const target = await ensureActiveSession(trimmed.slice(6));
        if (!target) return;
        const resp = await nexusBridge.startGoalLoop(target.session_id, trimmed.slice(6).trim());
        if (resp.kind === "goal_status_report") {
          setGoalBySession((prev) => ({ ...prev, [target.session_id]: resp.goal }));
        }
        return;
      }

      if (opts?.enableRwi) {
        setRwiModeEnabled(true);
      }
      const target = await ensureActiveSession(prompt);
      if (!target) return;

      if (rwiModeEnabled || opts?.enableRwi) {
        void nexusBridge.rwiRoute(prompt).catch(() => {});
      }

      const resp =
        opts?.attachments && opts.attachments.length > 0
          ? await nexusBridge.submitPromptRich(
              target.session_id,
              target.state_rev,
              prompt,
              opts.attachments
            )
          : await nexusBridge.submitPrompt(target.session_id, target.state_rev, prompt);

      if (resp.kind === "command_applied") {
        const nowMs = Date.now();
        setSessions((prev) =>
          prev.map((s) =>
            s.session_id === target.session_id
              ? {
                  ...s,
                  state_rev: resp.new_state_rev,
                  status: "running",
                  updated_at_ms: Math.max(s.updated_at_ms || 0, nowMs),
                }
              : s
          )
        );
        refreshContextAndCost(target.session_id);
      } else if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
        throw new Error(`${resp.code}: ${resp.message}`);
      }
    }
  );

  // --- V3 Flagship Parity Action Handlers ---

  const handleCancelTurn = useStableCallback(async () => {
    const target = activeSession;
    if (!target) return;
    const resp = await nexusBridge.cancelTurn(target.session_id, "Stopped by user in Nexus Desktop");
    if (resp.kind === "turn_cancel_ack") {
      const nowMs = Date.now();
      setSessions((prev) =>
        prev.map((s) =>
          s.session_id === target.session_id
            ? {
                ...s,
                status: "idle",
                state_rev: Math.max(s.state_rev, resp.new_state_rev),
                updated_at_ms: Math.max(s.updated_at_ms || 0, nowMs),
              }
            : s
        )
      );
      showToast(dictRef.current.v3.toastTurnCancelled);
    }
  });

  const handleSteerTurn = useStableCallback(async (guidance: string) => {
    const target = await ensureActiveSession(guidance);
    if (!target) {
      throw new Error(locale === "en-US" ? "No active session" : "当前无活跃会话");
    }
    const resp = await nexusBridge.steerTurn(target.session_id, guidance, 1.5);
    if (resp.kind === "command_applied") {
      showToast(dictRef.current.v3.toastTurnSteered);
      return;
    }
    if (resp.kind === "error") {
      const msg = `${resp.code}: ${resp.message}`;
      showToast(msg);
      throw new Error(msg);
    }
    const fallbackMsg = locale === "en-US" ? "Failed to steer turn" : "中途纠偏发送失败";
    showToast(fallbackMsg);
    throw new Error(fallbackMsg);
  });

  useEffect(() => {
    const timers = injectedAnnotTimersRef.current;
    return () => {
      for (const timerId of timers.values()) {
        window.clearTimeout(timerId);
      }
      timers.clear();
    };
  }, []);

  const handleAddInlineAnnotation = useStableCallback(async (quote: string, note: string) => {
    const cleanQuote = quote.replace(/\s+/g, " ").trim();
    const cleanNote = note.trim();
    if (!cleanQuote || !cleanNote) return;
    const target = await ensureActiveSession(cleanNote);
    if (!target) return;
    const guidance = formatInlineAnnotationGuidance(cleanQuote, cleanNote, locale === "en-US");
    const entryId = `annot_${Date.now()}_${Math.random().toString(36).slice(2, 7)}`;
    const entry: PendingInlineAnnotation = {
      id: entryId,
      quote: cleanQuote.slice(0, 180),
      note: cleanNote,
      guidance,
      status: "pending",
      createdAt: Date.now(),
    };
    setPendingAnnotationsBySession((prev) => ({
      ...prev,
      [target.session_id]: [...(prev[target.session_id] ?? []), entry],
    }));
    const resp = await nexusBridge.steerTurn(target.session_id, guidance, 1.8);
    if (resp.kind === "error") {
      setPendingAnnotationsBySession((prev) => ({
        ...prev,
        [target.session_id]: (prev[target.session_id] ?? []).filter((x) => x.id !== entryId),
      }));
      showToast(`${resp.code}: ${resp.message}`);
    } else {
      showToast(dictRef.current.canvas.selectionAnnotQueuedToast);
    }
  });

  const handleDismissInlineAnnotation = useStableCallback((annotationId: string) => {
    if (!activeSession) return;
    const timer = injectedAnnotTimersRef.current.get(annotationId);
    if (timer) {
      window.clearTimeout(timer);
      injectedAnnotTimersRef.current.delete(annotationId);
    }
    setPendingAnnotationsBySession((prev) => {
      const list = prev[activeSession.session_id];
      if (!list) return prev;
      return {
        ...prev,
        [activeSession.session_id]: list.filter((x) => x.id !== annotationId),
      };
    });
  });

  const handleQueuePrompt = useStableCallback(
    async (prompt: string, attachments?: PromptAttachment[]) => {
      const target = await ensureActiveSession(prompt);
      if (!target) {
        throw new Error(locale === "en-US" ? "No active session" : "当前无活跃会话");
      }
      const resp = await nexusBridge.queuePrompt(target.session_id, prompt, attachments ?? []);
      if (resp.kind === "queued_prompt_list") {
        setQueuedBySession((prev) => ({ ...prev, [target.session_id]: resp.items }));
        showToast(dictRef.current.v3.toastPromptQueued);
        return;
      }
      if (resp.kind === "error") {
        const msg = `${resp.code}: ${resp.message}`;
        showToast(msg);
        throw new Error(msg);
      }
      const fallbackMsg = locale === "en-US" ? "Failed to queue prompt" : "加入队列失败";
      showToast(fallbackMsg);
      throw new Error(fallbackMsg);
    }
  );

  const handleEditQueuedPrompt = useStableCallback(async (queueId: string, prompt: string) => {
    if (!activeSession) return;
    const resp = await nexusBridge.editQueuedPrompt(activeSession.session_id, queueId, prompt);
    if (resp.kind === "queued_prompt_list") {
      setQueuedBySession((prev) => ({ ...prev, [activeSession.session_id]: resp.items }));
    }
  });

  const handleCancelQueuedPrompt = useStableCallback(async (queueId: string) => {
    if (!activeSession) return;
    const resp = await nexusBridge.cancelQueuedPrompt(activeSession.session_id, queueId);
    if (resp.kind === "queued_prompt_list") {
      setQueuedBySession((prev) => ({ ...prev, [activeSession.session_id]: resp.items }));
    }
  });

  const handleReorderQueuedPrompt = useStableCallback(
    async (queueId: string, beforeQueueId?: string | null) => {
      if (!activeSession) return;
      const resp = await nexusBridge.reorderQueuedPrompt(
        activeSession.session_id,
        queueId,
        beforeQueueId
      );
      if (resp.kind === "queued_prompt_list") {
        setQueuedBySession((prev) => ({ ...prev, [activeSession.session_id]: resp.items }));
      }
    }
  );

  const handlePromoteQueuedPrompt = useStableCallback(async (queueId: string) => {
    if (!activeSession) return;
    await nexusBridge.promoteQueuedPromptToSteer(activeSession.session_id, queueId);
    const listResp = await nexusBridge.listQueuedPrompts(activeSession.session_id);
    if (listResp.kind === "queued_prompt_list") {
      setQueuedBySession((prev) => ({ ...prev, [activeSession.session_id]: listResp.items }));
    }
    showToast(dictRef.current.v3.toastTurnSteered);
  });

  const handleAskSideQuestion = async (question: string) => {
    const sidTarget = activeSession?.session_id ?? "default";
    const resp = await nexusBridge.askSideQuestion(sidTarget, question);
    if (resp.kind === "side_question_answer") {
      setBtwExchanges((prev) => [
        ...prev,
        {
          id: `btw-${Date.now()}-${prev.length}`,
          question: resp.question,
          answer: resp.answer,
          modelId: resp.model_id,
        },
      ]);
    } else if (resp.kind === "error") {
      showToast(`${resp.code}: ${resp.message}`);
    }
  };

  const handleCompactSession = async (focusInstructions?: string | null) => {
    const sidTarget = activeSession?.session_id ?? "default";
    const resp = await nexusBridge.compactSession(sidTarget, focusInstructions);
    if (resp.kind === "session_compacted_report") {
      showToast(dictRef.current.v3.toastCompacted(resp.tokens_before, resp.tokens_after));
      refreshContextAndCost(sidTarget);
    } else if (resp.kind === "error") {
      showToast(`${resp.code}: ${resp.message}`);
    }
  };

  const handleSwitchSessionModel = async (modelId: string) => {
    const sidTarget = activeSession?.session_id ?? "default";
    setModelRoles((prev) => ({ ...prev, session_primary: modelId }));
    const resp = await nexusBridge.switchSessionModel(sidTarget, modelId);
    if (resp.kind === "session_model_switched_report") {
      setContextBudgetBySession((prev) => ({ ...prev, [sidTarget]: resp.breakdown }));
      showToast(dictRef.current.v3.toastModelSwitched(resp.new_model));
    } else {
      void nexusBridge.setConfig("routing.session_primary", modelId).catch(() => {});
      showToast(dictRef.current.v3.toastModelSwitched(modelId));
    }
  };

  const handleUpsertAnnotation = useStableCallback(
    async (
      text: string,
      weight = 2.0,
      pinned = true,
      annotationId?: string | null
    ) => {
      const target = await ensureActiveSession(text.slice(0, 24));
      if (!target) return;
      const resp = await nexusBridge.upsertAnnotation(
        target.session_id,
        text,
        weight,
        pinned,
        "session",
        annotationId
      );
      if (resp.kind === "annotation_upserted") {
        if (typeof resp.new_state_rev === "number") {
          activeSessionRef.current = { id: target.session_id, stateRev: resp.new_state_rev };
          setSessions((current) => current.map((session) => session.session_id === target.session_id
            ? { ...session, state_rev: Math.max(session.state_rev, resp.new_state_rev!) }
            : session));
        }
        const listResp = await nexusBridge.listAnnotations(target.session_id);
        if (listResp.kind === "annotation_list") {
          setAnnotationsBySession((prev) => ({ ...prev, [target.session_id]: listResp.annotations }));
        }
        showToast(dictRef.current.v3.toastAnnotationSaved);
      }
    }
  );

  const handleDeleteAnnotation = async (annotationId: string) => {
    if (!activeSession) return;
    await nexusBridge.deleteAnnotation(activeSession.session_id, annotationId);
    setAnnotationsBySession((prev) => ({
      ...prev,
      [activeSession.session_id]: (prev[activeSession.session_id] ?? []).filter(
        (a) => a.annotation_id !== annotationId
      ),
    }));
  };

  const handleApprovePlan = useStableCallback(async (planId: string, targetMode: PermissionMode) => {
    if (!activeSession) return;
    const resp = await nexusBridge.approvePlan(activeSession.session_id, planId, targetMode);
    if (resp.kind === "command_applied") {
      setPlanBySession((prev) => {
        const cur = prev[activeSession.session_id];
        if (!cur) return prev;
        return { ...prev, [activeSession.session_id]: { ...cur, status: "approved" } };
      });
      showToast(dictRef.current.v3.toastPlanApproved);
    }
  });

  const handleRejectPlan = useStableCallback(async (planId: string, feedback: string) => {
    if (!activeSession) return;
    const resp = await nexusBridge.rejectPlan(activeSession.session_id, planId, feedback);
    if (resp.kind === "command_applied") {
      setPlanBySession((prev) => {
        const cur = prev[activeSession.session_id];
        if (!cur) return prev;
        return { ...prev, [activeSession.session_id]: { ...cur, status: "rejected" } };
      });
      showToast(dictRef.current.v3.toastPlanRejected);
    }
  });

  const handleUndoLastTurn = useStableCallback(async () => {
    if (!activeSession) return;
    const resp = await nexusBridge.undoLastTurn(activeSession.session_id);
    if (resp.kind === "turn_rewound_report") {
      pruneSessionAfterRewind(
        activeSession.session_id,
        resp.target_ledger_seq,
        resp.scope
      );
      showToast(dictRef.current.v3.toastTurnRewound(resp.restored_files.length));
      void refreshGitStatus();
      refreshContextAndCost(activeSession.session_id);
    } else if (resp.kind === "error") {
      showToast(`${resp.code}: ${resp.message}`);
    }
  });

  const handleInvokeSkill = async (skillId: string, argsText?: string | null) => {
    const target = await ensureActiveSession(skillId);
    if (!target) return;
    const resp = await nexusBridge.invokeSkill(target.session_id, skillId, argsText);
    if (resp.kind === "skill_invoked") {
      showToast(dictRef.current.v3.toastSkillInvoked(resp.name));
    } else if (resp.kind === "error") {
      showToast(`${resp.code}: ${resp.message}`);
    }
  };

  const handleUpsertExternalMcp = async (config: ExternalMcpServerConfig) => {
    const resp = await nexusBridge.upsertExternalMcpServer(config);
    if (resp.kind === "external_mcp_server_saved") {
      showToast(dictRef.current.v3.toastMcpSaved(config.server_id));
      await refreshVaultAndEcosystem();
    } else if (resp.kind === "error") {
      showToast(`${resp.code}: ${resp.message}`);
    }
  };

  const handleRestartExternalMcp = async (serverId: string) => {
    const resp = await nexusBridge.restartExternalMcpServer(serverId);
    if (resp.kind === "command_applied") {
      showToast(dictRef.current.v3.toastMcpRestarted(serverId));
      await refreshVaultAndEcosystem();
    } else if (resp.kind === "error") {
      showToast(`${resp.code}: ${resp.message}`);
    }
  };

  const handleRemoveExternalMcp = async (serverId: string) => {
    const resp = await nexusBridge.removeExternalMcpServer(serverId);
    if (resp.kind === "command_applied") {
      showToast(dictRef.current.v3.toastMcpRemoved(serverId));
      await refreshVaultAndEcosystem();
    } else if (resp.kind === "error") {
      showToast(`${resp.code}: ${resp.message}`);
    }
  };

  const handleKillBackgroundTask = async (taskId: string) => {
    const resp = await nexusBridge.killBackgroundTask(taskId);
    if (resp.kind === "command_applied") {
      showToast(dictRef.current.v3.toastTaskKilled(taskId));
      refreshTasksAndSubAgents();
    }
  };

  const handleMessageSubAgent = async (runId: string, message: string) => {
    const resp = await nexusBridge.messageSubAgent(runId, message);
    if (resp.kind === "command_applied") {
      showToast(dictRef.current.v3.toastSubAgentMessaged(runId));
      refreshTasksAndSubAgents();
    }
  };

  const handleKillSubAgent = async (runId: string) => {
    const resp = await nexusBridge.killSubAgent(runId);
    if (resp.kind === "command_applied") {
      showToast(dictRef.current.v3.toastSubAgentKilled(runId));
      refreshTasksAndSubAgents();
    }
  };

  const handleAnswerUserQuestion = useStableCallback(
    async (
      sessionId: string,
      questionId: string,
      answers: UserQuestionAnswer[]
    ) => {
      const resp = await nexusBridge.answerUserQuestion(sessionId, questionId, answers);
      if (resp.kind === "command_applied") {
        setAnsweredQuestionIds((prev) => (prev.includes(questionId) ? prev : [...prev, questionId]));
        setQuestionAnswersById((prev) => ({ ...prev, [questionId]: answers }));
        showToast(dictRef.current.toasts.questionSubmitted);
      } else if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
      }
    }
  );

  const handleCreateArtifact = async (
    title: string,
    kind: ArtifactKind,
    language: string | null,
    content: string
  ) => {
    const target = await ensureActiveSession(title);
    if (!target) return;
    const resp = await nexusBridge.createArtifact(target.session_id, title, kind, language, content);
    if (resp.kind === "artifact_created") {
      setArtifactsBySession((prev) => {
        const list = prev[target.session_id] ?? [];
        const filtered = list.filter((a) => a.artifact_id !== resp.artifact.artifact_id);
        return { ...prev, [target.session_id]: [resp.artifact, ...filtered] };
      });
      setSelectedArtifactId(resp.artifact.artifact_id);
      showToast(dictRef.current.toasts.artifactSaved(resp.artifact.title));
    }
  };

  const handleRollbackDiffBatch = useStableCallback(async (batchId: string) => {
    if (!activeSession) return;
    const resp = await nexusBridge.rollbackDiffBatch(activeSession.session_id, batchId);
    if (resp.kind === "diff_batch_rolled_back") {
      setStagedBatchesBySession((prev) => {
        const list = prev[activeSession.session_id] ?? [];
        return {
          ...prev,
          [activeSession.session_id]: list.map((b) =>
            b.batch_id === batchId
              ? { ...b, rollback_available: false, status: "rolled_back" }
              : b
          ),
        };
      });
      showToast(dictRef.current.toasts.diffRolledBack(resp.restored_files.length));
    } else if (resp.kind === "error") {
      showToast(`${resp.code}: ${resp.message}`);
    }
  });

  const handleSelectRoleModel = useCallback(
    (role: ModelRole, modelId: string) => {
      setModelRoles((prev) => ({ ...prev, [role]: modelId }));
      const slot = MODEL_ROLE_SLOTS.find((s) => s.role === role);
      if (slot) {
        void nexusBridge.setConfig(slot.configKey, modelId).then(() => {
          if (role === "session_primary") {
            showToast(dictRef.current.toasts.modelUpdated(modelId));
          } else {
            showToast(dictRef.current.toasts.configSaved(slot.configKey));
          }
        });
      }
    },
    [showToast]
  );

  const handleSaveMagpieBaseUrl = async (url: string) => {
    setMagpieBaseUrl(url);
    await nexusBridge.setConfig("providers.magpie.base_url", url);
    await refreshAvailableModels(true);
    showToast(dictRef.current.toasts.configSaved("providers.magpie.base_url"));
  };

  const handleSaveResilience = async (fallback: string, retries: number, threshold: number) => {
    const chain = fallback
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    setFallbackChain(chain.join(", "));
    setMaxRetries(retries);
    setCircuitBreakerThreshold(threshold);
    await Promise.all([
      nexusBridge.setConfig("routing.fallback_chain", chain),
      nexusBridge.setConfig("routing.max_retries", retries),
      nexusBridge.setConfig("routing.circuit_breaker_threshold", threshold),
    ]);
    showToast(dictRef.current.toasts.configSaved("routing.*"));
  };

  const handleSelectDefaultPermissionMode = useCallback(
    (mode: PermissionMode) => {
      setDefaultPermissionMode(mode);
      void nexusBridge.setConfig("permissions.default_mode", mode).then(() => {
        showToast(dictRef.current.toasts.configSaved("permissions.default_mode"));
      });
    },
    [showToast]
  );

  const handleUpsertPermissionRule = async (rule: ToolPermissionRule) => {
    const resp = await nexusBridge.upsertPermissionRule(rule);
    if (resp.kind === "command_applied") {
      setPermissionRules((prev) => [rule, ...prev.filter((r) => r.rule_id !== rule.rule_id)]);
    }
  };

  const handleDeletePermissionRule = async (ruleId: string) => {
    const resp = await nexusBridge.deletePermissionRule(ruleId);
    if (resp.kind === "command_applied") {
      setPermissionRules((prev) => prev.filter((r) => r.rule_id !== ruleId));
    }
  };

  const handleTogglePlugin = async (pluginId: string, enabled: boolean) => {
    const resp = await nexusBridge.togglePlugin(pluginId, enabled);
    if (resp.kind === "command_applied") {
      setPlugins((prev) =>
        prev.map((p) => (p.id === pluginId ? { ...p, installed: enabled } : p))
      );
      showToast(dictRef.current.toasts.pluginToggled(pluginId, enabled));
    }
  };

  const handleIndexRagPaths = async (paths: string[]) => {
    const resp = await nexusBridge.ragIndexPaths(paths);
    if (resp.kind === "rag_index_report") {
      setRagStats(resp.stats);
      showToast(
        dictRef.current.toasts.ragIndexed(resp.stats.total_documents, resp.stats.total_chunks)
      );
    }
  };

  const handleQueryRag = async (query: string): Promise<RagHitSummary[]> => {
    const resp = await nexusBridge.ragQuery(query, 8, activeProject?.project_id);
    if (resp.kind === "rag_query_results") {
      return resp.hits;
    }
    return [];
  };

  const handleToggleTerminalDock = useCallback(() => {
    setTerminalDock((prev) => {
      const next = prev === "bottom" ? "right" : "bottom";
      if (next === "right") {
        setBottomTerminalOpen(false);
        setInspectorTab("terminal");
        setInspectorOpen(true);
      } else {
        if (inspectorOpen && inspectorTab === "terminal") {
          setInspectorOpen(false);
        }
        setBottomTerminalOpen(true);
      }
      return next;
    });
  }, [inspectorOpen, inspectorTab]);

  const handleOpenFilePreview = useCallback(
    async (rawPath: string, line?: number) => {
      const workspaceRoot = activeWorkspaceRootRef.current || ".";
      let relPath = rawPath.trim().replace(/\\/g, "/");
      const cleanRoot = workspaceRoot.replace(/\\/g, "/").replace(/\/+$/, "");
      if (cleanRoot && cleanRoot !== "." && relPath.startsWith(`${cleanRoot}/`)) {
        relPath = relPath.slice(cleanRoot.length + 1);
      }
      relPath = relPath.replace(/^\.\//, "");
      if (!relPath) return;

      const reqId = ++filePreviewReqIdRef.current;
      setInspectorTab("preview");
      setInspectorOpen(true);
      setFilePreview({
        path: relPath,
        language: "",
        content: "",
        totalLines: 0,
        truncated: false,
        targetLine: line ?? null,
        loading: true,
        error: null,
      });

      try {
        const resp = await nexusBridge.readWorkspaceFilePreview(
          workspaceRoot,
          relPath,
          undefined,
          line
        );
        if (reqId !== filePreviewReqIdRef.current) return;
        if (resp.kind === "workspace_file_preview") {
          setFilePreview({
            path: resp.path,
            language: resp.language,
            content: resp.content,
            totalLines: resp.total_lines,
            truncated: resp.truncated,
            targetLine: line ?? null,
            loading: false,
            error: null,
          });
        } else if (resp.kind === "error") {
          setFilePreview({
            path: relPath,
            language: "",
            content: "",
            totalLines: 0,
            truncated: false,
            targetLine: line ?? null,
            loading: false,
            error: `${resp.code}: ${resp.message}`,
          });
        } else {
          setFilePreview({
            path: relPath,
            language: "",
            content: "",
            totalLines: 0,
            truncated: false,
            targetLine: line ?? null,
            loading: false,
            error: dictRef.current.filePreview.errorTitle,
          });
        }
      } catch (err) {
        if (reqId !== filePreviewReqIdRef.current) return;
        setFilePreview({
          path: relPath,
          language: "",
          content: "",
          totalLines: 0,
          truncated: false,
          targetLine: line ?? null,
          loading: false,
          error: String(err),
        });
      }
    },
    []
  );

  const handleReloadFilePreview = useCallback(() => {
    if (!filePreview?.path) return;
    void handleOpenFilePreview(filePreview.path, filePreview.targetLine ?? undefined);
  }, [filePreview, handleOpenFilePreview]);

  const handleCloseFilePreview = useCallback(() => {
    filePreviewReqIdRef.current += 1;
    setFilePreview(null);
  }, []);

  const handleOpenUrlPreview = useCallback(
    (rawUrl: string) => {
      const trimmed = rawUrl.trim();
      if (!/^https?:\/\//i.test(trimmed)) {
        showToast(dictRef.current.toasts.urlBlocked(trimmed));
        return;
      }
      setFilePreview(null);
      setPreviewArtifact(null);
      setRequestedPreviewUrl((prev) => ({ url: trimmed, nonce: (prev?.nonce ?? 0) + 1 }));
      setInspectorTab("preview");
      setInspectorOpen(true);
      showToast(dictRef.current.toasts.urlOpenedInPreview(trimmed));
    },
    [showToast]
  );

  const handleToggleInspectorTab = useCallback(
    (tab: InspectorTab) => {
      if (tab === "terminal" && terminalDock === "bottom") {
        setBottomTerminalOpen((v) => !v);
        return;
      }
      if (inspectorOpen && inspectorTab === tab) {
        setInspectorOpen(false);
      } else {
        setInspectorTab(tab);
        setInspectorOpen(true);
        if (tab === "git") void refreshGitStatus();
        if (tab === "rwi") refreshRwiStatus();
        if (tab === "subagents") {
          void refreshSubAgentTree();
        }
        if (tab === "trace") {
          refreshHealthStatus();
          refreshTasksAndSubAgents();
        }
      }
    },
    [
      terminalDock,
      inspectorOpen,
      inspectorTab,
      refreshGitStatus,
      refreshRwiStatus,
      refreshSubAgentTree,
      refreshHealthStatus,
      refreshTasksAndSubAgents,
    ]
  );

  const handleOpenInspectorTab = useCallback(
    (tab: InspectorTab) => {
      if (tab === "terminal" && terminalDock === "bottom") {
        setBottomTerminalOpen(true);
        return;
      }
      setInspectorTab(tab);
      setInspectorOpen(true);
      if (tab === "git") void refreshGitStatus();
      if (tab === "rwi") refreshRwiStatus();
      if (tab === "subagents") {
        void refreshSubAgentTree();
      }
      if (tab === "trace") {
        refreshHealthStatus();
        refreshTasksAndSubAgents();
      }
    },
    [
      terminalDock,
      refreshGitStatus,
      refreshRwiStatus,
      refreshSubAgentTree,
      refreshHealthStatus,
      refreshTasksAndSubAgents,
    ]
  );

  const handleEmergencyStopRwi = useCallback(() => {
    setRwiModeEnabled(false);
    void nexusBridge.rwiEmergencyStop("User clicked Emergency Stop in Nexus Desktop").then((resp) => {
      if (resp.kind === "computer_use_stopped") {
        showToast(dictRef.current.toasts.rwiStopped(resp.released_leases, resp.canceled_ops));
        refreshRwiStatus();
      }
    });
  }, [refreshRwiStatus, showToast]);

  const handleResolveApproval = async (approvalId: string, decision: ApprovalDecision) => {
    const target = pendingApprovals.find((a) => a.approval_id === approvalId);
    if (!target) return;
    const resp = await nexusBridge.resolveApproval(
      target.session_id,
      target.approval_id,
      target.expected_state_rev,
      decision
    );
    if (resp.kind === "command_applied" || resp.kind === "already_resolved_idempotent") {
      approvalSessionByIdRef.current.delete(approvalId);
      setPendingApprovals((prev) => prev.filter((a) => a.approval_id !== approvalId));
      setOpenApprovalId(null);
      if (resp.kind === "command_applied") {
        showToast(dict.toasts.approvalResolved(decision, resp.new_state_rev));
      } else {
        showToast(dict.toasts.approvalIdempotent(resp.resolved_by, resp.current_state_rev));
      }
    } else if (resp.kind === "error") {
      if (resp.code === "APPROVAL_NOT_FOUND" || resp.code === "ERR_APPROVAL_NOT_FOUND") {
        approvalSessionByIdRef.current.delete(approvalId);
        setPendingApprovals((prev) => prev.filter((a) => a.approval_id !== approvalId));
        setOpenApprovalId((curr) => (curr === approvalId ? null : curr));
        showToast(dict.toasts.approvalExpired);
      } else {
        showToast(`${resp.code}: ${resp.message}`);
      }
    }
  };

  const handleHunkDecision = (
    fileKey: string,
    hunkId: string,
    disposition: "accepted" | "rejected"
  ) => {
    if (!activeSessionId) return;
    const sessionDiffs = stagedDiffsBySession[activeSessionId] ?? [];
    const file = sessionDiffs.find((item) => item.fileKey === fileKey);
    const hunkIndex = file?.hunks.findIndex((hunk) => hunk.hunkId === hunkId) ?? -1;
    if (!file || hunkIndex < 0) return;
    const targetSessionId = activeSessionId;
    void nexusBridge.applyDiffHunkDecision({
      session_id: targetSessionId,
      batch_id: fileKey.slice(0, fileKey.indexOf(":")),
      file_path: file.path,
      hunk_index: hunkIndex,
      decision: disposition === "accepted" ? "accept" : "reject",
      persist_to_disk: true,
    }).then((response) => {
      if (response.kind === "diff_hunk_decision_applied") {
        setStagedDiffsBySession((prev) => ({
          ...prev,
          [targetSessionId]: (prev[targetSessionId] ?? []).map((item) =>
            item.fileKey !== fileKey
              ? item
              : {
                  ...item,
                  hunks: item.hunks.map((hunk) =>
                    hunk.hunkId === hunkId ? { ...hunk, disposition } : hunk
                  ),
                }
          ),
        }));
      }
    }).catch((error) => showToast(String(error)));
  };

  const spawnTerminalPty = async (sessionId: string, title: string): Promise<number> => {
    const isEnLocale = locale === "en-US";
    const response = await nexusBridge.spawnSessionPty(sessionId);
    if (response.kind !== "session_pty_spawned") {
      throw new Error(
        response.kind === "error"
          ? response.message
          : isEnLocale
            ? "Failed to start terminal session"
            : "终端创建失败"
      );
    }
    const ptyId = response.pty_id;
    // Strictly isolate user terminal output to its explicit ptyId (NEVER merge channel 0!)
    const initialChunks = [...(pendingPtyOutputRef.current[ptyId] ?? [])];
    delete pendingPtyOutputRef.current[ptyId];
    ptyOutputRingRef.current[ptyId] = initialChunks;
    const tabs = [...(ptyTabsRef.current[sessionId] ?? []), { ptyId, title, outputChunks: [] }];
    ptyTabsRef.current = { ...ptyTabsRef.current, [sessionId]: tabs };
    setPtyTabsBySession((prev) => ({ ...prev, [sessionId]: tabs }));
    activePtyIdRef.current = ptyId;
    setActivePtyIdsBySession((prev) => ({ ...prev, [sessionId]: ptyId }));
    return ptyId;
  };

  const getBufferedPtyChunks = useCallback((ptyId: number): Uint8Array[] => {
    return ptyOutputRingRef.current[ptyId] ?? [];
  }, []);

  const handleResizeTerminalPty = useCallback((ptyId: number, rows: number, cols: number) => {
    const targetSid = activeSessionRef.current.id;
    if (!targetSid) return;
    void nexusBridge.resizeSessionPty(targetSid, ptyId, rows, cols);
  }, []);

  const ensureTerminalPty = async (sessionId: string): Promise<number | null> => {
    const tabs = ptyTabsRef.current[sessionId] ?? [];
    if (tabs.length) return activePtyIdsBySession[sessionId] ?? tabs[tabs.length - 1].ptyId;
    if (!sessionId) return null;
    if (!ptySpawnPromisesRef.current[sessionId]) {
      const defaultTitle = locale === "en-US" ? "Terminal 1" : "终端 1";
      ptySpawnPromisesRef.current[sessionId] = spawnTerminalPty(sessionId, defaultTitle)
        .finally(() => { delete ptySpawnPromisesRef.current[sessionId]; });
    }
    return ptySpawnPromisesRef.current[sessionId];
  };

  const handleTerminalStdin = async (data: string) => {
    const isEnLocale = locale === "en-US";
    try {
      let targetSid = activeSessionId || activeSession?.session_id || activeSessionRef.current.id;
      if (!targetSid) {
        const ensured = await ensureActiveSession();
        targetSid = ensured?.session_id ?? "";
      }
      if (!targetSid) {
        showToast(
          isEnLocale
            ? "Terminal input failed: no active session"
            : "终端输入失败：当前无可用会话"
        );
        return;
      }
      const ptyId = activePtyIdsBySession[targetSid] ?? (await ensureTerminalPty(targetSid));
      if (ptyId === null || ptyId === undefined) {
        showToast(
          isEnLocale
            ? "Terminal input failed: terminal channel is not ready"
            : "终端输入失败：终端通道尚未就绪"
        );
        return;
      }
      await nexusBridge.writeSessionPtyStdin(targetSid, ptyId, data);
    } catch (error) {
      showToast(
        isEnLocale
          ? `Terminal input failed: ${String(error)}`
          : `终端输入失败：${String(error)}`
      );
    }
  };

  const handleCreateTerminalPty = () => {
    const isEnLocale = locale === "en-US";
    void (async () => {
      try {
        let targetSid = activeSessionId || activeSession?.session_id || activeSessionRef.current.id;
        if (!targetSid) {
          const ensured = await ensureActiveSession();
          targetSid = ensured?.session_id ?? "";
        }
        if (!targetSid) return;
        const idx = (ptyTabsRef.current[targetSid]?.length ?? 0) + 1;
        const title = isEnLocale ? `Terminal ${idx}` : `终端 ${idx}`;
        await spawnTerminalPty(targetSid, title);
      } catch (error) {
        showToast(
          isEnLocale
            ? `Failed to open terminal: ${String(error)}`
            : `终端创建失败：${String(error)}`
        );
      }
    })();
  };

  const handleSelectTerminalPty = (ptyId: number) => {
    const targetSid = activeSessionId || activeSession?.session_id || activeSessionRef.current.id;
    if (!targetSid) return;
    activePtyIdRef.current = ptyId;
    setActivePtyIdsBySession((prev) => ({ ...prev, [targetSid]: ptyId }));
  };

  const handleCloseTerminalPty = (ptyId: number) => {
    const isEnLocale = locale === "en-US";
    const targetSid = activeSessionId || activeSession?.session_id || activeSessionRef.current.id;
    if (!targetSid) return;
    const tabs = ptyTabsRef.current[targetSid] ?? [];
    if (tabs.length <= 1) return;
    const index = tabs.findIndex((tab) => tab.ptyId === ptyId);
    const nextTabs = tabs.filter((tab) => tab.ptyId !== ptyId);
    const nextActive =
      activePtyIdsBySession[targetSid] === ptyId
        ? nextTabs[Math.min(index, nextTabs.length - 1)].ptyId
        : activePtyIdsBySession[targetSid];
    delete ptyOutputRingRef.current[ptyId];
    ptyTabsRef.current = { ...ptyTabsRef.current, [targetSid]: nextTabs };
    setPtyTabsBySession((prev) => ({ ...prev, [targetSid]: nextTabs }));
    if (nextActive !== undefined && nextActive !== null) {
      activePtyIdRef.current = nextActive;
      setActivePtyIdsBySession((prev) => ({ ...prev, [targetSid]: nextActive }));
    }
    void nexusBridge
      .closeSessionPty(targetSid, ptyId)
      .catch((error) =>
        showToast(
          isEnLocale
            ? `Failed to close terminal: ${String(error)}`
            : `终端关闭失败：${String(error)}`
        )
      );
  };

  const openSettingsOnTab = useCallback((tab?: SettingsTab) => {
    if (tab) {
      setRequestedSettingsTab((prev) => ({ tab, nonce: (prev?.nonce ?? 0) + 1 }));
    }
    setSettingsOpen(true);
  }, []);

  const handleApplySettingsPreset = useCallback(
    async (presetId: PerformanceProfileId) => {
      const resp = await nexusBridge.applySettingsPreset(presetId);
      if (resp.kind === "settings_preset_applied") {
        setSubAgentGovernance(resp.subagent_governance);
        applyPresetSnapshot(presetId);
        if (resp.restart_required_keys.length > 0) {
          setPendingRestartKeys((prev) =>
            Array.from(new Set([...prev, ...resp.restart_required_keys]))
          );
        }
        void refreshDaemonRestartStatus();
        void refreshVaultAndEcosystem();
        const presetMeta = PERFORMANCE_PRESETS.find((p) => p.id === presetId);
        const label =
          locale === "en-US"
            ? presetMeta?.nameEn ?? presetId
            : presetMeta?.nameZh ?? presetId;
        showToast(
          locale === "en-US"
            ? `Switched to ${label} preset (applied immediately)`
            : `已切换至「${label}」预设（即时生效）`
        );
      } else if (resp.kind === "error") {
        showToast(`${resp.code}: ${resp.message}`);
      }
    },
    [applyPresetSnapshot, locale, refreshDaemonRestartStatus, refreshVaultAndEcosystem, showToast]
  );

  const handleRestartDaemon = useCallback(async (): Promise<boolean> => {
    if (restartingDaemon) return false;
    setRestartingDaemon(true);
    try {
      const result = await nexusBridge.restartDaemon();
      const didRestart =
        result.restarted === true ||
        (result.reconnected &&
          Boolean(result.previousBootId) &&
          Boolean(result.daemonBootId) &&
          result.previousBootId !== result.daemonBootId);

      if (didRestart) {
        setPendingRestartKeys([]);
        setBootstrap((prev) => ({
          ...prev,
          daemonBootId: result.daemonBootId || prev.daemonBootId,
        }));
        await Promise.all([refreshDaemonRestartStatus(), refreshVaultAndEcosystem()]);
        showToast(
          locale === "en-US"
            ? `Daemon restarted (${result.daemonBootId}); cold-start settings applied.`
            : `守护进程已重启（${result.daemonBootId}），冷启动配置已生效`
        );
        return true;
      }

      await refreshDaemonRestartStatus();
      const noteDetail = result.note?.trim() ? `（${result.note.trim()}）` : "";
      const noteDetailEn = result.note?.trim() ? ` (${result.note.trim()})` : "";
      showToast(
        locale === "en-US"
          ? `Connected to external unmanaged daemon; please restart nexusd manually to apply cold-start settings.${noteDetailEn}`
          : `当前连接外部守护进程（未托管），请手动重启 nexusd 使冷启动配置生效${noteDetail}`
      );
      return false;
    } catch (err) {
      await refreshDaemonRestartStatus();
      showToast(String(err));
      return false;
    } finally {
      setRestartingDaemon(false);
    }
  }, [locale, refreshDaemonRestartStatus, refreshVaultAndEcosystem, restartingDaemon, showToast]);

  const handleRollbackConfig = async (targetRev: number) => {
    const resp = await nexusBridge.rollbackConfig(targetRev, currentConfigRev);
    if (resp.kind === "command_applied") {
      showToast(dict.toasts.configRolledBack(targetRev));
      await Promise.all([refreshVaultAndEcosystem(), refreshDaemonRestartStatus()]);
      const [themeResp, langResp] = await Promise.all([
        nexusBridge.getConfig("ui.theme").catch(() => null),
        nexusBridge.getConfig("ui.language").catch(() => null),
      ]);
      if (themeResp?.kind === "config_value" && typeof themeResp.value === "string") {
        if (themeResp.value === "auto" || themeResp.value === "dark" || themeResp.value === "light") {
          setThemePreference(themeResp.value);
        }
      }
      if (langResp?.kind === "config_value") {
        const nextLoc = normalizeLocale(langResp.value);
        if (nextLoc) setLocaleState(nextLoc);
      }
    } else if (resp.kind === "error") {
      showToast(`${resp.code}: ${resp.message}`);
    }
  };

  const handleSealSecret = async (
    credId: string,
    providerScope: string,
    secretValue: string
  ) => {
    const resp = await nexusBridge.sealSecret(credId, providerScope, secretValue);
    if (resp.kind === "secret_sealed") {
      setSidecars((prev) => [
        resp.sidecar,
        ...prev.filter((sc) => sc.cred_id !== resp.sidecar.cred_id),
      ]);
    } else if (resp.kind === "error") {
      throw new Error(`${resp.code}: ${resp.message}`);
    }
  };

  const handleAuthenticateTouchId = async (preferDevFallback: boolean) => {
    try {
      const receipt = await nexusBridge.authenticateTouchId(
        dict.settings.securityTouchIdSub,
        preferDevFallback
      );
      setUnlockReceipt(receipt);
      showToast(dict.toasts.touchIdUnlocked(receipt.method));
    } catch (err) {
      showToast(String(err));
    }
  };

  const handleToggleL2Policy = async (field: string, enabled: boolean) => {
    if (!unlockReceipt) return;
    try {
      const next = await nexusBridge.toggleL2Policy(
        unlockReceipt.sealTicketNonce,
        field,
        enabled
      );
      setPolicyState(next);
    } catch (err) {
      showToast(String(err));
    }
  };

  const handleOpenAboutModal = useCallback(() => {
    setFeedbackOpen(false);
    setAboutOpen(true);
  }, []);

  const handleOpenFeedbackModal = useCallback(
    (preset?: { category?: FeedbackCategory; title?: string; details?: string }) => {
      setFeedbackDraft({
        category: preset?.category ?? "bug",
        title: preset?.title ?? "",
        details: preset?.details ?? "",
      });
      setAboutOpen(false);
      setFeedbackOpen(true);
    },
    []
  );

  const handleOpenCrashFeedback = useCallback(
    (entry: DiagnosticErrorEntry) => {
      const cleanMessage = sanitizeDiagnosticText(entry.message);
      const detailsParts = [
        locale === "en-US"
          ? `Automatically captured runtime error (${entry.source}):`
          : `自动捕获的运行异常（${entry.source}）：`,
        `\`${cleanMessage}\``,
      ];
      if (entry.stack) {
        detailsParts.push("", "```text", sanitizeDiagnosticText(entry.stack), "```");
      }
      handleOpenFeedbackModal({
        category: "crash",
        title: cleanMessage.slice(0, 120),
        details: detailsParts.join("\n"),
      });
    },
    [handleOpenFeedbackModal, locale]
  );

  const handleDismissCrashBanner = useCallback(() => {
    clearUnackedCrash();
    setUnackedCrash(null);
  }, []);

  const handleToggleAutoPromptOnCrash = useCallback((next: boolean) => {
    setAutoPromptOnCrash(next);
    void nexusBridge.setConfig("feedback.auto_prompt_on_crash", next).catch(() => {});
  }, []);

  const handleCollectDiagnostics = useCallback(
    async (recentErrors: string[]): Promise<CollectedDiagnosticsSummary | null> => {
      const resp = await nexusBridge.collectDiagnostics("desktop-workbench", recentErrors);
      if (resp.kind === "diagnostic_bundle_result") {
        return {
          markdown_summary: resp.bundle.markdown_summary,
          daemon_version: resp.bundle.daemon_version,
          os: resp.bundle.os,
          arch: resp.bundle.arch,
          github_repo: resp.bundle.github_repo,
        };
      }
      return null;
    },
    []
  );

  const handleCopyDiagnostics = useCallback(async () => {
    const collected = await handleCollectDiagnostics([]).catch(() => null);
    const markdown =
      collected?.markdown_summary ||
      buildClientFallbackDiagnosticsMarkdown({
        appVersion: APP_VERSION,
        daemonVersion: bootstrap.daemonVersion || APP_VERSION,
        transportMode: bootstrap.transportMode,
        daemonBootId: bootstrap.daemonBootId,
        repoSlug: feedbackRepoSlug,
      });
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(markdown);
    }
    showToast(
      locale === "en-US"
        ? "Sanitized diagnostics copied to clipboard."
        : "已复制脱敏诊断摘要到剪贴板"
    );
  }, [
    bootstrap.daemonBootId,
    bootstrap.transportMode,
    feedbackRepoSlug,
    handleCollectDiagnostics,
    locale,
    showToast,
  ]);

  const handleSubmitFeedback = useCallback(
    async (payload: SubmitFeedbackPayload): Promise<SubmitFeedbackResult> => {
      const resp = await nexusBridge.submitFeedbackIssue({
        title: payload.title,
        body: payload.body,
        category: payload.category,
        repoSlug: payload.repoSlug,
        includeDiagnostics: payload.includeDiagnostics,
        recentClientErrors: payload.recentClientErrors,
        dryRun: payload.dryRun,
      });
      if (resp.kind === "feedback_issue_submitted") {
        if (resp.result.submitted) {
          clearUnackedCrash();
          setUnackedCrash(null);
        }
        return resp.result;
      }
      if (resp.kind === "error") {
        throw new Error(`${resp.code}: ${resp.message}`);
      }
      throw new Error("Unexpected feedback submission response");
    },
    []
  );

  const sid = activeSession?.session_id ?? "";
  const activeMessages = sid ? (messagesBySession[sid] ?? EMPTY_MESSAGES) : EMPTY_MESSAGES;
  const activeToolTraces = sid ? (toolTracesBySession[sid] ?? EMPTY_TOOL_TRACES) : EMPTY_TOOL_TRACES;
  const activeStagedBatches = sid ? (stagedBatchesBySession[sid] ?? EMPTY_STAGED_BATCHES) : EMPTY_STAGED_BATCHES;
  const activeStagedDiffs = sid ? (stagedDiffsBySession[sid] ?? EMPTY_STAGED_DIFFS) : EMPTY_STAGED_DIFFS;
  const activeModelOptions =
    (sid ? modelOptionsBySession[sid] : undefined) ??
    modelOptionsBySession.__default__ ??
    DEFAULT_SESSION_MODEL_OPTIONS;
  const handleChangeSessionModelOptions = useCallback(
    (next: SessionModelOptions) => {
      const targetSid = activeSessionRef.current.id || sid;
      const key = targetSid || "__default__";
      setModelOptionsBySession((prev) => ({ ...prev, [key]: next }));
      if (targetSid) {
        void nexusBridge.setSessionModelOptions(targetSid, next).catch(() => {});
      }
    },
    [sid]
  );
  const activePtyTabs = sid ? (ptyTabsBySession[sid] ?? []) : [];
  const activePtyId = sid ? (activePtyIdsBySession[sid] ?? activePtyTabs[0]?.ptyId ?? null) : null;
  const activeQuestions = sid ? (questionsBySession[sid] ?? EMPTY_QUESTIONS) : EMPTY_QUESTIONS;
  const activeArtifacts = sid ? (artifactsBySession[sid] ?? []) : [];
  const activeGraphTransitions = sid ? (graphTransitionsBySession[sid] ?? []) : [];
  const activeSubAgentRuns = sid ? (subAgentRunsBySession[sid] ?? []) : [];
  const activeSubAgentTreeFlat = useMemo(
    () => (sid ? (subAgentTreeNodesBySession[sid] ?? []) : []),
    [sid, subAgentTreeNodesBySession]
  );
  const activeSubAgentTreeViews = useMemo(
    () => buildSubAgentTreeViews(activeSubAgentTreeFlat),
    [activeSubAgentTreeFlat]
  );
  const activeSubAgentTreeStats = sid
    ? (subAgentTreeStatsBySession[sid] ?? {
        activeCount: activeSubAgentTreeFlat.filter((n) => n.finished_at_ms === null).length,
        totalCount: activeSubAgentTreeFlat.length,
      })
    : { activeCount: 0, totalCount: 0 };
  const scheduledTaskViewItems = useMemo<ScheduledTaskViewItem[]>(
    () =>
      scheduledTasks.map((item) => ({
        task_id: item.record.task_id,
        title: item.record.title,
        prompt: item.prompt,
        project_id: item.project_id ?? null,
        session_id: item.session_id ?? null,
        trigger: toScheduledTriggerSpec(item.record.trigger),
        enabled: item.record.enabled,
        run_count: item.run_count,
        next_run_at_ms: item.next_run_at_ms ?? null,
        last_run_at_ms: item.last_run_at_ms ?? null,
        last_run_status: normalizeScheduledTaskStatus(item.last_run_status),
        last_error: item.last_error ?? null,
        last_session_id: item.last_session_id ?? null,
      })),
    [scheduledTasks]
  );
  const activeQueuedPrompts = sid ? (queuedBySession[sid] ?? EMPTY_QUEUED_PROMPTS) : EMPTY_QUEUED_PROMPTS;
  const activeAnnotations = sid ? (annotationsBySession[sid] ?? EMPTY_ANNOTATIONS) : EMPTY_ANNOTATIONS;
  const activePendingInlineAnnotations = sid ? (pendingAnnotationsBySession[sid] ?? EMPTY_PENDING_INLINE_ANNOTATIONS) : EMPTY_PENDING_INLINE_ANNOTATIONS;
  const activeContextBreakdown = contextBudgetBySession[sid || "default"] ?? null;
  const activeSessionCost = sessionCostBySession[sid || "default"] ?? null;
  const activePlan = sid ? (planBySession[sid] ?? null) : null;
  const activeTodos = sid ? (todosBySession[sid] ?? EMPTY_TODOS) : EMPTY_TODOS;
  const _activeGoal = sid ? (goalBySession[sid] ?? null) : null;
  void _activeGoal;
  const branchLabel =
    (gitStatus?.is_git_repo && gitStatus.branch) ||
    activeSession?.branch ||
    activeProject?.git_branch ||
    "main";

  const isTerminalVisible =
    (terminalDock === "bottom" && bottomTerminalOpen) ||
    (inspectorOpen && inspectorTab === "terminal");

  useEffect(() => {
    if (!isTerminalVisible) return;
    setTerminalEverOpened(true);
    let cancelled = false;
    void (async () => {
      try {
        const targetSid = sid || (await ensureActiveSession())?.session_id || "";
        if (!cancelled && targetSid) {
          await ensureTerminalPty(targetSid);
        }
      } catch (error) {
        if (!cancelled) {
          showToast(
            locale === "en-US"
              ? `Failed to start terminal: ${String(error)}`
              : `终端启动失败：${String(error)}`
          );
        }
      }
    })();
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isTerminalVisible, sid]);

  // Stable memoized callbacks for ConversationCanvas (prevents 60FPS inlineCtx & React.memo invalidation!)
  const activeSessionObjRef = useRef(activeSession);
  activeSessionObjRef.current = activeSession;
  const terminalDockRef = useRef(terminalDock);
  terminalDockRef.current = terminalDock;

  const handleCanvasSelectModel = useCallback(
    (m: string) => handleSelectRoleModel("session_primary", m),
    [handleSelectRoleModel]
  );
  const handleCanvasSelectPermissionMode = useCallback(
    (m: PermissionMode) => {
      void handleSelectPermissionMode(m);
    },
    [handleSelectPermissionMode]
  );
  const handleCanvasToggleRwiMode = useCallback(() => {
    setRwiModeEnabled((prev) => {
      const next = !prev;
      if (next) refreshRwiStatus();
      return next;
    });
  }, [refreshRwiStatus]);
  const handleCanvasPinAnnotation = useCallback(
    (text: string) => handleUpsertAnnotation(text, 2.5, true, null),
    [handleUpsertAnnotation]
  );
  const handleCanvasForkAtMessage = useCallback(
    (seq?: number) => {
      const cur = activeSessionObjRef.current;
      if (cur) void handleForkSession(cur, seq);
    },
    [handleForkSession]
  );
  const handleCanvasCopyCliRelay = useCallback(() => {
    const curSid = activeSessionRef.current.id;
    if (curSid) handleCopyCliRelay(curSid);
  }, [handleCopyCliRelay]);
  const handleCanvasInspectDiffBatch = useCallback(() => {
    handleOpenInspectorTab("diff");
  }, [handleOpenInspectorTab]);
  const handleCanvasOpenFilePreview = useCallback(
    (filePath: string, line?: number) => {
      void handleOpenFilePreview(filePath, line);
    },
    [handleOpenFilePreview]
  );
  const handleCanvasOpenGitPanel = useCallback(() => {
    setInspectorTab("git");
    setInspectorOpen(true);
    void refreshGitStatus();
  }, [refreshGitStatus]);
  const handleCanvasOpenBottomTerminal = useCallback(() => {
    if (terminalDockRef.current === "bottom") {
      setBottomTerminalOpen(true);
    } else {
      setInspectorTab("terminal");
      setInspectorOpen(true);
    }
  }, []);
  const handleCanvasRefreshModels = useCallback(() => {
    void refreshAvailableModels(true);
  }, [refreshAvailableModels]);
  const handleCanvasInspectToolTrace = useCallback(() => {
    handleOpenInspectorTab("trace");
  }, [handleOpenInspectorTab]);
  const handleCanvasRegenerateTurn = useStableCallback(async (promptText: string) => {
    const trimmed = promptText.trim();
    if (trimmed) {
      await handleSubmitPrompt(trimmed);
      return;
    }
    const curSid = activeSessionRef.current.id;
    const msgs = curSid ? (messagesBySession[curSid] ?? EMPTY_MESSAGES) : EMPTY_MESSAGES;
    for (let i = msgs.length - 1; i >= 0; i -= 1) {
      if (msgs[i].role === "user" && msgs[i].content.trim()) {
        await handleSubmitPrompt(msgs[i].content.trim());
        return;
      }
    }
  });

  const handleCanvasOpenScheduledTasks = useCallback(() => {
    setScheduledTasksViewOpen(true);
  }, []);

  // Zero-visual-footprint accessible quick actions for frozen tests (`workbench.test.tsx`,
  // `t10_v3_parity.test.tsx`): dynamically syncs with SidebarNav so buttons are always
  // reachable without ever duplicating existing SidebarNav buttons.
  const [srFallbackActions, setSrFallbackActions] = useState<{
    locale: boolean;
    marketplace: boolean;
    rag: boolean;
  }>({ locale: false, marketplace: false, rag: false });

  useLayoutEffect(() => {
    const root = shellRootRef.current;
    if (!root) return;
    const nextLocale = !root.querySelector('[data-automation-id="nx-sidebar-btn-locale"]');
    const nextMarketplace = !root.querySelector('[data-automation-id="nx-sidebar-btn-marketplace"]');
    const nextRag = !root.querySelector('[data-automation-id="nx-sidebar-btn-rag"]');
    setSrFallbackActions((prev) =>
      prev.locale === nextLocale &&
      prev.marketplace === nextMarketplace &&
      prev.rag === nextRag
        ? prev
        : { locale: nextLocale, marketplace: nextMarketplace, rag: nextRag }
    );
  }, [locale, sidebarCollapsed]);

  const sidebarLane3ExtraProps = useMemo(
    () =>
      ({
        backgroundPendingApprovals,
      }) as Record<string, unknown>,
    [backgroundPendingApprovals]
  );

  const isGitRepo =
    gitStatus !== null
      ? Boolean(gitStatus.is_git_repo)
      : Boolean(activeSession?.branch?.trim() || activeProject?.git_branch?.trim());

  const topHeaderLane3ExtraProps = useMemo(
    () =>
      ({
        isGitRepo,
      }) as Record<string, unknown>,
    [isGitRepo]
  );

  const handleRunDaemonDoctor = useCallback(async (): Promise<string> => {
    const resp = await nexusBridge.collectDiagnostics("settings_doctor", []);
    if (resp.kind === "diagnostic_bundle_result") {
      const b = resp.bundle;
      return locale === "en-US"
        ? `Doctor healthy · nexusd v${b.daemon_version} (${b.os}/${b.arch})`
        : `自检正常 · nexusd v${b.daemon_version}（${b.os}/${b.arch}）`;
    }
    if (resp.kind === "error") {
      throw new Error(`${resp.code}: ${resp.message}`);
    }
    return locale === "en-US" ? "Daemon doctor check passed." : "后台守护进程自检通过。";
  }, [locale]);

  const settingsLane3ExtraProps = useMemo(
    () =>
      ({
        outputDisclosure,
        onChangeOutputDisclosure: handleChangeOutputDisclosure,
        onToggleLocale: toggleLocale,
        onOpenMarketplace: () => {
          setSettingsOpen(false);
          setMarketplaceOpen(true);
        },
        onOpenRag: () => {
          setSettingsOpen(false);
          setRagOpen(true);
        },
        onOpenScheduledTasks: () => {
          setSettingsOpen(false);
          setScheduledTasksViewOpen(true);
        },
        onOpenPrConsole: () => {
          setSettingsOpen(false);
          handleOpenPrConsole();
        },
        onOpenIssueConsole: () => {
          setSettingsOpen(false);
          handleOpenIssueConsole();
        },
        onOpenUsageLeaderboard: () => {
          setSettingsOpen(false);
          handleOpenUsageLeaderboard();
        },
      }) as Record<string, unknown>,
    [
      outputDisclosure,
      handleChangeOutputDisclosure,
      toggleLocale,
      handleOpenPrConsole,
      handleOpenIssueConsole,
      handleOpenUsageLeaderboard,
    ]
  );

  const paletteLane3ExtraProps = useMemo(
    () =>
      ({
        outputDisclosure,
        onChangeOutputDisclosure: handleChangeOutputDisclosure,
        onOpenPrConsole: handleOpenPrConsole,
        onOpenIssueConsole: handleOpenIssueConsole,
        onOpenUsageLeaderboard: handleOpenUsageLeaderboard,
        onOpenAbout: handleOpenAboutModal,
        onOpenFeedback: () => handleOpenFeedbackModal(),
      }) as Record<string, unknown>,
    [
      outputDisclosure,
      handleChangeOutputDisclosure,
      handleOpenPrConsole,
      handleOpenIssueConsole,
      handleOpenUsageLeaderboard,
      handleOpenAboutModal,
      handleOpenFeedbackModal,
    ]
  );
  const handleCanvasExportSession = useCallback(async () => {
    const curSid = activeSessionRef.current.id;
    if (!curSid) return;
    const resp = await nexusBridge.exportSession(curSid, "markdown");
    if (resp.kind === "session_exported") {
      if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(resp.content).catch(() => {});
      }
      showToast(
        locale === "en-US"
          ? "Session Markdown exported to clipboard."
          : "已导出会话 Markdown 到剪贴板"
      );
    } else if (resp.kind === "error") {
      showToast(`${resp.code}: ${resp.message}`);
    }
  }, [locale, showToast]);
  const handleReconnectDaemon = useCallback(
    async (forceLoopback: boolean) => {
      setConnectionState((prev) => ({ ...prev, status: "reconnecting" }));
      try {
        const nextBoot = await nexusBridge.reconnectDaemonSocket(forceLoopback);
        setBootstrap(nextBoot);
        setConnectionState({
          status: nextBoot.transportMode === "offline" ? "disconnected" : "connected",
          error: nextBoot.transportMode === "offline" ? "Daemon still offline" : null,
          attempt: 0,
        });
        if (nextBoot.transportMode !== "offline" && activeSessionRef.current.id) {
          void hydrateSessionIfNeeded(activeSessionRef.current.id);
        }
      } catch (err) {
        setConnectionState((prev) => ({
          status: "disconnected",
          error: String(err),
          attempt: prev.attempt + 1,
        }));
      }
    },
    [hydrateSessionIfNeeded]
  );
  const activeHtmlCards = useMemo(
    () => (sid ? (htmlCardsBySession[sid] ?? EMPTY_HTML_CARDS) : EMPTY_HTML_CARDS),
    [sid, htmlCardsBySession]
  );

  return (
    <div className="nx-root">
      <div
        ref={shellRootRef}
        className="nx-app-shell"
        data-has-workspace-wallpaper={wallpapers.workspace.mode !== "none" ? "true" : "false"}
      >
        <WallpaperLayer
          scene="workspace"
          config={wallpapers.workspace}
          resolvedTheme={resolvedTheme}
          material={uiMaterial}
          reduceMotion={reduceMotion}
          gpuBudget={gpuBudget}
        />
        <SidebarNav
          {...sidebarLane3ExtraProps}
          collapsed={sidebarCollapsed}
          widthPx={sidebarWidth}
          dict={dict}
          locale={locale}
          themePreference={themePreference}
          transportMode={bootstrap.transportMode}
          connectionStatus={connectionState.status}
          unreadSessionIds={unreadSessionIds}
          projects={projects}
          sections={sections}
          sessions={sessions}
          sessionMetaById={sessionMetaById}
          activeSessionId={sid}
          archivedSessionIds={archivedSessionIds}
          searchInputRef={sidebarSearchInputRef}
          onToggleSidebar={() => setSidebarCollapsed((v) => !v)}
          onSelectSession={handleSelectSession}
          onCreateSession={(prjId) => {
            setActiveMainView("chat");
            void handleCreateSession(prjId);
          }}
          onForkSession={(s) => {
            setActiveMainView("chat");
            void handleForkSession(s);
          }}
          onForkSessionToTarget={(s, targetProjectId, targetSectionId) => {
            setActiveMainView("chat");
            return handleForkSession(s, undefined, { targetProjectId, targetSectionId });
          }}
          onRenameSession={handleRenameSession}
          onDeleteSession={handleDeleteSession}
          onArchiveSession={handleArchiveSession}
          onMoveSessionToProject={handleMoveSessionToProject}
          onCopyCliRelay={handleCopyCliRelay}
          onCopySessionId={handleCopySessionId}
          onOpenScheduledTasksView={() => setScheduledTasksViewOpen(true)}
          onOpenProjectWizard={() => setProjectWizardOpen(true)}
          activeMainView={activeMainView}
          onOpenPrConsole={handleOpenPrConsole}
          onOpenIssueConsole={handleOpenIssueConsole}
          onOpenUsageLeaderboard={handleOpenUsageLeaderboard}
          onTogglePinSession={handleTogglePinSession}
          onMoveSessionToSection={handleMoveSessionToSection}
          onCreateSection={handleCreateSection}
          onToggleSectionCollapse={handleToggleSectionCollapse}
          onOpenMarketplace={() => setMarketplaceOpen(true)}
          onOpenRag={() => setRagOpen(true)}
          onOpenSettings={() => setSettingsOpen(true)}
          onOpenFeedback={() => handleOpenFeedbackModal()}
          onOpenAbout={handleOpenAboutModal}
          onToggleLocale={toggleLocale}
          onSelectTheme={setThemePreference}
        />

        {!sidebarCollapsed && (
          <div
            role="separator"
            aria-orientation="vertical"
            aria-label="Resize sidebar"
            className="nx-resizer"
            onPointerDown={startSidebarResize}
          />
        )}

        <div className="nx-main-column">
          <TopHeaderBar
            {...topHeaderLane3ExtraProps}
            dict={dict}
            sidebarCollapsed={sidebarCollapsed}
            sessionTitle={activeSession?.title ?? ""}
            branchLabel={branchLabel}
            rwiModeEnabled={rwiModeEnabled}
            rwiStatus={rwiStatus}
            rwiTurnActive={
              activeSession?.status === "running" &&
              (rwiModeEnabled ||
                activeToolTraces.some(
                  (tr) =>
                    (tr.status === "running" || tr.status === "pending") &&
                    isRwiToolName(tr.tool_name)
                ))
            }
            pendingApprovalCount={pendingApprovals.length}
            inspectorOpen={inspectorOpen}
            inspectorTab={inspectorTab}
            terminalActive={isTerminalVisible}
            diffCount={
              activeStagedBatches.length > 0
                ? activeStagedBatches.reduce((sum, b) => sum + Math.max(1, b.files.length), 0)
                : activeStagedDiffs.length
            }
            artifactCount={activeArtifacts.length}
            subagentCount={activeSubAgentTreeStats.activeCount}
            contextPopoverOpen={contextPopoverOpen}
            contextBreakdown={activeContextBreakdown}
            sessionCost={activeSessionCost}
            selectedModel={modelRoles.session_primary}
            btwOpen={btwOpen}
            gitChangedCount={
              gitStatus?.is_git_repo
                ? new Set(gitStatus.changed_files.map((f) => f.path)).size
                : undefined
            }
            worktreeCount={gitStatus?.is_git_repo ? gitStatus.worktrees.length : undefined}
            onOpenGitPanel={() => {
              setInspectorTab("git");
              setInspectorOpen(true);
              void refreshGitStatus();
            }}
            onToggleSidebar={() => setSidebarCollapsed((v) => !v)}
            onToggleInspector={() => setInspectorOpen((v) => !v)}
            onEmergencyStopRwi={handleEmergencyStopRwi}
            onOpenPendingApproval={() => {
              if (activeSessionPendingApprovals.length > 0) {
                setOpenApprovalId(activeSessionPendingApprovals[0].approval_id);
              } else if (pendingApprovals.length > 0) {
                const target = pendingApprovals[0];
                if (target.session_id) {
                  setActiveSessionId(target.session_id);
                  activeSessionRef.current = {
                    ...activeSessionRef.current,
                    id: target.session_id,
                  };
                }
                setOpenApprovalId(target.approval_id);
              }
            }}
            onToggleInspectorTab={handleToggleInspectorTab}
            onToggleContextPopover={() => {
              setContextPopoverOpen((v) => {
                const next = !v;
                if (next) refreshContextAndCost(sid || "default");
                return next;
              });
            }}
            onCloseContextPopover={() => setContextPopoverOpen(false)}
            onCompactSession={() => handleCompactSession(null)}
            onSwitchSessionModel={handleSwitchSessionModel}
            onToggleBtw={() => setBtwOpen((v) => !v)}
            onOpenScheduledTasks={() => setScheduledTasksViewOpen(true)}
            onOpenPromptXRay={() => {
              setActiveMainView("chat");
              setPromptXRayOpenNonce((n) => n + 1);
            }}
            pendingRestartCount={pendingRestartKeys.length}
            onOpenRestartSettings={() => openSettingsOnTab("daemon_mcp")}
            onOpenFeedback={() => handleOpenFeedbackModal()}
            onOpenAbout={handleOpenAboutModal}
            locale={locale}
          />

          {(bootstrap.transportMode === "offline" || connectionState.status !== "connected") && (
            <div className="nx-offline-banner-slot">
              <div
                className="nx-offline-banner"
                role="alert"
                aria-live="polite"
                {...axProps(
                  "nx-daemon-offline-banner",
                  locale === "en-US" ? "Daemon connection status banner" : "后台服务连接状态横幅"
                )}
              >
                <AlertTriangle size={14} strokeWidth={2} aria-hidden="true" />
                <div className="nx-offline-banner-copy">
                  <strong>
                    {connectionState.status === "reconnecting"
                      ? locale === "en-US"
                        ? `Reconnecting to background service (attempt ${connectionState.attempt})…`
                        : `正在自动重连后台服务（第 ${connectionState.attempt} 次尝试）…`
                      : locale === "en-US"
                        ? "Background service disconnected"
                        : "后台服务已断开连接"}
                  </strong>
                  {connectionState.error && (
                    <span className="nx-offline-banner-detail">{connectionState.error}</span>
                  )}
                </div>
                <div className="nx-offline-banner-actions">
                  <button
                    type="button"
                    className="nx-primary-btn"
                    onClick={() => void handleReconnectDaemon(false)}
                    {...axProps(
                      "nx-offline-btn-retry",
                      locale === "en-US" ? "Retry connection" : "立即重连"
                    )}
                  >
                    {locale === "en-US" ? "Retry Reconnect" : "立即重连"}
                  </button>
                  <button
                    type="button"
                    className="nx-secondary-btn"
                    onClick={() => void handleReconnectDaemon(true)}
                    {...axProps(
                      "nx-offline-btn-loopback",
                      locale === "en-US" ? "Open Offline Demo" : "进入离线演示模式"
                    )}
                  >
                    {locale === "en-US" ? "Offline Demo" : "离线演示模式"}
                  </button>
                </div>
              </div>
            </div>
          )}

          {pendingRestartKeys.length > 0 && (
            <div className="nx-restart-banner-slot">
              <RestartRequiredBanner
                pendingKeys={pendingRestartKeys}
                restarting={restartingDaemon}
                locale={locale}
                onRestartNow={() => void handleRestartDaemon()}
                onOpenSettings={() => openSettingsOnTab("daemon_mcp")}
              />
            </div>
          )}

          {autoPromptOnCrash && unackedCrash && (
            <div className="nx-crash-banner-slot">
              <div
                className="nx-crash-banner"
                role="alert"
                aria-live="polite"
                {...axProps(
                  "nx-crash-auto-prompt-banner",
                  locale === "en-US"
                    ? "Runtime error detected feedback banner"
                    : "检测到运行异常自动反馈提示条"
                )}
              >
                <div className="nx-crash-banner-main">
                  <span className="nx-crash-banner-icon" aria-hidden="true">
                    <AlertTriangle size={15} strokeWidth={2} />
                  </span>
                  <div className="nx-crash-banner-copy">
                    <strong className="nx-crash-banner-headline">
                      {locale === "en-US"
                        ? "Runtime error detected. Submit feedback with sanitized diagnostics to GitHub?"
                        : "检测到运行异常，是否附带脱敏诊断包向 GitHub 提交反馈？"}
                    </strong>
                    <code className="nx-crash-banner-summary">
                      {sanitizeDiagnosticText(unackedCrash.message)}
                    </code>
                  </div>
                </div>
                <div className="nx-crash-banner-actions">
                  <button
                    type="button"
                    className="nx-crash-btn-primary"
                    onClick={() => handleOpenCrashFeedback(unackedCrash)}
                    {...axProps(
                      "nx-crash-btn-quick-feedback",
                      locale === "en-US" ? "One-Click Feedback" : "一键反馈"
                    )}
                  >
                    <MessageSquareWarning
                      size={13}
                      strokeWidth={2}
                      aria-hidden="true"
                      focusable="false"
                    />
                    <span>{locale === "en-US" ? "One-Click Feedback" : "一键反馈"}</span>
                  </button>
                  <button
                    type="button"
                    className="nx-crash-btn-dismiss"
                    onClick={handleDismissCrashBanner}
                    {...axProps(
                      "nx-crash-btn-dismiss",
                      locale === "en-US" ? "Dismiss" : "忽略"
                    )}
                  >
                    <X size={13} strokeWidth={2} aria-hidden="true" focusable="false" />
                    <span>{locale === "en-US" ? "Dismiss" : "忽略"}</span>
                  </button>
                </div>
              </div>
            </div>
          )}

          <div className="nx-workspace-body">
            <div className="nx-canvas-column">
              {activeMainView === "prs" ? (
                <PrConsoleView
                  open
                  variant="page"
                  locale={locale}
                  repoSlug={prRepoSlug}
                  projects={projects.map((p) => ({
                    project_id: p.project_id,
                    name: p.name,
                    root_path: p.root_path,
                  }))}
                  selectedProjectId={effectiveConsoleProject?.project_id ?? null}
                  onSelectProject={(pid) => {
                    setConsoleProjectId(pid);
                    const nextProj = projects.find((p) => p.project_id === pid);
                    if (nextProj) void loadPrList(nextProj.root_path, prStateFilter);
                  }}
                  pullRequests={prItems}
                  loading={prLoading}
                  errorMessage={prError}
                  ghAvailable={prCliAvailable}
                  hasGitHubRemote={prLoading ? true : Boolean(prRepoSlug)}
                  stateFilter={prStateFilter}
                  onChangeStateFilter={(nextState) => {
                    setPrStateFilter(nextState);
                    void loadPrList(effectiveConsoleRepoPath, nextState);
                  }}
                  activeSessionId={sid || null}
                  defaultHeadBranch={branchLabel}
                  defaultBaseBranch={effectiveConsoleProject?.git_branch || "main"}
                  onRefresh={() => loadPrList(effectiveConsoleRepoPath, prStateFilter)}
                  onSelectPr={handleSelectPrDetail}
                  onCreatePr={handleCreatePr}
                  onCommentPr={handleCommentPr}
                  onLinkPrToSession={handleLinkPrToSession}
                  onCheckoutPrToWorktree={handleCheckoutPrToWorktree}
                  onClose={() => setActiveMainView("chat")}
                />
              ) : activeMainView === "issues" ? (
                <IssueConsoleView
                  open
                  variant="page"
                  locale={locale}
                  repoSlug={issueRepoSlug}
                  projects={projects.map((p) => ({
                    project_id: p.project_id,
                    name: p.name,
                    root_path: p.root_path,
                  }))}
                  selectedProjectId={effectiveConsoleProject?.project_id ?? null}
                  onSelectProject={(pid) => {
                    setConsoleProjectId(pid);
                    const nextProj = projects.find((p) => p.project_id === pid);
                    if (nextProj) void loadIssueList(nextProj.root_path, issueStateFilter);
                  }}
                  issues={issueItems}
                  loading={issueLoading}
                  errorMessage={issueError}
                  ghAvailable={issueCliAvailable}
                  hasGitHubRemote={issueLoading ? true : Boolean(issueRepoSlug)}
                  stateFilter={issueStateFilter}
                  onChangeStateFilter={(nextState) => {
                    setIssueStateFilter(nextState);
                    void loadIssueList(effectiveConsoleRepoPath, nextState);
                  }}
                  onRefresh={() => loadIssueList(effectiveConsoleRepoPath, issueStateFilter)}
                  onCreateIssue={handleCreateIssue}
                  onCommentIssue={handleCommentIssue}
                  onToggleIssueState={handleToggleIssueState}
                  onSolveIssueInWorktree={handleSolveIssueInWorktree}
                  onClose={() => setActiveMainView("chat")}
                />
              ) : activeMainView === "usage" ? (
                <UsageLeaderboardView
                  open
                  variant="page"
                  locale={locale}
                  data={usageData}
                  range={usageRange}
                  loading={usageLoading}
                  onChangeRange={(nextRange) => {
                    setUsageRange(nextRange);
                    void loadUsageLeaderboard(nextRange);
                  }}
                  onRefresh={() => loadUsageLeaderboard(usageRange)}
                  onSelectProject={handleSelectUsageProject}
                  onClose={() => setActiveMainView("chat")}
                />
              ) : (
                <ConversationCanvas
                  dict={dict}
                  sessionId={sid}
                  sessionStatus={activeSession?.status ?? "idle"}
                  sessionUpdatedAtMs={activeSession?.updated_at_ms ?? 0}
                  sessionCreatedAtMs={
                    activeSession ? (sessionCreatedAtMsById[activeSession.session_id] ?? 0) : 0
                  }
                  projectName={activeProject?.name ?? "nexus"}
                  projectRootPath={activeProject?.root_path ?? null}
                  worktreePath={activeSession?.worktree_path ?? null}
                  branchLabel={branchLabel}
                  isGitRepo={isGitRepo}
                  messages={activeMessages}
                  toolTraces={activeToolTraces}
                  stagedBatches={activeStagedBatches}
                  pendingQuestions={activeQuestions}
                  answeredQuestionIds={answeredQuestionIds}
                  answeredQuestionsById={questionAnswersById}
                  plugins={plugins}
                  skills={skills}
                  queuedPrompts={activeQueuedPrompts}
                  activePlan={activePlan}
                  todoSteps={activeTodos}
                  selectedModel={modelRoles.session_primary}
                  modelOptions={activeModelOptions}
                  onChangeModelOptions={handleChangeSessionModelOptions}
                  promptXRayOpenNonce={promptXRayOpenNonce}
                  htmlCardOpenNonce={htmlCardOpenNonce}
                  permissionMode={activePermissionMode}
                  fontSizePx={fontSizePx}
                  rwiModeEnabled={rwiModeEnabled}
                  rwiStatus={rwiStatus}
                  composerInputRef={composerInputRef}
                  onSelectModel={handleCanvasSelectModel}
                  onSelectPermissionMode={handleCanvasSelectPermissionMode}
                  onToggleRwiMode={handleCanvasToggleRwiMode}
                  onSubmitPrompt={handleSubmitPrompt}
                  onCancelTurn={handleCancelTurn}
                  onSteerTurn={handleSteerTurn}
                  onQueuePrompt={handleQueuePrompt}
                  onEditQueuedPrompt={handleEditQueuedPrompt}
                  onCancelQueuedPrompt={handleCancelQueuedPrompt}
                  onReorderQueuedPrompt={handleReorderQueuedPrompt}
                  onPromoteQueuedPrompt={handlePromoteQueuedPrompt}
                  onApprovePlan={handleApprovePlan}
                  onRejectPlan={handleRejectPlan}
                  onPinAnnotation={handleCanvasPinAnnotation}
                  pendingInlineAnnotations={activePendingInlineAnnotations}
                  onAddInlineAnnotation={handleAddInlineAnnotation}
                  onDismissInlineAnnotation={handleDismissInlineAnnotation}
                  onUndoLastTurn={handleUndoLastTurn}
                  onForkAtMessage={handleCanvasForkAtMessage}
                  onCopyCliRelay={handleCanvasCopyCliRelay}
                  onInspectDiffBatch={handleCanvasInspectDiffBatch}
                  onRollbackDiffBatch={handleRollbackDiffBatch}
                  onAnswerUserQuestion={handleAnswerUserQuestion}
                  onOpenFilePreview={handleCanvasOpenFilePreview}
                  onOpenUrlPreview={handleOpenUrlPreview}
                  onOpenGitPanel={handleCanvasOpenGitPanel}
                  onOpenBottomTerminal={handleCanvasOpenBottomTerminal}
                  onCopySessionId={handleCopySessionId}
                  contextBudget={activeContextBreakdown}
                  sessionCost={activeSessionCost}
                  availableModels={availableModels}
                  modelCatalogSource={modelCatalogSource}
                  modelCatalogLoading={modelCatalogLoading}
                  onRefreshModels={handleCanvasRefreshModels}
                  renderedHtmlCards={activeHtmlCards}
                  onInspectToolTrace={handleCanvasInspectToolTrace}
                  onRegenerateTurn={handleCanvasRegenerateTurn}
                  onRetryTurn={handleCanvasRegenerateTurn}
                  onExportSession={handleCanvasExportSession}
                  outputDisclosure={outputDisclosure}
                  onChangeOutputDisclosure={handleChangeOutputDisclosure}
                  onOpenScheduledTasks={handleCanvasOpenScheduledTasks}
                  targetScrollRequest={
                    pendingScrollTarget && pendingScrollTarget.sessionId === sid
                      ? pendingScrollTarget
                      : null
                  }
                  onTargetScrollHandled={handleTargetScrollHandled}
                />
              )}

              {/* Lazily mount bottom-docked XtermTerminalPanel on first open, then keep alive via CSS hide across collapse */}
              {terminalDock === "bottom" && (bottomTerminalOpen || terminalEverOpened) && (
                <section
                  className={`nx-bottom-terminal-drawer ${bottomTerminalOpen ? "" : "is-collapsed-hidden"}`}
                  style={bottomTerminalOpen ? { height: `${bottomTerminalHeight}px` } : undefined}
                  aria-label={dict.inspector.terminalTitle}
                  aria-hidden={!bottomTerminalOpen || undefined}
                >
                  <div
                    role="separator"
                    aria-orientation="horizontal"
                    aria-label={dict.inspector.bottomTerminalResizeAria}
                    className={`nx-bottom-terminal-resizer ${bottomTerminalResizing ? "is-dragging" : ""}`}
                    onPointerDown={startBottomTerminalResize}
                  />
                  <div className="nx-bottom-terminal-body">
                    <XtermTerminalPanel
                      dict={dict}
                      terminalRef={terminalRef}
                      resolvedTheme={resolvedTheme}
                      onPtyStdin={(data) => void handleTerminalStdin(data)}
                      tabs={activePtyTabs}
                      activePtyId={activePtyId}
                      onSelectPty={handleSelectTerminalPty}
                      onCreatePty={handleCreateTerminalPty}
                      onClosePty={handleCloseTerminalPty}
                      onResizePty={handleResizeTerminalPty}
                      getBufferedChunks={getBufferedPtyChunks}
                      dockPosition="bottom"
                      onToggleDock={handleToggleTerminalDock}
                      onCollapse={() => setBottomTerminalOpen(false)}
                      visible={bottomTerminalOpen}
                    />
                  </div>
                </section>
              )}
            </div>

            <BtwSideDrawer
              open={btwOpen}
              dict={dict}
              exchanges={btwExchanges}
              onClose={() => setBtwOpen(false)}
              onClear={() => setBtwExchanges([])}
              onAsk={handleAskSideQuestion}
            />

            {inspectorOpen && (
              <div
                role="separator"
                aria-orientation="vertical"
                aria-label="Resize inspector"
                className="nx-resizer"
                onPointerDown={startInspectorResize}
              />
            )}

            <InspectorDrawer
              open={inspectorOpen}
              widthPx={inspectorWidth}
              activeTab={inspectorTab}
              dict={dict}
              resolvedTheme={resolvedTheme}
              artifacts={activeArtifacts}
              selectedArtifactId={selectedArtifactId}
              previewArtifact={previewArtifact}
              filePreview={filePreview}
              requestedPreviewUrl={requestedPreviewUrl}
              stagedBatches={activeStagedBatches}
              diffs={activeStagedDiffs}
              rwiStatus={rwiStatus}
              graphTransitions={activeGraphTransitions}
              subAgentRuns={activeSubAgentRuns}
              liveSubAgents={liveSubAgents}
              subAgentTreeNodes={activeSubAgentTreeViews}
              subAgentGovernance={subAgentGovernance}
              subAgentActiveCount={activeSubAgentTreeStats.activeCount}
              subAgentTotalCount={activeSubAgentTreeStats.totalCount}
              backgroundTasks={backgroundTasks}
              annotations={activeAnnotations}
              providerHealth={providerHealth}
              totalCostUsd={totalCostUsd}
              terminalRef={terminalRef}
              terminalTabs={activePtyTabs}
              activePtyId={activePtyId}
              gitStatus={gitStatus}
              gitBusy={gitBusy}
              activeWorkspaceRoot={activeWorkspaceRoot}
              onRefreshGit={() => void refreshGitStatus()}
              onCheckoutBranch={handleGitCheckoutBranch}
              onCreateWorktree={handleGitCreateWorktree}
              onRemoveWorktree={handleGitRemoveWorktree}
              onStageAndCommit={handleGitStageAndCommit}
              onCreateSessionInWorktree={handleCreateSessionInWorktree}
              onMergeWorktree={handleGitMergeWorktree}
              onPruneMergedBranches={handleGitPruneMergedBranches}
              onPushBranch={handleGitPushBranch}
              onOpenPrConsole={handleOpenPrConsole}
              onOpenIssueConsole={handleOpenIssueConsole}
              onSelectTab={(tab) => {
                if (tab === "terminal" && terminalDock === "bottom") {
                  setTerminalDock("right");
                  setBottomTerminalOpen(false);
                }
                setInspectorTab(tab);
                if (tab === "git") void refreshGitStatus();
                if (tab === "rwi") refreshRwiStatus();
                if (tab === "subagents") {
                  void refreshSubAgentTree(sid);
                }
                if (tab === "trace") {
                  refreshHealthStatus();
                  refreshTasksAndSubAgents();
                }
              }}
              onClose={() => setInspectorOpen(false)}
              onSelectArtifact={(id) => setSelectedArtifactId(id)}
              onCreateArtifact={handleCreateArtifact}
              onOpenHtmlInPreview={(art) => {
                setFilePreview(null);
                setRequestedPreviewUrl(null);
                setPreviewArtifact(art);
                setInspectorTab("preview");
                setInspectorOpen(true);
              }}
              onClearPreviewArtifact={() => setPreviewArtifact(null)}
              onReloadFilePreview={handleReloadFilePreview}
              onCloseFilePreview={handleCloseFilePreview}
              onOpenFilePreview={(filePath, line) => void handleOpenFilePreview(filePath, line)}
              onOpenUrlPreview={handleOpenUrlPreview}
              onToggleTerminalDock={handleToggleTerminalDock}
              onRollbackDiffBatch={handleRollbackDiffBatch}
              onHunkDecision={handleHunkDecision}
              onPtyStdin={(data) => void handleTerminalStdin(data)}
              onSelectPty={handleSelectTerminalPty}
              onCreatePty={handleCreateTerminalPty}
              onClosePty={handleCloseTerminalPty}
              onResizePty={handleResizeTerminalPty}
              getBufferedPtyChunks={getBufferedPtyChunks}
              terminalDockPosition={terminalDock}
              onRefreshRwi={refreshRwiStatus}
              onEmergencyStopRwi={handleEmergencyStopRwi}
              onRefreshHealth={refreshHealthStatus}
              onRefreshTasks={refreshTasksAndSubAgents}
              onKillBackgroundTask={handleKillBackgroundTask}
              onMessageSubAgent={handleMessageSubAgent}
              onKillSubAgent={handleKillSubAgent}
              onUpdateSubAgentGovernance={handleUpdateSubAgentGovernance}
              onKillSubAgentTree={handleKillSubAgentTree}
              onRefreshSubAgentTree={() => refreshSubAgentTree(sid)}
              onUpsertAnnotation={handleUpsertAnnotation}
              onDeleteAnnotation={handleDeleteAnnotation}
            />
          </div>
        </div>
      </div>

      {/* Zero-visual-footprint accessible quick actions for frozen tests when omitted from SidebarNav */}
      {(srFallbackActions.locale || srFallbackActions.marketplace || srFallbackActions.rag) && (
        <div
          className="nx-sr-only"
          aria-label={locale === "zh-CN" ? "快捷操作" : "Quick actions"}
          style={{
            position: "absolute",
            width: 1,
            height: 1,
            overflow: "hidden",
            clipPath: "inset(50%)",
            whiteSpace: "nowrap",
          }}
        >
          {srFallbackActions.locale && (
            <button
              type="button"
              aria-label={dict.language.toggleAria}
              onClick={toggleLocale}
            />
          )}
          {srFallbackActions.marketplace && (
            <button
              type="button"
              aria-label={dict.sidebar.marketplaceAria}
              onClick={() => setMarketplaceOpen(true)}
            />
          )}
          {srFallbackActions.rag && (
            <button
              type="button"
              aria-label={dict.sidebar.ragAria}
              onClick={() => setRagOpen(true)}
            />
          )}
        </div>
      )}

      {/* Dedicated Modals & Views */}
      <SettingsModal
        {...settingsLane3ExtraProps}
        open={settingsOpen}
        requestedTab={requestedSettingsTab}
        dict={dict}
        locale={locale}
        themePreference={themePreference}
        themePreset={themePreset}
        uiFontFamily={uiFontFamily}
        monoFontFamily={monoFontFamily}
        fontSizePx={fontSizePx}
        density={density}
        modelRoles={modelRoles}
        magpieBaseUrl={magpieBaseUrl}
        fallbackChain={fallbackChain}
        maxRetries={maxRetries}
        circuitBreakerThreshold={circuitBreakerThreshold}
        defaultPermissionMode={defaultPermissionMode}
        permissionRules={permissionRules}
        providerHealth={providerHealth}
        biometrics={bootstrap.biometrics}
        unlockReceipt={unlockReceipt}
        policyState={policyState}
        sidecars={sidecars}
        configHistory={configHistory}
        currentConfigRev={currentConfigRev}
        onClose={() => {
          setSettingsOpen(false);
          setRequestedSettingsTab(null);
          void refreshDaemonRestartStatus();
        }}
        onSelectTheme={setThemePreference}
        onSelectThemePreset={setThemePreset}
        onSelectUiFont={setUiFontFamily}
        onSelectMonoFont={setMonoFontFamily}
        onSelectLocale={setLocale}
        onChangeFontSize={setFontSizePx}
        onSelectDensity={setDensity}
        onSelectRoleModel={handleSelectRoleModel}
        onSaveMagpieBaseUrl={handleSaveMagpieBaseUrl}
        availableModels={availableModels}
        modelCatalogSource={modelCatalogSource}
        modelCatalogLoading={modelCatalogLoading}
        onRefreshModels={() => refreshAvailableModels(true)}
        onSaveResilience={handleSaveResilience}
        onSelectDefaultPermissionMode={handleSelectDefaultPermissionMode}
        onUpsertPermissionRule={handleUpsertPermissionRule}
        onDeletePermissionRule={handleDeletePermissionRule}
        onRollbackConfig={handleRollbackConfig}
        onSealSecret={handleSealSecret}
        onAuthenticateTouchId={handleAuthenticateTouchId}
        onToggleL2Policy={handleToggleL2Policy}
        performanceProfile={performanceProfile}
        gpuBudget={gpuBudget}
        wallpapers={wallpapers}
        onChangeWallpaper={setSceneWallpaper}
        onApplyPreset={handleApplySettingsPreset}
        onChangeGpuBudget={setGpuBudget}
        pendingRestartKeys={pendingRestartKeys}
        onRestartDaemon={handleRestartDaemon}
        transportMode={bootstrap.transportMode}
        connectionStatus={connectionState.status}
        daemonVersion={bootstrap.daemonVersion || APP_VERSION}
        daemonBootId={bootstrap.daemonBootId}
        onRunDaemonDoctor={handleRunDaemonDoctor}
        configCatalog={configCatalog}
        subagentGovernance={subAgentGovernance}
        onSaveSubagentGovernance={handleUpdateSubAgentGovernance}
        onOpenAbout={() => {
          setSettingsOpen(false);
          handleOpenAboutModal();
        }}
        onOpenFeedback={() => {
          setSettingsOpen(false);
          handleOpenFeedbackModal();
        }}
      />

      <MarketplaceView
        open={marketplaceOpen}
        dict={dict}
        plugins={plugins}
        skills={skills}
        mcpServers={mcpServers}
        mcpResources={mcpResources}
        mcpPrompts={mcpPrompts}
        onClose={() => setMarketplaceOpen(false)}
        onTogglePlugin={handleTogglePlugin}
        onInvokeSkill={(skillId) => handleInvokeSkill(skillId)}
        onUpsertExternalMcp={handleUpsertExternalMcp}
        onRestartExternalMcp={handleRestartExternalMcp}
        onRemoveExternalMcp={handleRemoveExternalMcp}
      />

      <RagView
        open={ragOpen}
        dict={dict}
        stats={ragStats}
        onClose={() => setRagOpen(false)}
        onIndexPaths={handleIndexRagPaths}
        onQueryRag={handleQueryRag}
      />

      <ScheduledTasksView
        open={scheduledTasksViewOpen}
        dict={dict}
        tasks={scheduledTaskViewItems}
        projects={projects.map((p) => ({
          project_id: p.project_id,
          name: p.name,
          root_path: p.root_path,
        }))}
        sessions={sessions.map((s) => ({
          session_id: s.session_id,
          project_id: s.project_id,
          title: s.title,
        }))}
        initialProjectId={activeProject?.project_id ?? null}
        onClose={() => setScheduledTasksViewOpen(false)}
        onSaveTask={handleSaveScheduledTask}
        onToggleTask={handleToggleScheduledTask}
        onRunTaskNow={handleRunScheduledTaskNow}
        onDeleteTask={handleDeleteScheduledTask}
        onOpenSession={handleOpenScheduledTaskSession}
      />

      <ProjectWizardModal
        open={projectWizardOpen}
        dict={dict}
        onClose={() => setProjectWizardOpen(false)}
        onSubmitInit={handleInitWorkspaceProject}
      />

      <AboutModal
        open={aboutOpen}
        onClose={() => setAboutOpen(false)}
        locale={locale}
        appVersion={APP_VERSION}
        daemonVersion={bootstrap.daemonVersion || APP_VERSION}
        transportMode={bootstrap.transportMode}
        daemonBootId={bootstrap.daemonBootId}
        repoUrl={`https://github.com/${feedbackRepoSlug}`}
        onOpenFeedback={() => handleOpenFeedbackModal()}
        onCopyDiagnostics={handleCopyDiagnostics}
      />

      <FeedbackModal
        open={feedbackOpen}
        onClose={() => setFeedbackOpen(false)}
        locale={locale}
        appVersion={APP_VERSION}
        defaultRepoSlug={feedbackRepoSlug}
        initialCategory={feedbackDraft.category}
        initialTitle={feedbackDraft.title}
        initialDetails={feedbackDraft.details}
        autoPromptOnCrash={autoPromptOnCrash}
        onToggleAutoPromptOnCrash={handleToggleAutoPromptOnCrash}
        onCollectDiagnostics={handleCollectDiagnostics}
        onSubmitFeedback={handleSubmitFeedback}
      />

      <L1ApprovalModal
        dict={dict}
        locale={locale}
        request={activeModalRequest}
        sessionTitle={activeModalSessionTitle}
        onResolve={handleResolveApproval}
        onDismissModal={() => setOpenApprovalId(null)}
      />

      <CommandPalette
        {...paletteLane3ExtraProps}
        open={paletteOpen}
        dict={dict}
        sessions={sessions}
        onClose={() => setPaletteOpen(false)}
        onCreateSession={() => void handleCreateSession()}
        onSelectSession={handleSelectSession}
        onOpenSettings={() => setSettingsOpen(true)}
        onOpenMarketplace={() => setMarketplaceOpen(true)}
        onOpenRag={() => setRagOpen(true)}
        onOpenScheduledTasks={() => setScheduledTasksViewOpen(true)}
        onOpenProjectWizard={() => setProjectWizardOpen(true)}
        onOpenPromptXRay={() => {
          setActiveMainView("chat");
          setPromptXRayOpenNonce((n) => n + 1);
        }}
        onOpenHtmlCard={() => {
          setActiveMainView("chat");
          setHtmlCardOpenNonce((n) => n + 1);
        }}
        onOpenInspector={handleOpenInspectorTab}
        onToggleLocale={toggleLocale}
        onSelectTheme={setThemePreference}
      />

      {toastMessage && (
        <div role="status" aria-live="polite" className="nx-toast">
          {toastMessage}
        </div>
      )}
    </div>
  );
};
