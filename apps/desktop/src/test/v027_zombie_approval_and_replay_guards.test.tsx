import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { App } from "../App";
import { humanizeApprovalSummary, L1ApprovalModal } from "../components/L1ApprovalModal";
import { DICTIONARIES } from "../lib/i18n";
import { __resetPreviewFallbackForTests, nexusBridge } from "../lib/tauriBridge";
import {
  FrameTag,
  type ApprovalRequest,
  type DecodedWireFrame,
  type SemanticEvent,
  type SessionSummary,
} from "../lib/wireProtocol";

const utf8Encoder = new TextEncoder();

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

function makeApproval(
  overrides: Partial<ApprovalRequest> & { approval_id: string; session_id: string }
): ApprovalRequest {
  return {
    expected_state_rev: 3,
    risk_level: "l1_sensitive",
    title: "Approve command execution",
    summary: "`pty_exec` requires approval (python3 -m pytest -q test_math_util.py)",
    diff_preview: "$ cd . && python3 -m pytest -q test_math_util.py",
    created_at_ms: Date.now() - 60_000,
    expires_at_ms: null,
    ...overrides,
  };
}

function encodeSemanticFrame(ev: SemanticEvent): DecodedWireFrame {
  return {
    tag: FrameTag.SemanticEvent,
    channelId: 0,
    payload: utf8Encoder.encode(JSON.stringify(ev)),
  };
}

describe("v0.2.7 Desktop Track B — Zombie Approval, Zero Replay Toasts, Active-First Launch & Human Copy", () => {
  beforeEach(() => {
    window.localStorage?.clear?.();
    __resetPreviewFallbackForTests();
    vi.restoreAllMocks();
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("1. V027-P0-1: never resurrects zombie historical approval_pending modals on idle or superseded replay", async () => {
    const idleSession = makeSession({
      session_id: "ses_zombie_idle",
      title: "历史已完成会话",
      status: "idle",
      state_rev: 8,
      last_ledger_seq: 14,
    });
    const staleApproval = makeApproval({
      approval_id: "appr_zombie_01",
      session_id: idleSession.session_id,
    });

    vi.spyOn(nexusBridge, "listSessions").mockResolvedValue({
      kind: "session_list",
      sessions: [idleSession],
    });
    vi.spyOn(nexusBridge, "attachSession").mockResolvedValue({
      kind: "attached",
      summary: idleSession,
      missed_events: [
        {
          session_id: idleSession.session_id,
          ledger_seq: 1,
          state_rev: 2,
          payload: { event: "user_prompt_committed", prompt: "跑一下 math_util 测试" },
        },
        {
          session_id: idleSession.session_id,
          ledger_seq: 2,
          state_rev: 3,
          payload: { event: "approval_pending", request: staleApproval },
        },
      ],
    });

    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getByText("跑一下 math_util 测试")).toBeInTheDocument();
    });

    expect(container.querySelector(".nx-approval-dialog")).toBeNull();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByRole("button", { name: /待确认的敏感操作/ })).toBeNull();
  });

  it("2. V027-P0-1: ignores approvals superseded by turn_completed/turn_failed in replay and clears live approvals on terminal turn events", async () => {
    let wireHandler: ((frame: DecodedWireFrame) => void) | null = null;
    const origSubWire = nexusBridge.subscribeWireFrames.bind(nexusBridge);
    vi.spyOn(nexusBridge, "subscribeWireFrames").mockImplementation(async (cb) => {
      wireHandler = cb;
      return origSubWire(cb);
    });

    const session = makeSession({
      session_id: "ses_superseded",
      title: "审批被终态覆盖测试",
      status: "interrupted_awaiting_approval",
      state_rev: 9,
      last_ledger_seq: 12,
    });

    const oldSupersededApproval = makeApproval({
      approval_id: "appr_old_superseded",
      session_id: session.session_id,
      summary: "`pty_exec` requires approval (echo old)",
      diff_preview: "$ cd . && echo old",
    });

    vi.spyOn(nexusBridge, "listSessions").mockResolvedValue({
      kind: "session_list",
      sessions: [session],
    });
    vi.spyOn(nexusBridge, "attachSession").mockResolvedValue({
      kind: "attached",
      summary: session,
      missed_events: [
        {
          session_id: session.session_id,
          ledger_seq: 1,
          state_rev: 2,
          payload: { event: "user_prompt_committed", prompt: "检查历史轮次" },
        },
        {
          session_id: session.session_id,
          ledger_seq: 2,
          state_rev: 3,
          payload: { event: "approval_pending", request: oldSupersededApproval },
        },
        {
          session_id: session.session_id,
          ledger_seq: 3,
          state_rev: 4,
          payload: { event: "turn_completed", summary: "历史轮次已经完成。" },
        },
      ],
    });

    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getByText("历史轮次已经完成。")).toBeInTheDocument();
    });

    // Superseded historical approval MUST NOT open even though summary.status was stale
    expect(container.querySelector(".nx-approval-dialog")).toBeNull();

    // Now emit a LIVE approval_pending -> opens modal; then emit LIVE turn_failed -> clears modal
    const liveApproval = makeApproval({
      approval_id: "appr_live_to_clear",
      session_id: session.session_id,
    });
    act(() => {
      wireHandler?.(
        encodeSemanticFrame({
          session_id: session.session_id,
          ledger_seq: 20,
          state_rev: 10,
          payload: { event: "approval_pending", request: liveApproval },
        })
      );
    });

    await waitFor(() => {
      expect(container.querySelector(".nx-approval-dialog")).not.toBeNull();
    });

    act(() => {
      wireHandler?.(
        encodeSemanticFrame({
          session_id: session.session_id,
          ledger_seq: 21,
          state_rev: 11,
          payload: {
            event: "turn_failed",
            code: "cancelled_by_runtime",
            message: "turn aborted",
            partial_summary: null,
          },
        })
      );
    });

    await waitFor(() => {
      expect(container.querySelector(".nx-approval-dialog")).toBeNull();
    });
    expect(screen.queryByRole("button", { name: /待确认的敏感操作/ })).toBeNull();
  });

  it("3. V027-P0-1: background session awaiting approval queues badge without hijacking active session screen", async () => {
    const primary = makeSession({
      session_id: "ses_primary_idle",
      title: "当前前台会话",
      status: "idle",
      updated_at_ms: Date.now(),
    });
    const bgAwaiting = makeSession({
      session_id: "ses_bg_awaiting",
      title: "后台待审批会话",
      status: "interrupted_awaiting_approval",
      updated_at_ms: Date.now() - 5_000,
    });
    const bgApproval = makeApproval({
      approval_id: "appr_bg_live",
      session_id: bgAwaiting.session_id,
    });

    vi.spyOn(nexusBridge, "listSessions").mockResolvedValue({
      kind: "session_list",
      sessions: [primary, bgAwaiting],
    });
    vi.spyOn(nexusBridge, "attachSession").mockImplementation(async (sid) => {
      if (sid === bgAwaiting.session_id) {
        return {
          kind: "attached",
          summary: bgAwaiting,
          missed_events: [
            {
              session_id: bgAwaiting.session_id,
              ledger_seq: 1,
              state_rev: 2,
              payload: { event: "approval_pending", request: bgApproval },
            },
          ],
        };
      }
      return {
        kind: "attached",
        summary: primary,
        missed_events: [
          {
            session_id: primary.session_id,
            ledger_seq: 1,
            state_rev: 2,
            payload: { event: "user_prompt_committed", prompt: "前台主会话消息" },
          },
          {
            session_id: primary.session_id,
            ledger_seq: 2,
            state_rev: 3,
            payload: { event: "turn_completed", summary: "前台主会话回复" },
          },
        ],
      };
    });

    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getByText("前台主会话回复")).toBeInTheDocument();
      // Background approval is visible in the top pending-approval badge
      expect(screen.getByRole("button", { name: /查看 1 项待确认的敏感操作/ })).toBeInTheDocument();
    });

    // Background session MUST NOT hijack the active screen by auto-opening the modal
    expect(container.querySelector(".nx-approval-dialog")).toBeNull();
  });

  it("4. V027-P1-1: emits ZERO toasts during historical ledger replay while preserving live event toasts", async () => {
    let wireHandler: ((frame: DecodedWireFrame) => void) | null = null;
    const origSubWire = nexusBridge.subscribeWireFrames.bind(nexusBridge);
    vi.spyOn(nexusBridge, "subscribeWireFrames").mockImplementation(async (cb) => {
      wireHandler = cb;
      return origSubWire(cb);
    });

    const session = makeSession({
      session_id: "ses_replay_no_toast",
      title: "历史错误回放不弹 Toast",
      status: "idle",
      state_rev: 12,
      last_ledger_seq: 15,
    });

    vi.spyOn(nexusBridge, "listSessions").mockResolvedValue({
      kind: "session_list",
      sessions: [session],
    });
    vi.spyOn(nexusBridge, "attachSession").mockResolvedValue({
      kind: "attached",
      summary: session,
      missed_events: [
        {
          session_id: session.session_id,
          ledger_seq: 1,
          state_rev: 2,
          payload: { event: "user_prompt_committed", prompt: "历史失败轮次" },
        },
        {
          session_id: session.session_id,
          ledger_seq: 2,
          state_rev: 3,
          payload: {
            event: "approval_resolved",
            approval_id: "appr_hist_1",
            decision: "approve_once",
            resolved_by: "human",
          },
        },
        {
          session_id: session.session_id,
          ledger_seq: 3,
          state_rev: 4,
          payload: { event: "stream_stalled", idle_ms: 15000 },
        },
        {
          session_id: session.session_id,
          ledger_seq: 4,
          state_rev: 5,
          payload: {
            event: "observer_intervention",
            intervention: {
              stuck_class: "loop_detected",
              action: "nudge",
              detail: "historical observer hint",
            },
          },
        },
        {
          session_id: session.session_id,
          ledger_seq: 5,
          state_rev: 6,
          payload: {
            event: "turn_failed",
            code: "provider_unreachable",
            message: "http://127.0.0.1:3425/v1 connection refused",
            partial_summary: null,
          },
        },
        {
          session_id: session.session_id,
          ledger_seq: 6,
          state_rev: 7,
          payload: { event: "user_prompt_committed", prompt: "历史取消轮次" },
        },
        {
          session_id: session.session_id,
          ledger_seq: 7,
          state_rev: 8,
          payload: { event: "turn_cancelled", reason: "user_requested", partial_summary: null },
        },
        {
          session_id: session.session_id,
          ledger_seq: 8,
          state_rev: 9,
          payload: {
            event: "session_compacted",
            epoch: 1,
            compacted_through_ledger_seq: 7,
            tokens_before: 40000,
            tokens_after: 12000,
            summary_preview: "compacted",
          },
        },
        {
          session_id: session.session_id,
          ledger_seq: 9,
          state_rev: 10,
          payload: {
            event: "session_model_switched",
            previous_model: "group/chatgpt-auto",
            new_model: "auto/deepseek-v4.1-flash",
            reasoning_effort: null,
            auto_compacted: false,
          },
        },
      ],
    });

    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getByText("历史失败轮次")).toBeInTheDocument();
      expect(screen.getByText("历史取消轮次")).toBeInTheDocument();
    });

    // ZERO stale toasts during historical replay!
    expect(container.querySelector(".nx-toast")).toBeNull();
    expect(screen.queryByRole("status")).toBeNull();

    // Live turn_failed event MUST still trigger a toast!
    act(() => {
      wireHandler?.(
        encodeSemanticFrame({
          session_id: session.session_id,
          ledger_seq: 25,
          state_rev: 13,
          payload: {
            event: "turn_failed",
            code: "live_upstream_error",
            message: "live gateway timeout",
            partial_summary: null,
          },
        })
      );
    });

    await waitFor(() => {
      const toast = container.querySelector(".nx-toast");
      expect(toast).not.toBeNull();
      expect(toast?.textContent).toContain("Turn failed: live gateway timeout");
    });
  });

  it("5. V027-P1-2: cold launch attaches primary session[0] first without blocking on old idle sessions", async () => {
    const now = Date.now();
    const sessions: SessionSummary[] = [
      makeSession({
        session_id: "ses_active_first",
        title: "最新主会话",
        status: "idle",
        updated_at_ms: now,
      }),
      makeSession({
        session_id: "ses_old_1",
        title: "历史会话 1",
        status: "idle",
        updated_at_ms: now - 10_000,
      }),
      makeSession({
        session_id: "ses_old_2",
        title: "历史会话 2",
        status: "idle",
        updated_at_ms: now - 20_000,
      }),
      makeSession({
        session_id: "ses_old_3",
        title: "历史会话 3",
        status: "idle",
        updated_at_ms: now - 30_000,
      }),
    ];

    vi.spyOn(nexusBridge, "listSessions").mockResolvedValue({
      kind: "session_list",
      sessions,
    });

    const attachedOrder: string[] = [];
    vi.spyOn(nexusBridge, "attachSession").mockImplementation(async (sid) => {
      attachedOrder.push(sid);
      const summary = sessions.find((s) => s.session_id === sid) ?? sessions[0];
      return {
        kind: "attached",
        summary,
        missed_events: [
          {
            session_id: sid,
            ledger_seq: 1,
            state_rev: 2,
            payload: { event: "user_prompt_committed", prompt: `Prompt for ${sid}` },
          },
          {
            session_id: sid,
            ledger_seq: 2,
            state_rev: 3,
            payload: { event: "turn_completed", summary: `Answer for ${sid}` },
          },
        ],
      };
    });

    render(<App />);

    await waitFor(() => {
      expect(screen.getByText("Answer for ses_active_first")).toBeInTheDocument();
    });

    // Primary session MUST be attached first, and idle historical sessions MUST NOT be eagerly attached
    expect(attachedOrder).toEqual(["ses_active_first"]);

    // Clicking an inactive historical session hydrates it on demand
    fireEvent.click(screen.getByText("历史会话 2"));
    await waitFor(() => {
      expect(screen.getByText("Answer for ses_old_2")).toBeInTheDocument();
    });
    expect(attachedOrder).toEqual(["ses_active_first", "ses_old_2"]);
  });

  it("6. humanizeApprovalSummary converts raw internal wire jargon in zh-CN & en-US while keeping human summaries intact", () => {
    const zh = DICTIONARIES["zh-CN"];
    const en = DICTIONARIES["en-US"];

    const ptyReq = makeApproval({
      approval_id: "appr_h1",
      session_id: "ses_1",
      summary: "`pty_exec` requires approval (python3 -m pytest -q test_math_util.py)",
    });
    expect(humanizeApprovalSummary(ptyReq, zh)).toBe(zh.approval.summaryShellCommand);
    expect(humanizeApprovalSummary(ptyReq, zh)).not.toContain("pty_exec");
    expect(humanizeApprovalSummary(ptyReq, en)).toBe(en.approval.summaryShellCommand);
    expect(humanizeApprovalSummary(ptyReq, en)).not.toContain("pty_exec");

    const outsideReq = makeApproval({
      approval_id: "appr_h2",
      session_id: "ses_1",
      title: "Approve file edit (fs_write)",
      summary: "`fs_write` targets a path outside the workspace and requires explicit L1 approval",
    });
    expect(humanizeApprovalSummary(outsideReq, zh)).toBe(zh.approval.summaryOutsideWorkspace);
    expect(humanizeApprovalSummary(outsideReq, en)).toBe(en.approval.summaryOutsideWorkspace);

    const editReq = makeApproval({
      approval_id: "appr_h3",
      session_id: "ses_1",
      title: "Approve file edit (fs_edit_cas)",
      summary: "`fs_edit_cas` requires approval (apps/desktop/src/App.tsx)",
    });
    expect(humanizeApprovalSummary(editReq, zh)).toContain("apps/desktop/src/App.tsx");
    expect(humanizeApprovalSummary(editReq, zh)).not.toContain("fs_edit_cas");
    expect(humanizeApprovalSummary(editReq, en)).toContain("apps/desktop/src/App.tsx");
    expect(humanizeApprovalSummary(editReq, en)).not.toContain("fs_edit_cas");

    const computerReq = makeApproval({
      approval_id: "appr_h4",
      session_id: "ses_1",
      title: "Approve Computer Use action (computer_click)",
      summary: "`computer_click` requires approval ({\"x\":120,\"y\":340})",
    });
    expect(humanizeApprovalSummary(computerReq, zh)).toBe(zh.approval.summaryComputerUse);
    expect(humanizeApprovalSummary(computerReq, en)).toBe(en.approval.summaryComputerUse);

    const humanReq = makeApproval({
      approval_id: "appr_h5",
      session_id: "ses_1",
      summary: "Execute cargo test --workspace",
    });
    expect(humanizeApprovalSummary(humanReq, zh)).toBe("Execute cargo test --workspace");
  });

  it("7. L1ApprovalModal renders session context + human copy without raw jargon, and ERR_APPROVAL_NOT_FOUND closes cleanly with friendly toast", async () => {
    let wireHandler: ((frame: DecodedWireFrame) => void) | null = null;
    const origSubWire = nexusBridge.subscribeWireFrames.bind(nexusBridge);
    vi.spyOn(nexusBridge, "subscribeWireFrames").mockImplementation(async (cb) => {
      wireHandler = cb;
      return origSubWire(cb);
    });

    const session = makeSession({
      session_id: "ses_human_modal",
      title: "单测回归修复会话",
      status: "running",
    });

    vi.spyOn(nexusBridge, "listSessions").mockResolvedValue({
      kind: "session_list",
      sessions: [session],
    });
    vi.spyOn(nexusBridge, "attachSession").mockResolvedValue({
      kind: "attached",
      summary: session,
      missed_events: [],
    });

    const resolveSpy = vi.spyOn(nexusBridge, "resolveApproval").mockResolvedValue({
      kind: "error",
      code: "ERR_APPROVAL_NOT_FOUND",
      message: "approval appr_expired_01 not found",
    });

    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getAllByText("单测回归修复会话").length).toBeGreaterThan(0);
    });

    // Test all 3 decision buttons against ERR_APPROVAL_NOT_FOUND
    const decisions: Array<{
      id: string;
      buttonAx: string;
      expectedDecision: "deny" | "approve_once" | "approve_for_session";
    }> = [
      { id: "appr_expired_deny", buttonAx: "nx-approval-btn-deny", expectedDecision: "deny" },
      {
        id: "appr_expired_once",
        buttonAx: "nx-approval-btn-approve-once",
        expectedDecision: "approve_once",
      },
      {
        id: "appr_expired_session",
        buttonAx: "nx-approval-btn-approve-session",
        expectedDecision: "approve_for_session",
      },
    ];

    for (const item of decisions) {
      act(() => {
        wireHandler?.(
          encodeSemanticFrame({
            session_id: session.session_id,
            ledger_seq: 30 + decisions.indexOf(item),
            state_rev: 6 + decisions.indexOf(item),
            payload: {
              event: "approval_pending",
              request: makeApproval({
                approval_id: item.id,
                session_id: session.session_id,
                summary: "`pty_exec` requires approval (python3 -m pytest -q test_math_util.py)",
                diff_preview: "$ cd . && python3 -m pytest -q test_math_util.py",
              }),
            },
          })
        );
      });

      await waitFor(() => {
        expect(container.querySelector(".nx-approval-dialog")).not.toBeNull();
      });

      // Session context pill is rendered cleanly
      expect(container.querySelector(".nx-dialog-session-ctx")?.textContent).toContain(
        "来自会话：单测回归修复会话"
      );
      // Human-readable summary — NEVER raw `pty_exec` requires approval jargon!
      const summaryText = container.querySelector(".nx-dialog-summary")?.textContent ?? "";
      expect(summaryText).toBe(DICTIONARIES["zh-CN"].approval.summaryShellCommand);
      expect(summaryText).not.toContain("pty_exec");
      // Command preview remains visible underneath
      expect(container.querySelector(".nx-approval-diff-pre")?.textContent).toContain(
        "$ cd . && python3 -m pytest -q test_math_util.py"
      );

      const btn = container.querySelector(
        `[data-automation-id="${item.buttonAx}"]`
      ) as HTMLButtonElement;
      expect(btn).not.toBeNull();
      fireEvent.click(btn);

      await waitFor(() => {
        expect(container.querySelector(".nx-approval-dialog")).toBeNull();
      });
      expect(resolveSpy).toHaveBeenCalledWith(
        session.session_id,
        item.id,
        expect.any(Number),
        item.expectedDecision
      );
      const toastText = container.querySelector(".nx-toast")?.textContent ?? "";
      expect(toastText).toBe(DICTIONARIES["zh-CN"].toasts.approvalExpired);
      expect(toastText).not.toContain("ERR_APPROVAL_NOT_FOUND");
    }
  });

  it("8. L1ApprovalModal renders English session badge and fallback command preview when diff_preview is null", () => {
    const { container } = render(
      <L1ApprovalModal
        dict={DICTIONARIES["en-US"]}
        sessionTitle="Nightly Build Check"
        request={makeApproval({
          approval_id: "appr_en_fallback",
          session_id: "ses_en",
          summary: "`pty_exec` requires approval (python3 -m pytest -q test_math_util.py)",
          diff_preview: null,
        })}
        onResolve={vi.fn(async () => {})}
        onDismissModal={vi.fn()}
      />
    );

    expect(container.querySelector(".nx-dialog-session-ctx")?.textContent).toContain(
      "Session: Nightly Build Check"
    );
    expect(container.querySelector(".nx-dialog-summary")?.textContent).toBe(
      DICTIONARIES["en-US"].approval.summaryShellCommand
    );
    expect(container.querySelector(".nx-approval-diff-pre")?.textContent).toBe(
      "$ python3 -m pytest -q test_math_util.py"
    );
  });
});
