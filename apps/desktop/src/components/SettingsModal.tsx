import React, { useEffect, useState } from "react";
import {
  Blocks,
  Fingerprint,
  History,
  KeyRound,
  Lock,
  Monitor,
  MonitorSmartphone,
  Moon,
  OctagonX,
  RefreshCw,
  RotateCcw,
  Shield,
  ShieldCheck,
  SlidersHorizontal,
  Sun,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import {
  MODEL_OPTIONS,
  VAULT_CREDENTIAL_SLOTS,
  type Dictionary,
  type Locale,
} from "../lib/i18n";
import type { ThemePreference } from "../lib/useAppearance";
import { nexusBridge } from "../lib/tauriBridge";
import type {
  BiometricCapabilityInfo,
  ComputerUseSubstrateStatus,
  ConfigFieldMeta,
  ConfigRevisionSummary,
  L2SecurityPolicyState,
  McpServerStatusSummary,
  PluginStatusSummary,
  SecretSidecarSummary,
  TouchIdUnlockReceipt,
} from "../lib/wireProtocol";
import { EntityMonogramTile, resolveEntityMonogram } from "./EntityMonogramTile";

export type SettingsTab = "general" | "models" | "rwi" | "security" | "mcp";

export interface SettingsModalProps {
  open: boolean;
  dict: Dictionary;
  locale: Locale;
  themePreference: ThemePreference;
  fontSizePx: number;
  selectedModel: string;
  rwiStatus: ComputerUseSubstrateStatus | null;
  biometrics: BiometricCapabilityInfo;
  unlockReceipt: TouchIdUnlockReceipt | null;
  policyState: L2SecurityPolicyState;
  sidecars: SecretSidecarSummary[];
  configHistory: ConfigRevisionSummary[];
  currentConfigRev: number;
  mcpServers: McpServerStatusSummary[];
  plugins: PluginStatusSummary[];
  onClose: () => void;
  onSelectTheme: (mode: ThemePreference) => void;
  onSelectLocale: (locale: Locale) => void;
  onChangeFontSize: (size: number) => void;
  onSelectModel: (modelId: string) => void;
  onRollbackConfig: (targetRev: number) => Promise<void>;
  onSealSecret: (credId: string, providerScope: string, secretValue: string) => Promise<void>;
  onRefreshRwi: () => void;
  onEmergencyStopRwi: () => void;
  onAuthenticateTouchId: (preferDevFallback: boolean) => Promise<void>;
  onToggleL2Policy: (field: string, enabled: boolean) => Promise<void>;
}

const FONT_SIZES = [13, 14, 15, 16, 18];

export const SettingsModal: React.FC<SettingsModalProps> = ({
  open,
  dict,
  locale,
  themePreference,
  fontSizePx,
  selectedModel,
  rwiStatus,
  biometrics,
  unlockReceipt,
  policyState,
  sidecars,
  configHistory,
  currentConfigRev,
  mcpServers,
  plugins,
  onClose,
  onSelectTheme,
  onSelectLocale,
  onChangeFontSize,
  onSelectModel,
  onRollbackConfig,
  onSealSecret,
  onRefreshRwi,
  onEmergencyStopRwi,
  onAuthenticateTouchId,
  onToggleL2Policy,
}) => {
  const [activeTab, setActiveTab] = useState<SettingsTab>("general");
  const [secretDrafts, setSecretDrafts] = useState<Record<string, string>>({});
  const [sealingCred, setSealingCred] = useState<string | null>(null);
  const [vaultNotice, setVaultNotice] = useState<string | null>(null);

  const [explainKey, setExplainKey] = useState("ui.theme");
  const [explainedMeta, setExplainedMeta] = useState<ConfigFieldMeta | null>(null);

  useEffect(() => {
    if (!open) return;
    void nexusBridge.explainConfig("ui.theme").then((resp) => {
      if (resp.kind === "config_explained") {
        setExplainedMeta(resp.meta);
      }
    });
  }, [open]);

  if (!open) {
    return null;
  }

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

  const handleExplainSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = explainKey.trim();
    if (!trimmed) return;
    const resp = await nexusBridge.explainConfig(trimmed);
    if (resp.kind === "config_explained") {
      setExplainedMeta(resp.meta);
    }
  };

  const navItems: ReadonlyArray<{
    id: SettingsTab;
    label: string;
    icon: React.ReactNode;
  }> = [
    {
      id: "general",
      label: dict.settings.tabGeneral,
      icon: <SlidersHorizontal size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />,
    },
    {
      id: "models",
      label: dict.settings.tabModels,
      icon: <KeyRound size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />,
    },
    {
      id: "rwi",
      label: dict.settings.tabRwi,
      icon: <MonitorSmartphone size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />,
    },
    {
      id: "security",
      label: dict.settings.tabSecurity,
      icon: <Shield size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />,
    },
    {
      id: "mcp",
      label: dict.settings.tabMcp,
      icon: <Blocks size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />,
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
              <X size={16} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            </button>
          </header>

          <div className="nx-settings-scroll">
            {/* TAB 1: General & Appearance */}
            {activeTab === "general" && (
              <div className="nx-settings-stack">
                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.generalAppearanceHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.generalAppearanceSub}</p>
                  <div className="nx-appearance-cards">
                    {(["auto", "dark", "light"] as const).map((mode) => {
                      const active = themePreference === mode;
                      const label =
                        mode === "auto"
                          ? dict.appearance.auto
                          : mode === "dark"
                            ? dict.appearance.dark
                            : dict.appearance.light;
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
                            {mode === "auto" && (
                              <Monitor size={18} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                            )}
                            {mode === "dark" && (
                              <Moon size={18} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                            )}
                            {mode === "light" && (
                              <Sun size={18} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                            )}
                          </span>
                          <span className="nx-appearance-card-title">{label}</span>
                          <span className="nx-appearance-card-desc">{desc}</span>
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.generalLanguageHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.generalLanguageSub}</p>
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
                  <h3 className="nx-settings-h3">{dict.settings.generalFontHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.generalFontSub}</p>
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

                <div className="nx-settings-group">
                  <div className="nx-settings-row-head">
                    <div>
                      <h3 className="nx-settings-h3">{dict.settings.generalHistoryHeading}</h3>
                      <p className="nx-settings-sub">{dict.settings.generalHistorySub}</p>
                    </div>
                    <span className="nx-rwi-mono">
                      {dict.settings.generalCurrentRev(currentConfigRev)}
                    </span>
                  </div>

                  {configHistory.length === 0 ? (
                    <p className="nx-rwi-muted">{dict.settings.generalHistoryEmpty}</p>
                  ) : (
                    <div className="nx-history-list">
                      {configHistory.map((entry) => (
                        <div key={entry.revision} className="nx-history-row">
                          <div className="nx-history-meta">
                            <History
                              size={13}
                              strokeWidth={1.75}
                              aria-hidden="true"
                              focusable="false"
                            />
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
                                dict.settings.generalRollbackAria(entry.revision)
                              )}
                            >
                              <RotateCcw
                                size={11}
                                strokeWidth={1.75}
                                aria-hidden="true"
                                focusable="false"
                              />
                              <span>{dict.settings.generalRollback}</span>
                            </button>
                          )}
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              </div>
            )}

            {/* TAB 2: Models & Credentials */}
            {activeTab === "models" && (
              <div className="nx-settings-stack">
                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.modelsPrimaryHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.modelsPrimarySub}</p>
                  <div className="nx-model-grid">
                    {MODEL_OPTIONS.map((opt) => {
                      const active = selectedModel === opt.id;
                      const slug = opt.id.toLowerCase().replace(/[^a-z0-9-]/g, "-");
                      return (
                        <button
                          key={opt.id}
                          type="button"
                          aria-pressed={active}
                          className={`nx-model-card ${active ? "is-selected" : ""}`}
                          onClick={() => onSelectModel(opt.id)}
                          {...axProps(`nx-settings-btn-model-${slug}`, opt.label)}
                        >
                          <span className="nx-model-card-name">{opt.label}</span>
                          <span className="nx-model-card-provider">{opt.provider}</span>
                        </button>
                      );
                    })}
                  </div>
                </div>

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
                            <span
                              className={`nx-rwi-pill ${sidecar ? "is-ok" : "is-muted"}`}
                            >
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

            {/* TAB 3: Computer Use (RWI) */}
            {activeTab === "rwi" && (
              <div className="nx-settings-stack">
                <div className="nx-settings-group">
                  <div className="nx-settings-row-head">
                    <div>
                      <h3 className="nx-settings-h3">{dict.settings.rwiHeading}</h3>
                      <p className="nx-settings-sub">{dict.settings.rwiSub}</p>
                    </div>
                    <button
                      type="button"
                      className="nx-mini-btn"
                      onClick={onRefreshRwi}
                      {...axProps("nx-settings-btn-rwi-refresh", dict.inspector.rwiRefreshAria)}
                    >
                      <RefreshCw size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                      <span>{dict.inspector.rwiRefresh}</span>
                    </button>
                  </div>

                  <div className="nx-info-card">
                    <div className="nx-info-card-title">{dict.settings.rwiRoutingCardTitle}</div>
                    <p className="nx-info-card-body">{dict.settings.rwiRoutingCardBody}</p>
                  </div>

                  <div className="nx-rwi-kv-card">
                    <div className="nx-rwi-kv-row">
                      <span className="nx-rwi-kv-label">{dict.inspector.rwiStatusBinary}</span>
                      <span
                        className={`nx-rwi-pill ${rwiStatus?.rwi_binary_found ? "is-ok" : "is-muted"}`}
                      >
                        {rwiStatus?.rwi_binary_found
                          ? dict.inspector.rwiFound
                          : dict.inspector.rwiMissing}
                      </span>
                    </div>
                    <div className="nx-rwi-kv-row">
                      <span className="nx-rwi-kv-label">{dict.inspector.rwiStatusAgent}</span>
                      <span
                        className={`nx-rwi-pill ${rwiStatus?.rwi_agent_running ? "is-ok" : "is-muted"}`}
                      >
                        {rwiStatus?.rwi_agent_running
                          ? dict.inspector.rwiRunning
                          : dict.inspector.rwiStopped}
                      </span>
                    </div>
                    <div className="nx-rwi-kv-row">
                      <span className="nx-rwi-kv-label">{dict.inspector.rwiStatusTools}</span>
                      <span className="nx-rwi-mono">{rwiStatus?.tool_count ?? 0}</span>
                    </div>
                    <div className="nx-rwi-kv-row">
                      <span className="nx-rwi-kv-label">{dict.inspector.rwiPairedDevices}</span>
                      <span className="nx-rwi-mono">
                        {rwiStatus && rwiStatus.paired_devices.length > 0
                          ? rwiStatus.paired_devices.join(", ")
                          : "—"}
                      </span>
                    </div>
                  </div>

                  <button
                    type="button"
                    className="nx-emergency-stop-btn"
                    onClick={onEmergencyStopRwi}
                    {...axProps(
                      "nx-settings-btn-rwi-stop",
                      dict.inspector.rwiEmergencyStopAria
                    )}
                  >
                    <OctagonX size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                    <span>{dict.inspector.rwiEmergencyStopBtn}</span>
                  </button>
                </div>
              </div>
            )}

            {/* TAB 4: Security & Touch ID */}
            {activeTab === "security" && (
              <div className="nx-settings-stack">
                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.securityTouchIdHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.securityTouchIdSub}</p>

                  <div className="nx-touchid-card">
                    <div className="nx-touchid-status">
                      {isUnlocked ? (
                        <ShieldCheck
                          size={18}
                          strokeWidth={1.75}
                          className="nx-status-ok-icon"
                          aria-hidden="true"
                          focusable="false"
                        />
                      ) : (
                        <Lock size={18} strokeWidth={1.75} aria-hidden="true" focusable="false" />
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
                        {...axProps(
                          "nx-security-btn-touchid-unlock",
                          dict.settings.securityUnlockBtn
                        )}
                      >
                        <Fingerprint
                          size={14}
                          strokeWidth={1.75}
                          aria-hidden="true"
                          focusable="false"
                        />
                        <span>{dict.settings.securityUnlockBtn}</span>
                      </button>

                      {biometrics.devFallbackPermitted && (
                        <button
                          type="button"
                          className="nx-secondary-btn"
                          onClick={() => void onAuthenticateTouchId(true)}
                          {...axProps(
                            "nx-security-btn-dev-unlock",
                            dict.settings.securityDevUnlockBtn
                          )}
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
                            className={`nx-switch ${row.checked ? "is-on" : ""}`}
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
                      {...axProps(
                        "nx-security-input-explain-key",
                        dict.settings.securitySchemaHeading
                      )}
                    />
                    <button
                      type="submit"
                      className="nx-secondary-btn"
                      {...axProps(
                        "nx-security-btn-explain",
                        dict.settings.securitySchemaExplainBtn
                      )}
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

            {/* TAB 5: MCP & Plugins */}
            {activeTab === "mcp" && (
              <div className="nx-settings-stack">
                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.mcpServersHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.mcpServersSub}</p>
                  <div className="nx-mcp-list">
                    {mcpServers.map((srv) => {
                      const monogram = resolveEntityMonogram(srv.name);
                      return (
                        <div key={srv.name} className="nx-mcp-row">
                          <div className="nx-vault-card-ident">
                            <EntityMonogramTile code={monogram.code} tone={monogram.tone} />
                            <div>
                              <div className="nx-vault-card-title">{srv.name}</div>
                              <div className="nx-policy-desc">{srv.summary}</div>
                            </div>
                          </div>
                          <div className="nx-mcp-badges">
                            <span className="nx-rwi-mono">
                              {dict.settings.mcpToolsSuffix(srv.tool_count)}
                            </span>
                            <span className="nx-rwi-pill is-ok">{srv.status}</span>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </div>

                <div className="nx-settings-group">
                  <h3 className="nx-settings-h3">{dict.settings.mcpPluginsHeading}</h3>
                  <p className="nx-settings-sub">{dict.settings.mcpPluginsSub}</p>
                  {plugins.length === 0 ? (
                    <div className="nx-info-card">
                      <p className="nx-info-card-body">{dict.settings.mcpPluginsEmpty}</p>
                    </div>
                  ) : (
                    <div className="nx-mcp-list">
                      {plugins.map((plg) => {
                        const monogram = resolveEntityMonogram(plg.id);
                        return (
                          <div key={plg.id} className="nx-mcp-row">
                            <div className="nx-vault-card-ident">
                              <EntityMonogramTile code={monogram.code} tone={monogram.tone} />
                              <div>
                                <div className="nx-vault-card-title">{plg.id}</div>
                                <div className="nx-policy-desc">{plg.description}</div>
                              </div>
                            </div>
                            <span className="nx-rwi-pill is-muted">{plg.format}</span>
                          </div>
                        );
                      })}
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
