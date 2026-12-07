import React, { useMemo, useState } from "react";
import { Check, ExternalLink, FileCode2, FileDiff, X } from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import { highlightUnifiedDiffLine } from "../lib/syntaxHighlight";
import type { StagedFileDiff } from "../lib/wireProtocol";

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

export const VirtualizedDiffPanel: React.FC<VirtualizedDiffPanelProps> = ({
  dict,
  files,
  onHunkDecision,
  onOpenFilePreview,
}) => {
  const [selectedFileKey, setSelectedFileKey] = useState(files[0]?.fileKey ?? "");

  const activeFile = useMemo(
    () => files.find((f) => f.fileKey === selectedFileKey) ?? files[0] ?? null,
    [files, selectedFileKey]
  );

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
            title={dict.canvas.openFilePreviewAria(activeFile.path, extractFirstTargetLine(activeFile))}
            aria-label={dict.canvas.openFilePreviewAria(activeFile.path, extractFirstTargetLine(activeFile))}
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
            title={dict.canvas.openFilePreviewAria(activeFile.path, extractFirstTargetLine(activeFile))}
            onClick={() => onOpenFilePreview(activeFile.path, extractFirstTargetLine(activeFile))}
            {...axProps("nx-diff-btn-preview-source", dict.canvas.openFilePreviewAria(activeFile.path, extractFirstTargetLine(activeFile)))}
          >
            <ExternalLink size={11} strokeWidth={1.85} aria-hidden="true" />
            <span>{previewBtnLabel}</span>
          </button>
        )}
      </div>

      <div className="nx-diff-body">
        {activeFile.hunks.map((hunk) => {
          const slug = hunk.hunkId.toLowerCase().replace(/[^a-z0-9-]/g, "-");
          const statusText =
            hunk.disposition === "accepted"
              ? dict.inspector.diffAccepted
              : hunk.disposition === "rejected"
                ? dict.inspector.diffRejected
                : dict.inspector.diffPending;
          return (
            <div key={hunk.hunkId} className="nx-diff-hunk">
              <div className="nx-diff-hunk-bar">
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
              <div className="nx-diff-lines">
                {hunk.lines.map((line) => (
                  (() => {
                    const prefix = line.kind === "add" ? "+" : line.kind === "del" ? "-" : " ";
                    const highlighted = highlightUnifiedDiffLine(`${prefix}${line.content}`, activeFile.path);
                    return (
                      <div key={line.rowId} className={`nx-diff-line kind-${line.kind}`}>
                        <span className="nx-diff-line-number" aria-hidden="true">
                          {line.oldLine ?? ""}
                        </span>
                        <span className="nx-diff-line-number" aria-hidden="true">
                          {line.newLine ?? ""}
                        </span>
                        <span className="nx-diff-prefix" aria-hidden="true">{highlighted.prefix || " "}</span>
                        <code className="nx-diff-line-content">{highlighted.highlightedContent}</code>
                      </div>
                    );
                  })()
                ))}
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
};
