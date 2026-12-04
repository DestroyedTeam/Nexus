import React, { useEffect, useRef, useState } from "react";
import {
  ArrowUp,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  MonitorSmartphone,
  Sparkles,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import { MODEL_OPTIONS, type Dictionary, type StarterPromptItem } from "../lib/i18n";
import { useWkWebViewImeGuard } from "../lib/imeGuard";
import type { ComputerUseSubstrateStatus } from "../lib/wireProtocol";

export interface ConversationMessage {
  id: string;
  role: "user" | "assistant";
  content: string;
  thinking?: string;
  stateRev: number;
  streaming?: boolean;
}

export interface ConversationCanvasProps {
  dict: Dictionary;
  messages: ConversationMessage[];
  selectedModel: string;
  fontSizePx: number;
  rwiModeEnabled: boolean;
  rwiStatus: ComputerUseSubstrateStatus | null;
  composerInputRef: React.RefObject<HTMLTextAreaElement | null>;
  onSelectModel: (modelId: string) => void;
  onToggleRwiMode: () => void;
  onSubmitPrompt: (prompt: string, opts?: { enableRwi?: boolean }) => Promise<void>;
}

interface ContentBlock {
  type: "text" | "code";
  lang?: string;
  body: string;
}

function renderInlineMarkdown(text: string): React.ReactNode[] {
  const nodes: React.ReactNode[] = [];
  const tokenRe = /(`[^`\n]+`|\*\*[^*\n]+\*\*)/g;
  let last = 0;
  let m: RegExpExecArray | null = null;
  let k = 0;
  while ((m = tokenRe.exec(text)) !== null) {
    if (m.index > last) {
      nodes.push(text.slice(last, m.index));
    }
    const tok = m[0];
    if (tok.startsWith("`")) {
      nodes.push(
        <code key={`ic-${k++}`} className="nx-inline-code">
          {tok.slice(1, -1)}
        </code>
      );
    } else {
      nodes.push(<strong key={`ib-${k++}`}>{tok.slice(2, -2)}</strong>);
    }
    last = tokenRe.lastIndex;
  }
  if (last < text.length) {
    nodes.push(text.slice(last));
  }
  return nodes;
}

function parseContentBlocks(raw: string): ContentBlock[] {
  const blocks: ContentBlock[] = [];
  const regex = /```([a-zA-Z0-9_-]*)\n([\s\S]*?)```/g;
  let lastIdx = 0;
  let match: RegExpExecArray | null = null;

  while ((match = regex.exec(raw)) !== null) {
    if (match.index > lastIdx) {
      blocks.push({ type: "text", body: raw.slice(lastIdx, match.index) });
    }
    blocks.push({ type: "code", lang: match[1] || "code", body: match[2].replace(/\n$/, "") });
    lastIdx = regex.lastIndex;
  }

  if (lastIdx < raw.length) {
    blocks.push({ type: "text", body: raw.slice(lastIdx) });
  }
  return blocks.length > 0 ? blocks : [{ type: "text", body: raw }];
}

const CodeBlockView: React.FC<{
  lang: string;
  code: string;
  blockId: string;
  dict: Dictionary;
}> = ({ lang, code, blockId, dict }) => {
  const [copied, setCopied] = useState(false);

  const handleCopy = () => {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(code).catch(() => {});
    }
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1600);
  };

  return (
    <div className="nx-code-block">
      <div className="nx-code-block-header">
        <span className="nx-code-lang">{lang}</span>
        <button
          type="button"
          className="nx-code-copy-btn"
          onClick={handleCopy}
          {...axProps(`nx-code-btn-copy-${blockId}`, `${dict.canvas.copyCode} (${lang})`)}
        >
          {copied ? (
            <>
              <Check size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              <span>{dict.canvas.copiedCode}</span>
            </>
          ) : (
            <>
              <Copy size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              <span>{dict.canvas.copyCode}</span>
            </>
          )}
        </button>
      </div>
      <pre className="nx-code-pre">
        <code>{code}</code>
      </pre>
    </div>
  );
};

export const ConversationCanvas: React.FC<ConversationCanvasProps> = ({
  dict,
  messages,
  selectedModel,
  fontSizePx,
  rwiModeEnabled,
  rwiStatus,
  composerInputRef,
  onSelectModel,
  onToggleRwiMode,
  onSubmitPrompt,
}) => {
  const [draft, setDraft] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [expandedThinking, setExpandedThinking] = useState<Record<string, boolean>>({});
  const ime = useWkWebViewImeGuard();
  const scrollEndRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    scrollEndRef.current?.scrollIntoView({ behavior: "smooth", block: "end" });
  }, [messages.length]);

  useEffect(() => {
    const el = composerInputRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 180)}px`;
  }, [draft, composerInputRef]);

  const handleSend = async () => {
    const trimmed = draft.trim();
    if (!trimmed || submitting) return;
    setSubmitting(true);
    setDraft("");
    try {
      await onSubmitPrompt(trimmed);
    } finally {
      setSubmitting(false);
    }
  };

  const handleStarterClick = async (item: StarterPromptItem) => {
    if (submitting) return;
    setSubmitting(true);
    try {
      await onSubmitPrompt(item.prompt, { enableRwi: item.enableRwi });
    } finally {
      setSubmitting(false);
    }
  };

  const handleComposerKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (ime.shouldSuppressKeyDown(e)) {
      return;
    }
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      void handleSend();
    }
  };

  const toggleThinking = (msgId: string) => {
    setExpandedThinking((prev) => ({ ...prev, [msgId]: !prev[msgId] }));
  };

  const rwiTooltip = rwiStatus?.rwi_agent_running
    ? dict.canvas.rwiReadyTooltip
    : dict.canvas.rwiStandbyTooltip;

  return (
    <main
      className="nx-canvas"
      style={{ ["--nx-chat-font-size" as string]: `${fontSizePx}px` }}
      {...axProps("nx-canvas-main-conversation", dict.canvas.regionAria)}
    >
      <div className="nx-canvas-scroll">
        <div className="nx-canvas-inner">
          {messages.length === 0 ? (
            <section
              className="nx-welcome-stage"
              aria-label={dict.canvas.welcomeTitle}
            >
              <div className="nx-welcome-mark" aria-hidden="true">
                <Sparkles size={20} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              </div>
              <h2 className="nx-welcome-title">{dict.canvas.welcomeTitle}</h2>
              <p className="nx-welcome-subtitle">{dict.canvas.welcomeSubtitle}</p>

              <div
                className="nx-starter-grid"
                role="list"
                {...axProps("nx-canvas-list-starters", dict.canvas.startersAria)}
              >
                {dict.canvas.starters.map((item) => (
                  <div
                    key={item.id}
                    role="listitem"
                    className="nx-starter-cell"
                    {...axProps(`nx-canvas-starter-item-${item.id}`, item.title)}
                  >
                    <button
                      type="button"
                      className="nx-starter-card"
                      onClick={() => void handleStarterClick(item)}
                      {...axProps(`nx-canvas-btn-starter-${item.id}`, item.title)}
                    >
                      <span className="nx-starter-title">{item.title}</span>
                      <span className="nx-starter-desc">{item.description}</span>
                    </button>
                  </div>
                ))}
              </div>
            </section>
          ) : (
            <div className="nx-message-stream">
              {messages.map((msg) => {
                const isUser = msg.role === "user";
                const slug = msg.id.toLowerCase().replace(/[^a-z0-9-]/g, "-");
                const thinkingOpen = Boolean(expandedThinking[msg.id]);

                if (isUser) {
                  return (
                    <article key={msg.id} className="nx-msg-row is-user">
                      <div className="nx-user-bubble">{msg.content}</div>
                    </article>
                  );
                }

                const blocks = parseContentBlocks(msg.content);
                return (
                  <article key={msg.id} className="nx-msg-row is-assistant">
                    {msg.thinking && (
                      <div className="nx-thinking-block">
                        <button
                          type="button"
                          aria-expanded={thinkingOpen}
                          className="nx-thinking-toggle"
                          onClick={() => toggleThinking(msg.id)}
                          {...axProps(
                            `nx-msg-btn-thinking-${slug}`,
                            dict.canvas.reasoningDisclosure
                          )}
                        >
                          {thinkingOpen ? (
                            <ChevronDown
                              size={13}
                              strokeWidth={1.75}
                              aria-hidden="true"
                              focusable="false"
                            />
                          ) : (
                            <ChevronRight
                              size={13}
                              strokeWidth={1.75}
                              aria-hidden="true"
                              focusable="false"
                            />
                          )}
                          <span>
                            {msg.streaming
                              ? dict.canvas.reasoningStreaming
                              : dict.canvas.reasoningDisclosure}
                          </span>
                        </button>
                        {thinkingOpen && (
                          <div className="nx-thinking-content">{msg.thinking}</div>
                        )}
                      </div>
                    )}

                    <div className="nx-assistant-prose">
                      {blocks.map((blk, idx) =>
                        blk.type === "code" ? (
                          <CodeBlockView
                            key={`${msg.id}-code-${idx}`}
                            lang={blk.lang ?? "code"}
                            code={blk.body}
                            blockId={`${slug}-${idx}`}
                            dict={dict}
                          />
                        ) : (
                          <div key={`${msg.id}-txt-${idx}`} className="nx-prose-text">
                            {renderInlineMarkdown(blk.body)}
                          </div>
                        )
                      )}
                      {msg.streaming && (
                        <span className="nx-streaming-hint">{dict.canvas.streamingStatus}</span>
                      )}
                    </div>
                  </article>
                );
              })}
              <div ref={scrollEndRef} />
            </div>
          )}
        </div>
      </div>

      {/* Floating Rounded Bottom Composer */}
      <div className="nx-composer-dock">
        <div className="nx-composer-card">
          <textarea
            ref={composerInputRef}
            rows={1}
            value={draft}
            placeholder={dict.canvas.composerPlaceholder}
            className="nx-composer-textarea"
            onChange={(e) => setDraft(e.target.value)}
            onCompositionStart={ime.onCompositionStart}
            onCompositionUpdate={ime.onCompositionUpdate}
            onCompositionEnd={ime.onCompositionEnd}
            onKeyDown={handleComposerKeyDown}
            {...axProps("nx-composer-input-prompt", dict.canvas.composerAria)}
          />

          <div className="nx-composer-toolbar">
            <div className="nx-composer-controls-left">
              <div className="nx-model-select-wrap">
                <select
                  value={selectedModel}
                  onChange={(e) => onSelectModel(e.target.value)}
                  className="nx-model-select"
                  {...axProps("nx-composer-select-model", dict.canvas.modelSelectAria)}
                >
                  {MODEL_OPTIONS.map((opt) => (
                    <option key={opt.id} value={opt.id}>
                      {opt.label}
                    </option>
                  ))}
                </select>
                <ChevronDown
                  size={13}
                  strokeWidth={1.75}
                  className="nx-model-select-caret"
                  aria-hidden="true"
                  focusable="false"
                />
              </div>

              <button
                type="button"
                aria-pressed={rwiModeEnabled}
                title={rwiTooltip}
                className={`nx-rwi-toggle-pill ${rwiModeEnabled ? "is-enabled" : ""}`}
                onClick={onToggleRwiMode}
                {...axProps("nx-composer-btn-rwi-toggle", dict.canvas.rwiToggleAria)}
              >
                <MonitorSmartphone
                  size={14}
                  strokeWidth={1.75}
                  aria-hidden="true"
                  focusable="false"
                />
                <span>{dict.canvas.rwiToggleLabel}</span>
              </button>
            </div>

            <button
              type="button"
              disabled={!draft.trim() || submitting}
              className="nx-composer-send-btn"
              onClick={() => void handleSend()}
              {...axProps("nx-composer-btn-send", dict.canvas.sendAria)}
            >
              <ArrowUp size={16} strokeWidth={2} aria-hidden="true" focusable="false" />
            </button>
          </div>
        </div>
      </div>
    </main>
  );
};
