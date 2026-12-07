import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { IssueConsoleView } from "../components/IssueConsoleView";
import { PrConsoleView } from "../components/PrConsoleView";
import { RestartRequiredBanner } from "../components/RestartRequiredBanner";
import { SettingsModal } from "../components/SettingsModal";
import { SubAgentTreePanel } from "../components/SubAgentTreePanel";
import { WallpaperLayer } from "../components/WallpaperLayer";
import { DICTIONARIES } from "../lib/i18n";
import { __resetPreviewFallbackForTests, nexusBridge } from "../lib/tauriBridge";
import {
  PERFORMANCE_PRESETS,
  applyPresetToSceneConfig,
  createDefaultSceneWallpapers,
  type SceneWallpaperConfig,
} from "../lib/wallpaperEngine";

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

function byAx(id: string): HTMLElement {
  const el = document.querySelector<HTMLElement>(`[data-automation-id="${id}"]`);
  if (!el) {
    throw new Error(`Element with data-automation-id="${id}" not found`);
  }
  return el;
}

function queryByAx(id: string): HTMLElement | null {
  return document.querySelector<HTMLElement>(`[data-automation-id="${id}"]`);
}

function buildBaseSettingsProps() {
  return {
    open: true,
    dict: zhDict,
    locale: "zh-CN" as const,
    themePreference: "dark" as const,
    themePreset: "tahoe-glass" as const,
    uiFontFamily: "system" as const,
    monoFontFamily: "sf-mono" as const,
    fontSizePx: 14,
    density: "comfortable" as const,
    modelRoles: {
      session_primary: "auto/deepseek-v4-pro",
      subagent_explore: "auto/deepseek-v4.1-flash",
      subagent_implement: "codex/gpt-6-luna",
      subagent_review: "group/kimi-k3.1-pro",
      background_utility: "auto/deepseek-v4.1-flash",
    },
    magpieBaseUrl: "http://127.0.0.1:3333/v1",
    fallbackChain: "auto/deepseek-v4-pro, group/glm-5.4",
    maxRetries: 3,
    circuitBreakerThreshold: 4,
    defaultPermissionMode: "ask" as const,
    permissionRules: [],
    providerHealth: [],
    biometrics: {
      biometricsAvailable: false,
      deviceOwnerAuthAvailable: true,
      devFallbackPermitted: true,
      detail: "Dev fallback available",
    },
    unlockReceipt: null,
    policyState: {
      vaultGeneration: 1,
      seatbeltStrictEnforced: true,
      auditTokenLineageEnforced: true,
      offlineLocalOnlyLock: false,
      denyUnverifiedMcpExec: true,
      keychainAntiRollbackGuard: true,
    },
    sidecars: [],
    configHistory: [
      {
        revision: 1,
        generation: 1,
        risk_level: "l0_safe" as const,
        author_surface: "nexusd",
        summary: "Initial baseline",
      },
    ],
    currentConfigRev: 1,
    onClose: vi.fn(),
    onSelectTheme: vi.fn(),
    onSelectThemePreset: vi.fn(),
    onSelectUiFont: vi.fn(),
    onSelectMonoFont: vi.fn(),
    onSelectLocale: vi.fn(),
    onChangeFontSize: vi.fn(),
    onSelectDensity: vi.fn(),
    onSelectRoleModel: vi.fn(),
    onSaveMagpieBaseUrl: vi.fn().mockResolvedValue(undefined),
    onSaveResilience: vi.fn().mockResolvedValue(undefined),
    onSelectDefaultPermissionMode: vi.fn(),
    onUpsertPermissionRule: vi.fn().mockResolvedValue(undefined),
    onDeletePermissionRule: vi.fn().mockResolvedValue(undefined),
    onRollbackConfig: vi.fn().mockResolvedValue(undefined),
    onSealSecret: vi.fn().mockResolvedValue(undefined),
    onAuthenticateTouchId: vi.fn().mockResolvedValue(undefined),
    onToggleL2Policy: vi.fn().mockResolvedValue(undefined),
    performanceProfile: "balanced_flagship" as const,
    gpuBudget: "balanced" as const,
    wallpapers: createDefaultSceneWallpapers(),
    onChangeWallpaper: vi.fn(),
    onApplyPreset: vi.fn().mockResolvedValue(undefined),
    onChangeGpuBudget: vi.fn(),
    pendingRestartKeys: ["telemetry.otlp_endpoint"],
    onRestartDaemon: vi.fn().mockResolvedValue(undefined),
    configCatalog: [
      {
        path: "ui.theme",
        apply_mode: "hot_reload" as const,
        risk_level: "l0_safe",
        description: "Theme mode",
      },
      {
        path: "telemetry.otlp_endpoint",
        apply_mode: "restart_required" as const,
        risk_level: "l1_sensitive",
        description: "OTLP endpoint",
      },
    ],
    subagentGovernance: {
      max_depth: 3,
      max_concurrent_per_session: 6,
      max_total_per_session: 24,
    },
    onSaveSubagentGovernance: vi.fn().mockResolvedValue(undefined),
  };
}

describe("Nexus v0.2.0-M4 Phase 4 Integration & Regression Suite", () => {
  beforeEach(() => {
    window.localStorage?.clear?.();
    __resetPreviewFallbackForTests();
    vi.restoreAllMocks();
    document.documentElement.removeAttribute("data-performance-profile");
    document.documentElement.removeAttribute("data-gpu-budget");
  });

  it("1. WallpaperLayer renders gradient/solid/canvas/video across all 3 scenes and pauses on reduceMotion or gpuBudget=low", () => {
    const gradientCfg: SceneWallpaperConfig = applyPresetToSceneConfig("alpine_mist", {
      mode: "gradient",
      animate: true,
    });
    const solidCfg: SceneWallpaperConfig = applyPresetToSceneConfig("obsidian_minimal", {
      mode: "solid",
      animate: false,
    });
    const canvasCfg: SceneWallpaperConfig = applyPresetToSceneConfig("tahoe_aurora", {
      mode: "canvas",
      animate: true,
      fpsCap: 60,
    });
    const videoCfg: SceneWallpaperConfig = applyPresetToSceneConfig("deep_cosmos", {
      mode: "video",
      mediaUrl: "https://cdn.example.com/ambient-loop.mp4",
      animate: true,
      fpsCap: 30,
    });

    const { rerender, container } = render(
      <div>
        <WallpaperLayer
          scene="startup"
          config={gradientCfg}
          resolvedTheme="dark"
          material="liquid-glass"
          reduceMotion={false}
          gpuBudget="balanced"
        />
        <WallpaperLayer
          scene="project_init"
          config={solidCfg}
          resolvedTheme="light"
          material="neural-console"
          reduceMotion={false}
          gpuBudget="balanced"
        />
        <WallpaperLayer
          scene="workspace"
          config={canvasCfg}
          resolvedTheme="dark"
          material="liquid-glass"
          reduceMotion={false}
          gpuBudget="high"
        />
      </div>
    );

    const startupEl = container.querySelector('[data-wallpaper-scene="startup"]');
    const initEl = container.querySelector('[data-wallpaper-scene="project_init"]');
    const workspaceEl = container.querySelector('[data-wallpaper-scene="workspace"]');

    expect(startupEl).toHaveAttribute("data-wallpaper-mode", "gradient");
    expect(startupEl).toHaveAttribute("data-wallpaper-animated", "true");
    expect(initEl).toHaveAttribute("data-wallpaper-mode", "solid");
    expect(initEl).toHaveAttribute("data-wallpaper-animated", "false");
    expect(workspaceEl).toHaveAttribute("data-wallpaper-mode", "canvas");
    expect(workspaceEl).toHaveAttribute("data-wallpaper-animated", "true");
    expect(workspaceEl?.querySelector("canvas")).not.toBeNull();

    // Video mode active vs paused under reduceMotion=true and gpuBudget="low"
    rerender(
      <div>
        <WallpaperLayer
          scene="startup"
          config={videoCfg}
          resolvedTheme="dark"
          material="liquid-glass"
          reduceMotion={true}
          gpuBudget="balanced"
        />
        <WallpaperLayer
          scene="workspace"
          config={videoCfg}
          resolvedTheme="dark"
          material="liquid-glass"
          reduceMotion={false}
          gpuBudget="low"
        />
      </div>
    );

    const pausedReduceEl = container.querySelector('[data-wallpaper-scene="startup"]');
    expect(pausedReduceEl).toHaveAttribute("data-wallpaper-mode", "video");
    expect(pausedReduceEl).toHaveAttribute("data-wallpaper-animated", "false");
    expect(pausedReduceEl).toHaveAttribute("data-wallpaper-paused", "true");
    expect(pausedReduceEl).toHaveAttribute("data-wallpaper-pause-reason", "reduce_motion");
    expect(pausedReduceEl?.querySelector("video")).not.toBeNull();

    const pausedLowGpuEl = container.querySelector('[data-wallpaper-scene="workspace"]');
    expect(pausedLowGpuEl).toHaveAttribute("data-wallpaper-mode", "video");
    expect(pausedLowGpuEl).toHaveAttribute("data-wallpaper-animated", "false");
    expect(pausedLowGpuEl).toHaveAttribute("data-wallpaper-paused", "true");
    expect(pausedLowGpuEl).toHaveAttribute("data-wallpaper-pause-reason", "gpu_low");
  });

  it("2. SettingsModal renders 3 game presets, 6 stratified tabs, zero native <select>, and explicit hot_reload / restart_required badges", () => {
    const props = buildBaseSettingsProps();
    const { container } = render(<SettingsModal {...props} />);

    // 3 game-style preset cards
    expect(screen.getByRole("button", { name: "轻量省电" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "均衡旗舰" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "极客全开" })).toBeInTheDocument();

    // 6 stratified navigation tabs (scoped to left rail, excluding 3 wallpaper scene tabs)
    const rail = container.querySelector(".nx-settings-rail") as HTMLElement;
    expect(rail).not.toBeNull();
    const tabs = within(rail).getAllByRole("tab");
    expect(tabs.length).toBe(6);

    // Zero native <select> in default appearance tab
    expect(container.querySelectorAll("select").length).toBe(0);

    // Hot-reload badge visible in appearance tab
    expect(container.querySelector('[data-apply-mode="hot_reload"]')).not.toBeNull();
    expect(screen.getAllByText("即时生效").length).toBeGreaterThan(0);

    // Navigate through all remaining tabs: verify zero native <select> everywhere and restart_required badge on daemon_mcp
    for (const tab of tabs) {
      fireEvent.click(tab);
      expect(container.querySelectorAll("select").length).toBe(0);
    }

    // Last tab is MCP, Daemon & History (`daemon_mcp`): verify restart_required badges & catalog
    expect(container.querySelector('[data-apply-mode="restart_required"]')).not.toBeNull();
    expect(screen.getAllByText("需重启生效").length).toBeGreaterThan(0);
    expect(screen.getAllByText("telemetry.otlp_endpoint").length).toBeGreaterThan(0);
  });

  it("3. RestartRequiredBanner displays affected keys and invokes onRestartNow & onOpenSettings", () => {
    const onRestartNow = vi.fn();
    const onOpenSettings = vi.fn();
    render(
      <RestartRequiredBanner
        pendingKeys={["telemetry.otlp_endpoint", "network.proxy_url"]}
        locale="zh-CN"
        onRestartNow={onRestartNow}
        onOpenSettings={onOpenSettings}
      />
    );

    const banner = byAx("nx-restart-required-banner");
    expect(banner).toHaveAttribute("data-pending-restart-count", "2");
    expect(within(banner).getByText("telemetry.otlp_endpoint")).toBeInTheDocument();
    expect(within(banner).getByText("network.proxy_url")).toBeInTheDocument();
    expect(within(banner).getByText("需重启生效")).toBeInTheDocument();

    fireEvent.click(within(banner).getByRole("button", { name: "立即重启守护进程" }));
    expect(onRestartNow).toHaveBeenCalledTimes(1);

    fireEvent.click(within(banner).getByRole("button", { name: "打开设置查看" }));
    expect(onOpenSettings).toHaveBeenCalledTimes(1);
  });

  it("4. M3-F1 regression: SubAgentTreePanel renders green '已完成' badge for backend 'completed' status", () => {
    const now = Date.now();
    const { container } = render(
      <SubAgentTreePanel
        dict={zhDict}
        nodes={[
          {
            run_id: "sub_completed_m3f1",
            parent_run_id: null,
            depth: 1,
            role: "subagent_implement",
            status: "completed",
            summary: "Completed M3-F1 verification",
            token_usage_in: 1200,
            token_usage_out: 480,
            created_at_ms: now - 3000,
            finished_at_ms: now,
            children: [],
          },
        ]}
        governance={{
          max_depth: 3,
          max_concurrent_per_session: 6,
          max_total_per_session: 24,
        }}
        activeCount={0}
        totalCount={1}
        onUpdateGovernance={vi.fn()}
        onKillNode={vi.fn()}
      />
    );

    const statusPill = container.querySelector(".nx-subagent-status-pill");
    expect(statusPill).not.toBeNull();
    expect(statusPill).toHaveClass("is-ok");
    expect(statusPill).toHaveTextContent(zhDict.subagents.statusSucceeded);
  });

  it("5. M3-F3 regression: PrConsoleView & IssueConsoleView strip HTML comments, render safe Markdown, and show honest no-remote empty state", () => {
    const prMarkdown = [
      "<!-- hidden-pr-template-comment -->",
      "## Summary of Changes",
      "Updates `wireProtocol.ts` with Phase 4 RPCs.",
      "```ts",
      "const applyMode = 'hot_reload';",
      "```",
    ].join("\n");

    const { rerender, container } = render(
      <PrConsoleView
        open
        variant="page"
        locale="zh-CN"
        repoSlug="acme/nexus"
        ghAvailable
        hasGitHubRemote
        pullRequests={[
          {
            number: 42,
            title: "Phase 4 Control Plane",
            state: "open",
            author: "vincent",
            headRef: "feat/phase4",
            baseRef: "main",
            body: prMarkdown,
            comments: [],
          },
        ]}
      />
    );

    expect(container.textContent).not.toContain("hidden-pr-template-comment");
    expect(container.querySelector(".nx-md-heading")?.textContent).toBe("Summary of Changes");
    expect(container.querySelector(".nx-md-codeblock pre")?.textContent).toContain(
      "const applyMode = 'hot_reload';"
    );
    expect(container.querySelector(".nx-md-inline-code")?.textContent).toBe("wireProtocol.ts");

    // Honest no-GitHub-remote empty state even when ghAvailable=true
    rerender(
      <PrConsoleView
        open
        variant="page"
        locale="zh-CN"
        repoSlug={null}
        ghAvailable={true}
        hasGitHubRemote={false}
        pullRequests={[]}
      />
    );
    expect(container.textContent).toContain("GitHub");

    // IssueConsoleView safe Markdown + comment stripping
    const issueMarkdown = [
      "<!-- hidden-issue-bot-marker -->",
      "### Reproduction Steps",
      "Run `cargo test --workspace`.",
      "```bash",
      "nexus mcp-server --stdio",
      "```",
    ].join("\n");

    const issueRender = render(
      <IssueConsoleView
        open
        variant="page"
        locale="zh-CN"
        repoSlug="acme/nexus"
        ghAvailable
        hasGitHubRemote
        issues={[
          {
            number: 99,
            title: "Verify MCP control plane",
            state: "open",
            author: "auditor",
            labels: [{ name: "phase4" }],
            body: issueMarkdown,
            comments: [],
          },
        ]}
      />
    );

    expect(issueRender.container.textContent).not.toContain("hidden-issue-bot-marker");
    expect(issueRender.container.querySelector(".nx-md-heading")?.textContent).toBe(
      "Reproduction Steps"
    );
    expect(issueRender.container.querySelector(".nx-md-codeblock pre")?.textContent).toContain(
      "nexus mcp-server --stdio"
    );
  });

  it("6. App E2E: mounts workspace & startup WallpaperLayer and applies Geek Max game preset via applySettingsPreset", async () => {
    const applyPresetSpy = vi.spyOn(nexusBridge, "applySettingsPreset");

    const { container } = render(<App />);

    // Both workspace and startup wallpaper layers mounted on initial launch
    await waitFor(() => {
      expect(container.querySelector('[data-wallpaper-scene="workspace"]')).not.toBeNull();
      expect(container.querySelector('[data-wallpaper-scene="startup"]')).not.toBeNull();
    });

    // Open SettingsModal via Sidebar Settings button
    fireEvent.click(byAx("nx-sidebar-btn-settings"));

    await waitFor(() => {
      expect(queryByAx("nx-settings-preset-geek_max")).not.toBeNull();
    });
    fireEvent.click(byAx("nx-settings-preset-geek_max"));

    await waitFor(() => {
      expect(applyPresetSpy).toHaveBeenCalledWith("geek_max");
      expect(document.documentElement.dataset.performanceProfile).toBe("geek_max");
      expect(document.documentElement.dataset.gpuBudget).toBe("high");
    });

    // Toast feedback confirms immediate preset activation
    await waitFor(() => {
      expect(screen.getByText(/已切换至「极客全开」预设/)).toBeInTheDocument();
    });
  });

  it("7. App E2E: saving restart_required config displays RestartRequiredBanner & TopHeaderBar capsule, and restarting clears both", async () => {
    const restartSpy = vi.spyOn(nexusBridge, "restartDaemon");

    render(<App />);

    // Open SettingsModal and navigate to Tab 6 (MCP, Daemon & History)
    fireEvent.click(byAx("nx-sidebar-btn-settings"));
    await waitFor(() => {
      expect(document.querySelector(".nx-settings-rail")).not.toBeNull();
    });
    const rail = document.querySelector(".nx-settings-rail") as HTMLElement;
    const tabs = within(rail).getAllByRole("tab");
    fireEvent.click(tabs[tabs.length - 1]);

    // Edit `telemetry.otlp_endpoint` cold-start input and click Save
    const otlpInput = await screen.findByLabelText("telemetry.otlp_endpoint");
    fireEvent.change(otlpInput, { target: { value: "http://127.0.0.1:4317" } });
    const coldCard = otlpInput.closest(".nx-cold-config-card") as HTMLElement;
    expect(coldCard).not.toBeNull();
    fireEvent.click(within(coldCard).getByRole("button", { name: "保存" }));

    // Close SettingsModal to verify TopHeaderBar capsule + RestartRequiredBanner in main shell
    fireEvent.click(byAx("nx-settings-btn-close"));

    await waitFor(() => {
      expect(queryByAx("nx-restart-required-banner")).not.toBeNull();
    });
    const banner = byAx("nx-restart-required-banner");
    expect(within(banner).getByText("telemetry.otlp_endpoint")).toBeInTheDocument();
    expect(byAx("nx-topbar-btn-restart-required")).toHaveTextContent("需重启 (1)");

    // Click "立即重启守护进程" on RestartRequiredBanner -> invokes restartDaemon and clears banner + topbar pill
    fireEvent.click(byAx("nx-restart-banner-btn-restart"));

    await waitFor(() => {
      expect(restartSpy).toHaveBeenCalledTimes(1);
    });
    await waitFor(() => {
      expect(queryByAx("nx-restart-required-banner")).toBeNull();
      expect(queryByAx("nx-topbar-btn-restart-required")).toBeNull();
    });
  });

  it("8. App E2E M3-F2-FE & M3-F3-FE: ProjectWizard mounts project_init wallpaper, omits root_path when worktree_by_default=true, shows init_script toast, and turn_completed refreshes scheduled tasks", async () => {
    const createSessionSpy = vi.spyOn(nexusBridge, "createSession");
    const listSchedSpy = vi.spyOn(nexusBridge, "listScheduledTasksEx");

    const { container } = render(<App />);

    // Open Project Wizard via sidebar button
    await waitFor(() => {
      expect(queryByAx("nx-sidebar-btn-new-project")).not.toBeNull();
    });
    fireEvent.click(byAx("nx-sidebar-btn-new-project"));

    // Project Wizard mounts `project_init` WallpaperLayer inside .nx-project-wizard-scrim
    await waitFor(() => {
      const scrim = container.querySelector(".nx-project-wizard-scrim");
      expect(scrim).not.toBeNull();
      expect(scrim?.querySelector('[data-wallpaper-scene="project_init"]')).not.toBeNull();
    });

    // Switch to Local Folder source, fill path & init_script (worktree_by_default defaults to true)
    fireEvent.click(byAx("nx-wizard-source-local"));
    fireEvent.change(screen.getByLabelText(zhDict.projectWizard.localPathLabel), {
      target: { value: "/tmp/nexus-m3f3-repo" },
    });
    fireEvent.change(screen.getByLabelText(zhDict.projectWizard.initScriptLabel), {
      target: { value: "echo bootstrap-ok" },
    });

    fireEvent.click(byAx("nx-wizard-btn-submit"));

    await waitFor(() => {
      expect(createSessionSpy).toHaveBeenCalled();
    });
    const lastCreateCall = createSessionSpy.mock.calls[createSessionSpy.mock.calls.length - 1];
    // 3rd argument (workspaceRoot) MUST be undefined when worktree_by_default=true
    expect(lastCreateCall[2]).toBeUndefined();

    // Toast includes init_script outcome summary
    await waitFor(() => {
      expect(screen.getByText(/初始化脚本成功/)).toBeInTheDocument();
    });

    // M3-F2-FE: Submit a prompt so fallback daemon emits `turn_completed` and verify listScheduledTasksEx is refreshed
    const callsBeforeTurn = listSchedSpy.mock.calls.length;
    const composer = byAx("nx-composer-input-prompt");
    fireEvent.change(composer, { target: { value: "Trigger turn completion for M3-F2-FE" } });
    fireEvent.keyDown(composer, { key: "Enter", code: "Enter" });

    await waitFor(() => {
      expect(listSchedSpy.mock.calls.length).toBeGreaterThan(callsBeforeTurn);
    });
  });

  it("9. M4-B1-FE regression: handleRestartDaemon preserves pendingRestartKeys & shows honest toast when restarted=false, and clears only when restarted=true", async () => {
    const getStatusSpy = vi.spyOn(nexusBridge, "getDaemonRestartStatus");
    const restartSpy = vi.spyOn(nexusBridge, "restartDaemon");

    render(<App />);

    // Save a cold-start config key to trigger pendingRestartKeys
    fireEvent.click(byAx("nx-sidebar-btn-settings"));
    await waitFor(() => {
      expect(document.querySelector(".nx-settings-rail")).not.toBeNull();
    });
    const rail = document.querySelector(".nx-settings-rail") as HTMLElement;
    const tabs = within(rail).getAllByRole("tab");
    fireEvent.click(tabs[tabs.length - 1]);

    const otlpInput = await screen.findByLabelText("telemetry.otlp_endpoint");
    fireEvent.change(otlpInput, { target: { value: "http://127.0.0.1:4317" } });
    const coldCard = otlpInput.closest(".nx-cold-config-card") as HTMLElement;
    fireEvent.click(within(coldCard).getByRole("button", { name: "保存" }));
    fireEvent.click(byAx("nx-settings-btn-close"));

    await waitFor(() => {
      expect(queryByAx("nx-restart-required-banner")).not.toBeNull();
      expect(byAx("nx-topbar-btn-restart-required")).toHaveTextContent("需重启 (1)");
    });

    // Case 1: external unmanaged daemon -> restarted: false (same boot ID)
    restartSpy.mockResolvedValueOnce({
      restarted: false,
      reconnected: true,
      managed: false,
      previousBootId: "preview-boot-1",
      daemonBootId: "preview-boot-1",
      transportMode: "live_uds",
      socketPath: "/tmp/external-nexusd.sock",
      note: "External daemon is not managed by Desktop",
    });
    const statusCallsBefore = getStatusSpy.mock.calls.length;

    fireEvent.click(byAx("nx-restart-banner-btn-restart"));

    await waitFor(() => {
      expect(restartSpy).toHaveBeenCalledTimes(1);
      expect(getStatusSpy.mock.calls.length).toBeGreaterThan(statusCallsBefore);
      expect(screen.getByText(/当前连接外部守护进程（未托管）/)).toBeInTheDocument();
      expect(screen.getByText(/External daemon is not managed by Desktop/)).toBeInTheDocument();
    });
    // MUST NOT clear pendingRestartKeys when restarted=false
    expect(queryByAx("nx-restart-required-banner")).not.toBeNull();
    expect(byAx("nx-topbar-btn-restart-required")).toHaveTextContent("需重启 (1)");

    // Case 2: real restart -> restarted: true (new boot ID) clears pendingRestartKeys
    restartSpy.mockRestore();
    const realRestartSpy = vi.spyOn(nexusBridge, "restartDaemon");
    fireEvent.click(byAx("nx-restart-banner-btn-restart"));

    await waitFor(() => {
      expect(realRestartSpy).toHaveBeenCalledTimes(1);
      expect(queryByAx("nx-restart-required-banner")).toBeNull();
      expect(queryByAx("nx-topbar-btn-restart-required")).toBeNull();
      expect(screen.getByText(/守护进程已重启/)).toBeInTheDocument();
    });
  });

  it("10. M4-B4-FE regression: clicking TopHeaderBar '需重启 (1)' or RestartRequiredBanner '打开设置查看' opens SettingsModal directly on daemon_mcp tab", async () => {
    render(<App />);

    // Create a pending restart key first
    await nexusBridge.setConfig("telemetry.otlp_endpoint", "http://127.0.0.1:4317");

    await waitFor(() => {
      expect(queryByAx("nx-topbar-btn-restart-required")).not.toBeNull();
      expect(queryByAx("nx-restart-required-banner")).not.toBeNull();
    });

    // 1) Click TopHeaderBar capsule -> opens SettingsModal directly on daemon_mcp
    fireEvent.click(byAx("nx-topbar-btn-restart-required"));
    await waitFor(() => {
      expect(byAx("nx-settings-tab-daemon_mcp")).toHaveAttribute("aria-selected", "true");
      expect(screen.getByLabelText("telemetry.otlp_endpoint")).toBeInTheDocument();
    });

    // Close modal
    fireEvent.click(byAx("nx-settings-btn-close"));
    await waitFor(() => {
      expect(queryByAx("nx-settings-dialog-main")).toBeNull();
    });

    // 2) Click RestartRequiredBanner "打开设置查看" -> opens SettingsModal directly on daemon_mcp
    const banner = byAx("nx-restart-required-banner");
    fireEvent.click(within(banner).getByRole("button", { name: "打开设置查看" }));
    await waitFor(() => {
      expect(byAx("nx-settings-tab-daemon_mcp")).toHaveAttribute("aria-selected", "true");
      expect(screen.getByLabelText("telemetry.otlp_endpoint")).toBeInTheDocument();
    });
  });

  it("11. M4-B4-FE regression: SettingsModal hydrates persisted backend values, writes context.compaction_threshold_pct (never session.*), rejects failed cold-config writes honestly, and aligns preset quotas", async () => {
    // Verify preset numerical parity with backend
    const eco = PERFORMANCE_PRESETS.find((p) => p.id === "eco_battery");
    const bal = PERFORMANCE_PRESETS.find((p) => p.id === "balanced_flagship");
    const max = PERFORMANCE_PRESETS.find((p) => p.id === "geek_max");
    expect(eco).toMatchObject({
      compactionThresholdPct: 75,
      subagentMaxDepth: 2,
      subagentMaxConcurrent: 2,
      subagentMaxTotal: 8,
    });
    expect(bal).toMatchObject({
      compactionThresholdPct: 82,
      subagentMaxDepth: 3,
      subagentMaxConcurrent: 6,
      subagentMaxTotal: 24,
    });
    expect(max).toMatchObject({
      compactionThresholdPct: 90,
      subagentMaxDepth: 5,
      subagentMaxConcurrent: 10,
      subagentMaxTotal: 48,
    });

    // Seed persisted backend values before opening SettingsModal
    await nexusBridge.setConfig("telemetry.otlp_endpoint", "http://10.0.0.8:4317");
    await nexusBridge.setConfig("context.compaction_threshold_pct", 77);
    await nexusBridge.setConfig("git.default_branch", "develop");

    const setConfigSpy = vi.spyOn(nexusBridge, "setConfig");
    const props = buildBaseSettingsProps();
    props.pendingRestartKeys = [];

    render(<SettingsModal {...props} />);

    // Verify Chinese localized GPU preview caption (no mixed 'GPU: balanced')
    await waitFor(() => {
      expect(screen.getByText(/主题：.*· 均衡 GPU/)).toBeInTheDocument();
    });

    // Switch to SubAgents tab -> verify hydrated compaction threshold = 77% & save writes context.compaction_threshold_pct
    fireEvent.click(byAx("nx-settings-tab-subagents"));
    await waitFor(() => {
      expect(screen.getByText("77%")).toBeInTheDocument();
    });
    fireEvent.click(byAx("nx-settings-btn-save-subagents"));
    await waitFor(() => {
      expect(setConfigSpy).toHaveBeenCalledWith("context.compaction_threshold_pct", 77);
    });
    const writtenKeys = setConfigSpy.mock.calls.map((c) => c[0]);
    expect(writtenKeys).not.toContain("session.compaction_threshold_pct");

    // Switch to Git tab -> verify hydrated git.default_branch
    fireEvent.click(byAx("nx-settings-tab-git_defaults"));
    await waitFor(() => {
      expect(byAx("nx-settings-input-git-branch")).toHaveValue("develop");
    });

    // Switch to Daemon & MCP tab -> verify hydrated telemetry.otlp_endpoint
    fireEvent.click(byAx("nx-settings-tab-daemon_mcp"));
    await waitFor(() => {
      expect(screen.getByLabelText("telemetry.otlp_endpoint")).toHaveValue("http://10.0.0.8:4317");
    });

    // Simulate backend L2Forbidden error on cold-config save -> MUST NOT claim saved or add pending key
    setConfigSpy.mockResolvedValueOnce({
      kind: "error",
      code: "ERR_L2_FORBIDDEN",
      message: "L2 baseline forbids writing network.proxy_url directly",
    });

    const proxyInput = screen.getByLabelText("network.proxy_url");
    fireEvent.change(proxyInput, { target: { value: "http://127.0.0.1:7890" } });
    const proxyCard = proxyInput.closest(".nx-cold-config-card") as HTMLElement;
    fireEvent.click(within(proxyCard).getByRole("button", { name: "保存" }));

    await waitFor(() => {
      const alert = screen.getByRole("alert");
      expect(alert).toHaveTextContent(/L2/);
      expect(alert).toHaveTextContent(/ERR_L2_FORBIDDEN/);
    });
    expect(screen.queryByText(/已保存 network\.proxy_url/)).toBeNull();
    expect(document.querySelector(".nx-restart-key-chip")).toBeNull();
  });

  it("12. M4-F5-FE & M4-F7 regression: nested inline code inside bold renders in PrConsoleView/IssueConsoleView, SubAgentTreePanel strips '## ' headings, and nx-app-shell exposes data-has-workspace-wallpaper", async () => {
    const nestedMd = "**Multi-account support (stack `#15260`, planned)**";

    const prRender = render(
      <PrConsoleView
        open
        variant="page"
        locale="zh-CN"
        repoSlug="acme/nexus"
        ghAvailable
        hasGitHubRemote
        pullRequests={[
          {
            number: 152,
            title: "Nested Markdown PR",
            state: "open",
            author: "vincent",
            headRef: "feat/m4f7",
            baseRef: "main",
            body: nestedMd,
            comments: [],
          },
        ]}
      />
    );
    const prCodeInStrong = prRender.container.querySelector("strong > code.nx-md-inline-code");
    expect(prCodeInStrong).not.toBeNull();
    expect(prCodeInStrong?.textContent).toBe("#15260");
    expect(prRender.container.textContent).not.toContain("`#15260`");
    prRender.unmount();

    const issueRender = render(
      <IssueConsoleView
        open
        variant="page"
        locale="zh-CN"
        repoSlug="acme/nexus"
        ghAvailable
        hasGitHubRemote
        issues={[
          {
            number: 153,
            title: "Nested Markdown Issue",
            state: "open",
            author: "auditor",
            labels: [],
            body: nestedMd,
            comments: [],
          },
        ]}
      />
    );
    const issueCodeInStrong = issueRender.container.querySelector("strong > code.nx-md-inline-code");
    expect(issueCodeInStrong).not.toBeNull();
    expect(issueCodeInStrong?.textContent).toBe("#15260");
    expect(issueRender.container.textContent).not.toContain("`#15260`");
    issueRender.unmount();

    // SubAgentTreePanel strips raw Markdown '## ' heading prefix in summary preview
    const subRender = render(
      <SubAgentTreePanel
        dict={zhDict}
        nodes={[
          {
            run_id: "sub_md_heading",
            parent_run_id: null,
            depth: 1,
            role: "subagent_review",
            status: "completed",
            summary: "## Final Audit Summary\nAll frontend checks green",
            token_usage_in: 500,
            token_usage_out: 250,
            created_at_ms: Date.now() - 2000,
            finished_at_ms: Date.now(),
            children: [],
          },
        ]}
        governance={{ max_depth: 3, max_concurrent_per_session: 6, max_total_per_session: 24 }}
        activeCount={0}
        totalCount={1}
        onUpdateGovernance={vi.fn()}
        onKillNode={vi.fn()}
      />
    );
    const summaryEl = subRender.container.querySelector(".nx-subagent-summary");
    expect(summaryEl?.textContent).toBe("Final Audit Summary · All frontend checks green");
    expect(summaryEl?.textContent).not.toContain("## ");
    subRender.unmount();

    // M4-F5-FE: App shell sets data-has-workspace-wallpaper="true" when workspace wallpaper mode != "none"
    const appRender = render(<App />);
    await waitFor(() => {
      const shell = appRender.container.querySelector(".nx-app-shell");
      expect(shell).toHaveAttribute("data-has-workspace-wallpaper", "true");
    });
  });
});
