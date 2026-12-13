//! `nexus-git-pr`: Worktree isolation, turn-level Git snapshots, and PR check/review inspection
//! backed by `GitPrMcpBackend`.

use crate::error::{McpError, now_epoch_ms};
use crate::router::{InProcessMcpServer, McpCallContext, McpToolDescriptor};
use async_trait::async_trait;
use nexus_types::SessionId;
use parking_lot::RwLock;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use ulid::Ulid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorktreeInfo {
    pub branch: String,
    pub path: String,
    pub head_sha: String,
    pub is_bare: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GitStatusSummary {
    pub branch: String,
    pub head_sha: String,
    pub staged_files: Vec<String>,
    pub modified_files: Vec<String>,
    pub untracked_files: Vec<String>,
    pub clean: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GitTurnSnapshot {
    pub snapshot_id: String,
    pub session_id: SessionId,
    pub tree_oid: String,
    pub label: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PrChecksAndReviews {
    pub pr_number: u64,
    pub head_sha: String,
    pub checks_state: String,
    pub review_decision: String,
    pub unresolved_threads: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PrReviewReplyReceipt {
    pub pr_number: u64,
    pub comment_id: String,
    pub reply_id: String,
    pub posted_at_ms: i64,
}

#[async_trait]
pub trait GitPrMcpBackend: Send + Sync {
    async fn list_worktrees(&self, ctx: &McpCallContext) -> Result<Vec<WorktreeInfo>, McpError>;
    async fn create_worktree(
        &self,
        ctx: &McpCallContext,
        branch: &str,
        base_ref: Option<&str>,
    ) -> Result<WorktreeInfo, McpError>;
    async fn status_summary(&self, ctx: &McpCallContext) -> Result<GitStatusSummary, McpError>;
    async fn capture_turn_snapshot(
        &self,
        ctx: &McpCallContext,
        label: &str,
    ) -> Result<GitTurnSnapshot, McpError>;
    async fn pr_checks_and_reviews(
        &self,
        ctx: &McpCallContext,
        pr_number: u64,
    ) -> Result<PrChecksAndReviews, McpError>;
    async fn pr_reply_review(
        &self,
        ctx: &McpCallContext,
        pr_number: u64,
        comment_id: &str,
        body: &str,
    ) -> Result<PrReviewReplyReceipt, McpError>;

    async fn pr_list(&self, _ctx: &McpCallContext, _state: Option<&str>) -> Result<Value, McpError> {
        Err(McpError::BackendError("pr_list not wired on this backend".into()))
    }
    async fn pr_create(
        &self,
        _ctx: &McpCallContext,
        _title: &str,
        _body: &str,
        _base: Option<&str>,
        _head: Option<&str>,
        _draft: bool,
    ) -> Result<Value, McpError> {
        Err(McpError::BackendError("pr_create not wired on this backend".into()))
    }
    async fn issue_list(
        &self,
        _ctx: &McpCallContext,
        _state: Option<&str>,
    ) -> Result<Value, McpError> {
        Err(McpError::BackendError("issue_list not wired on this backend".into()))
    }
    async fn issue_create(
        &self,
        _ctx: &McpCallContext,
        _title: &str,
        _body: &str,
        _labels: &[String],
    ) -> Result<Value, McpError> {
        Err(McpError::BackendError("issue_create not wired on this backend".into()))
    }
    async fn issue_comment(
        &self,
        _ctx: &McpCallContext,
        _issue_number: u64,
        _body: &str,
    ) -> Result<Value, McpError> {
        Err(McpError::BackendError("issue_comment not wired on this backend".into()))
    }
    async fn issue_set_state(
        &self,
        _ctx: &McpCallContext,
        _issue_number: u64,
        _state: &str,
    ) -> Result<Value, McpError> {
        Err(McpError::BackendError("issue_set_state not wired on this backend".into()))
    }
}

pub struct InMemoryGitPrBackend {
    worktrees: RwLock<Vec<WorktreeInfo>>,
    snapshots: RwLock<Vec<GitTurnSnapshot>>,
    replies: RwLock<Vec<(u64, String, String)>>,
}

impl Default for InMemoryGitPrBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryGitPrBackend {
    pub fn new() -> Self {
        Self {
            worktrees: RwLock::new(vec![WorktreeInfo {
                branch: "main".to_string(),
                path: "/workspace/main".to_string(),
                head_sha: "0123456789abcdef0123456789abcdef01234567".to_string(),
                is_bare: false,
            }]),
            snapshots: RwLock::new(Vec::new()),
            replies: RwLock::new(Vec::new()),
        }
    }
}

#[async_trait]
impl GitPrMcpBackend for InMemoryGitPrBackend {
    async fn list_worktrees(&self, _ctx: &McpCallContext) -> Result<Vec<WorktreeInfo>, McpError> {
        Ok(self.worktrees.read().clone())
    }

    async fn create_worktree(
        &self,
        _ctx: &McpCallContext,
        branch: &str,
        base_ref: Option<&str>,
    ) -> Result<WorktreeInfo, McpError> {
        let digest = blake3::hash(format!("{branch}:{}", base_ref.unwrap_or("HEAD")).as_bytes())
            .to_hex()
            .to_string();
        let info = WorktreeInfo {
            branch: branch.to_string(),
            path: format!("/workspace/worktrees/{}", branch.replace('/', "-")),
            head_sha: digest[..40].to_string(),
            is_bare: false,
        };
        self.worktrees.write().push(info.clone());
        Ok(info)
    }

    async fn status_summary(&self, _ctx: &McpCallContext) -> Result<GitStatusSummary, McpError> {
        let head_sha = self
            .worktrees
            .read()
            .first()
            .map(|w| w.head_sha.clone())
            .unwrap_or_default();
        Ok(GitStatusSummary {
            branch: "main".to_string(),
            head_sha,
            staged_files: Vec::new(),
            modified_files: Vec::new(),
            untracked_files: Vec::new(),
            clean: true,
        })
    }

    async fn capture_turn_snapshot(
        &self,
        ctx: &McpCallContext,
        label: &str,
    ) -> Result<GitTurnSnapshot, McpError> {
        let snap = GitTurnSnapshot {
            snapshot_id: format!("snap_{}", Ulid::new()),
            session_id: ctx.session_id.clone(),
            tree_oid: blake3::hash(label.as_bytes()).to_hex()[..40].to_string(),
            label: label.to_string(),
            created_at_ms: now_epoch_ms(),
        };
        self.snapshots.write().push(snap.clone());
        Ok(snap)
    }

    async fn pr_checks_and_reviews(
        &self,
        _ctx: &McpCallContext,
        pr_number: u64,
    ) -> Result<PrChecksAndReviews, McpError> {
        Ok(PrChecksAndReviews {
            pr_number,
            head_sha: "0123456789abcdef0123456789abcdef01234567".to_string(),
            checks_state: "passed".to_string(),
            review_decision: "approved".to_string(),
            unresolved_threads: 0,
        })
    }

    async fn pr_reply_review(
        &self,
        _ctx: &McpCallContext,
        pr_number: u64,
        comment_id: &str,
        body: &str,
    ) -> Result<PrReviewReplyReceipt, McpError> {
        self.replies
            .write()
            .push((pr_number, comment_id.to_string(), body.to_string()));
        Ok(PrReviewReplyReceipt {
            pr_number,
            comment_id: comment_id.to_string(),
            reply_id: format!("rpl_{}", Ulid::new()),
            posted_at_ms: now_epoch_ms(),
        })
    }
}

pub struct NexusGitPrServer {
    backend: Arc<dyn GitPrMcpBackend>,
}

impl Default for NexusGitPrServer {
    fn default() -> Self {
        Self::new(Arc::new(InMemoryGitPrBackend::new()))
    }
}

impl NexusGitPrServer {
    pub fn new(backend: Arc<dyn GitPrMcpBackend>) -> Self {
        Self { backend }
    }
}

#[async_trait]
impl InProcessMcpServer for NexusGitPrServer {
    fn server_id(&self) -> &str {
        "nexus-git-pr"
    }

    fn domain_summary(&self) -> &str {
        "Git worktree lifecycle, status summaries, shadow turn snapshots, and pull request check/review operations."
    }

    fn tools(&self) -> Vec<McpToolDescriptor> {
        vec![
            McpToolDescriptor::new(
                "nexus-git-pr",
                "git_worktree_list",
                "List active Git worktrees attached to the repository.",
                json!({ "type": "object", "properties": {} }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-git-pr",
                "git_worktree_create",
                "Create an isolated Git worktree on a new branch.",
                json!({
                    "type": "object",
                    "required": ["branch"],
                    "properties": {
                        "branch": { "type": "string" },
                        "base_ref": { "type": "string" }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-git-pr",
                "git_status_summary",
                "Inspect repository branch, HEAD SHA, and staged/modified/untracked file lists.",
                json!({ "type": "object", "properties": {} }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-git-pr",
                "git_turn_snapshot",
                "Capture an immutable shadow Git tree snapshot for deterministic turn rollback.",
                json!({
                    "type": "object",
                    "required": ["label"],
                    "properties": { "label": { "type": "string" } }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-git-pr",
                "pr_checks_and_reviews",
                "Read CI check rollup and code review status for a pull request.",
                json!({
                    "type": "object",
                    "required": ["pr_number"],
                    "properties": { "pr_number": { "type": "integer", "minimum": 1 } }
                }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-git-pr",
                "pr_reply_review",
                "Post a structured reply to an inline pull request review comment.",
                json!({
                    "type": "object",
                    "required": ["pr_number", "comment_id", "body"],
                    "properties": {
                        "pr_number": { "type": "integer", "minimum": 1 },
                        "comment_id": { "type": "string" },
                        "body": { "type": "string" }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-git-pr",
                "pr_list",
                "List pull requests for the current repository via GitHub CLI.",
                json!({
                    "type": "object",
                    "properties": { "state": { "type": "string", "enum": ["open", "closed", "merged", "all"] } }
                }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-git-pr",
                "pr_create",
                "Create a pull request via GitHub CLI.",
                json!({
                    "type": "object",
                    "required": ["title", "body"],
                    "properties": {
                        "title": { "type": "string" },
                        "body": { "type": "string" },
                        "base": { "type": "string" },
                        "head": { "type": "string" },
                        "draft": { "type": "boolean" }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-git-pr",
                "issue_list",
                "List GitHub issues for the current repository.",
                json!({
                    "type": "object",
                    "properties": { "state": { "type": "string", "enum": ["open", "closed", "all"] } }
                }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-git-pr",
                "issue_create",
                "Create a new GitHub issue in the current repository.",
                json!({
                    "type": "object",
                    "required": ["title", "body"],
                    "properties": {
                        "title": { "type": "string" },
                        "body": { "type": "string" },
                        "labels": { "type": "array", "items": { "type": "string" } }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-git-pr",
                "issue_comment",
                "Post a comment on a GitHub issue.",
                json!({
                    "type": "object",
                    "required": ["issue_number", "body"],
                    "properties": {
                        "issue_number": { "type": "integer", "minimum": 1 },
                        "body": { "type": "string" }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-git-pr",
                "issue_set_state",
                "Open or close a GitHub issue.",
                json!({
                    "type": "object",
                    "required": ["issue_number", "state"],
                    "properties": {
                        "issue_number": { "type": "integer", "minimum": 1 },
                        "state": { "type": "string", "enum": ["open", "closed"] }
                    }
                }),
                false,
            ),
        ]
    }

    async fn call_tool(
        &self,
        ctx: &McpCallContext,
        tool_name: &str,
        args: Value,
    ) -> Result<Value, McpError> {
        match tool_name {
            "git_worktree_list" => {
                let list = self.backend.list_worktrees(ctx).await?;
                Ok(json!({ "worktrees": list }))
            }
            "git_worktree_create" => {
                #[derive(Deserialize)]
                struct Args {
                    branch: String,
                    #[serde(default)]
                    base_ref: Option<String>,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                Ok(serde_json::to_value(
                    self.backend
                        .create_worktree(ctx, &p.branch, p.base_ref.as_deref())
                        .await?,
                )?)
            }
            "git_status_summary" => Ok(serde_json::to_value(self.backend.status_summary(ctx).await?)?),
            "git_turn_snapshot" => {
                #[derive(Deserialize)]
                struct Args {
                    label: String,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                Ok(serde_json::to_value(
                    self.backend.capture_turn_snapshot(ctx, &p.label).await?,
                )?)
            }
            "pr_checks_and_reviews" => {
                #[derive(Deserialize)]
                struct Args {
                    pr_number: u64,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                Ok(serde_json::to_value(
                    self.backend.pr_checks_and_reviews(ctx, p.pr_number).await?,
                )?)
            }
            "pr_reply_review" => {
                #[derive(Deserialize)]
                struct Args {
                    pr_number: u64,
                    comment_id: String,
                    body: String,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                Ok(serde_json::to_value(
                    self.backend
                        .pr_reply_review(ctx, p.pr_number, &p.comment_id, &p.body)
                        .await?,
                )?)
            }
            "pr_list" => {
                let state = args.get("state").and_then(Value::as_str);
                self.backend.pr_list(ctx, state).await
            }
            "pr_create" => {
                #[derive(Deserialize)]
                struct Args {
                    title: String,
                    body: String,
                    #[serde(default)]
                    base: Option<String>,
                    #[serde(default)]
                    head: Option<String>,
                    #[serde(default)]
                    draft: bool,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                self.backend
                    .pr_create(ctx, &p.title, &p.body, p.base.as_deref(), p.head.as_deref(), p.draft)
                    .await
            }
            "issue_list" => {
                let state = args.get("state").and_then(Value::as_str);
                self.backend.issue_list(ctx, state).await
            }
            "issue_create" => {
                #[derive(Deserialize)]
                struct Args {
                    title: String,
                    body: String,
                    #[serde(default)]
                    labels: Vec<String>,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                self.backend
                    .issue_create(ctx, &p.title, &p.body, &p.labels)
                    .await
            }
            "issue_comment" => {
                #[derive(Deserialize)]
                struct Args {
                    issue_number: u64,
                    body: String,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                self.backend.issue_comment(ctx, p.issue_number, &p.body).await
            }
            "issue_set_state" => {
                #[derive(Deserialize)]
                struct Args {
                    issue_number: u64,
                    state: String,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                self.backend
                    .issue_set_state(ctx, p.issue_number, &p.state)
                    .await
            }
            _ => Err(McpError::ToolNotFound {
                server_id: self.server_id().to_string(),
                tool_name: tool_name.to_string(),
            }),
        }
    }
}
