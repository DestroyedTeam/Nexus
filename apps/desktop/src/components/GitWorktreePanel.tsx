import React, { useEffect, useMemo, useState } from "react";
import {
  Check,
  FileDiff,
  FolderGit2,
  GitBranch,
  GitCommitHorizontal,
  MessageSquarePlus,
  Plus,
  RefreshCw,
  Trash2,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import { useWkWebViewImeGuard } from "../lib/imeGuard";
import type { GitChangedFile, GitWorkspaceStatus } from "../lib/wireProtocol";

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
}) => {
  const [newBranchOpen, setNewBranchOpen] = useState(false);
  const [newBranchName, setNewBranchName] = useState("");

  const [newWtOpen, setNewWtOpen] = useState(false);
  const [newWtBranch, setNewWtBranch] = useState("");
  const [newWtPath, setNewWtPath] = useState("");
  const [openSessionAfterWt, setOpenSessionAfterWt] = useState(true);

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
          <select
            className="nx-git-select"
            value={status.branch ?? ""}
            disabled={busy || status.branches.length === 0}
            onChange={(e) => {
              const target = e.target.value;
              if (target && target !== status.branch) {
                void onCheckoutBranch(target, false);
              }
            }}
            {...axProps("nx-git-select-branch", dict.git.branchSelectAria)}
          >
            {status.branches.map((b) => {
              const syncSuffix =
                b.ahead > 0 || b.behind > 0 ? ` (↑${b.ahead} ↓${b.behind})` : "";
              return (
                <option key={b.name} value={b.name}>
                  {b.name}
                  {syncSuffix}
                </option>
              );
            })}
          </select>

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
                  </div>
                );
              })}
            </div>
          )}
        </div>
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
