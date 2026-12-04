import React, { useState } from "react";
import { ArrowUp, MessageCircleQuestion, ShieldCheck, Trash2, X } from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";

export interface BtwExchange {
  id: string;
  question: string;
  answer: string;
  modelId: string;
}

export interface BtwSideDrawerProps {
  open: boolean;
  dict: Dictionary;
  exchanges: BtwExchange[];
  onClose: () => void;
  onClear: () => void;
  onAsk: (question: string) => Promise<void>;
}

export const BtwSideDrawer: React.FC<BtwSideDrawerProps> = ({
  open,
  dict,
  exchanges,
  onClose,
  onClear,
  onAsk,
}) => {
  const [question, setQuestion] = useState("");
  const [busy, setBusy] = useState(false);

  if (!open) return null;

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = question.trim();
    if (!trimmed || busy) return;
    setBusy(true);
    setQuestion("");
    try {
      await onAsk(trimmed);
    } finally {
      setBusy(false);
    }
  };

  return (
    <section
      className="nx-btw-drawer"
      {...axProps("nx-btw-drawer-main", dict.v3.btwTitle)}
    >
      <header className="nx-btw-header">
        <div className="nx-btw-title-group">
          <MessageCircleQuestion size={14} strokeWidth={1.8} aria-hidden="true" />
          <div>
            <div className="nx-btw-title-row">
              <span className="nx-btw-title">{dict.v3.btwTitle}</span>
              <span className="nx-rwi-pill is-ok">
                <ShieldCheck size={10} strokeWidth={2} aria-hidden="true" />
                <span>{dict.v3.btwZeroMutationBadge}</span>
              </span>
            </div>
            <div className="nx-btw-subtitle">{dict.v3.btwSubtitle}</div>
          </div>
        </div>
        <div className="nx-btw-head-actions">
          {exchanges.length > 0 && (
            <button
              type="button"
              className="nx-mini-btn"
              onClick={onClear}
              {...axProps("nx-btw-btn-clear", dict.v3.btwClearBtn)}
            >
              <Trash2 size={11} strokeWidth={1.8} aria-hidden="true" />
              <span>{dict.v3.btwClearBtn}</span>
            </button>
          )}
          <button
            type="button"
            className="nx-icon-btn"
            onClick={onClose}
            {...axProps("nx-btw-btn-close", dict.v3.btwCloseAria)}
          >
            <X size={13} strokeWidth={1.8} aria-hidden="true" />
          </button>
        </div>
      </header>

      <div className="nx-btw-body">
        {exchanges.length === 0 ? (
          <p className="nx-rwi-muted">{dict.v3.btwEmptyHint}</p>
        ) : (
          <div className="nx-btw-list">
            {exchanges.map((item) => (
              <div key={item.id} className="nx-btw-item">
                <div className="nx-btw-q">{item.question}</div>
                <div className="nx-btw-a">{item.answer}</div>
                <div className="nx-btw-model">{item.modelId}</div>
              </div>
            ))}
          </div>
        )}
      </div>

      <form className="nx-btw-form" onSubmit={(e) => void handleSubmit(e)}>
        <input
          type="text"
          value={question}
          placeholder={dict.v3.btwPlaceholder}
          className="nx-btw-input"
          onChange={(e) => setQuestion(e.target.value)}
          {...axProps("nx-btw-input-question", dict.v3.btwPlaceholder)}
        />
        <button
          type="submit"
          disabled={!question.trim() || busy}
          className="nx-composer-send-btn nx-btw-send-btn"
          {...axProps("nx-btw-btn-send", dict.v3.btwSendBtn)}
        >
          <ArrowUp size={13} strokeWidth={2.2} aria-hidden="true" />
        </button>
      </form>
    </section>
  );
};
