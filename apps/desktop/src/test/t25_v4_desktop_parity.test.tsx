import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createRef } from "react";
import { ConversationCanvas, type ConversationCanvasProps } from "../components/ConversationCanvas";
import { DICTIONARIES } from "../lib/i18n";
import { nexusBridge } from "../lib/tauriBridge";
import { invoke } from "@tauri-apps/api/core";

vi.mock("@tauri-apps/api/core", async () => {
  const actual = await vi.importActual<typeof import("@tauri-apps/api/core")>("@tauri-apps/api/core");
  return {
    ...actual,
    invoke: vi.fn(async () => ({ kind: "command_applied", command_id: "cmd_test", new_state_rev: 4 })),
  };
});

const bridge = nexusBridge as unknown as Record<string, unknown>;

afterEach(() => {
  cleanup();
  delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  vi.clearAllMocks();
});

function renderStreamingCanvas(
  overrides: Partial<ConversationCanvasProps> = {},
) {
  const props: ConversationCanvasProps = {
    dict: DICTIONARIES["zh-CN"],
    sessionId: "ses_streaming_fixture",
    sessionStatus: "running",
    projectName: "nexus",
    projectRootPath: "/tmp/nexus",
    branchLabel: "main",
    messages: [
      {
        id: "assistant-live",
        role: "assistant",
        content: "streaming response",
        stateRev: 2,
        streaming: true,
      },
    ],
    toolTraces: [
      {
        call_id: "tc_1",
        tool_name: "fs_read",
        summary: "Read src/a.ts",
        arguments_preview: '{"path":"src/a.ts"}',
        output_preview: "export const a = 1;",
        status: "succeeded",
        duration_ms: 4,
      },
      {
        call_id: "tc_2",
        tool_name: "fs_read",
        summary: "Read src/b.ts",
        arguments_preview: '{"path":"src/b.ts"}',
        output_preview: "export const b = 2;",
        status: "succeeded",
        duration_ms: 5,
      },
      {
        call_id: "tc_3",
        tool_name: "fs_read",
        summary: "Read src/c.ts",
        arguments_preview: '{"path":"src/c.ts"}',
        output_preview: "export const c = 3;",
        status: "succeeded",
        duration_ms: 6,
      },
    ],
    stagedBatches: [],
    pendingQuestions: [],
    answeredQuestionIds: [],
    plugins: [],
    skills: [],
    queuedPrompts: [],
    activePlan: null,
    todoSteps: [],
    selectedModel: "auto/deepseek-v4-pro",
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
    onSaveMessageAsArtifact: () => {},
    onCopyCliRelay: () => {},
    onInspectDiffBatch: () => {},
    onRollbackDiffBatch: async () => {},
    onAnswerUserQuestion: async () => {},
    ...overrides,
  };
  return render(<ConversationCanvas {...props} />);
}

describe("V4 Desktop strict-red parity", () => {
  it("keeps Pin enabled and clickable during an active streaming message", async () => {
    const onPin = vi.fn(async () => {});
    renderStreamingCanvas({ onPinAnnotation: onPin });
    const pin = screen.getByRole("button", { name: /置顶|固定为批注|pin as note/i });
    expect(pin).toBeEnabled();
    fireEvent.click(pin);
    expect(onPin).toHaveBeenCalledWith("streaming response");
  });

  it("persists an accepted/rejected diff hunk through the backend bridge", async () => {
    Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
    const apply = bridge.applyDiffHunkDecision as (decision: unknown) => Promise<unknown>;
    expect(typeof apply).toBe("function");
    const decision = {
      session_id: "ses_diff",
      batch_id: "dfb_real",
      file_path: "src/lib.rs",
      hunk_index: 0,
      decision: "accept",
      persist_to_disk: true,
    };
    await apply(decision);
    expect(invoke).toHaveBeenCalledWith("rpc_apply_diff_hunk_decision", { decision });
  });

  it("routes terminal stdin to the selected numeric PTY id (u64 wire parity)", async () => {
    Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
    const write = bridge.writeSessionPtyStdin as (
      sessionId: string,
      ptyId: number,
      data: string,
    ) => Promise<void>;
    expect(typeof write).toBe("function");
    await write("ses_tabs", 2, "pwd\n");
    expect(invoke).toHaveBeenCalledWith("write_session_pty_stdin", {
      sessionId: "ses_tabs",
      ptyId: 2,
      data: "pwd\n",
    });
  });

  it("renders dynamic reasoning-effort and service-tier model controls", () => {
    expect(typeof bridge.listModelCapabilities).toBe("function");
    renderStreamingCanvas();
    expect(screen.getByRole("combobox", { name: /reasoning effort|推理强度/i })).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: /service tier|输出速度|服务等级/i })).toBeInTheDocument();
  });

  it("switches to Compact disclosure and collapses consecutive read calls showing inline filenames", async () => {
    renderStreamingCanvas();
    const toggle = await screen.findByRole("button", { name: /output disclosure|输出披露/i });
    fireEvent.click(toggle);
    const compactBtn = screen.getByRole("button", { name: /compact|精简/i });
    expect(screen.getByRole("button", { name: /balanced|标准/i })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /verbose|全量/i })).toBeInTheDocument();
    fireEvent.click(compactBtn);
    const bodyText = document.body.textContent ?? "";
    expect(bodyText).toMatch(/a\.ts.*b\.ts.*c\.ts|3\s*(个文件|files)/i);
  });

  it("exposes HtmlCard sandboxed preview/render and Scheduled Tasks console", async () => {
    renderStreamingCanvas();
    expect(typeof bridge.previewHtmlCard).toBe("function");
    expect(typeof bridge.renderHtmlCard).toBe("function");
    expect(typeof bridge.listScheduledTasks).toBe("function");
    expect(
      await screen.findByRole("button", { name: /scheduled tasks|调度台|计划任务/i }),
    ).toBeInTheDocument();
  });
});
