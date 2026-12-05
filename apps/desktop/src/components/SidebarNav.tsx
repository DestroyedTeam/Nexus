import React, { useEffect, useMemo, useState } from "react";
import {
  Blocks,
  Bot,
  ChevronDown,
  ChevronRight,
  Database,
  FolderGit2,
  FolderPlus,
  GitBranch,
  GitFork,
  Languages,
  Monitor,
  Moon,
  MoreHorizontal,
  PanelLeftClose,
  Pin,
  PinOff,
  Search,
  Settings,
  SquarePen,
  Sun,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import { nexusBridge } from "../lib/tauriBridge";
import type { Dictionary, Locale } from "../lib/i18n";
import type { ThemePreference } from "../lib/useAppearance";
import type {
  ProjectRecord,
  SectionRecord,
  SessionOrganizationMeta,
  SessionSummary,
} from "../lib/wireProtocol";

export interface SidebarNavProps {
  collapsed: boolean;
  widthPx: number;
  dict: Dictionary;
  locale: Locale;
  themePreference: ThemePreference;
  transportMode: "live_uds" | "loopback_wire";
  projects: ProjectRecord[];
  sections: SectionRecord[];
  sessions: SessionSummary[];
  sessionMetaById: Record<string, SessionOrganizationMeta>;
  activeSessionId: string;
  searchInputRef: React.RefObject<HTMLInputElement | null>;
  onToggleSidebar: () => void;
  onSelectSession: (sessionId: string) => void;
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
}

const THEME_MODES: ReadonlyArray<ThemePreference> = ["auto", "dark", "light"];

export const SidebarNav: React.FC<SidebarNavProps> = ({
  collapsed,
  widthPx,
  dict,
  locale,
  themePreference,
  transportMode,
  projects,
  sections,
  sessions,
  sessionMetaById,
  activeSessionId,
  searchInputRef,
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
}) => {
  const [searchQuery, setSearchQuery] = useState("");
  const [collapsedProjects, setCollapsedProjects] = useState<Record<string, boolean>>({});
  const [addingSectionForProject, setAddingSectionForProject] = useState<string | null>(null);
  const [newSectionName, setNewSectionName] = useState("");
  const [openMenuSessionId, setOpenMenuSessionId] = useState<string | null>(null);
  const [menuPosition, setMenuPosition] = useState({ top: 0, left: 0 });
  const [renameId, setRenameId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");

  useEffect(() => {
    if (!openMenuSessionId) return;
    const outside = (event: PointerEvent) => { if (event.target instanceof Element && !event.target.closest(".nx-thread-context-menu,.nx-thread-action-btn")) setOpenMenuSessionId(null); };
    const escape = (event: KeyboardEvent) => { if (event.key === "Escape") { setOpenMenuSessionId(null); setRenameId(null); } };
    document.addEventListener("pointerdown", outside); document.addEventListener("keydown", escape);
    return () => { document.removeEventListener("pointerdown", outside); document.removeEventListener("keydown", escape); };
  }, [openMenuSessionId]);

  const query = searchQuery.trim().toLowerCase();

  // Build effective projects list (fallback to synthetic project from sessions if none registered yet)
  const effectiveProjects = useMemo<ProjectRecord[]>(() => {
    if (projects.length > 0) return projects;
    const seen = new Map<string, ProjectRecord>();
    for (const s of sessions) {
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
  }, [projects, sessions]);

  // Index child forks by parent_session_id
  const childrenByParent = useMemo(() => {
    const map: Record<string, SessionSummary[]> = {};
    const validIds = new Set(sessions.map((s) => s.session_id));
    for (const s of sessions) {
      const parentId = sessionMetaById[s.session_id]?.parent_session_id;
      if (parentId && validIds.has(parentId) && parentId !== s.session_id) {
        if (!map[parentId]) map[parentId] = [];
        map[parentId].push(s);
      }
    }
    return map;
  }, [sessions, sessionMetaById]);

  const isForkChild = (sessionId: string): boolean => {
    const parentId = sessionMetaById[sessionId]?.parent_session_id;
    return Boolean(parentId && sessions.some((s) => s.session_id === parentId));
  };

  const sessionMatchesQuery = (
    s: SessionSummary,
    project: ProjectRecord,
    sectionName?: string
  ): boolean => {
    if (!query) return true;
    if (s.title.toLowerCase().includes(query)) return true;
    if (project.name.toLowerCase().includes(query)) return true;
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

  if (collapsed) {
    return null;
  }

  const renderSessionRow = (
    session: SessionSummary,
    projectSections: SectionRecord[],
    depth: number
  ) => {
    const selected = session.session_id === activeSessionId;
    const slug = session.session_id.toLowerCase().replace(/[^a-z0-9-]/g, "-");
    const meta = sessionMetaById[session.session_id];
    const pinned = Boolean(meta?.pinned);
    const activeSubagents = meta?.active_subagents ?? [];
    const childForks = childrenByParent[session.session_id] ?? [];
    const menuOpen = openMenuSessionId === session.session_id;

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
        className={`nx-tree-node ${depth > 0 ? "is-fork-child" : ""}`}
        {...axProps(`nx-sidebar-item-${slug}`, `${session.title} (${statusLabel})`)}
      >
        <div className={`nx-thread-row ${selected ? "is-selected" : ""}`}>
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
            {depth > 0 ? (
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
            {pinned && (
              <Pin
                size={10}
                strokeWidth={2}
                className="nx-pin-glyph"
                aria-hidden="true"
                focusable="false"
              />
            )}
            {activeSubagents.length > 0 && (
              <span className="nx-subagent-pill">
                <Bot size={10} strokeWidth={1.8} aria-hidden="true" focusable="false" />
                <span>{dict.sidebar.subagentsBadge(activeSubagents.length)}</span>
              </span>
            )}
          </button>

          <div className="nx-thread-hover-actions">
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
            <button
              type="button"
              className="nx-thread-action-btn"
              title={dict.sidebar.moveToSection}
              aria-expanded={menuOpen}
              onClick={(e) => {
                e.stopPropagation();
                const rect = e.currentTarget.getBoundingClientRect();
                setMenuPosition({ top: Math.min(rect.bottom + 4, window.innerHeight - 240), left: Math.min(rect.right + 6, window.innerWidth - 250) });
                setOpenMenuSessionId((curr) =>
                  curr === session.session_id ? null : session.session_id
                );
              }}
              {...axProps(
                `nx-sidebar-btn-menu-${slug}`,
                `${dict.sidebar.moveToSection}: ${session.title}`
              )}
            >
              <MoreHorizontal size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            </button>
          </div>
        </div>

        {menuOpen && (
          <div className="nx-thread-context-menu" role="menu" style={{ top: menuPosition.top, left: menuPosition.left }}>
            <button
              type="button"
              role="menuitem"
              className="nx-context-menu-item"
              onClick={() => {
                onTogglePinSession(session.session_id, !pinned);
                setOpenMenuSessionId(null);
              }}
            >
              {pinned ? (
                <PinOff size={12} strokeWidth={1.75} aria-hidden="true" />
              ) : (
                <Pin size={12} strokeWidth={1.75} aria-hidden="true" />
              )}
              <span>{pinned ? dict.sidebar.unpinThread : dict.sidebar.pinThread}</span>
            </button>
            <button type="button" role="menuitem" className="nx-context-menu-item" onClick={() => { setRenameId(session.session_id); setRenameDraft(session.title); }}><SquarePen size={12} aria-hidden="true" /><span>重命名</span></button>
            {renameId === session.session_id && <form className="nx-context-rename-form" onSubmit={(event) => { event.preventDefault(); const title = renameDraft.trim(); if (title) void nexusBridge.renameSession(session.session_id, title).then(() => setOpenMenuSessionId(null)); }}><input aria-label="会话名称" value={renameDraft} onChange={(event) => setRenameDraft(event.target.value)} autoFocus /><button type="submit" aria-label="保存名称">保存</button></form>}
            {projectSections.map((sec) => (
              <button
                key={sec.section_id}
                type="button"
                role="menuitem"
                className="nx-context-menu-item"
                onClick={() => {
                  onMoveSessionToSection(session.session_id, sec.section_id);
                  setOpenMenuSessionId(null);
                }}
              >
                <FolderPlus size={12} strokeWidth={1.75} aria-hidden="true" />
                <span>
                  {dict.sidebar.moveToSection}: {sec.name}
                </span>
              </button>
            ))}
            {meta?.section_id && (
              <button
                type="button"
                role="menuitem"
                className="nx-context-menu-item"
                onClick={() => {
                  onMoveSessionToSection(session.session_id, null);
                  setOpenMenuSessionId(null);
                }}
              >
                <X size={12} strokeWidth={1.75} aria-hidden="true" />
                <span>{dict.sidebar.removeFromSection}</span>
              </button>
            )}
          </div>
        )}

        {/* Level 4: Nested Forked Child Sessions + Active Subagent Rows with branch connector hairline */}
        {(childForks.length > 0 || activeSubagents.length > 0) && (
          <ul role="list" className="nx-tree-children">
            {activeSubagents.map((runId) => (
              <li key={runId} className="nx-subagent-tree-row">
                <Bot size={11} strokeWidth={1.75} aria-hidden="true" />
                <span className="nx-subagent-run-id">{runId}</span>
                <span className="nx-status-dot is-running" aria-hidden="true" />
              </li>
            ))}
            {childForks.map((child) => renderSessionRow(child, projectSections, depth + 1))}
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

          const projectRootSessions = sessions.filter(
            (s) =>
              !isForkChild(s.session_id) &&
              (s.project_id === project.project_id ||
                (projectIdx === 0 && !knownProjectIds.has(s.project_id)))
          );

          const pinnedSessions = projectRootSessions.filter(
            (s) =>
              Boolean(sessionMetaById[s.session_id]?.pinned) &&
              sessionMatchesQuery(s, project, dict.sidebar.pinnedSection)
          );

          const nonPinnedSessions = projectRootSessions.filter(
            (s) => !sessionMetaById[s.session_id]?.pinned
          );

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

          if (
            query &&
            matchedInProject === 0 &&
            !project.name.toLowerCase().includes(query) &&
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
                  <span className="nx-project-name">{project.name}</span>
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
                        {pinnedSessions.map((s) => renderSessionRow(s, projectSections, 0))}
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
                            {items.map((s) => renderSessionRow(s, projectSections, 0))}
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
                        {ungroupedSessions.map((s) => renderSessionRow(s, projectSections, 0))}
                      </ul>
                    </div>
                  )}
                </div>
              )}
            </section>
          );
        })}

        {sessions.length === 0 && !query && (
          <div className="nx-sidebar-empty">
            <p className="nx-sidebar-empty-title">{dict.sidebar.emptyTitle}</p>
            <p className="nx-sidebar-empty-sub">{dict.sidebar.emptySubtitle}</p>
          </div>
        )}

        {query && totalVisibleSessions === 0 && (
          <div className="nx-sidebar-empty">
            <p className="nx-sidebar-empty-sub">{dict.sidebar.noMatches}</p>
          </div>
        )}
      </div>

      {/* Single Ultra-Clean Bottom Rail (ZERO stacked cards!) */}
      <footer className="nx-sidebar-rail">
        <div className="nx-sidebar-rail-nav">
          <button
            type="button"
            className="nx-rail-btn"
            onClick={onOpenMarketplace}
            {...axProps("nx-sidebar-btn-marketplace", dict.sidebar.marketplaceAria)}
          >
            <Blocks size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.sidebar.marketplace}</span>
          </button>

          <button
            type="button"
            className="nx-rail-btn"
            onClick={onOpenRag}
            {...axProps("nx-sidebar-btn-rag", dict.sidebar.ragAria)}
          >
            <Database size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.sidebar.rag}</span>
          </button>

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

          <div className="nx-rail-quick-toggles">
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
