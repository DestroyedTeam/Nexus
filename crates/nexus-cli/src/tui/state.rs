//! Pure thin-client TUI state projection driven exclusively by `nexus-protocol` V2 & V3 events.

use nexus_protocol::{SemanticEvent, SemanticEventPayload, ServerResponse};
use nexus_types::{
    ApprovalDecision, ApprovalId, ApprovalRequest, ArtifactRecord, BackgroundTaskSummary, ConfigRiskLevel,
    ContextWindowBreakdown, DiffBatchId, GoalSpec, GraphNodeStatus, ModelOptionSchema, ModelRole, PermissionMode,
    OutputDisclosureLevel,
    PlanDraftRecord, PlanId, PlanStatus, QuestionId, QueuedPromptRecord, RewindScope,
    SessionAnnotation, SessionCostSummary, SessionId, SessionStatus, SessionSummary, SkillSummary,
    StagedDiffBatchSummary, SubAgentRunId, SubAgentRunSummary, TodoStepItem, ToolCallStatus,
    ToolCallTrace, ToolIconSpec, UserQuestionAnswer, UserQuestionRequest,
};
use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use super::autocomplete::{AutocompletePopup, compute_autocomplete_with_models, scan_workspace_files};
use super::i18n::TuiLocale;
use super::text_width::{next_grapheme_boundary, prev_grapheme_boundary};
use super::theme::{TuiPalette, TuiThemeMode};
use crate::transport::{
    ClientStreamItem, ConnectionStatus, PtyStreamEvent, TelemetrySnapshot, TokenDeltaEvent,
    TokenLane,
};
use crate::commands::session::{format_local_clock_time_ms, format_local_timestamp_ms as session_timestamp, format_period_time_ms as session_period_time, format_session_relative_time_ms as session_relative_time};

pub const BRAILLE_SPINNER_FRAMES: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

pub fn format_local_timestamp_ms(timestamp_ms: i64) -> String {
    session_timestamp(timestamp_ms)
}

pub fn format_local_time_ms(timestamp_ms: i64) -> String {
    format_local_clock_time_ms(timestamp_ms)
}

pub fn format_session_relative_time_ms(timestamp_ms: i64, locale: TuiLocale, now_ms: i64) -> String {
    session_relative_time(timestamp_ms, now_ms, locale == TuiLocale::EnUs)
}
pub fn format_period_time_ms(timestamp_ms: i64, locale: TuiLocale, now_ms: i64) -> String {
    session_period_time(timestamp_ms, now_ms, locale == TuiLocale::EnUs)
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

pub fn next_permission_mode(mode: PermissionMode) -> PermissionMode {
    match mode {
        PermissionMode::Plan => PermissionMode::Ask,
        PermissionMode::Ask => PermissionMode::AutoEdit,
        PermissionMode::AutoEdit => PermissionMode::FullAccess,
        PermissionMode::FullAccess => PermissionMode::Plan,
    }
}

pub fn parse_permission_mode_str(raw: &str) -> Option<PermissionMode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "plan" => Some(PermissionMode::Plan),
        "ask" | "default" => Some(PermissionMode::Ask),
        "auto_edit" | "autoedit" | "auto-edit" => Some(PermissionMode::AutoEdit),
        "full_access" | "fullaccess" | "full-access" | "full" => Some(PermissionMode::FullAccess),
        _ => None,
    }
}

pub const fn permission_mode_to_config_str(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Plan => "plan",
        PermissionMode::Ask => "ask",
        PermissionMode::AutoEdit => "auto_edit",
        PermissionMode::FullAccess => "full_access",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneFocus {
    Input,
    Transcript,
    Diff,
    Pty,
}

#[allow(non_upper_case_globals)]
impl PaneFocus {
    pub const DiffPane: Self = Self::Diff;
    pub const PtyPane: Self = Self::Pty;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DrawerSlot {
    #[default]
    Diff,
    Pty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastTone {
    Positive,
    Neutral,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SemanticMilestone {
    SessionCreated { title: String },
    ApprovalPending { title: String, summary: String },
    TurnCompleted { summary: String },
}

impl SemanticMilestone {
    pub fn format(&self, locale: TuiLocale) -> String {
        match self {
            Self::SessionCreated { title } => locale.milestone_session_created(title),
            Self::ApprovalPending { title, summary } => {
                locale.milestone_approval_pending(title, summary)
            }
            Self::TurnCompleted { summary, .. } => locale.milestone_turn_completed(summary),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphStepItem {
    pub node: String,
    pub status: GraphNodeStatus,
    pub attempt: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubAgentCardData {
    pub run_id: SubAgentRunId,
    pub role: ModelRole,
    pub objective: String,
    pub finished: bool,
    pub succeeded: bool,
    pub summary: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TranscriptEntry {
    Milestone(String),
    SemanticMilestone(SemanticMilestone),
    UserPrompt(String),
    Reasoning {
        text: String,
        streaming: bool,
    },
    Assistant {
        text: String,
        streaming: bool,
    },
    ToolCall(ToolCallTrace),
    StagedDiffBatch(StagedDiffBatchSummary),
    GraphProgress {
        steps: Vec<GraphStepItem>,
        detail: Option<String>,
    },
    SubAgentCard(SubAgentCardData),
    ArtifactPill(ArtifactRecord),
    UserQuestionTrace {
        question_id: QuestionId,
        title: String,
        answered_summary: Option<String>,
    },
    PermissionModeNotice {
        mode: PermissionMode,
        changed_by: String,
    },
    ApprovalResolutionNotice {
        approval_id: ApprovalId,
        message: String,
        tone: ToastTone,
    },
    // ── V3 Flagship Parity Inline Cards ──────────────────────────────────────
    SideQuestionCard {
        question: String,
        answer: String,
        model_id: String,
        ledger_mutated: bool,
    },
    ContextBudgetCard(ContextWindowBreakdown),
    SessionCostCard(SessionCostSummary),
    CompactionCard {
        epoch: u64,
        compacted_through_ledger_seq: u64,
        summary_preview: String,
        tokens_before: u64,
        tokens_after: u64,
    },
    TurnCancelledCard {
        reason: String,
        partial_summary: Option<String>,
    },
    TurnFailedCard {
        code: String,
        message: String,
        partial_summary: Option<String>,
    },
    TurnSteeredCard {
        guidance: String,
        weight: f32,
        steered_by: String,
    },
    QueueSnapshotCard {
        items: Vec<QueuedPromptRecord>,
    },
    AnnotationsCard {
        annotations: Vec<SessionAnnotation>,
    },
    PlanCard(PlanDraftRecord),
    PlanDecisionCard {
        plan_id: PlanId,
        status: PlanStatus,
        feedback: Option<String>,
    },
    TodoChecklistCard {
        steps: Vec<TodoStepItem>,
    },
    GoalProgressCard(GoalSpec),
    TurnRewoundCard {
        target_ledger_seq: u64,
        scope: RewindScope,
        restored_files: Vec<String>,
    },
    SkillActivatedCard {
        skill_id: String,
        name: String,
        allowed_tools: Vec<String>,
    },
    SkillCatalogCard {
        skills: Vec<SkillSummary>,
    },
    BackgroundTasksCard {
        tasks: Vec<BackgroundTaskSummary>,
        subagents: Vec<SubAgentRunSummary>,
    },
    McpStatusCard {
        server_id: String,
        tool_count: usize,
        status: String,
    },
    ComputerUseStatusCard {
        active_leases: Vec<String>,
        hud_active: bool,
        last_action: Option<String>,
    },
    ModelSwitchedCard {
        previous_model: Option<String>,
        new_model: String,
        reasoning_effort: Option<String>,
        auto_compacted: bool,
    },
    PhaseCheckpointCard {
        phase: String,
        summary: String,
        completed_steps: Vec<String>,
        next_focus: Option<String>,
    },
    CourseCorrectionCard {
        reason: String,
        action: String,
        guidance: String,
    },
}

impl TranscriptEntry {
    /// Returns true once this transcript entry is completely finalized and safe to stream
    /// into primary-screen terminal scrollback above `Viewport::Inline`.
    pub fn is_finalized_for_scrollback(&self) -> bool {
        match self {
            Self::Milestone(_)
            | Self::SemanticMilestone(_)
            | Self::UserPrompt(_)
            | Self::StagedDiffBatch(_)
            | Self::ArtifactPill(_)
            | Self::PermissionModeNotice { .. }
            | Self::ApprovalResolutionNotice { .. }
            | Self::SideQuestionCard { .. }
            | Self::ContextBudgetCard(_)
            | Self::SessionCostCard(_)
            | Self::CompactionCard { .. }
            | Self::TurnCancelledCard { .. }
            | Self::TurnFailedCard { .. }
            | Self::TurnSteeredCard { .. }
            | Self::QueueSnapshotCard { .. }
            | Self::AnnotationsCard { .. }
            | Self::PlanCard(_)
            | Self::PlanDecisionCard { .. }
            | Self::TodoChecklistCard { .. }
            | Self::TurnRewoundCard { .. }
            | Self::SkillActivatedCard { .. }
            | Self::SkillCatalogCard { .. }
            | Self::BackgroundTasksCard { .. }
            | Self::McpStatusCard { .. }
            | Self::ComputerUseStatusCard { .. }
            | Self::ModelSwitchedCard { .. }
            | Self::PhaseCheckpointCard { .. }
            | Self::CourseCorrectionCard { .. } => true,
            Self::GoalProgressCard(goal) => !goal.active || goal.achieved,
            Self::Reasoning { streaming, .. } | Self::Assistant { streaming, .. } => !*streaming,
            Self::ToolCall(trace) => !matches!(
                trace.status,
                ToolCallStatus::Pending | ToolCallStatus::Running
            ),
            Self::GraphProgress { steps, .. } => steps.iter().all(|s| {
                !matches!(
                    s.status,
                    GraphNodeStatus::Pending | GraphNodeStatus::Running
                )
            }),
            Self::SubAgentCard(sub) => sub.finished,
            Self::UserQuestionTrace {
                answered_summary, ..
            } => answered_summary.is_some(),
        }
    }
}

/// Interactive per-question cursor & selection state inside an `AskUserQuestion` card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionTabDraft {
    pub cursor: usize,
    pub selected: BTreeSet<usize>,
    pub freeform_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveQuestionCard {
    pub request: UserQuestionRequest,
    pub active_tab: usize,
    pub drafts: Vec<QuestionTabDraft>,
}

impl ActiveQuestionCard {
    pub fn new(request: UserQuestionRequest) -> Self {
        let count = request.questions.len().max(1);
        let drafts = (0..count)
            .map(|_| QuestionTabDraft {
                cursor: 0,
                selected: BTreeSet::new(),
                freeform_text: String::new(),
            })
            .collect();
        Self {
            request,
            active_tab: 0,
            drafts,
        }
    }

    pub fn option_row_count(&self) -> usize {
        self.request
            .questions
            .get(self.active_tab)
            .map(|q| q.options.len() + 1)
            .unwrap_or(1)
    }

    pub fn is_on_other_row(&self) -> bool {
        let Some(q) = self.request.questions.get(self.active_tab) else {
            return true;
        };
        let Some(d) = self.drafts.get(self.active_tab) else {
            return false;
        };
        d.cursor >= q.options.len()
    }

    pub fn move_up(&mut self) {
        let total = self.option_row_count();
        if let Some(d) = self.drafts.get_mut(self.active_tab) {
            d.cursor = if d.cursor == 0 {
                total.saturating_sub(1)
            } else {
                d.cursor - 1
            };
        }
    }

    pub fn move_down(&mut self) {
        let total = self.option_row_count();
        if let Some(d) = self.drafts.get_mut(self.active_tab) {
            d.cursor = (d.cursor + 1) % total.max(1);
        }
    }

    pub fn next_tab(&mut self) {
        let len = self.request.questions.len();
        if len > 1 {
            self.active_tab = (self.active_tab + 1) % len;
        }
    }

    pub fn prev_tab(&mut self) {
        let len = self.request.questions.len();
        if len > 1 {
            self.active_tab = if self.active_tab == 0 {
                len - 1
            } else {
                self.active_tab - 1
            };
        }
    }

    pub fn toggle_current(&mut self) {
        let Some(q) = self.request.questions.get(self.active_tab) else {
            return;
        };
        let opt_len = q.options.len();
        let multi = q.multi_select;
        if let Some(d) = self.drafts.get_mut(self.active_tab)
            && d.cursor < opt_len
        {
            if multi {
                if !d.selected.remove(&d.cursor) {
                    d.selected.insert(d.cursor);
                }
            } else {
                d.selected.clear();
                d.selected.insert(d.cursor);
            }
        }
    }

    /// Select/toggle an option by its visible 1-based keycap shortcut.
    pub fn select_option_shortcut(&mut self, one_based: usize) -> bool {
        let Some(q) = self.request.questions.get(self.active_tab) else {
            return false;
        };
        let idx = one_based.saturating_sub(1);
        if idx >= q.options.len() {
            return false;
        }
        if let Some(d) = self.drafts.get_mut(self.active_tab) {
            d.cursor = idx;
            if q.multi_select {
                if !d.selected.remove(&idx) {
                    d.selected.insert(idx);
                }
            } else {
                d.selected.clear();
                d.selected.insert(idx);
            }
        }
        true
    }

    /// Produce a complete answer set, filling unanswered items with the model-decide escape hatch.
    pub fn auto_decide_answers(&self) -> Vec<UserQuestionAnswer> {
        self.auto_decide_answers_for_locale(TuiLocale::ZhCn)
    }

    pub fn auto_decide_answers_for_locale(&self, locale: TuiLocale) -> Vec<UserQuestionAnswer> {
        self.request
            .questions
            .iter()
            .enumerate()
            .map(|(idx, q)| {
                let draft = self.drafts.get(idx);
                let selected_labels = draft
                    .map(|d| {
                        d.selected
                            .iter()
                            .filter_map(|&i| q.options.get(i).map(|opt| opt.label.clone()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let freeform_text = draft
                    .map(|d| d.freeform_text.trim().to_string())
                    .filter(|s| !s.is_empty());
                if selected_labels.is_empty() && freeform_text.is_none() {
                    UserQuestionAnswer {
                        question_item_id: q.id.clone(),
                        selected_labels: Vec::new(),
                        freeform_text: Some(locale.question_auto_decide_fallback().to_string()),
                    }
                } else {
                    UserQuestionAnswer {
                        question_item_id: q.id.clone(),
                        selected_labels,
                        freeform_text,
                    }
                }
            })
            .collect()
    }

    pub fn push_freeform_char(&mut self, c: char) {
        let Some(q) = self.request.questions.get(self.active_tab) else {
            return;
        };
        let other_idx = q.options.len();
        if let Some(d) = self.drafts.get_mut(self.active_tab) {
            d.cursor = other_idx;
            d.freeform_text.push(c);
        }
    }

    pub fn backspace_freeform(&mut self) {
        if let Some(d) = self.drafts.get_mut(self.active_tab)
            && !d.freeform_text.is_empty()
        {
            let prev = prev_grapheme_boundary(&d.freeform_text, d.freeform_text.len());
            d.freeform_text.truncate(prev);
        }
    }

    pub fn confirm_or_advance(&mut self) -> Option<Vec<UserQuestionAnswer>> {
        if let (Some(q), Some(d)) = (
            self.request.questions.get(self.active_tab),
            self.drafts.get_mut(self.active_tab),
        ) && !q.multi_select
            && d.cursor < q.options.len()
            && d.selected.is_empty()
        {
            d.selected.insert(d.cursor);
        }

        if self.active_tab + 1 < self.request.questions.len() {
            self.active_tab += 1;
            return None;
        }

        let mut answers = Vec::with_capacity(self.request.questions.len());
        for (idx, q) in self.request.questions.iter().enumerate() {
            let draft = self.drafts.get(idx);
            let mut labels = Vec::new();
            let mut freeform = None;
            if let Some(d) = draft {
                for &sel_idx in &d.selected {
                    if let Some(opt) = q.options.get(sel_idx) {
                        labels.push(opt.label.clone());
                    }
                }
                let trimmed_free = d.freeform_text.trim();
                if !trimmed_free.is_empty() {
                    freeform = Some(trimmed_free.to_string());
                } else if labels.is_empty()
                    && let Some(opt) = q.options.get(d.cursor)
                {
                    labels.push(opt.label.clone());
                }
            }
            answers.push(UserQuestionAnswer {
                question_item_id: q.id.clone(),
                selected_labels: labels,
                freeform_text: freeform,
            });
        }
        Some(answers)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastBanner {
    pub message: String,
    pub is_positive: bool,
    pub tone: ToastTone,
    pub ticks_remaining: u16,
}

pub struct SessionViewProjection {
    pub messages: Vec<TranscriptEntry>,
    pub flushed_scrollback_count: usize,
    pub reasoning_collapsed: bool,
    pub permission_mode: PermissionMode,
    pub diff_preview: String,
    pub latest_diff_batch_id: Option<DiffBatchId>,
    pub diff_scroll: u16,
    pub transcript_scroll: u16,
    pub max_diff_scroll: Cell<u16>,
    pub max_transcript_scroll: Cell<u16>,
    pub pty_parser: vt100::Parser,
    pub pty_has_output: bool,
    pub active_pty_id: Option<u64>,
    pub telemetry: TelemetrySnapshot,
    pub seen_ledger_seqs: BTreeSet<u64>,
    pub pending_approvals: BTreeMap<ApprovalId, ApprovalRequest>,
    pub pending_questions: BTreeMap<QuestionId, UserQuestionRequest>,
    // ── V3 Per-Session Live Projections ──
    pub had_active_turn: bool,
    pub queued_prompts: Vec<QueuedPromptRecord>,
    pub annotations: Vec<SessionAnnotation>,
    pub context_breakdown: Option<ContextWindowBreakdown>,
    pub session_cost: Option<SessionCostSummary>,
    pub active_plan: Option<PlanDraftRecord>,
    pub todo_steps: Vec<TodoStepItem>,
    pub active_goal: Option<GoalSpec>,
    pub background_tasks: Vec<BackgroundTaskSummary>,
    pub subagent_runs: Vec<SubAgentRunSummary>,
    pub active_skills: Vec<String>,
    pub message_ledger_seqs: HashMap<usize, u64>,
}

impl SessionViewProjection {
    pub fn with_pty_size(rows: u16, cols: u16) -> Self {
        Self {
            messages: Vec::new(),
            flushed_scrollback_count: 0,
            reasoning_collapsed: false,
            permission_mode: PermissionMode::Ask,
            diff_preview: String::new(),
            latest_diff_batch_id: None,
            diff_scroll: 0,
            transcript_scroll: 0,
            max_diff_scroll: Cell::new(0),
            max_transcript_scroll: Cell::new(0),
            pty_parser: vt100::Parser::new(rows.max(2), cols.max(8), 200),
            pty_has_output: false,
            active_pty_id: None,
            telemetry: TelemetrySnapshot::default(),
            seen_ledger_seqs: BTreeSet::new(),
            pending_approvals: BTreeMap::new(),
            pending_questions: BTreeMap::new(),
            had_active_turn: false,
            queued_prompts: Vec::new(),
            annotations: Vec::new(),
            context_breakdown: None,
            session_cost: None,
            active_plan: None,
            todo_steps: Vec::new(),
            active_goal: None,
            background_tasks: Vec::new(),
            subagent_runs: Vec::new(),
            active_skills: Vec::new(),
            message_ledger_seqs: HashMap::new(),
        }
    }

    pub fn has_conversation_turns(&self) -> bool {
        self.messages.iter().any(|m| {
            !matches!(
                m,
                TranscriptEntry::SemanticMilestone(SemanticMilestone::SessionCreated { .. })
            )
        })
    }
}

impl Default for SessionViewProjection {
    fn default() -> Self {
        Self::with_pty_size(16, 72)
    }
}

pub struct TuiState {
    pub connection: ConnectionStatus,
    pub locale: TuiLocale,
    pub theme_mode: TuiThemeMode,
    pub custom_theme: Option<(String, TuiPalette)>,
    pub permission_mode: PermissionMode,
    pub config_revision: u64,
    pub model_slot: String,
    pub available_models: Vec<ModelOptionSchema>,
    pub output_disclosure: OutputDisclosureLevel,
    pub tool_icons: BTreeMap<String, ToolIconSpec>,
    pub rwi_active: bool,
    pub rwi_hud_active: bool,
    pub rwi_active_leases: Vec<String>,
    pub rwi_last_action: Option<String>,
    pub ctrl_c_interrupt_pending: bool,
    pub workspace_root: PathBuf,
    pub workspace_display: String,
    pub git_branch_fallback: Option<String>,
    pub workspace_files: Vec<String>,
    pub autocomplete_idx: usize,
    pub autocomplete_dismissed_query: Option<String>,
    pub spinner_tick: usize,
    pub sessions: Vec<SessionSummary>,
    pub views: BTreeMap<SessionId, SessionViewProjection>,
    pub active_session_id: Option<SessionId>,
    pub event_timestamps: HashMap<u64, i64>,
    pub session_created_at_ms: Option<i64>,
    pub session_updated_at_ms: i64,
    pub show_session_modal: bool,
    pub session_modal_idx: usize,
    pub sidebar_filter: String,
    pub filtering_sidebar: bool,
    pub show_diff_drawer: bool,
    pub show_pty_drawer: bool,
    pub last_opened_drawer: DrawerSlot,
    pub focus: PaneFocus,
    pub active_approval: Option<ApprovalRequest>,
    pub active_question: Option<ActiveQuestionCard>,
    /// Set by `/mode full-access` until the human confirms the high-risk mode.
    pub pending_full_access_confirm: bool,
    pub modal_diff_scroll: u16,
    pub max_modal_diff_scroll: Cell<u16>,
    pub modal_guard_ticks: u8,
    pub post_modal_guard_ticks: u8,
    pub show_help: bool,
    pub toast: Option<ToastBanner>,
    pub input: String,
    pub input_cursor: usize,
    pub input_history: Vec<String>,
    pub input_history_idx: Option<usize>,
    pub input_history_draft: String,
    pub next_paste_id: usize,
    pub collapsed_pastes: Vec<(String, String)>,
    pub should_quit: bool,
    pub pty_dims: (u16, u16),
    resolved_decisions: BTreeMap<ApprovalId, (ApprovalDecision, String)>,
    provisional_idempotent_pending: BTreeSet<ApprovalId>,
    last_dispatched_approval: Option<(SessionId, ApprovalId)>,
}

impl Default for TuiState {
    fn default() -> Self {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let ws_display = shorten_home_path(&cwd);
        let git_branch = detect_git_head_branch(&cwd);
        Self {
            connection: ConnectionStatus::Connecting,
            locale: TuiLocale::ZhCn,
            theme_mode: TuiThemeMode::Auto,
            custom_theme: None,
            permission_mode: PermissionMode::Ask,
            config_revision: 1,
            model_slot: "auto/deepseek-v4-pro".to_string(),
            available_models: Vec::new(),
            output_disclosure: OutputDisclosureLevel::Balanced,
            tool_icons: BTreeMap::new(),
            rwi_active: false,
            rwi_hud_active: false,
            rwi_active_leases: Vec::new(),
            rwi_last_action: None,
            ctrl_c_interrupt_pending: false,
            workspace_root: cwd,
            workspace_display: ws_display,
            git_branch_fallback: git_branch,
            workspace_files: Vec::new(),
            autocomplete_idx: 0,
            autocomplete_dismissed_query: None,
            spinner_tick: 0,
            sessions: Vec::new(),
            views: BTreeMap::new(),
            active_session_id: None,
            event_timestamps: HashMap::new(),
            session_created_at_ms: None,
            session_updated_at_ms: 0,
            show_session_modal: false,
            session_modal_idx: 0,
            sidebar_filter: String::new(),
            filtering_sidebar: false,
            show_diff_drawer: false,
            show_pty_drawer: false,
            last_opened_drawer: DrawerSlot::Diff,
            focus: PaneFocus::Input,
            active_approval: None,
            active_question: None,
            pending_full_access_confirm: false,
            modal_diff_scroll: 0,
            max_modal_diff_scroll: Cell::new(0),
            modal_guard_ticks: 0,
            post_modal_guard_ticks: 0,
            show_help: false,
            toast: None,
            input: String::new(),
            input_cursor: 0,
            input_history: Vec::new(),
            input_history_idx: None,
            input_history_draft: String::new(),
            next_paste_id: 1,
            collapsed_pastes: Vec::new(),
            should_quit: false,
            pty_dims: (16, 72),
            resolved_decisions: BTreeMap::new(),
            provisional_idempotent_pending: BTreeSet::new(),
            last_dispatched_approval: None,
        }
    }
}

impl TuiState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_active_session_running(&self) -> bool {
        self.active_summary()
            .is_some_and(|s| s.status == SessionStatus::Running)
    }

    pub fn set_workspace_root(&mut self, path: impl Into<PathBuf>) {
        let root = path.into();
        self.workspace_display = shorten_home_path(&root);
        self.git_branch_fallback = detect_git_head_branch(&root);
        self.workspace_files = scan_workspace_files(&root, 4_000);
        self.workspace_root = root;
    }

    pub fn ensure_workspace_files_loaded(&mut self) {
        if self.workspace_files.is_empty() {
            self.workspace_files = scan_workspace_files(&self.workspace_root, 4_000);
        }
    }

    pub fn active_palette(&self) -> TuiPalette {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        if no_color {
            return TuiPalette::from_theme(self.theme_mode, true);
        }
        if self.theme_mode == TuiThemeMode::Custom
            && let Some((_, pal)) = &self.custom_theme
        {
            return *pal;
        }
        TuiPalette::from_theme(self.theme_mode, false)
    }

    pub fn active_theme_status_tag(&self) -> &str {
        if self.theme_mode == TuiThemeMode::Custom
            && let Some((name, _)) = &self.custom_theme
        {
            return name.as_str();
        }
        self.theme_mode.status_tag()
    }

    pub fn spinner_glyph(&self) -> char {
        BRAILLE_SPINNER_FRAMES[self.spinner_tick % BRAILLE_SPINNER_FRAMES.len()]
    }

    pub fn cycle_permission_mode(&mut self) -> PermissionMode {
        let next = next_permission_mode(self.permission_mode);
        self.set_permission_mode_local(next);
        next
    }

    pub fn set_permission_mode_local(&mut self, mode: PermissionMode) {
        self.permission_mode = mode;
        if let Some(view) = self.active_view_mut() {
            view.permission_mode = mode;
        }
    }

    pub fn current_autocomplete(&self) -> Option<AutocompletePopup> {
        if self.focus != PaneFocus::Input
            || self.active_approval.is_some()
            || self.active_question.is_some()
            || self.show_session_modal
            || self.show_help
        {
            return None;
        }
        let pop = compute_autocomplete_with_models(
            &self.input,
            self.input_cursor,
            &self.workspace_files,
            self.locale,
            &self.available_models,
        )?;
        if self.autocomplete_dismissed_query.as_deref() == Some(pop.query.as_str()) {
            return None;
        }
        Some(pop)
    }

    pub fn accept_autocomplete_selection(&mut self) -> Option<(String, bool)> {
        let pop = self.current_autocomplete()?;
        if pop.items.is_empty() {
            return None;
        }
        let idx = self.autocomplete_idx.min(pop.items.len() - 1);
        let chosen = &pop.items[idx];
        let replacement = chosen.replacement.clone();
        let execute_now = chosen.execute_on_enter;
        let range = pop.replace_range;
        self.input.replace_range(range.clone(), &replacement);
        self.input_cursor = range.start + replacement.len();
        self.autocomplete_idx = 0;
        self.autocomplete_dismissed_query = None;
        Some((replacement, execute_now))
    }

    pub fn set_toast(&mut self, message: impl Into<String>, tone: ToastTone) {
        let is_positive = tone == ToastTone::Positive;
        self.toast = Some(ToastBanner {
            message: message.into(),
            is_positive,
            tone,
            ticks_remaining: 100,
        });
    }

    pub fn open_focus_targets(&self) -> Vec<PaneFocus> {
        let mut order = vec![PaneFocus::Input, PaneFocus::Transcript];
        if self.show_diff_drawer {
            order.push(PaneFocus::Diff);
        }
        if self.show_pty_drawer {
            order.push(PaneFocus::Pty);
        }
        order
    }

    pub fn cycle_focus_next(&mut self) {
        let order = self.open_focus_targets();
        let cur = order.iter().position(|f| *f == self.focus).unwrap_or(0);
        self.focus = order[(cur + 1) % order.len()];
    }

    pub fn cycle_focus_prev(&mut self) {
        let order = self.open_focus_targets();
        let cur = order.iter().position(|f| *f == self.focus).unwrap_or(0);
        self.focus = if cur == 0 {
            order[order.len() - 1]
        } else {
            order[cur - 1]
        };
    }

    pub fn toggle_session_modal(&mut self) {
        self.show_session_modal = !self.show_session_modal;
        self.filtering_sidebar = false;
        if self.show_session_modal {
            self.sync_session_modal_cursor();
        }
    }

    pub fn sync_session_modal_cursor(&mut self) {
        let visible = self.visible_sessions();
        if visible.is_empty() {
            self.session_modal_idx = 0;
            return;
        }
        if let Some(active) = &self.active_session_id
            && let Some(pos) = visible.iter().position(|(_, s)| &s.session_id == active)
        {
            self.session_modal_idx = pos;
        } else {
            self.session_modal_idx = self.session_modal_idx.min(visible.len() - 1);
        }
    }

    pub fn modal_next_session(&mut self) {
        let len = self.visible_sessions().len();
        if len == 0 {
            self.session_modal_idx = 0;
        } else {
            self.session_modal_idx = (self.session_modal_idx + 1) % len;
        }
    }

    pub fn modal_prev_session(&mut self) {
        let len = self.visible_sessions().len();
        if len == 0 {
            self.session_modal_idx = 0;
        } else if self.session_modal_idx == 0 {
            self.session_modal_idx = len - 1;
        } else {
            self.session_modal_idx = self.session_modal_idx.min(len - 1) - 1;
        }
    }

    pub fn confirm_session_modal_selection(&mut self) -> Option<SessionId> {
        let chosen = {
            let visible = self.visible_sessions();
            if visible.is_empty() {
                None
            } else {
                let idx = self.session_modal_idx.min(visible.len() - 1);
                Some(visible[idx].1.session_id.clone())
            }
        };
        self.show_session_modal = false;
        self.filtering_sidebar = false;
        self.focus = PaneFocus::Input;
        if let Some(sid) = &chosen {
            self.switch_active_session(sid.clone());
        }
        chosen
    }

    pub fn toggle_diff_drawer(&mut self) -> bool {
        self.show_diff_drawer = !self.show_diff_drawer;
        if self.show_diff_drawer {
            self.last_opened_drawer = DrawerSlot::Diff;
        } else if self.focus == PaneFocus::Diff {
            self.focus = PaneFocus::Input;
        }
        self.show_diff_drawer
    }

    pub fn toggle_pty_drawer(&mut self) -> bool {
        self.show_pty_drawer = !self.show_pty_drawer;
        if self.show_pty_drawer {
            self.last_opened_drawer = DrawerSlot::Pty;
            self.focus = PaneFocus::Pty;
        } else if self.focus == PaneFocus::Pty {
            self.focus = PaneFocus::Input;
        }
        self.show_pty_drawer
    }

    pub fn clear_active_transcript(&mut self) {
        if let Some(v) = self.active_view_mut() {
            v.messages.clear();
            v.flushed_scrollback_count = 0;
            v.transcript_scroll = 0;
            v.max_transcript_scroll.set(0);
        }
    }

    pub fn seed_demo_diff_and_branch(&mut self, sid: &SessionId, branch: &str, diff: &str) {
        if let Some(s) = self.sessions.iter_mut().find(|s| &s.session_id == sid)
            && s.branch.is_none()
        {
            s.branch = Some(branch.to_string());
        }
        let (r, c) = self.pty_dims;
        let view = self
            .views
            .entry(sid.clone())
            .or_insert_with(|| SessionViewProjection::with_pty_size(r, c));
        if view.diff_preview.is_empty() {
            view.diff_preview = diff.to_string();
        }
    }

    pub fn active_approval(&self) -> Option<&ApprovalRequest> {
        self.active_approval.as_ref()
    }

    fn promote_pending_approval(&mut self) {
        if self.active_approval.is_some() { return; }
        let next = self.active_session_id.as_ref()
            .and_then(|sid| self.views.get(sid))
            .and_then(|view| view.pending_approvals.values().next().cloned())
            .or_else(|| self.views.values().find_map(|view| view.pending_approvals.values().next().cloned()));
        if let Some(req) = next {
            self.active_approval = Some(req);
            self.modal_diff_scroll = 0;
            self.max_modal_diff_scroll.set(0);
        }
    }

    fn clear_pending_approvals_for_session(&mut self, sid: &SessionId) {
        if let Some(view) = self.views.get_mut(sid) {
            view.pending_approvals.clear();
            view.pending_questions.clear();
        }
        if self.active_approval.as_ref().is_some_and(|approval| &approval.session_id == sid) {
            self.active_approval = None;
            self.modal_diff_scroll = 0;
            self.post_modal_guard_ticks = 4;
        }
        if self.active_question.as_ref().is_some_and(|q| &q.request.session_id == sid) {
            self.active_question = None;
        }
        self.promote_pending_approval();
    }

    fn clear_stale_approval(&mut self) {
        let target = self.last_dispatched_approval.take().or_else(|| self.active_approval.as_ref().map(|approval| (approval.session_id.clone(), approval.approval_id.clone())));
        if let Some((sid, aid)) = target {
            if let Some(view) = self.views.get_mut(&sid) { view.pending_approvals.remove(&aid); }
            if self.active_approval.as_ref().is_some_and(|approval| approval.approval_id == aid) {
                self.active_approval = None;
                self.modal_diff_scroll = 0;
                self.post_modal_guard_ticks = 4;
            }
            self.promote_pending_approval();
        }
    }

    pub fn record_dispatched_approval(&mut self, session_id: SessionId, approval_id: ApprovalId) {
        self.last_dispatched_approval = Some((session_id, approval_id));
    }

    pub fn active_summary(&self) -> Option<&SessionSummary> {
        let sid = self.active_session_id.as_ref()?;
        self.sessions.iter().find(|s| &s.session_id == sid)
    }

    pub fn session_title(&self, sid: &SessionId) -> Option<&str> {
        self.sessions
            .iter()
            .find(|s| &s.session_id == sid)
            .map(|s| s.title.as_str())
    }

    pub fn active_view(&self) -> Option<&SessionViewProjection> {
        let sid = self.active_session_id.as_ref()?;
        self.views.get(sid)
    }

    pub fn active_view_mut(&mut self) -> Option<&mut SessionViewProjection> {
        let sid = self.active_session_id.clone()?;
        let (r, c) = self.pty_dims;
        Some(
            self.views
                .entry(sid)
                .or_insert_with(|| SessionViewProjection::with_pty_size(r, c)),
        )
    }

    pub fn unread_approval_count(&self, session_id: &SessionId) -> usize {
        self.views
            .get(session_id)
            .map(|v| v.pending_approvals.len())
            .unwrap_or(0)
    }

    pub fn total_unread_approvals(&self) -> usize {
        self.views.values().map(|v| v.pending_approvals.len()).sum()
    }

    pub fn visible_sessions(&self) -> Vec<(usize, &SessionSummary)> {
        if self.sidebar_filter.trim().is_empty() {
            return self.sessions.iter().enumerate().collect();
        }
        let mut matcher = Matcher::new(Config::DEFAULT);
        let pattern = Pattern::new(
            &self.sidebar_filter,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        let mut buf = Vec::new();
        let mut scored: Vec<(u32, usize, &SessionSummary)> = self
            .sessions
            .iter()
            .enumerate()
            .filter_map(|(idx, s)| {
                let hay = format!(
                    "{} {} {}",
                    s.title,
                    s.project_id,
                    s.branch.as_deref().unwrap_or("")
                );
                buf.clear();
                let u32_str = Utf32Str::new(&hay, &mut buf);
                pattern.score(u32_str, &mut matcher).map(|sc| (sc, idx, s))
            })
            .collect();
        scored.sort_by_key(|b| std::cmp::Reverse(b.0));
        scored.into_iter().map(|(_, idx, s)| (idx, s)).collect()
    }

    pub fn upsert_session_summary(&mut self, summary: SessionSummary) {
        let is_running = summary.status == SessionStatus::Running;
        if let Some(existing) = self
            .sessions
            .iter_mut()
            .find(|s| s.session_id == summary.session_id)
        {
            let prev_branch = existing.branch.clone();
            *existing = summary.clone();
            if existing.branch.is_none() {
                existing.branch = prev_branch;
            }
        } else {
            self.sessions.push(summary.clone());
        }
        let (r, c) = self.pty_dims;
        let default_mode = self.permission_mode;
        let view = self
            .views
            .entry(summary.session_id.clone())
            .or_insert_with(|| {
                let mut v = SessionViewProjection::with_pty_size(r, c);
                v.permission_mode = default_mode;
                v
            });
        if is_running {
            view.had_active_turn = true;
        }
        if self.active_session_id.is_none() {
            self.active_session_id = Some(summary.session_id);
        }
    }

    pub fn apply_tasks_and_subagents_responses(
        &mut self,
        bg_resp: ServerResponse,
        sub_resp: ServerResponse,
    ) {
        let tasks = match bg_resp {
            ServerResponse::BackgroundTaskList { tasks } => tasks,
            other => {
                self.apply_server_response(other);
                Vec::new()
            }
        };
        let runs = match sub_resp {
            ServerResponse::SubAgentList { runs } => runs,
            other => {
                self.apply_server_response(other);
                Vec::new()
            }
        };
        if let Some(v) = self.active_view_mut() {
            v.background_tasks = tasks.clone();
            v.subagent_runs = runs.clone();
            v.messages.push(TranscriptEntry::BackgroundTasksCard {
                tasks,
                subagents: runs,
            });
        }
    }

    pub fn apply_server_response(&mut self, resp: ServerResponse) {
        match resp {
            ServerResponse::ToolIconList { items } => {
                self.tool_icons = items.into_iter().collect();
            }
            ServerResponse::SessionList { sessions } => {
                for s in sessions {
                    self.upsert_session_summary(s);
                }
            }
            ServerResponse::SessionCreated { summary } => {
                let sid = summary.session_id.clone();
                self.upsert_session_summary(summary);
                self.switch_active_session(sid);
            }
            ServerResponse::SessionTimelineMeta {
                session_id,
                created_at_ms,
                updated_at_ms,
                event_timestamps,
            } if self.active_session_id.as_ref() == Some(&session_id) => {
                self.event_timestamps = event_timestamps
                    .into_iter()
                    .map(|timestamp| (timestamp.ledger_seq, timestamp.created_at_ms))
                    .collect();
                self.session_created_at_ms = (created_at_ms > 0).then_some(created_at_ms);
                self.session_updated_at_ms = updated_at_ms;
            }
            ServerResponse::SessionForked { summary, meta } => {
                let sid = summary.session_id.clone();
                self.upsert_session_summary(summary);
                if let Some(v) = self.views.get_mut(&sid) {
                    v.permission_mode = meta.permission_mode;
                }
                self.switch_active_session(sid);
                let msg = match self.locale {
                    TuiLocale::ZhCn => "✓ 已分叉并切换至新会话".to_string(),
                    TuiLocale::EnUs => "✓ Forked and attached to new session".to_string(),
                };
                self.set_toast(msg, ToastTone::Positive);
            }
            ServerResponse::Attached {
                summary,
                missed_events,
            } => {
                let sid = summary.session_id.clone();
                self.upsert_session_summary(summary);
                self.active_session_id = Some(sid.clone());
                for ev in missed_events {
                    self.apply_semantic_event_inner(ev, true);
                }
                self.switch_active_session(sid);
            }
            ServerResponse::CommandApplied { new_state_rev, .. } => {
                self.last_dispatched_approval = None;
                if let Some(active_sid) = self.active_session_id.clone()
                    && let Some(s) = self
                        .sessions
                        .iter_mut()
                        .find(|s| s.session_id == active_sid)
                {
                    s.state_rev = s.state_rev.max(new_state_rev);
                }
            }
            ServerResponse::TurnCancelAck {
                cancelled,
                new_state_rev,
                ..
            } => {
                self.ctrl_c_interrupt_pending = false;
                if let Some(active_sid) = self.active_session_id.clone() {
                    if let Some(s) = self
                        .sessions
                        .iter_mut()
                        .find(|s| s.session_id == active_sid)
                    {
                        s.state_rev = s.state_rev.max(new_state_rev);
                        if cancelled {
                            s.status = SessionStatus::Idle;
                        }
                    }
                    if cancelled && let Some(v) = self.views.get_mut(&active_sid) {
                        v.had_active_turn = false;
                    }
                }
            }
            ServerResponse::SideQuestionAnswer {
                question,
                answer,
                model_id,
                ledger_mutated,
                ..
            } => {
                if let Some(v) = self.active_view_mut() {
                    v.messages.push(TranscriptEntry::SideQuestionCard {
                        question,
                        answer,
                        model_id,
                        ledger_mutated,
                    });
                }
            }
            ServerResponse::ContextBudgetReport { breakdown } => {
                if let Some(v) = self.active_view_mut() {
                    v.context_breakdown = Some(breakdown.clone());
                    v.messages
                        .push(TranscriptEntry::ContextBudgetCard(breakdown));
                }
            }
            ServerResponse::SessionCostReport { cost } => {
                if let Some(v) = self.active_view_mut() {
                    v.session_cost = Some(cost.clone());
                    v.messages.push(TranscriptEntry::SessionCostCard(cost));
                }
            }
            ServerResponse::SessionCompactedReport {
                epoch,
                compacted_through_ledger_seq,
                summary_preview,
                tokens_before,
                tokens_after,
            } => {
                let toast = match self.locale {
                    TuiLocale::ZhCn => {
                        format!("✓ 上下文已压缩 ({tokens_before} -> {tokens_after} tok)")
                    }
                    TuiLocale::EnUs => {
                        format!("✓ Session compacted ({tokens_before} -> {tokens_after} tok)")
                    }
                };
                self.set_toast(toast, ToastTone::Positive);
                if let Some(v) = self.active_view_mut() {
                    v.messages.push(TranscriptEntry::CompactionCard {
                        epoch,
                        compacted_through_ledger_seq,
                        summary_preview,
                        tokens_before,
                        tokens_after,
                    });
                }
            }
            ServerResponse::SessionModelSwitchedReport {
                previous_model,
                new_model,
                reasoning_effort,
                auto_compacted,
                breakdown,
            } => {
                self.model_slot = new_model.clone();
                if let Some(v) = self.active_view_mut() {
                    v.context_breakdown = Some(breakdown);
                    v.messages.push(TranscriptEntry::ModelSwitchedCard {
                        previous_model,
                        new_model,
                        reasoning_effort,
                        auto_compacted,
                    });
                }
            }
            ServerResponse::AvailableModels { items, source, .. } => {
                self.available_models = items.clone();
                let mut grouped = BTreeSet::new();
                for item in &items { grouped.insert(item.owned_by.clone().unwrap_or_else(|| item.provider.clone())); }
                self.set_toast(format!("Loaded {} models from {source} ({} groups)", items.len(), grouped.len()), ToastTone::Positive);
                if let Some(v) = self.active_view_mut() {
                    let preview = items.iter().take(12).map(|m| m.model_id.clone()).collect::<Vec<_>>().join(", ");
                    v.messages.push(TranscriptEntry::Milestone(format!("Models ({source}): {preview}")));
                }
            }
            ServerResponse::QueuedPromptList { items } => {
                if let Some(v) = self.active_view_mut() {
                    v.queued_prompts = items.clone();
                    v.messages
                        .push(TranscriptEntry::QueueSnapshotCard { items });
                }
            }
            ServerResponse::AnnotationList { annotations } => {
                if let Some(v) = self.active_view_mut() {
                    v.annotations = annotations.clone();
                    v.messages
                        .push(TranscriptEntry::AnnotationsCard { annotations });
                }
            }
            ServerResponse::AnnotationUpserted { annotation, .. } => {
                let toast = match self.locale {
                    TuiLocale::ZhCn => format!("📌 已保存权重约束 [w={:.1}]", annotation.weight),
                    TuiLocale::EnUs => format!("📌 Saved annotation [w={:.1}]", annotation.weight),
                };
                self.set_toast(toast, ToastTone::Positive);
                if let Some(v) = self.active_view_mut() {
                    if let Some(existing) = v
                        .annotations
                        .iter_mut()
                        .find(|a| a.annotation_id == annotation.annotation_id)
                    {
                        *existing = annotation.clone();
                    } else {
                        v.annotations.push(annotation.clone());
                    }
                    let snap = v.annotations.clone();
                    v.messages
                        .push(TranscriptEntry::AnnotationsCard { annotations: snap });
                }
            }
            ServerResponse::SessionPlanReport { plan, steps } => {
                if let Some(v) = self.active_view_mut() {
                    if !steps.is_empty() {
                        v.todo_steps = steps.clone();
                    }
                    if let Some(p) = plan {
                        v.active_plan = Some(p.clone());
                        v.messages.push(TranscriptEntry::PlanCard(p));
                    } else if !steps.is_empty() {
                        v.messages
                            .push(TranscriptEntry::TodoChecklistCard { steps });
                    }
                }
            }
            ServerResponse::GoalStatusReport { goal } => {
                let loc = self.locale;
                if let Some(v) = self.active_view_mut() {
                    v.active_goal = goal.clone();
                    if let Some(g) = goal {
                        v.messages.push(TranscriptEntry::GoalProgressCard(g));
                    } else {
                        let txt = match loc {
                            TuiLocale::ZhCn => "⏹ 已停止自主目标循环".to_string(),
                            TuiLocale::EnUs => "⏹ Autonomous goal loop stopped".to_string(),
                        };
                        v.messages.push(TranscriptEntry::Milestone(txt));
                    }
                }
            }
            ServerResponse::TurnRewoundReport {
                target_ledger_seq,
                scope,
                restored_files,
            } => {
                let msg = match self.locale {
                    TuiLocale::ZhCn => format!(
                        "↶ 已撤销上一回合至 seq#{target_ledger_seq}（恢复 {} 个文件）",
                        restored_files.len()
                    ),
                    TuiLocale::EnUs => format!(
                        "↶ Rewound turn to seq#{target_ledger_seq} ({} files restored)",
                        restored_files.len()
                    ),
                };
                self.set_toast(msg, ToastTone::Positive);
                if let Some(v) = self.active_view_mut() {
                    v.messages.push(TranscriptEntry::TurnRewoundCard {
                        target_ledger_seq,
                        scope,
                        restored_files,
                    });
                }
            }
            ServerResponse::SkillCatalog { skills } => {
                if let Some(v) = self.active_view_mut() {
                    v.messages
                        .push(TranscriptEntry::SkillCatalogCard { skills });
                }
            }
            ServerResponse::SkillInvoked {
                skill_id,
                name,
                allowed_tools,
            } => {
                let msg = match self.locale {
                    TuiLocale::ZhCn => format!("✦ 技能 `{name}` 已激活"),
                    TuiLocale::EnUs => format!("✦ Activated skill `{name}`"),
                };
                self.set_toast(msg, ToastTone::Positive);
                if let Some(v) = self.active_view_mut() {
                    if !v.active_skills.contains(&skill_id) {
                        v.active_skills.push(skill_id.clone());
                    }
                    v.messages.push(TranscriptEntry::SkillActivatedCard {
                        skill_id,
                        name,
                        allowed_tools,
                    });
                }
            }
            ServerResponse::BackgroundTaskList { tasks } => {
                if let Some(v) = self.active_view_mut() {
                    v.background_tasks = tasks.clone();
                    let subagents = v.subagent_runs.clone();
                    v.messages
                        .push(TranscriptEntry::BackgroundTasksCard { tasks, subagents });
                }
            }
            ServerResponse::BackgroundTaskOutput { task } => {
                if let Some(v) = self.active_view_mut() {
                    if let Some(ex) = v
                        .background_tasks
                        .iter_mut()
                        .find(|t| t.task_id == task.task_id)
                    {
                        *ex = task.clone();
                    } else {
                        v.background_tasks.push(task.clone());
                    }
                    v.messages.push(TranscriptEntry::BackgroundTasksCard {
                        tasks: vec![task],
                        subagents: Vec::new(),
                    });
                }
            }
            ServerResponse::SubAgentList { runs } => {
                if let Some(v) = self.active_view_mut() {
                    v.subagent_runs = runs.clone();
                    let tasks = v.background_tasks.clone();
                    v.messages.push(TranscriptEntry::BackgroundTasksCard {
                        tasks,
                        subagents: runs,
                    });
                }
            }
            ServerResponse::ComputerUseStopped {
                released_leases,
                canceled_ops,
                note,
            } => {
                self.rwi_active = false;
                self.rwi_hud_active = false;
                self.rwi_active_leases.clear();
                let banner = match self.locale {
                    TuiLocale::ZhCn => format!(
                        "🛑 RWI 紧急停止完成：释放 {released_leases} 个租约 · 取消 {canceled_ops} 个操作"
                    ),
                    TuiLocale::EnUs => format!(
                        "🛑 RWI Emergency Stop: released {released_leases} leases · canceled {canceled_ops} ops"
                    ),
                };
                self.set_toast(banner, ToastTone::Danger);
                if let Some(v) = self.active_view_mut() {
                    v.messages.push(TranscriptEntry::ComputerUseStatusCard {
                        active_leases: Vec::new(),
                        hud_active: false,
                        last_action: Some(format!(
                            "emergency_stop (released={released_leases}, canceled={canceled_ops}: {note})"
                        )),
                    });
                }
            }
            ServerResponse::ConfigValue {
                key,
                value,
                current_revision,
                ..
            } => {
                self.config_revision = current_revision.max(1);
                if let Some(s) = value.as_str() {
                    match key.as_str() {
                        "ui.language" => {
                            if let Some(loc) = TuiLocale::from_config_str(s) {
                                self.locale = loc;
                            }
                        }
                        "ui.theme" | "ui.theme_preset" => {
                            if let Some(tm) = TuiThemeMode::from_config_str(s)
                                && (key == "ui.theme_preset"
                                    || tm == TuiThemeMode::Auto
                                    || tm == TuiThemeMode::Light
                                    || self.theme_mode == TuiThemeMode::Auto
                                    || self.theme_mode == TuiThemeMode::Light)
                            {
                                self.theme_mode = tm;
                                self.custom_theme = None;
                            }
                        }
                        "permissions.default_mode" => {
                            if let Some(pm) = parse_permission_mode_str(s) {
                                self.set_permission_mode_local(pm);
                            }
                        }
                        "routing.session_primary" | "routing.role.session_primary"
                            if !s.trim().is_empty() =>
                        {
                            self.model_slot = s.trim().to_string();
                        }
                        _ => {}
                    }
                }
            }
            ServerResponse::ComputerUseStatusReport { status } => {
                self.rwi_active_leases = status.active_leases.clone();
                self.rwi_active = status.rwi_agent_running || !status.active_leases.is_empty();
            }
            ServerResponse::DiffBatchRolledBack {
                batch_id,
                restored_files,
            } => {
                let text = match self.locale {
                    TuiLocale::ZhCn => format!(
                        "✓ 已回滚补丁批次 {batch_id}（恢复 {} 个文件）",
                        restored_files.len()
                    ),
                    TuiLocale::EnUs => format!(
                        "✓ Rolled back diff batch {batch_id} ({} files restored)",
                        restored_files.len()
                    ),
                };
                self.set_toast(text.clone(), ToastTone::Positive);
                if let Some(v) = self.active_view_mut() {
                    v.messages.push(TranscriptEntry::Milestone(text));
                }
            }
            ServerResponse::ProviderHealthReport {
                entries,
                total_cost_usd,
            } => {
                let summary = if entries.is_empty() {
                    match self.locale {
                        TuiLocale::ZhCn => format!(
                            "Provider 健康状态：当前槽位 `{}` 就绪 · 累计 ${total_cost_usd:.4}",
                            self.model_slot
                        ),
                        TuiLocale::EnUs => format!(
                            "Provider health: active slot `{}` healthy · total ${total_cost_usd:.4}",
                            self.model_slot
                        ),
                    }
                } else {
                    let parts: Vec<String> = entries
                        .iter()
                        .map(|e| {
                            let st = if e.healthy && !e.in_cooldown {
                                "✓"
                            } else {
                                "⚠"
                            };
                            format!("{st} {} ({} req)", e.model_id, e.total_requests)
                        })
                        .collect();
                    format!(
                        "Provider Health (${total_cost_usd:.4}): {}",
                        parts.join(" · ")
                    )
                };
                if let Some(v) = self.active_view_mut() {
                    v.messages.push(TranscriptEntry::Milestone(summary));
                }
            }
            ServerResponse::RagQueryResults { hits, provider } => {
                let msg = if hits.is_empty() {
                    match self.locale {
                        TuiLocale::ZhCn => format!("RAG 检索 [{provider}]：未命中匹配切片"),
                        TuiLocale::EnUs => format!("RAG search [{provider}]: 0 matching chunks"),
                    }
                } else {
                    let mut md = format!("### RAG Results ({provider})\n\n");
                    for h in hits.iter().take(5) {
                        md.push_str(&format!(
                            "- **{}** (score `{:.2}`): {}\n",
                            h.source_path,
                            h.score,
                            h.snippet.replace('\n', " ")
                        ));
                    }
                    md
                };
                if let Some(v) = self.active_view_mut() {
                    v.messages.push(TranscriptEntry::Assistant {
                        text: msg,
                        streaming: false,
                    });
                }
            }
            ServerResponse::WebSearchResults { results, provider } => {
                let msg = if results.is_empty() {
                    match self.locale {
                        TuiLocale::ZhCn => format!("联网检索 [{provider}]：暂无结果"),
                        TuiLocale::EnUs => format!("Web search [{provider}]: no results"),
                    }
                } else {
                    let mut md = format!("### Web Search ({provider})\n\n");
                    for r in results.iter().take(5) {
                        md.push_str(&format!(
                            "- [{}]({}) — {}\n",
                            r.title,
                            r.url,
                            r.snippet.replace('\n', " ")
                        ));
                    }
                    md
                };
                if let Some(v) = self.active_view_mut() {
                    v.messages.push(TranscriptEntry::Assistant {
                        text: msg,
                        streaming: false,
                    });
                }
            }
            ServerResponse::SessionPtySpawned { session_id, pty_id } => {
                let (r, c) = self.pty_dims;
                let view = self
                    .views
                    .entry(session_id)
                    .or_insert_with(|| SessionViewProjection::with_pty_size(r, c));
                view.active_pty_id = Some(pty_id);
            }
            ServerResponse::ArtifactList { artifacts } => {
                let loc = self.locale;
                if let Some(v) = self.active_view_mut() {
                    if artifacts.is_empty() {
                        let empty = match loc {
                            TuiLocale::ZhCn => "当前会话暂无已发布 Artifact".to_string(),
                            TuiLocale::EnUs => {
                                "No published artifacts in current session".to_string()
                            }
                        };
                        v.messages.push(TranscriptEntry::Milestone(empty));
                    } else {
                        for a in artifacts {
                            v.messages.push(TranscriptEntry::ArtifactPill(a));
                        }
                    }
                }
            }
            ServerResponse::PermissionRuleList { rules } => {
                let msg = if rules.is_empty() {
                    match self.locale {
                        TuiLocale::ZhCn => {
                            "权限规则表：当前无自定义持久化规则（使用会话模式默认策略）".to_string()
                        }
                        TuiLocale::EnUs => {
                            "Permission rules: 0 custom rules configured".to_string()
                        }
                    }
                } else {
                    let items: Vec<String> = rules
                        .iter()
                        .map(|r| {
                            format!(
                                "{} -> {} ({})",
                                r.tool_pattern,
                                self.locale.permission_decision_label(r.decision),
                                r.scope
                            )
                        })
                        .collect();
                    format!("Permission rules: {}", items.join(" · "))
                };
                if let Some(v) = self.active_view_mut() {
                    v.messages.push(TranscriptEntry::Milestone(msg));
                }
            }
            ServerResponse::AlreadyResolvedIdempotent {
                current_state_rev,
                resolved_by,
                ..
            } => {
                let target_pair = self.last_dispatched_approval.take().or_else(|| {
                    self.active_approval
                        .as_ref()
                        .map(|a| (a.session_id.clone(), a.approval_id.clone()))
                });

                if let Some((target_sid, target_aid)) = target_pair {
                    let mut remaining_empty = true;
                    let mut had_turn = false;
                    if let Some(view) = self.views.get_mut(&target_sid) {
                        view.pending_approvals.remove(&target_aid);
                        remaining_empty = view.pending_approvals.is_empty();
                        had_turn = view.had_active_turn;
                    }
                    if let Some(s) = self
                        .sessions
                        .iter_mut()
                        .find(|s| s.session_id == target_sid)
                    {
                        s.state_rev = s.state_rev.max(current_state_rev);
                        if remaining_empty {
                            s.status = if had_turn {
                                SessionStatus::Running
                            } else {
                                SessionStatus::Idle
                            };
                        }
                    }
                    if self
                        .active_approval
                        .as_ref()
                        .is_some_and(|a| a.approval_id == target_aid)
                    {
                        self.active_approval = None;
                        self.modal_diff_scroll = 0;
                        self.post_modal_guard_ticks = 4;
                    }
                    if self.active_approval.is_none()
                        && let Some(active_sid) = &self.active_session_id
                        && let Some(view) = self.views.get(active_sid)
                        && let Some(next_req) = view.pending_approvals.values().next().cloned()
                    {
                        self.active_approval = Some(next_req);
                    }

                    if let Some((known_decision, known_by)) =
                        self.resolved_decisions.get(&target_aid).cloned()
                    {
                        let approved = !matches!(known_decision, ApprovalDecision::Deny);
                        let msg = if approved {
                            format!("✓ Approved on {known_by}")
                        } else {
                            format!("✗ Denied on {known_by}")
                        };
                        self.toast = Some(ToastBanner {
                            message: msg,
                            is_positive: approved,
                            tone: if approved {
                                ToastTone::Positive
                            } else {
                                ToastTone::Danger
                            },
                            ticks_remaining: 120,
                        });
                    } else {
                        self.provisional_idempotent_pending
                            .insert(target_aid.clone());
                        let msg = match self.locale {
                            TuiLocale::ZhCn => format!("↻ 已处理 ({resolved_by}，同步中…)"),
                            TuiLocale::EnUs => format!("↻ Resolved on {resolved_by} (syncing…)"),
                        };
                        self.toast = Some(ToastBanner {
                            message: msg.clone(),
                            is_positive: false,
                            tone: ToastTone::Neutral,
                            ticks_remaining: 120,
                        });
                        if let Some(view) = self.views.get_mut(&target_sid) {
                            view.messages
                                .push(TranscriptEntry::ApprovalResolutionNotice {
                                    approval_id: target_aid,
                                    message: msg,
                                    tone: ToastTone::Neutral,
                                });
                        }
                    }
                }
            }
            ServerResponse::Error { code, message } => {
                if code == "APPROVAL_NOT_FOUND" || code == "ERR_APPROVAL_NOT_FOUND" {
                    self.clear_stale_approval();
                } else {
                    self.last_dispatched_approval = None;
                }
                self.toast = Some(ToastBanner {
                    message: format!("! [{code}] {message}"),
                    is_positive: false,
                    tone: ToastTone::Danger,
                    ticks_remaining: 100,
                });
            }
            ServerResponse::HelloAck { .. } => {}
            _ => {}
        }
    }

    pub fn apply_stream_item(&mut self, item: ClientStreamItem) {
        match item {
            ClientStreamItem::ConnectionChanged(st) => {
                self.connection = st;
            }
            ClientStreamItem::Semantic(ev) => {
                self.apply_semantic_event(ev);
            }
            ClientStreamItem::TokenDelta(tok) => {
                self.apply_token_delta(tok);
            }
            ClientStreamItem::PtyOutput(pty) => {
                self.apply_pty_output(pty);
            }
            ClientStreamItem::Telemetry(tel) => {
                let target = tel
                    .session_id
                    .clone()
                    .or_else(|| self.active_session_id.clone());
                if let Some(sid) = target {
                    let (r, c) = self.pty_dims;
                    let view = self
                        .views
                        .entry(sid)
                        .or_insert_with(|| SessionViewProjection::with_pty_size(r, c));
                    view.telemetry = tel;
                }
            }
        }
    }

    pub fn apply_semantic_event(&mut self, ev: SemanticEvent) {
        self.apply_semantic_event_inner(ev, false);
    }

    fn apply_semantic_event_inner(&mut self, ev: SemanticEvent, is_replay: bool) {
        if let SemanticEventPayload::StreamLagged { skipped } = ev.payload {
            if !is_replay
                && (ev.session_id.0.is_empty()
                    || self.active_session_id.as_ref() == Some(&ev.session_id))
            {
                let msg = match self.locale {
                    TuiLocale::ZhCn => format!("⟳ 检测到事件流滞后（跳过 {skipped} 条），正在同步"),
                    TuiLocale::EnUs => format!("⟳ Stream lagged ({skipped} skipped); resyncing"),
                };
                self.set_toast(msg, ToastTone::Neutral);
            }
            return;
        }
        let sid = ev.session_id.clone();
        if self.active_session_id.as_ref() == Some(&sid) && !is_replay {
            self.event_timestamps.entry(ev.ledger_seq).or_insert_with(now_ms);
        }
        if !self.sessions.iter().any(|s| s.session_id == sid) {
            self.upsert_session_summary(SessionSummary {
                session_id: sid.clone(),
                project_id: nexus_types::ProjectId("prj_workspace".into()),
                title: "Session".into(),
                worktree_path: None,
                branch: None,
                status: SessionStatus::Idle,
                state_rev: ev.state_rev,
                last_ledger_seq: ev.ledger_seq,
                last_stream_seq: 0,
                updated_at_ms: 0,
            });
        }

        if let Some(summary) = self.sessions.iter_mut().find(|s| s.session_id == sid) {
            summary.state_rev = summary.state_rev.max(ev.state_rev);
            summary.last_ledger_seq = summary.last_ledger_seq.max(ev.ledger_seq);
        }

        let is_active_session = self.active_session_id.as_ref() == Some(&sid);
        let (r, c) = self.pty_dims;
        let locale = self.locale;
        if ev.ledger_seq > 0
            && !self
                .views
                .entry(sid.clone())
                .or_insert_with(|| SessionViewProjection::with_pty_size(r, c))
                .seen_ledger_seqs
                .insert(ev.ledger_seq)
        {
            return;
        }
        if matches!(&ev.payload, SemanticEventPayload::TurnCompleted { .. } | SemanticEventPayload::TurnCancelled { .. } | SemanticEventPayload::TurnFailed { .. }) {
            self.clear_pending_approvals_for_session(&sid);
        }
        let view = self
            .views
            .entry(sid.clone())
            .or_insert_with(|| SessionViewProjection::with_pty_size(r, c));

        // Exhaustive match over ALL V2 + V3 `SemanticEventPayload` variants (zero wildcard!).
        match ev.payload {
            SemanticEventPayload::SessionCreated { title } => {
                if let Some(summary) = self.sessions.iter_mut().find(|s| s.session_id == sid) {
                    summary.title = title.clone();
                }
                view.messages.push(TranscriptEntry::SemanticMilestone(
                    SemanticMilestone::SessionCreated { title },
                ));
            }
            SemanticEventPayload::UserPromptCommitted { prompt } => {
                self.ctrl_c_interrupt_pending = false;
                view.had_active_turn = true;
                if let Some(summary) = self.sessions.iter_mut().find(|s| s.session_id == sid) {
                    summary.status = SessionStatus::Running;
                }
                view.telemetry.node_status = GraphNodeStatus::Running;
                view.telemetry.metrics.input_tokens += (prompt.len().max(1) as u64).div_ceil(4);
                let msg_idx = view.messages.len();
                view.messages.push(TranscriptEntry::UserPrompt(prompt));
                view.message_ledger_seqs.insert(msg_idx, ev.ledger_seq);
            }
            SemanticEventPayload::ApprovalPending { mut request } => {
                if let Some(summary) = self.sessions.iter_mut().find(|s| s.session_id == sid) {
                    if summary.status == SessionStatus::Running {
                        view.had_active_turn = true;
                    }
                    summary.status = SessionStatus::InterruptedAwaitingApproval;
                }
                if request.diff_preview.is_none() {
                    request.diff_preview = Some(synthesize_approval_diff(&request));
                }
                if let Some(diff) = &request.diff_preview {
                    view.diff_preview = diff.clone();
                }
                view.telemetry.node_status = GraphNodeStatus::Interrupted;
                view.telemetry.metrics.policy_intercept_l1_count += 1;
                view.pending_approvals
                    .insert(request.approval_id.clone(), request.clone());
                view.messages.push(TranscriptEntry::SemanticMilestone(
                    SemanticMilestone::ApprovalPending {
                        title: request.title.clone(),
                        summary: request.summary.clone(),
                    },
                ));
                if is_active_session && self.active_approval.is_none() {
                    self.active_approval = Some(request);
                    self.modal_diff_scroll = 0;
                    self.max_modal_diff_scroll.set(0);
                    if self.focus == PaneFocus::Input && !self.input.is_empty() {
                        self.modal_guard_ticks = 3;
                    }
                }
            }
            SemanticEventPayload::ApprovalResolved {
                approval_id,
                decision,
                resolved_by,
            } => {
                self.resolved_decisions
                    .insert(approval_id.clone(), (decision, resolved_by.clone()));
                view.pending_approvals.remove(&approval_id);
                let no_more_pending = view.pending_approvals.is_empty();
                let had_turn = view.had_active_turn;

                if let Some(summary) = self.sessions.iter_mut().find(|s| s.session_id == sid) {
                    summary.status = if !no_more_pending {
                        SessionStatus::InterruptedAwaitingApproval
                    } else if had_turn {
                        SessionStatus::Running
                    } else {
                        SessionStatus::Idle
                    };
                }
                if no_more_pending && had_turn {
                    view.telemetry.node_status = GraphNodeStatus::Running;
                }

                let approved = !matches!(decision, ApprovalDecision::Deny);
                let tone = if approved {
                    ToastTone::Positive
                } else {
                    ToastTone::Danger
                };
                let msg = if approved {
                    format!("✓ Approved on {resolved_by}")
                } else {
                    format!("✗ Denied on {resolved_by}")
                };

                let was_provisional = self.provisional_idempotent_pending.remove(&approval_id);
                if was_provisional {
                    for entry in view.messages.iter_mut().rev() {
                        if let TranscriptEntry::ApprovalResolutionNotice {
                            approval_id: aid,
                            message,
                            tone: entry_tone,
                        } = entry
                            && *aid == approval_id
                        {
                            *message = msg.clone();
                            *entry_tone = tone;
                            break;
                        }
                    }
                } else {
                    view.messages
                        .push(TranscriptEntry::ApprovalResolutionNotice {
                            approval_id: approval_id.clone(),
                            message: msg.clone(),
                            tone,
                        });
                }

                if self
                    .active_approval
                    .as_ref()
                    .is_some_and(|a| a.approval_id == approval_id)
                {
                    self.active_approval = None;
                    self.modal_diff_scroll = 0;
                    self.post_modal_guard_ticks = 4;
                }

                if self.active_approval.is_none()
                    && is_active_session
                    && let Some(next_req) = view.pending_approvals.values().next().cloned()
                {
                    self.active_approval = Some(next_req);
                    self.modal_diff_scroll = 0;
                }

                if !is_replay || was_provisional {
                    self.toast = Some(ToastBanner {
                        message: msg,
                        is_positive: approved,
                        tone,
                        ticks_remaining: 120,
                    });
                }
            }
            SemanticEventPayload::TurnCompleted { summary, .. } => {
                self.ctrl_c_interrupt_pending = false;
                view.had_active_turn = false;
                if let Some(s) = self.sessions.iter_mut().find(|s| s.session_id == sid) {
                    s.status = SessionStatus::Completed;
                }
                for m in &mut view.messages {
                    match m {
                        TranscriptEntry::Reasoning { streaming, .. }
                        | TranscriptEntry::Assistant { streaming, .. } => *streaming = false,
                        _ => {}
                    }
                }
                view.telemetry.node_status = GraphNodeStatus::Completed;
                view.messages.push(TranscriptEntry::SemanticMilestone(
                    SemanticMilestone::TurnCompleted { summary },
                ));
            }
            SemanticEventPayload::ReasoningSegment { text, .. } => {
                let mut merged = false;
                if let Some(TranscriptEntry::Reasoning { text: current, streaming }) = view.messages.last_mut()
                    && *streaming
                {
                    *current = text.clone();
                    *streaming = false;
                    merged = true;
                }
                if !merged && !text.trim().is_empty() {
                    view.messages.push(TranscriptEntry::Reasoning { text, streaming: false });
                }
            }
            SemanticEventPayload::AssistantSegment { text, .. } => {
                let mut merged = false;
                if let Some(TranscriptEntry::Assistant { text: current, streaming }) = view.messages.last_mut()
                    && *streaming
                {
                    *current = text.clone();
                    *streaming = false;
                    let msg_idx = view.messages.len() - 1;
                    view.message_ledger_seqs.entry(msg_idx).or_insert(ev.ledger_seq);
                    merged = true;
                }
                if !merged && !text.trim().is_empty() {
                    let msg_idx = view.messages.len();
                    view.messages.push(TranscriptEntry::Assistant { text, streaming: false });
                    view.message_ledger_seqs.insert(msg_idx, ev.ledger_seq);
                }
            }
            SemanticEventPayload::HtmlCardRendered { .. } => {}
            SemanticEventPayload::ObserverIntervention { .. } | SemanticEventPayload::StreamStalled { .. } => {}
            SemanticEventPayload::ToolCallObserved { trace } => {
                let mut trace = trace;
                if tool_call_is_failed(&trace) && matches!(trace.status, ToolCallStatus::Succeeded) {
                    trace.status = ToolCallStatus::Failed;
                }
                let mut updated_in_place = false;
                for (idx, entry) in view.messages.iter_mut().enumerate().rev() {
                    if idx < view.flushed_scrollback_count {
                        break;
                    }
                    if let TranscriptEntry::ToolCall(existing) = entry
                        && existing.call_id == trace.call_id
                    {
                        *existing = trace.clone();
                        updated_in_place = true;
                        break;
                    }
                }
                if !updated_in_place {
                    for m in view.messages.iter_mut().rev().take(2) {
                        if let TranscriptEntry::Reasoning { streaming, .. }
                        | TranscriptEntry::Assistant { streaming, .. } = m
                        {
                            *streaming = false;
                        }
                    }
                    view.messages.push(TranscriptEntry::ToolCall(trace));
                }
            }
            SemanticEventPayload::UserQuestionPending { request } => {
                let qid = request.question_id.clone();
                let title = request.title.clone();
                view.pending_questions.insert(qid.clone(), request.clone());
                view.messages.push(TranscriptEntry::UserQuestionTrace {
                    question_id: qid,
                    title,
                    answered_summary: None,
                });
                if is_active_session && self.active_question.is_none() {
                    self.active_question = Some(ActiveQuestionCard::new(request));
                }
            }
            SemanticEventPayload::UserQuestionAnswered {
                question_id,
                answers,
                ..
            } => {
                view.pending_questions.remove(&question_id);
                let summary_str = summarize_question_answers(&answers);
                for entry in view.messages.iter_mut().rev() {
                    if let TranscriptEntry::UserQuestionTrace {
                        question_id: qid,
                        answered_summary,
                        ..
                    } = entry
                        && *qid == question_id
                    {
                        *answered_summary = Some(summary_str.clone());
                        break;
                    }
                }
                if self
                    .active_question
                    .as_ref()
                    .is_some_and(|q| q.request.question_id == question_id)
                {
                    self.active_question = None;
                }
                if self.active_question.is_none()
                    && is_active_session
                    && let Some(next_q) = view.pending_questions.values().next().cloned()
                {
                    self.active_question = Some(ActiveQuestionCard::new(next_q));
                }
            }
            SemanticEventPayload::GraphNodeTransition {
                node,
                status,
                attempt,
                detail,
            } => {
                view.telemetry.node_status = status;
                view.telemetry.current_node = node.clone();
                let mut merged = false;
                for (idx, entry) in view.messages.iter_mut().enumerate().rev() {
                    if idx < view.flushed_scrollback_count {
                        break;
                    }
                    if matches!(entry, TranscriptEntry::UserPrompt(_)) {
                        break;
                    }
                    if let TranscriptEntry::GraphProgress {
                        steps,
                        detail: existing_detail,
                    } = entry
                    {
                        if let Some(step) = steps.iter_mut().find(|s| s.node == node) {
                            step.status = status;
                            step.attempt = attempt;
                        } else {
                            steps.push(GraphStepItem {
                                node: node.clone(),
                                status,
                                attempt,
                            });
                        }
                        if detail.is_some() {
                            *existing_detail = detail.clone();
                        }
                        merged = true;
                        break;
                    }
                }
                if !merged {
                    view.messages.push(TranscriptEntry::GraphProgress {
                        steps: vec![GraphStepItem {
                            node,
                            status,
                            attempt,
                        }],
                        detail,
                    });
                }
            }
            SemanticEventPayload::SubAgentSpawned {
                run_id,
                role,
                objective,
            } => {
                view.messages
                    .push(TranscriptEntry::SubAgentCard(SubAgentCardData {
                        run_id,
                        role,
                        objective,
                        finished: false,
                        succeeded: false,
                        summary: String::new(),
                        duration_ms: 0,
                    }));
            }
            SemanticEventPayload::SubAgentCompleted {
                run_id,
                succeeded,
                summary,
                duration_ms,
            } => {
                let mut updated = false;
                for (idx, entry) in view.messages.iter_mut().enumerate().rev() {
                    if idx < view.flushed_scrollback_count {
                        break;
                    }
                    if let TranscriptEntry::SubAgentCard(card) = entry
                        && card.run_id == run_id
                    {
                        card.finished = true;
                        card.succeeded = succeeded;
                        card.summary = summary.clone();
                        card.duration_ms = duration_ms;
                        updated = true;
                        break;
                    }
                }
                if !updated {
                    view.messages
                        .push(TranscriptEntry::SubAgentCard(SubAgentCardData {
                            run_id,
                            role: ModelRole::SubagentExplore,
                            objective: summary.clone(),
                            finished: true,
                            succeeded,
                            summary,
                            duration_ms,
                        }));
                }
            }
            SemanticEventPayload::StagedDiffBatch { batch } => {
                view.latest_diff_batch_id = Some(batch.batch_id.clone());
                let combined_diff = batch
                    .files
                    .iter()
                    .map(|f| f.unified_diff.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !combined_diff.trim().is_empty() {
                    view.diff_preview = combined_diff;
                }
                view.messages.push(TranscriptEntry::StagedDiffBatch(batch));
            }
            SemanticEventPayload::ArtifactPublished { artifact } => {
                view.messages.push(TranscriptEntry::ArtifactPill(artifact));
            }
            SemanticEventPayload::PermissionModeChanged { mode, changed_by } => {
                view.permission_mode = mode;
                view.messages
                    .push(TranscriptEntry::PermissionModeNotice { mode, changed_by });
                if is_active_session {
                    self.permission_mode = mode;
                    if !is_replay {
                        self.set_toast(locale.toast_mode_switched(mode), ToastTone::Neutral);
                    }
                }
            }
            // ── All 15 New V3 SemanticEventPayload Variants ──────────────────
            SemanticEventPayload::TurnCancelled {
                reason,
                partial_summary,
            } => {
                self.ctrl_c_interrupt_pending = false;
                view.had_active_turn = false;
                view.pending_questions.clear();
                if self.active_question.as_ref().is_some_and(|q| {
                    q.request.session_id == sid || is_active_session
                }) {
                    self.active_question = None;
                }
                if let Some(s) = self.sessions.iter_mut().find(|s| s.session_id == sid) {
                    s.status = SessionStatus::Idle;
                }
                for m in &mut view.messages {
                    match m {
                        TranscriptEntry::Reasoning { streaming, .. }
                        | TranscriptEntry::Assistant { streaming, .. } => *streaming = false,
                        TranscriptEntry::ToolCall(t)
                            if matches!(
                                t.status,
                                ToolCallStatus::Pending | ToolCallStatus::Running
                            ) =>
                        {
                            t.status = ToolCallStatus::Failed;
                        }
                        _ => {}
                    }
                }
                view.telemetry.node_status = GraphNodeStatus::Interrupted;
                let toast_txt = match locale {
                    TuiLocale::ZhCn => format!("⏹ 回合已中断 ({reason})"),
                    TuiLocale::EnUs => format!("⏹ Turn interrupted ({reason})"),
                };
                view.messages.push(TranscriptEntry::TurnCancelledCard {
                    reason,
                    partial_summary,
                });
                if is_active_session && !is_replay {
                    self.set_toast(toast_txt, ToastTone::Neutral);
                }
            }
            SemanticEventPayload::TurnFailed {
                code,
                message,
                partial_summary,
            } => {
                self.ctrl_c_interrupt_pending = false;
                view.had_active_turn = false;
                view.pending_questions.clear();
                if self.active_question.as_ref().is_some_and(|q| {
                    q.request.session_id == sid || is_active_session
                }) {
                    self.active_question = None;
                }
                if let Some(s) = self.sessions.iter_mut().find(|s| s.session_id == sid) {
                    s.status = SessionStatus::Idle;
                }
                for m in &mut view.messages {
                    match m {
                        TranscriptEntry::Reasoning { streaming, .. }
                        | TranscriptEntry::Assistant { streaming, .. } => *streaming = false,
                        TranscriptEntry::ToolCall(t)
                            if matches!(
                                t.status,
                                ToolCallStatus::Pending | ToolCallStatus::Running
                            ) =>
                        {
                            t.status = ToolCallStatus::Failed;
                        }
                        _ => {}
                    }
                }
                view.telemetry.node_status = GraphNodeStatus::Interrupted;
                let toast_txt = match locale {
                    TuiLocale::ZhCn => format!("✗ 回合失败 ({code})：{message}"),
                    TuiLocale::EnUs => format!("✗ Turn failed ({code}): {message}"),
                };
                view.messages.push(TranscriptEntry::TurnFailedCard {
                    code,
                    message,
                    partial_summary,
                });
                if is_active_session && !is_replay {
                    self.set_toast(toast_txt, ToastTone::Danger);
                }
            }
            SemanticEventPayload::TurnSteered {
                guidance,
                weight,
                steered_by,
            } => {
                view.messages.push(TranscriptEntry::TurnSteeredCard {
                    guidance,
                    weight,
                    steered_by,
                });
            }
            SemanticEventPayload::QueueUpdated { queued } => {
                view.queued_prompts = queued.clone();
                let mut updated = false;
                for (idx, entry) in view.messages.iter_mut().enumerate().rev() {
                    if idx < view.flushed_scrollback_count {
                        break;
                    }
                    if let TranscriptEntry::QueueSnapshotCard { items } = entry {
                        *items = queued.clone();
                        updated = true;
                        break;
                    }
                }
                if !updated {
                    view.messages
                        .push(TranscriptEntry::QueueSnapshotCard { items: queued });
                }
            }
            SemanticEventPayload::AnnotationUpdated { annotations } => {
                view.annotations = annotations.clone();
                let mut updated = false;
                for (idx, entry) in view.messages.iter_mut().enumerate().rev() {
                    if idx < view.flushed_scrollback_count {
                        break;
                    }
                    if let TranscriptEntry::AnnotationsCard {
                        annotations: existing,
                    } = entry
                    {
                        *existing = annotations.clone();
                        updated = true;
                        break;
                    }
                }
                if !updated {
                    view.messages
                        .push(TranscriptEntry::AnnotationsCard { annotations });
                }
            }
            SemanticEventPayload::ContextBudgetUpdated { breakdown } => {
                view.context_breakdown = Some(breakdown.clone());
                let mut updated = false;
                for (idx, entry) in view.messages.iter_mut().enumerate().rev() {
                    if idx < view.flushed_scrollback_count {
                        break;
                    }
                    if let TranscriptEntry::ContextBudgetCard(existing) = entry {
                        *existing = breakdown.clone();
                        updated = true;
                        break;
                    }
                }
                if !updated {
                    view.messages
                        .push(TranscriptEntry::ContextBudgetCard(breakdown));
                }
            }
            SemanticEventPayload::SessionCompacted {
                epoch,
                compacted_through_ledger_seq,
                summary_preview,
                tokens_before,
                tokens_after,
            } => {
                view.messages.push(TranscriptEntry::CompactionCard {
                    epoch,
                    compacted_through_ledger_seq,
                    summary_preview,
                    tokens_before,
                    tokens_after,
                });
                if is_active_session && !is_replay {
                    let msg = match locale {
                        TuiLocale::ZhCn => {
                            format!("⟳ 上下文已压缩 ({tokens_before} -> {tokens_after} tok)")
                        }
                        TuiLocale::EnUs => {
                            format!("⟳ Context compacted ({tokens_before} -> {tokens_after} tok)")
                        }
                    };
                    self.set_toast(msg, ToastTone::Positive);
                }
            }
            SemanticEventPayload::SessionModelSwitched {
                previous_model,
                new_model,
                reasoning_effort,
                auto_compacted,
            } => {
                if is_active_session {
                    self.model_slot = new_model.clone();
                }
                view.messages.push(TranscriptEntry::ModelSwitchedCard {
                    previous_model,
                    new_model,
                    reasoning_effort,
                    auto_compacted,
                });
            }
            SemanticEventPayload::PlanProposed { plan } => {
                if !plan.steps.is_empty() {
                    view.todo_steps = plan.steps.clone();
                }
                view.active_plan = Some(plan.clone());
                view.messages.push(TranscriptEntry::PlanCard(plan));
                if is_active_session && !is_replay {
                    let msg = match locale {
                        TuiLocale::ZhCn => "📋 方案草案已就绪 — 输入 /plan approve 批准执行",
                        TuiLocale::EnUs => "📋 Plan proposed — run /plan approve to execute",
                    };
                    self.set_toast(msg, ToastTone::Positive);
                }
            }
            SemanticEventPayload::PlanDecisionRecorded {
                plan_id,
                status,
                feedback,
            } => {
                if let Some(p) = &mut view.active_plan
                    && p.plan_id == plan_id
                {
                    p.status = status;
                }
                view.messages.push(TranscriptEntry::PlanDecisionCard {
                    plan_id,
                    status,
                    feedback,
                });
            }
            SemanticEventPayload::TodoChecklistUpdated { steps } => {
                view.todo_steps = steps.clone();
                let mut updated = false;
                for (idx, entry) in view.messages.iter_mut().enumerate().rev() {
                    if idx < view.flushed_scrollback_count {
                        break;
                    }
                    if matches!(entry, TranscriptEntry::UserPrompt(_)) {
                        break;
                    }
                    if let TranscriptEntry::TodoChecklistCard { steps: existing } = entry {
                        *existing = steps.clone();
                        updated = true;
                        break;
                    }
                }
                if !updated {
                    view.messages
                        .push(TranscriptEntry::TodoChecklistCard { steps });
                }
            }
            SemanticEventPayload::GoalProgressUpdated { goal } => {
                view.active_goal = Some(goal.clone());
                let mut updated = false;
                for (idx, entry) in view.messages.iter_mut().enumerate().rev() {
                    if idx < view.flushed_scrollback_count {
                        break;
                    }
                    if let TranscriptEntry::GoalProgressCard(existing) = entry
                        && existing.goal_id == goal.goal_id
                    {
                        *existing = goal.clone();
                        updated = true;
                        break;
                    }
                }
                if !updated {
                    view.messages.push(TranscriptEntry::GoalProgressCard(goal));
                }
            }
            SemanticEventPayload::TurnRewound {
                target_ledger_seq,
                scope,
                restored_files,
            } => {
                view.messages.push(TranscriptEntry::TurnRewoundCard {
                    target_ledger_seq,
                    scope,
                    restored_files,
                });
            }
            SemanticEventPayload::SkillActivated {
                skill_id,
                name,
                allowed_tools,
            } => {
                if !view.active_skills.contains(&skill_id) {
                    view.active_skills.push(skill_id.clone());
                }
                view.messages.push(TranscriptEntry::SkillActivatedCard {
                    skill_id,
                    name,
                    allowed_tools,
                });
            }
            SemanticEventPayload::McpCatalogChanged {
                server_id,
                tool_count,
                status,
            } => {
                view.messages.push(TranscriptEntry::McpStatusCard {
                    server_id,
                    tool_count,
                    status,
                });
            }
            SemanticEventPayload::ComputerUseStatusChanged {
                active_leases,
                hud_active,
                last_action,
            } => {
                self.rwi_active_leases = active_leases.clone();
                self.rwi_hud_active = hud_active;
                self.rwi_last_action = last_action.clone();
                self.rwi_active = hud_active || !active_leases.is_empty();
                let mut updated = false;
                for (idx, entry) in view.messages.iter_mut().enumerate().rev() {
                    if idx < view.flushed_scrollback_count {
                        break;
                    }
                    if let TranscriptEntry::ComputerUseStatusCard {
                        active_leases: l,
                        hud_active: h,
                        last_action: a,
                    } = entry
                    {
                        *l = active_leases.clone();
                        *h = hud_active;
                        *a = last_action.clone();
                        updated = true;
                        break;
                    }
                }
                if !updated {
                    view.messages.push(TranscriptEntry::ComputerUseStatusCard {
                        active_leases,
                        hud_active,
                        last_action,
                    });
                }
            }
            SemanticEventPayload::UserQuestionExpired {
                question_id,
                reason,
            } => {
                let qid = QuestionId(question_id.clone());
                view.pending_questions.remove(&qid);
                for entry in view.messages.iter_mut().rev() {
                    if let TranscriptEntry::UserQuestionTrace {
                        question_id: entry_qid,
                        answered_summary,
                        ..
                    } = entry
                        && entry_qid == &qid
                        && answered_summary.is_none()
                    {
                        *answered_summary = Some(format!("expired ({reason})"));
                        break;
                    }
                }
                if self
                    .active_question
                    .as_ref()
                    .is_some_and(|q| q.request.question_id == qid)
                {
                    self.active_question = None;
                }
                if self.active_question.is_none()
                    && is_active_session
                    && let Some(next_q) = view.pending_questions.values().next().cloned()
                {
                    self.active_question = Some(ActiveQuestionCard::new(next_q));
                }
                if is_active_session && !is_replay {
                    let msg = match locale {
                        TuiLocale::ZhCn => format!("⌛ 提问已过期 ({reason})"),
                        TuiLocale::EnUs => format!("⌛ Question expired ({reason})"),
                    };
                    self.set_toast(msg, ToastTone::Neutral);
                }
            }
            SemanticEventPayload::SessionRenamed { title } => {
                if let Some(summary) = self.sessions.iter_mut().find(|s| s.session_id == sid) {
                    summary.title = title.clone();
                }
                if is_active_session && !is_replay {
                    let msg = match locale {
                        TuiLocale::ZhCn => format!("✎ 会话已重命名：{title}"),
                        TuiLocale::EnUs => format!("✎ Session renamed: {title}"),
                    };
                    self.set_toast(msg, ToastTone::Neutral);
                }
            }
            SemanticEventPayload::PhaseCheckpoint {
                phase,
                summary,
                completed_steps,
                next_focus,
            } => {
                view.messages.push(TranscriptEntry::PhaseCheckpointCard {
                    phase,
                    summary,
                    completed_steps,
                    next_focus,
                });
            }
            SemanticEventPayload::CourseCorrection {
                reason,
                action,
                guidance,
            } => {
                view.messages.push(TranscriptEntry::CourseCorrectionCard {
                    reason,
                    action,
                    guidance,
                });
            }
            SemanticEventPayload::StreamLagged { skipped } => {
                if is_active_session && !is_replay {
                    let msg = match locale {
                        TuiLocale::ZhCn => format!("⟳ 检测到事件流滞后（跳过 {skipped} 条），正在同步"),
                        TuiLocale::EnUs => format!("⟳ Stream lagged ({skipped} skipped); resyncing"),
                    };
                    self.set_toast(msg, ToastTone::Neutral);
                }
            }
        }
    }

    pub fn record_local_question_submission(
        &mut self,
        session_id: &SessionId,
        question_id: &QuestionId,
        answers: &[UserQuestionAnswer],
    ) {
        let summary_str = summarize_question_answers(answers);
        if let Some(view) = self.views.get_mut(session_id) {
            view.pending_questions.remove(question_id);
            for entry in view.messages.iter_mut().rev() {
                if let TranscriptEntry::UserQuestionTrace {
                    question_id: qid,
                    answered_summary,
                    ..
                } = entry
                    && qid == question_id
                {
                    *answered_summary = Some(summary_str.clone());
                    break;
                }
            }
        }
        if self
            .active_question
            .as_ref()
            .is_some_and(|q| &q.request.question_id == question_id)
        {
            self.active_question = None;
        }
    }

    fn apply_token_delta(&mut self, tok: TokenDeltaEvent) {
        let Some(sid) = tok.session_id.or_else(|| self.active_session_id.clone()) else {
            return;
        };
        if let Some(s) = self.sessions.iter_mut().find(|s| s.session_id == sid) {
            s.last_stream_seq = s.last_stream_seq.max(tok.stream_seq);
        }
        let (r, c) = self.pty_dims;
        let view = self
            .views
            .entry(sid)
            .or_insert_with(|| SessionViewProjection::with_pty_size(r, c));
        view.telemetry.metrics.output_tokens += (tok.delta.len().max(1) as u64).div_ceil(4);

        let added_newlines = tok.delta.matches('\n').count() as u16;
        let mut created_block = false;

        match tok.lane {
            TokenLane::Reasoning => {
                if let Some(TranscriptEntry::Reasoning { text, streaming }) =
                    view.messages.last_mut()
                    && *streaming
                {
                    text.push_str(&tok.delta);
                } else {
                    created_block = true;
                    view.messages.push(TranscriptEntry::Reasoning {
                        text: tok.delta,
                        streaming: true,
                    });
                }
            }
            TokenLane::Assistant => {
                if let Some(TranscriptEntry::Reasoning { streaming, .. }) = view.messages.last_mut()
                {
                    *streaming = false;
                }
                if let Some(TranscriptEntry::Assistant { text, streaming }) =
                    view.messages.last_mut()
                    && *streaming
                {
                    text.push_str(&tok.delta);
                } else {
                    created_block = true;
                    view.messages.push(TranscriptEntry::Assistant {
                        text: tok.delta,
                        streaming: true,
                    });
                }
            }
        }

        if view.transcript_scroll > 0 {
            let extra = added_newlines + u16::from(created_block);
            view.transcript_scroll = view.transcript_scroll.saturating_add(extra);
        }
    }

    fn apply_pty_output(&mut self, pty: PtyStreamEvent) {
        let Some(sid) = pty.session_id.or_else(|| self.active_session_id.clone()) else {
            return;
        };
        if let Some(s) = self.sessions.iter_mut().find(|s| s.session_id == sid) {
            s.last_stream_seq = s.last_stream_seq.max(pty.stream_seq);
        }
        let (r, c) = self.pty_dims;
        let view = self
            .views
            .entry(sid)
            .or_insert_with(|| SessionViewProjection::with_pty_size(r, c));
        if !pty.data.is_empty() {
            view.pty_has_output = true;
        }
        view.pty_parser.process(&pty.data);
    }

    pub fn resize_pty_grid(&mut self, rows: u16, cols: u16) {
        let r = rows.max(2);
        let c = cols.max(8);
        self.pty_dims = (r, c);
        for view in self.views.values_mut() {
            view.pty_parser.screen_mut().set_size(r, c);
        }
    }

    pub fn toggle_reasoning_collapsed(&mut self) {
        if let Some(view) = self.active_view_mut() {
            view.reasoning_collapsed = !view.reasoning_collapsed;
        }
    }

    pub fn cycle_output_disclosure(&mut self) {
        self.output_disclosure = match self.output_disclosure {
            OutputDisclosureLevel::Compact => OutputDisclosureLevel::Balanced,
            OutputDisclosureLevel::Balanced => OutputDisclosureLevel::Verbose,
            OutputDisclosureLevel::Verbose => OutputDisclosureLevel::Compact,
        };
        // Keep `reasoning_collapsed` deterministically synced to the 3-state disclosure level
        // (eliminating the gcd(3,2)=1 6-state phase drift).
        let collapse_reasoning = self.output_disclosure == OutputDisclosureLevel::Compact;
        for view in self.views.values_mut() {
            view.reasoning_collapsed = collapse_reasoning;
        }
    }

    pub fn active_pty_id(&self) -> Option<u64> {
        self.active_view().and_then(|v| v.active_pty_id)
    }

    pub fn set_active_pty_id(&mut self, session_id: &SessionId, pty_id: Option<u64>) {
        let (r, c) = self.pty_dims;
        let view = self
            .views
            .entry(session_id.clone())
            .or_insert_with(|| SessionViewProjection::with_pty_size(r, c));
        view.active_pty_id = pty_id;
    }

    pub fn history_prev(&mut self) {
        if self.input_history.is_empty() {
            return;
        }
        let next_idx = match self.input_history_idx {
            None => {
                self.input_history_draft = self.input.clone();
                self.input_history.len() - 1
            }
            Some(0) => 0,
            Some(i) => i - 1,
        };
        self.input_history_idx = Some(next_idx);
        self.input = self.input_history[next_idx].clone();
        self.input_cursor = self.input.len();
    }

    pub fn history_next(&mut self) {
        let Some(cur) = self.input_history_idx else {
            return;
        };
        if cur + 1 >= self.input_history.len() {
            self.input_history_idx = None;
            self.input = std::mem::take(&mut self.input_history_draft);
        } else {
            let next_idx = cur + 1;
            self.input_history_idx = Some(next_idx);
            self.input = self.input_history[next_idx].clone();
        }
        self.input_cursor = self.input.len();
    }

    /// Bounds per-session transcript memory after scrollback flush and evicts excess idle views.
    pub fn enforce_memory_bounds(&mut self) {
        const MAX_RETAINED_FLUSHED: usize = 512;
        const MAX_CACHED_VIEWS: usize = 32;
        if let Some(sid) = self.active_session_id.clone()
            && let Some(view) = self.views.get_mut(&sid)
            && view.flushed_scrollback_count > MAX_RETAINED_FLUSHED
        {
            let drop_n = view.flushed_scrollback_count - MAX_RETAINED_FLUSHED;
            let drop_n = drop_n.min(view.messages.len());
            if drop_n > 0 {
                view.messages.drain(..drop_n);
                view.flushed_scrollback_count = view.flushed_scrollback_count.saturating_sub(drop_n);
                let shifted: HashMap<usize, u64> = view
                    .message_ledger_seqs
                    .drain()
                    .filter_map(|(idx, seq)| idx.checked_sub(drop_n).map(|new_idx| (new_idx, seq)))
                    .collect();
                view.message_ledger_seqs = shifted;
            }
        }
        if self.views.len() > MAX_CACHED_VIEWS {
            let active = self.active_session_id.clone();
            let victims: Vec<SessionId> = self
                .views
                .keys()
                .filter(|k| active.as_ref() != Some(*k))
                .take(self.views.len().saturating_sub(MAX_CACHED_VIEWS))
                .cloned()
                .collect();
            for v in victims {
                self.views.remove(&v);
            }
        }
    }

    pub fn backspace_sidebar_filter(&mut self) {
        if self.sidebar_filter.is_empty() {
            return;
        }
        let prev = prev_grapheme_boundary(&self.sidebar_filter, self.sidebar_filter.len());
        self.sidebar_filter.truncate(prev);
    }

    pub fn switch_active_session(&mut self, sid: SessionId) {
        if self.active_session_id.as_ref() != Some(&sid) {
            self.event_timestamps.clear();
            self.session_created_at_ms = None;
            self.session_updated_at_ms = self
                .sessions
                .iter()
                .find(|s| s.session_id == sid)
                .map(|s| s.updated_at_ms)
                .unwrap_or(0);
        }
        self.active_session_id = Some(sid.clone());
        self.ctrl_c_interrupt_pending = false;
        self.modal_diff_scroll = 0;
        self.max_modal_diff_scroll.set(0);
        if let Some(view) = self.views.get(&sid) {
            self.permission_mode = view.permission_mode;
            self.active_approval = view.pending_approvals.values().next().cloned();
            self.active_question = view
                .pending_questions
                .values()
                .next()
                .cloned()
                .map(ActiveQuestionCard::new);
        } else {
            self.active_approval = None;
            self.active_question = None;
        }
    }

    pub fn insert_input_str(&mut self, s: &str) {
        if s.contains('@') || s.starts_with('/') {
            self.ensure_workspace_files_loaded();
        }
        let idx = self.input_cursor.min(self.input.len());
        self.input.insert_str(idx, s);
        self.input_cursor = idx + s.len();
        self.autocomplete_idx = 0;
        self.autocomplete_dismissed_query = None;
    }

    pub fn insert_pasted_text(&mut self, raw_paste: &str) {
        let normalized = raw_paste.replace("\r\n", "\n").replace('\r', "\n");
        let line_count = normalized.split('\n').count();
        if line_count > 6 {
            let pid = self.next_paste_id;
            self.next_paste_id += 1;
            let pill = format!("[paste #{pid} +{line_count} lines]");
            self.collapsed_pastes.push((pill.clone(), normalized));
            self.insert_input_str(&pill);
        } else {
            self.insert_input_str(&normalized);
        }
    }

    pub fn backspace_input(&mut self) {
        if self.input_cursor == 0 || self.input.is_empty() {
            return;
        }
        let prev = prev_grapheme_boundary(&self.input, self.input_cursor);
        self.input.drain(prev..self.input_cursor);
        self.input_cursor = prev;
        self.autocomplete_idx = 0;
        self.autocomplete_dismissed_query = None;
    }

    pub fn delete_forward_input(&mut self) {
        if self.input_cursor >= self.input.len() || self.input.is_empty() {
            return;
        }
        let next = next_grapheme_boundary(&self.input, self.input_cursor);
        self.input.drain(self.input_cursor..next);
        self.autocomplete_idx = 0;
    }

    pub fn clear_input_to_start(&mut self) {
        if self.input_cursor == 0 {
            return;
        }
        self.input.drain(..self.input_cursor);
        self.input_cursor = 0;
        self.autocomplete_idx = 0;
        self.collapsed_pastes
            .retain(|(pill, _)| self.input.contains(pill.as_str()));
    }

    pub fn delete_prev_word_input(&mut self) {
        while self.input_cursor > 0 {
            let prev = prev_grapheme_boundary(&self.input, self.input_cursor);
            if !self.input[prev..self.input_cursor].trim().is_empty() {
                break;
            }
            self.input.drain(prev..self.input_cursor);
            self.input_cursor = prev;
        }
        while self.input_cursor > 0 {
            let prev = prev_grapheme_boundary(&self.input, self.input_cursor);
            if self.input[prev..self.input_cursor].trim().is_empty() {
                break;
            }
            self.input.drain(prev..self.input_cursor);
            self.input_cursor = prev;
        }
        self.autocomplete_idx = 0;
    }

    pub fn move_cursor_left(&mut self) {
        self.input_cursor = prev_grapheme_boundary(&self.input, self.input_cursor);
    }

    pub fn move_cursor_right(&mut self) {
        self.input_cursor = next_grapheme_boundary(&self.input, self.input_cursor);
    }

    pub fn move_cursor_home(&mut self) {
        let clamped = self.input_cursor.min(self.input.len());
        let line_start = self.input[..clamped]
            .rfind('\n')
            .map(|p| p + 1)
            .unwrap_or(0);
        self.input_cursor = line_start;
    }

    pub fn move_cursor_end(&mut self) {
        let clamped = self.input_cursor.min(self.input.len());
        let line_end = self.input[clamped..]
            .find('\n')
            .map(|p| clamped + p)
            .unwrap_or(self.input.len());
        self.input_cursor = line_end;
    }

    pub fn take_submitted_input(&mut self) -> Option<String> {
        let mut expanded = self.input.clone();
        for (pill, full_text) in self.collapsed_pastes.drain(..) {
            expanded = expanded.replace(&pill, &full_text);
        }
        self.input.clear();
        self.input_cursor = 0;
        self.input_history_idx = None;
        self.input_history_draft.clear();
        self.autocomplete_idx = 0;
        self.autocomplete_dismissed_query = None;
        let trimmed = expanded.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            if self.input_history.last().map(String::as_str) != Some(trimmed.as_str()) {
                self.input_history.push(trimmed.clone());
                if self.input_history.len() > 100 {
                    self.input_history.remove(0);
                }
            }
            Some(trimmed)
        }
    }

    pub fn tick(&mut self) {
        self.spinner_tick = self.spinner_tick.wrapping_add(1);
        if self.modal_guard_ticks > 0 {
            self.modal_guard_ticks -= 1;
        }
        if self.post_modal_guard_ticks > 0 {
            self.post_modal_guard_ticks -= 1;
        }
        if let Some(t) = &mut self.toast {
            if t.ticks_remaining <= 1 {
                self.toast = None;
            } else {
                t.ticks_remaining -= 1;
            }
        }
    }
}

/// Detect semantic failures reported by MCP/RWI tools even when transport-level status is green.
pub(crate) fn tool_call_is_failed(trace: &ToolCallTrace) -> bool {
    matches!(trace.status, ToolCallStatus::Failed | ToolCallStatus::Denied)
        || trace
            .output_preview
            .as_deref()
            .is_some_and(semantic_failure_preview)
}

fn semantic_failure_preview(raw: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return false;
    };
    semantic_failure_value(&value)
}

/// Inspects ONLY top-level tool envelope failure fields (`isError: true`, `goal_verified: false`,
/// `ok: false`) so succeeded `fs_read`/`grep`/`bash` calls returning source code or test fixtures
/// that happen to mention `"ok": false` are never falsely marked as Failed (red).
fn semantic_failure_value(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(map) => {
            map.get("isError").and_then(serde_json::Value::as_bool) == Some(true)
                || map.get("goal_verified").and_then(serde_json::Value::as_bool) == Some(false)
                || map.get("ok").and_then(serde_json::Value::as_bool) == Some(false)
        }
        _ => false,
    }
}

fn summarize_question_answers(answers: &[UserQuestionAnswer]) -> String {
    let mut parts = Vec::new();
    for ans in answers {
        let mut vals = ans.selected_labels.clone();
        if let Some(free) = &ans.freeform_text
            && !free.trim().is_empty()
        {
            vals.push(free.trim().to_string());
        }
        if !vals.is_empty() {
            parts.push(vals.join(", "));
        }
    }
    if parts.is_empty() {
        "OK".to_string()
    } else {
        parts.join(" · ")
    }
}

fn shorten_home_path(path: &std::path::Path) -> String {
    let raw = path.display().to_string();
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home).display().to_string();
        if !h.is_empty() && raw.starts_with(&h) {
            let suffix = &raw[h.len()..];
            if suffix.is_empty() {
                return "~".to_string();
            }
            return format!("~{suffix}");
        }
    }
    raw
}

fn detect_git_head_branch(dir: &std::path::Path) -> Option<String> {
    let mut cur = Some(dir);
    while let Some(p) = cur {
        let dot_git = p.join(".git");
        if dot_git.is_dir() {
            let head = std::fs::read_to_string(dot_git.join("HEAD")).ok()?;
            return parse_git_head_content(&head);
        } else if dot_git.is_file() {
            let ptr = std::fs::read_to_string(&dot_git).ok()?;
            if let Some(gitdir) = ptr.trim().strip_prefix("gitdir:") {
                let gd_path = PathBuf::from(gitdir.trim());
                let resolved = if gd_path.is_absolute() {
                    gd_path
                } else {
                    p.join(gd_path)
                };
                let head = std::fs::read_to_string(resolved.join("HEAD")).ok()?;
                return parse_git_head_content(&head);
            }
        }
        cur = p.parent();
    }
    None
}

fn parse_git_head_content(head: &str) -> Option<String> {
    let trimmed = head.trim();
    if let Some(rest) = trimmed.strip_prefix("ref: refs/heads/") {
        Some(rest.trim().to_string())
    } else if trimmed.len() >= 7 {
        Some(trimmed[..7].to_string())
    } else {
        None
    }
}

fn synthesize_approval_diff(req: &ApprovalRequest) -> String {
    format!(
        "--- a/nexus.policy.json\n+++ b/nexus.policy.json\n@@ -4,3 +4,5 @@\n   \"risk_tier\": \"{}\",\n-  \"pending_gate\": null\n+  \"approval_id\": \"{}\",\n+  \"summary\": \"{}\"\n",
        risk_level_key(req.risk_level),
        req.approval_id,
        req.summary
    )
}

fn risk_level_key(risk: ConfigRiskLevel) -> &'static str {
    match risk {
        ConfigRiskLevel::L0Safe => "l0_safe",
        ConfigRiskLevel::L1Sensitive => "l1_sensitive",
        ConfigRiskLevel::L2Forbidden => "l2_forbidden",
    }
}

#[cfg(test)]
mod tests {
    use super::{ActiveQuestionCard, QuestionTabDraft};
    use crate::tui::i18n::TuiLocale;
    use nexus_protocol::{SemanticEvent, SemanticEventPayload};
    use nexus_types::{
        ApprovalId, ApprovalRequest, ConfigRiskLevel, QuestionId, SessionId,
        UserQuestionItem, UserQuestionOption, UserQuestionRequest,
    };

    fn approval(session_id: &SessionId) -> ApprovalRequest {
        ApprovalRequest {
            approval_id: ApprovalId("apr_test".into()),
            session_id: session_id.clone(),
            expected_state_rev: 1,
            risk_level: ConfigRiskLevel::L1Sensitive,
            title: "Approve".into(),
            summary: "legacy".into(),
            diff_preview: None,
            created_at_ms: 0,
            expires_at_ms: None,
        }
    }

    fn card() -> ActiveQuestionCard {
        ActiveQuestionCard::new(UserQuestionRequest {
            question_id: QuestionId("q_shortcuts".into()),
            session_id: SessionId("ses_shortcuts".into()),
            title: "Choose".into(),
            questions: vec![UserQuestionItem {
                id: "item".into(),
                header: "Option".into(),
                question: "Pick one".into(),
                options: (1..=3)
                    .map(|i| UserQuestionOption {
                        label: format!("Option {i}"),
                        description: String::new(),
                    })
                    .collect(),
                multi_select: false,
            }],
            created_at_ms: 0,
        })
    }

    #[test]
    fn number_shortcut_selects_visible_option_and_auto_decide_fills_unanswered() {
        let mut q = card();
        assert!(q.select_option_shortcut(2));
        assert_eq!(q.drafts[0].cursor, 1);
        assert_eq!(q.auto_decide_answers()[0].selected_labels, vec!["Option 2"]);

        let mut q = card();
        assert!(!q.select_option_shortcut(9));
        assert_eq!(
            q.auto_decide_answers_for_locale(TuiLocale::ZhCn)[0]
                .freeform_text
                .as_deref(),
            Some("请按你的推荐方案自行决定并继续。")
        );
        let english = q.auto_decide_answers_for_locale(TuiLocale::EnUs);
        assert_eq!(
            english[0].freeform_text.as_deref(),
            Some("Use your recommended option and continue.")
        );
        assert!(!english[0]
            .freeform_text
            .as_deref()
            .unwrap_or_default()
            .chars()
            .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch)));
    }

    #[test]
    fn semantic_tool_failure_overrides_green_transport_status() {
        let trace = nexus_types::ToolCallTrace {
            call_id: "call-1".into(),
            tool_name: "rwi__click".into(),
            summary: String::new(),
            arguments_preview: None,
            output_preview: Some(r#"{"isError":true}"#.into()),
            status: nexus_types::ToolCallStatus::Succeeded,
            duration_ms: None,
            superstep: None,
        };
        assert!(super::tool_call_is_failed(&trace));

        let goal = nexus_types::ToolCallTrace {
            output_preview: Some(r#"{"goal_verified":false}"#.into()),
            ..trace.clone()
        };
        assert!(super::tool_call_is_failed(&goal));

        let ok = nexus_types::ToolCallTrace {
            output_preview: Some(r#"{"ok":false}"#.into()),
            ..trace
        };
        assert!(super::tool_call_is_failed(&ok));
    }

    #[test]
    fn question_draft_shape_remains_stable_for_shortcut_state() {
        let q = card();
        assert_eq!(
            q.drafts,
            vec![QuestionTabDraft {
                cursor: 0,
                selected: Default::default(),
                freeform_text: String::new(),
            }]
        );
    }

    #[test]
    fn terminal_turn_events_clear_pending_approvals_and_modal() {
        for payload in [
            SemanticEventPayload::TurnCompleted { summary: "done".into(), usage: None },
            SemanticEventPayload::TurnCancelled { reason: "stop".into(), partial_summary: None },
            SemanticEventPayload::TurnFailed { code: "E".into(), message: "failed".into(), partial_summary: None },
        ] {
            let mut state = super::TuiState::new();
            let sid = SessionId("ses_terminal".into());
            state.active_session_id = Some(sid.clone());
            state.apply_semantic_event(SemanticEvent {
                session_id: sid.clone(), ledger_seq: 1, state_rev: 1,
                payload: SemanticEventPayload::ApprovalPending { request: approval(&sid) },
            });
            assert!(state.active_approval.is_some());
            state.apply_semantic_event(SemanticEvent { session_id: sid.clone(), ledger_seq: 2, state_rev: 2, payload });
            assert!(state.views[&sid].pending_approvals.is_empty());
            assert!(state.active_approval.is_none());
        }
    }

    #[test]
    fn replayed_legacy_approval_resolution_closes_modal() {
        let mut state = super::TuiState::new();
        let sid = SessionId("ses_replay".into());
        state.active_session_id = Some(sid.clone());
        state.apply_semantic_event_inner(SemanticEvent {
            session_id: sid.clone(), ledger_seq: 1, state_rev: 1,
            payload: SemanticEventPayload::ApprovalPending { request: approval(&sid) },
        }, true);
        state.apply_semantic_event_inner(SemanticEvent {
            session_id: sid.clone(), ledger_seq: 0, state_rev: 1,
            payload: SemanticEventPayload::ApprovalResolved {
                approval_id: ApprovalId("apr_test".into()),
                decision: nexus_types::ApprovalDecision::Deny,
                resolved_by: "system:approval_expired".into(),
            },
        }, true);
        assert!(state.views[&sid].pending_approvals.is_empty());
        assert!(state.active_approval.is_none());
    }

    #[test]
    fn turn_cancelled_failed_and_expired_clear_active_question_and_pending_questions() {
        let make_question = |sid: &SessionId, qid: &str| nexus_types::UserQuestionRequest {
            question_id: nexus_types::QuestionId(qid.into()),
            session_id: sid.clone(),
            title: "Clarify scope".into(),
            questions: vec![nexus_types::UserQuestionItem {
                id: "q1".into(),
                header: "Scope".into(),
                question: "Pick one".into(),
                multi_select: false,
                options: vec![nexus_types::UserQuestionOption {
                    label: "A".into(),
                    description: "Option A".into(),
                }],
            }],
            created_at_ms: 1,
        };

        for (idx, payload) in [
            SemanticEventPayload::TurnCancelled {
                reason: "user_stop".into(),
                partial_summary: None,
            },
            SemanticEventPayload::TurnFailed {
                code: "ERR_FAIL".into(),
                message: "boom".into(),
                partial_summary: None,
            },
            SemanticEventPayload::UserQuestionExpired {
                question_id: "q_case_2".into(),
                reason: "timeout".into(),
            },
        ]
        .into_iter()
        .enumerate()
        {
            let mut state = super::TuiState::new();
            let sid = SessionId(format!("ses_q_{idx}"));
            let qid = format!("q_case_{idx}");
            state.active_session_id = Some(sid.clone());
            state.apply_semantic_event(SemanticEvent {
                session_id: sid.clone(),
                ledger_seq: 1,
                state_rev: 1,
                payload: SemanticEventPayload::UserQuestionPending {
                    request: make_question(&sid, &qid),
                },
            });
            assert!(state.active_question.is_some());
            assert!(!state.views[&sid].pending_questions.is_empty());

            state.apply_semantic_event(SemanticEvent {
                session_id: sid.clone(),
                ledger_seq: 2,
                state_rev: 2,
                payload,
            });
            assert!(state.active_question.is_none(), "case {idx} must clear active_question");
            assert!(
                state.views[&sid].pending_questions.is_empty(),
                "case {idx} must clear pending_questions"
            );
        }
    }

    #[test]
    fn v031_events_update_title_cards_and_ignore_global_lag_ghost_session() {
        let mut state = super::TuiState::new();
        let sid = SessionId("ses_v031".into());
        state.active_session_id = Some(sid.clone());
        state.apply_semantic_event(SemanticEvent {
            session_id: sid.clone(),
            ledger_seq: 1,
            state_rev: 1,
            payload: SemanticEventPayload::SessionCreated {
                title: "Initial".into(),
            },
        });
        state.apply_semantic_event(SemanticEvent {
            session_id: sid.clone(),
            ledger_seq: 2,
            state_rev: 2,
            payload: SemanticEventPayload::SessionRenamed {
                title: "Renamed Title".into(),
            },
        });
        assert_eq!(state.active_summary().unwrap().title, "Renamed Title");

        state.apply_semantic_event(SemanticEvent {
            session_id: sid.clone(),
            ledger_seq: 3,
            state_rev: 3,
            payload: SemanticEventPayload::PhaseCheckpoint {
                phase: "Implementation".into(),
                summary: "Core wired".into(),
                completed_steps: vec!["Step 1".into()],
                next_focus: Some("Tests".into()),
            },
        });
        state.apply_semantic_event(SemanticEvent {
            session_id: sid.clone(),
            ledger_seq: 4,
            state_rev: 4,
            payload: SemanticEventPayload::CourseCorrection {
                reason: "Loop detected".into(),
                action: "reorient".into(),
                guidance: "Switch strategy".into(),
            },
        });
        assert!(state.views[&sid].messages.iter().any(|m| matches!(
            m,
            super::TranscriptEntry::PhaseCheckpointCard { phase, .. } if phase == "Implementation"
        )));
        assert!(state.views[&sid].messages.iter().any(|m| matches!(
            m,
            super::TranscriptEntry::CourseCorrectionCard { action, .. } if action == "reorient"
        )));

        let session_count_before = state.sessions.len();
        state.apply_semantic_event(SemanticEvent {
            session_id: SessionId(String::new()),
            ledger_seq: 0,
            state_rev: 0,
            payload: SemanticEventPayload::StreamLagged { skipped: 5 },
        });
        assert_eq!(
            state.sessions.len(),
            session_count_before,
            "global StreamLagged must not create a ghost empty session"
        );
    }

    #[test]
    fn ctrl_d_and_ctrl_a_dev_simulation_shortcuts_are_removed() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let mut state = super::TuiState::new();
        let sid = SessionId("ses_keys".into());
        state.active_session_id = Some(sid.clone());
        state.active_approval = Some(approval(&sid));

        let act_d = crate::tui::input::handle_key_event(
            &mut state,
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
        );
        assert!(
            matches!(act_d, crate::tui::TuiAction::None),
            "Ctrl+D during approval must not simulate desktop approval: {act_d:?}"
        );

        state.active_approval = None;
        state.input.clear();
        let act_a = crate::tui::input::handle_key_event(
            &mut state,
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
        );
        assert!(
            matches!(act_a, crate::tui::TuiAction::None),
            "Ctrl+A on empty input must not simulate loopback L1: {act_a:?}"
        );
    }
}
