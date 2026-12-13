import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Check, ExternalLink, FileCode2, FileDiff, X } from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import { highlightUnifiedDiffLine } from "../lib/syntaxHighlight";
import type { StagedFileDiff } from "../lib/wireProtocol";

type StagedDiffHunk = StagedFileDiff["hunks"][number];
type StagedDiffLine = StagedDiffHunk["lines"][number];

export interface VirtualizedDiffPanelProps {
  dict: Dictionary;
  files: StagedFileDiff[];
  onHunkDecision: (
    fileKey: string,
    hunkId: string,
    disposition: "accepted" | "rejected"
  ) => void;
  onOpenFilePreview?: (filePath: string, line?: number) => void;
}

const HUNK_HEADER_HEIGHT = 34;
const DIFF_LINE_HEIGHT = 21;
const VIRTUAL_OVERSCAN = 18;
const DEFAULT_VIEWPORT_HEIGHT = 560;
const VIRTUALIZE_THRESHOLD_ROWS = 80;

type FlatDiffRow =
  | {
      kind: "hunk";
      key: string;
      hunk: StagedDiffHunk;
      top: number;
      height: number;
    }
  | {
      kind: "line";
      key: string;
      line: StagedDiffLine;
      filePath: string;
      top: number;
      height: number;
    };

function extractFirstTargetLine(file: StagedFileDiff): number | undefined {
  for (const hunk of file.hunks) {
    for (const line of hunk.lines) {
      if (line.kind === "add" && typeof line.newLine === "number" && line.newLine > 0) {
        return line.newLine;
      }
    }
    const match = hunk.header.match(/@@ -\d+(?:,\d+)? \+(\d+)/);
    if (match) {
      const parsed = Number(match[1]);
      if (Number.isFinite(parsed) && parsed > 0) return parsed;
    }
    for (const line of hunk.lines) {
      if (typeof line.newLine === "number" && line.newLine > 0) {
        return line.newLine;
      }
    }
  }
  return undefined;
}

function findRowIndexAtOffset(rows: FlatDiffRow[], offsetY: number): number {
  let lo = 0;
  let hi = rows.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (rows[mid].top + rows[mid].height < offsetY) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  return lo;
}

const MemoDiffLineRow: React.FC<{
  line: StagedDiffLine;
  filePath: string;
}> = React.memo(({ line, filePath }) => {
  const highlighted = useMemo(() => {
    const prefix = line.kind === "add" ? "+" : line.kind === "del" ? "-" : " ";
    return highlightUnifiedDiffLine(`${prefix}${line.content}`, filePath);
  }, [line.kind, line.content, filePath]);

  return (
    <div className={`nx-diff-line kind-${line.kind}`}>
      <span className="nx-diff-line-number" aria-hidden="true">
        {line.oldLine ?? ""}
      </span>
      <span className="nx-diff-line-number" aria-hidden="true">
        {line.newLine ?? ""}
      </span>
      <span className="nx-diff-prefix" aria-hidden="true">
        {highlighted.prefix || " "}
      </span>
      <code className="nx-diff-line-content">{highlighted.highlightedContent}</code>
    </div>
  );
});
MemoDiffLineRow.displayName = "MemoDiffLineRow";

export const VirtualizedDiffPanel: React.FC<VirtualizedDiffPanelProps> = React.memo(
  ({ dict, files, onHunkDecision, onOpenFilePreview }) => {
    const [selectedFileKey, setSelectedFileKey] = useState(files[0]?.fileKey ?? "");
    const scrollRef = useRef<HTMLDivElement | null>(null);
    const [scrollTop, setScrollTop] = useState(0);
    const [viewportHeight, setViewportHeight] = useState(DEFAULT_VIEWPORT_HEIGHT);

    const activeFile = useMemo(
      () => files.find((f) => f.fileKey === selectedFileKey) ?? files[0] ?? null,
      [files, selectedFileKey]
    );

    // Reset scroll position when switching active file
    useEffect(() => {
      setScrollTop(0);
      if (scrollRef.current) {
        scrollRef.current.scrollTop = 0;
      }
    }, [activeFile?.fileKey]);

    useEffect(() => {
      const el = scrollRef.current;
      if (!el) return;
      const measure = () => {
        if (el.clientHeight > 0) {
          setViewportHeight(el.clientHeight);
        }
      };
      measure();
      if (typeof ResizeObserver === "undefined") return;
      const ro = new ResizeObserver(measure);
      ro.observe(el);
      return () => ro.disconnect();
    }, [activeFile?.fileKey]);

    const handleScroll = useCallback((e: React.UIEvent<HTMLDivElement>) => {
      setScrollTop(e.currentTarget.scrollTop);
    }, []);

    const { rows, totalHeight } = useMemo(() => {
      if (!activeFile) return { rows: [] as FlatDiffRow[], totalHeight: 0 };
      const flat: FlatDiffRow[] = [];
      let y = 0;
      for (const hunk of activeFile.hunks) {
        flat.push({
          kind: "hunk",
          key: `hunk-${hunk.hunkId}`,
          hunk,
          top: y,
          height: HUNK_HEADER_HEIGHT,
        });
        y += HUNK_HEADER_HEIGHT;
        for (const line of hunk.lines) {
          flat.push({
            kind: "line",
            key: line.rowId,
            line,
            filePath: activeFile.path,
            top: y,
            height: DIFF_LINE_HEIGHT,
          });
          y += DIFF_LINE_HEIGHT;
        }
      }
      return { rows: flat, totalHeight: y };
    }, [activeFile]);

    const virtualWindow = useMemo(() => {
      if (rows.length <= VIRTUALIZE_THRESHOLD_ROWS) {
        return {
          startIndex: 0,
          endIndex: rows.length,
          topSpacer: 0,
          bottomSpacer: 0,
          virtualized: false,
        };
      }
      const firstVisible = findRowIndexAtOffset(rows, scrollTop);
      const lastVisible = findRowIndexAtOffset(rows, scrollTop + viewportHeight);
      const startIndex = Math.max(0, firstVisible - VIRTUAL_OVERSCAN);
      const endIndex = Math.min(rows.length, lastVisible + VIRTUAL_OVERSCAN + 1);
      const topSpacer = startIndex > 0 ? rows[startIndex].top : 0;
      const lastRendered = endIndex > 0 ? rows[endIndex - 1] : null;
      const bottomSpacer = lastRendered
        ? Math.max(0, totalHeight - (lastRendered.top + lastRendered.height))
        : 0;
      return {
        startIndex,
        endIndex,
        topSpacer,
        bottomSpacer,
        virtualized: true,
      };
    }, [rows, scrollTop, viewportHeight, totalHeight]);

    if (files.length === 0 || !activeFile) {
      return (
        <div className="nx-inspector-empty">
          <FileDiff size={22} strokeWidth={1.6} aria-hidden="true" focusable="false" />
          <p className="nx-inspector-empty-title">{dict.inspector.diffEmptyTitle}</p>
          <p className="nx-inspector-empty-sub">{dict.inspector.diffEmptySubtitle}</p>
        </div>
      );
    }

    const isEn = dict.inspector.diffAccept === "Accept";
    const previewBtnLabel = isEn ? "Open Source" : "预览源码";
    const visibleRows = rows.slice(virtualWindow.startIndex, virtualWindow.endIndex);

    return (
      <div className="nx-diff-pane">
        <div
          role="tablist"
          className="nx-diff-file-tabs"
          {...axProps("nx-diff-tablist-files", dict.inspector.tabDiff)}
        >
          {files.map((file) => {
            const selected = file.fileKey === activeFile.fileKey;
            return (
              <button
                key={file.fileKey}
                type="button"
                role="tab"
                aria-selected={selected}
                className={`nx-diff-file-tab ${selected ? "is-selected" : ""}`}
                title={
                  onOpenFilePreview
                    ? `${file.path} · ${dict.canvas.openFilePreviewAria(file.path)}`
                    : file.path
                }
                onClick={() => setSelectedFileKey(file.fileKey)}
                onDoubleClick={() => onOpenFilePreview?.(file.path, extractFirstTargetLine(file))}
                {...axProps(`nx-diff-tab-file-${file.fileKey}`, file.path)}
              >
                <span>{file.path.split("/").pop()}</span>
                <span className="nx-diff-stat-add">+{file.additions}</span>
                <span className="nx-diff-stat-del">-{file.deletions}</span>
              </button>
            );
          })}
        </div>

        <div
          className="nx-diff-active-file-bar"
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: "8px",
            padding: "6px 10px",
            borderBottom: "1px solid var(--nx-border)",
            background: "color-mix(in srgb, var(--nx-surface-subtle) 65%, transparent)",
            minWidth: 0,
          }}
        >
          {onOpenFilePreview ? (
            <button
              type="button"
              className="nx-diff-file-path-btn"
              title={dict.canvas.openFilePreviewAria(
                activeFile.path,
                extractFirstTargetLine(activeFile)
              )}
              aria-label={dict.canvas.openFilePreviewAria(
                activeFile.path,
                extractFirstTargetLine(activeFile)
              )}
              onClick={() => onOpenFilePreview(activeFile.path, extractFirstTargetLine(activeFile))}
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: "6px",
                minWidth: 0,
                flex: 1,
                padding: 0,
                border: "none",
                background: "transparent",
                color: "var(--nx-fg-secondary)",
                fontFamily: "var(--nx-font-mono)",
                fontSize: "11px",
                textAlign: "left",
                cursor: "pointer",
              }}
            >
              <FileCode2 size={12} strokeWidth={1.85} aria-hidden="true" style={{ flexShrink: 0 }} />
              <span
                className="nx-mono-path"
                style={{
                  minWidth: 0,
                  overflow: "hidden",
                  textOverflow: "ellipsis",
                  whiteSpace: "nowrap",
                }}
              >
                {activeFile.path}
              </span>
            </button>
          ) : (
            <span
              className="nx-mono-path"
              title={activeFile.path}
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: "6px",
                minWidth: 0,
                flex: 1,
                fontSize: "11px",
                color: "var(--nx-fg-muted)",
                overflow: "hidden",
                textOverflow: "ellipsis",
                whiteSpace: "nowrap",
              }}
            >
              <FileCode2 size={12} strokeWidth={1.85} aria-hidden="true" style={{ flexShrink: 0 }} />
              <span>{activeFile.path}</span>
            </span>
          )}

          {onOpenFilePreview && (
            <button
              type="button"
              className="nx-mini-btn"
              title={dict.canvas.openFilePreviewAria(
                activeFile.path,
                extractFirstTargetLine(activeFile)
              )}
              onClick={() => onOpenFilePreview(activeFile.path, extractFirstTargetLine(activeFile))}
              {...axProps(
                "nx-diff-btn-preview-source",
                dict.canvas.openFilePreviewAria(activeFile.path, extractFirstTargetLine(activeFile))
              )}
            >
              <ExternalLink size={11} strokeWidth={1.85} aria-hidden="true" />
              <span>{previewBtnLabel}</span>
            </button>
          )}
        </div>

        <div
          ref={scrollRef}
          className="nx-diff-body"
          data-virtualized={virtualWindow.virtualized ? "true" : "false"}
          data-total-rows={rows.length}
          data-rendered-rows={visibleRows.length}
          onScroll={handleScroll}
        >
          {virtualWindow.topSpacer > 0 && (
            <div
              className="nx-diff-virtual-spacer"
              style={{ height: `${virtualWindow.topSpacer}px` }}
              aria-hidden="true"
            />
          )}
          <div className="nx-diff-lines">
            {visibleRows.map((row) => {
              if (row.kind === "hunk") {
                const { hunk } = row;
                const slug = hunk.hunkId.toLowerCase().replace(/[^a-z0-9-]/g, "-");
                const statusText =
                  hunk.disposition === "accepted"
                    ? dict.inspector.diffAccepted
                    : hunk.disposition === "rejected"
                      ? dict.inspector.diffRejected
                      : dict.inspector.diffPending;
                return (
                  <div key={row.key} className="nx-diff-hunk-bar">
                    <code className="nx-diff-hunk-header">{hunk.header}</code>
                    <div className="nx-diff-hunk-actions">
                      <span className={`nx-hunk-badge is-${hunk.disposition}`}>{statusText}</span>
                      <button
                        type="button"
                        className="nx-mini-btn"
                        onClick={() => onHunkDecision(activeFile.fileKey, hunk.hunkId, "accepted")}
                        {...axProps(
                          `nx-diff-btn-accept-${slug}`,
                          `${dict.inspector.diffAccept} ${hunk.hunkId}`
                        )}
                      >
                        <Check size={11} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                        <span>{dict.inspector.diffAccept}</span>
                      </button>
                      <button
                        type="button"
                        className="nx-mini-btn"
                        onClick={() => onHunkDecision(activeFile.fileKey, hunk.hunkId, "rejected")}
                        {...axProps(
                          `nx-diff-btn-reject-${slug}`,
                          `${dict.inspector.diffReject} ${hunk.hunkId}`
                        )}
                      >
                        <X size={11} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                        <span>{dict.inspector.diffReject}</span>
                      </button>
                    </div>
                  </div>
                );
              }
              return <MemoDiffLineRow key={row.key} line={row.line} filePath={row.filePath} />;
            })}
          </div>
          {virtualWindow.bottomSpacer > 0 && (
            <div
              className="nx-diff-virtual-spacer"
              style={{ height: `${virtualWindow.bottomSpacer}px` }}
              aria-hidden="true"
            />
          )}
        </div>
      </div>
    );
  }
);
VirtualizedDiffPanel.displayName = "VirtualizedDiffPanel";
