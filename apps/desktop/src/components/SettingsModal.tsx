import React, { useEffect, useState } from "react";
import {
  AppWindow,
  Cpu,
  Fingerprint,
  History,
  Lock,
  Monitor,
  Moon,
  Palette,
  Plug,
  Plus,
  RotateCcw,
  Shield,
  ShieldCheck,
  Sparkles,
  Sun,
  Trash2,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import {
  MODEL_OPTIONS,
  MODEL_ROLE_SLOTS,
  VAULT_CREDENTIAL_SLOTS,
  type Dictionary,
  type Locale,
} from "../lib/i18n";
import {
  THEME_PRESETS,
  type MonoFontFamily,
  type ThemePreference,
  type ThemePreset,
  type UiDensity,
  type UiFontFamily,
  useAppearance,
} from "../lib/useAppearance";
import { nexusBridge } from "../lib/tauriBridge";
import type {
  BiometricCapabilityInfo,
  ConfigFieldMeta,
  ConfigRevisionSummary,
  L2SecurityPolicyState,
  ModelRole,
  PermissionDecision,
  PermissionMode,
  ProviderHealthEntry,
  SecretSidecarSummary,
  ToolPermissionRule,
  TouchIdUnlockReceipt,
} from "../lib/wireProtocol";
import { EntityMonogramTile, resolveEntityMonogram } from "./EntityMonogramTile";
import { GlassSelect } from "./GlassSelect";

export type SettingsTab = "appearance" | "models" | "permissions" | "history";

export interface SettingsModalProps {
  open: boolean;
  dict: Dictionary;
  locale: Locale;
  themePreference: ThemePreference;
  themePreset: ThemePreset;
  uiFontFamily: UiFontFamily;
  monoFontFamily: MonoFontFamily;
  fontSizePx: number;
  density: UiDensity;
  modelRoles: Record<ModelRole, string>;
  magpieBaseUrl: string;
  fallbackChain: string;
  maxRetries: number;
  circuitBreakerThreshold: number;
  defaultPermissionMode: PermissionMode;
  permissionRules: ToolPermissionRule[];
  providerHealth: ProviderHealthEntry[];
  biometrics: BiometricCapabilityInfo;
  unlockReceipt: TouchIdUnlockReceipt | null;
  policyState: L2SecurityPolicyState;
  sidecars: SecretSidecarSummary[];
  configHistory: ConfigRevisionSummary[];
  currentConfigRev: number;
  onClose: () => void;
  onSelectTheme: (mode: ThemePreference) => void;
  onSelectThemePreset: (preset: ThemePreset) => void;
  onSelectUiFont: (font: UiFontFamily) => void;
  onSelectMonoFont: (font: MonoFontFamily) => void;
  onSelectLocale: (locale: Locale) => void;
  onChangeFontSize: (size: number) => void;
  onSelectDensity: (density: UiDensity) => void;
  onSelectRoleModel: (role: ModelRole, modelId: string) => void;
  onSaveMagpieBaseUrl: (url: string) => Promise<void>;
  onSaveResilience: (fallback: string, retries: number, threshold: number) => Promise<void>;
  onSelectDefaultPermissionMode: (mode: PermissionMode) => void;
  onUpsertPermissionRule: (rule: ToolPermissionRule) => Promise<void>;
  onDeletePermissionRule: (ruleId: string) => Promise<void>;
  onRollbackConfig: (targetRev: number) => Promise<void>;
  onSealSecret: (credId: string, providerScope: string, secretValue: string) => Promise<void>;
  onAuthenticateTouchId: (preferDevFallback: boolean) => Promise<void>;
  onToggleL2Policy: (field: string, enabled: boolean) => Promise<void>;
}

const FONT_SIZES = [12, 13, 14, 15, 16, 18, 20];
const UI_FONTS: ReadonlyArray<{ id: UiFontFamily; label: string }> = [
  { id: "system", label: "System SF Pro" },
  { id: "inter", label: "Inter" },
  { id: "geist", label: "Geist" },
  { id: "pingfang", label: "PingFang SC" },
];
const MONO_FONTS: ReadonlyArray<{ id: MonoFontFamily; label: string }> = [
  { id: "sf-mono", label: "SF Mono" },
  { id: "jetbrains-mono", label: "JetBrains Mono" },
  { id: "fira-code", label: "Fira Code" },
  { id: "menlo", label: "Menlo" },
];
const PERMISSION_MODES: ReadonlyArray<PermissionMode> = [
  "plan",
  "ask",
  "auto_edit",
  "full_access",
];
const DECISIONS: ReadonlyArray<PermissionDecision> = ["allow", "ask", "deny"];

export const SettingsModal: React.FC<SettingsModalProps> = ({
  open,
  dict,
  locale,
  themePreference,
  themePreset,
  uiFontFamily,
  monoFontFamily,
  fontSizePx,
  density,
  modelRoles,
  magpieBaseUrl,
  fallbackChain,
  maxRetries,
  circuitBreakerThreshold,
  defaultPermissionMode,
  permissionRules,
  providerHealth,
  biometrics,
  unlockReceipt,
  policyState,
  sidecars,
  configHistory,
  currentConfigRev,
  onClose,
  onSelectTheme,
  onSelectThemePreset,
  onSelectUiFont,
  onSelectMonoFont,
  onSelectLocale,
  onChangeFontSize,
  onSelectDensity,
  onSelectRoleModel,
  onSaveMagpieBaseUrl,
  onSaveResilience,
  onSelectDefaultPermissionMode,
  onUpsertPermissionRule,
  onDeletePermissionRule,
  onRollbackConfig,
  onSealSecret,
  onAuthenticateTouchId,
  onToggleL2Policy,
}) => {
  const [activeTab, setActiveTab] = useState<SettingsTab>("appearance");
  const [secretDrafts, setSecretDrafts] = useState<Record<string, string>>({});
  const [sealingCred, setSealingCred] = useState<string | null>(null);
  const [vaultNotice, setVaultNotice] = useState<string | null>(null);

  const [magpieUrlDraft, setMagpieUrlDraft] = useState(magpieBaseUrl);
  const [fallbackDraft, setFallbackDraft] = useState(fallbackChain);
  const [retriesDraft, setRetriesDraft] = useState(maxRetries);
  const [breakerDraft, setBreakerDraft] = useState(circuitBreakerThreshold);

  const [newRuleTool, setNewRuleTool] = useState("");
  const [newRuleArg, setNewRuleArg] = useState("");
  const [newRuleDecision, setNewRuleDecision] = useState<PermissionDecision>("allow");
  const [newRuleNote, setNewRuleNote] = useState("");

  const [explainKey, setExplainKey] = useState("ui.theme_preset");
  const [explainedMeta, setExplainedMeta] = useState<ConfigFieldMeta | null>(null);
  const appearance = useAppearance();

  useEffect(() => {
    setMagpieUrlDraft(magpieBaseUrl);
  }, [magpieBaseUrl]);

  useEffect(() => {
    setFallbackDraft(fallbackChain);
    setRetriesDraft(maxRetries);
    setBreakerDraft(circuitBreakerThreshold);
  }, [fallbackChain, maxRetries, circuitBreakerThreshold]);

  useEffect(() => {
    if (!open) return;
    void nexusBridge.explainConfig("ui.theme_preset").then((resp) => {
      if (resp.kind === "config_explained") {
        setExplainedMeta(resp.meta);
      }
    });
  }, [open]);

  if (!open) return null;

  const handleSeal = async (credId: string, providerLabel: string) => {
    const raw = (secretDrafts[credId] ?? "").trim();
    if (raw.length < 6) {
      setVaultNotice(dict.settings.modelsSecretTooShort);
      return;
    }
    setSealingCred(credId);
    setVaultNotice(null);
    try {
      await onSealSecret(credId, providerLabel, raw);
      setSecretDrafts((prev) => ({ ...prev, [credId]: "" }));
      setVaultNotice(dict.settings.modelsSealSuccess(credId));
    } catch (err) {
      setVaultNotice(String(err));
    } finally {
      setSealingCred(null);
    }
  };

  const handleAddRule = async (e: React.FormEvent) => {
    e.preventDefault();
    const tool = newRuleTool.trim();
    if (!tool) return;
    const rule: ToolPermissionRule = {
      rule_id: `prm_${Math.random().toString(36).slice(2, 10).toUpperCase()}`,
      tool_pattern: tool,
      argument_pattern: newRuleArg.trim() || null,
      decision: newRuleDecision,
      scope: "global",
      note: newRuleNote.trim(),
      created_at_ms: Date.now(),
    };
    await onUpsertPermissionRule(rule);
    setNewRuleTool("");
    setNewRuleArg("");
    setNewRuleNote("");
  };

  const handleExplainSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = explainKey.trim();
    if (!trimmed) return;
    const resp = await nexusBridge.explainConfig(trimmed);
    if (resp.kind === "config_explained") {
      setExplainedMeta(resp.meta);
    }
  };

  const navItems: ReadonlyArray<{ id: SettingsTab; label: string; icon: React.ReactNode }> = [
    {
      id: "appearance",
      label: dict.settings.tabAppearance,
      icon: <Palette size={15} strokeWidth={1.75} aria-hidden="true" />,
    },
    {
      id: "models",
      label: dict.settings.tabModels,
      icon: <Cpu size={15} strokeWidth={1.75} aria-hidden="true" />,
    },
    {
      id: "permissions",
      label: dict.settings.tabPermissions,
      icon: <Shield size={15} strokeWidth={1.75} aria-hidden="true" />,
    },
    {
      id: "history",
      label: dict.settings.tabHistory,
      icon: <History size={15} strokeWidth={1.75} aria-hidden="true" />,
    },
  ];

  const isUnlocked = Boolean(unlockReceipt?.unlocked);

  const policyRows: ReadonlyArray<{
    key: keyof Dictionary["settings"]["securityPolicyLabels"];
    checked: boolean;
  }> = [
    { key: "seatbelt_strict_enforced", checked: policyState.seatbeltStrictEnforced },
    { key: "audit_token_lineage_enforced", checked: policyState.auditTokenLineageEnforced },
    { key: "offline_local_only_lock", checked: policyState.offlineLocalOnlyLock },
    { key: "deny_unverified_mcp_exec", checked: policyState.denyUnverifiedMcpExec },
    { key: "keychain_anti_rollback_guard", checked: policyState.keychainAntiRollbackGuard },
  ];

  return (
    <div
      className="nx-modal-scrim"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <dialog
        open
        role="dialog"
        aria-modal="true"
        className="nx-settings-modal"
        {...axProps("nx-settings-dialog-main", dict.settings.dialogAria)}
      >
        <aside className="nx-settings-rail">
          <div className="nx-settings-rail-title">{dict.settings.title}</div>
          <div
            role="tablist"
            aria-orientation="vertical"
            className="nx-settings-tablist"
            {...axProps("nx-settings-tablist-nav", dict.settings.tablistAria)}
          >
            {navItems.map((item) => {
              const selected = activeTab === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  role="tab"
                  aria-selected={selected}
                  className={`nx-settings-tab-btn ${selected ? "is-selected" : ""}`}
                  onClick={() => setActiveTab(item.id)}
                  {...axProps(`nx-settings-tab-${item.id}`, item.label)}
                >
                  {item.icon}
                  <span>{item.label}</span>
                </button>
              );
            })}
          </div>
        </aside>

        <section className="nx-settings-content">
          <header className="nx-settings-header">
            <h2 className="nx-settings-pane-title">
              {navItems.find((n) => n.id === activeTab)?.label}
            </h2>
            <button
              type="button"
              className="nx-icon-btn"
              onClick={onClose}
              {...axProps("nx-settings-btn-close", dict.settings.closeAria)}
            >
              <X size={16} strokeWidth={1.75} aria-hidden="true" />
            </button>
          </header>

          <div className="nx-settings-scroll">
            {/* TAB 1: Appearance & Fonts */}
            {activeTab === "appearance" && (
              <div className="nx-settings-stack">
                  <section className="nx-settings-group nx-ui-personalization">
                    <h3 className="nx-settings-h3">
                      {locale === "en-US" ? "Surface Material & Interaction" : "界面材质与交互"}
                    </h3>
                    <div className="nx-ui-personalization-grid">
                      <label className="nx-field-stack">
                        <span className="nx-field-label">
                          {locale === "en-US" ? "Surface Material" : "界面材质"}
                        </span>
                        <GlassSelect
                          className="nx-uios-select"
                          aria-label={locale === "en-US" ? "Surface Material" : "界面材质"}
                          value={appearance.uiMaterial}
                          options={[
                            {
                              value: "liquid-glass",
                              label: locale === "en-US" ? "Liquid Glass" : "液态玻璃",
                            },
                            {
                              value: "neural-console",
                              label: locale === "en-US" ? "Neural Console" : "神经控制台",
                            },
                          ]}
                          onChange={(next) =>
                            appearance.setUiMaterial(next as typeof appearance.uiMaterial)
                          }
                        />
                      </label>
                      <label className="nx-field-stack">
                        <span className="nx-field-label">
                          {locale === "en-US" ? "Focus Ring" : "聚焦样式"}
                        </span>
                        <GlassSelect
                          className="nx-uios-select"
                          aria-label={locale === "en-US" ? "Focus Ring" : "聚焦样式"}
                          value={appearance.focusStyle}
                          options={[
                            { value: "soft", label: locale === "en-US" ? "Soft" : "柔和" },
                            { value: "minimal", label: locale === "en-US" ? "Minimal" : "极简" },
                            {
                              value: "a11y",
                              label: locale === "en-US" ? "High Contrast A11y" : "高对比无障碍",
                            },
                          ]}
                          onChange={(next) =>
                            appearance.setFocusStyle(next as typeof appearance.focusStyle)
                          }
                        />
                      </label>
                      <label className="nx-field-stack">
                        <span className="nx-field-label">
                          {locale === "en-US" ? "Composer Density" : "输入框密度"}
                        </span>
                        <GlassSelect
                          className="nx-uios-select"
                          aria-label={locale === "en-US" ? "Composer Density" : "输入框密度"}
                          value={appearance.composerDensity}
                          options={[
                            {
                              value: "compact",
                              label: locale === "en-US" ? "Compact · 2 rows" : "紧凑 · 2 行",
                            },
                            {
                              value: "comfortable",
                              label: locale === "en-US" ? "Comfortable · 3 rows" : "舒适 · 3 行",
                            },
                            {
                              value: "spacious",
                              label: locale === "en-US" ? "Spacious · 4 rows" : "宽松 · 4 行",
                            },
                          ]}
                          onChange={(next) =>
                            appearance.setComposerDensity(next as typeof appearance.composerDensity)
                          }
                        />
                      </label>
                    </div>
                    <label className="nx-ui-reduce-motion">
                      <input
                        type="checkbox"
                        className="nx-uios-checkbox"
                        checked={appearance.reduceMotion}
                        onChange={(event) => appearance.setReduceMotion(event.target.checked)}
                      />
                      <span>{locale === "en-US" ? "Reduce interface motion" : "减少界面动效"}</span>
                    </label>

                    <div
                      className="nx-info-card nx-tool-icon-auto-status"
                      role="status"
                      aria-label={
                        locale === "en-US"
                          ? "Automatic Tool Icon Resolution"
                          : "自动工具图标解析"
                      }
                    >
                      <div className="nx-schema-result-head">
                        <span className="nx-info-card-title">
                          {locale === "en-US"
                            ? "Automatic Tool Icon Resolution"
                            : "自动工具图标解析"}
                        </span>
                        <span className="nx-rwi-pill is-ok">
                          {locale === "en-US" ? "Auto · Zero Config" : "自动溯源 · 免配置"}
                        </span>
                      </div>
                      <p className="nx-info-card-body">
                        {locale === "en-US"
                          ? "Tool icons are resolved automatically at runtime from MCP service manifests, Skill metadata assets, and live RWI macOS target applications—no manual icon setup required."
                          : "工具图标由系统自动溯源解析，无需手动配置：自动识别 MCP 服务图标、Skills 元数据图标，并在 RWI Computer Use 操控桌面时实时映射目标 macOS 应用图标。"}
                      </p>
                      <div className="nx-segment-row" aria-hidden="true">
                        <span className="nx-rwi-pill is-muted">
                          <Plug size={12} strokeWidth={1.75} />
                          <span>{locale === "en-US" ? "MCP Services" : "MCP 服务"}</span>
                        </span>
                        <span className="nx-rwi-pill is-muted">
                          <Sparkles size={12} strokeWidth={1.75} />
                          <span>{locale === "en-US" ? "Skills Metadata" : "Skills 元数据"}</span>
                        </span>
                        <span className="nx-rwi-pill is-muted">
                          <AppWindow size={12} strokeWidth={1.75} />
                          <span>
                            {locale === "en-US" ? "RWI Live App Icons" : "RWI 实时动态应用图标"}
                          </span>
                        </span>
                      </div>
                    </div>
                  </section>
                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.appearancePresetHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.appearancePresetSub}</p>
                  <div className="nx-preset-grid">
                    {THEME_PRESETS.map((preset) => {
                      const active = themePreset === preset.id;
                      const label = locale === "en-US" ? preset.nameEn : preset.nameZh;
                      const desc = locale === "en-US" ? preset.descEn : preset.descZh;
                      return (
                        <button
                          key={preset.id}
                          type="button"
                          aria-pressed={active}
                          className={`nx-preset-card ${active ? "is-selected" : ""}`}
                          onClick={() => onSelectThemePreset(preset.id)}
                          {...axProps(`nx-settings-btn-preset-${preset.id}`, label)}
                        >
                          <div className="nx-preset-swatches" aria-hidden="true">
                            {preset.swatches.map((hex, i) => (
                              <span
                                key={i}
                                className="nx-preset-swatch"
                                style={{ backgroundColor: hex }}
                              />
                            ))}
                          </div>
                          <span className="nx-preset-title">{label}</span>
                          <span className="nx-preset-desc">{desc}</span>
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.appearanceModeHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.appearanceModeSub}</p>
                  <div className="nx-appearance-cards">
                    {(["auto", "dark", "light"] as const).map((mode) => {
                      const active = themePreference === mode;
                      const label = dict.appearance[mode];
                      const desc =
                        mode === "auto"
                          ? dict.appearance.autoDesc
                          : mode === "dark"
                            ? dict.appearance.darkDesc
                            : dict.appearance.lightDesc;
                      const aria =
                        mode === "auto"
                          ? dict.appearance.autoAria
                          : mode === "dark"
                            ? dict.appearance.darkAria
                            : dict.appearance.lightAria;
                      return (
                        <button
                          key={mode}
                          type="button"
                          aria-pressed={active}
                          className={`nx-appearance-card ${active ? "is-selected" : ""}`}
                          onClick={() => onSelectTheme(mode)}
                          {...axProps(`nx-settings-btn-theme-${mode}`, aria)}
                        >
                          <span className="nx-appearance-card-icon" aria-hidden="true">
                            {mode === "auto" && <Monitor size={16} strokeWidth={1.75} />}
                            {mode === "dark" && <Moon size={16} strokeWidth={1.75} />}
                            {mode === "light" && <Sun size={16} strokeWidth={1.75} />}
                          </span>
                          <span className="nx-appearance-card-title">{label}</span>
                          <span className="nx-appearance-card-desc">{desc}</span>
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="nx-settings-two-col">
                  <div className="nx-settings-group">
                    <h3 className="nx-settings-h3">{dict.settings.appearanceLanguageHeading}</h3>
                    <div className="nx-segment-row">
                      {(["zh-CN", "en-US"] as const).map((loc) => (
                        <button
                          key={loc}
                          type="button"
                          aria-pressed={locale === loc}
                          className={`nx-segment-choice ${locale === loc ? "is-selected" : ""}`}
                          onClick={() => onSelectLocale(loc)}
                          {...axProps(
                            `nx-settings-btn-locale-${loc.toLowerCase()}`,
                            loc === "zh-CN" ? dict.language.zhCN : dict.language.enUS
                          )}
                        >
                          {loc === "zh-CN" ? dict.language.zhCN : dict.language.enUS}
                        </button>
                      ))}
                    </div>
                  </div>

                  <div className="nx-settings-group">
                    <h3 className="nx-settings-h3">{dict.settings.appearanceDensityHeading}</h3>
                    <div className="nx-segment-row">
                      {(["comfortable", "compact"] as const).map((d) => (
                        <button
                          key={d}
                          type="button"
                          aria-pressed={density === d}
                          className={`nx-segment-choice ${density === d ? "is-selected" : ""}`}
                          onClick={() => onSelectDensity(d)}
                          {...axProps(
                            `nx-settings-btn-density-${d}`,
                            d === "comfortable"
                              ? dict.settings.densityComfortable
                              : dict.settings.densityCompact
                          )}
                        >
                          {d === "comfortable"
                            ? dict.settings.densityComfortable
                            : dict.settings.densityCompact}
                        </button>
                      ))}
                    </div>
                  </div>
                </div>

                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.appearanceUiFontHeading}</h3>
                  <div className="nx-segment-row">
                    {UI_FONTS.map((f) => (
                      <button
                        key={f.id}
                        type="button"
                        aria-pressed={uiFontFamily === f.id}
                        className={`nx-segment-choice ${uiFontFamily === f.id ? "is-selected" : ""}`}
                        onClick={() => onSelectUiFont(f.id)}
                        {...axProps(`nx-settings-btn-uifont-${f.id}`, f.label)}
                      >
                        {f.label}
                      </button>
                    ))}
                  </div>
                </div>

                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.appearanceMonoFontHeading}</h3>
                  <div className="nx-segment-row">
                    {MONO_FONTS.map((f) => (
                      <button
                        key={f.id}
                        type="button"
                        aria-pressed={monoFontFamily === f.id}
                        className={`nx-segment-choice ${monoFontFamily === f.id ? "is-selected" : ""}`}
                        onClick={() => onSelectMonoFont(f.id)}
                        {...axProps(`nx-settings-btn-monofont-${f.id}`, f.label)}
                      >
                        {f.label}
                      </button>
                    ))}
                  </div>
                </div>

                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.appearanceFontSizeHeading}</h3>
                  <div className="nx-segment-row">
                    {FONT_SIZES.map((sz) => (
                      <button
                        key={sz}
                        type="button"
                        aria-pressed={fontSizePx === sz}
                        className={`nx-segment-choice ${fontSizePx === sz ? "is-selected" : ""}`}
                        onClick={() => onChangeFontSize(sz)}
                        {...axProps(`nx-settings-btn-font-${sz}`, `${sz}px`)}
                      >
                        {sz}px
                      </button>
                    ))}
                  </div>
                </div>
              </div>
            )}

            {/* TAB 2: Models & Resilience */}
            {activeTab === "models" && (
              <div className="nx-settings-stack">
                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.modelsMagpieUrlHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.modelsMagpieUrlSub}</p>
                  <form
                    className="nx-schema-form"
                    onSubmit={(e) => {
                      e.preventDefault();
                      void onSaveMagpieBaseUrl(magpieUrlDraft.trim());
                    }}
                  >
                    <input
                      type="url"
                      value={magpieUrlDraft}
                      placeholder="http://127.0.0.1:8787/v1"
                      className="nx-text-input"
                      onChange={(e) => setMagpieUrlDraft(e.target.value)}
                      {...axProps("nx-settings-input-magpie-url", dict.settings.modelsMagpieUrlHeading)}
                    />
                    <button type="submit" className="nx-secondary-btn">
                      {dict.settings.modelsSaveUrlBtn}
                    </button>
                  </form>
                </div>

                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.modelsRolesHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.modelsRolesSub}</p>
                  <div className="nx-role-pool-list">
                    {MODEL_ROLE_SLOTS.map((slot) => (
                      <div key={slot.role} className="nx-role-pool-row">
                        <label htmlFor={`nx-role-${slot.role}`} className="nx-role-pool-label">
                          <span>{locale === "en-US" ? slot.labelEn : slot.labelZh}</span>
                          <code className="nx-vault-card-key">{slot.configKey}</code>
                        </label>
                        <GlassSelect
                          id={`nx-role-${slot.role}`}
                          aria-label={locale === "en-US" ? slot.labelEn : slot.labelZh}
                          value={modelRoles[slot.role]}
                          options={MODEL_OPTIONS.map((opt) => ({
                            value: opt.id,
                            label: opt.label,
                          }))}
                          onChange={(next) => onSelectRoleModel(slot.role, next)}
                          className="nx-compact-select nx-uios-select"
                          size="sm"
                        />
                      </div>
                    ))}
                  </div>
                </div>

                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.modelsResilienceHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.modelsResilienceSub}</p>
                  <div className="nx-resilience-grid">
                    <label className="nx-field-stack">
                      <span className="nx-field-label">{dict.settings.modelsFallbackLabel}</span>
                      <input
                        type="text"
                        value={fallbackDraft}
                        className="nx-text-input"
                        onChange={(e) => setFallbackDraft(e.target.value)}
                      />
                    </label>
                    <div className="nx-settings-two-col">
                      <label className="nx-field-stack">
                        <span className="nx-field-label">{dict.settings.modelsRetriesLabel}</span>
                        <input
                          type="number"
                          min={0}
                          max={8}
                          value={retriesDraft}
                          className="nx-text-input"
                          onChange={(e) => setRetriesDraft(Number(e.target.value))}
                        />
                      </label>
                      <label className="nx-field-stack">
                        <span className="nx-field-label">{dict.settings.modelsBreakerLabel}</span>
                        <input
                          type="number"
                          min={1}
                          max={10}
                          value={breakerDraft}
                          className="nx-text-input"
                          onChange={(e) => setBreakerDraft(Number(e.target.value))}
                        />
                      </label>
                    </div>
                    <div>
                      <button
                        type="button"
                        className="nx-secondary-btn"
                        onClick={() =>
                          void onSaveResilience(fallbackDraft, retriesDraft, breakerDraft)
                        }
                      >
                        {dict.settings.modelsSaveUrlBtn}
                      </button>
                    </div>
                  </div>
                </div>

                {providerHealth.length > 0 && (
                  <div className="nx-settings-group">
                    <h3 className="nx-settings-h3">{dict.settings.modelsHealthHeading}</h3>
                    <div className="nx-health-table-wrap">
                      <table className="nx-health-table">
                        <thead>
                          <tr>
                            <th>{dict.inspector.traceColModel}</th>
                            <th>{dict.inspector.traceColStatus}</th>
                            <th>{dict.inspector.traceColTokens}</th>
                          </tr>
                        </thead>
                        <tbody>
                          {providerHealth.map((h) => (
                            <tr key={`${h.provider_id}-${h.role}`}>
                              <td>
                                <span className="nx-rwi-mono">{h.model_id}</span>
                              </td>
                              <td>
                                <span
                                  className={`nx-rwi-pill ${
                                    h.in_cooldown ? "is-warn" : h.healthy ? "is-ok" : "is-danger"
                                  }`}
                                >
                                  {h.in_cooldown
                                    ? dict.inspector.traceCooldown
                                    : h.healthy
                                      ? dict.inspector.traceHealthy
                                      : dict.inspector.traceDegraded}
                                </span>
                              </td>
                              <td className="nx-rwi-mono">
                                {h.total_input_tokens}/{h.total_output_tokens}
                              </td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>
                  </div>
                )}

                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.modelsVaultHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.modelsVaultSub}</p>
                  {vaultNotice && <div className="nx-inline-notice">{vaultNotice}</div>}

                  <div className="nx-vault-list">
                    {VAULT_CREDENTIAL_SLOTS.map((slot) => {
                      const sidecar = sidecars.find((sc) => sc.cred_id === slot.credId);
                      const monogram = resolveEntityMonogram(slot.providerLabel);
                      const slug = slot.credId.replace(/\./g, "-");
                      const isSealing = sealingCred === slot.credId;

                      return (
                        <div key={slot.credId} className="nx-vault-card">
                          <div className="nx-vault-card-top">
                            <div className="nx-vault-card-ident">
                              <EntityMonogramTile code={monogram.code} tone={monogram.tone} />
                              <div>
                                <div className="nx-vault-card-title">{slot.providerLabel}</div>
                                <div className="nx-vault-card-key">{slot.credId}</div>
                              </div>
                            </div>
                            <span className={`nx-rwi-pill ${sidecar ? "is-ok" : "is-muted"}`}>
                              {sidecar
                                ? `${dict.settings.modelsConfigured}${
                                    sidecar.fingerprint_prefix
                                      ? ` · ${dict.settings.modelsFingerprint} ${sidecar.fingerprint_prefix}`
                                      : ""
                                  }`
                                : dict.settings.modelsNotConfigured}
                            </span>
                          </div>

                          <div className="nx-vault-input-row">
                            <input
                              type="password"
                              autoComplete="off"
                              value={secretDrafts[slot.credId] ?? ""}
                              placeholder={dict.settings.modelsInputPlaceholder}
                              className="nx-text-input"
                              onChange={(e) =>
                                setSecretDrafts((prev) => ({
                                  ...prev,
                                  [slot.credId]: e.target.value,
                                }))
                              }
                              {...axProps(
                                `nx-vault-input-${slug}`,
                                `${slot.providerLabel} ${slot.envKey}`
                              )}
                            />
                            <button
                              type="button"
                              disabled={isSealing}
                              className="nx-primary-btn"
                              onClick={() => void handleSeal(slot.credId, slot.providerLabel)}
                              {...axProps(
                                `nx-vault-btn-seal-${slug}`,
                                `${dict.settings.modelsSealBtn} ${slot.credId}`
                              )}
                            >
                              {isSealing
                                ? dict.settings.modelsSealingBtn
                                : dict.settings.modelsSealBtn}
                            </button>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </div>
              </div>
            )}

            {/* TAB 3: Permissions & Security */}
            {activeTab === "permissions" && (
              <div className="nx-settings-stack">
                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.permissionsDefaultHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.permissionsDefaultSub}</p>
                  <div className="nx-segment-row">
                    {PERMISSION_MODES.map((m) => (
                      <button
                        key={m}
                        type="button"
                        aria-pressed={defaultPermissionMode === m}
                        className={`nx-segment-choice ${
                          defaultPermissionMode === m ? "is-selected" : ""
                        }`}
                        onClick={() => onSelectDefaultPermissionMode(m)}
                        {...axProps(`nx-settings-btn-default-perm-${m}`, dict.permissions[m].label)}
                      >
                        {dict.permissions[m].short}
                      </button>
                    ))}
                  </div>
                </div>

                {/* Granular ToolPermissionRule CRUD Table */}
                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.permissionsRulesHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.permissionsRulesSub}</p>

                  <form className="nx-perm-rule-form" onSubmit={(e) => void handleAddRule(e)}>
                    <input
                      type="text"
                      value={newRuleTool}
                      placeholder={dict.settings.permissionsToolPlaceholder}
                      className="nx-text-input"
                      onChange={(e) => setNewRuleTool(e.target.value)}
                      {...axProps("nx-perm-input-tool", dict.settings.permissionsToolPlaceholder)}
                    />
                    <input
                      type="text"
                      value={newRuleArg}
                      placeholder={dict.settings.permissionsArgPlaceholder}
                      className="nx-text-input"
                      onChange={(e) => setNewRuleArg(e.target.value)}
                      {...axProps("nx-perm-input-arg", dict.settings.permissionsArgPlaceholder)}
                    />
                    <GlassSelect
                      value={newRuleDecision}
                      options={DECISIONS.map((d) => ({
                        value: d,
                        label: dict.permissionDecisions[d],
                      }))}
                      onChange={(next) => setNewRuleDecision(next as PermissionDecision)}
                      className="nx-compact-select nx-uios-select"
                      size="sm"
                      {...axProps("nx-perm-select-decision", dict.settings.permissionsRulesHeading)}
                    />
                    <button
                      type="submit"
                      className="nx-primary-btn"
                      {...axProps("nx-perm-btn-add-rule", dict.settings.permissionsAddRuleBtn)}
                    >
                      <Plus size={13} strokeWidth={1.8} aria-hidden="true" />
                      <span>{dict.settings.permissionsAddRuleBtn}</span>
                    </button>
                  </form>

                  {permissionRules.length === 0 ? (
                    <p className="nx-rwi-muted">{dict.settings.permissionsEmptyRules}</p>
                  ) : (
                    <div className="nx-perm-rules-list">
                      {permissionRules.map((rule) => (
                        <div key={rule.rule_id} className="nx-perm-rule-row">
                          <div className="nx-perm-rule-main">
                            <code className="nx-tool-name">{rule.tool_pattern}</code>
                            {rule.argument_pattern && (
                              <code className="nx-rwi-mono">{rule.argument_pattern}</code>
                            )}
                            <span
                              className={`nx-rwi-pill ${
                                rule.decision === "allow"
                                  ? "is-ok"
                                  : rule.decision === "deny"
                                    ? "is-danger"
                                    : "is-warn"
                              }`}
                            >
                              {dict.permissionDecisions[rule.decision]}
                            </span>
                            {rule.note && <span className="nx-policy-desc">{rule.note}</span>}
                          </div>
                          <button
                            type="button"
                            className="nx-icon-btn"
                            onClick={() => void onDeletePermissionRule(rule.rule_id)}
                            {...axProps(
                              `nx-perm-btn-del-${rule.rule_id.toLowerCase().replace(/[^a-z0-9-]/g, "-")}`,
                              `${dict.settings.permissionsDeleteRuleAria} ${rule.tool_pattern}`
                            )}
                          >
                            <Trash2 size={13} strokeWidth={1.75} aria-hidden="true" />
                          </button>
                        </div>
                      ))}
                    </div>
                  )}
                </div>

                {/* Touch ID + L2 Immutable Baselines */}
                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.securityTouchIdHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.securityTouchIdSub}</p>
                  <div className="nx-touchid-card">
                    <div className="nx-touchid-status">
                      {isUnlocked ? (
                        <ShieldCheck size={18} strokeWidth={1.75} className="nx-status-ok-icon" />
                      ) : (
                        <Lock size={18} strokeWidth={1.75} />
                      )}
                      <div>
                        <div className="nx-touchid-state-text">
                          {isUnlocked
                            ? dict.settings.securityUnlocked
                            : dict.settings.securityLocked}
                        </div>
                        <div className="nx-touchid-detail">{biometrics.detail}</div>
                      </div>
                    </div>
                    <div className="nx-touchid-actions">
                      <button
                        type="button"
                        className="nx-primary-btn"
                        onClick={() => void onAuthenticateTouchId(false)}
                        {...axProps("nx-security-btn-touchid-unlock", dict.settings.securityUnlockBtn)}
                      >
                        <Fingerprint size={14} strokeWidth={1.75} aria-hidden="true" />
                        <span>{dict.settings.securityUnlockBtn}</span>
                      </button>
                      {biometrics.devFallbackPermitted && (
                        <button
                          type="button"
                          className="nx-secondary-btn"
                          onClick={() => void onAuthenticateTouchId(true)}
                          {...axProps("nx-security-btn-dev-unlock", dict.settings.securityDevUnlockBtn)}
                        >
                          <span>{dict.settings.securityDevUnlockBtn}</span>
                        </button>
                      )}
                    </div>
                  </div>
                </div>

                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.securityPoliciesHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.securityPoliciesSub}</p>
                  {!isUnlocked && (
                    <div className="nx-inline-notice">{dict.settings.securityLockedHint}</div>
                  )}
                  <div className="nx-policy-list">
                    {policyRows.map((row) => {
                      const text = dict.settings.securityPolicyLabels[row.key];
                      const slug = row.key.replace(/_/g, "-");
                      return (
                        <div
                          key={row.key}
                          className={`nx-policy-row ${!isUnlocked ? "is-locked" : ""}`}
                        >
                          <div>
                            <div className="nx-policy-title">{text.title}</div>
                            <div className="nx-policy-desc">{text.desc}</div>
                          </div>
                          <button
                            type="button"
                            role="switch"
                            aria-checked={row.checked}
                            disabled={!isUnlocked}
                            className={`nx-switch nx-uios-switch ${row.checked ? "is-on" : ""}`}
                            onClick={() => void onToggleL2Policy(row.key, !row.checked)}
                            {...axProps(`nx-security-switch-${slug}`, text.title)}
                          >
                            <span className="nx-switch-thumb" aria-hidden="true" />
                          </button>
                        </div>
                      );
                    })}
                  </div>
                </div>

                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.securitySchemaHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.securitySchemaSub}</p>
                  <form className="nx-schema-form" onSubmit={(e) => void handleExplainSubmit(e)}>
                    <input
                      type="text"
                      value={explainKey}
                      placeholder={dict.settings.securitySchemaPlaceholder}
                      className="nx-text-input"
                      onChange={(e) => setExplainKey(e.target.value)}
                      {...axProps("nx-security-input-explain-key", dict.settings.securitySchemaHeading)}
                    />
                    <button
                      type="submit"
                      className="nx-secondary-btn"
                      {...axProps("nx-security-btn-explain", dict.settings.securitySchemaExplainBtn)}
                    >
                      {dict.settings.securitySchemaExplainBtn}
                    </button>
                  </form>

                  {explainedMeta && (
                    <div className="nx-info-card">
                      <div className="nx-schema-result-head">
                        <code className="nx-rwi-mono">{explainedMeta.path.join(".")}</code>
                        <span className="nx-rwi-pill is-muted">{explainedMeta.risk_level}</span>
                      </div>
                      <div className="nx-info-card-title">
                        {locale === "en-US" && explainedMeta.title_en
                          ? explainedMeta.title_en
                          : explainedMeta.title}
                      </div>
                      <p className="nx-info-card-body">
                        {locale === "en-US" && explainedMeta.description_en
                          ? explainedMeta.description_en
                          : explainedMeta.description_zh}
                      </p>
                    </div>
                  )}
                </div>
              </div>
            )}

            {/* TAB 4: Config History & Rollback */}
            {activeTab === "history" && (
              <div className="nx-settings-stack">
                <div className="nx-settings-group">
                  <div className="nx-settings-row-head">
                    <div>
                      <h3 className="nx-settings-h3">{dict.settings.historyHeading}</h3>
                      <p className="nx-settings-sub">{dict.settings.historySub}</p>
                    </div>
                    <span className="nx-rwi-mono">
                      {dict.settings.historyCurrentRev(currentConfigRev)}
                    </span>
                  </div>

                  {configHistory.length === 0 ? (
                    <p className="nx-rwi-muted">{dict.settings.historyEmpty}</p>
                  ) : (
                    <div className="nx-history-list">
                      {configHistory.map((entry) => (
                        <div key={entry.revision} className="nx-history-row">
                          <div className="nx-history-meta">
                            <History size={13} strokeWidth={1.75} aria-hidden="true" />
                            <span className="nx-rwi-mono">#{entry.revision}</span>
                            <span className="nx-history-summary">{entry.summary}</span>
                          </div>
                          {entry.revision !== currentConfigRev && (
                            <button
                              type="button"
                              className="nx-mini-btn"
                              onClick={() => void onRollbackConfig(entry.revision)}
                              {...axProps(
                                `nx-settings-btn-rollback-${entry.revision}`,
                                dict.settings.historyRollbackAria(entry.revision)
                              )}
                            >
                              <RotateCcw size={11} strokeWidth={1.75} aria-hidden="true" />
                              <span>{dict.settings.historyRollback}</span>
                            </button>
                          )}
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              </div>
            )}
          </div>
        </section>
      </dialog>
    </div>
  );
};
