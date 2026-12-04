import React, { useMemo, useState } from "react";
import {
  CheckCircle2,
  Clock,
  Download,
  Globe,
  HardDrive,
  KeyRound,
  RotateCcw,
  Search,
  ShieldAlert,
  ShieldCheck,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import { useWkWebViewImeGuard } from "../lib/imeGuard";
import { EntityMonogramTile, resolveEntityMonogram } from "./EntityMonogramTile";
import type { MarketplacePackage } from "../data/workbenchCatalog";

export interface MarketplaceCenterProps {
  hidden?: boolean;
  packages: MarketplacePackage[];
  awaitingL1PkgIds: string[];
  onInstallPackage: (pkg: MarketplacePackage) => void;
  onTogglePackageEnabled: (pkgId: string, enabled: boolean) => void;
  onRollbackPackage: (pkgId: string) => void;
}

const FORMAT_TABS: ReadonlyArray<
  readonly ["all" | "mcp_registry" | "claude_plugin" | "skill_md", string]
> = [
  ["all", "All Formats"],
  ["mcp_registry", "MCP Registry"],
  ["claude_plugin", ".claude-plugin"],
  ["skill_md", "SKILL.md"],
];

export const MarketplaceCenter: React.FC<MarketplaceCenterProps> = ({
  hidden = false,
  packages,
  awaitingL1PkgIds,
  onInstallPackage,
  onTogglePackageEnabled,
  onRollbackPackage,
}) => {
  const [query, setQuery] = useState("");
  const [formatFilter, setFormatFilter] = useState<
    "all" | "mcp_registry" | "claude_plugin" | "skill_md"
  >("all");
  const [selectedPkgId, setSelectedPkgId] = useState<string>(
    packages[0]?.pkgId ?? "mcp-postgres-readonly"
  );
  const ime = useWkWebViewImeGuard();

  const visiblePackages = useMemo(() => {
    const q = query.trim().toLowerCase();
    return packages.filter((pkg) => {
      if (formatFilter !== "all" && pkg.format !== formatFilter) return false;
      if (!q) return true;
      return (
        pkg.name.toLowerCase().includes(q) ||
        pkg.summary.toLowerCase().includes(q) ||
        pkg.author.toLowerCase().includes(q)
      );
    });
  }, [packages, query, formatFilter]);

  const inspectedPkg =
    packages.find((p) => p.pkgId === selectedPkgId) ?? visiblePackages[0] ?? packages[0];

  const handleFormatKeyDown = (e: React.KeyboardEvent<HTMLButtonElement>, idx: number) => {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    e.preventDefault();
    const nextIdx =
      e.key === "ArrowRight"
        ? (idx + 1) % FORMAT_TABS.length
        : (idx - 1 + FORMAT_TABS.length) % FORMAT_TABS.length;
    setFormatFilter(FORMAT_TABS[nextIdx][0]);
    const btn = e.currentTarget.parentElement?.children.item(nextIdx) as HTMLElement | null;
    btn?.focus();
  };

  return (
    <div
      hidden={hidden}
      role="tabpanel"
      aria-labelledby="nx-header-tab-marketplace"
      tabIndex={0}
      className="nx-surface-scroll"
      {...axProps(
        "nx-market-panel-root",
        "MCP Registry and Claude Plugin Marketplace with Static Seatbelt Permission Audit"
      )}
    >
      <header className="nx-market-toolbar">
        <div className="nx-search-box">
          <Search size={14} aria-hidden="true" focusable="false" />
          <input
            type="search"
            className="nx-search-input"
            placeholder="Search MCP Registry (server.json), .claude-plugin, or SKILL.md..."
            value={query}
            autoCorrect="off"
            autoCapitalize="off"
            autoComplete="off"
            spellCheck={false}
            onCompositionStart={ime.onCompositionStart}
            onCompositionUpdate={ime.onCompositionUpdate}
            onCompositionEnd={ime.onCompositionEnd}
            onKeyDown={(e) => {
              // Prevents WebKit <input type="search"> native clear on post-compositionend Escape!
              if (ime.shouldSuppressKeyDown(e)) return;
            }}
            onChange={(e) => setQuery(e.target.value)}
            {...axProps(
              "nx-market-input-search",
              "Search MCP Servers, Claude Plugins, and Skills"
            )}
          />
        </div>

        <div
          role="tablist"
          className="nx-pill-tablist"
          {...axProps("nx-market-tablist-formats", "Filter Ecosystem Packages by Format")}
        >
          {FORMAT_TABS.map(([fmt, label], idx) => {
            const selected = formatFilter === fmt;
            return (
              <button
                key={fmt}
                type="button"
                role="tab"
                aria-selected={selected}
                tabIndex={selected ? 0 : -1}
                aria-controls="nx-market-region-catalog"
                className={`nx-pill-tab ${selected ? "is-selected" : ""}`}
                onClick={() => setFormatFilter(fmt)}
                onKeyDown={(e) => handleFormatKeyDown(e, idx)}
                {...axProps(`nx-market-tab-format-${fmt.replace("_", "-")}`, `Filter by ${label}`)}
              >
                {label}
              </button>
            );
          })}
        </div>
      </header>

      <div className="nx-market-layout">
        {/* Left: Package Cards (`WO-02` 32x32 Symmetric Monogram Tiles) */}
        <section
          role="tabpanel"
          tabIndex={0}
          className="nx-market-list"
          {...axProps("nx-market-region-catalog", "Available Ecosystem Packages")}
        >
          {visiblePackages.map((pkg) => {
            const isSelected = pkg.pkgId === inspectedPkg?.pkgId;
            const awaitingL1 = awaitingL1PkgIds.includes(pkg.pkgId);
            const monogram = resolveEntityMonogram(pkg.name);

            return (
              <article
                key={pkg.pkgId}
                className={`nx-pkg-card ${isSelected ? "is-selected" : ""}`}
                {...axProps(`nx-market-card-${pkg.pkgId}`, `Package ${pkg.name} v${pkg.version}`)}
              >
                <div className="nx-pkg-top">
                  <button
                    type="button"
                    className="nx-pkg-select-btn"
                    onClick={() => setSelectedPkgId(pkg.pkgId)}
                    {...axProps(
                      `nx-market-btn-inspect-${pkg.pkgId}`,
                      `Inspect Static Security Report for ${pkg.name}`
                    )}
                  >
                    <EntityMonogramTile code={monogram.code} tone={monogram.tone} />
                    <span className="nx-pkg-name">{pkg.name}</span>
                  </button>

                  <span className={`nx-tier-tag tier-${pkg.riskTier}`}>
                    {pkg.riskTier === "l0_safe" ? "L0 Read-Only" : "L1 Broker Isolated"}
                  </span>
                </div>

                <p className="nx-pkg-summary">{pkg.summary}</p>

                <div className="nx-pkg-footer">
                  <div className="nx-pkg-meta">
                    <span className="nx-mono-tag">{pkg.format}</span>
                    <span className="nx-mono-tag">v{pkg.version}</span>
                    {pkg.verifiedPublisher && (
                      <span className="nx-verified-pill">
                        <CheckCircle2 size={11} aria-hidden="true" focusable="false" />
                        Verified
                      </span>
                    )}
                  </div>

                  <div className="nx-pkg-controls">
                    {!pkg.installed ? (
                      <button
                        type="button"
                        className="nx-primary-btn"
                        disabled={awaitingL1}
                        onClick={() => onInstallPackage(pkg)}
                        {...axProps(
                          `nx-market-btn-install-${pkg.pkgId}`,
                          awaitingL1
                            ? `Awaiting L1 Human Approval for ${pkg.name}`
                            : `Install ${pkg.name} (${
                                pkg.riskTier === "l1_sensitive"
                                  ? "Requires L1 Approval"
                                  : "Instant L0"
                              })`
                        )}
                      >
                        {awaitingL1 ? (
                          <Clock size={12} aria-hidden="true" focusable="false" />
                        ) : (
                          <Download size={12} aria-hidden="true" focusable="false" />
                        )}
                        <span>
                          {awaitingL1
                            ? "Pending L1 Approval"
                            : pkg.riskTier === "l1_sensitive"
                              ? "Install (L1)"
                              : "Install"}
                        </span>
                      </button>
                    ) : (
                      <>
                        <button
                          type="button"
                          className="nx-ghost-btn"
                          onClick={() => onRollbackPackage(pkg.pkgId)}
                          {...axProps(
                            `nx-market-btn-rollback-${pkg.pkgId}`,
                            `Rollback ${pkg.name} to v${pkg.previousVersion}`
                          )}
                        >
                          <RotateCcw size={11} aria-hidden="true" focusable="false" />
                          <span>Rollback v{pkg.previousVersion}</span>
                        </button>
                        <button
                          type="button"
                          role="switch"
                          aria-checked={pkg.enabled}
                          className={`nx-switch-btn ${pkg.enabled ? "is-on" : "is-off"}`}
                          onClick={() => onTogglePackageEnabled(pkg.pkgId, !pkg.enabled)}
                          {...axProps(
                            `nx-market-switch-toggle-${pkg.pkgId}`,
                            `Toggle ${pkg.name} (${pkg.enabled ? "Enabled" : "Disabled"})`
                          )}
                        >
                          <span className="nx-switch-thumb" aria-hidden="true" />
                        </button>
                      </>
                    )}
                  </div>
                </div>
              </article>
            );
          })}
        </section>

        {/* Right: Static Security & Seatbelt Audit Inspector */}
        {inspectedPkg && (
          <aside
            role="region"
            className="nx-card-panel nx-audit-inspector"
            {...axProps(
              "nx-market-region-audit",
              `Static Seatbelt Security Audit Report for ${inspectedPkg.name}`
            )}
          >
            <header className="nx-panel-head">
              <span className="nx-section-eyebrow">STATIC PERMISSION &amp; SEATBELT REPORT</span>
              <h3>{inspectedPkg.name}</h3>
              <code className="nx-mono-tag nx-wrap-tag">
                {inspectedPkg.permissions.seatbeltProfile}
              </code>
            </header>

            <div className="nx-audit-block">
              <h4>
                <HardDrive size={13} aria-hidden="true" focusable="false" /> Filesystem Access
                Globs
              </h4>
              <p>
                <strong>Read:</strong>{" "}
                {inspectedPkg.permissions.filesystemRead.join(", ") || "None"}
              </p>
              <p>
                <strong>Write:</strong>{" "}
                {inspectedPkg.permissions.filesystemWrite.join(", ") ||
                  "Strictly Denied (0 paths)"}
              </p>
            </div>

            <div className="nx-audit-block">
              <h4>
                <Globe size={13} aria-hidden="true" focusable="false" /> Outbound Network Allowlist
              </h4>
              <p>
                {inspectedPkg.permissions.networkHosts.length > 0
                  ? inspectedPkg.permissions.networkHosts.join(", ")
                  : "Offline / Zero Network Egress (Seatbelt deny network-outbound)"}
              </p>
            </div>

            <div className="nx-audit-block">
              <h4>
                <KeyRound size={13} aria-hidden="true" focusable="false" /> Vault Secret Envelope
                Bindings
              </h4>
              <p>
                {inspectedPkg.permissions.vaultSecrets.length > 0
                  ? inspectedPkg.permissions.vaultSecrets.join(", ")
                  : "Zero Credentials Requested"}
              </p>
            </div>

            <div className="nx-audit-block">
              <h4>
                {inspectedPkg.riskTier === "l0_safe" ? (
                  <ShieldCheck size={13} aria-hidden="true" focusable="false" />
                ) : (
                  <ShieldAlert size={13} aria-hidden="true" focusable="false" />
                )}{" "}
                Lifecycle Hooks &amp; Append-Only Lazy Mount
              </h4>
              <p>{inspectedPkg.permissions.lifecycleHooks.join(" · ")}</p>
              <p className="nx-subtle">
                Tools mount lazily via `tool_search` Append-Only suffix to preserve 100% KV Prompt
                Cache prefix stability.
              </p>
            </div>
          </aside>
        )}
      </div>
    </div>
  );
};
