import React, { useEffect, useMemo, useRef } from "react";
import { CheckCircle2, ShieldAlert, ShieldCheck, X, XCircle } from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import { extractUnifiedDiffPath, highlightUnifiedDiffLine } from "../lib/syntaxHighlight";
import type { ApprovalDecision, ApprovalRequest } from "../lib/wireProtocol";

export interface L1ApprovalModalProps {
  dict: Dictionary;
  request: ApprovalRequest | null;
  onResolve: (approvalId: string, decision: ApprovalDecision) => Promise<void>;
  onDismissModal: () => void;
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
  onResolve,
  onDismissModal,
}) => {
  const denyBtnRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (request) {
      denyBtnRef.current?.focus();
    }
  }, [request]);

  const diffText = useMemo(() => request?.diff_preview ?? "", [request?.diff_preview]);
  const diffPath = useMemo(() => extractUnifiedDiffPath(diffText), [diffText]);
  const localizedTitle = useMemo(() => {
    const title = request?.title ?? "";
    const normalized = title.toLowerCase();
    if (normalized.includes("fs_write") || normalized.includes("file edit")) return dict.approval.titleFileEdit;
    if (normalized.includes("shell") || normalized.includes("command")) return dict.approval.titleShellCommand;
    return /^approve\b/i.test(title) ? dict.approval.titleGeneric : title;
  }, [dict.approval, request?.title]);
  const comparison = useMemo(
    () =>
      deriveBeforeAfterLines(
        diffText,
        dict.approval.beforeFallback,
        request?.summary ?? ""
      ),
    [diffText, dict.approval.beforeFallback, request?.summary]
  );

  if (!request) return null;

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
        <p className="nx-dialog-summary">{request.summary}</p>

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
          (comparison.hasDiff || diffText.trim() !== request.summary.trim()) && (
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
