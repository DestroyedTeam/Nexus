import React, { useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  ArrowUpFromLine,
  Check,
  ChevronDown,
  ChevronRight,
  CircleDot,
  FileDiff,
  FolderGit2,
  GitBranch,
  GitCommitHorizontal,
  GitMerge,
  GitPullRequest,
  Loader2,
  MessageSquarePlus,
  Plus,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  Trash2,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import { useWkWebViewImeGuard } from "../lib/imeGuard";
import type { GitChangedFile, GitWorkspaceStatus } from "../lib/wireProtocol";
import { GlassSelect } from "./GlassSelect";

export interface GitMergeWorktreeOptions {
  targetBranch?: string;
  deleteAfterMerge?: boolean;
}

export interface GitMergeWorktreeResult {
  merged: boolean;
  targetBranch?: string;
  sourceBranch?: string;
  conflicts: string[];
  rolledBack?: boolean;
  worktreeRemoved?: boolean;
  branchDeleted?: boolean;
  message?: string;
}

export interface GitPruneBranchesResult {
  dryRun: boolean;
  mergedBranches: string[];
  activeUnmergedBranches?: string[];
  prunedBranches?: string[];
  prunedWorktrees?: string[];
  message?: string;
}

export interface GitPushBranchResult {
  pushed: boolean;
  branch?: string;
  remote?: string;
  message?: string;
}

export interface GitWorktreePanelProps {
  dict: Dictionary;
  status: GitWorkspaceStatus | null;
  busy?: boolean;
  activeWorkspaceRoot?: string | null;
  onRefresh: () => void;
  onCheckoutBranch: (branch: string, create: boolean) => Promise<void>;
  onCreateWorktree: (
    worktreePath: string,
    branch: string,
    openSession?: boolean
  ) => Promise<void>;
  onRemoveWorktree: (worktreePath: string) => Promise<void>;
  onStageAndCommit: (paths: string[], message: string) => Promise<void>;
  onCreateSessionInWorktree: (worktreePath: string, branch: string | null) => Promise<void>;
  onOpenDiffTab: () => void;
  onMergeWorktree?: (
    worktreePath: string,
    sourceBranch: string,
    options?: GitMergeWorktreeOptions
  ) => Promise<GitMergeWorktreeResult | void> | GitMergeWorktreeResult | void;
  onPruneMergedBranches?: (
    dryRun: boolean
  ) => Promise<GitPruneBranchesResult | void> | GitPruneBranchesResult | void;
  onPushBranch?: (
    branch?: string
  ) => Promise<GitPushBranchResult | void> | GitPushBranchResult | void;
  onOpenPrConsole?: () => void;
  onOpenIssueConsole?: () => void;
}

function classifyStatusBadge(file: GitChangedFile): {
  code: string;
  toneClass: "is-modified" | "is-added" | "is-deleted" | "is-untracked";
} {
  const raw = file.status.trim().toLowerCase();
  if (raw === "untracked" || raw === "?" || raw === "??") {
    return { code: "?", toneClass: "is-untracked" };
  }
  if (raw === "added" || raw === "a" || raw === "staged") {
    return { code: "A", toneClass: "is-added" };
  }
  if (raw === "deleted" || raw === "d" || raw === "removed") {
    return { code: "D", toneClass: "is-deleted" };
  }
  if (raw === "renamed" || raw === "r") {
    return { code: "R", toneClass: "is-modified" };
  }
  if (raw === "conflict" || raw === "u" || raw === "uu") {
    return { code: "!", toneClass: "is-deleted" };
  }
  return { code: "M", toneClass: "is-modified" };
}

function deriveWorktreePath(workspaceRoot: string, branch: string): string {
  const cleanRoot = workspaceRoot.replace(/\/+$/, "") || ".";
  const slug =
    branch
      .trim()
      .toLowerCase()
      .replace(/[^a-z0-9._-]+/g, "-")
      .replace(/^-+|-+$/g, "") || "worktree";
  const lastSlash = cleanRoot.lastIndexOf("/");
  if (lastSlash > 0) {
    const parent = cleanRoot.slice(0, lastSlash);
    const repoName = cleanRoot.slice(lastSlash + 1);
    return `${parent}/${repoName}-wt-${slug}`;
  }
  return `${cleanRoot}/.worktrees/${slug}`;
}

export const GitWorktreePanel: React.FC<GitWorktreePanelProps> = ({
  dict,
  status,
  busy = false,
  activeWorkspaceRoot,
  onRefresh,
  onCheckoutBranch,
  onCreateWorktree,
  onRemoveWorktree,
  onStageAndCommit,
  onCreateSessionInWorktree,
  onOpenDiffTab,
  onMergeWorktree,
  onPruneMergedBranches,
  onPushBranch,
  onOpenPrConsole,
  onOpenIssueConsole,
}) => {
  const isEn = dict.language.toggleShort === "EN" || dict.git.refreshBtn === "Refresh";

  const [newBranchOpen, setNewBranchOpen] = useState(false);
  const [newBranchName, setNewBranchName] = useState("");

  const [newWtOpen, setNewWtOpen] = useState(false);
  const [newWtBranch, setNewWtBranch] = useState("");
  const [newWtPath, setNewWtPath] = useState("");
  const [openSessionAfterWt, setOpenSessionAfterWt] = useState(true);

  // Phase 3 Worktree merge state
  const [mergeConfirmPath, setMergeConfirmPath] = useState<string | null>(null);
  const [deleteAfterMerge, setDeleteAfterMerge] = useState(true);
  const [mergingPath, setMergingPath] = useState<string | null>(null);
  const [mergeFeedbackMap, setMergeFeedbackMap] = useState<
    Record<string, GitMergeWorktreeResult>
  >({});

  // Phase 3 Push & Governance state
  const [pushingBranch, setPushingBranch] = useState(false);
  const [pushFeedback, setPushFeedback] = useState<{
    tone: "ok" | "error";
    text: string;
  } | null>(null);

  const [govExpanded, setGovExpanded] = useState(false);
  const [govScanning, setGovScanning] = useState(false);
  const [govPruning, setGovPruning] = useState(false);
  const [prunePreview, setPrunePreview] = useState<GitPruneBranchesResult | null>(null);
  const [pruneFeedback, setPruneFeedback] = useState<{
    tone: "ok" | "error";
    text: string;
  } | null>(null);

  const [selectedPaths, setSelectedPaths] = useState<string[]>([]);
  const [commitMessage, setCommitMessage] = useState("");

  const ime = useWkWebViewImeGuard();

  const changedFilePathsKey = useMemo(
    () => (status?.changed_files ?? []).map((f) => f.path).join("\n"),
    [status?.changed_files]
  );

  // Sync file selection whenever changed_files updates (default: select all changed files)
  useEffect(() => {
    const files = status?.changed_files ?? [];
    setSelectedPaths(files.map((f) => f.path));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [changedFilePathsKey]);

  const handleSubmitNewBranch = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = newBranchName.trim();
    if (!trimmed || busy) return;
    await onCheckoutBranch(trimmed, true);
    setNewBranchName("");
    setNewBranchOpen(false);
  };

  const handleSubmitNewWorktree = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmedBranch = newWtBranch.trim();
    if (!trimmedBranch || busy) return;
    const baseRoot = status?.workspace_root || activeWorkspaceRoot || ".";
    const resolvedPath = newWtPath.trim() || deriveWorktreePath(baseRoot, trimmedBranch);
    await onCreateWorktree(resolvedPath, trimmedBranch, openSessionAfterWt);
    setNewWtBranch("");
    setNewWtPath("");
    setNewWtOpen(false);
  };

  const handleCommit = async () => {
    const msg = commitMessage.trim();
    if (!msg || busy || !status?.changed_files.length) return;
    const targetPaths =
      selectedPaths.length > 0 ? selectedPaths : status.changed_files.map((f) => f.path);
    await onStageAndCommit(targetPaths, msg);
    setCommitMessage("");
  };

  const toggleFileSelection = (path: string) => {
    setSelectedPaths((prev) =>
      prev.includes(path) ? prev.filter((item) => item !== path) : [...prev, path]
    );
  };

  const primaryMainBranch = useMemo(() => {
    const mainWt = status?.worktrees.find((wt) => wt.is_main && wt.branch);
    if (mainWt?.branch) return mainWt.branch;
    const namedMain = status?.branches.find((b) => b.name === "main" || b.name === "master");
    if (namedMain) return namedMain.name;
    return status?.branch || "main";
  }, [status]);

  const handleConfirmMergeWorktree = async (worktreePath: string, sourceBranch: string) => {
    if (!onMergeWorktree || mergingPath) return;
    setMergingPath(worktreePath);
    try {
      const res = await onMergeWorktree(worktreePath, sourceBranch, {
        targetBranch: primaryMainBranch,
        deleteAfterMerge,
      });
      if (res) {
        setMergeFeedbackMap((prev) => ({ ...prev, [worktreePath]: res }));
        if (res.merged && res.conflicts.length === 0) {
          setMergeConfirmPath(null);
        }
      } else {
        setMergeFeedbackMap((prev) => ({
          ...prev,
          [worktreePath]: {
            merged: true,
            sourceBranch,
            targetBranch: primaryMainBranch,
            conflicts: [],
            message: isEn
              ? `Merged ${sourceBranch} into ${primaryMainBranch}.`
              : `已将 ${sourceBranch} 合并至 ${primaryMainBranch}。`,
          },
        }));
        setMergeConfirmPath(null);
      }
    } catch (err) {
      setMergeFeedbackMap((prev) => ({
        ...prev,
        [worktreePath]: {
          merged: false,
          sourceBranch,
          targetBranch: primaryMainBranch,
          conflicts: [],
          rolledBack: true,
          message: err instanceof Error ? err.message : String(err),
        },
      }));
    } finally {
      setMergingPath(null);
    }
  };

  const handlePushCurrentBranch = async () => {
    if (!onPushBranch || pushingBranch || !status?.branch) return;
    setPushingBranch(true);
    setPushFeedback(null);
    try {
      const res = await onPushBranch(status.branch);
      if (res && !res.pushed) {
        setPushFeedback({
          tone: "error",
          text:
            res.message ||
            (isEn ? "Failed to push branch." : "推送当前分支失败。"),
        });
      } else {
        setPushFeedback({
          tone: "ok",
          text:
            res?.message ||
            (isEn
              ? `Pushed ${res?.branch ?? status.branch}`
              : `已推送分支 ${res?.branch ?? status.branch}`),
        });
      }
    } catch (err) {
      setPushFeedback({
        tone: "error",
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setPushingBranch(false);
    }
  };

  const handleScanMergedBranches = async () => {
    if (!onPruneMergedBranches || govScanning) return;
    setGovScanning(true);
    setPruneFeedback(null);
    try {
      const res = await onPruneMergedBranches(true);
      if (res) {
        setPrunePreview(res);
      }
    } catch (err) {
      setPruneFeedback({
        tone: "error",
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setGovScanning(false);
    }
  };

  const handleToggleGovernance = () => {
    const nextOpen = !govExpanded;
    setGovExpanded(nextOpen);
    if (nextOpen && !prunePreview && onPruneMergedBranches) {
      void handleScanMergedBranches();
    }
  };

  const handlePruneExecute = async () => {
    if (!onPruneMergedBranches || govPruning) return;
    setGovPruning(true);
    setPruneFeedback(null);
    try {
      const res = await onPruneMergedBranches(false);
      if (res) {
        setPrunePreview({
          ...res,
          dryRun: true,
          mergedBranches: [],
        });
        const prunedCount = (res.prunedBranches?.length ?? 0) + (res.prunedWorktrees?.length ?? 0);
        setPruneFeedback({
          tone: "ok",
          text:
            res.message ||
            (isEn
              ? `Cleaned ${prunedCount} merged branch/worktree items.`
              : `已完成清理，共移除 ${prunedCount} 项已合并分支/工作树。`),
        });
      } else {
        setPruneFeedback({
          tone: "ok",
          text: isEn ? "Merged branches cleaned." : "已清理已合并分支与 Worktree。",
        });
      }
    } catch (err) {
      setPruneFeedback({
        tone: "error",
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setGovPruning(false);
    }
  };

  if (!status) {
    return (
      <div
        className="nx-git-panel"
        {...axProps("nx-git-region-main", dict.git.regionAria)}
      >
        <div className="nx-git-empty-card">
          <GitBranch size={20} strokeWidth={1.75} aria-hidden="true" />
          <p className="nx-git-empty-sub">{dict.git.loadingText}</p>
          <button
            type="button"
            className="nx-mini-btn"
            disabled={busy}
            onClick={onRefresh}
            {...axProps("nx-git-btn-refresh", dict.git.refreshAria)}
          >
            <RefreshCw size={12} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.git.refreshBtn}</span>
          </button>
        </div>
      </div>
    );
  }

  if (!status.is_git_repo) {
    return (
      <div
        className="nx-git-panel"
        {...axProps("nx-git-region-main", dict.git.regionAria)}
      >
        <div className="nx-git-empty-card">
          <FolderGit2 size={22} strokeWidth={1.7} aria-hidden="true" />
          <h3 className="nx-git-empty-title">{dict.git.notRepoTitle}</h3>
          <p className="nx-git-empty-sub">
            {dict.git.notRepoSub(status.workspace_root || activeWorkspaceRoot || ".")}
          </p>
          <button
            type="button"
            className="nx-mini-btn"
            disabled={busy}
            onClick={onRefresh}
            {...axProps("nx-git-btn-refresh", dict.git.refreshAria)}
          >
            <RefreshCw size={12} strokeWidth={1.8} aria-hidden="true" />
            <span>{dict.git.refreshBtn}</span>
          </button>
        </div>
      </div>
    );
  }

  const currentBranch = status.branch || dict.git.detachedHead;
  const totalChanges = status.changed_files.length;
  const allSelected = totalChanges > 0 && selectedPaths.length === totalChanges;
  const effectiveActiveRoot = activeWorkspaceRoot || status.workspace_root;

  const mergedBranchSet = new Set(prunePreview?.mergedBranches ?? []);
  const activeUnmergedBranches =
    prunePreview?.activeUnmergedBranches ??
    status.branches
      .map((b) => b.name)
      .filter((name) => !mergedBranchSet.has(name));
  const mergedPrunableBranches = prunePreview?.mergedBranches ?? [];

  return (
    <div
      className="nx-git-panel"
      {...axProps("nx-git-region-main", dict.git.regionAria)}
    >
      {/* 1. Top Status Summary Header */}
      <div className="nx-git-branch-card">
        <div className="nx-git-branch-row">
          <div className="nx-git-branch-name">
            <GitBranch size={13} strokeWidth={1.9} aria-hidden="true" />
            <span>{currentBranch}</span>
            {status.head_short && (
              <span className="nx-git-head-chip">{status.head_short}</span>
            )}
          </div>

          <div className="nx-git-header-actions">
            {onPushBranch && (
              <button
                type="button"
                className="nx-mini-btn"
                disabled={busy || pushingBranch || !status.branch}
                onClick={() => void handlePushCurrentBranch()}
                title={isEn ? "Push current branch to remote" : "推送当前分支到远程"}
                {...axProps(
                  "nx-git-btn-push-branch",
                  isEn ? "Push current branch" : "推送当前分支"
                )}
              >
                {pushingBranch ? (
                  <Loader2 size={11} className="nx-spin" aria-hidden="true" />
                ) : (
                  <ArrowUpFromLine size={11} strokeWidth={1.85} aria-hidden="true" />
                )}
                <span>{isEn ? "Push" : "推送当前分支"}</span>
              </button>
            )}

            <button
              type="button"
              className={`nx-mini-btn ${busy ? "is-busy" : ""}`}
              disabled={busy}
              onClick={onRefresh}
              title={dict.git.refreshAria}
              {...axProps("nx-git-btn-refresh", dict.git.refreshAria)}
            >
              <RefreshCw size={11} strokeWidth={1.85} aria-hidden="true" />
              <span>{dict.git.refreshBtn}</span>
            </button>
          </div>
        </div>

        <div className="nx-git-sync-badges">
          {!status.is_dirty && totalChanges === 0 ? (
            <span className="nx-rwi-pill is-ok">
              <Check size={10} strokeWidth={2.2} aria-hidden="true" />
              <span>{dict.git.cleanBadge}</span>
            </span>
          ) : (
            <span className="nx-git-dirty-pill">
              {dict.git.dirtySummary(
                status.staged_count,
                status.unstaged_count,
                status.untracked_count
              )}
            </span>
          )}
        </div>

        {pushFeedback && (
          <div
            className={`nx-git-feedback-banner ${
              pushFeedback.tone === "error" ? "is-error" : "is-ok"
            }`}
            role="status"
          >
            {pushFeedback.tone === "error" ? (
              <AlertTriangle size={12} strokeWidth={2} aria-hidden="true" />
            ) : (
              <Check size={12} strokeWidth={2.2} aria-hidden="true" />
            )}
            <span>{pushFeedback.text}</span>
          </div>
        )}

        {(onOpenPrConsole || onOpenIssueConsole) && (
          <div className="nx-git-quick-links">
            {onOpenPrConsole && (
              <button
                type="button"
                className="nx-git-quick-pill"
                onClick={onOpenPrConsole}
                {...axProps("nx-git-btn-open-pr-console", isEn ? "PR Console" : "PR 控制台")}
              >
                <GitPullRequest size={11} strokeWidth={1.9} aria-hidden="true" />
                <span>{isEn ? "PR Console" : "PR 控制台"}</span>
              </button>
            )}
            {onOpenIssueConsole && (
              <button
                type="button"
                className="nx-git-quick-pill"
                onClick={onOpenIssueConsole}
                {...axProps(
                  "nx-git-btn-open-issue-console",
                  isEn ? "Issue Console" : "Issue 控制台"
                )}
              >
                <CircleDot size={11} strokeWidth={1.9} aria-hidden="true" />
                <span>{isEn ? "Issue Console" : "Issue 控制台"}</span>
              </button>
            )}
          </div>
        )}
      </div>

      {/* 2. Branch Switcher & New Branch Section */}
      <section className="nx-git-section">
        <div className="nx-git-section-head">
          <span className="nx-git-section-title">
            <GitBranch size={12} strokeWidth={1.85} aria-hidden="true" />
            <span>{dict.git.branchSectionTitle}</span>
          </span>
          <button
            type="button"
            className="nx-mini-btn"
            disabled={busy}
            onClick={() => setNewBranchOpen((open) => !open)}
            {...axProps("nx-git-btn-toggle-new-branch", dict.git.newBranchToggle)}
          >
            <Plus size={11} strokeWidth={1.9} aria-hidden="true" />
            <span>{dict.git.newBranchToggle.replace(/^\+\s*/, "")}</span>
          </button>
        </div>

        <div className="nx-git-branch-card">
          <GlassSelect
            className="nx-git-select"
            size="sm"
            value={status.branch ?? ""}
            disabled={busy || status.branches.length === 0}
            options={status.branches.map((b) => {
              const syncSuffix =
                b.ahead > 0 || b.behind > 0 ? ` (↑${b.ahead} ↓${b.behind})` : "";
              return {
                value: b.name,
                label: `${b.name}${syncSuffix}`,
              };
            })}
            onChange={(target) => {
              if (target && target !== status.branch) {
                void onCheckoutBranch(target, false);
              }
            }}
            {...axProps("nx-git-select-branch", dict.git.branchSelectAria)}
          />

          {newBranchOpen && (
            <form className="nx-git-inline-form" onSubmit={(e) => void handleSubmitNewBranch(e)}>
              <input
                type="text"
                className="nx-git-inline-input"
                value={newBranchName}
                placeholder={dict.git.newBranchPlaceholder}
                autoFocus
                onChange={(e) => setNewBranchName(e.target.value)}
                onCompositionStart={ime.onCompositionStart}
                onCompositionUpdate={ime.onCompositionUpdate}
                onCompositionEnd={ime.onCompositionEnd}
                onKeyDown={(e) => {
                  if (ime.shouldSuppressKeyDown(e)) return;
                  if (e.key === "Escape") {
                    setNewBranchOpen(false);
                  }
                }}
                {...axProps("nx-git-input-new-branch", dict.git.newBranchInputAria)}
              />
              <div className="nx-git-inline-actions">
                <button
                  type="submit"
                  className="nx-primary-mini-btn"
                  disabled={busy || !newBranchName.trim()}
                  {...axProps("nx-git-btn-create-branch", dict.git.newBranchSubmit)}
                >
                  {dict.git.newBranchSubmit}
                </button>
                <button
                  type="button"
                  className="nx-mini-btn"
                  onClick={() => {
                    setNewBranchOpen(false);
                    setNewBranchName("");
                  }}
                >
                  {dict.git.cancelBtn}
                </button>
              </div>
            </form>
          )}
        </div>
      </section>

      {/* 3. Worktree Isolated Workspaces Section */}
      <section className="nx-git-section">
        <div className="nx-git-section-head">
          <span className="nx-git-section-title">
            <FolderGit2 size={12} strokeWidth={1.85} aria-hidden="true" />
            <span>
              {dict.git.worktreeSectionTitle} ({status.worktrees.length})
            </span>
          </span>
          <button
            type="button"
            className="nx-mini-btn"
            disabled={busy}
            onClick={() => setNewWtOpen((open) => !open)}
            {...axProps("nx-git-btn-toggle-new-worktree", dict.git.worktreeAddToggle)}
          >
            <Plus size={11} strokeWidth={1.9} aria-hidden="true" />
            <span>{dict.git.worktreeAddToggle.replace(/^\+\s*/, "")}</span>
          </button>
        </div>

        <div className="nx-git-worktree-card">
          {newWtOpen && (
            <form className="nx-git-inline-form" onSubmit={(e) => void handleSubmitNewWorktree(e)}>
              <input
                type="text"
                className="nx-git-inline-input"
                value={newWtBranch}
                placeholder={dict.git.worktreeBranchPlaceholder}
                autoFocus
                onChange={(e) => setNewWtBranch(e.target.value)}
                onCompositionStart={ime.onCompositionStart}
                onCompositionUpdate={ime.onCompositionUpdate}
                onCompositionEnd={ime.onCompositionEnd}
                {...axProps("nx-git-input-wt-branch", dict.git.worktreeBranchInputAria)}
              />
              <input
                type="text"
                className="nx-git-inline-input"
                value={newWtPath}
                placeholder={dict.git.worktreePathPlaceholder}
                onChange={(e) => setNewWtPath(e.target.value)}
                onCompositionStart={ime.onCompositionStart}
                onCompositionUpdate={ime.onCompositionUpdate}
                onCompositionEnd={ime.onCompositionEnd}
                {...axProps("nx-git-input-wt-path", dict.git.worktreePathInputAria)}
              />
              <label className="nx-git-checkbox-row">
                <input
                  type="checkbox"
                  checked={openSessionAfterWt}
                  onChange={(e) => setOpenSessionAfterWt(e.target.checked)}
                />
                <span>{dict.git.worktreeOpenSessionCheck}</span>
              </label>
              <div className="nx-git-inline-actions">
                <button
                  type="submit"
                  className="nx-primary-mini-btn"
                  disabled={busy || !newWtBranch.trim()}
                  {...axProps("nx-git-btn-create-worktree", dict.git.worktreeCreateSubmit)}
                >
                  {dict.git.worktreeCreateSubmit}
                </button>
                <button
                  type="button"
                  className="nx-mini-btn"
                  onClick={() => {
                    setNewWtOpen(false);
                    setNewWtBranch("");
                    setNewWtPath("");
                  }}
                >
                  {dict.git.cancelBtn}
                </button>
              </div>
            </form>
          )}

          {status.worktrees.length === 0 ? (
            <p className="nx-git-empty-sub">{dict.git.worktreeEmpty}</p>
          ) : (
            <div className="nx-git-worktree-list">
              {status.worktrees.map((wt) => {
                const isActive = wt.path === effectiveActiveRoot;
                const wtLabel = wt.branch || dict.git.detachedHead;
                const slug = (wt.branch || wt.path).toLowerCase().replace(/[^a-z0-9-]/g, "-");
                const isMergeConfirmOpen = mergeConfirmPath === wt.path;
                const isMergingThis = mergingPath === wt.path;
                const mergeResult = mergeFeedbackMap[wt.path] ?? null;
                const canMergeThis = !wt.is_main && Boolean(wt.branch) && Boolean(onMergeWorktree);

                return (
                  <div
                    key={wt.path}
                    className={`nx-git-worktree-item ${isActive ? "is-active" : ""}`}
                  >
                    <div className="nx-git-worktree-meta">
                      <div className="nx-git-wt-title-row">
                        <span className="nx-git-branch-name">
                          <GitBranch size={11} strokeWidth={1.85} aria-hidden="true" />
                          <span>{wtLabel}</span>
                        </span>
                        <span className={`nx-git-role-chip ${wt.is_main ? "is-main" : ""}`}>
                          {wt.is_main
                            ? dict.git.worktreeMainBadge
                            : dict.git.worktreeLinkedBadge}
                        </span>
                        {wt.is_detached && (
                          <span className="nx-git-role-chip">
                            {dict.git.worktreeDetachedBadge}
                          </span>
                        )}
                      </div>
                      <span className="nx-git-worktree-path" title={wt.path}>
                        {wt.path}
                      </span>
                    </div>

                    <div className="nx-git-wt-actions">
                      <button
                        type="button"
                        className="nx-mini-btn"
                        disabled={busy}
                        title={dict.git.worktreeNewSessionAria(wtLabel)}
                        onClick={() =>
                          void onCreateSessionInWorktree(wt.path, wt.branch ?? null)
                        }
                        {...axProps(
                          `nx-git-btn-wt-session-${slug}`,
                          dict.git.worktreeNewSessionAria(wtLabel)
                        )}
                      >
                        <MessageSquarePlus size={11} strokeWidth={1.8} aria-hidden="true" />
                        <span>{dict.git.worktreeNewSessionBtn}</span>
                      </button>

                      {canMergeThis && (
                        <button
                          type="button"
                          className={`nx-mini-btn ${isMergeConfirmOpen ? "is-active" : ""}`}
                          disabled={busy || isMergingThis}
                          onClick={() => {
                            setMergeConfirmPath(isMergeConfirmOpen ? null : wt.path);
                          }}
                          {...axProps(
                            `nx-git-btn-wt-merge-${slug}`,
                            isEn
                              ? `Merge ${wtLabel} to ${primaryMainBranch}`
                              : `将 ${wtLabel} 合并回主分支`
                          )}
                        >
                          <GitMerge size={11} strokeWidth={1.9} aria-hidden="true" />
                          <span>{isEn ? "Merge to Main" : "合并回主分支"}</span>
                        </button>
                      )}

                      {!wt.is_main && (
                        <button
                          type="button"
                          className="nx-mini-btn is-danger"
                          disabled={busy}
                          title={dict.git.worktreeRemoveAria(wt.path)}
                          onClick={() => void onRemoveWorktree(wt.path)}
                          {...axProps(
                            `nx-git-btn-wt-remove-${slug}`,
                            dict.git.worktreeRemoveAria(wt.path)
                          )}
                        >
                          <Trash2 size={11} strokeWidth={1.8} aria-hidden="true" />
                          <span>{dict.git.worktreeRemoveBtn}</span>
                        </button>
                      )}
                    </div>

                    {isMergeConfirmOpen && wt.branch && (
                      <div className="nx-git-merge-confirm" role="region">
                        <div className="nx-git-merge-flow">
                          <GitMerge size={12} strokeWidth={1.9} aria-hidden="true" />
                          <code>{wt.branch}</code>
                          <span aria-hidden="true">→</span>
                          <code>{primaryMainBranch}</code>
                        </div>
                        <label className="nx-git-checkbox-row">
                          <input
                            type="checkbox"
                            checked={deleteAfterMerge}
                            onChange={(e) => setDeleteAfterMerge(e.target.checked)}
                          />
                          <span>
                            {isEn
                              ? "Delete this worktree and branch after merge"
                              : "合并后删除此 Worktree 及分支"}
                          </span>
                        </label>
                        <div className="nx-git-inline-actions">
                          <button
                            type="button"
                            className="nx-primary-mini-btn"
                            disabled={busy || isMergingThis}
                            onClick={() => void handleConfirmMergeWorktree(wt.path, wt.branch!)}
                          >
                            {isMergingThis ? (
                              <Loader2 size={11} className="nx-spin" aria-hidden="true" />
                            ) : (
                              <GitMerge size={11} strokeWidth={2} aria-hidden="true" />
                            )}
                            <span>{isEn ? "Confirm Merge" : "确认合并"}</span>
                          </button>
                          <button
                            type="button"
                            className="nx-mini-btn"
                            disabled={isMergingThis}
                            onClick={() => setMergeConfirmPath(null)}
                          >
                            {dict.git.cancelBtn}
                          </button>
                        </div>
                      </div>
                    )}

                    {mergeResult && mergeResult.conflicts.length > 0 && (
                      <div className="nx-git-conflict-box" role="alert">
                        <div className="nx-git-conflict-head">
                          <AlertTriangle size={12} strokeWidth={2} aria-hidden="true" />
                          <strong>
                            {isEn
                              ? `Merge conflict detected (${mergeResult.conflicts.length} files)`
                              : `检测到合并冲突（${mergeResult.conflicts.length} 个文件）`}
                          </strong>
                        </div>
                        <p className="nx-git-conflict-rollback">
                          <ShieldCheck size={11} strokeWidth={2} aria-hidden="true" />
                          <span>
                            {isEn
                              ? "Workspace automatically rolled back to protect clean state."
                              : "已自动回滚保护工作区，未产生半合并脏状态。"}
                          </span>
                        </p>
                        <ul className="nx-git-conflict-files">
                          {mergeResult.conflicts.map((file) => (
                            <li key={file} title={file}>
                              <code>{file}</code>
                            </li>
                          ))}
                        </ul>
                      </div>
                    )}

                    {mergeResult && mergeResult.conflicts.length === 0 && mergeResult.message && (
                      <div
                        className={`nx-git-feedback-banner ${
                          mergeResult.merged ? "is-ok" : "is-error"
                        }`}
                        role="status"
                      >
                        {mergeResult.merged ? (
                          <Check size={12} strokeWidth={2.2} aria-hidden="true" />
                        ) : (
                          <AlertTriangle size={12} strokeWidth={2} aria-hidden="true" />
                        )}
                        <span>{mergeResult.message}</span>
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </section>

      {/* 3.5 Branch Governance & Cleanup Collapsible Section */}
      <section className="nx-git-section nx-git-gov-section">
        <button
          type="button"
          className="nx-git-gov-toggle"
          aria-expanded={govExpanded}
          onClick={handleToggleGovernance}
          {...axProps(
            "nx-git-btn-toggle-governance",
            isEn ? "Branch Governance & Cleanup" : "分支治理与清理"
          )}
        >
          <span className="nx-git-section-title">
            {govExpanded ? (
              <ChevronDown size={12} strokeWidth={2} aria-hidden="true" />
            ) : (
              <ChevronRight size={12} strokeWidth={2} aria-hidden="true" />
            )}
            <Sparkles size={12} strokeWidth={1.85} aria-hidden="true" />
            <span>{isEn ? "Branch Governance & Cleanup" : "分支治理与清理"}</span>
          </span>
          <span className="nx-git-gov-counts">
            {isEn
              ? `${activeUnmergedBranches.length} active · ${mergedPrunableBranches.length} merged`
              : `活跃 ${activeUnmergedBranches.length} · 可清理 ${mergedPrunableBranches.length}`}
          </span>
        </button>

        {govExpanded && (
          <div className="nx-git-gov-card">
            <div className="nx-git-gov-toolbar">
              <button
                type="button"
                className="nx-mini-btn"
                disabled={busy || govScanning || !onPruneMergedBranches}
                onClick={() => void handleScanMergedBranches()}
              >
                {govScanning ? (
                  <Loader2 size={11} className="nx-spin" aria-hidden="true" />
                ) : (
                  <RefreshCw size={11} strokeWidth={1.85} aria-hidden="true" />
                )}
                <span>{isEn ? "Scan Merged" : "预览可清理分支"}</span>
              </button>

              <button
                type="button"
                className="nx-mini-btn is-danger"
                disabled={
                  busy ||
                  govPruning ||
                  !onPruneMergedBranches ||
                  mergedPrunableBranches.length === 0
                }
                onClick={() => void handlePruneExecute()}
                {...axProps(
                  "nx-git-btn-prune-merged",
                  isEn
                    ? "Clean Merged Branches & Worktrees"
                    : "一键清理已合并分支与 Worktree"
                )}
              >
                {govPruning ? (
                  <Loader2 size={11} className="nx-spin" aria-hidden="true" />
                ) : (
                  <Trash2 size={11} strokeWidth={1.85} aria-hidden="true" />
                )}
                <span>
                  {isEn
                    ? "Prune Merged Branches & Worktrees"
                    : "一键清理已合并分支与 Worktree"}
                </span>
              </button>
            </div>

            {pruneFeedback && (
              <div
                className={`nx-git-feedback-banner ${
                  pruneFeedback.tone === "error" ? "is-error" : "is-ok"
                }`}
                role="status"
              >
                {pruneFeedback.tone === "error" ? (
                  <AlertTriangle size={12} strokeWidth={2} aria-hidden="true" />
                ) : (
                  <Check size={12} strokeWidth={2.2} aria-hidden="true" />
                )}
                <span>{pruneFeedback.text}</span>
              </div>
            )}

            <div className="nx-git-gov-group">
              <div className="nx-git-gov-group-head">
                <span>{isEn ? "Active Unmerged Branches" : "活跃未合并分支"}</span>
                <span className="nx-git-gov-pill">{activeUnmergedBranches.length}</span>
              </div>
              {activeUnmergedBranches.length === 0 ? (
                <p className="nx-git-empty-sub">
                  {isEn ? "No active unmerged branches." : "暂无活跃未合并分支"}
                </p>
              ) : (
                <div className="nx-git-gov-list">
                  {activeUnmergedBranches.map((branchName) => {
                    const info = status.branches.find((b) => b.name === branchName);
                    return (
                      <div key={branchName} className="nx-git-gov-branch-row">
                        <span className="nx-git-gov-branch-name" title={branchName}>
                          <GitBranch size={11} strokeWidth={1.8} aria-hidden="true" />
                          <code>{branchName}</code>
                        </span>
                        <span className="nx-git-gov-branch-meta">
                          {info?.is_current && (
                            <span className="nx-git-role-chip is-main">
                              {isEn ? "HEAD" : "当前"}
                            </span>
                          )}
                          {info && (info.ahead > 0 || info.behind > 0) && (
                            <span className="nx-git-head-chip">
                              ↑{info.ahead} ↓{info.behind}
                            </span>
                          )}
                        </span>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>

            <div className="nx-git-gov-group">
              <div className="nx-git-gov-group-head">
                <span>{isEn ? "Merged Prunable Branches" : "已合并可清理分支"}</span>
                <span className="nx-git-gov-pill is-prunable">
                  {mergedPrunableBranches.length}
                </span>
              </div>
              {mergedPrunableBranches.length === 0 ? (
                <p className="nx-git-empty-sub">
                  {isEn
                    ? "No merged branches pending cleanup."
                    : "暂无已合并待清理分支"}
                </p>
              ) : (
                <div className="nx-git-gov-list">
                  {mergedPrunableBranches.map((branchName) => (
                    <div key={branchName} className="nx-git-gov-branch-row is-merged">
                      <span className="nx-git-gov-branch-name" title={branchName}>
                        <GitMerge size={11} strokeWidth={1.85} aria-hidden="true" />
                        <code>{branchName}</code>
                      </span>
                      <span className="nx-git-gov-merged-badge">
                        {isEn ? "Merged" : "已合并"}
                      </span>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        )}
      </section>

      {/* 4. Changed Files & One-Click Stage & Commit Section */}
      <section className="nx-git-section">
        <div className="nx-git-section-head">
          <span className="nx-git-section-title">
            <GitCommitHorizontal size={12} strokeWidth={1.85} aria-hidden="true" />
            <span>{dict.git.changesSectionTitle(totalChanges)}</span>
          </span>

          <div className="nx-git-sync-badges">
            {totalChanges > 0 && (
              <button
                type="button"
                className="nx-mini-btn"
                onClick={() =>
                  setSelectedPaths(allSelected ? [] : status.changed_files.map((f) => f.path))
                }
              >
                {allSelected ? dict.git.clearSelectionBtn : dict.git.selectAllBtn}
              </button>
            )}
            <button
              type="button"
              className="nx-mini-btn"
              onClick={onOpenDiffTab}
              {...axProps("nx-git-btn-open-diff", dict.git.openDiffBtn)}
            >
              <FileDiff size={11} strokeWidth={1.8} aria-hidden="true" />
              <span>{dict.git.openDiffBtn}</span>
            </button>
          </div>
        </div>

        <div className="nx-git-commit-box">
          {totalChanges === 0 ? (
            <div className="nx-git-clean-box">
              <p className="nx-git-empty-title">{dict.git.noChangesTitle}</p>
              <p className="nx-git-empty-sub">{dict.git.noChangesSub}</p>
            </div>
          ) : (
            <>
              <div className="nx-git-file-list">
                {status.changed_files.map((file) => {
                  const checked = selectedPaths.includes(file.path);
                  const badge = classifyStatusBadge(file);
                  const stageTag =
                    badge.code === "?"
                      ? dict.git.untrackedLabel
                      : file.staged
                        ? dict.git.stagedLabel
                        : dict.git.unstagedLabel;
                  return (
                    <label key={`${file.path}:${file.staged}`} className="nx-git-file-row">
                      <input
                        type="checkbox"
                        checked={checked}
                        onChange={() => toggleFileSelection(file.path)}
                        aria-label={file.path}
                      />
                      <span className={`nx-git-status-badge ${badge.toneClass}`}>
                        {badge.code}
                      </span>
                      <span className="nx-git-file-path" title={file.path}>
                        {file.path}
                      </span>
                      <span
                        className={`nx-git-stage-chip ${file.staged ? "is-staged" : ""}`}
                      >
                        {stageTag}
                      </span>
                    </label>
                  );
                })}
              </div>

              <textarea
                className="nx-git-commit-input"
                value={commitMessage}
                placeholder={dict.git.commitPlaceholder}
                onChange={(e) => setCommitMessage(e.target.value)}
                onCompositionStart={ime.onCompositionStart}
                onCompositionUpdate={ime.onCompositionUpdate}
                onCompositionEnd={ime.onCompositionEnd}
                onKeyDown={(e) => {
                  if (ime.shouldSuppressKeyDown(e)) return;
                  if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                    e.preventDefault();
                    void handleCommit();
                  }
                }}
                {...axProps("nx-git-input-commit", dict.git.commitInputAria)}
              />

              <div className="nx-git-commit-actions">
                <span className="nx-git-selected-hint">
                  {dict.git.commitSelectedHint(selectedPaths.length, totalChanges)}
                </span>
                <button
                  type="button"
                  className="nx-primary-mini-btn"
                  disabled={busy || !commitMessage.trim() || selectedPaths.length === 0}
                  onClick={() => void handleCommit()}
                  {...axProps("nx-git-btn-commit", dict.git.commitSubmitBtn)}
                >
                  <GitCommitHorizontal size={12} strokeWidth={1.85} aria-hidden="true" />
                  <span>{dict.git.commitSubmitBtn}</span>
                </button>
              </div>
            </>
          )}
        </div>
      </section>
    </div>
  );
};
