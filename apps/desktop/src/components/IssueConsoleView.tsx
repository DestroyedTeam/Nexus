import React, { useEffect, useMemo, useState } from "react";
import {
  AlertCircle,
  ArrowLeft,
  Check,
  CheckCircle2,
  CircleDot,
  ExternalLink,
  FolderGit2,
  Loader2,
  MessageSquare,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  Send,
  Sparkles,
  Tag,
  WifiOff,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import { GlassSelect, type GlassSelectOption } from "./GlassSelect";

export type IssueConsoleLocale = "zh-CN" | "en-US";

export type IssueStateFilter = "open" | "closed" | "all";

export interface IssueLabelItem {
  name: string;
  color?: string | null;
  description?: string | null;
}

export interface IssueCommentItem {
  id: string;
  author: string;
  body: string;
  createdAt: string;
}

export interface IssueSummaryItem {
  number: number;
  title: string;
  state: "open" | "closed" | string;
  author: string;
  labels: IssueLabelItem[];
  commentCount?: number;
  updatedAt?: string;
  createdAt?: string;
  url?: string;
  body?: string | null;
  assignees?: string[];
  comments?: IssueCommentItem[];
  linkedSessionId?: string | null;
}

export interface IssueProjectOption {
  project_id: string;
  name: string;
  root_path?: string;
  repoSlug?: string | null;
}

export interface IssueCreatePayload {
  title: string;
  body: string;
  labels: string[];
  projectId?: string | null;
}

export interface IssueConsoleViewProps {
  open?: boolean;
  variant?: "page" | "modal";
  locale?: IssueConsoleLocale;
  repoSlug?: string | null;
  projects?: IssueProjectOption[];
  selectedProjectId?: string | null;
  onSelectProject?: (projectId: string) => void;
  issues: IssueSummaryItem[];
  loading?: boolean;
  errorMessage?: string | null;
  ghAvailable?: boolean;
  hasGitHubRemote?: boolean;
  stateFilter?: IssueStateFilter;
  onChangeStateFilter?: (state: IssueStateFilter) => void;
  onRefresh?: () => Promise<void> | void;
  onSelectIssue?: (issueNumber: number) => Promise<IssueSummaryItem | void> | void;
  onCreateIssue?: (payload: IssueCreatePayload) => Promise<void> | void;
  onCommentIssue?: (issueNumber: number, body: string) => Promise<void> | void;
  onToggleIssueState?: (
    issueNumber: number,
    nextState: "open" | "closed"
  ) => Promise<void> | void;
  onSolveIssueInWorktree?: (issue: IssueSummaryItem) => Promise<void> | void;
  onClose?: () => void;
}

function normalizeLabelColor(color: string | null | undefined): string | null {
  if (!color) return null;
  const clean = color.trim().replace(/^#/, "");
  if (/^[0-9a-fA-F]{6}$/.test(clean)) return `#${clean}`;
  if (/^[0-9a-fA-F]{3}$/.test(clean)) return `#${clean}`;
  return null;
}

function formatIssueDate(raw: string | undefined, isEn: boolean): string {
  if (!raw) return "—";
  const parsed = Date.parse(raw);
  if (!Number.isFinite(parsed)) return raw;
  const diffSec = Math.max(0, Math.round((Date.now() - parsed) / 1000));
  if (diffSec < 60) return isEn ? "just now" : "刚刚";
  if (diffSec < 3600) {
    const mins = Math.floor(diffSec / 60);
    return isEn ? `${mins}m ago` : `${mins} 分钟前`;
  }
  if (diffSec < 86400) {
    const hrs = Math.floor(diffSec / 3600);
    return isEn ? `${hrs}h ago` : `${hrs} 小时前`;
  }
  const d = new Date(parsed);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

function isSafeMarkdownHref(rawUrl: string): boolean {
  const trimmed = rawUrl.trim();
  return /^https?:\/\/[^\s]+$/i.test(trimmed);
}

function renderInlineMarkdown(
  text: string,
  keyPrefix: string,
  depth = 0
): React.ReactNode[] {
  if (depth > 4) return [text];
  const nodes: React.ReactNode[] = [];
  const tokenRe =
    /`([^`\n]+)`|\*\*((?:`[^`\n]+`|(?!\*\*).)+?)\*\*|\[([^\]]+)\]\(([^)\s]+)\)|\*((?:`[^`\n]+`|[^*\n])+?)\*/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  let idx = 0;

  while ((match = tokenRe.exec(text)) !== null) {
    if (match.index > lastIndex) {
      nodes.push(text.slice(lastIndex, match.index));
    }
    const tokenKey = `${keyPrefix}-i-${idx++}`;
    if (match[1] !== undefined) {
      nodes.push(
        <code key={tokenKey} className="nx-md-inline-code">
          {match[1]}
        </code>
      );
    } else if (match[2] !== undefined) {
      nodes.push(
        <strong key={tokenKey}>
          {renderInlineMarkdown(match[2], `${tokenKey}-b`, depth + 1)}
        </strong>
      );
    } else if (match[3] !== undefined && match[4] !== undefined) {
      const linkChildren = renderInlineMarkdown(match[3], `${tokenKey}-a`, depth + 1);
      if (isSafeMarkdownHref(match[4])) {
        nodes.push(
          <a
            key={tokenKey}
            href={match[4]}
            target="_blank"
            rel="noopener noreferrer"
            className="nx-md-link"
          >
            {linkChildren}
          </a>
        );
      } else {
        nodes.push(<React.Fragment key={tokenKey}>{linkChildren}</React.Fragment>);
      }
    } else if (match[5] !== undefined) {
      nodes.push(
        <em key={tokenKey}>
          {renderInlineMarkdown(match[5], `${tokenKey}-e`, depth + 1)}
        </em>
      );
    }
    lastIndex = match.index + match[0].length;
  }

  if (lastIndex < text.length) {
    nodes.push(text.slice(lastIndex));
  }
  return nodes.length > 0 ? nodes : [text];
}

function renderSafeMarkdown(raw: string | null | undefined, emptyFallback: string): React.ReactNode {
  const cleaned = (raw ?? "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\r\n/g, "\n")
    .trim();

  if (!cleaned) {
    return <p className="nx-md-p nx-console-muted-hint">{emptyFallback}</p>;
  }

  const lines = cleaned.split("\n");
  const blocks: React.ReactNode[] = [];
  let i = 0;
  let blockIdx = 0;

  while (i < lines.length) {
    const line = lines[i];
    const trimmed = line.trim();

    if (!trimmed) {
      i += 1;
      continue;
    }

    if (trimmed.startsWith("```")) {
      const lang = trimmed.slice(3).trim();
      const codeLines: string[] = [];
      i += 1;
      while (i < lines.length && !lines[i].trim().startsWith("```")) {
        codeLines.push(lines[i]);
        i += 1;
      }
      if (i < lines.length) i += 1;
      blocks.push(
        <div key={`md-b-${blockIdx++}`} className="nx-md-codeblock">
          {lang && <div className="nx-md-codeblock-lang">{lang}</div>}
          <pre>
            <code>{codeLines.join("\n")}</code>
          </pre>
        </div>
      );
      continue;
    }

    if (/^([-*_])\1{2,}\s*$/.test(trimmed)) {
      blocks.push(<hr key={`md-b-${blockIdx++}`} className="nx-md-hr" />);
      i += 1;
      continue;
    }

    const headingMatch = trimmed.match(/^(#{1,4})\s+(.+)$/);
    if (headingMatch) {
      const level = headingMatch[1].length;
      const key = `md-b-${blockIdx++}`;
      blocks.push(
        <div key={key} role="heading" aria-level={Math.min(6, level + 2)} className={`nx-md-heading is-level-${level}`}>
          {renderInlineMarkdown(headingMatch[2], key)}
        </div>
      );
      i += 1;
      continue;
    }

    if (trimmed.startsWith(">")) {
      const quoteLines: string[] = [];
      while (i < lines.length && lines[i].trim().startsWith(">")) {
        quoteLines.push(lines[i].trim().replace(/^>\s?/, ""));
        i += 1;
      }
      const key = `md-b-${blockIdx++}`;
      blocks.push(
        <blockquote key={key} className="nx-md-quote">
          {quoteLines.map((ql, qIdx) => (
            <React.Fragment key={`${key}-q-${qIdx}`}>
              {qIdx > 0 && <br />}
              {renderInlineMarkdown(ql, `${key}-q-${qIdx}`)}
            </React.Fragment>
          ))}
        </blockquote>
      );
      continue;
    }

    if (/^[-*+]\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^[-*+]\s+/.test(lines[i].trim())) {
        items.push(lines[i].trim().replace(/^[-*+]\s+/, ""));
        i += 1;
      }
      const key = `md-b-${blockIdx++}`;
      blocks.push(
        <ul key={key} className="nx-md-list">
          {items.map((item, liIdx) => {
            const taskMatch = item.match(/^\[([ xX])\]\s+(.+)$/);
            const liKey = `${key}-li-${liIdx}`;
            if (taskMatch) {
              const checked = taskMatch[1].toLowerCase() === "x";
              return (
                <li key={liKey}>
                  <span
                    className={`nx-md-task-box ${checked ? "is-checked" : ""}`}
                    aria-hidden="true"
                  >
                    {checked ? "✓" : ""}
                  </span>
                  {renderInlineMarkdown(taskMatch[2], liKey)}
                </li>
              );
            }
            return <li key={liKey}>{renderInlineMarkdown(item, liKey)}</li>;
          })}
        </ul>
      );
      continue;
    }

    if (/^\d+\.\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^\d+\.\s+/.test(lines[i].trim())) {
        items.push(lines[i].trim().replace(/^\d+\.\s+/, ""));
        i += 1;
      }
      const key = `md-b-${blockIdx++}`;
      blocks.push(
        <ol key={key} className="nx-md-list is-ordered">
          {items.map((item, liIdx) => {
            const liKey = `${key}-ol-${liIdx}`;
            return <li key={liKey}>{renderInlineMarkdown(item, liKey)}</li>;
          })}
        </ol>
      );
      continue;
    }

    const paraLines: string[] = [];
    while (
      i < lines.length &&
      lines[i].trim() &&
      !lines[i].trim().startsWith("```") &&
      !/^(#{1,4})\s+/.test(lines[i].trim()) &&
      !lines[i].trim().startsWith(">") &&
      !/^[-*+]\s+/.test(lines[i].trim()) &&
      !/^\d+\.\s+/.test(lines[i].trim()) &&
      !/^([-*_])\1{2,}\s*$/.test(lines[i].trim())
    ) {
      paraLines.push(lines[i].trim());
      i += 1;
    }
    const key = `md-b-${blockIdx++}`;
    blocks.push(
      <p key={key} className="nx-md-p">
        {paraLines.map((pl, pIdx) => (
          <React.Fragment key={`${key}-p-${pIdx}`}>
            {pIdx > 0 && <br />}
            {renderInlineMarkdown(pl, `${key}-p-${pIdx}`)}
          </React.Fragment>
        ))}
      </p>
    );
  }

  return <div className="nx-md-root">{blocks}</div>;
}

export const IssueConsoleView: React.FC<IssueConsoleViewProps> = ({
  open = true,
  variant = "page",
  locale = "zh-CN",
  repoSlug = null,
  projects = [],
  selectedProjectId = null,
  onSelectProject,
  issues,
  loading = false,
  errorMessage = null,
  ghAvailable = true,
  hasGitHubRemote = true,
  stateFilter: controlledStateFilter,
  onChangeStateFilter,
  onRefresh,
  onSelectIssue,
  onCreateIssue,
  onCommentIssue,
  onToggleIssueState,
  onSolveIssueInWorktree,
  onClose,
}) => {
  const isEn = locale === "en-US";

  const [internalStateFilter, setInternalStateFilter] = useState<IssueStateFilter>(
    controlledStateFilter ?? "open"
  );
  const effectiveStateFilter = controlledStateFilter ?? internalStateFilter;

  const [searchQuery, setSearchQuery] = useState("");
  const [selectedIssueNumber, setSelectedIssueNumber] = useState<number | null>(null);
  const [detailOverride, setDetailOverride] = useState<Record<number, IssueSummaryItem>>({});
  const [loadingDetail, setLoadingDetail] = useState(false);

  const [commentDraft, setCommentDraft] = useState("");
  const [submittingComment, setSubmittingComment] = useState(false);
  const [togglingState, setTogglingState] = useState(false);
  const [solvingIssue, setSolvingIssue] = useState(false);
  const [actionToast, setActionToast] = useState<string | null>(null);

  // Create Issue form
  const [createOpen, setCreateOpen] = useState(false);
  const [draftTitle, setDraftTitle] = useState("");
  const [draftBody, setDraftBody] = useState("");
  const [draftLabelsRaw, setDraftLabelsRaw] = useState("");
  const [creatingIssue, setCreatingIssue] = useState(false);
  const [createError, setCreateError] = useState<string | null>(null);

  const parsedDraftLabels = useMemo(
    () =>
      draftLabelsRaw
        .split(/[,，]/)
        .map((s) => s.trim())
        .filter(Boolean),
    [draftLabelsRaw]
  );

  const filteredIssues = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return issues.filter((issue) => {
      const st = issue.state.toLowerCase();
      if (effectiveStateFilter !== "all" && st !== effectiveStateFilter) {
        return false;
      }
      if (q) {
        const labelText = issue.labels.map((l) => l.name).join(" ");
        const hay = `#${issue.number} ${issue.title} ${issue.author} ${labelText}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [issues, effectiveStateFilter, searchQuery]);

  useEffect(() => {
    if (filteredIssues.length === 0) {
      setSelectedIssueNumber(null);
      return;
    }
    if (
      selectedIssueNumber === null ||
      !filteredIssues.some((i) => i.number === selectedIssueNumber)
    ) {
      setSelectedIssueNumber(filteredIssues[0].number);
    }
  }, [filteredIssues, selectedIssueNumber]);

  const selectedIssue = useMemo(() => {
    if (selectedIssueNumber === null) return null;
    const base = issues.find((i) => i.number === selectedIssueNumber) ?? null;
    const extra = detailOverride[selectedIssueNumber];
    if (!base) return extra ?? null;
    return extra ? { ...base, ...extra } : base;
  }, [issues, selectedIssueNumber, detailOverride]);

  const showToast = (msg: string) => {
    setActionToast(msg);
    window.setTimeout(() => {
      setActionToast((cur) => (cur === msg ? null : cur));
    }, 2600);
  };

  const handleStateFilterChange = (val: string) => {
    const next = val as IssueStateFilter;
    setInternalStateFilter(next);
    onChangeStateFilter?.(next);
  };

  const handleSelectIssueCard = async (issue: IssueSummaryItem) => {
    setSelectedIssueNumber(issue.number);
    setCommentDraft("");
    if (!onSelectIssue) return;
    setLoadingDetail(true);
    try {
      const enriched = await onSelectIssue(issue.number);
      if (enriched) {
        setDetailOverride((prev) => ({ ...prev, [issue.number]: enriched }));
      }
    } finally {
      setLoadingDetail(false);
    }
  };

  const handleSubmitComment = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedIssue || !onCommentIssue || submittingComment) return;
    const body = commentDraft.trim();
    if (!body) return;
    setSubmittingComment(true);
    try {
      await onCommentIssue(selectedIssue.number, body);
      setCommentDraft("");
      showToast(
        isEn
          ? `Comment posted on Issue #${selectedIssue.number}`
          : `已发表评论至 Issue #${selectedIssue.number}`
      );
    } finally {
      setSubmittingComment(false);
    }
  };

  const handleToggleState = async () => {
    if (!selectedIssue || !onToggleIssueState || togglingState) return;
    const isCurrentlyOpen = selectedIssue.state.toLowerCase() === "open";
    const nextState: "open" | "closed" = isCurrentlyOpen ? "closed" : "open";
    setTogglingState(true);
    try {
      await onToggleIssueState(selectedIssue.number, nextState);
      showToast(
        nextState === "closed"
          ? isEn
            ? `Closed Issue #${selectedIssue.number}`
            : `已关闭 Issue #${selectedIssue.number}`
          : isEn
            ? `Reopened Issue #${selectedIssue.number}`
            : `已重新打开 Issue #${selectedIssue.number}`
      );
    } finally {
      setTogglingState(false);
    }
  };

  const handleSolveInWorktree = async () => {
    if (!selectedIssue || !onSolveIssueInWorktree || solvingIssue) return;
    setSolvingIssue(true);
    try {
      await onSolveIssueInWorktree(selectedIssue);
      showToast(
        isEn
          ? `Created worktree issue-${selectedIssue.number} & launched session`
          : `已创建 issue-${selectedIssue.number} 独立 Worktree 并启动会话`
      );
    } finally {
      setSolvingIssue(false);
    }
  };

  const handleSubmitCreateIssue = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!onCreateIssue || creatingIssue) return;
    const title = draftTitle.trim();
    if (!title) {
      setCreateError(isEn ? "Issue title is required." : "请输入 Issue 标题。");
      return;
    }
    setCreateError(null);
    setCreatingIssue(true);
    try {
      await onCreateIssue({
        title,
        body: draftBody.trim(),
        labels: parsedDraftLabels,
        projectId: selectedProjectId,
      });
      setDraftTitle("");
      setDraftBody("");
      setDraftLabelsRaw("");
      setCreateOpen(false);
      showToast(isEn ? "Issue created." : "已成功创建 Issue。");
    } catch (err) {
      setCreateError(err instanceof Error ? err.message : String(err));
    } finally {
      setCreatingIssue(false);
    }
  };

  if (!open) return null;

  const projectOptions: GlassSelectOption[] = projects.map((p) => ({
    value: p.project_id,
    label: p.name,
    description: p.repoSlug ?? p.root_path,
  }));

  const stateOptions: GlassSelectOption[] = [
    { value: "open", label: isEn ? "Open" : "待处理 (Open)" },
    { value: "closed", label: isEn ? "Closed" : "已关闭 (Closed)" },
    { value: "all", label: isEn ? "All Issues" : "全部状态" },
  ];

  const isUnavailable = !ghAvailable || !hasGitHubRemote;
  const activeProjectSlug =
    repoSlug ??
    projects.find((p) => p.project_id === selectedProjectId)?.repoSlug ??
    null;

  const surface = (
    <section
      className={`nx-console-view nx-issue-console ${variant === "page" ? "is-page" : "is-modal"}`}
      role={variant === "modal" ? "dialog" : "region"}
      aria-modal={variant === "modal" ? "true" : undefined}
      {...axProps("nx-issue-console-view", isEn ? "Issue Console" : "Issue 控制台")}
    >
      {/* Top Header */}
      <header className="nx-console-header">
        <div className="nx-console-header-left">
          {onClose && (
            <button
              type="button"
              className="nx-secondary-btn nx-console-back-btn"
              onClick={onClose}
              {...axProps("nx-issue-btn-back", isEn ? "Back" : "返回工作台")}
            >
              <ArrowLeft size={14} strokeWidth={1.9} aria-hidden="true" />
              <span>{isEn ? "Back" : "返回"}</span>
            </button>
          )}
          <div className="nx-console-title-block">
            <div className="nx-console-title-row">
              <CircleDot size={17} strokeWidth={1.85} aria-hidden="true" />
              <h2 className="nx-console-title">{isEn ? "Issue Console" : "Issue 控制台"}</h2>
              {activeProjectSlug && (
                <span className="nx-console-repo-badge" title={activeProjectSlug}>
                  <code>{activeProjectSlug}</code>
                </span>
              )}
              <span className="nx-console-count-pill">
                {filteredIssues.length} / {issues.length}
              </span>
            </div>
            <p className="nx-console-subtitle">
              {isEn
                ? "Triage issues, post updates, and spin up dedicated `issue-<N>` worktree sessions in one click."
                : "集中追踪项目 Issue、发表进展评论，并一键在独立 `issue-<N>` Worktree 中开启专属会话直接修复。"}
            </p>
          </div>
        </div>

        <div className="nx-console-header-actions">
          {onRefresh && (
            <button
              type="button"
              className="nx-secondary-btn"
              disabled={loading}
              onClick={() => void onRefresh()}
              {...axProps("nx-issue-btn-refresh", isEn ? "Refresh Issues" : "刷新 Issue 列表")}
            >
              <RefreshCw
                size={13}
                strokeWidth={1.9}
                className={loading ? "nx-spin" : undefined}
                aria-hidden="true"
              />
              <span>{isEn ? "Refresh" : "刷新"}</span>
            </button>
          )}
          <button
            type="button"
            className="nx-primary-btn"
            disabled={isUnavailable || !onCreateIssue}
            onClick={() => {
              setCreateError(null);
              setCreateOpen((prev) => !prev);
            }}
            {...axProps("nx-issue-btn-new", isEn ? "New Issue" : "新建 Issue")}
          >
            <Plus size={14} strokeWidth={2} aria-hidden="true" />
            <span>{isEn ? "New Issue" : "新建 Issue"}</span>
          </button>
          {onClose && variant === "modal" && (
            <button
              type="button"
              className="nx-icon-btn"
              onClick={onClose}
              aria-label={isEn ? "Close Issue Console" : "关闭 Issue 控制台"}
            >
              <X size={16} strokeWidth={1.8} aria-hidden="true" />
            </button>
          )}
        </div>
      </header>

      {/* Filter & Search Bar */}
      <div className="nx-console-filter-bar">
        {projects.length > 0 && (
          <div className="nx-console-filter-select">
            <GlassSelect
              size="sm"
              className="is-full"
              value={selectedProjectId ?? projects[0]?.project_id ?? ""}
              options={projectOptions}
              aria-label={isEn ? "Select project" : "切换项目"}
              data-automation-id="nx-issue-select-project"
              onChange={(val) => onSelectProject?.(val)}
            />
          </div>
        )}

        <div className="nx-console-filter-select is-state">
          <GlassSelect
            size="sm"
            className="is-full"
            value={effectiveStateFilter}
            options={stateOptions}
            aria-label={isEn ? "Filter Issue state" : "筛选 Issue 状态"}
            data-automation-id="nx-issue-select-state"
            onChange={handleStateFilterChange}
          />
        </div>

        <label className="nx-console-search-box">
          <Search size={13} strokeWidth={1.8} aria-hidden="true" />
          <input
            type="search"
            value={searchQuery}
            placeholder={
              isEn
                ? "Search by #number, title, label, or author…"
                : "按 #编号、标题、标签或作者搜索…"
            }
            onChange={(e) => setSearchQuery(e.target.value)}
            {...axProps("nx-issue-input-search", isEn ? "Search issues" : "搜索 Issue")}
          />
        </label>

        {actionToast && (
          <div className="nx-console-inline-toast" role="status">
            <Check size={12} strokeWidth={2.2} aria-hidden="true" />
            <span>{actionToast}</span>
          </div>
        )}
      </div>

      {errorMessage && (
        <div className="nx-console-error-strip" role="alert">
          <AlertCircle size={14} strokeWidth={2} aria-hidden="true" />
          <span>{errorMessage}</span>
          {onRefresh && (
            <button type="button" className="nx-mini-btn" onClick={() => void onRefresh()}>
              {isEn ? "Retry" : "重试"}
            </button>
          )}
        </div>
      )}

      {/* Create Issue Panel */}
      {createOpen && (
        <form
          className="nx-console-create-panel"
          onSubmit={(e) => void handleSubmitCreateIssue(e)}
          {...axProps("nx-issue-form-create", isEn ? "Create Issue" : "新建 Issue")}
        >
          <div className="nx-console-create-head">
            <h3>{isEn ? "Create Issue" : "新建 Issue"}</h3>
            <button
              type="button"
              className="nx-icon-btn"
              onClick={() => setCreateOpen(false)}
              aria-label={isEn ? "Close form" : "关闭表单"}
            >
              <X size={15} strokeWidth={1.8} aria-hidden="true" />
            </button>
          </div>

          {createError && (
            <div className="nx-sched-error-banner" role="alert">
              <AlertCircle size={13} strokeWidth={2} aria-hidden="true" />
              <span>{createError}</span>
            </div>
          )}

          <div className="nx-console-create-grid">
            <div className="nx-console-field is-span-2">
              <label htmlFor="nx-issue-create-title">{isEn ? "Title" : "Issue 标题"}</label>
              <input
                id="nx-issue-create-title"
                type="text"
                className="nx-text-input"
                value={draftTitle}
                placeholder={isEn ? "Clear description of the bug or feature" : "清晰描述问题或需求标题"}
                onChange={(e) => setDraftTitle(e.target.value)}
              />
            </div>

            <div className="nx-console-field is-span-2">
              <label htmlFor="nx-issue-create-labels">
                {isEn ? "Labels (comma-separated)" : "标签（逗号分隔）"}
              </label>
              <input
                id="nx-issue-create-labels"
                type="text"
                className="nx-text-input"
                value={draftLabelsRaw}
                placeholder="bug, priority:high, desktop-ui"
                onChange={(e) => setDraftLabelsRaw(e.target.value)}
              />
              {parsedDraftLabels.length > 0 && (
                <div className="nx-issue-labels-row">
                  {parsedDraftLabels.map((lbl) => (
                    <span key={lbl} className="nx-issue-label-pill">
                      <Tag size={9} strokeWidth={2} aria-hidden="true" />
                      <span>{lbl}</span>
                    </span>
                  ))}
                </div>
              )}
            </div>

            <div className="nx-console-field is-span-2">
              <label htmlFor="nx-issue-create-body">{isEn ? "Description" : "详细说明"}</label>
              <textarea
                id="nx-issue-create-body"
                rows={4}
                className="nx-sched-textarea"
                value={draftBody}
                placeholder={
                  isEn
                    ? "Steps to reproduce, expected behavior, or acceptance criteria…"
                    : "填写复现步骤、预期行为或验收标准…"
                }
                onChange={(e) => setDraftBody(e.target.value)}
              />
            </div>
          </div>

          <div className="nx-console-create-footer is-end">
            <div className="nx-console-create-btns">
              <button
                type="button"
                className="nx-secondary-btn"
                onClick={() => setCreateOpen(false)}
                disabled={creatingIssue}
              >
                {isEn ? "Cancel" : "取消"}
              </button>
              <button type="submit" className="nx-primary-btn" disabled={creatingIssue}>
                {creatingIssue && <Loader2 size={13} className="nx-spin" aria-hidden="true" />}
                <span>{isEn ? "Submit Issue" : "提交创建 Issue"}</span>
              </button>
            </div>
          </div>
        </form>
      )}

      {/* Main Split View */}
      <div className="nx-console-body">
        {isUnavailable ? (
          <div className="nx-console-empty-state">
            <div className="nx-console-empty-icon" aria-hidden="true">
              {!ghAvailable ? <WifiOff size={24} strokeWidth={1.6} /> : <FolderGit2 size={24} strokeWidth={1.6} />}
            </div>
            <h3>
              {!ghAvailable
                ? isEn
                  ? "GitHub CLI (gh) Unavailable or Offline"
                  : "GitHub CLI (gh) 未就绪或处于离线状态"
                : isEn
                  ? "No GitHub Remote Detected"
                  : "当前项目未检测到 GitHub 远程仓库"}
            </h3>
            <p>
              {!ghAvailable
                ? isEn
                  ? "Install GitHub CLI and authenticate with `gh auth login`, then refresh to manage repository issues."
                  : "请先安装并登录 `gh` CLI，然后点击刷新以管理项目 Issue。"
                : isEn
                  ? "Bind a GitHub remote repository or select another project above."
                  : "请配置 GitHub 远程仓库，或在上方切换至已接入 GitHub 的项目。"}
            </p>
            {onRefresh && (
              <button type="button" className="nx-secondary-btn" onClick={() => void onRefresh()}>
                <RefreshCw size={13} strokeWidth={1.9} aria-hidden="true" />
                <span>{isEn ? "Retry" : "重新检测"}</span>
              </button>
            )}
          </div>
        ) : (
          <div className="nx-console-split">
            {/* Left Issue List */}
            <div className="nx-console-list-pane" role="list" aria-label={isEn ? "Issues" : "Issue 列表"}>
              {loading && filteredIssues.length === 0 ? (
                <div className="nx-console-loading-box">
                  <Loader2 size={18} className="nx-spin" aria-hidden="true" />
                  <span>{isEn ? "Loading issues…" : "正在加载 Issue 列表…"}</span>
                </div>
              ) : filteredIssues.length === 0 ? (
                <div className="nx-console-empty-state is-compact">
                  <CircleDot size={22} strokeWidth={1.6} aria-hidden="true" />
                  <h4>{isEn ? "No matching issues" : "当前筛选条件下暂无 Issue"}</h4>
                  <p>
                    {isEn
                      ? "Switch the status filter or create a new issue to track upcoming work."
                      : "可切换筛选状态，或点击右上角「新建 Issue」记录新任务。"}
                  </p>
                </div>
              ) : (
                filteredIssues.map((issue) => {
                  const isSelected = issue.number === selectedIssue?.number;
                  const isOpen = issue.state.toLowerCase() === "open";
                  const commentTotal = issue.commentCount ?? issue.comments?.length ?? 0;

                  return (
                    <button
                      key={issue.number}
                      type="button"
                      role="listitem"
                      className={`nx-console-list-card ${isSelected ? "is-selected" : ""}`}
                      onClick={() => void handleSelectIssueCard(issue)}
                      data-issue-number={issue.number}
                    >
                      <div className="nx-console-card-top">
                        <span className="nx-console-item-num">#{issue.number}</span>
                        <span className={`nx-console-state-pill is-${isOpen ? "open" : "closed"}`}>
                          {isOpen ? (
                            <CircleDot size={10} strokeWidth={2.1} aria-hidden="true" />
                          ) : (
                            <CheckCircle2 size={10} strokeWidth={2.1} aria-hidden="true" />
                          )}
                          <span>
                            {isOpen
                              ? isEn
                                ? "Open"
                                : "开放"
                              : isEn
                                ? "Closed"
                                : "已关闭"}
                          </span>
                        </span>

                        <span className="nx-console-updated-time">
                          {formatIssueDate(issue.updatedAt ?? issue.createdAt, isEn)}
                        </span>
                      </div>

                      <h3 className="nx-console-card-title">{issue.title}</h3>

                      {issue.labels.length > 0 && (
                        <div className="nx-issue-labels-row">
                          {issue.labels.slice(0, 5).map((lbl) => {
                            const hex = normalizeLabelColor(lbl.color);
                            return (
                              <span
                                key={lbl.name}
                                className="nx-issue-label-pill"
                                style={
                                  hex
                                    ? {
                                        borderColor: `color-mix(in srgb, ${hex} 48%, transparent)`,
                                        background: `color-mix(in srgb, ${hex} 16%, transparent)`,
                                      }
                                    : undefined
                                }
                              >
                                {hex && (
                                  <span
                                    className="nx-issue-label-dot"
                                    style={{ backgroundColor: hex }}
                                    aria-hidden="true"
                                  />
                                )}
                                <span>{lbl.name}</span>
                              </span>
                            );
                          })}
                        </div>
                      )}

                      <div className="nx-console-card-foot">
                        <span className="nx-console-author">@{issue.author}</span>
                        <span className="nx-console-comment-count">
                          <MessageSquare size={11} strokeWidth={1.85} aria-hidden="true" />
                          <span>{commentTotal}</span>
                        </span>
                      </div>
                    </button>
                  );
                })
              )}
            </div>

            {/* Right Issue Detail Drawer */}
            <div className="nx-console-detail-pane">
              {!selectedIssue ? (
                <div className="nx-console-empty-state is-compact">
                  <CircleDot size={22} strokeWidth={1.6} aria-hidden="true" />
                  <h4>{isEn ? "Select an issue" : "选择一条 Issue 查看详情"}</h4>
                  <p>
                    {isEn
                      ? "Read full context, discuss updates, or launch an isolated worktree session to solve it."
                      : "阅读完整上下文与评论流，或一键在独立 Worktree 新建会话直接解决。"}
                  </p>
                </div>
              ) : (
                <div className="nx-console-detail-scroll">
                  <div className="nx-console-detail-head">
                    <div className="nx-console-detail-title-row">
                      <span className="nx-console-detail-num">#{selectedIssue.number}</span>
                      <h3>{selectedIssue.title}</h3>
                    </div>

                    <div className="nx-console-detail-meta">
                      <span
                        className={`nx-console-state-pill is-${
                          selectedIssue.state.toLowerCase() === "open" ? "open" : "closed"
                        }`}
                      >
                        {selectedIssue.state.toLowerCase() === "open"
                          ? isEn
                            ? "Open"
                            : "开放中"
                          : isEn
                            ? "Closed"
                            : "已关闭"}
                      </span>
                      <span>@{selectedIssue.author}</span>
                      <span>·</span>
                      <span>
                        {formatIssueDate(selectedIssue.updatedAt ?? selectedIssue.createdAt, isEn)}
                      </span>
                      {selectedIssue.url && (
                        <a
                          href={selectedIssue.url}
                          target="_blank"
                          rel="noreferrer"
                          className="nx-console-ext-link"
                        >
                          <ExternalLink size={11} strokeWidth={1.9} aria-hidden="true" />
                          <span>GitHub</span>
                        </a>
                      )}
                    </div>

                    {selectedIssue.labels.length > 0 && (
                      <div className="nx-issue-labels-row">
                        {selectedIssue.labels.map((lbl) => {
                          const hex = normalizeLabelColor(lbl.color);
                          return (
                            <span
                              key={lbl.name}
                              className="nx-issue-label-pill"
                              style={
                                hex
                                  ? {
                                      borderColor: `color-mix(in srgb, ${hex} 50%, transparent)`,
                                      background: `color-mix(in srgb, ${hex} 18%, transparent)`,
                                    }
                                  : undefined
                              }
                            >
                              {hex && (
                                <span
                                  className="nx-issue-label-dot"
                                  style={{ backgroundColor: hex }}
                                  aria-hidden="true"
                                />
                              )}
                              <span>{lbl.name}</span>
                            </span>
                          );
                        })}
                      </div>
                    )}

                    {/* Flagship Actions */}
                    <div className="nx-console-detail-actions">
                      <button
                        type="button"
                        className="nx-primary-btn nx-issue-solve-cta"
                        disabled={!onSolveIssueInWorktree || solvingIssue}
                        onClick={() => void handleSolveInWorktree()}
                        {...axProps(
                          "nx-issue-btn-solve-worktree",
                          isEn
                            ? "Solve in Isolated Worktree Session"
                            : "在独立 Worktree 新建会话解决"
                        )}
                      >
                        {solvingIssue ? (
                          <Loader2 size={13} className="nx-spin" aria-hidden="true" />
                        ) : (
                          <Sparkles size={13} strokeWidth={1.9} aria-hidden="true" />
                        )}
                        <span>
                          {isEn
                            ? `Solve in Worktree (issue-${selectedIssue.number})`
                            : "在独立 Worktree 新建会话解决"}
                        </span>
                      </button>

                      <button
                        type="button"
                        className="nx-secondary-btn"
                        disabled={!onToggleIssueState || togglingState}
                        onClick={() => void handleToggleState()}
                        {...axProps(
                          "nx-issue-btn-toggle-state",
                          selectedIssue.state.toLowerCase() === "open"
                            ? isEn
                              ? "Close Issue"
                              : "关闭 Issue"
                            : isEn
                              ? "Reopen Issue"
                              : "重新打开 Issue"
                        )}
                      >
                        {togglingState ? (
                          <Loader2 size={12} className="nx-spin" aria-hidden="true" />
                        ) : selectedIssue.state.toLowerCase() === "open" ? (
                          <CheckCircle2 size={12} strokeWidth={1.9} aria-hidden="true" />
                        ) : (
                          <RotateCcw size={12} strokeWidth={1.9} aria-hidden="true" />
                        )}
                        <span>
                          {selectedIssue.state.toLowerCase() === "open"
                            ? isEn
                              ? "Close Issue"
                              : "关闭 Issue"
                            : isEn
                              ? "Reopen Issue"
                              : "重新打开 Issue"}
                        </span>
                      </button>
                    </div>
                  </div>

                  {loadingDetail && (
                    <div className="nx-console-loading-inline">
                      <Loader2 size={12} className="nx-spin" aria-hidden="true" />
                      <span>{isEn ? "Refreshing issue details…" : "正在加载 Issue 详情…"}</span>
                    </div>
                  )}

                  {/* Issue Body */}
                  <section className="nx-console-detail-section">
                    <h4 className="nx-console-section-heading">
                      {isEn ? "Issue Details" : "问题描述"}
                    </h4>
                    <div className="nx-console-prose">
                      {renderSafeMarkdown(
                        selectedIssue.body,
                        isEn ? "No description provided." : "未提供详细描述。"
                      )}
                    </div>
                  </section>

                  {/* Comments Stream */}
                  <section className="nx-console-detail-section">
                    <h4 className="nx-console-section-heading">
                      <MessageSquare size={12} strokeWidth={1.9} aria-hidden="true" />
                      <span>
                        {isEn
                          ? `Comments (${selectedIssue.comments?.length ?? selectedIssue.commentCount ?? 0})`
                          : `评论记录 (${selectedIssue.comments?.length ?? selectedIssue.commentCount ?? 0})`}
                      </span>
                    </h4>

                    {selectedIssue.comments && selectedIssue.comments.length > 0 ? (
                      <div className="nx-console-comments-list">
                        {selectedIssue.comments.map((c) => (
                          <article key={c.id} className="nx-console-comment-card">
                            <div className="nx-console-comment-head">
                              <strong>@{c.author}</strong>
                              <span className="nx-console-comment-time">
                                {formatIssueDate(c.createdAt, isEn)}
                              </span>
                            </div>
                            <div className="nx-console-comment-body">
                              {renderSafeMarkdown(
                                c.body,
                                isEn ? "(Empty comment)" : "（空评论）"
                              )}
                            </div>
                          </article>
                        ))}
                      </div>
                    ) : (
                      <p className="nx-console-muted-hint">
                        {isEn ? "No comments yet." : "暂无评论记录。"}
                      </p>
                    )}

                    <form
                      className="nx-console-comment-form"
                      onSubmit={(e) => void handleSubmitComment(e)}
                    >
                      <textarea
                        rows={2}
                        className="nx-sched-textarea"
                        value={commentDraft}
                        disabled={!onCommentIssue || submittingComment}
                        placeholder={
                          isEn
                            ? "Add a comment to this issue…"
                            : "输入回复内容并发表至当前 Issue…"
                        }
                        onChange={(e) => setCommentDraft(e.target.value)}
                      />
                      <div className="nx-console-comment-submit-row">
                        <button
                          type="submit"
                          className="nx-primary-mini-btn"
                          disabled={!onCommentIssue || submittingComment || !commentDraft.trim()}
                        >
                          {submittingComment ? (
                            <Loader2 size={11} className="nx-spin" aria-hidden="true" />
                          ) : (
                            <Send size={11} strokeWidth={2} aria-hidden="true" />
                          )}
                          <span>{isEn ? "Post Comment" : "发表评论"}</span>
                        </button>
                      </div>
                    </form>
                  </section>
                </div>
              )}
            </div>
          </div>
        )}
      </div>
    </section>
  );

  if (variant === "page") return surface;

  return (
    <div
      className="nx-modal-scrim"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose?.();
      }}
    >
      {surface}
    </div>
  );
};
