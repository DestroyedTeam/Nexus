import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { GitWorktreePanel } from "../components/GitWorktreePanel";
import { IssueConsoleView } from "../components/IssueConsoleView";
import { PrConsoleView } from "../components/PrConsoleView";
import { ScheduledTasksView } from "../components/ScheduledTasksView";
import { SessionDetailCard } from "../components/SessionDetailCard";
import { SubAgentTreePanel } from "../components/SubAgentTreePanel";
import {
  computeStandardCacheHitRatePct,
  UsageLeaderboardView,
} from "../components/UsageLeaderboardView";
import { DICTIONARIES } from "../lib/i18n";
import { __resetPreviewFallbackForTests, nexusBridge } from "../lib/tauriBridge";
import type { GitWorkspaceStatus } from "../lib/wireProtocol";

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
    focus() {
      this.textarea?.focus();
    }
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

const zhDict = DICTIONARIES["zh-CN"];

describe("Nexus v0.2.0-M3 Phase 2.5 Polish & Phase 3 Consoles Integration Suite", () => {
  beforeEach(() => {
    window.localStorage?.clear?.();
    __resetPreviewFallbackForTests();
    vi.restoreAllMocks();
  });

  it("1. SubAgentTreePanel renders non-zero tokens, non-wrapping quota chips, and expands full output_log drawer", () => {
    const now = Date.now();
    render(
      <SubAgentTreePanel
        dict={zhDict}
        nodes={[
          {
            run_id: "sub_alpha_001",
            parent_run_id: null,
            depth: 1,
            role: "subagent_review",
            status: "succeeded",
            summary: "审查 crates/nexusd 并发锁路径",
            output_log:
              "STEP 1: Audited RwLock acquisition order\nSTEP 2: Verified zero deadlock risk in v4_github.rs",
            token_usage_in: 1850,
            token_usage_out: 640,
            created_at_ms: now - 4200,
            finished_at_ms: now,
            children: [],
          },
        ]}
        governance={{
          max_depth: 3,
          max_concurrent_per_session: 6,
          max_total_per_session: 24,
        }}
        activeCount={1}
        totalCount={4}
        onUpdateGovernance={vi.fn()}
        onKillNode={vi.fn()}
      />
    );

    // Non-wrapping structured quota chips
    const quotaChips = document.querySelectorAll(".nx-subagent-quota-chip");
    expect(quotaChips.length).toBe(3);
    expect(screen.getByText("1/6")).toBeInTheDocument();
    expect(screen.getByText("4/24")).toBeInTheDocument();
    expect(screen.getByText("L3")).toBeInTheDocument();

    // Non-zero token metric chip
    expect(screen.getByText("1.9k↑ / 640↓")).toBeInTheDocument();

    // Drawer is closed initially, opens on clicking "查看日志"
    expect(screen.queryByRole("region", { name: "子代理日志与输出详情" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "查看子代理日志" }));

    const logDrawer = screen.getByRole("region", { name: "子代理日志与输出详情" });
    expect(logDrawer).toBeInTheDocument();
    expect(within(logDrawer).getByText(/1,850 in · 640 out/)).toBeInTheDocument();
    expect(
      within(logDrawer).getByText(/Verified zero deadlock risk in v4_github\.rs/)
    ).toBeInTheDocument();
  });

  it("2. ScheduledTasksView has zero native <select>, uses GlassSelect, renders server runCount/lastRunStatus/prompt, and runs via server RPC without localStorage", async () => {
    const onRunNow = vi.fn();
    const { container, unmount } = render(
      <ScheduledTasksView
        open
        dict={zhDict}
        tasks={[
          {
            task_id: "task_srv_1",
            title: "夜间安全回归",
            prompt: "执行 cargo test --workspace 并汇报失败用例",
            project_id: "prj_1",
            session_id: "ses_1",
            trigger: { kind: "cron", expr: "0 2 * * *" },
            enabled: true,
            runCount: 7,
            lastRunStatus: "succeeded",
            nextRunAtMs: Date.now() + 3_600_000,
            lastRunAtMs: Date.now() - 60_000,
          },
        ]}
        projects={[{ project_id: "prj_1", name: "nexus", root_path: "/workspace/nexus" }]}
        sessions={[{ session_id: "ses_1", project_id: "prj_1", title: "主会话" }]}
        onClose={vi.fn()}
        onSaveTask={vi.fn()}
        onToggleTask={vi.fn()}
        onRunNow={onRunNow}
        onDeleteTask={vi.fn()}
      />
    );

    // Zero native <select> elements even after opening the editor form
    expect(container.querySelectorAll("select").length).toBe(0);
    fireEvent.click(container.querySelector('[data-automation-id="nx-sched-btn-new-task"]')!);
    expect(container.querySelectorAll("select").length).toBe(0);
    expect(container.querySelectorAll('input[role="combobox"]').length).toBeGreaterThanOrEqual(2);

    // Server-enriched metadata rendered cleanly
    expect(screen.getByText("7 次")).toBeInTheDocument();
    expect(screen.getByText("执行 cargo test --workspace 并汇报失败用例")).toBeInTheDocument();
    expect(screen.getByText(zhDict.scheduledTasksView.runStateSucceeded)).toBeInTheDocument();

    // Trigger onRunNow
    fireEvent.click(screen.getByRole("button", { name: zhDict.scheduledTasksView.runNowBtn }));
    await waitFor(() => {
      expect(onRunNow).toHaveBeenCalledWith("task_srv_1");
    });

    unmount();

    // End-to-end App check: uses real listScheduledTasksEx / upsertScheduledTaskEx and never writes legacy localStorage key
    const listExSpy = vi.spyOn(nexusBridge, "listScheduledTasksEx");
    const upsertExSpy = vi.spyOn(nexusBridge, "upsertScheduledTaskEx");
    render(<App />);
    await waitFor(() => {
      expect(listExSpy).toHaveBeenCalled();
    });
    fireEvent.click(await screen.findByRole("button", { name: "更多工作台面板" }));
    const moreGroup = screen.getByRole("group", { name: "更多工作台面板" });
    fireEvent.click(within(moreGroup).getByRole("button", { name: "调度台" }));
    const dialog = await screen.findByRole("dialog", { name: "定时任务调度台" });
    fireEvent.click(dialog.querySelector('[data-automation-id="nx-sched-btn-new-task"]')!);
    fireEvent.change(within(dialog).getByLabelText("任务名称"), {
      target: { value: "服务端定时任务" },
    });
    fireEvent.change(within(dialog).getByLabelText("执行提示词"), {
      target: { value: "检查依赖漏洞并生成报告" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "保存任务" }));
    await waitFor(() => {
      expect(upsertExSpy).toHaveBeenCalledWith(
        expect.objectContaining({ title: "服务端定时任务" }),
        "检查依赖漏洞并生成报告",
        expect.any(String),
        null
      );
    });
    expect(window.localStorage?.getItem("nexus.scheduled_tasks.meta.v1")).toBeNull();
  });

  it("3. SessionDetailCard distinguishes normal workspace directory from isolated git worktree", () => {
    const { rerender } = render(
      <SessionDetailCard
        dict={zhDict}
        sessionId="ses_normal_001"
        sessionStatus="idle"
        selectedModelLabel="DeepSeek V4 Pro"
        reasoningEffort="medium"
        projectName="nexus"
        branchLabel="main"
        worktreePath={null}
        projectRootPath="/Users/dev/nexus"
        turnCount={2}
        toolCallCount={3}
        totalToolDurationMs={1200}
        estimatedTokens={4200}
      />
    );

    fireEvent.click(screen.getByRole("button", { name: zhDict.sessionDetail.pillAria }));
    expect(screen.getByText("工作目录")).toBeInTheDocument();
    expect(screen.queryByText("隔离工作树")).toBeNull();
    expect(screen.getByText("/Users/dev/nexus")).toBeInTheDocument();

    // Switch to isolated worktree session
    rerender(
      <SessionDetailCard
        dict={zhDict}
        sessionId="ses_wt_002"
        sessionStatus="running"
        selectedModelLabel="DeepSeek V4 Pro"
        reasoningEffort="high"
        projectName="nexus"
        branchLabel="pr-42"
        worktreePath="/Users/dev/nexus/.nexus-worktrees/pr-42"
        projectRootPath="/Users/dev/nexus"
        turnCount={1}
        toolCallCount={1}
        totalToolDurationMs={500}
        estimatedTokens={1500}
      />
    );

    expect(screen.getByText("隔离工作树")).toBeInTheDocument();
    expect(screen.getByText("/Users/dev/nexus/.nexus-worktrees/pr-42")).toBeInTheDocument();
  });

  it("4. GitWorktreePanel merges worktree with conflict list & rollback banner, and distinguishes active vs merged branches for pruning", async () => {
    const status: GitWorkspaceStatus = {
      workspace_root: "/workspace/nexus",
      is_git_repo: true,
      branch: "main",
      head_short: "a1b2c3d",
      is_dirty: false,
      staged_count: 0,
      unstaged_count: 0,
      untracked_count: 0,
      branches: [
        { name: "main", is_current: true, upstream: "origin/main", ahead: 0, behind: 0 },
        { name: "feat/active-wip", is_current: false, upstream: null, ahead: 2, behind: 0 },
        { name: "feat/old-merged", is_current: false, upstream: null, ahead: 0, behind: 0 },
      ],
      worktrees: [
        { path: "/workspace/nexus", branch: "main", head: "a1b2c3d", is_main: true, is_detached: false },
        {
          path: "/workspace/nexus/.nexus-worktrees/feat-active-wip",
          branch: "feat/active-wip",
          head: "d4e5f6a",
          is_main: false,
          is_detached: false,
        },
      ],
      changed_files: [],
    };

    const onMergeWorktree = vi.fn(async () => ({
      merged: false,
      sourceBranch: "feat/active-wip",
      targetBranch: "main",
      conflicts: ["src/App.tsx", "crates/nexusd/src/main.rs"],
      rolledBack: true,
      message: "Merge conflict detected",
    }));

    const onPruneMergedBranches = vi.fn(async (dryRun: boolean) => ({
      dryRun,
      activeUnmergedBranches: ["main", "feat/active-wip"],
      mergedBranches: dryRun ? ["feat/old-merged"] : [],
      prunedBranches: dryRun ? [] : ["feat/old-merged"],
      prunedWorktrees: [],
    }));

    render(
      <GitWorktreePanel
        dict={zhDict}
        status={status}
        onRefresh={vi.fn()}
        onCheckoutBranch={vi.fn(async () => {})}
        onCreateWorktree={vi.fn(async () => {})}
        onRemoveWorktree={vi.fn(async () => {})}
        onStageAndCommit={vi.fn(async () => {})}
        onCreateSessionInWorktree={vi.fn(async () => {})}
        onOpenDiffTab={vi.fn()}
        onMergeWorktree={onMergeWorktree}
        onPruneMergedBranches={onPruneMergedBranches}
      />
    );

    // Merge worktree -> conflict list + automatic rollback notice
    fireEvent.click(screen.getByRole("button", { name: "将 feat/active-wip 合并回主分支" }));
    fireEvent.click(screen.getByRole("button", { name: "确认合并" }));

    await waitFor(() => {
      expect(onMergeWorktree).toHaveBeenCalledWith(
        "/workspace/nexus/.nexus-worktrees/feat-active-wip",
        "feat/active-wip",
        expect.objectContaining({ targetBranch: "main", deleteAfterMerge: true })
      );
      expect(screen.getByText(/检测到合并冲突（2 个文件）/)).toBeInTheDocument();
      expect(screen.getByText(/已自动回滚保护工作区/)).toBeInTheDocument();
      expect(screen.getByText("src/App.tsx")).toBeInTheDocument();
      expect(screen.getByText("crates/nexusd/src/main.rs")).toBeInTheDocument();
    });

    // Expand Branch Governance -> auto dry-run scan separates active vs merged branches, then execute prune
    fireEvent.click(screen.getByRole("button", { name: "分支治理与清理" }));
    await waitFor(() => {
      expect(onPruneMergedBranches).toHaveBeenCalledWith(true);
      expect(screen.getByText("活跃未合并分支")).toBeInTheDocument();
      expect(screen.getByText("已合并可清理分支")).toBeInTheDocument();
      expect(screen.getByText("feat/old-merged")).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole("button", { name: "一键清理已合并分支与 Worktree" }));
    await waitFor(() => {
      expect(onPruneMergedBranches).toHaveBeenCalledWith(false);
    });
  });

  it("5. PrConsoleView renders live CI checks capsules, switches state filter, and triggers isolated Worktree Review checkout", async () => {
    const onChangeStateFilter = vi.fn();
    const onCheckoutPrToWorktree = vi.fn(async () => {});

    const { container, unmount } = render(
      <PrConsoleView
        open
        variant="page"
        locale="zh-CN"
        repoSlug="nexus-dev/nexus"
        pullRequests={[
          {
            number: 88,
            title: "feat: wire Phase 3 PR & Issue consoles",
            state: "open",
            author: "alice",
            headRef: "feat/phase3-consoles",
            baseRef: "main",
            checksPassed: 4,
            checksFailed: 1,
            checksPending: 2,
            reviewDecision: "APPROVED",
          },
        ]}
        onChangeStateFilter={onChangeStateFilter}
        onCheckoutPrToWorktree={onCheckoutPrToWorktree}
      />
    );

    expect(container.querySelectorAll("select").length).toBe(0);
    // Live CI checks capsule shows passed/failed/pending counts
    const checkCapsules = screen.getAllByLabelText("CI checks");
    expect(checkCapsules.length).toBeGreaterThan(0);
    expect(screen.getAllByText("✓ 4").length).toBeGreaterThan(0);
    expect(screen.getAllByText("✕ 1").length).toBeGreaterThan(0);
    expect(screen.getAllByText("◔ 2").length).toBeGreaterThan(0);

    // Trigger Checkout to Isolated Worktree Review while PR #88 is selected
    fireEvent.click(screen.getByRole("button", { name: "拉取到隔离 Worktree Review" }));
    await waitFor(() => {
      expect(onCheckoutPrToWorktree).toHaveBeenCalledWith(
        expect.objectContaining({ number: 88, headRef: "feat/phase3-consoles" })
      );
    });

    // Switch state filter via GlassSelect -> filters out open PR #88 and calls onChangeStateFilter("merged")
    const stateCombo = screen.getByRole("combobox", { name: "筛选 PR 状态" });
    fireEvent.click(stateCombo);
    const listbox = await screen.findByRole("listbox", { name: "筛选 PR 状态" });
    fireEvent.click(within(listbox).getByRole("option", { name: "已合并 (Merged)" }));
    expect(onChangeStateFilter).toHaveBeenCalledWith("merged");

    unmount();

    // End-to-end App check: SidebarNav opens PR Console, checkout switches back to chat review session
    await nexusBridge.prCreate(
      "/workspace/nexus",
      "feat: isolated review e2e",
      "verify checkout flow",
      "main",
      "feat/review-e2e",
      false
    );
    const checkoutSpy = vi.spyOn(nexusBridge, "prCheckoutWorktree");
    render(<App />);
    fireEvent.keyDown(window, { key: ",", metaKey: true });
    const settingsDialog = await screen.findByRole("dialog", { name: "设置与安全中心" });
    fireEvent.click(within(settingsDialog).getByRole("tab", { name: "扩展、MCP 与诊断" }));
    fireEvent.click(
      settingsDialog.querySelector('[data-automation-id="nx-settings-launch-prs"]')!
    );
    expect(await screen.findByText("feat: isolated review e2e")).toBeInTheDocument();
    fireEvent.click(await screen.findByRole("button", { name: "拉取到隔离 Worktree Review" }));
    await waitFor(() => {
      expect(checkoutSpy).toHaveBeenCalledTimes(1);
      expect(screen.getByRole("heading", { level: 1 }).textContent).toContain("Review PR #");
    });
  });

  it("6. IssueConsoleView filters/toggles issue state and triggers Solve in Isolated Worktree Session", async () => {
    const onChangeStateFilter = vi.fn();
    const onToggleIssueState = vi.fn(async () => {});
    const onSolveIssueInWorktree = vi.fn(async () => {});

    const { container, unmount } = render(
      <IssueConsoleView
        open
        variant="page"
        locale="zh-CN"
        repoSlug="nexus-dev/nexus"
        issues={[
          {
            number: 42,
            title: "Fix cache hit ratio overflow in usage panel",
            state: "open",
            author: "bob",
            labels: [{ name: "bug", color: "d73a4a" }],
            commentCount: 3,
            body: "Cache hit rate must be bounded in [0, 100].",
          },
        ]}
        onChangeStateFilter={onChangeStateFilter}
        onToggleIssueState={onToggleIssueState}
        onSolveIssueInWorktree={onSolveIssueInWorktree}
      />
    );

    expect(container.querySelectorAll("select").length).toBe(0);
    expect(screen.getAllByText("Fix cache hit ratio overflow in usage panel").length).toBeGreaterThan(0);

    // Filter state via GlassSelect
    const stateCombo = screen.getByRole("combobox", { name: "筛选 Issue 状态" });
    fireEvent.click(stateCombo);
    const listbox = await screen.findByRole("listbox", { name: "筛选 Issue 状态" });
    fireEvent.click(within(listbox).getByRole("option", { name: "全部状态" }));
    expect(onChangeStateFilter).toHaveBeenCalledWith("all");

    // Toggle issue state (open -> closed)
    fireEvent.click(screen.getByRole("button", { name: "关闭 Issue" }));
    await waitFor(() => {
      expect(onToggleIssueState).toHaveBeenCalledWith(42, "closed");
    });

    // Solve in Isolated Worktree Session
    fireEvent.click(screen.getByRole("button", { name: "在独立 Worktree 新建会话解决" }));
    await waitFor(() => {
      expect(onSolveIssueInWorktree).toHaveBeenCalledWith(
        expect.objectContaining({ number: 42, title: "Fix cache hit ratio overflow in usage panel" })
      );
    });

    unmount();

    // End-to-end App check: SidebarNav opens Issue Console, solve opens isolated worktree session & switches back to chat
    await nexusBridge.issueCreate(
      "/workspace/nexus",
      "Support isolated worktree issue solving",
      "Auto-branch issue-201",
      ["enhancement"]
    );
    const solveSpy = vi.spyOn(nexusBridge, "issueOpenWorktreeSession");
    render(<App />);
    fireEvent.keyDown(window, { key: ",", metaKey: true });
    const settingsDialog = await screen.findByRole("dialog", { name: "设置与安全中心" });
    fireEvent.click(within(settingsDialog).getByRole("tab", { name: "扩展、MCP 与诊断" }));
    fireEvent.click(
      settingsDialog.querySelector('[data-automation-id="nx-settings-launch-issues"]')!
    );
    expect(await screen.findByText("Support isolated worktree issue solving")).toBeInTheDocument();
    fireEvent.click(await screen.findByRole("button", { name: "在独立 Worktree 新建会话解决" }));
    await waitFor(() => {
      expect(solveSpy).toHaveBeenCalledTimes(1);
      expect(screen.getByRole("heading", { level: 1 }).textContent).toContain("Issue #");
    });
  });

  it("7. UsageLeaderboardView ranks projects by descending spend and enforces bounded standard cache hit rate cached / (input + cached)", async () => {
    // Unit invariant check: input=200, cached=1800 -> 1800 / (200 + 1800) = 90.0% (NEVER 900%)
    expect(computeStandardCacheHitRatePct(200, 1800)).toBeCloseTo(90.0, 5);

    const onSelectProject = vi.fn();
    const { container, unmount } = render(
      <UsageLeaderboardView
        open
        variant="page"
        locale="zh-CN"
        data={{
          range: "30d",
          totalEstimatedCostUsd: 12.75,
          totalInputTokens: 200,
          totalOutputTokens: 500,
          totalCachedTokens: 1800,
          totalCacheSavedUsd: 3.24,
          dailySeries: [
            {
              date: "2026-12-05",
              inputTokens: 200,
              outputTokens: 500,
              cachedTokens: 1800,
              estimatedCostUsd: 12.75,
            },
          ],
          projects: [
            {
              projectId: "prj_low",
              projectName: "docs-site",
              sessionCount: 2,
              inputTokens: 100,
              outputTokens: 150,
              cachedTokens: 100,
              estimatedCostUsd: 1.25,
              cacheSavedUsd: 0.18,
              primaryModel: "auto/deepseek-v4.1-flash",
            },
            {
              projectId: "prj_high",
              projectName: "nexus-core",
              sessionCount: 9,
              inputTokens: 200,
              outputTokens: 500,
              cachedTokens: 1800,
              estimatedCostUsd: 11.5,
              cacheSavedUsd: 3.06,
              primaryModel: "auto/deepseek-v4-pro",
            },
          ],
        }}
        onSelectProject={onSelectProject}
      />
    );

    expect(container.querySelectorAll("select").length).toBe(0);

    // Bounded standard cache hit rate must be 90.0% (never 900%)
    expect(screen.getAllByText(/90\.0%/).length).toBeGreaterThanOrEqual(2);
    expect(screen.queryByText(/900/)).toBeNull();

    // Projects sorted descending by estimatedCostUsd: nexus-core (#1) before docs-site (#2)
    const rows = screen.getAllByRole("row");
    expect(rows.length).toBe(2);
    expect(rows[0].getAttribute("data-project-id")).toBe("prj_high");
    expect(rows[1].getAttribute("data-project-id")).toBe("prj_low");

    fireEvent.click(rows[0]);
    expect(onSelectProject).toHaveBeenCalledWith("prj_high");

    unmount();

    // End-to-end App check: SidebarNav opens Usage Leaderboard & fetches usageLeaderboard RPC
    const usageSpy = vi.spyOn(nexusBridge, "usageLeaderboard").mockResolvedValueOnce({
      kind: "usage_leaderboard_result",
      leaderboard: {
        window_days: 30,
        total_sessions: 3,
        total_input_tokens: 200,
        total_output_tokens: 600,
        total_cache_read_tokens: 1800,
        total_cache_creation_tokens: 0,
        cache_hit_pct: 90.0,
        estimated_cost_usd: 4.5,
        estimated_cache_savings_usd: 1.2,
        projects: [
          {
            project_id: "prj_01JNXS0000COREHARNESS00001",
            project_name: "nexus",
            workspace_path: "/workspace/nexus",
            session_count: 3,
            input_tokens: 200,
            output_tokens: 600,
            cache_read_tokens: 1800,
            cache_creation_tokens: 0,
            cache_hit_pct: 90.0,
            estimated_cost_usd: 4.5,
            estimated_cache_savings_usd: 1.2,
            top_model: "auto/deepseek-v4-pro",
            by_model_tokens: { "auto/deepseek-v4-pro": 2600 },
          },
        ],
        daily_trend: [],
      },
    });

    render(<App />);
    fireEvent.keyDown(window, { key: ",", metaKey: true });
    const settingsDialog = await screen.findByRole("dialog", { name: "设置与安全中心" });
    fireEvent.click(within(settingsDialog).getByRole("tab", { name: "扩展、MCP 与诊断" }));
    fireEvent.click(
      settingsDialog.querySelector('[data-automation-id="nx-settings-launch-usage"]')!
    );
    await waitFor(() => {
      expect(usageSpy).toHaveBeenCalledWith(30);
      expect(screen.getAllByText(/90\.0%/).length).toBeGreaterThanOrEqual(2);
    });
  });
});
