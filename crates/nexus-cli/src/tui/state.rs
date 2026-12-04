//! Pure thin-client TUI state projection driven exclusively by `nexus-protocol` events.

use nexus_protocol::{SemanticEvent, SemanticEventPayload, ServerResponse};
use nexus_types::{
    ApprovalDecision, ApprovalId, ApprovalRequest, GraphNodeStatus, SessionId, SessionStatus,
    SessionSummary,
};
use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use crate::transport::{
    ClientStreamItem, ConnectionStatus, PtyStreamEvent, TelemetrySnapshot, TokenDeltaEvent,
    TokenLane,
};
use super::i18n::TuiLocale;
use super::text_width::{next_grapheme_boundary, prev_grapheme_boundary};
use super::theme::TuiThemeMode;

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
            Self::TurnCompleted { summary } => locale.milestone_turn_completed(summary),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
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
    ApprovalResolutionNotice {
        approval_id: ApprovalId,
        message: String,
        tone: ToastTone,
    },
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
    pub reasoning_collapsed: bool,
    pub diff_preview: String,
    pub diff_scroll: u16,
    pub transcript_scroll: u16,
    pub max_diff_scroll: Cell<u16>,
    pub max_transcript_scroll: Cell<u16>,
    pub pty_parser: vt100::Parser,
    pub pty_has_output: bool,
    pub telemetry: TelemetrySnapshot,
    pub seen_ledger_seqs: BTreeSet<u64>,
    pub pending_approvals: BTreeMap<ApprovalId, ApprovalRequest>,
}

impl SessionViewProjection {
    pub fn with_pty_size(rows: u16, cols: u16) -> Self {
        Self {
            messages: Vec::new(),
            reasoning_collapsed: false,
            diff_preview: String::new(),
            diff_scroll: 0,
            transcript_scroll: 0,
            max_diff_scroll: Cell::new(0),
            max_transcript_scroll: Cell::new(0),
            pty_parser: vt100::Parser::new(rows.max(2), cols.max(8), 200),
            pty_has_output: false,
            telemetry: TelemetrySnapshot::default(),
            seen_ledger_seqs: BTreeSet::new(),
            pending_approvals: BTreeMap::new(),
        }
    }

    pub fn has_conversation_turns(&self) -> bool {
        self.messages.iter().any(|m| {
            matches!(
                m,
                TranscriptEntry::UserPrompt(_)
                    | TranscriptEntry::Reasoning { .. }
                    | TranscriptEntry::Assistant { .. }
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
    pub config_revision: u64,
    pub model_slot: String,
    pub rwi_active: bool,
    pub sessions: Vec<SessionSummary>,
    pub views: BTreeMap<SessionId, SessionViewProjection>,
    pub active_session_id: Option<SessionId>,
    pub show_session_modal: bool,
    pub session_modal_idx: usize,
    pub sidebar_filter: String,
    pub filtering_sidebar: bool,
    pub show_diff_drawer: bool,
    pub show_pty_drawer: bool,
    pub last_opened_drawer: DrawerSlot,
    pub focus: PaneFocus,
    pub active_approval: Option<ApprovalRequest>,
    pub modal_diff_scroll: u16,
    pub max_modal_diff_scroll: Cell<u16>,
    pub modal_guard_ticks: u8,
    pub post_modal_guard_ticks: u8,
    pub show_help: bool,
    pub toast: Option<ToastBanner>,
    pub input: String,
    pub input_cursor: usize,
    pub should_quit: bool,
    pty_dims: (u16, u16),
    resolved_decisions: BTreeMap<ApprovalId, (ApprovalDecision, String)>,
    provisional_idempotent_pending: BTreeSet<ApprovalId>,
    last_dispatched_approval: Option<(SessionId, ApprovalId)>,
}

impl Default for TuiState {
    fn default() -> Self {
        Self {
            connection: ConnectionStatus::Connecting,
            locale: TuiLocale::ZhCn,
            theme_mode: TuiThemeMode::Auto,
            config_revision: 1,
            model_slot: "auto/deepseek-v4-pro".to_string(),
            rwi_active: false,
            sessions: Vec::new(),
            views: BTreeMap::new(),
            active_session_id: None,
            show_session_modal: false,
            session_modal_idx: 0,
            sidebar_filter: String::new(),
            filtering_sidebar: false,
            show_diff_drawer: false,
            show_pty_drawer: false,
            last_opened_drawer: DrawerSlot::Diff,
            focus: PaneFocus::Input,
            active_approval: None,
            modal_diff_scroll: 0,
            max_modal_diff_scroll: Cell::new(0),
            modal_guard_ticks: 0,
            post_modal_guard_ticks: 0,
            show_help: false,
            toast: None,
            input: String::new(),
            input_cursor: 0,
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
        self.views
            .entry(summary.session_id.clone())
            .or_insert_with(|| SessionViewProjection::with_pty_size(r, c));
        if self.active_session_id.is_none() {
            self.active_session_id = Some(summary.session_id);
        }
    }

    pub fn apply_server_response(&mut self, resp: ServerResponse) {
        match resp {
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
                        "ui.theme" => {
                            if let Some(tm) = TuiThemeMode::from_config_str(s) {
                                self.theme_mode = tm;
                            }
                        }
                        "routing.session_primary" | "routing.role.session_primary" if !s.trim().is_empty() => {
                            self.model_slot = s.trim().to_string();
                        }
                        _ => {}
                    }
                }
            }
            ServerResponse::ComputerUseStatusReport { status } => {
                self.rwi_active = status.rwi_agent_running || !status.active_leases.is_empty();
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
                    if let Some(view) = self.views.get_mut(&target_sid) {
                        view.pending_approvals.remove(&target_aid);
                        remaining_empty = view.pending_approvals.is_empty();
                    }
                    if let Some(s) = self
                        .sessions
                        .iter_mut()
                        .find(|s| s.session_id == target_sid)
                    {
                        s.state_rev = s.state_rev.max(current_state_rev);
                        if remaining_empty {
                            s.status = SessionStatus::Running;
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

                    // UIOS Invariant #5 (Strict Zero-Frame No-False-Success):
                    // Never claim `✓ Approved` before `ApprovalResolved` confirms the decision!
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
                        let msg = format!("↻ Resolved on {resolved_by} (syncing…)");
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
                self.last_dispatched_approval = None;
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
        let sid = ev.session_id.clone();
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
        let view = self
            .views
            .entry(sid.clone())
            .or_insert_with(|| SessionViewProjection::with_pty_size(r, c));
        if !view.seen_ledger_seqs.insert(ev.ledger_seq) {
            return;
        }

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
                if let Some(summary) = self.sessions.iter_mut().find(|s| s.session_id == sid) {
                    summary.status = SessionStatus::Running;
                }
                view.telemetry.node_status = GraphNodeStatus::Running;
                view.messages.push(TranscriptEntry::UserPrompt(prompt));
            }
            SemanticEventPayload::ApprovalPending { mut request } => {
                if let Some(summary) = self.sessions.iter_mut().find(|s| s.session_id == sid) {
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

                if let Some(summary) = self.sessions.iter_mut().find(|s| s.session_id == sid) {
                    summary.status = if no_more_pending {
                        SessionStatus::Running
                    } else {
                        SessionStatus::InterruptedAwaitingApproval
                    };
                }
                if no_more_pending {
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
            SemanticEventPayload::TurnCompleted { summary } => {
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
            SemanticEventPayload::ToolCallObserved { .. }
            | SemanticEventPayload::UserQuestionPending { .. }
            | SemanticEventPayload::UserQuestionAnswered { .. }
            | SemanticEventPayload::GraphNodeTransition { .. }
            | SemanticEventPayload::SubAgentSpawned { .. }
            | SemanticEventPayload::SubAgentCompleted { .. }
            | SemanticEventPayload::StagedDiffBatch { .. }
            | SemanticEventPayload::ArtifactPublished { .. }
            | SemanticEventPayload::PermissionModeChanged { .. } => {}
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

    pub fn backspace_sidebar_filter(&mut self) {
        if self.sidebar_filter.is_empty() {
            return;
        }
        let prev = prev_grapheme_boundary(&self.sidebar_filter, self.sidebar_filter.len());
        self.sidebar_filter.truncate(prev);
    }

    pub fn switch_active_session(&mut self, sid: SessionId) {
        self.active_session_id = Some(sid.clone());
        self.modal_diff_scroll = 0;
        self.max_modal_diff_scroll.set(0);
        self.active_approval = self
            .views
            .get(&sid)
            .and_then(|v| v.pending_approvals.values().next().cloned());
    }

    pub fn insert_input_str(&mut self, s: &str) {
        let idx = self.input_cursor.min(self.input.len());
        self.input.insert_str(idx, s);
        self.input_cursor = idx + s.len();
    }

    pub fn backspace_input(&mut self) {
        if self.input_cursor == 0 || self.input.is_empty() {
            return;
        }
        let prev = prev_grapheme_boundary(&self.input, self.input_cursor);
        self.input.drain(prev..self.input_cursor);
        self.input_cursor = prev;
    }

    pub fn delete_forward_input(&mut self) {
        if self.input_cursor >= self.input.len() || self.input.is_empty() {
            return;
        }
        let next = next_grapheme_boundary(&self.input, self.input_cursor);
        self.input.drain(self.input_cursor..next);
    }

    pub fn clear_input_to_start(&mut self) {
        if self.input_cursor == 0 {
            return;
        }
        self.input.drain(..self.input_cursor);
        self.input_cursor = 0;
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
        let trimmed = self.input.trim().to_string();
        self.input.clear();
        self.input_cursor = 0;
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }

    pub fn tick(&mut self) {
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

fn synthesize_approval_diff(req: &ApprovalRequest) -> String {
    format!(
        "--- a/nexus.policy.json\n+++ b/nexus.policy.json\n@@ -4,3 +4,5 @@\n   \"risk_tier\": \"{:?}\",\n-  \"pending_gate\": null\n+  \"approval_id\": \"{}\",\n+  \"summary\": \"{}\"\n",
        req.risk_level, req.approval_id, req.summary
    )
}
