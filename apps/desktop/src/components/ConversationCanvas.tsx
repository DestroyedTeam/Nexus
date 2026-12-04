import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowUp,
  AtSign,
  BookmarkPlus,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  FileCode2,
  FileDiff,
  GitBranch,
  GitFork,
  Loader2,
  RotateCcw,
  Shield,
  Slash,
  Terminal,
  Wrench,
  XCircle,
  Zap,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import { MODEL_OPTIONS, type Dictionary, type StarterPromptItem } from "../lib/i18n";
import { useWkWebViewImeGuard } from "../lib/imeGuard";
import { nexusBridge } from "../lib/tauriBridge";
import type {
  ComputerUseSubstrateStatus,
  PermissionMode,
  PluginStatusSummary,
  StagedDiffBatchSummary,
  ToolCallTrace,
  UserQuestionAnswer,
  UserQuestionRequest,
} from "../lib/wireProtocol";
import { AskUserQuestionCard } from "./AskUserQuestionCard";

export interface ConversationMessage {
  id: string;
  role: "user" | "assistant";
  content: string;
  thinking?: string;
  stateRev: number;
  ledgerSeq?: number;
  streaming?: boolean;
  toolTraces?: ToolCallTrace[];
}

export interface ConversationCanvasProps {
  dict: Dictionary;
  sessionId: string;
  projectName: string;
  projectRootPath: string | null;
  branchLabel: string;
  messages: ConversationMessage[];
  toolTraces: ToolCallTrace[];
  stagedBatches: StagedDiffBatchSummary[];
  pendingQuestions: UserQuestionRequest[];
  answeredQuestionIds: string[];
  plugins: PluginStatusSummary[];
  selectedModel: string;
  permissionMode: PermissionMode;
  fontSizePx: number;
  rwiModeEnabled: boolean;
  rwiStatus: ComputerUseSubstrateStatus | null;
  composerInputRef: React.RefObject<HTMLTextAreaElement | null>;
  onSelectModel: (modelId: string) => void;
  onSelectPermissionMode: (mode: PermissionMode) => void;
  onToggleRwiMode: () => void;
  onSubmitPrompt: (prompt: string, opts?: { enableRwi?: boolean }) => Promise<void>;
  onForkAtMessage: (ledgerSeq?: number) => void;
  onSaveMessageAsArtifact: (content: string) => void;
  onCopyCliRelay: () => void;
  onInspectDiffBatch: (batchId: string) => void;
  onRollbackDiffBatch: (batchId: string) => Promise<void>;
  onAnswerUserQuestion: (
    sessionId: string,
    questionId: string,
    answers: UserQuestionAnswer[]
  ) => Promise<void>;
}

interface ContentBlock {
  type: "text" | "code" | "table";
  lang?: string;
  body: string;
  rows?: string[][];
}

const PERMISSION_MODES: ReadonlyArray<PermissionMode> = [
  "plan",
  "ask",
  "auto_edit",
  "full_access",
];

const BUILTIN_SLASH_COMMANDS: ReadonlyArray<{ id: string; descZh: string; descEn: string }> = [
  { id: "/plan", descZh: "只读调研与架构方案规划", descEn: "Read-only research & architecture plan" },
  { id: "/review", descZh: "审阅当前分支改动与安全边界", descEn: "Review current branch diff & boundaries" },
  { id: "/diff", descZh: "检查 2PC 暂存补丁与回滚状态", descEn: "Inspect 2PC staged patches & rollback" },
  { id: "/rag", descZh: "使用本地混合 RAG 检索知识库", descEn: "Query local Hybrid RAG knowledge base" },
  { id: "/preview", descZh: "生成并在内置浏览器预览 HTML/UI", descEn: "Generate & open HTML/UI in Builtin Preview" },
  { id: "/test", descZh: "运行工作区测试并诊断失败原因", descEn: "Run workspace test suite & diagnose failures" },
];

function sanitizeAssistantText(raw: string): string {
  return raw.replace(/\[ComputerUse=[^\]]*\]\s*/g, "");
}

function renderInlineMarkdown(text: string): React.ReactNode[] {
  const nodes: React.ReactNode[] = [];
  const tokenRe = /(`[^`\n]+`|\*\*[^*\n]+\*\*|\*[^*\n]+\*)/g;
  let last = 0;
  let m: RegExpExecArray | null = null;
  let k = 0;
  while ((m = tokenRe.exec(text)) !== null) {
    if (m.index > last) {
      nodes.push(text.slice(last, m.index));
    }
    const tok = m[0];
    if (tok.startsWith("`")) {
      nodes.push(
        <code key={`ic-${k++}`} className="nx-inline-code">
          {tok.slice(1, -1)}
        </code>
      );
    } else if (tok.startsWith("**")) {
      nodes.push(<strong key={`ib-${k++}`}>{tok.slice(2, -2)}</strong>);
    } else {
      nodes.push(<em key={`ie-${k++}`}>{tok.slice(1, -1)}</em>);
    }
    last = tokenRe.lastIndex;
  }
  if (last < text.length) {
    nodes.push(text.slice(last));
  }
  return nodes;
}

function parseContentBlocks(raw: string): ContentBlock[] {
  const cleaned = sanitizeAssistantText(raw);
  const blocks: ContentBlock[] = [];
  const regex = /```([a-zA-Z0-9_-]*)\n([\s\S]*?)```/g;
  let lastIdx = 0;
  let match: RegExpExecArray | null = null;

  const pushTextSegment = (segment: string) => {
    const lines = segment.split("\n");
    let textAcc: string[] = [];
    let i = 0;
    while (i < lines.length) {
      const line = lines[i];
      const next = lines[i + 1];
      if (
        line.trim().startsWith("|") &&
        next &&
        /^\s*\|?\s*[-:]+(\s*\|\s*[-:]+)+\s*\|?\s*$/.test(next)
      ) {
        if (textAcc.length > 0) {
          blocks.push({ type: "text", body: textAcc.join("\n") });
          textAcc = [];
        }
        const tableRows: string[][] = [];
        const parseRow = (r: string) =>
          r
            .trim()
            .replace(/^\||\|$/g, "")
            .split("|")
            .map((c) => c.trim());
        tableRows.push(parseRow(line));
        i += 2;
        while (i < lines.length && lines[i].trim().startsWith("|")) {
          tableRows.push(parseRow(lines[i]));
          i += 1;
        }
        blocks.push({ type: "table", body: "", rows: tableRows });
      } else {
        textAcc.push(line);
        i += 1;
      }
    }
    if (textAcc.length > 0) {
      blocks.push({ type: "text", body: textAcc.join("\n") });
    }
  };

  while ((match = regex.exec(cleaned)) !== null) {
    if (match.index > lastIdx) {
      pushTextSegment(cleaned.slice(lastIdx, match.index));
    }
    blocks.push({ type: "code", lang: match[1] || "code", body: match[2].replace(/\n$/, "") });
    lastIdx = regex.lastIndex;
  }

  if (lastIdx < cleaned.length) {
    pushTextSegment(cleaned.slice(lastIdx));
  }
  return blocks.length > 0 ? blocks : [{ type: "text", body: cleaned }];
}

const ProseTextView: React.FC<{ body: string }> = ({ body }) => {
  const lines = body.split("\n");
  return (
    <div className="nx-prose-text">
      {lines.map((line, idx) => {
        const trimmed = line.trim();
        if (!trimmed) return <div key={idx} className="nx-prose-gap" />;
        if (trimmed.startsWith("### ")) {
          return (
            <h4 key={idx} className="nx-prose-h3">
              {renderInlineMarkdown(trimmed.slice(4))}
            </h4>
          );
        }
        if (trimmed.startsWith("## ")) {
          return (
            <h3 key={idx} className="nx-prose-h2">
              {renderInlineMarkdown(trimmed.slice(3))}
            </h3>
          );
        }
        if (trimmed.startsWith("# ")) {
          return (
            <h2 key={idx} className="nx-prose-h1">
              {renderInlineMarkdown(trimmed.slice(2))}
            </h2>
          );
        }
        if (trimmed.startsWith("- ") || trimmed.startsWith("* ")) {
          return (
            <div key={idx} className="nx-prose-li">
              <span className="nx-prose-bullet" aria-hidden="true">
                •
              </span>
              <span>{renderInlineMarkdown(trimmed.slice(2))}</span>
            </div>
          );
        }
        return (
          <p key={idx} className="nx-prose-p">
            {renderInlineMarkdown(line)}
          </p>
        );
      })}
    </div>
  );
};

const CodeBlockView: React.FC<{
  lang: string;
  code: string;
  blockId: string;
  dict: Dictionary;
}> = ({ lang, code, blockId, dict }) => {
  const [copied, setCopied] = useState(false);

  const handleCopy = () => {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(code).catch(() => {});
    }
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1600);
  };

  return (
    <div className="nx-code-block">
      <div className="nx-code-block-header">
        <span className="nx-code-lang">{lang}</span>
        <button
          type="button"
          className="nx-code-copy-btn"
          onClick={handleCopy}
          {...axProps(`nx-code-btn-copy-${blockId}`, `${dict.canvas.copyCode} (${lang})`)}
        >
          {copied ? (
            <>
              <Check size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              <span>{dict.canvas.copiedCode}</span>
            </>
          ) : (
            <>
              <Copy size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              <span>{dict.canvas.copyCode}</span>
            </>
          )}
        </button>
      </div>
      <pre className="nx-code-pre">
        <code>{code}</code>
      </pre>
    </div>
  );
};

/** Subtle monochrome Nexus emblem for the calm focal empty state (zero neon/blue sparkles). */
const NexusMonochromeMark: React.FC = () => (
  <svg
    width="26"
    height="26"
    viewBox="0 0 28 28"
    fill="none"
    xmlns="http://www.w3.org/2000/svg"
    className="nx-monochrome-emblem"
    aria-hidden="true"
    focusable="false"
  >
    <rect x="2.5" y="2.5" width="23" height="23" rx="6.5" stroke="currentColor" strokeWidth="1.5" />
    <path
      d="M9 19V9L19 19V9"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
    />
  </svg>
);

export const ConversationCanvas: React.FC<ConversationCanvasProps> = ({
  dict,
  sessionId,
  projectName,
  projectRootPath,
  branchLabel,
  messages,
  toolTraces,
  stagedBatches,
  pendingQuestions,
  answeredQuestionIds,
  plugins,
  selectedModel,
  permissionMode,
  fontSizePx,
  rwiModeEnabled,
  rwiStatus,
  composerInputRef,
  onSelectModel,
  onSelectPermissionMode,
  onToggleRwiMode,
  onSubmitPrompt,
  onForkAtMessage,
  onSaveMessageAsArtifact,
  onCopyCliRelay,
  onInspectDiffBatch,
  onRollbackDiffBatch,
  onAnswerUserQuestion,
}) => {
  const [draft, setDraft] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [expandedThinking, setExpandedThinking] = useState<Record<string, boolean>>({});
  const [expandedToolChain, setExpandedToolChain] = useState<boolean>(true);
  const [expandedToolIds, setExpandedToolIds] = useState<Record<string, boolean>>({});
  const [copiedMsgId, setCopiedMsgId] = useState<string | null>(null);
  const [permMenuOpen, setPermMenuOpen] = useState(false);

  // Live @file and /skill popovers
  const [popoverMode, setPopoverMode] = useState<"file" | "skill" | null>(null);
  const [popoverQuery, setPopoverQuery] = useState("");
  const [workspaceFiles, setWorkspaceFiles] = useState<string[]>([]);

  const ime = useWkWebViewImeGuard();
  const scrollEndRef = useRef<HTMLDivElement | null>(null);

  const hasConversationActivity =
    messages.length > 0 ||
    toolTraces.length > 0 ||
    stagedBatches.length > 0 ||
    pendingQuestions.length > 0;

  useEffect(() => {
    if (hasConversationActivity) {
      scrollEndRef.current?.scrollIntoView({ behavior: "smooth", block: "end" });
    }
  }, [messages.length, toolTraces.length, stagedBatches.length, pendingQuestions.length, hasConversationActivity]);

  useEffect(() => {
    const el = composerInputRef.current;
    if (!el) return;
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
    const pluginEntries = plugins.map((p) => ({
      id: `/${p.id}`,
      desc: p.description,
    }));
    const builtinEntries = BUILTIN_SLASH_COMMANDS.map((cmd) => ({
      id: cmd.id,
      desc: dict.app.newThreadTitlePrefix === "新会话" ? cmd.descZh : cmd.descEn,
    }));
    const all = [...builtinEntries, ...pluginEntries];
    const q = popoverQuery.toLowerCase();
    return q ? all.filter((x) => x.id.toLowerCase().includes(q) || x.desc.toLowerCase().includes(q)) : all;
  }, [plugins, popoverQuery, dict.app.newThreadTitlePrefix]);

  const handleDraftChange = (val: string) => {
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

  const insertToken = (replacement: string, triggerChar: "@" | "/") => {
    const regex = triggerChar === "@" ? /(?:^|\s)@([^\s]*)$/ : /(?:^|\s)\/([^\s]*)$/;
    const next = regex.test(draft)
      ? draft.replace(regex, (m) => {
          const leadingSpace = m.startsWith(" ") ? " " : "";
          return `${leadingSpace}${replacement} `;
        })
      : `${draft}${draft && !draft.endsWith(" ") ? " " : ""}${replacement} `;
    setDraft(next);
    setPopoverMode(null);
    setPopoverQuery("");
    requestAnimationFrame(() => composerInputRef.current?.focus());
  };

  const handleSend = async () => {
    const trimmed = draft.trim();
    if (!trimmed || submitting) return;
    setSubmitting(true);
    setDraft("");
    setPopoverMode(null);
    try {
      await onSubmitPrompt(trimmed);
    } finally {
      setSubmitting(false);
    }
  };

  const handleStarterClick = async (item: StarterPromptItem) => {
    if (submitting) return;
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
    if (e.key === "Escape" && popoverMode) {
      e.preventDefault();
      setPopoverMode(null);
      return;
    }
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      void handleSend();
    }
  };

  const handleCopyMessage = (msgId: string, content: string) => {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(sanitizeAssistantText(content)).catch(() => {});
    }
    setCopiedMsgId(msgId);
    window.setTimeout(() => setCopiedMsgId(null), 1600);
  };

  const rwiTooltip = rwiStatus?.rwi_agent_running
    ? dict.canvas.rwiReadyTooltip
    : dict.canvas.rwiStandbyTooltip;

  const currentPermInfo = dict.permissions[permissionMode];

  const composerElement = (
    <div className="nx-composer-wrap">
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

      <div className="nx-composer-card">
        <textarea
          ref={composerInputRef}
          rows={1}
          value={draft}
          placeholder={dict.canvas.composerPlaceholder}
          className="nx-composer-textarea"
          onChange={(e) => handleDraftChange(e.target.value)}
          onCompositionStart={ime.onCompositionStart}
          onCompositionUpdate={ime.onCompositionUpdate}
          onCompositionEnd={ime.onCompositionEnd}
          onKeyDown={handleComposerKeyDown}
          {...axProps("nx-composer-input-prompt", dict.canvas.composerAria)}
        />

        <div className="nx-composer-toolbar">
          <div className="nx-composer-controls-left">
            <button
              type="button"
              className="nx-composer-icon-pill"
              title={dict.canvas.attachFileAria}
              onClick={() => {
                setDraft((prev) => `${prev}${prev && !prev.endsWith(" ") ? " " : ""}@`);
                setPopoverMode("file");
                setPopoverQuery("");
                requestAnimationFrame(() => composerInputRef.current?.focus());
              }}
              {...axProps("nx-composer-btn-at-file", dict.canvas.attachFileAria)}
            >
              <AtSign size={13} strokeWidth={1.8} aria-hidden="true" />
            </button>

            <button
              type="button"
              className="nx-composer-icon-pill"
              title={dict.canvas.insertSkillAria}
              onClick={() => {
                setDraft((prev) => `${prev}${prev && !prev.endsWith(" ") ? " " : ""}/`);
                setPopoverMode("skill");
                setPopoverQuery("");
                requestAnimationFrame(() => composerInputRef.current?.focus());
              }}
              {...axProps("nx-composer-btn-slash-skill", dict.canvas.insertSkillAria)}
            >
              <Slash size={13} strokeWidth={1.8} aria-hidden="true" />
            </button>

            <div className="nx-model-select-wrap">
              <select
                value={selectedModel}
                onChange={(e) => onSelectModel(e.target.value)}
                className="nx-model-select"
                {...axProps("nx-composer-select-model", dict.canvas.modelSelectAria)}
              >
                {MODEL_OPTIONS.map((opt) => (
                  <option key={opt.id} value={opt.id}>
                    {opt.label}
                  </option>
                ))}
              </select>
              <ChevronDown
                size={12}
                strokeWidth={1.75}
                className="nx-model-select-caret"
                aria-hidden="true"
                focusable="false"
              />
            </div>

            {/* 4-Mode Permission Pill */}
            <div className="nx-perm-menu-wrap">
              <button
                type="button"
                aria-haspopup="menu"
                aria-expanded={permMenuOpen}
                className={`nx-perm-pill is-${permissionMode}`}
                onClick={() => setPermMenuOpen((v) => !v)}
                {...axProps("nx-composer-btn-permission-mode", dict.canvas.permissionModeAria)}
              >
                <Shield size={12} strokeWidth={1.8} aria-hidden="true" />
                <span>{currentPermInfo.short}</span>
                <ChevronDown size={11} strokeWidth={1.8} aria-hidden="true" />
              </button>

              {permMenuOpen && (
                <div className="nx-perm-popover" role="menu">
                  {PERMISSION_MODES.map((m) => {
                    const info = dict.permissions[m];
                    const active = m === permissionMode;
                    return (
                      <button
                        key={m}
                        type="button"
                        role="menuitemradio"
                        aria-checked={active}
                        className={`nx-perm-popover-item ${active ? "is-selected" : ""}`}
                        onClick={() => {
                          onSelectPermissionMode(m);
                          setPermMenuOpen(false);
                        }}
                        {...axProps(`nx-composer-perm-opt-${m}`, info.label)}
                      >
                        <div className="nx-perm-opt-top">
                          <span className="nx-perm-opt-label">{info.short}</span>
                          {active && <Check size={12} strokeWidth={2} aria-hidden="true" />}
                        </div>
                        <div className="nx-perm-opt-desc">{info.desc}</div>
                      </button>
                    );
                  })}
                </div>
              )}
            </div>

            <button
              type="button"
              aria-pressed={rwiModeEnabled}
              title={rwiTooltip}
              className={`nx-rwi-toggle-pill ${rwiModeEnabled ? "is-enabled" : ""}`}
              onClick={onToggleRwiMode}
              {...axProps("nx-composer-btn-rwi-toggle", dict.canvas.rwiToggleAria)}
            >
              <Zap size={12} strokeWidth={2} aria-hidden="true" focusable="false" />
              <span>{dict.canvas.rwiToggleLabel}</span>
            </button>
          </div>

          {/* High-Contrast Monochrome Circular Send Button */}
          <button
            type="button"
            disabled={!draft.trim() || submitting}
            className="nx-composer-send-btn"
            onClick={() => void handleSend()}
            {...axProps("nx-composer-btn-send", dict.canvas.sendAria)}
          >
            <ArrowUp size={15} strokeWidth={2.2} aria-hidden="true" focusable="false" />
          </button>
        </div>
      </div>
    </div>
  );

  return (
    <main
      className="nx-canvas"
      style={{ ["--nx-chat-font-size" as string]: `${fontSizePx}px` }}
      {...axProps("nx-canvas-main-conversation", dict.canvas.regionAria)}
    >
      {!hasConversationActivity ? (
        /* High-Craft Calm Centered Focal Workspace (NO blue sparkles, NO heavy 4-card grid!) */
        <div className="nx-focal-empty">
          <section className="nx-welcome-stage" aria-label={dict.canvas.welcomeTitle}>
            <div className="nx-welcome-identity">
              <NexusMonochromeMark />
              <span className="nx-welcome-project-pill">
                <span>{projectName}</span>
                <span className="nx-dot-sep" aria-hidden="true">
                  ·
                </span>
                <GitBranch size={11} strokeWidth={1.75} aria-hidden="true" />
                <span>{branchLabel}</span>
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
          <div className="nx-canvas-scroll">
            <div className="nx-canvas-inner">
              <div className="nx-message-stream">
                {messages.map((msg) => {
                  const isUser = msg.role === "user";
                  const slug = msg.id.toLowerCase().replace(/[^a-z0-9-]/g, "-");
                  const thinkingOpen = Boolean(expandedThinking[msg.id]);

                  if (isUser) {
                    return (
                      <article key={msg.id} className="nx-msg-row is-user">
                        <div className="nx-user-bubble">{msg.content}</div>
                      </article>
                    );
                  }

                  const blocks = parseContentBlocks(msg.content);
                  return (
                    <article key={msg.id} className="nx-msg-row is-assistant">
                      {msg.thinking && (
                        <div className="nx-thinking-block">
                          <button
                            type="button"
                            aria-expanded={thinkingOpen}
                            className="nx-thinking-toggle"
                            onClick={() =>
                              setExpandedThinking((prev) => ({
                                ...prev,
                                [msg.id]: !prev[msg.id],
                              }))
                            }
                            {...axProps(
                              `nx-msg-btn-thinking-${slug}`,
                              dict.canvas.reasoningDisclosure
                            )}
                          >
                            {thinkingOpen ? (
                              <ChevronDown size={13} strokeWidth={1.75} aria-hidden="true" />
                            ) : (
                              <ChevronRight size={13} strokeWidth={1.75} aria-hidden="true" />
                            )}
                            <span>
                              {msg.streaming
                                ? dict.canvas.reasoningStreaming
                                : dict.canvas.reasoningDisclosure}
                            </span>
                          </button>
                          {thinkingOpen && (
                            <div className="nx-thinking-content">{msg.thinking}</div>
                          )}
                        </div>
                      )}

                      <div className="nx-assistant-prose">
                        {blocks.map((blk, idx) =>
                          blk.type === "code" ? (
                            <CodeBlockView
                              key={`${msg.id}-code-${idx}`}
                              lang={blk.lang ?? "code"}
                              code={blk.body}
                              blockId={`${slug}-${idx}`}
                              dict={dict}
                            />
                          ) : blk.type === "table" && blk.rows ? (
                            <div key={`${msg.id}-tbl-${idx}`} className="nx-md-table-wrap">
                              <table className="nx-md-table">
                                <thead>
                                  <tr>
                                    {blk.rows[0].map((cell, ci) => (
                                      <th key={ci}>{renderInlineMarkdown(cell)}</th>
                                    ))}
                                  </tr>
                                </thead>
                                <tbody>
                                  {blk.rows.slice(1).map((row, ri) => (
                                    <tr key={ri}>
                                      {row.map((cell, ci) => (
                                        <td key={ci}>{renderInlineMarkdown(cell)}</td>
                                      ))}
                                    </tr>
                                  ))}
                                </tbody>
                              </table>
                            </div>
                          ) : (
                            <ProseTextView key={`${msg.id}-txt-${idx}`} body={blk.body} />
                          )
                        )}
                        {msg.streaming && (
                          <span className="nx-streaming-hint">{dict.canvas.streamingStatus}</span>
                        )}
                      </div>

                      {/* Subtle Floating Message Hover Action Bar */}
                      {!msg.streaming && (
                        <div className="nx-msg-actions" role="toolbar">
                          <button
                            type="button"
                            className="nx-msg-action-btn"
                            onClick={() => handleCopyMessage(msg.id, msg.content)}
                            {...axProps(`nx-msg-copy-${slug}`, dict.canvas.actionCopy)}
                          >
                            {copiedMsgId === msg.id ? (
                              <Check size={12} strokeWidth={1.8} aria-hidden="true" />
                            ) : (
                              <Copy size={12} strokeWidth={1.8} aria-hidden="true" />
                            )}
                            <span>
                              {copiedMsgId === msg.id
                                ? dict.canvas.actionCopied
                                : dict.canvas.actionCopy}
                            </span>
                          </button>

                          <button
                            type="button"
                            className="nx-msg-action-btn"
                            onClick={() => onForkAtMessage(msg.ledgerSeq)}
                            {...axProps(`nx-msg-fork-${slug}`, dict.canvas.actionForkHere)}
                          >
                            <GitFork size={12} strokeWidth={1.8} aria-hidden="true" />
                            <span>{dict.canvas.actionForkHere}</span>
                          </button>

                          <button
                            type="button"
                            className="nx-msg-action-btn"
                            onClick={() => onSaveMessageAsArtifact(sanitizeAssistantText(msg.content))}
                            {...axProps(`nx-msg-artifact-${slug}`, dict.canvas.actionSaveArtifact)}
                          >
                            <BookmarkPlus size={12} strokeWidth={1.8} aria-hidden="true" />
                            <span>{dict.canvas.actionSaveArtifact}</span>
                          </button>

                          {sessionId && (
                            <button
                              type="button"
                              className="nx-msg-action-btn"
                              onClick={onCopyCliRelay}
                              {...axProps(`nx-msg-cli-relay-${slug}`, dict.canvas.actionCliRelay)}
                            >
                              <Terminal size={12} strokeWidth={1.8} aria-hidden="true" />
                              <span>{dict.canvas.actionCliRelay}</span>
                            </button>
                          )}
                        </div>
                      )}
                    </article>
                  );
                })}

                {/* Inline Collapsible Tool Step Chains */}
                {toolTraces.length > 0 && (
                  <section className="nx-tool-chain">
                    <button
                      type="button"
                      className="nx-tool-chain-toggle"
                      aria-expanded={expandedToolChain}
                      onClick={() => setExpandedToolChain((v) => !v)}
                    >
                      {expandedToolChain ? (
                        <ChevronDown size={13} strokeWidth={1.75} aria-hidden="true" />
                      ) : (
                        <ChevronRight size={13} strokeWidth={1.75} aria-hidden="true" />
                      )}
                      <Wrench size={12} strokeWidth={1.75} aria-hidden="true" />
                      <span>{dict.canvas.toolChainLabel(toolTraces.length)}</span>
                    </button>

                    {expandedToolChain && (
                      <div className="nx-tool-chain-list">
                        {toolTraces.map((tr) => {
                          const open = Boolean(expandedToolIds[tr.call_id]);
                          return (
                            <div key={tr.call_id} className="nx-tool-step">
                              <button
                                type="button"
                                className="nx-tool-step-head"
                                aria-expanded={open}
                                onClick={() =>
                                  setExpandedToolIds((prev) => ({
                                    ...prev,
                                    [tr.call_id]: !prev[tr.call_id],
                                  }))
                                }
                              >
                                <span className={`nx-tool-status-icon is-${tr.status}`}>
                                  {tr.status === "running" || tr.status === "pending" ? (
                                    <Loader2 size={12} className="nx-spin" aria-hidden="true" />
                                  ) : tr.status === "succeeded" ? (
                                    <CheckCircle2 size={12} aria-hidden="true" />
                                  ) : (
                                    <XCircle size={12} aria-hidden="true" />
                                  )}
                                </span>
                                <code className="nx-tool-name">{tr.tool_name}</code>
                                <span className="nx-tool-summary">{tr.summary}</span>
                                <span className="nx-tool-meta">
                                  {tr.duration_ms !== null ? `${tr.duration_ms}ms` : dict.canvas.toolStatusLabels[tr.status]}
                                </span>
                              </button>
                              {open && (tr.arguments_preview || tr.output_preview) && (
                                <div className="nx-tool-step-body">
                                  {tr.arguments_preview && (
                                    <div>
                                      <div className="nx-tool-io-label">{dict.canvas.toolArgsLabel}</div>
                                      <pre className="nx-tool-io-pre">{tr.arguments_preview}</pre>
                                    </div>
                                  )}
                                  {tr.output_preview && (
                                    <div>
                                      <div className="nx-tool-io-label">{dict.canvas.toolOutputLabel}</div>
                                      <pre className="nx-tool-io-pre">{tr.output_preview}</pre>
                                    </div>
                                  )}
                                </div>
                              )}
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </section>
                )}

                {/* Inline 2PC Diff Batch Cards */}
                {stagedBatches.map((batch) => {
                  const totalAdd = batch.files.reduce((a, f) => a + f.added_lines, 0);
                  const totalDel = batch.files.reduce((a, f) => a + f.removed_lines, 0);
                  return (
                    <section key={batch.batch_id} className="nx-inline-diff-card">
                      <div className="nx-inline-diff-head">
                        <div className="nx-inline-diff-ident">
                          <FileDiff size={14} strokeWidth={1.75} aria-hidden="true" />
                          <span className="nx-inline-diff-label">
                            {batch.label || dict.canvas.diffCardTitle}
                          </span>
                          <span className="nx-diff-stat-add">+{totalAdd}</span>
                          <span className="nx-diff-stat-del">-{totalDel}</span>
                        </div>
                        <div className="nx-inline-diff-actions">
                          <button
                            type="button"
                            className="nx-mini-btn"
                            onClick={() => onInspectDiffBatch(batch.batch_id)}
                          >
                            <span>{dict.canvas.diffViewInInspector}</span>
                          </button>
                          {batch.rollback_available ? (
                            <button
                              type="button"
                              className="nx-mini-btn is-danger"
                              onClick={() => void onRollbackDiffBatch(batch.batch_id)}
                            >
                              <RotateCcw size={11} strokeWidth={1.8} aria-hidden="true" />
                              <span>{dict.canvas.diffRollbackBtn}</span>
                            </button>
                          ) : (
                            <span className="nx-rwi-pill is-muted">{dict.canvas.diffRolledBack}</span>
                          )}
                        </div>
                      </div>
                      {batch.files.length > 0 && (
                        <div className="nx-inline-diff-files">
                          {batch.files.map((f) => (
                            <span key={f.path} className="nx-inline-file-chip">
                              <span className="nx-mono-path">{f.path}</span>
                              <span className="nx-diff-stat-add">+{f.added_lines}</span>
                              <span className="nx-diff-stat-del">-{f.removed_lines}</span>
                            </span>
                          ))}
                        </div>
                      )}
                    </section>
                  );
                })}

                {/* First-Class Interactive AskUserQuestion Cards */}
                {pendingQuestions.map((req) => (
                  <AskUserQuestionCard
                    key={req.question_id}
                    dict={dict}
                    request={req}
                    answered={answeredQuestionIds.includes(req.question_id)}
                    onSubmitAnswers={onAnswerUserQuestion}
                  />
                ))}

                <div ref={scrollEndRef} />
              </div>
            </div>
          </div>

          <div className="nx-composer-dock">{composerElement}</div>
        </>
      )}
    </main>
  );
};
