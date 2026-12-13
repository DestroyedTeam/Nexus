import React, { useEffect, useState } from "react";
import {
  ArrowLeft,
  ArrowRight,
  ExternalLink,
  Monitor,
  RotateCw,
  Smartphone,
  Tablet,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import type { ArtifactRecord } from "../lib/wireProtocol";

export type PreviewViewport = "desktop" | "tablet" | "mobile";

export interface BuiltinPreviewPanelProps {
  dict: Dictionary;
  initialUrl?: string;
  previewArtifact?: ArtifactRecord | null;
  requestedUrl?: { url: string; nonce: number } | null;
  onClearPreviewArtifact?: () => void;
}

const DEFAULT_PREVIEW_URL = "http://localhost:5173";

export const BuiltinPreviewPanel: React.FC<BuiltinPreviewPanelProps> = ({
  dict,
  initialUrl = DEFAULT_PREVIEW_URL,
  previewArtifact = null,
  requestedUrl = null,
  onClearPreviewArtifact,
}) => {
  const [history, setHistory] = useState<string[]>([requestedUrl?.url ?? initialUrl]);
  const [historyIdx, setHistoryIdx] = useState<number>(0);
  const [urlInput, setUrlInput] = useState<string>(requestedUrl?.url ?? initialUrl);
  const [viewport, setViewport] = useState<PreviewViewport>("desktop");
  const [reloadNonce, setReloadNonce] = useState<number>(0);
  const [liveLoaded, setLiveLoaded] = useState<boolean>(Boolean(requestedUrl?.url));

  useEffect(() => {
    if (!requestedUrl?.url) return;
    const nextUrl = requestedUrl.url.trim();
    if (!nextUrl) return;
    setHistory((prev) => [...prev, nextUrl]);
    setHistoryIdx((prev) => prev + 1);
    setUrlInput(nextUrl);
    setLiveLoaded(true);
  }, [requestedUrl]);

  const currentUrl = history[historyIdx] ?? DEFAULT_PREVIEW_URL;
  const canBack = historyIdx > 0;
  const canForward = historyIdx < history.length - 1;

  const navigateTo = (raw: string) => {
    const trimmed = raw.trim();
    if (!trimmed) return;
    const normalized =
      trimmed.startsWith("http://") || trimmed.startsWith("https://")
        ? trimmed
        : `http://${trimmed}`;
    const nextHistory = [...history.slice(0, historyIdx + 1), normalized];
    setHistory(nextHistory);
    setHistoryIdx(nextHistory.length - 1);
    setUrlInput(normalized);
    setLiveLoaded(true);
    onClearPreviewArtifact?.();
  };

  const handleBack = () => {
    if (!canBack) return;
    const next = historyIdx - 1;
    setHistoryIdx(next);
    setUrlInput(history[next]);
    onClearPreviewArtifact?.();
  };

  const handleForward = () => {
    if (!canForward) return;
    const next = historyIdx + 1;
    setHistoryIdx(next);
    setUrlInput(history[next]);
    onClearPreviewArtifact?.();
  };

  const handleOpenExternal = () => {
    if (typeof window !== "undefined") {
      window.open(currentUrl, "_blank", "noopener,noreferrer");
    }
  };

  const frameStyle: React.CSSProperties =
    viewport === "mobile"
      ? { width: "390px" }
      : viewport === "tablet"
        ? { width: "768px" }
        : { width: "100%" };

  return (
    <div
      className="nx-preview-panel"
      {...axProps("nx-inspector-preview-pane", dict.inspector.tabPreview)}
    >
      <div className="nx-preview-chrome">
        <div className="nx-preview-nav-btns">
          <button
            type="button"
            disabled={!canBack}
            className="nx-preview-icon-btn"
            onClick={handleBack}
            {...axProps("nx-preview-btn-back", dict.inspector.previewBackAria)}
          >
            <ArrowLeft size={13} strokeWidth={1.8} aria-hidden="true" />
          </button>
          <button
            type="button"
            disabled={!canForward}
            className="nx-preview-icon-btn"
            onClick={handleForward}
            {...axProps("nx-preview-btn-forward", dict.inspector.previewForwardAria)}
          >
            <ArrowRight size={13} strokeWidth={1.8} aria-hidden="true" />
          </button>
          <button
            type="button"
            className="nx-preview-icon-btn"
            onClick={() => setReloadNonce((n) => n + 1)}
            {...axProps("nx-preview-btn-reload", dict.inspector.previewReloadAria)}
          >
            <RotateCw size={13} strokeWidth={1.8} aria-hidden="true" />
          </button>
        </div>

        <form
          className="nx-preview-url-form"
          onSubmit={(e) => {
            e.preventDefault();
            navigateTo(urlInput);
          }}
        >
          <input
            type="text"
            value={previewArtifact ? `artifact://${previewArtifact.title}` : urlInput}
            placeholder={dict.inspector.previewUrlPlaceholder}
            className="nx-preview-url-input"
            onChange={(e) => {
              if (previewArtifact) onClearPreviewArtifact?.();
              setUrlInput(e.target.value);
            }}
            {...axProps("nx-preview-input-url", dict.inspector.previewUrlAria)}
          />
          <button type="submit" className="nx-mini-btn">
            {dict.inspector.previewGoBtn}
          </button>
        </form>

        <button
          type="button"
          className="nx-preview-icon-btn"
          title={dict.inspector.previewExternalAria}
          onClick={handleOpenExternal}
          {...axProps("nx-preview-btn-external", dict.inspector.previewExternalAria)}
        >
          <ExternalLink size={13} strokeWidth={1.8} aria-hidden="true" />
        </button>
      </div>

      {/* Viewport Preset Bar (Desktop / Tablet 768px / Mobile 390px) */}
      <div className="nx-preview-viewport-bar">
        <div
          className="nx-viewport-segment"
          role="group"
          aria-label={dict.inspector.previewViewportDesktop === "Desktop" ? "Viewport presets" : "视口尺寸预设"}
        >
          <button
            type="button"
            aria-pressed={viewport === "desktop"}
            className={`nx-viewport-btn ${viewport === "desktop" ? "is-selected" : ""}`}
            onClick={() => setViewport("desktop")}
            {...axProps("nx-preview-vp-desktop", dict.inspector.previewViewportDesktop)}
          >
            <Monitor size={12} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.inspector.previewViewportDesktop}</span>
          </button>

          <button
            type="button"
            aria-pressed={viewport === "tablet"}
            className={`nx-viewport-btn ${viewport === "tablet" ? "is-selected" : ""}`}
            onClick={() => setViewport("tablet")}
            {...axProps("nx-preview-vp-tablet", dict.inspector.previewViewportTablet)}
          >
            <Tablet size={12} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.inspector.previewViewportTablet}</span>
          </button>

          <button
            type="button"
            aria-pressed={viewport === "mobile"}
            className={`nx-viewport-btn ${viewport === "mobile" ? "is-selected" : ""}`}
            onClick={() => setViewport("mobile")}
            {...axProps("nx-preview-vp-mobile", dict.inspector.previewViewportMobile)}
          >
            <Smartphone size={12} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.inspector.previewViewportMobile}</span>
          </button>
        </div>

        <div className="nx-preview-quick-urls">
          {previewArtifact ? (
            <span className="nx-rwi-pill is-ok">{dict.inspector.previewArtifactBadge}</span>
          ) : (
            <>
              <button
                type="button"
                className="nx-quick-url-chip"
                onClick={() => navigateTo("http://localhost:5173")}
              >
                :5173
              </button>
              <button
                type="button"
                className="nx-quick-url-chip"
                onClick={() => navigateTo("http://localhost:3000")}
              >
                :3000
              </button>
            </>
          )}
        </div>
      </div>

      {/* Sandboxed Live Preview Frame */}
      <div className={`nx-preview-stage is-${viewport}`}>
        <div className="nx-preview-frame-shell" style={frameStyle} data-viewport={viewport}>
          {previewArtifact ? (
            <iframe
              key={`art-${previewArtifact.artifact_id}-${reloadNonce}`}
              title={previewArtifact.title}
              sandbox="allow-scripts"
              srcDoc={previewArtifact.content}
              className="nx-preview-iframe"
            />
          ) : liveLoaded ? (
            <iframe
              key={`url-${currentUrl}-${reloadNonce}`}
              title={`Builtin Preview: ${currentUrl}`}
              sandbox="allow-scripts allow-forms allow-same-origin"
              src={currentUrl}
              className="nx-preview-iframe"
            />
          ) : (
            <div className="nx-preview-standby">
              <div className="nx-preview-standby-icon" aria-hidden="true">
                <Monitor size={20} strokeWidth={1.5} />
              </div>
              <p className="nx-preview-standby-title">
                {dict.inspector.previewViewportDesktop === "Desktop"
                  ? "Built-in Live Preview Sandbox Ready"
                  : "内置实时预览沙箱就绪"}
              </p>
              <p className="nx-preview-standby-sub">
                {dict.inspector.previewViewportDesktop === "Desktop"
                  ? "Enter a local dev server URL (such as localhost:5173 or :3000) and click Go, or open an HTML sandbox from the Artifacts tab."
                  : "输入本地开发服务地址（如 localhost:5173 / :3000）点击前往，或从「制品」面板打开 HTML 实时沙箱。"}
              </p>
              <div className="nx-preview-standby-actions">
                <button
                  type="button"
                  className="nx-mini-btn"
                  onClick={() => navigateTo("http://localhost:5173")}
                >
                  {dict.inspector.previewViewportDesktop === "Desktop" ? "Connect :5173" : "连接 :5173"}
                </button>
                <button
                  type="button"
                  className="nx-mini-btn"
                  onClick={() => navigateTo("http://localhost:3000")}
                >
                  {dict.inspector.previewViewportDesktop === "Desktop" ? "Connect :3000" : "连接 :3000"}
                </button>
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
