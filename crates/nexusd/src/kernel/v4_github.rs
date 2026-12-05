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
    CallerOrigin, CommandId, GitHubIssueSummary, IssueWorktreeSessionInfo, PrCheckoutWorktreeInfo,
    ProjectId, PullRequestCheckItem, PullRequestDetail, PullRequestReviewComment,
    PullRequestSummary, SessionId,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

const GITHUB_LINKS_SESSION_ID: &str = "__github_links__";
const GH_TIMEOUT_SECS: u64 = 15;
const MAX_PR_DIFF_PREVIEW_CHARS: usize = 24 * 1024;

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
                    nexus_policy::ERR_AGENT_PRIVILEGE_DENIED,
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
                    nexus_policy::ERR_AGENT_PRIVILEGE_DENIED,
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
                    nexus_policy::ERR_AGENT_PRIVILEGE_DENIED,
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
                    nexus_policy::ERR_AGENT_PRIVILEGE_DENIED,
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
                    nexus_policy::ERR_AGENT_PRIVILEGE_DENIED,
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
                    nexus_policy::ERR_AGENT_PRIVILEGE_DENIED,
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
                    nexus_policy::ERR_AGENT_PRIVILEGE_DENIED,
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
                    nexus_policy::ERR_AGENT_PRIVILEGE_DENIED,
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
}
