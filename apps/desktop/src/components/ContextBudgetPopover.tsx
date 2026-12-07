import React, { useEffect, useState } from "react";
import { Coins, FileText, Gauge, Minimize2, Sparkles, X } from "lucide-react";
import { axProps } from "../lib/axContract";
import { MODEL_OPTIONS, type Dictionary } from "../lib/i18n";
import { nexusBridge } from "../lib/tauriBridge";
import type { ContextWindowBreakdown, ModelOptionSchema, SessionCostSummary } from "../lib/wireProtocol";
import { GlassSelect } from "./GlassSelect";

export interface ContextBudgetPopoverProps {
  open: boolean;
  dict: Dictionary;
  breakdown: ContextWindowBreakdown | null;
  cost: SessionCostSummary | null;
  selectedModel: string;
  onClose: () => void;
  onCompact: () => Promise<void>;
  onSwitchModel: (modelId: string) => Promise<void>;
  availableModels?: ModelOptionSchema[];
}

export const ContextBudgetPopover: React.FC<ContextBudgetPopoverProps> = ({
  open,
  dict,
  breakdown,
  cost,
  selectedModel,
  onClose,
  onCompact,
  onSwitchModel,
  availableModels = [],
}) => {
  const [compacting, setCompacting] = useState(false);
  const [bridgeModels, setBridgeModels] = useState<ModelOptionSchema[]>([]);

  useEffect(() => {
    if (!open || availableModels.length > 0) return;
    void nexusBridge.listAvailableModels(false).then((result) => setBridgeModels(result.items)).catch(() => setBridgeModels([]));
  }, [availableModels, open]);

  if (!open) return null;

  const hasTelemetry = breakdown !== null && breakdown !== undefined;
  const modelId = breakdown?.model_id || selectedModel;
  const catalogModels = availableModels.length > 0 ? availableModels : bridgeModels;
  const modelMeta = catalogModels.find((model) => model.model_id === modelId) ?? MODEL_OPTIONS.find((model) => model.id === modelId);
  const modelDisplayName = modelMeta && "model_id" in modelMeta
    ? modelMeta.display_name ?? modelMeta.model_id
    : modelMeta?.label;
  const maxTokens = Math.max(1, breakdown?.max_context_tokens ?? (modelMeta && "context_window" in modelMeta ? modelMeta.context_window : 200_000));
  const sysTokens = breakdown?.system_prompt_tokens ?? 0;
  const instructionsEstimate =
    (breakdown?.instruction_sources?.length ?? 0) > 0
      ? Math.round(sysTokens * 0.35)
      : 0;
  const baseSystemTokens = Math.max(0, sysTokens - instructionsEstimate);
  const toolsTokens = breakdown?.tools_and_mcp_tokens ?? 0;
  const memoryTokens =
    (breakdown?.pinned_and_annotations_tokens ?? 0) +
    (breakdown?.skills_and_memory_tokens ?? 0);
  const historyTokens = breakdown?.conversation_history_tokens ?? 0;
  const attachmentsAndOutputsTokens = breakdown?.tool_outputs_tokens ?? 0;
  const reservedTokens = breakdown?.reserved_output_headroom ?? 0;

  const totalAccounted = hasTelemetry
    ? (breakdown.total_used_tokens ??
      baseSystemTokens +
        instructionsEstimate +
        toolsTokens +
        memoryTokens +
        historyTokens +
        attachmentsAndOutputsTokens)
    : 0;
  const pct = hasTelemetry
    ? (breakdown.utilization_pct ??
      Number((((totalAccounted + reservedTokens) / maxTokens) * 100).toFixed(1)))
    : 0;

  const buckets = [
    { key: "system", label: dict.v3.contextBucketSystem, tokens: baseSystemTokens, tone: "tone-sys" },
    {
      key: "instructions",
      label: dict.v3.contextBucketInstructions,
      tokens: instructionsEstimate,
      tone: "tone-inst",
    },
    { key: "tools", label: dict.v3.contextBucketTools, tokens: toolsTokens, tone: "tone-tools" },
    { key: "memory", label: dict.v3.contextBucketMemory, tokens: memoryTokens, tone: "tone-mem" },
    { key: "history", label: dict.v3.contextBucketHistory, tokens: historyTokens, tone: "tone-hist" },
    {
      key: "attachments",
      label: dict.v3.contextBucketAttachments,
      tokens: attachmentsAndOutputsTokens,
      tone: "tone-att",
    },
    {
      key: "reserved",
      label: dict.v3.contextBucketReserved,
      tokens: reservedTokens,
      tone: "tone-res",
    },
  ];

  const handleCompact = async () => {
    setCompacting(true);
    try {
      await onCompact();
    } finally {
      setCompacting(false);
    }
  };

  return (
    <section
      className="nx-context-popover"
      {...axProps("nx-topbar-popover-context", dict.v3.contextTitle)}
    >
      <header className="nx-context-popover-head">
        <div className="nx-context-popover-title">
          <Gauge size={14} strokeWidth={1.8} aria-hidden="true" />
          <span>{dict.v3.contextTitle}</span>
        </div>
        <div className="nx-context-popover-head-right">
          <span className="nx-rwi-pill is-muted">
            {dict.v3.contextEpochBadge(breakdown?.compaction_epoch ?? 0)}
          </span>
          <button
            type="button"
            className="nx-icon-btn"
            onClick={onClose}
            {...axProps("nx-context-btn-close", dict.inspector.closeAria)}
          >
            <X size={13} strokeWidth={1.8} aria-hidden="true" />
          </button>
        </div>
      </header>

      <div className="nx-context-meter-wrap">
        <div className="nx-context-meter-meta">
          <span className="nx-rwi-mono" title={modelId}>{modelDisplayName || modelId}</span>
          <span className="nx-rwi-mono">
            {totalAccounted.toLocaleString()} / {maxTokens.toLocaleString()} ({pct.toFixed(1)}%)
          </span>
        </div>
        <div className="nx-context-bar" role="progressbar" aria-valuenow={Math.min(100, Math.round(pct))} aria-valuemin={0} aria-valuemax={100}>
          {buckets.map((b) => {
            const widthPct = Math.min(100, (b.tokens / maxTokens) * 100);
            if (widthPct <= 0) return null;
            return (
              <span
                key={b.key}
                className={`nx-context-bar-seg ${b.tone}`}
                style={{ width: `${Math.max(1.2, widthPct)}%` }}
                title={`${b.label}: ${b.tokens.toLocaleString()}`}
              />
            );
          })}
        </div>
        {!hasTelemetry && (
          <p className="nx-rwi-muted" style={{ margin: "6px 0 0", fontSize: 11 }}>
            {dict.v3.contextWaitingTelemetry}
          </p>
        )}
      </div>

      <ul className="nx-context-bucket-list">
        {buckets.map((b) => (
          <li key={b.key} className="nx-context-bucket-row">
            <span className="nx-context-bucket-ident">
              <span className={`nx-context-dot ${b.tone}`} aria-hidden="true" />
              <span>{b.label}</span>
            </span>
            <span className="nx-rwi-mono">{b.tokens.toLocaleString()}</span>
          </li>
        ))}
      </ul>

      {breakdown && breakdown.instruction_sources.length > 0 && (
        <div className="nx-context-sources">
          <div className="nx-context-subhead">
            <FileText size={11} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.v3.contextInstructionsHeading}</span>
          </div>
          <div className="nx-context-source-chips">
            {breakdown.instruction_sources.map((src) => (
              <span key={src} className="nx-inline-file-chip nx-mono-path">
                {src}
              </span>
            ))}
          </div>
        </div>
      )}

      {cost && (
        <div className="nx-context-cost-card">
          <div className="nx-context-subhead">
            <Coins size={11} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.v3.contextCostHeading}</span>
          </div>
          <div className="nx-context-cost-grid">
            <span>In: {cost.total_input_tokens.toLocaleString()}</span>
            <span>Out: {cost.total_output_tokens.toLocaleString()}</span>
            <span>Cache: {cost.total_cache_read_tokens.toLocaleString()}</span>
            <strong className="nx-rwi-mono">${cost.estimated_cost_usd.toFixed(4)}</strong>
          </div>
        </div>
      )}

      <footer className="nx-context-popover-actions">
        <div className="nx-context-model-row">
          <label htmlFor="nx-context-select-model" className="nx-context-subhead">
            <Sparkles size={11} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.v3.contextSwitchModelLabel}</span>
          </label>
          <GlassSelect
            className="nx-model-select"
            size="sm"
            value={modelId}
            options={(catalogModels.length > 0 ? catalogModels.map((opt) => ({
              value: opt.model_id,
              label: `${opt.display_name ?? opt.model_id} · ${opt.owned_by ?? opt.provider}`,
            })) : MODEL_OPTIONS.map((opt) => ({ value: opt.id, label: opt.label })))}
            onChange={(next) => void onSwitchModel(next)}
            {...axProps("nx-context-select-model", dict.v3.contextSwitchModelLabel)}
          />
        </div>

        <button
          type="button"
          className="nx-primary-btn nx-compact-btn"
          disabled={compacting}
          onClick={() => void handleCompact()}
          {...axProps("nx-context-btn-compact", dict.v3.contextCompactBtn)}
        >
          <Minimize2 size={12} strokeWidth={1.8} aria-hidden="true" />
          <span>{compacting ? dict.v3.contextCompactingBtn : dict.v3.contextCompactBtn}</span>
        </button>
      </footer>
    </section>
  );
};
