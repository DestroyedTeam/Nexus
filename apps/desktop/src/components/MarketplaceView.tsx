import React, { useMemo, useState } from "react";
import { Blocks, Search, Server, X } from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import type { McpServerStatusSummary, PluginStatusSummary } from "../lib/wireProtocol";
import { EntityMonogramTile, resolveEntityMonogram } from "./EntityMonogramTile";

export interface MarketplaceViewProps {
  open: boolean;
  dict: Dictionary;
  plugins: PluginStatusSummary[];
  mcpServers: McpServerStatusSummary[];
  onClose: () => void;
  onTogglePlugin: (pluginId: string, enabled: boolean) => Promise<void>;
}

export const MarketplaceView: React.FC<MarketplaceViewProps> = ({
  open,
  dict,
  plugins,
  mcpServers,
  onClose,
  onTogglePlugin,
}) => {
  const [query, setQuery] = useState("");
  const [busyId, setBusyId] = useState<string | null>(null);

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

          <section className="nx-settings-group">
            <h3 className="nx-settings-h3">
              <Server size={13} strokeWidth={1.75} aria-hidden="true" />{" "}
              {dict.marketplace.mcpHeading}
            </h3>
            <div className="nx-mcp-list">
              {filteredMcp.map((srv) => {
                const mono = resolveEntityMonogram(srv.name);
                return (
                  <div key={srv.name} className="nx-mcp-row">
                    <div className="nx-vault-card-ident">
                      <EntityMonogramTile code={mono.code} tone={mono.tone} />
                      <div>
                        <div className="nx-vault-card-title">{srv.name}</div>
                        <div className="nx-policy-desc">{srv.summary}</div>
                      </div>
                    </div>
                    <div className="nx-mcp-badges">
                      <span className="nx-rwi-mono">{dict.marketplace.toolsCount(srv.tool_count)}</span>
                      <span className="nx-rwi-pill is-ok">{srv.status}</span>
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
