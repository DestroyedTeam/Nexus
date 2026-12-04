import React, { useState } from "react";
import {
  Bot,
  Brain,
  ChevronDown,
  ChevronRight,
  CornerDownLeft,
  FileCode2,
  Lock,
  Send,
  ShieldAlert,
  Sparkles,
  User,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import { useWkWebViewImeGuard } from "../lib/imeGuard";
import type { ApprovalRequest, SubAgentRunCapsule } from "../lib/wireProtocol";

export interface ConversationMessage {
  id: string;
  role: "user" | "assistant";
  thinking?: string;
  content: string;
  stateRev: number;
  timestampLabel: string;
  streaming?: boolean;
}

export interface SessionStreamPaneProps {
  sessionId: string;
  sessionTitle: string;
  stateRev: number;
  messages: ConversationMessage[];
  subagentCapsules: SubAgentRunCapsule[];
  pendingSessionApprovals: ApprovalRequest[];
  composerInputRef: React.RefObject<HTMLTextAreaElement | null>;
  onSubmitPrompt: (prompt: string) => Promise<void>;
  onOpenApproval: (approvalId: string) => void;
  onInjectDemoApproval: () => void;
  onImeComposeChange?: (composing: boolean) => void;
}

function renderFormattedText(text: string): React.ReactNode {
  const lines = text.split("\n");
  return lines.map((line, i) => {
    const parts = line.split(/(\*\*[^*]+\*\*|`[^`]+`)/g);
    return (
      <p key={i} className="nx-md-line">
        {parts.map((seg, j) => {
          if (seg.startsWith("**") && seg.endsWith("**")) {
            return <strong key={j}>{seg.slice(2, -2)}</strong>;
          }
          if (seg.startsWith("`") && seg.endsWith("`")) {
            return (
              <code key={j} className="nx-inline-code">
                {seg.slice(1, -1)}
              </code>
            );
          }
          return <React.Fragment key={j}>{seg}</React.Fragment>;
        })}
      </p>
    );
  });
}

export const SessionStreamPane: React.FC<SessionStreamPaneProps> = ({
  sessionTitle,
  stateRev,
  messages,
  subagentCapsules,
  pendingSessionApprovals,
  composerInputRef,
  onSubmitPrompt,
  onOpenApproval,
  onInjectDemoApproval,
  onImeComposeChange,
}) => {
  const [draft, setDraft] = useState("");
  const [expandedThinkingIds, setExpandedThinkingIds] = useState<Record<string, boolean>>({
    "msg-seed-assistant": true,
  });
  const [expandedSubagents, setExpandedSubagents] = useState<Record<string, boolean>>({});
  const ime = useWkWebViewImeGuard();

  const toggleThinking = (id: string) => {
    setExpandedThinkingIds((prev) => ({ ...prev, [id]: !prev[id] }));
  };

  const toggleSubagent = (runId: string) => {
    setExpandedSubagents((prev) => ({ ...prev, [runId]: !prev[runId] }));
  };

  const triggerSend = async () => {
    const trimmed = draft.trim();
    if (!trimmed) return;
    setDraft("");
    await onSubmitPrompt(trimmed);
  };

  const handleComposerKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    // CRITICAL WKWebView Bug 165004 CJK IME Guard:
    // Suppresses Enter submission during active composition AND post-compositionend trailing keyCode 229 / <35ms Enter
    if (ime.shouldSuppressKeyDown(e)) {
      return;
    }
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      void triggerSend();
    }
  };

  return (
    <section
      role="region"
      className="nx-stream-column"
      {...axProps("nx-stream-region-conversation", `Conversation Stream for ${sessionTitle}`)}
    >
      <div className="nx-stream-scroll">
        {pendingSessionApprovals.map((apr) => (
          <div
            key={apr.approval_id}
            role="region"
            className="nx-inline-approval-callout"
            {...axProps(
              `nx-stream-region-approval-${apr.approval_id.toLowerCase().replace(/[^a-z0-9-]/g, '-')}`,
              `Pending L1 Approval Banner: ${apr.title}`
            )}
          >
            <div className="nx-callout-copy">
              <span className="nx-callout-badge">
                <ShieldAlert size={13} aria-hidden="true" focusable="false" />
                L1 INTERRUPT · CAS rev #{apr.expected_state_rev}
              </span>
              <strong>{apr.title}</strong>
              <p>{apr.summary}</p>
            </div>
            <button
              type="button"
              className="nx-primary-btn"
              onClick={() => onOpenApproval(apr.approval_id)}
              {...axProps(
                `nx-stream-btn-open-approval-${apr.approval_id.toLowerCase().replace(/[^a-z0-9-]/g, '-')}`,
                `Inspect and Resolve L1 Approval ${apr.title}`
              )}
            >
              Inspect L1 Diff
            </button>
          </div>
        ))}

        {/* Clean-Room SubAgent Execution Capsules */}
        <div
          role="group"
          className="nx-subagent-rack"
          {...axProps("nx-stream-group-subagents", "Clean-Room SubAgent Execution Capsules")}
        >
          {subagentCapsules.map((cap) => {
            const expanded = Boolean(expandedSubagents[cap.runId]);
            const slug = cap.runId.toLowerCase().replace(/[^a-z0-9-]/g, "-");
            return (
              <div key={cap.runId} className="nx-subagent-card">
                <button
                  type="button"
                  aria-expanded={expanded}
                  className="nx-subagent-header-btn"
                  onClick={() => toggleSubagent(cap.runId)}
                  {...axProps(
                    `nx-subagent-btn-toggle-${slug}`,
                    `Clean-Room SubAgent ${cap.role}, ${cap.modelLabel}, saved ${cap.savedTokensPct}% tokens`
                  )}
                >
                  {expanded ? (
                    <ChevronDown size={14} aria-hidden="true" focusable="false" />
                  ) : (
                    <ChevronRight size={14} aria-hidden="true" focusable="false" />
                  )}
                  <Sparkles size={13} className="nx-accent-text" aria-hidden="true" focusable="false" />
                  <span className="nx-subagent-role">{cap.role}</span>
                  <span className="nx-subagent-model">{cap.modelLabel}</span>
                  <span className="nx-subagent-pill">
                    <Lock size={10} aria-hidden="true" focusable="false" />
                    {cap.writePaths.length === 0 ? "Read-Only Slice" : "Disjoint Write"}
                  </span>
                  <span className="nx-subagent-savings">
                    {cap.inputTokens} tok (-{cap.savedTokensPct}%) · {cap.durationMs}ms
                  </span>
                </button>

                {expanded && (
                  <div
                    role="region"
                    className="nx-subagent-audit-body"
                    {...axProps(
                      `nx-subagent-region-detail-${slug}`,
                      `ContextSlice Audit Details for ${cap.runId}`
                    )}
                  >
                    <div className="nx-slice-grid">
                      <div>
                        <span className="nx-field-k">ContextSlice Objective (Zero History Inherited)</span>
                        <p className="nx-field-v">{cap.contextSlice.objective}</p>
                      </div>
                      <div>
                        <span className="nx-field-k">Explicit File Spans ({cap.contextSlice.file_refs.length})</span>
                        <div className="nx-span-tags">
                          {cap.contextSlice.file_refs.map((ref, idx) => (
                            <span key={idx} className="nx-mono-tag">
                              <FileCode2 size={11} aria-hidden="true" focusable="false" />
                              {ref.path}:{ref.start_line}-{ref.end_line}
                            </span>
                          ))}
                        </div>
                      </div>
                    </div>
                    <div className="nx-subagent-verdict">
                      <span className="nx-field-k">Schema-Validated Result</span>
                      <p>{cap.structuredSummary}</p>
                    </div>
                  </div>
                )}
              </div>
            );
          })}
        </div>

        {/* Conversation Messages */}
        <div className="nx-message-list">
          {messages.map((msg) => {
            const showThinking = Boolean(expandedThinkingIds[msg.id]);
            const msgSlug = msg.id.toLowerCase().replace(/[^a-z0-9-]/g, "-");
            return (
              <article
                key={msg.id}
                className={`nx-msg-card role-${msg.role}`}
                {...axProps(
                  `nx-stream-msg-${msgSlug}`,
                  `${msg.role === "user" ? "User Prompt" : "Assistant Response"} at rev ${msg.stateRev}`
                )}
              >
                <header className="nx-msg-head">
                  <span className="nx-msg-author">
                    {msg.role === "user" ? (
                      <User size={13} aria-hidden="true" focusable="false" />
                    ) : (
                      <Bot size={13} aria-hidden="true" focusable="false" />
                    )}
                    {msg.role === "user" ? "Human Operator" : "Nexus Canonical IR"}
                  </span>
                  <span className="nx-msg-meta">
                    rev #{msg.stateRev} · {msg.timestampLabel}
                  </span>
                </header>

                {msg.thinking && (
                  <div className="nx-thinking-box">
                    <button
                      type="button"
                      aria-expanded={showThinking}
                      className="nx-thinking-toggle"
                      onClick={() => toggleThinking(msg.id)}
                      {...axProps(
                        `nx-stream-btn-thinking-${msgSlug}`,
                        `Toggle Reasoning Trace for message ${msg.id}`
                      )}
                    >
                      <Brain size={12} aria-hidden="true" focusable="false" />
                      <span>Reasoning Trace (Canonical Signature Verified)</span>
                      {showThinking ? (
                        <ChevronDown size={12} aria-hidden="true" focusable="false" />
                      ) : (
                        <ChevronRight size={12} aria-hidden="true" focusable="false" />
                      )}
                    </button>
                    {showThinking && <pre className="nx-thinking-pre">{msg.thinking}</pre>}
                  </div>
                )}

                <div className="nx-msg-body">{renderFormattedText(msg.content)}</div>
              </article>
            );
          })}
        </div>
      </div>

      {/* Prompt Composer with Foolproof WKWebView CJK IME Guard */}
      <form
        className="nx-composer-dock"
        onSubmit={(e) => {
          e.preventDefault();
          void triggerSend();
        }}
        {...axProps("nx-composer-region-form", "Optimistic CAS Prompt Composer")}
      >
        <textarea
          ref={composerInputRef}
          rows={2}
          className="nx-composer-textarea"
          placeholder="输入指令或中文提示词（已内置 WKWebView CJK 输入法选词防误触补丁，Enter 发送 / Shift+Enter 换行）..."
          value={draft}
          autoCorrect="off"
          autoCapitalize="off"
          autoComplete="off"
          spellCheck={false}
          onChange={(e) => {
            // Never normalize or truncate UTF-16 code units during active IME composition!
            setDraft(e.target.value);
          }}
          onCompositionStart={() => {
            ime.onCompositionStart();
            onImeComposeChange?.(true);
          }}
          onCompositionUpdate={() => {
            ime.onCompositionUpdate();
          }}
          onCompositionEnd={() => {
            ime.onCompositionEnd();
            onImeComposeChange?.(false);
          }}
          onKeyDown={handleComposerKeyDown}
          {...axProps(
            "nx-composer-input-prompt",
            "Session Prompt Input with CJK IME Composition Guard"
          )}
        />
        <div className="nx-composer-toolbar">
          <div className="nx-composer-hints">
            <span className="nx-mono-tag">CAS expected_state_rev = #{stateRev}</span>
            <button
              type="button"
              className="nx-ghost-btn"
              onClick={onInjectDemoApproval}
              {...axProps(
                "nx-composer-btn-sim-l1",
                "Trigger Simulated L1 Policy Gate for Cross-Surface Testing"
              )}
            >
              <ShieldAlert size={12} aria-hidden="true" focusable="false" />
              <span>Test L1 Gate</span>
            </button>
          </div>
          <button
            type="submit"
            className="nx-primary-btn"
            disabled={draft.trim().length === 0}
            {...axProps("nx-composer-btn-submit", "Submit Prompt to nexusd Session")}
          >
            <Send size={13} aria-hidden="true" focusable="false" />
            <span>Send</span>
            <CornerDownLeft size={12} aria-hidden="true" focusable="false" />
          </button>
        </div>
      </form>
    </section>
  );
};
