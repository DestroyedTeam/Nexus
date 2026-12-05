import React, { useState } from "react";
import {
  Activity,
  FileDiff,
  GitBranch,
  Globe,
  Layers,
  MonitorSmartphone,
  OctagonX,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  TerminalSquare,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import type {
  ArtifactKind,
  ArtifactRecord,
  BackgroundTaskSummary,
  ComputerUseSubstrateStatus,
  GitWorkspaceStatus,
  InspectorTab,
  ProviderHealthEntry,
  SessionAnnotation,
  StagedDiffBatchSummary,
  StagedFileDiff,
  SubAgentRunSummary,
} from "../lib/types";
import { ArtifactsPanel } from "./ArtifactsPanel";
import { BuiltinPreviewPanel } from "./BuiltinPreviewPanel";
import { FilePreviewPane } from "./FilePreviewPane";
import { GitWorktreePanel } from "./GitWorktreePanel";
import {
  type GraphTransitionRecord,
  type SubAgentRunRecord,
  TraceHealthPanel,
} from "./TraceHealthPanel";
import { VirtualizedDiffPanel } from "./VirtualizedDiffPanel";
import { type XtermHandle, XtermTerminalPanel } from "./XtermTerminalPanel";

export interface FilePreviewState {
  path: string;
  language: string;
  content: string;
  totalLines: number;
  truncated: boolean;
  targetLine?: number | null;
  loading?: boolean;
  error?: string | null;
}

export interface InspectorDrawerProps {
  open: boolean;
  widthPx: number;
  activeTab: InspectorTab;
  dict: Dictionary;
  resolvedTheme: "dark" | "light";
  artifacts: ArtifactRecord[];
  selectedArtifactId: string | null;
  previewArtifact: ArtifactRecord | null;
  filePreview?: FilePreviewState | null;
  requestedPreviewUrl?: { url: string; nonce: number } | null;
  stagedBatches: StagedDiffBatchSummary[];
  diffs: StagedFileDiff[];
  rwiStatus: ComputerUseSubstrateStatus | null;
  graphTransitions: GraphTransitionRecord[];
  subAgentRuns: SubAgentRunRecord[];
  liveSubAgents: SubAgentRunSummary[];
  backgroundTasks: BackgroundTaskSummary[];
  annotations: SessionAnnotation[];
  providerHealth: ProviderHealthEntry[];
  totalCostUsd: number;
  terminalRef: React.Ref<XtermHandle>;
  terminalTabs: Array<{ ptyId: number; title: string; outputChunks: Uint8Array[] }>;
  activePtyId: number | null;
  gitStatus?: GitWorkspaceStatus | null;
  gitBusy?: boolean;
  activeWorkspaceRoot?: string | null;
  onSelectTab: (tab: InspectorTab) => void;
  onClose: () => void;
  onRefreshGit?: () => void;
  onCheckoutBranch?: (branch: string, create: boolean) => Promise<void>;
  onCreateWorktree?: (
    worktreePath: string,
    branch: string,
    openSession?: boolean
  ) => Promise<void>;
  onRemoveWorktree?: (worktreePath: string) => Promise<void>;
  onStageAndCommit?: (paths: string[], message: string) => Promise<void>;
  onCreateSessionInWorktree?: (worktreePath: string, branch: string | null) => Promise<void>;
  onSelectArtifact: (artifactId: string) => void;
  onCreateArtifact: (
    title: string,
    kind: ArtifactKind,
    language: string | null,
    content: string
  ) => Promise<void>;
  onOpenHtmlInPreview: (artifact: ArtifactRecord) => void;
  onClearPreviewArtifact: () => void;
  onReloadFilePreview?: () => void;
  onCloseFilePreview?: () => void;
  onOpenFilePreview?: (filePath: string, line?: number) => void;
  onOpenUrlPreview?: (url: string) => void;
  onToggleTerminalDock?: () => void;
  onRollbackDiffBatch: (batchId: string) => Promise<void>;
  onHunkDecision: (
    fileKey: string,
    hunkId: string,
    disposition: "accepted" | "rejected"
  ) => void;
  onPtyStdin: (data: string) => void;
  onSelectPty: (ptyId: number) => void;
  onCreatePty: () => void;
  onClosePty: (ptyId: number) => void;
  onRefreshRwi: () => void;
  onEmergencyStopRwi: () => void;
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

export const InspectorDrawer: React.FC<InspectorDrawerProps> = ({
  open,
  widthPx,
  activeTab,
  dict,
  resolvedTheme,
  artifacts,
  selectedArtifactId,
  previewArtifact,
  filePreview = null,
  requestedPreviewUrl = null,
  stagedBatches,
  diffs,
  rwiStatus,
  graphTransitions,
  subAgentRuns,
  liveSubAgents,
  backgroundTasks,
  annotations,
  providerHealth,
  totalCostUsd,
  terminalRef,
  terminalTabs,
  activePtyId,
  gitStatus = null,
  gitBusy = false,
  activeWorkspaceRoot = null,
  onSelectTab,
  onClose,
  onRefreshGit,
  onCheckoutBranch,
  onCreateWorktree,
  onRemoveWorktree,
  onStageAndCommit,
  onCreateSessionInWorktree,
  onSelectArtifact,
  onCreateArtifact,
  onOpenHtmlInPreview,
  onClearPreviewArtifact,
  onReloadFilePreview,
  onCloseFilePreview,
  onOpenFilePreview,
  onOpenUrlPreview,
  onToggleTerminalDock,
  onRollbackDiffBatch,
  onHunkDecision,
  onPtyStdin,
  onSelectPty,
  onCreatePty,
  onClosePty,
  onRefreshRwi,
  onEmergencyStopRwi,
  onRefreshHealth,
  onRefreshTasks,
  onKillBackgroundTask,
  onMessageSubAgent,
  onKillSubAgent,
  onUpsertAnnotation,
  onDeleteAnnotation,
}) => {
  const [selectedBatchId, setSelectedBatchId] = useState<string | null>(null);
  const [selectedFilePath, setSelectedFilePath] = useState<string | null>(null);

  if (!open) {
    return null;
  }

  const activeBatch =
    stagedBatches.find((b) => b.batch_id === selectedBatchId) ?? stagedBatches[0] ?? null;
  const activeBatchFile =
    activeBatch?.files.find((f) => f.path === selectedFilePath) ?? activeBatch?.files[0] ?? null;

  const tabs: ReadonlyArray<{
    id: InspectorTab;
    label: string;
    shortLabel: string;
    icon: React.ReactNode;
  }> = [
    {
      id: "git",
      label: dict.inspector.tabGit,
      shortLabel: dict.topbar.gitCapsuleLabel,
      icon: <GitBranch size={12} strokeWidth={1.85} aria-hidden="true" />,
    },
    {
      id: "diff",
      label: dict.inspector.tabDiff,
      shortLabel: dict.topbar.toggleDiff,
      icon: <FileDiff size={12} strokeWidth={1.75} aria-hidden="true" />,
    },
    {
      id: "terminal",
      label: dict.inspector.tabTerminal,
      shortLabel: dict.topbar.toggleTerminal,
      icon: <TerminalSquare size={12} strokeWidth={1.75} aria-hidden="true" />,
    },
    {
      id: "artifacts",
      label: dict.inspector.tabArtifacts,
      shortLabel: dict.topbar.toggleArtifacts,
      icon: <Layers size={12} strokeWidth={1.75} aria-hidden="true" />,
    },
    {
      id: "preview",
      label: dict.inspector.tabPreview,
      shortLabel: dict.topbar.togglePreview,
      icon: <Globe size={12} strokeWidth={1.75} aria-hidden="true" />,
    },
    {
      id: "rwi",
      label: dict.inspector.tabRwi,
      shortLabel: dict.topbar.toggleRwi,
      icon: <MonitorSmartphone size={12} strokeWidth={1.75} aria-hidden="true" />,
    },
    {
      id: "trace",
      label: dict.inspector.tabTrace,
      shortLabel: dict.topbar.toggleTrace,
      icon: <Activity size={12} strokeWidth={1.75} aria-hidden="true" />,
    },
  ];
  const activeTabLabel = tabs.find((tab) => tab.id === activeTab)?.label ?? dict.inspector.tabGit;

  return (
    <aside
      className="nx-inspector-drawer"
      style={{ width: `${widthPx}px`, minWidth: `${widthPx}px` }}
      {...axProps("nx-inspector-region-drawer", dict.inspector.regionAria)}
    >
      <header className="nx-inspector-header">
        <h2 className="nx-inspector-title" style={{ margin: 0, flex: 1, minWidth: 0, fontSize: 12, fontWeight: 600 }}>
          {activeTabLabel}
        </h2>
        <div
          role="tablist"
          className="nx-inspector-tabs"
          {...axProps("nx-inspector-tablist-main", dict.inspector.tablistAria)}
        >
          {tabs.map((tab) => {
            const selected = activeTab === tab.id;
            return (
              <button
                key={tab.id}
                type="button"
                role="tab"
                aria-selected={selected}
                className={`nx-inspector-tab ${selected ? "is-selected" : ""}`}
                onClick={() => onSelectTab(tab.id)}
                {...axProps(`nx-inspector-tab-${tab.id}`, tab.label)}
              >
                {tab.icon}
              </button>
            );
          })}
        </div>

        <button
          type="button"
          className="nx-icon-btn"
          onClick={onClose}
          {...axProps("nx-inspector-btn-close", dict.inspector.closeAria)}
        >
          <X size={14} strokeWidth={1.75} aria-hidden="true" focusable="false" />
        </button>
      </header>

      <div className="nx-inspector-body">
        {activeTab === "git" && (
          <GitWorktreePanel
            dict={dict}
            status={gitStatus}
            busy={gitBusy}
            activeWorkspaceRoot={activeWorkspaceRoot}
            onRefresh={() => onRefreshGit?.()}
            onCheckoutBranch={async (branch, create) => {
              await onCheckoutBranch?.(branch, create);
            }}
            onCreateWorktree={async (worktreePath, branch, openSession) => {
              await onCreateWorktree?.(worktreePath, branch, openSession);
            }}
            onRemoveWorktree={async (worktreePath) => {
              await onRemoveWorktree?.(worktreePath);
            }}
            onStageAndCommit={async (paths, message) => {
              await onStageAndCommit?.(paths, message);
            }}
            onCreateSessionInWorktree={async (worktreePath, branch) => {
              await onCreateSessionInWorktree?.(worktreePath, branch);
            }}
            onOpenDiffTab={() => onSelectTab("diff")}
          />
        )}

        {activeTab === "artifacts" && (
          <ArtifactsPanel
            dict={dict}
            artifacts={artifacts}
            selectedArtifactId={selectedArtifactId}
            onSelectArtifact={onSelectArtifact}
            onCreateArtifact={onCreateArtifact}
            onOpenHtmlInPreview={onOpenHtmlInPreview}
          />
        )}

        {activeTab === "preview" &&
          (filePreview ? (
            <div className="nx-inspector-file-preview-wrap">
              <div className="nx-preview-mode-strip">
                <span className="nx-rwi-pill is-ok">{dict.filePreview.tabFilePreview}</span>
                {onCloseFilePreview && (
                  <button
                    type="button"
                    className="nx-mini-btn"
                    onClick={onCloseFilePreview}
                    {...axProps("nx-preview-btn-back-web", dict.filePreview.backToWebPreview)}
                  >
                    <Globe size={12} strokeWidth={1.8} aria-hidden="true" />
                    <span>{dict.filePreview.backToWebPreview}</span>
                  </button>
                )}
              </div>
              <FilePreviewPane
                dict={dict}
                filePath={filePreview.path}
                content={filePreview.content}
                language={filePreview.language}
                targetLine={filePreview.targetLine ?? null}
                loading={Boolean(filePreview.loading)}
                error={filePreview.error ?? null}
                truncated={filePreview.truncated}
                totalLines={filePreview.totalLines}
                onReload={onReloadFilePreview}
                onClose={onCloseFilePreview}
                onOpenUrlPreview={onOpenUrlPreview}
                onOpenFilePreview={onOpenFilePreview}
              />
            </div>
          ) : (
            <BuiltinPreviewPanel
              dict={dict}
              previewArtifact={previewArtifact}
              requestedUrl={requestedPreviewUrl}
              onClearPreviewArtifact={onClearPreviewArtifact}
            />
          ))}

        {activeTab === "diff" && (
          <div className="nx-diff-2pc-panel" {...axProps("nx-inspector-diff-pane", dict.inspector.tabDiff)}>
            {stagedBatches.length > 0 && activeBatch ? (
              <>
                <div className="nx-batch-selector-bar">
                  <div className="nx-batch-chips">
                    {stagedBatches.map((b) => (
                      <button
                        key={b.batch_id}
                        type="button"
                        className={`nx-artifact-chip ${
                          b.batch_id === activeBatch.batch_id ? "is-selected" : ""
                        }`}
                        onClick={() => {
                          setSelectedBatchId(b.batch_id);
                          setSelectedFilePath(b.files[0]?.path ?? null);
                        }}
                      >
                        <span>{b.label}</span>
                      </button>
                    ))}
                  </div>

                  {activeBatch.rollback_available ? (
                    <button
                      type="button"
                      className="nx-rollback-2pc-btn"
                      onClick={() => void onRollbackDiffBatch(activeBatch.batch_id)}
                      {...axProps(
                        "nx-diff-btn-2pc-rollback",
                        dict.inspector.diffRollbackBatchAria
                      )}
                    >
                      <RotateCcw size={12} strokeWidth={1.8} aria-hidden="true" />
                      <span>{dict.inspector.diffRollbackBatchBtn}</span>
                    </button>
                  ) : (
                    <span className="nx-rwi-pill is-muted">
                      {dict.inspector.diffRolledBackBadge}
                    </span>
                  )}
                </div>

                {/* File Tree Strip */}
                {activeBatch.files.length > 0 && (
                  <div className="nx-batch-file-tree">
                    {activeBatch.files.map((f) => {
                      const active = activeBatchFile?.path === f.path;
                      return (
                        <button
                          key={f.path}
                          type="button"
                          className={`nx-batch-file-row ${active ? "is-selected" : ""}`}
                          onClick={() => setSelectedFilePath(f.path)}
                        >
                          <span className="nx-mono-path">{f.path}</span>
                          <span className="nx-batch-file-stats">
                            <span className="nx-diff-stat-add">+{f.added_lines}</span>
                            <span className="nx-diff-stat-del">-{f.removed_lines}</span>
                          </span>
                        </button>
                      );
                    })}
                  </div>
                )}

                {/* Color-Coded Unified Diff Viewer (+ emerald / - rose) */}
                {activeBatchFile && (
                  <div className="nx-batch-diff-viewer">
                    <div className="nx-batch-diff-file-head">
                      <code className="nx-mono-path">{activeBatchFile.path}</code>
                      <span className="nx-rwi-mono">
                        {activeBatchFile.before_sha256
                          ? `${activeBatchFile.before_sha256.slice(0, 8)} → `
                          : ""}
                        {activeBatchFile.after_sha256?.slice(0, 8) ?? "deleted"}
                      </span>
                    </div>
                    <pre className="nx-unified-diff-pre">
                      {activeBatchFile.unified_diff.split("\n").map((line, i) => {
                        const cls =
                          line.startsWith("+") && !line.startsWith("+++")
                            ? "is-add"
                            : line.startsWith("-") && !line.startsWith("---")
                              ? "is-del"
                              : line.startsWith("@@")
                                ? "is-hunk"
                                : "is-ctx";
                        return (
                          <div key={i} className={`nx-udiff-line ${cls}`}>
                            {line || " "}
                          </div>
                        );
                      })}
                    </pre>
                  </div>
                )}
                {diffs.length > 0 && (
                  <VirtualizedDiffPanel
                    dict={dict}
                    files={diffs.filter((file) => file.fileKey.startsWith(`${activeBatch.batch_id}:`))}
                    onHunkDecision={onHunkDecision}
                  />
                )}
              </>
            ) : (
              <VirtualizedDiffPanel
                dict={dict}
                files={diffs}
                onHunkDecision={onHunkDecision}
              />
            )}
          </div>
        )}

        {activeTab === "terminal" && (
          <XtermTerminalPanel
            dict={dict}
            terminalRef={terminalRef}
            resolvedTheme={resolvedTheme}
            onPtyStdin={onPtyStdin}
            tabs={terminalTabs}
            activePtyId={activePtyId}
            onSelectPty={onSelectPty}
            onCreatePty={onCreatePty}
            onClosePty={onClosePty}
            dockPosition="right"
            onToggleDock={onToggleTerminalDock}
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

        {activeTab === "trace" && (
          <TraceHealthPanel
            dict={dict}
            graphTransitions={graphTransitions}
            subAgentRuns={subAgentRuns}
            liveSubAgents={liveSubAgents}
            backgroundTasks={backgroundTasks}
            annotations={annotations}
            providerHealth={providerHealth}
            totalCostUsd={totalCostUsd}
            onRefreshHealth={onRefreshHealth}
            onRefreshTasks={onRefreshTasks}
            onKillBackgroundTask={onKillBackgroundTask}
            onMessageSubAgent={onMessageSubAgent}
            onKillSubAgent={onKillSubAgent}
            onUpsertAnnotation={onUpsertAnnotation}
            onDeleteAnnotation={onDeleteAnnotation}
          />
        )}
      </div>
    </aside>
  );
};
