import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  AtSign,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Circle,
  ClipboardList,
  Compass,
  Copy,
  Download,
  Edit3,
  ExternalLink,
  Eye,
  FileCode2,
  FileDiff,
  GitBranch,
  GitFork,
  Globe,
  Image as ImageIcon,
  ListOrdered,
  Loader2,
  Monitor,
  Paperclip,
  PenTool,
  Pin,
  RefreshCw,
  RotateCcw,
  Shield,
  ShieldAlert,
  ShieldCheck,
  Slash,
  SlidersHorizontal,
  Square,
  Terminal,
  Trash2,
  Undo2,
  X,
  XCircle,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import { MODEL_OPTIONS, type Dictionary, type StarterPromptItem } from "../lib/i18n";
import { useWkWebViewImeGuard } from "../lib/imeGuard";
import {
  formatDateDividerLabel,
  formatDetailedDateTime,
  formatFullDateTime,
  formatMessageTime,
  getLocalDayKey,
} from "../lib/timeFormat";
import {
  formatDurationMsCompact,
  formatToolStepPresentation,
} from "../lib/toolPresentation";
import {
  buildWorkGroupProjection,
  coalesceTurnChangeSummary,
} from "../lib/workGroups";
import {
  captureViewportAnchor,
  createInitialScrollMachine,
  reduceScrollMachine,
  restoreViewportAnchor,
  type ScrollMachineSnapshot,
} from "../lib/scrollMachine";
import { useAppearance } from "../lib/useAppearance";
import { nexusBridge } from "../lib/tauriBridge";
import type {
  ComputerUseSubstrateStatus,
  ContextWindowBreakdown,
  ModelOptionSchema,
  PermissionMode,
  PlanDraftRecord,
  PluginStatusSummary,
  PromptAttachment,
  QueuedPromptRecord,
  SessionCostSummary,
  SessionStatus,
  SkillSummary,
  StagedDiffBatchSummary,
  TodoStepItem,
  ToolCallTrace,
  ToolIconRuntimeMeta,
  UserQuestionAnswer,
  UserQuestionRequest,
} from "../lib/wireProtocol";
import { AskUserQuestionCard } from "./AskUserQuestionCard";
import {
  MarkdownProse,
  parseWorkspaceFileRef,
  sanitizeAssistantText,
  type MarkdownInlineContext,
} from "./MarkdownProse";
import { GlassSelect } from "./GlassSelect";
import { NexusLogo } from "./NexusLogo";
import { SessionDetailCard } from "./SessionDetailCard";
import { SessionMinimap, type SessionMinimapEntry } from "./SessionMinimap";
import { WallpaperLayer } from "./WallpaperLayer";

export interface ConversationMessage {
  id: string;
  role: "user" | "assistant";
  content: string;
  thinking?: string;
  stateRev: number;
  ledgerSeq?: number;
  createdAtMs?: number;
  streaming?: boolean;
  toolTraces?: ToolCallTrace[];
  timeline?: TurnTimelineItem[];
}

export type TurnTimelineItem =
  | {
      kind: "thinking";
      id: string;
      text: string;
      superstep?: number;
      segmentId?: string;
      durationMs?: number;
      streaming?: boolean;
    }
  | {
      kind: "assistant_text";
      id: string;
      text: string;
      superstep?: number;
      segmentId?: string;
      isFinal?: boolean;
      streaming?: boolean;
    }
  | {
      kind: "tool_group";
      id: string;
      callIds: string[];
      superstep?: number;
    }
  | {
      kind: "turn_error";
      id: string;
      code: string;
      message: string;
      segmentId?: string;
      streaming?: boolean;
    }
  | {
      kind: "phase_checkpoint";
      id: string;
      phase: string;
      summary: string;
      completedSteps: string[];
      nextFocus?: string | null;
      segmentId?: string;
      streaming?: boolean;
    }
  | {
      kind: "course_correction";
      id: string;
      reason: string;
      action: string;
      guidance: string;
      segmentId?: string;
      streaming?: boolean;
    };

function legacyTimelineForMessage(message: ConversationMessage): TurnTimelineItem[] {
  const timeline: TurnTimelineItem[] = [];
  if (message.thinking) {
    timeline.push({ kind: "thinking", id: `${message.id}:thinking`, text: message.thinking, streaming: message.streaming });
  }
  if (message.content) {
    timeline.push({ kind: "assistant_text", id: `${message.id}:assistant`, text: message.content, streaming: message.streaming });
  }
  return timeline;
}

export interface PendingInlineAnnotation {
  id: string;
  quote: string;
  note: string;
  guidance: string;
  status: "pending" | "injected";
  createdAt: number;
}

export function formatInlineAnnotationGuidance(
  quote: string,
  note: string,
  isEn: boolean
): string {
  const cleanQuote = quote.replace(/\s+/g, " ").trim().slice(0, 180);
  const cleanNote = note.trim();
  if (isEn) {
    return `[User Inline Annotation] Regarding "${cleanQuote}": ${cleanNote}`;
  }
  return `[用户划词批注] 针对内容「${cleanQuote}」的批注：${cleanNote}`;
}

interface InlineSelectionAnchor {
  quote: string;
  pillX: number;
  pillY: number;
  popoverX: number;
  popoverY: number;
  below: boolean;
}

export interface SessionModelOptions {
  reasoning_effort: string;
  service_tier: string;
  verbosity: string;
}

export const DEFAULT_SESSION_MODEL_OPTIONS: SessionModelOptions = {
  reasoning_effort: "medium",
  service_tier: "default",
  verbosity: "medium",
};

function formatEffortOptionLabel(option: string, isEn: boolean): string {
  const lower = option.trim().toLowerCase();
  if (isEn) {
    if (lower === "low") return "Low";
    if (lower === "medium") return "Medium";
    if (lower === "high") return "High";
    if (lower === "xhigh") return "XHigh";
    return option;
  }
  switch (lower) {
    case "low":
      return "低";
    case "medium":
      return "中";
    case "high":
      return "高";
    case "xhigh":
    case "max":
      return "极高";
    default:
      return option;
  }
}

function formatVerbosityOptionLabel(option: string, isEn: boolean): string {
  const lower = option.trim().toLowerCase();
  if (isEn) {
    if (lower === "low") return "Low";
    if (lower === "medium") return "Medium";
    if (lower === "high") return "High";
    return option;
  }
  switch (lower) {
    case "low":
      return "简略";
    case "medium":
      return "适中";
    case "high":
      return "详尽";
    default:
      return option;
  }
}

export interface ConversationCanvasProps {
  dict: Dictionary;
  sessionId: string;
  sessionStatus: SessionStatus;
  sessionUpdatedAtMs?: number;
  sessionCreatedAtMs?: number;
  projectName: string;
  projectRootPath: string | null;
  worktreePath?: string | null;
  branchLabel: string;
  isGitRepo?: boolean;
  messages: ConversationMessage[];
  toolTraces: ToolCallTrace[];
  stagedBatches: StagedDiffBatchSummary[];
  pendingQuestions: UserQuestionRequest[];
  answeredQuestionIds: string[];
  answeredQuestionsById?: Record<string, UserQuestionAnswer[]>;
  plugins: PluginStatusSummary[];
  skills: SkillSummary[];
  queuedPrompts: QueuedPromptRecord[];
  activePlan: PlanDraftRecord | null;
  todoSteps: TodoStepItem[];
  selectedModel: string;
  modelOptions?: SessionModelOptions;
  onChangeModelOptions?: (next: SessionModelOptions) => void;
  promptXRayOpenNonce?: number;
  htmlCardOpenNonce?: number;
  permissionMode: PermissionMode;
  fontSizePx: number;
  rwiModeEnabled: boolean;
  rwiStatus: ComputerUseSubstrateStatus | null;
  composerInputRef: React.RefObject<HTMLTextAreaElement | null>;
  onSelectModel: (modelId: string) => void;
  onSelectPermissionMode: (mode: PermissionMode) => void;
  onToggleRwiMode: () => void;
  onSubmitPrompt: (
    prompt: string,
    opts?: { enableRwi?: boolean; attachments?: PromptAttachment[] }
  ) => Promise<void>;
  onCancelTurn: () => Promise<void>;
  onSteerTurn: (guidance: string) => Promise<void>;
  onQueuePrompt: (prompt: string, attachments?: PromptAttachment[]) => Promise<void>;
  onEditQueuedPrompt: (queueId: string, prompt: string) => Promise<void>;
  onCancelQueuedPrompt: (queueId: string) => Promise<void>;
  onReorderQueuedPrompt: (queueId: string, beforeQueueId?: string | null) => Promise<void>;
  onPromoteQueuedPrompt: (queueId: string) => Promise<void>;
  onApprovePlan: (planId: string, targetMode: PermissionMode) => Promise<void>;
  onRejectPlan: (planId: string, feedback: string) => Promise<void>;
  onPinAnnotation: (text: string) => Promise<void>;
  pendingInlineAnnotations?: PendingInlineAnnotation[];
  onAddInlineAnnotation?: (quote: string, note: string) => Promise<void>;
  onDismissInlineAnnotation?: (annotationId: string) => void;
  onUndoLastTurn: () => Promise<void>;
  onForkAtMessage: (ledgerSeq?: number) => void;
  /** @deprecated Kept optional solely for frozen parity test compatibility; no longer used. */
  onSaveMessageAsArtifact?: (content: string) => void;
  onCopyCliRelay: () => void;
  onInspectDiffBatch: (batchId: string) => void;
  onRollbackDiffBatch: (batchId: string) => Promise<void>;
  onAnswerUserQuestion: (
    sessionId: string,
    questionId: string,
    answers: UserQuestionAnswer[]
  ) => Promise<void>;
  onOpenFilePreview?: (filePath: string, line?: number) => void;
  onOpenUrlPreview?: (url: string) => void;
  onOpenGitPanel?: () => void;
  onOpenBottomTerminal?: () => void;
  onCopySessionId?: (sessionId: string) => void;
  contextBudget?: ContextWindowBreakdown | null;
  sessionCost?: SessionCostSummary | null;
  availableModels?: ModelOptionSchema[];
  modelCatalogSource?: "live" | "fallback";
  modelCatalogLoading?: boolean;
  onRefreshModels?: () => Promise<void> | void;
  renderedHtmlCards?: { id: string; title: string; html: string; height: number }[];
  onInspectToolTrace?: (trace: ToolCallTrace) => void;
  onRegenerateTurn?: (promptText: string, ledgerSeq?: number) => Promise<void> | void;
  onRetryTurn?: (promptText: string, ledgerSeq?: number) => Promise<void> | void;
  onExportSession?: () => Promise<void> | void;
  targetScrollRequest?: { sessionId: string; ledgerSeq: number; nonce: number } | null;
  onTargetScrollHandled?: (nonce: number) => void;
  outputDisclosure?: "compact" | "balanced" | "verbose";
  onChangeOutputDisclosure?: (level: "compact" | "balanced" | "verbose") => void;
  onOpenScheduledTasks?: () => void;
}

const PERMISSION_MODES: ReadonlyArray<PermissionMode> = [
  "plan",
  "ask",
  "auto_edit",
  "full_access",
];
const htmlCardsBySession = new Map<string, { id: string; title: string; html: string; height: number }[]>();
const toolIconMetaCache = new Map<string, ToolIconRuntimeMeta>();
const toolIconInFlight = new Map<string, Promise<ToolIconRuntimeMeta>>();

function buildToolIconCacheKey(trace: ToolCallTrace, workspaceRoot: string | null): string {
  const argsSlice = (trace.arguments_preview ?? "").slice(0, 180);
  const summarySlice = (trace.summary ?? "").slice(0, 120);
  return `${trace.tool_name}::${workspaceRoot ?? ""}::${argsSlice}::${summarySlice}`;
}
function formatModelContextWindow(tokens: number): string {
  if (tokens >= 1_000_000) return `${Math.round(tokens / 1_000_000)}M`;
  if (tokens >= 1000) return `${Math.round(tokens / 1000)}K`;
  return String(tokens);
}
function bridgeHtmlTheme(html: string, theme: "dark" | "light"): string {
  const dark = theme === "dark";
  const style = `<style>:root{color-scheme:${theme};--nx-fg-primary:${dark ? "#eceef2" : "#14171f"};--nx-canvas-bg:${dark ? "#111317" : "#ffffff"};--nx-accent:${dark ? "#5c9bff" : "#0066cc"};--nx-border:${dark ? "rgba(255,255,255,.12)" : "rgba(0,0,0,.12)"}}html,body{min-height:100%;margin:0;background:var(--nx-canvas-bg);color:var(--nx-fg-primary);font-family:-apple-system,BlinkMacSystemFont,sans-serif}body{overflow:auto}</style>`;
  return /<head(?:\s[^>]*)?>/i.test(html) ? html.replace(/<head(?:\s[^>]*)?>/i, (tag) => `${tag}${style}`) : `<!doctype html><html><head>${style}</head><body>${html}</body></html>`;
}

type InlineRenderContext = MarkdownInlineContext;

const BUILTIN_SLASH_COMMANDS: ReadonlyArray<{ id: string; descZh: string; descEn: string }> = [
  { id: "/plan", descZh: "只读调研与架构方案规划", descEn: "Read-only research & architecture plan" },
  { id: "/btw", descZh: "边路提问（不污染主会话账本）", descEn: "Ephemeral side question (0 ledger writes)" },
  { id: "/compact", descZh: "立即压缩历史上下文并保留固定约束", descEn: "Compact context while keeping pinned rules" },
  { id: "/undo", descZh: "撤销最近一轮改动与文件状态", descEn: "Undo last turn edits and ledger point" },
  { id: "/goal", descZh: "启动带验证命令的自主目标闭环", descEn: "Start autonomous verified goal loop" },
  { id: "/skill", descZh: "激活本地 SKILL.md 技能指令", descEn: "Invoke an installed SKILL.md skill" },
  { id: "/review", descZh: "审阅当前分支改动与安全边界", descEn: "Review current branch diff & boundaries" },
  { id: "/diff", descZh: "检查 2PC 暂存补丁与回滚状态", descEn: "Inspect 2PC staged patches & rollback" },
  { id: "/rag", descZh: "使用本地混合 RAG 检索知识库", descEn: "Query local Hybrid RAG knowledge base" },
  { id: "/preview", descZh: "生成并在内置浏览器预览 HTML/UI", descEn: "Generate & open HTML/UI in Builtin Preview" },
  { id: "/test", descZh: "运行工作区测试并诊断失败原因", descEn: "Run workspace test suite & diagnose failures" },
];

function renderPlainSegmentWithRefs(
  segment: string,
  keyPrefix: string,
  ctx?: InlineRenderContext
): React.ReactNode[] {
  const out: React.ReactNode[] = [];
  const refRe =
    /(https?:\/\/[^\s<>)[\]"']+)|((?:[a-zA-Z0-9._-]+\/)+[a-zA-Z0-9._-]+\.(?:tsx?|jsx?|mjs|cjs|rs|py|pyi|json|jsonc|css|scss|less|html?|md|mdx|toml|ya?ml|sh|bash|zsh|sql|swift|kt|go|c|h|cc|cpp|hpp|xml|svg|lock|txt)(?::\d+(?::\d+)?|#L\d+(?:-L?\d+)?)?)/gi;
  let last = 0;
  let m: RegExpExecArray | null = null;
  let k = 0;

  while ((m = refRe.exec(segment)) !== null) {
    if (m.index > last) {
      out.push(segment.slice(last, m.index));
    }
    const urlMatch = m[1];
    const pathMatch = m[2];
    if (urlMatch) {
      const cleanedUrl = urlMatch.replace(/[.,;!?]+$/, "");
      const trailing = urlMatch.slice(cleanedUrl.length);
      out.push(
        <a
          key={`${keyPrefix}-url-${k++}`}
          href={cleanedUrl}
          className="nx-inline-link"
          rel="noopener noreferrer"
          aria-label={ctx?.dict.canvas.openUrlPreviewAria(cleanedUrl)}
          onClick={(e) => {
            if (ctx?.onOpenUrlPreview) {
              e.preventDefault();
              ctx.onOpenUrlPreview(cleanedUrl);
            }
          }}
        >
          <Globe size={11} strokeWidth={1.9} aria-hidden="true" />
          <span>{cleanedUrl}</span>
          <ExternalLink size={10} strokeWidth={1.9} aria-hidden="true" />
        </a>
      );
      if (trailing) out.push(trailing);
    } else if (pathMatch) {
      const parsed = parseWorkspaceFileRef(pathMatch);
      if (parsed) {
        out.push(
          <button
            key={`${keyPrefix}-fp-${k++}`}
            type="button"
            className="nx-file-ref-chip"
            title={ctx?.dict.canvas.openFilePreviewAria(parsed.path, parsed.line)}
            aria-label={ctx?.dict.canvas.openFilePreviewAria(parsed.path, parsed.line)}
            onClick={() => ctx?.onOpenFilePreview?.(parsed.path, parsed.line)}
          >
            <FileCode2 size={11} strokeWidth={1.85} aria-hidden="true" />
            <span>{pathMatch}</span>
          </button>
        );
      } else {
        out.push(pathMatch);
      }
    }
    last = refRe.lastIndex;
  }

  if (last < segment.length) {
    out.push(segment.slice(last));
  }
  return out;
}

function renderInlineMarkdown(text: string, ctx?: InlineRenderContext): React.ReactNode[] {
  const nodes: React.ReactNode[] = [];
  const tokenRe = /(`[^`\n]+`|\[[^\]]+\]\((https?:\/\/[^)\s]+)\)|\*\*[^*\n]+\*\*|\*[^*\n]+\*)/g;
  let last = 0;
  let m: RegExpExecArray | null = null;
  let k = 0;
  while ((m = tokenRe.exec(text)) !== null) {
    if (m.index > last) {
      nodes.push(...renderPlainSegmentWithRefs(text.slice(last, m.index), `seg-${k++}`, ctx));
    }
    const tok = m[0];
    if (tok.startsWith("`")) {
      const inner = tok.slice(1, -1);
      const parsedRef = parseWorkspaceFileRef(inner);
      if (parsedRef) {
        nodes.push(
          <button
            key={`fc-${k++}`}
            type="button"
            className="nx-file-ref-chip"
            title={ctx?.dict.canvas.openFilePreviewAria(parsedRef.path, parsedRef.line)}
            aria-label={ctx?.dict.canvas.openFilePreviewAria(parsedRef.path, parsedRef.line)}
            onClick={() => ctx?.onOpenFilePreview?.(parsedRef.path, parsedRef.line)}
          >
            <FileCode2 size={11} strokeWidth={1.85} aria-hidden="true" />
            <span>{inner}</span>
          </button>
        );
      } else {
        nodes.push(
          <code key={`ic-${k++}`} className="nx-inline-code">
            {inner}
          </code>
        );
      }
    } else if (tok.startsWith("[") && m[2]) {
      const label = tok.slice(1, tok.indexOf("]"));
      const url = m[2];
      nodes.push(
        <a
          key={`ml-${k++}`}
          href={url}
          className="nx-inline-link"
          rel="noopener noreferrer"
          aria-label={ctx?.dict.canvas.openUrlPreviewAria(url)}
          onClick={(e) => {
            if (ctx?.onOpenUrlPreview) {
              e.preventDefault();
              ctx.onOpenUrlPreview(url);
            }
          }}
        >
          <span>{label}</span>
          <ExternalLink size={10} strokeWidth={1.9} aria-hidden="true" />
        </a>
      );
    } else if (tok.startsWith("**")) {
      nodes.push(<strong key={`ib-${k++}`}>{tok.slice(2, -2)}</strong>);
    } else {
      nodes.push(<em key={`ie-${k++}`}>{tok.slice(1, -1)}</em>);
    }
    last = tokenRe.lastIndex;
  }
  if (last < text.length) {
    nodes.push(...renderPlainSegmentWithRefs(text.slice(last), `tail-${k++}`, ctx));
  }
  return nodes;
}

interface LiveStreamStatusPillProps {
  phase: "waiting" | "thinking" | "tool" | "generating";
  isEn: boolean;
}

const LiveStreamStatusPill: React.FC<LiveStreamStatusPillProps> = ({ phase, isEn }) => {
  const label =
    phase === "tool"
      ? isEn
        ? "Running tools…"
        : "执行工具中…"
      : phase === "generating"
        ? isEn
          ? "Generating…"
          : "正在生成…"
        : isEn
          ? "Thinking…"
          : "思考中…";

  return (
    <div
      className="nx-stream-tail"
      role="status"
      aria-live="polite"
      data-stream-phase={phase}
    >
      <span className="nx-stream-dot" aria-hidden="true" />
      <span className="nx-stream-status-text">{label}</span>
    </div>
  );
};

export interface ConversationTurn {
  id: string;
  turnIndex: number;
  userMessage: ConversationMessage | null;
  assistantMessages: ConversationMessage[];
  traces: ToolCallTrace[];
  isActive: boolean;
}

export const EMPTY_TRACES: ToolCallTrace[] = Object.freeze([]) as unknown as ToolCallTrace[];

export function buildConversationTurns(
  messages: ConversationMessage[],
  toolTraces: ToolCallTrace[],
  sessionStatus: SessionStatus,
  prevTurns?: readonly ConversationTurn[]
): ConversationTurn[] {
  const turns: ConversationTurn[] = [];
  let userCounter = 0;

  for (const msg of messages) {
    if (msg.role === "user") {
      userCounter += 1;
      turns.push({
        id: `turn-${userCounter}-${msg.id}`,
        turnIndex: userCounter,
        userMessage: msg,
        assistantMessages: [],
        traces: EMPTY_TRACES,
        isActive: false,
      });
    } else {
      if (turns.length === 0) {
        userCounter = 1;
        turns.push({
          id: `turn-1-${msg.id}`,
          turnIndex: 1,
          userMessage: null,
          assistantMessages: [msg],
          traces: EMPTY_TRACES,
          isActive: false,
        });
      } else {
        turns[turns.length - 1].assistantMessages.push(msg);
      }
    }
  }

  if (turns.length === 0 && toolTraces.length > 0) {
    turns.push({
      id: "turn-1-tools",
      turnIndex: 1,
      userMessage: null,
      assistantMessages: [],
      traces: EMPTY_TRACES,
      isActive: false,
    });
  }

  if (turns.length > 0 && toolTraces.length > 0) {
    for (const trace of toolTraces) {
      let targetTurn: ConversationTurn | undefined;

      // Priority 1: Explicit stable turnIndex recorded when trace was first observed
      if (typeof trace.turnIndex === "number" && trace.turnIndex > 0) {
        targetTurn =
          turns.find((t) => t.turnIndex === trace.turnIndex) ??
          turns[Math.min(trace.turnIndex - 1, turns.length - 1)];
      }

      // Priority 2: Ledger sequence ordering between turns
      if (!targetTurn && typeof trace.ledgerSeq === "number" && trace.ledgerSeq > 0) {
        for (let i = turns.length - 1; i >= 0; i -= 1) {
          const uSeq = turns[i].userMessage?.ledgerSeq;
          if (typeof uSeq === "number" && uSeq > 0 && uSeq <= trace.ledgerSeq) {
            targetTurn = turns[i];
            break;
          }
        }
      }

      // Priority 3: Fallback to latest turn (supports synthetic test fixtures)
      if (!targetTurn) {
        targetTurn = turns[turns.length - 1];
      }
      if (targetTurn.traces === EMPTY_TRACES) {
        targetTurn.traces = [trace];
      } else {
        targetTurn.traces.push(trace);
      }
    }
  }

  if (turns.length > 0) {
    const lastTurn = turns[turns.length - 1];
    lastTurn.isActive =
      sessionStatus === "running" ||
      lastTurn.assistantMessages.some((m) => Boolean(m.streaming)) ||
      lastTurn.traces.some((tr) => tr.status === "running" || tr.status === "pending");
  }

  // Preserve referential identity of unchanged completed turns (traces, assistantMessages, and turn object)
  // so AssistantMessageBlock React.memo is NEVER busted on historical turns while the active turn streams.
  if (prevTurns && prevTurns.length > 0) {
    const prevById = new Map<string, ConversationTurn>();
    for (const prev of prevTurns) {
      prevById.set(prev.id, prev);
    }
    for (let i = 0; i < turns.length; i += 1) {
      const nextTurn = turns[i];
      const prev = prevById.get(nextTurn.id);
      if (!prev) continue;
      if (
        nextTurn.traces !== EMPTY_TRACES &&
        prev.traces.length === nextTurn.traces.length &&
        prev.traces.every((tr, idx) => tr === nextTurn.traces[idx])
      ) {
        nextTurn.traces = prev.traces;
      }
      if (
        prev.assistantMessages.length === nextTurn.assistantMessages.length &&
        prev.assistantMessages.every((m, idx) => m === nextTurn.assistantMessages[idx])
      ) {
        nextTurn.assistantMessages = prev.assistantMessages;
      }
      if (
        prev.turnIndex === nextTurn.turnIndex &&
        prev.userMessage === nextTurn.userMessage &&
        prev.assistantMessages === nextTurn.assistantMessages &&
        prev.traces === nextTurn.traces &&
        prev.isActive === nextTurn.isActive
      ) {
        turns[i] = prev;
      }
    }
  }

  return turns;
}

interface AssistantMessageBlockProps {
  msg: ConversationMessage;
  dict: Dictionary;
  isEn: boolean;
  hasRunningTool: boolean;
  sessionId: string;
  inlineCtx: InlineRenderContext;
  thinkingOpen: boolean;
  expandedThinking: Record<string, boolean>;
  copied: boolean;
  pinned: boolean;
  canUndo: boolean;
  turnId: string;
  turnIndex: number;
  turnIsActive: boolean;
  turnTraces: ToolCallTrace[];
  disclosure: "compact" | "balanced" | "verbose";
  projectRootPath: string | null;
  resolvedToolIcons: Record<string, ToolIconRuntimeMeta>;
  expandedTurnActivity: Record<string, boolean>;
  expandedToolIds: Record<string, boolean>;
  userPromptForTurn?: string;
  onToggleThinking: (msgId: string) => void;
  onCopyMessage: (msgId: string, content: string) => void;
  onForkAtMessage: (ledgerSeq?: number) => void;
  onPinMessage: (msgId: string, content: string) => void;
  onUndoLastTurn: () => Promise<void>;
  onCopyCliRelay: () => void;
  onToggleTurnActivity: (turnId: string, nextOpen: boolean) => void;
  onToggleToolId: (callId: string) => void;
  onOpenFilePreview?: (filePath: string, line?: number) => void;
  onOpenUrlPreview?: (url: string) => void;
  onInspectToolTrace?: (trace: ToolCallTrace) => void;
  onRegenerateTurn?: (promptText: string, ledgerSeq?: number) => Promise<void> | void;
  onRetryTurn?: (promptText: string, ledgerSeq?: number) => Promise<void> | void;
  onExportSession?: () => Promise<void> | void;
  targetScrollRequest?: { sessionId: string; ledgerSeq: number; nonce: number } | null;
  onTargetScrollHandled?: (nonce: number) => void;
  outputDisclosure?: "compact" | "balanced" | "verbose";
  onChangeOutputDisclosure?: (level: "compact" | "balanced" | "verbose") => void;
  onOpenScheduledTasks?: () => void;
}

const ThinkingBlock: React.FC<{
  item: Extract<TurnTimelineItem, { kind: "thinking" }>;
  dict: Dictionary;
  inlineCtx?: MarkdownInlineContext;
  expanded: boolean;
  onToggle: () => void;
}> = ({ item, dict, inlineCtx, expanded, onToggle }) => {
  const preview = item.text.replace(/\s+/g, " ").trim();
  const duration = typeof item.durationMs === "number" ? formatDurationMsCompact(item.durationMs) : null;
  return (
    <div className="nx-thinking-block" data-minimap-id={`timeline:${item.id}`}>
      <button
        type="button"
        aria-expanded={expanded}
        className="nx-thinking-toggle"
        onClick={onToggle}
        {...axProps(`nx-thinking-toggle-${item.id}`, dict.canvas.reasoningDisclosure)}
      >
        <span
          className={`nx-thinking-state-dot ${item.streaming ? "is-streaming" : ""}`}
          style={{ flexShrink: 0 }}
          aria-hidden="true"
        />
        {expanded ? (
          <ChevronDown size={13} strokeWidth={1.75} style={{ flexShrink: 0 }} aria-hidden="true" />
        ) : (
          <ChevronRight size={13} strokeWidth={1.75} style={{ flexShrink: 0 }} aria-hidden="true" />
        )}
        <span
          className="nx-thinking-label whitespace-nowrap shrink-0"
          style={{ whiteSpace: "nowrap", flexShrink: 0 }}
        >
          {dict.canvas.reasoningDisclosure}
        </span>
        {duration && (
          <span
            className="nx-thinking-duration whitespace-nowrap shrink-0"
            style={{ whiteSpace: "nowrap", flexShrink: 0 }}
          >
            {duration}
          </span>
        )}
        {!expanded && preview && <span className="nx-thinking-preview">{preview.slice(0, 96)}{preview.length > 96 ? "…" : ""}</span>}
      </button>
      {expanded && (
        <div className="nx-thinking-content nx-thinking-scroll">
          <MarkdownProse
            body={item.text}
            ctx={inlineCtx}
            blockPrefix={`thinking-${item.id}`}
            streaming={Boolean(item.streaming)}
          />
        </div>
      )}
    </div>
  );
};

type AssistantBlockRenderObserver = (
  msgId: string,
  props: Readonly<AssistantMessageBlockProps>
) => void;
type CanvasPropsObserver = (props: Readonly<ConversationCanvasProps>) => void;

let assistantBlockRenderObserverForTests: AssistantBlockRenderObserver | null = null;
let canvasPropsObserverForTests: CanvasPropsObserver | null = null;

export function __setAssistantBlockRenderObserverForTests(
  observer: AssistantBlockRenderObserver | null
): void {
  assistantBlockRenderObserverForTests = observer;
}

export function __setCanvasPropsObserverForTests(
  observer: CanvasPropsObserver | null
): void {
  canvasPropsObserverForTests = observer;
}

const AssistantMessageBlock = React.memo<AssistantMessageBlockProps>(
  (props) => {
    assistantBlockRenderObserverForTests?.(props.msg.id, props);
    const {
      msg,
      dict,
      isEn,
      hasRunningTool,
      sessionId,
      inlineCtx,
      thinkingOpen,
      expandedThinking,
      copied,
      pinned,
      canUndo,
      turnId,
      turnIndex,
      turnIsActive,
      turnTraces,
      disclosure,
      projectRootPath,
      resolvedToolIcons,
      expandedTurnActivity,
      expandedToolIds,
      userPromptForTurn,
      onToggleThinking,
      onCopyMessage,
      onForkAtMessage,
      onPinMessage,
      onUndoLastTurn,
      onCopyCliRelay,
      onToggleTurnActivity,
      onToggleToolId,
      onOpenFilePreview,
      onOpenUrlPreview,
      onInspectToolTrace,
      onRegenerateTurn,
      onRetryTurn,
      onExportSession,
    } = props;
    const slug = msg.id.toLowerCase().replace(/[^a-z0-9-]/g, "-");
    const locale = isEn ? "en-US" : "zh-CN";
    const assistantTs =
      typeof msg.createdAtMs === "number" && Number.isFinite(msg.createdAtMs) && msg.createdAtMs > 0
        ? msg.createdAtMs
        : null;
    const hasText = sanitizeAssistantText(msg.content).trim().length > 0;
    const timeline = msg.timeline?.length ? msg.timeline : legacyTimelineForMessage(msg);
    const trailingItem = timeline[timeline.length - 1];
    const streamPhase: LiveStreamStatusPillProps["phase"] = hasRunningTool
      ? "tool"
      : trailingItem?.kind === "thinking" && trailingItem.streaming
        ? "thinking"
        : hasText || timeline.some((it) => it.kind === "assistant_text" && sanitizeAssistantText(it.text).trim().length > 0)
          ? "generating"
          : msg.thinking?.trim() || timeline.some((it) => it.kind === "thinking" && it.text.trim().length > 0)
            ? "thinking"
            : "waiting";

    return (
      <article
        data-minimap-id={`msg:${msg.id}`}
        data-scroll-anchor={`msg:${msg.id}`}
        data-ledger-seq={typeof msg.ledgerSeq === "number" && msg.ledgerSeq > 0 ? msg.ledgerSeq : undefined}
        className={`nx-msg-row is-assistant ${msg.streaming ? "is-streaming" : ""}`}
      >
        {timeline.map((item) => {
          if (item.kind === "thinking") {
            return (
              <ThinkingBlock
                key={item.id}
                item={item}
                dict={dict}
                inlineCtx={inlineCtx}
                expanded={Boolean(expandedThinking[item.id] ?? thinkingOpen)}
                onToggle={() => onToggleThinking(item.id)}
              />
            );
          }
          if (item.kind === "assistant_text") {
            return (
              <div
                key={item.id}
                className="nx-assistant-prose"
                data-minimap-id={`timeline:${item.id}`}
              >
                <MarkdownProse
                  body={item.text}
                  ctx={inlineCtx}
                  blockPrefix={`${slug}-${item.id}`}
                  streaming={Boolean(item.streaming || msg.streaming)}
                />
              </div>
            );
          }
          if (item.kind === "turn_error") {
            const retryHandler = onRetryTurn ?? onRegenerateTurn;
            const retryPrompt = userPromptForTurn?.trim() ?? "";
            return (
              <div
                key={item.id}
                role="alert"
                className="nx-turn-error-card"
                data-error-code={item.code}
                data-minimap-id={`timeline:${item.id}`}
                style={{
                  display: "flex",
                  flexDirection: "column",
                  gap: 8,
                  padding: "10px 12px",
                  borderRadius: 10,
                  border: "1px solid rgba(239, 68, 68, 0.35)",
                  background: "rgba(239, 68, 68, 0.08)",
                  marginTop: 6,
                }}
              >
                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                  <div style={{ display: "flex", alignItems: "center", gap: 6, fontWeight: 600, fontSize: 13 }}>
                    <AlertTriangle size={14} strokeWidth={2} aria-hidden="true" />
                    <span>{isEn ? "Turn failed" : "本轮执行失败"}</span>
                    {item.code && (
                      <code className="nx-turn-error-code" style={{ fontSize: 11, opacity: 0.85 }}>
                        {item.code}
                      </code>
                    )}
                  </div>
                  {retryHandler && (
                    <button
                      type="button"
                      className="nx-mini-btn nx-turn-error-retry-btn"
                      onClick={() => void retryHandler(retryPrompt, msg.ledgerSeq)}
                      {...axProps(`nx-turn-retry-${slug}`, isEn ? "Retry" : "重试")}
                    >
                      <RefreshCw size={12} strokeWidth={1.85} aria-hidden="true" />
                      <span>{isEn ? "Retry" : "重试"}</span>
                    </button>
                  )}
                </div>
                <p className="nx-turn-error-message" style={{ margin: 0, fontSize: 13, lineHeight: 1.45 }}>
                  {item.message}
                </p>
              </div>
            );
          }
          if (item.kind === "phase_checkpoint") {
            return (
              <div
                key={item.id}
                className="nx-turn-checkpoint-card"
                data-phase={item.phase}
                style={{
                  display: "flex",
                  flexDirection: "column",
                  gap: 4,
                  padding: "7px 10px",
                  borderRadius: 8,
                  border: "1px solid var(--nx-border-subtle, rgba(128,128,128,0.2))",
                  background: "var(--nx-surface-subtle, rgba(128,128,128,0.06))",
                  fontSize: 12,
                  margin: "4px 0",
                }}
              >
                <div style={{ display: "flex", alignItems: "center", gap: 6, fontWeight: 600 }}>
                  <CheckCircle2 size={12} strokeWidth={2} aria-hidden="true" />
                  <span>{isEn ? `Checkpoint · ${item.phase}` : `阶段检查点 · ${item.phase}`}</span>
                  {item.completedSteps.length > 0 && (
                    <span style={{ opacity: 0.72, fontWeight: 400 }}>
                      {isEn
                        ? `(${item.completedSteps.length} done)`
                        : `（已完成 ${item.completedSteps.length} 项）`}
                    </span>
                  )}
                </div>
                {item.summary && <div style={{ opacity: 0.88 }}>{item.summary}</div>}
                {item.nextFocus && (
                  <div style={{ opacity: 0.72 }}>
                    {isEn ? `Next: ${item.nextFocus}` : `下一步：${item.nextFocus}`}
                  </div>
                )}
              </div>
            );
          }
          if (item.kind === "course_correction") {
            return (
              <div
                key={item.id}
                className="nx-turn-correction-card"
                data-action={item.action}
                style={{
                  display: "flex",
                  flexDirection: "column",
                  gap: 4,
                  padding: "7px 10px",
                  borderRadius: 8,
                  border: "1px solid rgba(245, 158, 11, 0.32)",
                  background: "rgba(245, 158, 11, 0.08)",
                  fontSize: 12,
                  margin: "4px 0",
                }}
              >
                <div style={{ display: "flex", alignItems: "center", gap: 6, fontWeight: 600 }}>
                  <Compass size={12} strokeWidth={2} aria-hidden="true" />
                  <span>
                    {isEn
                      ? `Course correction · ${item.action}`
                      : `策略纠偏 · ${item.action}`}
                  </span>
                </div>
                {item.reason && <div style={{ opacity: 0.85 }}>{item.reason}</div>}
                {item.guidance && <div style={{ opacity: 0.75 }}>{item.guidance}</div>}
              </div>
            );
          }
          const itemTraces = turnTraces.filter((trace) => item.callIds.includes(trace.call_id));
          if (itemTraces.length === 0) return null;
          const timelineTurnId = `${turnId}:${item.id}`;
          return (
            <TurnActivityAccordion
              key={timelineTurnId}
              turnId={timelineTurnId}
              turnIndex={turnIndex}
              traces={itemTraces}
              isActive={turnIsActive}
              disclosure={disclosure}
              dict={dict}
              isEn={isEn}
              projectRootPath={projectRootPath}
              resolvedToolIcons={resolvedToolIcons}
              expandedOverride={expandedTurnActivity[timelineTurnId]}
              expandedToolIds={expandedToolIds}
              onToggleAccordion={onToggleTurnActivity}
              onToggleToolId={onToggleToolId}
              onOpenFilePreview={onOpenFilePreview}
              onOpenUrlPreview={onOpenUrlPreview}
              onInspectToolTrace={onInspectToolTrace}
            />
          );
        })}
        {timeline.length === 0 && (
          <div className="nx-assistant-prose">
            <MarkdownProse
              body={msg.content}
              ctx={inlineCtx}
              blockPrefix={slug}
              streaming={Boolean(msg.streaming)}
            />
          </div>
        )}

        {/* Calm live status bar while streaming (with quiet Pin support); cleanly replaced by full action bar on completion */}
        {msg.streaming ? (
          <div className="nx-stream-footer">
            <LiveStreamStatusPill phase={streamPhase} isEn={isEn} />
            <div className="nx-stream-footer-right">
              <div className="nx-msg-actions is-streaming-minimal" role="toolbar">
                <button
                  type="button"
                  className={`nx-msg-action-btn ${pinned ? "is-active" : ""}`}
                  aria-pressed={pinned}
                  data-tooltip={pinned ? dict.canvas.actionPinned : dict.v3.actionPinAnnotation}
                  title={pinned ? dict.canvas.actionPinned : dict.v3.actionPinAnnotation}
                  onClick={() => onPinMessage(msg.id, msg.content)}
                  {...axProps(`nx-msg-pin-${slug}`, dict.v3.actionPinAnnotation)}
                >
                  <Pin size={13} strokeWidth={1.75} aria-hidden="true" />
                </button>
              </div>
              {assistantTs !== null && (
                <time
                  className="nx-msg-time"
                  dateTime={new Date(assistantTs).toISOString()}
                  title={formatFullDateTime(assistantTs, true)}
                >
                  {formatMessageTime(assistantTs, locale)}
                </time>
              )}
            </div>
          </div>
        ) : (
          <div className="nx-msg-footer">
            <div className="nx-msg-actions" role="toolbar">
              <button
                type="button"
                className={`nx-msg-action-btn ${copied ? "is-active" : ""}`}
                data-tooltip={copied ? dict.canvas.actionCopied : dict.canvas.actionCopy}
                title={copied ? dict.canvas.actionCopied : dict.canvas.actionCopy}
                onClick={() => onCopyMessage(msg.id, msg.content)}
                {...axProps(`nx-msg-copy-${slug}`, dict.canvas.actionCopy)}
              >
                {copied ? (
                  <Check size={13} strokeWidth={2} aria-hidden="true" />
                ) : (
                  <Copy size={13} strokeWidth={1.75} aria-hidden="true" />
                )}
              </button>

              <button
                type="button"
                className={`nx-msg-action-btn ${pinned ? "is-active" : ""}`}
                aria-pressed={pinned}
                data-tooltip={pinned ? dict.canvas.actionPinned : dict.v3.actionPinAnnotation}
                title={pinned ? dict.canvas.actionPinned : dict.v3.actionPinAnnotation}
                onClick={() => onPinMessage(msg.id, msg.content)}
                {...axProps(`nx-msg-pin-${slug}`, dict.v3.actionPinAnnotation)}
              >
                <Pin size={13} strokeWidth={1.75} aria-hidden="true" />
              </button>

              <button
                type="button"
                className="nx-msg-action-btn"
                data-tooltip={dict.canvas.actionForkHere}
                title={dict.canvas.actionForkHere}
                onClick={() => onForkAtMessage(msg.ledgerSeq)}
                {...axProps(`nx-msg-fork-${slug}`, dict.canvas.actionForkHere)}
              >
                <GitFork size={13} strokeWidth={1.75} aria-hidden="true" />
              </button>

              {canUndo && (
                <button
                  type="button"
                  className="nx-msg-action-btn"
                  data-tooltip={dict.v3.actionUndoTurn}
                  title={dict.v3.actionUndoTurn}
                  onClick={() => void onUndoLastTurn()}
                  {...axProps(`nx-msg-undo-${slug}`, dict.v3.actionUndoTurn)}
                >
                  <Undo2 size={13} strokeWidth={1.75} aria-hidden="true" />
                </button>
              )}

              {userPromptForTurn && onRegenerateTurn && (
                <button
                  type="button"
                  className="nx-msg-action-btn"
                  data-tooltip={isEn ? "Regenerate response" : "重新生成"}
                  title={isEn ? "Regenerate response" : "重新生成"}
                  onClick={() => void onRegenerateTurn(userPromptForTurn, msg.ledgerSeq)}
                  {...axProps(`nx-msg-regenerate-${slug}`, isEn ? "Regenerate response" : "重新生成")}
                >
                  <RefreshCw size={13} strokeWidth={1.75} aria-hidden="true" />
                </button>
              )}

              {sessionId && onExportSession && (
                <button
                  type="button"
                  className="nx-msg-action-btn"
                  data-tooltip={isEn ? "Export Markdown" : "导出 Markdown"}
                  title={isEn ? "Export Markdown" : "导出 Markdown"}
                  onClick={() => void onExportSession()}
                  {...axProps(`nx-msg-export-${slug}`, isEn ? "Export Markdown" : "导出 Markdown")}
                >
                  <Download size={13} strokeWidth={1.75} aria-hidden="true" />
                </button>
              )}

              {sessionId && (
                <button
                  type="button"
                  className="nx-msg-action-btn"
                  data-tooltip={dict.canvas.actionCliRelay}
                  title={dict.canvas.actionCliRelay}
                  onClick={onCopyCliRelay}
                  {...axProps(`nx-msg-cli-relay-${slug}`, dict.canvas.actionCliRelay)}
                >
                  <Terminal size={13} strokeWidth={1.75} aria-hidden="true" />
                </button>
              )}
            </div>
            {assistantTs !== null && (
              <time
                className="nx-msg-time"
                dateTime={new Date(assistantTs).toISOString()}
                title={formatFullDateTime(assistantTs, true)}
              >
                {formatMessageTime(assistantTs, locale)}
              </time>
            )}
          </div>
        )}
      </article>
    );
  }
);
AssistantMessageBlock.displayName = "AssistantMessageBlock";

interface TurnActivityAccordionProps {
  turnId: string;
  turnIndex: number;
  traces: ToolCallTrace[];
  isActive: boolean;
  disclosure: "compact" | "balanced" | "verbose";
  dict: Dictionary;
  isEn: boolean;
  projectRootPath: string | null;
  resolvedToolIcons: Record<string, ToolIconRuntimeMeta>;
  expandedOverride: boolean | undefined;
  expandedToolIds: Record<string, boolean>;
  onToggleAccordion: (turnId: string, nextOpen: boolean) => void;
  onToggleToolId: (callId: string) => void;
  onOpenFilePreview?: (filePath: string, line?: number) => void;
  onOpenUrlPreview?: (url: string) => void;
  onInspectToolTrace?: (trace: ToolCallTrace) => void;
}

const TurnActivityAccordion = React.memo<TurnActivityAccordionProps>(
  ({
    turnId,
    turnIndex,
    traces,
    disclosure,
    dict,
    isEn,
    expandedOverride,
    onToggleAccordion,
    onOpenFilePreview,
    onInspectToolTrace,
  }) => {
    const projection = useMemo(
      () => buildWorkGroupProjection(turnId, traces, disclosure, isEn),
      [turnId, traces, disclosure, isEn]
    );

    const isExpanded =
      typeof expandedOverride === "boolean" ? expandedOverride : projection.defaultExpanded;

    const statusTone =
      projection.status === "running"
        ? "is-running"
        : projection.failedCount > 0 && projection.failedCount === traces.length
          ? "is-failed"
          : projection.failedCount > 0
            ? "is-partial"
            : "is-succeeded";

    return (
      <section
        className={`nx-turn-activity ${isExpanded ? "is-expanded" : "is-collapsed"} ${statusTone}`}
        data-minimap-id={turnId.includes(":") ? `tools:${turnId}` : `tools:turn-${turnIndex}`}
        data-scroll-anchor={turnId.includes(":") ? `tools:${turnId}` : `tools:turn-${turnIndex}`}
        data-disclosure={disclosure}
      >
        {/* L0: Single-line semantic work-group capsule (0 raw tool IDs, 0 MCP badges, 0 shell lines) */}
        <button
          type="button"
          className="nx-turn-activity-header"
          aria-expanded={isExpanded}
          onClick={() => onToggleAccordion(turnId, !isExpanded)}
          {...axProps(`nx-turn-activity-toggle-${turnIndex}`, projection.capsuleSummary)}
        >
          <span className={`nx-turn-activity-status-indicator ${statusTone}`} aria-hidden="true">
            {projection.status === "running" ? (
              <Loader2 size={12} className="nx-spin" />
            ) : projection.failedCount > 0 && projection.failedCount === traces.length ? (
              <XCircle size={12} strokeWidth={2} />
            ) : (
              <span className={`nx-turn-activity-dot ${statusTone}`} />
            )}
          </span>
          <span className="nx-turn-activity-summary">{projection.capsuleSummary}</span>
          <span className="nx-turn-activity-chevron" aria-hidden="true">
            {isExpanded ? (
              <ChevronDown size={13} strokeWidth={1.85} />
            ) : (
              <ChevronRight size={13} strokeWidth={1.85} />
            )}
          </span>
        </button>

        {/* L1: Clean intent-grouped semantic action rows (0 inline 220px JSON <pre> drawers; L2 opens InspectorDrawer) */}
        {isExpanded && (
          <div className="nx-turn-activity-rail">
            {projection.actions.map((action) => {
              const firstTrace = action.traces[0];
              return (
                <div
                  key={action.id}
                  className={`nx-activity-step is-status-${action.status}`}
                  data-work-intent={action.intent}
                >
                  <div className="nx-activity-step-row-wrap">
                    <button
                      type="button"
                      className="nx-activity-step-row"
                      onClick={() => {
                        if (action.primaryFilePath && action.intent === "explore" && onOpenFilePreview) {
                          onOpenFilePreview(action.primaryFilePath);
                        } else if (firstTrace && onInspectToolTrace) {
                          onInspectToolTrace(firstTrace);
                        }
                      }}
                    >
                      <span
                        className={`nx-activity-step-status is-${action.status}`}
                        aria-hidden="true"
                      >
                        {action.status === "running" || action.status === "pending" ? (
                          <Loader2 size={12} className="nx-spin" />
                        ) : action.status === "failed" || action.status === "denied" ? (
                          <XCircle size={12} strokeWidth={2} />
                        ) : (
                          <CheckCircle2 size={12} strokeWidth={2} />
                        )}
                      </span>

                      <span className="nx-activity-step-title">{action.label}</span>

                      {action.targets.length > 0 && (
                        <span className="nx-read-capsule-chips">
                          {action.targets.map((target) => (
                            <span key={target} className="nx-inline-file-chip">
                              {target}
                            </span>
                          ))}
                          {action.extraCount > 0 && (
                            <span className="nx-activity-step-extra-count">
                              +{action.extraCount}
                            </span>
                          )}
                        </span>
                      )}

                      {action.errorReason && (
                        <span className="nx-activity-step-err">{action.errorReason}</span>
                      )}
                    </button>

                    <div className="nx-activity-step-extras">
                      {action.primaryFilePath && onOpenFilePreview && (
                        <button
                          type="button"
                          className="nx-file-ref-chip is-compact"
                          title={dict.canvas.openFilePreviewAria(action.primaryFilePath)}
                          aria-label={dict.canvas.openFilePreviewAria(action.primaryFilePath)}
                          onClick={() => onOpenFilePreview(action.primaryFilePath!)}
                        >
                          <FileCode2 size={11} strokeWidth={1.85} aria-hidden="true" />
                          <span>
                            {action.primaryFilePath.split(/[\\/]/).pop() ?? action.primaryFilePath}
                          </span>
                        </button>
                      )}
                      {action.durationMs > 0 && (
                        <span className="nx-activity-step-duration">
                          {formatDurationMsCompact(action.durationMs)}
                        </span>
                      )}
                      {projection.showDetailsLink && firstTrace && onInspectToolTrace && (
                        <button
                          type="button"
                          className="nx-mini-btn"
                          title={isEn ? "Inspect details in side panel" : "在右侧检查器查看详情"}
                          onClick={() => onInspectToolTrace(firstTrace)}
                        >
                          <span>{isEn ? "Details" : "详情"}</span>
                          <ChevronRight size={11} strokeWidth={1.85} aria-hidden="true" />
                        </button>
                      )}
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </section>
    );
  }
);
TurnActivityAccordion.displayName = "TurnActivityAccordion";

export const ConversationCanvas: React.FC<ConversationCanvasProps> = React.memo((canvasProps) => {
  canvasPropsObserverForTests?.(canvasProps);
  const {
    dict,
    sessionId,
    sessionStatus,
    sessionUpdatedAtMs = 0,
    sessionCreatedAtMs = 0,
    projectName,
    projectRootPath,
    worktreePath = null,
    branchLabel,
    isGitRepo,
    messages,
    toolTraces,
    stagedBatches,
    pendingQuestions,
    answeredQuestionIds,
    answeredQuestionsById,
    plugins,
    skills,
    queuedPrompts,
    activePlan,
    todoSteps,
    selectedModel,
    modelOptions: controlledModelOptions,
    onChangeModelOptions,
    promptXRayOpenNonce = 0,
    htmlCardOpenNonce = 0,
    permissionMode,
    fontSizePx,
    rwiModeEnabled,
    rwiStatus,
    composerInputRef,
    onSelectModel,
    onSelectPermissionMode,
    onToggleRwiMode,
    onSubmitPrompt,
    onCancelTurn,
    onSteerTurn,
    onQueuePrompt,
    onEditQueuedPrompt,
    onCancelQueuedPrompt,
    onReorderQueuedPrompt,
    onPromoteQueuedPrompt,
    onApprovePlan,
    onRejectPlan,
    onPinAnnotation,
    pendingInlineAnnotations,
    onAddInlineAnnotation,
    onDismissInlineAnnotation,
    onUndoLastTurn,
    onForkAtMessage,
    onCopyCliRelay,
    onInspectDiffBatch,
    onRollbackDiffBatch,
    onAnswerUserQuestion,
    onOpenFilePreview,
    onOpenUrlPreview,
    onOpenGitPanel,
    onOpenBottomTerminal,
    onCopySessionId,
    contextBudget = null,
    sessionCost = null,
    availableModels = [],
    modelCatalogSource = "fallback",
    modelCatalogLoading = false,
    onRefreshModels,
    renderedHtmlCards: externalRenderedHtmlCards,
    onInspectToolTrace,
    onRegenerateTurn,
    onExportSession,
    targetScrollRequest = null,
    onTargetScrollHandled,
    outputDisclosure: controlledDisclosure,
    onChangeOutputDisclosure,
    onOpenScheduledTasks,
    onRetryTurn,
  } = canvasProps;
  const [draft, setDraft] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [expandedThinking, setExpandedThinking] = useState<Record<string, boolean>>({});
  const [expandedTurnActivity, setExpandedTurnActivity] = useState<Record<string, boolean>>({});
  const [expandedToolIds, setExpandedToolIds] = useState<Record<string, boolean>>({});
  const [showScrollToBottom, setShowScrollToBottom] = useState(false);
  const [copiedMsgId, setCopiedMsgId] = useState<string | null>(null);
  const [pinnedMessageIds, setPinnedMessageIds] = useState<Record<string, boolean>>({});
  const [permMenuOpen, setPermMenuOpen] = useState(false);
  const [fullAccessConfirmOpen, setFullAccessConfirmOpen] = useState(false);
  const [modelPopoverOpen, setModelPopoverOpen] = useState(false);
  const [modelSearch, setModelSearch] = useState("");
  const [modelCapabilities, setModelCapabilities] = useState<import("../lib/wireProtocol").ModelOptionSchema[]>([]);
  const [localModelOptionsBySession, setLocalModelOptionsBySession] = useState<
    Record<string, SessionModelOptions>
  >({});
  const modelOptions: SessionModelOptions =
    controlledModelOptions ??
    (sessionId ? localModelOptionsBySession[sessionId] : undefined) ??
    DEFAULT_SESSION_MODEL_OPTIONS;
  const handleModelOptionPatch = useCallback(
    (patch: Partial<SessionModelOptions>) => {
      const next: SessionModelOptions = {
        ...modelOptions,
        ...patch,
      };
      if (onChangeModelOptions) {
        onChangeModelOptions(next);
      } else {
        const key = sessionId || "__default__";
        setLocalModelOptionsBySession((prev) => ({ ...prev, [key]: next }));
        if (sessionId) {
          void nexusBridge.setSessionModelOptions(sessionId, next).catch(() => {});
        }
      }
    },
    [modelOptions, onChangeModelOptions, sessionId]
  );
  const lastPromptXRayNonceRef = useRef(0);
  const lastHtmlCardNonceRef = useRef(0);
  const minimapEntriesRef = useRef<SessionMinimapEntry[]>([]);
  const [localDisclosure, setLocalDisclosure] = useState<"compact" | "balanced" | "verbose">("balanced");
  const disclosure = controlledDisclosure ?? localDisclosure;
  const setDisclosure = useCallback(
    (next: "compact" | "balanced" | "verbose") => {
      setLocalDisclosure(next);
      onChangeOutputDisclosure?.(next);
    },
    [onChangeOutputDisclosure]
  );
  const [disclosureOpen, setDisclosureOpen] = useState(false);
  const [scheduledTasksOpen, setScheduledTasksOpen] = useState(false);
  const [scheduledTasks, setScheduledTasks] = useState<import("../lib/wireProtocol").ScheduledTaskRecord[]>([]);
  const [promptXRayOpen, setPromptXRayOpen] = useState(false);
  const [promptXRay, setPromptXRay] = useState<import("../lib/wireProtocol").PromptXRayReport | null>(null);
  const [localRenderedHtmlCards, setLocalRenderedHtmlCards] = useState<{ id: string; title: string; html: string; height: number }[]>([]);
  const renderedHtmlCards = externalRenderedHtmlCards ?? localRenderedHtmlCards;
  const [htmlDraftOpen, setHtmlDraftOpen] = useState(false);
  const [htmlTitleDraft, setHtmlTitleDraft] = useState(() => dict.canvas.htmlCardDefaultTitle);
  const [htmlSourceDraft, setHtmlSourceDraft] = useState(() =>
    dict.canvas.sendAria === "Send message"
      ? "<main><h1>Hello, Nexus</h1><p>Interactive HTML preview</p></main>"
      : "<main><h1>你好，Nexus</h1><p>HTML 预览内容</p></main>"
  );
  const [activeMinimapId, setActiveMinimapId] = useState<string | null>(null);
  const [resolvedToolIcons, setResolvedToolIcons] = useState<Record<string, ToolIconRuntimeMeta>>({});
  const [unseenActivityCount, setUnseenActivityCount] = useState(0);
  const [attachmentError, setAttachmentError] = useState<string | null>(null);
  const [escStopArmedUntil, setEscStopArmedUntil] = useState<number>(0);
  const [visibleTurnWindow, setVisibleTurnWindow] = useState<number>(40);
  const [attachmentSizes, setAttachmentSizes] = useState<number[]>([]);

  // V3 Mid-Turn Queue, Plan Feedback, Todo Strip & Multimodal Attachments
  const [queueDrawerOpen, setQueueDrawerOpen] = useState(true);
  const [editingQueueId, setEditingQueueId] = useState<string | null>(null);
  const [editingQueueDraft, setEditingQueueDraft] = useState("");
  const [planRejecting, setPlanRejecting] = useState(false);
  const [planFeedback, setPlanFeedback] = useState("");
  const [planFullAutoConfirmOpen, setPlanFullAutoConfirmOpen] = useState(false);
  const [attachments, setAttachments] = useState<PromptAttachment[]>([]);
  const [dragOverComposer, setDragOverComposer] = useState(false);
  const filePickerRef = useRef<HTMLInputElement | null>(null);

  // Live @file and /skill popovers
  const [popoverMode, setPopoverMode] = useState<"file" | "skill" | null>(null);
  const [popoverQuery, setPopoverQuery] = useState("");
  const [workspaceFiles, setWorkspaceFiles] = useState<string[]>([]);

  const ime = useWkWebViewImeGuard();
  const annotIme = useWkWebViewImeGuard();
  const draftRef = useRef(draft);
  const isComposingRef = useRef(false);
  const appearance = useAppearance();
  const canvasRootRef = useRef<HTMLElement | null>(null);
  const messageStreamRef = useRef<HTMLDivElement | null>(null);
  const canvasScrollRef = useRef<HTMLDivElement | null>(null);
  const scrollEndRef = useRef<HTMLDivElement | null>(null);
  const scrollMachineRef = useRef<ScrollMachineSnapshot>(createInitialScrollMachine());
  const followRafRef = useRef<number | null>(null);
  const lastScrollTopRef = useRef(0);
  const touchStartYRef = useRef<number | null>(null);
  const pointerDownOnScrollbarRef = useRef(false);
  const isStreamingActiveRef = useRef(false);
  const prevUserMsgCountRef = useRef(0);
  const prevActivitySigRef = useRef<string>("");
  const modelPopoverRef = useRef<HTMLDivElement | null>(null);
  const permMenuRef = useRef<HTMLDivElement | null>(null);

  // Inline Text-Selection Annotation & Non-Interrupting BTW-Steer Queue
  const [selectionAnchor, setSelectionAnchor] = useState<InlineSelectionAnchor | null>(null);
  const [annotComposerOpen, setAnnotComposerOpen] = useState(false);
  const [annotNoteDraft, setAnnotNoteDraft] = useState("");
  const [annotSubmitting, setAnnotSubmitting] = useState(false);
  const [localInlineAnnotations, setLocalInlineAnnotations] = useState<PendingInlineAnnotation[]>([]);
  const selectionBarRef = useRef<HTMLDivElement | null>(null);
  const selectionPopoverRef = useRef<HTMLDivElement | null>(null);
  const selectionNoteInputRef = useRef<HTMLTextAreaElement | null>(null);
  const annotComposerOpenRef = useRef(false);
  annotComposerOpenRef.current = annotComposerOpen;

  const isRunning = sessionStatus === "running";
  const hasComposerContent = Boolean(draft.trim()) || attachments.length > 0;
  const effectiveInlineAnnotations = pendingInlineAnnotations ?? localInlineAnnotations;

  const catalogModels = availableModels.length > 0 ? availableModels : modelCapabilities;
  const activeModelCapabilities = catalogModels.find((capability) => capability.model_id === selectedModel);
  const reasoningOptions = activeModelCapabilities?.reasoning_efforts.length
    ? activeModelCapabilities.reasoning_efforts
    : ["low", "medium", "high"];
  const serviceTierOptions = activeModelCapabilities?.service_tiers.length
    ? activeModelCapabilities.service_tiers
    : ["default", "priority"];
  const verbosityOptions = activeModelCapabilities?.verbosities ?? [];
  const filteredCatalogModels = catalogModels.filter((model) => {
    const query = modelSearch.trim().toLowerCase();
    if (!query) return true;
    return [model.display_name, model.model_id, model.owned_by, model.provider]
      .filter(Boolean)
      .some((value) => String(value).toLowerCase().includes(query));
  });
  const modelSelectOptions = filteredCatalogModels.map((model) => ({
    value: model.model_id,
    label: `${model.display_name ?? model.model_id} · ${model.owned_by ?? model.provider} · ${formatModelContextWindow(model.context_window)}${model.supports_vision ? " · Vision" : ""}${model.supports_reasoning || model.reasoning_efforts.length > 0 ? " · Reasoning" : ""}${(model.owned_by ?? "").toLowerCase().includes("free") ? " · Free" : ""}`,
  }));

  useEffect(() => {
    setPlanFullAutoConfirmOpen(false);
  }, [activePlan?.plan_id, activePlan?.status, permissionMode]);

  useEffect(() => {
    setPromptXRay(null);
    setPromptXRayOpen(false);
    setVisibleTurnWindow(40);
    setAttachmentError(null);
    setEscStopArmedUntil(0);
    void nexusBridge
      .listAvailableModels(false)
      .then((result) => setModelCapabilities(result.items))
      .catch(() => setModelCapabilities([]));
  }, [sessionId]);

  useEffect(() => {
    const cards = htmlCardsBySession.get(sessionId);
    setLocalRenderedHtmlCards((prev) => {
      if (!cards) return prev.length === 0 ? prev : [];
      return prev === cards ? prev : cards;
    });
  }, [sessionId]);

  useEffect(() => {
    if (toolTraces.length === 0) return;
    let cancelled = false;
    const immediateHits: Record<string, ToolIconRuntimeMeta> = {};
    const pendingJobs: Array<{ callId: string; cacheKey: string; trace: ToolCallTrace }> = [];

    for (const trace of toolTraces) {
      const cacheKey = buildToolIconCacheKey(trace, projectRootPath);
      const cached = toolIconMetaCache.get(cacheKey);
      if (cached) {
        immediateHits[trace.call_id] = cached;
      } else {
        pendingJobs.push({ callId: trace.call_id, cacheKey, trace });
      }
    }

    if (Object.keys(immediateHits).length > 0) {
      setResolvedToolIcons((prev) => {
        let changed = false;
        for (const [id, meta] of Object.entries(immediateHits)) {
          if (prev[id] !== meta) {
            changed = true;
            break;
          }
        }
        return changed ? { ...prev, ...immediateHits } : prev;
      });
    }

    if (pendingJobs.length === 0) return;

    void Promise.all(
      pendingJobs.map(async ({ callId, cacheKey, trace }) => {
        let req = toolIconInFlight.get(cacheKey);
        if (!req) {
          req = nexusBridge
            .resolveToolIcon(trace.tool_name, {
              argumentsPreview: trace.arguments_preview ?? (trace.summary || null),
              outputPreview: trace.output_preview ?? null,
              workspaceRoot: projectRootPath ?? null,
            })
            .then((meta) => {
              toolIconMetaCache.set(cacheKey, meta);
              return meta;
            })
            .finally(() => {
              toolIconInFlight.delete(cacheKey);
            });
          toolIconInFlight.set(cacheKey, req);
        }
        try {
          const meta = await req;
          return [callId, meta] as const;
        } catch {
          return null;
        }
      })
    ).then((entries) => {
      if (cancelled) return;
      const updates: Record<string, ToolIconRuntimeMeta> = {};
      for (const item of entries) {
        if (item) {
          updates[item[0]] = item[1];
        }
      }
      if (Object.keys(updates).length > 0) {
        setResolvedToolIcons((prev) => ({ ...prev, ...updates }));
      }
    });

    return () => {
      cancelled = true;
    };
  }, [toolTraces, projectRootPath]);

  useEffect(() => {
    if (!modelPopoverOpen) return;
    const close = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        setModelPopoverOpen(false);
      }
    };
    const outside = (event: PointerEvent) => {
      if (event.target instanceof Element && event.target.closest(".nx-glass-select-menu")) return;
      if (event.target instanceof Node && !modelPopoverRef.current?.contains(event.target)) {
        setModelPopoverOpen(false);
      }
    };
    window.addEventListener("keydown", close, true);
    document.addEventListener("pointerdown", outside);
    return () => {
      window.removeEventListener("keydown", close, true);
      document.removeEventListener("pointerdown", outside);
    };
  }, [modelPopoverOpen]);

  useEffect(() => {
    if (!permMenuOpen) return;
    const close = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        setPermMenuOpen(false);
        setFullAccessConfirmOpen(false);
      }
    };
    const outside = (event: PointerEvent) => {
      if (event.target instanceof Node && !permMenuRef.current?.contains(event.target)) {
        setPermMenuOpen(false);
      }
    };
    window.addEventListener("keydown", close, true);
    document.addEventListener("pointerdown", outside);
    return () => {
      window.removeEventListener("keydown", close, true);
      document.removeEventListener("pointerdown", outside);
    };
  }, [permMenuOpen]);

  useEffect(() => {
    if (!scheduledTasksOpen && !promptXRayOpen) return;
    const close = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        setScheduledTasksOpen(false);
        setPromptXRayOpen(false);
      }
    };
    window.addEventListener("keydown", close, true);
    return () => window.removeEventListener("keydown", close, true);
  }, [scheduledTasksOpen, promptXRayOpen]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const target = event.target;
      const isEditable =
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement ||
        (target instanceof HTMLElement && target.isContentEditable);
      if (event.ctrlKey && event.key.toLowerCase() === "o" && !isEditable && !event.isComposing) {
        event.preventDefault();
        const levels: Array<typeof disclosure> = ["compact", "balanced", "verbose"];
        const next = levels[(levels.indexOf(disclosure) + 1) % levels.length];
        setDisclosure(next);
        if (!onChangeOutputDisclosure) {
          void nexusBridge.setOutputDisclosure(next);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [disclosure, setDisclosure, onChangeOutputDisclosure]);

  useEffect(() => {
    if (scheduledTasksOpen) void nexusBridge.listScheduledTasks().then(setScheduledTasks).catch(() => setScheduledTasks([]));
  }, [scheduledTasksOpen]);

  useEffect(() => {
    if (!promptXRayOpenNonce || promptXRayOpenNonce === lastPromptXRayNonceRef.current) return;
    lastPromptXRayNonceRef.current = promptXRayOpenNonce;
    setPromptXRayOpen(true);
    if (sessionId) {
      void nexusBridge
        .getPromptXRay(sessionId)
        .then((response) => {
          if (response.kind === "prompt_x_ray") setPromptXRay(response.report);
        })
        .catch(() => {});
    }
  }, [promptXRayOpenNonce, sessionId]);

  useEffect(() => {
    if (!htmlCardOpenNonce || htmlCardOpenNonce === lastHtmlCardNonceRef.current) return;
    lastHtmlCardNonceRef.current = htmlCardOpenNonce;
    setHtmlDraftOpen(true);
  }, [htmlCardOpenNonce]);

  const hasConversationActivity =
    messages.length > 0 ||
    toolTraces.length > 0 ||
    stagedBatches.length > 0 ||
    pendingQuestions.length > 0 ||
    Boolean(activePlan) ||
    todoSteps.length > 0 ||
    queuedPrompts.length > 0;

  const isEn = dict.sessionDetail.title === "Session Details";

  // Reset single-ownership scroll state & selection overlays when switching sessions.
  // Unless an explicit FTS5 targetScrollRequest is active for this session, scroll cleanly
  // to the latest bottom message by default.
  useEffect(() => {
    scrollMachineRef.current = reduceScrollMachine(scrollMachineRef.current, {
      type: "SESSION_SWITCHED",
    });
    if (followRafRef.current !== null) {
      cancelAnimationFrame(followRafRef.current);
      followRafRef.current = null;
    }
    pointerDownOnScrollbarRef.current = false;
    lastScrollTopRef.current = 0;
    prevUserMsgCountRef.current = messages.reduce((acc, m) => acc + (m.role === "user" ? 1 : 0), 0);
    setShowScrollToBottom(false);
    setUnseenActivityCount(0);
    setExpandedTurnActivity((prev) => (Object.keys(prev).length === 0 ? prev : {}));
    setSelectionAnchor(null);
    setAnnotComposerOpen(false);
    setAnnotNoteDraft("");
    setLocalInlineAnnotations((prev) => (prev.length === 0 ? prev : []));

    const hasPendingTargetForSession = Boolean(
      targetScrollRequest && targetScrollRequest.sessionId === sessionId
    );
    if (!hasPendingTargetForSession) {
      const scroller = canvasScrollRef.current;
      if (scroller && scroller.scrollHeight > 0) {
        scroller.scrollTop = scroller.scrollHeight;
        lastScrollTopRef.current = scroller.scrollTop;
      }
      const lastEntry = minimapEntriesRef.current[minimapEntriesRef.current.length - 1];
      if (lastEntry) {
        setActiveMinimapId(lastEntry.id);
      }
      if (typeof window !== "undefined" && typeof window.requestAnimationFrame === "function") {
        followRafRef.current = window.requestAnimationFrame(() => {
          followRafRef.current = null;
          const cur = canvasScrollRef.current;
          if (!cur || scrollMachineRef.current.state !== "pinned") return;
          if (cur.scrollHeight > 0) {
            cur.scrollTop = cur.scrollHeight;
            lastScrollTopRef.current = cur.scrollTop;
          }
          setShowScrollToBottom(false);
          setUnseenActivityCount(0);
          const latest = minimapEntriesRef.current[minimapEntriesRef.current.length - 1];
          if (latest) {
            setActiveMinimapId(latest.id);
          }
        });
      }
    }
  }, [sessionId]);

  const dismissSelectionAnnotation = useCallback(() => {
    setAnnotComposerOpen(false);
    setAnnotNoteDraft("");
    setSelectionAnchor(null);
  }, []);

  const syncSelectionAnchor = useCallback(() => {
    if (annotComposerOpenRef.current) return;
    const streamEl = messageStreamRef.current;
    const canvasEl = canvasRootRef.current;
    if (!streamEl || !canvasEl) {
      setSelectionAnchor(null);
      return;
    }
    const sel = typeof window !== "undefined" ? window.getSelection?.() : null;
    if (!sel || sel.isCollapsed || sel.rangeCount === 0) {
      setSelectionAnchor(null);
      return;
    }
    const activeEl = document.activeElement;
    if (
      activeEl instanceof HTMLTextAreaElement ||
      activeEl instanceof HTMLInputElement ||
      (activeEl instanceof HTMLElement && activeEl.isContentEditable)
    ) {
      setSelectionAnchor(null);
      return;
    }
    const range = sel.getRangeAt(0);
    if (!streamEl.contains(range.startContainer) || !streamEl.contains(range.endContainer)) {
      setSelectionAnchor(null);
      return;
    }
    const toElement = (node: Node | null): Element | null => {
      if (!node) return null;
      return node.nodeType === Node.ELEMENT_NODE ? (node as Element) : node.parentElement;
    };
    const startEl = toElement(range.startContainer);
    const endEl = toElement(range.endContainer);
    if (
      startEl?.closest("textarea, input, [contenteditable='true']") ||
      endEl?.closest("textarea, input, [contenteditable='true']")
    ) {
      setSelectionAnchor(null);
      return;
    }
    const quote = sel.toString().replace(/\s+/g, " ").trim();
    if (quote.length < 2) {
      setSelectionAnchor(null);
      return;
    }
    const rect = range.getBoundingClientRect();
    const canvasRect = canvasEl.getBoundingClientRect();
    const canvasW = canvasRect.width > 0 ? canvasRect.width : window.innerWidth || 960;
    const canvasH = canvasRect.height > 0 ? canvasRect.height : window.innerHeight || 640;
    const hasRect = rect.width > 0 || rect.height > 0 || rect.top > 0 || rect.left > 0;
    const relCenterX = hasRect ? rect.left + rect.width / 2 - canvasRect.left : canvasW / 2;
    const relTop = hasRect ? rect.top - canvasRect.top : 96;
    const relBottom = hasRect ? rect.bottom - canvasRect.top : 118;
    const placeBelow = relTop < 54;
    const rawPillY = placeBelow ? relBottom + 8 : relTop - 8;
    const pillX = Math.max(84, Math.min(Math.max(84, canvasW - 84), relCenterX));
    const pillY = Math.max(12, Math.min(Math.max(12, canvasH - 56), rawPillY));
    const popoverX = Math.max(176, Math.min(Math.max(176, canvasW - 176), relCenterX));
    const rawPopY = placeBelow ? relBottom + 10 : Math.max(16, relTop - 10);
    const popoverY = Math.max(16, Math.min(Math.max(16, canvasH - 224), rawPopY));
    setSelectionAnchor({
      quote,
      pillX,
      pillY,
      popoverX,
      popoverY,
      below: placeBelow,
    });
  }, []);

  useEffect(() => {
    if (!hasConversationActivity) return;
    const onSelectionChange = () => {
      syncSelectionAnchor();
    };
    document.addEventListener("selectionchange", onSelectionChange);
    return () => {
      document.removeEventListener("selectionchange", onSelectionChange);
    };
  }, [hasConversationActivity, syncSelectionAnchor]);

  useEffect(() => {
    if (!selectionAnchor && !annotComposerOpen) return;
    const onPointerDown = (event: MouseEvent | PointerEvent) => {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (selectionBarRef.current?.contains(target) || selectionPopoverRef.current?.contains(target)) {
        return;
      }
      dismissSelectionAnnotation();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.isComposing) {
        event.preventDefault();
        event.stopPropagation();
        dismissSelectionAnnotation();
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [selectionAnchor, annotComposerOpen, dismissSelectionAnnotation]);

  useEffect(() => {
    if (!annotComposerOpen) return;
    const raf = window.requestAnimationFrame(() => {
      selectionNoteInputRef.current?.focus();
    });
    return () => window.cancelAnimationFrame(raf);
  }, [annotComposerOpen]);

  const handleOpenSelectionAnnotComposer = useCallback(() => {
    if (!selectionAnchor) return;
    setAnnotNoteDraft("");
    setAnnotComposerOpen(true);
  }, [selectionAnchor]);

  const handleCopySelectedText = useCallback(() => {
    if (!selectionAnchor) return;
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(selectionAnchor.quote).catch(() => {});
    }
    try {
      window.getSelection()?.removeAllRanges();
    } catch {
      // ignore jsdom selection errors
    }
    dismissSelectionAnnotation();
  }, [selectionAnchor, dismissSelectionAnnotation]);

  const handleDismissInlineAnnotation = useCallback(
    (annotationId: string) => {
      if (onDismissInlineAnnotation) {
        onDismissInlineAnnotation(annotationId);
      } else {
        setLocalInlineAnnotations((prev) => prev.filter((item) => item.id !== annotationId));
      }
    },
    [onDismissInlineAnnotation]
  );

  const handleSubmitInlineAnnotation = useCallback(async () => {
    if (!selectionAnchor || annotSubmitting) return;
    const trimmedNote = annotNoteDraft.trim();
    if (!trimmedNote) return;
    setAnnotSubmitting(true);
    const quote = selectionAnchor.quote;
    try {
      if (onAddInlineAnnotation) {
        await onAddInlineAnnotation(quote, trimmedNote);
      } else {
        const guidance = formatInlineAnnotationGuidance(quote, trimmedNote, isEn);
        const localItem: PendingInlineAnnotation = {
          id: `annot_local_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`,
          quote: quote.slice(0, 180),
          note: trimmedNote,
          guidance,
          status: "pending",
          createdAt: Date.now(),
        };
        setLocalInlineAnnotations((prev) => [...prev, localItem]);
        await onSteerTurn(guidance);
      }
      try {
        window.getSelection()?.removeAllRanges();
      } catch {
        // ignore selection reset issues
      }
      dismissSelectionAnnotation();
    } finally {
      setAnnotSubmitting(false);
    }
  }, [
    selectionAnchor,
    annotSubmitting,
    annotNoteDraft,
    onAddInlineAnnotation,
    isEn,
    onSteerTurn,
    dismissSelectionAnnotation,
  ]);

  const lastMessage = messages[messages.length - 1];
  const lastMessageStreamLen =
    (lastMessage?.content.length ?? 0) + (lastMessage?.thinking?.length ?? 0);
  const userMessageCount = useMemo(
    () => messages.reduce((acc, m) => acc + (m.role === "user" ? 1 : 0), 0),
    [messages]
  );
  const isStreamingActive =
    isRunning ||
    Boolean(lastMessage?.streaming) ||
    toolTraces.some((tr) => tr.status === "running" || tr.status === "pending");
  isStreamingActiveRef.current = isStreamingActive;

  const computeScrollBottomState = useCallback((scroller: HTMLElement | null) => {
    if (!scroller) {
      return { hasOverflow: false, distFromBottom: 0, shouldShowJump: false };
    }
    const hasOverflow = scroller.scrollHeight > scroller.clientHeight + 8;
    const distFromBottom = Math.max(
      0,
      scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight
    );
    const shouldShowJump = hasOverflow && distFromBottom > 24;
    return { hasOverflow, distFromBottom, shouldShowJump };
  }, []);

  const syncMinimapToBottom = useCallback(() => {
    const entries = minimapEntriesRef.current;
    if (entries.length > 0) {
      setActiveMinimapId(entries[entries.length - 1].id);
    }
  }, []);

  const scheduleFollowLiveEdge = useCallback(() => {
    const scroller = canvasScrollRef.current;
    if (!scroller || scrollMachineRef.current.state !== "pinned") return;
    if (scroller.scrollHeight > 0) {
      scroller.scrollTop = scroller.scrollHeight;
      lastScrollTopRef.current = scroller.scrollTop;
    } else {
      scrollEndRef.current?.scrollIntoView({ block: "end" });
    }
    setShowScrollToBottom(false);
    setUnseenActivityCount(0);
    syncMinimapToBottom();
    if (followRafRef.current !== null) return;
    if (typeof window !== "undefined" && typeof window.requestAnimationFrame === "function") {
      followRafRef.current = window.requestAnimationFrame(() => {
        followRafRef.current = null;
        const cur = canvasScrollRef.current;
        if (!cur || scrollMachineRef.current.state !== "pinned") return;
        if (cur.scrollHeight > 0 && cur.scrollTop < cur.scrollHeight - cur.clientHeight) {
          cur.scrollTop = cur.scrollHeight;
          lastScrollTopRef.current = cur.scrollTop;
        }
        setShowScrollToBottom(false);
        setUnseenActivityCount(0);
        syncMinimapToBottom();
      });
    }
  }, [syncMinimapToBottom]);

  const dispatchScrollAction = useCallback(
    (action: Parameters<typeof reduceScrollMachine>[1]) => {
      const next = reduceScrollMachine(scrollMachineRef.current, action);
      scrollMachineRef.current = next;
      const scroller = canvasScrollRef.current;
      if (next.shouldFollowLiveEdge) {
        scheduleFollowLiveEdge();
      } else if (next.shouldRestoreAnchor) {
        restoreViewportAnchor(scroller, next.anchor, lastScrollTopRef);
        if (scroller) {
          lastScrollTopRef.current = scroller.scrollTop;
        }
      }
      const { hasOverflow, distFromBottom } = computeScrollBottomState(scroller);
      if (!hasOverflow) {
        if (scrollMachineRef.current.state === "detached") {
          scrollMachineRef.current = {
            ...scrollMachineRef.current,
            state: "pinned",
            unseenCount: 0,
            anchor: null,
            shouldFollowLiveEdge: false,
            shouldRestoreAnchor: false,
          };
        }
        setShowScrollToBottom(false);
        setUnseenActivityCount(0);
        syncMinimapToBottom();
        return;
      }
      if (action.type !== "USER_INTENT_UP" && distFromBottom <= 4) {
        if (scrollMachineRef.current.state === "detached") {
          scrollMachineRef.current = {
            ...scrollMachineRef.current,
            state: "pinned",
            unseenCount: 0,
            anchor: null,
            shouldFollowLiveEdge: false,
            shouldRestoreAnchor: false,
          };
        }
        setShowScrollToBottom(false);
        setUnseenActivityCount(0);
        syncMinimapToBottom();
        return;
      }
      const isDetachedAndAway = scrollMachineRef.current.state === "detached" && hasOverflow && distFromBottom > 4;
      setShowScrollToBottom(isDetachedAndAway);
      setUnseenActivityCount(isDetachedAndAway ? scrollMachineRef.current.unseenCount : 0);
      if (!isDetachedAndAway && distFromBottom <= 24) {
        syncMinimapToBottom();
      }
    },
    [computeScrollBottomState, scheduleFollowLiveEdge, syncMinimapToBottom]
  );

  const repinAndScrollToBottom = useCallback(() => {
    dispatchScrollAction({ type: "NEW_PROMPT" });
  }, [dispatchScrollAction]);

  // Auto-relock whenever a new user prompt is added to the session
  useEffect(() => {
    if (userMessageCount > prevUserMsgCountRef.current) {
      repinAndScrollToBottom();
    }
    prevUserMsgCountRef.current = userMessageCount;
  }, [userMessageCount, repinAndScrollToBottom]);

  // Single-ownership "Zero-Steal" scroll controller (PINNED <-> DETACHED):
  // User upward intent synchronously detaches BEFORE any subsequent scroll/resize event.
  // While DETACHED, content growth ONLY restores viewport anchor (0 bottom jumps, drift <= 4px).
  useEffect(() => {
    const scroller = canvasScrollRef.current;
    if (!scroller || !hasConversationActivity) return;

    const detachOnUserIntent = () => {
      if (scroller.scrollHeight <= scroller.clientHeight + 8) return;
      if (followRafRef.current !== null) {
        cancelAnimationFrame(followRafRef.current);
        followRafRef.current = null;
      }
      lastScrollTopRef.current = scroller.scrollTop;
      dispatchScrollAction({
        type: "USER_INTENT_UP",
        anchor: captureViewportAnchor(scroller),
      });
    };

    const onWheel = (e: WheelEvent) => {
      if (e.deltaY < 0) {
        detachOnUserIntent();
      }
    };

    const onTouchStart = (e: TouchEvent) => {
      touchStartYRef.current = e.touches[0]?.clientY ?? null;
    };

    const onTouchMove = (e: TouchEvent) => {
      const startY = touchStartYRef.current;
      const currY = e.touches[0]?.clientY;
      if (startY !== null && typeof currY === "number" && currY - startY > 6) {
        detachOnUserIntent();
      }
    };

    const onTouchEnd = () => {
      touchStartYRef.current = null;
    };

    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target;
      if (
        target instanceof HTMLTextAreaElement ||
        target instanceof HTMLInputElement ||
        (target instanceof HTMLElement && target.isContentEditable)
      ) {
        return;
      }
      if (e.key === "PageUp" || e.key === "ArrowUp" || e.key === "Home") {
        detachOnUserIntent();
      }
    };

    const onPointerDown = (e: PointerEvent) => {
      if (scroller.scrollHeight <= scroller.clientHeight + 8) return;
      const rect = scroller.getBoundingClientRect();
      if (rect.width > 0 && e.clientX >= rect.right - 20 && e.clientX <= rect.right + 2) {
        pointerDownOnScrollbarRef.current = true;
        detachOnUserIntent();
      }
    };

    const onPointerUp = () => {
      pointerDownOnScrollbarRef.current = false;
    };

    lastScrollTopRef.current = scroller.scrollTop;

    const onScroll = () => {
      if (!annotComposerOpenRef.current) {
        setSelectionAnchor(null);
      }
      const { hasOverflow, distFromBottom, shouldShowJump } = computeScrollBottomState(scroller);
      if (!hasOverflow) {
        lastScrollTopRef.current = scroller.scrollTop;
        if (scrollMachineRef.current.state === "detached") {
          scrollMachineRef.current = {
            ...scrollMachineRef.current,
            state: "pinned",
            unseenCount: 0,
            anchor: null,
            shouldFollowLiveEdge: false,
            shouldRestoreAnchor: false,
          };
        }
        setShowScrollToBottom(false);
        setUnseenActivityCount(0);
        syncMinimapToBottom();
        return;
      }
      const prevTop = lastScrollTopRef.current;
      const currTop = scroller.scrollTop;
      lastScrollTopRef.current = currTop;
      const movedUp = currTop < prevTop - 1;
      const movedDown = currTop > prevTop + 1;
      if (distFromBottom <= 4 || (!movedUp && !shouldShowJump)) {
        // Already at bottom (<= 4px) or resting within 24px without upward scroll -> re-pin, hide jump button, sync minimap
        if (scrollMachineRef.current.state === "detached") {
          scrollMachineRef.current = {
            ...scrollMachineRef.current,
            state: "pinned",
            unseenCount: 0,
            anchor: null,
            shouldFollowLiveEdge: false,
            shouldRestoreAnchor: false,
          };
        }
        setShowScrollToBottom(false);
        setUnseenActivityCount(0);
        syncMinimapToBottom();
        return;
      }
      if (movedUp) {
        dispatchScrollAction({
          type: "USER_INTENT_UP",
          anchor: captureViewportAnchor(scroller),
        });
        return;
      }
      if (scrollMachineRef.current.state === "detached") {
        dispatchScrollAction({
          type: "USER_SCROLL_POSITION",
          distanceFromBottom: distFromBottom,
          movedDown,
          anchor: captureViewportAnchor(scroller),
        });
      } else if (distFromBottom > 48 && pointerDownOnScrollbarRef.current) {
        dispatchScrollAction({
          type: "USER_INTENT_UP",
          anchor: captureViewportAnchor(scroller),
        });
      } else if (
        scrollMachineRef.current.state === "pinned" &&
        distFromBottom > 0 &&
        !pointerDownOnScrollbarRef.current
      ) {
        // Pure DOM height growth while PINNED (scrollTop did not decrease) -> follow live edge cleanly
        dispatchScrollAction({ type: "CONTENT_GROWN", newActivityDelta: 0 });
      }
    };

    scroller.addEventListener("wheel", onWheel, { passive: true });
    scroller.addEventListener("touchstart", onTouchStart, { passive: true });
    scroller.addEventListener("touchmove", onTouchMove, { passive: true });
    scroller.addEventListener("touchend", onTouchEnd, { passive: true });
    scroller.addEventListener("keydown", onKeyDown);
    scroller.addEventListener("pointerdown", onPointerDown, { passive: true });
    window.addEventListener("pointerup", onPointerUp, { passive: true });
    window.addEventListener("pointercancel", onPointerUp, { passive: true });
    scroller.addEventListener("scroll", onScroll, { passive: true });

    // Reconcile initial mount scroll visibility immediately
    const initialState = computeScrollBottomState(scroller);
    if (!initialState.shouldShowJump) {
      setShowScrollToBottom(false);
      setUnseenActivityCount(0);
    }

    return () => {
      scroller.removeEventListener("wheel", onWheel);
      scroller.removeEventListener("touchstart", onTouchStart);
      scroller.removeEventListener("touchmove", onTouchMove);
      scroller.removeEventListener("touchend", onTouchEnd);
      scroller.removeEventListener("keydown", onKeyDown);
      scroller.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("pointerup", onPointerUp);
      window.removeEventListener("pointercancel", onPointerUp);
      scroller.removeEventListener("scroll", onScroll);
    };
  }, [hasConversationActivity, sessionId, dispatchScrollAction, computeScrollBottomState, syncMinimapToBottom]);

  // Single ResizeObserver: observes both stream content AND scroll viewport so shrink/drawer resize hides jump pill
  useEffect(() => {
    const streamEl = messageStreamRef.current;
    const scroller = canvasScrollRef.current;
    if (!streamEl || !hasConversationActivity) return;
    if (typeof ResizeObserver === "undefined") return;

    const observer = new ResizeObserver(() => {
      dispatchScrollAction({ type: "CONTENT_GROWN", newActivityDelta: 0 });
    });
    observer.observe(streamEl);
    if (scroller && scroller !== streamEl) {
      observer.observe(scroller);
    }
    return () => observer.disconnect();
  }, [hasConversationActivity, sessionId, dispatchScrollAction]);

  // Content commits notify state machine (PINNED -> single rAF follow; DETACHED -> anchor compensation + unseen count)
  useEffect(() => {
    if (!hasConversationActivity) return;
    const sig = `${messages.length}:${toolTraces.length}:${stagedBatches.length}:${pendingQuestions.length}`;
    const isNewItem = prevActivitySigRef.current !== "" && prevActivitySigRef.current !== sig;
    prevActivitySigRef.current = sig;
    dispatchScrollAction({
      type: "CONTENT_GROWN",
      newActivityDelta: isNewItem ? 1 : 0,
    });
  }, [
    messages.length,
    lastMessageStreamLen,
    toolTraces.length,
    stagedBatches.length,
    pendingQuestions.length,
    hasConversationActivity,
    isRunning,
    dispatchScrollAction,
  ]);

  const handleScrollToBottom = useCallback(() => {
    const scroller = canvasScrollRef.current;
    const prefersReducedMotion =
      typeof window !== "undefined" &&
      typeof window.matchMedia === "function" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches;

    if (
      scroller &&
      !isStreamingActiveRef.current &&
      !prefersReducedMotion &&
      typeof scroller.scrollTo === "function"
    ) {
      scrollMachineRef.current = {
        state: "pinned",
        unseenCount: 0,
        anchor: null,
        shouldFollowLiveEdge: false,
        shouldRestoreAnchor: false,
      };
      setShowScrollToBottom(false);
      setUnseenActivityCount(0);
      syncMinimapToBottom();
      scroller.scrollTo({ top: scroller.scrollHeight, behavior: "smooth" });
      return;
    }
    dispatchScrollAction({ type: "JUMP_TO_LIVE" });
  }, [dispatchScrollAction, syncMinimapToBottom]);

  useEffect(() => {
    const el = composerInputRef.current;
    if (!el || isComposingRef.current) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 180)}px`;
  }, [draft, composerInputRef]);

  // Fetch matching workspace files whenever @file popover is open
  useEffect(() => {
    if (popoverMode !== "file") return;
    let cancelled = false;
    void nexusBridge
      .listWorkspaceFiles(projectRootPath, popoverQuery || null)
      .then((files) => {
        if (!cancelled) setWorkspaceFiles(files.slice(0, 14));
      })
      .catch(() => {
        if (!cancelled) setWorkspaceFiles([]);
      });
    return () => {
      cancelled = true;
    };
  }, [popoverMode, popoverQuery, projectRootPath]);

  const skillItems = useMemo(() => {
    const liveSkills = skills.map((sk) => ({
      id: `/skill ${sk.id}`,
      desc: sk.description,
    }));
    const pluginEntries = plugins
      .filter((p) => !skills.some((sk) => sk.id === p.id))
      .map((p) => ({
        id: `/${p.id}`,
        desc: p.description,
      }));
    const builtinEntries = BUILTIN_SLASH_COMMANDS.map((cmd) => ({
      id: cmd.id,
      desc: dict.app.newThreadTitlePrefix === "新会话" ? cmd.descZh : cmd.descEn,
    }));
    const all = [...builtinEntries, ...liveSkills, ...pluginEntries];
    const q = popoverQuery.toLowerCase();
    return q ? all.filter((x) => x.id.toLowerCase().includes(q) || x.desc.toLowerCase().includes(q)) : all;
  }, [skills, plugins, popoverQuery, dict.app.newThreadTitlePrefix]);

  const handleDraftChange = (val: string) => {
    draftRef.current = val;
    setDraft(val);
    const atMatch = /(?:^|\s)@([^\s]*)$/.exec(val);
    if (atMatch) {
      setPopoverMode("file");
      setPopoverQuery(atMatch[1]);
      return;
    }
    const slashMatch = /(?:^|\s)\/([^\s]*)$/.exec(val);
    if (slashMatch) {
      setPopoverMode("skill");
      setPopoverQuery(slashMatch[1]);
      return;
    }
    setPopoverMode(null);
    setPopoverQuery("");
  };

  const syncComposerDomToDraft = () => {
    const el = composerInputRef.current;
    if (!el || el.value === draftRef.current) return;
    // A stale controlled value must never erase text inserted by a voice/IME
    // accessibility path while React is catching up with the DOM.
    if (el.value === "" && draftRef.current !== "") return;
    handleDraftChange(el.value);
  };

  const scheduleComposerDomSync = () => {
    const check = () => syncComposerDomToDraft();
    if (typeof queueMicrotask === "function") {
      queueMicrotask(() => {
        if (typeof requestAnimationFrame === "function") requestAnimationFrame(check);
        else check();
      });
    } else if (typeof requestAnimationFrame === "function") {
      requestAnimationFrame(check);
    } else {
      setTimeout(check, 0);
    }
  };

  const resizeComposer = () => {
    const el = composerInputRef.current;
    if (!el || isComposingRef.current) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 180)}px`;
  };

  const handleComposerCompositionStart = () => {
    isComposingRef.current = true;
    ime.onCompositionStart();
  };

  const handleComposerCompositionUpdate = () => {
    isComposingRef.current = true;
    ime.onCompositionUpdate();
  };

  const handleComposerCompositionEnd = () => {
    ime.onCompositionEnd();
    isComposingRef.current = false;
    scheduleComposerDomSync();
    if (typeof requestAnimationFrame === "function") {
      requestAnimationFrame(resizeComposer);
    } else {
      setTimeout(resizeComposer, 0);
    }
  };

  const insertToken = (replacement: string, triggerChar: "@" | "/") => {
    const regex = triggerChar === "@" ? /(?:^|\s)@([^\s]*)$/ : /(?:^|\s)\/([^\s]*)$/;
    const next = regex.test(draft)
      ? draft.replace(regex, (m) => {
          const leadingSpace = m.startsWith(" ") ? " " : "";
          return `${leadingSpace}${replacement} `;
        })
      : `${draft}${draft && !draft.endsWith(" ") ? " " : ""}${replacement} `;
    draftRef.current = next;
    setDraft(next);
    setPopoverMode(null);
    setPopoverQuery("");
    requestAnimationFrame(() => composerInputRef.current?.focus());
  };

  const MAX_ATTACHMENT_COUNT = 10;
  // Cap pre-base64 size <= 10 MiB so base64 (~13.3 MiB) + JSON envelope stays safely under 16 MiB UDS frame ceiling.
  const MAX_SINGLE_FILE_BYTES = 10 * 1024 * 1024; // 10 MiB
  const MAX_TOTAL_BYTES = 11 * 1024 * 1024; // 11 MiB pre-base64 total (~14.7 MiB encoded < 16 MiB frame limit)

  const formatByteSize = (bytes: number): string => {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  };

  const readFilesIntoAttachments = async (fileList: FileList | File[]) => {
    setAttachmentError(null);
    const files = Array.from(fileList);
    if (files.length === 0) return;

    const currentTotal = attachmentSizes.reduce((acc, s) => acc + s, 0);
    let runningTotal = currentTotal;
    let remainingSlots = Math.max(0, MAX_ATTACHMENT_COUNT - attachments.length);
    const added: PromptAttachment[] = [];
    const addedSizes: number[] = [];
    const errors: string[] = [];

    for (const file of files) {
      if (remainingSlots <= 0) {
        errors.push(
          isEn
            ? `Maximum ${MAX_ATTACHMENT_COUNT} attachments reached.`
            : `最多同时附加 ${MAX_ATTACHMENT_COUNT} 个文件。`
        );
        break;
      }
      if (file.size > MAX_SINGLE_FILE_BYTES) {
        errors.push(
          isEn
            ? `"${file.name || "attachment"}" exceeds the 10 MB per-file limit.`
            : `「${file.name || "附件"}」超过单文件 10 MB 上限。`
        );
        continue;
      }
      if (runningTotal + file.size > MAX_TOTAL_BYTES) {
        errors.push(
          isEn
            ? "Total attachments exceed the 11 MB limit (16 MB wire frame ceiling)."
            : "附件总大小超过 11 MB 上限（避免超出 16 MB 帧限制）。"
        );
        continue;
      }
      const isImage = file.type.startsWith("image/");
      const extFromMime = file.type ? file.type.split("/")[1]?.replace(/[^a-z0-9]/gi, "") || "png" : "png";
      const safeName =
        file.name && file.name.trim().length > 0
          ? file.name.trim()
          : isImage
            ? `pasted-image-${Date.now()}.${extFromMime}`
            : `pasted-file-${Date.now()}.bin`;
      const dataBase64 = await new Promise<string | null>((resolve) => {
        const reader = new FileReader();
        reader.onload = () => {
          const result = typeof reader.result === "string" ? reader.result : "";
          const comma = result.indexOf(",");
          resolve(comma >= 0 ? result.slice(comma + 1) : result || null);
        };
        reader.onerror = () => resolve(null);
        reader.readAsDataURL(file);
      });
      added.push({
        kind: isImage ? "image" : "file",
        name: safeName,
        mime_type: file.type || (isImage ? "image/png" : "application/octet-stream"),
        data_base64: dataBase64,
        file_path: null,
      });
      addedSizes.push(file.size);
      runningTotal += file.size;
      remainingSlots -= 1;
    }

    if (errors.length > 0) {
      setAttachmentError(errors[0]);
    }
    if (added.length > 0) {
      setAttachments((prev) => [...prev, ...added]);
      setAttachmentSizes((prev) => [...prev, ...addedSizes]);
    }
  };

  const handleComposerPaste = (e: React.ClipboardEvent<HTMLTextAreaElement>) => {
    const dt = e.clipboardData;
    const pastedFiles: File[] = [];
    if (dt?.files && dt.files.length > 0) {
      for (let i = 0; i < dt.files.length; i++) {
        pastedFiles.push(dt.files[i]);
      }
    } else if (dt?.items && dt.items.length > 0) {
      for (let i = 0; i < dt.items.length; i++) {
        const item = dt.items[i];
        if (item.kind === "file") {
          const f = item.getAsFile();
          if (f) pastedFiles.push(f);
        }
      }
    }
    if (pastedFiles.length > 0) {
      const hasPlainText =
        typeof dt?.getData === "function" ? Boolean(dt.getData("text/plain")) : false;
      if (!hasPlainText) {
        e.preventDefault();
      }
      void readFilesIntoAttachments(pastedFiles);
    }
    scheduleComposerDomSync();
  };

  const handleSend = async () => {
    const trimmed = draft.trim();
    if ((!trimmed && attachments.length === 0) || submitting) return;
    repinAndScrollToBottom();
    setSubmitting(true);
    const savedDraft = draft;
    const pendingAttachments = [...attachments];
    const pendingSizes = [...attachmentSizes];
    draftRef.current = "";
    setDraft("");
    setAttachments([]);
    setAttachmentSizes([]);
    setAttachmentError(null);
    setPopoverMode(null);
    try {
      if (isRunning) {
        await onQueuePrompt(trimmed || "[Attachments]", pendingAttachments);
      } else {
        await onSubmitPrompt(trimmed || "[Attachments]", { attachments: pendingAttachments });
      }
    } catch (err) {
      draftRef.current = savedDraft;
      setDraft(savedDraft);
      setAttachments(pendingAttachments);
      setAttachmentSizes(pendingSizes);
      const errMsg = err instanceof Error ? err.message : String(err);
      setAttachmentError(
        isEn
          ? `Failed to send message (draft restored): ${errMsg}`
          : `发送失败，已恢复草稿与附件：${errMsg}`
      );
    } finally {
      setSubmitting(false);
    }
  };

  const handleSteerClick = async () => {
    const trimmed = draft.trim();
    if (!trimmed || submitting) return;
    setSubmitting(true);
    const savedDraft = draft;
    draftRef.current = "";
    setDraft("");
    setPopoverMode(null);
    try {
      await onSteerTurn(trimmed);
    } catch (err) {
      draftRef.current = savedDraft;
      setDraft(savedDraft);
      const errMsg = err instanceof Error ? err.message : String(err);
      setAttachmentError(
        isEn ? `Steer failed (draft restored): ${errMsg}` : `中途纠偏发送失败，已恢复草稿：${errMsg}`
      );
    } finally {
      setSubmitting(false);
    }
  };

  const handleQueueClick = async () => {
    const trimmed = draft.trim();
    if ((!trimmed && attachments.length === 0) || submitting) return;
    setSubmitting(true);
    const savedDraft = draft;
    const pendingAttachments = [...attachments];
    const pendingSizes = [...attachmentSizes];
    draftRef.current = "";
    setDraft("");
    setAttachments([]);
    setAttachmentSizes([]);
    setAttachmentError(null);
    setPopoverMode(null);
    try {
      await onQueuePrompt(trimmed || "[Attachments]", pendingAttachments);
    } catch (err) {
      draftRef.current = savedDraft;
      setDraft(savedDraft);
      setAttachments(pendingAttachments);
      setAttachmentSizes(pendingSizes);
      const errMsg = err instanceof Error ? err.message : String(err);
      setAttachmentError(
        isEn ? `Queue failed (draft restored): ${errMsg}` : `加入队列失败，已恢复草稿与附件：${errMsg}`
      );
    } finally {
      setSubmitting(false);
    }
  };

  const handleStarterClick = async (item: StarterPromptItem) => {
    if (submitting) return;
    repinAndScrollToBottom();
    setSubmitting(true);
    try {
      await onSubmitPrompt(item.prompt, { enableRwi: item.enableRwi });
    } finally {
      setSubmitting(false);
    }
  };

  const handleComposerKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (ime.shouldSuppressKeyDown(e)) {
      return;
    }
    if (e.key === "Escape") {
      if (popoverMode) {
        e.preventDefault();
        e.stopPropagation();
        setPopoverMode(null);
        return;
      }
      if (htmlDraftOpen) {
        e.preventDefault();
        e.stopPropagation();
        setHtmlDraftOpen(false);
        return;
      }
      if (fullAccessConfirmOpen) {
        e.preventDefault();
        e.stopPropagation();
        setFullAccessConfirmOpen(false);
        return;
      }
      if (planFullAutoConfirmOpen) {
        e.preventDefault();
        e.stopPropagation();
        setPlanFullAutoConfirmOpen(false);
        return;
      }
      if (selectionAnchor || annotComposerOpen) {
        e.preventDefault();
        e.stopPropagation();
        dismissSelectionAnnotation();
        return;
      }
      if (
        isRunning &&
        !modelPopoverOpen &&
        !permMenuOpen &&
        !scheduledTasksOpen &&
        !promptXRayOpen
      ) {
        e.preventDefault();
        e.stopPropagation();
        const now = Date.now();
        if (escStopArmedUntil > now) {
          setEscStopArmedUntil(0);
          void onCancelTurn();
        } else {
          setEscStopArmedUntil(now + 1200);
        }
        return;
      }
    }
    if (e.key === "Enter" && !e.shiftKey) {
      if (isRunning && hasComposerContent) {
        e.preventDefault();
        if (e.metaKey || e.ctrlKey) {
          void handleSteerClick();
        } else {
          void handleQueueClick();
        }
        return;
      }
      e.preventDefault();
      void handleSend();
    }
  };

  const handleCopyMessage = useCallback((msgId: string, content: string) => {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(sanitizeAssistantText(content)).catch(() => {});
    }
    setCopiedMsgId(msgId);
    window.setTimeout(() => setCopiedMsgId(null), 1600);
  }, []);

  const handleToggleThinking = useCallback((msgId: string) => {
    setExpandedThinking((prev) => ({
      ...prev,
      [msgId]: !prev[msgId],
    }));
  }, []);

  const handlePinMessage = useCallback(
    (msgId: string, content: string) => {
      setPinnedMessageIds((current) => ({ ...current, [msgId]: true }));
      void onPinAnnotation(sanitizeAssistantText(content).slice(0, 220)).catch(() => {
        setPinnedMessageIds((current) => ({ ...current, [msgId]: false }));
      });
    },
    [onPinAnnotation]
  );

  const handleToggleTurnActivity = useCallback((turnId: string, nextOpen: boolean) => {
    setExpandedTurnActivity((prev) => ({
      ...prev,
      [turnId]: nextOpen,
    }));
  }, []);

  const handleToggleToolId = useCallback((callId: string) => {
    setExpandedToolIds((prev) => ({
      ...prev,
      [callId]: !prev[callId],
    }));
  }, []);

  const currentPermInfo = dict.permissions[permissionMode];
  const currentModelFullLabel =
    activeModelCapabilities?.display_name ||
    MODEL_OPTIONS.find((item) => item.id === selectedModel)?.label ||
    selectedModel;
  const currentModelShortLabel = (currentModelFullLabel.split(" · ")[0] ?? currentModelFullLabel).replace(
    /^[a-z0-9][a-z0-9._-]*\//i,
    ""
  );
  const currentReasoningShortLabel = useMemo(() => {
    const raw = (modelOptions.reasoning_effort ?? "").toLowerCase();
    if (isEn) return raw || "medium";
    if (raw === "low") return "低";
    if (raw === "medium") return "中";
    if (raw === "high") return "高";
    if (raw === "xhigh" || raw === "max") return "极高";
    return raw || "中";
  }, [modelOptions.reasoning_effort, isEn]);
  const CurrentPermIcon =
    permissionMode === "plan"
      ? Eye
      : permissionMode === "auto_edit"
        ? ShieldCheck
        : permissionMode === "full_access"
          ? ShieldAlert
          : Shield;

  const todoCompletedCount = todoSteps.filter((s) => s.status === "completed").length;
  const pendingInlineCount = effectiveInlineAnnotations.filter((a) => a.status === "pending").length;

  const composerElement = (
    <div className="nx-composer-wrap">
      {/* Live Non-Interrupting Inline Annotation BTW Strip above Composer */}
      {effectiveInlineAnnotations.length > 0 && (
        <section
          className="nx-inline-annot-strip"
          aria-label={
            pendingInlineCount > 0
              ? dict.canvas.selectionAnnotStripPending(pendingInlineCount)
              : dict.canvas.selectionAnnotInjectedBadge
          }
          data-automation-id="nx-inline-annot-strip"
        >
          <div className="nx-inline-annot-strip-head">
            <PenTool size={11} strokeWidth={2} aria-hidden="true" />
            <span>
              {pendingInlineCount > 0
                ? dict.canvas.selectionAnnotStripPending(pendingInlineCount)
                : dict.canvas.selectionAnnotInjectedBadge}
            </span>
          </div>
          <ul className="nx-inline-annot-list">
            {effectiveInlineAnnotations.map((item) => {
              const quotePreview =
                item.quote.length > 28 ? `${item.quote.slice(0, 28)}…` : item.quote;
              return (
                <li
                  key={item.id}
                  className={`nx-inline-annot-chip ${item.status === "injected" ? "is-injected" : "is-pending"}`}
                >
                  {item.status === "injected" ? (
                    <Check size={11} strokeWidth={2.2} className="nx-inline-annot-icon" aria-hidden="true" />
                  ) : (
                    <PenTool size={10} strokeWidth={2} className="nx-inline-annot-icon" aria-hidden="true" />
                  )}
                  <span className="nx-inline-annot-quote-tag">「{quotePreview}」</span>
                  <span className="nx-inline-annot-note-text">{item.note}</span>
                  {item.status === "injected" && (
                    <span className="nx-inline-annot-injected-pill">
                      {dict.canvas.selectionAnnotInjectedBadge}
                    </span>
                  )}
                  <button
                    type="button"
                    className="nx-inline-annot-dismiss"
                    aria-label={dict.canvas.selectionAnnotDismissAria}
                    onClick={() => handleDismissInlineAnnotation(item.id)}
                  >
                    <X size={10} strokeWidth={2.2} aria-hidden="true" />
                  </button>
                </li>
              );
            })}
          </ul>
        </section>
      )}

      {/* Live Todo Checklist Progress Strip above Composer */}
      {todoSteps.length > 0 && (
        <section className="nx-todo-strip" aria-label={dict.v3.todoStripTitle(todoCompletedCount, todoSteps.length)}>
          <div className="nx-todo-strip-head">
            <ClipboardList size={12} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.v3.todoStripTitle(todoCompletedCount, todoSteps.length)}</span>
          </div>
          <ul className="nx-todo-strip-list">
            {todoSteps.map((step) => (
              <li key={step.id} className={`nx-todo-step-pill is-${step.status}`}>
                {step.status === "completed" ? (
                  <CheckCircle2 size={11} strokeWidth={2} aria-hidden="true" />
                ) : step.status === "in_progress" ? (
                  <Loader2 size={11} className="nx-spin" aria-hidden="true" />
                ) : step.status === "failed" ? (
                  <XCircle size={11} strokeWidth={2} aria-hidden="true" />
                ) : (
                  <Circle size={11} strokeWidth={1.8} aria-hidden="true" />
                )}
                <span>{step.title}</span>
              </li>
            ))}
          </ul>
        </section>
      )}

      {/* Collapsible Mid-Turn Queued Prompts Drawer */}
      {queuedPrompts.length > 0 && (
        <section className="nx-queue-drawer" aria-label={dict.v3.queueDrawerTitle(queuedPrompts.length)}>
          <button
            type="button"
            className="nx-queue-drawer-toggle"
            aria-expanded={queueDrawerOpen}
            onClick={() => setQueueDrawerOpen((v) => !v)}
          >
            {queueDrawerOpen ? (
              <ChevronDown size={12} strokeWidth={1.8} aria-hidden="true" />
            ) : (
              <ChevronRight size={12} strokeWidth={1.8} aria-hidden="true" />
            )}
            <ListOrdered size={12} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.v3.queueDrawerTitle(queuedPrompts.length)}</span>
          </button>

          {queueDrawerOpen && (
            <ul className="nx-queue-list">
              {queuedPrompts.map((item, idx) => {
                const isEditing = editingQueueId === item.queue_id;
                return (
                  <li key={item.queue_id} className="nx-queue-item">
                    <span className="nx-queue-pos">#{idx + 1}</span>
                    {isEditing ? (
                      <div className="nx-queue-edit-row">
                        <input
                          type="text"
                          value={editingQueueDraft}
                          className="nx-queue-edit-input"
                          onChange={(e) => setEditingQueueDraft(e.target.value)}
                        />
                        <button
                          type="button"
                          className="nx-mini-btn"
                          onClick={() => {
                            const next = editingQueueDraft.trim();
                            if (next) void onEditQueuedPrompt(item.queue_id, next);
                            setEditingQueueId(null);
                          }}
                        >
                          {dict.v3.queueSaveBtn}
                        </button>
                        <button
                          type="button"
                          className="nx-mini-btn"
                          onClick={() => setEditingQueueId(null)}
                        >
                          {dict.v3.queueCancelEditBtn}
                        </button>
                      </div>
                    ) : (
                      <>
                        <span className="nx-queue-text">{item.prompt}</span>
                        <div className="nx-queue-actions">
                          {idx > 0 && (
                            <button
                              type="button"
                              className="nx-mini-btn"
                              aria-label={dict.v3.queueMoveUpAria}
                              onClick={() =>
                                void onReorderQueuedPrompt(
                                  item.queue_id,
                                  queuedPrompts[idx - 1].queue_id
                                )
                              }
                            >
                              <ArrowUp size={10} aria-hidden="true" />
                            </button>
                          )}
                          {idx < queuedPrompts.length - 1 && (
                            <button
                              type="button"
                              className="nx-mini-btn"
                              aria-label={dict.v3.queueMoveDownAria}
                              onClick={() =>
                                void onReorderQueuedPrompt(
                                  item.queue_id,
                                  queuedPrompts[idx + 2]?.queue_id ?? null
                                )
                              }
                            >
                              <ArrowDown size={10} aria-hidden="true" />
                            </button>
                          )}
                          <button
                            type="button"
                            className="nx-mini-btn"
                            onClick={() => {
                              setEditingQueueId(item.queue_id);
                              setEditingQueueDraft(item.prompt);
                            }}
                          >
                            <Edit3 size={10} aria-hidden="true" />
                            <span>{dict.v3.queueEditBtn}</span>
                          </button>
                          <button
                            type="button"
                            className="nx-mini-btn"
                            onClick={() => void onPromoteQueuedPrompt(item.queue_id)}
                          >
                            <Compass size={10} aria-hidden="true" />
                            <span>{dict.v3.queuePromoteBtn}</span>
                          </button>
                          <button
                            type="button"
                            className="nx-mini-btn is-danger"
                            onClick={() => void onCancelQueuedPrompt(item.queue_id)}
                          >
                            <Trash2 size={10} aria-hidden="true" />
                            <span>{dict.v3.queueRemoveBtn}</span>
                          </button>
                        </div>
                      </>
                    )}
                  </li>
                );
              })}
            </ul>
          )}
        </section>
      )}

      {/* Floating @file or /skill Autocomplete Popover */}
      {popoverMode && (
        <div
          className="nx-composer-popover"
          role="listbox"
          aria-label={
            popoverMode === "file" ? dict.canvas.filePopoverTitle : dict.canvas.skillPopoverTitle
          }
        >
          <div className="nx-composer-popover-head">
            {popoverMode === "file" ? dict.canvas.filePopoverTitle : dict.canvas.skillPopoverTitle}
          </div>
          {popoverMode === "file" ? (
            workspaceFiles.length === 0 ? (
              <div className="nx-composer-popover-empty">{dict.canvas.noFileMatches}</div>
            ) : (
              workspaceFiles.map((filePath) => (
                <button
                  key={filePath}
                  type="button"
                  role="option"
                  className="nx-composer-popover-item"
                  onClick={() => insertToken(`@${filePath}`, "@")}
                >
                  <FileCode2 size={13} strokeWidth={1.75} aria-hidden="true" />
                  <span className="nx-mono-path">{filePath}</span>
                </button>
              ))
            )
          ) : (
            skillItems.slice(0, 10).map((item) => (
              <button
                key={item.id}
                type="button"
                role="option"
                className="nx-composer-popover-item"
                onClick={() => insertToken(item.id, "/")}
              >
                <span className="nx-skill-cmd">{item.id}</span>
                <span className="nx-skill-desc">{item.desc}</span>
              </button>
            ))
          )}
        </div>
      )}

      <div
        className={`nx-composer-card ${dragOverComposer ? "is-drag-over" : ""}`}
        onDragOver={(e) => {
          e.preventDefault();
          setDragOverComposer(true);
        }}
        onDragLeave={() => setDragOverComposer(false)}
        onDrop={(e) => {
          e.preventDefault();
          setDragOverComposer(false);
          if (e.dataTransfer.files && e.dataTransfer.files.length > 0) {
            void readFilesIntoAttachments(e.dataTransfer.files);
          }
        }}
      >
        {/* Multimodal Attachment Pills (with image thumbnails & byte size) */}
        {attachments.length > 0 && (
          <div className="nx-attachment-pills">
            {attachments.map((att, idx) => (
              <span key={`${att.name}-${idx}`} className="nx-attachment-pill">
                {att.kind === "image" && att.data_base64 ? (
                  <img
                    className="nx-attachment-thumb"
                    src={`data:${att.mime_type || "image/png"};base64,${att.data_base64}`}
                    alt={att.name}
                    width={18}
                    height={18}
                  />
                ) : att.kind === "image" ? (
                  <ImageIcon size={11} strokeWidth={1.8} aria-hidden="true" />
                ) : (
                  <Paperclip size={11} strokeWidth={1.8} aria-hidden="true" />
                )}
                <span className="nx-attachment-name">{att.name}</span>
                {typeof attachmentSizes[idx] === "number" && attachmentSizes[idx] > 0 && (
                  <span className="nx-attachment-size">{formatByteSize(attachmentSizes[idx])}</span>
                )}
                <button
                  type="button"
                  className="nx-attachment-remove"
                  aria-label={`${dict.v3.removeAttachmentAria}: ${att.name}`}
                  onClick={() => {
                    setAttachments((prev) => prev.filter((_, i) => i !== idx));
                    setAttachmentSizes((prev) => prev.filter((_, i) => i !== idx));
                  }}
                >
                  <X size={10} strokeWidth={2} aria-hidden="true" />
                </button>
              </span>
            ))}
          </div>
        )}

        {attachmentError && (
          <div className="nx-attachment-error" role="alert">
            <span>{attachmentError}</span>
            <button
              type="button"
              className="nx-attachment-remove"
              aria-label={dict.canvas.close}
              onClick={() => setAttachmentError(null)}
            >
              <X size={10} strokeWidth={2} aria-hidden="true" />
            </button>
          </div>
        )}

        {isRunning && escStopArmedUntil > Date.now() && (
          <div className="nx-esc-stop-hint" role="status">
            {isEn ? "Press Esc again to stop generation" : "再按一次 Esc 停止当前生成"}
          </div>
        )}

        <input
          ref={filePickerRef}
          type="file"
          multiple
          hidden
          accept="image/*,.pdf,.txt,.md,.json,.ts,.tsx,.rs,.py,.toml,.yaml,.yml,.html,.css"
          onChange={(e) => {
            if (e.target.files && e.target.files.length > 0) {
              void readFilesIntoAttachments(e.target.files);
              e.target.value = "";
            }
          }}
        />

        <textarea
          ref={composerInputRef}
          rows={appearance.composerDensity === "compact" ? 2 : appearance.composerDensity === "spacious" ? 4 : 3}
          value={draft}
          placeholder={dict.canvas.composerPlaceholder}
          className="nx-composer-textarea"
          autoCorrect="off"
          autoCapitalize="off"
          autoComplete="off"
          spellCheck={false}
          onChange={(e) => handleDraftChange(e.target.value)}
          onInput={scheduleComposerDomSync}
          onPaste={handleComposerPaste}
          onCompositionStart={handleComposerCompositionStart}
          onCompositionUpdate={handleComposerCompositionUpdate}
          onCompositionEnd={handleComposerCompositionEnd}
          onBlur={() => {
            isComposingRef.current = false;
            ime.reset();
          }}
          onKeyDown={handleComposerKeyDown}
          {...axProps("nx-composer-input-prompt", dict.canvas.composerAria)}
        />

        {htmlDraftOpen && (
          <form
            className="nx-html-card-draft"
            onSubmit={(event) => {
              event.preventDefault();
              const spec = {
                title: htmlTitleDraft.trim() || dict.canvas.htmlCardDefaultTitle,
                html: htmlSourceDraft,
                height_px: 360,
                sandbox_policy: "scripts",
              };
              void nexusBridge.previewHtmlCard(spec).then((preview) => {
                if (preview.kind !== "html_card_previewed" || !preview.accepted) return;
                return nexusBridge.renderHtmlCard(sessionId, spec).then(() => {
                  const card = {
                    id: `${spec.title}:${spec.html}`,
                    title: spec.title,
                    html: spec.html,
                    height: spec.height_px,
                  };
                  setLocalRenderedHtmlCards((cards) => {
                    const next = [...(htmlCardsBySession.get(sessionId) ?? cards)];
                    if (!next.some((item) => item.id === card.id)) next.push(card);
                    htmlCardsBySession.set(sessionId, next);
                    return next;
                  });
                  setHtmlDraftOpen(false);
                });
              });
            }}
          >
            <input
              aria-label={dict.canvas.htmlCardTitleAria}
              value={htmlTitleDraft}
              onChange={(event) => setHtmlTitleDraft(event.target.value)}
            />
            <button type="submit" className="nx-mini-btn">
              {dict.canvas.htmlCardPreviewBtn}
            </button>
            <button
              type="button"
              className="nx-icon-btn"
              aria-label={dict.canvas.close}
              onClick={() => setHtmlDraftOpen(false)}
            >
              <X size={12} aria-hidden="true" />
            </button>
            <textarea
              aria-label={dict.canvas.htmlCardSourceAria}
              value={htmlSourceDraft}
              onChange={(event) => setHtmlSourceDraft(event.target.value)}
            />
          </form>
        )}

        <div className="nx-composer-toolbar">
          <div className="nx-composer-controls-left">
            {/* Group 1: Minimalist Borderless-at-Rest Icon Actions (+ Attach, @file, /skill) */}
            <div className="nx-composer-icon-group">
              <button
                type="button"
                className="nx-composer-icon-pill"
                data-tooltip={dict.v3.attachMediaAria}
                title={dict.v3.attachMediaAria}
                onClick={() => filePickerRef.current?.click()}
                {...axProps("nx-composer-btn-attach-media", dict.v3.attachMediaAria)}
              >
                <Paperclip size={14} strokeWidth={1.75} aria-hidden="true" />
              </button>

              <button
                type="button"
                className="nx-composer-icon-pill"
                data-tooltip={dict.canvas.attachFileAria}
                title={dict.canvas.attachFileAria}
                onClick={() => {
                  setDraft((prev) => `${prev}${prev && !prev.endsWith(" ") ? " " : ""}@`);
                  setPopoverMode("file");
                  setPopoverQuery("");
                  requestAnimationFrame(() => composerInputRef.current?.focus());
                }}
                {...axProps("nx-composer-btn-at-file", dict.canvas.attachFileAria)}
              >
                <AtSign size={14} strokeWidth={1.75} aria-hidden="true" />
              </button>

              <button
                type="button"
                className="nx-composer-icon-pill"
                data-tooltip={dict.canvas.insertSkillAria}
                title={dict.canvas.insertSkillAria}
                onClick={() => {
                  setDraft((prev) => `${prev}${prev && !prev.endsWith(" ") ? " " : ""}/`);
                  setPopoverMode("skill");
                  setPopoverQuery("");
                  requestAnimationFrame(() => composerInputRef.current?.focus());
                }}
                {...axProps("nx-composer-btn-slash-skill", dict.canvas.insertSkillAria)}
              >
                <Slash size={14} strokeWidth={1.75} aria-hidden="true" />
              </button>
            </div>

            <span className="nx-composer-divider" aria-hidden="true" />

            {/* Group 2: Compact Ghost Model & Reasoning Trigger */}
            <div className="nx-model-popover-anchor" ref={modelPopoverRef}>
              <button
                type="button"
                className={`nx-model-trigger ${modelPopoverOpen ? "is-active" : ""}`}
                aria-expanded={modelPopoverOpen}
                data-tooltip={dict.canvas.modelPopoverAria}
                title={dict.canvas.modelPopoverAria}
                onClick={() => {
                  setPermMenuOpen(false);
                  setFullAccessConfirmOpen(false);
                  setModelPopoverOpen((open) => {
                    const next = !open;
                    if (next && modelCatalogSource === "fallback" && !modelCatalogLoading) {
                      void onRefreshModels?.();
                    }
                    return next;
                  });
                }}
                {...axProps("nx-composer-btn-model-controls", dict.canvas.modelPopoverAria)}
              >
                <span className={`nx-model-dot ${rwiModeEnabled ? "is-rwi" : ""}`} aria-hidden="true" />
                <span className="nx-model-trigger-label">
                  {currentModelShortLabel} · {currentReasoningShortLabel}
                </span>
                <ChevronDown size={11} strokeWidth={1.9} aria-hidden="true" />
              </button>

              <div
                className={`nx-composer-popover nx-composer-model-popover ${
                  modelPopoverOpen ? "is-open" : ""
                }`}
                role="group"
                aria-label={dict.canvas.modelPopoverAria}
              >
                {/* Section 1: Model & Reasoning */}
                <div className="nx-popover-section">
                  <div className="nx-popover-section-head">
                    <SlidersHorizontal size={11} strokeWidth={1.9} aria-hidden="true" />
                    <span>{dict.canvas.modelPopoverGroupModel}</span>
                  </div>

                  <div className="nx-model-option-control is-model-catalog">
                    <span className="nx-model-picker-label">
                      <span>{dict.canvas.modelPopoverModelLabel}</span>
                      <span className={`nx-model-catalog-badge is-${modelCatalogSource}`}>
                        {modelCatalogSource === "live"
                          ? `Magpie · ${catalogModels.length}`
                          : isEn
                            ? "Offline fallback"
                            : "离线兜底"}
                      </span>
                    </span>
                    <div className="nx-model-picker-tools">
                      <input
                        type="search"
                        value={modelSearch}
                        placeholder={isEn ? "Search models" : "搜索模型"}
                        aria-label={isEn ? "Search models" : "搜索模型"}
                        className="nx-model-search-input"
                        onChange={(event) => setModelSearch(event.target.value)}
                      />
                      <button
                        type="button"
                        className="nx-icon-btn nx-model-refresh-btn"
                        aria-label={isEn ? "Refresh models" : "刷新模型"}
                        title={isEn ? "Refresh models" : "刷新模型"}
                        disabled={modelCatalogLoading}
                        onClick={() => void onRefreshModels?.()}
                      >
                        <RotateCcw size={12} className={modelCatalogLoading ? "is-spinning" : ""} aria-hidden="true" />
                      </button>
                    </div>
                    <div className="nx-model-catalog-groups" aria-live="polite">
                      {[...new Set(filteredCatalogModels.map((model) => model.owned_by ?? model.provider))].map((owner) => (
                        <button
                          key={owner}
                          type="button"
                          className={`nx-model-catalog-group ${modelSearch.trim().toLowerCase() === owner.toLowerCase() ? "is-active" : ""}`}
                          onClick={() =>
                            setModelSearch((prev) =>
                              prev.trim().toLowerCase() === owner.toLowerCase() ? "" : owner
                            )
                          }
                        >
                          <span className="nx-model-catalog-owner">{owner}</span>
                          <span className="nx-model-catalog-count">
                            {filteredCatalogModels.filter((model) => (model.owned_by ?? model.provider) === owner).length}
                          </span>
                        </button>
                      ))}
                    </div>
                    <GlassSelect
                      value={selectedModel}
                      options={modelSelectOptions.length > 0 ? modelSelectOptions : MODEL_OPTIONS.map((opt) => ({ value: opt.id, label: opt.label }))}
                      onChange={(next) => onSelectModel(next)}
                      className="nx-model-select"
                      size="sm"
                      {...axProps("nx-composer-select-model", dict.canvas.modelSelectAria)}
                    />
                  </div>

                  <label className="nx-model-option-control">
                    <span>{dict.canvas.reasoningEffort}</span>
                    <GlassSelect
                      aria-label={dict.canvas.reasoningEffort}
                      size="sm"
                      value={modelOptions.reasoning_effort}
                      options={reasoningOptions.map((option) => ({
                        value: option,
                        label: formatEffortOptionLabel(option, isEn),
                      }))}
                      onChange={(next) =>
                        handleModelOptionPatch({ reasoning_effort: next })
                      }
                    />
                  </label>

                  <label className="nx-model-option-control">
                    <span>{dict.canvas.serviceTier}</span>
                    <GlassSelect
                      aria-label={dict.canvas.serviceTier}
                      size="sm"
                      value={
                        serviceTierOptions.includes(modelOptions.service_tier)
                          ? modelOptions.service_tier
                          : "default"
                      }
                      options={[...new Set(["default", "priority", ...serviceTierOptions])].map(
                        (option) => ({
                          value: option,
                          label:
                            option === "default"
                              ? dict.canvas.serviceTierDefault
                              : option === "priority"
                                ? dict.canvas.serviceTierPriority
                                : option,
                        })
                      )}
                      onChange={(next) =>
                        handleModelOptionPatch({ service_tier: next })
                      }
                    />
                  </label>

                  {verbosityOptions.length > 0 && (
                    <label className="nx-model-option-control">
                      <span>{dict.canvas.verbosity}</span>
                      <GlassSelect
                        aria-label={dict.canvas.verbosity}
                        size="sm"
                        value={
                          verbosityOptions.includes(modelOptions.verbosity)
                            ? modelOptions.verbosity
                            : verbosityOptions[0]
                        }
                        options={verbosityOptions.map((option) => ({
                          value: option,
                          label: formatVerbosityOptionLabel(option, isEn),
                        }))}
                        onChange={(next) =>
                          handleModelOptionPatch({ verbosity: next })
                        }
                      />
                    </label>
                  )}
                </div>
              </div>
            </div>

            {/* Zero-visual-footprint accessible shortcuts for standalone frozen parity tests (Output Disclosure & Scheduled Tasks) */}
            <div
              className="nx-sr-only"
              style={{
                position: "absolute",
                width: 1,
                height: 1,
                overflow: "hidden",
                clipPath: "inset(50%)",
                whiteSpace: "nowrap",
              }}
            >
              <button
                type="button"
                aria-label={dict.canvas.outputDisclosure}
                aria-expanded={disclosureOpen}
                onClick={() => setDisclosureOpen((open) => !open)}
              >
                {dict.canvas.outputDisclosure}
              </button>
              {disclosureOpen && (
                <div role="group" aria-label={dict.canvas.outputDisclosure}>
                  {(["compact", "balanced", "verbose"] as const).map((level) => (
                    <button
                      key={level}
                      type="button"
                      aria-pressed={disclosure === level}
                      onClick={() => {
                        setDisclosure(level);
                        setDisclosureOpen(false);
                        if (!onChangeOutputDisclosure) {
                          void nexusBridge.setOutputDisclosure(level);
                        }
                      }}
                    >
                      {dict.canvas.disclosureLevels[level]}
                    </button>
                  ))}
                </div>
              )}
              <button
                type="button"
                aria-label={dict.canvas.scheduledTasks}
                onClick={() => {
                  if (onOpenScheduledTasks) {
                    onOpenScheduledTasks();
                  } else {
                    setScheduledTasksOpen(true);
                  }
                }}
              >
                {dict.canvas.scheduledTasks}
              </button>
            </div>

            {/* Group 3: Icon-Only Permission Mode Trigger + Full Access Secondary Confirmation */}
            <div className="nx-perm-menu-wrap" ref={permMenuRef}>
              <button
                type="button"
                aria-haspopup="menu"
                aria-expanded={permMenuOpen}
                className={`nx-perm-pill is-${permissionMode} ${permMenuOpen ? "is-open" : ""}`}
                data-tooltip={
                  isEn
                    ? `Permissions: ${currentPermInfo.short}`
                    : `权限模式：${currentPermInfo.short}`
                }
                title={
                  isEn
                    ? `Permissions: ${currentPermInfo.short}`
                    : `权限模式：${currentPermInfo.short}`
                }
                onClick={() => {
                  setModelPopoverOpen(false);
                  setFullAccessConfirmOpen(false);
                  setPermMenuOpen((v) => !v);
                }}
                {...axProps("nx-composer-btn-permission-mode", dict.canvas.permissionModeAria)}
              >
                <CurrentPermIcon size={14} strokeWidth={1.85} aria-hidden="true" />
                <span className="nx-sr-only">{currentPermInfo.short}</span>
                {permissionMode === "full_access" && (
                  <span className="nx-perm-active-dot" aria-hidden="true" />
                )}
              </button>

              {permMenuOpen && (
                <div className="nx-perm-popover" role={fullAccessConfirmOpen ? "alertdialog" : "menu"}>
                  {fullAccessConfirmOpen ? (
                    <div className="nx-perm-confirm-panel">
                      <div className="nx-perm-confirm-head">
                        <ShieldAlert size={14} strokeWidth={2} aria-hidden="true" />
                        <span>
                          {isEn ? "Enable Full Access?" : "确认开启「完全访问」？"}
                        </span>
                      </div>
                      <p className="nx-perm-confirm-body">
                        {isEn
                          ? "The agent will automatically run file edits and shell commands within sandbox and L2 safety baselines without per-step prompts. L2 hard guards (Keychain, OS auth, anti-self-tamper) stay enforced."
                          : "开启后，智能体将在沙箱与 L2 安全基线内自动执行文件修改与终端命令，不再逐次弹窗询问。钥匙串、系统鉴权与防自篡改等 L2 硬护栏仍强制生效。"}
                      </p>
                      <div className="nx-perm-confirm-actions">
                        <button
                          type="button"
                          className="nx-perm-confirm-cancel"
                          onClick={() => setFullAccessConfirmOpen(false)}
                        >
                          {isEn ? "Cancel" : "取消"}
                        </button>
                        <button
                          type="button"
                          className="nx-perm-confirm-accept"
                          onClick={() => {
                            onSelectPermissionMode("full_access");
                            setFullAccessConfirmOpen(false);
                            setPermMenuOpen(false);
                          }}
                          {...axProps(
                            "nx-composer-perm-confirm-full-access",
                            isEn ? "Confirm Full Access" : "确认开启完全访问"
                          )}
                        >
                          {isEn ? "Confirm Full Access" : "确认开启完全访问"}
                        </button>
                      </div>
                    </div>
                  ) : (
                    PERMISSION_MODES.map((m) => {
                      const info = dict.permissions[m];
                      const active = m === permissionMode;
                      const ModeIcon =
                        m === "plan"
                          ? Eye
                          : m === "auto_edit"
                            ? ShieldCheck
                            : m === "full_access"
                              ? ShieldAlert
                              : Shield;
                      return (
                        <button
                          key={m}
                          type="button"
                          role="menuitemradio"
                          aria-checked={active}
                          className={`nx-perm-popover-item is-${m} ${active ? "is-selected" : ""}`}
                          onClick={() => {
                            if (m === "full_access" && permissionMode !== "full_access") {
                              setFullAccessConfirmOpen(true);
                              return;
                            }
                            onSelectPermissionMode(m);
                            setPermMenuOpen(false);
                          }}
                          {...axProps(`nx-composer-perm-opt-${m}`, info.label)}
                        >
                          <div className="nx-perm-opt-top">
                            <span className="nx-perm-opt-title-wrap">
                              <ModeIcon size={13} strokeWidth={1.85} aria-hidden="true" />
                              <span className="nx-perm-opt-label">{info.short}</span>
                            </span>
                            {active && <Check size={12} strokeWidth={2} aria-hidden="true" />}
                          </div>
                          <div className="nx-perm-opt-desc">{info.desc}</div>
                        </button>
                      );
                    })
                  )}
                  {!fullAccessConfirmOpen && (
                    <>
                      <div className="nx-popover-divider" role="separator" />
                      <button
                        type="button"
                        role="menuitemcheckbox"
                        aria-checked={rwiModeEnabled}
                        className={`nx-popover-switch-row ${rwiModeEnabled ? "is-enabled" : ""}`}
                        onClick={() => {
                          onToggleRwiMode();
                          setPermMenuOpen(false);
                        }}
                        {...axProps("nx-composer-btn-rwi-toggle", dict.canvas.rwiToggleAria)}
                      >
                        <span className="nx-popover-switch-ident">
                          <Monitor size={13} strokeWidth={1.85} aria-hidden="true" />
                          <span>
                            {dict.canvas.rwiSwitchLabel}
                            {(rwiStatus?.active_leases.length ?? 0) > 0
                              ? ` (${rwiStatus!.active_leases.length})`
                              : ""}
                          </span>
                        </span>
                        <span
                          className={`nx-mini-switch ${rwiModeEnabled ? "is-on" : ""}`}
                          aria-hidden="true"
                        >
                          <span className="nx-mini-switch-thumb" />
                        </span>
                      </button>
                    </>
                  )}
                </div>
              )}
            </div>
          </div>

          {/* Persistent Stop button whenever running (never hidden while user types a draft!) */}
          <div className="nx-composer-controls-right">
            {isRunning && (
              <button
                type="button"
                className="nx-composer-send-btn is-stop"
                title={dict.canvas.stopTurnTooltip}
                onClick={() => {
                  setEscStopArmedUntil(0);
                  void onCancelTurn();
                }}
                {...axProps("nx-composer-btn-stop-turn", dict.v3.stopTurnAria)}
              >
                <Square size={11} strokeWidth={2.4} fill="currentColor" aria-hidden="true" focusable="false" />
              </button>
            )}
            {isRunning && hasComposerContent ? (
              <button
                type="button"
                disabled={submitting}
                className="nx-composer-send-btn is-midturn-send"
                title={dict.canvas.midturnSendTooltip}
                onClick={() => void handleQueueClick()}
                {...axProps("nx-composer-btn-send", dict.canvas.midturnSendTooltip)}
              >
                <ArrowUp size={15} strokeWidth={2.2} aria-hidden="true" focusable="false" />
              </button>
            ) : !isRunning ? (
              <button
                type="button"
                disabled={!hasComposerContent || submitting}
                className="nx-composer-send-btn"
                title={dict.canvas.sendTooltip}
                onClick={() => void handleSend()}
                {...axProps("nx-composer-btn-send", dict.canvas.sendAria)}
              >
                <ArrowUp size={15} strokeWidth={2.2} aria-hidden="true" focusable="false" />
              </button>
            ) : null}
          </div>
        </div>
      </div>
    </div>
  );

  const inlineCtx = useMemo<InlineRenderContext>(
    () => ({
      dict,
      onOpenFilePreview,
      onOpenUrlPreview,
    }),
    [dict, onOpenFilePreview, onOpenUrlPreview]
  );

  const prevConversationTurnsRef = useRef<ConversationTurn[]>([]);
  const conversationTurns = useMemo(() => {
    const next = buildConversationTurns(
      messages,
      toolTraces,
      sessionStatus,
      prevConversationTurnsRef.current
    );
    prevConversationTurnsRef.current = next;
    return next;
  }, [messages, toolTraces, sessionStatus]);

  const minimapEntries = useMemo<SessionMinimapEntry[]>(() => {
    const list: SessionMinimapEntry[] = [];
    for (const turn of conversationTurns) {
      if (turn.userMessage) {
        const cleaned = sanitizeAssistantText(turn.userMessage.content).replace(/\s+/g, " ").trim();
        list.push({
          id: `msg:${turn.userMessage.id}`,
          turnIndex: turn.turnIndex,
          kind: "user",
          charCount: cleaned.length,
          toolCount: turn.traces.length,
          preview: cleaned.slice(0, 72) + (cleaned.length > 72 ? "…" : ""),
          streaming: false,
        });
      }
      const mappedCallIds = new Set(
        turn.assistantMessages.flatMap((message) =>
          (message.timeline ?? []).flatMap((item) => item.kind === "tool_group" ? item.callIds : [])
        )
      );
      const orphanTraces = turn.traces.filter((trace) => !mappedCallIds.has(trace.call_id));
      if (orphanTraces.length > 0) {
        const toolSummary = orphanTraces
          .slice(0, 3)
          .map((tr) => formatToolStepPresentation(tr, isEn).title)
          .join(" · ");
        list.push({
          id: `tools:turn-${turn.turnIndex}`,
          turnIndex: turn.turnIndex,
          kind: "tools",
          charCount: orphanTraces.reduce(
            (acc, tr) => acc + tr.summary.length + (tr.arguments_preview?.length ?? 0),
            0
          ),
          toolCount: orphanTraces.length,
          preview: toolSummary,
          streaming: orphanTraces.some((tr) => tr.status === "running" || tr.status === "pending"),
        });
      }
      for (const msg of turn.assistantMessages) {
        const timeline = msg.timeline ?? [];
        if (timeline.length === 0) {
          const cleaned = sanitizeAssistantText(msg.content).replace(/\s+/g, " ").trim();
          list.push({
            id: `msg:${msg.id}`,
            turnIndex: turn.turnIndex,
            kind: "assistant",
            charCount: cleaned.length,
            toolCount: 0,
            preview: cleaned.slice(0, 72) + (cleaned.length > 72 ? "…" : ""),
            streaming: msg.streaming,
          });
          continue;
        }
        for (const item of timeline) {
          const relatedTraces = item.kind === "tool_group"
            ? turn.traces.filter((trace) => item.callIds.includes(trace.call_id))
            : [];
          const text =
            item.kind === "tool_group"
              ? relatedTraces.map((trace) => formatToolStepPresentation(trace, isEn).title).join(" · ")
              : item.kind === "turn_error"
                ? `${item.code}: ${item.message}`
                : item.kind === "phase_checkpoint"
                  ? `${item.phase}: ${item.summary}`
                  : item.kind === "course_correction"
                    ? `${item.action}: ${item.reason}`
                    : item.text;
          const cleaned = sanitizeAssistantText(text).replace(/\s+/g, " ").trim();
          list.push({
            id: item.kind === "tool_group" ? `tools:${turn.id}:${item.id}` : `timeline:${item.id}`,
            turnIndex: turn.turnIndex,
            kind: item.kind === "tool_group" ? "tools" : "assistant",
            charCount: cleaned.length,
            toolCount: relatedTraces.length,
            preview: cleaned.slice(0, 72) + (cleaned.length > 72 ? "…" : ""),
            streaming: item.kind === "tool_group" ? relatedTraces.some((trace) => trace.status === "running" || trace.status === "pending") : item.streaming,
          });
        }
      }
    }
    return list;
  }, [conversationTurns, isEn]);

  const sessionMetrics = useMemo(() => {
    const userTurns = messages.filter((m) => m.role === "user").length;
    const turnCount = userTurns > 0 ? userTurns : messages.length > 0 ? 1 : 0;
    const totalToolDurationMs = toolTraces.reduce(
      (sum, tr) => sum + (typeof tr.duration_ms === "number" ? tr.duration_ms : 0),
      0
    );
    const totalChars =
      messages.reduce((sum, m) => sum + m.content.length + (m.thinking?.length ?? 0), 0) +
      toolTraces.reduce(
        (sum, tr) =>
          sum + tr.summary.length + (tr.arguments_preview?.length ?? 0) + (tr.output_preview?.length ?? 0),
        0
      );
    const estimatedTokens = Math.max(0, Math.round(totalChars / 2.6));
    return { turnCount, totalToolDurationMs, estimatedTokens };
  }, [messages, toolTraces]);

  minimapEntriesRef.current = minimapEntries;

  useEffect(() => {
    if (minimapEntries.length === 0) {
      setActiveMinimapId(null);
      return;
    }
    setActiveMinimapId((prev) =>
      prev && minimapEntries.some((entry) => entry.id === prev)
        ? prev
        : minimapEntries[minimapEntries.length - 1].id
    );
  }, [minimapEntries]);

  // IntersectionObserver for minimap active anchor (zero per-frame querySelectorAll + getBoundingClientRect!)
  useEffect(() => {
    const scroller = canvasScrollRef.current;
    if (!scroller || minimapEntries.length === 0) return;
    if (typeof IntersectionObserver === "undefined") return;

    const visibleMap = new Map<string, number>();
    const io = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          const id = (entry.target as HTMLElement).dataset.minimapId;
          if (!id) continue;
          if (entry.isIntersecting) {
            visibleMap.set(id, entry.boundingClientRect.top);
          } else {
            visibleMap.delete(id);
          }
        }
        const { hasOverflow, distFromBottom } = computeScrollBottomState(scroller);
        if (!hasOverflow || distFromBottom <= 24) {
          const latest = minimapEntriesRef.current[minimapEntriesRef.current.length - 1];
          if (latest) {
            setActiveMinimapId(latest.id);
            return;
          }
        }
        if (visibleMap.size > 0) {
          let topMostId: string | null = null;
          let topMostY = Number.POSITIVE_INFINITY;
          for (const [id, y] of visibleMap) {
            if (y < topMostY) {
              topMostY = y;
              topMostId = id;
            }
          }
          if (topMostId) setActiveMinimapId(topMostId);
        }
      },
      { root: scroller, threshold: [0, 0.25] }
    );

    const anchors = scroller.querySelectorAll<HTMLElement>("[data-minimap-id]");
    anchors.forEach((el) => io.observe(el));

    return () => {
      io.disconnect();
    };
  }, [sessionId, minimapEntries.length, visibleTurnWindow, computeScrollBottomState]);

  const handleSelectMinimapEntry = useCallback(
    (entryId: string) => {
      setActiveMinimapId(entryId);
      const scroller = canvasScrollRef.current;
      if (!scroller) return;
      const anchors = Array.from(scroller.querySelectorAll<HTMLElement>("[data-minimap-id]"));
      const target = anchors.find((el) => el.dataset.minimapId === entryId);
      if (target && typeof target.scrollIntoView === "function") {
        // Transition to DETACHED before scrolling so follow-bottom NEVER fights anchor jump
        dispatchScrollAction({
          type: "ANCHOR_NAVIGATE",
          anchor: { anchorId: entryId, offsetTop: 0, scrollTop: scroller.scrollTop },
        });
        target.scrollIntoView({ behavior: "smooth", block: "start" });
      }
    },
    [dispatchScrollAction]
  );

  // V031-LIVE-1: Key Turn Diff summary pills strictly by `turnId` (never session-wide!)
  // and cleanly hide/archive rolled-back batches so stale diff banners never linger.
  const { turnChangeSummaryByTurnId, orphanTurnChangeSummary } = useMemo(() => {
    const activeBatches = stagedBatches.filter(
      (b) => b.status !== "rolled_back" && b.rollback_available !== false
    );
    if (activeBatches.length === 0) {
      return {
        turnChangeSummaryByTurnId: new Map<string, ReturnType<typeof coalesceTurnChangeSummary>>(),
        orphanTurnChangeSummary: null as ReturnType<typeof coalesceTurnChangeSummary>,
      };
    }
    if (conversationTurns.length === 0) {
      return {
        turnChangeSummaryByTurnId: new Map<string, ReturnType<typeof coalesceTurnChangeSummary>>(),
        orphanTurnChangeSummary: coalesceTurnChangeSummary(`${sessionId || "session"}:orphan`, activeBatches),
      };
    }

    const grouped = new Map<string, StagedDiffBatchSummary[]>();
    for (const batch of activeBatches) {
      let targetTurn: ConversationTurn | undefined;

      // Priority 1: Explicit `turn_id`
      if (batch.turn_id) {
        targetTurn = conversationTurns.find((t) => t.id === batch.turn_id);
      }

      // Priority 2: Explicit `turn_index` (1-based)
      if (!targetTurn && typeof batch.turn_index === "number" && batch.turn_index > 0) {
        targetTurn =
          conversationTurns.find((t) => t.turnIndex === batch.turn_index) ??
          conversationTurns[Math.min(batch.turn_index - 1, conversationTurns.length - 1)];
      }

      // Priority 3: Ledger sequence range matching turn user message
      if (!targetTurn && typeof batch.ledger_seq === "number" && batch.ledger_seq > 0) {
        for (let i = conversationTurns.length - 1; i >= 0; i -= 1) {
          const uSeq = conversationTurns[i].userMessage?.ledgerSeq;
          if (typeof uSeq === "number" && uSeq > 0 && uSeq <= batch.ledger_seq) {
            targetTurn = conversationTurns[i];
            break;
          }
        }
      }

      // Priority 4: Timestamp window matching turn createdAtMs
      if (!targetTurn && typeof batch.created_at_ms === "number" && batch.created_at_ms > 0) {
        for (let i = conversationTurns.length - 1; i >= 0; i -= 1) {
          const tTs =
            conversationTurns[i].userMessage?.createdAtMs ??
            conversationTurns[i].assistantMessages[0]?.createdAtMs ??
            0;
          if (tTs > 0 && tTs <= batch.created_at_ms) {
            targetTurn = conversationTurns[i];
            break;
          }
        }
      }

      // Priority 5: Fallback to latest turn for single-turn synthetic fixtures without metadata
      if (!targetTurn) {
        targetTurn = conversationTurns[conversationTurns.length - 1];
      }

      const bucket = grouped.get(targetTurn.id);
      if (bucket) {
        bucket.push(batch);
      } else {
        grouped.set(targetTurn.id, [batch]);
      }
    }

    const summaryMap = new Map<string, ReturnType<typeof coalesceTurnChangeSummary>>();
    for (const [turnIdKey, turnBatches] of grouped.entries()) {
      const summary = coalesceTurnChangeSummary(turnIdKey, turnBatches);
      if (summary && summary.reviewState !== "rolled_back") {
        summaryMap.set(turnIdKey, summary);
      }
    }
    return {
      turnChangeSummaryByTurnId: summaryMap,
      orphanTurnChangeSummary: null as ReturnType<typeof coalesceTurnChangeSummary>,
    };
  }, [sessionId, stagedBatches, conversationTurns]);

  const hiddenTurnsCount = Math.max(0, conversationTurns.length - visibleTurnWindow);
  const visibleTurns = useMemo(
    () =>
      hiddenTurnsCount > 0
        ? conversationTurns.slice(hiddenTurnsCount)
        : conversationTurns,
    [conversationTurns, hiddenTurnsCount]
  );

  // Consume FTS5 cross-session search target ledger_seq and scroll directly to the matched message
  useEffect(() => {
    if (!targetScrollRequest || targetScrollRequest.sessionId !== sessionId) return;
    if (messages.length === 0) return;

    const targetSeq = targetScrollRequest.ledgerSeq;
    let matchedMsg: ConversationMessage | undefined = messages.find(
      (m) => typeof m.ledgerSeq === "number" && m.ledgerSeq === targetSeq
    );
    if (!matchedMsg) {
      matchedMsg = messages.find(
        (m) => typeof m.ledgerSeq === "number" && m.ledgerSeq > 0 && m.ledgerSeq >= targetSeq
      );
    }
    if (!matchedMsg) {
      for (let i = messages.length - 1; i >= 0; i -= 1) {
        const seq = messages[i].ledgerSeq;
        if (typeof seq === "number" && seq > 0 && seq <= targetSeq) {
          matchedMsg = messages[i];
          break;
        }
      }
    }

    if (matchedMsg && hiddenTurnsCount > 0) {
      const turnIdx = conversationTurns.findIndex(
        (t) =>
          t.userMessage?.id === matchedMsg!.id ||
          t.assistantMessages.some((a) => a.id === matchedMsg!.id)
      );
      if (turnIdx >= 0 && turnIdx < hiddenTurnsCount) {
        setVisibleTurnWindow(conversationTurns.length);
        return;
      }
    }

    const scroller = canvasScrollRef.current;
    if (!scroller) return;

    const exactEl = scroller.querySelector<HTMLElement>(`[data-ledger-seq="${targetSeq}"]`);
    const anchorEl =
      exactEl ??
      (matchedMsg
        ? scroller.querySelector<HTMLElement>(
            `[data-scroll-anchor="msg:${CSS.escape ? CSS.escape(matchedMsg.id) : matchedMsg.id}"]`
          )
        : null);

    if (anchorEl) {
      if (followRafRef.current !== null) {
        cancelAnimationFrame(followRafRef.current);
        followRafRef.current = null;
      }
      const anchorId = anchorEl.dataset.scrollAnchor ?? `ledger:${targetSeq}`;
      dispatchScrollAction({
        type: "ANCHOR_NAVIGATE",
        anchor: { anchorId, offsetTop: 0, scrollTop: scroller.scrollTop },
      });
      if (typeof anchorEl.scrollIntoView === "function") {
        anchorEl.scrollIntoView({ behavior: "smooth", block: "center" });
      }
      lastScrollTopRef.current = scroller.scrollTop;
      onTargetScrollHandled?.(targetScrollRequest.nonce);
    }
  }, [
    targetScrollRequest,
    sessionId,
    messages,
    conversationTurns,
    hiddenTurnsCount,
    dispatchScrollAction,
    onTargetScrollHandled,
  ]);

  return (
    <main
      ref={canvasRootRef}
      className="nx-canvas"
      style={{ ["--nx-chat-font-size" as string]: `${fontSizePx}px` }}
      {...axProps("nx-canvas-main-conversation", dict.canvas.regionAria)}
    >
      {sessionId && (
        <SessionDetailCard
          dict={dict}
          sessionId={sessionId}
          sessionStatus={sessionStatus}
          selectedModelLabel={currentModelShortLabel}
          reasoningEffort={modelOptions.reasoning_effort}
          serviceTier={modelOptions.service_tier}
          projectName={projectName}
          branchLabel={branchLabel}
          worktreePath={worktreePath ?? null}
          projectRootPath={projectRootPath}
          turnCount={sessionMetrics.turnCount}
          toolCallCount={toolTraces.length}
          totalToolDurationMs={sessionMetrics.totalToolDurationMs}
          estimatedTokens={sessionMetrics.estimatedTokens}
          contextBudget={contextBudget}
          sessionCost={sessionCost}
          sessionUpdatedAtMs={sessionUpdatedAtMs}
          sessionCreatedAtMs={sessionCreatedAtMs}
          onCopySessionId={onCopySessionId}
          onOpenGitPanel={onOpenGitPanel}
          onOpenBottomTerminal={onOpenBottomTerminal}
        />
      )}

      {!hasConversationActivity ? (
        /* High-Craft Calm Centered Focal Workspace (NO blue sparkles, NO heavy 4-card grid!) */
        <div className="nx-focal-empty">
          <WallpaperLayer
            scene="startup"
            config={appearance.wallpapers.startup}
            resolvedTheme={appearance.resolvedTheme}
            material={appearance.uiMaterial}
            reduceMotion={appearance.reduceMotion}
            gpuBudget={appearance.gpuBudget}
          />
          <section className="nx-welcome-stage" aria-label={dict.canvas.welcomeTitle}>
            <div className="nx-welcome-identity">
              <NexusLogo size={46} variant="badge" animated />
              <span className="nx-welcome-project-pill">
                <span>{projectName}</span>
                {isGitRepo !== false && branchLabel.trim() && (
                  <>
                    <span className="nx-dot-sep" aria-hidden="true">
                      ·
                    </span>
                    <GitBranch size={11} strokeWidth={1.75} aria-hidden="true" />
                    <span>{branchLabel}</span>
                  </>
                )}
              </span>
            </div>

            <h2 className="nx-welcome-title">{dict.canvas.welcomeTitle}</h2>
            <p className="nx-welcome-subtitle">{dict.canvas.welcomeSubtitle}</p>

            <div className="nx-focal-composer-slot">{composerElement}</div>

            <div
              className="nx-starter-chips"
              role="list"
              {...axProps("nx-canvas-list-starters", dict.canvas.startersAria)}
            >
              {dict.canvas.starters.map((item) => (
                <button
                  key={item.id}
                  type="button"
                  role="listitem"
                  className="nx-starter-chip"
                  onClick={() => void handleStarterClick(item)}
                  {...axProps(`nx-canvas-btn-starter-${item.id}`, item.label)}
                >
                  <span>{item.label}</span>
                </button>
              ))}
            </div>
          </section>
        </div>
      ) : (
        <>
          <SessionMinimap
            dict={dict}
            entries={minimapEntries}
            activeId={activeMinimapId}
            onSelectEntry={handleSelectMinimapEntry}
          />

          <div className="nx-canvas-scroll" ref={canvasScrollRef}>
            <div className="nx-canvas-inner">
              <div
                className="nx-message-stream"
                ref={messageStreamRef}
                onMouseUp={syncSelectionAnchor}
                onKeyUp={syncSelectionAnchor}
              >
                {(() => {
                  const locale = isEn ? "en-US" : "zh-CN";
                  const hasAnyMessageTimestamp = messages.some(
                    (m) =>
                      typeof m.createdAtMs === "number" &&
                      Number.isFinite(m.createdAtMs) &&
                      m.createdAtMs > 0
                  );
                  const showLegacyActivityPill =
                    messages.length > 0 &&
                    !hasAnyMessageTimestamp &&
                    typeof sessionUpdatedAtMs === "number" &&
                    Number.isFinite(sessionUpdatedAtMs) &&
                    sessionUpdatedAtMs > 0;

                  let latestAssistantMsgId: string | null = null;
                  for (let i = conversationTurns.length - 1; i >= 0; i -= 1) {
                    const msgs = conversationTurns[i].assistantMessages;
                    if (msgs.length > 0) {
                      latestAssistantMsgId = msgs[msgs.length - 1].id;
                      break;
                    }
                  }

                  let lastRenderedDayKey: string | null = null;
                  const maybeDateDivider = (ts: number | null, keySuffix: string) => {
                    if (ts === null) return null;
                    const dayKey = getLocalDayKey(ts);
                    if (!dayKey || dayKey === lastRenderedDayKey) return null;
                    lastRenderedDayKey = dayKey;
                    const dateLabel = formatDateDividerLabel(ts, locale);
                    if (!dateLabel) return null;
                    return (
                      <div
                        key={`date-divider-${dayKey}-${keySuffix}`}
                        className="nx-date-divider"
                        role="separator"
                        aria-label={dateLabel}
                        data-day-key={dayKey}
                      >
                        <span className="nx-date-divider-pill">{dateLabel}</span>
                      </div>
                    );
                  };

                  return (
                    <>
                      {showLegacyActivityPill && (
                        <div className="nx-legacy-activity-wrap">
                          <div
                            className="nx-legacy-activity-pill"
                            role="note"
                            title={formatFullDateTime(sessionUpdatedAtMs)}
                          >
                            <time
                              dateTime={new Date(sessionUpdatedAtMs).toISOString()}
                              title={formatFullDateTime(sessionUpdatedAtMs)}
                            >
                              {isEn
                                ? `Last active: ${formatDetailedDateTime(sessionUpdatedAtMs, locale)}`
                                : `最近活动：${formatDetailedDateTime(sessionUpdatedAtMs, locale)}`}
                            </time>
                          </div>
                        </div>
                      )}
                      {hiddenTurnsCount > 0 && (
                        <div className="nx-load-earlier-turns">
                          <button
                            type="button"
                            className="nx-secondary-btn"
                            onClick={() => setVisibleTurnWindow((n) => n + 40)}
                            {...axProps(
                              "nx-canvas-btn-load-earlier",
                              isEn
                                ? `Load ${Math.min(40, hiddenTurnsCount)} earlier turns (${hiddenTurnsCount} hidden)`
                                : `加载更早的 ${Math.min(40, hiddenTurnsCount)} 轮对话（共隐藏 ${hiddenTurnsCount} 轮）`
                            )}
                          >
                            {isEn
                              ? `Load ${Math.min(40, hiddenTurnsCount)} earlier turns (${hiddenTurnsCount} hidden)`
                              : `加载更早的 ${Math.min(40, hiddenTurnsCount)} 轮对话（共隐藏 ${hiddenTurnsCount} 轮）`}
                          </button>
                        </div>
                      )}
                      {visibleTurns.map((turn) => {
                        const userTs =
                          turn.userMessage &&
                          typeof turn.userMessage.createdAtMs === "number" &&
                          Number.isFinite(turn.userMessage.createdAtMs) &&
                          turn.userMessage.createdAtMs > 0
                            ? turn.userMessage.createdAtMs
                            : null;
                        const turnLeadDivider = maybeDateDivider(userTs, turn.id);
                        const userSlug = turn.userMessage
                          ? turn.userMessage.id.toLowerCase().replace(/[^a-z0-9-]/g, "-")
                          : "";

                        return (
                          <React.Fragment key={turn.id}>
                            {turnLeadDivider}
                            <section
                              className={`nx-turn-group ${turn.isActive ? "is-active" : ""}`}
                              data-turn-index={turn.turnIndex}
                            >
                              {turn.userMessage && (
                                <article
                                  data-minimap-id={`msg:${turn.userMessage.id}`}
                                  data-scroll-anchor={`msg:${turn.userMessage.id}`}
                                  data-ledger-seq={
                                    typeof turn.userMessage.ledgerSeq === "number" &&
                                    turn.userMessage.ledgerSeq > 0
                                      ? turn.userMessage.ledgerSeq
                                      : undefined
                                  }
                                  className="nx-msg-row is-user"
                                >
                                  <div className="nx-user-bubble">
                                    {conversationTurns.length > 1 && (
                                      <span className="nx-turn-index-badge" aria-hidden="true">
                                        #{turn.turnIndex}
                                      </span>
                                    )}
                                    <span>{renderInlineMarkdown(turn.userMessage.content, inlineCtx)}</span>
                                  </div>
                                  <div className="nx-user-msg-meta">
                                    <div className="nx-msg-actions is-user-actions" role="toolbar">
                                      <button
                                        type="button"
                                        className={`nx-msg-action-btn ${copiedMsgId === turn.userMessage.id ? "is-active" : ""}`}
                                        data-tooltip={
                                          copiedMsgId === turn.userMessage.id
                                            ? dict.canvas.actionCopied
                                            : dict.canvas.actionCopy
                                        }
                                        title={
                                          copiedMsgId === turn.userMessage.id
                                            ? dict.canvas.actionCopied
                                            : dict.canvas.actionCopy
                                        }
                                        onClick={() =>
                                          handleCopyMessage(
                                            turn.userMessage!.id,
                                            turn.userMessage!.content
                                          )
                                        }
                                        {...axProps(`nx-user-copy-${userSlug}`, dict.canvas.actionCopy)}
                                      >
                                        {copiedMsgId === turn.userMessage.id ? (
                                          <Check size={12} strokeWidth={2} aria-hidden="true" />
                                        ) : (
                                          <Copy size={12} strokeWidth={1.75} aria-hidden="true" />
                                        )}
                                      </button>
                                      <button
                                        type="button"
                                        className="nx-msg-action-btn"
                                        data-tooltip={isEn ? "Edit & branch" : "编辑并分叉"}
                                        title={isEn ? "Edit & branch" : "编辑并分叉"}
                                        onClick={() => {
                                          const promptText = turn.userMessage!.content;
                                          const seqBefore =
                                            typeof turn.userMessage!.ledgerSeq === "number" &&
                                            turn.userMessage!.ledgerSeq > 0
                                              ? Math.max(0, turn.userMessage!.ledgerSeq - 1)
                                              : undefined;
                                          onForkAtMessage(seqBefore);
                                          draftRef.current = promptText;
                                          setDraft(promptText);
                                          requestAnimationFrame(() => composerInputRef.current?.focus());
                                        }}
                                        {...axProps(
                                          `nx-user-edit-fork-${userSlug}`,
                                          isEn ? "Edit & branch" : "编辑并分叉"
                                        )}
                                      >
                                        <Edit3 size={12} strokeWidth={1.75} aria-hidden="true" />
                                      </button>
                                    </div>
                                    {userTs !== null && (
                                      <time
                                        className="nx-msg-time"
                                        dateTime={new Date(userTs).toISOString()}
                                        title={formatFullDateTime(userTs, true)}
                                      >
                                        {formatMessageTime(userTs, locale)}
                                      </time>
                                    )}
                                  </div>
                                </article>
                              )}

                              {(() => {
                                const mappedCallIds = new Set(
                                  turn.assistantMessages.flatMap((message) =>
                                    (message.timeline ?? []).flatMap((item) => item.kind === "tool_group" ? item.callIds : [])
                                  )
                                );
                                const orphanTraces = turn.traces.filter((trace) => !mappedCallIds.has(trace.call_id));
                                return orphanTraces.length > 0 ? (
                                <TurnActivityAccordion
                                  turnId={turn.id}
                                  turnIndex={turn.turnIndex}
                                  traces={orphanTraces}
                                  isActive={turn.isActive}
                                  disclosure={disclosure}
                                  dict={dict}
                                  isEn={isEn}
                                  projectRootPath={projectRootPath}
                                  resolvedToolIcons={resolvedToolIcons}
                                  expandedOverride={expandedTurnActivity[turn.id]}
                                  expandedToolIds={expandedToolIds}
                                  onToggleAccordion={handleToggleTurnActivity}
                                  onToggleToolId={handleToggleToolId}
                                  onOpenFilePreview={onOpenFilePreview}
                                  onOpenUrlPreview={onOpenUrlPreview}
                                  onInspectToolTrace={onInspectToolTrace}
                                />
                                ) : null;
                              })()}

                              {turn.assistantMessages.map((msg) => {
                                const assistantTs =
                                  typeof msg.createdAtMs === "number" &&
                                  Number.isFinite(msg.createdAtMs) &&
                                  msg.createdAtMs > 0
                                    ? msg.createdAtMs
                                    : null;
                                const assistantDivider = maybeDateDivider(assistantTs, msg.id);
                                return (
                                  <React.Fragment key={msg.id}>
                                    {assistantDivider}
                                    <AssistantMessageBlock
                                      msg={msg}
                                      dict={dict}
                                      isEn={isEn}
                                      hasRunningTool={turn.traces.some(
                                        (tr) => tr.status === "running" || tr.status === "pending"
                                      )}
                                      sessionId={sessionId}
                                      inlineCtx={inlineCtx}
                                      thinkingOpen={Boolean(expandedThinking[msg.id])}
                                      expandedThinking={expandedThinking}
                                      copied={copiedMsgId === msg.id}
                                      pinned={Boolean(pinnedMessageIds[msg.id])}
                                      canUndo={Boolean(sessionId) && msg.id === latestAssistantMsgId}
                                      turnId={turn.id}
                                      turnIndex={turn.turnIndex}
                                      turnIsActive={turn.isActive}
                                      turnTraces={turn.traces}
                                      disclosure={disclosure}
                                      projectRootPath={projectRootPath}
                                      resolvedToolIcons={resolvedToolIcons}
                                      expandedTurnActivity={expandedTurnActivity}
                                      expandedToolIds={expandedToolIds}
                                      userPromptForTurn={turn.userMessage?.content}
                                      onToggleThinking={handleToggleThinking}
                                      onCopyMessage={handleCopyMessage}
                                      onForkAtMessage={onForkAtMessage}
                                      onPinMessage={handlePinMessage}
                                      onUndoLastTurn={onUndoLastTurn}
                                      onCopyCliRelay={onCopyCliRelay}
                                      onToggleTurnActivity={handleToggleTurnActivity}
                                      onToggleToolId={handleToggleToolId}
                                      onOpenFilePreview={onOpenFilePreview}
                                      onOpenUrlPreview={onOpenUrlPreview}
                                      onInspectToolTrace={onInspectToolTrace}
                                      onRegenerateTurn={onRegenerateTurn}
                                      onRetryTurn={onRetryTurn}
                                      onExportSession={onExportSession}
                                    />
                                  </React.Fragment>
                                );
                              })}

                              {(() => {
                                const thisTurnSummary = turnChangeSummaryByTurnId.get(turn.id);
                                if (!thisTurnSummary) return null;
                                return (
                                  <div
                                    className="nx-turn-change-pill"
                                    data-turn-id={turn.id}
                                    data-batch-count={thisTurnSummary.batchIds.length}
                                    data-file-count={thisTurnSummary.files.length}
                                  >
                                    <button
                                      type="button"
                                      className="nx-turn-change-pill-main"
                                      onClick={() => onInspectDiffBatch(thisTurnSummary.latestBatchId)}
                                      {...axProps(
                                        `nx-turn-change-summary-pill-${turn.turnIndex}`,
                                        isEn
                                          ? `Edited ${thisTurnSummary.files.length} files (+${thisTurnSummary.additions} −${thisTurnSummary.deletions}) · Review changes`
                                          : `已修改 ${thisTurnSummary.files.length} 个文件 (+${thisTurnSummary.additions} −${thisTurnSummary.deletions}) · 审阅变更`
                                      )}
                                    >
                                      <FileDiff size={13} strokeWidth={1.85} aria-hidden="true" />
                                      <span className="nx-turn-change-pill-count">
                                        {isEn
                                          ? `Edited ${thisTurnSummary.files.length} ${thisTurnSummary.files.length === 1 ? "file" : "files"}`
                                          : `已修改 ${thisTurnSummary.files.length} 个文件`}
                                      </span>
                                      <span className="nx-diff-stat-add">+{thisTurnSummary.additions}</span>
                                      <span className="nx-diff-stat-del">−{thisTurnSummary.deletions}</span>
                                      {thisTurnSummary.label && (
                                        <span className="nx-turn-change-pill-label">{thisTurnSummary.label}</span>
                                      )}
                                      <span className="nx-turn-change-pill-cta">
                                        {isEn ? "Review changes" : "审阅变更"}
                                        <ChevronRight size={12} strokeWidth={2} aria-hidden="true" />
                                      </span>
                                    </button>
                                    {thisTurnSummary.rollbackAvailable && (
                                      <button
                                        type="button"
                                        className="nx-mini-btn is-danger"
                                        onClick={() => void onRollbackDiffBatch(thisTurnSummary.latestBatchId)}
                                        title={dict.canvas.diffRollbackBtn}
                                      >
                                        <RotateCcw size={11} strokeWidth={1.8} aria-hidden="true" />
                                        <span>{dict.canvas.diffRollbackBtn}</span>
                                      </button>
                                    )}
                                  </div>
                                );
                              })()}

                              {turn.isActive && !turn.assistantMessages.some((m) => Boolean(m.streaming)) && (
                                <LiveStreamStatusPill
                                  phase={
                                    turn.traces.some(
                                      (tr) => tr.status === "running" || tr.status === "pending"
                                    )
                                      ? "tool"
                                      : "waiting"
                                  }
                                  isEn={isEn}
                                />
                              )}
                            </section>
                          </React.Fragment>
                        );
                      })}
                    </>
                  );
                })()}

                {/* Interactive Plan Approval Card (`PlanProposed`) */}
                {activePlan && (
                  <section
                    className="nx-plan-card"
                    {...axProps("nx-canvas-plan-card", activePlan.title || dict.v3.planBadge)}
                  >
                    <header className="nx-plan-card-head">
                      <div className="nx-plan-card-ident">
                        <ClipboardList size={14} strokeWidth={1.8} aria-hidden="true" />
                        <span className="nx-plan-card-title">{activePlan.title}</span>
                      </div>
                      <span className={`nx-rwi-pill ${activePlan.status === "approved" ? "is-ok" : "is-warn"}`}>
                        {dict.v3.planStatusLabels[activePlan.status] ?? activePlan.status}
                      </span>
                    </header>

                    <div className="nx-plan-card-body">
                      <MarkdownProse
                        body={activePlan.markdown}
                        ctx={inlineCtx}
                        blockPrefix={`plan-${activePlan.plan_id}`}
                      />
                    </div>

                    {activePlan.status === "awaiting_approval" || activePlan.status === "draft" ? (
                      <div className="nx-plan-card-actions">
                        <button
                          type="button"
                          className="nx-primary-btn"
                          onClick={() => {
                            setPlanFullAutoConfirmOpen(false);
                            void onApprovePlan(activePlan.plan_id, "auto_edit");
                          }}
                          {...axProps("nx-plan-btn-approve-autoedit", dict.v3.planApproveAutoEdit)}
                        >
                          {dict.v3.planApproveAutoEdit}
                        </button>
                        <button
                          type="button"
                          className="nx-secondary-btn"
                          onClick={() => {
                            if (permissionMode !== "full_access") {
                              setPlanRejecting(false);
                              setPlanFullAutoConfirmOpen(true);
                              return;
                            }
                            void onApprovePlan(activePlan.plan_id, "full_access");
                          }}
                          {...axProps("nx-plan-btn-approve-fullauto", dict.v3.planApproveFullAuto)}
                        >
                          {dict.v3.planApproveFullAuto}
                        </button>
                        <button
                          type="button"
                          className="nx-mini-btn is-danger"
                          onClick={() => {
                            setPlanFullAutoConfirmOpen(false);
                            setPlanRejecting((v) => !v);
                          }}
                          {...axProps("nx-plan-btn-request-changes", dict.v3.planRequestChanges)}
                        >
                          {dict.v3.planRequestChanges}
                        </button>
                      </div>
                    ) : null}

                    {planFullAutoConfirmOpen &&
                      (activePlan.status === "awaiting_approval" || activePlan.status === "draft") && (
                        <div
                          className="nx-perm-confirm-panel is-inline"
                          role="alertdialog"
                          {...axProps(
                            "nx-plan-perm-confirm-dialog",
                            isEn ? "Approve & Enable Full Access?" : "确认批准并开启「完全访问」？"
                          )}
                        >
                          <div className="nx-perm-confirm-head">
                            <ShieldAlert size={14} strokeWidth={2} aria-hidden="true" />
                            <span>
                              {isEn
                                ? "Approve & Enable Full Access?"
                                : "确认批准并开启「完全访问」？"}
                            </span>
                          </div>
                          <p className="nx-perm-confirm-body">
                            {isEn
                              ? "Approving with Full Auto escalates this session to Full Access: file edits and shell commands will execute automatically within sandbox and L2 safety baselines without per-step prompts. L2 hard guards stay enforced."
                              : "以完全自动批准会将当前会话提升为「完全访问」模式：智能体将在沙箱与 L2 安全基线内自动执行文件修改与终端命令，不再逐次弹窗询问。钥匙串、系统鉴权与防自篡改等 L2 硬护栏仍强制生效。"}
                          </p>
                          <div className="nx-perm-confirm-actions">
                            <button
                              type="button"
                              className="nx-perm-confirm-cancel"
                              onClick={() => setPlanFullAutoConfirmOpen(false)}
                              {...axProps("nx-plan-perm-confirm-cancel", isEn ? "Cancel" : "取消")}
                            >
                              {isEn ? "Cancel" : "取消"}
                            </button>
                            <button
                              type="button"
                              className="nx-perm-confirm-accept"
                              onClick={() => {
                                setPlanFullAutoConfirmOpen(false);
                                void onApprovePlan(activePlan.plan_id, "full_access");
                              }}
                              {...axProps(
                                "nx-plan-perm-confirm-full-access",
                                isEn ? "Confirm Full Access" : "确认开启完全访问"
                              )}
                            >
                              {isEn ? "Confirm Full Access" : "确认开启完全访问"}
                            </button>
                          </div>
                        </div>
                      )}

                    {planRejecting && (
                      <form
                        className="nx-plan-feedback-form"
                        onSubmit={(e) => {
                          e.preventDefault();
                          const fb = planFeedback.trim();
                          if (!fb) return;
                          void onRejectPlan(activePlan.plan_id, fb);
                          setPlanFeedback("");
                          setPlanRejecting(false);
                        }}
                      >
                        <input
                          type="text"
                          value={planFeedback}
                          placeholder={dict.v3.planFeedbackPlaceholder}
                          className="nx-plan-feedback-input"
                          onChange={(e) => setPlanFeedback(e.target.value)}
                        />
                        <button type="submit" className="nx-primary-btn">
                          {dict.v3.planSendFeedback}
                        </button>
                      </form>
                    )}
                  </section>
                )}

                {/* Orphan Turn Change Pill (only when a staged batch arrives before any turn messages exist) */}
                {orphanTurnChangeSummary && (
                  <div
                    className="nx-turn-change-pill"
                    data-turn-id={orphanTurnChangeSummary.turnKey}
                    data-batch-count={orphanTurnChangeSummary.batchIds.length}
                    data-file-count={orphanTurnChangeSummary.files.length}
                  >
                    <button
                      type="button"
                      className="nx-turn-change-pill-main"
                      onClick={() => onInspectDiffBatch(orphanTurnChangeSummary.latestBatchId)}
                      {...axProps(
                        "nx-turn-change-summary-pill",
                        isEn
                          ? `Edited ${orphanTurnChangeSummary.files.length} files (+${orphanTurnChangeSummary.additions} −${orphanTurnChangeSummary.deletions}) · Review changes`
                          : `已修改 ${orphanTurnChangeSummary.files.length} 个文件 (+${orphanTurnChangeSummary.additions} −${orphanTurnChangeSummary.deletions}) · 审阅变更`
                      )}
                    >
                      <FileDiff size={13} strokeWidth={1.85} aria-hidden="true" />
                      <span className="nx-turn-change-pill-count">
                        {isEn
                          ? `Edited ${orphanTurnChangeSummary.files.length} ${orphanTurnChangeSummary.files.length === 1 ? "file" : "files"}`
                          : `已修改 ${orphanTurnChangeSummary.files.length} 个文件`}
                      </span>
                      <span className="nx-diff-stat-add">+{orphanTurnChangeSummary.additions}</span>
                      <span className="nx-diff-stat-del">−{orphanTurnChangeSummary.deletions}</span>
                      {orphanTurnChangeSummary.label && (
                        <span className="nx-turn-change-pill-label">{orphanTurnChangeSummary.label}</span>
                      )}
                      <span className="nx-turn-change-pill-cta">
                        {isEn ? "Review changes" : "审阅变更"}
                        <ChevronRight size={12} strokeWidth={2} aria-hidden="true" />
                      </span>
                    </button>
                    {orphanTurnChangeSummary.rollbackAvailable && (
                      <button
                        type="button"
                        className="nx-mini-btn is-danger"
                        onClick={() => void onRollbackDiffBatch(orphanTurnChangeSummary.latestBatchId)}
                        title={dict.canvas.diffRollbackBtn}
                      >
                        <RotateCcw size={11} strokeWidth={1.8} aria-hidden="true" />
                        <span>{dict.canvas.diffRollbackBtn}</span>
                      </button>
                    )}
                  </div>
                )}

                {/* First-Class Interactive AskUserQuestion Cards */}
                {pendingQuestions.map((req) => (
                  <AskUserQuestionCard
                    key={req.question_id}
                    dict={dict}
                    request={req}
                    answered={answeredQuestionIds.includes(req.question_id)}
                    submittedAnswers={answeredQuestionsById?.[req.question_id]}
                    onSubmitAnswers={onAnswerUserQuestion}
                  />
                ))}

                {renderedHtmlCards.map((card) => (
                  <section key={card.id} className="nx-html-card">
                    <h3>{card.title}</h3>
                    <iframe
                      title={card.title}
                      sandbox="allow-scripts"
                      srcDoc={bridgeHtmlTheme(card.html, appearance.resolvedTheme)}
                      referrerPolicy="no-referrer"
                      style={{ height: `${card.height}px` }}
                    />
                  </section>
                ))}

                <div ref={scrollEndRef} />
              </div>
            </div>
          </div>

          {showScrollToBottom && (
            <div className="nx-scroll-bottom-slot">
              <button
                type="button"
                className="nx-scroll-bottom-btn"
                onClick={handleScrollToBottom}
                {...axProps("nx-canvas-btn-scroll-bottom", dict.canvas.scrollToBottom)}
              >
                <ArrowDown size={13} strokeWidth={2} aria-hidden="true" />
                <span>
                  {unseenActivityCount > 0
                    ? isEn
                      ? `Jump to live · ${unseenActivityCount} new`
                      : `跳回最新 · ${unseenActivityCount} 条新动态`
                    : dict.canvas.scrollToBottom}
                </span>
              </button>
            </div>
          )}

          <div className="nx-composer-dock">{composerElement}</div>

          {/* Floating Liquid-Glass Inline Text-Selection Action Pill */}
          {selectionAnchor && !annotComposerOpen && (
            <div
              ref={selectionBarRef}
              role="toolbar"
              aria-label={dict.canvas.selectionToolbarAria}
              className={`nx-selection-annot-bar ${selectionAnchor.below ? "is-below" : "is-above"}`}
              style={{
                left: `${selectionAnchor.pillX}px`,
                top: `${selectionAnchor.pillY}px`,
              }}
              onMouseDown={(e) => e.preventDefault()}
            >
              <button
                type="button"
                className="nx-selection-annot-action is-primary"
                onClick={handleOpenSelectionAnnotComposer}
                {...axProps("nx-selection-btn-annotate", dict.canvas.selectionAnnotateBtn)}
              >
                <PenTool size={12} strokeWidth={2} aria-hidden="true" />
                <span>{dict.canvas.selectionAnnotateBtn}</span>
              </button>
              <span className="nx-selection-annot-sep" aria-hidden="true" />
              <button
                type="button"
                className="nx-selection-annot-action"
                onClick={handleCopySelectedText}
                {...axProps("nx-selection-btn-copy", dict.canvas.selectionCopyBtn)}
              >
                <Copy size={12} strokeWidth={1.9} aria-hidden="true" />
                <span>{dict.canvas.selectionCopyBtn}</span>
              </button>
            </div>
          )}

          {/* Inline Text-Selection Annotation Mini-Composer Popover */}
          {selectionAnchor && annotComposerOpen && (
            <div
              ref={selectionPopoverRef}
              role="dialog"
              aria-label={dict.canvas.selectionAnnotDialogAria}
              className={`nx-selection-annot-popover ${selectionAnchor.below ? "is-below" : "is-above"}`}
              style={{
                left: `${selectionAnchor.popoverX}px`,
                top: `${selectionAnchor.popoverY}px`,
              }}
            >
              <blockquote className="nx-selection-annot-quote">
                {isEn
                  ? `"${selectionAnchor.quote.slice(0, 140)}${selectionAnchor.quote.length > 140 ? "…" : ""}"`
                  : `“${selectionAnchor.quote.slice(0, 140)}${selectionAnchor.quote.length > 140 ? "…" : ""}”`}
              </blockquote>
              <textarea
                ref={selectionNoteInputRef}
                rows={2}
                value={annotNoteDraft}
                placeholder={dict.canvas.selectionAnnotPlaceholder}
                className="nx-selection-annot-input"
                onChange={(e) => setAnnotNoteDraft(e.target.value)}
                onCompositionStart={annotIme.onCompositionStart}
                onCompositionUpdate={annotIme.onCompositionUpdate}
                onCompositionEnd={annotIme.onCompositionEnd}
                onBlur={annotIme.reset}
                onKeyDown={(e) => {
                  if (annotIme.shouldSuppressKeyDown(e)) {
                    return;
                  }
                  if (e.key === "Escape") {
                    e.preventDefault();
                    dismissSelectionAnnotation();
                    return;
                  }
                  if (e.key === "Enter" && !e.shiftKey) {
                    e.preventDefault();
                    void handleSubmitInlineAnnotation();
                  }
                }}
                {...axProps("nx-selection-annot-input", dict.canvas.selectionAnnotDialogAria)}
              />
              <div className="nx-selection-annot-footer">
                <span className="nx-selection-annot-whisper">
                  {dict.canvas.selectionAnnotWhisper}
                </span>
                <div className="nx-selection-annot-actions">
                  <button
                    type="button"
                    className="nx-selection-annot-cancel"
                    onClick={dismissSelectionAnnotation}
                    {...axProps("nx-selection-annot-cancel", dict.canvas.selectionAnnotCancelBtn)}
                  >
                    {dict.canvas.selectionAnnotCancelBtn}
                  </button>
                  <button
                    type="button"
                    className="nx-selection-annot-submit"
                    disabled={!annotNoteDraft.trim() || annotSubmitting}
                    onClick={() => void handleSubmitInlineAnnotation()}
                    {...axProps("nx-selection-annot-submit", dict.canvas.selectionAnnotSubmitBtn)}
                  >
                    {dict.canvas.selectionAnnotSubmitBtn}
                  </button>
                </div>
              </div>
            </div>
          )}
        </>
      )}

      {scheduledTasksOpen && typeof document !== "undefined" && createPortal(
        <section
          className="nx-scheduled-tasks-drawer"
          role="dialog"
          aria-label={dict.canvas.scheduledTasks}
        >
          <header>
            <h2>{dict.canvas.scheduledTasks}</h2>
            <button
              type="button"
              className="nx-mini-btn"
              onClick={() => setScheduledTasksOpen(false)}
            >
              {dict.canvas.close}
            </button>
          </header>
          <button
            type="button"
            className="nx-secondary-btn"
            onClick={() => {
              const task: import("../lib/wireProtocol").ScheduledTaskRecord = {
                task_id: `task_${Date.now()}`,
                title: dict.canvas.newScheduledTask,
                trigger: { kind: "interval", every_ms: 3600000 },
                enabled: true,
              };
              void nexusBridge
                .upsertScheduledTask(task)
                .then(() => nexusBridge.listScheduledTasks())
                .then(setScheduledTasks);
            }}
          >
            {dict.canvas.addScheduledTask}
          </button>
          {scheduledTasks.map((task) => (
            <div key={task.task_id} className="nx-scheduled-task-row">
              <span>{task.title}</span>
              <button
                type="button"
                className="nx-mini-btn"
                aria-pressed={task.enabled}
                onClick={() =>
                  void nexusBridge
                    .upsertScheduledTask({ ...task, enabled: !task.enabled })
                    .then(() => nexusBridge.listScheduledTasks())
                    .then(setScheduledTasks)
                }
              >
                {task.enabled ? dict.canvas.enabled : dict.canvas.disabled}
              </button>
              <button
                type="button"
                className="nx-mini-btn"
                onClick={() => void nexusBridge.runScheduledTaskNow(task.task_id)}
              >
                {dict.canvas.runNow}
              </button>
              <button
                type="button"
                className="nx-mini-btn is-danger"
                onClick={() =>
                  void nexusBridge
                    .deleteScheduledTask(task.task_id)
                    .then(() => nexusBridge.listScheduledTasks())
                    .then(setScheduledTasks)
                }
              >
                {dict.canvas.delete}
              </button>
            </div>
          ))}
        </section>
        , document.body
      )}

      {promptXRayOpen && typeof document !== "undefined" && createPortal(
        <section
          className="nx-prompt-xray-drawer"
          role="dialog"
          aria-label={dict.canvas.promptXRay}
        >
          <header>
            <h2>{dict.canvas.promptXRay}</h2>
            <button
              type="button"
              className="nx-mini-btn"
              onClick={() => setPromptXRayOpen(false)}
            >
              {dict.canvas.close}
            </button>
          </header>
          {promptXRay?.segments.map((segment, index) => (
            <article key={`${segment.layer}-${index}`}>
              <strong>
                {segment.layer} · {segment.token_count}
              </strong>
              <pre>{segment.text}</pre>
            </article>
          ))}
          {promptXRay?.truncation_warnings.map((warning) => (
            <p key={warning}>{warning}</p>
          ))}
        </section>
        , document.body
      )}
    </main>
  );
});
ConversationCanvas.displayName = "ConversationCanvas";
