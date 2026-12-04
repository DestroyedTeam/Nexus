import React from "react";
import {
  CheckCircle2,
  ChevronRight,
  Cpu,
  GitFork,
  Loader2,
  PauseCircle,
  ShieldCheck,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { StateGraphNodeItem } from "../data/workbenchCatalog";

export interface StateGraphBarProps {
  nodes: StateGraphNodeItem[];
  selectedNodeKey: string | null;
  onSelectNode: (key: string | null) => void;
  onForkCheckpoint: (superstep: number) => void;
}

export const StateGraphBar: React.FC<StateGraphBarProps> = ({
  nodes,
  selectedNodeKey,
  onSelectNode,
  onForkCheckpoint,
}) => {
  const activeNode = nodes.find((n) => n.key === selectedNodeKey) ?? null;

  return (
    <section
      role="region"
      className="nx-graph-strip"
      {...axProps(
        "nx-graph-region-topology",
        "Interactive StateGraph Execution Topology and Idempotent Effect Ledger"
      )}
    >
      <div className="nx-graph-row">
        <div className="nx-graph-mode-badge">
          <Cpu size={13} aria-hidden="true" focusable="false" />
          <span>StateGraph · Fast-Loop ⇄ FanOut</span>
        </div>

        <div
          role="group"
          className="nx-graph-nodes"
          {...axProps("nx-graph-group-nodes", "StateGraph Superstep Nodes")}
        >
          {nodes.map((node, index) => {
            const isSelected = selectedNodeKey === node.key;
            return (
              <React.Fragment key={node.key}>
                {index > 0 && (
                  <ChevronRight
                    size={13}
                    className="nx-graph-arrow"
                    aria-hidden="true"
                    focusable="false"
                  />
                )}
                <button
                  type="button"
                  aria-pressed={isSelected}
                  className={`nx-graph-node-btn status-${node.status} ${
                    isSelected ? "is-selected" : ""
                  }`}
                  onClick={() => onSelectNode(isSelected ? null : node.key)}
                  {...axProps(
                    `nx-graph-btn-node-${node.key}`,
                    `StateGraph node ${node.label}, superstep ${node.superstep}, status ${node.status}, latency ${node.latencyMs}ms`
                  )}
                >
                  {node.status === "running" ? (
                    <Loader2
                      size={12}
                      className="nx-spin"
                      aria-hidden="true"
                      focusable="false"
                    />
                  ) : node.status === "interrupted" ? (
                    <PauseCircle size={12} aria-hidden="true" focusable="false" />
                  ) : (
                    <CheckCircle2 size={12} aria-hidden="true" focusable="false" />
                  )}
                  <span className="nx-node-step">S{node.superstep}</span>
                  <span className="nx-node-label">{node.label}</span>
                  <span className="nx-node-ms">{node.latencyMs}ms</span>
                </button>
              </React.Fragment>
            );
          })}
        </div>
      </div>

      {activeNode && (
        <div
          role="region"
          className="nx-graph-inspector"
          {...axProps(
            "nx-graph-region-inspector",
            `Superstep ${activeNode.superstep} EffectIntent Inspector`
          )}
        >
          <div className="nx-graph-inspector-main">
            <div className="nx-inspector-badges">
              <span className="nx-mono-tag">tool: {activeNode.effectTool}</span>
              <span className="nx-mono-tag">key: {activeNode.idempotencyKey}</span>
              <span className="nx-mono-tag">
                {activeNode.preBlake3} → {activeNode.postBlake3}
              </span>
              {activeNode.goalVerified && (
                <span className="nx-verified-pill">
                  <ShieldCheck size={12} aria-hidden="true" focusable="false" />
                  goal_verified = true
                </span>
              )}
            </div>
            <p className="nx-inspector-desc">{activeNode.detail}</p>
          </div>
          <button
            type="button"
            className="nx-secondary-btn"
            onClick={() => onForkCheckpoint(activeNode.superstep)}
            {...axProps(
              "nx-graph-btn-fork-checkpoint",
              `Time-Travel Fork Session from Superstep ${activeNode.superstep}`
            )}
          >
            <GitFork size={13} aria-hidden="true" focusable="false" />
            <span>Time-Travel Fork S{activeNode.superstep}</span>
          </button>
        </div>
      )}
    </section>
  );
};
