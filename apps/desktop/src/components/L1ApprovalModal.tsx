import React, { useEffect, useMemo, useRef } from "react";
import { CheckCircle2, MessageSquare, ShieldAlert, ShieldCheck, X, XCircle } from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import { extractUnifiedDiffPath, highlightUnifiedDiffLine } from "../lib/syntaxHighlight";
import type { ApprovalDecision, ApprovalRequest } from "../lib/wireProtocol";

export interface L1ApprovalModalProps {
  dict: Dictionary;
  request: ApprovalRequest | null;
  sessionTitle?: string;
  onResolve: (approvalId: string, decision: ApprovalDecision) => Promise<void>;
  onDismissModal: () => void;
}

const SHELL_TOOL_NAMES = new Set([
  "pty_exec",
  "shell_exec",
  "bash",
  "sh",
  "zsh",
  "exec_command",
  "run_command",
  "terminal_exec",
]);

const FILE_EDIT_TOOL_NAMES = new Set([
  "fs_write",
  "fs_edit",
  "fs_edit_cas",
  "fs_delete",
  "fs_remove",
  "fs_rename",
  "apply_patch",
  "write_file",
  "edit_file",
  "patch_file",
  "file_op",
  "file_batch",
]);

function isComputerUseTool(toolName: string): boolean {
  return (
    toolName.startsWith("computer_") ||
    toolName.startsWith("computer.") ||
    toolName.includes("computer_use") ||
    toolName.startsWith("rwi_")
  );
}

function parseRawApprovalJargon(summary: string): {
  kind: "outside_workspace" | "compound_shell" | "tool_requires_approval";
  toolName?: string;
  detail?: string;
} | null {
  const trimmed = summary.trim();
  if (!trimmed) return null;

  const outsideMatch = /^`?([a-z0-9_.:-]+)`?\s+targets a path outside the workspace\b/i.exec(trimmed);
  if (outsideMatch) {
    return {
      kind: "outside_workspace",
      toolName: outsideMatch[1].toLowerCase(),
    };
  }

  const compoundMatch = /^compound shell command requires approval(?:\s*\(([\s\S]*)\))?$/i.exec(trimmed);
  if (compoundMatch) {
    return {
      kind: "compound_shell",
      toolName: "pty_exec",
      detail: compoundMatch[1]?.trim() || undefined,
    };
  }

  const toolMatch = /^(`?)([a-z][a-z0-9_.:-]*)\1\s+requires approval(?:\s*\(([\s\S]*)\))?$/i.exec(trimmed);
  if (toolMatch) {
    const hasBackticks = toolMatch[1] === "`";
    const toolName = toolMatch[2].toLowerCase();
    const detail = toolMatch[3]?.trim() || undefined;
    const looksLikeInternalTool =
      hasBackticks ||
      SHELL_TOOL_NAMES.has(toolName) ||
      FILE_EDIT_TOOL_NAMES.has(toolName) ||
      isComputerUseTool(toolName) ||
      toolName.includes("_") ||
      toolName.includes(":") ||
      toolName.includes(".");
    if (looksLikeInternalTool) {
      return {
        kind: "tool_requires_approval",
        toolName,
        detail,
      };
    }
  }

  return null;
}

export function humanizeApprovalSummary(request: ApprovalRequest, dict: Dictionary): string {
  const parsed = parseRawApprovalJargon(request.summary ?? "");
  if (!parsed) {
    return request.summary;
  }

  if (parsed.kind === "outside_workspace") {
    return dict.approval.summaryOutsideWorkspace;
  }

  if (parsed.kind === "compound_shell") {
    return dict.approval.summaryCompoundShellCommand;
  }

  const toolName = parsed.toolName ?? "";
  const titleLower = (request.title ?? "").toLowerCase();
  if (SHELL_TOOL_NAMES.has(toolName)) {
    return titleLower.includes("high-risk")
      ? dict.approval.summaryHighRiskShellCommand
      : dict.approval.summaryShellCommand;
  }

  if (FILE_EDIT_TOOL_NAMES.has(toolName)) {
    const detail = parsed.detail;
    if (
      detail &&
      detail.length <= 120 &&
      !detail.startsWith("{") &&
      !detail.startsWith("[") &&
      !detail.includes("\n")
    ) {
      return dict.approval.summaryFileEditTarget(detail);
    }
    return dict.approval.summaryFileEdit;
  }

  if (isComputerUseTool(toolName)) {
    return dict.approval.summaryComputerUse;
  }

  return dict.approval.summaryGenericTool;
}

function synthesizeFallbackPreview(request: ApprovalRequest): string {
  const parsed = parseRawApprovalJargon(request.summary ?? "");
  if (!parsed?.detail) return "";
  if (parsed.kind === "compound_shell" || (parsed.toolName && SHELL_TOOL_NAMES.has(parsed.toolName))) {
    return `$ ${parsed.detail}`;
  }
  return parsed.detail;
}

function deriveBeforeAfterLines(diffText: string, fallbackBefore: string, fallbackAfter: string) {
  const rawLines = diffText.split("\n");
  const beforeLines = rawLines
    .filter((ln) => ln.startsWith("-") && !ln.startsWith("---"))
    .map((ln) => ln.slice(1).replace(/`+/g, "").trim())
    .filter(Boolean);
  const afterLines = rawLines
    .filter((ln) => ln.startsWith("+") && !ln.startsWith("+++"))
    .map((ln) => ln.slice(1).replace(/`+/g, "").trim())
    .filter(Boolean);

  const hasDiff = beforeLines.length > 0 || afterLines.length > 0;
  return {
    hasDiff,
    before: beforeLines.length > 0 ? beforeLines : [fallbackBefore],
    after: afterLines.length > 0 ? afterLines : [fallbackAfter],
  };
}

export const L1ApprovalModal: React.FC<L1ApprovalModalProps> = ({
  dict,
  request,
  sessionTitle,
  onResolve,
  onDismissModal,
}) => {
  const denyBtnRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (request) {
      denyBtnRef.current?.focus();
    }
  }, [request]);

  const diffText = useMemo(() => {
    if (!request) return "";
    const raw = request.diff_preview ?? "";
    if (raw.trim()) return raw;
    return synthesizeFallbackPreview(request);
  }, [request]);
  const diffPath = useMemo(() => extractUnifiedDiffPath(diffText), [diffText]);
  const localizedTitle = useMemo(() => {
    const title = request?.title ?? "";
    const normalized = title.toLowerCase();
    if (
      normalized.includes("fs_write") ||
      normalized.includes("fs_edit") ||
      normalized.includes("file edit")
    ) {
      return dict.approval.titleFileEdit;
    }
    if (normalized.includes("shell") || normalized.includes("command")) {
      return dict.approval.titleShellCommand;
    }
    if (normalized.includes("computer use") || normalized.includes("computer_")) {
      return dict.approval.titleComputerUse;
    }
    return /^approve\b/i.test(title) ? dict.approval.titleGeneric : title;
  }, [dict.approval, request?.title]);
  const humanizedSummary = useMemo(
    () => (request ? humanizeApprovalSummary(request, dict) : ""),
    [request, dict]
  );
  const comparison = useMemo(
    () =>
      deriveBeforeAfterLines(
        diffText,
        dict.approval.beforeFallback,
        humanizedSummary
      ),
    [diffText, dict.approval.beforeFallback, humanizedSummary]
  );

  if (!request) return null;

  const trimmedSessionTitle = sessionTitle?.trim() || "";

  return (
    <div className="nx-modal-scrim">
      <dialog
        open
        role="dialog"
        aria-modal="true"
        className="nx-approval-dialog"
        {...axProps("nx-approval-dialog-card", dict.approval.dialogAria(localizedTitle))}
      >
        <header className="nx-dialog-header">
          <div className="nx-dialog-badge-row">
            <span className="nx-l1-chip">
              <ShieldAlert size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              <span>{dict.approval.badgeGate}</span>
            </span>
            <span className="nx-origin-chip">
              <ShieldCheck size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              <span>{dict.approval.badgeOrigin}</span>
            </span>
          </div>
          <button
            type="button"
            className="nx-icon-btn"
            onClick={onDismissModal}
            {...axProps("nx-approval-btn-close", dict.approval.closeAria)}
          >
            <X size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />
          </button>
        </header>

        <h2 className="nx-dialog-title">{localizedTitle}</h2>
        {trimmedSessionTitle && (
          <div className="nx-dialog-session-ctx" title={trimmedSessionTitle}>
            <MessageSquare size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.approval.sessionContext(trimmedSessionTitle)}</span>
          </div>
        )}
        <p className="nx-dialog-summary">{humanizedSummary}</p>

        {comparison.hasDiff && (
          <div className="nx-before-after-grid">
            <div className="nx-ba-col is-before">
              <span className="nx-ba-label">{dict.approval.beforeLabel}</span>
              {comparison.before.map((line, idx) => (
                <code key={idx} className="nx-ba-val">
                  {line}
                </code>
              ))}
            </div>
            <div className="nx-ba-col is-after">
              <span className="nx-ba-label">{dict.approval.afterLabel}</span>
              {comparison.after.map((line, idx) => (
                <code key={idx} className="nx-ba-val">
                  {line}
                </code>
              ))}
            </div>
          </div>
        )}

        {diffText.trim() &&
          (comparison.hasDiff || diffText.trim() !== humanizedSummary.trim()) && (
            <pre className="nx-approval-diff-pre">
              {diffText.split("\n").map((line, idx) => {
                const highlighted = highlightUnifiedDiffLine(line, diffPath);
                const cls = highlighted.kind === "add"
                  ? "is-add"
                  : highlighted.kind === "del"
                    ? "is-del"
                    : highlighted.kind === "hunk"
                      ? "is-hunk"
                      : highlighted.kind === "meta"
                        ? "is-meta"
                        : "is-ctx";
                return (
                  <div key={idx} className={`nx-udiff-line ${cls}`}>
                    <span className="nx-diff-prefix" aria-hidden="true">{highlighted.kind === "add" || highlighted.kind === "del" || highlighted.kind === "context" ? highlighted.prefix : ""}</span>
                    <code className="nx-diff-line-content">{highlighted.highlightedContent || " "}</code>
                  </div>
                );
              })}
            </pre>
          )}

        <footer className="nx-dialog-footer">
          <div className="nx-dialog-decision-btns">
            <button
              ref={denyBtnRef}
              type="button"
              className="nx-danger-btn"
              onClick={() => void onResolve(request.approval_id, "deny")}
              {...axProps("nx-approval-btn-deny", `${dict.approval.deny}: ${request.title}`)}
            >
              <XCircle size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              <span>{dict.approval.deny}</span>
            </button>

            <button
              type="button"
              className="nx-secondary-btn"
              onClick={() => void onResolve(request.approval_id, "approve_once")}
              {...axProps(
                "nx-approval-btn-approve-once",
                `${dict.approval.approveOnce}: ${request.title}`
              )}
            >
              <CheckCircle2 size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              <span>{dict.approval.approveOnce}</span>
            </button>

            <button
              type="button"
              className="nx-primary-btn"
              onClick={() => void onResolve(request.approval_id, "approve_for_session")}
              {...axProps(
                "nx-approval-btn-approve-session",
                `${dict.approval.approveSession}: ${request.title}`
              )}
            >
              <ShieldCheck size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              <span>{dict.approval.approveSession}</span>
            </button>
          </div>
        </footer>
      </dialog>
    </div>
  );
};
