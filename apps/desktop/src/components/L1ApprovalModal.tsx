import React, { useEffect, useMemo, useRef } from "react";
import { CheckCircle2, FileDiff, MessageSquare, ShieldAlert, ShieldCheck, X, XCircle } from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary, Locale } from "../lib/i18n";
import { extractUnifiedDiffPath, highlightUnifiedDiffLine } from "../lib/syntaxHighlight";
import type { ApprovalDecision, ApprovalRequest } from "../lib/wireProtocol";

export interface L1ApprovalModalProps {
  dict: Dictionary;
  locale?: Locale;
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
  "edit",
  "write",
  "patch",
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
  kind:
    | "outside_workspace"
    | "compound_shell"
    | "tool_requires_approval"
    | "daemon_file_edit"
    | "daemon_file_edit_outside"
    | "daemon_shell_workspace"
    | "daemon_shell_outside"
    | "daemon_shell_risky"
    | "daemon_computer_use";
  toolName?: string;
  detail?: string;
} | null {
  const trimmed = summary.trim();
  if (!trimmed) return null;

  const lower = trimmed.toLowerCase();

  // Match English daemon approval templates emitted by `crates/nexusd/src/kernel/tools.rs`
  if (
    lower.includes("wants to modify files outside the workspace") ||
    lower.includes("modify files outside the workspace boundary")
  ) {
    return { kind: "daemon_file_edit_outside", toolName: "fs_write" };
  }
  if (
    lower.includes("wants to modify files in the workspace") ||
    (lower.startsWith("the assistant wants to modify") && lower.includes("review the diff"))
  ) {
    return { kind: "daemon_file_edit", toolName: "fs_write" };
  }
  if (
    lower.includes("this terminal command may modify files, processes, or system state") ||
    (lower.includes("terminal command may modify") && lower.includes("review the command"))
  ) {
    return { kind: "daemon_shell_risky", toolName: "pty_exec" };
  }
  if (
    lower.includes("wants to run a terminal command outside the workspace") ||
    lower.includes("terminal command outside the workspace boundary")
  ) {
    return { kind: "daemon_shell_outside", toolName: "pty_exec" };
  }
  if (
    lower.includes("wants to run a terminal command in the workspace") ||
    (lower.startsWith("the assistant wants to run a terminal command") &&
      lower.includes("review the command"))
  ) {
    return { kind: "daemon_shell_workspace", toolName: "pty_exec" };
  }
  if (
    lower.includes("wants to perform a sensitive desktop or browser action") ||
    (lower.startsWith("the assistant wants to perform a sensitive") &&
      lower.includes("review the details"))
  ) {
    return { kind: "daemon_computer_use", toolName: "computer_use" };
  }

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

  if (parsed.kind === "outside_workspace" || parsed.kind === "daemon_file_edit_outside") {
    return dict.approval.summaryOutsideWorkspace;
  }

  if (parsed.kind === "daemon_file_edit") {
    return dict.approval.summaryFileEdit;
  }

  if (parsed.kind === "daemon_shell_risky") {
    return dict.approval.summaryHighRiskShellCommand;
  }

  if (parsed.kind === "daemon_shell_outside") {
    return dict.approval.summaryShellOutsideWorkspace;
  }

  if (parsed.kind === "daemon_shell_workspace") {
    return dict.approval.summaryShellCommand;
  }

  if (parsed.kind === "daemon_computer_use") {
    return dict.approval.summaryComputerUse;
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
    if (detail) {
      const jsonTargetPath = extractPathFromEditJson(detail);
      if (jsonTargetPath) {
        return dict.approval.summaryFileEditTarget(jsonTargetPath);
      }
      if (
        detail.length <= 120 &&
        !detail.startsWith("{") &&
        !detail.startsWith("[") &&
        !detail.includes("\n")
      ) {
        return dict.approval.summaryFileEditTarget(detail);
      }
    }
    return dict.approval.summaryFileEdit;
  }

  if (isComputerUseTool(toolName)) {
    return dict.approval.summaryComputerUse;
  }

  return dict.approval.summaryGenericTool;
}

const MAX_DIFF_PREVIEW_LINES = 200;

function extractPathFromEditJson(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed.startsWith("{")) return null;
  try {
    const parsed = JSON.parse(trimmed) as Record<string, unknown>;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return null;
    for (const key of ["path", "file_path", "filePath", "target_path", "targetPath", "filename"]) {
      const val = parsed[key];
      if (typeof val === "string" && val.trim()) {
        return val.trim();
      }
    }
  } catch {
    // Not valid JSON
  }
  return null;
}

function buildUnifiedDiffLines(
  filePath: string,
  oldText: string | null,
  newText: string | null
): string {
  const cleanPath = filePath.replace(/^\/+/, "") || "file";
  const oldLines = oldText !== null ? oldText.replace(/\r\n/g, "\n").split("\n") : [];
  const newLines = newText !== null ? newText.replace(/\r\n/g, "\n").split("\n") : [];
  const out: string[] = [
    oldText === null ? "--- /dev/null" : `--- a/${cleanPath}`,
    newText === null ? "+++ /dev/null" : `+++ b/${cleanPath}`,
    `@@ -${oldLines.length > 0 ? 1 : 0},${oldLines.length} +${newLines.length > 0 ? 1 : 0},${newLines.length} @@`,
  ];
  let budget = MAX_DIFF_PREVIEW_LINES;
  for (const ln of oldLines) {
    if (budget <= 0) {
      out.push(`-… (+${oldLines.length} lines truncated)`);
      break;
    }
    out.push(`-${ln}`);
    budget -= 1;
  }
  for (const ln of newLines) {
    if (budget <= 0) {
      out.push(`+… (+${newLines.length} lines truncated)`);
      break;
    }
    out.push(`+${ln}`);
    budget -= 1;
  }
  return out.join("\n");
}

function looksLikeUnifiedDiff(raw: string): boolean {
  const lines = raw.split("\n");
  let sawHeader = false;
  let sawChange = false;
  for (const ln of lines) {
    if (ln.startsWith("--- ") || ln.startsWith("+++ ") || ln.startsWith("@@ ")) {
      sawHeader = true;
    } else if (
      (ln.startsWith("+") && !ln.startsWith("+++")) ||
      (ln.startsWith("-") && !ln.startsWith("---"))
    ) {
      sawChange = true;
    }
  }
  return sawHeader || sawChange;
}

export function formatApprovalDiffPreview(
  rawPreview: string,
  isFileEditHint: boolean
): { text: string; filePath: string | null; isFormattedDiff: boolean } {
  const trimmed = rawPreview.trim();
  if (!trimmed) {
    return { text: "", filePath: null, isFormattedDiff: false };
  }

  if (trimmed.startsWith("{") && trimmed.endsWith("}")) {
    try {
      const obj = JSON.parse(trimmed) as Record<string, unknown>;
      if (obj && typeof obj === "object" && !Array.isArray(obj)) {
        const filePath =
          (typeof obj.path === "string" && obj.path.trim()) ||
          (typeof obj.file_path === "string" && obj.file_path.trim()) ||
          (typeof obj.filePath === "string" && obj.filePath.trim()) ||
          (typeof obj.target_path === "string" && obj.target_path.trim()) ||
          (typeof obj.filename === "string" && obj.filename.trim()) ||
          null;

        // 1. Embedded unified diff / patch string inside JSON
        for (const diffKey of ["unified_diff", "patch", "diff"]) {
          const val = obj[diffKey];
          if (typeof val === "string" && val.trim()) {
            const p = filePath ?? extractUnifiedDiffPath(val);
            return { text: val.trim(), filePath: p, isFormattedDiff: true };
          }
        }

        // 2. Multi-edit JSON (`edits: [{ old_string/target, new_string/replacement }]`)
        if (Array.isArray(obj.edits) && obj.edits.length > 0) {
          const sections: string[] = [];
          const cleanPath = (filePath ?? "file").replace(/^\/+/, "");
          sections.push(`--- a/${cleanPath}`);
          sections.push(`+++ b/${cleanPath}`);
          for (const entry of obj.edits) {
            if (!entry || typeof entry !== "object") continue;
            const rec = entry as Record<string, unknown>;
            const oldStr =
              typeof rec.old_string === "string"
                ? rec.old_string
                : typeof rec.old_str === "string"
                  ? rec.old_str
                  : typeof rec.target === "string"
                    ? rec.target
                    : "";
            const newStr =
              typeof rec.new_string === "string"
                ? rec.new_string
                : typeof rec.new_str === "string"
                  ? rec.new_str
                  : typeof rec.replacement === "string"
                    ? rec.replacement
                    : "";
            const oldL = oldStr ? oldStr.replace(/\r\n/g, "\n").split("\n") : [];
            const newL = newStr ? newStr.replace(/\r\n/g, "\n").split("\n") : [];
            sections.push(`@@ -1,${oldL.length} +1,${newL.length} @@`);
            for (const ln of oldL) sections.push(`-${ln}`);
            for (const ln of newL) sections.push(`+${ln}`);
          }
          if (sections.length > 2) {
            return {
              text: sections.join("\n"),
              filePath,
              isFormattedDiff: true,
            };
          }
        }

        // 3. Single edit JSON (`old_string` / `new_string` or `before` / `after`)
        const oldVal =
          typeof obj.old_string === "string"
            ? obj.old_string
            : typeof obj.old_str === "string"
              ? obj.old_str
              : typeof obj.oldText === "string"
                ? obj.oldText
                : typeof obj.before === "string"
                  ? obj.before
                  : null;
        const newVal =
          typeof obj.new_string === "string"
            ? obj.new_string
            : typeof obj.new_str === "string"
              ? obj.new_str
              : typeof obj.newText === "string"
                ? obj.newText
                : typeof obj.after === "string"
                  ? obj.after
                  : null;
        if (oldVal !== null || newVal !== null) {
          return {
            text: buildUnifiedDiffLines(filePath ?? "file", oldVal, newVal),
            filePath,
            isFormattedDiff: true,
          };
        }

        // 4. Whole-file write JSON (`content` / `text` / `new_content`)
        const contentVal =
          typeof obj.content === "string"
            ? obj.content
            : typeof obj.new_content === "string"
              ? obj.new_content
              : typeof obj.text === "string"
                ? obj.text
                : null;
        if (contentVal !== null && (filePath || isFileEditHint)) {
          return {
            text: buildUnifiedDiffLines(filePath ?? "file", null, contentVal),
            filePath,
            isFormattedDiff: true,
          };
        }
      }
    } catch {
      // Fall through to raw/unified diff handling
    }
  }

  const extractedPath = extractUnifiedDiffPath(trimmed);
  return {
    text: trimmed,
    filePath: extractedPath,
    isFormattedDiff: looksLikeUnifiedDiff(trimmed),
  };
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
  locale,
  request,
  sessionTitle,
  onResolve,
  onDismissModal,
}) => {
  const denyBtnRef = useRef<HTMLButtonElement | null>(null);
  const isEn = locale ? locale === "en-US" : dict.approval.deny === "Deny";

  useEffect(() => {
    if (request) {
      denyBtnRef.current?.focus();
    }
  }, [request]);

  const parsedJargon = useMemo(
    () => (request ? parseRawApprovalJargon(request.summary ?? "") : null),
    [request]
  );

  const isFileEditApproval = useMemo(() => {
    if (!request) return false;
    if (
      parsedJargon?.kind === "daemon_file_edit" ||
      parsedJargon?.kind === "daemon_file_edit_outside"
    ) {
      return true;
    }
    if (parsedJargon?.toolName && FILE_EDIT_TOOL_NAMES.has(parsedJargon.toolName)) {
      return true;
    }
    const titleLower = (request.title ?? "").toLowerCase();
    return (
      /\b(fs_write|fs_edit|fs_edit_cas|apply_patch|write_file|edit_file|patch_file|file_op|file_batch|edit|write)\b/.test(
        titleLower
      ) || titleLower.includes("file edit")
    );
  }, [request, parsedJargon]);

  const formattedDiff = useMemo(() => {
    if (!request) return { text: "", filePath: null as string | null, isFormattedDiff: false };
    const raw = request.diff_preview?.trim()
      ? request.diff_preview
      : synthesizeFallbackPreview(request);
    return formatApprovalDiffPreview(raw, isFileEditApproval);
  }, [request, isFileEditApproval]);

  const diffText = formattedDiff.text;
  const diffPath = formattedDiff.filePath ?? extractUnifiedDiffPath(diffText);

  const localizedTitle = useMemo(() => {
    const title = (request?.title ?? "").trim();
    const normalized = title.toLowerCase();
    if (
      /\b(fs_write|fs_edit|fs_edit_cas|apply_patch|write_file|edit_file|patch_file|file_op|file_batch)\b/.test(
        normalized
      ) ||
      normalized.includes("file edit") ||
      /^approve\s+(?:tool:?\s*)?(?:edit|write|patch)\b/i.test(title) ||
      (parsedJargon?.toolName && FILE_EDIT_TOOL_NAMES.has(parsedJargon.toolName))
    ) {
      return dict.approval.titleFileEdit;
    }
    if (
      normalized.includes("shell") ||
      normalized.includes("command") ||
      /\b(pty_exec|bash|zsh|terminal_exec|run_command|exec_command)\b/.test(normalized) ||
      (parsedJargon?.toolName && SHELL_TOOL_NAMES.has(parsedJargon.toolName))
    ) {
      return dict.approval.titleShellCommand;
    }
    if (
      normalized.includes("computer use") ||
      normalized.includes("computer_") ||
      normalized.includes("rwi_") ||
      (parsedJargon?.toolName && isComputerUseTool(parsedJargon.toolName))
    ) {
      return dict.approval.titleComputerUse;
    }
    if (/^approve\b/i.test(title) || !title) {
      return dict.approval.titleGeneric;
    }
    return title;
  }, [dict.approval, request?.title, parsedJargon]);

  const humanizedSummary = useMemo(() => {
    if (!request) return "";
    const base = humanizeApprovalSummary(request, dict);
    if (isFileEditApproval && formattedDiff.filePath && base === dict.approval.summaryFileEdit) {
      return dict.approval.summaryFileEditTarget(formattedDiff.filePath);
    }
    // Never dump raw JSON payloads into the summary paragraph
    const trimmedBase = base.trim();
    if (trimmedBase.startsWith("{") && trimmedBase.endsWith("}")) {
      return formattedDiff.filePath
        ? dict.approval.summaryFileEditTarget(formattedDiff.filePath)
        : dict.approval.summaryGenericTool;
    }
    return base;
  }, [request, dict, isFileEditApproval, formattedDiff.filePath]);

  const beforeColLabel = isFileEditApproval
    ? dict.approval.beforeFileLabel
    : dict.approval.beforeLabel;
  const afterColLabel = isFileEditApproval
    ? dict.approval.afterFileLabel
    : dict.approval.afterLabel;
  const beforeFallbackText = isFileEditApproval
    ? dict.approval.beforeFileFallback
    : dict.approval.beforeFallback;

  const comparison = useMemo(
    () =>
      deriveBeforeAfterLines(
        diffText,
        beforeFallbackText,
        humanizedSummary
      ),
    [diffText, beforeFallbackText, humanizedSummary]
  );

  if (!request) return null;

  const trimmedSessionTitle = sessionTitle?.trim() || "";
  const ariaSep = isEn ? ": " : "：";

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
              <span className="nx-ba-label">{beforeColLabel}</span>
              {comparison.before.map((line, idx) => (
                <code key={idx} className="nx-ba-val">
                  {line}
                </code>
              ))}
            </div>
            <div className="nx-ba-col is-after">
              <span className="nx-ba-label">{afterColLabel}</span>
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
            <div className="nx-approval-diff-card" data-formatted-diff={formattedDiff.isFormattedDiff ? "true" : "false"}>
              {diffPath && (
                <div className="nx-approval-diff-header">
                  <FileDiff size={12} strokeWidth={1.85} aria-hidden="true" focusable="false" />
                  <span className="nx-approval-diff-path">{diffPath}</span>
                </div>
              )}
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
            </div>
          )}

        <footer className="nx-dialog-footer">
          <div className="nx-dialog-decision-btns">
            <button
              ref={denyBtnRef}
              type="button"
              className="nx-danger-btn"
              onClick={() => void onResolve(request.approval_id, "deny")}
              {...axProps("nx-approval-btn-deny", `${dict.approval.deny}${ariaSep}${localizedTitle}`)}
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
                `${dict.approval.approveOnce}${ariaSep}${localizedTitle}`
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
                `${dict.approval.approveSession}${ariaSep}${localizedTitle}`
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
