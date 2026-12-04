import React, { useEffect, useMemo, useRef } from "react";
import {
  CheckCircle2,
  ShieldAlert,
  ShieldCheck,
  Terminal,
  X,
  XCircle,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { ApprovalDecision, ApprovalRequest } from "../lib/wireProtocol";

export interface L1ApprovalModalProps {
  request: ApprovalRequest | null;
  occludedByPalette?: boolean;
  onResolve: (approvalId: string, decision: ApprovalDecision) => Promise<void>;
  onSimulateCliRace: (approvalId: string) => Promise<void>;
  onDismissModal: () => void;
}

function deriveBeforeAfterLines(diffText: string, fallbackSummary: string) {
  const rawLines = diffText.split("\n");
  const beforeLines = rawLines
    .filter((ln) => ln.startsWith("-") && !ln.startsWith("---"))
    .map((ln) => ln.slice(1).trim())
    .filter(Boolean);
  const afterLines = rawLines
    .filter((ln) => ln.startsWith("+") && !ln.startsWith("+++"))
    .map((ln) => ln.slice(1).trim())
    .filter(Boolean);

  return {
    before:
      beforeLines.length > 0
        ? beforeLines
        : ["Policy baseline unchanged prior to this L1 proposal"],
    after: afterLines.length > 0 ? afterLines : [fallbackSummary],
  };
}

export const L1ApprovalModal: React.FC<L1ApprovalModalProps> = ({
  request,
  occludedByPalette = false,
  onResolve,
  onSimulateCliRace,
  onDismissModal,
}) => {
  const denyBtnRef = useRef<HTMLButtonElement | null>(null);
  const containerRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (request && !occludedByPalette) {
      denyBtnRef.current?.focus();
    }
  }, [request, occludedByPalette]);

  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    if (occludedByPalette) {
      el.setAttribute("inert", "");
    } else {
      el.removeAttribute("inert");
    }
  }, [occludedByPalette]);

  const diffText = useMemo(
    () =>
      request?.diff_preview ??
      [
        "--- a/nexus-policy/session_allowlist.toml",
        "+++ b/nexus-policy/session_allowlist.toml",
        "@@ -1,3 +1,5 @@",
        ' caller_origin_required = "verified_human_surface"',
        "-mounted_external_mcp = []",
        '+mounted_external_mcp = ["postgres_analytics"]',
        '+vault_injected_env = ["POSTGRES_READONLY_DSN"]',
      ].join("\n"),
    [request?.diff_preview]
  );

  const comparison = useMemo(
    () => deriveBeforeAfterLines(diffText, request?.summary ?? ""),
    [diffText, request?.summary]
  );

  if (!request) return null;

  return (
    <div ref={containerRef} className="nx-modal-scrim">
      <dialog
        open
        role="dialog"
        aria-modal="true"
        className="nx-approval-dialog"
        {...axProps(
          "nx-approval-dialog-card",
          `Anti-Spoofing L1 Security Approval Dialog: ${request.title}`
        )}
      >
        <header className="nx-dialog-header">
          <div className="nx-dialog-badge-row">
            <span className="nx-l1-chip">
              <ShieldAlert size={13} aria-hidden="true" focusable="false" />
              L1 HUMAN CONFIRMATION GATE
            </span>
            <span className="nx-origin-chip">
              <ShieldCheck size={12} aria-hidden="true" focusable="false" />
              VerifiedHumanSurface Only
            </span>
            <span className="nx-mono-tag">
              CAS expected_state_rev = #{request.expected_state_rev}
            </span>
          </div>
          <button
            type="button"
            className="nx-icon-btn"
            onClick={onDismissModal}
            {...axProps("nx-approval-btn-close", "Minimize L1 Approval Dialog")}
          >
            <X size={15} aria-hidden="true" focusable="false" />
          </button>
        </header>

        <h2 className="nx-dialog-title">{request.title}</h2>
        <p className="nx-dialog-summary">{request.summary}</p>

        <div
          role="region"
          className="nx-before-after-grid"
          {...axProps(
            "nx-approval-region-comparison",
            "Before and After Security Scope Comparison"
          )}
        >
          <div className="nx-ba-col is-before">
            <span className="nx-ba-label">BEFORE (Current Enforced Policy)</span>
            {comparison.before.map((line, idx) => (
              <code key={idx} className="nx-ba-val">
                {line}
              </code>
            ))}
          </div>
          <div className="nx-ba-col is-after">
            <span className="nx-ba-label">AFTER (Proposed Mutation)</span>
            {comparison.after.map((line, idx) => (
              <code key={idx} className="nx-ba-val">
                {line}
              </code>
            ))}
          </div>
        </div>

        <pre
          className="nx-approval-diff-pre"
          {...axProps("nx-approval-region-diff", "Unified Policy Patch Preview")}
        >
          {diffText}
        </pre>

        <footer className="nx-dialog-footer">
          <button
            type="button"
            className="nx-ghost-btn"
            onClick={() => void onSimulateCliRace(request.approval_id)}
            {...axProps(
              "nx-approval-btn-sim-cli-race",
              "Simulate nexus-cli Resolving First (Optimistic CAS Cross-Surface Test)"
            )}
          >
            <Terminal size={13} aria-hidden="true" focusable="false" />
            <span>Simulate CLI Resolves First (&lt;2ms CAS)</span>
          </button>

          <div className="nx-dialog-decision-btns">
            <button
              ref={denyBtnRef}
              type="button"
              className="nx-danger-btn"
              onClick={() => void onResolve(request.approval_id, "deny")}
              {...axProps("nx-approval-btn-deny", `Deny L1 Request ${request.title}`)}
            >
              <XCircle size={14} aria-hidden="true" focusable="false" />
              <span>Deny</span>
            </button>
            <button
              type="button"
              className="nx-secondary-btn"
              onClick={() => void onResolve(request.approval_id, "approve_once")}
              {...axProps("nx-approval-btn-approve-once", `Approve Once for ${request.title}`)}
            >
              <CheckCircle2 size={14} aria-hidden="true" focusable="false" />
              <span>Approve Once</span>
            </button>
            <button
              type="button"
              className="nx-primary-btn"
              onClick={() => void onResolve(request.approval_id, "approve_for_session")}
              {...axProps(
                "nx-approval-btn-approve-session",
                `Approve for Current Session: ${request.title}`
              )}
            >
              <ShieldCheck size={14} aria-hidden="true" focusable="false" />
              <span>Approve for Session</span>
            </button>
          </div>
        </footer>
      </dialog>
    </div>
  );
};
