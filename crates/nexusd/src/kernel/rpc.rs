//! V2-A kernel RPCs served directly by `NexusEcosystemHub::handle_client_request`.

use crate::ecosystem::{NexusEcosystemHub, now_epoch_ms};
use crate::kernel::{is_human_origin, sha256_hex};
use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_pty_shim::{PtyShimClient, ShimRpcRequest};
use nexus_session::SessionManager;
use nexus_storage::{SessionDocKind, SqliteStorage};
use nexus_tools::{GitWorktreePrEngine, resolve_confined_path};
use nexus_types::{
    ArtifactId, ArtifactRecord, CallerOrigin, ProjectId, ProjectInitKind, ProjectRecord,
    ProjectWorkspaceConfig, SectionId, SectionRecord, SessionId, SessionOrganizationMeta,
    SessionStatus, SubAgentRequest, SubAgentRunId,
};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

const PROJECT_CFG_SESSION_ID: &str = "__project_cfg__";

/// Expands a leading `~` or `~/...` into an absolute path under `$HOME`.
/// Prevents ever creating literal `~` directories on disk.
pub(crate) fn expand_tilde_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err("path must be non-empty and must not contain NUL bytes".into());
    }
    if trimmed == "~" {
        let home = std::env::var("HOME")
            .map_err(|_| "HOME environment variable is not set for `~` expansion".to_string())?;
        if home.trim().is_empty() {
            return Err("HOME environment variable is empty".into());
        }
        return Ok(PathBuf::from(home));
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        let home = std::env::var("HOME")
            .map_err(|_| "HOME environment variable is not set for `~/` expansion".to_string())?;
        if home.trim().is_empty() {
            return Err("HOME environment variable is empty".into());
        }
        return Ok(PathBuf::from(home).join(rest));
    }
    if trimmed.starts_with('~') {
        return Err(format!(
            "unsupported tilde user prefix in path: `{trimmed}` (use `~/...` or an absolute path)"
        ));
    }
    Ok(PathBuf::from(trimmed))
}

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
        if let Some(resp) = super::v4_github::handle(self, sessions, caller_origin, req).await { return Some(resp); }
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

    /// Registers a safe non-root default workspace directory as a project on boot so the project
    /// list is never empty (never registering `/` when macOS launches `.app` with `cwd == "/"`).
    /// Idempotent (re-uses the row with the same `root_path`).
    pub async fn register_boot_workspace_project(&self) -> Option<ProjectRecord> {
        let root = crate::ecosystem::safe_default_workspace_root();
        self.register_project_record(None, &root.to_string_lossy())
            .await
            .ok()
    }

    pub(crate) fn load_project_workspace_config(
        &self,
        project_id: &ProjectId,
    ) -> Option<ProjectWorkspaceConfig> {
        let storage = self.storage.as_ref()?;
        let key = format!("project_cfg:{}", project_id.as_str());
        let val = storage
            .get_session_doc(
                SessionDocKind::RuntimeState,
                &SessionId(PROJECT_CFG_SESSION_ID.into()),
                &key,
            )
            .ok()??;
        serde_json::from_value(val).ok()
    }

    pub(crate) async fn save_project_workspace_config(&self, cfg: &ProjectWorkspaceConfig) {
        if let Some(storage) = self.storage.as_ref()
            && let Ok(val) = serde_json::to_value(cfg)
        {
            let key = format!("project_cfg:{}", cfg.project_id);
            let _ = storage
                .upsert_session_doc(
                    SessionDocKind::RuntimeState,
                    &SessionId(PROJECT_CFG_SESSION_ID.into()),
                    &key,
                    &val,
                    cfg.updated_at_ms,
                )
                .await;
        }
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
        let root = expand_tilde_path(root_path)
            .map_err(|msg| Box::new(err("ERR_INVALID_PROJECT", msg)))?;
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
                let mut canonical_root = match workspace_root {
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
                if canonical_root.is_none()
                    && let Some(cfg) = self.load_project_workspace_config(project_id)
                    && cfg.worktree_by_default
                    && let Some(st) = storage
                    && let Ok(Some(proj)) = st.get_workspace_project(project_id)
                {
                    let proj_root = PathBuf::from(&proj.root_path);
                    if proj_root.is_dir() && detect_git_branch(&proj_root).is_some() {
                        tracing::info!(
                            project_id = %project_id,
                            root = %proj_root.display(),
                            "worktree_by_default enabled; provisioning isolated session worktree"
                        );
                        let short_id: String = ulid::Ulid::new()
                            .to_string()
                            .chars()
                            .take(10)
                            .collect::<String>()
                            .to_ascii_lowercase();
                        let wt_dir = proj_root
                            .join(".nexus-worktrees")
                            .join(format!("ses-{short_id}"));
                        let branch_name = format!("nexus/ses-{short_id}");
                        let root_clone = proj_root.clone();
                        let wt_clone = wt_dir.clone();
                        let created = tokio::task::spawn_blocking(move || {
                            let git_bin = if Path::new("/usr/bin/git").exists() {
                                PathBuf::from("/usr/bin/git")
                            } else {
                                PathBuf::from("git")
                            };
                            let has_head = std::process::Command::new(&git_bin)
                                .current_dir(&root_clone)
                                .args(["rev-parse", "--verify", "HEAD"])
                                .env("GIT_TERMINAL_PROMPT", "0")
                                .output()
                                .map(|o| o.status.success())
                                .unwrap_or(false);
                            if !has_head {
                                return Err("repository has no commits yet".to_string());
                            }
                            if let Some(parent) = wt_clone.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            GitWorktreePrEngine::new()
                                .create_worktree(&root_clone, &wt_clone, &branch_name, None)
                                .map(|_| wt_clone)
                                .map_err(|e| e.to_string())
                        })
                        .await;
                        match created {
                            Ok(Ok(wt_path)) => {
                                canonical_root = std::fs::canonicalize(&wt_path).ok().or(Some(wt_path));
                            }
                            Ok(Err(reason)) => {
                                tracing::info!(
                                    project_id = %project_id,
                                    reason = %reason,
                                    "worktree_by_default fallback to project root"
                                );
                            }
                            Err(e) => {
                                tracing::warn!(
                                    project_id = %project_id,
                                    error = %e,
                                    "worktree_by_default spawn_blocking join error"
                                );
                            }
                        }
                    }
                }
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
            ClientRequest::InitWorkspaceProject {
                kind,
                name,
                local_path,
                remote_url,
                default_branch,
                worktree_by_default,
                init_script,
                ..
            } => {
                if !is_human_origin(caller_origin) {
                    return Some(human_required("init_workspace_project"));
                }
                self.init_workspace_project(
                    *kind,
                    name,
                    local_path,
                    remote_url.as_deref(),
                    default_branch.as_deref(),
                    *worktree_by_default,
                    init_script.as_deref(),
                )
                .await
            }
            ClientRequest::GetProjectWorkspaceConfig { project_id } => {
                if storage.is_none() {
                    return Some(storage_unavailable());
                }
                ServerResponse::ProjectWorkspaceConfigResult {
                    config: self.load_project_workspace_config(project_id),
                }
            }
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
                let Ok(actor) = sessions.get_actor(session_id) else {
                    return Some(err(
                        "SESSION_NOT_FOUND",
                        format!("session not found: {session_id}"),
                    ));
                };
                if let Some(pending) = pending {
                    self.kernel.v3.reorientation_stop_gate.lock().remove(session_id);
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
                    self.mark_persisted_question_status(
                        session_id,
                        question_id,
                        "answered",
                        Some(answers),
                        Some(client_label),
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
                } else if let Some(persisted) = self.load_persisted_question(session_id, question_id) {
                    let status = persisted
                        .get("status")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("unknown");
                    match status {
                        "pending" => {
                            self.kernel.v3.reorientation_stop_gate.lock().remove(session_id);
                            // Daemon restarted while question was pending: durably record answer and
                            // enqueue a continuation turn so the human answer is never lost!
                            self.mark_persisted_question_status(
                                session_id,
                                question_id,
                                "answered",
                                Some(answers),
                                Some(client_label),
                            )
                            .await;
                            let _ = actor
                                .commit_event(
                                    SemanticEventPayload::UserQuestionAnswered {
                                        question_id: question_id.clone(),
                                        answers: answers.clone(),
                                        answered_by: client_label.to_string(),
                                    },
                                    Some(SessionStatus::Idle),
                                )
                                .await;
                            let resume_prompt = format!(
                                "Resuming after answered user question {question_id}:\n{}",
                                serde_json::to_string_pretty(answers).unwrap_or_default()
                            );
                            let (_, rev) = self
                                .enqueue_prompt(
                                    sessions,
                                    &actor,
                                    session_id,
                                    resume_prompt,
                                    Vec::new(),
                                    None,
                                )
                                .await;
                            ServerResponse::CommandApplied {
                                command_id: command_id.clone(),
                                new_state_rev: rev,
                            }
                        }
                        "cancelled" => err(
                            "ERR_QUESTION_CANCELLED",
                            format!("question {question_id} was cancelled and cannot be answered"),
                        ),
                        "expired" => err(
                            "ERR_QUESTION_EXPIRED",
                            format!("question {question_id} already expired"),
                        ),
                        "answered" => err(
                            "ERR_QUESTION_NOT_FOUND",
                            format!("question {question_id} already answered"),
                        ),
                        other => err(
                            "ERR_QUESTION_NOT_FOUND",
                            format!("question {question_id} is not pending (status={other})"),
                        ),
                    }
                } else {
                    err(
                        "ERR_QUESTION_NOT_FOUND",
                        format!("no pending question {question_id} (already answered or expired)"),
                    )
                }
            }
            ClientRequest::ListPendingQuestions { session_id } => {
                let mut items: Vec<serde_json::Value> = Vec::new();
                let mut seen_ids: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                if let Some(sid) = session_id {
                    for doc in self.list_persisted_pending_questions(sid) {
                        if let Some(qid) = doc
                            .get("question_id")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_string)
                        {
                            seen_ids.insert(qid);
                        }
                        items.push(doc);
                    }
                } else if let Some(s) = storage {
                    for sess in s.list_sessions().unwrap_or_default() {
                        for doc in self.list_persisted_pending_questions(&sess.session_id) {
                            if let Some(qid) = doc
                                .get("question_id")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_string)
                            {
                                seen_ids.insert(qid);
                            }
                            items.push(doc);
                        }
                    }
                }
                // Include any live in-memory pending questions not yet in SQLite.
                {
                    let live = self.kernel.pending_questions.lock();
                    for (qid, entry) in live.iter() {
                        if session_id.as_ref().is_some_and(|sid| sid != &entry.session_id) {
                            continue;
                        }
                        if seen_ids.insert(qid.as_str().to_string()) {
                            items.push(json!({
                                "question_id": qid,
                                "session_id": entry.session_id,
                                "status": "pending",
                            }));
                        }
                    }
                }
                ServerResponse::PendingQuestionList { items }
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
                self.dispatch_subagent_background(sessions, request.clone(), None)
            }
            ClientRequest::DispatchChildSubAgent {
                parent_run_id,
                request,
                ..
            } => self.dispatch_subagent_background(sessions, request.clone(), parent_run_id.clone()),
            _ => return None,
        };
        Some(resp)
    }

    #[allow(clippy::too_many_arguments)]
    async fn init_workspace_project(
        &self,
        kind: ProjectInitKind,
        name: &str,
        local_path: &Path,
        remote_url: Option<&str>,
        default_branch: Option<&str>,
        worktree_by_default: bool,
        init_script: Option<&str>,
    ) -> ServerResponse {
        if self.storage.is_none() {
            return storage_unavailable();
        }
        let expanded_path = match expand_tilde_path(&local_path.to_string_lossy()) {
            Ok(p) => p,
            Err(msg) => return err("ERR_INVALID_PROJECT_PATH", msg),
        };
        let local_path = expanded_path.as_path();
        if let Err(resp) = validate_project_local_path(local_path) {
            return *resp;
        }
        let branch_clean = match default_branch.map(str::trim).filter(|s| !s.is_empty()) {
            Some(b) => match validate_init_branch_name(b) {
                Ok(valid) => Some(valid),
                Err(resp) => return *resp,
            },
            None => None,
        };
        let display_name = name.trim();
        let effective_name = if display_name.is_empty() {
            local_path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "workspace".to_string())
        } else {
            display_name.to_string()
        };

        let initialized_git = match kind {
            ProjectInitKind::CloneGit => {
                let raw_url = remote_url.map(str::trim).unwrap_or("");
                if let Err(resp) = validate_git_remote_url(raw_url) {
                    return *resp;
                }
                if local_path.exists() {
                    let non_empty = local_path.is_file()
                        || std::fs::read_dir(local_path)
                            .map(|mut it| it.next().is_some())
                            .unwrap_or(true);
                    if non_empty {
                        return err(
                            "ERR_PROJECT_PATH_EXISTS",
                            format!(
                                "clone destination already exists and is not empty: {}",
                                local_path.display()
                            ),
                        );
                    }
                }
                let url_owned = raw_url.to_string();
                let dest_owned = local_path.to_path_buf();
                let branch_for_clone = branch_clean.clone();
                let clone_res = tokio::task::spawn_blocking(move || -> Result<(), String> {
                    if let Some(parent) = dest_owned.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| format!("failed to create parent directory: {e}"))?;
                    }
                    let git_bin = if Path::new("/usr/bin/git").exists() {
                        PathBuf::from("/usr/bin/git")
                    } else {
                        PathBuf::from("git")
                    };
                    let mut cmd = std::process::Command::new(git_bin);
                    cmd.arg("clone");
                    if let Some(ref br) = branch_for_clone {
                        cmd.args(["--branch", br]);
                    }
                    cmd.arg("--")
                        .arg(&url_owned)
                        .arg(&dest_owned)
                        .env("GIT_TERMINAL_PROMPT", "0")
                        .env("LC_ALL", "C");
                    let out = cmd
                        .output()
                        .map_err(|e| format!("failed to spawn git clone: {e}"))?;
                    if !out.status.success() {
                        let stderr = String::from_utf8_lossy(&out.stderr);
                        return Err(format!(
                            "git clone failed ({:?}): {}",
                            out.status.code(),
                            stderr.trim()
                        ));
                    }
                    Ok(())
                })
                .await;
                match clone_res {
                    Ok(Ok(())) => true,
                    Ok(Err(e)) => return err("ERR_GIT_CLONE", e),
                    Err(e) => return err("ERR_GIT_CLONE", format!("git clone join error: {e}")),
                }
            }
            ProjectInitKind::AttachLocal => {
                if !local_path.is_dir() {
                    return err(
                        "ERR_PROJECT_PATH_NOT_FOUND",
                        format!(
                            "local project directory does not exist: {}",
                            local_path.display()
                        ),
                    );
                }
                false
            }
            ProjectInitKind::InitBlank => {
                if local_path.exists() && !local_path.is_dir() {
                    return err(
                        "ERR_INVALID_PROJECT_PATH",
                        format!(
                            "target path exists and is not a directory: {}",
                            local_path.display()
                        ),
                    );
                }
                let dest_owned = local_path.to_path_buf();
                let init_branch = branch_clean.clone().unwrap_or_else(|| "main".to_string());
                let readme_title = effective_name.clone();
                let init_res = tokio::task::spawn_blocking(move || -> Result<(), String> {
                    std::fs::create_dir_all(&dest_owned)
                        .map_err(|e| format!("failed to create project directory: {e}"))?;
                    let git_bin = if Path::new("/usr/bin/git").exists() {
                        PathBuf::from("/usr/bin/git")
                    } else {
                        PathBuf::from("git")
                    };
                    let out = std::process::Command::new(&git_bin)
                        .current_dir(&dest_owned)
                        .args(["init", "-b", &init_branch])
                        .env("GIT_TERMINAL_PROMPT", "0")
                        .env("LC_ALL", "C")
                        .output()
                        .map_err(|e| format!("failed to spawn git init: {e}"))?;
                    if !out.status.success() {
                        let fallback = std::process::Command::new(&git_bin)
                            .current_dir(&dest_owned)
                            .args(["init"])
                            .env("GIT_TERMINAL_PROMPT", "0")
                            .env("LC_ALL", "C")
                            .output()
                            .map_err(|e| format!("failed to spawn fallback git init: {e}"))?;
                        if !fallback.status.success() {
                            let stderr = String::from_utf8_lossy(&fallback.stderr);
                            return Err(format!("git init failed: {}", stderr.trim()));
                        }
                        let _ = std::process::Command::new(&git_bin)
                            .current_dir(&dest_owned)
                            .args(["symbolic-ref", "HEAD", &format!("refs/heads/{init_branch}")])
                            .output();
                    }
                    let readme_path = dest_owned.join("README.md");
                    if !readme_path.exists() {
                        let content = format!(
                            "# {readme_title}\n\nInitialized by Nexus Workspace.\n"
                        );
                        std::fs::write(&readme_path, content)
                            .map_err(|e| format!("failed to write README.md: {e}"))?;
                    }
                    Ok(())
                })
                .await;
                match init_res {
                    Ok(Ok(())) => true,
                    Ok(Err(e)) => return err("ERR_PROJECT_INIT", e),
                    Err(e) => return err("ERR_PROJECT_INIT", format!("project init join error: {e}")),
                }
            }
        };

        let clean_script = init_script
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let root_str = local_path.to_string_lossy().into_owned();
        let project = match self
            .register_project_record(Some(&effective_name), &root_str)
            .await
        {
            Ok(p) => p,
            Err(e) => return *e,
        };

        let cfg = ProjectWorkspaceConfig {
            project_id: project.project_id.as_str().to_string(),
            worktree_by_default,
            init_script: clean_script.clone(),
            updated_at_ms: now_epoch_ms(),
        };
        self.save_project_workspace_config(&cfg).await;

        let (init_script_ok, init_script_output) = match clean_script {
            Some(script) => {
                if script.contains('\0') || script.len() > 16 * 1024 {
                    (
                        Some(false),
                        Some("init_script rejected: invalid NUL byte or exceeds 16KB limit".into()),
                    )
                } else {
                    let cwd = PathBuf::from(&project.root_path);
                    let run_res = tokio::time::timeout(
                        Duration::from_secs(15),
                        tokio::process::Command::new("/bin/sh")
                            .args(["-lc", &script])
                            .current_dir(&cwd)
                            .kill_on_drop(true)
                            .output(),
                    )
                    .await;
                    match run_res {
                        Ok(Ok(out)) => {
                            let stdout = String::from_utf8_lossy(&out.stdout);
                            let stderr = String::from_utf8_lossy(&out.stderr);
                            let combined = match (stdout.trim(), stderr.trim()) {
                                ("", "") => String::new(),
                                (o, "") => o.to_string(),
                                ("", e) => e.to_string(),
                                (o, e) => format!("{o}\n{e}"),
                            };
                            (
                                Some(out.status.success()),
                                Some(crate::kernel::bounded_preview(&combined, 4096)),
                            )
                        }
                        Ok(Err(e)) => (Some(false), Some(format!("failed to spawn init_script: {e}"))),
                        Err(_) => (
                            Some(false),
                            Some("init_script timed out after 15s".to_string()),
                        ),
                    }
                }
            }
            None => (None, None),
        };

        let branch = project.git_branch.clone().or_else(|| {
            if initialized_git {
                Some(branch_clean.unwrap_or_else(|| "main".to_string()))
            } else {
                None
            }
        });
        ServerResponse::WorkspaceProjectInitialized {
            project,
            branch,
            initialized_git,
            init_script_ok,
            init_script_output,
        }
    }

    fn dispatch_subagent_background(
        &self,
        sessions: &SessionManager,
        request: SubAgentRequest,
        parent_run_id: Option<SubAgentRunId>,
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
        let reserved_depth = match self.reserve_subagent_tree_slot(&request, parent_run_id) {
            Ok((depth, _token)) => depth,
            Err(rejection) => return *rejection,
        };
        let run_id = request.run_id.clone();
        let caller_depth = reserved_depth.saturating_sub(1);
        let hub = self.clone();
        let sessions = sessions.clone();
        tokio::spawn(async move {
            let _ = hub.run_subagent(&sessions, request, caller_depth).await;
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
            None => crate::ecosystem::safe_default_workspace_root(),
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

fn validate_project_local_path(path: &Path) -> Result<(), Box<ServerResponse>> {
    let raw = path.to_string_lossy();
    if raw.trim().is_empty() || raw.contains('\0') {
        return Err(Box::new(err(
            "ERR_INVALID_PROJECT_PATH",
            "local_path must be non-empty and must not contain NUL bytes",
        )));
    }
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(Box::new(err(
            "ERR_INVALID_PROJECT_PATH",
            format!("local_path must not contain `..` traversal: {}", path.display()),
        )));
    }
    Ok(())
}

fn validate_init_branch_name(raw: &str) -> Result<String, Box<ServerResponse>> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.contains("..")
        || trimmed.contains("@{")
        || trimmed
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\'))
    {
        return Err(Box::new(err(
            "ERR_INVALID_GIT_BRANCH",
            format!("invalid default_branch name: {raw:?}"),
        )));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn validate_git_remote_url(raw: &str) -> Result<(), Box<ServerResponse>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(Box::new(err(
            "ERR_INVALID_REMOTE_URL",
            "remote_url is required for clone_git",
        )));
    }
    if trimmed.starts_with('-') {
        return Err(Box::new(err(
            "ERR_INVALID_REMOTE_URL",
            "remote_url must not begin with '-' (argument injection rejected)",
        )));
    }
    if trimmed
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\0')
    {
        return Err(Box::new(err(
            "ERR_INVALID_REMOTE_URL",
            "remote_url must not contain whitespace or control characters",
        )));
    }
    if let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("ssh://"))
    {
        let host = rest.split('/').next().unwrap_or("");
        if host.is_empty() || host.starts_with('-') {
            return Err(Box::new(err(
                "ERR_INVALID_REMOTE_URL",
                format!("remote_url missing valid host: {trimmed}"),
            )));
        }
        return Ok(());
    }
    // SCP-like SSH syntax: `git@github.com:org/repo.git`
    if let Some((user_host, repo_path)) = trimmed.split_once(':')
        && let Some((user, host)) = user_host.split_once('@')
        && !user.is_empty()
        && !host.is_empty()
        && !repo_path.is_empty()
        && !user.starts_with('-')
        && !host.starts_with('-')
        && !user_host.contains('/')
    {
        return Ok(());
    }
    Err(Box::new(err(
        "ERR_INVALID_REMOTE_URL",
        format!(
            "unsupported remote_url `{trimmed}`; only https://, ssh://, and git@host:path URLs are allowed"
        ),
    )))
}

impl NexusEcosystemHub {
    /// Durably persists a pending `ask_user_question` record into SQLite (`session_runtime_state`)
    /// so daemon restarts or disconnected UI clients can still reconcile & answer it.
    pub(crate) async fn persist_pending_question(
        &self,
        session_id: &SessionId,
        request: &nexus_types::UserQuestionRequest,
    ) {
        if let Some(storage) = self.storage.as_ref() {
            let key = format!("pending_question:{}", request.question_id);
            let doc = json!({
                "question_id": request.question_id,
                "session_id": session_id,
                "status": "pending",
                "request": request,
                "created_at_ms": now_epoch_ms(),
                "updated_at_ms": now_epoch_ms(),
            });
            let _ = storage
                .upsert_session_doc(
                    nexus_storage::SessionDocKind::RuntimeState,
                    session_id,
                    &key,
                    &doc,
                    now_epoch_ms(),
                )
                .await;
        }
    }

    pub(crate) async fn mark_persisted_question_status(
        &self,
        session_id: &SessionId,
        question_id: &nexus_types::QuestionId,
        status: &str,
        answers: Option<&[nexus_types::UserQuestionAnswer]>,
        answered_by: Option<&str>,
    ) {
        let Some(storage) = self.storage.as_ref() else {
            return;
        };
        let key = format!("pending_question:{question_id}");
        let mut doc = storage
            .get_session_doc(nexus_storage::SessionDocKind::RuntimeState, session_id, &key)
            .ok()
            .flatten()
            .unwrap_or_else(|| json!({ "question_id": question_id, "session_id": session_id }));
        if let Some(obj) = doc.as_object_mut() {
            obj.insert("status".into(), json!(status));
            obj.insert("updated_at_ms".into(), json!(now_epoch_ms()));
            if let Some(ans) = answers {
                obj.insert("answers".into(), json!(ans));
            }
            if let Some(who) = answered_by {
                obj.insert("answered_by".into(), json!(who));
            }
        }
        let _ = storage
            .upsert_session_doc(
                nexus_storage::SessionDocKind::RuntimeState,
                session_id,
                &key,
                &doc,
                now_epoch_ms(),
            )
            .await;
    }

    pub(crate) fn load_persisted_question(
        &self,
        session_id: &SessionId,
        question_id: &nexus_types::QuestionId,
    ) -> Option<serde_json::Value> {
        let storage = self.storage.as_ref()?;
        let key = format!("pending_question:{question_id}");
        storage
            .get_session_doc(nexus_storage::SessionDocKind::RuntimeState, session_id, &key)
            .ok()
            .flatten()
    }

    /// Lists all still-pending durable questions for a session (rehydrated across daemon restarts).
    pub(crate) fn list_persisted_pending_questions(
        &self,
        session_id: &SessionId,
    ) -> Vec<serde_json::Value> {
        let Some(storage) = self.storage.as_ref() else {
            return Vec::new();
        };
        storage
            .list_session_docs(nexus_storage::SessionDocKind::RuntimeState, session_id)
            .unwrap_or_default()
            .into_iter()
            .filter(|(k, v)| {
                k.starts_with("pending_question:")
                    && v.get("status").and_then(serde_json::Value::as_str) == Some("pending")
            })
            .map(|(_, v)| v)
            .collect()
    }
}

#[cfg(test)]
mod project_init_tests {
    use super::*;

    #[test]
    fn git_remote_url_validation_allows_https_and_ssh_and_blocks_injection() {
        assert!(validate_git_remote_url("https://github.com/example/nexus.git").is_ok());
        assert!(validate_git_remote_url("ssh://git@github.com/example/nexus.git").is_ok());
        assert!(validate_git_remote_url("git@github.com:example/nexus.git").is_ok());

        // Block flag injection and non-HTTPS/SSH schemes
        assert!(validate_git_remote_url("--upload-pack=sh").is_err());
        assert!(validate_git_remote_url("-u").is_err());
        assert!(validate_git_remote_url("file:///etc/passwd").is_err());
        assert!(validate_git_remote_url("http://insecure.example.com/repo.git").is_err());
        assert!(validate_git_remote_url("https://github.com/a b").is_err());
        assert!(validate_git_remote_url("").is_err());
    }

    #[test]
    fn project_init_branch_and_path_validation_blocks_traversal_and_flags() {
        assert!(validate_init_branch_name("main").is_ok());
        assert!(validate_init_branch_name("feat/phase-2").is_ok());
        assert!(validate_init_branch_name("-bad").is_err());
        assert!(validate_init_branch_name("a..b").is_err());
        assert!(validate_project_local_path(Path::new("/tmp/safe-project")).is_ok());
        assert!(validate_project_local_path(Path::new("/tmp/../escape")).is_err());
    }

    #[tokio::test]
    async fn w2_durable_pending_question_survives_restart_reconciliation() {
        let dir = tempfile::TempDir::new().unwrap();
        let daemon = crate::NexusDaemon::boot(
            crate::DaemonConfig::new(dir.path().join("data"), dir.path().join("nexus.sock")),
            std::sync::Arc::new(nexus_vault::InMemoryKeyProvider::new()),
            None,
        )
        .await
        .unwrap();
        let hub = daemon.ecosystem().clone();
        let summary = daemon
            .sessions()
            .create_session(
                nexus_types::CommandId::new(),
                nexus_types::ProjectId::new(),
                "durable-q-test".into(),
                Vec::new(),
            )
            .await
            .unwrap();
        let qid = nexus_types::QuestionId::new();
        let req = nexus_types::UserQuestionRequest {
            question_id: qid.clone(),
            session_id: summary.session_id.clone(),
            title: "Choose DB".into(),
            questions: vec![nexus_types::UserQuestionItem {
                id: "db".into(),
                header: "Storage".into(),
                question: "Which storage backend?".into(),
                options: vec![nexus_types::UserQuestionOption {
                    label: "SQLite".into(),
                    description: "Local embedded".into(),
                }],
                multi_select: false,
            }],
            created_at_ms: 1_700_000_000_000,
        };
        hub.persist_pending_question(&summary.session_id, &req).await;
        assert_eq!(
            hub.list_persisted_pending_questions(&summary.session_id).len(),
            1
        );

        // Simulate daemon restart: `pending_questions` in-memory map is EMPTY,
        // yet AnswerUserQuestion reconciles cleanly against SQLite!
        let answer_req = ClientRequest::AnswerUserQuestion {
            command_id: nexus_types::CommandId::new(),
            session_id: summary.session_id.clone(),
            question_id: qid.clone(),
            answers: vec![nexus_types::UserQuestionAnswer {
                question_item_id: "db".into(),
                selected_labels: vec!["SQLite".into()],
                freeform_text: None,
            }],
        };
        let resp1 = hub
            .handle_v2_kernel_request(
                daemon.sessions(),
                CallerOrigin::VerifiedHumanSurface,
                "human",
                &answer_req,
            )
            .await
            .expect("handled");
        assert!(
            matches!(resp1, ServerResponse::CommandApplied { .. }),
            "restart-reconciled answer must succeed: {resp1:?}"
        );
        assert_eq!(
            hub.list_persisted_pending_questions(&summary.session_id).len(),
            0
        );
        let doc = hub
            .load_persisted_question(&summary.session_id, &qid)
            .expect("persisted doc");
        assert_eq!(doc.get("status").and_then(|v| v.as_str()), Some("answered"));

        // Second identical answer is rejected with ERR_QUESTION_NOT_FOUND (single-answer contract).
        let resp2 = hub
            .handle_v2_kernel_request(
                daemon.sessions(),
                CallerOrigin::VerifiedHumanSurface,
                "human",
                &answer_req,
            )
            .await
            .expect("handled");
        assert!(
            matches!(resp2, ServerResponse::Error { ref code, .. } if code == "ERR_QUESTION_NOT_FOUND"),
            "duplicate answer after durable reconciliation must return ERR_QUESTION_NOT_FOUND: {resp2:?}"
        );
    }
}
