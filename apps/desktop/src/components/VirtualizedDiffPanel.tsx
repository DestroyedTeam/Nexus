import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  Check,
  CheckCheck,
  FileDiff,
  GitPullRequest,
  ShieldCheck,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { DiffLineRow, StagedFileDiff } from "../data/workbenchCatalog";

export interface VirtualizedDiffPanelProps {
  files: StagedFileDiff[];
  prNumber: number;
  prChecks: "passing" | "running";
  onHunkDecision: (
    fileKey: string,
    hunkId: string,
    disposition: "accepted" | "rejected"
  ) => void;
}

interface FlattenedVirtualRow {
  key: string;
  type: "hunk_bar" | "code_line";
  hunkId: string;
  header?: string;
  riskNote?: string;
  disposition?: "pending" | "accepted" | "rejected";
  line?: DiffLineRow;
}

const ROW_HEIGHT_PX = 26;
const VIEWPORT_BUFFER_ROWS = 14;

export const VirtualizedDiffPanel: React.FC<VirtualizedDiffPanelProps> = ({
  files,
  prNumber,
  prChecks,
  onHunkDecision,
}) => {
  const [selectedFileKey, setSelectedFileKey] = useState(files[0]?.fileKey ?? "uds-client");
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(320);
  const [stressMode, setStressMode] = useState(false);
  const viewportRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const vp = viewportRef.current;
    if (!vp || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver((entries) => {
      for (const entry of entries) {
        if (entry.contentRect.height > 40) {
          setViewportHeight(entry.contentRect.height);
        }
      }
    });
    ro.observe(vp);
    return () => ro.disconnect();
  }, []);

  const activeFile = useMemo(
    () => files.find((f) => f.fileKey === selectedFileKey) ?? files[0],
    [files, selectedFileKey]
  );

  const flattenedRows = useMemo<FlattenedVirtualRow[]>(() => {
    if (!activeFile) return [];
    const rows: FlattenedVirtualRow[] = [];
    for (const hunk of activeFile.hunks) {
      rows.push({
        key: `bar-${hunk.hunkId}`,
        type: "hunk_bar",
        hunkId: hunk.hunkId,
        header: hunk.header,
        riskNote: hunk.riskNote,
        disposition: hunk.disposition,
      });
      for (const line of hunk.lines) {
        rows.push({
          key: `${hunk.hunkId}-${line.rowId}`,
          type: "code_line",
          hunkId: hunk.hunkId,
          disposition: hunk.disposition,
          line,
        });
      }
    }
    if (stressMode) {
      for (let i = 1; i <= 1500; i++) {
        rows.push({
          key: `virtual-stress-${i}`,
          type: "code_line",
          hunkId: "stress",
          disposition: "pending",
          line: {
            rowId: `vs-${i}`,
            kind: i % 5 === 0 ? "add" : "context",
            oldLine: i % 5 === 0 ? null : 300 + i,
            newLine: 300 + i,
            hashlineTag: `${300 + i}#v${(i * 17).toString(16).slice(0, 3)}`,
            content:
              i % 5 === 0
                ? `+   assert_eq!(wire_seq_${i}, expected_cas_rev); // 2PC verified`
                : `    let frame_${i} = WireFrame::try_decode(&mut read_buf)?;`,
          },
        });
      }
    }
    return rows;
  }, [activeFile, stressMode]);

  const totalHeight = flattenedRows.length * ROW_HEIGHT_PX;
  const startIndex = Math.max(0, Math.floor(scrollTop / ROW_HEIGHT_PX) - VIEWPORT_BUFFER_ROWS);
  const visibleCount = Math.ceil(viewportHeight / ROW_HEIGHT_PX) + VIEWPORT_BUFFER_ROWS * 2;
  const endIndex = Math.min(flattenedRows.length, startIndex + visibleCount);
  const visibleSlice = flattenedRows.slice(startIndex, endIndex);
  const topSpacer = startIndex * ROW_HEIGHT_PX;
  const bottomSpacer = Math.max(0, (flattenedRows.length - endIndex) * ROW_HEIGHT_PX);

  const handleTabKeyDown = (e: React.KeyboardEvent<HTMLButtonElement>, idx: number) => {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    e.preventDefault();
    const nextIdx =
      e.key === "ArrowRight"
        ? (idx + 1) % files.length
        : (idx - 1 + files.length) % files.length;
    setSelectedFileKey(files[nextIdx].fileKey);
    setScrollTop(0);
    const btn = e.currentTarget.parentElement?.children.item(nextIdx) as HTMLElement | null;
    btn?.focus();
  };

  return (
    <section
      role="region"
      className="nx-dock-card nx-diff-card"
      {...axProps(
        "nx-diff-region-viewer",
        "Virtualized 2PC CAS Code Diff Review and PR Checks Panel"
      )}
    >
      <header className="nx-dock-header">
        <div className="nx-dock-title-group">
          <FileDiff size={14} className="nx-accent-text" aria-hidden="true" focusable="false" />
          <span className="nx-dock-title">2PC CAS Diff Review</span>
          <span className="nx-pr-pill">
            <GitPullRequest size={11} aria-hidden="true" focusable="false" />
            PR #{prNumber} · {prChecks === "passing" ? "Checks Green" : "Checks Running"}
          </span>
        </div>

        <div className="nx-dock-actions">
          <button
            type="button"
            aria-pressed={stressMode}
            className="nx-ghost-btn"
            onClick={() => setStressMode((s) => !s)}
            {...axProps(
              "nx-diff-btn-toggle-virtual-stress",
              `Toggle 1500-Line Virtualization Stress Benchmark (${flattenedRows.length} rows)`
            )}
          >
            <span>{flattenedRows.length} rows (Virtualized)</span>
          </button>
        </div>
      </header>

      {/* Strict role="tablist" -> direct button[role="tab"] children + roving ArrowLeft/Right */}
      <div
        role="tablist"
        className="nx-file-tablist"
        {...axProps("nx-diff-tablist-files", "Staged Modified Files")}
      >
        {files.map((file, idx) => {
          const selected = file.fileKey === activeFile?.fileKey;
          return (
            <button
              key={file.fileKey}
              type="button"
              role="tab"
              aria-selected={selected}
              tabIndex={selected ? 0 : -1}
              aria-controls={selected ? `nx-diff-panel-file-${file.fileKey}` : undefined}
              className={`nx-file-tab ${selected ? "is-selected" : ""}`}
              onClick={() => {
                setSelectedFileKey(file.fileKey);
                setScrollTop(0);
              }}
              onKeyDown={(e) => handleTabKeyDown(e, idx)}
              {...axProps(
                `nx-diff-tab-file-${file.fileKey}`,
                `Diff file ${file.path}, +${file.additions} -${file.deletions}`
              )}
            >
              <span className="nx-tab-filename">{file.path.split("/").pop()}</span>
              <span className="nx-diff-stat-add">+{file.additions}</span>
              <span className="nx-diff-stat-del">-{file.deletions}</span>
            </button>
          );
        })}
      </div>

      {activeFile && (
        <div
          role="tabpanel"
          aria-labelledby={`nx-diff-tab-file-${activeFile.fileKey}`}
          tabIndex={0}
          className="nx-diff-tabpanel"
          {...axProps(
            `nx-diff-panel-file-${activeFile.fileKey}`,
            `Unified Diff Hunks for ${activeFile.path}`
          )}
        >
          <div className="nx-diff-meta-strip">
            <span className="nx-mono-tag">
              blake3: {activeFile.preBlake3.slice(0, 8)} → {activeFile.postBlake3.slice(0, 8)}
            </span>
            <span className="nx-lsp-pill">
              <ShieldCheck size={11} aria-hidden="true" focusable="false" />
              LSP: {activeFile.lspStatus}
            </span>
          </div>

          <div
            ref={viewportRef}
            className="nx-diff-viewport"
            onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
          >
            <div style={{ height: `${totalHeight}px`, position: "relative" }}>
              <div style={{ transform: `translateY(${topSpacer}px)` }}>
                {visibleSlice.map((row) => {
                  if (row.type === "hunk_bar") {
                    const hunkSlug = row.hunkId.toLowerCase().replace(/[^a-z0-9-]/g, "-");
                    return (
                      <div key={row.key} className="nx-hunk-toolbar">
                        <span className="nx-hunk-header-code">{row.header}</span>
                        <div className="nx-hunk-btn-cluster">
                          <span className={`nx-hunk-status is-${row.disposition}`}>
                            {row.disposition === "accepted" && (
                              <CheckCheck size={11} aria-hidden="true" focusable="false" />
                            )}
                            {row.disposition}
                          </span>
                          <button
                            type="button"
                            className="nx-hunk-accept-btn"
                            onClick={() =>
                              onHunkDecision(activeFile.fileKey, row.hunkId, "accepted")
                            }
                            {...axProps(
                              `nx-diff-btn-accept-${hunkSlug}`,
                              `Accept Diff Hunk ${row.hunkId} in ${activeFile.path}`
                            )}
                          >
                            <Check size={11} aria-hidden="true" focusable="false" />
                            <span>Accept</span>
                          </button>
                          <button
                            type="button"
                            className="nx-hunk-reject-btn"
                            onClick={() =>
                              onHunkDecision(activeFile.fileKey, row.hunkId, "rejected")
                            }
                            {...axProps(
                              `nx-diff-btn-reject-${hunkSlug}`,
                              `Reject Diff Hunk ${row.hunkId} in ${activeFile.path}`
                            )}
                          >
                            <X size={11} aria-hidden="true" focusable="false" />
                            <span>Reject</span>
                          </button>
                        </div>
                      </div>
                    );
                  }

                  const ln = row.line!;
                  return (
                    <div key={row.key} className={`nx-diff-row kind-${ln.kind}`}>
                      <span className="nx-gutter-hash" aria-hidden="true">
                        {ln.hashlineTag}
                      </span>
                      <code className="nx-diff-code">{ln.content}</code>
                    </div>
                  );
                })}
              </div>
              {bottomSpacer > 0 && <div style={{ height: `${bottomSpacer}px` }} aria-hidden="true" />}
            </div>
          </div>
        </div>
      )}
    </section>
  );
};
