import React from "react";
import {
  GitFork,
  Monitor,
  Moon,
  Plus,
  Search,
  Settings,
  Sun,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary, Locale } from "../lib/i18n";
import type { ThemePreference } from "../lib/useAppearance";
import type { SessionSummary } from "../lib/wireProtocol";

export interface SidebarNavProps {
  collapsed: boolean;
  dict: Dictionary;
  locale: Locale;
  themePreference: ThemePreference;
  transportMode: "live_uds" | "loopback_wire";
  sessions: SessionSummary[];
  activeSessionId: string;
  onSelectSession: (sessionId: string) => void;
  onCreateSession: () => void;
  onForkSession: (session: SessionSummary) => void;
  onOpenPalette: () => void;
  onOpenSettings: () => void;
  onToggleLocale: () => void;
  onSelectTheme: (mode: ThemePreference) => void;
}

const THEME_MODES: ReadonlyArray<ThemePreference> = ["auto", "dark", "light"];

export const SidebarNav: React.FC<SidebarNavProps> = ({
  collapsed,
  dict,
  locale,
  themePreference,
  transportMode,
  sessions,
  activeSessionId,
  onSelectSession,
  onCreateSession,
  onForkSession,
  onOpenPalette,
  onOpenSettings,
  onToggleLocale,
  onSelectTheme,
}) => {
  if (collapsed) {
    return null;
  }

  return (
    <aside
      className="nx-sidebar"
      {...axProps("nx-sidebar-region-main", dict.sidebar.regionAria)}
    >
      {/* Safe macOS traffic-light inset & drag strip */}
      <div className="nx-sidebar-drag-strip" data-tauri-drag-region />

      <div className="nx-sidebar-actions">
        <button
          type="button"
          className="nx-sidebar-new-btn"
          onClick={onCreateSession}
          {...axProps("nx-sidebar-btn-new-thread", dict.sidebar.newThreadAria)}
        >
          <Plus size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />
          <span>{dict.sidebar.newThread}</span>
        </button>

        <button
          type="button"
          className="nx-sidebar-search-btn"
          onClick={onOpenPalette}
          {...axProps("nx-sidebar-btn-search", dict.sidebar.searchButtonAria)}
        >
          <Search size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
          <span className="nx-sidebar-search-label">{dict.sidebar.searchButton}</span>
          <kbd className="nx-kbd">⌘K</kbd>
        </button>
      </div>

      <div className="nx-sidebar-section-heading">{dict.sidebar.threadsHeading}</div>

      <div className="nx-sidebar-scroll">
        {sessions.length === 0 ? (
          <div className="nx-sidebar-empty">
            <p className="nx-sidebar-empty-title">{dict.sidebar.emptyTitle}</p>
            <p className="nx-sidebar-empty-sub">{dict.sidebar.emptySubtitle}</p>
          </div>
        ) : (
          <ul
            role="list"
            className="nx-thread-list"
            {...axProps("nx-sidebar-list-threads", dict.sidebar.threadsTreeAria)}
          >
            {sessions.map((session) => {
              const selected = session.session_id === activeSessionId;
              const slug = session.session_id.toLowerCase().replace(/[^a-z0-9-]/g, "-");
              const statusClass =
                session.status === "running"
                  ? "is-running"
                  : session.status === "interrupted_awaiting_approval"
                    ? "is-waiting"
                    : "is-idle";
              const statusLabel =
                session.status === "running"
                  ? dict.sidebar.statusRunning
                  : session.status === "interrupted_awaiting_approval"
                    ? dict.sidebar.statusWaiting
                    : dict.sidebar.statusIdle;

              return (
                <li
                  key={session.session_id}
                  role="listitem"
                  className={`nx-thread-row ${selected ? "is-selected" : ""}`}
                  {...axProps(`nx-sidebar-item-${slug}`, `${session.title} (${statusLabel})`)}
                >
                  <button
                    type="button"
                    className="nx-thread-select-btn"
                    aria-current={selected ? "page" : undefined}
                    onClick={() => onSelectSession(session.session_id)}
                    {...axProps(
                      `nx-sidebar-btn-thread-${slug}`,
                      `${session.title} · ${statusLabel}`
                    )}
                  >
                    <span className={`nx-status-dot ${statusClass}`} aria-hidden="true" />
                    <span className="nx-thread-title">{session.title}</span>
                  </button>

                  <button
                    type="button"
                    className="nx-thread-fork-btn"
                    title={dict.sidebar.forkThreadAria}
                    onClick={(e) => {
                      e.stopPropagation();
                      onForkSession(session);
                    }}
                    {...axProps(
                      `nx-sidebar-btn-fork-${slug}`,
                      `${dict.sidebar.forkThreadAria}: ${session.title}`
                    )}
                  >
                    <GitFork size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                  </button>
                </li>
              );
            })}
          </ul>
        )}
      </div>

      <footer className="nx-sidebar-footer">
        <div className="nx-sidebar-footer-controls">
          <button
            type="button"
            className="nx-footer-pill-btn"
            onClick={onToggleLocale}
            title={dict.language.toggleAria}
            {...axProps("nx-sidebar-btn-locale", dict.language.toggleAria)}
          >
            <span>{locale === "zh-CN" ? "中 / EN" : "EN / 中"}</span>
          </button>

          <div
            role="tablist"
            className="nx-theme-segment"
            {...axProps("nx-sidebar-tablist-theme", dict.appearance.switchAria)}
          >
            {THEME_MODES.map((mode) => {
              const selected = themePreference === mode;
              const ariaLabel =
                mode === "auto"
                  ? dict.appearance.autoAria
                  : mode === "dark"
                    ? dict.appearance.darkAria
                    : dict.appearance.lightAria;
              const titleLabel =
                mode === "auto"
                  ? dict.appearance.auto
                  : mode === "dark"
                    ? dict.appearance.dark
                    : dict.appearance.light;
              return (
                <button
                  key={mode}
                  type="button"
                  role="tab"
                  aria-selected={selected}
                  tabIndex={selected ? 0 : -1}
                  title={titleLabel}
                  className={`nx-theme-seg-btn ${selected ? "is-selected" : ""}`}
                  onClick={() => onSelectTheme(mode)}
                  {...axProps(`nx-sidebar-tab-theme-${mode}`, ariaLabel)}
                >
                  {mode === "auto" && (
                    <Monitor size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                  )}
                  {mode === "dark" && (
                    <Moon size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                  )}
                  {mode === "light" && (
                    <Sun size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                  )}
                </button>
              );
            })}
          </div>
        </div>

        <div className="nx-sidebar-footer-bottom">
          <button
            type="button"
            className="nx-sidebar-settings-btn"
            onClick={onOpenSettings}
            {...axProps("nx-sidebar-btn-settings", dict.sidebar.settingsAria)}
          >
            <Settings size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.sidebar.settings}</span>
            <kbd className="nx-kbd">⌘,</kbd>
          </button>

          <span
            className="nx-conn-indicator"
            title={
              transportMode === "live_uds"
                ? dict.sidebar.connectedLive
                : dict.sidebar.connectedLoopback
            }
          >
            <span
              className={`nx-conn-dot ${transportMode === "live_uds" ? "is-live" : "is-loopback"}`}
              aria-hidden="true"
            />
            <span className="nx-conn-label">
              {transportMode === "live_uds"
                ? dict.sidebar.connectedLive
                : dict.sidebar.connectedLoopback}
            </span>
          </span>
        </div>
      </footer>
    </aside>
  );
};
