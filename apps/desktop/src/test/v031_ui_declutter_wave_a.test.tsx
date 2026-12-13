import { createRef } from "react";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { SidebarNav, type SidebarNavProps } from "../components/SidebarNav";
import { TopHeaderBar, type TopHeaderBarProps } from "../components/TopHeaderBar";
import { SettingsModal, type SettingsModalProps } from "../components/SettingsModal";
import { CommandPalette, type CommandPaletteProps } from "../components/CommandPalette";
import { DICTIONARIES } from "../lib/i18n";

function buildSidebarProps(overrides: Partial<SidebarNavProps> = {}): SidebarNavProps {
  return {
    collapsed: false,
    widthPx: 260,
    dict: DICTIONARIES["zh-CN"],
    locale: "zh-CN",
    themePreference: "auto",
    transportMode: "live_uds",
    connectionStatus: "connected",
    projects: [
      {
        project_id: "prj_1",
        name: "nexus",
        root_path: "/workspace/nexus",
        git_branch: "main",
        updated_at_ms: 1_700_000_000_000,
      },
    ],
    sections: [],
    sessions: [
      {
        session_id: "sess_alpha",
        project_id: "prj_1",
        title: "Alpha Refactor",
        status: "idle",
        branch: "main",
        worktree_path: "/workspace/nexus",
        updated_at_ms: 1_700_000_000_000,
        state_rev: 1,
        last_ledger_seq: 1,
        last_stream_seq: 1,
      },
      {
        session_id: "sess_beta",
        project_id: "prj_1",
        title: "Beta Audit",
        status: "running",
        branch: "main",
        worktree_path: "/workspace/nexus",
        updated_at_ms: 1_700_000_001_000,
        state_rev: 2,
        last_ledger_seq: 2,
        last_stream_seq: 2,
      },
    ],
    sessionMetaById: {},
    activeSessionId: "sess_alpha",
    searchInputRef: createRef<HTMLInputElement>(),
    onToggleSidebar: vi.fn(),
    onSelectSession: vi.fn(),
    onCreateSession: vi.fn(),
    onForkSession: vi.fn(),
    onTogglePinSession: vi.fn(),
    onMoveSessionToSection: vi.fn(),
    onCreateSection: vi.fn(async () => {}),
    onToggleSectionCollapse: vi.fn(),
    onOpenMarketplace: vi.fn(),
    onOpenRag: vi.fn(),
    onOpenSettings: vi.fn(),
    onToggleLocale: vi.fn(),
    onSelectTheme: vi.fn(),
    onOpenProjectWizard: vi.fn(),
    onOpenPrConsole: vi.fn(),
    onOpenIssueConsole: vi.fn(),
    onOpenUsageLeaderboard: vi.fn(),
    onOpenScheduledTasksView: vi.fn(),
    onOpenFeedback: vi.fn(),
    onOpenAbout: vi.fn(),
    ...overrides,
  };
}

function buildTopBarProps(overrides: Partial<TopHeaderBarProps> = {}): TopHeaderBarProps {
  return {
    dict: DICTIONARIES["zh-CN"],
    sidebarCollapsed: false,
    sessionTitle: "Wave-A Session",
    branchLabel: "main",
    rwiModeEnabled: false,
    rwiStatus: null,
    pendingApprovalCount: 0,
    inspectorOpen: false,
    inspectorTab: "diff",
    diffCount: 0,
    artifactCount: 0,
    contextPopoverOpen: false,
    contextBreakdown: null,
    sessionCost: null,
    selectedModel: "auto/deepseek-v4.1-flash",
    btwOpen: false,
    onToggleSidebar: vi.fn(),
    onToggleInspector: vi.fn(),
    onEmergencyStopRwi: vi.fn(),
    onOpenPendingApproval: vi.fn(),
    onToggleInspectorTab: vi.fn(),
    onToggleContextPopover: vi.fn(),
    onCloseContextPopover: vi.fn(),
    onCompactSession: vi.fn(async () => {}),
    onSwitchSessionModel: vi.fn(async () => {}),
    onToggleBtw: vi.fn(),
    onOpenGitPanel: vi.fn(),
    onOpenScheduledTasks: vi.fn(),
    onOpenPromptXRay: vi.fn(),
    onOpenFeedback: vi.fn(),
    onOpenAbout: vi.fn(),
    locale: "zh-CN",
    ...overrides,
  };
}

function buildSettingsProps(overrides: Partial<SettingsModalProps> = {}): SettingsModalProps {
  return {
    open: true,
    dict: DICTIONARIES["zh-CN"],
    locale: "zh-CN",
    themePreference: "auto",
    themePreset: "tahoe-glass",
    uiFontFamily: "system",
    monoFontFamily: "sf-mono",
    fontSizePx: 14,
    density: "comfortable",
    modelRoles: {
      session_primary: "auto/deepseek-v4.1-flash",
      subagent_explore: "auto/deepseek-v4.1-flash",
      subagent_implement: "auto/deepseek-v4.1-flash",
      subagent_review: "auto/deepseek-v4.1-flash",
      background_utility: "auto/deepseek-v4.1-flash",
    },
    magpieBaseUrl: "http://127.0.0.1:3333/v1",
    fallbackChain: "auto/deepseek-v4.1-flash",
    maxRetries: 2,
    circuitBreakerThreshold: 3,
    defaultPermissionMode: "ask",
    permissionRules: [],
    providerHealth: [],
    biometrics: {
      biometricsAvailable: true,
      deviceOwnerAuthAvailable: true,
      detail: "Touch ID Ready",
      devFallbackPermitted: false,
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
    configHistory: [],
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
    onSaveMagpieBaseUrl: vi.fn(async () => {}),
    onSaveResilience: vi.fn(async () => {}),
    onSelectDefaultPermissionMode: vi.fn(),
    onUpsertPermissionRule: vi.fn(async () => {}),
    onDeletePermissionRule: vi.fn(async () => {}),
    onRollbackConfig: vi.fn(async () => {}),
    onSealSecret: vi.fn(async () => {}),
    onAuthenticateTouchId: vi.fn(async () => {}),
    onToggleL2Policy: vi.fn(async () => {}),
    onOpenAbout: vi.fn(),
    onOpenFeedback: vi.fn(),
    onOpenMarketplace: vi.fn(),
    onOpenRag: vi.fn(),
    onOpenPrConsole: vi.fn(),
    onOpenIssueConsole: vi.fn(),
    onOpenUsage: vi.fn(),
    onOpenScheduledTasks: vi.fn(),
    outputDisclosure: "balanced",
    onChangeOutputDisclosure: vi.fn(),
    transportMode: "loopback_wire",
    daemonVersion: "0.3.1",
    ...overrides,
  };
}

function buildPaletteProps(overrides: Partial<CommandPaletteProps> = {}): CommandPaletteProps {
  return {
    open: true,
    dict: DICTIONARIES["zh-CN"],
    sessions: [
      {
        session_id: "sess_1",
        project_id: "prj_1",
        title: "Demo Thread",
        status: "idle",
        branch: "main",
        worktree_path: "/workspace/nexus",
        updated_at_ms: 1_700_000_000_000,
        state_rev: 1,
        last_ledger_seq: 1,
        last_stream_seq: 1,
      },
    ],
    onClose: vi.fn(),
    onCreateSession: vi.fn(),
    onSelectSession: vi.fn(),
    onOpenSettings: vi.fn(),
    onOpenMarketplace: vi.fn(),
    onOpenRag: vi.fn(),
    onOpenPrConsole: vi.fn(),
    onOpenIssueConsole: vi.fn(),
    onOpenUsage: vi.fn(),
    onOpenScheduledTasks: vi.fn(),
    onOpenProjectWizard: vi.fn(),
    onOpenAbout: vi.fn(),
    onOpenFeedback: vi.fn(),
    onOpenPromptXRay: vi.fn(),
    onOpenHtmlCard: vi.fn(),
    onOpenInspector: vi.fn(),
    onToggleLocale: vi.fn(),
    onSelectTheme: vi.fn(),
    ...overrides,
  };
}

describe("v0.3.1 Wave-A Lane 3 — Minimalist Desktop UI Chrome Declutter", () => {
  it("1. SidebarNav removes tools dock, rail status clutter, and redundant focus-search icon; keeps single Settings row + degraded-only dot + background approval badge", () => {
    const onOpenSettings = vi.fn();
    const { container, rerender } = render(
      <SidebarNav
        {...buildSidebarProps({
          onOpenSettings,
          backgroundPendingApprovals: { sess_beta: 2 },
        })}
      />
    );

    // Radical declutter checks
    expect(container.querySelector(".nx-sidebar-tools-dock")).toBeNull();
    expect(container.querySelector(".nx-sidebar-rail-status")).toBeNull();
    expect(
      container.querySelector('[data-automation-id="nx-sidebar-btn-focus-search"]')
    ).toBeNull();

    // Header has ONLY 3 icon controls: New Thread, Add Project, Collapse Sidebar
    const headerTools = container.querySelector(".nx-sidebar-topbar-tools") as HTMLElement;
    expect(within(headerTools).getAllByRole("button")).toHaveLength(3);
    expect(
      container.querySelector('[data-automation-id="nx-sidebar-btn-new-thread"]')
    ).not.toBeNull();
    expect(
      container.querySelector('[data-automation-id="nx-sidebar-btn-new-project"]')
    ).not.toBeNull();
    expect(
      container.querySelector('[data-automation-id="nx-sidebar-btn-collapse"]')
    ).not.toBeNull();

    // Footer has ONE clean row with Settings and ZERO daemon status clutter when online
    const footer = container.querySelector("footer.nx-sidebar-rail") as HTMLElement;
    expect(footer.querySelector(".nx-sidebar-footer-row")).not.toBeNull();
    expect(within(footer).getAllByRole("button")).toHaveLength(1);
    expect(footer.querySelector('[data-automation-id="nx-sidebar-daemon-status-dot"]')).toBeNull();

    fireEvent.click(footer.querySelector('[data-automation-id="nx-sidebar-btn-settings"]')!);
    expect(onOpenSettings).toHaveBeenCalledTimes(1);

    // Background pending approval badge on sess_beta
    const approvalBadge = container.querySelector(
      '[data-automation-id="nx-sidebar-approval-badge-sess-beta"]'
    );
    expect(approvalBadge).not.toBeNull();
    expect(approvalBadge?.textContent).toContain("2");

    // Degraded state: offline shows subtle red dot beside Settings
    rerender(<SidebarNav {...buildSidebarProps({ transportMode: "offline" })} />);
    expect(
      container.querySelector('[data-automation-id="nx-sidebar-daemon-status-dot"].is-offline')
    ).not.toBeNull();

    // Degraded state: reconnecting shows subtle amber dot beside Settings
    rerender(<SidebarNav {...buildSidebarProps({ daemonReconnecting: true })} />);
    expect(
      container.querySelector('[data-automation-id="nx-sidebar-daemon-status-dot"].is-reconnecting')
    ).not.toBeNull();
  });

  it("2. V031-LIVE-6: pressing Escape in SidebarNav search input clears query and restores full session list", () => {
    const { container } = render(<SidebarNav {...buildSidebarProps()} />);
    const searchInput = container.querySelector(
      '[data-automation-id="nx-sidebar-input-search"]'
    ) as HTMLInputElement;

    expect(screen.getByText("Alpha Refactor")).toBeInTheDocument();
    expect(screen.getByText("Beta Audit")).toBeInTheDocument();

    fireEvent.change(searchInput, { target: { value: "Alpha" } });
    expect(searchInput.value).toBe("Alpha");
    expect(screen.getByText("Alpha Refactor")).toBeInTheDocument();
    expect(screen.queryByText("Beta Audit")).toBeNull();

    fireEvent.keyDown(searchInput, { key: "Escape" });
    expect(searchInput.value).toBe("");
    expect(screen.getByText("Alpha Refactor")).toBeInTheDocument();
    expect(screen.getByText("Beta Audit")).toBeInTheDocument();
  });

  it("3. TopHeaderBar removes duplicate right-side Git capsule, absorbs changed-file count into Branch pill, hides Branch pill on non-Git dirs (V031-LIVE-7), and trims duplicated Inspector items from overflow", () => {
    const { container, rerender } = render(
      <TopHeaderBar
        {...buildTopBarProps({
          isGitRepo: true,
          branchLabel: "main",
          gitChangedCount: 3,
        })}
      />
    );

    // No duplicate right-side Git capsule
    expect(container.querySelector('[data-automation-id="nx-topbar-btn-git"]')).toBeNull();

    // Left Branch pill absorbs changed-file count
    const branchPill = container.querySelector(
      '[data-automation-id="nx-topbar-btn-branch-pill"]'
    ) as HTMLElement;
    expect(branchPill).not.toBeNull();
    expect(branchPill.textContent).toContain("main");
    expect(branchPill.textContent).toContain("3");

    // Overflow menu has ZERO of the 6 duplicated Inspector tab shortcuts
    const overflow = container.querySelector(".nx-topbar-more-popover") as HTMLElement;
    for (const id of [
      "nx-topbar-btn-inspector-subagents",
      "nx-topbar-btn-inspector-artifacts",
      "nx-topbar-btn-inspector-preview",
      "nx-topbar-btn-inspector-diff",
      "nx-topbar-btn-inspector-rwi",
      "nx-topbar-btn-inspector-trace",
    ]) {
      expect(overflow.querySelector(`[data-automation-id="${id}"]`)).toBeNull();
    }
    expect(overflow.querySelector('[data-automation-id="nx-topbar-btn-btw"]')).not.toBeNull();
    expect(
      overflow.querySelector('[data-automation-id="nx-topbar-btn-prompt-xray"]')
    ).not.toBeNull();

    // V031-LIVE-7: non-Git repo explicitly hides Branch pill even if branchLabel="main" & diffCount=1
    rerender(
      <TopHeaderBar
        {...buildTopBarProps({
          isGitRepo: false,
          branchLabel: "main",
          diffCount: 1,
        })}
      />
    );
    expect(container.querySelector('[data-automation-id="nx-topbar-btn-branch-pill"]')).toBeNull();

    // V031-LIVE-7: empty branch & zero changes also hides Branch pill when isGitRepo omitted
    rerender(
      <TopHeaderBar
        {...buildTopBarProps({
          isGitRepo: undefined,
          branchLabel: "",
          gitChangedCount: 0,
          diffCount: 0,
        })}
      />
    );
    expect(container.querySelector('[data-automation-id="nx-topbar-btn-branch-pill"]')).toBeNull();
  });

  it("4. SettingsModal exposes Language, Theme, Output Disclosure, 6 Extensions & Automation consoles, and Diagnostics/Doctor/About/Feedback with 0 native <select>", async () => {
    const onChangeOutputDisclosure = vi.fn();
    const onOpenMarketplace = vi.fn();
    const onOpenRag = vi.fn();
    const onOpenPrConsole = vi.fn();
    const onOpenIssueConsole = vi.fn();
    const onOpenUsage = vi.fn();
    const onOpenScheduledTasks = vi.fn();
    const onOpenAbout = vi.fn();
    const onOpenFeedback = vi.fn();
    const onRunDaemonDoctor = vi.fn(async () => "Doctor OK");

    const { container } = render(
      <SettingsModal
        {...buildSettingsProps({
          onChangeOutputDisclosure,
          onOpenMarketplace,
          onOpenRag,
          onOpenPrConsole,
          onOpenIssueConsole,
          onOpenUsage,
          onOpenScheduledTasks,
          onOpenAbout,
          onOpenFeedback,
          onRunDaemonDoctor,
        })}
      />
    );

    expect(container.querySelectorAll("select")).toHaveLength(0);

    // Appearance tab: Theme, Language, and Output Disclosure Default
    expect(container.querySelector('[data-automation-id="nx-settings-btn-theme-auto"]')).not.toBeNull();
    expect(container.querySelector('[data-automation-id="nx-settings-btn-locale-zh-cn"]')).not.toBeNull();
    expect(container.querySelector('[data-automation-id="nx-settings-btn-locale-en-us"]')).not.toBeNull();
    expect(container.querySelector('[data-automation-id="nx-settings-btn-disclosure-compact"]')).not.toBeNull();
    expect(container.querySelector('[data-automation-id="nx-settings-btn-disclosure-balanced"]')).not.toBeNull();
    expect(container.querySelector('[data-automation-id="nx-settings-btn-disclosure-verbose"]')).not.toBeNull();

    fireEvent.click(container.querySelector('[data-automation-id="nx-settings-btn-disclosure-compact"]')!);
    expect(onChangeOutputDisclosure).toHaveBeenCalledWith("compact");

    // Switch to Extensions, MCP & Diagnostics tab
    fireEvent.click(container.querySelector('[data-automation-id="nx-settings-tab-daemon_mcp"]')!);
    expect(container.querySelectorAll("select")).toHaveLength(0);

    // 6 secondary consoles launch in 1 click
    const launches: Array<[string, ReturnType<typeof vi.fn>]> = [
      ["nx-settings-launch-marketplace", onOpenMarketplace],
      ["nx-settings-launch-rag", onOpenRag],
      ["nx-settings-launch-prs", onOpenPrConsole],
      ["nx-settings-launch-issues", onOpenIssueConsole],
      ["nx-settings-launch-usage", onOpenUsage],
      ["nx-settings-launch-scheduled-tasks", onOpenScheduledTasks],
    ];
    for (const [axId, spy] of launches) {
      const btn = container.querySelector(`[data-automation-id="${axId}"]`);
      expect(btn).not.toBeNull();
      fireEvent.click(btn!);
      expect(spy).toHaveBeenCalledTimes(1);
    }

    // Diagnostics & About section: friendly status (no raw "Loopback"), Doctor, About, Feedback
    const diagSection = container.querySelector(
      '[data-automation-id="nx-settings-diagnostics-section"]'
    ) as HTMLElement;
    expect(diagSection).not.toBeNull();
    expect(diagSection.textContent).not.toMatch(/Loopback|本地回环/i);

    fireEvent.click(container.querySelector('[data-automation-id="nx-settings-btn-daemon-doctor"]')!);
    await waitFor(() => {
      expect(onRunDaemonDoctor).toHaveBeenCalledTimes(1);
      expect(diagSection.textContent).toContain("Doctor OK");
    });

    fireEvent.click(container.querySelector('[data-automation-id="nx-settings-diag-btn-about"]')!);
    expect(onOpenAbout).toHaveBeenCalledTimes(1);

    fireEvent.click(container.querySelector('[data-automation-id="nx-settings-diag-btn-feedback"]')!);
    expect(onOpenFeedback).toHaveBeenCalledTimes(1);
  });

  it("5. CommandPalette exposes all 6 secondary consoles, Language, Theme, About, Feedback, Prompt X-Ray, and HTML Card as searchable actions", () => {
    const callbacks = {
      onOpenMarketplace: vi.fn(),
      onOpenRag: vi.fn(),
      onOpenPrConsole: vi.fn(),
      onOpenIssueConsole: vi.fn(),
      onOpenUsage: vi.fn(),
      onOpenScheduledTasks: vi.fn(),
      onToggleLocale: vi.fn(),
      onSelectTheme: vi.fn(),
      onOpenAbout: vi.fn(),
      onOpenFeedback: vi.fn(),
      onOpenPromptXRay: vi.fn(),
      onOpenHtmlCard: vi.fn(),
    };

    const { container } = render(<CommandPalette {...buildPaletteProps(callbacks)} />);
    const input = container.querySelector(
      '[data-automation-id="nx-palette-input-search"]'
    ) as HTMLInputElement;

    const checks: Array<[string, string, ReturnType<typeof vi.fn>]> = [
      ["marketplace", "nx-palette-item-open-marketplace", callbacks.onOpenMarketplace],
      ["rag", "nx-palette-item-open-rag", callbacks.onOpenRag],
      ["pr", "nx-palette-item-open-pr-console", callbacks.onOpenPrConsole],
      ["issue", "nx-palette-item-open-issue-console", callbacks.onOpenIssueConsole],
      ["usage", "nx-palette-item-open-usage-leaderboard", callbacks.onOpenUsage],
      ["scheduled", "nx-palette-item-open-scheduled-tasks", callbacks.onOpenScheduledTasks],
      ["language", "nx-palette-item-toggle-locale", callbacks.onToggleLocale],
      ["dark", "nx-palette-item-theme-dark", callbacks.onSelectTheme],
      ["about", "nx-palette-item-open-about", callbacks.onOpenAbout],
      ["feedback", "nx-palette-item-open-feedback", callbacks.onOpenFeedback],
      ["xray", "nx-palette-item-open-prompt-xray", callbacks.onOpenPromptXRay],
      ["html", "nx-palette-item-open-html-card", callbacks.onOpenHtmlCard],
    ];

    for (const [searchTerm, axId, spy] of checks) {
      fireEvent.change(input, { target: { value: searchTerm } });
      const item = container.querySelector(`[data-automation-id="${axId}"]`);
      expect(item, `Expected palette item ${axId} for query "${searchTerm}"`).not.toBeNull();
      fireEvent.click(item!);
      expect(spy).toHaveBeenCalled();
    }
  });

  it("6. i18n removes raw Loopback jargon and workbench.css prunes dead sidebar classes & trims backdrop-filter", () => {
    expect(DICTIONARIES["zh-CN"].sidebar.connectedLoopback).not.toMatch(/回环|Loopback/i);
    expect(DICTIONARIES["en-US"].sidebar.connectedLoopback).not.toMatch(/Loopback/i);
    expect(DICTIONARIES["en-US"].settings.securityDevUnlockBtn).not.toMatch(/Loopback/i);

    const css = readFileSync(resolve(__dirname, "../styles/workbench.css"), "utf8");
    expect(css).toContain(".nx-sr-only");
    expect(css).toContain(".nx-sidebar-footer-row");
    expect(css).toContain(".nx-sidebar-approval-badge");
    expect(css).not.toContain(".nx-sidebar-tools-dock");
    expect(css).not.toContain(".nx-sidebar-rail-status");

    const bfCount = (css.match(/backdrop-filter\s*:/g) ?? []).length;
    expect(bfCount).toBeLessThan(50);
  });
});
