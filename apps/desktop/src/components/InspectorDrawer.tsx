import React, { useEffect, useState } from "react";
import {
  Activity,
  ExternalLink,
  FileDiff,
  GitBranch,
  GitFork,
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
import { highlightUnifiedDiffLine } from "../lib/syntaxHighlight";
import { formatStagedBatchLabel } from "../lib/toolPresentation";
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
import {
  GitWorktreePanel,
  type GitWorktreePanelProps,
} from "./GitWorktreePanel";
import {
  type SubAgentGovernanceState,
  SubAgentTreePanel,
  type SubAgentTreeNodeView,
} from "./SubAgentTreePanel";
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
  subAgentTreeNodes?: SubAgentTreeNodeView[];
  subAgentGovernance?: SubAgentGovernanceState;
  subAgentActiveCount?: number;
  subAgentTotalCount?: number;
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
  onMergeWorktree?: GitWorktreePanelProps["onMergeWorktree"];
  onPruneMergedBranches?: GitWorktreePanelProps["onPruneMergedBranches"];
  onPushBranch?: GitWorktreePanelProps["onPushBranch"];
  onOpenPrConsole?: () => void;
  onOpenIssueConsole?: () => void;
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
  onResizePty?: (ptyId: number, rows: number, cols: number) => void;
  getBufferedPtyChunks?: (ptyId: number) => Uint8Array[];
  terminalDockPosition?: "bottom" | "right";
  onRefreshRwi: () => void;
  onEmergencyStopRwi: () => void;
  onRefreshHealth: () => void;
  onRefreshTasks: () => void;
  onKillBackgroundTask: (taskId: string) => Promise<void>;
  onMessageSubAgent: (runId: string, message: string) => Promise<void>;
  onKillSubAgent: (runId: string) => Promise<void>;
  onUpdateSubAgentGovernance?: (next: SubAgentGovernanceState) => Promise<void> | void;
  onKillSubAgentTree?: (runId: string, cascade: boolean) => Promise<void> | void;
  onRefreshSubAgentTree?: () => Promise<void> | void;
  onUpsertAnnotation: (
    text: string,
    weight: number,
    pinned: boolean,
    annotationId?: string | null
  ) => Promise<void>;
  onDeleteAnnotation: (annotationId: string) => Promise<void>;
}

function extractFirstUnifiedDiffLine(unifiedDiff: string): number | undefined {
  const lines = unifiedDiff.split("\n");
  let currentNewLine: number | null = null;
  let firstHunkLine: number | undefined;
  for (const line of lines) {
    const match = line.match(/^@@ -\d+(?:,\d+)? \+(\d+)/);
    if (match) {
      const parsed = Number(match[1]);
      if (Number.isFinite(parsed) && parsed > 0) {
        currentNewLine = parsed;
        if (firstHunkLine === undefined) firstHunkLine = parsed;
      }
      continue;
    }
    if (currentNewLine === null) continue;
    if (line.startsWith("+") && !line.startsWith("+++")) {
      return currentNewLine;
    }
    if (!line.startsWith("-")) {
      currentNewLine += 1;
    }
  }
  return firstHunkLine;
}

const DEFAULT_SUBAGENT_GOVERNANCE: SubAgentGovernanceState = {
  max_depth: 3,
  max_concurrent_per_session: 4,
  max_total_per_session: 16,
};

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
  subAgentTreeNodes = [],
  subAgentGovernance = DEFAULT_SUBAGENT_GOVERNANCE,
  subAgentActiveCount = 0,
  subAgentTotalCount = 0,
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
  onMergeWorktree,
  onPruneMergedBranches,
  onPushBranch,
  onOpenPrConsole,
  onOpenIssueConsole,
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
  onResizePty,
  getBufferedPtyChunks,
  terminalDockPosition = "right",
  onRefreshRwi,
  onEmergencyStopRwi,
  onRefreshHealth,
  onRefreshTasks,
  onKillBackgroundTask,
  onMessageSubAgent,
  onKillSubAgent,
  onUpdateSubAgentGovernance,
  onKillSubAgentTree,
  onRefreshSubAgentTree,
  onUpsertAnnotation,
  onDeleteAnnotation,
}) => {
  const [selectedBatchId, setSelectedBatchId] = useState<string | null>(null);
  const [selectedFilePath, setSelectedFilePath] = useState<string | null>(null);
  const [rightTerminalMounted, setRightTerminalMounted] = useState(false);

  useEffect(() => {
    if (open && activeTab === "terminal" && terminalDockPosition === "right") {
      setRightTerminalMounted(true);
    }
  }, [open, activeTab, terminalDockPosition]);

  const activeBatch =
    stagedBatches.find((b) => b.batch_id === selectedBatchId) ?? stagedBatches[0] ?? null;
  const activeBatchFile =
    activeBatch?.files.find((f) => f.path === selectedFilePath) ?? activeBatch?.files[0] ?? null;
  const activeBatchDiffs = activeBatch
    ? diffs.filter((file) => file.fileKey.startsWith(`${activeBatch.batch_id}:`))
    : [];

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
      id: "subagents",
      label: dict.inspector.tabSubagents,
      shortLabel: dict.topbar.toggleSubagents,
      icon: <GitFork size={12} strokeWidth={1.75} aria-hidden="true" />,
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
      className={`nx-inspector-drawer${open ? "" : " is-collapsed"}`}
      hidden={!open}
      aria-hidden={!open ? true : undefined}
      style={open ? { width: `${widthPx}px`, minWidth: `${widthPx}px` } : { display: "none" }}
      {...axProps("nx-inspector-region-drawer", dict.inspector.regionAria)}
    >
      {open && (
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
      )}

      <div className="nx-inspector-body">
        {open && activeTab === "git" && (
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
            onMergeWorktree={onMergeWorktree}
            onPruneMergedBranches={onPruneMergedBranches}
            onPushBranch={onPushBranch}
            onOpenPrConsole={onOpenPrConsole}
            onOpenIssueConsole={onOpenIssueConsole}
          />
        )}

        {open && activeTab === "artifacts" && (
          <ArtifactsPanel
            dict={dict}
            artifacts={artifacts}
            selectedArtifactId={selectedArtifactId}
            onSelectArtifact={onSelectArtifact}
            onCreateArtifact={onCreateArtifact}
            onOpenHtmlInPreview={onOpenHtmlInPreview}
          />
        )}

        {open && activeTab === "preview" &&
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

        {open && activeTab === "diff" && (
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
                        <span>
                          {formatStagedBatchLabel(
                            b.label,
                            b.files.length === 1
                              ? b.files[0].path.split(/[\\/]/).pop() || b.files[0].path
                              : b.files.length > 1
                                ? `${b.files.length} files`
                                : b.batch_id
                          )}
                        </span>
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
                      const firstLine = extractFirstUnifiedDiffLine(f.unified_diff);
                      return (
                        <div
                          key={f.path}
                          className={`nx-batch-file-row ${active ? "is-selected" : ""}`}
                        >
                          <button
                            type="button"
                            className="nx-batch-file-select-btn"
                            style={{
                              display: "inline-flex",
                              alignItems: "center",
                              justifyContent: "space-between",
                              gap: "8px",
                              flex: 1,
                              minWidth: 0,
                              border: "none",
                              background: "transparent",
                              color: "inherit",
                              padding: 0,
                              cursor: "pointer",
                              textAlign: "left",
                            }}
                            title={
                              onOpenFilePreview
                                ? dict.canvas.openFilePreviewAria(f.path, firstLine)
                                : f.path
                            }
                            onClick={() => {
                              setSelectedFilePath(f.path);
                              onOpenFilePreview?.(f.path, firstLine);
                            }}
                          >
                            <span className="nx-mono-path">{f.path}</span>
                            <span className="nx-batch-file-stats">
                              <span className="nx-diff-stat-add">+{f.added_lines}</span>
                              <span className="nx-diff-stat-del">-{f.removed_lines}</span>
                            </span>
                          </button>
                        </div>
                      );
                    })}
                  </div>
                )}

                {/* Single Crisp Diff Viewer: interactive hunk viewer when available, else color-coded unified diff */}
                {activeBatchDiffs.length > 0 ? (
                  <VirtualizedDiffPanel
                    dict={dict}
                    files={
                      activeBatchFile &&
                      activeBatchDiffs.some((file) => file.path === activeBatchFile.path)
                        ? activeBatchDiffs.filter((file) => file.path === activeBatchFile.path)
                        : activeBatchDiffs
                    }
                    onHunkDecision={onHunkDecision}
                    onOpenFilePreview={onOpenFilePreview}
                  />
                ) : (
                  activeBatchFile && (
                    <div className="nx-batch-diff-viewer">
                      <div className="nx-batch-diff-file-head">
                        {onOpenFilePreview ? (
                          <button
                            type="button"
                            className="nx-diff-file-path-btn"
                            style={{
                              display: "inline-flex",
                              alignItems: "center",
                              gap: "5px",
                              border: "none",
                              background: "transparent",
                              color: "inherit",
                              padding: 0,
                              cursor: "pointer",
                              minWidth: 0,
                            }}
                            title={dict.canvas.openFilePreviewAria(
                              activeBatchFile.path,
                              extractFirstUnifiedDiffLine(activeBatchFile.unified_diff)
                            )}
                            onClick={() =>
                              onOpenFilePreview(
                                activeBatchFile.path,
                                extractFirstUnifiedDiffLine(activeBatchFile.unified_diff)
                              )
                            }
                          >
                            <code className="nx-mono-path">{activeBatchFile.path}</code>
                            <ExternalLink size={11} strokeWidth={1.85} aria-hidden="true" />
                          </button>
                        ) : (
                          <code className="nx-mono-path">{activeBatchFile.path}</code>
                        )}
                        <span className="nx-rwi-mono">
                          {activeBatchFile.before_sha256
                            ? `${activeBatchFile.before_sha256.slice(0, 8)} → `
                            : ""}
                          {activeBatchFile.after_sha256?.slice(0, 8) ?? "deleted"}
                        </span>
                      </div>
                      <pre className="nx-unified-diff-pre">
                        {activeBatchFile.unified_diff.split("\n").map((line, i) => {
                          const highlighted = highlightUnifiedDiffLine(line, activeBatchFile.path);
                          const cls = highlighted.kind === "add"
                            ? "is-add"
                            : highlighted.kind === "del"
                              ? "is-del"
                              : highlighted.kind === "hunk"
                                ? "is-hunk"
                                : highlighted.kind === "meta"
                                  ? "is-meta"
                                  : "is-ctx";
                          return (
                            <div key={i} className={`nx-udiff-line ${cls}`}>
                              <span className="nx-diff-prefix" aria-hidden="true">{highlighted.kind === "add" || highlighted.kind === "del" || highlighted.kind === "context" ? highlighted.prefix : ""}</span>
                              <code className="nx-diff-line-content">{highlighted.highlightedContent || " "}</code>
                            </div>
                          );
                        })}
                      </pre>
                    </div>
                  )
                )}
              </>
            ) : (
              <VirtualizedDiffPanel
                dict={dict}
                files={diffs}
                onHunkDecision={onHunkDecision}
                onOpenFilePreview={onOpenFilePreview}
              />
            )}
          </div>
        )}

        {/* Lazily mount right-docked XtermTerminalPanel on first open, then keep alive via CSS hide across tab switches and drawer collapses */}
        {terminalDockPosition === "right" &&
          ((open && activeTab === "terminal") || rightTerminalMounted) && (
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
            onResizePty={onResizePty}
            getBufferedChunks={getBufferedPtyChunks}
            dockPosition="right"
            onToggleDock={onToggleTerminalDock}
            visible={open && activeTab === "terminal"}
          />
        )}

        {open && activeTab === "subagents" && (
          <SubAgentTreePanel
            dict={dict}
            nodes={subAgentTreeNodes}
            governance={subAgentGovernance}
            activeCount={subAgentActiveCount}
            totalCount={subAgentTotalCount}
            onUpdateGovernance={async (next) => {
              await onUpdateSubAgentGovernance?.(next);
            }}
            onKillNode={async (runId, cascade) => {
              if (onKillSubAgentTree) {
                await onKillSubAgentTree(runId, cascade);
              } else {
                await onKillSubAgent(runId);
              }
            }}
            onMessageNode={onMessageSubAgent}
            onRefresh={onRefreshSubAgentTree}
          />
        )}

        {open && activeTab === "rwi" && (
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

        {open && activeTab === "trace" && (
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
