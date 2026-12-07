import React, { useEffect, useMemo, useState } from "react";
import {
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  HelpCircle,
  Send,
  Sparkles,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import type { UserQuestionAnswer, UserQuestionRequest } from "../lib/wireProtocol";

export interface AskUserQuestionCardProps {
  dict: Dictionary;
  request: UserQuestionRequest;
  answered?: boolean;
  submittedAnswers?: UserQuestionAnswer[];
  onSubmitAnswers: (
    sessionId: string,
    questionId: string,
    answers: UserQuestionAnswer[]
  ) => Promise<void>;
}

function parseRecommendedLabel(raw: string): { label: string; recommended: boolean } {
  const recRegex = /^\s*(?:\(Recommended\)|（推荐）|\(推荐\)|\[推荐\])\s*/i;
  if (recRegex.test(raw)) {
    return { label: raw.replace(recRegex, "").trim() || raw.trim(), recommended: true };
  }
  const suffixRegex = /\s*(?:\(Recommended\)|（推荐）|\(推荐\)|\[推荐\])\s*$/i;
  if (suffixRegex.test(raw)) {
    return { label: raw.replace(suffixRegex, "").trim() || raw.trim(), recommended: true };
  }
  return { label: raw, recommended: false };
}

export const AskUserQuestionCard: React.FC<AskUserQuestionCardProps> = ({
  dict,
  request,
  answered = false,
  submittedAnswers,
  onSubmitAnswers,
}) => {
  const [selectedByItem, setSelectedByItem] = useState<Record<string, string[]>>(() => {
    const initial: Record<string, string[]> = {};
    for (const q of request.questions) {
      const persisted = submittedAnswers?.find((a) => a.question_item_id === q.id);
      initial[q.id] = persisted?.selected_labels ? [...persisted.selected_labels] : [];
    }
    return initial;
  });
  const [freeformByItem, setFreeformByItem] = useState<Record<string, string>>(() => {
    const initial: Record<string, string> = {};
    if (submittedAnswers) {
      for (const a of submittedAnswers) {
        if (a.freeform_text) {
          initial[a.question_item_id] = a.freeform_text;
        }
      }
    }
    return initial;
  });
  const [submitting, setSubmitting] = useState(false);
  const [activeStep, setActiveStep] = useState(0);
  const [receiptExpanded, setReceiptExpanded] = useState(false);

  const submittedMap = useMemo(() => {
    const map: Record<string, UserQuestionAnswer> = {};
    if (submittedAnswers) {
      for (const ans of submittedAnswers) {
        map[ans.question_item_id] = ans;
      }
    }
    return map;
  }, [submittedAnswers]);

  const isEn = dict.canvas.questionBadge.toLowerCase().includes("clarification");
  const totalSteps = request.questions.length;
  const clampedStep = Math.min(activeStep, Math.max(0, totalSteps - 1));
  const currentQuestion = request.questions[clampedStep];

  const toggleOption = (itemId: string, label: string, multiSelect: boolean) => {
    if (answered || submitting) return;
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

  const isQuestionAnswered = (qId: string): boolean => {
    const picks = selectedByItem[qId] ?? [];
    const custom = (freeformByItem[qId] ?? "").trim();
    return picks.length > 0 || custom.length > 0;
  };

  const canSubmit =
    !answered &&
    !submitting &&
    request.questions.every((q) => isQuestionAnswered(q.id));

  const submitStructuredAnswers = async (answers: UserQuestionAnswer[]) => {
    if (answered || submitting) return;
    setSubmitting(true);
    try {
      await onSubmitAnswers(request.session_id, request.question_id, answers);
    } finally {
      setSubmitting(false);
    }
  };

  const handleSubmit = async (e?: React.FormEvent) => {
    if (e) e.preventDefault();
    if (!canSubmit) return;
    const answers: UserQuestionAnswer[] = request.questions.map((q) => ({
      question_item_id: q.id,
      selected_labels: selectedByItem[q.id] ?? [],
      freeform_text: (freeformByItem[q.id] ?? "").trim() || null,
    }));
    await submitStructuredAnswers(answers);
  };

  const handleSkipDecideForMe = async () => {
    const fallbackNote = isEn
      ? "Proceed with your recommended default option."
      : "请按你的推荐方案自行决定并继续。";
    const answers: UserQuestionAnswer[] = request.questions.map((q) => {
      const picks = selectedByItem[q.id] ?? [];
      const custom = (freeformByItem[q.id] ?? "").trim();
      if (picks.length > 0 || custom.length > 0) {
        return {
          question_item_id: q.id,
          selected_labels: picks,
          freeform_text: custom || null,
        };
      }
      return {
        question_item_id: q.id,
        selected_labels: [],
        freeform_text: fallbackNote,
      };
    });
    await submitStructuredAnswers(answers);
  };

  // Number key shortcuts (1-9) when card is active and focus is not inside a text input
  useEffect(() => {
    if (answered || submitting || !currentQuestion) return;
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.isContentEditable)
      ) {
        return;
      }
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      if (/^[1-9]$/.test(e.key)) {
        const idx = Number(e.key) - 1;
        const opt = currentQuestion.options[idx];
        if (opt) {
          e.preventDefault();
          toggleOption(currentQuestion.id, opt.label, currentQuestion.multi_select);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [answered, submitting, currentQuestion]);

  const answeredSummary = useMemo(() => {
    const parts: string[] = [];
    for (const q of request.questions) {
      const persisted = submittedMap[q.id];
      const rawPicks =
        persisted && persisted.selected_labels.length > 0
          ? persisted.selected_labels
          : (selectedByItem[q.id] ?? []);
      const picks = rawPicks.map((l) => parseRecommendedLabel(l).label);
      const custom = (persisted?.freeform_text ?? freeformByItem[q.id] ?? "").trim();
      if (picks.length > 0) parts.push(picks.join("、"));
      else if (custom) parts.push(custom);
    }
    return parts.join(" · ");
  }, [request.questions, selectedByItem, freeformByItem, submittedMap]);

  const slug = request.question_id.toLowerCase().replace(/[^a-z0-9-]/g, "-");

  // Once answered, collapse cleanly into a whisper-quiet 1-line receipt pill (expandable on click)
  if (answered) {
    return (
      <div
        className="nx-question-receipt"
        {...axProps(`nx-question-card-${slug}`, `${dict.canvas.questionAnsweredLabel}: ${request.title}`)}
      >
        <button
          type="button"
          className="nx-question-receipt-toggle"
          aria-expanded={receiptExpanded}
          onClick={() => setReceiptExpanded((prev) => !prev)}
        >
          <CheckCircle2 size={13} strokeWidth={2} className="nx-question-receipt-icon" aria-hidden="true" />
          <span className="nx-question-receipt-label">{dict.canvas.questionAnsweredLabel}</span>
          <span className="nx-question-receipt-title">{request.title}</span>
          {answeredSummary && (
            <span className="nx-question-receipt-summary">{answeredSummary}</span>
          )}
          <span className="nx-question-receipt-chevron" aria-hidden="true">
            {receiptExpanded ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
          </span>
        </button>

        {receiptExpanded && (
          <div className="nx-question-receipt-detail">
            {request.questions.map((q) => {
              const persisted = submittedMap[q.id];
              const rawPicks =
                persisted && persisted.selected_labels.length > 0
                  ? persisted.selected_labels
                  : (selectedByItem[q.id] ?? []);
              const picks = rawPicks.map((l) => parseRecommendedLabel(l).label);
              const custom = (persisted?.freeform_text ?? freeformByItem[q.id] ?? "").trim();
              return (
                <div key={q.id} className="nx-question-receipt-row">
                  <span className="nx-question-receipt-q">{q.question}</span>
                  <span className="nx-question-receipt-a">
                    {picks.length > 0 ? picks.join("、") : custom || "—"}
                  </span>
                </div>
              );
            })}
          </div>
        )}
      </div>
    );
  }

  const visibleQuestions = totalSteps > 1 && currentQuestion ? [currentQuestion] : request.questions;
  const hasNextStep = totalSteps > 1 && clampedStep < totalSteps - 1;
  const hasPrevStep = totalSteps > 1 && clampedStep > 0;
  const currentAnswered = currentQuestion ? isQuestionAnswered(currentQuestion.id) : false;

  return (
    <form
      className="nx-question-card"
      onSubmit={(e) => void handleSubmit(e)}
      {...axProps(`nx-question-card-${slug}`, `${dict.canvas.questionBadge}: ${request.title}`)}
    >
      <header className="nx-question-head">
        <div className="nx-question-head-left">
          <span className="nx-question-badge">
            <HelpCircle size={12} strokeWidth={2} aria-hidden="true" />
            <span>{dict.canvas.questionBadge}</span>
          </span>
          <span className="nx-question-title">{request.title}</span>
        </div>

        {totalSteps > 1 && (
          <span className="nx-question-step-pill" aria-label={`Step ${clampedStep + 1} of ${totalSteps}`}>
            {clampedStep + 1} / {totalSteps}
          </span>
        )}
      </header>

      <div className="nx-question-items">
        {visibleQuestions.map((item) => {
          const picks = selectedByItem[item.id] ?? [];
          return (
            <fieldset key={item.id} className="nx-question-fieldset" disabled={submitting}>
              <legend className="nx-question-legend">
                {item.header && <span className="nx-question-header-chip">{item.header}</span>}
                <span>{item.question}</span>
                {item.multi_select && (
                  <span className="nx-question-multi-hint">
                    {isEn ? "Multi-select" : "可多选"}
                  </span>
                )}
              </legend>

              <div className="nx-question-options">
                {item.options.map((opt, optIdx) => {
                  const isPicked = picks.includes(opt.label);
                  const { label: cleanLabel, recommended } = parseRecommendedLabel(opt.label);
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
                      <span className="nx-question-keycap" aria-hidden="true">
                        {optIdx + 1}
                      </span>
                      <span
                        className={`nx-question-indicator ${
                          item.multi_select ? "is-checkbox" : "is-radio"
                        } ${isPicked ? "is-selected" : ""}`}
                        aria-hidden="true"
                      >
                        {isPicked && <Check size={10} strokeWidth={2.5} />}
                      </span>
                      <span className="nx-question-opt-body">
                        <span className="nx-question-opt-label-line">
                          <span className="nx-question-opt-label">{cleanLabel}</span>
                          {recommended && (
                            <span className="nx-question-rec-pill">
                              {isEn ? "Recommended" : "推荐"}
                            </span>
                          )}
                        </span>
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

      <footer className="nx-question-footer">
        <button
          type="button"
          className="nx-question-skip-btn"
          disabled={submitting}
          onClick={() => void handleSkipDecideForMe()}
          {...axProps(
            `nx-question-btn-skip-${slug}`,
            isEn ? "Let model decide" : "跳过，由模型按推荐继续"
          )}
        >
          <Sparkles size={12} strokeWidth={1.8} aria-hidden="true" />
          <span>{isEn ? "Let model decide" : "由模型自行决定"}</span>
        </button>

        <div className="nx-question-footer-right">
          {hasPrevStep && (
            <button
              type="button"
              className="nx-question-nav-btn"
              onClick={() => setActiveStep((s) => Math.max(0, s - 1))}
            >
              <ChevronLeft size={13} aria-hidden="true" />
              <span>{isEn ? "Back" : "上一题"}</span>
            </button>
          )}

          {hasNextStep ? (
            <button
              type="button"
              disabled={!currentAnswered}
              className="nx-question-submit-btn"
              onClick={() => setActiveStep((s) => Math.min(totalSteps - 1, s + 1))}
            >
              <span>{isEn ? "Next" : "下一题"}</span>
              <ChevronRight size={13} aria-hidden="true" />
            </button>
          ) : (
            <button
              type="submit"
              disabled={!canSubmit}
              className="nx-question-submit-btn"
              {...axProps(`nx-question-btn-submit-${slug}`, dict.canvas.questionSubmitBtn)}
            >
              <Send size={12} strokeWidth={1.9} aria-hidden="true" />
              <span>{dict.canvas.questionSubmitBtn}</span>
            </button>
          )}
        </div>
      </footer>
    </form>
  );
};
