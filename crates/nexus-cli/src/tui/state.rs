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
use super::text_width::{next_grapheme_boundary, prev_grapheme_boundary};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneFocus {
    Sidebar,
    Transcript,
    DiffPane,
    PtyPane,
    Input,
}

impl PaneFocus {
    pub fn next(self) -> Self {
        match self {
            Self::Input => Self::Sidebar,
            Self::Sidebar => Self::Transcript,
            Self::Transcript => Self::DiffPane,
            Self::DiffPane => Self::PtyPane,
            Self::PtyPane => Self::Input,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Input => Self::PtyPane,
            Self::PtyPane => Self::DiffPane,
            Self::DiffPane => Self::Transcript,
            Self::Transcript => Self::Sidebar,
            Self::Sidebar => Self::Input,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastTone {
    Positive,
    Neutral,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranscriptEntry {
    Milestone(String),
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
    pub telemetry: TelemetrySnapshot,
    pub seen_ledger_seqs: BTreeSet<u64>,
    pub pending_approvals: BTreeMap<ApprovalId, ApprovalRequest>,
}

impl SessionViewProjection {
    pub fn with_pty_size(rows: u16, cols: u16) -> Self {
        Self {
            messages: Vec::new(),
            reasoning_collapsed: false,
            // UIOS Truthful Empty State: live sessions start with empty diff until actual diff/gate arrives!
            diff_preview: String::new(),
            diff_scroll: 0,
            transcript_scroll: 0,
            max_diff_scroll: Cell::new(0),
            max_transcript_scroll: Cell::new(0),
            pty_parser: vt100::Parser::new(rows.max(2), cols.max(8), 200),
            telemetry: TelemetrySnapshot::default(),
            seen_ledger_seqs: BTreeSet::new(),
            pending_approvals: BTreeMap::new(),
        }
    }
}

impl Default for SessionViewProjection {
    fn default() -> Self {
        Self::with_pty_size(16, 72)
    }
}

pub struct TuiState {
    pub connection: ConnectionStatus,
    pub sessions: Vec<SessionSummary>,
    pub views: BTreeMap<SessionId, SessionViewProjection>,
    pub active_session_id: Option<SessionId>,
    pub selected_sidebar_idx: usize,
    pub sidebar_filter: String,
    pub filtering_sidebar: bool,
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
            sessions: Vec::new(),
            views: BTreeMap::new(),
            active_session_id: None,
            selected_sidebar_idx: 0,
            sidebar_filter: String::new(),
            filtering_sidebar: false,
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
            // Preserve an explicitly known branch if incoming summary left it unset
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
            ServerResponse::AlreadyResolvedIdempotent {
                current_state_rev,
                resolved_by,
                ..            } => {
                let target_pair = self
                    .last_dispatched_approval
                    .take()
                    .or_else(|| {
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
                view.messages
                    .push(TranscriptEntry::Milestone(format!("会话已创建：{title}")));
            }
            SemanticEventPayload::UserPromptCommitted { prompt } => {
                if let Some(summary) = self.sessions.iter_mut().find(|s| s.session_id == sid) {
                    summary.status = SessionStatus::Running;
                }
                view.telemetry.node_status = GraphNodeStatus::Running;
                view.telemetry.current_node = "ReasonNode ⇄ ActNode".to_string();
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
                view.telemetry.current_node = "InterruptGate(L1)".to_string();
                view.telemetry.metrics.policy_intercept_l1_count += 1;
                view.pending_approvals
                    .insert(request.approval_id.clone(), request.clone());
                view.messages.push(TranscriptEntry::Milestone(format!(
                    "⏸ 挂起等待 L1 敏感审批：{} ({})",
                    request.title, request.summary
                )));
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
                    view.telemetry.current_node = "ActNode(Resumed)".to_string();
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

                // Always reconcile toast if it was provisional (even on reconnect replay)!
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
                view.messages
                    .push(TranscriptEntry::Milestone(format!("✓ 回合完成：{summary}")));
            }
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

        // Stabilize viewport when user has scrolled up reading history during live streaming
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

    pub fn select_next_session(&mut self) {
        let visible: Vec<SessionId> = self
            .visible_sessions()
            .into_iter()
            .map(|(_, s)| s.session_id.clone())
            .collect();
        if visible.is_empty() {
            self.selected_sidebar_idx = 0;
            return;
        }
        let cur_pos = self
            .active_session_id
            .as_ref()
            .and_then(|active| visible.iter().position(|id| id == active))
            .unwrap_or_else(|| self.selected_sidebar_idx.min(visible.len() - 1));
        let next_pos = (cur_pos + 1) % visible.len();
        self.selected_sidebar_idx = next_pos;
        let sid = visible[next_pos].clone();
        self.switch_active_session(sid);
    }

    pub fn select_prev_session(&mut self) {
        let visible: Vec<SessionId> = self
            .visible_sessions()
            .into_iter()
            .map(|(_, s)| s.session_id.clone())
            .collect();
        if visible.is_empty() {
            self.selected_sidebar_idx = 0;
            return;
        }
        let cur_pos = self
            .active_session_id
            .as_ref()
            .and_then(|active| visible.iter().position(|id| id == active))
            .unwrap_or_else(|| self.selected_sidebar_idx.min(visible.len() - 1));
        let prev_pos = if cur_pos == 0 {
            visible.len() - 1
        } else {
            cur_pos - 1
        };
        self.selected_sidebar_idx = prev_pos;
        let sid = visible[prev_pos].clone();
        self.switch_active_session(sid);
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
        self.input_cursor = 0;
    }

    pub fn move_cursor_end(&mut self) {
        self.input_cursor = self.input.len();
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
