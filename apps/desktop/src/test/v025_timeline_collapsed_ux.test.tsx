import { createRef } from "react";
import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { ConversationCanvas, type ConversationCanvasProps } from "../components/ConversationCanvas";
import {
  applyTimelineDelta,
  applyTimelineSegment,
  applyTimelineTool,
  failCurrentTurn,
  sealCancelledTurn,
  sealCurrentTurn,
} from "../App";
import { DICTIONARIES } from "../lib/i18n";
import type { PermissionMode, ToolCallTrace } from "../lib/wireProtocol";
import type { ConversationMessage } from "../components/ConversationCanvas";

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
    // v0.3.0 strict L0 semantic capsule hides raw file path until expanded to L1
    expect(body.indexOf("interim answer")).toBeLessThan(body.indexOf("已探索 1 个文件"));
    expect(body.indexOf("已探索 1 个文件")).toBeLessThan(body.indexOf("second thought"));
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

  it("UX-9 closes streaming timeline races, summary duplication, cancellation sealing, and turn_failed", () => {
    const base: ConversationMessage[] = [
      { id: "u1", role: "user", content: "Inspect", stateRev: 1 },
      {
        id: "a1",
        role: "assistant",
        content: "",
        stateRev: 2,
        streaming: true,
        timeline: [],
      },
    ];

    // (a) A delayed RAF chunk is flushed before the structural segment and can
    // never append after that segment is committed.
    let reasoning = applyTimelineDelta(base, "ses_v025_timeline", "thinking", "Step 1", 2, "seg-race");
    reasoning = applyTimelineSegment(reasoning, "ses_v025_timeline", "thinking", "Step 1 committed", 2, "seg-race");
    const afterReasoningRace = applyTimelineDelta(
      reasoning,
      "ses_v025_timeline",
      "thinking",
      " stale RAF",
      2,
      "seg-race"
    );
    expect(afterReasoningRace).toBe(reasoning);
    expect(afterReasoningRace[1].timeline).toHaveLength(1);

    let assistant = applyTimelineDelta(base, "ses_v025_timeline", "assistant", "Part 1", 2, "seg-a");
    assistant = applyTimelineSegment(assistant, "ses_v025_timeline", "assistant_text", "Part 1 committed", 2, "seg-a", undefined, false);
    const afterAssistantRace = applyTimelineDelta(assistant, "ses_v025_timeline", "assistant", " stale RAF", 2, "seg-a");
    expect(afterAssistantRace).toBe(assistant);
    expect(afterAssistantRace[1].timeline).toHaveLength(1);
    expect(afterAssistantRace[1].streaming).toBe(true);

    const tool = applyTimelineTool(
      applyTimelineDelta(base, "ses_v025_timeline", "assistant", "before tool", 2, "seg-tool"),
      "ses_v025_timeline",
      trace,
      2
    );
    expect(tool[1].timeline?.map((item) => item.kind)).toEqual(["assistant_text", "tool_group"]);
    expect(tool[1].timeline?.[0]).toMatchObject({ text: "before tool", streaming: false });

    // (b) hot_catch_up replay for a sealed durable segment is ignored.
    const replay = applyTimelineDelta(assistant, "ses_v025_timeline", "assistant", "duplicate", 2, "seg-a");
    expect(replay[1].timeline?.filter((item) => item.kind !== "tool_group" && item.segmentId === "seg-a")).toHaveLength(1);

    // (c) A summary that is the normalized join of multiple assistant segments
    // is not materialized a second time.
    const multi: ConversationMessage[] = [{
      id: "a-multi",
      role: "assistant",
      content: "Part 1Part 2",
      stateRev: 2,
      streaming: true,
      timeline: [
        { kind: "assistant_text", id: "p1", text: "Part 1", segmentId: "p1", streaming: false },
        { kind: "assistant_text", id: "p2", text: "Part 2", segmentId: "p2", streaming: false },
      ],
    }];
    const sealed = sealCurrentTurn(multi, "ses_v025_timeline", "Part 1\n\nPart 2", 3, 30);
    expect(sealed[0].timeline).toHaveLength(2);

    // (d) Intermediate assistant segments keep the action bar streaming, while
    // cancellation seals every timeline item.
    expect(assistant[1].streaming).toBe(true);
    const cancelled = sealCancelledTurn(tool);
    expect(cancelled[1].streaming).toBe(false);
    expect(cancelled[1].timeline?.every((item) => item.kind === "tool_group" || item.streaming === false)).toBe(true);

    const failed = failCurrentTurn(
      assistant,
      "ses_v025_timeline",
      "provider_error",
      "Provider disconnected",
      "Partial answer",
      4,
      40
    );
    expect(failed[1].streaming).toBe(false);
    expect(failed[1].content).toContain("Partial answer");
    expect(failed[1].content).toContain("Provider disconnected");
    expect(failed[1].timeline?.every((item) => item.kind === "tool_group" || item.streaming === false)).toBe(true);
  });
});
