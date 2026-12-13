import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertCircle,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  ExternalLink,
  GitBranch,
  Loader2,
  RefreshCw,
  Send,
  ShieldCheck,
  X,
} from "lucide-react";
import { APP_VERSION } from "../lib/appVersion";
import { axProps } from "../lib/axContract";
import {
  buildClientFallbackDiagnosticsMarkdown,
  buildPrefilledGitHubIssueUrl,
  clearUnackedCrash,
  DEFAULT_GITHUB_REPO_SLUG,
  formatDiagnosticErrorsAsStrings,
  getRecentDiagnosticErrors,
  normalizeRepoSlug,
  openExternalUrlSafe,
  sanitizeDiagnosticText,
} from "../lib/feedbackDiagnostics";
import { useWkWebViewImeGuard } from "../lib/imeGuard";
import { GlassSelect, type GlassSelectOption } from "./GlassSelect";
import { NexusLogo } from "./NexusLogo";

export type FeedbackCategory = "crash" | "bug" | "feature" | "performance";

export interface CollectedDiagnosticsSummary {
  markdown_summary: string;
  daemon_version?: string;
  os?: string;
  arch?: string;
  github_repo?: string;
}

export interface SubmitFeedbackPayload {
  title: string;
  body: string;
  category: string;
  repoSlug: string;
  includeDiagnostics: boolean;
  recentClientErrors: string[];
  dryRun?: boolean;
}

export interface SubmitFeedbackResult {
  submitted: boolean;
  method: string;
  issue_url: string;
  issue_number?: number | null;
  fallback_url: string;
  message: string;
}

export interface FeedbackModalProps {
  open: boolean;
  onClose: () => void;
  locale?: "zh-CN" | "en-US";
  appVersion?: string;
  defaultRepoSlug?: string;
  initialCategory?: FeedbackCategory;
  initialTitle?: string;
  initialDetails?: string;
  autoPromptOnCrash?: boolean;
  onToggleAutoPromptOnCrash?: (next: boolean) => void;
  onCollectDiagnostics?: (
    recentErrors: string[]
  ) => Promise<CollectedDiagnosticsSummary | null>;
  onSubmitFeedback?: (
    payload: SubmitFeedbackPayload
  ) => Promise<SubmitFeedbackResult>;
}

const CATEGORY_LABELS: Record<FeedbackCategory, string[]> = {
  crash: ["bug", "crash"],
  bug: ["bug"],
  feature: ["enhancement"],
  performance: ["performance"],
};

const CATEGORY_TITLE_PREFIX: Record<FeedbackCategory, string> = {
  crash: "[Crash] ",
  bug: "[Bug] ",
  feature: "[Feature] ",
  performance: "[Perf] ",
};

export const FeedbackModal: React.FC<FeedbackModalProps> = ({
  open,
  onClose,
  locale = "zh-CN",
  appVersion = APP_VERSION,
  defaultRepoSlug = DEFAULT_GITHUB_REPO_SLUG,
  initialCategory = "bug",
  initialTitle = "",
  initialDetails = "",
  autoPromptOnCrash,
  onToggleAutoPromptOnCrash,
  onCollectDiagnostics,
  onSubmitFeedback,
}) => {
  const isEn = locale === "en-US";
  const titleInputRef = useRef<HTMLInputElement | null>(null);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const imeGuard = useWkWebViewImeGuard();

  const [category, setCategory] = useState<FeedbackCategory>(initialCategory);
  const [title, setTitle] = useState<string>(initialTitle);
  const [details, setDetails] = useState<string>(initialDetails);
  const [includeDiagnostics, setIncludeDiagnostics] = useState<boolean>(true);
  const [previewExpanded, setPreviewExpanded] = useState<boolean>(false);
  const [localAutoPrompt, setLocalAutoPrompt] = useState<boolean>(autoPromptOnCrash ?? true);

  const [recentErrors, setRecentErrors] = useState<string[]>([]);
  const [collectedDiagnostics, setCollectedDiagnostics] =
    useState<CollectedDiagnosticsSummary | null>(null);
  const [collectingDiagnostics, setCollectingDiagnostics] = useState<boolean>(false);

  const [submitting, setSubmitting] = useState<boolean>(false);
  const [submitResult, setSubmitResult] = useState<SubmitFeedbackResult | null>(null);
  const [copiedBundle, setCopiedBundle] = useState<boolean>(false);

  const effectiveAutoPrompt =
    typeof autoPromptOnCrash === "boolean" ? autoPromptOnCrash : localAutoPrompt;

  const resolvedRepoSlug = useMemo(() => {
    if (defaultRepoSlug && defaultRepoSlug.trim()) {
      return normalizeRepoSlug(defaultRepoSlug);
    }
    if (collectedDiagnostics?.github_repo) {
      return normalizeRepoSlug(collectedDiagnostics.github_repo);
    }
    return DEFAULT_GITHUB_REPO_SLUG;
  }, [defaultRepoSlug, collectedDiagnostics?.github_repo]);

  const categoryOptions = useMemo<ReadonlyArray<GlassSelectOption>>(
    () => [
      {
        value: "crash",
        label: isEn ? "Crash Report" : "崩溃报告",
        description: isEn ? "App crash, freeze, or unhandled exception" : "应用闪退、白屏或未捕获异常",
      },
      {
        value: "bug",
        label: isEn ? "Bug Report" : "Bug 反馈",
        description: isEn ? "Unexpected behavior or visual defect" : "功能异常、交互偏差或样式问题",
      },
      {
        value: "feature",
        label: isEn ? "Feature Request" : "功能建议",
        description: isEn ? "Workflow enhancement or new capability" : "工作流优化或新能力建议",
      },
      {
        value: "performance",
        label: isEn ? "Performance & Lag" : "性能与卡顿",
        description: isEn ? "High CPU/RAM, slow rendering, or latency" : "高占用、掉帧或响应延迟",
      },
    ],
    [isEn]
  );

  const refreshDiagnostics = useCallback(async () => {
    const clientErrors = formatDiagnosticErrorsAsStrings(getRecentDiagnosticErrors());
    setRecentErrors(clientErrors);

    if (!onCollectDiagnostics) {
      setCollectedDiagnostics(null);
      return;
    }

    setCollectingDiagnostics(true);
    try {
      const result = await onCollectDiagnostics(clientErrors);
      setCollectedDiagnostics(result ?? null);
    } catch {
      setCollectedDiagnostics(null);
    } finally {
      setCollectingDiagnostics(false);
    }
  }, [onCollectDiagnostics]);

  useEffect(() => {
    if (!open) return;
    setCategory(initialCategory);
    setTitle(initialTitle);
    setDetails(initialDetails);
    setSubmitResult(null);
    setSubmitting(false);
    setCopiedBundle(false);
    void refreshDiagnostics();

    const focusTimer = setTimeout(() => {
      titleInputRef.current?.focus();
    }, 30);
    return () => clearTimeout(focusTimer);
  }, [open, initialCategory, initialTitle, initialDetails, refreshDiagnostics]);

  useEffect(() => {
    if (typeof autoPromptOnCrash === "boolean") {
      setLocalAutoPrompt(autoPromptOnCrash);
    }
  }, [autoPromptOnCrash]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current) {
        clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    if (!open) return;
    const handleKeyDown = (event: KeyboardEvent) => {
      if (
        event.key === "Escape" &&
        !imeGuard.shouldSuppressKeyDown({
          nativeEvent: event,
          preventDefault: () => event.preventDefault(),
          stopPropagation: () => event.stopPropagation(),
        })
      ) {
        onClose();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [open, onClose, imeGuard]);

  const diagnosticsMarkdown = useMemo(() => {
    if (collectedDiagnostics?.markdown_summary?.trim()) {
      return sanitizeDiagnosticText(collectedDiagnostics.markdown_summary);
    }
    return buildClientFallbackDiagnosticsMarkdown({
      appVersion,
      daemonVersion: collectedDiagnostics?.daemon_version,
      repoSlug: resolvedRepoSlug,
      recentErrors,
    });
  }, [collectedDiagnostics, appVersion, resolvedRepoSlug, recentErrors]);

  const composedIssueTitle = useMemo(() => {
    const trimmed = sanitizeDiagnosticText(title).trim();
    if (!trimmed) {
      const fallbackText =
        category === "crash"
          ? isEn
            ? "Desktop runtime crash report"
            : "桌面端运行异常反馈"
          : isEn
            ? "Nexus Desktop feedback"
            : "Nexus Desktop 使用反馈";
      return `${CATEGORY_TITLE_PREFIX[category]}${fallbackText}`;
    }
    return /^\[[A-Za-z]+\]\s*/.test(trimmed)
      ? trimmed
      : `${CATEGORY_TITLE_PREFIX[category]}${trimmed}`;
  }, [title, category, isEn]);

  const composedIssueBody = useMemo(() => {
    const cleanDetails = sanitizeDiagnosticText(details).trim();
    const sections: string[] = [
      `### ${isEn ? "Category" : "反馈分类"}`,
      `\`${category}\``,
      "",
      `### ${isEn ? "Description & Reproduction Steps" : "问题描述与复现步骤"}`,
      cleanDetails ||
        (isEn
          ? "_Please describe what happened and how to reproduce it._"
          : "_请补充触发步骤、预期行为与实际表现。_"),
    ];

    if (includeDiagnostics) {
      sections.push("", "---", "", diagnosticsMarkdown);
    }

    return sanitizeDiagnosticText(sections.join("\n"));
  }, [category, details, includeDiagnostics, diagnosticsMarkdown, isEn]);

  const fallbackIssueUrl = useMemo(
    () =>
      buildPrefilledGitHubIssueUrl({
        repoSlug: resolvedRepoSlug,
        title: composedIssueTitle,
        body: composedIssueBody,
        labels: CATEGORY_LABELS[category],
      }),
    [resolvedRepoSlug, composedIssueTitle, composedIssueBody, category]
  );

  const handleToggleAutoPrompt = () => {
    const next = !effectiveAutoPrompt;
    setLocalAutoPrompt(next);
    onToggleAutoPromptOnCrash?.(next);
  };

  const handleCopyMarkdown = async () => {
    const fullMarkdown = `# ${composedIssueTitle}\n\n${composedIssueBody}`;
    try {
      if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(fullMarkdown);
        setCopiedBundle(true);
        if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
        copyTimerRef.current = setTimeout(() => setCopiedBundle(false), 2000);
      }
    } catch {
      // Clipboard unavailable in restricted WebView context.
    }
  };

  const handleSubmit = async (event?: React.FormEvent) => {
    event?.preventDefault();
    if (submitting) return;

    const cleanTitle = sanitizeDiagnosticText(title).trim();
    if (!cleanTitle) {
      titleInputRef.current?.focus();
      return;
    }

    setSubmitting(true);
    setSubmitResult(null);

    const payload: SubmitFeedbackPayload = {
      title: composedIssueTitle,
      body: composedIssueBody,
      category,
      repoSlug: resolvedRepoSlug,
      includeDiagnostics,
      recentClientErrors: includeDiagnostics ? recentErrors : [],
    };

    if (!onSubmitFeedback) {
      openExternalUrlSafe(fallbackIssueUrl);
      clearUnackedCrash();
      setSubmitResult({
        submitted: false,
        method: "browser_prefill",
        issue_url: "",
        issue_number: null,
        fallback_url: fallbackIssueUrl,
        message: isEn
          ? "Opened a prefilled GitHub Issue form in your browser."
          : "已为您生成预填脱敏诊断包的 GitHub Issue 链接，可直接点击下方按钮在浏览器提交。",
      });
      setSubmitting(false);
      return;
    }

    try {
      const result = await onSubmitFeedback(payload);
      if (result.submitted) {
        clearUnackedCrash();
      }
      setSubmitResult({
        ...result,
        fallback_url: result.fallback_url || fallbackIssueUrl,
      });
    } catch (err) {
      const errMsg = sanitizeDiagnosticText(
        err instanceof Error ? err.message : String(err || "Submission failed")
      );
      setSubmitResult({
        submitted: false,
        method: "fallback_url",
        issue_url: "",
        issue_number: null,
        fallback_url: fallbackIssueUrl,
        message: isEn
          ? `Direct submission unavailable (${errMsg}). You can still open the prefilled Issue in your browser.`
          : `直接提交暂时不可用（${errMsg}），您可一键在浏览器打开已预填脱敏诊断包的 Issue 页面继续提交。`,
      });
    } finally {
      setSubmitting(false);
    }
  };

  if (!open) return null;

  const titlePlaceholder =
    category === "crash"
      ? isEn
        ? "e.g. Crash when switching workspace during streaming"
        : "例如：流式输出过程中切换工作区时界面异常"
      : category === "feature"
        ? isEn
          ? "e.g. Support custom keyboard shortcuts for split view"
          : "例如：希望支持自定义分屏快捷键"
        : category === "performance"
          ? isEn
            ? "e.g. High memory usage after opening large diff"
            : "例如：打开大型 Diff 后滚动略有掉帧"
          : isEn
            ? "Briefly summarize the issue"
            : "用一句话概括您遇到的问题";

  const detailsPlaceholder = isEn
    ? "1. Steps to reproduce...\n2. Expected behavior...\n3. Actual behavior..."
    : "1. 复现步骤...\n2. 预期结果...\n3. 实际表现...";

  const repoIssuesUrl = `https://github.com/${resolvedRepoSlug}/issues`;

  return (
    <div
      className="nx-modal-scrim nx-phase5-scrim"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <dialog
        open
        role="dialog"
        aria-modal="true"
        className="nx-feedback-modal"
        {...axProps(
          "nx-feedback-modal-dialog",
          isEn ? "Feedback and GitHub Issue dialog" : "问题反馈与 GitHub Issue 上报弹窗"
        )}
      >
        <header className="nx-feedback-header">
          <div className="nx-feedback-header-brand">
            <NexusLogo size={28} variant="badge" />
            <div className="nx-feedback-header-copy">
              <h2 className="nx-feedback-title">
                {isEn ? "Feedback & Issue Reporter" : "问题反馈与 GitHub Issue"}
              </h2>
              <p className="nx-feedback-subtitle">
                {isEn
                  ? "Submit bug reports, crash diagnostics, or ideas directly to the Nexus repository."
                  : "一键提交脱敏崩溃日志、Bug 反馈或功能建议至 Nexus 开源仓库。"}
              </p>
            </div>
          </div>

          <button
            type="button"
            className="nx-icon-btn nx-phase5-close-btn"
            onClick={onClose}
            {...axProps("nx-feedback-btn-close", isEn ? "Close feedback dialog" : "关闭反馈弹窗")}
          >
            <X size={15} strokeWidth={1.85} aria-hidden="true" focusable="false" />
          </button>
        </header>

        <form className="nx-feedback-form" onSubmit={(e) => void handleSubmit(e)}>
          <div className="nx-feedback-body">
            {/* Row 1: Category (GlassSelect) + Target Repository */}
            <div className="nx-feedback-top-grid">
              <div className="nx-feedback-field">
                <label className="nx-feedback-label" htmlFor="nx-feedback-category-select">
                  {isEn ? "Category" : "反馈分类"}
                </label>
                <GlassSelect
                  id="nx-feedback-category-select"
                  data-automation-id="nx-feedback-category-select"
                  aria-label={isEn ? "Feedback category" : "反馈分类"}
                  value={category}
                  options={categoryOptions}
                  onChange={(val) => setCategory(val as FeedbackCategory)}
                />
              </div>

              <div className="nx-feedback-field">
                <span className="nx-feedback-label">
                  {isEn ? "Target Repository" : "目标开源仓库"}
                </span>
                <button
                  type="button"
                  className="nx-feedback-repo-pill"
                  onClick={() => openExternalUrlSafe(repoIssuesUrl)}
                  {...axProps(
                    "nx-feedback-btn-repo",
                    isEn
                      ? `Open GitHub repository ${resolvedRepoSlug}`
                      : `打开开源仓库 ${resolvedRepoSlug}`
                  )}
                >
                  <GitBranch size={13} strokeWidth={1.9} aria-hidden="true" focusable="false" />
                  <span className="nx-feedback-repo-slug" title={resolvedRepoSlug}>
                    {resolvedRepoSlug}
                  </span>
                  <ExternalLink size={12} strokeWidth={1.8} aria-hidden="true" focusable="false" />
                </button>
              </div>
            </div>

            {/* Row 2: Title */}
            <div className="nx-feedback-field">
              <label className="nx-feedback-label" htmlFor="nx-feedback-input-title">
                {isEn ? "Title" : "标题"}
                <span className="nx-feedback-required" aria-hidden="true">
                  *
                </span>
              </label>
              <input
                ref={titleInputRef}
                type="text"
                className="nx-feedback-input"
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                onCompositionStart={imeGuard.onCompositionStart}
                onCompositionUpdate={imeGuard.onCompositionUpdate}
                onCompositionEnd={imeGuard.onCompositionEnd}
                placeholder={titlePlaceholder}
                maxLength={180}
                required
                {...axProps("nx-feedback-input-title", isEn ? "Issue title" : "反馈标题")}
              />
            </div>

            {/* Row 3: Reproduction Steps */}
            <div className="nx-feedback-field">
              <label className="nx-feedback-label" htmlFor="nx-feedback-input-details">
                {isEn ? "Reproduction Steps & Details" : "复现步骤与详细描述"}
              </label>
              <textarea
                className="nx-feedback-textarea"
                rows={4}
                value={details}
                onChange={(e) => setDetails(e.target.value)}
                onCompositionStart={imeGuard.onCompositionStart}
                onCompositionUpdate={imeGuard.onCompositionUpdate}
                onCompositionEnd={imeGuard.onCompositionEnd}
                placeholder={detailsPlaceholder}
                {...axProps(
                  "nx-feedback-input-details",
                  isEn ? "Reproduction steps and details" : "复现步骤与详细描述"
                )}
              />
            </div>

            {/* Row 4: Sanitized Diagnostics Switch + Expandable Live Preview */}
            <div className="nx-feedback-card-block">
              <div className="nx-feedback-toggle-row">
                <div className="nx-feedback-toggle-copy">
                  <div className="nx-feedback-toggle-headline">
                    <span>
                      {isEn ? "Attach sanitized system diagnostics" : "附带脱敏系统诊断包"}
                    </span>
                    <span className="nx-feedback-shield-badge">
                      <ShieldCheck size={12} strokeWidth={2} aria-hidden="true" focusable="false" />
                      <span>
                        {isEn
                          ? "Secrets & personal paths redacted"
                          : "已自动脱敏密钥与个人路径"}
                      </span>
                    </span>
                  </div>
                  <p className="nx-feedback-toggle-desc">
                    {isEn
                      ? `Includes app/daemon versions, OS architecture, and ${recentErrors.length} recent sanitized client error(s).`
                      : `包含桌面端与守护进程版本、系统架构及最近 ${recentErrors.length} 条脱敏客户端异常记录。`}
                  </p>
                </div>

                <button
                  type="button"
                  role="switch"
                  aria-checked={includeDiagnostics}
                  className={`nx-switch ${includeDiagnostics ? "is-on" : ""}`}
                  onClick={() => setIncludeDiagnostics((prev) => !prev)}
                  {...axProps(
                    "nx-feedback-switch-diagnostics",
                    isEn ? "Attach sanitized system diagnostics" : "附带脱敏系统诊断包"
                  )}
                >
                  <span className="nx-switch-thumb" />
                </button>
              </div>

              {includeDiagnostics && (
                <div className="nx-feedback-preview-wrap">
                  <div className="nx-feedback-preview-bar">
                    <button
                      type="button"
                      className="nx-feedback-preview-toggle"
                      aria-expanded={previewExpanded}
                      onClick={() => setPreviewExpanded((prev) => !prev)}
                      {...axProps(
                        "nx-feedback-btn-preview-diagnostics",
                        isEn ? "Toggle diagnostic bundle preview" : "展开或折叠诊断包实时预览"
                      )}
                    >
                      {previewExpanded ? (
                        <ChevronDown size={14} strokeWidth={2} aria-hidden="true" focusable="false" />
                      ) : (
                        <ChevronRight size={14} strokeWidth={2} aria-hidden="true" focusable="false" />
                      )}
                      <span>
                        {previewExpanded
                          ? isEn
                            ? "Hide live diagnostics preview"
                            : "收起实时脱敏诊断包预览"
                          : isEn
                            ? "Preview live diagnostics bundle"
                            : "展开实时脱敏诊断包预览"}
                      </span>
                    </button>

                    <div className="nx-feedback-preview-meta">
                      {collectedDiagnostics?.os && (
                        <span className="nx-feedback-meta-chip">
                          {collectedDiagnostics.os}
                          {collectedDiagnostics.arch ? `/${collectedDiagnostics.arch}` : ""}
                        </span>
                      )}
                      {collectedDiagnostics?.daemon_version && (
                        <span className="nx-feedback-meta-chip">
                          nexusd {collectedDiagnostics.daemon_version}
                        </span>
                      )}
                      <button
                        type="button"
                        className="nx-feedback-refresh-btn"
                        disabled={collectingDiagnostics}
                        onClick={() => void refreshDiagnostics()}
                        title={isEn ? "Refresh diagnostics" : "重新采集诊断信息"}
                        {...axProps(
                          "nx-feedback-btn-refresh-diagnostics",
                          isEn ? "Refresh diagnostics" : "重新采集诊断信息"
                        )}
                      >
                        <RefreshCw
                          size={12}
                          strokeWidth={2}
                          className={collectingDiagnostics ? "nx-spin" : undefined}
                          aria-hidden="true"
                          focusable="false"
                        />
                      </button>
                    </div>
                  </div>

                  {previewExpanded && (
                    <pre className="nx-feedback-preview-pre">
                      {collectingDiagnostics
                        ? isEn
                          ? "Collecting sanitized diagnostics..."
                          : "正在采集脱敏诊断信息..."
                        : diagnosticsMarkdown}
                    </pre>
                  )}
                </div>
              )}
            </div>

            {/* Row 5: Auto-prompt on crash preference */}
            <div className="nx-feedback-card-block is-compact">
              <div className="nx-feedback-toggle-row">
                <div className="nx-feedback-toggle-copy">
                  <div className="nx-feedback-toggle-headline">
                    <span>
                      {isEn
                        ? "Auto-prompt feedback on crash or runtime error"
                        : "发生崩溃或运行异常时自动提示反馈"}
                    </span>
                  </div>
                  <p className="nx-feedback-toggle-desc">
                    {isEn
                      ? "Shows a lightweight prompt banner when an unhandled exception is captured."
                      : "捕获到未处理异常或界面崩溃时，自动显示轻量「一键反馈」提示横幅。"}
                  </p>
                </div>

                <button
                  type="button"
                  role="switch"
                  aria-checked={effectiveAutoPrompt}
                  className={`nx-switch ${effectiveAutoPrompt ? "is-on" : ""}`}
                  onClick={handleToggleAutoPrompt}
                  {...axProps(
                    "nx-feedback-switch-auto-prompt",
                    isEn
                      ? "Auto-prompt feedback on crash or runtime error"
                      : "发生崩溃或运行异常时自动提示反馈"
                  )}
                >
                  <span className="nx-switch-thumb" />
                </button>
              </div>
            </div>

            {/* Row 6: Dual-Track Submission Outcome Banner */}
            {submitResult && (
              <div
                className={`nx-feedback-result-banner ${
                  submitResult.submitted ? "is-success" : "is-fallback"
                }`}
                role="status"
                aria-live="polite"
              >
                <div className="nx-feedback-result-main">
                  <span className="nx-feedback-result-icon" aria-hidden="true">
                    {submitResult.submitted ? (
                      <CheckCircle2 size={16} strokeWidth={2} />
                    ) : (
                      <AlertCircle size={16} strokeWidth={2} />
                    )}
                  </span>
                  <div className="nx-feedback-result-copy">
                    <div className="nx-feedback-result-title">
                      {submitResult.submitted ? (
                        <>
                          <span>
                            {isEn ? "GitHub Issue created" : "GitHub Issue 提交成功"}
                          </span>
                          {typeof submitResult.issue_number === "number" && (
                            <span className="nx-feedback-issue-num">
                              #{submitResult.issue_number}
                            </span>
                          )}
                        </>
                      ) : (
                        <span>
                          {isEn
                            ? "Continue in Browser with Prefilled Issue"
                            : "可在浏览器一键完成预填 Issue 提交"}
                        </span>
                      )}
                    </div>
                    <p className="nx-feedback-result-msg">{submitResult.message}</p>
                  </div>
                </div>

                <div className="nx-feedback-result-actions">
                  {submitResult.submitted && submitResult.issue_url ? (
                    <button
                      type="button"
                      className="nx-feedback-inline-cta"
                      onClick={() => openExternalUrlSafe(submitResult.issue_url)}
                      {...axProps(
                        "nx-feedback-btn-open-created-issue",
                        isEn ? "Open created GitHub Issue" : "打开已创建的 GitHub Issue"
                      )}
                    >
                      <ExternalLink size={13} strokeWidth={2} aria-hidden="true" focusable="false" />
                      <span>{isEn ? "Open Issue" : "查看 Issue"}</span>
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="nx-feedback-inline-cta"
                      onClick={() =>
                        openExternalUrlSafe(submitResult.fallback_url || fallbackIssueUrl)
                      }
                      {...axProps(
                        "nx-feedback-btn-open-fallback-issue",
                        isEn ? "Open prefilled GitHub Issue in browser" : "在浏览器打开预填 Issue"
                      )}
                    >
                      <ExternalLink size={13} strokeWidth={2} aria-hidden="true" focusable="false" />
                      <span>
                        {isEn ? "Open Prefilled Issue in Browser" : "在浏览器打开预填 Issue"}
                      </span>
                    </button>
                  )}
                </div>
              </div>
            )}
          </div>

          <footer className="nx-feedback-footer">
            <button
              type="button"
              className="nx-secondary-btn nx-feedback-copy-btn"
              onClick={() => void handleCopyMarkdown()}
              {...axProps(
                "nx-feedback-btn-copy-markdown",
                isEn ? "Copy Markdown diagnostics bundle" : "复制 Markdown 诊断包"
              )}
            >
              {copiedBundle ? (
                <Check size={14} strokeWidth={2.2} aria-hidden="true" focusable="false" />
              ) : (
                <Copy size={14} strokeWidth={1.85} aria-hidden="true" focusable="false" />
              )}
              <span>
                {copiedBundle
                  ? isEn
                    ? "Copied Markdown"
                    : "已复制诊断包"
                  : isEn
                    ? "Copy Markdown Diagnostics"
                    : "复制 Markdown 诊断包"}
              </span>
            </button>

            <div className="nx-feedback-footer-right">
              <button
                type="button"
                className="nx-secondary-btn"
                onClick={() => openExternalUrlSafe(fallbackIssueUrl)}
                {...axProps(
                  "nx-feedback-btn-browser-prefill",
                  isEn ? "Open prefilled Issue in browser" : "浏览器预填打开"
                )}
              >
                <ExternalLink size={13} strokeWidth={1.9} aria-hidden="true" focusable="false" />
                <span>{isEn ? "Browser Prefill" : "浏览器预填"}</span>
              </button>

              <button
                type="submit"
                className="nx-primary-btn nx-feedback-submit-btn"
                disabled={submitting || !title.trim()}
                {...axProps(
                  "nx-feedback-btn-submit",
                  isEn ? "Submit GitHub Issue directly" : "直接提交 GitHub Issue"
                )}
              >
                {submitting ? (
                  <Loader2
                    size={14}
                    strokeWidth={2}
                    className="nx-spin"
                    aria-hidden="true"
                    focusable="false"
                  />
                ) : (
                  <Send size={13} strokeWidth={2} aria-hidden="true" focusable="false" />
                )}
                <span>
                  {submitting
                    ? isEn
                      ? "Submitting..."
                      : "正在提交..."
                    : isEn
                      ? "Submit GitHub Issue"
                      : "直接提交 GitHub Issue"}
                </span>
              </button>
            </div>
          </footer>
        </form>
      </dialog>
    </div>
  );
};

export default FeedbackModal;
