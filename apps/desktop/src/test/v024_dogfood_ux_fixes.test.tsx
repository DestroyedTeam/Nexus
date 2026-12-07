import { createRef } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { App } from "../App";
import { AskUserQuestionCard } from "../components/AskUserQuestionCard";
import { ContextBudgetPopover } from "../components/ContextBudgetPopover";
import {
  ConversationCanvas,
  type ConversationCanvasProps,
} from "../components/ConversationCanvas";
import { InspectorDrawer } from "../components/InspectorDrawer";
import { L1ApprovalModal } from "../components/L1ApprovalModal";
import { SessionDetailCard } from "../components/SessionDetailCard";
import { formatProjectDisplayName } from "../components/SidebarNav";
import { TopHeaderBar } from "../components/TopHeaderBar";
import { DICTIONARIES, type Locale } from "../lib/i18n";
import { __resetPreviewFallbackForTests, nexusBridge } from "../lib/tauriBridge";
import { formatStagedBatchLabel } from "../lib/toolPresentation";
import type { PermissionMode, StagedDiffBatchSummary, StagedFileDiff } from "../lib/wireProtocol";

function buildCanvasProps(
  overrides: Partial<ConversationCanvasProps> = {},
  locale: Locale = "zh-CN"
): ConversationCanvasProps {
  return {
    dict: DICTIONARIES[locale],
    sessionId: "ses_dogfood_01",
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
    selectedModel: "auto/deepseek-v4-pro",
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

describe("Nexus v0.2.4 Dogfood UX Regression Suite", () => {
  beforeEach(() => {
    window.localStorage?.clear?.();
    __resetPreviewFallbackForTests();
    vi.restoreAllMocks();
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it("1. formatStagedBatchLabel strips internal |nexus-hunks:{...} suffixes cleanly", () => {
    expect(
      formatStagedBatchLabel(
        'Patch src/App.tsx |nexus-hunks:{"src/App.tsx":[0,1]}',
        "Fallback"
      )
    ).toBe("Patch src/App.tsx");
    expect(formatStagedBatchLabel("|nexus-hunks:{}", "变更批次")).toBe("变更批次");
    expect(formatStagedBatchLabel("Refactor SidebarNav.tsx", "变更批次")).toBe(
      "Refactor SidebarNav.tsx"
    );
    expect(formatStagedBatchLabel(undefined, "默认标签")).toBe("默认标签");
  });

  it("2. TopHeaderBar shows 0% (never fake 9%), keeps branch pill deduplicated, and exposes Prompt X-Ray", () => {
    const onOpenPromptXRay = vi.fn();
    const { container } = render(
      <TopHeaderBar
        dict={DICTIONARIES["zh-CN"]}
        sidebarCollapsed={false}
        sessionTitle="上下文验证"
        branchLabel="main"
        rwiModeEnabled={false}
        rwiStatus={null}
        pendingApprovalCount={0}
        inspectorOpen={false}
        inspectorTab="git"
        diffCount={0}
        artifactCount={0}
        gitChangedCount={3}
        contextPopoverOpen={false}
        contextBreakdown={null}
        sessionCost={null}
        selectedModel="auto/deepseek-v4-pro"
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
        onOpenPromptXRay={onOpenPromptXRay}
      />
    );

    const pctText = container.querySelector(".nx-context-pct-text")?.textContent;
    expect(pctText).toBe("0%");
    expect(pctText).not.toBe("9%");

    // Branch pill must NOT repeat the numeric badge that sits on Git capsule
    const branchBtn = container.querySelector(
      '[data-automation-id="nx-topbar-btn-branch-pill"]'
    ) as HTMLElement;
    expect(branchBtn.querySelector(".nx-count-badge")).toBeNull();
    const gitBtn = container.querySelector(
      '[data-automation-id="nx-topbar-btn-git"]'
    ) as HTMLElement;
    expect(gitBtn.querySelector(".nx-count-badge")?.textContent).toBe("3");

    // Overflow `⋯` menu exposes Prompt X-Ray when wired
    fireEvent.click(
      container.querySelector('[data-automation-id="nx-topbar-btn-more-panels"]') as HTMLElement
    );
    const xrayBtn = container.querySelector(
      '[data-automation-id="nx-topbar-btn-prompt-xray"]'
    ) as HTMLElement;
    expect(xrayBtn).not.toBeNull();
    fireEvent.click(xrayBtn);
    expect(onOpenPromptXRay).toHaveBeenCalledTimes(1);
  });

  it("3. ContextBudgetPopover shows zeroed breakdown + waiting hint instead of fabricated token counts", () => {
    const { container } = render(
      <ContextBudgetPopover
        open={true}
        dict={DICTIONARIES["zh-CN"]}
        breakdown={null}
        cost={null}
        selectedModel="auto/deepseek-v4-pro"
        onClose={() => {}}
        onCompact={async () => {}}
        onSwitchModel={async () => {}}
      />
    );

    const text = container.textContent ?? "";
    expect(text).toContain("等待本会话产生模型请求");
    expect(text).toContain("0 / 200,000 (0.0%)");
    expect(text).not.toContain("1,850");
    expect(text).not.toContain("2,480");
    expect(text).not.toContain("4,120");
    expect(text).not.toContain("8,192");
  });

  it("4. App handleCopyCliRelay copies valid `nexus attach <id>` command instead of `nexus --session`", async () => {
    const writeTextSpy = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: writeTextSpy },
    });

    render(<App />);
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "新建对话会话" })).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole("button", { name: "新建对话会话" }));
    await waitFor(() => {
      expect(screen.getAllByText("新会话 #1").length).toBeGreaterThan(0);
    });

    fireEvent.click(screen.getByRole("button", { name: /会话更多操作: 新会话 #1/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: "复制 CLI 接力命令" }));

    await waitFor(() => {
      expect(writeTextSpy).toHaveBeenCalledWith(expect.stringMatching(/^nexus attach ses_/));
    });
    expect(writeTextSpy).not.toHaveBeenCalledWith(expect.stringContaining("nexus --session"));
  });

  it("5. SessionDetailCard opens only on explicit click (not 150ms hover) and closes on Escape", () => {
    vi.useFakeTimers();
    const { container } = render(
      <SessionDetailCard
        dict={DICTIONARIES["zh-CN"]}
        sessionId="ses_click_only_01"
        sessionStatus="idle"
        selectedModelLabel="group/chatgpt-auto"
        reasoningEffort="high"
        projectName="nexus"
        branchLabel="main"
        turnCount={1}
        toolCallCount={2}
        totalToolDurationMs={120}
        estimatedTokens={400}
      />
    );

    const anchor = container.querySelector(".nx-session-detail-anchor") as HTMLElement;
    const trigger = container.querySelector(
      '[data-automation-id="nx-session-detail-trigger"]'
    ) as HTMLElement;

    // Hovering for 500ms must NEVER auto-open the popover
    fireEvent.mouseEnter(anchor);
    fireEvent.mouseEnter(trigger);
    act(() => {
      vi.advanceTimersByTime(500);
    });
    expect(screen.queryByRole("dialog", { name: "当前会话实时详情" })).toBeNull();

    // Explicit click opens it
    fireEvent.click(trigger);
    expect(screen.getByRole("dialog", { name: "当前会话实时详情" })).toBeInTheDocument();

    // Escape closes it cleanly
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "当前会话实时详情" })).toBeNull();
  });

  it("6. L1ApprovalModal omits fake Before/After columns for non-diff tool summaries", () => {
    const { container } = render(
      <L1ApprovalModal
        dict={DICTIONARIES["zh-CN"]}
        request={{
          approval_id: "appr_shell_01",
          session_id: "ses_01",
          expected_state_rev: 2,
          risk_level: "l1_sensitive",
          title: "Approve shell command",
          summary: "Execute cargo test --workspace",
          diff_preview: "$ cargo test --workspace",
          created_at_ms: Date.now(),
          expires_at_ms: null,
        }}
        onResolve={vi.fn(async () => {})}
        onDismissModal={vi.fn()}
      />
    );

    expect(container.querySelector(".nx-before-after-grid")).toBeNull();
    expect(container.querySelector(".nx-dialog-summary")?.textContent).toBe(
      "Execute cargo test --workspace"
    );
    expect(container.querySelector(".nx-approval-diff-pre")?.textContent).toBe(
      "$ cargo test --workspace"
    );
  });

  it("7. AskUserQuestionCard preserves answered selections when remounted with submittedAnswers", () => {
    const request = {
      question_id: "q_persist_01",
      session_id: "ses_01",
      title: "部署策略确认",
      created_at_ms: Date.now(),
      questions: [
        {
          id: "q1",
          header: "环境",
          question: "选择发布目标环境？",
          multi_select: false,
          options: [
            { label: "(Recommended) Staging 预发环境", description: "先验证再上线" },
            { label: "Production 生产环境", description: "直接发布" },
          ],
        },
      ],
    };

    const { unmount } = render(
      <AskUserQuestionCard
        dict={DICTIONARIES["zh-CN"]}
        request={request}
        answered={true}
        submittedAnswers={[
          {
            question_item_id: "q1",
            selected_labels: ["(Recommended) Staging 预发环境"],
            freeform_text: null,
          },
        ]}
        onSubmitAnswers={vi.fn(async () => {})}
      />
    );

    expect(screen.getByText("Staging 预发环境")).toBeInTheDocument();
    unmount();

    // Remount (simulating switching away from session and coming back)
    render(
      <AskUserQuestionCard
        dict={DICTIONARIES["zh-CN"]}
        request={request}
        answered={true}
        submittedAnswers={[
          {
            question_item_id: "q1",
            selected_labels: ["(Recommended) Staging 预发环境"],
            freeform_text: null,
          },
        ]}
        onSubmitAnswers={vi.fn(async () => {})}
      />
    );

    const toggle = screen.getByRole("button", { name: /已提交回答/ });
    expect(toggle.textContent).toContain("Staging 预发环境");
    fireEvent.click(toggle);
    const detail = document.querySelector(".nx-question-receipt-detail");
    expect(detail?.textContent).toContain("Staging 预发环境");
    expect(detail?.textContent).not.toContain("—");
  });

  it("8. SidebarNav formats $HOME project as localized Default Workspace and keeps real repo names", () => {
    expect(
      formatProjectDisplayName(
        { name: "vincentadamnemessis", root_path: "/Users/vincentadamnemessis" },
        "zh-CN"
      )
    ).toBe("默认工作区");
    expect(
      formatProjectDisplayName(
        { name: "vincentadamnemessis", root_path: "/Users/vincentadamnemessis" },
        "en-US"
      )
    ).toBe("Default Workspace");
    expect(
      formatProjectDisplayName(
        { name: "nexus", root_path: "/Users/vincentadamnemessis/.t3/projects/nexus" },
        "zh-CN"
      )
    ).toBe("nexus");
  });

  it("9. ConversationCanvas does not reset modelOptions on session switch and only shows Undo on latest turn", () => {
    const setOptSpy = vi
      .spyOn(nexusBridge, "setSessionModelOptions")
      .mockResolvedValue({ kind: "command_applied", command_id: "c1", new_state_rev: 2 });

    const { container, rerender } = render(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionId: "ses_a",
          messages: [
            { id: "u1", role: "user", content: "Turn 1", stateRev: 1, ledgerSeq: 1 },
            { id: "a1", role: "assistant", content: "Reply 1", stateRev: 1, ledgerSeq: 2 },
            { id: "u2", role: "user", content: "Turn 2", stateRev: 2, ledgerSeq: 3 },
            { id: "a2", role: "assistant", content: "Reply 2", stateRev: 2, ledgerSeq: 4 },
          ],
        })}
      />
    );

    // Mount must NOT blindly overwrite persisted daemon options
    expect(setOptSpy).not.toHaveBeenCalled();

    // Only the latest assistant turn (a2) renders an Undo button
    expect(container.querySelector('[data-automation-id="nx-msg-undo-a1"]')).toBeNull();
    expect(container.querySelector('[data-automation-id="nx-msg-undo-a2"]')).not.toBeNull();

    // Switching sessions must NOT blindly invoke setSessionModelOptions
    rerender(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionId: "ses_b",
          messages: [],
        })}
      />
    );
    expect(setOptSpy).not.toHaveBeenCalled();
  });

  it("10. InspectorDrawer renders ONE diff viewer when stagedBatches & diffs exist (no double-stacking)", () => {
    const batch: StagedDiffBatchSummary = {
      batch_id: "dfb_single_01",
      session_id: "ses_01",
      label: 'Edit foo.ts |nexus-hunks:{"foo.ts":[0]}',
      rollback_available: true,
      created_at_ms: Date.now(),
      files: [
        {
          path: "src/foo.ts",
          before_sha256: "aaaa1111",
          after_sha256: "bbbb2222",
          unified_diff: "@@ -1,1 +1,1 @@\n-old\n+new",
          added_lines: 1,
          removed_lines: 1,
        },
      ],
    };
    const fileDiff: StagedFileDiff = {
      fileKey: "dfb_single_01:src/foo.ts",
      path: "src/foo.ts",
      preBlake3: "aaaa1111",
      postBlake3: "bbbb2222",
      additions: 1,
      deletions: 1,
      lspStatus: "pending",
      hunks: [
        {
          hunkId: "0-src/foo.ts",
          header: "@@ -1,1 +1,1 @@",
          riskNote: "",
          disposition: "pending",
          lines: [
            { rowId: "0-del", kind: "del", oldLine: 1, newLine: null, hashlineTag: "", content: "old" },
            { rowId: "1-add", kind: "add", oldLine: null, newLine: 1, hashlineTag: "", content: "new" },
          ],
        },
      ],
    };

    const { container } = render(
      <InspectorDrawer
        open={true}
        widthPx={420}
        activeTab="diff"
        dict={DICTIONARIES["zh-CN"]}
        resolvedTheme="dark"
        artifacts={[]}
        selectedArtifactId={null}
        previewArtifact={null}
        stagedBatches={[batch]}
        diffs={[fileDiff]}
        rwiStatus={null}
        graphTransitions={[]}
        subAgentRuns={[]}
        liveSubAgents={[]}
        backgroundTasks={[]}
        annotations={[]}
        providerHealth={[]}
        totalCostUsd={0}
        terminalRef={createRef()}
        terminalTabs={[]}
        activePtyId={null}
        onSelectTab={vi.fn()}
        onClose={vi.fn()}
        onSelectArtifact={vi.fn()}
        onCreateArtifact={vi.fn(async () => {})}
        onOpenHtmlInPreview={vi.fn()}
        onClearPreviewArtifact={vi.fn()}
        onRollbackDiffBatch={vi.fn(async () => {})}
        onHunkDecision={vi.fn()}
        onPtyStdin={vi.fn()}
        onSelectPty={vi.fn()}
        onCreatePty={vi.fn()}
        onClosePty={vi.fn()}
        onRefreshRwi={vi.fn()}
        onEmergencyStopRwi={vi.fn()}
        onRefreshHealth={vi.fn()}
        onRefreshTasks={vi.fn()}
        onKillBackgroundTask={vi.fn(async () => {})}
        onMessageSubAgent={vi.fn(async () => {})}
        onKillSubAgent={vi.fn(async () => {})}
        onUpsertAnnotation={vi.fn(async () => {})}
        onDeleteAnnotation={vi.fn(async () => {})}
      />
    );

    // Stripped batch chip label
    expect(within(container).getByText("Edit foo.ts")).toBeInTheDocument();
    expect(container.textContent).not.toContain("|nexus-hunks:");

    // Only ONE diff viewer (VirtualizedDiffPanel), NOT stacked with .nx-batch-diff-viewer <pre>
    expect(container.querySelector(".nx-diff-pane")).not.toBeNull();
    expect(container.querySelector(".nx-batch-diff-viewer")).toBeNull();
  });
});
