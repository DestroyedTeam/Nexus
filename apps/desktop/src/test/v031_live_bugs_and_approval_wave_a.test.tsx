import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { App, failCurrentTurn } from "../App";
import {
  ConversationCanvas,
  type ConversationCanvasProps,
  type ConversationMessage,
} from "../components/ConversationCanvas";
import { L1ApprovalModal } from "../components/L1ApprovalModal";
import { MarkdownProse } from "../components/MarkdownProse";
import { DICTIONARIES } from "../lib/i18n";
import { __resetPreviewFallbackForTests, nexusBridge } from "../lib/tauriBridge";
import {
  FrameTag,
  type ApprovalRequest,
  type DecodedWireFrame,
  type SemanticEvent,
  type SessionSummary,
  type StagedDiffBatchSummary,
} from "../lib/wireProtocol";

const utf8Encoder = new TextEncoder();

function encodeSemanticFrame(ev: SemanticEvent): DecodedWireFrame {
  return {
    tag: FrameTag.SemanticEvent,
    channelId: 0,
    payload: utf8Encoder.encode(JSON.stringify(ev)),
  };
}

function makeSession(overrides: Partial<SessionSummary> & { session_id: string }): SessionSummary {
  return {
    project_id: "prj_01JNXS0000COREHARNESS00001",
    title: overrides.session_id,
    worktree_path: "/workspace/nexus",
    branch: "main",
    status: "idle",
    state_rev: 5,
    last_ledger_seq: 10,
    last_stream_seq: 0,
    updated_at_ms: Date.now(),
    ...overrides,
  };
}

function buildCanvasProps(
  overrides: Partial<ConversationCanvasProps> = {}
): ConversationCanvasProps {
  return {
    dict: DICTIONARIES["zh-CN"],
    sessionId: "ses_wave_a",
    sessionStatus: "idle",
    projectName: "nexus",
    projectRootPath: "/workspace/nexus",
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
    selectedModel: "auto/deepseek-v4-pro",
    permissionMode: "ask",
    fontSizePx: 14,
    rwiModeEnabled: false,
    rwiStatus: null,
    composerInputRef: React.createRef<HTMLTextAreaElement>(),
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

describe("Wave-A Lane 4: Desktop Live Bugs, Model Popover Purification, T13 Resilience", () => {
  beforeEach(() => {
    window.localStorage?.clear?.();
    __resetPreviewFallbackForTests();
    vi.restoreAllMocks();
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("1. V031-LIVE-4: background session approval NEVER ambushes Desktop with blocking L1ApprovalModal", async () => {
    const activeSession = makeSession({
      session_id: "ses_active_main",
      title: "当前活跃会话",
      status: "idle",
    });
    const bgSession = makeSession({
      session_id: "ses_bg_cli",
      title: "后台 CLI 任务",
      status: "running",
    });

    let emitFrame: ((frame: DecodedWireFrame) => void) | null = null;
    vi.spyOn(nexusBridge, "subscribeWireFrames").mockImplementation(async (cb) => {
      emitFrame = cb;
      return () => {
        emitFrame = null;
      };
    });
    vi.spyOn(nexusBridge, "listSessions").mockResolvedValue({
      kind: "session_list",
      sessions: [activeSession, bgSession],
    });
    vi.spyOn(nexusBridge, "attachSession").mockImplementation(async (sid) => ({
      kind: "attached",
      summary: sid === activeSession.session_id ? activeSession : bgSession,
      missed_events: [],
    }));

    const { container } = render(<App />);

    await waitFor(() => {
      expect(emitFrame).not.toBeNull();
      expect(screen.getAllByText("当前活跃会话").length).toBeGreaterThan(0);
    });

    const bgApproval: ApprovalRequest = {
      approval_id: "apr_bg_001",
      session_id: bgSession.session_id,
      expected_state_rev: 6,
      risk_level: "l1_sensitive",
      title: "Approve fs_write",
      summary: "`fs_write` requires approval (src/bg.ts)",
      diff_preview: JSON.stringify({ path: "src/bg.ts", content: "export const bg = true;\n" }),
      created_at_ms: Date.now(),
      expires_at_ms: null,
    };

    act(() => {
      emitFrame?.(
        encodeSemanticFrame({
          session_id: bgSession.session_id,
          ledger_seq: 11,
          state_rev: 6,
          payload: { event: "approval_pending", request: bgApproval },
        })
      );
    });

    // Background session approval MUST NOT open blocking L1ApprovalModal or mark shell inert
    expect(container.querySelector(".nx-approval-dialog")).toBeNull();
    expect(container.querySelector(".nx-app-shell")?.hasAttribute("inert")).toBe(false);

    // Active session approval MUST open the blocking L1ApprovalModal
    const activeApproval: ApprovalRequest = {
      approval_id: "apr_active_002",
      session_id: activeSession.session_id,
      expected_state_rev: 6,
      risk_level: "l1_sensitive",
      title: "Approve edit",
      summary: "`edit` requires approval (src/main.ts)",
      diff_preview: JSON.stringify({
        path: "src/main.ts",
        old_string: "const v = 1;",
        new_string: "const v = 2;",
      }),
      created_at_ms: Date.now(),
      expires_at_ms: null,
    };

    act(() => {
      emitFrame?.(
        encodeSemanticFrame({
          session_id: activeSession.session_id,
          ledger_seq: 12,
          state_rev: 6,
          payload: { event: "approval_pending", request: activeApproval },
        })
      );
    });

    const dialog = await waitFor(() => {
      const el = container.querySelector(".nx-approval-dialog");
      expect(el).not.toBeNull();
      return el as HTMLElement;
    });
    expect(dialog.textContent).toContain(DICTIONARIES["zh-CN"].approval.titleFileEdit);
    expect(dialog.textContent).toContain("src/main.ts");
  });

  it("2. V031-LIVE-5: L1ApprovalModal renders pure zh-CN / en-US copy and visual diff instead of raw JSON", () => {
    const jsonEditRequest: ApprovalRequest = {
      approval_id: "apr_edit_json",
      session_id: "ses_active",
      expected_state_rev: 4,
      risk_level: "l1_sensitive",
      title: "Approve fs_write",
      summary: '`fs_write` requires approval ({"path":"apps/desktop/src/demo.ts","old_string":"const a = 1;","new_string":"const a = 2;"})',
      diff_preview: JSON.stringify({
        path: "apps/desktop/src/demo.ts",
        old_string: "const a = 1;",
        new_string: "const a = 2;",
      }),
      created_at_ms: Date.now(),
      expires_at_ms: null,
    };

    const zhRender = render(
      <L1ApprovalModal
        dict={DICTIONARIES["zh-CN"]}
        locale="zh-CN"
        request={jsonEditRequest}
        sessionTitle="修复审批弹窗"
        onResolve={vi.fn().mockResolvedValue(undefined)}
        onDismissModal={vi.fn()}
      />
    );

    const zhDialog = zhRender.container.querySelector(".nx-approval-dialog") as HTMLElement;
    expect(zhDialog).not.toBeNull();
    const zhApproval = DICTIONARIES["zh-CN"].approval;
    // Pure zh-CN copy: no raw English approval jargon or raw JSON keys
    expect(zhDialog.textContent).toContain(zhApproval.titleFileEdit);
    expect(zhDialog.textContent).toContain(zhApproval.deny);
    expect(zhDialog.textContent).toContain(zhApproval.approveOnce);
    expect(zhDialog.textContent).toContain(zhApproval.approveSession);
    expect(zhDialog.textContent).not.toContain("Approve fs_write");
    expect(zhDialog.textContent).not.toContain('"old_string"');
    expect(zhDialog.textContent).not.toContain('"new_string"');
    // Visual diff lines with red del & green add + file header
    expect(zhRender.container.querySelector(".nx-approval-diff-path")?.textContent).toContain(
      "apps/desktop/src/demo.ts"
    );
    expect(zhRender.container.querySelectorAll(".nx-udiff-line.is-del").length).toBeGreaterThan(0);
    expect(zhRender.container.querySelectorAll(".nx-udiff-line.is-add").length).toBeGreaterThan(0);
    // Button ARIA labels must also use localized title without English mixing
    const denyBtn = zhRender.container.querySelector(
      '[data-automation-id="nx-approval-btn-deny"]'
    ) as HTMLButtonElement;
    expect(denyBtn).not.toBeNull();
    expect(denyBtn.getAttribute("aria-label")).toContain(zhApproval.titleFileEdit);
    expect(denyBtn.getAttribute("aria-label")).not.toContain("Approve fs_write");

    zhRender.unmount();

    const enRender = render(
      <L1ApprovalModal
        dict={DICTIONARIES["en-US"]}
        locale="en-US"
        request={jsonEditRequest}
        sessionTitle="Fix approval modal"
        onResolve={vi.fn().mockResolvedValue(undefined)}
        onDismissModal={vi.fn()}
      />
    );
    const enApproval = DICTIONARIES["en-US"].approval;
    const enDialog = enRender.container.querySelector(".nx-approval-dialog") as HTMLElement;
    expect(enDialog.textContent).toContain(enApproval.titleFileEdit);
    expect(enDialog.textContent).toContain(enApproval.deny);
    expect(enDialog.textContent).not.toContain(zhApproval.titleFileEdit);
    expect(enDialog.textContent).not.toContain(zhApproval.deny);
    expect(enDialog.textContent).not.toContain('"old_string"');
  });

  it("3. V031-LIVE-8: MarkdownProse renders CJK bold adjacent to punctuation, thinking header is nowrap, and short sessions hide scroll-to-bottom", () => {
    const md = render(
      <MarkdownProse
        body={
          "提示：**满减规则**，以及（**重要**）和请看**《规范》**，和**（注意）**！价格**¥99.9**元与**100%**详情。\n\n```ts\nconst raw = \"**stay_literal**\";\n```"
        }
      />
    );
    const strongTexts = Array.from(md.container.querySelectorAll("strong")).map(
      (el) => el.textContent
    );
    expect(strongTexts).toContain("满减规则");
    expect(strongTexts).toContain("重要");
    expect(strongTexts).toContain("《规范》");
    expect(strongTexts).toContain("（注意）");
    expect(strongTexts).toContain("¥99.9");
    expect(strongTexts).toContain("100%");
    // Prose outside code block must not leak raw `**`
    const firstParagraph = md.container.querySelector("p");
    expect(firstParagraph?.textContent).not.toContain("**");
    // Fenced code block remains verbatim
    expect(md.container.querySelector("pre")?.textContent).toContain("**stay_literal**");
    md.unmount();

    // Short non-scrollable canvas: thinking label is nowrap AND `↓ 回到底部` is suppressed
    const { container } = render(
      <ConversationCanvas
        {...buildCanvasProps({
          messages: [
            { id: "u1", role: "user", content: "简短问题", stateRev: 1, ledgerSeq: 1 },
            {
              id: "a1",
              role: "assistant",
              content: "简短回答。",
              thinking: "正在检查状态",
              stateRev: 2,
              ledgerSeq: 2,
            },
          ],
        })}
      />
    );

    const thinkingLabel = container.querySelector(".nx-thinking-label") as HTMLElement | null;
    expect(thinkingLabel).not.toBeNull();
    expect(thinkingLabel?.style.whiteSpace).toBe("nowrap");
    expect(thinkingLabel?.style.flexShrink).toBe("0");

    const scroller = container.querySelector(".nx-canvas-scroll") as HTMLDivElement;
    Object.defineProperty(scroller, "clientHeight", { configurable: true, value: 600 });
    Object.defineProperty(scroller, "scrollHeight", { configurable: true, value: 420 });
    Object.defineProperty(scroller, "scrollTop", { configurable: true, value: 0, writable: true });

    fireEvent.wheel(scroller, { deltaY: -120 });
    fireEvent.scroll(scroller);
    expect(container.querySelector(".nx-scroll-bottom-btn")).toBeNull();
  });

  it("4. V031-LIVE-1 UI: Turn Diff pill keys strictly by turnId and hides rolled-back batches", () => {
    const turn1Batch: StagedDiffBatchSummary = {
      batch_id: "dfb_turn1",
      session_id: "ses_wave_a",
      label: "Turn 1 edit",
      rollback_available: true,
      created_at_ms: 1_000,
      ledger_seq: 2,
      turn_index: 1,
      files: [
        {
          path: "src/turn1.ts",
          before_sha256: "aaa",
          after_sha256: "bbb",
          unified_diff: "@@ -1 +1 @@\n-a\n+b",
          added_lines: 3,
          removed_lines: 1,
        },
      ],
    };

    const messages: ConversationMessage[] = [
      { id: "u1", role: "user", content: "修改 turn1.ts", stateRev: 1, ledgerSeq: 1 },
      { id: "a1", role: "assistant", content: "已修改 turn1.ts。", stateRev: 2, ledgerSeq: 2 },
      { id: "u2", role: "user", content: "顺便解释一下原理", stateRev: 3, ledgerSeq: 3 },
      { id: "a2", role: "assistant", content: "这是纯文字解释，没有文件改动。", stateRev: 4, ledgerSeq: 4 },
    ];

    const { container, rerender } = render(
      <ConversationCanvas
        {...buildCanvasProps({
          messages,
          stagedBatches: [turn1Batch],
        })}
      />
    );

    const turnSections = container.querySelectorAll("section.nx-turn-group");
    expect(turnSections).toHaveLength(2);
    // Turn 1 owns its pill; Turn 2 has ZERO diff pill bleed!
    expect(turnSections[0].querySelectorAll(".nx-turn-change-pill")).toHaveLength(1);
    expect(turnSections[0].querySelector(".nx-turn-change-pill")?.getAttribute("data-turn-id")).toBe(
      "turn-1-u1"
    );
    expect(turnSections[1].querySelectorAll(".nx-turn-change-pill")).toHaveLength(0);

    // Once rolled back (`status: "rolled_back"` / `rollback_available: false`), pill disappears cleanly
    rerender(
      <ConversationCanvas
        {...buildCanvasProps({
          messages,
          stagedBatches: [{ ...turn1Batch, rollback_available: false, status: "rolled_back" }],
        })}
      />
    );
    expect(container.querySelectorAll(".nx-turn-change-pill")).toHaveLength(0);
  });

  it("5. T13: send failure restores draft & attachments, >10 MiB attachment is blocked, and TurnFailed renders structured error card with Retry CTA", async () => {
    const failingSubmit = vi.fn().mockRejectedValue(new Error("UDS_TIMEOUT"));
    const retrySpy = vi.fn().mockResolvedValue(undefined);

    const failedMessages = failCurrentTurn(
      [{ id: "u_err", role: "user", content: "运行关键构建", stateRev: 1, ledgerSeq: 1 }],
      "ses_wave_a",
      "PROVIDER_503",
      "Upstream model gateway temporarily unavailable",
      null,
      2,
      2
    );

    const { container } = render(
      <ConversationCanvas
        {...buildCanvasProps({
          messages: failedMessages,
          onSubmitPrompt: failingSubmit,
          onRetryTurn: retrySpy,
        })}
      />
    );

    // Structured error card rendered with Retry CTA
    const errorCard = container.querySelector(".nx-turn-error-card") as HTMLElement | null;
    expect(errorCard).not.toBeNull();
    expect(errorCard?.getAttribute("role")).toBe("alert");
    expect(errorCard?.textContent).toContain("PROVIDER_503");
    expect(errorCard?.textContent).toContain("Upstream model gateway temporarily unavailable");

    const retryBtn = container.querySelector(".nx-turn-error-retry-btn") as HTMLButtonElement;
    expect(retryBtn).not.toBeNull();
    fireEvent.click(retryBtn);
    expect(retrySpy).toHaveBeenCalledWith("运行关键构建", 2);

    // Oversized (>10 MiB) attachment is rejected before base64 encoding
    const fileInput = container.querySelector('input[type="file"]') as HTMLInputElement;
    const hugeFile = new File(["x"], "huge.bin", { type: "application/octet-stream" });
    Object.defineProperty(hugeFile, "size", { value: 11 * 1024 * 1024 });
    fireEvent.change(fileInput, { target: { files: [hugeFile] } });
    await waitFor(() => {
      expect(container.textContent).toContain("10 MB");
    });

    // Attach valid small file + type draft -> send fails -> draft AND attachment are restored!
    const smallFile = new File(["hello"], "notes.txt", { type: "text/plain" });
    fireEvent.change(fileInput, { target: { files: [smallFile] } });
    await waitFor(() => {
      expect(container.textContent).toContain("notes.txt");
    });

    const composer = screen.getByRole("textbox", { name: "对话输入框" }) as HTMLTextAreaElement;
    fireEvent.change(composer, { target: { value: "请不要丢失这条消息" } });
    fireEvent.click(screen.getByRole("button", { name: "发送消息" }));

    await waitFor(() => {
      expect(failingSubmit).toHaveBeenCalledTimes(1);
      expect(composer.value).toBe("请不要丢失这条消息");
      expect(container.textContent).toContain("notes.txt");
      expect(container.textContent).toContain("UDS_TIMEOUT");
    });
  });

  it("6. A1: .nx-composer-model-popover contains ONLY Model, Reasoning Effort, Service Tier, and Verbosity", async () => {
    const { container } = render(
      <ConversationCanvas
        {...buildCanvasProps({
          availableModels: [
            {
              model_id: "auto/deepseek-v4-pro",
              provider: "Magpie",
              context_window: 128000,
              max_output_tokens: 8192,
              reasoning_efforts: ["low", "medium", "high"],
              service_tiers: ["default", "priority"],
              verbosities: ["low", "medium", "high"],
              supports_thinking_budget: true,
              supports_vision: true,
              supports_pdf: true,
              supports_prompt_caching: true,
            },
          ],
        })}
      />
    );
    const popover = container.querySelector(".nx-composer-model-popover") as HTMLElement;
    expect(popover).not.toBeNull();

    // Must contain Model, Reasoning Effort, Service Tier, Verbosity controls
    expect(popover.querySelector('[data-automation-id="nx-composer-select-model"]')).not.toBeNull();
    expect(popover.textContent).toContain(DICTIONARIES["zh-CN"].canvas.reasoningEffort);
    expect(popover.textContent).toContain(DICTIONARIES["zh-CN"].canvas.serviceTier);
    await waitFor(() => {
      expect(popover.textContent).toContain(DICTIONARIES["zh-CN"].canvas.verbosity);
    });

    // Must NOT contain Output Disclosure, RWI switch, Scheduled Tasks, Prompt X-Ray, or HTML Card
    expect(popover.querySelector(".nx-popover-divider")).toBeNull();
    expect(popover.querySelector(".nx-popover-disclosure-block")).toBeNull();
    expect(popover.querySelector('[data-automation-id="nx-composer-btn-rwi-toggle"]')).toBeNull();
    expect(popover.querySelector(".nx-popover-tool-grid")).toBeNull();
    expect(popover.textContent).not.toContain(DICTIONARIES["zh-CN"].canvas.outputDisclosure);
    expect(popover.textContent).not.toContain(DICTIONARIES["zh-CN"].canvas.scheduledTasks);
    expect(popover.textContent).not.toContain(DICTIONARIES["zh-CN"].canvas.promptXRay);
    expect(popover.textContent).not.toContain(DICTIONARIES["zh-CN"].canvas.htmlCardLabel);
  });
});
