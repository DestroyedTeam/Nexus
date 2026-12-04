import React from "react";
import { Activity, Bot, CheckCircle2, Clock, RefreshCw, XCircle } from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import type { GraphNodeStatus, ModelRole, ProviderHealthEntry } from "../lib/wireProtocol";

export interface GraphTransitionRecord {
  id: string;
  node: string;
  status: GraphNodeStatus;
  attempt: number;
  detail: string | null;
  ledgerSeq: number;
}

export interface SubAgentRunRecord {
  run_id: string;
  role: ModelRole;
  objective: string;
  status: "running" | "succeeded" | "failed";
  summary?: string;
  duration_ms?: number;
}

export interface TraceHealthPanelProps {
  dict: Dictionary;
  graphTransitions: GraphTransitionRecord[];
  subAgentRuns: SubAgentRunRecord[];
  providerHealth: ProviderHealthEntry[];
  totalCostUsd: number;
  onRefreshHealth: () => void;
}

export const TraceHealthPanel: React.FC<TraceHealthPanelProps> = ({
  dict,
  graphTransitions,
  subAgentRuns,
  providerHealth,
  totalCostUsd,
  onRefreshHealth,
}) => {
  return (
    <div
      className="nx-trace-panel"
      {...axProps("nx-inspector-trace-pane", dict.inspector.tabTrace)}
    >
      {/* 1. StateGraph Execution Timeline */}
      <section className="nx-trace-section">
        <div className="nx-trace-section-head">
          <span className="nx-trace-section-title">
            <Activity size={13} strokeWidth={1.75} aria-hidden="true" />
            <span>{dict.inspector.traceGraphHeading}</span>
          </span>
        </div>

        {graphTransitions.length === 0 ? (
          <p className="nx-rwi-muted">{dict.inspector.traceGraphEmpty}</p>
        ) : (
          <ol className="nx-graph-timeline">
            {graphTransitions.map((tr) => (
              <li key={tr.id} className={`nx-graph-step is-${tr.status}`}>
                <span className="nx-graph-dot" aria-hidden="true" />
                <div className="nx-graph-step-body">
                  <div className="nx-graph-step-top">
                    <code className="nx-tool-name">{tr.node}</code>
                    <span className="nx-rwi-pill is-muted">
                      {tr.status} · #{tr.attempt}
                    </span>
                  </div>
                  {tr.detail && <div className="nx-graph-step-detail">{tr.detail}</div>}
                </div>
              </li>
            ))}
          </ol>
        )}
      </section>

      {/* 2. SubAgent Runs */}
      <section className="nx-trace-section">
        <div className="nx-trace-section-head">
          <span className="nx-trace-section-title">
            <Bot size={13} strokeWidth={1.75} aria-hidden="true" />
            <span>{dict.inspector.traceSubagentsHeading}</span>
          </span>
        </div>

        {subAgentRuns.length === 0 ? (
          <p className="nx-rwi-muted">{dict.inspector.traceSubagentsEmpty}</p>
        ) : (
          <div className="nx-subagent-run-list">
            {subAgentRuns.map((run) => (
              <div key={run.run_id} className="nx-subagent-run-card">
                <div className="nx-subagent-run-top">
                  <span className="nx-rwi-mono">{run.role}</span>
                  <span
                    className={`nx-rwi-pill ${
                      run.status === "succeeded"
                        ? "is-ok"
                        : run.status === "failed"
                          ? "is-danger"
                          : "is-warn"
                    }`}
                  >
                    {run.status}
                    {run.duration_ms !== undefined ? ` · ${run.duration_ms}ms` : ""}
                  </span>
                </div>
                <div className="nx-subagent-run-obj">{run.objective}</div>
                {run.summary && <div className="nx-subagent-run-sum">{run.summary}</div>}
              </div>
            ))}
          </div>
        )}
      </section>

      {/* 3. Live Provider Health / Cooldown / Circuit Breaker / Token Cost Table */}
      <section className="nx-trace-section">
        <div className="nx-trace-section-head">
          <span className="nx-trace-section-title">{dict.inspector.traceHealthHeading}</span>
          <div className="nx-trace-health-meta">
            <span className="nx-rwi-mono">
              {dict.inspector.traceTotalCost}: ${totalCostUsd.toFixed(4)}
            </span>
            <button
              type="button"
              className="nx-mini-btn"
              onClick={onRefreshHealth}
              {...axProps("nx-trace-btn-refresh-health", dict.inspector.traceHealthRefresh)}
            >
              <RefreshCw size={11} strokeWidth={1.8} aria-hidden="true" />
              <span>{dict.inspector.traceHealthRefresh}</span>
            </button>
          </div>
        </div>

        {providerHealth.length === 0 ? (
          <p className="nx-rwi-muted">{dict.inspector.traceHealthEmpty}</p>
        ) : (
          <div className="nx-health-table-wrap">
            <table className="nx-health-table">
              <thead>
                <tr>
                  <th>{dict.inspector.traceColModel}</th>
                  <th>{dict.inspector.traceColStatus}</th>
                  <th>{dict.inspector.traceColFailures}</th>
                  <th>{dict.inspector.traceColTokens}</th>
                </tr>
              </thead>
              <tbody>
                {providerHealth.map((h) => (
                  <tr key={`${h.provider_id}-${h.role}-${h.model_id}`}>
                    <td>
                      <div className="nx-health-model">{h.model_id}</div>
                      <div className="nx-health-role">
                        {h.provider_id} · {h.role}
                      </div>
                    </td>
                    <td>
                      {h.in_cooldown ? (
                        <span className="nx-rwi-pill is-warn">
                          <Clock size={10} aria-hidden="true" />
                          <span>{dict.inspector.traceCooldown}</span>
                        </span>
                      ) : h.healthy ? (
                        <span className="nx-rwi-pill is-ok">
                          <CheckCircle2 size={10} aria-hidden="true" />
                          <span>{dict.inspector.traceHealthy}</span>
                        </span>
                      ) : (
                        <span className="nx-rwi-pill is-danger">
                          <XCircle size={10} aria-hidden="true" />
                          <span>{dict.inspector.traceDegraded}</span>
                        </span>
                      )}
                    </td>
                    <td className="nx-rwi-mono">
                      {h.consecutive_failures}
                      {h.cooldown_remaining_ms > 0
                        ? ` · ${Math.ceil(h.cooldown_remaining_ms / 1000)}s`
                        : ""}
                    </td>
                    <td className="nx-rwi-mono">
                      {h.total_input_tokens.toLocaleString()} / {h.total_output_tokens.toLocaleString()}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
    </div>
  );
};
