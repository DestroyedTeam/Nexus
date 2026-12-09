import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, fireEvent, waitFor } from "@testing-library/react";
import { SettingsModal } from "../components/SettingsModal";
import { DICTIONARIES, type Locale } from "../lib/i18n";
import { __resetPreviewFallbackForTests, nexusBridge } from "../lib/tauriBridge";
import { createDefaultSceneWallpapers } from "../lib/wallpaperEngine";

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

describe("MM-P0-5: Global shortcut opt-in (default OFF, zero cold-launch TCC)", () => {
  beforeEach(() => {
    __resetPreviewFallbackForTests();
  });

  it("1. defaults to OFF on cold boot and toggles cleanly ON -> OFF in SettingsModal", async () => {
    expect(await nexusBridge.getGlobalShortcutEnabled()).toBe(false);

    const { container } = render(<SettingsModal {...buildSettingsProps({}, "en-US")} />);
    expect(container.querySelectorAll("select")).toHaveLength(0);

    const toggle = container.querySelector(
      '[data-automation-id="nx-settings-switch-global-shortcut"]'
    ) as HTMLButtonElement | null;
    expect(toggle).not.toBeNull();
    expect(toggle?.getAttribute("role")).toBe("switch");
    expect(toggle?.getAttribute("aria-checked")).toBe("false");
    expect(container.textContent).toContain("Input Monitoring");
    expect(container.textContent).toContain("OFF by default");

    fireEvent.click(toggle!);
    await waitFor(() => {
      expect(toggle?.getAttribute("aria-checked")).toBe("true");
    });
    expect(await nexusBridge.getGlobalShortcutEnabled()).toBe(true);

    fireEvent.click(toggle!);
    await waitFor(() => {
      expect(toggle?.getAttribute("aria-checked")).toBe("false");
    });
    expect(await nexusBridge.getGlobalShortcutEnabled()).toBe(false);
  });

  it("2. renders clear Chinese explanation of macOS Input Monitoring opt-in", async () => {
    const { container } = render(<SettingsModal {...buildSettingsProps({}, "zh-CN")} />);
    expect(container.textContent).toContain("输入监控");
    expect(container.textContent).toContain("默认关闭");
    const toggle = container.querySelector(
      '[data-automation-id="nx-settings-switch-global-shortcut"]'
    ) as HTMLButtonElement | null;
    expect(toggle?.getAttribute("aria-checked")).toBe("false");
  });
});
