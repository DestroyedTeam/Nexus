/**
 * Mirror of `crates/nexus-types` & `crates/nexus-protocol` (V1 + V2 frozen contracts):
 * 9-byte binary multiplexed framing `[payload_len: u32 BE (4B)][frame_tag: u8 (1B)][channel_id: u32 BE (4B)]`
 */

export const FRAME_HEADER_LEN = 9;
export const MAX_FRAME_PAYLOAD_LEN = 16 * 1024 * 1024;

export enum FrameTag {
  ControlRpc = 0x01,
  SemanticEvent = 0x02,
  TokenDelta = 0x03,
  PtyStream = 0x04,
}

export interface DecodedWireFrame {
  tag: FrameTag;
  channelId: number;
  payload: Uint8Array;
}

export type SessionStatus =
  | "idle"
  | "running"
  | "interrupted_awaiting_approval"
  | "paused"
  | "completed"
  | "failed";

export type ConfigRiskLevel = "l0_safe" | "l1_sensitive" | "l2_forbidden";

export type ConfigApplyMode = "hot_reload" | "restart_required";

export type ApprovalDecision = "approve_once" | "approve_for_session" | "deny";

export type ModelRole =
  | "session_primary"
  | "subagent_explore"
  | "subagent_implement"
  | "subagent_review"
  | "background_utility";

export type PermissionMode = "plan" | "ask" | "auto_edit" | "full_access";

export type PermissionDecision = "allow" | "ask" | "deny";

export type ToolCallStatus = "pending" | "running" | "succeeded" | "failed" | "denied";

export type GraphNodeStatus =
  | "pending"
  | "running"
  | "interrupted"
  | "completed"
  | "failed"
  | "skipped";

export type ArtifactKind = "markdown" | "html" | "mermaid" | "code" | "image" | "diff";

export interface SessionSummary {
  session_id: string;
  project_id: string;
  title: string;
  worktree_path: string | null;
  branch: string | null;
  status: SessionStatus;
  state_rev: number;
  last_ledger_seq: number;
  last_stream_seq: number;
  updated_at_ms: number;
  archived?: boolean;
}

export interface ProjectRecord {
  project_id: string;
  name: string;
  root_path: string;
  git_branch: string | null;
  updated_at_ms: number;
}

export interface SectionRecord {
  section_id: string;
  project_id: string;
  name: string;
  sort_order: number;
  collapsed: boolean;
  updated_at_ms: number;
}

export interface SessionOrganizationMeta {
  session_id: string;
  section_id: string | null;
  parent_session_id: string | null;
  forked_from_ledger_seq: number | null;
  permission_mode: PermissionMode;
  pinned: boolean;
  archived?: boolean;
  active_subagents: string[];
}

export interface GitBranchInfo {
  name: string;
  is_current: boolean;
  upstream?: string | null;
  ahead: number;
  behind: number;
}

export interface GitWorktreeEntry {
  path: string;
  branch?: string | null;
  head: string;
  is_main: boolean;
  is_detached: boolean;
}

export interface GitChangedFile {
  path: string;
  status: string;
  staged: boolean;
}

export interface GitWorkspaceStatus {
  workspace_root: string;
  is_git_repo: boolean;
  branch?: string | null;
  head_short?: string | null;
  is_dirty: boolean;
  staged_count: number;
  unstaged_count: number;
  untracked_count: number;
  branches: GitBranchInfo[];
  worktrees: GitWorktreeEntry[];
  changed_files: GitChangedFile[];
}

export interface ToolPermissionRule {
  rule_id: string;
  tool_pattern: string;
  argument_pattern: string | null;
  decision: PermissionDecision;
  scope: string;
  note: string;
  created_at_ms: number;
}

export interface UserQuestionOption {
  label: string;
  description: string;
}

export interface UserQuestionItem {
  id: string;
  header: string;
  question: string;
  options: UserQuestionOption[];
  multi_select: boolean;
}

export interface UserQuestionRequest {
  question_id: string;
  session_id: string;
  title: string;
  questions: UserQuestionItem[];
  created_at_ms: number;
}

export interface UserQuestionAnswer {
  question_item_id: string;
  selected_labels: string[];
  freeform_text: string | null;
}

export interface ToolCallTrace {
  call_id: string;
  tool_name: string;
  summary: string;
  arguments_preview: string | null;
  output_preview: string | null;
  status: ToolCallStatus;
  duration_ms: number | null;
  superstep?: number | null;
  ledgerSeq?: number;
  turnIndex?: number;
}

export interface ModelOptionSchema {
  model_id: string;
  provider: string;
  context_window: number;
  max_output_tokens: number;
  reasoning_efforts: string[];
  service_tiers: string[];
  verbosities: string[];
  supports_thinking_budget: boolean;
  supports_vision: boolean;
  supports_pdf: boolean;
  supports_prompt_caching: boolean;
  display_name?: string | null;
  owned_by?: string | null;
  modalities?: string[] | null;
  supports_reasoning?: boolean | null;
  supports_tool_call?: boolean | null;
  pricing_prompt?: string | null;
  pricing_completion?: string | null;
  pricing_cache_read?: string | null;
  catalog_source?: "live" | "fallback" | string | null;
}

export interface ModelRuntimeOptions {
  reasoning_effort?: string | null;
  service_tier?: string | null;
  verbosity?: string | null;
  thinking_budget_tokens?: number | null;
  temperature?: number | null;
}

export interface ToolIconSpec {
  kind: "lucide" | "emoji" | "asset_path";
  value: string;
  accent_color?: string | null;
}

export type ToolIconSource =
  | "rwi_dynamic_app"
  | "mcp_service"
  | "skill_metadata"
  | "builtin_semantic";

export interface ToolIconRuntimeMeta {
  tool_name: string;
  source: ToolIconSource;
  icon_url?: string | null;
  semantic_icon: string;
  target_label?: string | null;
  accent_color?: string | null;
}

export interface WorkspaceFilePreviewData {
  path: string;
  language: string;
  content: string;
  total_lines: number;
  truncated: boolean;
}

export interface HtmlCardSpec {
  title: string;
  html: string;
  height_px: number;
  sandbox_policy: string;
}

export interface ScheduledTaskRecord {
  task_id: string;
  title: string;
  trigger: { kind: "interval"; every_ms: number } | { kind: "cron"; expr: string } | { kind: "once"; run_at_ms: number } | { kind: "file_event"; glob: string };
  enabled: boolean;
}

export interface PromptXRayReport {
  segments: { layer: string; text: string; token_count: number; truncated: boolean }[];
  truncation_warnings: string[];
}

export interface ApplyDiffHunkDecision {
  session_id: string;
  batch_id: string;
  file_path: string;
  hunk_index: number;
  decision: "accept" | "reject";
  persist_to_disk: boolean;
}

export interface SupplyChainAuditReport {
  passed: boolean;
  risk_score: number;
  findings: string[];
  unicode_tag_injection_stripped: boolean;
  sha256: string;
}

export interface ProtocolStagedFileDiff {
  path: string;
  before_sha256: string | null;
  after_sha256: string | null;
  unified_diff: string;
  added_lines: number;
  removed_lines: number;
}

export interface StagedDiffBatchSummary {
  batch_id: string;
  session_id: string;
  label: string;
  files: ProtocolStagedFileDiff[];
  rollback_available: boolean;
  created_at_ms: number;
  ledger_seq?: number;
  turn_index?: number;
  turn_id?: string;
  status?: "pending" | "applied" | "rolled_back" | string;
}

export interface ArtifactRecord {
  artifact_id: string;
  session_id: string;
  title: string;
  kind: ArtifactKind;
  language: string | null;
  content: string;
  created_at_ms: number;
  updated_at_ms: number;
}

export interface ProviderHealthEntry {
  provider_id: string;
  model_id: string;
  role: ModelRole;
  healthy: boolean;
  in_cooldown: boolean;
  cooldown_remaining_ms: number;
  consecutive_failures: number;
  total_requests: number;
  total_input_tokens: number;
  total_output_tokens: number;
  last_error: string | null;
}

export interface RagHitSummary {
  chunk_id: string;
  source_path: string;
  heading: string | null;
  snippet: string;
  score: number;
  bm25_rank: number | null;
  vector_rank: number | null;
  rerank_score: number | null;
}

export interface RagIndexStats {
  total_documents: number;
  total_chunks: number;
  embedding_provider: string;
  embedding_dimensions: number;
  last_indexed_at_ms: number;
}

export interface WebSearchResultItem {
  title: string;
  url: string;
  snippet: string;
  source: string;
}

export interface FileSpanRef {
  path: string;
  start_line: number | null;
  end_line: number | null;
}

export interface ContextSlice {
  objective: string;
  explicit_facts: string[];
  file_refs: FileSpanRef[];
  memory_snippets: string[];
  max_input_tokens: number;
}

export interface SubAgentRequest {
  run_id: string;
  parent_session_id: string;
  role: ModelRole;
  context_slice: ContextSlice;
  allowed_tools: string[];
  write_paths: string[];
  token_budget: number;
  timeout_ms: number;
  output_schema: unknown | null;
}

export interface ApprovalRequest {
  approval_id: string;
  session_id: string;
  expected_state_rev: number;
  risk_level: ConfigRiskLevel;
  title: string;
  summary: string;
  diff_preview: string | null;
  created_at_ms: number;
  expires_at_ms: number | null;
}

// ============================================================================
// V3 Flagship Parity Types
// ============================================================================

export interface PromptAttachment {
  kind: "image" | "file" | string;
  name: string;
  mime_type: string;
  data_base64?: string | null;
  file_path?: string | null;
}

export interface QueuedPromptRecord {
  queue_id: string;
  session_id: string;
  prompt: string;
  attachments: PromptAttachment[];
  position: number;
  created_at_ms: number;
}

export interface SessionAnnotation {
  annotation_id: string;
  session_id: string;
  text: string;
  weight: number;
  pinned: boolean;
  scope: "session" | "project" | string;
  created_at_ms: number;
  updated_at_ms: number;
}

export interface ContextWindowBreakdown {
  model_id: string;
  max_context_tokens: number;
  system_prompt_tokens: number;
  pinned_and_annotations_tokens: number;
  skills_and_memory_tokens: number;
  tools_and_mcp_tokens: number;
  conversation_history_tokens: number;
  tool_outputs_tokens: number;
  reserved_output_headroom: number;
  total_used_tokens: number;
  utilization_pct: number;
  compaction_threshold_pct: number;
  compaction_epoch: number;
  compacted_through_ledger_seq: number;
  instruction_sources: string[];
}

export interface SessionCostSummary {
  session_id: string;
  total_input_tokens: number;
  total_output_tokens: number;
  total_cache_read_tokens: number;
  total_cache_creation_tokens: number;
  estimated_cost_usd: number;
  by_model_tokens: Record<string, number>;
}

export type TodoStepStatus = "pending" | "in_progress" | "completed" | "skipped" | "failed";

export interface TodoStepItem {
  id: string;
  title: string;
  status: TodoStepStatus;
  detail?: string | null;
}

export type PlanStatus =
  | "draft"
  | "awaiting_approval"
  | "approved"
  | "rejected"
  | "executing"
  | "completed";

export interface PlanDraftRecord {
  plan_id: string;
  session_id: string;
  title: string;
  markdown: string;
  steps: TodoStepItem[];
  target_execution_mode: PermissionMode;
  status: PlanStatus;
  created_at_ms: number;
  updated_at_ms: number;
}

export interface GoalSpec {
  goal_id: string;
  session_id: string;
  objective: string;
  verification_command?: string | null;
  max_iterations: number;
  current_iteration: number;
  active: boolean;
  achieved: boolean;
  last_evidence?: string | null;
}

export type RewindScope = "code_and_conversation" | "code_only" | "conversation_only";

export interface SkillSummary {
  id: string;
  name: string;
  description: string;
  source_format: string;
  source_path: string;
  allowed_tools: string[];
  enabled: boolean;
}

export type ExternalMcpTransport =
  | {
      type: "stdio";
      command: string;
      args: string[];
      env: Record<string, string>;
    }
  | {
      type: "streamable_http";
      url: string;
      headers: Record<string, string>;
    };

export interface ExternalMcpServerConfig {
  server_id: string;
  transport: ExternalMcpTransport;
  enabled: boolean;
  auto_start: boolean;
  description: string;
}

export interface McpResourceDescriptor {
  server_id: string;
  uri: string;
  name: string;
  description?: string | null;
  mime_type?: string | null;
}

export interface McpPromptDescriptor {
  server_id: string;
  name: string;
  description?: string | null;
  arguments: string[];
}

export interface BackgroundTaskSummary {
  task_id: string;
  session_id?: string | null;
  command: string;
  running: boolean;
  exit_code?: number | null;
  started_at_ms: number;
  output_tail: string;
}

export interface SubAgentRunSummary {
  run_id: string;
  parent_session_id: string;
  role: ModelRole;
  objective: string;
  status: string;
  write_paths: string[];
  started_at_ms: number;
  finished_at_ms?: number | null;
  summary?: string | null;
}

export interface SubAgentGovernanceConfig {
  max_depth: number;
  max_concurrent_per_session: number;
  max_total_per_session: number;
}

export interface SubAgentTreeNode {
  run_id: string;
  parent_run_id: string | null;
  session_id: string;
  depth: number;
  role: ModelRole;
  status: string;
  summary: string | null;
  token_usage_in: number;
  token_usage_out: number;
  created_at_ms: number;
  finished_at_ms: number | null;
  children: string[];
  output_log?: string | null;
}

export type ProjectInitKind = "clone_git" | "attach_local" | "init_blank";

export interface ProjectWorkspaceConfig {
  project_id: string;
  worktree_by_default: boolean;
  init_script?: string | null;
  updated_at_ms: number;
}

export interface ScheduledTaskEnriched {
  record: ScheduledTaskRecord;
  prompt: string;
  project_id?: string | null;
  session_id?: string | null;
  next_run_at_ms?: number | null;
  last_run_at_ms?: number | null;
  last_run_status: string;
  last_error?: string | null;
  last_session_id?: string | null;
  run_count: number;
}

export interface PullRequestSummary {
  number: number;
  title: string;
  state: string;
  url: string;
  author: string;
  head_branch: string;
  base_branch: string;
  is_draft: boolean;
  review_decision?: string | null;
  checks_summary?: string | null;
  updated_at: string;
  linked_session_id?: string | null;
}

export interface PullRequestCheckItem {
  name: string;
  status: string;
  conclusion?: string | null;
  details_url?: string | null;
}

export interface PullRequestReviewComment {
  author: string;
  body: string;
  created_at: string;
  state?: string | null;
}

export interface PullRequestDetail {
  summary: PullRequestSummary;
  body: string;
  additions: number;
  deletions: number;
  changed_files: number;
  mergeable?: string | null;
  checks: PullRequestCheckItem[];
  comments: PullRequestReviewComment[];
  diff_preview?: string | null;
}

export interface PrCheckoutWorktreeInfo {
  pr_number: number;
  branch: string;
  worktree_path: string;
  session_id?: string | null;
  pr_url?: string | null;
  pr_title?: string | null;
}

export interface GitHubIssueComment {
  author: string;
  body: string;
  created_at: string;
}

export interface GitHubIssueSummary {
  number: number;
  title: string;
  state: string;
  url: string;
  author: string;
  body: string;
  labels: string[];
  assignees: string[];
  comments_count: number;
  updated_at: string;
  linked_session_id?: string | null;
}

export interface IssueWorktreeSessionInfo {
  issue_number: number;
  branch: string;
  worktree_path: string;
  session_id: string;
  project_id: string;
  title: string;
}

export interface ProjectUsageRow {
  project_id: string;
  project_name: string;
  workspace_path: string;
  session_count: number;
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cache_creation_tokens: number;
  cache_hit_pct: number;
  estimated_cost_usd: number;
  estimated_cache_savings_usd: number;
  top_model?: string | null;
  by_model_tokens: Record<string, number>;
}

export interface ProtocolUsageDailyPoint {
  date: string;
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  total_tokens: number;
  estimated_cost_usd: number;
}

export interface UsageLeaderboardSnapshot {
  window_days: number;
  total_sessions: number;
  total_input_tokens: number;
  total_output_tokens: number;
  total_cache_read_tokens: number;
  total_cache_creation_tokens: number;
  cache_hit_pct: number;
  estimated_cost_usd: number;
  estimated_cache_savings_usd: number;
  projects: ProjectUsageRow[];
  daily_trend: ProtocolUsageDailyPoint[];
}

export interface DiagnosticBundle {
  app_version: string;
  daemon_version: string;
  protocol_version: string;
  os: string;
  arch: string;
  daemon_boot_id: string;
  active_sessions: number;
  pending_restart_keys: string[];
  github_repo: string;
  auto_prompt_on_crash: boolean;
  recent_errors: string[];
  generated_at_ms: number;
  markdown_summary: string;
}

export interface FeedbackIssueResult {
  submitted: boolean;
  method: string;
  repo_slug: string;
  issue_url: string;
  issue_number?: number | null;
  fallback_url: string;
  redacted_body: string;
  message: string;
}

export interface SessionSearchHit {
  session_id: string;
  title: string;
  ledger_seq: number;
  snippet: string;
  score: number;
}

export interface TurnUsageSummary {
  input_tokens: number;
  output_tokens: number;
  cached_tokens?: number;
  cache_read_tokens?: number;
  cache_write_tokens?: number;
  cache_creation_tokens?: number;
  estimated_cost_usd: number;
  model_id?: string | null;
  ttft_ms?: number | null;
  llm_duration_ms?: number | null;
  tool_duration_ms?: number | null;
  tool_calls_count?: number;
  supersteps?: number;
}

export type StuckClass =
  | "repeated_tool_call"
  | "alternating_loop"
  | "idle_monologue"
  | "persistent_error"
  | "no_progress";

export type ObserverAction =
  | "continue"
  | "inject_steer"
  | "escalate_oracle"
  | "pause_for_human"
  | "abort_turn";

export interface ObserverInterventionEvent {
  stuck_class: StuckClass | (string & {});
  action: ObserverAction | (string & {});
  detail: string;
}

export interface MarketplaceSearchItem {
  package_id: string;
  name: string;
  description: string;
  version?: string | null;
  source?: string | null;
  url?: string | null;
}

export interface ConnectionStateEvent {
  status: "connected" | "reconnecting" | "disconnected";
  transportMode: "live_uds" | "loopback_wire" | "offline";
  socketPath: string;
  daemonBootId: string;
  daemonVersion?: string;
  error?: string | null;
  attempt: number;
}

export type SemanticEventPayload =
  | { event: "session_created"; title: string }
  | { event: "user_prompt_committed"; prompt: string }
  | { event: "approval_pending"; request: ApprovalRequest }
  | {
      event: "approval_resolved";
      approval_id: string;
      decision: ApprovalDecision;
      resolved_by: string;
    }
  | { event: "turn_completed"; summary: string; usage?: TurnUsageSummary | null }
  | { event: "turn_failed"; code: string; message: string; partial_summary?: string | null }
  | {
      event: "reasoning_segment";
      superstep: number;
      segment_id: string;
      text: string;
      duration_ms?: number | null;
    }
  | {
      event: "assistant_segment";
      superstep: number;
      segment_id: string;
      text: string;
      is_final?: boolean;
    }
  | { event: "html_card_rendered"; title: string; html: string }
  | { event: "observer_intervention"; intervention: ObserverInterventionEvent }
  | { event: "stream_stalled"; idle_ms: number }
  | { event: "tool_call_observed"; trace: ToolCallTrace }
  | { event: "user_question_pending"; request: UserQuestionRequest }
  | {
      event: "user_question_answered";
      question_id: string;
      answers: UserQuestionAnswer[];
      answered_by: string;
    }
  | {
      event: "graph_node_transition";
      node: string;
      status: GraphNodeStatus;
      attempt: number;
      detail: string | null;
    }
  | {
      event: "sub_agent_spawned";
      run_id: string;
      role: ModelRole;
      objective: string;
    }
  | {
      event: "sub_agent_completed";
      run_id: string;
      succeeded: boolean;
      summary: string;
      duration_ms: number;
    }
  | { event: "staged_diff_batch"; batch: StagedDiffBatchSummary }
  | { event: "artifact_published"; artifact: ArtifactRecord }
  | {
      event: "permission_mode_changed";
      mode: PermissionMode;
      changed_by: string;
    }
  | {
      event: "turn_cancelled";
      reason: string;
      partial_summary: string | null;
    }
  | {
      event: "turn_steered";
      guidance: string;
      weight: number;
      steered_by: string;
    }
  | {
      event: "queue_updated";
      queued: QueuedPromptRecord[];
    }
  | {
      event: "annotation_updated";
      annotations: SessionAnnotation[];
    }
  | {
      event: "context_budget_updated";
      breakdown: ContextWindowBreakdown;
    }
  | {
      event: "session_compacted";
      epoch: number;
      compacted_through_ledger_seq: number;
      summary_preview: string;
      tokens_before: number;
      tokens_after: number;
    }
  | {
      event: "session_model_switched";
      previous_model: string | null;
      new_model: string;
      reasoning_effort: string | null;
      auto_compacted: boolean;
    }
  | {
      event: "plan_proposed";
      plan: PlanDraftRecord;
    }
  | {
      event: "plan_decision_recorded";
      plan_id: string;
      status: PlanStatus;
      feedback: string | null;
    }
  | {
      event: "todo_checklist_updated";
      steps: TodoStepItem[];
    }
  | {
      event: "goal_progress_updated";
      goal: GoalSpec;
    }
  | {
      event: "turn_rewound";
      target_ledger_seq: number;
      scope: RewindScope;
      restored_files: string[];
    }
  | {
      event: "skill_activated";
      skill_id: string;
      name: string;
      allowed_tools: string[];
    }
  | {
      event: "mcp_catalog_changed";
      server_id: string;
      tool_count: number;
      status: string;
    }
  | {
      event: "computer_use_status_changed";
      active_leases: string[];
      hud_active: boolean;
      last_action: string | null;
    }
  | {
      event: "user_question_expired";
      question_id: string;
      reason: string;
    }
  | {
      event: "session_renamed";
      title: string;
    }
  | {
      event: "phase_checkpoint";
      phase: string;
      summary: string;
      completed_steps: string[];
      next_focus?: string | null;
    }
  | {
      event: "course_correction";
      reason: string;
      action: string;
      guidance: string;
    }
  | {
      event: "stream_lagged";
      skipped: number;
    };

export interface LedgerEventTimestamp {
  ledger_seq: number;
  created_at_ms: number;
}

export interface SemanticEvent {
  session_id: string;
  ledger_seq: number;
  state_rev: number;
  created_at_ms?: number;
  payload: SemanticEventPayload;
}

export interface TokenDeltaPacket {
  sessionId: string;
  streamSeq: number;
  superstep: number;
  turnAnchorRev?: number;
  stepIndex?: number;
  segmentId?: string;
  lane: "thinking" | "reasoning" | "assistant" | "subagent";
  delta: string;
}

interface FlexibleTokenDeltaWire {
  sessionId?: string;
  session_id?: string;
  streamSeq?: number;
  stream_seq?: number;
  superstep?: number;
  turn_anchor_rev?: number;
  step_index?: number;
  segment_id?: string;
  state_rev?: number;
  lane?: string;
  reasoning?: boolean;
  delta?: string;
  text?: string;
}

export function parseFlexibleTokenDelta(
  payload: Uint8Array,
  fallbackSessionId: string,
  fallbackStateRev: number
): TokenDeltaPacket | null {
  const rawText = decodeUtf8Payload(payload);
  if (!rawText) return null;

  try {
    const parsed = JSON.parse(rawText) as FlexibleTokenDeltaWire;
    if (parsed && typeof parsed === "object") {
      const sessionId = parsed.sessionId ?? parsed.session_id ?? fallbackSessionId;
      const delta = parsed.delta ?? parsed.text ?? "";
      if (!sessionId || !delta) return null;
      const rawLane = (parsed.lane ?? "").toLowerCase();
      const lane: TokenDeltaPacket["lane"] =
        parsed.reasoning === true || rawLane === "reasoning"
          ? "thinking"
          : rawLane === "thinking"
            ? "thinking"
            : rawLane === "subagent"
              ? "subagent"
              : "assistant";
      return {
        sessionId,
        streamSeq: parsed.streamSeq ?? parsed.stream_seq ?? 0,
        superstep: parsed.superstep ?? parsed.state_rev ?? fallbackStateRev,
        ...(parsed.turn_anchor_rev === undefined ? {} : { turnAnchorRev: parsed.turn_anchor_rev }),
        ...(parsed.step_index === undefined ? {} : { stepIndex: parsed.step_index }),
        ...(parsed.segment_id === undefined ? {} : { segmentId: parsed.segment_id }),
        lane,
        delta,
      };
    }
  } catch {
    // Live `nexus-session` may emit raw UTF-8 delta frames on lane 0x03.
  }

  if (!fallbackSessionId) return null;
  return {
    sessionId: fallbackSessionId,
    streamSeq: 0,
    superstep: fallbackStateRev,
    lane: "assistant",
    delta: rawText,
  };
}

export interface ConfigFieldMeta {
  path: string[];
  title: string;
  title_en?: string;
  description_zh: string;
  description_en?: string;
  risk_level: ConfigRiskLevel;
  is_secret: boolean;
  volatile_hot_reload: boolean;
  apply_mode?: ConfigApplyMode;
  category?: string;
}

export interface SettingsPresetSummary {
  id: string;
  name: string;
  description: string;
  apply_mode: ConfigApplyMode;
  patches: [string, unknown][];
  subagent_governance: SubAgentGovernanceConfig;
}

export interface DaemonRestartStatus {
  restart_required: boolean;
  pending_keys: string[];
  daemon_boot_id: string;
}

export interface DaemonRestartActionResult {
  restarted: boolean;
  reconnected: boolean;
  managed: boolean;
  previousBootId: string;
  daemonBootId: string;
  transportMode: string;
  socketPath: string;
  note: string;
}

export interface ConfigRevisionSummary {
  revision: number;
  generation: number;
  risk_level: ConfigRiskLevel;
  author_surface: string;
  summary: string;
}

export interface SecretSidecarSummary {
  cred_id: string;
  provider_scope: string;
  created_by: string;
  updated_at_ms: number;
  fingerprint_prefix: string;
}

export interface McpServerStatusSummary {
  name: string;
  transport: string;
  lazy_tier: string;
  status: string;
  tool_count: number;
  summary: string;
}

export interface PluginStatusSummary {
  id: string;
  format: string;
  installed: boolean;
  hooks_count: number;
  description: string;
}

export interface ComputerUseSubstrateStatus {
  enabled: boolean;
  preferred_substrate: string;
  rwi_binary_path: string;
  rwi_profile_path: string;
  rwi_binary_found: boolean;
  rwi_profile_found: boolean;
  rwi_agent_running: boolean;
  rwi_version: string | null;
  tool_count: number;
  paired_devices: string[];
  active_leases: string[];
  self_tamper_lock: boolean;
  live_hud_default: boolean;
  notes: string[];
}

export interface ComputerUseRouteDecision {
  computer_use_required: boolean;
  preferred_substrate: string;
  server_id: string;
  matched_signals: string[];
  recommended_tools: string[];
  deprioritized_fallbacks: string[];
  policy_summary: string;
}

export type ClientRequest =
  | { method: "list_available_models"; force_refresh?: boolean }
  | {
      method: "get_session_timeline_meta";
      session_id: string;
      after_ledger_seq?: number;
    }
  | {
      method: "resize_session_pty";
      session_id: string;
      pty_id: number;
      rows: number;
      cols: number;
    }
  | {
      method: "write_session_pty_stdin";
      session_id: string;
      pty_id: number;
      data: string;
    }
  | {
      method: "spawn_session_pty";
      session_id: string;
    }
  | {
      method: "close_session_pty";
      session_id: string;
      pty_id: number;
    }
  | {
      method: "search_sessions";
      query: string;
      limit?: number;
    }
  | {
      method: "export_session";
      session_id: string;
      format: string;
    }
  | {
      method: "read_workspace_file_preview";
      session_id: string | null;
      path: string;
      max_bytes?: number;
      around_line?: number;
    }
  | {
      method: "set_session_branch";
      command_id: string;
      session_id: string;
      branch: string;
    }
  | {
      method: "list_pending_questions";
      session_id?: string | null;
    }
  | {
      method: "mark_session_headless";
      session_id: string;
      headless: boolean;
    };

export type ServerResponse =
  | {
      kind: "hello_ack";
      protocol_version: number;
      daemon_boot_id: string;
      daemon_version: string;
    }
  | { kind: "session_list"; sessions: SessionSummary[] }
  | { kind: "session_created"; summary: SessionSummary }
  | {
      kind: "attached";
      summary: SessionSummary;
      missed_events: SemanticEvent[];
    }
  | { kind: "command_applied"; command_id: string; new_state_rev: number }
  | {
      kind: "already_resolved_idempotent";
      command_id: string;
      current_state_rev: number;
      resolved_by: string;
    }
  | {
      kind: "config_value";
      key: string;
      value: unknown;
      redacted: boolean;
      risk_level: ConfigRiskLevel;
      current_revision: number;
      meta: ConfigFieldMeta | null;
    }
  | { kind: "config_explained"; meta: ConfigFieldMeta }
  | {
      kind: "config_history_list";
      current_revision: number;
      entries: ConfigRevisionSummary[];
    }
  | { kind: "secret_sealed"; cred_id: string; sidecar: SecretSidecarSummary }
  | { kind: "secret_sidecar_list"; sidecars: SecretSidecarSummary[] }
  | { kind: "mcp_server_list"; servers: McpServerStatusSummary[] }
  | { kind: "plugin_catalog"; plugins: PluginStatusSummary[] }
  | { kind: "computer_use_status_report"; status: ComputerUseSubstrateStatus }
  | { kind: "computer_use_targets_report"; substrate: string; targets: unknown }
  | { kind: "computer_use_route_report"; decision: ComputerUseRouteDecision }
  | {
      kind: "computer_use_call_result";
      tool_name: string;
      risk_level: ConfigRiskLevel;
      output: unknown;
    }
  | {
      kind: "computer_use_stopped";
      released_leases: number;
      canceled_ops: number;
      note: string;
    }
  | { kind: "project_list"; projects: ProjectRecord[] }
  | { kind: "project_registered"; project: ProjectRecord }
  | { kind: "section_list"; sections: SectionRecord[] }
  | { kind: "section_upserted"; section: SectionRecord }
  | { kind: "session_meta_list"; items: SessionOrganizationMeta[] }
  | { kind: "session_forked"; summary: SessionSummary; meta: SessionOrganizationMeta }
  | { kind: "permission_rule_list"; rules: ToolPermissionRule[] }
  | { kind: "artifact_list"; artifacts: ArtifactRecord[] }
  | { kind: "artifact_created"; artifact: ArtifactRecord }
  | { kind: "diff_batch_rolled_back"; batch_id: string; restored_files: string[] }
  | { kind: "provider_health_report"; entries: ProviderHealthEntry[]; total_cost_usd: number }
  | { kind: "rag_index_report"; stats: RagIndexStats }
  | { kind: "rag_query_results"; hits: RagHitSummary[]; provider: string }
  | { kind: "web_search_results"; results: WebSearchResultItem[]; provider: string }
  | { kind: "web_fetch_result"; url: string; title: string; markdown: string; truncated: boolean }
  | { kind: "sub_agent_dispatched"; run_id: string; status: string }
  | { kind: "turn_cancel_ack"; command_id: string; cancelled: boolean; new_state_rev: number }
  | { kind: "queued_prompt_list"; items: QueuedPromptRecord[] }
  | {
      kind: "side_question_answer";
      session_id: string;
      question: string;
      answer: string;
      model_id: string;
      ledger_mutated: boolean;
    }
  | { kind: "annotation_list"; annotations: SessionAnnotation[] }
  | { kind: "annotation_upserted"; annotation: SessionAnnotation; new_state_rev: number }
  | { kind: "model_capabilities"; items: ModelOptionSchema[] }
  | {
      kind: "available_models";
      items: ModelOptionSchema[];
      source: "live" | "fallback" | string;
      gateway_url?: string | null;
      etag?: string | null;
      fetched_at_ms: number;
    }
  | { kind: "session_model_options_set"; session_id: string }
  | { kind: "output_disclosure_set"; level: "compact" | "balanced" | "verbose" }
  | { kind: "tool_icon_upserted"; tool_name: string }
  | { kind: "tool_icon_list"; items: [string, ToolIconSpec][] }
  | { kind: "prompt_x_ray"; report: PromptXRayReport }
  | { kind: "html_card_previewed"; title: string; accepted: boolean }
  | { kind: "html_card_rendered"; title: string }
  | { kind: "scheduled_tasks"; tasks: ScheduledTaskRecord[] }
  | { kind: "scheduled_task_ran"; task_id: string; started: boolean }
  | { kind: "scheduled_task_deleted"; task_id: string }
  | { kind: "marketplace_search_results"; package_ids: string[] }
  | {
      kind: "marketplace_search_detailed_results";
      package_ids: string[];
      source: string;
      items: MarketplaceSearchItem[];
    }
  | { kind: "marketplace_package_installed"; package_id: string; installed: boolean; audit: SupplyChainAuditReport }
  | {
      kind: "marketplace_package_installed_detailed";
      package_id: string;
      installed: boolean;
      audit: SupplyChainAuditReport;
      source_url: string | null;
      version: string | null;
    }
  | { kind: "marketplace_package_uninstalled"; package_id: string }
  | { kind: "diff_hunk_decision_applied"; persisted: boolean }
  | { kind: "session_pty_spawned"; session_id: string; pty_id: number }
  | { kind: "session_budget_set"; session_id: string }
  | { kind: "session_sse_policy_set"; session_id: string }
  | { kind: "context_budget_report"; breakdown: ContextWindowBreakdown }
  | { kind: "session_cost_report"; cost: SessionCostSummary }
  | {
      kind: "session_compacted_report";
      epoch: number;
      compacted_through_ledger_seq: number;
      summary_preview: string;
      tokens_before: number;
      tokens_after: number;
    }
  | {
      kind: "session_model_switched_report";
      previous_model: string | null;
      new_model: string;
      reasoning_effort: string | null;
      auto_compacted: boolean;
      breakdown: ContextWindowBreakdown;
    }
  | { kind: "session_plan_report"; plan: PlanDraftRecord | null; steps: TodoStepItem[] }
  | { kind: "goal_status_report"; goal: GoalSpec | null }
  | {
      kind: "turn_rewound_report";
      target_ledger_seq: number;
      scope: RewindScope;
      restored_files: string[];
    }
  | { kind: "skill_catalog"; skills: SkillSummary[] }
  | { kind: "skill_invoked"; skill_id: string; name: string; allowed_tools: string[] }
  | {
      kind: "external_mcp_server_saved";
      config: ExternalMcpServerConfig;
      tool_count: number;
      status: string;
    }
  | { kind: "mcp_resource_list"; resources: McpResourceDescriptor[] }
  | {
      kind: "mcp_resource_content";
      server_id: string;
      uri: string;
      mime_type: string | null;
      text: string;
    }
  | { kind: "mcp_prompt_list"; prompts: McpPromptDescriptor[] }
  | {
      kind: "mcp_prompt_content";
      server_id: string;
      name: string;
      messages: unknown[];
    }
  | { kind: "background_task_list"; tasks: BackgroundTaskSummary[] }
  | { kind: "background_task_output"; task: BackgroundTaskSummary }
  | { kind: "sub_agent_list"; runs: SubAgentRunSummary[] }
  | { kind: "session_search_results"; hits: SessionSearchHit[] }
  | { kind: "session_exported"; session_id: string; format: string; content: string }
  | { kind: "git_status_result"; status: GitWorkspaceStatus }
  | {
      kind: "workspace_file_preview";
      path: string;
      language: string;
      content: string;
      total_lines: number;
      truncated: boolean;
    }
  | { kind: "resolved_tool_icon"; meta: ToolIconRuntimeMeta }
  | { kind: "sub_agent_governance"; config: SubAgentGovernanceConfig }
  | {
      kind: "sub_agent_tree";
      nodes: SubAgentTreeNode[];
      governance: SubAgentGovernanceConfig;
      active_count: number;
      total_count: number;
    }
  | { kind: "sub_agent_tree_killed"; killed_run_ids: string[] }
  | {
      kind: "workspace_project_initialized";
      project: ProjectRecord;
      branch: string | null;
      initialized_git: boolean;
      init_script_ok?: boolean | null;
      init_script_output?: string | null;
    }
  | { kind: "project_workspace_config_result"; config: ProjectWorkspaceConfig | null }
  | { kind: "scheduled_tasks_ex_result"; tasks: ScheduledTaskEnriched[] }
  | { kind: "scheduled_task_triggered"; task: ScheduledTaskEnriched }
  | {
      kind: "git_merge_worktree_result";
      merged: boolean;
      source_branch: string;
      target_branch: string;
      conflicts: string[];
      summary: string;
      status: GitWorkspaceStatus;
    }
  | {
      kind: "git_prune_merged_result";
      base_branch: string;
      active_branches: string[];
      merged_branches: string[];
      pruned_branches: string[];
      pruned_worktrees: string[];
      dry_run: boolean;
      status: GitWorkspaceStatus;
    }
  | { kind: "git_action_result"; ok: boolean; summary: string; status: GitWorkspaceStatus }
  | {
      kind: "pr_list_result";
      repo_slug: string | null;
      cli_available: boolean;
      prs: PullRequestSummary[];
      error: string | null;
    }
  | { kind: "pr_detail_result"; detail: PullRequestDetail }
  | { kind: "pr_created_result"; pr: PullRequestSummary }
  | { kind: "pr_action_result"; ok: boolean; summary: string }
  | { kind: "pr_checkout_worktree_result"; info: PrCheckoutWorktreeInfo }
  | {
      kind: "issue_list_result";
      repo_slug: string | null;
      cli_available: boolean;
      issues: GitHubIssueSummary[];
      error: string | null;
    }
  | { kind: "issue_created_result"; issue: GitHubIssueSummary }
  | { kind: "issue_action_result"; ok: boolean; summary: string }
  | { kind: "issue_worktree_session_result"; info: IssueWorktreeSessionInfo }
  | { kind: "usage_leaderboard_result"; leaderboard: UsageLeaderboardSnapshot }
  | {
      kind: "config_catalog_result";
      fields: ConfigFieldMeta[];
      pending_restart_keys: string[];
      daemon_boot_id: string;
    }
  | {
      kind: "daemon_restart_status_result";
      status: DaemonRestartStatus;
    }
  | {
      kind: "settings_presets_result";
      presets: SettingsPresetSummary[];
      active_preset: string;
    }
  | {
      kind: "settings_preset_applied";
      preset_id: string;
      applied_keys: string[];
      apply_mode: ConfigApplyMode;
      restart_required_keys: string[];
      subagent_governance: SubAgentGovernanceConfig;
    }
  | { kind: "diagnostic_bundle_result"; bundle: DiagnosticBundle }
  | { kind: "feedback_issue_submitted"; result: FeedbackIssueResult }
  | {
      kind: "session_timeline_meta";
      session_id: string;
      created_at_ms: number;
      updated_at_ms: number;
      event_timestamps: LedgerEventTimestamp[];
    }
  | { kind: "pending_question_list"; items: unknown[] }
  | { kind: "error"; code: string; message: string };

export interface BiometricCapabilityInfo {
  biometricsAvailable: boolean;
  deviceOwnerAuthAvailable: boolean;
  devFallbackPermitted: boolean;
  detail: string;
}

export interface ShellBootstrapInfo {
  protocolVersion: number;
  transportMode: "live_uds" | "loopback_wire" | "offline";
  socketPath: string;
  daemonBootId: string;
  daemonVersion?: string;
  e2eModeActive: boolean;
  windowTitle: string;
  biometrics: BiometricCapabilityInfo;
}

export interface TouchIdUnlockReceipt {
  unlocked: boolean;
  method: "biometrics" | "device_passcode" | "dev_fallback";
  sealTicketNonce: string;
  expiresAtMs: number;
  reasonEcho: string;
}

export interface SecretPresenceRecord {
  credId: string;
  providerLabel: string;
  envKey: string;
  configured: boolean;
  vaultGeneration: number;
  lastRotatedMs: number;
  fingerprintPrefix?: string;
}

export interface L2SecurityPolicyState {
  vaultGeneration: number;
  seatbeltStrictEnforced: boolean;
  auditTokenLineageEnforced: boolean;
  offlineLocalOnlyLock: boolean;
  denyUnverifiedMcpExec: boolean;
  keychainAntiRollbackGuard: boolean;
}

export interface DiffLineRow {
  rowId: string;
  kind: "context" | "add" | "del";
  oldLine: number | null;
  newLine: number | null;
  hashlineTag: string;
  content: string;
}

export interface DiffHunk {
  hunkId: string;
  header: string;
  riskNote: string;
  disposition: "pending" | "accepted" | "rejected";
  lines: DiffLineRow[];
}

export interface StagedFileDiff {
  fileKey: string;
  path: string;
  preBlake3: string;
  postBlake3: string;
  additions: number;
  deletions: number;
  lspStatus: string;
  hunks: DiffHunk[];
}

export function encodeWireFrame(
  tag: FrameTag,
  channelId: number,
  payload: Uint8Array
): Uint8Array {
  if (payload.byteLength > MAX_FRAME_PAYLOAD_LEN) {
    throw new RangeError(`WireFrame payload ${payload.byteLength} exceeds 16 MiB cap`);
  }
  const out = new Uint8Array(FRAME_HEADER_LEN + payload.byteLength);
  const view = new DataView(out.buffer, out.byteOffset, out.byteLength);
  view.setUint32(0, payload.byteLength, false);
  view.setUint8(4, tag);
  view.setUint32(5, channelId >>> 0, false);
  out.set(payload, FRAME_HEADER_LEN);
  return out;
}

export class WireFrameStreamDecoder {
  private pending = new Uint8Array(0);

  push(chunk: ArrayBuffer | Uint8Array): DecodedWireFrame[] {
    const incoming = chunk instanceof Uint8Array ? chunk : new Uint8Array(chunk);
    if (incoming.byteLength === 0) {
      return [];
    }

    let buffer: Uint8Array;
    if (this.pending.byteLength === 0) {
      buffer = incoming;
    } else {
      buffer = new Uint8Array(this.pending.byteLength + incoming.byteLength);
      buffer.set(this.pending, 0);
      buffer.set(incoming, this.pending.byteLength);
    }

    const frames: DecodedWireFrame[] = [];
    let offset = 0;

    while (buffer.byteLength - offset >= FRAME_HEADER_LEN) {
      const view = new DataView(buffer.buffer, buffer.byteOffset + offset, FRAME_HEADER_LEN);
      const payloadLen = view.getUint32(0, false);
      if (payloadLen > MAX_FRAME_PAYLOAD_LEN) {
        this.pending = new Uint8Array(0);
        throw new RangeError(`WireFrame payload ${payloadLen} exceeds max ${MAX_FRAME_PAYLOAD_LEN}`);
      }
      const totalLen = FRAME_HEADER_LEN + payloadLen;
      if (buffer.byteLength - offset < totalLen) {
        break;
      }
      const rawTag = view.getUint8(4);
      if (
        rawTag !== FrameTag.ControlRpc &&
        rawTag !== FrameTag.SemanticEvent &&
        rawTag !== FrameTag.TokenDelta &&
        rawTag !== FrameTag.PtyStream
      ) {
        this.pending = new Uint8Array(0);
        throw new Error(`Unknown WireFrame tag: 0x${rawTag.toString(16)}`);
      }
      const channelId = view.getUint32(5, false);
      const payload = buffer.slice(offset + FRAME_HEADER_LEN, offset + totalLen);
      frames.push({
        tag: rawTag as FrameTag,
        channelId,
        payload,
      });
      offset += totalLen;
    }

    this.pending = offset < buffer.byteLength ? buffer.slice(offset) : new Uint8Array(0);
    return frames;
  }
}

const utf8Decoder = new TextDecoder("utf-8");

export function decodeUtf8Payload(payload: Uint8Array): string {
  return utf8Decoder.decode(payload);
}
