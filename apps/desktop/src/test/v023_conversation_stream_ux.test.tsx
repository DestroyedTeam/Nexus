import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { createRef } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { ConversationCanvas, type ConversationCanvasProps } from "../components/ConversationCanvas";
import { SessionDetailCard } from "../components/SessionDetailCard";
import { TopHeaderBar } from "../components/TopHeaderBar";
import { DICTIONARIES } from "../lib/i18n";
import { __resetPreviewFallbackForTests, nexusBridge } from "../lib/tauriBridge";
import {
  FrameTag,
  type DecodedWireFrame,
  type SemanticEvent,
  type ToolCallTrace,
} from "../lib/wireProtocol";

const utf8Encoder = new TextEncoder();

vi.mock("@xterm/xterm", () => {
  class MockTerminal {
    textarea: HTMLTextAreaElement | null = null;
    options: Record<string, unknown> = {};
    loadAddon() {}
    open(container: HTMLElement) {
      const ta = document.createElement("textarea");
      ta.className = "xterm-helper-textarea";
      container.appendChild(ta);
      this.textarea = ta;
    }
    attachCustomKeyEventHandler() {}
    onData() {
      return { dispose: () => {} };
    }
    write() {}
    clear() {}
    reset() {}
    focus() {}
    dispose() {}
  }
  return { Terminal: MockTerminal };
});

vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit() {}
  },
}));

vi.mock("@xterm/addon-webgl", () => ({
  WebglAddon: class {
    onContextLoss() {}
    dispose() {}
  },
}));

function buildCanvasProps(overrides: Partial<ConversationCanvasProps> = {}): ConversationCanvasProps {
  return {
    dict: DICTIONARIES["zh-CN"],
    sessionId: "ses_v023_ux",
    sessionStatus: "idle",
    projectName: "nexus",
    projectRootPath: "/Users/dev/nexus",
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

describe("Nexus v0.2.3 Conversation Canvas Redesign & Smooth Streaming Engine", () => {
  beforeEach(() => {
    window.localStorage?.clear?.();
    __resetPreviewFallbackForTests();
    vi.restoreAllMocks();
  });

  it("1. materializes turn_completed.summary on SQLite attachSession replay and avoids duplication with live TokenDelta", async () => {
    let wireHandler: ((frame: DecodedWireFrame) => void) | null = null;
    const origSubWire = nexusBridge.subscribeWireFrames.bind(nexusBridge);
    vi.spyOn(nexusBridge, "subscribeWireFrames").mockImplementation(async (cb) => {
      wireHandler = cb;
      return origSubWire(cb);
    });

    vi.spyOn(nexusBridge, "listSessions").mockResolvedValue({
      kind: "session_list",
      sessions: [
        {
          session_id: "ses_replay_01",
          project_id: "prj_default",
          title: "SQLite 历史回放会话",
          worktree_path: null,
          branch: "main",
          status: "idle",
          state_rev: 5,
          last_ledger_seq: 4,
          last_stream_seq: 0,
          updated_at_ms: Date.now(),
        },
        {
          session_id: "ses_switch_02",
          project_id: "prj_default",
          title: "待切换历史会话",
          worktree_path: null,
          branch: "main",
          status: "idle",
          state_rev: 2,
          last_ledger_seq: 2,
          last_stream_seq: 0,
          updated_at_ms: Date.now() - 1000,
        },
      ],
    });

    const attachSpy = vi.spyOn(nexusBridge, "attachSession").mockImplementation(async (sid) => {
      if (sid === "ses_switch_02") {
        return {
          kind: "attached",
          summary: {
            session_id: sid,
            project_id: "prj_default",
            title: "待切换历史会话",
            worktree_path: null,
            branch: "main",
            status: "idle",
            state_rev: 2,
            last_ledger_seq: 2,
            last_stream_seq: 0,
            updated_at_ms: Date.now() - 1000,
          },
          missed_events: [],
        };
      }
      return {
        kind: "attached",
        summary: {
          session_id: sid,
          project_id: "prj_default",
          title: "SQLite 历史回放会话",
          worktree_path: null,
          branch: "main",
          status: "idle",
          state_rev: 5,
          last_ledger_seq: 4,
          last_stream_seq: 0,
          updated_at_ms: Date.now(),
        },
        missed_events: [
          {
            session_id: sid,
            ledger_seq: 1,
            state_rev: 2,
            payload: { event: "user_prompt_committed", prompt: "帮我检查桌面窗口状态" },
          },
          {
            session_id: sid,
            ledger_seq: 2,
            state_rev: 3,
            payload: {
              event: "tool_call_observed",
              trace: {
                call_id: "call_rwi_1",
                tool_name: "mcp__nexus-computer-use__computer_use_call",
                summary: "Discover windows",
                arguments_preview:
                  '{"tool_name":"computer.discover","arguments":{"app_name":"T3Go"}}',
                output_preview: '{"ok":true,"windows":2}',
                status: "succeeded",
                duration_ms: 140,
              },
            },
          },
          {
            session_id: sid,
            ledger_seq: 3,
            state_rev: 4,
            payload: {
              event: "turn_completed",
              summary: "已完成桌面窗口检查，共检测到 2 个活动窗口且状态正常。",
            },
          },
        ],
      };
    });

    render(<App />);

    // Replayed assistant answer from turn_completed.summary MUST materialize in canvas
    await waitFor(() => {
      expect(screen.getByText("帮我检查桌面窗口状态")).toBeInTheDocument();
      expect(
        screen.getByText("已完成桌面窗口检查，共检测到 2 个活动窗口且状态正常。")
      ).toBeInTheDocument();
    });

    // Now simulate Turn 2: live TokenDelta streaming followed by turn_completed with the exact same summary
    expect(wireHandler).not.toBeNull();
    act(() => {
      wireHandler?.({
        tag: FrameTag.SemanticEvent,
        channelId: 0,
        payload: utf8Encoder.encode(
          JSON.stringify({
            session_id: "ses_replay_01",
            ledger_seq: 10,
            state_rev: 6,
            payload: { event: "user_prompt_committed", prompt: "第二轮流式回答测试" },
          } satisfies SemanticEvent)
        ),
      });
      // Chunk 1 at superstep 6
      wireHandler?.({
        tag: FrameTag.TokenDelta,
        channelId: 0,
        payload: utf8Encoder.encode(
          JSON.stringify({
            session_id: "ses_replay_01",
            superstep: 6,
            lane: "assistant",
            delta: "第二轮流式结果：",
          })
        ),
      });
      // Chunk 2 at superstep 7 (stateRev bumped mid-turn by a tool call) -> MUST NOT split bubble!
      wireHandler?.({
        tag: FrameTag.TokenDelta,
        channelId: 0,
        payload: utf8Encoder.encode(
          JSON.stringify({
            session_id: "ses_replay_01",
            superstep: 7,
            lane: "assistant",
            delta: "保持在同一个气泡内且不重复。",
          })
        ),
      });
      wireHandler?.({
        tag: FrameTag.SemanticEvent,
        channelId: 0,
        payload: utf8Encoder.encode(
          JSON.stringify({
            session_id: "ses_replay_01",
            ledger_seq: 11,
            state_rev: 8,
            payload: {
              event: "turn_completed",
              summary: "第二轮流式结果：保持在同一个气泡内且不重复。",
            },
          } satisfies SemanticEvent)
        ),
      });
    });

    await waitFor(() => {
      const matches = screen.getAllByText("第二轮流式结果：保持在同一个气泡内且不重复。");
      expect(matches).toHaveLength(1);
    });

    // Verify switching to an unhydrated session triggers attachSession
    attachSpy.mockClear();
    const secondSessionBtn = screen.getByText("待切换历史会话").closest("button");
    expect(secondSessionBtn).not.toBeNull();
    fireEvent.click(secondSessionBtn!);
    await waitFor(() => {
      expect(attachSpy).toHaveBeenCalledWith("ses_switch_02", 0, 0);
    });
  });

  it("2. renders chronological per-turn layout (User -> Turn Activity Accordion -> Assistant Reply) with assistant below its tools", () => {
    const { container } = render(
      <ConversationCanvas
        {...buildCanvasProps({
          messages: [
            { id: "u1", role: "user", content: "第一轮问题", stateRev: 1, ledgerSeq: 1 },
            { id: "a1", role: "assistant", content: "第一轮完整回复", stateRev: 2, ledgerSeq: 4 },
            { id: "u2", role: "user", content: "第二轮问题", stateRev: 3, ledgerSeq: 5 },
            { id: "a2", role: "assistant", content: "第二轮完整回复", stateRev: 4, ledgerSeq: 8 },
          ],
          toolTraces: [
            {
              call_id: "c1",
              tool_name: "fs_read",
              summary: "Read src/App.tsx",
              arguments_preview: '{"path":"src/App.tsx"}',
              output_preview: "ok",
              status: "succeeded",
              duration_ms: 12,
              ledgerSeq: 2,
              turnIndex: 1,
            },
            {
              call_id: "c2",
              tool_name: "pty_exec",
              summary: "Run tests",
              arguments_preview: '{"command":"npm test"}',
              output_preview: "passed",
              status: "succeeded",
              duration_ms: 210,
              ledgerSeq: 6,
              turnIndex: 2,
            },
          ],
        })}
      />
    );

    // ZERO legacy bottom flat tool chain
    expect(container.querySelector(".nx-tool-chain")).toBeNull();

    const turns = container.querySelectorAll(".nx-turn-group");
    expect(turns).toHaveLength(2);

    const u1 = screen.getByText("第一轮问题");
    const acc1 = turns[0].querySelector(".nx-turn-activity");
    const a1 = screen.getByText("第一轮完整回复");
    const u2 = screen.getByText("第二轮问题");
    const acc2 = turns[1].querySelector(".nx-turn-activity");
    const a2 = screen.getByText("第二轮完整回复");

    expect(acc1).not.toBeNull();
    expect(acc2).not.toBeNull();

    // Strict chronological DOM order: u1 < acc1 < a1 < u2 < acc2 < a2
    expect(u1.compareDocumentPosition(acc1!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(acc1!.compareDocumentPosition(a1) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(a1.compareDocumentPosition(u2) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(u2.compareDocumentPosition(acc2!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(acc2!.compareDocumentPosition(a2) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("3. collapses completed turn tools in balanced mode with zero raw JSON previews, and expands readable steps + pretty JSON on click", () => {
    const traces: ToolCallTrace[] = [
      {
        call_id: "tc_rwi_ok",
        tool_name: "mcp__nexus-computer-use__computer_use_call",
        summary: '{"arguments":{"app":"T3Go"}}',
        arguments_preview: '{"tool_name":"computer.discover","arguments":{"app_name":"T3Go","host":"mac-host"}}',
        output_preview: '{"ok":true,"count":3}',
        status: "succeeded",
        duration_ms: 180,
        turnIndex: 1,
      },
      {
        call_id: "tc_search_ok",
        tool_name: "tool_search",
        summary: "search",
        arguments_preview: '{"query":"computer.observe"}',
        output_preview: '{"matches":["computer.observe"]}',
        status: "succeeded",
        duration_ms: 45,
        turnIndex: 1,
      },
      {
        call_id: "tc_rwi_bad",
        tool_name: "mcp__nexus-computer-use__computer_use_call",
        summary: "observe failed",
        arguments_preview: '{"tool_name":"computer.observe","arguments":{"window_id":"bad"}}',
        output_preview: '{"goal_verified":false,"code":"invalid_arguments","message":"missing target"}',
        status: "succeeded", // Historical DB trace marked succeeded despite error payload!
        duration_ms: 175,
        turnIndex: 1,
      },
    ];

    const { container } = render(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionStatus: "idle",
          messages: [
            { id: "u1", role: "user", content: "观察 T3Go 窗口", stateRev: 1 },
            { id: "a1", role: "assistant", content: "已整理窗口状态。", stateRev: 2 },
          ],
          toolTraces: traces,
        })}
      />
    );

    // ZERO raw balanced JSON preview <pre> blocks
    expect(container.querySelector(".nx-tool-balanced-preview")).toBeNull();

    // Collapsed by default in balanced mode when turn is completed
    const accordionToggle = container.querySelector(
      ".nx-turn-activity-header"
    ) as HTMLButtonElement | null;
    expect(accordionToggle).not.toBeNull();
    expect(accordionToggle).toHaveAttribute("aria-expanded", "false");
    expect(accordionToggle?.textContent).toContain("已探索 1 个文件");
    expect(accordionToggle?.textContent).toContain("桌面交互 2 步");
    expect(accordionToggle?.textContent).toContain("1 项异常");
    expect(container.querySelector(".nx-turn-activity-rail")).toBeNull();

    // Expand accordion -> clean human-readable step rows, no raw machine name on step row
    fireEvent.click(accordionToggle!);
    expect(accordionToggle).toHaveAttribute("aria-expanded", "true");
    expect(container.querySelector(".nx-tool-balanced-preview")).toBeNull();

    const stepTitles = Array.from(container.querySelectorAll(".nx-activity-step-title")).map(
      (el) => el.textContent
    );
    expect(stepTitles).toEqual(["执行了桌面交互", "已查阅 1 个文件", "执行了桌面交互"]);

    // Concise target detail & honest red error pill for historical failed payload
    expect(container.textContent).toContain("T3Go · mac-host");
    expect(container.textContent).toContain("参数无效");
    const failedStep = container.querySelector(".nx-activity-step.is-status-failed");
    expect(failedStep).not.toBeNull();

    // v0.3.0 L2 strictly routes detailed JSON inspection to InspectorDrawer (zero inline 220px <pre> drawers)
    expect(container.querySelector(".nx-activity-step-drawer")).toBeNull();
    expect(container.querySelector("pre.nx-tool-io-pre")).toBeNull();
  });

  it("4. emits ZERO per-token reportTelemetry calls during 50 rapid TokenDelta frames", async () => {
    let wireHandler: ((frame: DecodedWireFrame) => void) | null = null;
    const origSubWire = nexusBridge.subscribeWireFrames.bind(nexusBridge);
    vi.spyOn(nexusBridge, "subscribeWireFrames").mockImplementation(async (cb) => {
      wireHandler = cb;
      return origSubWire(cb);
    });
    vi.spyOn(nexusBridge, "listSessions").mockResolvedValue({
      kind: "session_list",
      sessions: [
        {
          session_id: "ses_main_001",
          project_id: "prj_default",
          title: "流式性能会话",
          worktree_path: null,
          branch: "main",
          status: "idle",
          state_rev: 1,
          last_ledger_seq: 0,
          last_stream_seq: 0,
          updated_at_ms: Date.now(),
        },
      ],
    });
    const telemetrySpy = vi.spyOn(nexusBridge, "reportTelemetry");

    render(<App />);

    await waitFor(() => {
      expect(screen.getByText("有什么我可以帮你的？")).toBeInTheDocument();
      expect(wireHandler).not.toBeNull();
    });

    // Commit user prompt first so session transitions to active canvas
    act(() => {
      wireHandler?.({
        tag: FrameTag.SemanticEvent,
        channelId: 0,
        payload: utf8Encoder.encode(
          JSON.stringify({
            session_id: "ses_main_001",
            ledger_seq: 100,
            state_rev: 2,
            payload: { event: "user_prompt_committed", prompt: "流式性能压测" },
          } satisfies SemanticEvent)
        ),
      });
    });

    await waitFor(() => {
      expect(screen.getByText("流式性能压测")).toBeInTheDocument();
    });

    // Clear initial mount telemetry calls
    telemetrySpy.mockClear();

    // Stream 50 rapid TokenDelta frames
    act(() => {
      for (let i = 1; i <= 50; i += 1) {
        wireHandler?.({
          tag: FrameTag.TokenDelta,
          channelId: 0,
          payload: utf8Encoder.encode(
            JSON.stringify({
              session_id: "ses_main_001",
              stream_seq: i,
              superstep: 2,
              lane: "assistant",
              delta: `字${i}`,
            })
          ),
        });
      }
    });

    await waitFor(() => {
      expect(screen.getByText(/字1字2.*字50/)).toBeInTheDocument();
    });

    // Zero telemetry storm during token streaming!
    expect(telemetrySpy).toHaveBeenCalledTimes(0);
  });

  it("5. deduplicates SemanticEvent double delivery across wire frames and semantic bus by ledger_seq", async () => {
    let wireHandler: ((frame: DecodedWireFrame) => void) | null = null;
    const semanticHandlers: Array<(ev: SemanticEvent) => void> = [];

    const origSubWire = nexusBridge.subscribeWireFrames.bind(nexusBridge);
    vi.spyOn(nexusBridge, "subscribeWireFrames").mockImplementation(async (cb) => {
      wireHandler = cb;
      return origSubWire(cb);
    });
    const origListenSem = nexusBridge.listenSemanticEvents.bind(nexusBridge);
    vi.spyOn(nexusBridge, "listenSemanticEvents").mockImplementation(async (cb) => {
      semanticHandlers.push(cb);
      return origListenSem(cb);
    });
    vi.spyOn(nexusBridge, "listSessions").mockResolvedValue({
      kind: "session_list",
      sessions: [
        {
          session_id: "ses_main_001",
          project_id: "prj_default",
          title: "去重验证会话",
          worktree_path: null,
          branch: "main",
          status: "idle",
          state_rev: 1,
          last_ledger_seq: 0,
          last_stream_seq: 0,
          updated_at_ms: Date.now(),
        },
      ],
    });

    const { container } = render(<App />);
    await waitFor(() => {
      expect(wireHandler).not.toBeNull();
    });
    // v0.3.0 eliminates duplicate listenSemanticEvents subscription (single wire source of truth)
    expect(semanticHandlers).toHaveLength(0);

    const emitDuplicate = (ev: SemanticEvent) => {
      const payload = utf8Encoder.encode(JSON.stringify(ev));
      // Emit same ledger_seq twice over wire to verify strict ledger_seq deduplication
      wireHandler?.({ tag: FrameTag.SemanticEvent, channelId: 0, payload });
      wireHandler?.({ tag: FrameTag.SemanticEvent, channelId: 0, payload });
    };

    act(() => {
      emitDuplicate({
        session_id: "ses_main_001",
        ledger_seq: 201,
        state_rev: 2,
        payload: { event: "user_prompt_committed", prompt: "去重测试" },
      });
      emitDuplicate({
        session_id: "ses_main_001",
        ledger_seq: 202,
        state_rev: 2,
        payload: {
          event: "tool_call_observed",
          trace: {
            call_id: "dup_call_1",
            tool_name: "fs_read",
            summary: "Read README.md",
            arguments_preview: '{"path":"README.md"}',
            output_preview: null,
            status: "running",
            duration_ms: null,
          },
        },
      });
      // Update same call_id at next ledger_seq (running -> succeeded) MUST apply
      emitDuplicate({
        session_id: "ses_main_001",
        ledger_seq: 203,
        state_rev: 2,
        payload: {
          event: "tool_call_observed",
          trace: {
            call_id: "dup_call_1",
            tool_name: "fs_read",
            summary: "Read README.md",
            arguments_preview: '{"path":"README.md"}',
            output_preview: "# Nexus",
            status: "succeeded",
            duration_ms: 9,
          },
        },
      });
      emitDuplicate({
        session_id: "ses_main_001",
        ledger_seq: 204,
        state_rev: 2,
        payload: {
          event: "graph_node_transition",
          node: "planner",
          status: "completed",
          attempt: 1,
          detail: "done",
        },
      });
      emitDuplicate({
        session_id: "ses_main_001",
        ledger_seq: 205,
        state_rev: 3,
        payload: { event: "turn_completed", summary: "去重完成。" },
      });
    });

    await waitFor(() => {
      expect(screen.getAllByText("去重测试")).toHaveLength(1);
      expect(screen.getAllByText("去重完成。")).toHaveLength(1);
    });

    // Accordion summary shows exactly 1 explored file (not duplicated to 2!)
    const header = container.querySelector(".nx-turn-activity-header");
    expect(header?.textContent).toContain("已探索 1 个文件");
    expect(header?.textContent).not.toContain("2 个文件");
  });

  it("6. formats SessionDetailCard compact pill cleanly and keeps TopHeaderBar RWI calm while idle", () => {
    const { rerender } = render(
      <SessionDetailCard
        dict={DICTIONARIES["zh-CN"]}
        sessionId="ses_pill_01"
        sessionStatus="idle"
        selectedModelLabel="group/chatgpt-auto"
        reasoningEffort="medium"
        projectName="nexus"
        branchLabel="main"
        turnCount={2}
        toolCallCount={4}
        totalToolDurationMs={420}
        estimatedTokens={1800}
      />
    );

    const pillModel = document.querySelector(".nx-session-detail-pill-model");
    expect(pillModel?.textContent).toBe("chatgpt-auto · 中");

    rerender(
      <TopHeaderBar
        dict={DICTIONARIES["zh-CN"]}
        sidebarCollapsed={false}
        sessionTitle="RWI 静默测试"
        branchLabel="main"
        rwiModeEnabled={true}
        rwiStatus={{
          enabled: true,
          preferred_substrate: "rwi",
          rwi_binary_path: "",
          rwi_profile_path: "",
          rwi_binary_found: true,
          rwi_profile_found: true,
          rwi_agent_running: true,
          rwi_version: "1.0",
          tool_count: 10,
          paired_devices: [],
          active_leases: [],
          self_tamper_lock: true,
          live_hud_default: true,
          notes: [],
        }}
        rwiTurnActive={false}
        pendingApprovalCount={0}
        inspectorOpen={false}
        inspectorTab="artifacts"
        diffCount={0}
        artifactCount={0}
        contextPopoverOpen={false}
        contextBreakdown={null}
        sessionCost={null}
        selectedModel="group/chatgpt-auto"
        btwOpen={false}
        onToggleSidebar={() => {}}
        onToggleInspector={() => {}}
        onEmergencyStopRwi={() => {}}
        onOpenPendingApproval={() => {}}
        onToggleInspectorTab={() => {}}
        onToggleContextPopover={() => {}}
        onCloseContextPopover={() => {}}
        onCompactSession={async () => {}}
        onSwitchSessionModel={async () => {}}
        onToggleBtw={() => {}}
      />
    );

    // Calm standby status chip when idle with 0 active leases (NO screaming red stop button)
    expect(screen.getByText("RWI 就绪")).toBeInTheDocument();
    expect(document.querySelector('[data-automation-id="nx-topbar-btn-rwi-stop"]')).toBeNull();

    // Active lease -> Emergency Stop button appears immediately
    rerender(
      <TopHeaderBar
        dict={DICTIONARIES["zh-CN"]}
        sidebarCollapsed={false}
        sessionTitle="RWI 活动测试"
        branchLabel="main"
        rwiModeEnabled={true}
        rwiStatus={{
          enabled: true,
          preferred_substrate: "rwi",
          rwi_binary_path: "",
          rwi_profile_path: "",
          rwi_binary_found: true,
          rwi_profile_found: true,
          rwi_agent_running: true,
          rwi_version: "1.0",
          tool_count: 10,
          paired_devices: [],
          active_leases: ["lease-mac-1"],
          self_tamper_lock: true,
          live_hud_default: true,
          notes: [],
        }}
        rwiTurnActive={true}
        pendingApprovalCount={0}
        inspectorOpen={false}
        inspectorTab="artifacts"
        diffCount={0}
        artifactCount={0}
        contextPopoverOpen={false}
        contextBreakdown={null}
        sessionCost={null}
        selectedModel="group/chatgpt-auto"
        btwOpen={false}
        onToggleSidebar={() => {}}
        onToggleInspector={() => {}}
        onEmergencyStopRwi={() => {}}
        onOpenPendingApproval={() => {}}
        onToggleInspectorTab={() => {}}
        onToggleContextPopover={() => {}}
        onCloseContextPopover={() => {}}
        onCompactSession={async () => {}}
        onSwitchSessionModel={async () => {}}
        onToggleBtw={() => {}}
      />
    );

    expect(document.querySelector('[data-automation-id="nx-topbar-btn-rwi-stop"]')).not.toBeNull();
  });

  it("7. morphs single composer Send/Stop button cleanly with zero .nx-midturn-btn clutter and full keyboard shortcuts", async () => {
    const onSubmitPrompt = vi.fn(async () => {});
    const onCancelTurn = vi.fn(async () => {});
    const onQueuePrompt = vi.fn(async () => {});
    const onSteerTurn = vi.fn(async () => {});

    const { container, rerender } = render(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionStatus: "idle",
          messages: [{ id: "u1", role: "user", content: "初始问题", stateRev: 1 }],
          onSubmitPrompt,
          onCancelTurn,
          onQueuePrompt,
          onSteerTurn,
        })}
      />
    );

    // 1) Idle -> shows Send button, zero .nx-midturn-btn clutter, zero stop button
    expect(container.querySelectorAll(".nx-midturn-btn")).toHaveLength(0);
    expect(container.querySelector('[data-automation-id="nx-composer-btn-stop-turn"]')).toBeNull();
    const idleSendBtn = container.querySelector(
      '[data-automation-id="nx-composer-btn-send"]'
    ) as HTMLButtonElement | null;
    expect(idleSendBtn).not.toBeNull();
    expect(idleSendBtn).toBeDisabled();

    // 2) Running + empty input -> morphs into enabled Stop button, zero separate steer/queue buttons
    rerender(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionStatus: "running",
          messages: [{ id: "u1", role: "user", content: "执行中任务", stateRev: 1 }],
          onSubmitPrompt,
          onCancelTurn,
          onQueuePrompt,
          onSteerTurn,
        })}
      />
    );

    expect(container.querySelectorAll(".nx-midturn-btn")).toHaveLength(0);
    expect(container.querySelector('[data-automation-id="nx-composer-btn-steer-turn"]')).toBeNull();
    expect(container.querySelector('[data-automation-id="nx-composer-btn-queue-prompt"]')).toBeNull();
    expect(container.querySelector('[data-automation-id="nx-composer-btn-send"]')).toBeNull();

    const stopBtn = container.querySelector(
      '[data-automation-id="nx-composer-btn-stop-turn"]'
    ) as HTMLButtonElement | null;
    expect(stopBtn).not.toBeNull();
    expect(stopBtn).toBeEnabled();
    expect(stopBtn).toHaveClass("nx-composer-send-btn", "is-stop");

    fireEvent.click(stopBtn!);
    await waitFor(() => {
      expect(onCancelTurn).toHaveBeenCalledTimes(1);
    });

    // Pressing double-Escape inside empty composer while running cancels turn cleanly (v0.3.0 Esc hierarchy)
    const textarea = container.querySelector(
      '[data-automation-id="nx-composer-input-prompt"]'
    ) as HTMLTextAreaElement;
    fireEvent.keyDown(textarea, { key: "Escape" });
    fireEvent.keyDown(textarea, { key: "Escape" });
    await waitFor(() => {
      expect(onCancelTurn).toHaveBeenCalledTimes(2);
    });

    // 3) Running + typed text -> keeps Stop button persistently accessible alongside mid-turn Send
    fireEvent.change(textarea, { target: { value: "下一轮补充要求" } });
    expect(container.querySelector('[data-automation-id="nx-composer-btn-stop-turn"]')).not.toBeNull();
    const midturnSendBtn = container.querySelector(
      '[data-automation-id="nx-composer-btn-send"]'
    ) as HTMLButtonElement | null;
    expect(midturnSendBtn).not.toBeNull();
    expect(midturnSendBtn).toBeEnabled();
    expect(midturnSendBtn).toHaveClass("nx-composer-send-btn", "is-midturn-send");
    expect(container.querySelectorAll(".nx-composer-kbd-hint")).toHaveLength(0);
    expect(container.querySelectorAll(".nx-composer-kbd-steer-link")).toHaveLength(0);
    expect(midturnSendBtn?.title).toContain("⌘Enter 立即纠偏");

    // Shift+Enter inserts newline and calls NEITHER queue nor steer
    fireEvent.keyDown(textarea, { key: "Enter", shiftKey: true });
    expect(onQueuePrompt).not.toHaveBeenCalled();
    expect(onSteerTurn).not.toHaveBeenCalled();

    // Plain Enter calls onQueuePrompt
    fireEvent.keyDown(textarea, { key: "Enter" });
    await waitFor(() => {
      expect(onQueuePrompt).toHaveBeenCalledWith("下一轮补充要求", []);
    });
    expect(onSteerTurn).not.toHaveBeenCalled();

    // Typing again + Cmd+Enter calls onSteerTurn (real-time mid-turn steer)
    fireEvent.change(textarea, { target: { value: "请改用更简洁的方案" } });
    fireEvent.keyDown(textarea, { key: "Enter", metaKey: true });
    await waitFor(() => {
      expect(onSteerTurn).toHaveBeenCalledWith("请改用更简洁的方案");
    });

    // Ctrl+Enter is the cross-platform steer equivalent.
    fireEvent.change(textarea, { target: { value: "请保留错误处理" } });
    fireEvent.keyDown(textarea, { key: "Enter", ctrlKey: true });
    await waitFor(() => {
      expect(onSteerTurn).toHaveBeenCalledWith("请保留错误处理");
    });

    // Typing again + clicking morphing Send button calls onQueuePrompt
    fireEvent.change(textarea, { target: { value: "点击按钮排队发送" } });
    const clickSendBtn = container.querySelector(
      '[data-automation-id="nx-composer-btn-send"]'
    ) as HTMLButtonElement;
    fireEvent.click(clickSendBtn);
    await waitFor(() => {
      expect(onQueuePrompt).toHaveBeenCalledWith("点击按钮排队发送", []);
    });
    expect(onSubmitPrompt).not.toHaveBeenCalled();
  });

  it("8. supports inline text-selection annotation pill, popover composer, and non-interrupting BTW steer queue", async () => {
    const onSteerTurn = vi.fn(async () => {});
    const onCancelTurn = vi.fn(async () => {});

    const { container } = render(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionStatus: "running",
          messages: [
            { id: "u1", role: "user", content: "帮我设计缓存策略", stateRev: 1 },
            {
              id: "a1",
              role: "assistant",
              content: "建议优先采用两级缓存并配置 60 秒过期时间。",
              stateRev: 2,
              streaming: true,
            },
          ],
          onSteerTurn,
          onCancelTurn,
        })}
      />
    );

    const stream = container.querySelector(".nx-message-stream") as HTMLElement;
    const replyEl = screen.getByText(/建议优先采用两级缓存并配置 60 秒过期时间/);
    const textNode = replyEl.firstChild ?? replyEl;

    const mockRange = {
      startContainer: textNode,
      endContainer: textNode,
      commonAncestorContainer: textNode,
      getBoundingClientRect: () =>
        ({
          left: 120,
          top: 140,
          right: 280,
          bottom: 162,
          width: 160,
          height: 22,
          x: 120,
          y: 140,
          toJSON: () => {},
        }) as DOMRect,
    };

    const removeAllRanges = vi.fn();
    vi.spyOn(window, "getSelection").mockReturnValue({
      isCollapsed: false,
      rangeCount: 1,
      toString: () => "两级缓存并配置 60 秒过期时间",
      getRangeAt: () => mockRange as unknown as Range,
      removeAllRanges,
    } as unknown as Selection);

    fireEvent.mouseUp(stream);

    // Floating Liquid Glass pill appears with [批注] and [复制]
    const toolbar = await screen.findByRole("toolbar", { name: "划词操作" });
    expect(toolbar).toBeInTheDocument();
    const annotateBtn = container.querySelector(
      '[data-automation-id="nx-selection-btn-annotate"]'
    ) as HTMLButtonElement | null;
    expect(annotateBtn).not.toBeNull();
    expect(container.querySelector('[data-automation-id="nx-selection-btn-copy"]')).not.toBeNull();

    // Open inline annotation mini-composer popover
    fireEvent.click(annotateBtn!);
    const dialog = await screen.findByRole("dialog", { name: "添加划词批注" });
    expect(dialog).toBeInTheDocument();
    expect(dialog.textContent).toContain("两级缓存并配置 60 秒过期时间");

    const noteInput = container.querySelector(
      '[data-automation-id="nx-selection-annot-input"]'
    ) as HTMLTextAreaElement;
    fireEvent.change(noteInput, { target: { value: "TTL 改成 15 秒并保留降级开关" } });

    // Submit via Enter (non-interrupting BTW steer, NEVER calls onCancelTurn!)
    fireEvent.keyDown(noteInput, { key: "Enter" });

    await waitFor(() => {
      expect(onSteerTurn).toHaveBeenCalledTimes(1);
    });
    expect(onSteerTurn).toHaveBeenCalledWith(
      "[用户划词批注] 针对内容「两级缓存并配置 60 秒过期时间」的批注：TTL 改成 15 秒并保留降级开关"
    );
    expect(onCancelTurn).not.toHaveBeenCalled();

    // Live BTW Annotation Strip renders cleanly above composer
    const strip = container.querySelector('[data-automation-id="nx-inline-annot-strip"]');
    expect(strip).not.toBeNull();
    expect(strip?.textContent).toContain("1 条批注待注入");
    expect(strip?.textContent).toContain("TTL 改成 15 秒并保留降级开关");
  });

  it("9. wires App.tsx inline selection annotation through steerTurn(weight=1.8) and marks injected on turn_steered", async () => {
    let wireHandler: ((frame: DecodedWireFrame) => void) | null = null;
    const origSubWire = nexusBridge.subscribeWireFrames.bind(nexusBridge);
    vi.spyOn(nexusBridge, "subscribeWireFrames").mockImplementation(async (cb) => {
      wireHandler = cb;
      return origSubWire(cb);
    });

    vi.spyOn(nexusBridge, "listSessions").mockResolvedValue({
      kind: "session_list",
      sessions: [
        {
          session_id: "ses_annot_e2e",
          project_id: "prj_default",
          title: "划词批注端到端会话",
          worktree_path: null,
          branch: "main",
          status: "running",
          state_rev: 2,
          last_ledger_seq: 2,
          last_stream_seq: 0,
          updated_at_ms: Date.now(),
        },
      ],
    });

    vi.spyOn(nexusBridge, "attachSession").mockResolvedValue({
      kind: "attached",
      summary: {
        session_id: "ses_annot_e2e",
        project_id: "prj_default",
        title: "划词批注端到端会话",
        worktree_path: null,
        branch: "main",
        status: "running",
        state_rev: 2,
        last_ledger_seq: 2,
        last_stream_seq: 0,
        updated_at_ms: Date.now(),
      },
      missed_events: [
        {
          session_id: "ses_annot_e2e",
          ledger_seq: 1,
          state_rev: 1,
          payload: { event: "user_prompt_committed", prompt: "分析并发模型" },
        },
        {
          session_id: "ses_annot_e2e",
          ledger_seq: 2,
          state_rev: 2,
          payload: {
            event: "turn_completed",
            summary: "当前通道使用无界队列处理突发请求。",
          },
        },
      ],
    });

    // Return command_applied without auto-emitting turn_steered so we can assert pending -> injected transition
    const steerSpy = vi.spyOn(nexusBridge, "steerTurn").mockResolvedValue({
      kind: "command_applied",
      command_id: "cmd_steer_annot",
      new_state_rev: 3,
    });
    const cancelSpy = vi.spyOn(nexusBridge, "cancelTurn");

    const { container } = render(<App />);

    const replyEl = await screen.findByText("当前通道使用无界队列处理突发请求。");
    const stream = container.querySelector(".nx-message-stream") as HTMLElement;
    const textNode = replyEl.firstChild ?? replyEl;

    const mockRange = {
      startContainer: textNode,
      endContainer: textNode,
      commonAncestorContainer: textNode,
      getBoundingClientRect: () =>
        ({
          left: 100,
          top: 120,
          right: 260,
          bottom: 142,
          width: 160,
          height: 22,
          x: 100,
          y: 120,
          toJSON: () => {},
        }) as DOMRect,
    };

    vi.spyOn(window, "getSelection").mockReturnValue({
      isCollapsed: false,
      rangeCount: 1,
      toString: () => "无界队列处理突发请求",
      getRangeAt: () => mockRange as unknown as Range,
      removeAllRanges: vi.fn(),
    } as unknown as Selection);

    if (document.activeElement instanceof HTMLElement) {
      document.activeElement.blur();
    }
    fireEvent.mouseUp(stream);
    const annotateBtn = await screen.findByRole("button", { name: "批注" });
    fireEvent.click(annotateBtn);

    const noteInput = container.querySelector(
      '[data-automation-id="nx-selection-annot-input"]'
    ) as HTMLTextAreaElement;
    fireEvent.change(noteInput, { target: { value: "改成有界背压队列" } });
    const submitBtn = container.querySelector(
      '[data-automation-id="nx-selection-annot-submit"]'
    ) as HTMLButtonElement;
    fireEvent.click(submitBtn);

    const expectedGuidance = "[用户划词批注] 针对内容「无界队列处理突发请求」的批注：改成有界背压队列";
    await waitFor(() => {
      expect(steerSpy).toHaveBeenCalledWith("ses_annot_e2e", expectedGuidance, 1.8);
    });
    expect(cancelSpy).not.toHaveBeenCalled();

    // Pending badge visible above composer
    const strip = container.querySelector('[data-automation-id="nx-inline-annot-strip"]');
    expect(strip?.textContent).toContain("1 条批注待注入");

    // Emit SemanticEvent turn_steered -> flips to ✓ 已注入本轮请求
    act(() => {
      wireHandler?.({
        tag: FrameTag.SemanticEvent,
        channelId: 0,
        payload: utf8Encoder.encode(
          JSON.stringify({
            session_id: "ses_annot_e2e",
            ledger_seq: 3,
            state_rev: 3,
            payload: {
              event: "turn_steered",
              guidance: expectedGuidance,
              weight: 1.8,
              steered_by: "Nexus.app",
            },
          } satisfies SemanticEvent)
        ),
      });
    });

    await waitFor(() => {
      expect(
        container.querySelector('[data-automation-id="nx-inline-annot-strip"]')?.textContent
      ).toContain("✓ 已注入本轮请求");
    });
  });

  it("10. uses icon-only permission trigger with Full Access secondary confirmation guard and clean icon-only message actions", async () => {
    const onSelectPermissionMode = vi.fn();
    const { container } = render(
      <ConversationCanvas
        {...buildCanvasProps({
          permissionMode: "ask",
          onSelectPermissionMode,
          messages: [
            { id: "m-u-1", role: "user", content: "测试极简栏", stateRev: 1, ledgerSeq: 1 },
            { id: "m-a-1", role: "assistant", content: "收到，已处理完毕。", stateRev: 2, ledgerSeq: 2 },
          ],
        })}
      />
    );

    // 1. Assistant message action bar has NO "保存为制品" button and pure icon-only buttons with tooltips
    expect(container.querySelector('[data-automation-id^="nx-msg-artifact-"]')).toBeNull();
    const msgActions = Array.from(container.querySelectorAll(".nx-msg-action-btn"));
    expect(msgActions.length).toBeGreaterThanOrEqual(4);
    for (const btn of msgActions) {
      expect(btn.getAttribute("data-tooltip")).toBeTruthy();
      expect(btn.textContent?.trim()).toBe("");
    }

    // 2. Permission trigger is icon-only visually (sr-only label) with tooltip, and selecting Full Access requires secondary confirmation
    const permBtn = container.querySelector(
      '[data-automation-id="nx-composer-btn-permission-mode"]'
    ) as HTMLButtonElement;
    expect(permBtn).toBeTruthy();
    expect(permBtn.getAttribute("data-tooltip")).toContain("权限模式");
    expect(permBtn.querySelector(".nx-sr-only")?.textContent).toBeTruthy();

    fireEvent.click(permBtn);
    const fullOpt = container.querySelector(
      '[data-automation-id="nx-composer-perm-opt-full_access"]'
    ) as HTMLButtonElement;
    expect(fullOpt).toBeTruthy();
    fireEvent.click(fullOpt);

    // Must NOT immediately escalate without secondary confirmation
    expect(onSelectPermissionMode).not.toHaveBeenCalled();
    expect(await screen.findByRole("alertdialog")).toBeInTheDocument();

    const confirmBtn = container.querySelector(
      '[data-automation-id="nx-composer-perm-confirm-full-access"]'
    ) as HTMLButtonElement;
    expect(confirmBtn).toBeTruthy();
    fireEvent.click(confirmBtn);
    expect(onSelectPermissionMode).toHaveBeenCalledWith("full_access");
  });
});
