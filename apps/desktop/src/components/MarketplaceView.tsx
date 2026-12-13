import React, { useEffect, useMemo, useState } from "react";
import {
  Blocks,
  Play,
  Plus,
  RotateCw,
  Search,
  Server,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import { nexusBridge } from "../lib/tauriBridge";
import type { Dictionary } from "../lib/i18n";
import type {
  ExternalMcpServerConfig,
  McpPromptDescriptor,
  McpResourceDescriptor,
  McpServerStatusSummary,
  PluginStatusSummary,
  SkillSummary,
} from "../lib/wireProtocol";
import { EntityMonogramTile, resolveEntityMonogram } from "./EntityMonogramTile";
import { GlassSelect } from "./GlassSelect";

export interface MarketplaceViewProps {
  open: boolean;
  dict: Dictionary;
  plugins: PluginStatusSummary[];
  skills: SkillSummary[];
  mcpServers: McpServerStatusSummary[];
  mcpResources: McpResourceDescriptor[];
  mcpPrompts: McpPromptDescriptor[];
  onClose: () => void;
  onTogglePlugin: (pluginId: string, enabled: boolean) => Promise<void>;
  onInvokeSkill: (skillId: string) => Promise<void>;
  onUpsertExternalMcp: (config: ExternalMcpServerConfig) => Promise<void>;
  onRestartExternalMcp: (serverId: string) => Promise<void>;
  onRemoveExternalMcp: (serverId: string) => Promise<void>;
}

function parseKeyValuePairs(raw: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const part of raw.split(",")) {
    const trimmed = part.trim();
    if (!trimmed) continue;
    const eq = trimmed.indexOf("=");
    if (eq > 0) {
      out[trimmed.slice(0, eq).trim()] = trimmed.slice(eq + 1).trim();
    }
  }
  return out;
}

export const MarketplaceView: React.FC<MarketplaceViewProps> = ({
  open,
  dict,
  plugins,
  skills,
  mcpServers,
  mcpResources,
  mcpPrompts,
  onClose,
  onTogglePlugin,
  onInvokeSkill,
  onUpsertExternalMcp,
  onRestartExternalMcp,
  onRemoveExternalMcp,
}) => {
  const [query, setQuery] = useState("");
  const [busyId, setBusyId] = useState<string | null>(null);
  const [publicPackages, setPublicPackages] = useState<string[]>([]);
  const [installedPackages, setInstalledPackages] = useState<string[]>([]);

  // Inline External MCP Server Creation Form
  const [addingMcp, setAddingMcp] = useState(false);
  const [serverId, setServerId] = useState("");
  const [transportType, setTransportType] = useState<"stdio" | "streamable_http">("stdio");
  const [command, setCommand] = useState("");
  const [argsText, setArgsText] = useState("");
  const [url, setUrl] = useState("");
  const [envText, setEnvText] = useState("");
  const [description, setDescription] = useState("");

  useEffect(() => {
    if (!open) return;
    const timer = window.setTimeout(() => void nexusBridge.searchPublicMarketplace(query.trim()).then((result) => { if (result.kind === "marketplace_search_results") setPublicPackages(result.package_ids); }).catch(() => setPublicPackages([])), 220);
    return () => window.clearTimeout(timer);
  }, [open, query]);

  const q = query.trim().toLowerCase();
  const filteredPlugins = useMemo(
    () =>
      q
        ? plugins.filter(
            (p) =>
              p.id.toLowerCase().includes(q) ||
              p.description.toLowerCase().includes(q) ||
              p.format.toLowerCase().includes(q)
          )
        : plugins,
    [plugins, q]
  );

  const filteredSkills = useMemo(
    () =>
      q
        ? skills.filter(
            (sk) =>
              sk.id.toLowerCase().includes(q) ||
              sk.name.toLowerCase().includes(q) ||
              sk.description.toLowerCase().includes(q)
          )
        : skills,
    [skills, q]
  );

  const filteredMcp = useMemo(
    () =>
      q
        ? mcpServers.filter(
            (s) =>
              s.name.toLowerCase().includes(q) ||
              s.summary.toLowerCase().includes(q) ||
              s.transport.toLowerCase().includes(q)
          )
        : mcpServers,
    [mcpServers, q]
  );

  if (!open) return null;

  const handleToggle = async (plugin: PluginStatusSummary) => {
    setBusyId(plugin.id);
    try {
      await onTogglePlugin(plugin.id, !plugin.installed);
    } finally {
      setBusyId(null);
    }
  };

  const handleRunSkill = async (skill: SkillSummary) => {
    setBusyId(`skill:${skill.id}`);
    try {
      await onInvokeSkill(skill.id);
    } finally {
      setBusyId(null);
    }
  };

  const handleSaveMcp = async (e: React.FormEvent) => {
    e.preventDefault();
    const cleanId = serverId.trim();
    if (!cleanId) return;
    if (transportType === "stdio" && !command.trim()) return;
    if (transportType === "streamable_http" && !url.trim()) return;

    const config: ExternalMcpServerConfig = {
      server_id: cleanId,
      transport:
        transportType === "stdio"
          ? {
              type: "stdio",
              command: command.trim(),
              args: argsText
                .split(/\s+/)
                .map((a) => a.trim())
                .filter(Boolean),
              env: parseKeyValuePairs(envText),
            }
          : {
              type: "streamable_http",
              url: url.trim(),
              headers: parseKeyValuePairs(envText),
            },
      enabled: true,
      auto_start: true,
      description: description.trim(),
    };

    setBusyId(`mcp:save`);
    try {
      await onUpsertExternalMcp(config);
      setServerId("");
      setCommand("");
      setArgsText("");
      setUrl("");
      setEnvText("");
      setDescription("");
      setAddingMcp(false);
    } finally {
      setBusyId(null);
    }
  };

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
        className="nx-sheet-modal"
        {...axProps("nx-marketplace-dialog-main", dict.marketplace.dialogAria)}
      >
        <header className="nx-sheet-header">
          <div className="nx-sheet-title-wrap">
            <Blocks size={16} strokeWidth={1.75} aria-hidden="true" />
            <div>
              <h2 className="nx-sheet-title">{dict.marketplace.title}</h2>
              <p className="nx-sheet-subtitle">{dict.marketplace.subtitle}</p>
            </div>
          </div>
          <button
            type="button"
            className="nx-icon-btn"
            onClick={onClose}
            {...axProps("nx-marketplace-btn-close", dict.marketplace.closeAria)}
          >
            <X size={16} strokeWidth={1.75} aria-hidden="true" />
          </button>
        </header>

        <div className="nx-sheet-search-bar">
          <Search size={14} strokeWidth={1.75} aria-hidden="true" />
          <input
            type="search"
            value={query}
            placeholder={dict.marketplace.searchPlaceholder}
            className="nx-sheet-search-input"
            onChange={(e) => setQuery(e.target.value)}
            {...axProps("nx-marketplace-input-search", dict.marketplace.searchAria)}
          />
        </div>

        <div className="nx-sheet-scroll">
          <section className="nx-settings-group">
            <h3 className="nx-settings-h3">
              {dict.marketplace.closeAria === "Close Marketplace"
                ? `Public Registry · ${publicPackages.length} results`
                : `公开市场 · ${publicPackages.length} 个结果`}
            </h3>
            {publicPackages.map((id) => {
              const isEn = dict.marketplace.closeAria === "Close Marketplace";
              const installed = installedPackages.includes(id);
              return (
                <div className="nx-mcp-row" key={id}>
                  <span>{id}</span>
                  <div className="nx-mcp-badges">
                    <span className={`nx-rwi-pill ${installed ? "is-ok" : "is-muted"}`}>
                      {installed ? (isEn ? "Installed" : "已启用") : isEn ? "Available" : "未安装"}
                    </span>
                    <button
                      type="button"
                      className={installed ? "nx-secondary-btn" : "nx-primary-btn"}
                      disabled={busyId === id}
                      onClick={() => {
                        setBusyId(id);
                        const action = installed
                          ? nexusBridge.uninstallMarketplacePackage(id)
                          : nexusBridge.installMarketplacePackage(id);
                        void action
                          .then(() =>
                            setInstalledPackages((current) =>
                              installed
                                ? current.filter((item) => item !== id)
                                : [...new Set([...current, id])]
                            )
                          )
                          .finally(() => setBusyId(null));
                      }}
                    >
                      {installed ? (isEn ? "Uninstall" : "卸载") : isEn ? "Install" : "安装"}
                    </button>
                  </div>
                </div>
              );
            })}
          </section>
          {/* 1. Live Executable SKILL.md Catalog */}
          <section className="nx-settings-group">
            <h3 className="nx-settings-h3">
              <Sparkles size={13} strokeWidth={1.75} aria-hidden="true" />{" "}
              {dict.v3.skillsHeading} · {filteredSkills.length}
              {dict.marketplace.closeAria === "Close Marketplace" ? "" : " 项"}
            </h3>
            {filteredSkills.length === 0 ? (
              <p className="nx-rwi-muted">{dict.v3.skillsEmpty}</p>
            ) : (
              <div className="nx-mcp-list">
                {filteredSkills.map((sk) => {
                  const mono = resolveEntityMonogram(sk.id);
                  const slug = sk.id.toLowerCase().replace(/[^a-z0-9-]/g, "-");
                  return (
                    <div key={sk.id} className="nx-mcp-row">
                      <div className="nx-vault-card-ident">
                        <EntityMonogramTile code={mono.code} tone={mono.tone} />
                        <div>
                          <div className="nx-vault-card-title">
                            {sk.name}{" "}
                            <span className="nx-rwi-pill is-muted">{sk.source_format}</span>
                          </div>
                          <div className="nx-policy-desc">{sk.description}</div>
                        </div>
                      </div>
                      <div className="nx-mcp-badges">
                        <button
                          type="button"
                          disabled={busyId === `skill:${sk.id}`}
                          className="nx-primary-btn"
                          onClick={() => void handleRunSkill(sk)}
                          {...axProps(
                            `nx-marketplace-btn-run-skill-${slug}`,
                            `${dict.v3.skillsRunBtn} ${sk.id}`
                          )}
                        >
                          <Play size={11} strokeWidth={2} aria-hidden="true" />
                          <span>
                            {busyId === `skill:${sk.id}`
                              ? dict.v3.skillsRunningBtn
                              : dict.v3.skillsRunBtn}
                          </span>
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </section>

          {/* 2. Plugins Toggle Catalog */}
          <section className="nx-settings-group">
            <h3 className="nx-settings-h3">{dict.marketplace.pluginsHeading}</h3>
            {filteredPlugins.length === 0 ? (
              <p className="nx-rwi-muted">{dict.marketplace.pluginsEmpty}</p>
            ) : (
              <div className="nx-mcp-list">
                {filteredPlugins.map((plg) => {
                  const mono = resolveEntityMonogram(plg.id);
                  const slug = plg.id.toLowerCase().replace(/[^a-z0-9-]/g, "-");
                  return (
                    <div key={plg.id} className="nx-mcp-row">
                      <div className="nx-vault-card-ident">
                        <EntityMonogramTile code={mono.code} tone={mono.tone} />
                        <div>
                          <div className="nx-vault-card-title">
                            {plg.id} <span className="nx-rwi-pill is-muted">{plg.format}</span>
                          </div>
                          <div className="nx-policy-desc">{plg.description}</div>
                        </div>
                      </div>

                      <div className="nx-mcp-badges">
                        <span className={`nx-rwi-pill ${plg.installed ? "is-ok" : "is-muted"}`}>
                          {plg.installed
                            ? dict.marketplace.enabledBadge
                            : dict.marketplace.disabledBadge}
                        </span>
                        <button
                          type="button"
                          disabled={busyId === plg.id}
                          className={plg.installed ? "nx-secondary-btn" : "nx-primary-btn"}
                          onClick={() => void handleToggle(plg)}
                          {...axProps(
                            `nx-marketplace-btn-toggle-${slug}`,
                            `${plg.installed ? dict.marketplace.disableBtn : dict.marketplace.enableBtn} ${plg.id}`
                          )}
                        >
                          {plg.installed
                            ? dict.marketplace.disableBtn
                            : dict.marketplace.enableBtn}
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </section>

          {/* 3. Built-in & External MCP Servers with Live CRUD */}
          <section className="nx-settings-group">
            <div className="nx-mcp-section-head">
              <h3 className="nx-settings-h3">
                <Server size={13} strokeWidth={1.75} aria-hidden="true" />{" "}
                {dict.marketplace.mcpHeading}
              </h3>
              <button
                type="button"
                className="nx-primary-btn"
                onClick={() => setAddingMcp((v) => !v)}
                {...axProps("nx-marketplace-btn-add-mcp", dict.v3.mcpAddBtn)}
              >
                <Plus size={12} strokeWidth={2} aria-hidden="true" />
                <span>{dict.v3.mcpAddBtn}</span>
              </button>
            </div>

            {addingMcp && (
              <form className="nx-mcp-add-form" onSubmit={(e) => void handleSaveMcp(e)}>
                <div className="nx-mcp-form-row">
                  <input
                    type="text"
                    required
                    value={serverId}
                    placeholder={dict.v3.mcpServerIdPlaceholder}
                    className="nx-mcp-form-input"
                    onChange={(e) => setServerId(e.target.value)}
                    {...axProps("nx-marketplace-input-mcp-id", dict.v3.mcpServerIdPlaceholder)}
                  />
                  <GlassSelect
                    value={transportType}
                    aria-label={dict.v3.mcpTransportLabel}
                    className="nx-model-select"
                    size="sm"
                    options={[
                      { value: "stdio", label: dict.v3.mcpTransportStdio },
                      { value: "streamable_http", label: dict.v3.mcpTransportHttp },
                    ]}
                    onChange={(next) =>
                      setTransportType(next as "stdio" | "streamable_http")
                    }
                  />
                </div>

                {transportType === "stdio" ? (
                  <div className="nx-mcp-form-row">
                    <input
                      type="text"
                      required
                      value={command}
                      placeholder={dict.v3.mcpCommandPlaceholder}
                      className="nx-mcp-form-input"
                      onChange={(e) => setCommand(e.target.value)}
                    />
                    <input
                      type="text"
                      value={argsText}
                      placeholder={dict.v3.mcpArgsPlaceholder}
                      className="nx-mcp-form-input"
                      onChange={(e) => setArgsText(e.target.value)}
                    />
                  </div>
                ) : (
                  <div className="nx-mcp-form-row">
                    <input
                      type="url"
                      required
                      value={url}
                      placeholder={dict.v3.mcpUrlPlaceholder}
                      className="nx-mcp-form-input"
                      onChange={(e) => setUrl(e.target.value)}
                    />
                  </div>
                )}

                <div className="nx-mcp-form-row">
                  <input
                    type="text"
                    value={envText}
                    placeholder={dict.v3.mcpEnvPlaceholder}
                    className="nx-mcp-form-input"
                    onChange={(e) => setEnvText(e.target.value)}
                  />
                  <input
                    type="text"
                    value={description}
                    placeholder={dict.v3.mcpDescPlaceholder}
                    className="nx-mcp-form-input"
                    onChange={(e) => setDescription(e.target.value)}
                  />
                </div>

                <div className="nx-mcp-form-actions">
                  <button
                    type="submit"
                    disabled={busyId === "mcp:save"}
                    className="nx-primary-btn"
                  >
                    {dict.v3.mcpSaveBtn}
                  </button>
                  <button
                    type="button"
                    className="nx-secondary-btn"
                    onClick={() => setAddingMcp(false)}
                  >
                    {dict.v3.mcpCancelBtn}
                  </button>
                </div>
              </form>
            )}

            <div className="nx-mcp-list">
              {filteredMcp.map((srv) => {
                const mono = resolveEntityMonogram(srv.name);
                const resCount = mcpResources.filter((r) => r.server_id === srv.name).length;
                const promptCount = mcpPrompts.filter((p) => p.server_id === srv.name).length;
                const isExternal = srv.lazy_tier.includes("external") || !srv.name.startsWith("nexus-");
                return (
                  <div key={srv.name} className="nx-mcp-row">
                    <div className="nx-vault-card-ident">
                      <EntityMonogramTile code={mono.code} tone={mono.tone} />
                      <div>
                        <div className="nx-vault-card-title">
                          {srv.name}{" "}
                          <span className="nx-rwi-pill is-muted">{srv.transport}</span>
                        </div>
                        <div className="nx-policy-desc">{srv.summary}</div>
                      </div>
                    </div>
                    <div className="nx-mcp-badges">
                      <span className="nx-rwi-mono">{dict.marketplace.toolsCount(srv.tool_count)}</span>
                      {resCount > 0 && (
                        <span className="nx-rwi-pill is-muted">
                          {dict.v3.mcpResourcesBadge(resCount)}
                        </span>
                      )}
                      {promptCount > 0 && (
                        <span className="nx-rwi-pill is-muted">
                          {dict.v3.mcpPromptsBadge(promptCount)}
                        </span>
                      )}
                      <span className="nx-rwi-pill is-ok">{srv.status}</span>
                      <button
                        type="button"
                        className="nx-mini-btn"
                        disabled={busyId === `mcp:restart:${srv.name}`}
                        onClick={async () => {
                          setBusyId(`mcp:restart:${srv.name}`);
                          try {
                            await onRestartExternalMcp(srv.name);
                          } finally {
                            setBusyId(null);
                          }
                        }}
                      >
                        <RotateCw size={10} strokeWidth={1.8} aria-hidden="true" />
                        <span>{dict.v3.mcpRestartBtn}</span>
                      </button>
                      {isExternal && (
                        <button
                          type="button"
                          className="nx-mini-btn is-danger"
                          disabled={busyId === `mcp:rm:${srv.name}`}
                          onClick={async () => {
                            setBusyId(`mcp:rm:${srv.name}`);
                            try {
                              await onRemoveExternalMcp(srv.name);
                            } finally {
                              setBusyId(null);
                            }
                          }}
                        >
                          <Trash2 size={10} strokeWidth={1.8} aria-hidden="true" />
                          <span>{dict.v3.mcpRemoveBtn}</span>
                        </button>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          </section>
        </div>
      </dialog>
    </div>
  );
};
