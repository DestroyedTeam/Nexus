import React, { useState } from "react";
import { Check, CheckCircle2, HelpCircle, Send } from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import type { UserQuestionAnswer, UserQuestionRequest } from "../lib/wireProtocol";

export interface AskUserQuestionCardProps {
  dict: Dictionary;
  request: UserQuestionRequest;
  answered?: boolean;
  onSubmitAnswers: (
    sessionId: string,
    questionId: string,
    answers: UserQuestionAnswer[]
  ) => Promise<void>;
}

export const AskUserQuestionCard: React.FC<AskUserQuestionCardProps> = ({
  dict,
  request,
  answered = false,
  onSubmitAnswers,
}) => {
  const [selectedByItem, setSelectedByItem] = useState<Record<string, string[]>>(() => {
    const initial: Record<string, string[]> = {};
    for (const q of request.questions) {
      initial[q.id] = [];
    }
    return initial;
  });
  const [freeformByItem, setFreeformByItem] = useState<Record<string, string>>({});
  const [submitting, setSubmitting] = useState(false);

  const toggleOption = (itemId: string, label: string, multiSelect: boolean) => {
    if (answered) return;
    setSelectedByItem((prev) => {
      const current = prev[itemId] ?? [];
      if (multiSelect) {
        const exists = current.includes(label);
        return {
          ...prev,
          [itemId]: exists ? current.filter((x) => x !== label) : [...current, label],
        };
      }
      return { ...prev, [itemId]: [label] };
    });
  };

  const canSubmit =
    !answered &&
    !submitting &&
    request.questions.every((q) => {
      const picks = selectedByItem[q.id] ?? [];
      const custom = (freeformByItem[q.id] ?? "").trim();
      return picks.length > 0 || custom.length > 0;
    });

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!canSubmit) return;
    setSubmitting(true);
    try {
      const answers: UserQuestionAnswer[] = request.questions.map((q) => ({
        question_item_id: q.id,
        selected_labels: selectedByItem[q.id] ?? [],
        freeform_text: (freeformByItem[q.id] ?? "").trim() || null,
      }));
      await onSubmitAnswers(request.session_id, request.question_id, answers);
    } finally {
      setSubmitting(false);
    }
  };

  const slug = request.question_id.toLowerCase().replace(/[^a-z0-9-]/g, "-");

  return (
    <form
      className={`nx-question-card ${answered ? "is-answered" : ""}`}
      onSubmit={(e) => void handleSubmit(e)}
      {...axProps(`nx-question-card-${slug}`, `${dict.canvas.questionBadge}: ${request.title}`)}
    >
      <header className="nx-question-head">
        <span className="nx-question-badge">
          {answered ? (
            <CheckCircle2 size={13} strokeWidth={1.8} aria-hidden="true" />
          ) : (
            <HelpCircle size={13} strokeWidth={1.8} aria-hidden="true" />
          )}
          <span>{answered ? dict.canvas.questionAnsweredLabel : dict.canvas.questionBadge}</span>
        </span>
        <span className="nx-question-title">{request.title}</span>
      </header>

      <div className="nx-question-items">
        {request.questions.map((item) => {
          const picks = selectedByItem[item.id] ?? [];
          return (
            <fieldset key={item.id} className="nx-question-fieldset" disabled={answered}>
              <legend className="nx-question-legend">
                {item.header && <span className="nx-question-header-chip">{item.header}</span>}
                <span>{item.question}</span>
              </legend>

              <div className="nx-question-options">
                {item.options.map((opt, optIdx) => {
                  const isPicked = picks.includes(opt.label);
                  return (
                    <button
                      key={opt.label}
                      type="button"
                      role={item.multi_select ? "checkbox" : "radio"}
                      aria-checked={isPicked}
                      className={`nx-question-option-row ${isPicked ? "is-selected" : ""}`}
                      onClick={() => toggleOption(item.id, opt.label, item.multi_select)}
                      {...axProps(
                        `nx-question-opt-${item.id}-${optIdx}`,
                        `${opt.label}: ${opt.description}`
                      )}
                    >
                      <span
                        className={`nx-question-indicator ${
                          item.multi_select ? "is-checkbox" : "is-radio"
                        } ${isPicked ? "is-selected" : ""}`}
                        aria-hidden="true"
                      >
                        {isPicked && <Check size={10} strokeWidth={2.5} />}
                      </span>
                      <span className="nx-question-opt-body">
                        <span className="nx-question-opt-label">{opt.label}</span>
                        {opt.description && (
                          <span className="nx-question-opt-desc">{opt.description}</span>
                        )}
                      </span>
                    </button>
                  );
                })}
              </div>

              <input
                type="text"
                value={freeformByItem[item.id] ?? ""}
                placeholder={dict.canvas.questionOtherPlaceholder}
                className="nx-question-freeform"
                onChange={(e) =>
                  setFreeformByItem((prev) => ({ ...prev, [item.id]: e.target.value }))
                }
                {...axProps(`nx-question-input-other-${item.id}`, dict.canvas.questionOtherPlaceholder)}
              />
            </fieldset>
          );
        })}
      </div>

      {!answered && (
        <footer className="nx-question-footer">
          <button
            type="submit"
            disabled={!canSubmit}
            className="nx-question-submit-btn"
            {...axProps(`nx-question-btn-submit-${slug}`, dict.canvas.questionSubmitBtn)}
          >
            <Send size={13} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.canvas.questionSubmitBtn}</span>
          </button>
        </footer>
      )}
    </form>
  );
};
