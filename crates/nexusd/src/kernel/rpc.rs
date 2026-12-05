//! V2-A kernel RPCs served directly by `NexusEcosystemHub::handle_client_request`.

use crate::ecosystem::{NexusEcosystemHub, now_epoch_ms};
use crate::kernel::{is_human_origin, sha256_hex};
use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_pty_shim::{PtyShimClient, ShimRpcRequest};
use nexus_session::SessionManager;
use nexus_storage::SqliteStorage;
use nexus_tools::resolve_confined_path;
use nexus_types::{
    ArtifactId, ArtifactRecord, CallerOrigin, ProjectRecord, SectionId, SectionRecord, SessionId,
    SessionOrganizationMeta, SessionStatus, SubAgentRequest,
};
use serde_json::json;
use std::path::{Path, PathBuf};

fn err(code: &str, message: impl Into<String>) -> ServerResponse {
    ServerResponse::Error {
        code: code.to_string(),
        message: message.into(),
    }
}

fn storage_unavailable() -> ServerResponse {
    err(
        "ERR_STORAGE_UNAVAILABLE",
        "V2 kernel RPCs require nexusd durable SQLite storage",
    )
}

fn human_required(action: &str) -> ServerResponse {
    err(
        nexus_policy::ERR_AGENT_PRIVILEGE_DENIED,
        format!("'{action}' requires a verified human surface (CLI / Desktop)"),
    )
}

/// Detects the checked-out git branch for `root` by reading `.git/HEAD` (supports linked
/// worktrees whose `.git` is a `gitdir:` file). Detached HEADs return a short commit id.
pub(crate) fn detect_git_branch(root: &Path) -> Option<String> {
    let mut dir = Some(root);
    while let Some(d) = dir {
        let dot_git = d.join(".git");
        if dot_git.exists() {
            let git_dir: PathBuf = if dot_git.is_file() {
                let raw = std::fs::read_to_string(&dot_git).ok()?;
                let target = raw.trim().strip_prefix("gitdir:")?.trim().to_string();
                let p = PathBuf::from(&target);
                if p.is_absolute() { p } else { d.join(p) }
            } else {
                dot_git
            };
            let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
            let head = head.trim();
            return Some(match head.strip_prefix("ref: refs/heads/") {
                Some(branch) => branch.to_string(),
                None => head.chars().take(12).collect(),
            });
        }
        dir = d.parent();
    }
    None
}

impl NexusEcosystemHub {
    /// V2 entry point: serves every Track V2-A kernel RPC (projects, sections, session meta,
    /// fork, permission modes & rules, questions, artifacts, rollback, provider health, SubAgents)
    /// and falls back to the M2 ecosystem / Computer Use RPCs. `None` → `SessionManager`.
    pub async fn handle_client_request(
        &self,
        sessions: &SessionManager,
        caller_origin: CallerOrigin,
        client_label: &str,
        e2e_token: Option<&str>,
        req: &ClientRequest,
    ) -> Option<ServerResponse> {
        if caller_origin == CallerOrigin::Untrusted {
            return None;
        }
        if let Some(resp) = super::v4_control_plane::handle(self, sessions, caller_origin, req).await { return Some(resp); }
        if let Some(resp) = super::v4_marketplace::handle(self, caller_origin, req).await { return Some(resp); }
        if let Some(resp) = super::v4_scheduler::handle(self, sessions, caller_origin, req).await { return Some(resp); }
        if let Some(resp) = self
            .handle_v2_kernel_request(sessions, caller_origin, client_label, req)
            .await
        {
            return Some(resp);
        }
        if let Some(resp) = self
            .handle_v3_request(sessions, caller_origin, client_label, req)
            .await
        {
            return Some(resp);
        }
        self.try_handle_request(caller_origin, e2e_token, req).await
    }

    /// V3 flagship-parity RPCs: mid-turn control, context engine, plan/goal/undo, session hygiene.
    async fn handle_v3_request(
        &self,
        sessions: &SessionManager,
        caller_origin: CallerOrigin,
        client_label: &str,
        req: &ClientRequest,
    ) -> Option<ServerResponse> {
        if let Some(r) = self
            .handle_v3_control_request(sessions, caller_origin, client_label, req)
            .await
        {
            return Some(r);
        }
        if let Some(r) = self
            .handle_v3_context_request(sessions, caller_origin, req)
            .await
        {
            return Some(r);
        }
        if let Some(r) = self
            .handle_v3_plan_request(sessions, caller_origin, client_label, req)
            .await
        {
            return Some(r);
        }
        self.handle_v3_session_request(sessions, caller_origin, req)
            .await
    }

    /// Registers the daemon's current working directory as a project on boot so the project
    /// list is never empty. Idempotent (re-uses the row with the same `root_path`).
    pub async fn register_boot_workspace_project(&self) -> Option<ProjectRecord> {
        let root = std::env::current_dir().ok()?;
        self.register_project_record(None, &root.to_string_lossy())
            .await
            .ok()
    }

    async fn register_project_record(
        &self,
        name: Option<&str>,
        root_path: &str,
    ) -> Result<ProjectRecord, Box<ServerResponse>> {
        let storage = self
            .storage
            .as_ref()
            .ok_or_else(|| Box::new(storage_unavailable()))?;
        let root = PathBuf::from(root_path.trim());
        if root_path.trim().is_empty() {
            return Err(Box::new(err(
                "ERR_INVALID_PROJECT",
                "root_path must not be empty",
            )));
        }
        let canonical = std::fs::canonicalize(&root).unwrap_or(root);
        let root_str = canonical.to_string_lossy().into_owned();
        let display_name = name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                canonical
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| root_str.clone())
            });
        let existing = storage
            .get_workspace_project_by_root(&root_str)
            .map_err(|e| Box::new(err("ERR_STORAGE", e.to_string())))?;
        let record = ProjectRecord {
            project_id: existing
                .as_ref()
                .map(|p| p.project_id.clone())
                .unwrap_or_default(),
            name: display_name,
            root_path: root_str,
            git_branch: detect_git_branch(&canonical),
            updated_at_ms: now_epoch_ms(),
        };
        storage
            .upsert_workspace_project(&record)
            .await
            .map_err(|e| Box::new(err("ERR_STORAGE", e.to_string())))?;
        Ok(record)
    }

    pub(crate) fn default_session_meta(&self, session_id: &SessionId) -> SessionOrganizationMeta {
        let cfg_view = self
            .vault
            .redacted_config_view()
            .unwrap_or_else(|_| json!({}));
        SessionOrganizationMeta {
            session_id: session_id.clone(),
            section_id: None,
            parent_session_id: None,
            forked_from_ledger_seq: None,
            permission_mode: Self::default_permission_mode(&cfg_view),
            pinned: false,
            archived: false,
            active_subagents: Vec::new(),
        }
    }

    fn load_session_meta(
        &self,
        storage: &SqliteStorage,
        session_id: &SessionId,
    ) -> SessionOrganizationMeta {
        let mut meta = storage
            .get_session_meta(session_id)
            .ok()
            .flatten()
            .unwrap_or_else(|| self.default_session_meta(session_id));
        meta.active_subagents = self
            .kernel
            .active_subagents
            .lock()
            .get(session_id)
            .cloned()
            .unwrap_or_default();
        meta
    }

    async fn handle_v2_kernel_request(
        &self,
        sessions: &SessionManager,
        caller_origin: CallerOrigin,
        client_label: &str,
        req: &ClientRequest,
    ) -> Option<ServerResponse> {
        let storage = self.storage.as_ref();
        let resp = match req {
            ClientRequest::SetSessionBudget { session_id, budget } => {
                if !is_human_origin(caller_origin) {
                    return Some(human_required("set_session_budget"));
                }
                if sessions.get_actor(session_id).is_err() {
                    return Some(err(
                        "SESSION_NOT_FOUND",
                        format!("session not found: {session_id}"),
                    ));
                }
                if budget
                    .max_cost_usd
                    .is_some_and(|cost| !cost.is_finite() || cost < 0.0)
                {
                    return Some(err(
                        "ERR_INVALID_BUDGET",
                        "max_cost_usd must be finite and non-negative",
                    ));
                }
                self.kernel
                    .v3
                    .budgets
                    .lock()
                    .insert(session_id.clone(), budget.clone());
                ServerResponse::SessionBudgetSet {
                    session_id: session_id.clone(),
                }
            }
            ClientRequest::SetSessionSsePolicy { session_id, policy } => {
                if !is_human_origin(caller_origin) {
                    return Some(human_required("set_session_sse_policy"));
                }
                if sessions.get_actor(session_id).is_err() {
                    return Some(err(
                        "SESSION_NOT_FOUND",
                        format!("session not found: {session_id}"),
                    ));
                }
                self.kernel
                    .v3
                    .sse_policies
                    .lock()
                    .insert(session_id.clone(), policy.clone());
                ServerResponse::SessionSsePolicySet {
                    session_id: session_id.clone(),
                }
            }
            ClientRequest::CreateSession {
                command_id,
                project_id,
                title,
                workspace_root,
                permission_mode,
            } => {
                let canonical_root = match workspace_root {
                    Some(root) => match std::fs::canonicalize(root) {
                        Ok(path) if path.is_dir() => Some(path),
                        _ => {
                            return Some(err(
                                "ERR_INVALID_WORKSPACE_ROOT",
                                format!(
                                    "explicit workspace root is not an existing directory: {}",
                                    root.display()
                                ),
                            ));
                        }
                    },
                    None => None,
                };
                match sessions
                    .create_session_with_workspace(
                        command_id.clone(),
                        project_id.clone(),
                        title.clone(),
                        Vec::new(),
                        canonical_root,
                    )
                    .await
                {
                    Ok(mut summary) => {
                        if let Some(mode) = permission_mode {
                            self.kernel.v3.permission_modes.lock().insert(summary.session_id.clone(), *mode);
                            if let Some(storage) = storage {
                                let mut meta = self.default_session_meta(&summary.session_id);
                                meta.permission_mode = *mode;
                                if let Err(e) =
                                    storage.upsert_session_meta(&meta, now_epoch_ms()).await
                                {
                                    return Some(err("ERR_STORAGE", e.to_string()));
                                }
                            }
                            if let Ok(actor) = sessions.get_actor(&summary.session_id) {
                                let _ = actor.commit_event(SemanticEventPayload::PermissionModeChanged {
                                    mode: *mode, changed_by: client_label.to_string(),
                                }, None).await;
                                summary = actor.summary().await.unwrap_or(summary);
                            }
                        }
                        ServerResponse::SessionCreated { summary }
                    }
                    Err(e) => e.to_server_error_response(),
                }
            }
            ClientRequest::ListProjects => match storage {
                None => storage_unavailable(),
                Some(s) => {
                    let mut projects = s.list_workspace_projects().unwrap_or_default();
                    if projects.is_empty()
                        && let Some(boot) = self.register_boot_workspace_project().await
                    {
                        projects.push(boot);
                    }
                    ServerResponse::ProjectList { projects }
                }
            },
            ClientRequest::RegisterProject {
                name, root_path, ..
            } => match self.register_project_record(Some(name), root_path).await {
                Ok(project) => ServerResponse::ProjectRegistered { project },
                Err(e) => *e,
            },
            ClientRequest::ListSections { project_id } => match storage {
                None => storage_unavailable(),
                Some(s) => match s.list_sections(project_id.as_ref()) {
                    Ok(sections) => ServerResponse::SectionList { sections },
                    Err(e) => err("ERR_STORAGE", e.to_string()),
                },
            },
            ClientRequest::UpsertSection {
                section_id,
                project_id,
                name,
                sort_order,
                collapsed,
                ..
            } => match storage {
                None => storage_unavailable(),
                Some(s) => {
                    if name.trim().is_empty() {
                        return Some(err("ERR_INVALID_SECTION", "section name must not be empty"));
                    }
                    let section = SectionRecord {
                        section_id: section_id.clone().unwrap_or_else(SectionId::new),
                        project_id: project_id.clone(),
                        name: name.trim().to_string(),
                        sort_order: *sort_order,
                        collapsed: *collapsed,
                        updated_at_ms: now_epoch_ms(),
                    };
                    match s.upsert_section(&section).await {
                        Ok(()) => ServerResponse::SectionUpserted { section },
                        Err(e) => err("ERR_STORAGE", e.to_string()),
                    }
                }
            },
            ClientRequest::ListSessionMeta { project_id } => match storage {
                None => storage_unavailable(),
                Some(s) => {
                    let summaries = s.list_sessions().unwrap_or_default();
                    let items = summaries
                        .iter()
                        .filter(|sum| project_id.as_ref().is_none_or(|p| &sum.project_id == p))
                        .map(|sum| self.load_session_meta(s, &sum.session_id))
                        .collect();
                    ServerResponse::SessionMetaList { items }
                }
            },
            ClientRequest::MoveSessionToSection {
                command_id,
                session_id,
                section_id,
                pinned,
                target_project_id,
            } => match storage {
                None => storage_unavailable(),
                Some(s) => {
                    let Ok(actor) = sessions.get_actor(session_id) else {
                        return Some(err(
                            "SESSION_NOT_FOUND",
                            format!("session not found: {session_id}"),
                        ));
                    };
                    if let Some(sec) = section_id
                        && s.get_section(sec).ok().flatten().is_none()
                    {
                        return Some(err(
                            "ERR_SECTION_NOT_FOUND",
                            format!("section not found: {sec}"),
                        ));
                    }
                    if let Some(target_pid) = target_project_id {
                        let (next_wp, next_branch) = match s.get_workspace_project(target_pid) {
                            Ok(Some(proj)) => (Some(Some(proj.root_path)), Some(proj.git_branch)),
                            _ => (None, None),
                        };
                        if let Err(e) = actor
                            .set_project_id(target_pid.clone(), next_wp, next_branch)
                            .await
                        {
                            return Some(e.to_server_error_response());
                        }
                    }
                    let mut meta = self.load_session_meta(s, session_id);
                    meta.section_id = section_id.clone();
                    if let Some(p) = pinned {
                        meta.pinned = *p;
                    }
                    if let Err(e) = s.upsert_session_meta(&meta, now_epoch_ms()).await {
                        return Some(err("ERR_STORAGE", e.to_string()));
                    }
                    let rev = actor.summary().await.map(|x| x.state_rev).unwrap_or(0);
                    ServerResponse::CommandApplied {
                        command_id: command_id.clone(),
                        new_state_rev: rev,
                    }
                }
            },
            ClientRequest::DeleteSession {
                command_id,
                session_id,
            } => {
                if !is_human_origin(caller_origin) {
                    return Some(human_required("delete_session"));
                }
                let ptys_to_kill: Vec<(u64, String)> = {
                    let mut guard = self.session_ptys.lock();
                    let keys: Vec<(SessionId, u64)> = guard
                        .keys()
                        .filter(|(sid, _)| sid == session_id)
                        .cloned()
                        .collect();
                    keys.into_iter()
                        .filter_map(|k| guard.remove(&k).map(|shim| (k.1, shim)))
                        .collect()
                };
                if let Some(socket) = self.pty_shim_socket.as_ref() {
                    let client = PtyShimClient::new(socket);
                    for (_, shim_id) in ptys_to_kill {
                        let _ = client.call(&ShimRpcRequest::Kill { pty_id: shim_id }).await;
                    }
                }
                self.kernel.v3.permission_modes.lock().remove(session_id);
                self.kernel.v3.budgets.lock().remove(session_id);
                self.kernel.v3.sse_policies.lock().remove(session_id);
                self.kernel.active_subagents.lock().remove(session_id);
                match sessions.delete_session(session_id).await {
                    Ok(rev) => ServerResponse::CommandApplied {
                        command_id: command_id.clone(),
                        new_state_rev: rev,
                    },
                    Err(e) => e.to_server_error_response(),
                }
            }
            ClientRequest::ArchiveSession {
                command_id,
                session_id,
                archived,
            } => {
                if !is_human_origin(caller_origin) {
                    return Some(human_required("archive_session"));
                }
                match storage {
                    None => storage_unavailable(),
                    Some(s) => {
                        let Ok(actor) = sessions.get_actor(session_id) else {
                            return Some(err(
                                "SESSION_NOT_FOUND",
                                format!("session not found: {session_id}"),
                            ));
                        };
                        let mut meta = self.load_session_meta(s, session_id);
                        meta.archived = *archived;
                        if let Err(e) = s.upsert_session_meta(&meta, now_epoch_ms()).await {
                            return Some(err("ERR_STORAGE", e.to_string()));
                        }
                        let rev = actor.summary().await.map(|x| x.state_rev).unwrap_or(0);
                        ServerResponse::CommandApplied {
                            command_id: command_id.clone(),
                            new_state_rev: rev,
                        }
                    }
                }
            }
            ClientRequest::ForkSession {
                command_id,
                parent_session_id,
                at_ledger_seq,
                title,
                target_project_id,
                target_section_id,
            } => match storage {
                None => storage_unavailable(),
                Some(s) => {
                    let parsed_target_section = match target_section_id {
                        Some(raw) => {
                            let trimmed = raw.trim();
                            if trimmed.is_empty() {
                                Some(None)
                            } else {
                                let sec_id = SectionId(trimmed.to_string());
                                if s.get_section(&sec_id).ok().flatten().is_none() {
                                    return Some(err(
                                        "ERR_SECTION_NOT_FOUND",
                                        format!("section not found: {sec_id}"),
                                    ));
                                }
                                Some(Some(sec_id))
                            }
                        }
                        None => None,
                    };
                    let parent_project_id = match sessions.get_actor(parent_session_id) {
                        Ok(a) => a.summary().await.ok().map(|sum| sum.project_id),
                        Err(_) => None,
                    };
                    match sessions
                        .fork_session_into(
                            command_id.clone(),
                            parent_session_id,
                            *at_ledger_seq,
                            title.clone(),
                            target_project_id.clone(),
                        )
                        .await
                    {
                        Ok((summary, cutoff)) => {
                            let parent_meta = self.load_session_meta(s, parent_session_id);
                            let same_project = parent_project_id
                                .as_ref()
                                .is_none_or(|pid| pid == &summary.project_id);
                            let resolved_section = match parsed_target_section {
                                Some(explicit) => explicit,
                                None if same_project => parent_meta.section_id.clone(),
                                None => None,
                            };
                            let meta = SessionOrganizationMeta {
                                session_id: summary.session_id.clone(),
                                section_id: resolved_section,
                                parent_session_id: Some(parent_session_id.clone()),
                                forked_from_ledger_seq: Some(cutoff),
                                permission_mode: parent_meta.permission_mode,
                                pinned: false,
                                archived: false,
                                active_subagents: Vec::new(),
                            };
                            self.kernel
                                .v3
                                .permission_modes
                                .lock()
                                .insert(summary.session_id.clone(), meta.permission_mode);
                            if let Err(e) = s.upsert_session_meta(&meta, now_epoch_ms()).await {
                                return Some(err("ERR_STORAGE", e.to_string()));
                            }
                            ServerResponse::SessionForked { summary, meta }
                        }
                        Err(e) => e.to_server_error_response(),
                    }
                }
            },
            ClientRequest::SetSessionPermissionMode {
                command_id,
                session_id,
                mode,
            } => {
                if !is_human_origin(caller_origin) {
                    return Some(human_required("set_session_permission_mode"));
                }
                match storage {
                    None => storage_unavailable(),
                    Some(s) => {
                        let Ok(actor) = sessions.get_actor(session_id) else {
                            return Some(err(
                                "SESSION_NOT_FOUND",
                                format!("session not found: {session_id}"),
                            ));
                        };
                        let mut meta = self.load_session_meta(s, session_id);
                        meta.permission_mode = *mode;
                        if let Err(e) = s.upsert_session_meta(&meta, now_epoch_ms()).await {
                            return Some(err("ERR_STORAGE", e.to_string()));
                        }
                        self.kernel.v3.permission_modes.lock().insert(session_id.clone(), *mode);
                        match actor
                            .commit_event(
                                SemanticEventPayload::PermissionModeChanged {
                                    mode: *mode,
                                    changed_by: client_label.to_string(),
                                },
                                None,
                            )
                            .await
                        {
                            Ok(ev) => ServerResponse::CommandApplied {
                                command_id: command_id.clone(),
                                new_state_rev: ev.state_rev,
                            },
                            Err(e) => e.to_server_error_response(),
                        }
                    }
                }
            }
            ClientRequest::ListPermissionRules => match storage {
                None => storage_unavailable(),
                Some(s) => match s.list_permission_rules() {
                    Ok(rules) => ServerResponse::PermissionRuleList { rules },
                    Err(e) => err("ERR_STORAGE", e.to_string()),
                },
            },
            ClientRequest::UpsertPermissionRule { command_id, rule } => {
                if !is_human_origin(caller_origin) {
                    return Some(human_required("upsert_permission_rule"));
                }
                match storage {
                    None => storage_unavailable(),
                    Some(s) => {
                        if rule.tool_pattern.trim().is_empty() {
                            return Some(err("ERR_INVALID_RULE", "tool_pattern must not be empty"));
                        }
                        let mut r = rule.clone();
                        if r.created_at_ms == 0 {
                            r.created_at_ms = now_epoch_ms();
                        }
                        if r.scope.trim().is_empty() {
                            r.scope = "global".into();
                        }
                        match s.upsert_permission_rule(&r).await {
                            Ok(()) => ServerResponse::CommandApplied {
                                command_id: command_id.clone(),
                                new_state_rev: s
                                    .list_permission_rules()
                                    .map(|v| v.len() as u64)
                                    .unwrap_or(0),
                            },
                            Err(e) => err("ERR_STORAGE", e.to_string()),
                        }
                    }
                }
            }
            ClientRequest::DeletePermissionRule {
                command_id,
                rule_id,
            } => {
                if !is_human_origin(caller_origin) {
                    return Some(human_required("delete_permission_rule"));
                }
                match storage {
                    None => storage_unavailable(),
                    Some(s) => match s.delete_permission_rule(rule_id).await {
                        Ok(true) => ServerResponse::CommandApplied {
                            command_id: command_id.clone(),
                            new_state_rev: s
                                .list_permission_rules()
                                .map(|v| v.len() as u64)
                                .unwrap_or(0),
                        },
                        Ok(false) => err(
                            "ERR_RULE_NOT_FOUND",
                            format!("permission rule not found: {rule_id}"),
                        ),
                        Err(e) => err("ERR_STORAGE", e.to_string()),
                    },
                }
            }
            ClientRequest::AnswerUserQuestion {
                command_id,
                session_id,
                question_id,
                answers,
            } => {
                if !is_human_origin(caller_origin) {
                    return Some(human_required("answer_user_question"));
                }
                let pending = {
                    let mut guard = self.kernel.pending_questions.lock();
                    match guard.get(question_id) {
                        Some(p) if &p.session_id == session_id => guard.remove(question_id),
                        Some(_) => {
                            return Some(err(
                                "ERR_QUESTION_SESSION_MISMATCH",
                                "question belongs to a different session",
                            ));
                        }
                        None => None,
                    }
                };
                let Some(pending) = pending else {
                    return Some(err(
                        "ERR_QUESTION_NOT_FOUND",
                        format!("no pending question {question_id} (already answered or expired)"),
                    ));
                };
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(err(
                        "SESSION_NOT_FOUND",
                        format!("session not found: {session_id}"),
                    ));
                };
                let committed = actor
                    .commit_event(
                        SemanticEventPayload::UserQuestionAnswered {
                            question_id: question_id.clone(),
                            answers: answers.clone(),
                            answered_by: client_label.to_string(),
                        },
                        Some(SessionStatus::Running),
                    )
                    .await;
                let _ = pending.reply.send(answers.clone());
                match committed {
                    Ok(ev) => ServerResponse::CommandApplied {
                        command_id: command_id.clone(),
                        new_state_rev: ev.state_rev,
                    },
                    Err(e) => e.to_server_error_response(),
                }
            }
            ClientRequest::ListArtifacts { session_id } => match storage {
                None => storage_unavailable(),
                Some(s) => match s.list_artifacts(session_id.as_ref()) {
                    Ok(artifacts) => ServerResponse::ArtifactList { artifacts },
                    Err(e) => err("ERR_STORAGE", e.to_string()),
                },
            },
            ClientRequest::CreateArtifact {
                session_id,
                title,
                kind,
                language,
                content,
                ..
            } => match storage {
                None => storage_unavailable(),
                Some(s) => {
                    let Ok(actor) = sessions.get_actor(session_id) else {
                        return Some(err(
                            "SESSION_NOT_FOUND",
                            format!("session not found: {session_id}"),
                        ));
                    };
                    let now = now_epoch_ms();
                    let artifact = ArtifactRecord {
                        artifact_id: ArtifactId::new(),
                        session_id: session_id.clone(),
                        title: title.clone(),
                        kind: *kind,
                        language: language.clone(),
                        content: content.clone(),
                        created_at_ms: now,
                        updated_at_ms: now,
                    };
                    if let Err(e) = s.upsert_artifact(&artifact).await {
                        return Some(err("ERR_STORAGE", e.to_string()));
                    }
                    let _ = actor
                        .commit_event(
                            SemanticEventPayload::ArtifactPublished {
                                artifact: artifact.clone(),
                            },
                            None,
                        )
                        .await;
                    ServerResponse::ArtifactCreated { artifact }
                }
            },
            ClientRequest::RollbackDiffBatch {
                session_id,
                batch_id,
                ..
            } => match storage {
                None => storage_unavailable(),
                Some(s) => {
                    self.rollback_diff_batch(sessions, s, session_id, batch_id)
                        .await
                }
            },
            ClientRequest::ProviderHealthStatus => {
                let cfg_view = self
                    .vault
                    .redacted_config_view()
                    .unwrap_or_else(|_| json!({}));
                let _ = self.refresh_router_pools(&cfg_view);
                let router = self.router();
                ServerResponse::ProviderHealthReport {
                    entries: router.health_snapshot(),
                    total_cost_usd: router.total_cost_usd(),
                }
            }
            ClientRequest::DispatchSubAgent { request, .. } => {
                self.dispatch_subagent_background(sessions, request.clone())
            }
            _ => return None,
        };
        Some(resp)
    }

    fn dispatch_subagent_background(
        &self,
        sessions: &SessionManager,
        request: SubAgentRequest,
    ) -> ServerResponse {
        if self.storage.is_none() {
            return storage_unavailable();
        }
        if sessions.get_actor(&request.parent_session_id).is_err() {
            return err(
                "SESSION_NOT_FOUND",
                format!("parent session not found: {}", request.parent_session_id),
            );
        }
        let run_id = request.run_id.clone();
        let hub = self.clone();
        let sessions = sessions.clone();
        tokio::spawn(async move {
            let _ = hub.run_subagent(&sessions, request, 0).await;
        });
        ServerResponse::SubAgentDispatched {
            run_id,
            status: "running".into(),
        }
    }

    /// Atomically restores every file of a staged 2PC batch to its exact pre-edit bytes after a
    /// CAS check that each file still matches the batch's recorded post-edit SHA-256.
    pub(crate) async fn rollback_diff_batch(
        &self,
        sessions: &SessionManager,
        storage: &SqliteStorage,
        session_id: &SessionId,
        batch_id: &nexus_types::DiffBatchId,
    ) -> ServerResponse {
        let record = match storage.get_staged_diff_batch(batch_id) {
            Ok(Some(r)) => r,
            Ok(None) => {
                return err(
                    "ERR_DIFF_BATCH_NOT_FOUND",
                    format!("diff batch not found: {batch_id}"),
                );
            }
            Err(e) => return err("ERR_STORAGE", e.to_string()),
        };
        if &record.summary.session_id != session_id {
            return err(
                "ERR_DIFF_BATCH_SESSION_MISMATCH",
                "diff batch belongs to a different session",
            );
        }
        if record.rolled_back {
            return err(
                "ERR_DIFF_BATCH_ALREADY_ROLLED_BACK",
                format!("diff batch {batch_id} was already rolled back"),
            );
        }
        let Ok(actor) = sessions.get_actor(session_id) else {
            return err(
                "SESSION_NOT_FOUND",
                format!("session not found: {session_id}"),
            );
        };
        let summary = match actor.summary().await {
            Ok(s) => s,
            Err(e) => return e.to_server_error_response(),
        };
        let root = match self.memory.as_ref() {
            Some(m) => crate::ecosystem::resolve_session_workspace_root(&summary, m),
            None => std::env::current_dir().unwrap_or_default(),
        };

        // Phase 1: CAS validation of every file (no writes yet).
        let mut plan = Vec::with_capacity(record.snapshots.len());
        for snap in &record.snapshots {
            let full = match resolve_confined_path(&root, &snap.path) {
                Ok(p) => p,
                Err(e) => {
                    let abs = PathBuf::from(&snap.path);
                    let clean_abs = abs.is_absolute()
                        && !abs
                            .components()
                            .any(|c| matches!(c, std::path::Component::ParentDir));
                    if clean_abs {
                        abs
                    } else {
                        return err("ERR_ROLLBACK_PATH", e.to_string());
                    }
                }
            };
            let current = std::fs::read(&full).ok().map(|b| sha256_hex(&b));
            if current != snap.after_sha256 {
                return err(
                    "ERR_ROLLBACK_CAS_CONFLICT",
                    format!(
                        "`{}` changed after batch {batch_id} (expected sha256 {:?}, found {:?}); refusing to overwrite",
                        snap.path, snap.after_sha256, current
                    ),
                );
            }
            plan.push((full, snap));
        }

        // Phase 2: stage every restore into a sibling temp file, then rename all into place.
        let mut staged: Vec<(PathBuf, Option<PathBuf>)> = Vec::with_capacity(plan.len());
        for (full, snap) in &plan {
            match &snap.before_bytes {
                Some(bytes) => {
                    let tmp = full.with_file_name(format!(
                        ".{}.nexus-rollback-{}",
                        full.file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        ulid::Ulid::new()
                    ));
                    if let Some(parent) = tmp.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    if let Err(e) = std::fs::write(&tmp, bytes) {
                        for (_, t) in &staged {
                            if let Some(t) = t {
                                let _ = std::fs::remove_file(t);
                            }
                        }
                        return err("ERR_ROLLBACK_IO", e.to_string());
                    }
                    staged.push((full.clone(), Some(tmp)));
                }
                None => staged.push((full.clone(), None)),
            }
        }
        let mut restored_files = Vec::with_capacity(staged.len());
        for ((full, tmp), (_, snap)) in staged.into_iter().zip(plan.iter()) {
            let res = match tmp {
                Some(t) => std::fs::rename(&t, &full),
                None => match std::fs::remove_file(&full) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    other => other,
                },
            };
            if let Err(e) = res {
                return err("ERR_ROLLBACK_IO", format!("{}: {e}", snap.path));
            }
            restored_files.push(snap.path.clone());
        }

        let _ = storage.mark_staged_diff_batch_rolled_back(batch_id).await;
        let mut summary_after = record.summary.clone();
        summary_after.rollback_available = false;
        let _ = actor
            .commit_event(
                SemanticEventPayload::StagedDiffBatch {
                    batch: summary_after,
                },
                None,
            )
            .await;
        ServerResponse::DiffBatchRolledBack {
            batch_id: batch_id.clone(),
            restored_files,
        }
    }
}
