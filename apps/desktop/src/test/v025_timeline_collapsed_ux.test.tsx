import { createRef } from "react";
import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { ConversationCanvas, type ConversationCanvasProps } from "../components/ConversationCanvas";
import { DICTIONARIES } from "../lib/i18n";
import type { PermissionMode, ToolCallTrace } from "../lib/wireProtocol";

function props(overrides: Partial<ConversationCanvasProps> = {}): ConversationCanvasProps {
  return {
    dict: DICTIONARIES["zh-CN"],
    sessionId: "ses_v025_timeline",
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
    permissionMode: "ask" as PermissionMode,
    fontSizePx: 14,
    rwiModeEnabled: false,
    rwiStatus: null,
    composerInputRef: createRef<HTMLTextAreaElement>(),
    onSelectModel: vi.fn(),
    onSelectPermissionMode: vi.fn(),
    onToggleRwiMode: vi.fn(),
    onSubmitPrompt: vi.fn().mockResolvedValue(undefined),
    onCancelTurn: vi.fn().mockResolvedValue(undefined),
    onSteerTurn: vi.fn().mockResolvedValue(undefined),
    onQueuePrompt: vi.fn().mockResolvedValue(undefined),
    onEditQueuedPrompt: vi.fn().mockResolvedValue(undefined),
    onCancelQueuedPrompt: vi.fn().mockResolvedValue(undefined),
    onReorderQueuedPrompt: vi.fn().mockResolvedValue(undefined),
    onPromoteQueuedPrompt: vi.fn().mockResolvedValue(undefined),
    onApprovePlan: vi.fn().mockResolvedValue(undefined),
    onRejectPlan: vi.fn().mockResolvedValue(undefined),
    onPinAnnotation: vi.fn().mockResolvedValue(undefined),
    onUndoLastTurn: vi.fn().mockResolvedValue(undefined),
    onForkAtMessage: vi.fn(),
    onCopyCliRelay: vi.fn(),
    onInspectDiffBatch: vi.fn(),
    onRollbackDiffBatch: vi.fn().mockResolvedValue(undefined),
    onAnswerUserQuestion: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
}

const trace: ToolCallTrace = {
  call_id: "call-read-1",
  tool_name: "fs_read",
  summary: "Read crates/nexusd/src/turn.rs",
  arguments_preview: null,
  output_preview: null,
  status: "succeeded",
  duration_ms: 140,
  superstep: 2,
};

describe("v0.2.5 chronological timeline and collapsed UX", () => {
  it("renders thinking, text, tools, thinking, and final text in ledger order", () => {
    const { container } = render(
      <ConversationCanvas
        {...props({
          messages: [
            { id: "u1", role: "user", content: "Inspect the turn", stateRev: 1 },
            {
              id: "a1",
              role: "assistant",
              content: "interim final answer",
              thinking: "first thought\n\nsecond thought",
              stateRev: 2,
              timeline: [
                { kind: "thinking", id: "think-1", text: "first thought", streaming: false },
                { kind: "assistant_text", id: "text-1", text: "interim answer", streaming: false },
                { kind: "tool_group", id: "tools-1", callIds: [trace.call_id], superstep: 2 },
                { kind: "thinking", id: "think-2", text: "second thought", streaming: false },
                { kind: "assistant_text", id: "text-2", text: "final answer", streaming: false },
              ],
            },
          ],
          toolTraces: [trace],
        })}
      />
    );

    const body = container.textContent ?? "";
    expect(body.indexOf("first thought")).toBeLessThan(body.indexOf("interim answer"));
    expect(body.indexOf("interim answer")).toBeLessThan(body.indexOf("Read crates/nexusd/src/turn.rs"));
    expect(body.indexOf("Read crates/nexusd/src/turn.rs")).toBeLessThan(body.indexOf("second thought"));
    expect(body.indexOf("second thought")).toBeLessThan(body.indexOf("final answer"));
  });

  it("keeps thinking and tool capsules collapsed until the user opens them", () => {
    render(
      <ConversationCanvas
        {...props({
          messages: [
            { id: "u1", role: "user", content: "Inspect", stateRev: 1 },
            {
              id: "a1",
              role: "assistant",
              content: "done",
              stateRev: 2,
              timeline: [
                { kind: "thinking", id: "think-1", text: "private reasoning", streaming: false },
                { kind: "tool_group", id: "tools-1", callIds: [trace.call_id] },
                { kind: "assistant_text", id: "text-1", text: "done", streaming: false },
              ],
            },
          ],
          toolTraces: [trace],
        })}
      />
    );

    expect(screen.getByRole("button", { name: /推理过程/ })).toHaveAttribute("aria-expanded", "false");
    expect(document.querySelector(".nx-turn-activity-header")).toHaveAttribute("aria-expanded", "false");
    expect(document.querySelector(".nx-thinking-scroll")).toBeNull();
  });
});
