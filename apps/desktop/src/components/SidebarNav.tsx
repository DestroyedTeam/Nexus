import React, { useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import {
  Archive,
  ArchiveRestore,
  BarChart3,
  Blocks,
  Bot,
  CalendarClock,
  Check,
  ChevronDown,
  ChevronRight,
  CircleDot,
  Copy,
  Database,
  FolderGit2,
  FolderInput,
  FolderMinus,
  FolderPlus,
  GitBranch,
  GitFork,
  GitPullRequest,
  Info,
  Languages,
  MessageSquareWarning,
  Monitor,
  Moon,
  MoreHorizontal,
  PanelLeftClose,
  Pencil,
  Pin,
  PinOff,
  Search,
  Settings,
  SquarePen,
  Sun,
  Terminal,
  Trash2,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import { nexusBridge } from "../lib/tauriBridge";
import { formatFullDateTime, formatSessionRelativeTime } from "../lib/timeFormat";
import type { Dictionary, Locale } from "../lib/i18n";
import type { ThemePreference } from "../lib/useAppearance";
import type {
  ProjectRecord,
  SectionRecord,
  SessionOrganizationMeta,
  SessionSearchHit,
  SessionSummary,
} from "../lib/wireProtocol";

export interface SidebarNavProps {
  collapsed: boolean;
  widthPx: number;
  dict: Dictionary;
  locale: Locale;
  themePreference: ThemePreference;
  transportMode: "live_uds" | "loopback_wire" | "offline";
  connectionStatus?: "connected" | "reconnecting" | "disconnected";
  unreadSessionIds?: Record<string, number>;
  projects: ProjectRecord[];
  sections: SectionRecord[];
  sessions: SessionSummary[];
  sessionMetaById: Record<string, SessionOrganizationMeta>;
  activeSessionId: string;
  searchInputRef: React.RefObject<HTMLInputElement | null>;
  archivedSessionIds?: string[];
  onToggleSidebar: () => void;
  onSelectSession: (sessionId: string, targetLedgerSeq?: number) => void;
  onCreateSession: (projectId?: string) => void;
  onForkSession: (session: SessionSummary) => void;
  onTogglePinSession: (sessionId: string, pinned: boolean) => void;
  onMoveSessionToSection: (sessionId: string, sectionId: string | null) => void;
  onCreateSection: (projectId: string, name: string) => Promise<void>;
  onToggleSectionCollapse: (section: SectionRecord) => void;
  onOpenMarketplace: () => void;
  onOpenRag: () => void;
  onOpenSettings: () => void;
  onToggleLocale: () => void;
  onSelectTheme: (mode: ThemePreference) => void;
  onRenameSession?: (sessionId: string, nextTitle: string) => Promise<void> | void;
  onForkSessionToTarget?: (
    session: SessionSummary,
    targetProjectId: string,
    targetSectionId: string | null
  ) => Promise<void> | void;
  onMoveSessionToProject?: (
    sessionId: string,
    projectId: string,
    sectionId: string | null
  ) => Promise<void> | void;
  onCopyCliRelay?: (sessionId: string) => void;
  onCopySessionId?: (sessionId: string) => void;
  onOpenScheduledTasksView?: () => void;
  onOpenProjectWizard?: () => void;
  activeMainView?: "chat" | "prs" | "issues" | "usage";
  onOpenPrConsole?: () => void;
  onOpenIssueConsole?: () => void;
  onOpenUsageLeaderboard?: () => void;
  onArchiveSession?: (sessionId: string, archived: boolean) => Promise<void> | void;
  onDeleteSession?: (sessionId: string) => Promise<void> | void;
  onOpenFeedback?: () => void;
  onOpenAbout?: () => void;
}

const THEME_MODES: ReadonlyArray<ThemePreference> = ["auto", "dark", "light"];
const CONTEXT_MENU_WIDTH = 256;
const CONTEXT_MENU_ESTIMATED_HEIGHT = 400;

export function isHomeDirProject(project: Pick<ProjectRecord, "name" | "root_path">): boolean {
  const normalizedRoot = (project.root_path ?? "").trim().replace(/[\\/]+$/, "");
  if (!normalizedRoot) return false;
  if (normalizedRoot === "~") return true;
  const homeMatch = /^(?:\/Users\/([^/]+)|\/home\/([^/]+)|[A-Za-z]:\\Users\\([^\\]+))$/i.exec(
    normalizedRoot
  );
  if (!homeMatch) return false;
  const homeBasename = (homeMatch[1] ?? homeMatch[2] ?? homeMatch[3] ?? "").trim();
  if (!homeBasename) return false;
  const nameTrimmed = (project.name ?? "").trim();
  return !nameTrimmed || nameTrimmed.toLowerCase() === homeBasename.toLowerCase();
}

export function formatProjectDisplayName(
  project: Pick<ProjectRecord, "name" | "root_path">,
  locale: Locale
): string {
  if (isHomeDirProject(project)) {
    return locale === "en-US" ? "Default Workspace" : "默认工作区";
  }
  return project.name;
}

export const SidebarNav: React.FC<SidebarNavProps> = ({
  collapsed,
  widthPx,
  dict,
  locale,
  themePreference,
  transportMode,
  connectionStatus = "connected",
  unreadSessionIds,
  projects,
  sections,
  sessions,
  sessionMetaById,
  activeSessionId,
  searchInputRef,
  archivedSessionIds,
  onToggleSidebar,
  onSelectSession,
  onCreateSession,
  onForkSession,
  onTogglePinSession,
  onMoveSessionToSection,
  onCreateSection,
  onToggleSectionCollapse,
  onOpenMarketplace,
  onOpenRag,
  onOpenSettings,
  onToggleLocale,
  onSelectTheme,
  onRenameSession,
  onForkSessionToTarget,
  onMoveSessionToProject,
  onCopyCliRelay,
  onCopySessionId,
  onOpenScheduledTasksView,
  onOpenProjectWizard,
  activeMainView = "chat",
  onOpenPrConsole,
  onOpenIssueConsole,
  onOpenUsageLeaderboard,
  onArchiveSession,
  onDeleteSession,
  onOpenFeedback,
  onOpenAbout,
}) => {
  const [searchQuery, setSearchQuery] = useState("");
  const [ftsHits, setFtsHits] = useState<SessionSearchHit[]>([]);
  const [ftsSearching, setFtsSearching] = useState(false);

  // Cross-session FTS5 full-text search via `rpc_search_sessions`
  useEffect(() => {
    const trimmed = searchQuery.trim();
    if (trimmed.length < 2) {
      setFtsHits([]);
      setFtsSearching(false);
      return;
    }
    let cancelled = false;
    setFtsSearching(true);
    const timer = window.setTimeout(() => {
      void nexusBridge
        .searchSessions(trimmed, 20)
        .then((resp) => {
          if (cancelled) return;
          setFtsHits(resp.kind === "session_search_results" ? resp.hits : []);
        })
        .catch(() => {
          if (!cancelled) setFtsHits([]);
        })
        .finally(() => {
          if (!cancelled) setFtsSearching(false);
        });
    }, 180);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [searchQuery]);
  const [copiedSessionIdToast, setCopiedSessionIdToast] = useState<string | null>(null);
  const [collapsedProjects, setCollapsedProjects] = useState<Record<string, boolean>>({});
  const [addingSectionForProject, setAddingSectionForProject] = useState<string | null>(null);
  const [newSectionName, setNewSectionName] = useState("");

  // Unified right-click + `...` context menu state
  const [openMenuSessionId, setOpenMenuSessionId] = useState<string | null>(null);
  const [menuPosition, setMenuPosition] = useState({ top: 0, left: 0 });
  const [expandedSubmenu, setExpandedSubmenu] = useState<"fork" | "move" | null>(null);
  const [renameId, setRenameId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);

  // Collapsible archived section + resilient local state when parent hasn't wired controlled archive/delete/rename yet
  const [archivedExpanded, setArchivedExpanded] = useState(false);
  const [localArchivedMap, setLocalArchivedMap] = useState<Record<string, boolean>>({});
  const [localDeletedMap, setLocalDeletedMap] = useState<Record<string, boolean>>({});
  const [localTitleMap, setLocalTitleMap] = useState<Record<string, string>>({});
  const [relativeNowMs, setRelativeNowMs] = useState<number>(() => Date.now());

  useEffect(() => {
    const timer = window.setInterval(() => {
      setRelativeNowMs(Date.now());
    }, 60_000);
    return () => window.clearInterval(timer);
  }, []);

  const closeMenu = () => {
    setOpenMenuSessionId(null);
    setExpandedSubmenu(null);
    setRenameId(null);
    setConfirmDeleteId(null);
  };

  useEffect(() => {
    if (!openMenuSessionId) return;
    const outside = (event: PointerEvent) => {
      if (
        event.target instanceof Element &&
        !event.target.closest(".nx-thread-context-menu, .nx-thread-menu-trigger")
      ) {
        closeMenu();
      }
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        closeMenu();
      }
    };
    document.addEventListener("pointerdown", outside);
    document.addEventListener("keydown", escape, true);
    return () => {
      document.removeEventListener("pointerdown", outside);
      document.removeEventListener("keydown", escape, true);
    };
  }, [openMenuSessionId]);

  const openContextMenuAt = (sessionId: string, clientX: number, clientY: number) => {
    const vw = typeof window !== "undefined" ? window.innerWidth : 1280;
    const vh = typeof window !== "undefined" ? window.innerHeight : 800;
    const clampedLeft = Math.max(8, Math.min(clientX, vw - CONTEXT_MENU_WIDTH - 10));
    const clampedTop = Math.max(8, Math.min(clientY, vh - CONTEXT_MENU_ESTIMATED_HEIGHT - 10));
    setMenuPosition({ top: clampedTop, left: clampedLeft });
    setOpenMenuSessionId(sessionId);
    setExpandedSubmenu(null);
    setRenameId(null);
    setConfirmDeleteId(null);
  };

  const query = searchQuery.trim().toLowerCase();

  // Apply local fallback deletion & rename overrides smoothly
  const effectiveSessions = useMemo<SessionSummary[]>(() => {
    return sessions
      .filter((s) => !localDeletedMap[s.session_id])
      .map((s) =>
        localTitleMap[s.session_id] ? { ...s, title: localTitleMap[s.session_id] } : s
      );
  }, [sessions, localDeletedMap, localTitleMap]);

  const archivedIdSet = useMemo(() => {
    const set = new Set<string>(archivedSessionIds ?? []);
    for (const [id, isArch] of Object.entries(localArchivedMap)) {
      if (isArch) set.add(id);
      else if (archivedSessionIds === undefined) set.delete(id);
    }
    return set;
  }, [archivedSessionIds, localArchivedMap]);

  const activeSessions = useMemo(
    () => effectiveSessions.filter((s) => !archivedIdSet.has(s.session_id)),
    [effectiveSessions, archivedIdSet]
  );

  const archivedSessions = useMemo(
    () =>
      effectiveSessions.filter(
        (s) =>
          archivedIdSet.has(s.session_id) &&
          (!query || s.title.toLowerCase().includes(query))
      ),
    [effectiveSessions, archivedIdSet, query]
  );

  // Build effective projects list (fallback to synthetic project from sessions if none registered yet)
  const effectiveProjects = useMemo<ProjectRecord[]>(() => {
    if (projects.length > 0) return projects;
    const seen = new Map<string, ProjectRecord>();
    for (const s of effectiveSessions) {
      if (!seen.has(s.project_id)) {
        seen.set(s.project_id, {
          project_id: s.project_id,
          name: "nexus",
          root_path: s.worktree_path ?? "/workspace/nexus",
          git_branch: s.branch ?? "main",
          updated_at_ms: s.updated_at_ms,
        });
      }
    }
    if (seen.size === 0) {
      return [
        {
          project_id: "prj_01JNXS0000COREHARNESS00001",
          name: "nexus",
          root_path: "/workspace/nexus",
          git_branch: "main",
          updated_at_ms: 0,
        },
      ];
    }
    return Array.from(seen.values());
  }, [projects, effectiveSessions]);

  // Index child forks by parent_session_id (among active sessions)
  const childrenByParent = useMemo(() => {
    const map: Record<string, SessionSummary[]> = {};
    const validIds = new Set(activeSessions.map((s) => s.session_id));
    for (const s of activeSessions) {
      const parentId = sessionMetaById[s.session_id]?.parent_session_id;
      if (parentId && validIds.has(parentId) && parentId !== s.session_id) {
        if (!map[parentId]) map[parentId] = [];
        map[parentId].push(s);
      }
    }
    return map;
  }, [activeSessions, sessionMetaById]);

  const isForkChild = (sessionId: string): boolean => {
    const parentId = sessionMetaById[sessionId]?.parent_session_id;
    return Boolean(parentId && activeSessions.some((s) => s.session_id === parentId));
  };

  const sessionMatchesQuery = (
    s: SessionSummary,
    project: ProjectRecord,
    sectionName?: string
  ): boolean => {
    if (!query) return true;
    if (s.title.toLowerCase().includes(query)) return true;
    if (project.name.toLowerCase().includes(query)) return true;
    if (formatProjectDisplayName(project, locale).toLowerCase().includes(query)) return true;
    if (project.git_branch?.toLowerCase().includes(query)) return true;
    if (sectionName && sectionName.toLowerCase().includes(query)) return true;
    const kids = childrenByParent[s.session_id] ?? [];
    return kids.some((k) => k.title.toLowerCase().includes(query));
  };

  const handleSubmitNewSection = async (projectId: string) => {
    const trimmed = newSectionName.trim();
    if (!trimmed) {
      setAddingSectionForProject(null);
      return;
    }
    await onCreateSection(projectId, trimmed);
    setNewSectionName("");
    setAddingSectionForProject(null);
  };

  const handleCommitRename = async (sessionId: string) => {
    const title = renameDraft.trim();
    if (!title) return;
    if (onRenameSession) {
      await onRenameSession(sessionId, title);
    } else {
      setLocalTitleMap((prev) => ({ ...prev, [sessionId]: title }));
      await nexusBridge.renameSession(sessionId, title).catch(() => {});
    }
    closeMenu();
  };

  const handleCopyCliRelay = (sessionId: string) => {
    if (onCopyCliRelay) {
      onCopyCliRelay(sessionId);
    } else if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(`nexus attach ${sessionId}`).catch(() => {});
    }
    closeMenu();
  };

  const handleCopySessionId = (sessionId: string) => {
    if (onCopySessionId) {
      onCopySessionId(sessionId);
    } else {
      if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
        void navigator.clipboard.writeText(sessionId).catch(() => {});
      }
      setCopiedSessionIdToast(sessionId);
      window.setTimeout(() => {
        setCopiedSessionIdToast((curr) => (curr === sessionId ? null : curr));
      }, 1500);
    }
    closeMenu();
  };

  const handleToggleArchive = (sessionId: string, nextArchived: boolean) => {
    if (archivedSessionIds === undefined) {
      setLocalArchivedMap((prev) => ({ ...prev, [sessionId]: nextArchived }));
    }
    if (onArchiveSession) {
      void onArchiveSession(sessionId, nextArchived);
    }
    closeMenu();
  };

  const handleConfirmDelete = (sessionId: string) => {
    if (onDeleteSession) {
      void onDeleteSession(sessionId);
    } else {
      setLocalDeletedMap((prev) => ({ ...prev, [sessionId]: true }));
    }
    closeMenu();
  };

  const handleMoveToTarget = (
    session: SessionSummary,
    targetProjectId: string,
    targetSectionId: string | null
  ) => {
    if (onMoveSessionToProject) {
      void onMoveSessionToProject(session.session_id, targetProjectId, targetSectionId);
    } else {
      onMoveSessionToSection(session.session_id, targetSectionId);
    }
    closeMenu();
  };

  const handleForkToTarget = (
    session: SessionSummary,
    targetProjectId: string,
    targetSectionId: string | null
  ) => {
    if (onForkSessionToTarget) {
      void onForkSessionToTarget(session, targetProjectId, targetSectionId);
    } else {
      onForkSession(session);
    }
    closeMenu();
  };

  if (collapsed) {
    return null;
  }

  const menuSession = openMenuSessionId
    ? effectiveSessions.find((s) => s.session_id === openMenuSessionId) ?? null
    : null;
  const menuMeta = menuSession ? sessionMetaById[menuSession.session_id] : undefined;
  const menuPinned = Boolean(menuMeta?.pinned);
  const menuArchived = menuSession ? archivedIdSet.has(menuSession.session_id) : false;

  const renderSessionRow = (
    session: SessionSummary,
    depth: number,
    isArchivedRow = false
  ) => {
    const selected = session.session_id === activeSessionId;
    const slug = session.session_id.toLowerCase().replace(/[^a-z0-9-]/g, "-");
    const meta = sessionMetaById[session.session_id];
    const pinned = Boolean(meta?.pinned);
    const activeSubagents = meta?.active_subagents ?? [];
    const childForks = isArchivedRow ? [] : (childrenByParent[session.session_id] ?? []);
    const menuOpen = openMenuSessionId === session.session_id;
    const hasValidTime =
      typeof session.updated_at_ms === "number" &&
      Number.isFinite(session.updated_at_ms) &&
      session.updated_at_ms > 0;
    const relativeTimeLabel = hasValidTime
      ? formatSessionRelativeTime(session.updated_at_ms, locale, relativeNowMs)
      : "";
    const fullTimeTitle = hasValidTime ? formatFullDateTime(session.updated_at_ms) : "";
    const isoDateTime = hasValidTime ? new Date(session.updated_at_ms).toISOString() : undefined;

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
        className={`nx-tree-node ${depth > 0 ? "is-fork-child" : ""} ${
          isArchivedRow ? "is-archived" : ""
        }`}
        {...axProps(`nx-sidebar-item-${slug}`, `${session.title} (${statusLabel})`)}
      >
        <div
          className={`nx-thread-row ${selected ? "is-selected" : ""} ${
            menuOpen ? "is-menu-open" : ""
          }`}
          onContextMenu={(e) => {
            e.preventDefault();
            e.stopPropagation();
            openContextMenuAt(session.session_id, e.clientX, e.clientY);
          }}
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
            {isArchivedRow ? (
              <Archive
                size={11}
                strokeWidth={1.8}
                className="nx-fork-glyph"
                aria-hidden="true"
                focusable="false"
              />
            ) : depth > 0 ? (
              <GitFork
                size={11}
                strokeWidth={1.8}
                className="nx-fork-glyph"
                aria-hidden="true"
                focusable="false"
              />
            ) : (
              <span className={`nx-status-dot ${statusClass}`} aria-hidden="true" />
            )}
            <span className="nx-thread-title">{session.title}</span>
            {(unreadSessionIds?.[session.session_id] ?? 0) > 0 && !selected && (
              <span
                className="nx-unread-badge"
                aria-label={
                  locale === "en-US"
                    ? `${unreadSessionIds![session.session_id]} unread updates`
                    : `${unreadSessionIds![session.session_id]} 条未读更新`
                }
              >
                {unreadSessionIds![session.session_id] > 9 ? "9+" : unreadSessionIds![session.session_id]}
              </span>
            )}
            {pinned && !isArchivedRow && (
              <Pin
                size={10}
                strokeWidth={2}
                className="nx-pin-glyph"
                aria-hidden="true"
                focusable="false"
              />
            )}
            {activeSubagents.length > 0 && !isArchivedRow && (
              <span className="nx-subagent-pill">
                <Bot size={10} strokeWidth={1.8} aria-hidden="true" focusable="false" />
                <span>{dict.sidebar.subagentsBadge(activeSubagents.length)}</span>
              </span>
            )}
          </button>

          {relativeTimeLabel && (
            <time
              className="nx-session-time"
              dateTime={isoDateTime}
              title={fullTimeTitle}
            >
              {relativeTimeLabel}
            </time>
          )}

          <div className="nx-thread-hover-actions">
            {isArchivedRow ? (
              <button
                type="button"
                className="nx-thread-action-btn"
                title={dict.sidebar.restoreThreadAria}
                onClick={(e) => {
                  e.stopPropagation();
                  handleToggleArchive(session.session_id, false);
                }}
                {...axProps(
                  `nx-sidebar-btn-restore-${slug}`,
                  `${dict.sidebar.restoreThreadAria}: ${session.title}`
                )}
              >
                <ArchiveRestore size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              </button>
            ) : (
              <button
                type="button"
                className="nx-thread-action-btn"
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
                <GitFork size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              </button>
            )}

            <button
              type="button"
              className="nx-thread-action-btn nx-thread-menu-trigger"
              title={dict.sidebar.moreActionsAria}
              aria-expanded={menuOpen}
              onClick={(e) => {
                e.stopPropagation();
                if (menuOpen) {
                  closeMenu();
                } else {
                  const rect = e.currentTarget.getBoundingClientRect();
                  openContextMenuAt(session.session_id, rect.right + 6, rect.top);
                }
              }}
              {...axProps(
                `nx-sidebar-btn-menu-${slug}`,
                `${dict.sidebar.moreActionsAria}: ${session.title}`
              )}
            >
              <MoreHorizontal size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            </button>
          </div>
        </div>

        {/* Level 4: Nested Forked Child Sessions + Active Subagent Rows with branch connector hairline */}
        {(childForks.length > 0 || activeSubagents.length > 0) && !isArchivedRow && (
          <ul role="list" className="nx-tree-children">
            {activeSubagents.map((runId) => (
              <li key={runId} className="nx-subagent-tree-row">
                <Bot size={11} strokeWidth={1.75} aria-hidden="true" />
                <span className="nx-subagent-run-id">{runId}</span>
                <span className="nx-status-dot is-running" aria-hidden="true" />
              </li>
            ))}
            {childForks.map((child) => renderSessionRow(child, depth + 1))}
          </ul>
        )}
      </li>
    );
  };

  let totalVisibleSessions = 0;
  const knownProjectIds = new Set(effectiveProjects.map((p) => p.project_id));

  return (
    <aside
      className="nx-sidebar"
      style={{ width: `${widthPx}px`, minWidth: `${widthPx}px` }}
      {...axProps("nx-sidebar-region-main", dict.sidebar.regionAria)}
    >
      {/* Inline Traffic-Light Topbar (74px safe inset on macOS, zero wasted header band) */}
      <div className="nx-sidebar-topbar" data-tauri-drag-region>
        <div className="nx-traffic-light-spacer" data-tauri-drag-region />
        <div className="nx-sidebar-topbar-tools">
          <button
            type="button"
            className="nx-ghost-icon-btn"
            title={dict.sidebar.searchToggleAria}
            onClick={() => searchInputRef.current?.focus()}
            {...axProps("nx-sidebar-btn-focus-search", dict.sidebar.searchToggleAria)}
          >
            <Search size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
          </button>

          <button
            type="button"
            className="nx-ghost-icon-btn"
            title={dict.sidebar.newThread}
            onClick={() => onCreateSession(effectiveProjects[0]?.project_id)}
            {...axProps("nx-sidebar-btn-new-thread", dict.sidebar.newThreadAria)}
          >
            <SquarePen size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
          </button>

          {onOpenProjectWizard && (
            <button
              type="button"
              className="nx-ghost-icon-btn"
              title={dict.sidebar.addProjectBtn}
              onClick={onOpenProjectWizard}
              {...axProps("nx-sidebar-btn-new-project", dict.sidebar.addProjectBtn)}
            >
              <FolderPlus size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            </button>
          )}

          <button
            type="button"
            className="nx-ghost-icon-btn"
            title={dict.sidebar.collapseAria}
            onClick={onToggleSidebar}
            {...axProps("nx-sidebar-btn-collapse", dict.sidebar.collapseAria)}
          >
            <PanelLeftClose size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
          </button>
        </div>
      </div>

      {/* Real Inline Live Search Input */}
      <div className="nx-sidebar-search-wrap">
        <Search
          size={13}
          strokeWidth={1.75}
          className="nx-sidebar-search-icon"
          aria-hidden="true"
          focusable="false"
        />
        <input
          ref={searchInputRef}
          type="search"
          value={searchQuery}
          placeholder={dict.sidebar.searchPlaceholder}
          className="nx-sidebar-search-input"
          onChange={(e) => setSearchQuery(e.target.value)}
          {...axProps("nx-sidebar-input-search", dict.sidebar.searchInputAria)}
        />
        {searchQuery ? (
          <button
            type="button"
            className="nx-sidebar-search-clear"
            onClick={() => setSearchQuery("")}
            {...axProps("nx-sidebar-btn-clear-search", dict.sidebar.clearSearchAria)}
          >
            <X size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
          </button>
        ) : (
          <kbd className="nx-kbd">⌘K</kbd>
        )}
      </div>

      {/* Cross-Session FTS5 Full-Text Search Matches */}
      {searchQuery.trim().length >= 2 && (ftsHits.length > 0 || ftsSearching) && (
        <div
          className="nx-sidebar-fts-results"
          role="region"
          aria-label={locale === "en-US" ? "Full-text search matches" : "全文检索匹配"}
        >
          <div className="nx-sidebar-fts-header">
            <span>
              {locale === "en-US"
                ? `Message matches (${ftsHits.length})`
                : `消息全文匹配 (${ftsHits.length})`}
            </span>
          </div>
          {ftsHits.map((hit, idx) => (
            <button
              key={`fts-${hit.session_id}-${hit.ledger_seq}-${idx}`}
              type="button"
              className="nx-sidebar-fts-hit"
              onClick={() => {
                onSelectSession(hit.session_id, hit.ledger_seq);
              }}
              {...axProps(
                `nx-sidebar-fts-hit-${idx}`,
                `${hit.title || hit.session_id}: ${hit.snippet}`
              )}
            >
              <span className="nx-sidebar-fts-title">{hit.title || hit.session_id}</span>
              <span className="nx-sidebar-fts-snippet">{hit.snippet}</span>
            </button>
          ))}
        </div>
      )}

      {/* 4-Level Hierarchical Tree: Projects -> Sections -> Sessions -> Forks / Subagents */}
      <div
        className="nx-sidebar-scroll"
        {...axProps("nx-sidebar-list-threads", dict.sidebar.threadsTreeAria)}
      >
        {effectiveProjects.map((project, projectIdx) => {
          const projectCollapsed = Boolean(collapsedProjects[project.project_id]);
          const projectSections = sections
            .filter((sec) => sec.project_id === project.project_id)
            .sort((a, b) => a.sort_order - b.sort_order);

          const projectRootSessions = activeSessions.filter(
            (s) =>
              !isForkChild(s.session_id) &&
              (s.project_id === project.project_id ||
                (projectIdx === 0 && !knownProjectIds.has(s.project_id)))
          );

          const sortByRecentActivity = (a: SessionSummary, b: SessionSummary) =>
            (b.updated_at_ms || 0) - (a.updated_at_ms || 0) ||
            b.session_id.localeCompare(a.session_id);

          const pinnedSessions = projectRootSessions
            .filter(
              (s) =>
                Boolean(sessionMetaById[s.session_id]?.pinned) &&
                sessionMatchesQuery(s, project, dict.sidebar.pinnedSection)
            )
            .sort(sortByRecentActivity);

          const nonPinnedSessions = projectRootSessions
            .filter((s) => !sessionMetaById[s.session_id]?.pinned)
            .sort(sortByRecentActivity);

          const sectionGroups = projectSections.map((sec) => ({
            section: sec,
            items: nonPinnedSessions.filter(
              (s) =>
                sessionMetaById[s.session_id]?.section_id === sec.section_id &&
                sessionMatchesQuery(s, project, sec.name)
            ),
          }));

          const assignedSectionIds = new Set(projectSections.map((s) => s.section_id));
          const ungroupedSessions = nonPinnedSessions.filter((s) => {
            const sid = sessionMetaById[s.session_id]?.section_id;
            const inKnownSection = Boolean(sid && assignedSectionIds.has(sid));
            return !inKnownSection && sessionMatchesQuery(s, project);
          });

          const matchedInProject =
            pinnedSessions.length +
            sectionGroups.reduce((acc, g) => acc + g.items.length, 0) +
            ungroupedSessions.length;
          totalVisibleSessions += matchedInProject;

          const displayProjectName = formatProjectDisplayName(project, locale);

          if (
            query &&
            matchedInProject === 0 &&
            !project.name.toLowerCase().includes(query) &&
            !displayProjectName.toLowerCase().includes(query) &&
            !projectSections.some((sec) => sec.name.toLowerCase().includes(query))
          ) {
            return null;
          }

          return (
            <section key={project.project_id} className="nx-project-group">
              {/* Level 1: Project Header */}
              <div className="nx-project-header">
                <button
                  type="button"
                  className="nx-project-toggle-btn"
                  aria-expanded={!projectCollapsed}
                  onClick={() =>
                    setCollapsedProjects((prev) => ({
                      ...prev,
                      [project.project_id]: !prev[project.project_id],
                    }))
                  }
                >
                  {projectCollapsed ? (
                    <ChevronRight size={12} strokeWidth={1.75} aria-hidden="true" />
                  ) : (
                    <ChevronDown size={12} strokeWidth={1.75} aria-hidden="true" />
                  )}
                  <FolderGit2 size={13} strokeWidth={1.75} aria-hidden="true" />
                  <span className="nx-project-name" title={project.root_path || displayProjectName}>
                    {displayProjectName}
                  </span>
                  {project.git_branch && (
                    <span className="nx-project-branch-chip">
                      <GitBranch size={10} strokeWidth={1.75} aria-hidden="true" />
                      <span>{project.git_branch}</span>
                    </span>
                  )}
                </button>

                <button
                  type="button"
                  className="nx-project-add-sec-btn"
                  title={dict.sidebar.addSectionBtn}
                  onClick={() => {
                    setAddingSectionForProject((curr) =>
                      curr === project.project_id ? null : project.project_id
                    );
                    setNewSectionName("");
                  }}
                  {...axProps(
                    `nx-sidebar-btn-add-section-${project.project_id.slice(-6).toLowerCase()}`,
                    dict.sidebar.addSectionBtn
                  )}
                >
                  <FolderPlus size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                </button>
              </div>

              {/* Inline New Section Creator */}
              {addingSectionForProject === project.project_id && (
                <form
                  className="nx-inline-section-form"
                  onSubmit={(e) => {
                    e.preventDefault();
                    void handleSubmitNewSection(project.project_id);
                  }}
                >
                  <input
                    type="text"
                    autoFocus
                    value={newSectionName}
                    placeholder={dict.sidebar.addSectionPlaceholder}
                    className="nx-inline-section-input"
                    onChange={(e) => setNewSectionName(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Escape") {
                        setAddingSectionForProject(null);
                      }
                    }}
                    {...axProps("nx-sidebar-input-new-section", dict.sidebar.addSectionPlaceholder)}
                  />
                  <button
                    type="submit"
                    className="nx-inline-section-submit"
                    {...axProps("nx-sidebar-btn-confirm-section", dict.sidebar.addSectionConfirm)}
                  >
                    {dict.sidebar.addSectionConfirm}
                  </button>
                </form>
              )}

              {!projectCollapsed && (
                <div className="nx-project-body">
                  {/* Pinned Section */}
                  {pinnedSessions.length > 0 && (
                    <div className="nx-section-block">
                      <div className="nx-section-label">
                        <Pin size={10} strokeWidth={2} aria-hidden="true" />
                        <span>{dict.sidebar.pinnedSection}</span>
                      </div>
                      <ul role="list" className="nx-thread-list">
                        {pinnedSessions.map((s) => renderSessionRow(s, 0))}
                      </ul>
                    </div>
                  )}

                  {/* Level 2: Custom Collapsible Sections */}
                  {sectionGroups.map(({ section, items }) => {
                    if (
                      query &&
                      items.length === 0 &&
                      !section.name.toLowerCase().includes(query)
                    ) {
                      return null;
                    }
                    return (
                      <div key={section.section_id} className="nx-section-block">
                        <button
                          type="button"
                          className="nx-section-toggle"
                          aria-expanded={!section.collapsed}
                          onClick={() => onToggleSectionCollapse(section)}
                        >
                          {section.collapsed ? (
                            <ChevronRight size={11} strokeWidth={1.75} aria-hidden="true" />
                          ) : (
                            <ChevronDown size={11} strokeWidth={1.75} aria-hidden="true" />
                          )}
                          <span>{section.name}</span>
                          <span className="nx-section-count">{items.length}</span>
                        </button>
                        {!section.collapsed && items.length > 0 && (
                          <ul role="list" className="nx-thread-list">
                            {items.map((s) => renderSessionRow(s, 0))}
                          </ul>
                        )}
                      </div>
                    );
                  })}

                  {/* Ungrouped Sessions */}
                  {ungroupedSessions.length > 0 && (
                    <div className="nx-section-block">
                      {(pinnedSessions.length > 0 || projectSections.length > 0) && (
                        <div className="nx-section-label">
                          <span>{dict.sidebar.ungroupedSection}</span>
                        </div>
                      )}
                      <ul role="list" className="nx-thread-list">
                        {ungroupedSessions.map((s) => renderSessionRow(s, 0))}
                      </ul>
                    </div>
                  )}
                </div>
              )}
            </section>
          );
        })}

        {/* Collapsible Archived Sessions Section */}
        {archivedSessions.length > 0 && (
          <section className="nx-archived-section">
            <button
              type="button"
              className="nx-section-toggle nx-archived-toggle"
              aria-expanded={archivedExpanded}
              onClick={() => setArchivedExpanded((open) => !open)}
              {...axProps(
                "nx-sidebar-btn-archived-toggle",
                dict.sidebar.archivedSection(archivedSessions.length)
              )}
            >
              {archivedExpanded ? (
                <ChevronDown size={11} strokeWidth={1.75} aria-hidden="true" />
              ) : (
                <ChevronRight size={11} strokeWidth={1.75} aria-hidden="true" />
              )}
              <Archive size={11} strokeWidth={1.75} aria-hidden="true" />
              <span>{dict.sidebar.archivedSection(archivedSessions.length)}</span>
            </button>
            {archivedExpanded && (
              <ul role="list" className="nx-thread-list nx-archived-list">
                {archivedSessions.map((s) => renderSessionRow(s, 0, true))}
              </ul>
            )}
          </section>
        )}

        {activeSessions.length === 0 && archivedSessions.length === 0 && !query && (
          <div className="nx-sidebar-empty">
            <p className="nx-sidebar-empty-title">{dict.sidebar.emptyTitle}</p>
            <p className="nx-sidebar-empty-sub">{dict.sidebar.emptySubtitle}</p>
          </div>
        )}

        {query && totalVisibleSessions === 0 && archivedSessions.length === 0 && (
          <div className="nx-sidebar-empty">
            <p className="nx-sidebar-empty-sub">{dict.sidebar.noMatches}</p>
          </div>
        )}
      </div>

      {/* Unified Right-Click + `...` Liquid Glass Session Context Menu (Portaled to body to prevent sidebar clipping) */}
      {menuSession &&
        typeof document !== "undefined" &&
        createPortal(
        <div
          className="nx-thread-context-menu"
          role="menu"
          style={{ top: menuPosition.top, left: menuPosition.left }}
          onClick={(e) => e.stopPropagation()}
        >
          {/* 1. Pin / Unpin */}
          <button
            type="button"
            role="menuitem"
            className="nx-context-menu-item"
            onClick={() => {
              onTogglePinSession(menuSession.session_id, !menuPinned);
              closeMenu();
            }}
          >
            {menuPinned ? (
              <PinOff size={13} strokeWidth={1.8} aria-hidden="true" />
            ) : (
              <Pin size={13} strokeWidth={1.8} aria-hidden="true" />
            )}
            <span>{menuPinned ? dict.sidebar.unpinThread : dict.sidebar.pinThread}</span>
          </button>

          {/* 2. Rename */}
          <button
            type="button"
            role="menuitem"
            className="nx-context-menu-item"
            onClick={() => {
              setRenameId(menuSession.session_id);
              setRenameDraft(menuSession.title);
              setExpandedSubmenu(null);
              setConfirmDeleteId(null);
            }}
          >
            <Pencil size={13} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.sidebar.renameThread}</span>
          </button>

          {renameId === menuSession.session_id && (
            <form
              className="nx-context-rename-form"
              onSubmit={(event) => {
                event.preventDefault();
                void handleCommitRename(menuSession.session_id);
              }}
            >
              <input
                aria-label={dict.sidebar.renameInputAria}
                value={renameDraft}
                onChange={(event) => setRenameDraft(event.target.value)}
                autoFocus
              />
              <button type="submit" className="nx-mini-btn" aria-label={dict.sidebar.renameSaveBtn}>
                {dict.sidebar.renameSaveBtn}
              </button>
            </form>
          )}

          <div className="nx-context-menu-divider" role="separator" />

          {/* 3. Fork: here + to other project/section */}
          <button
            type="button"
            role="menuitem"
            className="nx-context-menu-item"
            onClick={() => {
              onForkSession(menuSession);
              closeMenu();
            }}
          >
            <GitFork size={13} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.sidebar.forkHere}</span>
          </button>

          <button
            type="button"
            role="menuitem"
            aria-expanded={expandedSubmenu === "fork"}
            className={`nx-context-menu-item ${expandedSubmenu === "fork" ? "is-expanded" : ""}`}
            onClick={() =>
              setExpandedSubmenu((curr) => (curr === "fork" ? null : "fork"))
            }
          >
            <FolderGit2 size={13} strokeWidth={1.8} aria-hidden="true" />
            <span className="nx-context-menu-flex">{dict.sidebar.forkToTarget}</span>
            {expandedSubmenu === "fork" ? (
              <ChevronDown size={12} aria-hidden="true" />
            ) : (
              <ChevronRight size={12} aria-hidden="true" />
            )}
          </button>

          {expandedSubmenu === "fork" && (
            <div className="nx-context-submenu">
              {effectiveProjects.map((proj) => {
                const projSections = sections
                  .filter((sec) => sec.project_id === proj.project_id)
                  .sort((a, b) => a.sort_order - b.sort_order);
                return (
                  <div key={`fork-${proj.project_id}`} className="nx-context-submenu-group">
                    <div className="nx-context-submenu-project">{proj.name}</div>
                    <button
                      type="button"
                      role="menuitem"
                      className="nx-context-menu-item is-sub"
                      onClick={() => handleForkToTarget(menuSession, proj.project_id, null)}
                    >
                      <GitFork size={11} strokeWidth={1.8} aria-hidden="true" />
                      <span>{dict.sidebar.projectRoot}</span>
                    </button>
                    {projSections.map((sec) => (
                      <button
                        key={`fork-sec-${sec.section_id}`}
                        type="button"
                        role="menuitem"
                        className="nx-context-menu-item is-sub"
                        onClick={() =>
                          handleForkToTarget(menuSession, proj.project_id, sec.section_id)
                        }
                      >
                        <FolderPlus size={11} strokeWidth={1.8} aria-hidden="true" />
                        <span>{sec.name}</span>
                      </button>
                    ))}
                  </div>
                );
              })}
            </div>
          )}

          {/* 4. Move to... (Any Project & Any Section or Root) */}
          <button
            type="button"
            role="menuitem"
            aria-expanded={expandedSubmenu === "move"}
            className={`nx-context-menu-item ${expandedSubmenu === "move" ? "is-expanded" : ""}`}
            onClick={() =>
              setExpandedSubmenu((curr) => (curr === "move" ? null : "move"))
            }
          >
            <FolderInput size={13} strokeWidth={1.8} aria-hidden="true" />
            <span className="nx-context-menu-flex">{dict.sidebar.moveToTarget}</span>
            {expandedSubmenu === "move" ? (
              <ChevronDown size={12} aria-hidden="true" />
            ) : (
              <ChevronRight size={12} aria-hidden="true" />
            )}
          </button>

          {expandedSubmenu === "move" && (
            <div className="nx-context-submenu">
              {effectiveProjects.map((proj) => {
                const projSections = sections
                  .filter((sec) => sec.project_id === proj.project_id)
                  .sort((a, b) => a.sort_order - b.sort_order);
                const isSameProjectRoot =
                  menuSession.project_id === proj.project_id && !menuMeta?.section_id;
                return (
                  <div key={`move-${proj.project_id}`} className="nx-context-submenu-group">
                    <div className="nx-context-submenu-project">{proj.name}</div>
                    <button
                      type="button"
                      role="menuitem"
                      className={`nx-context-menu-item is-sub ${
                        isSameProjectRoot ? "is-current" : ""
                      }`}
                      onClick={() => handleMoveToTarget(menuSession, proj.project_id, null)}
                    >
                      <FolderGit2 size={11} strokeWidth={1.8} aria-hidden="true" />
                      <span className="nx-context-menu-flex">{dict.sidebar.projectRoot}</span>
                      {isSameProjectRoot && <Check size={11} aria-hidden="true" />}
                    </button>
                    {projSections.map((sec) => {
                      const isCurrentSec = menuMeta?.section_id === sec.section_id;
                      return (
                        <button
                          key={`move-sec-${sec.section_id}`}
                          type="button"
                          role="menuitem"
                          className={`nx-context-menu-item is-sub ${
                            isCurrentSec ? "is-current" : ""
                          }`}
                          onClick={() =>
                            handleMoveToTarget(menuSession, proj.project_id, sec.section_id)
                          }
                        >
                          <FolderPlus size={11} strokeWidth={1.8} aria-hidden="true" />
                          <span className="nx-context-menu-flex">{sec.name}</span>
                          {isCurrentSec && <Check size={11} aria-hidden="true" />}
                        </button>
                      );
                    })}
                  </div>
                );
              })}
            </div>
          )}

          {menuMeta?.section_id && (
            <button
              type="button"
              role="menuitem"
              className="nx-context-menu-item"
              onClick={() => {
                onMoveSessionToSection(menuSession.session_id, null);
                closeMenu();
              }}
            >
              <FolderMinus size={13} strokeWidth={1.8} aria-hidden="true" />
              <span>{dict.sidebar.removeFromSection}</span>
            </button>
          )}

          <div className="nx-context-menu-divider" role="separator" />

          {/* 5. Copy Raw Session ID (right-click / ... copy without opening session) */}
          <button
            type="button"
            role="menuitem"
            className="nx-context-menu-item"
            onClick={() => handleCopySessionId(menuSession.session_id)}
          >
            <Copy size={13} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.sessionDetail.copySessionId}</span>
          </button>

          {/* 5b. Copy CLI Relay Command */}
          <button
            type="button"
            role="menuitem"
            className="nx-context-menu-item"
            onClick={() => handleCopyCliRelay(menuSession.session_id)}
          >
            <Terminal size={13} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.sidebar.copyCliRelay}</span>
          </button>

          {/* 6. Archive / Unarchive */}
          <button
            type="button"
            role="menuitem"
            className="nx-context-menu-item"
            onClick={() => handleToggleArchive(menuSession.session_id, !menuArchived)}
          >
            {menuArchived ? (
              <ArchiveRestore size={13} strokeWidth={1.8} aria-hidden="true" />
            ) : (
              <Archive size={13} strokeWidth={1.8} aria-hidden="true" />
            )}
            <span>{menuArchived ? dict.sidebar.unarchiveThread : dict.sidebar.archiveThread}</span>
          </button>

          <div className="nx-context-menu-divider is-danger" role="separator" />

          {/* 7. Delete Session with inline confirmation */}
          {confirmDeleteId === menuSession.session_id ? (
            <div className="nx-context-delete-confirm">
              <button
                type="button"
                role="menuitem"
                className="nx-context-menu-item is-danger is-confirm"
                onClick={() => handleConfirmDelete(menuSession.session_id)}
              >
                <Trash2 size={13} strokeWidth={1.8} aria-hidden="true" />
                <span>{dict.sidebar.confirmDeleteThread}</span>
              </button>
              <button
                type="button"
                className="nx-mini-btn"
                onClick={() => setConfirmDeleteId(null)}
              >
                {dict.sidebar.renameCancelBtn}
              </button>
            </div>
          ) : (
            <button
              type="button"
              role="menuitem"
              className="nx-context-menu-item is-danger"
              onClick={() => {
                setConfirmDeleteId(menuSession.session_id);
                setExpandedSubmenu(null);
                setRenameId(null);
              }}
            >
              <Trash2 size={13} strokeWidth={1.8} aria-hidden="true" />
              <span>{dict.sidebar.deleteThread}</span>
            </button>
          )}
        </div>,
        document.body
      )}

      {/* Single Ultra-Clean Sidebar Bottom Rail (ZERO stacked cards!) */}
      <footer className="nx-sidebar-rail">
        {copiedSessionIdToast && (
          <div className="nx-inline-notice" role="status" style={{ marginBottom: "6px", fontSize: "11px" }}>
            {dict.toasts.sessionIdCopied(copiedSessionIdToast)}
          </div>
        )}
        {/* Consolidated Single-Row Workspace Tools Dock (replaces bloated 6-row nav stack) */}
        <div
          className="nx-sidebar-tools-dock"
          role="toolbar"
          aria-label={locale === "en-US" ? "Workspace tools" : "工作台工具"}
        >
          <button
            type="button"
            className="nx-rail-tool-icon-btn"
            title={dict.sidebar.marketplace}
            onClick={onOpenMarketplace}
            {...axProps("nx-sidebar-btn-marketplace", dict.sidebar.marketplaceAria)}
          >
            <Blocks size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
          </button>

          <button
            type="button"
            className="nx-rail-tool-icon-btn"
            title={dict.sidebar.rag}
            onClick={onOpenRag}
            {...axProps("nx-sidebar-btn-rag", dict.sidebar.ragAria)}
          >
            <Database size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
          </button>

          {onOpenPrConsole && (
            <button
              type="button"
              className={`nx-rail-tool-icon-btn ${activeMainView === "prs" ? "is-active" : ""}`}
              aria-current={activeMainView === "prs" ? "page" : undefined}
              title={dict.sidebar.prConsoleNav}
              onClick={onOpenPrConsole}
              {...axProps("nx-sidebar-btn-pr-console", dict.sidebar.prConsoleNavAria)}
            >
              <GitPullRequest size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            </button>
          )}

          {onOpenIssueConsole && (
            <button
              type="button"
              className={`nx-rail-tool-icon-btn ${activeMainView === "issues" ? "is-active" : ""}`}
              aria-current={activeMainView === "issues" ? "page" : undefined}
              title={dict.sidebar.issueConsoleNav}
              onClick={onOpenIssueConsole}
              {...axProps("nx-sidebar-btn-issue-console", dict.sidebar.issueConsoleNavAria)}
            >
              <CircleDot size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            </button>
          )}

          {onOpenUsageLeaderboard && (
            <button
              type="button"
              className={`nx-rail-tool-icon-btn ${activeMainView === "usage" ? "is-active" : ""}`}
              aria-current={activeMainView === "usage" ? "page" : undefined}
              title={dict.sidebar.usageLeaderboardNav}
              onClick={onOpenUsageLeaderboard}
              {...axProps(
                "nx-sidebar-btn-usage-leaderboard",
                dict.sidebar.usageLeaderboardNavAria
              )}
            >
              <BarChart3 size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            </button>
          )}

          {onOpenScheduledTasksView && (
            <button
              type="button"
              className="nx-rail-tool-icon-btn"
              title={locale === "en-US" ? "Scheduled Tasks" : "定时任务"}
              onClick={onOpenScheduledTasksView}
              {...axProps(
                "nx-sidebar-btn-scheduled-tasks",
                locale === "en-US" ? "Open Scheduled Tasks" : "打开定时任务"
              )}
            >
              <CalendarClock size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            </button>
          )}
        </div>

        <div className="nx-sidebar-rail-nav">
          <button
            type="button"
            className="nx-rail-btn"
            onClick={onOpenSettings}
            {...axProps("nx-sidebar-btn-settings", dict.sidebar.settingsAria)}
          >
            <Settings size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.sidebar.settings}</span>
            <kbd className="nx-kbd">⌘,</kbd>
          </button>
        </div>

        <div className="nx-sidebar-rail-status">
          <span
            className="nx-conn-indicator"
            title={
              transportMode === "offline" || connectionStatus === "disconnected"
                ? locale === "en-US"
                  ? "Service Disconnected"
                  : "后台服务已断开"
                : connectionStatus === "reconnecting"
                  ? locale === "en-US"
                    ? "Reconnecting to service…"
                    : "正在重连后台服务…"
                  : transportMode === "live_uds"
                    ? dict.sidebar.connectedLive
                    : dict.sidebar.connectedLoopback
            }
          >
            <span
              className={`nx-conn-dot ${
                transportMode === "offline" || connectionStatus === "disconnected"
                  ? "is-offline"
                  : connectionStatus === "reconnecting"
                    ? "is-reconnecting"
                    : transportMode === "live_uds"
                      ? "is-live"
                      : "is-loopback"
              }`}
              aria-hidden="true"
            />
            <span className="nx-conn-label">
              {transportMode === "offline" || connectionStatus === "disconnected"
                ? locale === "en-US"
                  ? "Offline"
                  : "服务离线"
                : connectionStatus === "reconnecting"
                  ? locale === "en-US"
                    ? "Reconnecting…"
                    : "重连中…"
                  : transportMode === "live_uds"
                    ? dict.sidebar.connectedLive
                    : dict.sidebar.connectedLoopback}
            </span>
          </span>

          <div className="nx-rail-quick-toggles">
            {onOpenFeedback && (
              <button
                type="button"
                className="nx-rail-mini-btn"
                onClick={onOpenFeedback}
                title={locale === "en-US" ? "Feedback / Report Issue" : "问题反馈"}
                {...axProps(
                  "nx-sidebar-btn-feedback",
                  locale === "en-US" ? "Feedback / Report Issue" : "问题反馈"
                )}
              >
                <MessageSquareWarning
                  size={12}
                  strokeWidth={1.75}
                  aria-hidden="true"
                  focusable="false"
                />
              </button>
            )}

            {onOpenAbout && (
              <button
                type="button"
                className="nx-rail-mini-btn"
                onClick={onOpenAbout}
                title={locale === "en-US" ? "About Nexus" : "关于 Nexus"}
                {...axProps(
                  "nx-sidebar-btn-about",
                  locale === "en-US" ? "About Nexus" : "关于 Nexus"
                )}
              >
                <Info size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              </button>
            )}

            <button
              type="button"
              className="nx-rail-mini-btn"
              onClick={onToggleLocale}
              title={dict.language.toggleAria}
              {...axProps("nx-sidebar-btn-locale", dict.language.toggleAria)}
            >
              <Languages size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              <span>{locale === "zh-CN" ? "中" : "EN"}</span>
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
                      <Monitor size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                    )}
                    {mode === "dark" && (
                      <Moon size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                    )}
                    {mode === "light" && (
                      <Sun size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                    )}
                  </button>
                );
              })}
            </div>
          </div>
        </div>
      </footer>
    </aside>
  );
};
