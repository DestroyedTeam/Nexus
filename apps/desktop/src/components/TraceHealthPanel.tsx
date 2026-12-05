import React, { useState } from "react";
import {
  Activity,
  Bot,
  CheckCircle2,
  Clock,
  Pin,
  PinOff,
  RefreshCw,
  Send,
  Square,
  TerminalSquare,
  Trash2,
  XCircle,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import type {
  BackgroundTaskSummary,
  GraphNodeStatus,
  ModelRole,
  ProviderHealthEntry,
  SessionAnnotation,
  SubAgentRunSummary,
} from "../lib/wireProtocol";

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
  status: "running" | "succeeded" | "failed" | string;
  summary?: string;
  duration_ms?: number;
}

export interface TraceHealthPanelProps {
  dict: Dictionary;
  graphTransitions: GraphTransitionRecord[];
  subAgentRuns: SubAgentRunRecord[];
  liveSubAgents: SubAgentRunSummary[];
  backgroundTasks: BackgroundTaskSummary[];
  annotations: SessionAnnotation[];
  providerHealth: ProviderHealthEntry[];
  totalCostUsd: number;
  onRefreshHealth: () => void;
  onRefreshTasks: () => void;
  onKillBackgroundTask: (taskId: string) => Promise<void>;
  onMessageSubAgent: (runId: string, message: string) => Promise<void>;
  onKillSubAgent: (runId: string) => Promise<void>;
  onUpsertAnnotation: (
    text: string,
    weight: number,
    pinned: boolean,
    annotationId?: string | null
  ) => Promise<void>;
  onDeleteAnnotation: (annotationId: string) => Promise<void>;
}

export const TraceHealthPanel: React.FC<TraceHealthPanelProps> = ({
  dict,
  graphTransitions,
  subAgentRuns,
  liveSubAgents,
  backgroundTasks,
  annotations,
  providerHealth,
  totalCostUsd,
  onRefreshHealth,
  onRefreshTasks,
  onKillBackgroundTask,
  onMessageSubAgent,
  onKillSubAgent,
  onUpsertAnnotation,
  onDeleteAnnotation,
}) => {
  const [noteDraft, setNoteDraft] = useState("");
  const [noteWeight, setNoteWeight] = useState(2.0);
  const [subMsgDrafts, setSubMsgDrafts] = useState<Record<string, string>>({});

  // Merge live RPC subagents with event-sourced subagents cleanly
  const mergedSubAgents: SubAgentRunRecord[] = [
    ...liveSubAgents.map((r) => ({
      run_id: r.run_id,
      role: r.role,
      objective: r.objective,
      status: r.status,
      summary: r.summary ?? undefined,
      duration_ms:
        r.finished_at_ms !== null && r.finished_at_ms !== undefined
          ? Math.max(0, r.finished_at_ms - r.started_at_ms)
          : undefined,
    })),
    ...subAgentRuns.filter((evRun) => !liveSubAgents.some((lr) => lr.run_id === evRun.run_id)),
  ];

  const handleAddAnnotation = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = noteDraft.trim();
    if (!trimmed) return;
    setNoteDraft("");
    await onUpsertAnnotation(trimmed, noteWeight, true, null);
  };

  return (
    <div
      className="nx-trace-panel"
      {...axProps("nx-inspector-trace-pane", dict.inspector.tabTrace)}
    >
      {/* 1. Weighted Session Annotations & Pinned Constraints */}
      <section className="nx-trace-section">
        <div className="nx-trace-section-head">
          <span className="nx-trace-section-title">
            <Pin size={13} strokeWidth={1.75} aria-hidden="true" />
            <span>{dict.v3.annotationsHeading}</span>
          </span>
        </div>

        <form className="nx-annotation-form" onSubmit={(e) => void handleAddAnnotation(e)}>
          <input
            type="text"
            value={noteDraft}
            placeholder={dict.v3.annotationsPlaceholder}
            className="nx-annotation-input"
            onChange={(e) => setNoteDraft(e.target.value)}
          />
          <div className="nx-annotation-controls">
            <label className="nx-annotation-weight-label">
              <span>
                {dict.v3.annotationsWeightLabel}: {noteWeight.toFixed(1)}x
              </span>
              <input
                type="range"
                className="nx-uios-range"
                min={0.5}
                max={5.0}
                step={0.5}
                value={noteWeight}
                onChange={(e) => setNoteWeight(Number(e.target.value))}
              />
            </label>
            <button type="submit" disabled={!noteDraft.trim()} className="nx-mini-btn">
              {dict.v3.annotationsAddBtn}
            </button>
          </div>
        </form>

        {annotations.length === 0 ? (
          <p className="nx-rwi-muted">{dict.v3.annotationsEmpty}</p>
        ) : (
          <div className="nx-annotation-list">
            {annotations.map((ann) => (
              <div key={ann.annotation_id} className="nx-annotation-card">
                <div className="nx-annotation-card-top">
                  <span className="nx-rwi-pill is-ok">{ann.weight.toFixed(1)}x</span>
                  <div className="nx-annotation-card-actions">
                    <button
                      type="button"
                      className="nx-mini-btn"
                      onClick={() =>
                        void onUpsertAnnotation(ann.text, ann.weight, !ann.pinned, ann.annotation_id)
                      }
                    >
                      {ann.pinned ? <PinOff size={10} aria-hidden="true" /> : <Pin size={10} aria-hidden="true" />}
                      <span>{ann.pinned ? dict.v3.annotationsUnpinBtn : dict.v3.annotationsPinBtn}</span>
                    </button>
                    <button
                      type="button"
                      className="nx-mini-btn is-danger"
                      onClick={() => void onDeleteAnnotation(ann.annotation_id)}
                    >
                      <Trash2 size={10} aria-hidden="true" />
                      <span>{dict.v3.annotationsDeleteBtn}</span>
                    </button>
                  </div>
                </div>
                <div className="nx-annotation-text">{ann.text}</div>
              </div>
            ))}
          </div>
        )}
      </section>

      {/* 2. Background PTY Tasks */}
      <section className="nx-trace-section">
        <div className="nx-trace-section-head">
          <span className="nx-trace-section-title">
            <TerminalSquare size={13} strokeWidth={1.75} aria-hidden="true" />
            <span>{dict.v3.tasksHeading}</span>
          </span>
          <button type="button" className="nx-mini-btn" onClick={onRefreshTasks}>
            <RefreshCw size={11} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.v3.tasksRefreshBtn}</span>
          </button>
        </div>

        {backgroundTasks.length === 0 ? (
          <p className="nx-rwi-muted">{dict.v3.tasksEmpty}</p>
        ) : (
          <div className="nx-subagent-run-list">
            {backgroundTasks.map((task) => (
              <div key={task.task_id} className="nx-subagent-run-card">
                <div className="nx-subagent-run-top">
                  <code className="nx-tool-name">{task.command}</code>
                  <div className="nx-annotation-card-actions">
                    <span className={`nx-rwi-pill ${task.running ? "is-warn" : "is-muted"}`}>
                      {task.running
                        ? dict.v3.tasksRunning
                        : dict.v3.tasksExited(task.exit_code ?? 0)}
                    </span>
                    {task.running && (
                      <button
                        type="button"
                        className="nx-mini-btn is-danger"
                        onClick={() => void onKillBackgroundTask(task.task_id)}
                      >
                        <Square size={10} aria-hidden="true" />
                        <span>{dict.v3.tasksKillBtn}</span>
                      </button>
                    )}
                  </div>
                </div>
                {task.output_tail && <pre className="nx-tool-io-pre">{task.output_tail}</pre>}
              </div>
            ))}
          </div>
        )}
      </section>

      {/* 3. StateGraph Execution Timeline */}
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

      {/* 4. Async SubAgent Runs (Live Message + Kill) */}
      <section className="nx-trace-section">
        <div className="nx-trace-section-head">
          <span className="nx-trace-section-title">
            <Bot size={13} strokeWidth={1.75} aria-hidden="true" />
            <span>{dict.inspector.traceSubagentsHeading}</span>
          </span>
        </div>

        {mergedSubAgents.length === 0 ? (
          <p className="nx-rwi-muted">{dict.inspector.traceSubagentsEmpty}</p>
        ) : (
          <div className="nx-subagent-run-list">
            {mergedSubAgents.map((run) => {
              const isRunning = run.status === "running" || run.status === "queued";
              const msgDraft = subMsgDrafts[run.run_id] ?? "";
              return (
                <div key={run.run_id} className="nx-subagent-run-card">
                  <div className="nx-subagent-run-top">
                    <span className="nx-rwi-mono">{run.role}</span>
                    <div className="nx-annotation-card-actions">
                      <span
                        className={`nx-rwi-pill ${
                          run.status === "succeeded"
                            ? "is-ok"
                            : run.status === "failed" || run.status === "cancelled"
                              ? "is-danger"
                              : "is-warn"
                        }`}
                      >
                        {run.status}
                        {run.duration_ms !== undefined ? ` · ${run.duration_ms}ms` : ""}
                      </span>
                      {isRunning && (
                        <button
                          type="button"
                          className="nx-mini-btn is-danger"
                          onClick={() => void onKillSubAgent(run.run_id)}
                        >
                          <Square size={10} aria-hidden="true" />
                          <span>{dict.v3.subagentsKillBtn}</span>
                        </button>
                      )}
                    </div>
                  </div>
                  <div className="nx-subagent-run-obj">{run.objective}</div>
                  {run.summary && <div className="nx-subagent-run-sum">{run.summary}</div>}
                  {isRunning && (
                    <form
                      className="nx-subagent-msg-form"
                      onSubmit={(e) => {
                        e.preventDefault();
                        const text = msgDraft.trim();
                        if (!text) return;
                        setSubMsgDrafts((prev) => ({ ...prev, [run.run_id]: "" }));
                        void onMessageSubAgent(run.run_id, text);
                      }}
                    >
                      <input
                        type="text"
                        value={msgDraft}
                        placeholder={dict.v3.subagentsMessagePlaceholder}
                        className="nx-annotation-input"
                        onChange={(e) =>
                          setSubMsgDrafts((prev) => ({ ...prev, [run.run_id]: e.target.value }))
                        }
                      />
                      <button type="submit" disabled={!msgDraft.trim()} className="nx-mini-btn">
                        <Send size={10} aria-hidden="true" />
                        <span>{dict.v3.subagentsSendBtn}</span>
                      </button>
                    </form>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </section>

      {/* 5. Live Provider Health / Cooldown / Circuit Breaker / Token Cost Table */}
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
