import React from "react";
import {
  FileDiff,
  MonitorSmartphone,
  OctagonX,
  RefreshCw,
  ShieldCheck,
  TerminalSquare,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import type { ComputerUseSubstrateStatus, StagedFileDiff } from "../lib/wireProtocol";
import type { InspectorTab } from "./TopHeaderBar";
import { VirtualizedDiffPanel } from "./VirtualizedDiffPanel";
import { type XtermHandle, XtermTerminalPanel } from "./XtermTerminalPanel";

export interface InspectorDrawerProps {
  open: boolean;
  activeTab: InspectorTab;
  dict: Dictionary;
  resolvedTheme: "dark" | "light";
  diffs: StagedFileDiff[];
  rwiStatus: ComputerUseSubstrateStatus | null;
  terminalRef: React.Ref<XtermHandle>;
  onSelectTab: (tab: InspectorTab) => void;
  onClose: () => void;
  onHunkDecision: (
    fileKey: string,
    hunkId: string,
    disposition: "accepted" | "rejected"
  ) => void;
  onPtyStdin: (data: string) => void;
  onRefreshRwi: () => void;
  onEmergencyStopRwi: () => void;
}

export const InspectorDrawer: React.FC<InspectorDrawerProps> = ({
  open,
  activeTab,
  dict,
  resolvedTheme,
  diffs,
  rwiStatus,
  terminalRef,
  onSelectTab,
  onClose,
  onHunkDecision,
  onPtyStdin,
  onRefreshRwi,
  onEmergencyStopRwi,
}) => {
  if (!open) {
    return null;
  }

  return (
    <aside
      className="nx-inspector-drawer"
      {...axProps("nx-inspector-region-drawer", dict.inspector.regionAria)}
    >
      <header className="nx-inspector-header">
        <div
          role="tablist"
          className="nx-inspector-tabs"
          {...axProps("nx-inspector-tablist-main", dict.inspector.tablistAria)}
        >
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === "diff"}
            className={`nx-inspector-tab ${activeTab === "diff" ? "is-selected" : ""}`}
            onClick={() => onSelectTab("diff")}
            {...axProps("nx-inspector-tab-diff", dict.inspector.tabDiff)}
          >
            <FileDiff size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.inspector.tabDiff}</span>
          </button>

          <button
            type="button"
            role="tab"
            aria-selected={activeTab === "terminal"}
            className={`nx-inspector-tab ${activeTab === "terminal" ? "is-selected" : ""}`}
            onClick={() => onSelectTab("terminal")}
            {...axProps("nx-inspector-tab-terminal", dict.inspector.tabTerminal)}
          >
            <TerminalSquare size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.inspector.tabTerminal}</span>
          </button>

          <button
            type="button"
            role="tab"
            aria-selected={activeTab === "rwi"}
            className={`nx-inspector-tab ${activeTab === "rwi" ? "is-selected" : ""}`}
            onClick={() => onSelectTab("rwi")}
            {...axProps("nx-inspector-tab-rwi", dict.inspector.tabRwi)}
          >
            <MonitorSmartphone size={13} strokeWidth={1.75} aria-hidden="true" focusable="false" />
            <span>{dict.inspector.tabRwi}</span>
          </button>
        </div>

        <button
          type="button"
          className="nx-icon-btn"
          onClick={onClose}
          {...axProps("nx-inspector-btn-close", dict.inspector.closeAria)}
        >
          <X size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />
        </button>
      </header>

      <div className="nx-inspector-body">
        {activeTab === "diff" && (
          <VirtualizedDiffPanel
            dict={dict}
            files={diffs}
            onHunkDecision={onHunkDecision}
          />
        )}

        {activeTab === "terminal" && (
          <XtermTerminalPanel
            dict={dict}
            terminalRef={terminalRef}
            resolvedTheme={resolvedTheme}
            onPtyStdin={onPtyStdin}
          />
        )}

        {activeTab === "rwi" && (
          <div className="nx-rwi-panel">
            <div className="nx-rwi-panel-head">
              <span className="nx-rwi-panel-title">{dict.inspector.rwiHeaderTitle}</span>
              <button
                type="button"
                className="nx-mini-btn"
                onClick={onRefreshRwi}
                {...axProps("nx-rwi-btn-refresh", dict.inspector.rwiRefreshAria)}
              >
                <RefreshCw size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                <span>{dict.inspector.rwiRefresh}</span>
              </button>
            </div>

            <div className="nx-rwi-kv-card">
              <div className="nx-rwi-kv-row">
                <span className="nx-rwi-kv-label">{dict.inspector.rwiStatusBinary}</span>
                <span
                  className={`nx-rwi-pill ${rwiStatus?.rwi_binary_found ? "is-ok" : "is-muted"}`}
                >
                  {rwiStatus?.rwi_binary_found ? dict.inspector.rwiFound : dict.inspector.rwiMissing}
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
                <span className="nx-rwi-kv-label">{dict.inspector.rwiStatusVersion}</span>
                <span className="nx-rwi-mono">{rwiStatus?.rwi_version ?? "—"}</span>
              </div>
              <div className="nx-rwi-kv-row">
                <span className="nx-rwi-kv-label">{dict.inspector.rwiStatusTools}</span>
                <span className="nx-rwi-mono">{rwiStatus?.tool_count ?? 0}</span>
              </div>
              <div className="nx-rwi-kv-row">
                <span className="nx-rwi-kv-label">{dict.inspector.rwiStatusTamperLock}</span>
                <span className="nx-rwi-pill is-ok">
                  <ShieldCheck size={11} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                  <span>
                    {rwiStatus?.self_tamper_lock !== false
                      ? dict.inspector.rwiActive
                      : dict.inspector.rwiInactive}
                  </span>
                </span>
              </div>
            </div>

            <div className="nx-rwi-section">
              <h3 className="nx-rwi-section-title">{dict.inspector.rwiPairedDevices}</h3>
              {rwiStatus && rwiStatus.paired_devices.length > 0 ? (
                <ul className="nx-rwi-chip-list">
                  {rwiStatus.paired_devices.map((dev) => (
                    <li key={dev} className="nx-rwi-chip">
                      {dev}
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="nx-rwi-muted">{dict.inspector.rwiNoPairedDevices}</p>
              )}
            </div>

            <div className="nx-rwi-section">
              <h3 className="nx-rwi-section-title">{dict.inspector.rwiActiveLeases}</h3>
              {rwiStatus && rwiStatus.active_leases.length > 0 ? (
                <ul className="nx-rwi-chip-list">
                  {rwiStatus.active_leases.map((lease) => (
                    <li key={lease} className="nx-rwi-chip is-active">
                      {lease}
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="nx-rwi-muted">{dict.inspector.rwiNoActiveLeases}</p>
              )}
            </div>

            <p className="nx-rwi-policy-note">{dict.inspector.rwiPolicyNote}</p>

            <button
              type="button"
              className="nx-emergency-stop-btn"
              onClick={onEmergencyStopRwi}
              {...axProps("nx-rwi-btn-emergency-stop", dict.inspector.rwiEmergencyStopAria)}
            >
              <OctagonX size={15} strokeWidth={1.75} aria-hidden="true" focusable="false" />
              <span>{dict.inspector.rwiEmergencyStopBtn}</span>
            </button>
          </div>
        )}
      </div>
    </aside>
  );
};
