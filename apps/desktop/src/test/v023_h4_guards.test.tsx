import { createRef } from "react";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { ConversationCanvas, type ConversationCanvasProps } from "../components/ConversationCanvas";
import { SettingsModal } from "../components/SettingsModal";
import { DICTIONARIES, type Locale } from "../lib/i18n";
import { __resetPreviewFallbackForTests } from "../lib/tauriBridge";
import { createDefaultSceneWallpapers } from "../lib/wallpaperEngine";
import type { PermissionMode } from "../lib/wireProtocol";

function buildSettingsProps(
  overrides: Partial<React.ComponentProps<typeof SettingsModal>> = {},
  locale: Locale = "zh-CN"
): React.ComponentProps<typeof SettingsModal> {
  return {
    open: true,
    initialTab: "permissions",
    dict: DICTIONARIES[locale],
    locale,
    themePreference: "dark",
    themePreset: "tahoe-glass",
    uiFontFamily: "system",
    monoFontFamily: "sf-mono",
    fontSizePx: 14,
    density: "comfortable",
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
    defaultPermissionMode: "ask",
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
    onSaveMagpieBaseUrl: vi.fn().mockResolvedValue(undefined),
    onSaveResilience: vi.fn().mockResolvedValue(undefined),
    onSelectDefaultPermissionMode: vi.fn(),
    onUpsertPermissionRule: vi.fn().mockResolvedValue(undefined),
    onDeletePermissionRule: vi.fn().mockResolvedValue(undefined),
    onRollbackConfig: vi.fn().mockResolvedValue(undefined),
    onSealSecret: vi.fn().mockResolvedValue(undefined),
    onAuthenticateTouchId: vi.fn().mockResolvedValue(undefined),
    onToggleL2Policy: vi.fn().mockResolvedValue(undefined),
    performanceProfile: "balanced_flagship",
    gpuBudget: "balanced",
    wallpapers: createDefaultSceneWallpapers(),
    onChangeWallpaper: vi.fn(),
    onApplyPreset: vi.fn().mockResolvedValue(undefined),
    onChangeGpuBudget: vi.fn(),
    pendingRestartKeys: [],
    onRestartDaemon: vi.fn().mockResolvedValue(undefined),
    configCatalog: [],
    subagentGovernance: {
      max_depth: 3,
      max_concurrent_per_session: 6,
      max_total_per_session: 24,
    },
    onSaveSubagentGovernance: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
}

function buildPlanCanvasProps(
  overrides: Partial<ConversationCanvasProps> = {},
  locale: Locale = "zh-CN"
): ConversationCanvasProps {
  const now = Date.now();
  const samplePlan: NonNullable<ConversationCanvasProps["activePlan"]> = {
    plan_id: "plan_h4_01",
    session_id: "ses_h4_plan_test",
    title: "Refactor permission guardrails",
    markdown: "## Steps\n- Audit SettingsModal\n- Audit PlanCard",
    steps: [],
    target_execution_mode: "auto_edit",
    status: "awaiting_approval",
    created_at_ms: now,
    updated_at_ms: now,
  };

  return {
    dict: DICTIONARIES[locale],
    sessionId: "ses_h4_plan_test",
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
    activePlan: samplePlan,
    todoSteps: [],
    selectedModel: "auto/deepseek-v4-pro",
    permissionMode: "plan" as PermissionMode,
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

describe("Nexus v0.2.3 H4 Guards — Full Access Confirmation & CSS Integrity", () => {
  beforeEach(() => {
    window.localStorage?.clear?.();
    __resetPreviewFallbackForTests();
    vi.restoreAllMocks();
  });

  it("1. SettingsModal requires inline alertdialog confirmation before committing full_access and cancels cleanly", async () => {
    const onSelectDefaultPermissionMode = vi.fn();
    const { container, rerender } = render(
      <SettingsModal
        {...buildSettingsProps({ onSelectDefaultPermissionMode }, "zh-CN")}
      />
    );

    const fullAccessBtn = container.querySelector<HTMLButtonElement>(
      '[data-automation-id="nx-settings-btn-default-perm-full_access"]'
    );
    expect(fullAccessBtn).not.toBeNull();

    // First click must open inline alertdialog instead of committing immediately
    fireEvent.click(fullAccessBtn!);
    expect(onSelectDefaultPermissionMode).not.toHaveBeenCalled();

    const dialog = await screen.findByRole("alertdialog");
    expect(dialog).toBeInTheDocument();
    expect(dialog.textContent).toContain("完全访问");

    // Cancel closes dialog without committing
    const cancelBtn = container.querySelector<HTMLButtonElement>(
      '[data-automation-id="nx-settings-perm-confirm-cancel"]'
    );
    expect(cancelBtn).not.toBeNull();
    fireEvent.click(cancelBtn!);
    await waitFor(() => {
      expect(screen.queryByRole("alertdialog")).toBeNull();
    });
    expect(onSelectDefaultPermissionMode).not.toHaveBeenCalled();

    // Re-open in en-US and confirm explicitly
    rerender(
      <SettingsModal
        {...buildSettingsProps({ onSelectDefaultPermissionMode }, "en-US")}
      />
    );
    const fullAccessBtnEn = container.querySelector<HTMLButtonElement>(
      '[data-automation-id="nx-settings-btn-default-perm-full_access"]'
    );
    fireEvent.click(fullAccessBtnEn!);

    const dialogEn = await screen.findByRole("alertdialog");
    expect(dialogEn.textContent).toContain("Full Access");
    expect(onSelectDefaultPermissionMode).not.toHaveBeenCalled();

    const confirmBtn = container.querySelector<HTMLButtonElement>(
      '[data-automation-id="nx-settings-perm-confirm-full-access"]'
    );
    expect(confirmBtn).not.toBeNull();
    fireEvent.click(confirmBtn!);

    expect(onSelectDefaultPermissionMode).toHaveBeenCalledTimes(1);
    expect(onSelectDefaultPermissionMode).toHaveBeenCalledWith("full_access");
    await waitFor(() => {
      expect(screen.queryByRole("alertdialog")).toBeNull();
    });
  });

  it("2. Plan Card Approve & Full Auto requires inline alertdialog confirmation before escalating to full_access", async () => {
    const onApprovePlan = vi.fn().mockResolvedValue(undefined);
    const { container, rerender } = render(
      <ConversationCanvas
        {...buildPlanCanvasProps({ onApprovePlan, permissionMode: "plan" }, "zh-CN")}
      />
    );

    const fullAutoBtn = container.querySelector<HTMLButtonElement>(
      '[data-automation-id="nx-plan-btn-approve-fullauto"]'
    );
    expect(fullAutoBtn).not.toBeNull();

    // First click opens inline alertdialog and does NOT escalate yet
    fireEvent.click(fullAutoBtn!);
    expect(onApprovePlan).not.toHaveBeenCalled();

    const dialog = await screen.findByRole("alertdialog");
    expect(dialog).toBeInTheDocument();
    expect(dialog.textContent).toContain("完全访问");

    // Cancel dismisses cleanly
    const cancelBtn = container.querySelector<HTMLButtonElement>(
      '[data-automation-id="nx-plan-perm-confirm-cancel"]'
    );
    expect(cancelBtn).not.toBeNull();
    fireEvent.click(cancelBtn!);
    await waitFor(() => {
      expect(screen.queryByRole("alertdialog")).toBeNull();
    });
    expect(onApprovePlan).not.toHaveBeenCalled();

    // Switch to en-US, re-trigger and explicitly confirm
    rerender(
      <ConversationCanvas
        {...buildPlanCanvasProps({ onApprovePlan, permissionMode: "ask" }, "en-US")}
      />
    );
    const fullAutoBtnEn = container.querySelector<HTMLButtonElement>(
      '[data-automation-id="nx-plan-btn-approve-fullauto"]'
    );
    fireEvent.click(fullAutoBtnEn!);

    const dialogEn = await screen.findByRole("alertdialog");
    expect(dialogEn.textContent).toContain("Full Access");
    expect(onApprovePlan).not.toHaveBeenCalled();

    const confirmBtn = container.querySelector<HTMLButtonElement>(
      '[data-automation-id="nx-plan-perm-confirm-full-access"]'
    );
    expect(confirmBtn).not.toBeNull();
    fireEvent.click(confirmBtn!);

    expect(onApprovePlan).toHaveBeenCalledTimes(1);
    expect(onApprovePlan).toHaveBeenCalledWith("plan_h4_01", "full_access");
    await waitFor(() => {
      expect(screen.queryByRole("alertdialog")).toBeNull();
    });
  });

  it("3. workbench.css has no stale trailing .nx-perm-pill padding override and styles all ConversationCanvas .nx-* classes", () => {
    const cssPath = resolve(process.cwd(), "src/styles/workbench.css");
    const tsxPath = resolve(process.cwd(), "src/components/ConversationCanvas.tsx");
    const css = readFileSync(cssPath, "utf8");
    const tsx = readFileSync(tsxPath, "utf8");

    // Extract every standalone `.nx-perm-pill { ... }` rule block
    const permPillBlocks = [...css.matchAll(/(?:^|\n)\.nx-perm-pill\s*\{([^}]*)\}/g)].map(
      (m) => m[1]
    );
    expect(permPillBlocks.length).toBe(1);
    expect(permPillBlocks[0]).toContain("width: 26px;");
    expect(permPillBlocks[0]).toContain("height: 26px;");
    expect(permPillBlocks[0]).toContain("padding: 0;");
    expect(permPillBlocks[0]).not.toContain("padding: 0 10px");

    // Static TSX <-> CSS class audit for ConversationCanvas.tsx
    const cssClasses = new Set(
      [...css.matchAll(/\.(nx-[a-zA-Z0-9_-]+)/g)].map((m) => m[1])
    );
    const tsxClasses = new Set<string>();
    for (const m of tsx.matchAll(/className=\{?["'`]([^"'`}]+)["'`]\}?/g)) {
      for (const c of m[1].matchAll(/\bnx-[a-zA-Z0-9_-]+/g)) {
        tsxClasses.add(c[0]);
      }
    }
    for (const m of tsx.matchAll(/className=\{([^}]+)\}/g)) {
      for (const c of m[1].matchAll(/\bnx-[a-zA-Z0-9_-]+/g)) {
        tsxClasses.add(c[0]);
      }
    }

    const unstyled = [...tsxClasses].filter((cls) => !cssClasses.has(cls)).sort();
    expect(unstyled).toEqual([]);
  });
});
