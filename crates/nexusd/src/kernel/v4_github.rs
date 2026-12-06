//! Phase 3 (`v0.2.0-M3`): Real GitHub PR Console & Issue Console RPCs backed by `gh` CLI
//! (`/opt/homebrew/bin/gh` or `PATH`) with strict timeouts, graceful degradation, isolated
//! worktree checkouts (`.nexus-worktrees/pr-<N>` / `.nexus-worktrees/issue-<N>`), and durable
//! `session_runtime_state` linkage.

use crate::ecosystem::{NexusEcosystemHub, now_epoch_ms};
use crate::kernel::{bounded_preview, is_human_origin};
use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_session::SessionManager;
use nexus_storage::SessionDocKind;
use nexus_tools::GitWorktreePrEngine;
use nexus_types::{
    CallerOrigin, CommandId, DiagnosticBundle, FeedbackIssueResult, GitHubIssueSummary,
    IssueWorktreeSessionInfo, PROTOCOL_VERSION, PrCheckoutWorktreeInfo, ProjectId,
    PullRequestCheckItem, PullRequestDetail, PullRequestReviewComment, PullRequestSummary,
    SessionId,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

const GITHUB_LINKS_SESSION_ID: &str = "__github_links__";
const GH_TIMEOUT_SECS: u64 = 15;
const MAX_PR_DIFF_PREVIEW_CHARS: usize = 24 * 1024;
const DEFAULT_FEEDBACK_GITHUB_REPO: &str = "DestroyedTeam/Nexus";
const MAX_RECENT_CLIENT_ERRORS: usize = 30;
const MAX_FEEDBACK_FALLBACK_URL_LEN: usize = 4000;

fn err(code: &str, message: impl Into<String>) -> ServerResponse {
    ServerResponse::Error {
        code: code.to_string(),
        message: message.into(),
    }
}

fn resolve_gh_bin() -> Option<PathBuf> {
    for candidate in ["/opt/homebrew/bin/gh", "/usr/local/bin/gh", "/usr/bin/gh"] {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(path_env) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let p = dir.join("gh");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn resolve_git_bin() -> PathBuf {
    if Path::new("/usr/bin/git").exists() {
        PathBuf::from("/usr/bin/git")
    } else {
        PathBuf::from("git")
    }
}

async fn run_cmd_timeout(
    bin: &Path,
    cwd: &Path,
    args: &[String],
    timeout_secs: u64,
) -> Result<String, String> {
    let mut cmd = tokio::process::Command::new(bin);
    cmd.current_dir(cwd)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .env("LC_ALL", "C")
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .map_err(|_| format!("command `{}` timed out after {timeout_secs}s", bin.display()))?
        .map_err(|e| format!("failed to spawn `{}`: {e}", bin.display()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            stdout.trim().to_string()
        };
        return Err(detail);
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

async fn resolve_git_repo_root(raw_path: &str) -> Result<PathBuf, String> {
    let expanded = crate::kernel::rpc::expand_tilde_path(raw_path)?;
    if !expanded.is_dir() {
        return Err(format!(
            "repository directory does not exist: {}",
            expanded.display()
        ));
    }
    let git_bin = resolve_git_bin();
    let out = run_cmd_timeout(
        &git_bin,
        &expanded,
        &["rev-parse".into(), "--show-toplevel".into()],
        5,
    )
    .await?;
    let trimmed = out.trim();
    if trimmed.is_empty() {
        return Err(format!("not a git repository: {}", expanded.display()));
    }
    Ok(PathBuf::from(trimmed))
}

pub(crate) fn parse_github_slug_from_remote(remote: &str) -> Option<String> {
    let trimmed = remote.trim().trim_end_matches('/').trim_end_matches(".git");
    if let Some(rest) = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))
        .or_else(|| trimmed.strip_prefix("ssh://git@github.com/"))
        .or_else(|| trimmed.strip_prefix("git@github.com:"))
    {
        let parts: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
        if parts.len() >= 2 {
            return Some(format!("{}/{}", parts[0], parts[1]));
        }
    }
    None
}

async fn detect_repo_slug(repo_root: &Path) -> Option<String> {
    let git_bin = resolve_git_bin();
    let out = run_cmd_timeout(
        &git_bin,
        repo_root,
        &["remote".into(), "get-url".into(), "origin".into()],
        5,
    )
    .await
    .ok()?;
    parse_github_slug_from_remote(&out)
}

fn repo_link_namespace(repo_root: &Path, repo_slug: Option<&str>) -> String {
    repo_slug
        .map(str::to_string)
        .unwrap_or_else(|| repo_root.to_string_lossy().into_owned())
}

fn load_github_link_map(h: &NexusEcosystemHub, prefix: &str) -> HashMap<u64, String> {
    let mut out = HashMap::new();
    let Some(storage) = h.storage.as_ref() else {
        return out;
    };
    let Ok(docs) = storage.list_session_docs(
        SessionDocKind::RuntimeState,
        &SessionId(GITHUB_LINKS_SESSION_ID.into()),
    ) else {
        return out;
    };
    for (k, val) in docs {
        if let Some(num_str) = k.strip_prefix(prefix)
            && let Ok(num) = num_str.parse::<u64>()
            && let Some(sid) = val.get("session_id").and_then(Value::as_str)
        {
            out.insert(num, sid.to_string());
        }
    }
    out
}

async fn save_github_link(
    h: &NexusEcosystemHub,
    kind: &str,
    repo_ns: &str,
    number: u64,
    session_id: &SessionId,
    meta_doc: &Value,
) {
    let Some(storage) = h.storage.as_ref() else {
        return;
    };
    let now = now_epoch_ms();
    let session_key = if kind == "pr" {
        "linked_pr"
    } else {
        "linked_issue"
    };
    let _ = storage
        .upsert_session_doc(SessionDocKind::RuntimeState, session_id, session_key, meta_doc, now)
        .await;
    let index_key = format!("{kind}:{repo_ns}:{number}");
    let index_doc = json!({
        "session_id": session_id.as_str(),
        "number": number,
        "updated_at_ms": now,
    });
    let _ = storage
        .upsert_session_doc(
            SessionDocKind::RuntimeState,
            &SessionId(GITHUB_LINKS_SESSION_ID.into()),
            &index_key,
            &index_doc,
            now,
        )
        .await;
}

fn summarize_checks_rollup(val: Option<&Value>) -> (Option<String>, Vec<PullRequestCheckItem>) {
    let Some(arr) = val.and_then(Value::as_array) else {
        return (None, Vec::new());
    };
    if arr.is_empty() {
        return (None, Vec::new());
    }
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut pending = 0usize;
    let mut items = Vec::with_capacity(arr.len());
    for entry in arr {
        let name = entry
            .get("name")
            .or_else(|| entry.get("context"))
            .and_then(Value::as_str)
            .unwrap_or("check")
            .to_string();
        let status = entry
            .get("status")
            .or_else(|| entry.get("state"))
            .and_then(Value::as_str)
            .unwrap_or("UNKNOWN")
            .to_string();
        let conclusion = entry
            .get("conclusion")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let details_url = entry
            .get("detailsUrl")
            .or_else(|| entry.get("targetUrl"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let verdict = conclusion
            .as_deref()
            .unwrap_or(status.as_str())
            .to_ascii_uppercase();
        if matches!(verdict.as_str(), "SUCCESS" | "NEUTRAL" | "SKIPPED") {
            passed += 1;
        } else if matches!(
            verdict.as_str(),
            "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED"
        ) {
            failed += 1;
        } else {
            pending += 1;
        }
        items.push(PullRequestCheckItem {
            name,
            status,
            conclusion,
            details_url,
        });
    }
    let summary = if failed > 0 {
        format!("{failed} failed, {passed} passed, {pending} pending")
    } else if pending > 0 {
        format!("{pending} pending, {passed} passed")
    } else {
        format!("{passed} passed")
    };
    (Some(summary), items)
}

fn parse_pr_summary(v: &Value, links: &HashMap<u64, String>) -> Option<PullRequestSummary> {
    let number = v.get("number").and_then(Value::as_u64)?;
    let title = v
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let state = v
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("OPEN")
        .to_string();
    let url = v
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let author = v
        .pointer("/author/login")
        .or_else(|| v.pointer("/author/name"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let head_branch = v
        .get("headRefName")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let base_branch = v
        .get("baseRefName")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let is_draft = v.get("isDraft").and_then(Value::as_bool).unwrap_or(false);
    let review_decision = v
        .get("reviewDecision")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let (checks_summary, _) = summarize_checks_rollup(v.get("statusCheckRollup"));
    let updated_at = v
        .get("updatedAt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Some(PullRequestSummary {
        number,
        title,
        state,
        url,
        author,
        head_branch,
        base_branch,
        is_draft,
        review_decision,
        checks_summary,
        updated_at,
        linked_session_id: links.get(&number).cloned(),
    })
}

fn parse_issue_summary(v: &Value, links: &HashMap<u64, String>) -> Option<GitHubIssueSummary> {
    let number = v.get("number").and_then(Value::as_u64)?;
    let title = v
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let state = v
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("OPEN")
        .to_string();
    let url = v
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let author = v
        .pointer("/author/login")
        .or_else(|| v.pointer("/author/name"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let body = v
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let labels = v
        .get("labels")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|l| l.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let assignees = v
        .get("assignees")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|a| a.get("login").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let comments_count = v
        .get("comments")
        .and_then(Value::as_array)
        .map(|arr| arr.len() as u64)
        .or_else(|| v.pointer("/comments/totalCount").and_then(Value::as_u64))
        .unwrap_or(0);
    let updated_at = v
        .get("updatedAt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Some(GitHubIssueSummary {
        number,
        title,
        state,
        url,
        author,
        body,
        labels,
        assignees,
        comments_count,
        updated_at,
        linked_session_id: links.get(&number).cloned(),
    })
}

pub(crate) async fn handle(
    h: &NexusEcosystemHub,
    sessions: &SessionManager,
    origin: CallerOrigin,
    req: &ClientRequest,
) -> Option<ServerResponse> {
    let resp = match req {
        ClientRequest::PrList {
            repo_path,
            state,
            limit,
        } => handle_pr_list(h, repo_path, state.as_deref(), *limit).await,
        ClientRequest::PrDetail { repo_path, number } => {
            handle_pr_detail(h, repo_path, *number).await
        }
        ClientRequest::PrCreate {
            repo_path,
            title,
            body,
            base,
            head,
            draft,
        } => {
            if !is_human_origin(origin) {
                return Some(err(
                    "ERR_ORIGIN_FORBIDDEN",
                    "pr_create requires a verified human surface",
                ));
            }
            handle_pr_create(
                h,
                repo_path,
                title,
                body,
                base.as_deref(),
                head.as_deref(),
                *draft,
            )
            .await
        }
        ClientRequest::PrComment {
            repo_path,
            number,
            body,
        } => {
            if !is_human_origin(origin) {
                return Some(err(
                    "ERR_ORIGIN_FORBIDDEN",
                    "pr_comment requires a verified human surface",
                ));
            }
            handle_pr_comment(repo_path, *number, body).await
        }
        ClientRequest::PrLinkSession {
            session_id,
            repo_path,
            pr_number,
            pr_url,
            pr_title,
        } => {
            if !is_human_origin(origin) {
                return Some(err(
                    "ERR_ORIGIN_FORBIDDEN",
                    "pr_link_session requires a verified human surface",
                ));
            }
            handle_pr_link_session(h, sessions, session_id, repo_path, *pr_number, pr_url, pr_title)
                .await
        }
        ClientRequest::PrCheckoutWorktree {
            repo_path,
            number,
            project_id,
        } => {
            if !is_human_origin(origin) {
                return Some(err(
                    "ERR_ORIGIN_FORBIDDEN",
                    "pr_checkout_worktree requires a verified human surface",
                ));
            }
            handle_pr_checkout_worktree(h, sessions, repo_path, *number, project_id.as_deref())
                .await
        }
        ClientRequest::IssueList {
            repo_path,
            state,
            query,
            limit,
        } => handle_issue_list(h, repo_path, state.as_deref(), query.as_deref(), *limit).await,
        ClientRequest::IssueCreate {
            repo_path,
            title,
            body,
            labels,
        } => {
            if !is_human_origin(origin) {
                return Some(err(
                    "ERR_ORIGIN_FORBIDDEN",
                    "issue_create requires a verified human surface",
                ));
            }
            handle_issue_create(h, repo_path, title, body, labels).await
        }
        ClientRequest::IssueComment {
            repo_path,
            number,
            body,
        } => {
            if !is_human_origin(origin) {
                return Some(err(
                    "ERR_ORIGIN_FORBIDDEN",
                    "issue_comment requires a verified human surface",
                ));
            }
            handle_issue_comment(repo_path, *number, body).await
        }
        ClientRequest::IssueSetState {
            repo_path,
            number,
            state,
        } => {
            if !is_human_origin(origin) {
                return Some(err(
                    "ERR_ORIGIN_FORBIDDEN",
                    "issue_set_state requires a verified human surface",
                ));
            }
            handle_issue_set_state(repo_path, *number, state).await
        }
        ClientRequest::IssueOpenWorktreeSession {
            repo_path,
            project_id,
            number,
            title,
            body,
        } => {
            if !is_human_origin(origin) {
                return Some(err(
                    "ERR_ORIGIN_FORBIDDEN",
                    "issue_open_worktree_session requires a verified human surface",
                ));
            }
            handle_issue_open_worktree_session(
                h,
                sessions,
                repo_path,
                project_id,
                *number,
                title,
                body.as_deref(),
            )
            .await
        }
        ClientRequest::CollectDiagnostics {
            client_context,
            recent_client_errors,
        } => handle_collect_diagnostics(h, sessions, client_context.as_deref(), recent_client_errors),
        ClientRequest::SubmitFeedbackIssue {
            title,
            body,
            category,
            repo_slug,
            include_diagnostics,
            recent_client_errors,
            dry_run,
        } => {
            if !*dry_run && !is_human_origin(origin) {
                return Some(err(
                    "ERR_ORIGIN_FORBIDDEN",
                    "submit_feedback_issue requires a verified human surface when dry_run is false",
                ));
            }
            handle_submit_feedback_issue(
                h,
                sessions,
                title,
                body,
                category,
                repo_slug.as_deref(),
                *include_diagnostics,
                recent_client_errors,
                *dry_run,
            )
            .await
        }
        _ => return None,
    };
    Some(resp)
}

async fn handle_pr_list(
    h: &NexusEcosystemHub,
    repo_path: &str,
    state: Option<&str>,
    limit: Option<u32>,
) -> ServerResponse {
    let repo_root = match resolve_git_repo_root(repo_path).await {
        Ok(r) => r,
        Err(msg) => {
            return ServerResponse::PrListResult {
                repo_slug: None,
                cli_available: resolve_gh_bin().is_some(),
                prs: Vec::new(),
                error: Some(msg),
            };
        }
    };
    let repo_slug = detect_repo_slug(&repo_root).await;
    let Some(gh) = resolve_gh_bin() else {
        return ServerResponse::PrListResult {
            repo_slug,
            cli_available: false,
            prs: Vec::new(),
            error: Some("GitHub CLI (`gh`) not found in /opt/homebrew/bin or PATH".into()),
        };
    };
    let state_clean = match state.map(str::trim).unwrap_or("open").to_ascii_lowercase().as_str() {
        "closed" => "closed",
        "merged" => "merged",
        "all" => "all",
        _ => "open",
    };
    let lim = limit.unwrap_or(30).clamp(1, 100).to_string();
    let args: Vec<String> = vec![
        "pr".into(),
        "list".into(),
        "--state".into(),
        state_clean.into(),
        "--limit".into(),
        lim,
        "--json".into(),
        "number,title,state,url,author,headRefName,baseRefName,isDraft,reviewDecision,statusCheckRollup,updatedAt".into(),
    ];
    match run_cmd_timeout(&gh, &repo_root, &args, GH_TIMEOUT_SECS).await {
        Ok(raw) => {
            let repo_ns = repo_link_namespace(&repo_root, repo_slug.as_deref());
            let links = load_github_link_map(h, &format!("pr:{repo_ns}:"));
            let prs: Vec<PullRequestSummary> = serde_json::from_str::<Value>(&raw)
                .ok()
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .filter_map(|item| parse_pr_summary(item, &links))
                .collect();
            ServerResponse::PrListResult {
                repo_slug,
                cli_available: true,
                prs,
                error: None,
            }
        }
        Err(e) => ServerResponse::PrListResult {
            repo_slug,
            cli_available: true,
            prs: Vec::new(),
            error: Some(e),
        },
    }
}

async fn handle_pr_detail(
    h: &NexusEcosystemHub,
    repo_path: &str,
    number: u64,
) -> ServerResponse {
    if number == 0 {
        return err("ERR_INVALID_PR_NUMBER", "PR number must be > 0");
    }
    let repo_root = match resolve_git_repo_root(repo_path).await {
        Ok(r) => r,
        Err(msg) => return err("ERR_INVALID_REPO_PATH", msg),
    };
    let Some(gh) = resolve_gh_bin() else {
        return err("ERR_GH_UNAVAILABLE", "GitHub CLI (`gh`) not found");
    };
    let repo_slug = detect_repo_slug(&repo_root).await;
    let args: Vec<String> = vec![
        "pr".into(),
        "view".into(),
        number.to_string(),
        "--json".into(),
        "number,title,body,state,url,author,headRefName,baseRefName,isDraft,reviewDecision,statusCheckRollup,updatedAt,additions,deletions,changedFiles,mergeable,comments,reviews".into(),
    ];
    let raw = match run_cmd_timeout(&gh, &repo_root, &args, GH_TIMEOUT_SECS).await {
        Ok(s) => s,
        Err(e) => return err("ERR_GH_PR_DETAIL", e),
    };
    let val: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => return err("ERR_GH_PARSE", format!("invalid gh pr view JSON: {e}")),
    };
    let repo_ns = repo_link_namespace(&repo_root, repo_slug.as_deref());
    let links = load_github_link_map(h, &format!("pr:{repo_ns}:"));
    let Some(summary) = parse_pr_summary(&val, &links) else {
        return err("ERR_GH_PARSE", "gh pr view output missing PR number");
    };
    let (_, checks) = summarize_checks_rollup(val.get("statusCheckRollup"));
    let mut comments = Vec::new();
    if let Some(arr) = val.get("comments").and_then(Value::as_array) {
        for c in arr {
            comments.push(PullRequestReviewComment {
                author: c
                    .pointer("/author/login")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_string(),
                body: c
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                created_at: c
                    .get("createdAt")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                state: None,
            });
        }
    }
    if let Some(arr) = val.get("reviews").and_then(Value::as_array) {
        for r in arr {
            let body = r
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let state = r
                .get("state")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if body.is_empty() && state.is_none() {
                continue;
            }
            comments.push(PullRequestReviewComment {
                author: r
                    .pointer("/author/login")
                    .and_then(Value::as_str)
                    .unwrap_or("reviewer")
                    .to_string(),
                body,
                created_at: r
                    .get("submittedAt")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                state,
            });
        }
    }
    let diff_preview = run_cmd_timeout(
        &gh,
        &repo_root,
        &["pr".into(), "diff".into(), number.to_string()],
        GH_TIMEOUT_SECS,
    )
    .await
    .ok()
    .map(|d| bounded_preview(&d, MAX_PR_DIFF_PREVIEW_CHARS));

    ServerResponse::PrDetailResult {
        detail: PullRequestDetail {
            summary,
            body: val
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            additions: val.get("additions").and_then(Value::as_u64).unwrap_or(0),
            deletions: val.get("deletions").and_then(Value::as_u64).unwrap_or(0),
            changed_files: val.get("changedFiles").and_then(Value::as_u64).unwrap_or(0),
            mergeable: val
                .get("mergeable")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            checks,
            comments,
            diff_preview,
        },
    }
}

async fn handle_pr_create(
    h: &NexusEcosystemHub,
    repo_path: &str,
    title: &str,
    body: &str,
    base: Option<&str>,
    head: Option<&str>,
    draft: bool,
) -> ServerResponse {
    if title.trim().is_empty() {
        return err("ERR_INVALID_PR_TITLE", "PR title must not be empty");
    }
    let repo_root = match resolve_git_repo_root(repo_path).await {
        Ok(r) => r,
        Err(msg) => return err("ERR_INVALID_REPO_PATH", msg),
    };
    let Some(gh) = resolve_gh_bin() else {
        return err("ERR_GH_UNAVAILABLE", "GitHub CLI (`gh`) not found");
    };
    let mut args = vec![
        "pr".into(),
        "create".into(),
        "--title".into(),
        title.trim().to_string(),
        "--body".into(),
        body.to_string(),
    ];
    if let Some(b) = base.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--base".into());
        args.push(b.to_string());
    }
    if let Some(hd) = head.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--head".into());
        args.push(hd.to_string());
    }
    if draft {
        args.push("--draft".into());
    }
    let created_url = match run_cmd_timeout(&gh, &repo_root, &args, GH_TIMEOUT_SECS).await {
        Ok(out) => out
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim()
            .to_string(),
        Err(e) => return err("ERR_GH_PR_CREATE", e),
    };
    let view_target = if created_url.is_empty() {
        head.unwrap_or("HEAD").to_string()
    } else {
        created_url.clone()
    };
    let view_args = vec![
        "pr".into(),
        "view".into(),
        view_target,
        "--json".into(),
        "number,title,state,url,author,headRefName,baseRefName,isDraft,reviewDecision,statusCheckRollup,updatedAt".into(),
    ];
    if let Ok(raw) = run_cmd_timeout(&gh, &repo_root, &view_args, GH_TIMEOUT_SECS).await
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && let Some(pr) = parse_pr_summary(&val, &HashMap::new())
    {
        return ServerResponse::PrCreatedResult { pr };
    }
    let _ = h;
    let fallback_num = created_url
        .rsplit('/')
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    ServerResponse::PrCreatedResult {
        pr: PullRequestSummary {
            number: fallback_num,
            title: title.trim().to_string(),
            state: "OPEN".into(),
            url: created_url,
            author: "me".into(),
            head_branch: head.unwrap_or("").to_string(),
            base_branch: base.unwrap_or("").to_string(),
            is_draft: draft,
            review_decision: None,
            checks_summary: None,
            updated_at: String::new(),
            linked_session_id: None,
        },
    }
}

async fn handle_pr_comment(repo_path: &str, number: u64, body: &str) -> ServerResponse {
    if number == 0 || body.trim().is_empty() {
        return err("ERR_INVALID_PR_COMMENT", "PR number and comment body are required");
    }
    let repo_root = match resolve_git_repo_root(repo_path).await {
        Ok(r) => r,
        Err(msg) => return err("ERR_INVALID_REPO_PATH", msg),
    };
    let Some(gh) = resolve_gh_bin() else {
        return err("ERR_GH_UNAVAILABLE", "GitHub CLI (`gh`) not found");
    };
    let args = vec![
        "pr".into(),
        "comment".into(),
        number.to_string(),
        "--body".into(),
        body.to_string(),
    ];
    match run_cmd_timeout(&gh, &repo_root, &args, GH_TIMEOUT_SECS).await {
        Ok(out) => ServerResponse::PrActionResult {
            ok: true,
            summary: if out.trim().is_empty() {
                format!("Comment posted to PR #{number}")
            } else {
                out.trim().to_string()
            },
        },
        Err(e) => ServerResponse::PrActionResult {
            ok: false,
            summary: e,
        },
    }
}

async fn handle_pr_link_session(
    h: &NexusEcosystemHub,
    sessions: &SessionManager,
    session_id: &str,
    repo_path: &str,
    pr_number: u64,
    pr_url: &str,
    pr_title: &str,
) -> ServerResponse {
    let sid = SessionId(session_id.trim().to_string());
    if sid.as_str().is_empty() || sessions.get_actor(&sid).is_err() {
        return err("SESSION_NOT_FOUND", format!("session not found: {session_id}"));
    }
    let repo_root = match resolve_git_repo_root(repo_path).await {
        Ok(r) => r,
        Err(_) => crate::kernel::rpc::expand_tilde_path(repo_path)
            .unwrap_or_else(|_| PathBuf::from(repo_path)),
    };
    let repo_slug = detect_repo_slug(&repo_root).await;
    let repo_ns = repo_link_namespace(&repo_root, repo_slug.as_deref());
    let doc = json!({
        "pr_number": pr_number,
        "pr_url": pr_url,
        "pr_title": pr_title,
        "repo_path": repo_root.to_string_lossy(),
        "repo_slug": repo_slug,
        "updated_at_ms": now_epoch_ms(),
    });
    save_github_link(h, "pr", &repo_ns, pr_number, &sid, &doc).await;
    ServerResponse::PrActionResult {
        ok: true,
        summary: format!("Linked PR #{pr_number} to session {sid}"),
    }
}

async fn handle_pr_checkout_worktree(
    h: &NexusEcosystemHub,
    sessions: &SessionManager,
    repo_path: &str,
    number: u64,
    project_id: Option<&str>,
) -> ServerResponse {
    if number == 0 {
        return err("ERR_INVALID_PR_NUMBER", "PR number must be > 0");
    }
    let repo_root = match resolve_git_repo_root(repo_path).await {
        Ok(r) => r,
        Err(msg) => return err("ERR_INVALID_REPO_PATH", msg),
    };
    let repo_slug = detect_repo_slug(&repo_root).await;
    let mut pr_url: Option<String> = None;
    let mut pr_title: Option<String> = None;
    let mut gh_head_ref: Option<String> = None;
    if let Some(gh) = resolve_gh_bin()
        && let Ok(raw) = run_cmd_timeout(
            &gh,
            &repo_root,
            &[
                "pr".into(),
                "view".into(),
                number.to_string(),
                "--json".into(),
                "url,title,headRefName".into(),
            ],
            GH_TIMEOUT_SECS,
        )
        .await
        && let Ok(v) = serde_json::from_str::<Value>(&raw)
    {
        pr_url = v.get("url").and_then(Value::as_str).map(str::to_string);
        pr_title = v.get("title").and_then(Value::as_str).map(str::to_string);
        gh_head_ref = v
            .get("headRefName")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }

    let branch = format!("pr-{number}");
    let wt_path = repo_root.join(".nexus-worktrees").join(&branch);
    let git_bin = resolve_git_bin();

    if !wt_path.is_dir() {
        let refspec = format!("pull/{number}/head:{branch}");
        let fetch_res = run_cmd_timeout(
            &git_bin,
            &repo_root,
            &["fetch".into(), "origin".into(), refspec],
            GH_TIMEOUT_SECS,
        )
        .await;
        if let Err(fetch_err) = fetch_res {
            // Fallback: fetch headRefName if `pull/<N>/head` wasn't directly addressable.
            let mut recovered = false;
            if let Some(ref hr) = gh_head_ref {
                let alt_refspec = format!("{hr}:{branch}");
                if run_cmd_timeout(
                    &git_bin,
                    &repo_root,
                    &["fetch".into(), "origin".into(), alt_refspec],
                    GH_TIMEOUT_SECS,
                )
                .await
                .is_ok()
                {
                    recovered = true;
                }
            }
            if !recovered {
                // Check if local branch already exists (e.g. local/offline repo testing).
                let has_local = run_cmd_timeout(
                    &git_bin,
                    &repo_root,
                    &[
                        "rev-parse".into(),
                        "--verify".into(),
                        format!("refs/heads/{branch}"),
                    ],
                    5,
                )
                .await
                .is_ok();
                if !has_local {
                    return err(
                        "ERR_PR_FETCH",
                        format!("failed to fetch PR #{number}: {fetch_err}"),
                    );
                }
            }
        }
        if let Some(parent) = wt_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(wt_err) = run_cmd_timeout(
            &git_bin,
            &repo_root,
            &[
                "worktree".into(),
                "add".into(),
                wt_path.to_string_lossy().into_owned(),
                branch.clone(),
            ],
            GH_TIMEOUT_SECS,
        )
        .await
        {
            return err("ERR_PR_WORKTREE", wt_err);
        }
    }

    let canon_wt = std::fs::canonicalize(&wt_path).unwrap_or(wt_path);
    let mut created_session_id = None;
    if let Some(pid_raw) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
        let title = match &pr_title {
            Some(t) if !t.trim().is_empty() => format!("Review PR #{number}: {}", t.trim()),
            _ => format!("Review PR #{number}"),
        };
        match sessions
            .create_session_with_workspace(
                CommandId::new(),
                ProjectId(pid_raw.to_string()),
                title,
                Vec::new(),
                Some(canon_wt.clone()),
            )
            .await
        {
            Ok(summary) => {
                let repo_ns = repo_link_namespace(&repo_root, repo_slug.as_deref());
                let doc = json!({
                    "pr_number": number,
                    "pr_url": pr_url,
                    "pr_title": pr_title,
                    "branch": branch,
                    "worktree_path": canon_wt.to_string_lossy(),
                    "repo_path": repo_root.to_string_lossy(),
                    "repo_slug": repo_slug,
                    "updated_at_ms": now_epoch_ms(),
                });
                save_github_link(h, "pr", &repo_ns, number, &summary.session_id, &doc).await;
                created_session_id = Some(summary.session_id.to_string());
            }
            Err(e) => return e.to_server_error_response(),
        }
    }

    ServerResponse::PrCheckoutWorktreeResult {
        info: PrCheckoutWorktreeInfo {
            pr_number: number,
            branch,
            worktree_path: canon_wt.to_string_lossy().into_owned(),
            session_id: created_session_id,
            pr_url,
            pr_title,
        },
    }
}

async fn handle_issue_list(
    h: &NexusEcosystemHub,
    repo_path: &str,
    state: Option<&str>,
    query: Option<&str>,
    limit: Option<u32>,
) -> ServerResponse {
    let repo_root = match resolve_git_repo_root(repo_path).await {
        Ok(r) => r,
        Err(msg) => {
            return ServerResponse::IssueListResult {
                repo_slug: None,
                cli_available: resolve_gh_bin().is_some(),
                issues: Vec::new(),
                error: Some(msg),
            };
        }
    };
    let repo_slug = detect_repo_slug(&repo_root).await;
    let Some(gh) = resolve_gh_bin() else {
        return ServerResponse::IssueListResult {
            repo_slug,
            cli_available: false,
            issues: Vec::new(),
            error: Some("GitHub CLI (`gh`) not found in /opt/homebrew/bin or PATH".into()),
        };
    };
    let state_clean = match state.map(str::trim).unwrap_or("open").to_ascii_lowercase().as_str() {
        "closed" => "closed",
        "all" => "all",
        _ => "open",
    };
    let lim = limit.unwrap_or(30).clamp(1, 100).to_string();
    let mut args: Vec<String> = vec![
        "issue".into(),
        "list".into(),
        "--state".into(),
        state_clean.into(),
        "--limit".into(),
        lim,
        "--json".into(),
        "number,title,state,url,author,body,labels,assignees,comments,updatedAt".into(),
    ];
    if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--search".into());
        args.push(q.to_string());
    }
    match run_cmd_timeout(&gh, &repo_root, &args, GH_TIMEOUT_SECS).await {
        Ok(raw) => {
            let repo_ns = repo_link_namespace(&repo_root, repo_slug.as_deref());
            let links = load_github_link_map(h, &format!("issue:{repo_ns}:"));
            let issues: Vec<GitHubIssueSummary> = serde_json::from_str::<Value>(&raw)
                .ok()
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .filter_map(|item| parse_issue_summary(item, &links))
                .collect();
            ServerResponse::IssueListResult {
                repo_slug,
                cli_available: true,
                issues,
                error: None,
            }
        }
        Err(e) => ServerResponse::IssueListResult {
            repo_slug,
            cli_available: true,
            issues: Vec::new(),
            error: Some(e),
        },
    }
}

async fn handle_issue_create(
    _h: &NexusEcosystemHub,
    repo_path: &str,
    title: &str,
    body: &str,
    labels: &[String],
) -> ServerResponse {
    if title.trim().is_empty() {
        return err("ERR_INVALID_ISSUE_TITLE", "issue title must not be empty");
    }
    let repo_root = match resolve_git_repo_root(repo_path).await {
        Ok(r) => r,
        Err(msg) => return err("ERR_INVALID_REPO_PATH", msg),
    };
    let Some(gh) = resolve_gh_bin() else {
        return err("ERR_GH_UNAVAILABLE", "GitHub CLI (`gh`) not found");
    };
    let mut args = vec![
        "issue".into(),
        "create".into(),
        "--title".into(),
        title.trim().to_string(),
        "--body".into(),
        body.to_string(),
    ];
    for label in labels {
        let l = label.trim();
        if !l.is_empty() {
            args.push("--label".into());
            args.push(l.to_string());
        }
    }
    let created_url = match run_cmd_timeout(&gh, &repo_root, &args, GH_TIMEOUT_SECS).await {
        Ok(out) => out
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim()
            .to_string(),
        Err(e) => return err("ERR_GH_ISSUE_CREATE", e),
    };
    let num = created_url
        .rsplit('/')
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    if num > 0
        && let Ok(raw) = run_cmd_timeout(
            &gh,
            &repo_root,
            &[
                "issue".into(),
                "view".into(),
                num.to_string(),
                "--json".into(),
                "number,title,state,url,author,body,labels,assignees,comments,updatedAt".into(),
            ],
            GH_TIMEOUT_SECS,
        )
        .await
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && let Some(issue) = parse_issue_summary(&val, &HashMap::new())
    {
        return ServerResponse::IssueCreatedResult { issue };
    }
    ServerResponse::IssueCreatedResult {
        issue: GitHubIssueSummary {
            number: num,
            title: title.trim().to_string(),
            state: "OPEN".into(),
            url: created_url,
            author: "me".into(),
            body: body.to_string(),
            labels: labels.to_vec(),
            assignees: Vec::new(),
            comments_count: 0,
            updated_at: String::new(),
            linked_session_id: None,
        },
    }
}

async fn handle_issue_comment(repo_path: &str, number: u64, body: &str) -> ServerResponse {
    if number == 0 || body.trim().is_empty() {
        return err(
            "ERR_INVALID_ISSUE_COMMENT",
            "issue number and comment body are required",
        );
    }
    let repo_root = match resolve_git_repo_root(repo_path).await {
        Ok(r) => r,
        Err(msg) => return err("ERR_INVALID_REPO_PATH", msg),
    };
    let Some(gh) = resolve_gh_bin() else {
        return err("ERR_GH_UNAVAILABLE", "GitHub CLI (`gh`) not found");
    };
    let args = vec![
        "issue".into(),
        "comment".into(),
        number.to_string(),
        "--body".into(),
        body.to_string(),
    ];
    match run_cmd_timeout(&gh, &repo_root, &args, GH_TIMEOUT_SECS).await {
        Ok(out) => ServerResponse::IssueActionResult {
            ok: true,
            summary: if out.trim().is_empty() {
                format!("Comment posted to Issue #{number}")
            } else {
                out.trim().to_string()
            },
        },
        Err(e) => ServerResponse::IssueActionResult {
            ok: false,
            summary: e,
        },
    }
}

async fn handle_issue_set_state(repo_path: &str, number: u64, state: &str) -> ServerResponse {
    if number == 0 {
        return err("ERR_INVALID_ISSUE_NUMBER", "issue number must be > 0");
    }
    let subcmd = match state.trim().to_ascii_lowercase().as_str() {
        "closed" | "close" => "close",
        "open" | "reopen" => "reopen",
        other => {
            return err(
                "ERR_INVALID_ISSUE_STATE",
                format!("unsupported issue state `{other}` (use `open` or `closed`)"),
            );
        }
    };
    let repo_root = match resolve_git_repo_root(repo_path).await {
        Ok(r) => r,
        Err(msg) => return err("ERR_INVALID_REPO_PATH", msg),
    };
    let Some(gh) = resolve_gh_bin() else {
        return err("ERR_GH_UNAVAILABLE", "GitHub CLI (`gh`) not found");
    };
    let args = vec!["issue".into(), subcmd.into(), number.to_string()];
    match run_cmd_timeout(&gh, &repo_root, &args, GH_TIMEOUT_SECS).await {
        Ok(out) => ServerResponse::IssueActionResult {
            ok: true,
            summary: if out.trim().is_empty() {
                format!("Issue #{number} -> {subcmd}")
            } else {
                out.trim().to_string()
            },
        },
        Err(e) => ServerResponse::IssueActionResult {
            ok: false,
            summary: e,
        },
    }
}

async fn handle_issue_open_worktree_session(
    h: &NexusEcosystemHub,
    sessions: &SessionManager,
    repo_path: &str,
    project_id: &str,
    number: u64,
    title: &str,
    body: Option<&str>,
) -> ServerResponse {
    if number == 0 {
        return err("ERR_INVALID_ISSUE_NUMBER", "issue number must be > 0");
    }
    let pid_clean = project_id.trim();
    if pid_clean.is_empty() {
        return err("ERR_INVALID_PROJECT_ID", "project_id must not be empty");
    }
    let repo_root = match resolve_git_repo_root(repo_path).await {
        Ok(r) => r,
        Err(msg) => return err("ERR_INVALID_REPO_PATH", msg),
    };
    let repo_slug = detect_repo_slug(&repo_root).await;
    let branch = format!("issue-{number}");
    let wt_path = repo_root.join(".nexus-worktrees").join(&branch);

    if !wt_path.is_dir() {
        let root_clone = repo_root.clone();
        let wt_clone = wt_path.clone();
        let branch_clone = branch.clone();
        let wt_res = tokio::task::spawn_blocking(move || -> Result<(), String> {
            if let Some(parent) = wt_clone.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("failed to create worktrees dir: {e}"))?;
            }
            let git_bin = resolve_git_bin();
            let branch_exists = std::process::Command::new(&git_bin)
                .current_dir(&root_clone)
                .args(["rev-parse", "--verify", &format!("refs/heads/{branch_clone}")])
                .env("GIT_TERMINAL_PROMPT", "0")
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            if branch_exists {
                let out = std::process::Command::new(&git_bin)
                    .current_dir(&root_clone)
                    .args([
                        "worktree",
                        "add",
                        &wt_clone.to_string_lossy(),
                        &branch_clone,
                    ])
                    .env("GIT_TERMINAL_PROMPT", "0")
                    .output()
                    .map_err(|e| format!("failed to spawn git worktree add: {e}"))?;
                if !out.status.success() {
                    return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
                }
                Ok(())
            } else {
                GitWorktreePrEngine::new()
                    .create_worktree(&root_clone, &wt_clone, &branch_clone, None)
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            }
        })
        .await;
        match wt_res {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return err("ERR_ISSUE_WORKTREE", e),
            Err(e) => return err("ERR_ISSUE_WORKTREE", format!("issue worktree join error: {e}")),
        }
    }

    let canon_wt = std::fs::canonicalize(&wt_path).unwrap_or(wt_path);
    let session_title = if title.trim().is_empty() {
        format!("Issue #{number}")
    } else {
        format!("Issue #{number}: {}", title.trim())
    };
    let summary = match sessions
        .create_session_with_workspace(
            CommandId::new(),
            ProjectId(pid_clean.to_string()),
            session_title.clone(),
            Vec::new(),
            Some(canon_wt.clone()),
        )
        .await
    {
        Ok(s) => s,
        Err(e) => return e.to_server_error_response(),
    };

    let repo_ns = repo_link_namespace(&repo_root, repo_slug.as_deref());
    let doc = json!({
        "issue_number": number,
        "title": title.trim(),
        "body": body.unwrap_or(""),
        "branch": branch,
        "worktree_path": canon_wt.to_string_lossy(),
        "repo_path": repo_root.to_string_lossy(),
        "repo_slug": repo_slug,
        "updated_at_ms": now_epoch_ms(),
    });
    save_github_link(h, "issue", &repo_ns, number, &summary.session_id, &doc).await;

    ServerResponse::IssueWorktreeSessionResult {
        info: IssueWorktreeSessionInfo {
            issue_number: number,
            branch,
            worktree_path: canon_wt.to_string_lossy().into_owned(),
            session_id: summary.session_id.to_string(),
            project_id: pid_clean.to_string(),
            title: session_title,
        },
    }
}

/// Strictly redacts secrets, tokens, API keys, and local user home paths before diagnostics
/// or feedback issue drafts leave the local machine.
pub fn redact_diagnostics_text(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0usize;

    let is_word_boundary_before = |pos: usize| -> bool {
        pos == 0 || !(bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_')
    };
    let is_kv_boundary_before = |pos: usize| -> bool {
        pos == 0 || !bytes[pos - 1].is_ascii_alphabetic()
    };

    while i < len {
        let rest = &bytes[i..];

        // 1. `sk-[A-Za-z0-9_-]{8,}`
        if is_word_boundary_before(i) && rest.starts_with(b"sk-") {
            let mut j = i + 3;
            while j < len
                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_' || bytes[j] == b'-')
            {
                j += 1;
            }
            if j - (i + 3) >= 8 {
                out.push_str("[REDACTED:API_KEY]");
                i = j;
                continue;
            }
        }

        // 2. GitHub personal / OAuth / fine-grained PAT tokens
        if is_word_boundary_before(i) {
            let gh_prefix = [
                b"github_pat_".as_slice(),
                b"gho_".as_slice(),
                b"ghp_".as_slice(),
                b"ghu_".as_slice(),
                b"ghs_".as_slice(),
                b"ghr_".as_slice(),
            ]
            .into_iter()
            .find(|p| rest.starts_with(p));
            if let Some(pref) = gh_prefix {
                let mut j = i + pref.len();
                while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                    j += 1;
                }
                if j > i + pref.len() {
                    out.push_str("[REDACTED:GH_TOKEN]");
                    i = j;
                    continue;
                }
            }
        }

        // 3. `AIza[A-Za-z0-9_-]+`
        if is_word_boundary_before(i) && rest.starts_with(b"AIza") {
            let mut j = i + 4;
            while j < len
                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_' || bytes[j] == b'-')
            {
                j += 1;
            }
            if j > i + 4 {
                out.push_str("[REDACTED:API_KEY]");
                i = j;
                continue;
            }
        }

        // 3b. Slack tokens (`xoxb-`, `xoxp-`, `xoxa-`, `xoxr-`)
        if is_word_boundary_before(i) {
            let slack_prefix = [
                b"xoxb-".as_slice(),
                b"xoxp-".as_slice(),
                b"xoxa-".as_slice(),
                b"xoxr-".as_slice(),
            ]
            .into_iter()
            .find(|p| rest.starts_with(p));
            if let Some(pref) = slack_prefix {
                let mut j = i + pref.len();
                while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-') {
                    j += 1;
                }
                if j > i + pref.len() {
                    out.push_str("[REDACTED:SLACK_TOKEN]");
                    i = j;
                    continue;
                }
            }
        }

        // 4. `Bearer [A-Za-z0-9._+/=-]+` (case-insensitive `Bearer`)
        if is_word_boundary_before(i)
            && rest.len() >= 7
            && rest[..6].eq_ignore_ascii_case(b"bearer")
            && matches!(rest[6], b' ' | b'\t')
        {
            let mut j = i + 6;
            while j < len && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            let tok_start = j;
            while j < len
                && (bytes[j].is_ascii_alphanumeric()
                    || matches!(bytes[j], b'.' | b'_' | b'-' | b'+' | b'/' | b'='))
            {
                j += 1;
            }
            if j > tok_start {
                out.push_str("[REDACTED:BEARER]");
                i = j;
                continue;
            }
        }

        // 5. `client_secret=...`, `access_token=...`, `secret_key=...`, `password=...`, `api_key=...`, `api-key=...`, `token=...` (case-insensitive)
        if is_kv_boundary_before(i) {
            let kv_prefix = [
                b"client_secret=".as_slice(),
                b"client-secret=".as_slice(),
                b"access_token=".as_slice(),
                b"access-token=".as_slice(),
                b"secret_key=".as_slice(),
                b"secret-key=".as_slice(),
                b"password=".as_slice(),
                b"api_key=".as_slice(),
                b"api-key=".as_slice(),
                b"token=".as_slice(),
            ]
            .into_iter()
            .find(|p| rest.len() >= p.len() && rest[..p.len()].eq_ignore_ascii_case(p));
            if let Some(pref) = kv_prefix {
                let val_start = i + pref.len();
                if val_start < len {
                    let quote = match bytes[val_start] {
                        b'"' => Some(b'"'),
                        b'\'' => Some(b'\''),
                        _ => None,
                    };
                    if let Some(q) = quote {
                        let mut j = val_start + 1;
                        while j < len && bytes[j] != q && bytes[j] != b'\r' && bytes[j] != b'\n' {
                            j += 1;
                        }
                        out.push_str(&input[i..val_start]);
                        out.push(q as char);
                        out.push_str("[REDACTED]");
                        if j < len && bytes[j] == q {
                            out.push(q as char);
                            j += 1;
                        }
                        i = j;
                        continue;
                    } else if input[val_start..].starts_with("[REDACTED]") {
                        let end = val_start + "[REDACTED]".len();
                        out.push_str(&input[i..end]);
                        i = end;
                        continue;
                    } else {
                        let mut j = val_start;
                        while j < len
                            && !bytes[j].is_ascii_whitespace()
                            && !matches!(
                                bytes[j],
                                b'&' | b';' | b',' | b'"' | b'\'' | b')' | b'}' | b']' | b'>' | b'`'
                            )
                        {
                            j += 1;
                        }
                        if j > val_start {
                            out.push_str(&input[i..val_start]);
                            out.push_str("[REDACTED]");
                            i = j;
                            continue;
                        }
                    }
                }
            }
        }

        // 6. `/Users/<username>` and `/home/<username>` -> `~`
        if is_word_boundary_before(i) {
            let home_prefix_len = if rest.starts_with(b"/Users/") {
                Some(7usize)
            } else if rest.starts_with(b"/home/") {
                Some(6usize)
            } else {
                None
            };
            if let Some(plen) = home_prefix_len {
                let user_start = i + plen;
                let mut user_end = user_start;
                for ch in input[user_start..].chars() {
                    if ch.is_whitespace()
                        || matches!(
                            ch,
                            '/' | '\\' | '"' | '\'' | ':' | ',' | ';' | ')' | ']' | '}' | '>' | '`' | '?' | '#' | '\0'
                        )
                    {
                        break;
                    }
                    user_end += ch.len_utf8();
                }
                if user_end > user_start {
                    out.push('~');
                    i = user_end;
                    continue;
                }
            }
        }

        // 7. Windows user directory paths (`C:\Users\<username>\` / `C:\\Users\\<username>\\`) -> `C:\Users\<redacted>\`
        if is_word_boundary_before(i) && rest.len() >= 9 && rest[0].is_ascii_alphabetic() && rest[1] == b':' {
            let win_prefix_len = if rest[2] == b'\\'
                && rest[3..8].eq_ignore_ascii_case(b"users")
                && rest[8] == b'\\'
            {
                Some(9usize)
            } else if rest.len() >= 11
                && rest[2] == b'\\'
                && rest[3] == b'\\'
                && rest[4..9].eq_ignore_ascii_case(b"users")
                && rest[9] == b'\\'
                && rest[10] == b'\\'
            {
                Some(11usize)
            } else {
                None
            };
            if let Some(plen) = win_prefix_len {
                let user_start = i + plen;
                if input[user_start..].starts_with("<redacted>") {
                    let end = user_start + "<redacted>".len();
                    out.push_str(&input[i..end]);
                    i = end;
                    continue;
                }
                let mut user_end = user_start;
                for ch in input[user_start..].chars() {
                    if ch.is_whitespace()
                        || matches!(
                            ch,
                            '/' | '\\' | '"' | '\'' | ':' | ',' | ';' | ')' | ']' | '}' | '>' | '`' | '?' | '#' | '\0'
                        )
                    {
                        break;
                    }
                    user_end += ch.len_utf8();
                }
                if user_end > user_start {
                    out.push_str(&input[i..user_start]);
                    out.push_str("<redacted>");
                    i = user_end;
                    continue;
                }
            }
        }

        let ch = input[i..].chars().next().expect("valid utf-8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn percent_encode_bounded(s: &str, max_encoded_len: usize) -> (String, bool) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len().min(max_encoded_len));
    let mut utf8_buf = [0u8; 4];
    for ch in s.chars() {
        let encoded_bytes = ch.encode_utf8(&mut utf8_buf).as_bytes();
        let needed: usize = encoded_bytes
            .iter()
            .map(|&b| {
                if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                    1
                } else {
                    3
                }
            })
            .sum();
        if out.len() + needed > max_encoded_len {
            return (out, true);
        }
        for &b in encoded_bytes {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                out.push(b as char);
            } else {
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0f) as usize] as char);
            }
        }
    }
    (out, false)
}

fn build_prefilled_github_issue_url(repo_slug: &str, title: &str, body: &str) -> String {
    const TRUNC_SUFFIX: &str = "%0A%0A...%20%28truncated%29";
    let base = format!("https://github.com/{repo_slug}/issues/new?title=");
    let (enc_title, _) = percent_encode_bounded(title, 512);
    let prefix = format!("{base}{enc_title}&body=");
    let remaining = MAX_FEEDBACK_FALLBACK_URL_LEN.saturating_sub(prefix.len());
    let (enc_body, truncated) = percent_encode_bounded(body, remaining);
    if truncated && remaining > TRUNC_SUFFIX.len() {
        let (short_body, _) = percent_encode_bounded(body, remaining - TRUNC_SUFFIX.len());
        format!("{prefix}{short_body}{TRUNC_SUFFIX}")
    } else {
        format!("{prefix}{enc_body}")
    }
}

fn read_feedback_config(h: &NexusEcosystemHub) -> (String, bool) {
    let github_repo = h
        .vault
        .get_redacted_field(&["feedback".to_string(), "github_repo".to_string()])
        .ok()
        .and_then(|(v, _, _, _)| v.as_str().map(str::to_string))
        .filter(|s| nexus_vault::is_valid_github_repo_slug(s))
        .unwrap_or_else(|| DEFAULT_FEEDBACK_GITHUB_REPO.to_string());
    let auto_prompt_on_crash = h
        .vault
        .get_redacted_field(&["feedback".to_string(), "auto_prompt_on_crash".to_string()])
        .ok()
        .and_then(|(v, _, _, _)| v.as_bool())
        .unwrap_or(true);
    (github_repo, auto_prompt_on_crash)
}

fn build_diagnostic_bundle(
    h: &NexusEcosystemHub,
    sessions: &SessionManager,
    client_context: Option<&str>,
    recent_client_errors: &[String],
) -> DiagnosticBundle {
    let app_version = env!("CARGO_PKG_VERSION").to_string();
    let daemon_version = env!("CARGO_PKG_VERSION").to_string();
    let protocol_version = PROTOCOL_VERSION.to_string();
    let os = std::env::consts::OS.to_string();
    let arch = std::env::consts::ARCH.to_string();
    let daemon_boot_id = sessions.boot_id().to_string();
    let active_sessions = sessions.active_session_count();
    let pending_restart_keys = sessions.pending_restart_keys();
    let (github_repo, auto_prompt_on_crash) = read_feedback_config(h);
    let generated_at_ms = now_epoch_ms();

    let skip_n = recent_client_errors
        .len()
        .saturating_sub(MAX_RECENT_CLIENT_ERRORS);
    let recent_errors: Vec<String> = recent_client_errors
        .iter()
        .skip(skip_n)
        .map(|line| redact_diagnostics_text(line.trim()))
        .filter(|line| !line.is_empty())
        .collect();

    let redacted_context = client_context
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(redact_diagnostics_text);

    let pending_display = if pending_restart_keys.is_empty() {
        "none".to_string()
    } else {
        pending_restart_keys.join(", ")
    };

    let mut md = format!(
        "### Nexus Diagnostics\n\
         - **App Version**: `{app_version}`\n\
         - **Daemon Version**: `{daemon_version}`\n\
         - **Protocol Version**: `v{protocol_version}`\n\
         - **Platform**: `{os}/{arch}`\n\
         - **Daemon Boot ID**: `{daemon_boot_id}`\n\
         - **Active Sessions**: `{active_sessions}`\n\
         - **Pending Restart Keys**: `{pending_display}`\n\
         - **Feedback Repo**: `{github_repo}`\n\
         - **Auto-Prompt On Crash**: `{auto_prompt_on_crash}`\n"
    );

    if let Some(ctx) = redacted_context {
        md.push_str("\n#### Client Context\n");
        md.push_str(&ctx);
        md.push('\n');
    }

    if !recent_errors.is_empty() {
        md.push_str("\n#### Recent Errors\n```text\n");
        for line in &recent_errors {
            md.push_str(line);
            md.push('\n');
        }
        md.push_str("```\n");
    }

    let markdown_summary = redact_diagnostics_text(&md);

    DiagnosticBundle {
        app_version,
        daemon_version,
        protocol_version,
        os,
        arch,
        daemon_boot_id,
        active_sessions,
        pending_restart_keys,
        github_repo,
        auto_prompt_on_crash,
        recent_errors,
        generated_at_ms,
        markdown_summary,
    }
}

fn handle_collect_diagnostics(
    h: &NexusEcosystemHub,
    sessions: &SessionManager,
    client_context: Option<&str>,
    recent_client_errors: &[String],
) -> ServerResponse {
    let bundle = build_diagnostic_bundle(h, sessions, client_context, recent_client_errors);
    ServerResponse::DiagnosticBundleResult { bundle }
}

#[allow(clippy::too_many_arguments)]
async fn handle_submit_feedback_issue(
    h: &NexusEcosystemHub,
    sessions: &SessionManager,
    title: &str,
    body: &str,
    category: &str,
    repo_slug_override: Option<&str>,
    include_diagnostics: bool,
    recent_client_errors: &[String],
    dry_run: bool,
) -> ServerResponse {
    let raw_title = title.trim();
    if raw_title.is_empty() {
        return err(
            "ERR_INVALID_FEEDBACK_TITLE",
            "feedback issue title must not be empty",
        );
    }

    let (default_repo, _) = read_feedback_config(h);
    let repo_slug = match repo_slug_override.map(str::trim).filter(|s| !s.is_empty()) {
        Some(custom) => {
            if !nexus_vault::is_valid_github_repo_slug(custom) {
                return err(
                    "ERR_INVALID_GITHUB_REPO",
                    format!(
                        "invalid GitHub repo slug '{custom}' (expected [A-Za-z0-9._-]+/[A-Za-z0-9._-]+)"
                    ),
                );
            }
            custom.to_string()
        }
        None => default_repo,
    };

    let redacted_title = redact_diagnostics_text(raw_title);
    let redacted_category = redact_diagnostics_text(category.trim());
    let redacted_user_body = redact_diagnostics_text(body.trim());

    let mut assembled_body = String::new();
    if !redacted_category.is_empty() {
        assembled_body.push_str(&format!("**Category**: `{redacted_category}`\n\n"));
    }
    if !redacted_user_body.is_empty() {
        assembled_body.push_str(&redacted_user_body);
    }
    if include_diagnostics {
        let bundle = build_diagnostic_bundle(h, sessions, None, recent_client_errors);
        if !assembled_body.is_empty() {
            assembled_body.push_str("\n\n---\n\n");
        }
        assembled_body.push_str(&bundle.markdown_summary);
    }
    let redacted_body = redact_diagnostics_text(&assembled_body);
    let fallback_url =
        build_prefilled_github_issue_url(&repo_slug, &redacted_title, &redacted_body);

    if dry_run {
        return ServerResponse::FeedbackIssueSubmitted {
            result: FeedbackIssueResult {
                submitted: false,
                method: "dry_run".to_string(),
                repo_slug,
                issue_url: fallback_url.clone(),
                issue_number: None,
                fallback_url,
                redacted_body,
                message: "Dry-run preview generated with redacted diagnostics; no GitHub Issue was created.".to_string(),
            },
        };
    }

    let Some(gh) = resolve_gh_bin() else {
        return ServerResponse::FeedbackIssueSubmitted {
            result: FeedbackIssueResult {
                submitted: false,
                method: "browser_fallback".to_string(),
                repo_slug,
                issue_url: fallback_url.clone(),
                issue_number: None,
                fallback_url,
                redacted_body,
                message: "GitHub CLI (`gh`) is not installed; open fallback_url in your browser to submit the prefilled issue.".to_string(),
            },
        };
    };

    let args = vec![
        "issue".to_string(),
        "create".to_string(),
        "-R".to_string(),
        repo_slug.clone(),
        "--title".to_string(),
        redacted_title,
        "--body".to_string(),
        redacted_body.clone(),
    ];
    let temp_cwd = std::env::temp_dir();
    match run_cmd_timeout(&gh, &temp_cwd, &args, GH_TIMEOUT_SECS).await {
        Ok(stdout) => {
            let issue_url = stdout
                .lines()
                .map(str::trim)
                .find(|line| line.starts_with("https://") || line.starts_with("http://"))
                .map(str::to_string)
                .unwrap_or_else(|| stdout.trim().to_string());
            if issue_url.is_empty() {
                return ServerResponse::FeedbackIssueSubmitted {
                    result: FeedbackIssueResult {
                        submitted: false,
                        method: "browser_fallback".to_string(),
                        repo_slug,
                        issue_url: fallback_url.clone(),
                        issue_number: None,
                        fallback_url,
                        redacted_body,
                        message: "gh CLI returned empty output; use fallback_url in your browser to submit.".to_string(),
                    },
                };
            }
            let issue_number = issue_url
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .and_then(|seg| seg.parse::<u64>().ok());
            let message = match issue_number {
                Some(n) => format!("GitHub Issue #{n} created via gh CLI."),
                None => "GitHub Issue created via gh CLI.".to_string(),
            };
            ServerResponse::FeedbackIssueSubmitted {
                result: FeedbackIssueResult {
                    submitted: true,
                    method: "gh_cli".to_string(),
                    repo_slug,
                    issue_url,
                    issue_number,
                    fallback_url,
                    redacted_body,
                    message,
                },
            }
        }
        Err(raw_err) => {
            let safe_err = redact_diagnostics_text(&raw_err);
            ServerResponse::FeedbackIssueSubmitted {
                result: FeedbackIssueResult {
                    submitted: false,
                    method: "browser_fallback".to_string(),
                    repo_slug,
                    issue_url: fallback_url.clone(),
                    issue_number: None,
                    fallback_url,
                    redacted_body,
                    message: format!(
                        "gh CLI unavailable or failed ({safe_err}); open fallback_url in your browser to submit."
                    ),
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_slug_parser_handles_https_ssh_and_scp_remotes() {
        assert_eq!(
            parse_github_slug_from_remote("https://github.com/acme/nexus.git").as_deref(),
            Some("acme/nexus")
        );
        assert_eq!(
            parse_github_slug_from_remote("git@github.com:acme/nexus.git").as_deref(),
            Some("acme/nexus")
        );
        assert_eq!(
            parse_github_slug_from_remote("ssh://git@github.com/acme/nexus").as_deref(),
            Some("acme/nexus")
        );
        assert_eq!(
            parse_github_slug_from_remote("https://gitlab.example.com/a/b.git"),
            None
        );
    }

    #[test]
    fn redact_diagnostics_text_scrubs_secrets_and_user_paths_without_false_positives() {
        let raw = "Crash in /Users/alice/projects/nexus and /home/bob/.config: \
                   sk-live_1234567890abcdef gho_SecretOauth123 ghp_SecretPat456 \
                   github_pat_11AAbbCC_9988 AIzaSyDummyKey123456 \
                   Authorization: Bearer eyJhbGciOi.payload.sig \
                   url=https://example.com?api_key=my_secret_key&access_token=tok_9988 \
                   benign=task-1234567890";
        let out = redact_diagnostics_text(raw);
        assert!(!out.contains("alice"), "username leaked: {out}");
        assert!(!out.contains("bob"), "home username leaked: {out}");
        assert!(out.contains("~/projects/nexus"), "expected ~ path: {out}");
        assert!(out.contains("~/.config"), "expected ~ path: {out}");
        assert!(!out.contains("sk-live_1234567890abcdef"));
        assert!(!out.contains("gho_SecretOauth123"));
        assert!(!out.contains("ghp_SecretPat456"));
        assert!(!out.contains("github_pat_11AAbbCC_9988"));
        assert!(!out.contains("AIzaSyDummyKey123456"));
        assert!(!out.contains("eyJhbGciOi"));
        assert!(!out.contains("my_secret_key"));
        assert!(!out.contains("tok_9988"));
        assert!(out.contains("benign=task-1234567890"), "false positive: {out}");
    }

    #[test]
    fn redact_diagnostics_text_scrubs_slack_tokens_kv_secrets_and_windows_paths() {
        let raw = r#"Slack tokens: xoxb-1234-5678-AbCdEf xoxp-999-aaa xoxa-2-bbCC xoxr-77-zz99
Secrets: password=Hunter2! CLIENT_SECRET="my-oauth-secret" Secret_Key='sk_val_42' API_KEY=k_9911 Access_Token=at_7788
Windows paths: C:\Users\alice\AppData\Local\Nexus\logs.txt and D:\Users\Bob\repo and json="C:\\Users\\charlie\\vault.nxcfg"
Benign: status=ok version=0.2.2"#;
        let out = redact_diagnostics_text(raw);

        for leaked in [
            "xoxb-1234-5678-AbCdEf",
            "xoxp-999-aaa",
            "xoxa-2-bbCC",
            "xoxr-77-zz99",
            "Hunter2!",
            "my-oauth-secret",
            "sk_val_42",
            "k_9911",
            "at_7788",
            "alice",
            "Bob",
            "charlie",
        ] {
            assert!(!out.contains(leaked), "leaked `{leaked}` in: {out}");
        }

        assert_eq!(out.matches("[REDACTED:SLACK_TOKEN]").count(), 4, "out={out}");
        assert!(out.contains("password=[REDACTED]"), "out={out}");
        assert!(out.contains("CLIENT_SECRET=\"[REDACTED]\""), "out={out}");
        assert!(out.contains("Secret_Key='[REDACTED]'"), "out={out}");
        assert!(out.contains("API_KEY=[REDACTED]"), "out={out}");
        assert!(out.contains("Access_Token=[REDACTED]"), "out={out}");
        assert!(
            out.contains(r"C:\Users\<redacted>\AppData\Local\Nexus\logs.txt"),
            "out={out}"
        );
        assert!(out.contains(r"D:\Users\<redacted>\repo"), "out={out}");
        assert!(
            out.contains(r#"json="C:\\Users\\<redacted>\\vault.nxcfg""#),
            "out={out}"
        );
        assert!(out.contains("status=ok version=0.2.2"), "out={out}");

        // Must be strictly idempotent across repeated redaction passes
        let second_pass = redact_diagnostics_text(&out);
        assert_eq!(second_pass, out, "redaction must be idempotent");
    }

    #[test]
    fn fallback_url_is_url_encoded_and_capped_at_4000_chars() {
        let huge_body = "崩溃诊断日志 line\n".repeat(500);
        let url = build_prefilled_github_issue_url(
            "DestroyedTeam/Nexus",
            "Crash Report & Bug",
            &huge_body,
        );
        assert!(url.starts_with("https://github.com/DestroyedTeam/Nexus/issues/new?title="));
        assert!(
            url.len() <= MAX_FEEDBACK_FALLBACK_URL_LEN,
            "fallback_url exceeded 4000 chars: {}",
            url.len()
        );
        assert!(!url.contains(' '), "URL must be percent-encoded: {url}");
    }
}
