import React, { useMemo, useState } from "react";
import { Check, FileDiff, X } from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import type { StagedFileDiff } from "../lib/wireProtocol";

export interface VirtualizedDiffPanelProps {
  dict: Dictionary;
  files: StagedFileDiff[];
  onHunkDecision: (
    fileKey: string,
    hunkId: string,
    disposition: "accepted" | "rejected"
  ) => void;
}

export const VirtualizedDiffPanel: React.FC<VirtualizedDiffPanelProps> = ({
  dict,
  files,
  onHunkDecision,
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
              onClick={() => setSelectedFileKey(file.fileKey)}
              {...axProps(`nx-diff-tab-file-${file.fileKey}`, file.path)}
            >
              <span>{file.path.split("/").pop()}</span>
              <span className="nx-diff-stat-add">+{file.additions}</span>
              <span className="nx-diff-stat-del">-{file.deletions}</span>
            </button>
          );
        })}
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
                  <div key={line.rowId} className={`nx-diff-line kind-${line.kind}`}>
                    <code>{line.content}</code>
                  </div>
                ))}
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
};
