import { createEvent, fireEvent, render, waitFor } from "@testing-library/react";
import { createRef } from "react";
import { describe, expect, it, vi } from "vitest";
import { ConversationCanvas, type ConversationCanvasProps } from "../components/ConversationCanvas";
import { DICTIONARIES } from "../lib/i18n";
import { createImeGuardController } from "../lib/imeGuard";

function canvasProps(overrides: Partial<ConversationCanvasProps> = {}): ConversationCanvasProps {
  return {
    dict: DICTIONARIES["en-US"],
    sessionId: "ses_v025_ime",
    sessionStatus: "idle",
    projectName: "nexus",
    projectRootPath: "/tmp/nexus",
    branchLabel: "main",
    messages: [],
    toolTraces: [],
    stagedBatches: [],
    pendingQuestions: [],
    answeredQuestionIds: [],
    plugins: [],
    skills: [],
    queuedPrompts: [],
    activePlan: null,
    todoSteps: [],
    selectedModel: "group/chatgpt-auto",
    permissionMode: "ask",
    fontSizePx: 14,
    rwiModeEnabled: false,
    rwiStatus: null,
    composerInputRef: createRef<HTMLTextAreaElement>(),
    onSelectModel: () => {},
    onSelectPermissionMode: () => {},
    onToggleRwiMode: () => {},
    onSubmitPrompt: async () => {},
    onCancelTurn: async () => {},
    onSteerTurn: async () => {},
    onQueuePrompt: async () => {},
    onEditQueuedPrompt: async () => {},
    onCancelQueuedPrompt: async () => {},
    onReorderQueuedPrompt: async () => {},
    onPromoteQueuedPrompt: async () => {},
    onApprovePlan: async () => {},
    onRejectPlan: async () => {},
    onPinAnnotation: async () => {},
    onUndoLastTurn: async () => {},
    onForkAtMessage: () => {},
    onCopyCliRelay: () => {},
    onInspectDiffBatch: () => {},
    onRollbackDiffBatch: async () => {},
    onAnswerUserQuestion: async () => {},
    ...overrides,
  };
}

describe("UX-8 empty-composer IME and UX-7 shortcut contract", () => {
  it("never suppresses normal, Process, editing, or navigation keys", () => {
    const preventDefault = vi.fn();
    const stopPropagation = vi.fn();
    const controller = createImeGuardController((cb) => cb());
    controller.onCompositionStart();

    for (const key of ["a", "Process", "Backspace", "Delete", "ArrowLeft", "ArrowRight"]) {
      expect(
        controller.shouldSuppressKeyAction({ key, isComposing: true }, 10)
      ).toBe(false);
    }
    expect(controller.shouldSuppressKeyAction({ key: "Enter", isComposing: true }, 10)).toBe(true);
    expect(controller.shouldSuppressKeyAction({ key: "Escape", isComposing: true }, 10)).toBe(true);
    controller.reset();

    expect(controller.shouldSuppressKeyAction({ key: "a" }, 20)).toBe(false);
    expect(preventDefault).not.toHaveBeenCalled();
    expect(stopPropagation).not.toHaveBeenCalled();
  });

  it("does not prevent the native IME candidate commit Enter while composing", () => {
    const { container } = render(<ConversationCanvas {...canvasProps()} />);
    const textarea = container.querySelector("textarea.nx-composer-textarea") as HTMLTextAreaElement;
    const event = createEvent.keyDown(textarea, { key: "Enter", isComposing: true });
    textarea.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(false);
  });

  it("resets composition on blur and keeps empty textarea text stable across composition end", async () => {
    const onSubmitPrompt = vi.fn(async () => {});
    const { container } = render(
      <ConversationCanvas {...canvasProps({ onSubmitPrompt })} />
    );
    const textarea = container.querySelector("textarea.nx-composer-textarea") as HTMLTextAreaElement;

    fireEvent.compositionStart(textarea);
    fireEvent.blur(textarea);
    fireEvent.keyDown(textarea, { key: "Enter" });
    expect(onSubmitPrompt).not.toHaveBeenCalled();

    fireEvent.compositionStart(textarea);
    const nativeValueSetter = Object.getOwnPropertyDescriptor(
      HTMLTextAreaElement.prototype,
      "value"
    )?.set;
    nativeValueSetter?.call(textarea, "你好");
    fireEvent.input(textarea);
    fireEvent.compositionEnd(textarea, { data: "好" });
    await waitFor(() => expect(textarea.value).toBe("你好"));
  });

  it("uses Enter for queue and Cmd/Ctrl+Enter for immediate steer without visible hint UI", async () => {
    const onQueuePrompt = vi.fn(async () => {});
    const onSteerTurn = vi.fn(async () => {});
    const { container } = render(
      <ConversationCanvas
        {...canvasProps({ sessionStatus: "running", onQueuePrompt, onSteerTurn })}
      />
    );
    const textarea = container.querySelector("textarea.nx-composer-textarea") as HTMLTextAreaElement;

    fireEvent.change(textarea, { target: { value: "queue this" } });
    fireEvent.keyDown(textarea, { key: "Enter" });
    await waitFor(() => expect(onQueuePrompt).toHaveBeenCalledWith("queue this", []));

    fireEvent.change(textarea, { target: { value: "steer this" } });
    fireEvent.keyDown(textarea, { key: "Enter", metaKey: true });
    await waitFor(() => expect(onSteerTurn).toHaveBeenCalledWith("steer this"));

    fireEvent.change(textarea, { target: { value: "steer too" } });
    fireEvent.keyDown(textarea, { key: "Enter", ctrlKey: true });
    await waitFor(() => expect(onSteerTurn).toHaveBeenCalledWith("steer too"));
    expect(container.querySelectorAll(".nx-composer-kbd-hint")).toHaveLength(0);
    expect(container.querySelectorAll(".nx-composer-kbd-steer-link")).toHaveLength(0);
  });
});
