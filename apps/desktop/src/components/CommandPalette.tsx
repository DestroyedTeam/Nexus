import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  BarChart3,
  Blocks,
  CalendarClock,
  CircleDot,
  Code2,
  Database,
  FileDiff,
  FileSearch,
  FolderPlus,
  GitBranch,
  GitFork,
  GitPullRequest,
  Globe,
  Info,
  Languages,
  Layers,
  MessageSquare,
  MessageSquareWarning,
  Monitor,
  MonitorSmartphone,
  Moon,
  Plus,
  ScanEye,
  Search,
  Settings,
  Sun,
  TerminalSquare,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import { useWkWebViewImeGuard } from "../lib/imeGuard";
import { nexusBridge } from "../lib/tauriBridge";
import type { ThemePreference } from "../lib/useAppearance";
import type { SessionSearchHit, SessionSummary } from "../lib/wireProtocol";
import type { InspectorTab } from "../lib/types";

export interface CommandPaletteProps {
  open: boolean;
  dict: Dictionary;
  sessions: SessionSummary[];
  onClose: () => void;
  onCreateSession: () => void;
  onSelectSession: (sessionId: string, targetLedgerSeq?: number) => void;
  onOpenSettings: () => void;
  onOpenMarketplace: () => void;
  onOpenRag: () => void;
  onOpenPrConsole?: () => void;
  onOpenIssueConsole?: () => void;
  onOpenUsage?: () => void;
  onOpenUsageLeaderboard?: () => void;
  onOpenScheduledTasks?: () => void;
  onOpenProjectWizard?: () => void;
  onOpenAbout?: () => void;
  onOpenFeedback?: () => void;
  onOpenPromptXRay?: () => void;
  onOpenHtmlCard?: () => void;
  onOpenInspector: (tab: InspectorTab) => void;
  onToggleLocale: () => void;
  onSelectTheme: (mode: ThemePreference) => void;
}

interface PaletteEntry {
  id: string;
  group: "actions" | "appearance" | "threads" | "fts";
  label: string;
  keywords?: string;
  snippet?: string;
  icon: React.ReactNode;
  run: () => void;
}

export const CommandPalette: React.FC<CommandPaletteProps> = ({
  open,
  dict,
  sessions,
  onClose,
  onCreateSession,
  onSelectSession,
  onOpenSettings,
  onOpenMarketplace,
  onOpenRag,
  onOpenPrConsole,
  onOpenIssueConsole,
  onOpenUsage,
  onOpenUsageLeaderboard,
  onOpenScheduledTasks,
  onOpenProjectWizard,
  onOpenAbout,
  onOpenFeedback,
  onOpenPromptXRay,
  onOpenHtmlCard,
  onOpenInspector,
  onToggleLocale,
  onSelectTheme,
}) => {
  const handleOpenUsage = onOpenUsage ?? onOpenUsageLeaderboard;
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);
  const [ftsHits, setFtsHits] = useState<SessionSearchHit[]>([]);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const itemRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const ime = useWkWebViewImeGuard();

  useEffect(() => {
    if (open) {
      setQuery("");
      setActiveIndex(0);
      setFtsHits([]);
      requestAnimationFrame(() => inputRef.current?.focus());
    }
  }, [open]);

  // Debounced cross-session FTS5 full-text search via `rpc_search_sessions`
  useEffect(() => {
    if (!open) return;
    const trimmed = query.trim();
    if (trimmed.length < 2) {
      setFtsHits([]);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(() => {
      void nexusBridge
        .searchSessions(trimmed, 15)
        .then((resp) => {
          if (cancelled) return;
          if (resp.kind === "session_search_results") {
            setFtsHits(resp.hits);
          } else {
            setFtsHits([]);
          }
        })
        .catch(() => {
          if (!cancelled) setFtsHits([]);
        });
    }, 150);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [open, query]);

  const entries = useMemo<PaletteEntry[]>(() => {
    const base: PaletteEntry[] = [
      {
        id: "new-thread",
        group: "actions",
        label: dict.palette.actionNewThread,
        icon: <Plus size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: onCreateSession,
      },
      {
        id: "open-settings",
        group: "actions",
        label: dict.palette.actionOpenSettings,
        icon: <Settings size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: onOpenSettings,
      },
      {
        id: "open-marketplace",
        group: "actions",
        label: dict.palette.actionOpenMarketplace,
        keywords: "marketplace plugins skills mcp 扩展市场",
        icon: <Blocks size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: onOpenMarketplace,
      },
      {
        id: "open-rag",
        group: "actions",
        label: dict.palette.actionOpenRag,
        keywords: "rag knowledge base vector bm25 知识库",
        icon: <Database size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: onOpenRag,
      },
      ...(onOpenPrConsole
        ? [
            {
              id: "open-pr-console",
              group: "actions" as const,
              label: dict.palette.actionOpenPrConsole,
              keywords: "pr pull request github review 控制台",
              icon: <GitPullRequest size={14} strokeWidth={1.75} aria-hidden="true" />,
              run: onOpenPrConsole,
            },
          ]
        : []),
      ...(onOpenIssueConsole
        ? [
            {
              id: "open-issue-console",
              group: "actions" as const,
              label: dict.palette.actionOpenIssueConsole,
              keywords: "issue github bug triage 控制台",
              icon: <CircleDot size={14} strokeWidth={1.75} aria-hidden="true" />,
              run: onOpenIssueConsole,
            },
          ]
        : []),
      ...(handleOpenUsage
        ? [
            {
              id: "open-usage-leaderboard",
              group: "actions" as const,
              label: dict.palette.actionOpenUsageLeaderboard,
              keywords: "usage finops cost tokens leaderboard 消耗排行",
              icon: <BarChart3 size={14} strokeWidth={1.75} aria-hidden="true" />,
              run: handleOpenUsage,
            },
          ]
        : []),
      ...(onOpenScheduledTasks
        ? [
            {
              id: "open-scheduled-tasks",
              group: "actions" as const,
              label: dict.palette.actionOpenScheduledTasks,
              keywords: "scheduled tasks cron automation 定时任务 调度台",
              icon: <CalendarClock size={14} strokeWidth={1.75} aria-hidden="true" />,
              run: onOpenScheduledTasks,
            },
          ]
        : []),
      ...(onOpenPromptXRay
        ? [
            {
              id: "open-prompt-xray",
              group: "actions" as const,
              label: dict.palette.actionOpenPromptXRay,
              keywords: "prompt xray x-ray inspect 透视",
              icon: <ScanEye size={14} strokeWidth={1.75} aria-hidden="true" />,
              run: onOpenPromptXRay,
            },
          ]
        : []),
      ...(onOpenHtmlCard
        ? [
            {
              id: "open-html-card",
              group: "actions" as const,
              label: dict.palette.actionOpenHtmlCard,
              keywords: "html card sandbox interactive 富交互卡片",
              icon: <Code2 size={14} strokeWidth={1.75} aria-hidden="true" />,
              run: onOpenHtmlCard,
            },
          ]
        : []),
      ...(onOpenProjectWizard
        ? [
            {
              id: "open-project-wizard",
              group: "actions" as const,
              label: dict.palette.actionOpenProjectWizard,
              keywords: "project wizard new repo 新建项目",
              icon: <FolderPlus size={14} strokeWidth={1.75} aria-hidden="true" />,
              run: onOpenProjectWizard,
            },
          ]
        : []),
      {
        id: "open-git",
        group: "actions",
        label: dict.palette.actionToggleGit,
        icon: <GitBranch size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: () => onOpenInspector("git"),
      },
      {
        id: "open-artifacts",
        group: "actions",
        label: dict.palette.actionToggleArtifacts,
        icon: <Layers size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: () => onOpenInspector("artifacts"),
      },
      {
        id: "open-preview",
        group: "actions",
        label: dict.palette.actionTogglePreview,
        icon: <Globe size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: () => onOpenInspector("preview"),
      },
      {
        id: "open-diff",
        group: "actions",
        label: dict.palette.actionToggleDiff,
        icon: <FileDiff size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: () => onOpenInspector("diff"),
      },
      {
        id: "open-terminal",
        group: "actions",
        label: dict.palette.actionToggleTerminal,
        icon: <TerminalSquare size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: () => onOpenInspector("terminal"),
      },
      {
        id: "open-subagents",
        group: "actions",
        label: dict.palette.actionToggleSubagents,
        icon: <GitFork size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: () => onOpenInspector("subagents"),
      },
      {
        id: "open-rwi",
        group: "actions",
        label: dict.palette.actionToggleRwi,
        icon: <MonitorSmartphone size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: () => onOpenInspector("rwi"),
      },
      {
        id: "open-trace",
        group: "actions",
        label: dict.palette.actionToggleTrace,
        icon: <Activity size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: () => onOpenInspector("trace"),
      },
      {
        id: "theme-auto",
        group: "appearance",
        label: dict.palette.actionThemeAuto,
        keywords: "theme appearance system auto 主题 外观 跟随系统",
        icon: <Monitor size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: () => onSelectTheme("auto"),
      },
      {
        id: "theme-dark",
        group: "appearance",
        label: dict.palette.actionThemeDark,
        keywords: "theme appearance dark 主题 外观 深色",
        icon: <Moon size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: () => onSelectTheme("dark"),
      },
      {
        id: "theme-light",
        group: "appearance",
        label: dict.palette.actionThemeLight,
        keywords: "theme appearance light 主题 外观 浅色",
        icon: <Sun size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: () => onSelectTheme("light"),
      },
      {
        id: "toggle-locale",
        group: "appearance",
        label: dict.palette.actionSwitchLanguage,
        keywords: "language locale chinese english 语言 中文 英文",
        icon: <Languages size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: onToggleLocale,
      },
      ...(onOpenAbout
        ? [
            {
              id: "open-about",
              group: "actions" as const,
              label: dict.palette.actionOpenAbout,
              keywords: "about version nexus 关于 版本",
              icon: <Info size={14} strokeWidth={1.75} aria-hidden="true" />,
              run: onOpenAbout,
            },
          ]
        : []),
      ...(onOpenFeedback
        ? [
            {
              id: "open-feedback",
              group: "actions" as const,
              label: dict.palette.actionOpenFeedback,
              keywords: "feedback bug report issue 反馈 问题",
              icon: <MessageSquareWarning size={14} strokeWidth={1.75} aria-hidden="true" />,
              run: onOpenFeedback,
            },
          ]
        : []),
    ];

    for (const s of sessions) {
      base.push({
        id: `thread-${s.session_id.toLowerCase().replace(/[^a-z0-9-]/g, "-")}`,
        group: "threads",
        label: s.title,
        icon: <MessageSquare size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: () => onSelectSession(s.session_id),
      });
    }

    const q = query.trim().toLowerCase();
    const filtered = q
      ? base.filter(
          (e) =>
            e.label.toLowerCase().includes(q) ||
            Boolean(e.keywords && e.keywords.toLowerCase().includes(q))
        )
      : base;

    if (q && ftsHits.length > 0) {
      const ftsEntries: PaletteEntry[] = ftsHits.map((hit, idx) => ({
        id: `fts-${hit.session_id.toLowerCase().replace(/[^a-z0-9-]/g, "-")}-${hit.ledger_seq}-${idx}`,
        group: "fts",
        label: hit.title || hit.session_id,
        snippet: hit.snippet,
        icon: <FileSearch size={14} strokeWidth={1.75} aria-hidden="true" />,
        run: () => onSelectSession(hit.session_id, hit.ledger_seq),
      }));
      return [...filtered, ...ftsEntries];
    }

    return filtered;
  }, [
    dict,
    sessions,
    query,
    ftsHits,
    onCreateSession,
    onOpenSettings,
    onOpenMarketplace,
    onOpenRag,
    onOpenPrConsole,
    onOpenIssueConsole,
    handleOpenUsage,
    onOpenScheduledTasks,
    onOpenProjectWizard,
    onOpenAbout,
    onOpenFeedback,
    onOpenPromptXRay,
    onOpenHtmlCard,
    onOpenInspector,
    onSelectTheme,
    onToggleLocale,
    onSelectSession,
  ]);

  // Reset / clamp activeIndex whenever entries or query change
  useEffect(() => {
    setActiveIndex(0);
  }, [query]);

  const clampedIndex = entries.length > 0 ? Math.min(activeIndex, entries.length - 1) : -1;

  useEffect(() => {
    if (clampedIndex < 0) return;
    const node = itemRefs.current[clampedIndex];
    if (node && typeof node.scrollIntoView === "function") {
      node.scrollIntoView({ block: "nearest" });
    }
  }, [clampedIndex]);

  if (!open) return null;

  const activeEntry = clampedIndex >= 0 ? entries[clampedIndex] : null;
  const activeDescendantId = activeEntry ? `nx-palette-item-${activeEntry.id}` : undefined;

  return (
    <div
      className="nx-modal-scrim"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <dialog
        open
        role="dialog"
        aria-modal="true"
        className="nx-palette-dialog"
        {...axProps("nx-palette-dialog-main", dict.palette.dialogAria)}
      >
        <div className="nx-palette-input-row">
          <Search size={15} strokeWidth={1.75} aria-hidden="true" />
          <input
            ref={inputRef}
            type="search"
            role="combobox"
            aria-expanded="true"
            aria-controls="nx-palette-listbox"
            aria-activedescendant={activeDescendantId}
            value={query}
            placeholder={dict.palette.inputPlaceholder}
            className="nx-palette-input"
            onChange={(e) => setQuery(e.target.value)}
            onCompositionStart={ime.onCompositionStart}
            onCompositionUpdate={ime.onCompositionUpdate}
            onCompositionEnd={ime.onCompositionEnd}
            onKeyDown={(e) => {
              if (ime.shouldSuppressKeyDown(e)) return;
              if (e.key === "Escape") {
                e.preventDefault();
                e.stopPropagation();
                onClose();
              } else if (e.key === "ArrowDown") {
                if (entries.length === 0) return;
                e.preventDefault();
                setActiveIndex((prev) => (prev + 1) % entries.length);
              } else if (e.key === "ArrowUp") {
                if (entries.length === 0) return;
                e.preventDefault();
                setActiveIndex((prev) => (prev - 1 + entries.length) % entries.length);
              } else if (e.key === "Home") {
                if (entries.length === 0) return;
                e.preventDefault();
                setActiveIndex(0);
              } else if (e.key === "End") {
                if (entries.length === 0) return;
                e.preventDefault();
                setActiveIndex(entries.length - 1);
              } else if (e.key === "Enter" && activeEntry) {
                e.preventDefault();
                activeEntry.run();
                onClose();
              }
            }}
            {...axProps("nx-palette-input-search", dict.palette.inputAria)}
          />
          <kbd className="nx-kbd" aria-hidden="true">Esc</kbd>
        </div>

        <div
          id="nx-palette-listbox"
          role="listbox"
          className="nx-palette-results"
          aria-label={dict.palette.dialogAria}
        >
          {entries.length === 0 ? (
            <div className="nx-palette-empty">{dict.palette.empty}</div>
          ) : (
            entries.map((entry, idx) => {
              const isSelected = idx === clampedIndex;
              return (
                <button
                  key={entry.id}
                  ref={(el) => {
                    itemRefs.current[idx] = el;
                  }}
                  type="button"
                  role="option"
                  aria-selected={isSelected}
                  className={`nx-palette-item ${isSelected ? "is-active" : ""}`}
                  onMouseEnter={() => setActiveIndex(idx)}
                  onClick={() => {
                    entry.run();
                    onClose();
                  }}
                  {...axProps(`nx-palette-item-${entry.id}`, entry.label)}
                >
                  {entry.icon}
                  <span className="nx-palette-item-body">
                    <span className="nx-palette-item-label">{entry.label}</span>
                    {entry.snippet && (
                      <span className="nx-palette-item-snippet">{entry.snippet}</span>
                    )}
                  </span>
                </button>
              );
            })
          )}
        </div>
      </dialog>
    </div>
  );
};
