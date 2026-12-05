import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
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

interface TooltipCoords {
  top: number;
  left: number;
}

const TOOLTIP_WIDTH = 224;
const VIEWPORT_PAD = 12;

export const SessionMinimap: React.FC<SessionMinimapProps> = ({
  dict,
  entries,
  activeId,
  onSelectEntry,
}) => {
  const [hoveredId, setHoveredId] = useState<string | null>(null);
  const [tooltipCoords, setTooltipCoords] = useState<TooltipCoords | null>(null);
  const [scrubbing, setScrubbing] = useState(false);

  const trackRef = useRef<HTMLDivElement | null>(null);
  const scrubbingRef = useRef(false);
  const lastScrubbedIdRef = useRef<string | null>(null);

  const maxWeight = useMemo(() => {
    let max = 160;
    for (const entry of entries) {
      const weight = entry.charCount + entry.toolCount * 180;
      if (weight > max) max = weight;
    }
    return max;
  }, [entries]);

  const computeTooltipPosition = useCallback((anchorEl: Element | null): TooltipCoords | null => {
    if (!anchorEl || typeof window === "undefined") return null;
    const itemRect = anchorEl.getBoundingClientRect();
    const trackRect = trackRef.current?.getBoundingClientRect();
    const vw = window.innerWidth || 1280;
    const vh = window.innerHeight || 800;

    const anchorRight = trackRect ? Math.max(trackRect.right, itemRect.right) : itemRect.right;
    const left = Math.max(VIEWPORT_PAD, Math.min(anchorRight + 12, vw - TOOLTIP_WIDTH - VIEWPORT_PAD));
    const centerY = itemRect.top + itemRect.height / 2;
    const top = Math.max(48, Math.min(centerY, vh - 56));
    return { top, left };
  }, []);

  const showTooltipForElement = useCallback(
    (entryId: string, anchorEl: Element | null) => {
      setHoveredId(entryId);
      const pos = computeTooltipPosition(anchorEl);
      if (pos) setTooltipCoords(pos);
    },
    [computeTooltipPosition]
  );

  const resolveScrubHit = useCallback(
    (clientY: number): { entry: SessionMinimapEntry; anchorEl: Element | null } | null => {
      if (entries.length === 0) return null;
      const track = trackRef.current;
      if (!track) return { entry: entries[0], anchorEl: null };

      const tickNodes = Array.from(track.querySelectorAll<HTMLElement>("[data-minimap-entry-id]"));
      if (tickNodes.length > 0) {
        let bestNode: HTMLElement | null = null;
        let bestDist = Number.POSITIVE_INFINITY;
        for (const node of tickNodes) {
          const rect = node.getBoundingClientRect();
          if (rect.height > 0 && clientY >= rect.top && clientY <= rect.bottom) {
            bestNode = node;
            break;
          }
          const mid = rect.top + rect.height / 2;
          const dist = Math.abs(clientY - mid);
          if (dist < bestDist) {
            bestDist = dist;
            bestNode = node;
          }
        }
        const hitId = bestNode?.dataset.minimapEntryId;
        if (hitId) {
          const matched = entries.find((entry) => entry.id === hitId);
          if (matched) {
            return { entry: matched, anchorEl: bestNode };
          }
        }
      }

      const trackRect = track.getBoundingClientRect();
      if (trackRect.height > 0) {
        const ratio = Math.max(0, Math.min(1, (clientY - trackRect.top) / trackRect.height));
        const idx = Math.min(entries.length - 1, Math.floor(ratio * entries.length));
        return { entry: entries[idx], anchorEl: track };
      }
      return { entry: entries[0], anchorEl: track };
    },
    [entries]
  );

  useEffect(() => {
    if (!hoveredId) return;
    if (!entries.some((entry) => entry.id === hoveredId)) {
      setHoveredId(null);
      setTooltipCoords(null);
    }
  }, [entries, hoveredId]);

  if (entries.length === 0) return null;

  const resolveRoleLabel = (kind: SessionMinimapEntry["kind"]): string => {
    if (kind === "user") return dict.minimap.roleUser;
    if (kind === "tools") return dict.minimap.roleTools;
    return dict.minimap.roleAssistant;
  };

  const handleTrackPointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    try {
      event.currentTarget.setPointerCapture?.(event.pointerId);
    } catch {
      // ignore synthetic pointer events in tests
    }
    scrubbingRef.current = true;
    setScrubbing(true);

    const hit = resolveScrubHit(event.clientY);
    if (hit) {
      lastScrubbedIdRef.current = hit.entry.id;
      showTooltipForElement(hit.entry.id, hit.anchorEl);
      onSelectEntry(hit.entry.id);
    }
  };

  const handleTrackPointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!scrubbingRef.current) return;
    const hit = resolveScrubHit(event.clientY);
    if (!hit) return;
    showTooltipForElement(hit.entry.id, hit.anchorEl);
    if (hit.entry.id !== lastScrubbedIdRef.current) {
      lastScrubbedIdRef.current = hit.entry.id;
      onSelectEntry(hit.entry.id);
    }
  };

  const finishScrubbing = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!scrubbingRef.current) return;
    try {
      if (event.currentTarget.hasPointerCapture?.(event.pointerId)) {
        event.currentTarget.releasePointerCapture?.(event.pointerId);
      }
    } catch {
      // ignore synthetic pointer events in tests
    }
    scrubbingRef.current = false;
    lastScrubbedIdRef.current = null;
    setScrubbing(false);
  };

  const hoveredEntry = hoveredId ? entries.find((entry) => entry.id === hoveredId) ?? null : null;

  return (
    <nav
      className={`nx-session-minimap ${scrubbing ? "is-scrubbing" : ""}`}
      {...axProps("nx-session-minimap-rail", dict.minimap.navAria)}
      onMouseLeave={() => {
        if (!scrubbingRef.current) {
          setHoveredId(null);
          setTooltipCoords(null);
        }
      }}
    >
      <div
        ref={trackRef}
        className={`nx-minimap-track ${scrubbing ? "is-scrubbing" : ""}`}
        role="list"
        onPointerDown={handleTrackPointerDown}
        onPointerMove={handleTrackPointerMove}
        onPointerUp={finishScrubbing}
        onPointerCancel={finishScrubbing}
        style={{
          touchAction: "none",
          userSelect: "none",
          cursor: scrubbing ? "grabbing" : "grab",
        }}
      >
        {entries.map((entry) => {
          const isActive = activeId === entry.id;
          const weight = entry.charCount + entry.toolCount * 180;
          const ratio = Math.min(1, Math.max(0.22, Math.sqrt(weight / maxWeight)));
          const barWidthPx = Math.round(6 + ratio * 11);
          const roleLabel = resolveRoleLabel(entry.kind);
          const isToolHeavy = entry.kind === "tools" || entry.toolCount >= 2;

          return (
            <div key={entry.id} className="nx-minimap-item" role="listitem">
              <button
                type="button"
                data-minimap-entry-id={entry.id}
                className={`nx-minimap-tick is-${entry.kind} ${isToolHeavy ? "is-tool-heavy" : ""} ${
                  isActive ? "is-active" : ""
                } ${entry.streaming ? "is-streaming" : ""}`}
                aria-current={isActive ? "step" : undefined}
                aria-label={dict.minimap.jumpAria(entry.turnIndex, roleLabel)}
                onMouseEnter={(e) => showTooltipForElement(entry.id, e.currentTarget)}
                onFocus={(e) => showTooltipForElement(entry.id, e.currentTarget)}
                onBlur={() => {
                  if (!scrubbingRef.current) {
                    setHoveredId((prev) => (prev === entry.id ? null : prev));
                  }
                }}
                onClick={() => onSelectEntry(entry.id)}
              >
                <span
                  className="nx-minimap-bar"
                  style={{ width: isActive ? "18px" : `${barWidthPx}px` }}
                  aria-hidden="true"
                />
              </button>
            </div>
          );
        })}
      </div>

      {hoveredEntry &&
        tooltipCoords &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            className="nx-minimap-tooltip is-portaled"
            role="tooltip"
            style={{
              position: "fixed",
              top: `${tooltipCoords.top}px`,
              left: `${tooltipCoords.left}px`,
              transform: "translateY(-50%)",
              zIndex: 9500,
              pointerEvents: "none",
            }}
          >
            <div className="nx-minimap-tooltip-head">
              <span className={`nx-minimap-role-dot is-${hoveredEntry.kind}`} aria-hidden="true" />
              <span className="nx-minimap-tooltip-turn">
                {dict.minimap.turnLabel(hoveredEntry.turnIndex)}
              </span>
              <span className="nx-minimap-tooltip-role">{resolveRoleLabel(hoveredEntry.kind)}</span>
              {hoveredEntry.streaming && (
                <span className="nx-minimap-tooltip-live">{dict.minimap.streamingLabel}</span>
              )}
            </div>
            <div className="nx-minimap-tooltip-meta">
              {hoveredEntry.charCount > 0 && (
                <span>{dict.minimap.charCount(hoveredEntry.charCount)}</span>
              )}
              {hoveredEntry.toolCount > 0 && (
                <span>{dict.minimap.toolCount(hoveredEntry.toolCount)}</span>
              )}
            </div>
            {hoveredEntry.preview && (
              <div className="nx-minimap-tooltip-preview">{hoveredEntry.preview}</div>
            )}
          </div>,
          document.body
        )}
    </nav>
  );
};
