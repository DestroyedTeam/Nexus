import React, { useEffect, useMemo, useState } from "react";
import { AlertTriangle, Loader2, RefreshCw, Settings, X } from "lucide-react";
import { axProps } from "../lib/axContract";

export interface RestartRequiredBannerProps {
  pendingKeys: string[];
  restarting?: boolean;
  locale?: "zh-CN" | "en-US";
  onRestartNow?: () => void;
  onDismiss?: () => void;
  onOpenSettings?: () => void;
}

export const RestartRequiredBanner: React.FC<RestartRequiredBannerProps> = ({
  pendingKeys,
  restarting = false,
  locale = "zh-CN",
  onRestartNow,
  onDismiss,
  onOpenSettings,
}) => {
  const isEn = locale === "en-US";
  const uniqueKeys = useMemo(
    () => Array.from(new Set(pendingKeys.map((k) => k.trim()).filter(Boolean))),
    [pendingKeys]
  );
  const fingerprint = uniqueKeys.join("|");
  const [dismissedFingerprint, setDismissedFingerprint] = useState<string | null>(null);

  useEffect(() => {
    if (!fingerprint) {
      setDismissedFingerprint(null);
    }
  }, [fingerprint]);

  if (uniqueKeys.length === 0 || dismissedFingerprint === fingerprint) {
    return null;
  }

  const handleDismiss = () => {
    setDismissedFingerprint(fingerprint);
    onDismiss?.();
  };

  return (
    <div
      className="nx-restart-banner"
      role="status"
      aria-live="polite"
      data-pending-restart-count={uniqueKeys.length}
      {...axProps(
        "nx-restart-required-banner",
        isEn ? "Daemon restart required to apply cold-start settings" : "需重启守护进程以应用冷启动配置"
      )}
    >
      <div className="nx-restart-banner-main">
        <span className="nx-restart-banner-icon" aria-hidden="true">
          <AlertTriangle size={15} strokeWidth={2} />
        </span>

        <div className="nx-restart-banner-copy">
          <div className="nx-restart-banner-headline">
            <strong>
              {isEn
                ? `${uniqueKeys.length} setting${uniqueKeys.length > 1 ? "s" : ""} require a daemon restart`
                : `有 ${uniqueKeys.length} 项冷启动配置已保存，重启守护进程后生效`}
            </strong>
            <span className="nx-apply-badge is-restart-required" data-apply-mode="restart_required">
              {isEn ? "Restart Required" : "需重启生效"}
            </span>
          </div>

          <div className="nx-restart-banner-keys" aria-label={isEn ? "Changed keys" : "待生效配置键"}>
            {uniqueKeys.slice(0, 6).map((key) => (
              <code key={key} className="nx-restart-key-chip">
                {key}
              </code>
            ))}
            {uniqueKeys.length > 6 && (
              <span className="nx-restart-key-more">+{uniqueKeys.length - 6}</span>
            )}
          </div>
        </div>
      </div>

      <div className="nx-restart-banner-actions">
        {onRestartNow && (
          <button
            type="button"
            className="nx-restart-btn-primary"
            disabled={restarting}
            onClick={onRestartNow}
            {...axProps(
              "nx-restart-banner-btn-restart",
              isEn ? "Restart Daemon Now" : "立即重启守护进程"
            )}
          >
            {restarting ? (
              <Loader2 size={12} strokeWidth={2.1} className="nx-spin" aria-hidden="true" />
            ) : (
              <RefreshCw size={12} strokeWidth={2.1} aria-hidden="true" />
            )}
            <span>
              {restarting
                ? isEn
                  ? "Restarting…"
                  : "正在重启…"
                : isEn
                  ? "Restart Daemon"
                  : "立即重启守护进程"}
            </span>
          </button>
        )}

        {onOpenSettings && (
          <button
            type="button"
            className="nx-restart-btn-secondary"
            disabled={restarting}
            onClick={onOpenSettings}
            {...axProps(
              "nx-restart-banner-btn-settings",
              isEn ? "Open Settings" : "打开设置查看"
            )}
          >
            <Settings size={12} strokeWidth={1.9} aria-hidden="true" />
            <span>{isEn ? "Inspect in Settings" : "打开设置查看"}</span>
          </button>
        )}

        <button
          type="button"
          className="nx-restart-btn-dismiss"
          disabled={restarting}
          onClick={handleDismiss}
          {...axProps("nx-restart-banner-btn-later", isEn ? "Later" : "稍后")}
        >
          <span>{isEn ? "Later" : "稍后"}</span>
          <X size={12} strokeWidth={2} aria-hidden="true" />
        </button>
      </div>
    </div>
  );
};
