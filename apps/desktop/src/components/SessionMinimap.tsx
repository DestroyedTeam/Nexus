import React, { useMemo, useState } from "react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";

export interface SessionMinimapEntry {
  id: string;
  turnIndex: number;
  kind: "user" | "assistant" | "tools";
  charCount: number;
  toolCount: number;
  preview: string;
  streaming?: boolean;
}

export interface SessionMinimapProps {
  dict: Dictionary;
  entries: SessionMinimapEntry[];
  activeId: string | null;
  onSelectEntry: (id: string) => void;
}

export const SessionMinimap: React.FC<SessionMinimapProps> = ({
  dict,
  entries,
  activeId,
  onSelectEntry,
}) => {
  const [hoveredId, setHoveredId] = useState<string | null>(null);

  const maxWeight = useMemo(() => {
    let max = 160;
    for (const entry of entries) {
      const weight = entry.charCount + entry.toolCount * 180;
      if (weight > max) max = weight;
    }
    return max;
  }, [entries]);

  if (entries.length === 0) return null;

  const resolveRoleLabel = (kind: SessionMinimapEntry["kind"]): string => {
    if (kind === "user") return dict.minimap.roleUser;
    if (kind === "tools") return dict.minimap.roleTools;
    return dict.minimap.roleAssistant;
  };

  return (
    <nav
      className="nx-session-minimap"
      {...axProps("nx-session-minimap-rail", dict.minimap.navAria)}
      onMouseLeave={() => setHoveredId(null)}
    >
      <div className="nx-minimap-track" role="list">
        {entries.map((entry) => {
          const isActive = activeId === entry.id;
          const isHovered = hoveredId === entry.id;
          const weight = entry.charCount + entry.toolCount * 180;
          const ratio = Math.min(1, Math.max(0.22, Math.sqrt(weight / maxWeight)));
          const barWidthPx = Math.round(6 + ratio * 11);
          const roleLabel = resolveRoleLabel(entry.kind);
          const isToolHeavy = entry.kind === "tools" || entry.toolCount >= 2;

          return (
            <div key={entry.id} className="nx-minimap-item" role="listitem">
              <button
                type="button"
                className={`nx-minimap-tick is-${entry.kind} ${isToolHeavy ? "is-tool-heavy" : ""} ${
                  isActive ? "is-active" : ""
                } ${entry.streaming ? "is-streaming" : ""}`}
                aria-current={isActive ? "step" : undefined}
                aria-label={dict.minimap.jumpAria(entry.turnIndex, roleLabel)}
                onMouseEnter={() => setHoveredId(entry.id)}
                onFocus={() => setHoveredId(entry.id)}
                onBlur={() => setHoveredId((prev) => (prev === entry.id ? null : prev))}
                onClick={() => onSelectEntry(entry.id)}
              >
                <span
                  className="nx-minimap-bar"
                  style={{ width: isActive ? "18px" : `${barWidthPx}px` }}
                  aria-hidden="true"
                />
              </button>

              {isHovered && (
                <div className="nx-minimap-tooltip" role="tooltip">
                  <div className="nx-minimap-tooltip-head">
                    <span className={`nx-minimap-role-dot is-${entry.kind}`} aria-hidden="true" />
                    <span className="nx-minimap-tooltip-turn">
                      {dict.minimap.turnLabel(entry.turnIndex)}
                    </span>
                    <span className="nx-minimap-tooltip-role">{roleLabel}</span>
                    {entry.streaming && (
                      <span className="nx-minimap-tooltip-live">{dict.minimap.streamingLabel}</span>
                    )}
                  </div>
                  <div className="nx-minimap-tooltip-meta">
                    {entry.charCount > 0 && <span>{dict.minimap.charCount(entry.charCount)}</span>}
                    {entry.toolCount > 0 && <span>{dict.minimap.toolCount(entry.toolCount)}</span>}
                  </div>
                  {entry.preview && <div className="nx-minimap-tooltip-preview">{entry.preview}</div>}
                </div>
              )}
            </div>
          );
        })}
      </div>
    </nav>
  );
};
