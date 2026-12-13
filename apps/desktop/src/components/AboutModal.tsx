import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  Check,
  Copy,
  Cpu,
  ExternalLink,
  GitBranch,
  Layers,
  MessageSquareWarning,
  Shield,
  Tag,
  X,
} from "lucide-react";
import { APP_VERSION } from "../lib/appVersion";
import { axProps } from "../lib/axContract";
import {
  buildClientFallbackDiagnosticsMarkdown,
  DEFAULT_GITHUB_REPO_SLUG,
  normalizeRepoSlug,
  openExternalUrlSafe,
} from "../lib/feedbackDiagnostics";
import { NexusLogo } from "./NexusLogo";

export interface AboutModalProps {
  open: boolean;
  onClose: () => void;
  locale?: "zh-CN" | "en-US";
  appVersion?: string;
  daemonVersion?: string;
  transportMode?: string;
  daemonBootId?: string;
  repoUrl?: string;
  onOpenFeedback?: () => void;
  onCopyDiagnostics?: () => Promise<void> | void;
}

const DEFAULT_REPO_URL = `https://github.com/${DEFAULT_GITHUB_REPO_SLUG}`;

export const AboutModal: React.FC<AboutModalProps> = ({
  open,
  onClose,
  locale = "zh-CN",
  appVersion = APP_VERSION,
  daemonVersion,
  transportMode,
  daemonBootId,
  repoUrl = DEFAULT_REPO_URL,
  onOpenFeedback,
  onCopyDiagnostics,
}) => {
  const isEn = locale === "en-US";
  const [copied, setCopied] = useState(false);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    if (!open) {
      setCopied(false);
      return;
    }
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        onClose();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [open, onClose]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current) {
        clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const versionCapsule = useMemo(() => {
    const clean = (appVersion || APP_VERSION).trim().replace(/^v/i, "");
    return `v${clean}`;
  }, [appVersion]);

  const cleanRepoUrl = useMemo(() => {
    const trimmed = (repoUrl || DEFAULT_REPO_URL).trim().replace(/\/+$/, "");
    return /^https?:\/\//i.test(trimmed) ? trimmed : DEFAULT_REPO_URL;
  }, [repoUrl]);

  const repoSlug = useMemo(() => normalizeRepoSlug(cleanRepoUrl), [cleanRepoUrl]);

  const rawTransport = useMemo(() => transportMode?.trim() || "UDS v1", [transportMode]);

  const friendlyTransport = useMemo(() => {
    const raw = transportMode?.trim();
    if (!raw) return "UDS v1";
    const normalized = raw.toLowerCase();
    if (normalized === "live_uds") return isEn ? "Live UDS" : "实时 UDS";
    if (normalized === "loopback_wire") return isEn ? "Local Preview" : "本地演示";
    if (normalized === "offline") return isEn ? "Offline" : "离线";
    return raw;
  }, [transportMode, isEn]);

  const daemonLine = useMemo(() => {
    const daemonLabel = daemonVersion?.trim()
      ? `nexusd v${daemonVersion.trim().replace(/^v/i, "")}`
      : "nexusd";
    return `${daemonLabel} · ${friendlyTransport}`;
  }, [daemonVersion, friendlyTransport]);

  const daemonLineTitle = useMemo(() => {
    const daemonLabel = daemonVersion?.trim()
      ? `nexusd v${daemonVersion.trim().replace(/^v/i, "")}`
      : "nexusd";
    return `${daemonLabel} · ${rawTransport}`;
  }, [daemonVersion, rawTransport]);

  const shortBootId = useMemo(() => {
    const trimmed = daemonBootId?.trim();
    if (!trimmed) return null;
    return trimmed.length > 14 ? `${trimmed.slice(0, 14)}…` : trimmed;
  }, [daemonBootId]);

  const handleCopyDiagnostics = async () => {
    try {
      if (onCopyDiagnostics) {
        await onCopyDiagnostics();
      } else if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
        const md = buildClientFallbackDiagnosticsMarkdown({
          appVersion,
          daemonVersion,
          transportMode,
          daemonBootId,
          repoSlug,
        });
        await navigator.clipboard.writeText(md);
      }
      setCopied(true);
      if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
      copyTimerRef.current = setTimeout(() => setCopied(false), 2000);
    } catch {
      // Clipboard may be unavailable in headless tests.
    }
  };

  const handleFeedbackClick = () => {
    if (onOpenFeedback) {
      onOpenFeedback();
      return;
    }
    openExternalUrlSafe(`${cleanRepoUrl}/issues/new`);
  };

  const handleReleasesClick = () => {
    openExternalUrlSafe(`${cleanRepoUrl}/releases`);
  };

  if (!open) return null;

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
        className="nx-about-modal"
        {...axProps("nx-about-modal-dialog", isEn ? "About Nexus AI Harness" : "关于 Nexus AI Harness")}
      >
        <button
          type="button"
          className="nx-icon-btn nx-phase5-close-btn nx-about-close-btn"
          onClick={onClose}
          {...axProps("nx-about-btn-close", isEn ? "Close About dialog" : "关闭关于窗口")}
        >
          <X size={15} strokeWidth={1.85} aria-hidden="true" focusable="false" />
        </button>

        <section className="nx-about-hero">
          <div className="nx-about-logo-stage">
            <div className="nx-about-logo-aura" aria-hidden="true" />
            <NexusLogo size={76} variant="badge" animated aria-label="Nexus AI Harness" />
          </div>

          <div className="nx-about-identity">
            <div className="nx-about-title-row">
              <h2 className="nx-about-product-name">Nexus AI Harness</h2>
              <span className="nx-about-version-capsule" data-app-version={versionCapsule}>
                {versionCapsule}
              </span>
            </div>
            <p className="nx-about-tagline">
              {isEn
                ? "Native macOS Liquid Glass Multi-Agent Coding Workbench"
                : "原生 macOS 液态玻璃多代理编程工作台"}
            </p>
          </div>
        </section>

        <section
          className="nx-about-grid"
          aria-label={isEn ? "Runtime specifications" : "运行态规格信息"}
        >
          <div className="nx-about-cell">
            <div className="nx-about-cell-head">
              <Layers size={13} strokeWidth={1.9} aria-hidden="true" focusable="false" />
              <span>{isEn ? "Desktop Build" : "桌面端版本"}</span>
            </div>
            <div className="nx-about-cell-value">{versionCapsule}</div>
            <div className="nx-about-cell-meta">Tauri v2 · WKWebView</div>
          </div>

          <div className="nx-about-cell">
            <div className="nx-about-cell-head">
              <Cpu size={13} strokeWidth={1.9} aria-hidden="true" focusable="false" />
              <span>{isEn ? "Daemon & Protocol" : "守护进程与协议"}</span>
            </div>
            <div className="nx-about-cell-value" title={daemonLineTitle}>
              {daemonLine}
            </div>
            <div className="nx-about-cell-meta" title={daemonBootId?.trim() || undefined}>
              {shortBootId
                ? `boot: ${shortBootId}`
                : isEn
                  ? "Local IPC · Zero-copy"
                  : "本地零拷贝安全通信"}
            </div>
          </div>

          <div className="nx-about-cell">
            <div className="nx-about-cell-head">
              <Shield size={13} strokeWidth={1.9} aria-hidden="true" focusable="false" />
              <span>{isEn ? "External MCP Plane" : "外部 MCP 控制面"}</span>
            </div>
            <div className="nx-about-cell-value">
              {isEn ? "65 Tools · Least Privilege" : "65 工具 · 最小权限"}
            </div>
            <div className="nx-about-cell-meta">
              {isEn ? "L1 Approval Gate Active" : "L1 分级审批保护已启用"}
            </div>
          </div>

          <button
            type="button"
            className="nx-about-cell is-interactive"
            onClick={() => openExternalUrlSafe(cleanRepoUrl)}
            {...axProps(
              "nx-about-btn-repo",
              isEn ? `Open GitHub repository ${repoSlug}` : `打开开源仓库 ${repoSlug}`
            )}
          >
            <div className="nx-about-cell-head">
              <GitBranch size={13} strokeWidth={1.9} aria-hidden="true" focusable="false" />
              <span>{isEn ? "Open Source Repo" : "开源仓库"}</span>
              <ExternalLink
                size={11}
                strokeWidth={1.9}
                className="nx-about-cell-ext"
                aria-hidden="true"
                focusable="false"
              />
            </div>
            <div className="nx-about-cell-value" title={repoSlug}>
              {repoSlug}
            </div>
            <div className="nx-about-cell-meta" title={`github.com/${repoSlug}`}>
              github.com/{repoSlug}
            </div>
          </button>
        </section>

        <footer className="nx-about-actions">
          <button
            type="button"
            className="nx-about-action-btn is-primary"
            onClick={handleFeedbackClick}
            {...axProps(
              "nx-about-btn-feedback",
              isEn ? "Report an issue or send feedback" : "问题反馈 / 提 Issue"
            )}
          >
            <MessageSquareWarning size={14} strokeWidth={1.95} aria-hidden="true" focusable="false" />
            <span>{isEn ? "Feedback / Issue" : "问题反馈 / 提 Issue"}</span>
          </button>

          <button
            type="button"
            className="nx-about-action-btn"
            onClick={handleReleasesClick}
            {...axProps(
              "nx-about-btn-releases",
              isEn ? "View GitHub Releases" : "查看 GitHub Releases"
            )}
          >
            <Tag size={14} strokeWidth={1.9} aria-hidden="true" focusable="false" />
            <span>{isEn ? "GitHub Releases" : "查看 GitHub Releases"}</span>
          </button>

          <button
            type="button"
            className="nx-about-action-btn"
            onClick={() => void handleCopyDiagnostics()}
            {...axProps(
              "nx-about-btn-copy-diagnostics",
              isEn ? "Copy diagnostics summary" : "复制诊断摘要"
            )}
          >
            {copied ? (
              <Check size={14} strokeWidth={2.2} aria-hidden="true" focusable="false" />
            ) : (
              <Copy size={14} strokeWidth={1.9} aria-hidden="true" focusable="false" />
            )}
            <span>
              {copied
                ? isEn
                  ? "Copied"
                  : "已复制摘要"
                : isEn
                  ? "Copy Diagnostics"
                  : "复制诊断摘要"}
            </span>
          </button>
        </footer>

        <p className="nx-about-footnote">
          {isEn
            ? "DestroyedTeam · Native Rust Daemon + macOS Liquid Glass Architecture"
            : "DestroyedTeam · 原生 Rust 守护进程 + macOS 液态玻璃双材质架构"}
        </p>
      </dialog>
    </div>
  );
};

export default AboutModal;
