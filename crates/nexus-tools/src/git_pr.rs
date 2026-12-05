//! Hybrid Git Worktree & PR Closed-Loop Engine.
//!
//! - Pure-Rust `gix` (`gitoxide`) for ultra-fast zero-fork repository status, tree/index diffs,
//!   and per-turn isolated shadow snapshots (`refs/nexus/shadows/<session_id>/turn-<n>`).
//! - Controlled system `git` CLI (strict `Command::new` arg vectors, zero shell interpolation)
//!   for worktree lifecycle (`add`, `list`, `remove`) and GPG/SSH-signed commits.
//! - GitHub PR Checks & Review loop (`PrServiceClient` + `GitHubRestPrClient`) plus the `GT-07`
//!   anti-false-positive test execution verifier.

use crate::error::ToolError;
use async_trait::async_trait;
use nexus_types::SessionId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FastRepoStatus {
    pub repo_root: String,
    pub head_commit: Option<String>,
    pub branch: Option<String>,
    pub is_dirty: bool,
    pub staged_paths: Vec<String>,
    pub worktree_changed_paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ShadowSnapshotReceipt {
    pub reference_name: String,
    pub commit_oid: String,
    pub tree_oid: String,
    pub turn_seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorktreeEntry {
    pub path: PathBuf,
    pub head_oid: String,
    pub branch: Option<String>,
    pub is_detached: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckRunState {
    Pending,
    Passed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PrCheckRun {
    pub name: String,
    pub state: CheckRunState,
    pub details_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PrReviewThread {
    pub thread_id: String,
    pub author: String,
    pub body: String,
    pub path: Option<String>,
    pub line: Option<u32>,
    pub is_resolved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PrClosedLoopStatus {
    pub owner: String,
    pub repo: String,
    pub number: u64,
    pub head_sha: String,
    pub mergeable: Option<bool>,
    pub checks: Vec<PrCheckRun>,
    pub unresolved_reviews: Vec<PrReviewThread>,
    pub ready_to_merge: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalTestVerification {
    pub goal_verified: bool,
    pub executed_tests: u64,
    pub passed_tests: u64,
    pub skipped_tests: u64,
    pub rejection_reason: Option<String>,
}

#[async_trait]
pub trait PrServiceClient: Send + Sync {
    async fn inspect_pull_request(
        &self,
        owner: &str,
        repo: &str,
        pr_number: u64,
    ) -> Result<PrClosedLoopStatus, ToolError>;

    async fn reply_to_review(
        &self,
        owner: &str,
        repo: &str,
        pr_number: u64,
        comment_id: &str,
        body: &str,
    ) -> Result<String, ToolError>;
}

pub struct GitWorktreePrEngine {
    git_binary: PathBuf,
}

impl Default for GitWorktreePrEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl GitWorktreePrEngine {
    pub fn new() -> Self {
        let bin = if Path::new("/usr/bin/git").exists() {
            PathBuf::from("/usr/bin/git")
        } else {
            PathBuf::from("git")
        };
        Self { git_binary: bin }
    }

    /// Pure-Rust `gix` zero-fork repository status & dirty file scan.
    pub fn fast_status(&self, repo_dir: &Path) -> Result<FastRepoStatus, ToolError> {
        let repo = gix::open(repo_dir).map_err(|e| ToolError::Git(format!("gix::open failed: {e}")))?;
        let head_commit = repo.head_id().ok().map(|id| id.to_hex().to_string());
        let branch = repo
            .head_name()
            .ok()
            .flatten()
            .map(|name| name.shorten().to_string());

        let mut staged_paths = Vec::new();
        let mut worktree_changed_paths = Vec::new();

        let platform = repo
            .status(gix::progress::Discard)
            .map_err(|e| ToolError::Git(format!("gix::status failed: {e}")))?;
        let iter = platform
            .into_iter(Vec::<gix::bstr::BString>::new())
            .map_err(|e| ToolError::Git(format!("gix status into_iter failed: {e}")))?;

        for item_res in iter {
            let item = item_res.map_err(|e| ToolError::Git(format!("gix status item error: {e}")))?;
            let loc = String::from_utf8_lossy(item.location().as_ref()).to_string();
            match item {
                gix::status::Item::TreeIndex(_) => staged_paths.push(loc),
                gix::status::Item::IndexWorktree(_) => worktree_changed_paths.push(loc),
            }
        }
        staged_paths.sort();
        staged_paths.dedup();
        worktree_changed_paths.sort();
        worktree_changed_paths.dedup();

        let is_dirty = !staged_paths.is_empty() || !worktree_changed_paths.is_empty();
        Ok(FastRepoStatus {
            repo_root: repo_dir.display().to_string(),
            head_commit,
            branch,
            is_dirty,
            staged_paths,
            worktree_changed_paths,
        })
    }

    /// Pure-Rust unified diff generation over arbitrary revisions/blobs.
    pub fn fast_unified_diff(&self, path_label: &str, before: &str, after: &str) -> String {
        similar::TextDiff::from_lines(before, after)
            .unified_diff()
            .context_radius(3)
            .header(&format!("a/{path_label}"), &format!("b/{path_label}"))
            .to_string()
    }

    /// Captures a non-intrusive per-turn shadow snapshot under `refs/nexus/shadows/<sid>/turn-<n>`
    /// using a private temporary index file so neither `HEAD` nor the user's staged `.git/index`
    /// is mutated, then verifies the ref via `gix`.
    pub fn create_turn_shadow_snapshot(
        &self,
        repo_dir: &Path,
        session_id: &SessionId,
        turn_seq: u64,
    ) -> Result<ShadowSnapshotReceipt, ToolError> {
        let git_dir_out = self.run_git(repo_dir, &["rev-parse", "--git-dir"], &[])?;
        let git_dir_raw = Path::new(git_dir_out.trim());
        let git_dir = if git_dir_raw.is_absolute() {
            git_dir_raw.to_path_buf()
        } else {
            repo_dir.join(git_dir_raw)
        };
        let tmp_index = git_dir.join(format!("nexus-shadow-index-{}-{turn_seq}", session_id.as_str()));

        // Copy existing index if present to speed up stat reuse, then `git add -A` into temp index.
        let real_index = git_dir.join("index");
        if real_index.exists() {
            let _ = std::fs::copy(&real_index, &tmp_index);
        }

        let idx_env = [("GIT_INDEX_FILE", tmp_index.to_string_lossy().to_string())];
        let res = (|| -> Result<ShadowSnapshotReceipt, ToolError> {
            self.run_git(repo_dir, &["add", "-A"], &idx_env)?;
            let tree_oid = self.run_git(repo_dir, &["write-tree"], &idx_env)?.trim().to_string();

            let head_parent = self.run_git(repo_dir, &["rev-parse", "--verify", "HEAD"], &[]).ok();
            let commit_env = [
                ("GIT_AUTHOR_NAME", "Nexus Shadow".to_string()),
                ("GIT_AUTHOR_EMAIL", "shadow@nexus.local".to_string()),
                ("GIT_COMMITTER_NAME", "Nexus Shadow".to_string()),
                ("GIT_COMMITTER_EMAIL", "shadow@nexus.local".to_string()),
            ];
            let msg = format!("nexus shadow snapshot {} turn {turn_seq}", session_id.as_str());
            let commit_oid = if let Some(parent) = head_parent {
                self.run_git(
                    repo_dir,
                    &["commit-tree", &tree_oid, "-p", parent.trim(), "-m", &msg],
                    &commit_env,
                )?
            } else {
                self.run_git(repo_dir, &["commit-tree", &tree_oid, "-m", &msg], &commit_env)?
            }
            .trim()
            .to_string();

            let ref_name = format!("refs/nexus/shadows/{}/turn-{turn_seq}", session_id.as_str());
            self.run_git(repo_dir, &["update-ref", &ref_name, &commit_oid], &[])?;

            // Verify visibility through pure-Rust `gix`.
            let gix_repo = gix::open(repo_dir)
                .map_err(|e| ToolError::Git(format!("gix verify open failed: {e}")))?;
            let found_ref = gix_repo
                .find_reference(&ref_name)
                .map_err(|e| ToolError::Git(format!("gix find shadow ref failed: {e}")))?;
            let verified_id = found_ref.into_fully_peeled_id()
                .map_err(|e| ToolError::Git(format!("gix peel shadow ref failed: {e}")))?
                .to_hex()
                .to_string();
            if verified_id != commit_oid {
                return Err(ToolError::Git("shadow snapshot OID mismatch".into()));
            }

            Ok(ShadowSnapshotReceipt {
                reference_name: ref_name,
                commit_oid,
                tree_oid,
                turn_seq,
            })
        })();

        let _ = std::fs::remove_file(&tmp_index);
        res
    }

    /// Controlled `git worktree add -b <branch> -- <worktree_path> [base_ref]`.
    pub fn create_worktree(
        &self,
        repo_dir: &Path,
        worktree_path: &Path,
        branch: &str,
        base_ref: Option<&str>,
    ) -> Result<WorktreeEntry, ToolError> {
        let branch = branch.trim();
        validate_git_positional_arg(branch, "branch")?;
        if branch.contains("..") {
            return Err(ToolError::Git(format!("invalid branch name: '{branch}'")));
        }
        let wt_str = worktree_path.to_string_lossy().to_string();
        validate_git_positional_arg(&wt_str, "worktree_path")?;
        if let Some(base) = base_ref {
            let base = base.trim();
            validate_git_positional_arg(base, "base_ref")?;
        }
        let mut args = vec!["worktree", "add", "-b", branch, "--", &wt_str];
        if let Some(base) = base_ref {
            args.push(base.trim());
        }
        self.run_git(repo_dir, &args, &[])?;
        let head_oid = self
            .run_git(worktree_path, &["rev-parse", "HEAD"], &[])?
            .trim()
            .to_string();
        Ok(WorktreeEntry {
            path: worktree_path.to_path_buf(),
            head_oid,
            branch: Some(branch.to_string()),
            is_detached: false,
        })
    }

    pub fn list_worktrees(&self, repo_dir: &Path) -> Result<Vec<WorktreeEntry>, ToolError> {
        let raw = self.run_git(repo_dir, &["worktree", "list", "--porcelain"], &[])?;
        let mut entries = Vec::new();
        let mut cur_path: Option<PathBuf> = None;
        let mut cur_head = String::new();
        let mut cur_branch: Option<String> = None;
        let mut cur_detached = false;

        for line in raw.lines().chain(std::iter::once("")) {
            if line.is_empty() {
                if let Some(path) = cur_path.take() {
                    entries.push(WorktreeEntry {
                        path,
                        head_oid: std::mem::take(&mut cur_head),
                        branch: cur_branch.take(),
                        is_detached: cur_detached,
                    });
                    cur_detached = false;
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("worktree ") {
                cur_path = Some(PathBuf::from(rest));
            } else if let Some(rest) = line.strip_prefix("HEAD ") {
                cur_head = rest.to_string();
            } else if let Some(rest) = line.strip_prefix("branch ") {
                cur_branch = Some(rest.strip_prefix("refs/heads/").unwrap_or(rest).to_string());
            } else if line == "detached" {
                cur_detached = true;
            }
        }
        Ok(entries)
    }

    pub fn remove_worktree(
        &self,
        repo_dir: &Path,
        worktree_path: &Path,
        force: bool,
    ) -> Result<(), ToolError> {
        let wt_str = worktree_path.to_string_lossy().to_string();
        validate_git_positional_arg(&wt_str, "worktree_path")?;
        if force {
            self.run_git(
                repo_dir,
                &["worktree", "remove", "--force", "--", &wt_str],
                &[],
            )?;
        } else {
            self.run_git(repo_dir, &["worktree", "remove", "--", &wt_str], &[])?;
        }
        Ok(())
    }

    /// Controlled commit supporting cryptographic signing (`gpg_sign = true` passes `-S`).
    pub fn commit_staged(
        &self,
        repo_dir: &Path,
        message: &str,
        gpg_sign: bool,
    ) -> Result<String, ToolError> {
        let mut args = vec!["commit"];
        if gpg_sign {
            args.push("-S");
        } else {
            args.push("--no-gpg-sign");
        }
        args.extend(["-m", message]);
        self.run_git(repo_dir, &args, &[])?;
        Ok(self
            .run_git(repo_dir, &["rev-parse", "HEAD"], &[])?
            .trim()
            .to_string())
    }

    fn run_git(
        &self,
        cwd: &Path,
        args: &[&str],
        extra_env: &[(&str, String)],
    ) -> Result<String, ToolError> {
        let mut cmd = Command::new(&self.git_binary);
        cmd.current_dir(cwd)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let out = cmd
            .output()
            .map_err(|e| ToolError::Git(format!("failed to spawn git {:?}: {e}", args)))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(ToolError::Git(format!(
                "git {:?} exited with {:?}: {}",
                args,
                out.status.code(),
                stderr.trim()
            )));
        }
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    }
}

fn validate_git_positional_arg(raw: &str, label: &str) -> Result<(), ToolError> {
    if raw.is_empty() || raw.trim().is_empty() {
        return Err(ToolError::Git(format!("{label} must not be empty")));
    }
    if raw.starts_with('-') || raw.trim_start().starts_with('-') || raw.contains('\0') {
        return Err(ToolError::Git(format!(
            "invalid {label} (leading '-' or NUL forbidden): '{raw}'"
        )));
    }
    Ok(())
}

/// `GitHubRestPrClient`: HTTP client for GitHub PR status, check-runs, and review comments.
pub struct GitHubRestPrClient {
    base_api_url: String,
    bearer_token: Option<String>,
    http: reqwest::Client,
}

impl GitHubRestPrClient {
    pub fn new(base_api_url: impl Into<String>, bearer_token: Option<String>) -> Self {
        Self {
            base_api_url: base_api_url.into().trim_end_matches('/').to_string(),
            bearer_token,
            http: reqwest::Client::new(),
        }
    }

    fn auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let req = req
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "nexus-harness/0.1");
        if let Some(tok) = &self.bearer_token {
            req.bearer_auth(tok)
        } else {
            req
        }
    }
}

#[async_trait]
impl PrServiceClient for GitHubRestPrClient {
    async fn inspect_pull_request(
        &self,
        owner: &str,
        repo: &str,
        pr_number: u64,
    ) -> Result<PrClosedLoopStatus, ToolError> {
        let pr_url = format!("{}/repos/{owner}/{repo}/pulls/{pr_number}", self.base_api_url);
        let pr_json: serde_json::Value = self
            .auth(self.http.get(&pr_url))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let head_sha = pr_json
            .pointer("/head/sha")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::PrVerification("missing head.sha in PR payload".into()))?
            .to_string();
        let mergeable = pr_json.get("mergeable").and_then(|v| v.as_bool());

        let checks_url = format!(
            "{}/repos/{owner}/{repo}/commits/{head_sha}/check-runs",
            self.base_api_url
        );
        let checks_json: serde_json::Value = self
            .auth(self.http.get(&checks_url))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let mut checks = Vec::new();
        if let Some(arr) = checks_json.get("check_runs").and_then(|v| v.as_array()) {
            for item in arr {
                let name = item
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("check")
                    .to_string();
                let status = item.get("status").and_then(|v| v.as_str()).unwrap_or("");
                let conclusion = item.get("conclusion").and_then(|v| v.as_str());
                let state = if status != "completed" {
                    CheckRunState::Pending
                } else if matches!(conclusion, Some("success" | "neutral" | "skipped")) {
                    CheckRunState::Passed
                } else {
                    CheckRunState::Failed
                };
                checks.push(PrCheckRun {
                    name,
                    state,
                    details_url: item
                        .get("html_url")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                });
            }
        }

        let comments_url = format!(
            "{}/repos/{owner}/{repo}/pulls/{pr_number}/comments",
            self.base_api_url
        );
        let comments_json: serde_json::Value = self
            .auth(self.http.get(&comments_url))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let mut unresolved_reviews = Vec::new();
        if let Some(arr) = comments_json.as_array() {
            for c in arr {
                let resolved = c.get("resolved").and_then(|v| v.as_bool()).unwrap_or(false);
                if !resolved {
                    unresolved_reviews.push(PrReviewThread {
                        thread_id: c
                            .get("id")
                            .map(|v| v.to_string())
                            .unwrap_or_else(|| "0".to_string()),
                        author: c
                            .pointer("/user/login")
                            .and_then(|v| v.as_str())
                            .unwrap_or("reviewer")
                            .to_string(),
                        body: c
                            .get("body")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                        path: c.get("path").and_then(|v| v.as_str()).map(str::to_string),
                        line: c.get("line").and_then(|v| v.as_u64()).map(|n| n as u32),
                        is_resolved: false,
                    });
                }
            }
        }

        let all_checks_green =
            !checks.is_empty() && checks.iter().all(|c| c.state == CheckRunState::Passed);
        let ready_to_merge =
            mergeable != Some(false) && all_checks_green && unresolved_reviews.is_empty();

        Ok(PrClosedLoopStatus {
            owner: owner.to_string(),
            repo: repo.to_string(),
            number: pr_number,
            head_sha,
            mergeable,
            checks,
            unresolved_reviews,
            ready_to_merge,
        })
    }

    async fn reply_to_review(
        &self,
        owner: &str,
        repo: &str,
        pr_number: u64,
        comment_id: &str,
        body: &str,
    ) -> Result<String, ToolError> {
        let url = format!(
            "{}/repos/{owner}/{repo}/pulls/{pr_number}/comments/{comment_id}/replies",
            self.base_api_url
        );
        let resp: serde_json::Value = self
            .auth(self.http.post(&url).json(&serde_json::json!({ "body": body })))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(resp
            .get("id")
            .map(|v| v.to_string())
            .unwrap_or_else(|| "ok".to_string()))
    }
}

/// `GT-07` Anti-False-Positive Test Execution Verifier.
/// Rejects exit-code-0 runs where 0 assertions/tests actually passed or an explicit skip trap fired.
pub fn verify_test_run_not_false_positive(
    exit_code: i32,
    stdout: &str,
    stderr: &str,
) -> GoalTestVerification {
    let combined = format!("{stdout}\n{stderr}");
    if exit_code != 0 {
        return GoalTestVerification {
            goal_verified: false,
            executed_tests: 0,
            passed_tests: 0,
            skipped_tests: 0,
            rejection_reason: Some(format!("non-zero exit code: {exit_code}")),
        };
    }

    // Detect explicit skipped-assertion / empty-filter traps.
    let lower = combined.to_ascii_lowercase();
    for marker in [
        "assertions skipped",
        "skipped all assertions",
        "no tests to run",
        "ran 0 tests",
    ] {
        if lower.contains(marker) {
            return GoalTestVerification {
                goal_verified: false,
                executed_tests: 0,
                passed_tests: 0,
                skipped_tests: 1,
                rejection_reason: Some(format!("false-positive trap detected: '{marker}'")),
            };
        }
    }

    // Parse Rust `test result: ok. X passed; Y failed; Z ignored` summaries across crates.
    let cargo_re =
        regex::Regex::new(r"test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored")
            .expect("valid cargo test regex");
    let mut total_passed = 0u64;
    let mut total_failed = 0u64;
    let mut total_ignored = 0u64;
    let mut matched_summary = false;

    for cap in cargo_re.captures_iter(&combined) {
        matched_summary = true;
        total_passed += cap[1].parse::<u64>().unwrap_or(0);
        total_failed += cap[2].parse::<u64>().unwrap_or(0);
        total_ignored += cap[3].parse::<u64>().unwrap_or(0);
    }

    if matched_summary {
        let executed = total_passed + total_failed;
        if total_failed > 0 {
            return GoalTestVerification {
                goal_verified: false,
                executed_tests: executed,
                passed_tests: total_passed,
                skipped_tests: total_ignored,
                rejection_reason: Some(format!("{total_failed} test(s) failed")),
            };
        }
        if total_passed == 0 {
            return GoalTestVerification {
                goal_verified: false,
                executed_tests: 0,
                passed_tests: 0,
                skipped_tests: total_ignored,
                rejection_reason: Some(
                    "exit code 0 but 0 tests passed (all filtered or ignored)".to_string(),
                ),
            };
        }
        return GoalTestVerification {
            goal_verified: true,
            executed_tests: executed,
            passed_tests: total_passed,
            skipped_tests: total_ignored,
            rejection_reason: None,
        };
    }

    GoalTestVerification {
        goal_verified: false,
        executed_tests: 0,
        passed_tests: 0,
        skipped_tests: 0,
        rejection_reason: Some(
            "exit code 0 without recognizable test runner pass summary".to_string(),
        ),
    }
}
