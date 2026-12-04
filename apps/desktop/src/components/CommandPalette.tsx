import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  FileDiff,
  Languages,
  MessageSquare,
  Monitor,
  MonitorSmartphone,
  Moon,
  Plus,
  Search,
  Settings,
  Sun,
  TerminalSquare,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import { useWkWebViewImeGuard } from "../lib/imeGuard";
import type { ThemePreference } from "../lib/useAppearance";
import type { SessionSummary } from "../lib/wireProtocol";
import type { InspectorTab } from "./TopHeaderBar";

export interface CommandPaletteProps {
  open: boolean;
  dict: Dictionary;
  sessions: SessionSummary[];
  onClose: () => void;
  onCreateSession: () => void;
  onSelectSession: (sessionId: string) => void;
  onOpenSettings: () => void;
  onOpenInspector: (tab: InspectorTab) => void;
  onToggleLocale: () => void;
  onSelectTheme: (mode: ThemePreference) => void;
}

interface PaletteEntry {
  id: string;
  group: "actions" | "appearance" | "threads";
  label: string;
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
  onOpenInspector,
  onToggleLocale,
  onSelectTheme,
}) => {
  const [query, setQuery] = useState("");
  const inputRef = useRef<HTMLInputElement | null>(null);
  const ime = useWkWebViewImeGuard();

  useEffect(() => {
    if (open) {
      setQuery("");
      requestAnimationFrame(() => inputRef.current?.focus());
    }
  }, [open]);

  const entries = useMemo<PaletteEntry[]>(() => {
    const base: PaletteEntry[] = [
      {
        id: "new-thread",
        group: "actions",
        label: dict.palette.actionNewThread,
        icon: <Plus size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />,
        run: onCreateSession,
      },
      {
        id: "open-settings",
        group: "actions",
        label: dict.palette.actionOpenSettings,
        icon: <Settings size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />,
        run: onOpenSettings,
      },
      {
        id: "open-diff",
        group: "actions",
        label: dict.palette.actionToggleDiff,
        icon: <FileDiff size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />,
        run: () => onOpenInspector("diff"),
      },
      {
        id: "open-terminal",
        group: "actions",
        label: dict.palette.actionToggleTerminal,
        icon: <TerminalSquare size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />,
        run: () => onOpenInspector("terminal"),
      },
      {
        id: "open-rwi",
        group: "actions",
        label: dict.palette.actionToggleRwi,
        icon: <MonitorSmartphone size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />,
        run: () => onOpenInspector("rwi"),
      },
      {
        id: "theme-auto",
        group: "appearance",
        label: dict.palette.actionThemeAuto,
        icon: <Monitor size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />,
        run: () => onSelectTheme("auto"),
      },
      {
        id: "theme-dark",
        group: "appearance",
        label: dict.palette.actionThemeDark,
        icon: <Moon size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />,
        run: () => onSelectTheme("dark"),
      },
      {
        id: "theme-light",
        group: "appearance",
        label: dict.palette.actionThemeLight,
        icon: <Sun size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />,
        run: () => onSelectTheme("light"),
      },
      {
        id: "toggle-locale",
        group: "appearance",
        label: dict.palette.actionSwitchLanguage,
        icon: <Languages size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />,
        run: onToggleLocale,
      },
    ];

    for (const s of sessions) {
      base.push({
        id: `thread-${s.session_id.toLowerCase().replace(/[^a-z0-9-]/g, "-")}`,
        group: "threads",
        label: s.title,
        icon: <MessageSquare size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />,
        run: () => onSelectSession(s.session_id),
      });
    }

    const q = query.trim().toLowerCase();
    if (!q) return base;
    return base.filter((e) => e.label.toLowerCase().includes(q));
  }, [
    dict,
    sessions,
    query,
    onCreateSession,
    onOpenSettings,
    onOpenInspector,
    onSelectTheme,
    onToggleLocale,
    onSelectSession,
  ]);

  if (!open) return null;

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
          <Search size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />
          <input
            ref={inputRef}
            type="search"
            value={query}
            placeholder={dict.palette.inputPlaceholder}
            className="nx-palette-input"
            onChange={(e) => setQuery(e.target.value)}
            onCompositionStart={ime.onCompositionStart}
            onCompositionUpdate={ime.onCompositionUpdate}
            onCompositionEnd={ime.onCompositionEnd}
            onKeyDown={(e) => {
              if (ime.shouldSuppressKeyDown(e)) {
                return;
              }
              if (e.key === "Escape") {
                e.preventDefault();
                onClose();
              } else if (e.key === "Enter" && entries.length > 0) {
                e.preventDefault();
                entries[0].run();
                onClose();
              }
            }}
            {...axProps("nx-palette-input-search", dict.palette.inputAria)}
          />
          <kbd className="nx-kbd">ESC</kbd>
        </div>

        <div className="nx-palette-results">
          {entries.length === 0 ? (
            <div className="nx-palette-empty">{dict.palette.empty}</div>
          ) : (
            entries.map((entry) => (
              <button
                key={entry.id}
                type="button"
                className="nx-palette-item"
                onClick={() => {
                  entry.run();
                  onClose();
                }}
                {...axProps(`nx-palette-item-${entry.id}`, entry.label)}
              >
                {entry.icon}
                <span>{entry.label}</span>
              </button>
            ))
          )}
        </div>
      </dialog>
    </div>
  );
};
