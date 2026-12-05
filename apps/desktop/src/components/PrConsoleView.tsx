import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertCircle,
  ArrowLeft,
  Check,
  CheckCircle2,
  Clock,
  ExternalLink,
  FolderGit2,
  GitBranch,
  GitMerge,
  GitPullRequest,
  GitPullRequestClosed,
  GitPullRequestDraft,
  Link2,
  Loader2,
  MessageSquare,
  Plus,
  RefreshCw,
  Search,
  Send,
  ShieldAlert,
  WifiOff,
  X,
  XCircle,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import { GlassSelect, type GlassSelectOption } from "./GlassSelect";

export type PrConsoleLocale = "zh-CN" | "en-US";

export type PrStateFilter = "open" | "closed" | "merged" | "all";

export interface PrCheckItem {
  name: string;
  status: "passed" | "failed" | "pending" | "neutral" | string;
  conclusion?: string | null;
  url?: string | null;
  durationMs?: number | null;
}

export interface PrReviewCommentItem {
  id: string;
  author: string;
  body: string;
  createdAt: string;
  path?: string | null;
  line?: number | null;
  state?: "APPROVED" | "CHANGES_REQUESTED" | "COMMENTED" | string | null;
}

export interface PrSummaryItem {
  number: number;
  title: string;
  state: "open" | "closed" | "merged" | string;
  draft?: boolean;
  author: string;
  headRef: string;
  baseRef: string;
  url?: string;
  body?: string | null;
  createdAt?: string;
  updatedAt?: string;
  additions?: number;
  deletions?: number;
  changedFiles?: number;
  reviewDecision?: "APPROVED" | "CHANGES_REQUESTED" | "REVIEW_REQUIRED" | string | null;
  checksPassed?: number;
  checksFailed?: number;
  checksPending?: number;
  checks?: PrCheckItem[];
  comments?: PrReviewCommentItem[];
  linkedSessionId?: string | null;
  isLinkedToActiveSession?: boolean;
}

export interface PrProjectOption {
  project_id: string;
  name: string;
  root_path?: string;
  repoSlug?: string | null;
}

export interface PrCreatePayload {
  title: string;
  body: string;
  baseRef: string;
  headRef: string;
  draft: boolean;
  projectId?: string | null;
}

export interface PrConsoleViewProps {
  open?: boolean;
  variant?: "page" | "modal";
  locale?: PrConsoleLocale;
  repoSlug?: string | null;
  projects?: PrProjectOption[];
  selectedProjectId?: string | null;
  onSelectProject?: (projectId: string) => void;
  pullRequests: PrSummaryItem[];
  loading?: boolean;
  errorMessage?: string | null;
  ghAvailable?: boolean;
  hasGitHubRemote?: boolean;
  stateFilter?: PrStateFilter;
  onChangeStateFilter?: (state: PrStateFilter) => void;
  activeSessionId?: string | null;
  linkedPrNumbers?: number[];
  defaultHeadBranch?: string | null;
  defaultBaseBranch?: string | null;
  onRefresh?: () => Promise<void> | void;
  onSelectPr?: (prNumber: number) => Promise<PrSummaryItem | void> | void;
  onCreatePr?: (payload: PrCreatePayload) => Promise<void> | void;
  onCommentPr?: (prNumber: number, body: string) => Promise<void> | void;
  onLinkPrToSession?: (prNumber: number) => Promise<void> | void;
  onCheckoutPrToWorktree?: (pr: PrSummaryItem) => Promise<void> | void;
  onClose?: () => void;
}

function summarizeChecks(pr: PrSummaryItem): {
  passed: number;
  failed: number;
  pending: number;
} {
  if (
    typeof pr.checksPassed === "number" ||
    typeof pr.checksFailed === "number" ||
    typeof pr.checksPending === "number"
  ) {
    return {
      passed: pr.checksPassed ?? 0,
      failed: pr.checksFailed ?? 0,
      pending: pr.checksPending ?? 0,
    };
  }
  let passed = 0;
  let failed = 0;
  let pending = 0;
  for (const item of pr.checks ?? []) {
    const s = item.status.toLowerCase();
    if (s === "passed" || s === "success" || s === "completed") passed += 1;
    else if (s === "failed" || s === "failure" || s === "error") failed += 1;
    else if (s === "pending" || s === "queued" || s === "in_progress") pending += 1;
  }
  return { passed, failed, pending };
}

function formatShortDate(raw: string | undefined, isEn: boolean): string {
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

    // Fenced code block ```lang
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

    // Horizontal rule
    if (/^([-*_])\1{2,}\s*$/.test(trimmed)) {
      blocks.push(<hr key={`md-b-${blockIdx++}`} className="nx-md-hr" />);
      i += 1;
      continue;
    }

    // Headings # .. ####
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

    // Blockquote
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

    // Unordered list (including GitHub task checkboxes)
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

    // Ordered list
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

    // Paragraph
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

export const PrConsoleView: React.FC<PrConsoleViewProps> = ({
  open = true,
  variant = "page",
  locale = "zh-CN",
  repoSlug = null,
  projects = [],
  selectedProjectId = null,
  onSelectProject,
  pullRequests,
  loading = false,
  errorMessage = null,
  ghAvailable = true,
  hasGitHubRemote = true,
  stateFilter: controlledStateFilter,
  onChangeStateFilter,
  activeSessionId = null,
  linkedPrNumbers = [],
  defaultHeadBranch = "",
  defaultBaseBranch = "main",
  onRefresh,
  onSelectPr,
  onCreatePr,
  onCommentPr,
  onLinkPrToSession,
  onCheckoutPrToWorktree,
  onClose,
}) => {
  const isEn = locale === "en-US";

  const [internalStateFilter, setInternalStateFilter] = useState<PrStateFilter>(
    controlledStateFilter ?? "open"
  );
  const effectiveStateFilter = controlledStateFilter ?? internalStateFilter;

  const [searchQuery, setSearchQuery] = useState("");
  const [selectedPrNumber, setSelectedPrNumber] = useState<number | null>(null);
  const [detailOverride, setDetailOverride] = useState<Record<number, PrSummaryItem>>({});
  const [loadingDetail, setLoadingDetail] = useState(false);
  const autoFetchedDetailRef = useRef<Set<string>>(new Set());

  const [commentDraft, setCommentDraft] = useState("");
  const [submittingComment, setSubmittingComment] = useState(false);
  const [linkingPr, setLinkingPr] = useState(false);
  const [checkingOutPr, setCheckingOutPr] = useState(false);
  const [actionToast, setActionToast] = useState<string | null>(null);

  // Create PR Modal/Panel state
  const [createOpen, setCreateOpen] = useState(false);
  const [draftTitle, setDraftTitle] = useState("");
  const [draftBody, setDraftBody] = useState("");
  const [draftBaseRef, setDraftBaseRef] = useState(defaultBaseBranch || "main");
  const [draftHeadRef, setDraftHeadRef] = useState(defaultHeadBranch || "");
  const [draftIsDraft, setDraftIsDraft] = useState(false);
  const [creatingPr, setCreatingPr] = useState(false);
  const [createError, setCreateError] = useState<string | null>(null);

  useEffect(() => {
    if (defaultBaseBranch) setDraftBaseRef(defaultBaseBranch);
  }, [defaultBaseBranch]);

  useEffect(() => {
    if (defaultHeadBranch) setDraftHeadRef(defaultHeadBranch);
  }, [defaultHeadBranch]);

  const linkedSet = useMemo(() => new Set(linkedPrNumbers), [linkedPrNumbers]);

  const filteredPrs = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return pullRequests.filter((pr) => {
      const normalizedState = pr.state.toLowerCase();
      if (effectiveStateFilter !== "all" && normalizedState !== effectiveStateFilter) {
        return false;
      }
      if (q) {
        const hay = `#${pr.number} ${pr.title} ${pr.author} ${pr.headRef} ${pr.baseRef}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [pullRequests, effectiveStateFilter, searchQuery]);

  // Keep a valid PR selected automatically when list loads and hydrate detail once
  useEffect(() => {
    if (filteredPrs.length === 0) {
      setSelectedPrNumber(null);
      return;
    }
    if (selectedPrNumber === null || !filteredPrs.some((p) => p.number === selectedPrNumber)) {
      setSelectedPrNumber(filteredPrs[0].number);
    }
  }, [filteredPrs, selectedPrNumber]);

  useEffect(() => {
    if (!onSelectPr || selectedPrNumber === null) return;
    const key = `${selectedProjectId ?? repoSlug ?? "default"}#${selectedPrNumber}`;
    if (detailOverride[selectedPrNumber] || autoFetchedDetailRef.current.has(key)) {
      return;
    }
    const existing = pullRequests.find((p) => p.number === selectedPrNumber);
    if (existing && (existing.body || (existing.checks && existing.checks.length > 0))) {
      autoFetchedDetailRef.current.add(key);
      return;
    }
    autoFetchedDetailRef.current.add(key);
    let cancelled = false;
    setLoadingDetail(true);
    void Promise.resolve(onSelectPr(selectedPrNumber))
      .then((enriched) => {
        if (!cancelled && enriched) {
          setDetailOverride((prev) => ({ ...prev, [selectedPrNumber]: enriched }));
        }
      })
      .finally(() => {
        if (!cancelled) setLoadingDetail(false);
      });
    return () => {
      cancelled = true;
    };
  }, [selectedPrNumber, selectedProjectId, repoSlug, onSelectPr, detailOverride, pullRequests]);

  const selectedPr = useMemo(() => {
    if (selectedPrNumber === null) return null;
    const base = pullRequests.find((p) => p.number === selectedPrNumber) ?? null;
    const extra = detailOverride[selectedPrNumber];
    if (!base) return extra ?? null;
    return extra ? { ...base, ...extra } : base;
  }, [pullRequests, selectedPrNumber, detailOverride]);

  const handleSelectPrCard = async (pr: PrSummaryItem) => {
    setSelectedPrNumber(pr.number);
    setCommentDraft("");
    if (!onSelectPr) return;
    setLoadingDetail(true);
    try {
      const enriched = await onSelectPr(pr.number);
      if (enriched) {
        setDetailOverride((prev) => ({ ...prev, [pr.number]: enriched }));
      }
    } finally {
      setLoadingDetail(false);
    }
  };

  const showToast = (msg: string) => {
    setActionToast(msg);
    window.setTimeout(() => {
      setActionToast((cur) => (cur === msg ? null : cur));
    }, 2600);
  };

  const handleStateFilterChange = (val: string) => {
    const next = val as PrStateFilter;
    setInternalStateFilter(next);
    onChangeStateFilter?.(next);
  };

  const handleSubmitComment = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedPr || !onCommentPr || submittingComment) return;
    const body = commentDraft.trim();
    if (!body) return;
    setSubmittingComment(true);
    try {
      await onCommentPr(selectedPr.number, body);
      setCommentDraft("");
      showToast(isEn ? `Comment posted on #${selectedPr.number}` : `已发表评论至 PR #${selectedPr.number}`);
    } finally {
      setSubmittingComment(false);
    }
  };

  const handleLinkToSession = async () => {
    if (!selectedPr || !onLinkPrToSession || linkingPr) return;
    setLinkingPr(true);
    try {
      await onLinkPrToSession(selectedPr.number);
      showToast(
        isEn
          ? `Linked PR #${selectedPr.number} to current session`
          : `已关联 PR #${selectedPr.number} 到当前会话`
      );
    } finally {
      setLinkingPr(false);
    }
  };

  const handleCheckoutWorktree = async () => {
    if (!selectedPr || !onCheckoutPrToWorktree || checkingOutPr) return;
    setCheckingOutPr(true);
    try {
      await onCheckoutPrToWorktree(selectedPr);
      showToast(
        isEn
          ? `Checked out PR #${selectedPr.number} into isolated review worktree`
          : `已将 PR #${selectedPr.number} 拉取到隔离 Worktree Review`
      );
    } finally {
      setCheckingOutPr(false);
    }
  };

  const handleSubmitCreatePr = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!onCreatePr || creatingPr) return;
    const title = draftTitle.trim();
    const baseRef = draftBaseRef.trim();
    const headRef = draftHeadRef.trim();
    if (!title) {
      setCreateError(isEn ? "PR title is required." : "请输入 PR 标题。");
      return;
    }
    if (!headRef || !baseRef) {
      setCreateError(
        isEn ? "Both Head and Base branches are required." : "请填写源分支（Head）与目标分支（Base）。"
      );
      return;
    }
    setCreateError(null);
    setCreatingPr(true);
    try {
      await onCreatePr({
        title,
        body: draftBody.trim(),
        baseRef,
        headRef,
        draft: draftIsDraft,
        projectId: selectedProjectId,
      });
      setDraftTitle("");
      setDraftBody("");
      setDraftIsDraft(false);
      setCreateOpen(false);
      showToast(isEn ? "Pull Request created." : "已创建新的 Pull Request。");
    } catch (err) {
      setCreateError(err instanceof Error ? err.message : String(err));
    } finally {
      setCreatingPr(false);
    }
  };

  if (!open) return null;

  const projectOptions: GlassSelectOption[] = projects.map((p) => ({
    value: p.project_id,
    label: p.name,
    description: p.repoSlug ?? p.root_path,
  }));

  const stateOptions: GlassSelectOption[] = [
    { value: "open", label: isEn ? "Open" : "开放中 (Open)" },
    { value: "merged", label: isEn ? "Merged" : "已合并 (Merged)" },
    { value: "closed", label: isEn ? "Closed" : "已关闭 (Closed)" },
    { value: "all", label: isEn ? "All States" : "全部状态" },
  ];

  const isUnavailable = !ghAvailable || !hasGitHubRemote;
  const activeProjectSlug =
    repoSlug ??
    projects.find((p) => p.project_id === selectedProjectId)?.repoSlug ??
    null;

  const selectedChecks = selectedPr ? summarizeChecks(selectedPr) : null;
  const isSelectedLinked = selectedPr
    ? Boolean(
        selectedPr.isLinkedToActiveSession ||
          linkedSet.has(selectedPr.number) ||
          (activeSessionId && selectedPr.linkedSessionId === activeSessionId)
      )
    : false;

  const surface = (
    <section
      className={`nx-console-view nx-pr-console ${variant === "page" ? "is-page" : "is-modal"}`}
      role={variant === "modal" ? "dialog" : "region"}
      aria-modal={variant === "modal" ? "true" : undefined}
      {...axProps("nx-pr-console-view", isEn ? "Pull Request Console" : "PR 控制台")}
    >
      {/* Top Toolbar */}
      <header className="nx-console-header">
        <div className="nx-console-header-left">
          {onClose && (
            <button
              type="button"
              className="nx-secondary-btn nx-console-back-btn"
              onClick={onClose}
              {...axProps("nx-pr-btn-back", isEn ? "Back" : "返回工作台")}
            >
              <ArrowLeft size={14} strokeWidth={1.9} aria-hidden="true" />
              <span>{isEn ? "Back" : "返回"}</span>
            </button>
          )}
          <div className="nx-console-title-block">
            <div className="nx-console-title-row">
              <GitPullRequest size={17} strokeWidth={1.85} aria-hidden="true" />
              <h2 className="nx-console-title">{isEn ? "PR Console" : "PR 控制台"}</h2>
              {activeProjectSlug && (
                <span className="nx-console-repo-badge" title={activeProjectSlug}>
                  <code>{activeProjectSlug}</code>
                </span>
              )}
              <span className="nx-console-count-pill">
                {filteredPrs.length} / {pullRequests.length}
              </span>
            </div>
            <p className="nx-console-subtitle">
              {isEn
                ? "Inspect CI checks, review threads, link sessions, and spin up isolated review worktrees."
                : "实时追踪 CI Checks、评审讨论、关联当前会话，并一键拉取到隔离 Worktree 深度 Review。"}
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
              {...axProps("nx-pr-btn-refresh", isEn ? "Refresh PRs" : "刷新 PR 列表")}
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
            disabled={isUnavailable || !onCreatePr}
            onClick={() => {
              setCreateError(null);
              setCreateOpen((prev) => !prev);
            }}
            {...axProps("nx-pr-btn-new", isEn ? "New PR" : "新建 PR")}
          >
            <Plus size={14} strokeWidth={2} aria-hidden="true" />
            <span>{isEn ? "New PR" : "新建 PR"}</span>
          </button>
          {onClose && variant === "modal" && (
            <button
              type="button"
              className="nx-icon-btn"
              onClick={onClose}
              aria-label={isEn ? "Close PR Console" : "关闭 PR 控制台"}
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
              data-automation-id="nx-pr-select-project"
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
            aria-label={isEn ? "Filter PR state" : "筛选 PR 状态"}
            data-automation-id="nx-pr-select-state"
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
                ? "Search by #number, title, branch, or author…"
                : "按 #编号、标题、分支名或作者筛选…"
            }
            onChange={(e) => setSearchQuery(e.target.value)}
            {...axProps("nx-pr-input-search", isEn ? "Search pull requests" : "搜索 PR")}
          />
        </label>

        {actionToast && (
          <div className="nx-console-inline-toast" role="status">
            <Check size={12} strokeWidth={2.2} aria-hidden="true" />
            <span>{actionToast}</span>
          </div>
        )}
      </div>

      {/* Non-blocking Error Banner */}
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

      {/* Inline Create PR Form Drawer */}
      {createOpen && (
        <form
          className="nx-console-create-panel"
          onSubmit={(e) => void handleSubmitCreatePr(e)}
          {...axProps("nx-pr-form-create", isEn ? "Create Pull Request" : "新建 Pull Request")}
        >
          <div className="nx-console-create-head">
            <h3>{isEn ? "Create Pull Request" : "新建 Pull Request"}</h3>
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
              <label htmlFor="nx-pr-create-title">{isEn ? "Title" : "PR 标题"}</label>
              <input
                id="nx-pr-create-title"
                type="text"
                className="nx-text-input"
                value={draftTitle}
                placeholder={isEn ? "feat: concise summary of changes" : "feat: 简明描述本次变更"}
                onChange={(e) => setDraftTitle(e.target.value)}
              />
            </div>

            <div className="nx-console-field">
              <label htmlFor="nx-pr-create-head">
                {isEn ? "Head Branch (Source)" : "源分支 (Head)"}
              </label>
              <input
                id="nx-pr-create-head"
                type="text"
                className="nx-text-input nx-mono-input"
                value={draftHeadRef}
                placeholder="feat/my-branch"
                onChange={(e) => setDraftHeadRef(e.target.value)}
              />
            </div>

            <div className="nx-console-field">
              <label htmlFor="nx-pr-create-base">
                {isEn ? "Base Branch (Target)" : "目标分支 (Base)"}
              </label>
              <input
                id="nx-pr-create-base"
                type="text"
                className="nx-text-input nx-mono-input"
                value={draftBaseRef}
                placeholder="main"
                onChange={(e) => setDraftBaseRef(e.target.value)}
              />
            </div>

            <div className="nx-console-field is-span-2">
              <label htmlFor="nx-pr-create-body">{isEn ? "Description" : "PR 正文说明"}</label>
              <textarea
                id="nx-pr-create-body"
                rows={4}
                className="nx-sched-textarea"
                value={draftBody}
                placeholder={
                  isEn
                    ? "Describe motivation, key changes, and verification steps…"
                    : "描述变更动机、核心改动与测试验证结果…"
                }
                onChange={(e) => setDraftBody(e.target.value)}
              />
            </div>
          </div>

          <div className="nx-console-create-footer">
            <div className="nx-console-switch-row">
              <button
                type="button"
                role="switch"
                aria-checked={draftIsDraft}
                aria-label={isEn ? "Create as Draft PR" : "创建为草稿 PR (Draft)"}
                className={`nx-switch ${draftIsDraft ? "is-on" : ""}`}
                onClick={() => setDraftIsDraft((v) => !v)}
              >
                <span className="nx-switch-thumb" />
              </button>
              <span>{isEn ? "Create as Draft PR" : "创建为草稿 PR (Draft)"}</span>
            </div>

            <div className="nx-console-create-btns">
              <button
                type="button"
                className="nx-secondary-btn"
                onClick={() => setCreateOpen(false)}
                disabled={creatingPr}
              >
                {isEn ? "Cancel" : "取消"}
              </button>
              <button type="submit" className="nx-primary-btn" disabled={creatingPr}>
                {creatingPr && <Loader2 size={13} className="nx-spin" aria-hidden="true" />}
                <span>{isEn ? "Create Pull Request" : "提交创建 PR"}</span>
              </button>
            </div>
          </div>
        </form>
      )}

      {/* Main Content Body */}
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
                  ? "Install GitHub CLI and run `gh auth login` in terminal, then refresh to inspect and review PRs directly inside Nexus."
                  : "请确认已安装 `gh` CLI 并执行 `gh auth login` 完成登录，随后点击刷新即可在工作台内直接审阅与检出 PR。"
                : isEn
                  ? "Configure a GitHub `origin` remote or switch to a GitHub-backed project using the project selector above."
                  : "请为当前仓库配置 GitHub 远程地址，或在顶部项目切换器中选择已绑定 GitHub 的项目。"}
            </p>
            {onRefresh && (
              <button type="button" className="nx-secondary-btn" onClick={() => void onRefresh()}>
                <RefreshCw size={13} strokeWidth={1.9} aria-hidden="true" />
                <span>{isEn ? "Check Again" : "重新检测"}</span>
              </button>
            )}
          </div>
        ) : (
          <div className="nx-console-split">
            {/* Left PR List */}
            <div className="nx-console-list-pane" role="list" aria-label={isEn ? "Pull requests" : "PR 列表"}>
              {loading && filteredPrs.length === 0 ? (
                <div className="nx-console-loading-box">
                  <Loader2 size={18} className="nx-spin" aria-hidden="true" />
                  <span>{isEn ? "Loading pull requests…" : "正在同步 PR 列表…"}</span>
                </div>
              ) : filteredPrs.length === 0 ? (
                <div className="nx-console-empty-state is-compact">
                  <GitPullRequest size={22} strokeWidth={1.6} aria-hidden="true" />
                  <h4>{isEn ? "No matching pull requests" : "当前筛选条件下暂无 PR"}</h4>
                  <p>
                    {isEn
                      ? "Try switching the state filter or creating a new PR from your active branch."
                      : "尝试切换状态筛选条件，或直接点击右上角「新建 PR」发起评审。"}
                  </p>
                </div>
              ) : (
                filteredPrs.map((pr) => {
                  const isSelected = pr.number === selectedPr?.number;
                  const stateLower = pr.state.toLowerCase();
                  const checks = summarizeChecks(pr);
                  const isLinked =
                    Boolean(pr.isLinkedToActiveSession) ||
                    linkedSet.has(pr.number) ||
                    Boolean(activeSessionId && pr.linkedSessionId === activeSessionId);

                  return (
                    <button
                      key={pr.number}
                      type="button"
                      role="listitem"
                      className={`nx-console-list-card ${isSelected ? "is-selected" : ""}`}
                      onClick={() => void handleSelectPrCard(pr)}
                      data-pr-number={pr.number}
                    >
                      <div className="nx-console-card-top">
                        <span className="nx-console-item-num">#{pr.number}</span>
                        <span
                          className={`nx-console-state-pill is-${
                            pr.draft ? "draft" : stateLower
                          }`}
                        >
                          {pr.draft ? (
                            <GitPullRequestDraft size={10} strokeWidth={2} aria-hidden="true" />
                          ) : stateLower === "merged" ? (
                            <GitMerge size={10} strokeWidth={2} aria-hidden="true" />
                          ) : stateLower === "closed" ? (
                            <GitPullRequestClosed size={10} strokeWidth={2} aria-hidden="true" />
                          ) : (
                            <GitPullRequest size={10} strokeWidth={2} aria-hidden="true" />
                          )}
                          <span>
                            {pr.draft
                              ? "Draft"
                              : stateLower === "merged"
                                ? isEn
                                  ? "Merged"
                                  : "已合并"
                                : stateLower === "closed"
                                  ? isEn
                                    ? "Closed"
                                    : "已关闭"
                                  : isEn
                                    ? "Open"
                                    : "开放"}
                          </span>
                        </span>

                        {isLinked && (
                          <span className="nx-console-linked-badge">
                            <Link2 size={10} strokeWidth={2.1} aria-hidden="true" />
                            <span>{isEn ? "Linked" : "已关联会话"}</span>
                          </span>
                        )}
                      </div>

                      <h3 className="nx-console-card-title">{pr.title}</h3>

                      <div className="nx-console-branch-flow">
                        <GitBranch size={10} strokeWidth={1.9} aria-hidden="true" />
                        <code title={pr.headRef}>{pr.headRef}</code>
                        <span className="nx-console-arrow" aria-hidden="true">
                          →
                        </span>
                        <code title={pr.baseRef}>{pr.baseRef}</code>
                      </div>

                      <div className="nx-console-card-foot">
                        <span className="nx-console-author">@{pr.author}</span>

                        <div className="nx-console-checks-capsule" aria-label="CI checks">
                          {checks.passed > 0 && (
                            <span className="nx-check-stat is-ok">✓ {checks.passed}</span>
                          )}
                          {checks.failed > 0 && (
                            <span className="nx-check-stat is-fail">✕ {checks.failed}</span>
                          )}
                          {checks.pending > 0 && (
                            <span className="nx-check-stat is-pending">◔ {checks.pending}</span>
                          )}
                          {checks.passed === 0 && checks.failed === 0 && checks.pending === 0 && (
                            <span className="nx-check-stat is-muted">
                              {isEn ? "No CI" : "无检查"}
                            </span>
                          )}
                        </div>

                        {pr.reviewDecision && (
                          <span
                            className={`nx-console-review-pill is-${pr.reviewDecision.toLowerCase()}`}
                          >
                            {pr.reviewDecision === "APPROVED"
                              ? isEn
                                ? "Approved"
                                : "已批准"
                              : pr.reviewDecision === "CHANGES_REQUESTED"
                                ? isEn
                                  ? "Changes Req"
                                  : "需修改"
                                : isEn
                                  ? "Review Req"
                                  : "待审阅"}
                          </span>
                        )}
                      </div>
                    </button>
                  );
                })
              )}
            </div>

            {/* Right PR Detail Drawer */}
            <div className="nx-console-detail-pane">
              {!selectedPr ? (
                <div className="nx-console-empty-state is-compact">
                  <GitPullRequest size={22} strokeWidth={1.6} aria-hidden="true" />
                  <h4>{isEn ? "Select a pull request" : "选择一条 PR 查看详情"}</h4>
                  <p>
                    {isEn
                      ? "Inspect CI checks, review comments, or check it out into an isolated review worktree."
                      : "查看完整说明、CI Checks 明细与评审评论，或一键拉取至独立 Worktree。"}
                  </p>
                </div>
              ) : (
                <div className="nx-console-detail-scroll">
                  <div className="nx-console-detail-head">
                    <div className="nx-console-detail-title-row">
                      <span className="nx-console-detail-num">#{selectedPr.number}</span>
                      <h3>{selectedPr.title}</h3>
                    </div>

                    <div className="nx-console-detail-meta">
                      <span>@{selectedPr.author}</span>
                      <span>·</span>
                      <span className="nx-console-branch-flow is-inline">
                        <code>{selectedPr.headRef}</code>
                        <span>→</span>
                        <code>{selectedPr.baseRef}</code>
                      </span>
                      {typeof selectedPr.additions === "number" &&
                        typeof selectedPr.deletions === "number" && (
                          <span className="nx-console-diff-stat">
                            <span className="is-add">+{selectedPr.additions}</span>
                            <span className="is-del">-{selectedPr.deletions}</span>
                          </span>
                        )}
                      {selectedPr.url && (
                        <a
                          href={selectedPr.url}
                          target="_blank"
                          rel="noreferrer"
                          className="nx-console-ext-link"
                        >
                          <ExternalLink size={11} strokeWidth={1.9} aria-hidden="true" />
                          <span>GitHub</span>
                        </a>
                      )}
                    </div>

                    {/* Primary Action Bar */}
                    <div className="nx-console-detail-actions">
                      <button
                        type="button"
                        className="nx-primary-btn"
                        disabled={!onCheckoutPrToWorktree || checkingOutPr}
                        onClick={() => void handleCheckoutWorktree()}
                        {...axProps(
                          "nx-pr-btn-checkout-worktree",
                          isEn
                            ? "Checkout PR to Isolated Worktree Review"
                            : "拉取到隔离 Worktree Review"
                        )}
                      >
                        {checkingOutPr ? (
                          <Loader2 size={13} className="nx-spin" aria-hidden="true" />
                        ) : (
                          <FolderGit2 size={13} strokeWidth={1.9} aria-hidden="true" />
                        )}
                        <span>
                          {isEn
                            ? "Checkout to Isolated Worktree Review"
                            : "拉取到隔离 Worktree Review"}
                        </span>
                      </button>

                      <button
                        type="button"
                        className={`nx-secondary-btn ${isSelectedLinked ? "is-linked" : ""}`}
                        disabled={!onLinkPrToSession || linkingPr}
                        onClick={() => void handleLinkToSession()}
                        {...axProps(
                          "nx-pr-btn-link-session",
                          isEn ? "Link to Current Session" : "关联到当前会话"
                        )}
                      >
                        {linkingPr ? (
                          <Loader2 size={12} className="nx-spin" aria-hidden="true" />
                        ) : isSelectedLinked ? (
                          <Check size={12} strokeWidth={2.2} aria-hidden="true" />
                        ) : (
                          <Link2 size={12} strokeWidth={1.9} aria-hidden="true" />
                        )}
                        <span>
                          {isSelectedLinked
                            ? isEn
                              ? "Linked to Session"
                              : "已关联当前会话"
                            : isEn
                              ? "Link to Session"
                              : "关联到当前会话"}
                        </span>
                      </button>
                    </div>
                  </div>

                  {loadingDetail && (
                    <div className="nx-console-loading-inline">
                      <Loader2 size={12} className="nx-spin" aria-hidden="true" />
                      <span>{isEn ? "Refreshing PR details…" : "正在加载 PR 详情…"}</span>
                    </div>
                  )}

                  {/* PR Body */}
                  <section className="nx-console-detail-section">
                    <h4 className="nx-console-section-heading">
                      {isEn ? "Description" : "变更说明"}
                    </h4>
                    <div className="nx-console-prose">
                      {renderSafeMarkdown(
                        selectedPr.body,
                        isEn ? "No description provided." : "作者未填写 PR 说明。"
                      )}
                    </div>
                  </section>

                  {/* CI Checks List */}
                  <section className="nx-console-detail-section">
                    <div className="nx-console-section-head-row">
                      <h4 className="nx-console-section-heading">
                        {isEn ? "CI Checks" : "CI Checks 检查清单"}
                      </h4>
                      {selectedChecks && (
                        <div className="nx-console-checks-capsule">
                          <span className="nx-check-stat is-ok">✓ {selectedChecks.passed}</span>
                          <span className="nx-check-stat is-fail">✕ {selectedChecks.failed}</span>
                          <span className="nx-check-stat is-pending">◔ {selectedChecks.pending}</span>
                        </div>
                      )}
                    </div>

                    {selectedPr.checks && selectedPr.checks.length > 0 ? (
                      <div className="nx-pr-checks-list">
                        {selectedPr.checks.map((chk) => {
                          const s = chk.status.toLowerCase();
                          const isPass = s === "passed" || s === "success";
                          const isFail = s === "failed" || s === "failure" || s === "error";
                          return (
                            <div
                              key={chk.name}
                              className={`nx-pr-check-row ${
                                isPass ? "is-ok" : isFail ? "is-fail" : "is-pending"
                              }`}
                            >
                              {isPass ? (
                                <CheckCircle2 size={13} strokeWidth={2} aria-hidden="true" />
                              ) : isFail ? (
                                <XCircle size={13} strokeWidth={2} aria-hidden="true" />
                              ) : (
                                <Clock size={13} strokeWidth={2} aria-hidden="true" />
                              )}
                              <span className="nx-pr-check-name">{chk.name}</span>
                              <span className="nx-pr-check-conclusion">
                                {chk.conclusion || chk.status}
                              </span>
                            </div>
                          );
                        })}
                      </div>
                    ) : (
                      <p className="nx-console-muted-hint">
                        {isEn ? "No individual check runs reported." : "暂无逐项 CI Check 记录。"}
                      </p>
                    )}
                  </section>

                  {/* Review Comments */}
                  <section className="nx-console-detail-section">
                    <h4 className="nx-console-section-heading">
                      <MessageSquare size={12} strokeWidth={1.9} aria-hidden="true" />
                      <span>
                        {isEn
                          ? `Review Comments (${selectedPr.comments?.length ?? 0})`
                          : `审阅评论 (${selectedPr.comments?.length ?? 0})`}
                      </span>
                    </h4>

                    {selectedPr.comments && selectedPr.comments.length > 0 ? (
                      <div className="nx-console-comments-list">
                        {selectedPr.comments.map((c) => (
                          <article key={c.id} className="nx-console-comment-card">
                            <div className="nx-console-comment-head">
                              <strong>@{c.author}</strong>
                              {c.path && (
                                <code className="nx-console-comment-path">
                                  {c.path}
                                  {c.line ? `:${c.line}` : ""}
                                </code>
                              )}
                              {c.state && (
                                <span className="nx-console-comment-state">{c.state}</span>
                              )}
                              <span className="nx-console-comment-time">
                                {formatShortDate(c.createdAt, isEn)}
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
                        {isEn ? "No review comments yet." : "暂无审阅评论。"}
                      </p>
                    )}

                    {/* Comment Composer */}
                    <form
                      className="nx-console-comment-form"
                      onSubmit={(e) => void handleSubmitComment(e)}
                    >
                      <textarea
                        rows={2}
                        className="nx-sched-textarea"
                        value={commentDraft}
                        disabled={!onCommentPr || submittingComment}
                        placeholder={
                          isEn
                            ? "Write a review comment on this PR…"
                            : "输入审阅意见并发表至当前 PR…"
                        }
                        onChange={(e) => setCommentDraft(e.target.value)}
                      />
                      <div className="nx-console-comment-submit-row">
                        {!onCommentPr && (
                          <span className="nx-console-muted-hint">
                            <ShieldAlert size={11} aria-hidden="true" />{" "}
                            {isEn ? "Read-only preview mode" : "当前为只读模式"}
                          </span>
                        )}
                        <button
                          type="submit"
                          className="nx-primary-mini-btn"
                          disabled={!onCommentPr || submittingComment || !commentDraft.trim()}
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
