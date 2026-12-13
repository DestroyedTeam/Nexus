import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { __resetPreviewFallbackForTests, nexusBridge } from "../lib/tauriBridge";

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

describe("Nexus v0.2.0-M2 Phase 1.5 + Phase 2 Integration & Regression Suite", () => {
  beforeEach(() => {
    window.localStorage?.clear?.();
    __resetPreviewFallbackForTests();
    vi.restoreAllMocks();
  });

  it("1. right-clicking an unselected session in SidebarNav copies raw session_id without switching active session", async () => {
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });

    // Seed two distinct sessions before rendering App
    const firstResp = await nexusBridge.createSession(
      "prj_01JNXS0000COREHARNESS00001",
      "当前活跃会话"
    );
    const secondResp = await nexusBridge.createSession(
      "prj_01JNXS0000COREHARNESS00001",
      "后台待命会话"
    );
    expect(firstResp.kind).toBe("session_created");
    expect(secondResp.kind).toBe("session_created");
    const firstSession = firstResp.kind === "session_created" ? firstResp.summary : null;
    const secondSession = secondResp.kind === "session_created" ? secondResp.summary : null;
    expect(firstSession && secondSession).toBeTruthy();

    render(<App />);

    await screen.findByRole("button", { name: /^后台待命会话 ·/ });
    const initiallyActiveTitle = screen.getByRole("heading", { level: 1 }).textContent;

    // Pick whichever session is NOT currently active
    const targetSession =
      initiallyActiveTitle === "后台待命会话" ? firstSession! : secondSession!;
    const rightClickButton = await screen.findByRole("button", {
      name: new RegExp(`^${targetSession.title} ·`),
    });
    const rightClickTargetId = targetSession.session_id;
    const activeBeforeRightClick = screen.getByRole("heading", { level: 1 }).textContent;

    // Right-click directly on the row WITHOUT clicking to open it
    const rowEl = rightClickButton.closest(".nx-thread-row");
    expect(rowEl).not.toBeNull();
    fireEvent.contextMenu(rowEl!, { clientX: 120, clientY: 180 });

    // Click "复制会话 ID" from the portaled context menu
    const copyIdItem = await screen.findByRole("menuitem", { name: "复制会话 ID" });
    fireEvent.click(copyIdItem);

    await waitFor(() => {
      expect(writeText).toHaveBeenCalledTimes(1);
      expect(writeText).toHaveBeenCalledWith(rightClickTargetId);
    });

    // Active session must NOT have switched, and Chinese toast confirms copy
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(activeBeforeRightClick);
    expect(await screen.findByText(`已复制会话 ID: ${rightClickTargetId}`)).toBeInTheDocument();
  });

  it("2. displays recursive SubAgentTreePanel levels, updates governance quotas, and triggers cascade subtree kill", async () => {
    const setGovSpy = vi.spyOn(nexusBridge, "setSubAgentGovernance");
    const killTreeSpy = vi.spyOn(nexusBridge, "killSubAgentTree");

    const createdResp = await nexusBridge.createSession(
      "prj_01JNXS0000COREHARNESS00001",
      "SubAgent 治理会话"
    );
    const activeSid =
      createdResp.kind === "session_created" ? createdResp.summary.session_id : "";
    expect(activeSid).toBeTruthy();

    // Dispatch 2-level nested SubAgents (L1 root -> L2 child)
    const rootDispatch = await nexusBridge.dispatchChildSubAgent(
      {
        run_id: "sub_root_m2",
        parent_session_id: activeSid,
        role: "subagent_explore",
        context_slice: {
          objective: "父级代码库结构探索",
          explicit_facts: [],
          file_refs: [],
          memory_snippets: [],
          max_input_tokens: 4000,
        },
        allowed_tools: ["fs_read"],
        write_paths: [],
        token_budget: 4000,
        timeout_ms: 30000,
        output_schema: null,
      },
      null
    );
    expect(rootDispatch.kind).toBe("sub_agent_dispatched");

    const childDispatch = await nexusBridge.dispatchChildSubAgent(
      {
        run_id: "sub_child_m2",
        parent_session_id: activeSid,
        role: "subagent_review",
        context_slice: {
          objective: "子级接口契约审查",
          explicit_facts: [],
          file_refs: [],
          memory_snippets: [],
          max_input_tokens: 2000,
        },
        allowed_tools: ["fs_read"],
        write_paths: [],
        token_budget: 2000,
        timeout_ms: 30000,
        output_schema: null,
      },
      "sub_root_m2"
    );
    expect(childDispatch.kind).toBe("sub_agent_dispatched");

    render(<App />);

    // Open Right Inspector and switch to SubAgents recursive tree tab
    const inspectorBtn = await screen.findByRole("button", { name: "切换右侧工作台检查器" });
    fireEvent.click(inspectorBtn);
    const subagentsTab = await screen.findByRole("tab", { name: "子代理树" });
    fireEvent.click(subagentsTab);

    // Inspector opens on subagents tab with both L1 and L2 nodes visible
    const treePanel = await screen.findByLabelText("子代理递归关系树与配额治理面板");
    expect(treePanel).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "子代理树" })).toHaveAttribute("aria-selected", "true");
    await waitFor(() => {
      expect(within(treePanel).getByText("L1")).toBeInTheDocument();
      expect(within(treePanel).getByText("L2")).toBeInTheDocument();
      expect(within(treePanel).getByText("父级代码库结构探索")).toBeInTheDocument();
      expect(within(treePanel).getByText("子级接口契约审查")).toBeInTheDocument();
    });

    // Open governance quota editor, adjust max_depth slider to 4, and save
    fireEvent.click(within(treePanel).getByRole("button", { name: "调整配额" }));
    const depthSlider = within(treePanel).getByLabelText("最大递归深度");
    fireEvent.change(depthSlider, { target: { value: "4" } });
    fireEvent.click(within(treePanel).getByRole("button", { name: "保存配额" }));

    await waitFor(() => {
      expect(setGovSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          max_depth: 4,
        })
      );
    });

    // Click cascade kill on root L1 node -> kills subtree (2 nodes)
    const cascadeBtn = within(treePanel).getByRole("button", {
      name: "级联中止当前节点及下属 1 个子代理",
    });
    fireEvent.click(cascadeBtn);

    await waitFor(() => {
      expect(killTreeSpy).toHaveBeenCalledWith(activeSid, "sub_root_m2", true);
      expect(within(treePanel).getAllByText("已中止").length).toBeGreaterThanOrEqual(2);
    });
  });

  it("3. opens primary ScheduledTasksView from SidebarNav, creates a task, filters by project/session, toggles, and runs now", async () => {
    const upsertSpy = vi.spyOn(nexusBridge, "upsertScheduledTask");
    const runNowSpy = vi.spyOn(nexusBridge, "runScheduledTaskNow");

    // Register a second project and a session to verify multi-project & session filtering
    await nexusBridge.createSession("prj_01JNXS0000COREHARNESS00001", "巡检目标会话");
    await nexusBridge.initWorkspaceProject({
      kind: "attach_local",
      name: "alpha-service",
      localPath: "/tmp/alpha-service",
      defaultBranch: "main",
    });

    render(<App />);

    // Open primary Scheduled Tasks view from TopHeaderBar More menu (decluttered sidebar moved secondary consoles)
    fireEvent.click(await screen.findByRole("button", { name: "更多工作台面板" }));
    const moreGroup = screen.getByRole("group", { name: "更多工作台面板" });
    const schedNavBtn = within(moreGroup).getByRole("button", { name: "调度台" });
    fireEvent.click(schedNavBtn);

    const dialog = await screen.findByRole("dialog", { name: "定时任务调度台" });
    expect(dialog).toBeInTheDocument();

    // Create a new scheduled task
    const newTaskBtn = dialog.querySelector<HTMLButtonElement>(
      '[data-automation-id="nx-sched-btn-new-task"]'
    );
    expect(newTaskBtn).not.toBeNull();
    fireEvent.click(newTaskBtn!);
    fireEvent.change(within(dialog).getByLabelText("任务名称"), {
      target: { value: "每日回归巡检" },
    });
    fireEvent.change(within(dialog).getByLabelText("执行提示词"), {
      target: { value: "运行全量单元测试并汇总失败日志" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "保存任务" }));

    await waitFor(() => {
      expect(upsertSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          title: "每日回归巡检",
          enabled: true,
          trigger: { kind: "cron", expr: "0 9 * * *" },
        })
      );
      expect(within(dialog).getByText("每日回归巡检")).toBeInTheDocument();
    });

    // Filter by the other project ("alpha-service") -> hides task bound to default project
    const alphaTab = within(dialog).getByRole("tab", { name: /alpha-service/ });
    fireEvent.click(alphaTab);
    await waitFor(() => {
      expect(within(dialog).queryByText("每日回归巡检")).toBeNull();
    });

    // Switch back to "全部项目" -> task is visible again
    fireEvent.click(within(dialog).getByRole("tab", { name: /全部项目/ }));
    expect(await within(dialog).findByText("每日回归巡检")).toBeInTheDocument();

    // Filter by Session glass dropdown (select "全部会话" -> stays visible)
    const sessionFilterTrigger = within(dialog).getByRole("button", { name: "绑定会话" });
    fireEvent.click(sessionFilterTrigger);
    const sessionListbox = await screen.findByRole("listbox", { name: "绑定会话" });
    fireEvent.click(within(sessionListbox).getByRole("option", { name: "全部会话" }));
    expect(within(dialog).getByText("每日回归巡检")).toBeInTheDocument();

    // Toggle task enabled switch to paused
    const toggleSwitch = within(dialog).getByRole("switch", { name: "暂停该定时任务" });
    fireEvent.click(toggleSwitch);
    await waitFor(() => {
      expect(upsertSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          title: "每日回归巡检",
          enabled: false,
        })
      );
    });

    // Click "立即运行"
    fireEvent.click(within(dialog).getByRole("button", { name: "立即运行" }));
    await waitFor(() => {
      expect(runNowSpy).toHaveBeenCalledTimes(1);
      expect(screen.getByText(/已触发立即运行定时任务「每日回归巡检」/)).toBeInTheDocument();
    });
  });

  it("4. opens ProjectWizardModal and submits all three sources (git_clone, local_folder, blank_project) to initWorkspaceProject", async () => {
    const initProjectSpy = vi.spyOn(nexusBridge, "initWorkspaceProject");

    render(<App />);

    // Open wizard from sidebar topbar "+" folder button
    const openWizardBtn = await screen.findByRole("button", { name: "注册项目" });
    fireEvent.click(openWizardBtn);

    let wizard = await screen.findByRole("dialog", { name: "新建项目向导" });
    expect(wizard).toBeInTheDocument();

    // Source 1: Git Clone
    fireEvent.change(within(wizard).getByLabelText("仓库地址 (HTTPS / SSH)"), {
      target: { value: "https://github.com/nexus-dev/demo-repo.git" },
    });
    fireEvent.click(within(wizard).getByRole("button", { name: "创建并接入项目" }));

    await waitFor(() => {
      expect(initProjectSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          kind: "clone_git",
          name: "demo-repo",
          remoteUrl: "https://github.com/nexus-dev/demo-repo.git",
        })
      );
      expect(screen.getByText(/已创建并切换至项目「demo-repo」/)).toBeInTheDocument();
    });

    // Source 2: Local Folder
    fireEvent.click(screen.getByRole("button", { name: "注册项目" }));
    wizard = await screen.findByRole("dialog", { name: "新建项目向导" });
    fireEvent.click(within(wizard).getByRole("radio", { name: "关联本地已有文件夹" }));
    fireEvent.change(within(wizard).getByLabelText("本地项目目录"), {
      target: { value: "/tmp/local-kit" },
    });
    fireEvent.change(within(wizard).getByLabelText("项目显示名称（可选）"), {
      target: { value: "local-kit" },
    });
    fireEvent.click(within(wizard).getByRole("button", { name: "创建并接入项目" }));

    await waitFor(() => {
      expect(initProjectSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          kind: "attach_local",
          name: "local-kit",
          localPath: "/tmp/local-kit",
        })
      );
      expect(screen.getByText(/已创建并切换至项目「local-kit」/)).toBeInTheDocument();
    });

    // Source 3: Blank Project
    fireEvent.click(screen.getByRole("button", { name: "注册项目" }));
    wizard = await screen.findByRole("dialog", { name: "新建项目向导" });
    fireEvent.click(within(wizard).getByRole("radio", { name: "新建空白项目" }));
    fireEvent.change(within(wizard).getByLabelText("项目名称"), {
      target: { value: "blank-forge" },
    });
    fireEvent.click(within(wizard).getByRole("button", { name: "创建并接入项目" }));

    await waitFor(() => {
      expect(initProjectSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          kind: "init_blank",
          name: "blank-forge",
        })
      );
      expect(screen.getByText(/已创建并切换至项目「blank-forge」/)).toBeInTheDocument();
    });
  });

  it("5. clicking preview source in VirtualizedDiffPanel jumps straight to FilePreviewPane with line highlight", async () => {
    const previewSpy = vi.spyOn(nexusBridge, "readWorkspaceFilePreview");

    const createdResp = await nexusBridge.createSession(
      "prj_01JNXS0000COREHARNESS00001",
      "Diff 源码跳转会话"
    );
    const activeSid =
      createdResp.kind === "session_created" ? createdResp.summary.session_id : "";
    expect(activeSid).toBeTruthy();

    const { container } = render(<App />);
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "更多工作台面板" })).toBeInTheDocument();
    });

    // Inject a real 2PC staged diff batch into the active session
    act(() => {
      nexusBridge.injectPreviewStagedDiffBatch({
        batch_id: "dfb_m2_preview",
        session_id: activeSid,
        label: "M2 源码跳转验证",
        rollback_available: true,
        created_at_ms: Date.now(),
        files: [
          {
            path: "apps/desktop/src/App.tsx",
            before_sha256: "11111111aaaa",
            after_sha256: "22222222bbbb",
            added_lines: 1,
            removed_lines: 0,
            unified_diff: [
              "--- a/apps/desktop/src/App.tsx",
              "+++ b/apps/desktop/src/App.tsx",
              "@@ -3,3 +3,4 @@",
              " import { createImeGuardController } from './lib/imeGuard';",
              "+// M2 line highlight anchor",
              " import { DICTIONARIES } from './lib/i18n';",
            ].join("\n"),
          },
        ],
      });
    });

    // Open Right Inspector and switch to Diff & Rollback tab
    fireEvent.click(screen.getByRole("button", { name: "切换右侧工作台检查器" }));
    fireEvent.click(await screen.findByRole("tab", { name: /变更与回滚|变更/ }));

    // Click "预览源码" inside VirtualizedDiffPanel
    await waitFor(() => {
      expect(
        container.querySelector('[data-automation-id="nx-diff-btn-preview-source"]')
      ).not.toBeNull();
    });
    const previewBtn = container.querySelector<HTMLButtonElement>(
      '[data-automation-id="nx-diff-btn-preview-source"]'
    )!;
    fireEvent.click(previewBtn);

    await waitFor(() => {
      expect(previewSpy).toHaveBeenCalledWith(
        expect.any(String),
        "apps/desktop/src/App.tsx",
        undefined,
        4
      );
      expect(screen.getByRole("tab", { name: "内置预览" })).toHaveAttribute("aria-selected", "true");
      expect(container.querySelector(".nx-file-preview")).not.toBeNull();
      expect(screen.getByText("定位 #L4")).toBeInTheDocument();
    });

    const targetRow = container.querySelector('.nx-file-line[data-line="4"]');
    expect(targetRow).not.toBeNull();
    expect(targetRow?.classList.contains("is-target")).toBe(true);
  });

  it("6. GlassSelect opens listbox options and switches values cleanly in both Settings and ConversationCanvas with zero native <select>", async () => {
    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getByText("有什么我可以帮你的？")).toBeInTheDocument();
    });

    // Zero native <select> elements in main workspace
    expect(container.querySelectorAll("select").length).toBe(0);

    // 1) ConversationCanvas composer GlassSelect (Reasoning Effort)
    const reasoningCombo = screen.getByRole("combobox", { name: /推理强度|reasoning effort/i });
    fireEvent.click(reasoningCombo);
    const reasoningList = await screen.findByRole("listbox", { name: /推理强度|reasoning effort/i });
    const highOpt = within(reasoningList).getByRole("option", { name: "高" });
    fireEvent.click(highOpt);
    await waitFor(() => {
      expect((reasoningCombo as HTMLInputElement).value).toBe("高");
    });

    // 2) SettingsModal GlassSelect (default permission mode / model role)
    fireEvent.keyDown(window, { key: ",", metaKey: true });
    const settingsDialog = await screen.findByRole("dialog", { name: "设置与安全中心" });
    expect(settingsDialog.querySelectorAll("select").length).toBe(0);

    // Switch to "模型与韧性" tab to exercise model role GlassSelect
    fireEvent.click(within(settingsDialog).getByRole("tab", { name: "模型与韧性" }));
    const modelCombos = within(settingsDialog).getAllByRole("combobox");
    expect(modelCombos.length).toBeGreaterThan(0);

    const primaryCombo = modelCombos[0] as HTMLInputElement;
    const beforeVal = primaryCombo.value;
    fireEvent.click(primaryCombo);
    const modelList = await screen.findByRole("listbox");
    const options = within(modelList).getAllByRole("option");
    const alternateOpt = options.find((opt) => opt.textContent?.trim() !== beforeVal) ?? options[0];
    fireEvent.click(alternateOpt);

    await waitFor(() => {
      expect(primaryCombo.value).not.toBe(beforeVal);
    });
  });
});
