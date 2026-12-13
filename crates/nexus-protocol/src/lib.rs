//! `nexus-protocol`: 9-byte binary multiplexed UDS framing, dual-layer stream/ledger attach
//! cursors, optimistic CAS commands (`command_id`, `expected_state_rev`), and an in-memory
//! `LoopbackDaemon` so `nexus-cli` and `apps/desktop` can build & test in parallel from Day 1.

use bytes::{Buf, BufMut, Bytes, BytesMut};
use nexus_types::{
    AnnotationId, ApprovalDecision, ApprovalId, ApprovalRequest, ArtifactId, ArtifactKind,
    ArtifactRecord, BackgroundTaskSummary, CommandId, ComputerUseRouteDecision,
    ComputerUseSubstrateStatus, ConfigApplyMode, ConfigFieldMeta, ConfigPatchOp,
    ConfigRevisionSummary, ConfigRiskLevel, ContextWindowBreakdown, DaemonRestartStatus,
    DiagnosticBundle, DiffBatchId, ExternalMcpServerConfig, FeedbackIssueResult,
    GitHubIssueSummary, GitWorkspaceStatus, GoalSpec,
    GraphNodeStatus, HtmlCardSpec, IssueWorktreeSessionInfo, MarketplaceSearchQuery,
    McpPromptDescriptor, McpResourceDescriptor, McpServerStatusSummary, ModelOptionSchema,
    ModelRole, ModelRuntimeOptions, ObserverInterventionEvent, OutputDisclosureLevel,
    PROTOCOL_VERSION, PermissionMode, PermissionRuleId, PlanDraftRecord, PlanId, PlanStatus,
    PluginStatusSummary, PrCheckoutWorktreeInfo, ProjectId, ProjectInitKind, ProjectRecord,
    ProjectWorkspaceConfig, PromptAttachment, PromptXRayReport, ProviderHealthEntry,
    PullRequestDetail, PullRequestSummary, QuestionId, QueuedPromptId, QueuedPromptRecord,
    RagHitSummary, RagIndexStats, RewindScope, ScheduledTaskEnriched, ScheduledTaskRecord,
    SecretSidecarSummary, SectionId, SectionRecord, SessionAnnotation, SessionBudget,
    SessionCostSummary, SessionId, SessionOrganizationMeta, SessionSearchHit, SessionStatus,
    SessionSummary, SettingsPresetSummary, SkillSummary, StagedDiffBatchSummary,
    SubAgentGovernanceConfig, SubAgentRequest, SubAgentRunId, SubAgentRunSummary, SubAgentTreeNode,
    SupplyChainAuditReport, TodoStepItem, ToolCallTrace, ToolIconRuntimeMeta, ToolIconSource,
    ToolIconSpec, ToolPermissionRule, TurnUsageSummary, UsageLeaderboardSnapshot,
    UserQuestionAnswer, UserQuestionRequest, WebSearchResultItem, builtin_settings_presets,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;
use tokio::sync::{RwLock, broadcast};

pub const FRAME_HEADER_LEN: usize = 9;
pub const MAX_FRAME_PAYLOAD_LEN: usize = 16 * 1024 * 1024; // 16 MiB hard cap

/// Four multiplexed priority lanes over a single Unix Domain Socket connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum FrameTag {
    /// Highest priority: RPC commands, Steer, approvals, heartbeats (JSON).
    ControlRpc = 0x01,
    /// High priority: durable ledger state transitions, diff summaries (JSON).
    SemanticEvent = 0x02,
    /// Medium priority: high-frequency LLM token & reasoning deltas (UTF-8/JSON).
    TokenDelta = 0x03,
    /// Throughput lane: raw ANSI PTY bytes with independent backpressure.
    PtyStream = 0x04,
}

impl TryFrom<u8> for FrameTag {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0x01 => Ok(Self::ControlRpc),
            0x02 => Ok(Self::SemanticEvent),
            0x03 => Ok(Self::TokenDelta),
            0x04 => Ok(Self::PtyStream),
            other => Err(ProtocolError::UnknownFrameTag(other)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireFrame {
    pub tag: FrameTag,
    pub channel_id: u32,
    pub payload: Bytes,
}

impl WireFrame {
    pub fn encode(&self) -> Result<Bytes, ProtocolError> {
        if self.payload.len() > MAX_FRAME_PAYLOAD_LEN {
            return Err(ProtocolError::PayloadTooLarge {
                len: self.payload.len(),
                max: MAX_FRAME_PAYLOAD_LEN,
            });
        }
        let mut buf = BytesMut::with_capacity(FRAME_HEADER_LEN + self.payload.len());
        buf.put_u32(self.payload.len() as u32);
        buf.put_u8(self.tag as u8);
        buf.put_u32(self.channel_id);
        buf.put_slice(&self.payload);
        Ok(buf.freeze())
    }

    pub fn try_decode(src: &mut BytesMut) -> Result<Option<Self>, ProtocolError> {
        if src.len() < FRAME_HEADER_LEN {
            return Ok(None);
        }
        let payload_len = u32::from_be_bytes([src[0], src[1], src[2], src[3]]) as usize;
        if payload_len > MAX_FRAME_PAYLOAD_LEN {
            return Err(ProtocolError::PayloadTooLarge {
                len: payload_len,
                max: MAX_FRAME_PAYLOAD_LEN,
            });
        }
        let total = FRAME_HEADER_LEN + payload_len;
        if src.len() < total {
            return Ok(None);
        }
        src.advance(4);
        let tag = FrameTag::try_from(src.get_u8())?;
        let channel_id = src.get_u32();
        let payload = src.split_to(payload_len).freeze();
        Ok(Some(Self {
            tag,
            channel_id,
            payload,
        }))
    }
}

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("unknown frame tag: 0x{0:02x}")]
    UnknownFrameTag(u8),
    #[error("frame payload {len} exceeds max {max} bytes")]
    PayloadTooLarge { len: usize, max: usize },
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("session not found: {0}")]
    SessionNotFound(SessionId),
    #[error("optimistic CAS revision conflict: expected {expected}, actual {actual}")]
    RevisionConflict { expected: u64, actual: u64 },
    #[error("approval not found or already resolved: {0}")]
    ApprovalNotFound(ApprovalId),
}

/// Dual-layer cursor sent by CLI or Desktop upon attaching or reconnecting to a session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttachCursor {
    pub last_ledger_seq: u64,
    pub last_stream_seq: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum ClientRequest {
    SetSessionModelOptions {
        session_id: SessionId,
        options: ModelRuntimeOptions,
    },
    ListModelCapabilities,
    ListAvailableModels {
        #[serde(default)]
        force_refresh: bool,
    },
    SetOutputDisclosure {
        level: OutputDisclosureLevel,
    },
    UpsertToolIcon {
        tool_name: String,
        icon: ToolIconSpec,
    },
    ListToolIcons,
    GetPromptXRay {
        session_id: SessionId,
    },
    PreviewHtmlCard {
        card: HtmlCardSpec,
    },
    RenderHtmlCard {
        session_id: SessionId,
        card: HtmlCardSpec,
    },
    UpsertScheduledTask {
        task: ScheduledTaskRecord,
    },
    ListScheduledTasks,
    DeleteScheduledTask {
        task_id: String,
    },
    RunScheduledTaskNow {
        task_id: String,
    },
    SearchPublicMarketplace {
        query: MarketplaceSearchQuery,
    },
    SearchMarketplaceDetailed {
        query: MarketplaceSearchQuery,
    },
    InstallMarketplacePackage {
        package_id: String,
        #[serde(default)]
        local_source_path: Option<std::path::PathBuf>,
    },
    InstallMarketplacePackageFromUrl {
        package_id: String,
        source_url: String,
        #[serde(default)]
        version: Option<String>,
    },
    UninstallMarketplacePackage {
        package_id: String,
    },
    ApplyDiffHunkDecision {
        decision: nexus_types::ApplyDiffHunkDecision,
    },
    SpawnSessionPty {
        session_id: SessionId,
    },
    CloseSessionPty {
        session_id: SessionId,
        pty_id: u64,
    },
    ResizeSessionPty {
        session_id: SessionId,
        pty_id: u64,
        rows: u16,
        cols: u16,
    },
    WriteSessionPtyStdin {
        session_id: SessionId,
        pty_id: u64,
        data: String,
    },
    SetSessionBudget {
        session_id: SessionId,
        budget: SessionBudget,
    },
    SetSessionSsePolicy {
        session_id: SessionId,
        policy: nexus_types::SseStallPolicy,
    },
    Hello {
        protocol_version: u32,
        client_kind: ClientKind,
        client_version: String,
    },
    ListSessions,
    GetSessionTimelineMeta {
        session_id: SessionId,
        #[serde(default)]
        after_ledger_seq: u64,
    },
    CreateSession {
        command_id: CommandId,
        project_id: ProjectId,
        title: String,
        #[serde(default)]
        workspace_root: Option<std::path::PathBuf>,
        #[serde(default)]
        permission_mode: Option<PermissionMode>,
    },
    AttachSession {
        session_id: SessionId,
        cursor: AttachCursor,
    },
    SubmitPrompt {
        command_id: CommandId,
        session_id: SessionId,
        expected_state_rev: u64,
        prompt: String,
    },
    ResolveApproval {
        command_id: CommandId,
        session_id: SessionId,
        approval_id: ApprovalId,
        expected_state_rev: u64,
        decision: ApprovalDecision,
    },
    ProposeConfigPatch {
        command_id: CommandId,
        expected_revision: u64,
        ops: Vec<ConfigPatchOp>,
    },
    GetConfig {
        key: String,
    },
    ExplainConfig {
        key: String,
    },
    ConfigHistory {
        limit: usize,
    },
    RollbackConfig {
        command_id: CommandId,
        target_revision: u64,
        expected_revision: u64,
    },
    SealSecret {
        command_id: CommandId,
        cred_id: String,
        provider_scope: String,
        secret_value: String,
    },
    ListSecretSidecars,
    ListMcpServers,
    ListPlugins {
        query: Option<String>,
    },
    ComputerUseStatus,
    ComputerUseTargets {
        device_id: Option<String>,
    },
    ComputerUseRoute {
        prompt: String,
    },
    ComputerUseCall {
        command_id: CommandId,
        session_id: Option<SessionId>,
        tool_name: String,
        arguments: serde_json::Value,
    },
    ComputerUseEmergencyStop {
        command_id: CommandId,
        reason: String,
    },
    ListProjects,
    RegisterProject {
        command_id: CommandId,
        name: String,
        root_path: String,
    },
    ListSections {
        project_id: Option<ProjectId>,
    },
    UpsertSection {
        command_id: CommandId,
        section_id: Option<SectionId>,
        project_id: ProjectId,
        name: String,
        sort_order: i32,
        collapsed: bool,
    },
    ListSessionMeta {
        project_id: Option<ProjectId>,
    },
    MoveSessionToSection {
        command_id: CommandId,
        session_id: SessionId,
        section_id: Option<SectionId>,
        pinned: Option<bool>,
        #[serde(default)]
        target_project_id: Option<ProjectId>,
    },
    ForkSession {
        command_id: CommandId,
        parent_session_id: SessionId,
        at_ledger_seq: Option<u64>,
        title: Option<String>,
        #[serde(default)]
        target_project_id: Option<ProjectId>,
        #[serde(default)]
        target_section_id: Option<String>,
    },
    DeleteSession {
        command_id: CommandId,
        session_id: SessionId,
    },
    ArchiveSession {
        command_id: CommandId,
        session_id: SessionId,
        archived: bool,
    },
    GitStatus {
        workspace_root: std::path::PathBuf,
    },
    GitCheckoutBranch {
        command_id: CommandId,
        workspace_root: std::path::PathBuf,
        branch: String,
        #[serde(default)]
        create: bool,
    },
    GitCreateWorktree {
        command_id: CommandId,
        workspace_root: std::path::PathBuf,
        worktree_path: std::path::PathBuf,
        branch: String,
        #[serde(default)]
        base_ref: Option<String>,
    },
    GitRemoveWorktree {
        command_id: CommandId,
        workspace_root: std::path::PathBuf,
        worktree_path: std::path::PathBuf,
        #[serde(default)]
        force: bool,
    },
    GitStageAndCommit {
        command_id: CommandId,
        workspace_root: std::path::PathBuf,
        paths: Vec<String>,
        message: String,
    },
    SetSessionPermissionMode {
        command_id: CommandId,
        session_id: SessionId,
        mode: PermissionMode,
    },
    ListPermissionRules,
    UpsertPermissionRule {
        command_id: CommandId,
        rule: ToolPermissionRule,
    },
    DeletePermissionRule {
        command_id: CommandId,
        rule_id: PermissionRuleId,
    },
    AnswerUserQuestion {
        command_id: CommandId,
        session_id: SessionId,
        question_id: QuestionId,
        answers: Vec<UserQuestionAnswer>,
    },
    ListArtifacts {
        session_id: Option<SessionId>,
    },
    CreateArtifact {
        command_id: CommandId,
        session_id: SessionId,
        title: String,
        kind: ArtifactKind,
        language: Option<String>,
        content: String,
    },
    RollbackDiffBatch {
        command_id: CommandId,
        session_id: SessionId,
        batch_id: DiffBatchId,
    },
    ProviderHealthStatus,
    RagIndexPaths {
        command_id: CommandId,
        paths: Vec<String>,
    },
    RagQuery {
        query: String,
        top_k: usize,
        project_id: Option<ProjectId>,
    },
    RagStatus,
    WebSearch {
        query: String,
        limit: usize,
    },
    WebFetch {
        url: String,
        max_bytes: Option<usize>,
    },
    TogglePlugin {
        command_id: CommandId,
        plugin_id: String,
        enabled: bool,
    },
    DispatchSubAgent {
        command_id: CommandId,
        request: SubAgentRequest,
    },
    // --- V3 Flagship Parity RPCs ---
    SubmitPromptRich {
        command_id: CommandId,
        session_id: SessionId,
        expected_state_rev: u64,
        prompt: String,
        #[serde(default)]
        attachments: Vec<PromptAttachment>,
        #[serde(default)]
        output_schema: Option<serde_json::Value>,
    },
    CancelTurn {
        command_id: CommandId,
        session_id: SessionId,
        #[serde(default)]
        reason: Option<String>,
    },
    SteerTurn {
        command_id: CommandId,
        session_id: SessionId,
        guidance: String,
        #[serde(default)]
        weight: Option<f32>,
    },
    QueuePrompt {
        command_id: CommandId,
        session_id: SessionId,
        prompt: String,
        #[serde(default)]
        attachments: Vec<PromptAttachment>,
    },
    ListQueuedPrompts {
        session_id: SessionId,
    },
    EditQueuedPrompt {
        command_id: CommandId,
        session_id: SessionId,
        queue_id: QueuedPromptId,
        prompt: String,
    },
    ReorderQueuedPrompt {
        command_id: CommandId,
        session_id: SessionId,
        queue_id: QueuedPromptId,
        before_queue_id: Option<QueuedPromptId>,
    },
    CancelQueuedPrompt {
        command_id: CommandId,
        session_id: SessionId,
        queue_id: QueuedPromptId,
    },
    PromoteQueuedToSteer {
        command_id: CommandId,
        session_id: SessionId,
        queue_id: QueuedPromptId,
    },
    AskSideQuestion {
        command_id: CommandId,
        session_id: SessionId,
        question: String,
    },
    UpsertAnnotation {
        command_id: CommandId,
        session_id: SessionId,
        #[serde(default)]
        annotation_id: Option<AnnotationId>,
        text: String,
        weight: f32,
        pinned: bool,
        scope: String,
    },
    DeleteAnnotation {
        command_id: CommandId,
        session_id: SessionId,
        annotation_id: AnnotationId,
    },
    ListAnnotations {
        session_id: SessionId,
    },
    GetContextBudget {
        session_id: SessionId,
    },
    GetSessionCost {
        session_id: SessionId,
    },
    CompactSession {
        command_id: CommandId,
        session_id: SessionId,
        #[serde(default)]
        focus_instructions: Option<String>,
    },
    SwitchSessionModel {
        command_id: CommandId,
        session_id: SessionId,
        model_id: String,
        #[serde(default)]
        reasoning_effort: Option<String>,
    },
    GetSessionPlan {
        session_id: SessionId,
    },
    ApprovePlan {
        command_id: CommandId,
        session_id: SessionId,
        plan_id: PlanId,
        #[serde(default)]
        target_mode: Option<PermissionMode>,
    },
    RejectPlan {
        command_id: CommandId,
        session_id: SessionId,
        plan_id: PlanId,
        feedback: String,
    },
    SetSessionGoal {
        command_id: CommandId,
        session_id: SessionId,
        objective: String,
        #[serde(default)]
        verification_command: Option<String>,
        max_iterations: u32,
    },
    StopSessionGoal {
        command_id: CommandId,
        session_id: SessionId,
    },
    UndoLastTurn {
        command_id: CommandId,
        session_id: SessionId,
        #[serde(default)]
        target_ledger_seq: Option<u64>,
        #[serde(default)]
        scope: RewindScope,
    },
    ListSkills,
    InvokeSkill {
        command_id: CommandId,
        session_id: SessionId,
        skill_id: String,
        #[serde(default)]
        arguments: Option<String>,
    },
    UpsertExternalMcpServer {
        command_id: CommandId,
        config: ExternalMcpServerConfig,
    },
    RemoveExternalMcpServer {
        command_id: CommandId,
        server_id: String,
    },
    RestartExternalMcpServer {
        command_id: CommandId,
        server_id: String,
    },
    McpListResources {
        #[serde(default)]
        server_id: Option<String>,
    },
    McpReadResource {
        server_id: String,
        uri: String,
    },
    McpListPrompts {
        #[serde(default)]
        server_id: Option<String>,
    },
    McpGetPrompt {
        server_id: String,
        name: String,
        #[serde(default)]
        arguments: BTreeMap<String, String>,
    },
    ListBackgroundTasks {
        #[serde(default)]
        session_id: Option<SessionId>,
    },
    ReadBackgroundTask {
        task_id: String,
        #[serde(default)]
        tail_lines: Option<usize>,
    },
    SendBackgroundTaskInput {
        command_id: CommandId,
        task_id: String,
        input: String,
    },
    KillBackgroundTask {
        command_id: CommandId,
        task_id: String,
    },
    ListSubAgents {
        #[serde(default)]
        parent_session_id: Option<SessionId>,
    },
    MessageSubAgent {
        command_id: CommandId,
        run_id: SubAgentRunId,
        message: String,
    },
    KillSubAgent {
        command_id: CommandId,
        run_id: SubAgentRunId,
    },
    SearchSessions {
        query: String,
        limit: usize,
    },
    RenameSession {
        command_id: CommandId,
        session_id: SessionId,
        title: String,
    },
    SetSessionBranch {
        command_id: CommandId,
        session_id: SessionId,
        branch: String,
    },
    ListPendingQuestions {
        #[serde(default)]
        session_id: Option<SessionId>,
    },
    MarkSessionHeadless {
        session_id: SessionId,
        headless: bool,
    },
    ExportSession {
        session_id: SessionId,
        format: String,
    },
    /// Safe read-only preview of a workspace-confined file (blocks `..` traversal & L2 secrets).
    ReadWorkspaceFilePreview {
        workspace_root: std::path::PathBuf,
        rel_path: String,
        #[serde(default)]
        max_bytes: Option<usize>,
    },
    /// Automatic provenance-based tool icon resolution (RWI dynamic app / MCP / Skill / builtin).
    ResolveToolIcon {
        tool_name: String,
        #[serde(default)]
        arguments_preview: Option<String>,
        #[serde(default)]
        output_preview: Option<String>,
        #[serde(default)]
        workspace_root: Option<std::path::PathBuf>,
    },
    /// Read persisted recursive SubAgent governance bounds.
    GetSubAgentGovernance,
    /// Persist recursive SubAgent governance bounds (depth / concurrency / per-session total).
    SetSubAgentGovernance {
        command_id: CommandId,
        config: SubAgentGovernanceConfig,
    },
    /// List the full SubAgent parent-child execution tree and live governance counts for a session.
    ListSubAgentTree {
        session_id: SessionId,
    },
    /// Cancel a SubAgent node and optionally cascade-terminate all descendants.
    KillSubAgentTree {
        command_id: CommandId,
        session_id: SessionId,
        run_id: SubAgentRunId,
        cascade: bool,
    },
    /// Dispatch a SubAgent with optional parent_run_id lineage under governance limits.
    DispatchChildSubAgent {
        command_id: CommandId,
        #[serde(default)]
        parent_run_id: Option<SubAgentRunId>,
        request: SubAgentRequest,
    },
    /// Three-source workspace project initialization (CloneGit / AttachLocal / InitBlank).
    InitWorkspaceProject {
        command_id: CommandId,
        kind: ProjectInitKind,
        name: String,
        local_path: std::path::PathBuf,
        #[serde(default)]
        remote_url: Option<String>,
        #[serde(default)]
        default_branch: Option<String>,
        #[serde(default)]
        worktree_by_default: bool,
        #[serde(default)]
        init_script: Option<String>,
    },
    /// Read persisted per-project workspace policy (`worktree_by_default`, `init_script`).
    GetProjectWorkspaceConfig {
        project_id: ProjectId,
    },
    /// List enriched scheduled tasks (metadata + live runtime status + next_run_at_ms).
    ListScheduledTasksEx {
        #[serde(default)]
        project_id: Option<String>,
        #[serde(default)]
        session_id: Option<String>,
    },
    /// Create or update a scheduled task with real prompt and project/session binding.
    UpsertScheduledTaskEx {
        task: ScheduledTaskRecord,
        prompt: String,
        #[serde(default)]
        project_id: Option<String>,
        #[serde(default)]
        session_id: Option<String>,
    },
    /// Trigger a scheduled task immediately and return its enriched runtime state.
    RunScheduledTaskNowEx {
        task_id: String,
    },
    /// Merge a source worktree branch into a target branch with safe conflict detection & abort.
    GitMergeWorktree {
        repo_path: String,
        source_branch: String,
        target_branch: String,
        #[serde(default)]
        delete_source_worktree: bool,
    },
    /// Inspect or prune branches (and attached worktrees) already merged into `base_branch`.
    GitPruneMergedBranches {
        repo_path: String,
        #[serde(default)]
        base_branch: Option<String>,
        #[serde(default)]
        dry_run: bool,
    },
    /// Push a local branch to `origin` (optionally setting upstream tracking).
    GitPushBranch {
        repo_path: String,
        #[serde(default)]
        branch: Option<String>,
        #[serde(default)]
        set_upstream: bool,
    },
    /// List GitHub Pull Requests via `gh` CLI (with linked session metadata).
    PrList {
        repo_path: String,
        #[serde(default)]
        state: Option<String>,
        #[serde(default)]
        limit: Option<u32>,
    },
    /// Read full detail, CI checks, review comments, and diff preview for one Pull Request.
    PrDetail {
        repo_path: String,
        number: u64,
    },
    /// Create a Pull Request via `gh pr create`.
    PrCreate {
        repo_path: String,
        title: String,
        body: String,
        #[serde(default)]
        base: Option<String>,
        #[serde(default)]
        head: Option<String>,
        #[serde(default)]
        draft: bool,
    },
    /// Post a comment on a Pull Request via `gh pr comment`.
    PrComment {
        repo_path: String,
        number: u64,
        body: String,
    },
    /// Link a Pull Request to an existing Nexus session.
    PrLinkSession {
        session_id: String,
        repo_path: String,
        pr_number: u64,
        pr_url: String,
        pr_title: String,
    },
    /// Fetch a PR into an isolated worktree (`.nexus-worktrees/pr-<N>`) and optionally create a Review session.
    PrCheckoutWorktree {
        repo_path: String,
        number: u64,
        #[serde(default)]
        project_id: Option<String>,
    },
    /// List GitHub Issues via `gh issue list` (with linked session metadata).
    IssueList {
        repo_path: String,
        #[serde(default)]
        state: Option<String>,
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        limit: Option<u32>,
    },
    /// Create a GitHub Issue via `gh issue create`.
    IssueCreate {
        repo_path: String,
        title: String,
        body: String,
        #[serde(default)]
        labels: Vec<String>,
    },
    /// Post a comment on a GitHub Issue via `gh issue comment`.
    IssueComment {
        repo_path: String,
        number: u64,
        body: String,
    },
    /// Reopen or close a GitHub Issue via `gh issue close/reopen`.
    IssueSetState {
        repo_path: String,
        number: u64,
        state: String,
    },
    /// Create an isolated worktree (`issue-<N>`) and linked Nexus session for a GitHub Issue.
    IssueOpenWorktreeSession {
        repo_path: String,
        project_id: String,
        number: u64,
        title: String,
        #[serde(default)]
        body: Option<String>,
    },
    /// Aggregate cross-session SQLite token, cache-hit, and cost usage leaderboard by project & day.
    UsageLeaderboard {
        #[serde(default)]
        days: Option<u32>,
    },
    /// Return the full canonical explainable config catalog with `apply_mode` and pending restart keys.
    GetConfigCatalog,
    /// Return whether any `restart_required` config keys have been modified since this `nexusd` boot.
    GetDaemonRestartStatus,
    /// List canonical game-style settings presets (`eco_battery`, `balanced_flagship`, `geek_max`).
    ListSettingsPresets,
    /// Apply a canonical settings preset atomically to Vault config + `SubAgentGovernanceConfig`.
    ApplySettingsPreset {
        preset_id: String,
    },
    /// Collect redacted system, daemon, and client diagnostics for About & Feedback reporting.
    CollectDiagnostics {
        #[serde(default)]
        client_context: Option<String>,
        #[serde(default)]
        recent_client_errors: Vec<String>,
    },
    /// Submit (or dry-run preview) a redacted Feedback / Crash Issue to GitHub (`gh` CLI + browser fallback).
    SubmitFeedbackIssue {
        title: String,
        body: String,
        #[serde(default)]
        category: String,
        #[serde(default)]
        repo_slug: Option<String>,
        #[serde(default)]
        include_diagnostics: bool,
        #[serde(default)]
        recent_client_errors: Vec<String>,
        #[serde(default)]
        dry_run: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClientKind {
    CliTui,
    CliHeadless,
    MacOsDesktop,
    E2eHarness,
    ExternalMcp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ServerResponse {
    ModelCapabilities {
        items: Vec<ModelOptionSchema>,
    },
    AvailableModels {
        items: Vec<ModelOptionSchema>,
        source: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gateway_url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        etag: Option<String>,
        fetched_at_ms: i64,
    },
    SessionModelOptionsSet {
        session_id: SessionId,
    },
    SessionBudgetSet {
        session_id: SessionId,
    },
    SessionSsePolicySet {
        session_id: SessionId,
    },
    OutputDisclosureSet {
        level: OutputDisclosureLevel,
    },
    ToolIconUpserted {
        tool_name: String,
    },
    ToolIconList {
        items: Vec<(String, ToolIconSpec)>,
    },
    PromptXRay {
        report: PromptXRayReport,
    },
    HtmlCardPreviewed {
        title: String,
        accepted: bool,
    },
    ScheduledTasks {
        tasks: Vec<ScheduledTaskRecord>,
    },
    ScheduledTaskRan {
        task_id: String,
        started: bool,
    },
    ScheduledTaskDeleted {
        task_id: String,
    },
    MarketplaceSearchResults {
        package_ids: Vec<String>,
    },
    MarketplaceSearchDetailedResults {
        package_ids: Vec<String>,
        source: String,
        items: Vec<MarketplaceSearchItem>,
    },
    MarketplacePackageInstalled {
        package_id: String,
        installed: bool,
        audit: SupplyChainAuditReport,
    },
    MarketplacePackageInstalledDetailed {
        package_id: String,
        installed: bool,
        audit: SupplyChainAuditReport,
        source_url: Option<String>,
        version: Option<String>,
    },
    MarketplacePackageUninstalled {
        package_id: String,
    },
    DiffHunkDecisionApplied {
        persisted: bool,
    },
    SessionPtySpawned {
        session_id: SessionId,
        pty_id: u64,
    },
    HtmlCardRendered {
        title: String,
    },
    HelloAck {
        protocol_version: u32,
        daemon_boot_id: String,
        daemon_version: String,
    },
    SessionList {
        sessions: Vec<SessionSummary>,
    },
    SessionTimelineMeta {
        session_id: SessionId,
        created_at_ms: i64,
        updated_at_ms: i64,
        event_timestamps: Vec<LedgerEventTimestamp>,
    },
    SessionCreated {
        summary: SessionSummary,
    },
    Attached {
        summary: SessionSummary,
        missed_events: Vec<SemanticEvent>,
    },
    CommandApplied {
        command_id: CommandId,
        new_state_rev: u64,
    },
    AlreadyResolvedIdempotent {
        command_id: CommandId,
        current_state_rev: u64,
        resolved_by: String,
    },
    ConfigValue {
        key: String,
        value: serde_json::Value,
        redacted: bool,
        risk_level: ConfigRiskLevel,
        current_revision: u64,
        meta: Option<ConfigFieldMeta>,
    },
    ConfigExplained {
        meta: ConfigFieldMeta,
    },
    ConfigHistoryList {
        current_revision: u64,
        entries: Vec<ConfigRevisionSummary>,
    },
    SecretSealed {
        cred_id: String,
        sidecar: SecretSidecarSummary,
    },
    SecretSidecarList {
        sidecars: Vec<SecretSidecarSummary>,
    },
    McpServerList {
        servers: Vec<McpServerStatusSummary>,
    },
    PluginCatalog {
        plugins: Vec<PluginStatusSummary>,
    },
    ComputerUseStatusReport {
        status: ComputerUseSubstrateStatus,
    },
    ComputerUseTargetsReport {
        substrate: String,
        targets: serde_json::Value,
    },
    ComputerUseRouteReport {
        decision: ComputerUseRouteDecision,
    },
    ComputerUseCallResult {
        tool_name: String,
        risk_level: ConfigRiskLevel,
        output: serde_json::Value,
    },
    ComputerUseStopped {
        released_leases: usize,
        canceled_ops: usize,
        note: String,
    },
    ProjectList {
        projects: Vec<ProjectRecord>,
    },
    ProjectRegistered {
        project: ProjectRecord,
    },
    SectionList {
        sections: Vec<SectionRecord>,
    },
    SectionUpserted {
        section: SectionRecord,
    },
    SessionMetaList {
        items: Vec<SessionOrganizationMeta>,
    },
    SessionForked {
        summary: SessionSummary,
        meta: SessionOrganizationMeta,
    },
    PermissionRuleList {
        rules: Vec<ToolPermissionRule>,
    },
    ArtifactList {
        artifacts: Vec<ArtifactRecord>,
    },
    ArtifactCreated {
        artifact: ArtifactRecord,
    },
    DiffBatchRolledBack {
        batch_id: DiffBatchId,
        restored_files: Vec<String>,
    },
    ProviderHealthReport {
        entries: Vec<ProviderHealthEntry>,
        total_cost_usd: f64,
    },
    RagIndexReport {
        stats: RagIndexStats,
    },
    RagQueryResults {
        hits: Vec<RagHitSummary>,
        provider: String,
    },
    WebSearchResults {
        results: Vec<WebSearchResultItem>,
        provider: String,
    },
    WebFetchResult {
        url: String,
        title: String,
        markdown: String,
        truncated: bool,
    },
    SubAgentDispatched {
        run_id: SubAgentRunId,
        status: String,
    },
    TurnCancelAck {
        command_id: CommandId,
        cancelled: bool,
        new_state_rev: u64,
    },
    QueuedPromptList {
        items: Vec<QueuedPromptRecord>,
    },
    SideQuestionAnswer {
        session_id: SessionId,
        question: String,
        answer: String,
        model_id: String,
        ledger_mutated: bool,
    },
    AnnotationList {
        annotations: Vec<SessionAnnotation>,
    },
    AnnotationUpserted {
        annotation: SessionAnnotation,
        #[serde(default)]
        new_state_rev: u64,
    },
    ContextBudgetReport {
        breakdown: ContextWindowBreakdown,
    },
    SessionCostReport {
        cost: SessionCostSummary,
    },
    SessionCompactedReport {
        epoch: u64,
        compacted_through_ledger_seq: u64,
        summary_preview: String,
        tokens_before: u64,
        tokens_after: u64,
    },
    SessionModelSwitchedReport {
        previous_model: Option<String>,
        new_model: String,
        reasoning_effort: Option<String>,
        auto_compacted: bool,
        breakdown: ContextWindowBreakdown,
    },
    SessionPlanReport {
        plan: Option<PlanDraftRecord>,
        steps: Vec<TodoStepItem>,
    },
    GoalStatusReport {
        goal: Option<GoalSpec>,
    },
    TurnRewoundReport {
        target_ledger_seq: u64,
        scope: RewindScope,
        restored_files: Vec<String>,
    },
    SkillCatalog {
        skills: Vec<SkillSummary>,
    },
    SkillInvoked {
        skill_id: String,
        name: String,
        allowed_tools: Vec<String>,
    },
    ExternalMcpServerSaved {
        config: ExternalMcpServerConfig,
        tool_count: usize,
        status: String,
    },
    McpResourceList {
        resources: Vec<McpResourceDescriptor>,
    },
    McpResourceContent {
        server_id: String,
        uri: String,
        mime_type: Option<String>,
        text: String,
    },
    McpPromptList {
        prompts: Vec<McpPromptDescriptor>,
    },
    McpPromptContent {
        server_id: String,
        name: String,
        messages: Vec<serde_json::Value>,
    },
    BackgroundTaskList {
        tasks: Vec<BackgroundTaskSummary>,
    },
    BackgroundTaskOutput {
        task: BackgroundTaskSummary,
    },
    SubAgentList {
        runs: Vec<SubAgentRunSummary>,
    },
    SessionSearchResults {
        hits: Vec<SessionSearchHit>,
    },
    SessionExported {
        session_id: SessionId,
        format: String,
        content: String,
    },
    GitStatusResult {
        status: GitWorkspaceStatus,
    },
    WorkspaceFilePreview {
        path: String,
        language: String,
        content: String,
        total_lines: usize,
        truncated: bool,
    },
    ResolvedToolIcon {
        meta: ToolIconRuntimeMeta,
    },
    SubAgentGovernance {
        config: SubAgentGovernanceConfig,
    },
    SubAgentTree {
        nodes: Vec<SubAgentTreeNode>,
        governance: SubAgentGovernanceConfig,
        active_count: usize,
        total_count: usize,
    },
    SubAgentTreeKilled {
        killed_run_ids: Vec<SubAgentRunId>,
    },
    WorkspaceProjectInitialized {
        project: ProjectRecord,
        #[serde(default)]
        branch: Option<String>,
        initialized_git: bool,
        #[serde(default)]
        init_script_ok: Option<bool>,
        #[serde(default)]
        init_script_output: Option<String>,
    },
    ProjectWorkspaceConfigResult {
        config: Option<ProjectWorkspaceConfig>,
    },
    ScheduledTasksExResult {
        tasks: Vec<ScheduledTaskEnriched>,
    },
    ScheduledTaskTriggered {
        task: ScheduledTaskEnriched,
    },
    GitMergeWorktreeResult {
        merged: bool,
        source_branch: String,
        target_branch: String,
        conflicts: Vec<String>,
        summary: String,
        status: GitWorkspaceStatus,
    },
    GitPruneMergedResult {
        base_branch: String,
        active_branches: Vec<String>,
        merged_branches: Vec<String>,
        pruned_branches: Vec<String>,
        pruned_worktrees: Vec<String>,
        dry_run: bool,
        status: GitWorkspaceStatus,
    },
    GitActionResult {
        ok: bool,
        summary: String,
        status: GitWorkspaceStatus,
    },
    PrListResult {
        repo_slug: Option<String>,
        cli_available: bool,
        prs: Vec<PullRequestSummary>,
        error: Option<String>,
    },
    PrDetailResult {
        detail: PullRequestDetail,
    },
    PrCreatedResult {
        pr: PullRequestSummary,
    },
    PrActionResult {
        ok: bool,
        summary: String,
    },
    PrCheckoutWorktreeResult {
        info: PrCheckoutWorktreeInfo,
    },
    IssueListResult {
        repo_slug: Option<String>,
        cli_available: bool,
        issues: Vec<GitHubIssueSummary>,
        error: Option<String>,
    },
    IssueCreatedResult {
        issue: GitHubIssueSummary,
    },
    IssueActionResult {
        ok: bool,
        summary: String,
    },
    IssueWorktreeSessionResult {
        info: IssueWorktreeSessionInfo,
    },
    UsageLeaderboardResult {
        leaderboard: UsageLeaderboardSnapshot,
    },
    ConfigCatalogResult {
        fields: Vec<ConfigFieldMeta>,
        pending_restart_keys: Vec<String>,
        daemon_boot_id: String,
    },
    DaemonRestartStatusResult {
        status: DaemonRestartStatus,
    },
    SettingsPresetsResult {
        presets: Vec<SettingsPresetSummary>,
        active_preset: String,
    },
    SettingsPresetApplied {
        preset_id: String,
        applied_keys: Vec<String>,
        apply_mode: ConfigApplyMode,
        restart_required_keys: Vec<String>,
        subagent_governance: SubAgentGovernanceConfig,
    },
    DiagnosticBundleResult {
        bundle: DiagnosticBundle,
    },
    FeedbackIssueSubmitted {
        result: FeedbackIssueResult,
    },
    PendingQuestionList {
        items: Vec<serde_json::Value>,
    },
    Error {
        code: String,
        message: String,
    },
}

fn loopback_model_items() -> Vec<ModelOptionSchema> {
    ["auto/deepseek-v4-pro", "auto/deepseek-v4.1-flash", "group/chatgpt-auto", "codex/gpt-6-luna", "group/glm-5.4", "group/kimi-k3.1-pro"].iter().map(|id| ModelOptionSchema {
        model_id: (*id).into(), provider: "magpie".into(), context_window: 128_000, max_output_tokens: 16_384,
        reasoning_efforts: vec!["low".into(), "medium".into(), "high".into()], service_tiers: vec!["priority".into()], verbosities: vec!["low".into(), "medium".into(), "high".into()], supports_thinking_budget: true, supports_vision: true, supports_pdf: true, supports_prompt_caching: true,
        display_name: None, owned_by: Some("magpie".into()), modalities: None, supports_reasoning: Some(true), supports_tool_call: Some(true), pricing_prompt: None, pricing_completion: None, pricing_cache_read: None, catalog_source: Some("fallback".into()),
    }).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MarketplaceSearchItem {
    pub package_id: String,
    pub name: String,
    pub source: String,
    pub source_url: Option<String>,
    pub version: Option<String>,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SemanticEvent {
    pub session_id: SessionId,
    pub ledger_seq: u64,
    pub state_rev: u64,
    pub payload: SemanticEventPayload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LedgerEventTimestamp {
    pub ledger_seq: u64,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum SemanticEventPayload {
    SessionCreated {
        title: String,
    },
    UserPromptCommitted {
        prompt: String,
    },
    ApprovalPending {
        request: ApprovalRequest,
    },
    ApprovalResolved {
        approval_id: ApprovalId,
        decision: ApprovalDecision,
        resolved_by: String,
    },
    TurnCompleted {
        summary: String,
        #[serde(default)]
        usage: Option<TurnUsageSummary>,
    },
    TurnFailed {
        code: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        partial_summary: Option<String>,
    },
    ReasoningSegment {
        superstep: u32,
        segment_id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
    },
    AssistantSegment {
        superstep: u32,
        segment_id: String,
        text: String,
        #[serde(default)]
        is_final: bool,
    },
    HtmlCardRendered {
        title: String,
        html: String,
    },
    ObserverIntervention {
        intervention: ObserverInterventionEvent,
    },
    StreamStalled {
        idle_ms: u64,
    },
    ToolCallObserved {
        trace: ToolCallTrace,
    },
    UserQuestionPending {
        request: UserQuestionRequest,
    },
    UserQuestionAnswered {
        question_id: QuestionId,
        answers: Vec<UserQuestionAnswer>,
        answered_by: String,
    },
    GraphNodeTransition {
        node: String,
        status: GraphNodeStatus,
        attempt: u32,
        detail: Option<String>,
    },
    SubAgentSpawned {
        run_id: SubAgentRunId,
        role: ModelRole,
        objective: String,
    },
    SubAgentCompleted {
        run_id: SubAgentRunId,
        succeeded: bool,
        summary: String,
        duration_ms: u64,
    },
    StagedDiffBatch {
        batch: StagedDiffBatchSummary,
    },
    ArtifactPublished {
        artifact: ArtifactRecord,
    },
    PermissionModeChanged {
        mode: PermissionMode,
        changed_by: String,
    },
    TurnCancelled {
        reason: String,
        partial_summary: Option<String>,
    },
    TurnSteered {
        guidance: String,
        weight: f32,
        steered_by: String,
    },
    QueueUpdated {
        queued: Vec<QueuedPromptRecord>,
    },
    AnnotationUpdated {
        annotations: Vec<SessionAnnotation>,
    },
    ContextBudgetUpdated {
        breakdown: ContextWindowBreakdown,
    },
    SessionCompacted {
        epoch: u64,
        compacted_through_ledger_seq: u64,
        summary_preview: String,
        tokens_before: u64,
        tokens_after: u64,
    },
    SessionModelSwitched {
        previous_model: Option<String>,
        new_model: String,
        reasoning_effort: Option<String>,
        auto_compacted: bool,
    },
    PlanProposed {
        plan: PlanDraftRecord,
    },
    PlanDecisionRecorded {
        plan_id: PlanId,
        status: PlanStatus,
        feedback: Option<String>,
    },
    TodoChecklistUpdated {
        steps: Vec<TodoStepItem>,
    },
    GoalProgressUpdated {
        goal: GoalSpec,
    },
    TurnRewound {
        target_ledger_seq: u64,
        scope: RewindScope,
        restored_files: Vec<String>,
    },
    SkillActivated {
        skill_id: String,
        name: String,
        allowed_tools: Vec<String>,
    },
    McpCatalogChanged {
        server_id: String,
        tool_count: usize,
        status: String,
    },
    ComputerUseStatusChanged {
        active_leases: Vec<String>,
        hud_active: bool,
        last_action: Option<String>,
    },
    UserQuestionExpired {
        question_id: String,
        reason: String,
    },
    SessionRenamed {
        title: String,
    },
    PhaseCheckpoint {
        phase: String,
        summary: String,
        completed_steps: Vec<String>,
        next_focus: Option<String>,
    },
    CourseCorrection {
        reason: String,
        action: String,
        guidance: String,
    },
    StreamLagged {
        skipped: u64,
    },
}

/// In-memory `LoopbackDaemon` implementing `nexus-protocol` semantics for Day-1 parallel
/// development & testing of `nexus-cli` (`T3`) and `apps/desktop` (`T4`) before `nexusd` (`T1`) merges.
#[derive(Clone)]
pub struct LoopbackDaemon {
    boot_id: String,
    state: Arc<RwLock<LoopbackState>>,
    events_tx: broadcast::Sender<SemanticEvent>,
}

struct SessionRecord {
    summary: SessionSummary,
    ledger: Vec<SemanticEvent>,
    created_at_ms: i64,
    event_timestamps: BTreeMap<u64, i64>,
    pending_approvals: BTreeMap<ApprovalId, ApprovalRequest>,
    resolved_approvals: BTreeMap<ApprovalId, String>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn record_loopback_event(rec: &mut SessionRecord, event: SemanticEvent) {
    let now = now_ms();
    rec.summary.updated_at_ms = rec.summary.updated_at_ms.max(now);
    rec.event_timestamps.insert(event.ledger_seq, now);
    rec.ledger.push(event);
}

#[derive(Default)]
struct LoopbackState {
    sessions: BTreeMap<SessionId, SessionRecord>,
    projects: BTreeMap<ProjectId, ProjectRecord>,
    sections: BTreeMap<SectionId, SectionRecord>,
    session_meta: BTreeMap<SessionId, SessionOrganizationMeta>,
    permission_rules: BTreeMap<PermissionRuleId, ToolPermissionRule>,
    artifacts: BTreeMap<ArtifactId, ArtifactRecord>,
    subagent_governance: SubAgentGovernanceConfig,
    subagent_tree: BTreeMap<SubAgentRunId, SubAgentTreeNode>,
}

impl Default for LoopbackDaemon {
    fn default() -> Self {
        Self::new()
    }
}

impl LoopbackDaemon {
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(512);
        Self {
            boot_id: format!("loopback_{}", ulid::Ulid::new()),
            state: Arc::new(RwLock::new(LoopbackState::default())),
            events_tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SemanticEvent> {
        self.events_tx.subscribe()
    }

    pub async fn handle(
        &self,
        client_label: &str,
        req: ClientRequest,
    ) -> Result<ServerResponse, ProtocolError> {
        match req {
            ClientRequest::Hello { .. } => Ok(ServerResponse::HelloAck {
                protocol_version: PROTOCOL_VERSION,
                daemon_boot_id: self.boot_id.clone(),
                daemon_version: env!("CARGO_PKG_VERSION").to_string(),
            }),
            ClientRequest::ListSessions => {
                let guard = self.state.read().await;
                let sessions = guard.sessions.values().map(|r| r.summary.clone()).collect();
                Ok(ServerResponse::SessionList { sessions })
            }
            ClientRequest::GetSessionTimelineMeta {
                session_id,
                after_ledger_seq,
            } => {
                let guard = self.state.read().await;
                let rec = guard
                    .sessions
                    .get(&session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(session_id.clone()))?;
                let event_timestamps = rec
                    .event_timestamps
                    .range(after_ledger_seq..)
                    .filter(|(ledger_seq, _)| **ledger_seq > after_ledger_seq)
                    .map(|(&ledger_seq, &created_at_ms)| LedgerEventTimestamp {
                        ledger_seq,
                        created_at_ms,
                    })
                    .collect();
                Ok(ServerResponse::SessionTimelineMeta {
                    session_id,
                    created_at_ms: rec.created_at_ms,
                    updated_at_ms: rec.summary.updated_at_ms,
                    event_timestamps,
                })
            }
            ClientRequest::ListAvailableModels { .. } => Ok(ServerResponse::AvailableModels {
                items: loopback_model_items(), source: "fallback".into(), gateway_url: None, etag: None, fetched_at_ms: 0,
            }),
            ClientRequest::ListModelCapabilities => Ok(ServerResponse::ModelCapabilities { items: loopback_model_items() }),
            ClientRequest::CreateSession {
                project_id, title, ..
            } => {
                let session_id = SessionId::new();
                let mut summary = SessionSummary {
                    session_id: session_id.clone(),
                    project_id,
                    title: title.clone(),
                    worktree_path: None,
                    branch: None,
                    status: SessionStatus::Idle,
                    state_rev: 1,
                    last_ledger_seq: 1,
                    last_stream_seq: 0,
                    updated_at_ms: 0,
                };
                let ev = SemanticEvent {
                    session_id: session_id.clone(),
                    ledger_seq: 1,
                    state_rev: 1,
                    payload: SemanticEventPayload::SessionCreated { title },
                };
                summary.last_ledger_seq = ev.ledger_seq;
                let created_at_ms = now_ms();
                summary.updated_at_ms = created_at_ms;
                let mut event_timestamps = BTreeMap::new();
                event_timestamps.insert(ev.ledger_seq, created_at_ms);
                let mut guard = self.state.write().await;
                guard.sessions.insert(
                    session_id,
                    SessionRecord {
                        summary: summary.clone(),
                        ledger: vec![ev.clone()],
                        created_at_ms,
                        event_timestamps,
                        pending_approvals: BTreeMap::new(),
                        resolved_approvals: BTreeMap::new(),
                    },
                );
                let _ = self.events_tx.send(ev);
                Ok(ServerResponse::SessionCreated { summary })
            }
            ClientRequest::AttachSession { session_id, cursor } => {
                let guard = self.state.read().await;
                let rec = guard
                    .sessions
                    .get(&session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(session_id.clone()))?;
                let missed_events = rec
                    .ledger
                    .iter()
                    .filter(|e| e.ledger_seq > cursor.last_ledger_seq)
                    .cloned()
                    .collect();
                Ok(ServerResponse::Attached {
                    summary: rec.summary.clone(),
                    missed_events,
                })
            }
            ClientRequest::SubmitPrompt {
                command_id,
                session_id,
                expected_state_rev,
                prompt,
            } => {
                let mut guard = self.state.write().await;
                let rec = guard
                    .sessions
                    .get_mut(&session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(session_id.clone()))?;
                if rec.summary.state_rev != expected_state_rev {
                    return Err(ProtocolError::RevisionConflict {
                        expected: expected_state_rev,
                        actual: rec.summary.state_rev,
                    });
                }
                rec.summary.state_rev += 1;
                rec.summary.last_ledger_seq += 1;
                rec.summary.status = SessionStatus::Running;
                let ev = SemanticEvent {
                    session_id: session_id.clone(),
                    ledger_seq: rec.summary.last_ledger_seq,
                    state_rev: rec.summary.state_rev,
                    payload: SemanticEventPayload::UserPromptCommitted { prompt },
                };
                record_loopback_event(rec, ev.clone());
                let _ = self.events_tx.send(ev);
                Ok(ServerResponse::CommandApplied {
                    command_id,
                    new_state_rev: rec.summary.state_rev,
                })
            }
            ClientRequest::ResolveApproval {
                command_id,
                session_id,
                approval_id,
                expected_state_rev,
                decision,
            } => {
                let mut guard = self.state.write().await;
                let rec = guard
                    .sessions
                    .get_mut(&session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(session_id.clone()))?;
                if let Some(resolved_by) = rec.resolved_approvals.get(&approval_id) {
                    return Ok(ServerResponse::AlreadyResolvedIdempotent {
                        command_id,
                        current_state_rev: rec.summary.state_rev,
                        resolved_by: resolved_by.clone(),
                    });
                }
                if !rec.pending_approvals.contains_key(&approval_id) {
                    return Err(ProtocolError::ApprovalNotFound(approval_id));
                }
                if rec.summary.state_rev != expected_state_rev {
                    return Err(ProtocolError::RevisionConflict {
                        expected: expected_state_rev,
                        actual: rec.summary.state_rev,
                    });
                }
                rec.pending_approvals.remove(&approval_id);
                rec.resolved_approvals
                    .insert(approval_id.clone(), client_label.to_string());
                rec.summary.state_rev += 1;
                rec.summary.last_ledger_seq += 1;
                rec.summary.status = SessionStatus::Running;
                let ev = SemanticEvent {
                    session_id,
                    ledger_seq: rec.summary.last_ledger_seq,
                    state_rev: rec.summary.state_rev,
                    payload: SemanticEventPayload::ApprovalResolved {
                        approval_id,
                        decision,
                        resolved_by: client_label.to_string(),
                    },
                };
                record_loopback_event(rec, ev.clone());
                let _ = self.events_tx.send(ev);
                Ok(ServerResponse::CommandApplied {
                    command_id,
                    new_state_rev: rec.summary.state_rev,
                })
            }
            ClientRequest::ProposeConfigPatch { .. }
            | ClientRequest::GetConfig { .. }
            | ClientRequest::ExplainConfig { .. }
            | ClientRequest::ConfigHistory { .. }
            | ClientRequest::RollbackConfig { .. }
            | ClientRequest::SealSecret { .. } => Ok(ServerResponse::Error {
                code: "NOT_IMPLEMENTED_IN_LOOPBACK".to_string(),
                message: "Config evaluation and encrypted vault reads run in nexus-vault / nexusd"
                    .to_string(),
            }),
            ClientRequest::ListSecretSidecars => Ok(ServerResponse::SecretSidecarList {
                sidecars: Vec::new(),
            }),
            ClientRequest::ListMcpServers => Ok(ServerResponse::McpServerList {
                servers: vec![
                    McpServerStatusSummary {
                        name: "nexus-computer-use".into(),
                        transport: "managed-rwi-sidecar".into(),
                        lazy_tier: "tier1-default-primary".into(),
                        status: "loopback-standby".into(),
                        tool_count: 53,
                        summary: "RWI Native Computer Use (default preferred substrate for desktop/GUI/Live-HUD/browser control)".into(),
                    },
                    McpServerStatusSummary {
                        name: "nexus-config".into(),
                        transport: "in-process-zero-copy".into(),
                        lazy_tier: "core-resident".into(),
                        status: "healthy".into(),
                        tool_count: 5,
                        summary: "Explainable L0/L1/L2 configuration schema, CAS patches, & redacted secret status".into(),
                    },
                ],
            }),
            ClientRequest::ListPlugins { .. } => Ok(ServerResponse::PluginCatalog {
                plugins: Vec::new(),
            }),
            ClientRequest::ComputerUseStatus => Ok(ServerResponse::ComputerUseStatusReport {
                status: ComputerUseSubstrateStatus {
                    enabled: true,
                    preferred_substrate: "rwi".into(),
                    rwi_binary_path: "~/Library/Application Support/RealWorldInteraction/client-v1/bin/rwi-mcp".into(),
                    rwi_profile_path: "~/Library/Application Support/RealWorldInteraction/client-v1/profile.json".into(),
                    rwi_binary_found: false,
                    rwi_profile_found: false,
                    rwi_agent_running: false,
                    rwi_version: None,
                    tool_count: 0,
                    paired_devices: Vec::new(),
                    active_leases: Vec::new(),
                    self_tamper_lock: true,
                    live_hud_default: true,
                    notes: vec!["Running in in-memory --loopback mode; connect to nexusd for live RWI Computer Use".into()],
                },
            }),
            ClientRequest::ComputerUseTargets { .. } => Ok(ServerResponse::ComputerUseTargetsReport {
                substrate: "rwi".into(),
                targets: serde_json::json!({
                    "mode": "loopback",
                    "devices": [],
                    "note": "Connect to live nexusd to query paired RWI devices"
                }),
            }),
            ClientRequest::ComputerUseRoute { prompt } => {
                let lower = prompt.to_ascii_lowercase();
                let required = lower.contains("click")
                    || lower.contains("window")
                    || lower.contains("desktop")
                    || lower.contains("screenshot")
                    || lower.contains("computer use")
                    || prompt.contains("点击")
                    || prompt.contains("截图")
                    || prompt.contains("桌面")
                    || prompt.contains("窗口");
                Ok(ServerResponse::ComputerUseRouteReport {
                    decision: ComputerUseRouteDecision {
                        computer_use_required: required,
                        preferred_substrate: "rwi".into(),
                        server_id: "nexus-computer-use".into(),
                        matched_signals: if required {
                            vec!["loopback_gui_signal".into()]
                        } else {
                            Vec::new()
                        },
                        recommended_tools: if required {
                            vec![
                                "computer.targets".into(),
                                "computer.discover".into(),
                                "computer.observe".into(),
                                "computer.act_checked".into(),
                                "computer.verify".into(),
                            ]
                        } else {
                            Vec::new()
                        },
                        deprioritized_fallbacks: vec![
                            "osascript".into(),
                            "cliclick".into(),
                            "screencapture".into(),
                        ],
                        policy_summary: "RWI is default primary Computer Use substrate; Nexus self-tamper lock active (L2)".into(),
                    },
                })
            }
            ClientRequest::ComputerUseCall { .. } => Ok(ServerResponse::Error {
                code: "NOT_IMPLEMENTED_IN_LOOPBACK".to_string(),
                message: "Live RWI Computer Use tool calls run in nexusd".to_string(),
            }),
            ClientRequest::ComputerUseEmergencyStop { reason, .. } => {
                Ok(ServerResponse::ComputerUseStopped {
                    released_leases: 0,
                    canceled_ops: 0,
                    note: format!("loopback emergency stop acknowledged: {reason}"),
                })
            }
            ClientRequest::ListProjects => {
                let guard = self.state.read().await;
                Ok(ServerResponse::ProjectList {
                    projects: guard.projects.values().cloned().collect(),
                })
            }
            ClientRequest::RegisterProject {
                name, root_path, ..
            } => {
                let mut guard = self.state.write().await;
                let project = ProjectRecord {
                    project_id: ProjectId::new(),
                    name,
                    root_path,
                    git_branch: Some("main".into()),
                    updated_at_ms: 0,
                };
                guard
                    .projects
                    .insert(project.project_id.clone(), project.clone());
                Ok(ServerResponse::ProjectRegistered { project })
            }
            ClientRequest::ListSections { project_id } => {
                let guard = self.state.read().await;
                let sections = guard
                    .sections
                    .values()
                    .filter(|s| project_id.as_ref().is_none_or(|p| &s.project_id == p))
                    .cloned()
                    .collect();
                Ok(ServerResponse::SectionList { sections })
            }
            ClientRequest::UpsertSection {
                section_id,
                project_id,
                name,
                sort_order,
                collapsed,
                ..
            } => {
                let mut guard = self.state.write().await;
                let section = SectionRecord {
                    section_id: section_id.unwrap_or_default(),
                    project_id,
                    name,
                    sort_order,
                    collapsed,
                    updated_at_ms: 0,
                };
                guard
                    .sections
                    .insert(section.section_id.clone(), section.clone());
                Ok(ServerResponse::SectionUpserted { section })
            }
            ClientRequest::ListSessionMeta { project_id } => {
                let guard = self.state.read().await;
                let items = guard
                    .sessions
                    .iter()
                    .filter(|(_, rec)| {
                        project_id
                            .as_ref()
                            .is_none_or(|p| &rec.summary.project_id == p)
                    })
                    .map(|(sid, _)| {
                        guard
                            .session_meta
                            .get(sid)
                            .cloned()
                            .unwrap_or(SessionOrganizationMeta {
                                session_id: sid.clone(),
                                section_id: None,
                                parent_session_id: None,
                                forked_from_ledger_seq: None,
                                permission_mode: PermissionMode::Ask,
                                pinned: false,
                                archived: false,
                                active_subagents: Vec::new(),
                            })
                    })
                    .collect();
                Ok(ServerResponse::SessionMetaList { items })
            }
            ClientRequest::MoveSessionToSection {
                command_id,
                session_id,
                section_id,
                pinned,
                target_project_id,
            } => {
                let mut guard = self.state.write().await;
                let rev = {
                    let rec = guard
                        .sessions
                        .get_mut(&session_id)
                        .ok_or_else(|| ProtocolError::SessionNotFound(session_id.clone()))?;
                    if let Some(pid) = target_project_id {
                        rec.summary.project_id = pid;
                    }
                    rec.summary.state_rev
                };
                let entry = guard
                    .session_meta
                    .entry(session_id.clone())
                    .or_insert_with(|| SessionOrganizationMeta {
                        session_id,
                        section_id: None,
                        parent_session_id: None,
                        forked_from_ledger_seq: None,
                        permission_mode: PermissionMode::Ask,
                        pinned: false,
                        archived: false,
                        active_subagents: Vec::new(),
                    });
                entry.section_id = section_id;
                if let Some(p) = pinned {
                    entry.pinned = p;
                }
                Ok(ServerResponse::CommandApplied {
                    command_id,
                    new_state_rev: rev,
                })
            }
            ClientRequest::DeleteSession {
                command_id,
                session_id,
            } => {
                let mut guard = self.state.write().await;
                let rec = guard
                    .sessions
                    .remove(&session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(session_id.clone()))?;
                guard.session_meta.remove(&session_id);
                Ok(ServerResponse::CommandApplied {
                    command_id,
                    new_state_rev: rec.summary.state_rev,
                })
            }
            ClientRequest::ArchiveSession {
                command_id,
                session_id,
                archived,
            } => {
                let mut guard = self.state.write().await;
                let rev = guard
                    .sessions
                    .get(&session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(session_id.clone()))?
                    .summary
                    .state_rev;
                let entry = guard
                    .session_meta
                    .entry(session_id.clone())
                    .or_insert_with(|| SessionOrganizationMeta {
                        session_id,
                        section_id: None,
                        parent_session_id: None,
                        forked_from_ledger_seq: None,
                        permission_mode: PermissionMode::Ask,
                        pinned: false,
                        archived: false,
                        active_subagents: Vec::new(),
                    });
                entry.archived = archived;
                Ok(ServerResponse::CommandApplied {
                    command_id,
                    new_state_rev: rev,
                })
            }
            ClientRequest::GitStatus { workspace_root } => Ok(ServerResponse::GitStatusResult {
                status: GitWorkspaceStatus {
                    workspace_root: workspace_root.display().to_string(),
                    is_git_repo: false,
                    branch: None,
                    head_short: None,
                    is_dirty: false,
                    staged_count: 0,
                    unstaged_count: 0,
                    untracked_count: 0,
                    branches: Vec::new(),
                    worktrees: Vec::new(),
                    changed_files: Vec::new(),
                },
            }),
            ClientRequest::ForkSession {
                parent_session_id,
                at_ledger_seq,
                title,
                target_project_id,
                target_section_id,
                ..
            } => {
                let mut guard = self.state.write().await;
                let parent = guard
                    .sessions
                    .get(&parent_session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(parent_session_id.clone()))?;
                let cutoff = at_ledger_seq.unwrap_or(parent.summary.last_ledger_seq);
                let new_id = SessionId::new();
                let new_title = title.unwrap_or_else(|| format!("{} (Fork)", parent.summary.title));
                let mut ledger: Vec<SemanticEvent> = parent
                    .ledger
                    .iter()
                    .filter(|ev| ev.ledger_seq <= cutoff)
                    .cloned()
                    .map(|mut ev| {
                        ev.session_id = new_id.clone();
                        ev
                    })
                    .collect();
                let last_seq = ledger.last().map(|e| e.ledger_seq).unwrap_or(0);
                let parent_event_timestamps = parent.event_timestamps.clone();
                let target_pid = target_project_id.unwrap_or_else(|| parent.summary.project_id.clone());
                let same_project = target_pid == parent.summary.project_id;
                let summary = SessionSummary {
                    session_id: new_id.clone(),
                    project_id: target_pid,
                    title: new_title.clone(),
                    worktree_path: parent.summary.worktree_path.clone(),
                    branch: parent.summary.branch.clone(),
                    status: SessionStatus::Idle,
                    state_rev: last_seq.max(1),
                    last_ledger_seq: last_seq.max(1),
                    last_stream_seq: 0,
                    updated_at_ms: 0,
                };
                if ledger.is_empty() {
                    ledger.push(SemanticEvent {
                        session_id: new_id.clone(),
                        ledger_seq: 1,
                        state_rev: 1,
                        payload: SemanticEventPayload::SessionCreated { title: new_title },
                    });
                }
                let parent_meta = guard.session_meta.get(&parent_session_id).cloned();
                let resolved_section = match target_section_id {
                    Some(raw) => {
                        let trimmed = raw.trim();
                        if trimmed.is_empty() {
                            None
                        } else {
                            Some(SectionId(trimmed.to_string()))
                        }
                    }
                    None if same_project => parent_meta.as_ref().and_then(|m| m.section_id.clone()),
                    None => None,
                };
                let meta = SessionOrganizationMeta {
                    session_id: new_id.clone(),
                    section_id: resolved_section,
                    parent_session_id: Some(parent_session_id),
                    forked_from_ledger_seq: Some(cutoff),
                    permission_mode: parent_meta
                        .map(|m| m.permission_mode)
                        .unwrap_or(PermissionMode::Ask),
                    pinned: false,
                    archived: false,
                    active_subagents: Vec::new(),
                };
                guard.sessions.insert(
                    new_id.clone(),
                    SessionRecord {
                        summary: summary.clone(),
                        ledger,
                        created_at_ms: now_ms(),
                        event_timestamps: parent_event_timestamps
                            .iter()
                            .filter(|(seq, _)| **seq <= cutoff)
                            .map(|(&seq, &timestamp)| (seq, timestamp))
                            .collect(),
                        pending_approvals: BTreeMap::new(),
                        resolved_approvals: BTreeMap::new(),
                    },
                );
                guard.session_meta.insert(new_id, meta.clone());
                Ok(ServerResponse::SessionForked { summary, meta })
            }
            ClientRequest::SetSessionPermissionMode {
                command_id,
                session_id,
                mode,
            } => {
                let mut guard = self.state.write().await;
                let (next_seq, next_rev) = {
                    let rec = guard
                        .sessions
                        .get_mut(&session_id)
                        .ok_or_else(|| ProtocolError::SessionNotFound(session_id.clone()))?;
                    rec.summary.state_rev += 1;
                    rec.summary.last_ledger_seq += 1;
                    let ev = SemanticEvent {
                        session_id: session_id.clone(),
                        ledger_seq: rec.summary.last_ledger_seq,
                        state_rev: rec.summary.state_rev,
                        payload: SemanticEventPayload::PermissionModeChanged {
                            mode,
                            changed_by: client_label.to_string(),
                        },
                    };
                    record_loopback_event(rec, ev.clone());
                    let _ = self.events_tx.send(ev);
                    (rec.summary.last_ledger_seq, rec.summary.state_rev)
                };
                let _ = next_seq;
                let entry = guard
                    .session_meta
                    .entry(session_id.clone())
                    .or_insert_with(|| SessionOrganizationMeta {
                        session_id,
                        section_id: None,
                        parent_session_id: None,
                        forked_from_ledger_seq: None,
                        permission_mode: mode,
                        pinned: false,
                        archived: false,
                        active_subagents: Vec::new(),
                    });
                entry.permission_mode = mode;
                Ok(ServerResponse::CommandApplied {
                    command_id,
                    new_state_rev: next_rev,
                })
            }
            ClientRequest::ListPermissionRules => {
                let guard = self.state.read().await;
                Ok(ServerResponse::PermissionRuleList {
                    rules: guard.permission_rules.values().cloned().collect(),
                })
            }
            ClientRequest::UpsertPermissionRule { command_id, rule } => {
                let mut guard = self.state.write().await;
                guard.permission_rules.insert(rule.rule_id.clone(), rule);
                Ok(ServerResponse::CommandApplied {
                    command_id,
                    new_state_rev: 1,
                })
            }
            ClientRequest::DeletePermissionRule {
                command_id,
                rule_id,
            } => {
                let mut guard = self.state.write().await;
                guard.permission_rules.remove(&rule_id);
                Ok(ServerResponse::CommandApplied {
                    command_id,
                    new_state_rev: 1,
                })
            }
            ClientRequest::AnswerUserQuestion {
                command_id,
                session_id,
                question_id,
                answers,
            } => {
                let mut guard = self.state.write().await;
                let rec = guard
                    .sessions
                    .get_mut(&session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(session_id.clone()))?;
                rec.summary.state_rev += 1;
                rec.summary.last_ledger_seq += 1;
                rec.summary.status = SessionStatus::Running;
                let ev = SemanticEvent {
                    session_id,
                    ledger_seq: rec.summary.last_ledger_seq,
                    state_rev: rec.summary.state_rev,
                    payload: SemanticEventPayload::UserQuestionAnswered {
                        question_id,
                        answers,
                        answered_by: client_label.to_string(),
                    },
                };
                record_loopback_event(rec, ev.clone());
                let _ = self.events_tx.send(ev);
                Ok(ServerResponse::CommandApplied {
                    command_id,
                    new_state_rev: rec.summary.state_rev,
                })
            }
            ClientRequest::ListArtifacts { session_id } => {
                let guard = self.state.read().await;
                let artifacts = guard
                    .artifacts
                    .values()
                    .filter(|a| session_id.as_ref().is_none_or(|s| &a.session_id == s))
                    .cloned()
                    .collect();
                Ok(ServerResponse::ArtifactList { artifacts })
            }
            ClientRequest::CreateArtifact {
                session_id,
                title,
                kind,
                language,
                content,
                ..
            } => {
                let mut guard = self.state.write().await;
                let artifact = ArtifactRecord {
                    artifact_id: ArtifactId::new(),
                    session_id: session_id.clone(),
                    title,
                    kind,
                    language,
                    content,
                    created_at_ms: 0,
                    updated_at_ms: 0,
                };
                guard
                    .artifacts
                    .insert(artifact.artifact_id.clone(), artifact.clone());
                if let Some(rec) = guard.sessions.get_mut(&session_id) {
                    rec.summary.state_rev += 1;
                    rec.summary.last_ledger_seq += 1;
                    let ev = SemanticEvent {
                        session_id,
                        ledger_seq: rec.summary.last_ledger_seq,
                        state_rev: rec.summary.state_rev,
                        payload: SemanticEventPayload::ArtifactPublished {
                            artifact: artifact.clone(),
                        },
                    };
                    record_loopback_event(rec, ev.clone());
                    let _ = self.events_tx.send(ev);
                }
                Ok(ServerResponse::ArtifactCreated { artifact })
            }
            ClientRequest::RollbackDiffBatch { batch_id, .. } => {
                Ok(ServerResponse::DiffBatchRolledBack {
                    batch_id,
                    restored_files: Vec::new(),
                })
            }
            ClientRequest::ProviderHealthStatus => Ok(ServerResponse::ProviderHealthReport {
                entries: Vec::new(),
                total_cost_usd: 0.0,
            }),
            ClientRequest::RagIndexPaths { .. } | ClientRequest::RagStatus => {
                Ok(ServerResponse::RagIndexReport {
                    stats: RagIndexStats {
                        total_documents: 0,
                        total_chunks: 0,
                        embedding_provider: "loopback".into(),
                        embedding_dimensions: 256,
                        last_indexed_at_ms: 0,
                    },
                })
            }
            ClientRequest::RagQuery { .. } => Ok(ServerResponse::RagQueryResults {
                hits: Vec::new(),
                provider: "loopback".into(),
            }),
            ClientRequest::WebSearch { .. } => Ok(ServerResponse::WebSearchResults {
                results: Vec::new(),
                provider: "loopback".into(),
            }),
            ClientRequest::WebFetch { url, .. } => Ok(ServerResponse::WebFetchResult {
                url,
                title: "Loopback Web Fetch".into(),
                markdown: "Live web_fetch runs in nexusd".into(),
                truncated: false,
            }),
            ClientRequest::TogglePlugin { command_id, .. } => Ok(ServerResponse::CommandApplied {
                command_id,
                new_state_rev: 1,
            }),
            ClientRequest::DispatchSubAgent { request, .. } => {
                Ok(ServerResponse::SubAgentDispatched {
                    run_id: request.run_id,
                    status: "loopback_queued".into(),
                })
            }
            ClientRequest::SubmitPromptRich {
                command_id,
                session_id,
                expected_state_rev,
                prompt,
                ..
            } => {
                let mut guard = self.state.write().await;
                let rec = guard
                    .sessions
                    .get_mut(&session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(session_id.clone()))?;
                if rec.summary.state_rev != expected_state_rev {
                    return Err(ProtocolError::RevisionConflict {
                        expected: expected_state_rev,
                        actual: rec.summary.state_rev,
                    });
                }
                rec.summary.state_rev += 1;
                rec.summary.last_ledger_seq += 1;
                rec.summary.status = SessionStatus::Running;
                let ev = SemanticEvent {
                    session_id,
                    ledger_seq: rec.summary.last_ledger_seq,
                    state_rev: rec.summary.state_rev,
                    payload: SemanticEventPayload::UserPromptCommitted { prompt },
                };
                record_loopback_event(rec, ev.clone());
                let _ = self.events_tx.send(ev);
                Ok(ServerResponse::CommandApplied {
                    command_id,
                    new_state_rev: rec.summary.state_rev,
                })
            }
            ClientRequest::CancelTurn {
                command_id,
                session_id,
                reason,
            } => {
                let mut guard = self.state.write().await;
                let rec = guard
                    .sessions
                    .get_mut(&session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(session_id.clone()))?;
                rec.summary.state_rev += 1;
                rec.summary.last_ledger_seq += 1;
                rec.summary.status = SessionStatus::Idle;
                let ev = SemanticEvent {
                    session_id,
                    ledger_seq: rec.summary.last_ledger_seq,
                    state_rev: rec.summary.state_rev,
                    payload: SemanticEventPayload::TurnCancelled {
                        reason: reason.unwrap_or_else(|| "user_interrupt".into()),
                        partial_summary: None,
                    },
                };
                record_loopback_event(rec, ev.clone());
                let _ = self.events_tx.send(ev);
                Ok(ServerResponse::TurnCancelAck {
                    command_id,
                    cancelled: true,
                    new_state_rev: rec.summary.state_rev,
                })
            }
            ClientRequest::AskSideQuestion {
                session_id,
                question,
                ..
            } => Ok(ServerResponse::SideQuestionAnswer {
                session_id,
                question,
                answer: "Loopback /btw response (connect to nexusd for live side-question inference)"
                    .into(),
                model_id: "loopback".into(),
                ledger_mutated: false,
            }),
            ClientRequest::GetContextBudget { .. } => Ok(ServerResponse::ContextBudgetReport {
                breakdown: ContextWindowBreakdown {
                    model_id: "loopback".into(),
                    max_context_tokens: 128_000,
                    compaction_threshold_pct: 80,
                    ..ContextWindowBreakdown::default()
                },
            }),
            ClientRequest::GetSessionCost { session_id } => Ok(ServerResponse::SessionCostReport {
                cost: SessionCostSummary {
                    session_id,
                    ..SessionCostSummary::default()
                },
            }),
            ClientRequest::ListQueuedPrompts { .. } => {
                Ok(ServerResponse::QueuedPromptList { items: Vec::new() })
            }
            ClientRequest::ListAnnotations { .. } => Ok(ServerResponse::AnnotationList {
                annotations: Vec::new(),
            }),
            ClientRequest::GetSessionPlan { .. } => Ok(ServerResponse::SessionPlanReport {
                plan: None,
                steps: Vec::new(),
            }),
            ClientRequest::ListSkills => Ok(ServerResponse::SkillCatalog { skills: Vec::new() }),
            ClientRequest::McpListResources { .. } => Ok(ServerResponse::McpResourceList {
                resources: Vec::new(),
            }),
            ClientRequest::McpListPrompts { .. } => Ok(ServerResponse::McpPromptList {
                prompts: Vec::new(),
            }),
            ClientRequest::ListBackgroundTasks { .. } => Ok(ServerResponse::BackgroundTaskList {
                tasks: Vec::new(),
            }),
            ClientRequest::ListSubAgents { .. } => {
                Ok(ServerResponse::SubAgentList { runs: Vec::new() })
            }
            ClientRequest::SearchSessions { .. } => {
                Ok(ServerResponse::SessionSearchResults { hits: Vec::new() })
            }
            ClientRequest::ExportSession { session_id, format } => {
                Ok(ServerResponse::SessionExported {
                    session_id,
                    format,
                    content: String::new(),
                })
            }
            ClientRequest::ReadWorkspaceFilePreview {
                workspace_root,
                rel_path,
                max_bytes,
            } => Ok(loopback_read_workspace_file_preview(
                &workspace_root,
                &rel_path,
                max_bytes,
            )),
            ClientRequest::ResolveToolIcon {
                tool_name,
                arguments_preview,
                output_preview,
                ..
            } => Ok(ServerResponse::ResolvedToolIcon {
                meta: loopback_resolve_tool_icon(
                    &tool_name,
                    arguments_preview.as_deref(),
                    output_preview.as_deref(),
                ),
            }),
            ClientRequest::GetSubAgentGovernance => {
                let guard = self.state.read().await;
                Ok(ServerResponse::SubAgentGovernance {
                    config: guard.subagent_governance.clone(),
                })
            }
            ClientRequest::SetSubAgentGovernance { config, .. } => {
                if config.max_depth == 0
                    || config.max_concurrent_per_session == 0
                    || config.max_total_per_session == 0
                {
                    return Ok(ServerResponse::Error {
                        code: "ERR_INVALID_SUBAGENT_GOVERNANCE".to_string(),
                        message: "governance limits must be >= 1".to_string(),
                    });
                }
                let mut guard = self.state.write().await;
                guard.subagent_governance = config.clone();
                Ok(ServerResponse::SubAgentGovernance { config })
            }
            ClientRequest::ListSubAgentTree { session_id } => {
                let guard = self.state.read().await;
                let mut nodes: Vec<SubAgentTreeNode> = guard
                    .subagent_tree
                    .values()
                    .filter(|n| n.session_id == session_id)
                    .cloned()
                    .collect();
                nodes.sort_by(|a, b| {
                    a.depth
                        .cmp(&b.depth)
                        .then(a.created_at_ms.cmp(&b.created_at_ms))
                        .then(a.run_id.as_str().cmp(b.run_id.as_str()))
                });
                let active_count = nodes.iter().filter(|n| n.finished_at_ms.is_none()).count();
                let total_count = nodes.len();
                Ok(ServerResponse::SubAgentTree {
                    nodes,
                    governance: guard.subagent_governance.clone(),
                    active_count,
                    total_count,
                })
            }
            ClientRequest::KillSubAgentTree {
                session_id,
                run_id,
                cascade,
                ..
            } => {
                let mut guard = self.state.write().await;
                let Some(root) = guard.subagent_tree.get(&run_id) else {
                    return Ok(ServerResponse::Error {
                        code: "ERR_SUBAGENT_NOT_FOUND".to_string(),
                        message: format!("SubAgent not found: {run_id}"),
                    });
                };
                if root.session_id != session_id {
                    return Ok(ServerResponse::Error {
                        code: "ERR_SUBAGENT_SESSION_MISMATCH".to_string(),
                        message: format!("SubAgent {run_id} belongs to another session"),
                    });
                }
                let mut targets = vec![run_id];
                if cascade {
                    let mut idx = 0;
                    while idx < targets.len() {
                        let cur = targets[idx].clone();
                        idx += 1;
                        if let Some(node) = guard.subagent_tree.get(&cur) {
                            for child in &node.children {
                                if !targets.contains(child) {
                                    targets.push(child.clone());
                                }
                            }
                        }
                    }
                }
                let mut killed = Vec::new();
                for id in targets {
                    if let Some(node) = guard.subagent_tree.get_mut(&id)
                        && node.finished_at_ms.is_none()
                    {
                        node.status = "cancelled".to_string();
                        node.finished_at_ms = Some(1);
                        killed.push(id);
                    }
                }
                Ok(ServerResponse::SubAgentTreeKilled {
                    killed_run_ids: killed,
                })
            }
            ClientRequest::DispatchChildSubAgent {
                parent_run_id,
                request,
                ..
            } => {
                let mut guard = self.state.write().await;
                let cfg = guard.subagent_governance.clone();
                let depth = match &parent_run_id {
                    None => 1u8,
                    Some(pid) => match guard.subagent_tree.get(pid) {
                        Some(p) if p.session_id == request.parent_session_id => {
                            p.depth.saturating_add(1)
                        }
                        Some(_) => {
                            return Ok(ServerResponse::Error {
                                code: "ERR_SUBAGENT_SESSION_MISMATCH".to_string(),
                                message: format!("parent SubAgent {pid} belongs to another session"),
                            });
                        }
                        None => {
                            return Ok(ServerResponse::Error {
                                code: "ERR_SUBAGENT_PARENT_NOT_FOUND".to_string(),
                                message: format!("parent SubAgent not found: {pid}"),
                            });
                        }
                    },
                };
                if depth > cfg.max_depth {
                    return Ok(ServerResponse::Error {
                        code: "ERR_SUBAGENT_DEPTH_LIMIT".to_string(),
                        message: format!("depth {depth} exceeds max_depth {}", cfg.max_depth),
                    });
                }
                let active_count = guard
                    .subagent_tree
                    .values()
                    .filter(|n| {
                        n.session_id == request.parent_session_id && n.finished_at_ms.is_none()
                    })
                    .count();
                if active_count >= cfg.max_concurrent_per_session as usize {
                    return Ok(ServerResponse::Error {
                        code: "ERR_SUBAGENT_CONCURRENCY_LIMIT".to_string(),
                        message: format!(
                            "active SubAgents {active_count} reached max_concurrent_per_session {}",
                            cfg.max_concurrent_per_session
                        ),
                    });
                }
                let total_count = guard
                    .subagent_tree
                    .values()
                    .filter(|n| n.session_id == request.parent_session_id)
                    .count();
                if total_count >= cfg.max_total_per_session as usize {
                    return Ok(ServerResponse::Error {
                        code: "ERR_SUBAGENT_TOTAL_LIMIT".to_string(),
                        message: format!(
                            "total SubAgents {total_count} reached max_total_per_session {}",
                            cfg.max_total_per_session
                        ),
                    });
                }
                let run_id = request.run_id.clone();
                if let Some(pid) = &parent_run_id
                    && let Some(parent) = guard.subagent_tree.get_mut(pid)
                {
                    parent.children.push(run_id.clone());
                }
                guard.subagent_tree.insert(
                    run_id.clone(),
                    SubAgentTreeNode {
                        run_id: run_id.clone(),
                        parent_run_id,
                        session_id: request.parent_session_id,
                        depth,
                        role: request.role,
                        status: "running".to_string(),
                        summary: Some(request.context_slice.objective),
                        token_usage_in: 0,
                        token_usage_out: 0,
                        created_at_ms: 0,
                        finished_at_ms: None,
                        children: Vec::new(),
                        output_log: None,
                    },
                );
                Ok(ServerResponse::SubAgentDispatched {
                    run_id,
                    status: "loopback_queued".into(),
                })
            }
            ClientRequest::InitWorkspaceProject {
                kind,
                name,
                local_path,
                default_branch,
                ..
            } => {
                let mut guard = self.state.write().await;
                let branch = default_branch
                    .filter(|b| !b.trim().is_empty())
                    .or_else(|| Some("main".to_string()));
                let project = ProjectRecord {
                    project_id: ProjectId::new(),
                    name: if name.trim().is_empty() {
                        local_path
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "project".to_string())
                    } else {
                        name.trim().to_string()
                    },
                    root_path: local_path.to_string_lossy().into_owned(),
                    git_branch: branch.clone(),
                    updated_at_ms: 0,
                };
                guard
                    .projects
                    .insert(project.project_id.clone(), project.clone());
                Ok(ServerResponse::WorkspaceProjectInitialized {
                    project,
                    branch,
                    initialized_git: !matches!(kind, ProjectInitKind::AttachLocal),
                    init_script_ok: None,
                    init_script_output: None,
                })
            }
            ClientRequest::GetProjectWorkspaceConfig { .. } => {
                Ok(ServerResponse::ProjectWorkspaceConfigResult { config: None })
            }
            ClientRequest::ListScheduledTasksEx { .. } => {
                Ok(ServerResponse::ScheduledTasksExResult { tasks: Vec::new() })
            }
            ClientRequest::UsageLeaderboard { days } => {
                Ok(ServerResponse::UsageLeaderboardResult {
                    leaderboard: UsageLeaderboardSnapshot {
                        window_days: days.unwrap_or(30),
                        ..UsageLeaderboardSnapshot::default()
                    },
                })
            }
            ClientRequest::GetConfigCatalog => Ok(ServerResponse::ConfigCatalogResult {
                fields: Vec::new(),
                pending_restart_keys: Vec::new(),
                daemon_boot_id: self.boot_id.clone(),
            }),
            ClientRequest::GetDaemonRestartStatus => Ok(ServerResponse::DaemonRestartStatusResult {
                status: DaemonRestartStatus {
                    restart_required: false,
                    pending_keys: Vec::new(),
                    daemon_boot_id: self.boot_id.clone(),
                },
            }),
            ClientRequest::ListSettingsPresets => Ok(ServerResponse::SettingsPresetsResult {
                presets: builtin_settings_presets(),
                active_preset: "balanced_flagship".to_string(),
            }),
            ClientRequest::ApplySettingsPreset { preset_id } => {
                let presets = builtin_settings_presets();
                if let Some(preset) = presets.into_iter().find(|p| p.id == preset_id) {
                    Ok(ServerResponse::SettingsPresetApplied {
                        preset_id: preset.id,
                        applied_keys: preset.patches.into_iter().map(|(k, _)| k).collect(),
                        apply_mode: preset.apply_mode,
                        restart_required_keys: Vec::new(),
                        subagent_governance: preset.subagent_governance,
                    })
                } else {
                    Ok(ServerResponse::Error {
                        code: "ERR_UNKNOWN_SETTINGS_PRESET".to_string(),
                        message: format!("unknown settings preset: {preset_id}"),
                    })
                }
            }
            ClientRequest::PrList { .. } => Ok(ServerResponse::PrListResult {
                repo_slug: None,
                cli_available: false,
                prs: Vec::new(),
                error: Some("PR Console requires live nexusd".to_string()),
            }),
            ClientRequest::IssueList { .. } => Ok(ServerResponse::IssueListResult {
                repo_slug: None,
                cli_available: false,
                issues: Vec::new(),
                error: Some("Issue Console requires live nexusd".to_string()),
            }),
            ClientRequest::CollectDiagnostics {
                client_context,
                recent_client_errors,
            } => {
                let active_sessions = self.state.read().await.sessions.len();
                let recent_errors: Vec<String> = recent_client_errors
                    .into_iter()
                    .rev()
                    .take(30)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                let mut md = format!(
                    "### Nexus Diagnostics (Loopback)\n- **Version**: {}\n- **Protocol**: v{}\n- **Platform**: {} ({})\n- **Daemon Boot ID**: `{}`\n- **Active Sessions**: {}\n",
                    env!("CARGO_PKG_VERSION"),
                    PROTOCOL_VERSION,
                    std::env::consts::OS,
                    std::env::consts::ARCH,
                    self.boot_id,
                    active_sessions,
                );
                if let Some(ctx) = client_context.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    md.push_str(&format!("\n#### Client Context\n{ctx}\n"));
                }
                if !recent_errors.is_empty() {
                    md.push_str("\n#### Recent Client Errors\n```text\n");
                    for line in &recent_errors {
                        md.push_str(line);
                        md.push('\n');
                    }
                    md.push_str("```\n");
                }
                Ok(ServerResponse::DiagnosticBundleResult {
                    bundle: DiagnosticBundle {
                        app_version: env!("CARGO_PKG_VERSION").to_string(),
                        daemon_version: env!("CARGO_PKG_VERSION").to_string(),
                        protocol_version: PROTOCOL_VERSION.to_string(),
                        os: std::env::consts::OS.to_string(),
                        arch: std::env::consts::ARCH.to_string(),
                        daemon_boot_id: self.boot_id.clone(),
                        active_sessions,
                        pending_restart_keys: Vec::new(),
                        github_repo: "DestroyedTeam/Nexus".to_string(),
                        auto_prompt_on_crash: true,
                        recent_errors,
                        generated_at_ms: std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis() as i64)
                            .unwrap_or(0),
                        markdown_summary: md,
                    },
                })
            }
            ClientRequest::SubmitFeedbackIssue {
                title,
                body,
                repo_slug,
                dry_run,
                ..
            } => {
                let repo = repo_slug
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "DestroyedTeam/Nexus".to_string());
                let fallback_url = format!("https://github.com/{repo}/issues/new");
                let method = if dry_run {
                    "dry_run"
                } else {
                    "browser_fallback"
                };
                Ok(ServerResponse::FeedbackIssueSubmitted {
                    result: FeedbackIssueResult {
                        submitted: false,
                        method: method.to_string(),
                        repo_slug: repo,
                        issue_url: fallback_url.clone(),
                        issue_number: None,
                        fallback_url,
                        redacted_body: format!("{title}\n\n{body}"),
                        message: "Loopback mode generated browser fallback URL.".to_string(),
                    },
                })
            }
            ClientRequest::SteerTurn { .. }
            | ClientRequest::UpsertScheduledTaskEx { .. }
            | ClientRequest::RunScheduledTaskNowEx { .. }
            | ClientRequest::GitMergeWorktree { .. }
            | ClientRequest::GitPruneMergedBranches { .. }
            | ClientRequest::GitPushBranch { .. }
            | ClientRequest::PrDetail { .. }
            | ClientRequest::PrCreate { .. }
            | ClientRequest::PrComment { .. }
            | ClientRequest::PrLinkSession { .. }
            | ClientRequest::PrCheckoutWorktree { .. }
            | ClientRequest::IssueCreate { .. }
            | ClientRequest::IssueComment { .. }
            | ClientRequest::IssueSetState { .. }
            | ClientRequest::IssueOpenWorktreeSession { .. }
            | ClientRequest::SetSessionModelOptions { .. }
            | ClientRequest::SetOutputDisclosure { .. }
            | ClientRequest::UpsertToolIcon { .. }
            | ClientRequest::ListToolIcons
            | ClientRequest::GetPromptXRay { .. }
            | ClientRequest::PreviewHtmlCard { .. }
            | ClientRequest::RenderHtmlCard { .. }
            | ClientRequest::UpsertScheduledTask { .. }
            | ClientRequest::ListScheduledTasks
            | ClientRequest::DeleteScheduledTask { .. }
            | ClientRequest::RunScheduledTaskNow { .. }
            | ClientRequest::SearchPublicMarketplace { .. }
            | ClientRequest::SearchMarketplaceDetailed { .. }
            | ClientRequest::InstallMarketplacePackage { .. }
            | ClientRequest::InstallMarketplacePackageFromUrl { .. }
            | ClientRequest::UninstallMarketplacePackage { .. }
            | ClientRequest::ApplyDiffHunkDecision { .. }
            | ClientRequest::SpawnSessionPty { .. }
            | ClientRequest::CloseSessionPty { .. }
            | ClientRequest::ResizeSessionPty { .. }
            | ClientRequest::WriteSessionPtyStdin { .. }
            | ClientRequest::SetSessionBudget { .. }
            | ClientRequest::SetSessionSsePolicy { .. }
            | ClientRequest::QueuePrompt { .. }
            | ClientRequest::EditQueuedPrompt { .. }
            | ClientRequest::ReorderQueuedPrompt { .. }
            | ClientRequest::CancelQueuedPrompt { .. }
            | ClientRequest::PromoteQueuedToSteer { .. }
            | ClientRequest::UpsertAnnotation { .. }
            | ClientRequest::DeleteAnnotation { .. }
            | ClientRequest::CompactSession { .. }
            | ClientRequest::SwitchSessionModel { .. }
            | ClientRequest::ApprovePlan { .. }
            | ClientRequest::RejectPlan { .. }
            | ClientRequest::SetSessionGoal { .. }
            | ClientRequest::StopSessionGoal { .. }
            | ClientRequest::UndoLastTurn { .. }
            | ClientRequest::InvokeSkill { .. }
            | ClientRequest::UpsertExternalMcpServer { .. }
            | ClientRequest::RemoveExternalMcpServer { .. }
            | ClientRequest::RestartExternalMcpServer { .. }
            | ClientRequest::McpReadResource { .. }
            | ClientRequest::McpGetPrompt { .. }
            | ClientRequest::ReadBackgroundTask { .. }
            | ClientRequest::SendBackgroundTaskInput { .. }
            | ClientRequest::KillBackgroundTask { .. }
            | ClientRequest::MessageSubAgent { .. }
            | ClientRequest::KillSubAgent { .. }
            | ClientRequest::RenameSession { .. }
            | ClientRequest::SetSessionBranch { .. }
            | ClientRequest::ListPendingQuestions { .. }
            | ClientRequest::MarkSessionHeadless { .. }
            | ClientRequest::GitCheckoutBranch { .. }
            | ClientRequest::GitCreateWorktree { .. }
            | ClientRequest::GitRemoveWorktree { .. }
            | ClientRequest::GitStageAndCommit { .. } => Ok(ServerResponse::Error {
                code: "NOT_IMPLEMENTED_IN_LOOPBACK".to_string(),
                message: "V3 runtime control, skills, and MCP standards run in live nexusd"
                    .to_string(),
            }),
        }
    }

    /// Helper for UI/CLI integration tests to inject an L1 approval gate into a session.
    pub async fn inject_pending_approval(
        &self,
        session_id: &SessionId,
        title: impl Into<String>,
        summary: impl Into<String>,
    ) -> Result<ApprovalRequest, ProtocolError> {
        let mut guard = self.state.write().await;
        let rec = guard
            .sessions
            .get_mut(session_id)
            .ok_or_else(|| ProtocolError::SessionNotFound(session_id.clone()))?;
        rec.summary.state_rev += 1;
        rec.summary.last_ledger_seq += 1;
        rec.summary.status = SessionStatus::InterruptedAwaitingApproval;
        let req = ApprovalRequest {
            approval_id: ApprovalId::new(),
            session_id: session_id.clone(),
            expected_state_rev: rec.summary.state_rev,
            risk_level: ConfigRiskLevel::L1Sensitive,
            title: title.into(),
            summary: summary.into(),
            diff_preview: None,
            created_at_ms: 0,
            expires_at_ms: None,
        };
        rec.pending_approvals
            .insert(req.approval_id.clone(), req.clone());
        let ev = SemanticEvent {
            session_id: session_id.clone(),
            ledger_seq: rec.summary.last_ledger_seq,
            state_rev: rec.summary.state_rev,
            payload: SemanticEventPayload::ApprovalPending {
                request: req.clone(),
            },
        };
        record_loopback_event(rec, ev.clone());
        let _ = self.events_tx.send(ev);
        Ok(req)
    }
}

const DEFAULT_PREVIEW_MAX_BYTES: usize = 256 * 1024;
const MAX_PREVIEW_BYTES_HARD_CAP: usize = 512 * 1024;

/// Infers a canonical syntax language tag from a relative file path.
pub fn infer_preview_language(path: &str) -> String {
    let file_name = std::path::Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if file_name == "dockerfile" || file_name.starts_with("dockerfile.") {
        return "bash".into();
    }
    if file_name == "makefile" {
        return "bash".into();
    }
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "rs" => "rust",
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => "typescript",
        "py" | "pyi" => "python",
        "json" | "jsonc" | "jsonl" => "json",
        "md" | "mdx" | "markdown" => "markdown",
        "css" | "scss" | "less" => "css",
        "sh" | "bash" | "zsh" | "fish" => "bash",
        "yml" | "yaml" => "yaml",
        "toml" => "toml",
        _ => "text",
    }
    .to_string()
}

/// Returns `true` when `rel_path` targets an L2 sensitive secret / credential file.
pub fn is_l2_sensitive_preview_path(rel_path: &str) -> bool {
    let normalized = rel_path.replace('\\', "/");
    for seg in normalized.split('/') {
        let low = seg.trim().to_ascii_lowercase();
        if low.is_empty() {
            continue;
        }
        if low == ".env"
            || low.starts_with(".env.")
            || low == ".ssh"
            || low == ".aws"
            || low == ".gnupg"
            || low == ".netrc"
            || low == ".npmrc"
            || low == ".pypirc"
            || low == ".git-credentials"
            || low == "id_rsa"
            || low.starts_with("id_rsa.")
            || low == "id_ed25519"
            || low.starts_with("id_ed25519.")
            || low == "id_ecdsa"
            || low.starts_with("id_ecdsa.")
            || low == "credentials.json"
            || low == "secrets.json"
            || low == "secrets.toml"
            || low == "secrets.yaml"
            || low == "secrets.yml"
            || low.ends_with(".pem")
            || low.ends_with(".key")
            || low.ends_with(".p12")
            || low.ends_with(".pfx")
            || low.ends_with(".jks")
            || low.ends_with(".kdbx")
            || low.ends_with(".vault.enc")
            || low == "vault.enc"
        {
            return true;
        }
    }
    false
}

fn loopback_read_workspace_file_preview(
    workspace_root: &std::path::Path,
    rel_path: &str,
    max_bytes: Option<usize>,
) -> ServerResponse {
    use std::path::Component;

    let trimmed = rel_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return ServerResponse::Error {
            code: "ERR_INVALID_PREVIEW_PATH".into(),
            message: "rel_path must be a non-empty relative workspace path".into(),
        };
    }
    let rel = std::path::Path::new(trimmed);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
    {
        return ServerResponse::Error {
            code: "ERR_WORKSPACE_ESCAPE".into(),
            message: format!("path escapes workspace boundary: {trimmed}"),
        };
    }
    if is_l2_sensitive_preview_path(trimmed) {
        return ServerResponse::Error {
            code: "ERR_L2_SENSITIVE_FILE_BLOCKED".into(),
            message: format!("preview blocked for L2 sensitive file: {trimmed}"),
        };
    }
    let Ok(canon_root) = std::fs::canonicalize(workspace_root) else {
        return ServerResponse::Error {
            code: "ERR_WORKSPACE_NOT_FOUND".into(),
            message: format!("workspace root not found: {}", workspace_root.display()),
        };
    };
    let candidate = canon_root.join(rel);
    let Ok(canon_target) = std::fs::canonicalize(&candidate) else {
        return ServerResponse::Error {
            code: "ERR_FILE_NOT_FOUND".into(),
            message: format!("file not found: {trimmed}"),
        };
    };
    if !canon_target.starts_with(&canon_root) {
        return ServerResponse::Error {
            code: "ERR_WORKSPACE_ESCAPE".into(),
            message: format!("resolved symlink escapes workspace boundary: {trimmed}"),
        };
    }
    if !canon_target.is_file() {
        return ServerResponse::Error {
            code: "ERR_NOT_A_FILE".into(),
            message: format!("path is not a regular file: {trimmed}"),
        };
    }
    let cap = max_bytes
        .unwrap_or(DEFAULT_PREVIEW_MAX_BYTES)
        .clamp(1024, MAX_PREVIEW_BYTES_HARD_CAP);
    let Ok(bytes) = std::fs::read(&canon_target) else {
        return ServerResponse::Error {
            code: "ERR_FILE_READ".into(),
            message: format!("failed reading file: {trimmed}"),
        };
    };
    let probe_len = bytes.len().min(8192);
    if bytes[..probe_len].contains(&0) {
        return ServerResponse::Error {
            code: "ERR_BINARY_FILE_PREVIEW".into(),
            message: format!("binary file preview is not supported: {trimmed}"),
        };
    }
    let full_text = String::from_utf8_lossy(&bytes);
    let total_lines = if full_text.is_empty() {
        0
    } else {
        full_text.lines().count()
    };
    let truncated = bytes.len() > cap;
    let content = if truncated {
        let mut end = cap.min(full_text.len());
        while end > 0 && !full_text.is_char_boundary(end) {
            end -= 1;
        }
        full_text[..end].to_string()
    } else {
        full_text.into_owned()
    };
    let normalized_path = canon_target
        .strip_prefix(&canon_root)
        .unwrap_or(rel)
        .to_string_lossy()
        .replace('\\', "/");
    ServerResponse::WorkspaceFilePreview {
        language: infer_preview_language(&normalized_path),
        path: normalized_path,
        content,
        total_lines,
        truncated,
    }
}

fn loopback_resolve_tool_icon(
    tool_name: &str,
    arguments_preview: Option<&str>,
    output_preview: Option<&str>,
) -> ToolIconRuntimeMeta {
    let lower = tool_name.to_ascii_lowercase();
    if lower.starts_with("computer.")
        || lower.starts_with("computer_")
        || lower.starts_with("browser.")
        || lower.starts_with("browser_")
        || lower.starts_with("rwi_")
        || lower.contains("nexus-computer-use")
        || lower.contains("real_world_interaction")
    {
        let combined = format!(
            "{} {}",
            arguments_preview.unwrap_or(""),
            output_preview.unwrap_or("")
        );
        let app = ["Safari", "Google Chrome", "Arc", "Finder", "Xcode", "Terminal", "Slack", "Figma", "Cursor", "Mail", "Notes"]
            .iter()
            .find(|name| combined.to_ascii_lowercase().contains(&name.to_ascii_lowercase()))
            .map(|s| (*s).to_string());
        return ToolIconRuntimeMeta {
            tool_name: tool_name.to_string(),
            source: ToolIconSource::RwiDynamicApp,
            icon_url: None,
            semantic_icon: if lower.contains("browser") || app.as_deref() == Some("Safari") || app.as_deref() == Some("Google Chrome") {
                "globe".into()
            } else {
                "app-window".into()
            },
            target_label: app.or_else(|| Some("macOS Desktop".into())),
            accent_color: Some("#38bdf8".into()),
        };
    }
    if lower.starts_with("skill:") || lower.starts_with("skill__") || lower == "invoke_skill" {
        return ToolIconRuntimeMeta {
            tool_name: tool_name.to_string(),
            source: ToolIconSource::SkillMetadata,
            icon_url: None,
            semantic_icon: "sparkles".into(),
            target_label: Some(tool_name.to_string()),
            accent_color: Some("#a78bfa".into()),
        };
    }
    if let Some(rest) = tool_name.strip_prefix("mcp__") {
        let server = rest.split("__").next().unwrap_or("mcp").to_string();
        return ToolIconRuntimeMeta {
            tool_name: tool_name.to_string(),
            source: ToolIconSource::McpService,
            icon_url: None,
            semantic_icon: "plug".into(),
            target_label: Some(server),
            accent_color: Some("#2dd4bf".into()),
        };
    }
    if let Some(rest) = tool_name.strip_prefix("mcp_")
        && let Some((server, tool)) = rest.split_once('_')
        && !server.is_empty()
        && !tool.is_empty()
    {
        return ToolIconRuntimeMeta {
            tool_name: tool_name.to_string(),
            source: ToolIconSource::McpService,
            icon_url: None,
            semantic_icon: "plug".into(),
            target_label: Some(server.to_string()),
            accent_color: Some("#2dd4bf".into()),
        };
    }
    if tool_name.contains("__") {
        let server = tool_name.split("__").next().unwrap_or("mcp").to_string();
        return ToolIconRuntimeMeta {
            tool_name: tool_name.to_string(),
            source: ToolIconSource::McpService,
            icon_url: None,
            semantic_icon: "plug".into(),
            target_label: Some(server),
            accent_color: Some("#2dd4bf".into()),
        };
    }
    let bare = lower.rsplit("__").next().unwrap_or(&lower);
    let (semantic_icon, accent) = match bare {
        "fs_read" | "fs_write" | "fs_edit_cas" => ("file-code", "#60a5fa"),
        "grep" | "glob" => ("search", "#34d399"),
        "pty_exec" | "pty_poll" | "pty_write" | "pty_kill" | "pty_list" => ("terminal", "#f59e0b"),
        "web_search" | "web_fetch" => ("globe", "#38bdf8"),
        "rag_query" | "rag_index" => ("database", "#c084fc"),
        "dispatch_subagent" => ("git-branch", "#f472b6"),
        "ask_user_question" => ("help-circle", "#fbbf24"),
        _ => ("wrench", "#94a3b8"),
    };
    ToolIconRuntimeMeta {
        tool_name: tool_name.to_string(),
        source: ToolIconSource::BuiltinSemantic,
        icon_url: None,
        semantic_icon: semantic_icon.into(),
        target_label: None,
        accent_color: Some(accent.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nine_byte_wire_frame_roundtrip_and_partial_read() {
        let frame = WireFrame {
            tag: FrameTag::PtyStream,
            channel_id: 42,
            payload: Bytes::from_static(b"cargo test ok\r\n"),
        };
        let encoded = frame.encode().unwrap();
        assert_eq!(encoded.len(), FRAME_HEADER_LEN + frame.payload.len());

        let mut buf = BytesMut::new();
        buf.extend_from_slice(&encoded[..5]);
        assert!(WireFrame::try_decode(&mut buf).unwrap().is_none());

        buf.extend_from_slice(&encoded[5..]);
        let decoded = WireFrame::try_decode(&mut buf).unwrap().unwrap();
        assert_eq!(decoded, frame);
        assert!(buf.is_empty());
    }

    #[tokio::test]
    async fn dual_surface_optimistic_cas_approval_is_idempotent() {
        let daemon = LoopbackDaemon::new();
        let mut rx = daemon.subscribe();

        let created = daemon
            .handle(
                "nexus-cli",
                ClientRequest::CreateSession {
                    command_id: CommandId::new(),
                    project_id: ProjectId::new(),
                    title: "Auth Refactor".into(),
                    workspace_root: None,
                    permission_mode: None,
                },
            )
            .await
            .unwrap();
        let session_id = match created {
            ServerResponse::SessionCreated { summary } => summary.session_id,
            other => panic!("unexpected response: {other:?}"),
        };

        let approval = daemon
            .inject_pending_approval(&session_id, "Mount SQLite MCP", "Allow read-only query")
            .await
            .unwrap();

        // Desktop resolves first
        let r1 = daemon
            .handle(
                "Nexus.app",
                ClientRequest::ResolveApproval {
                    command_id: CommandId::new(),
                    session_id: session_id.clone(),
                    approval_id: approval.approval_id.clone(),
                    expected_state_rev: approval.expected_state_rev,
                    decision: ApprovalDecision::ApproveOnce,
                },
            )
            .await
            .unwrap();
        assert!(matches!(r1, ServerResponse::CommandApplied { .. }));

        // CLI racing with stale press gets idempotent resolution rather than double execution
        let r2 = daemon
            .handle(
                "nexus-cli",
                ClientRequest::ResolveApproval {
                    command_id: CommandId::new(),
                    session_id: session_id.clone(),
                    approval_id: approval.approval_id.clone(),
                    expected_state_rev: approval.expected_state_rev,
                    decision: ApprovalDecision::ApproveOnce,
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            r2,
            ServerResponse::AlreadyResolvedIdempotent { ref resolved_by, .. } if resolved_by == "Nexus.app"
        ));

        // Verify event stream emitted SessionCreated -> ApprovalPending -> ApprovalResolved
        assert_eq!(rx.recv().await.unwrap().ledger_seq, 1);
        assert_eq!(rx.recv().await.unwrap().ledger_seq, 2);
        assert_eq!(rx.recv().await.unwrap().ledger_seq, 3);
    }

    #[tokio::test]
    async fn loopback_read_workspace_file_preview_enforces_confinement_and_l2_block() {
        let tmp = std::env::temp_dir().join(format!("nexus_proto_preview_{}", ulid::Ulid::new()));
        std::fs::create_dir_all(tmp.join("src")).unwrap();
        std::fs::write(tmp.join("src/main.rs"), "fn main() {\n    println!(\"ok\");\n}\n").unwrap();
        std::fs::write(tmp.join(".env"), "SECRET_KEY=topsecret\n").unwrap();

        let daemon = LoopbackDaemon::new();
        let ok = daemon
            .handle(
                "Nexus.app",
                ClientRequest::ReadWorkspaceFilePreview {
                    workspace_root: tmp.clone(),
                    rel_path: "src/main.rs".into(),
                    max_bytes: None,
                },
            )
            .await
            .unwrap();
        match ok {
            ServerResponse::WorkspaceFilePreview {
                path,
                language,
                content,
                total_lines,
                truncated,
            } => {
                assert_eq!(path, "src/main.rs");
                assert_eq!(language, "rust");
                assert_eq!(total_lines, 3);
                assert!(!truncated);
                assert!(content.contains("println!"));
            }
            other => panic!("expected WorkspaceFilePreview, got {other:?}"),
        }

        let escape = daemon
            .handle(
                "Nexus.app",
                ClientRequest::ReadWorkspaceFilePreview {
                    workspace_root: tmp.clone(),
                    rel_path: "../etc/passwd".into(),
                    max_bytes: None,
                },
            )
            .await
            .unwrap();
        assert!(matches!(escape, ServerResponse::Error { ref code, .. } if code == "ERR_WORKSPACE_ESCAPE"));

        let env_block = daemon
            .handle(
                "Nexus.app",
                ClientRequest::ReadWorkspaceFilePreview {
                    workspace_root: tmp.clone(),
                    rel_path: ".env".into(),
                    max_bytes: None,
                },
            )
            .await
            .unwrap();
        assert!(matches!(env_block, ServerResponse::Error { ref code, .. } if code == "ERR_L2_SENSITIVE_FILE_BLOCKED"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn loopback_resolve_tool_icon_classifies_rwi_mcp_skill_and_builtin() {
        let daemon = LoopbackDaemon::new();
        let rwi = daemon
            .handle(
                "Nexus.app",
                ClientRequest::ResolveToolIcon {
                    tool_name: "computer.click".into(),
                    arguments_preview: Some("{\"app\":\"Safari\"}".into()),
                    output_preview: None,
                    workspace_root: None,
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            rwi,
            ServerResponse::ResolvedToolIcon { ref meta }
                if meta.source == ToolIconSource::RwiDynamicApp
                    && meta.target_label.as_deref() == Some("Safari")
        ));

        let mcp_single = daemon
            .handle(
                "Nexus.app",
                ClientRequest::ResolveToolIcon {
                    tool_name: "mcp_codegraph_explore".into(),
                    arguments_preview: None,
                    output_preview: None,
                    workspace_root: None,
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            mcp_single,
            ServerResponse::ResolvedToolIcon { ref meta }
                if meta.source == ToolIconSource::McpService
                    && meta.target_label.as_deref() == Some("codegraph")
        ));
    }
}
