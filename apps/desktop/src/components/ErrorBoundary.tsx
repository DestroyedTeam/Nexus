import React from "react";
import {
  AlertTriangle,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  ExternalLink,
  RefreshCw,
  ShieldCheck,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import {
  buildClientFallbackDiagnosticsMarkdown,
  buildPrefilledGitHubIssueUrl,
  DEFAULT_GITHUB_REPO_SLUG,
  openExternalUrlSafe,
  recordDiagnosticError,
  sanitizeDiagnosticText,
  type DiagnosticErrorEntry,
} from "../lib/feedbackDiagnostics";
import { NexusLogo } from "./NexusLogo";

export interface ErrorBoundaryProps {
  children: React.ReactNode;
  locale?: "zh-CN" | "en-US";
  appVersion?: string;
  repoSlug?: string;
  onSubmitFeedback?: (entry: DiagnosticErrorEntry) => void;
  onReset?: () => void;
}

export interface ErrorBoundaryState {
  hasError: boolean;
  entry: DiagnosticErrorEntry | null;
  detailsExpanded: boolean;
  copied: boolean;
}

export class ErrorBoundary extends React.Component<ErrorBoundaryProps, ErrorBoundaryState> {
  private copyTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(props: ErrorBoundaryProps) {
    super(props);
    this.state = {
      hasError: false,
      entry: null,
      detailsExpanded: false,
      copied: false,
    };
  }

  static getDerivedStateFromError(error: Error): Partial<ErrorBoundaryState> {
    const message = sanitizeDiagnosticText(error?.message || String(error || "Render error"));
    return {
      hasError: true,
      entry: {
        id: `eb-${Date.now().toString(36)}`,
        timestampMs: Date.now(),
        source: "react_boundary",
        message,
        stack: error?.stack ? sanitizeDiagnosticText(error.stack) : undefined,
      },
    };
  }

  componentDidCatch(error: Error, info: React.ErrorInfo): void {
    const recorded = recordDiagnosticError({
      source: "react_boundary",
      message: error?.message || String(error || "Unhandled React render error"),
      stack: error?.stack,
      componentStack: info?.componentStack ?? undefined,
      markUnackedCrash: true,
    });
    this.setState({ entry: recorded });
  }

  componentWillUnmount(): void {
    if (this.copyTimer) {
      clearTimeout(this.copyTimer);
      this.copyTimer = null;
    }
  }

  private buildIssueBody(entry: DiagnosticErrorEntry): string {
    const stackBlock = [
      entry.stack ? `#### Sanitized Stack Trace\n\`\`\`text\n${entry.stack}\n\`\`\`` : "",
      entry.componentStack
        ? `#### React Component Stack\n\`\`\`text\n${entry.componentStack}\n\`\`\``
        : "",
    ]
      .filter(Boolean)
      .join("\n\n");

    const diag = buildClientFallbackDiagnosticsMarkdown({
      appVersion: this.props.appVersion,
      repoSlug: this.props.repoSlug ?? DEFAULT_GITHUB_REPO_SLUG,
      recentErrors: [entry],
    });

    return [
      "### Crash Summary",
      `Renderer encountered a fatal exception: \`${entry.message}\``,
      "",
      "### Steps to Reproduce",
      "1. ...",
      "",
      stackBlock,
      "",
      diag,
    ]
      .filter(Boolean)
      .join("\n");
  }

  private handleSubmitIssue = (): void => {
    const entry = this.state.entry ?? {
      id: `eb-${Date.now().toString(36)}`,
      timestampMs: Date.now(),
      source: "react_boundary" as const,
      message: "Renderer crash",
    };

    if (this.props.onSubmitFeedback) {
      this.props.onSubmitFeedback(entry);
      return;
    }

    const url = buildPrefilledGitHubIssueUrl({
      repoSlug: this.props.repoSlug ?? DEFAULT_GITHUB_REPO_SLUG,
      title: `[Crash] ${entry.message.slice(0, 96)}`,
      body: this.buildIssueBody(entry),
      labels: ["bug", "crash"],
    });
    openExternalUrlSafe(url);
  };

  private handleReloadWorkbench = (): void => {
    if (this.props.onReset) {
      this.setState({
        hasError: false,
        entry: null,
        detailsExpanded: false,
        copied: false,
      });
      this.props.onReset();
      return;
    }

    if (typeof window !== "undefined" && typeof window.location?.reload === "function") {
      window.location.reload();
      return;
    }

    this.setState({
      hasError: false,
      entry: null,
      detailsExpanded: false,
      copied: false,
    });
  };

  private handleCopyReport = async (): Promise<void> => {
    const entry = this.state.entry;
    if (!entry) return;
    const text = this.buildIssueBody(entry);
    try {
      if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(text);
        this.setState({ copied: true });
        if (this.copyTimer) clearTimeout(this.copyTimer);
        this.copyTimer = setTimeout(() => {
          this.setState({ copied: false });
        }, 2000);
      }
    } catch {
      // Clipboard may be unavailable in restricted contexts.
    }
  };

  private handleToggleDetails = (): void => {
    this.setState((prev) => ({ detailsExpanded: !prev.detailsExpanded }));
  };

  render(): React.ReactNode {
    if (!this.state.hasError) {
      return this.props.children;
    }

    const isEn = this.props.locale === "en-US";
    const entry = this.state.entry;
    const sanitizedMessage =
      entry?.message ||
      (isEn ? "An unexpected rendering error occurred." : "渲染界面发生未捕获的严重异常。");
    const combinedStack = [entry?.stack, entry?.componentStack].filter(Boolean).join("\n\n");

    return (
      <div
        className="nx-error-boundary-shell"
        role="alert"
        aria-live="assertive"
        {...axProps(
          "nx-error-boundary-root",
          isEn ? "Nexus workbench crash recovery view" : "Nexus 工作台异常恢复界面"
        )}
      >
        <section className="nx-error-boundary-card">
          <div className="nx-eb-hero">
            <NexusLogo size={52} variant="badge" animated />
            <span className="nx-eb-status-pill">
              <AlertTriangle size={12} strokeWidth={2} aria-hidden="true" focusable="false" />
              <span>{isEn ? "Renderer Crash Captured" : "已捕获界面致命异常"}</span>
            </span>
          </div>

          <h1 className="nx-eb-title">
            {isEn ? "Nexus Workbench Interrupted" : "Nexus 工作台遇到意外中断"}
          </h1>
          <p className="nx-eb-subtitle">
            {isEn
              ? "Your local workspace files and daemon sessions remain safe. Diagnostics have been sanitized locally before sharing."
              : "您的本地代码仓库与守护进程会话未受影响。以下错误摘要已在本地自动脱敏，可一键上报帮助修复。"}
          </p>

          <div className="nx-eb-summary-box">
            <div className="nx-eb-summary-head">
              <span className="nx-eb-summary-label">
                {isEn ? "Sanitized Exception Summary" : "脱敏异常摘要"}
              </span>
              <span className="nx-eb-shield-chip">
                <ShieldCheck size={12} strokeWidth={2} aria-hidden="true" focusable="false" />
                <span>{isEn ? "Secrets & Paths Stripped" : "已脱敏密钥与路径"}</span>
              </span>
            </div>
            <code className="nx-eb-summary-message">{sanitizedMessage}</code>
          </div>

          {combinedStack && (
            <div className="nx-eb-stack-section">
              <div className="nx-eb-stack-bar">
                <button
                  type="button"
                  className="nx-eb-disclosure-btn"
                  aria-expanded={this.state.detailsExpanded}
                  onClick={this.handleToggleDetails}
                  {...axProps(
                    "nx-eb-btn-toggle-stack",
                    isEn ? "Toggle sanitized stack trace" : "展开或折叠脱敏调用栈"
                  )}
                >
                  {this.state.detailsExpanded ? (
                    <ChevronDown size={14} strokeWidth={2} aria-hidden="true" focusable="false" />
                  ) : (
                    <ChevronRight size={14} strokeWidth={2} aria-hidden="true" focusable="false" />
                  )}
                  <span>
                    {this.state.detailsExpanded
                      ? isEn
                        ? "Hide sanitized stack trace"
                        : "收起脱敏堆栈详情"
                      : isEn
                        ? "View sanitized stack trace"
                        : "查看脱敏堆栈详情"}
                  </span>
                </button>

                <button
                  type="button"
                  className="nx-eb-copy-mini"
                  onClick={() => void this.handleCopyReport()}
                  {...axProps(
                    "nx-eb-btn-copy-report",
                    isEn ? "Copy sanitized crash report" : "复制脱敏崩溃报告"
                  )}
                >
                  {this.state.copied ? (
                    <Check size={12} strokeWidth={2.2} aria-hidden="true" focusable="false" />
                  ) : (
                    <Copy size={12} strokeWidth={1.9} aria-hidden="true" focusable="false" />
                  )}
                  <span>
                    {this.state.copied
                      ? isEn
                        ? "Copied"
                        : "已复制"
                      : isEn
                        ? "Copy"
                        : "复制"}
                  </span>
                </button>
              </div>

              {this.state.detailsExpanded && (
                <pre className="nx-eb-stack-pre">{combinedStack}</pre>
              )}
            </div>
          )}

          <div className="nx-eb-actions">
            <button
              type="button"
              className="nx-eb-btn-primary"
              onClick={this.handleSubmitIssue}
              {...axProps(
                "nx-eb-btn-submit-issue",
                isEn ? "Submit GitHub Issue with crash diagnostics" : "一键提 GitHub Issue 反馈"
              )}
            >
              <ExternalLink size={14} strokeWidth={2} aria-hidden="true" focusable="false" />
              <span>{isEn ? "Submit GitHub Issue" : "一键提 GitHub Issue 反馈"}</span>
            </button>

            <button
              type="button"
              className="nx-eb-btn-secondary"
              onClick={this.handleReloadWorkbench}
              {...axProps(
                "nx-eb-btn-reload",
                isEn ? "Reload Nexus workbench" : "重新加载工作台"
              )}
            >
              <RefreshCw size={14} strokeWidth={2} aria-hidden="true" focusable="false" />
              <span>{isEn ? "Reload Workbench" : "重新加载工作台"}</span>
            </button>
          </div>
        </section>
      </div>
    );
  }
}

export default ErrorBoundary;
