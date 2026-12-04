import React, { useEffect, useState } from "react";
import {
  EyeOff,
  Fingerprint,
  KeyRound,
  Lock,
  RotateCcw,
  Shield,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Unlock,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import { useWkWebViewImeGuard } from "../lib/imeGuard";
import { EntityMonogramTile, resolveEntityMonogram } from "./EntityMonogramTile";
import type {
  BiometricCapabilityInfo,
  ConfigFieldMeta,
  ConfigRiskLevel,
  L2SecurityPolicyState,
  SecretPresenceRecord,
  TouchIdUnlockReceipt,
} from "../lib/wireProtocol";

export interface L2SecurityCenterProps {
  hidden?: boolean;
  biometrics: BiometricCapabilityInfo;
  unlockReceipt: TouchIdUnlockReceipt | null;
  secrets: SecretPresenceRecord[];
  policyState: L2SecurityPolicyState;
  schemaFields: ConfigFieldMeta[];
  onAuthenticateTouchId: (preferDevFallback: boolean) => Promise<void>;
  onSealWriteOnlySecret: (
    credId: string,
    providerLabel: string,
    envKey: string,
    plaintext: string
  ) => Promise<SecretPresenceRecord>;
  onToggleL2Policy: (field: string, enabled: boolean) => Promise<void>;
  onRollbackL0Field: (pathKey: string) => void;
  onTriggerL1Escalation: (field: ConfigFieldMeta) => void;
}

const POLICY_ITEMS: Array<{
  field: string;
  stateKey: keyof L2SecurityPolicyState;
  title: string;
  desc: string;
}> = [
  {
    field: "seatbelt_strict_enforced",
    stateKey: "seatbeltStrictEnforced",
    title: "macOS Seatbelt Kernel MAC Sandbox",
    desc: "Blocks every Agent subprocess and external MCP from reading vault.nxcfg or connecting to nexusd-ui.sock.",
  },
  {
    field: "audit_token_lineage_enforced",
    stateKey: "auditTokenLineageEnforced",
    title: "LOCAL_PEERTOKEN (audit_token_t) Lineage Verification",
    desc: "Rejects same-UID bash -> nexus CLI privilege escalation by tracing process ancestry & TTY.",
  },
  {
    field: "keychain_anti_rollback_guard",
    stateKey: "keychainAntiRollbackGuard",
    title: "Data Protection Keychain Generation Anti-Rollback",
    desc: "Anchors monotonic XChaCha20-Poly1305 AAD generation in Keychain; triggers VaultTamperLockdown on stale file swap.",
  },
  {
    field: "deny_unverified_mcp_exec",
    stateKey: "denyUnverifiedMcpExec",
    title: "Quarantine Unverified External MCP Binaries",
    desc: "Requires explicit L1 human approval and static permission audit before spawning third-party MCP servers.",
  },
  {
    field: "offline_local_only_lock",
    stateKey: "offlineLocalOnlyLock",
    title: "Offline Local-Only Privacy Lock (Apple Silicon MLX / Ollama)",
    desc: "Hard-disconnects all cloud egress so sensitive codebases stay 100% on local unified memory.",
  },
];

const TIER_TABS: ReadonlyArray<readonly ["all" | ConfigRiskLevel, string]> = [
  ["all", "All Tiers"],
  ["l0_safe", "L0 Safe"],
  ["l1_sensitive", "L1 Approval"],
  ["l2_forbidden", "L2 Touch ID"],
];

export const L2SecurityCenter: React.FC<L2SecurityCenterProps> = ({
  hidden = false,
  biometrics,
  unlockReceipt,
  secrets,
  policyState,
  schemaFields,
  onAuthenticateTouchId,
  onSealWriteOnlySecret,
  onToggleL2Policy,
  onRollbackL0Field,
  onTriggerL1Escalation,
}) => {
  const [draftSecrets, setDraftSecrets] = useState<Record<string, string>>({});
  const [tierFilter, setTierFilter] = useState<"all" | ConfigRiskLevel>("all");
  const [statusBanner, setStatusBanner] = useState<string | null>(null);
  const ime = useWkWebViewImeGuard();

  const isUnlocked = Boolean(unlockReceipt && unlockReceipt.expiresAtMs > Date.now());

  // Defense-in-depth (Red-Team L1): wipe any unsealed draft password characters whenever L2 locks!
  useEffect(() => {
    if (!isUnlocked) {
      setDraftSecrets({});
    }
  }, [isUnlocked]);

  const handleSeal = async (rec: SecretPresenceRecord) => {
    const raw = draftSecrets[rec.credId] ?? "";
    if (!raw.trim()) return;
    setDraftSecrets((prev) => ({ ...prev, [rec.credId]: "" }));
    try {
      const updated = await onSealWriteOnlySecret(rec.credId, rec.providerLabel, rec.envKey, raw);
      setStatusBanner(
        `Sealed ${rec.envKey} into XChaCha20-Poly1305 envelope (Vault Generation #${updated.vaultGeneration}). Input wiped (Write-Only).`
      );
    } catch (err) {
      setStatusBanner(String(err));
    }
  };

  const filteredSchema = schemaFields.filter(
    (f) => tierFilter === "all" || f.risk_level === tierFilter
  );

  const handleTierKeyDown = (e: React.KeyboardEvent<HTMLButtonElement>, idx: number) => {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    e.preventDefault();
    const nextIdx =
      e.key === "ArrowRight"
        ? (idx + 1) % TIER_TABS.length
        : (idx - 1 + TIER_TABS.length) % TIER_TABS.length;
    setTierFilter(TIER_TABS[nextIdx][0]);
    const btn = e.currentTarget.parentElement?.children.item(nextIdx) as HTMLElement | null;
    btn?.focus();
  };

  return (
    <div
      hidden={hidden}
      role="tabpanel"
      aria-labelledby="nx-header-tab-security"
      tabIndex={0}
      className="nx-surface-scroll"
      {...axProps(
        "nx-security-panel-root",
        "Touch ID L2 Zero-Trust Security Center and Write-Only Credential Vault"
      )}
    >
      {/* Touch ID Hardware Seal Banner */}
      <section
        role="region"
        className={`nx-touchid-hero ${isUnlocked ? "is-unlocked" : "is-locked"}`}
        {...axProps("nx-security-region-touchid", "Touch ID Hardware Seal Status")}
      >
        <div className="nx-touchid-copy">
          <div className="nx-touchid-title-row">
            <Fingerprint size={20} className="nx-accent-text" aria-hidden="true" focusable="false" />
            <h2>L2 Zero-Trust Security Center (`VMK_L2_Seal`)</h2>
            <span className="nx-mono-tag">Vault Generation #{policyState.vaultGeneration}</span>
          </div>
          <p>
            {isUnlocked
              ? `Hardware seal unlocked via ${unlockReceipt?.method} · ephemeral ticket active for L2 mutations.`
              : `${biometrics.detail} — AI & MCP calls to L2 fields are 100% hard-intercepted (ERR_L2_FORBIDDEN_HARD_INTERCEPT).`}
          </p>
        </div>

        <div className="nx-touchid-actions">
          <button
            type="button"
            className="nx-primary-btn"
            onClick={() => void onAuthenticateTouchId(false)}
            {...axProps(
              "nx-security-btn-touchid-unlock",
              isUnlocked
                ? "Refresh Touch ID Hardware Unlock Ticket"
                : "Unlock L2 Security Center with macOS Touch ID or Passcode"
            )}
          >
            {isUnlocked ? (
              <Unlock size={14} aria-hidden="true" focusable="false" />
            ) : (
              <Fingerprint size={14} aria-hidden="true" focusable="false" />
            )}
            <span>{isUnlocked ? "Touch ID Verified" : "Unlock with Touch ID"}</span>
          </button>

          {biometrics.devFallbackPermitted && !isUnlocked && (
            <button
              type="button"
              className="nx-secondary-btn"
              onClick={() => void onAuthenticateTouchId(true)}
              {...axProps(
                "nx-security-btn-dev-unlock",
                "Unlock L2 Security Center with Loopback Dev Fallback Ticket"
              )}
            >
              <KeyRound size={13} aria-hidden="true" focusable="false" />
              <span>Dev Loopback Unlock</span>
            </button>
          )}
        </div>
      </section>

      {statusBanner && (
        <div
          role="status"
          aria-live="polite"
          className="nx-security-toast"
          {...axProps("nx-security-status-banner", "Security Vault Operation Status")}
        >
          <ShieldCheck size={14} aria-hidden="true" focusable="false" />
          <span>{statusBanner}</span>
        </div>
      )}

      <div className="nx-security-two-col">
        {/* Column 1: Write-Only Credential Envelope Vault (`WO-02` 32x32 Monograms + `WO-03` Inline Lock Reason) */}
        <section
          role="region"
          className="nx-card-panel"
          {...axProps(
            "nx-security-region-secrets",
            "Write-Only API Key and Credential Envelope Vault"
          )}
        >
          <header className="nx-panel-head">
            <div>
              <h3>
                <EyeOff size={15} aria-hidden="true" focusable="false" /> Write-Only Credential
                Envelopes (`role="secret"`)
              </h3>
              <p className="nx-subtle">
                Secrets are write-only: existing keys are never hydrated into the DOM or readable by
                any MCP tool.
              </p>
            </div>
          </header>

          <div className="nx-secret-list">
            {secrets.map((rec) => {
              const slug = rec.credId.toLowerCase().replace(/[^a-z0-9-]/g, "-");
              const draftVal = draftSecrets[rec.credId] ?? "";
              const monogram = resolveEntityMonogram(rec.providerLabel);
              return (
                <div
                  key={rec.credId}
                  className={`nx-secret-row ${!isUnlocked ? "is-locked-row" : ""}`}
                >
                  <div className="nx-secret-meta">
                    <div className="nx-entity-lead">
                      <EntityMonogramTile code={monogram.code} tone={monogram.tone} />
                      <div>
                        <strong>{rec.providerLabel}</strong>
                        <div className="nx-secret-badges">
                          <span className="nx-mono-tag">{rec.envKey}</span>
                          <span
                            className={`nx-presence-pill ${
                              rec.configured ? "is-configured" : "is-empty"
                            }`}
                          >
                            {rec.configured
                              ? `Configured · Gen #${rec.vaultGeneration}`
                              : "Not Configured"}
                          </span>
                        </div>
                      </div>
                    </div>
                    {!isUnlocked && (
                      <span className="nx-inline-lock-reason">
                        <Lock size={10} aria-hidden="true" focusable="false" />
                        Locked — Authenticate Touch ID above
                      </span>
                    )}
                  </div>

                  <div className="nx-secret-input-group">
                    <input
                      type="password"
                      className="nx-writeonly-input"
                      placeholder={
                        isUnlocked
                          ? `Write-only ${rec.envKey} (never echoed back)...`
                          : "Locked — Authenticate Touch ID above to rotate secret"
                      }
                      value={draftVal}
                      disabled={!isUnlocked}
                      autoComplete="new-password"
                      autoCorrect="off"
                      autoCapitalize="off"
                      spellCheck={false}
                      onCompositionStart={ime.onCompositionStart}
                      onCompositionUpdate={ime.onCompositionUpdate}
                      onCompositionEnd={ime.onCompositionEnd}
                      onChange={(e) =>
                        setDraftSecrets((prev) => ({ ...prev, [rec.credId]: e.target.value }))
                      }
                      onKeyDown={(e) => {
                        if (ime.shouldSuppressKeyDown(e)) return;
                        if (e.key === "Enter") {
                          e.preventDefault();
                          void handleSeal(rec);
                        }
                      }}
                      {...axProps(
                        `nx-security-input-secret-${slug}`,
                        `Write-Only Secret Input for ${rec.envKey}`
                      )}
                    />
                    <button
                      type="button"
                      className="nx-primary-btn"
                      disabled={!isUnlocked || draftVal.trim().length < 6}
                      onClick={() => void handleSeal(rec)}
                      {...axProps(
                        `nx-security-btn-seal-${slug}`,
                        `Seal Write-Only ${rec.envKey} into Keychain Envelope`
                      )}
                    >
                      <Lock size={12} aria-hidden="true" focusable="false" />
                      <span>Seal</span>
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        </section>

        {/* Column 2: L2 Hardware Kernel Switches */}
        <section
          role="region"
          className="nx-card-panel"
          {...axProps("nx-security-region-policies", "L2 Kernel Sandbox and Lineage Switches")}
        >
          <header className="nx-panel-head">
            <div>
              <h3>
                <Shield size={15} aria-hidden="true" focusable="false" /> L2 Kernel &amp; Keychain
                Guardrails
              </h3>
              <p className="nx-subtle">
                Every switch requires an active `VMK_L2_Seal` Touch ID session and increments AAD
                generation.
              </p>
            </div>
          </header>

          <div className="nx-policy-switch-list">
            {POLICY_ITEMS.map((item) => {
              const checked = Boolean(policyState[item.stateKey]);
              const slug = item.field.replace(/_/g, "-");
              return (
                <div
                  key={item.field}
                  className={`nx-policy-row ${!isUnlocked ? "is-locked-row" : ""}`}
                >
                  <div className="nx-policy-copy">
                    <strong>{item.title}</strong>
                    <p>{item.desc}</p>
                    {!isUnlocked && (
                      <span className="nx-inline-lock-reason">
                        <Lock size={10} aria-hidden="true" focusable="false" />
                        Locked — Authenticate Touch ID above
                      </span>
                    )}
                  </div>
                  <button
                    type="button"
                    role="switch"
                    aria-checked={checked}
                    disabled={!isUnlocked}
                    className={`nx-switch-btn ${checked ? "is-on" : "is-off"}`}
                    onClick={() => void onToggleL2Policy(item.field, !checked)}
                    {...axProps(
                      `nx-security-switch-${slug}`,
                      `${item.title} Switch (${checked ? "Enabled" : "Disabled"})`
                    )}
                  >
                    <span className="nx-switch-thumb" aria-hidden="true" />
                  </button>
                </div>
              );
            })}
          </div>
        </section>
      </div>

      {/* Natural-Language Explainable Schema Explorer (`SlidersHorizontal` non-hamburger settings glyph) */}
      <section
        role="region"
        className="nx-card-panel nx-schema-panel"
        {...axProps(
          "nx-security-region-schema",
          "Natural-Language Explainable L0 L1 L2 Configuration Schema"
        )}
      >
        <header className="nx-panel-head nx-panel-head-inline">
          <div>
            <h3>
              <SlidersHorizontal size={15} aria-hidden="true" focusable="false" /> Explainable
              Configuration Schema (`nexus-config` L0 / L1 / L2 Guardrails)
            </h3>
            <p className="nx-subtle">
              Plain-language Chinese &amp; English risk explanations with CAS revision rollback.
            </p>
          </div>

          <div
            role="tablist"
            className="nx-pill-tablist"
            {...axProps("nx-security-tablist-tiers", "Filter Configuration Fields by Risk Tier")}
          >
            {TIER_TABS.map(([tier, label], idx) => {
              const selected = tierFilter === tier;
              const slug = tier.replace("_", "-");
              return (
                <button
                  key={tier}
                  type="button"
                  role="tab"
                  aria-selected={selected}
                  tabIndex={selected ? 0 : -1}
                  aria-controls="nx-security-panel-schema"
                  className={`nx-pill-tab ${selected ? "is-selected" : ""}`}
                  onClick={() => setTierFilter(tier)}
                  onKeyDown={(e) => handleTierKeyDown(e, idx)}
                  {...axProps(`nx-security-tab-tier-${slug}`, `Show ${label}`)}
                >
                  {label}
                </button>
              );
            })}
          </div>
        </header>

        <div
          role="tabpanel"
          tabIndex={0}
          className="nx-schema-table"
          {...axProps("nx-security-panel-schema", "Filtered Configuration Schema Entries")}
        >
          {filteredSchema.map((field) => {
            const pathKey = field.path.join(".");
            const slug = pathKey.replace(/[^a-z0-9-]/gi, "-").toLowerCase();
            return (
              <div key={pathKey} className="nx-schema-row">
                <div className="nx-schema-main">
                  <div className="nx-schema-tags">
                    <span className={`nx-tier-tag tier-${field.risk_level}`}>
                      {field.risk_level.toUpperCase()}
                    </span>
                    <code className="nx-mono-tag">{pathKey}</code>
                    {field.is_secret && <span className="nx-mono-tag">role("secret")</span>}
                  </div>
                  <strong>{field.title}</strong>
                  <p>{field.description_zh}</p>
                </div>

                <div className="nx-schema-side">
                  <code className="nx-schema-val">{field.currentValueDisplay}</code>
                  {field.risk_level === "l0_safe" && field.previousValueDisplay && (
                    <button
                      type="button"
                      className="nx-ghost-btn"
                      onClick={() => onRollbackL0Field(pathKey)}
                      {...axProps(
                        `nx-security-btn-rollback-${slug}`,
                        `Instant L0 Rollback for ${pathKey}`
                      )}
                    >
                      <RotateCcw size={12} aria-hidden="true" focusable="false" />
                      <span>Instant Rollback</span>
                    </button>
                  )}
                  {field.risk_level === "l1_sensitive" && (
                    <button
                      type="button"
                      className="nx-secondary-btn"
                      onClick={() => onTriggerL1Escalation(field)}
                      {...axProps(
                        `nx-security-btn-propose-${slug}`,
                        `Propose L1 Change for ${pathKey}`
                      )}
                    >
                      <ShieldAlert size={12} aria-hidden="true" focusable="false" />
                      <span>Propose via L1 Card</span>
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      </section>
    </div>
  );
};
