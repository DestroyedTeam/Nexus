//! Durable scheduled-task records + a real background unattended cron/interval/once scheduler.
//!
//! Split into two halves:
//! - [`handle`] serves the CRUD + `RunScheduledTaskNow` RPCs (unchanged semantics for the frozen
//!   `t15` test).
//! - [`scheduler_loop`] is the resident ticker (spawned once per daemon) that wakes every second,
//!   finds `enabled == true` tasks whose `next_run_at_ms <= now`, and *really* executes the task
//!   prompt: it creates a project-owned session, submits the prompt, spawns the turn, and atomically
//!   persists `last_run_at_ms` / `last_run_session_id` / `last_run_status` / `run_count` /
//!   `next_run_at_ms` so the schedule survives a `nexusd` restart.

use crate::ecosystem::{now_epoch_ms, NexusEcosystemHub};
use nexus_memory::MemoryEngine;
use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_session::SessionManager;
use nexus_types::{
    CallerOrigin, CommandId, ProjectId, ScheduleTrigger, ScheduledTaskRecord, SessionId,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Mutex as StdMutex, OnceLock},
    time::Duration,
};

/// Ticker cadence: one wake-up per second.
const TICK: Duration = Duration::from_secs(1);

#[derive(Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    tasks: BTreeMap<String, ScheduledTaskRecord>,
    #[serde(default)]
    runtime: BTreeMap<String, TaskRuntime>,
}

/// Durable per-task runtime state (kept out of [`ScheduledTaskRecord`], whose 4-field shape is
/// frozen by `t15`).
#[derive(Default, Serialize, Deserialize, Clone, Debug)]
struct TaskRuntime {
    #[serde(default)]
    last_run_at_ms: Option<i64>,
    #[serde(default)]
    last_run_session_id: Option<String>,
    #[serde(default)]
    last_run_status: Option<String>,
    #[serde(default)]
    run_count: u64,
    #[serde(default)]
    next_run_at_ms: Option<i64>,
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    file_event_fingerprint: Option<String>,
}

static LOCK: OnceLock<StdMutex<()>> = OnceLock::new();

fn path(h: &NexusEcosystemHub) -> PathBuf {
    h.vault
        .vault_path()
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("v4-scheduled-tasks.json")
}

fn read(p: &Path) -> Store {
    std::fs::read(p)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn write(p: &Path, s: &Store) -> Result<(), String> {
    let b = serde_json::to_vec(s).map_err(|e| e.to_string())?;
    super::v4_control_plane::durable_write(p, &b)
}

fn human(origin: CallerOrigin) -> bool {
    matches!(
        origin,
        CallerOrigin::VerifiedHumanSurface | CallerOrigin::VerifiedE2eHarness
    )
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK
        .get_or_init(|| StdMutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Guard returned by [`NexusEcosystemHub::spawn_scheduler_loop`]; aborts the ticker on drop so the
/// daemon shuts down cleanly and tests can stop the loop deterministically.
pub struct SchedulerLoopGuard {
    handle: tokio::task::JoinHandle<()>,
}

impl SchedulerLoopGuard {
    pub(crate) fn new(handle: tokio::task::JoinHandle<()>) -> Self {
        Self { handle }
    }
}

impl Drop for SchedulerLoopGuard {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

pub(crate) async fn handle(
    h: &NexusEcosystemHub,
    sessions: &SessionManager,
    origin: CallerOrigin,
    req: &ClientRequest,
) -> Option<ServerResponse> {
    let p = path(h);
    match req {
        ClientRequest::UpsertScheduledTask { task } => {
            if !human(origin) {
                return Some(ServerResponse::Error {
                    code: "ERR_ORIGIN_FORBIDDEN".into(),
                    message: "verified human required".into(),
                });
            }
            let now = now_epoch_ms();
            let watch_root = resolve_scheduler_watch_root(h);
            let _g = lock();
            let mut s = read(&p);
            let previous = s.tasks.insert(task.task_id.clone(), task.clone());
            let rt = s.runtime.entry(task.task_id.clone()).or_default();
            if rt.project_id.is_none() {
                rt.project_id = Some("prj_scheduled".into());
            }
            if !task.enabled {
                // Explicitly paused: clear next_run_at_ms so it will not auto-fire while disabled.
                rt.next_run_at_ms = None;
            } else {
                let trigger_changed = previous.as_ref().is_none_or(|prev| {
                    prev.trigger != task.trigger || !prev.enabled
                });
                if trigger_changed {
                    rt.next_run_at_ms = initial_next(&task.trigger, now);
                    if let ScheduleTrigger::FileEvent { ref glob } = task.trigger {
                        rt.file_event_fingerprint =
                            compute_file_event_fingerprint(&watch_root, glob);
                    } else {
                        rt.file_event_fingerprint = None;
                    }
                }
            }
            if let Err(e) = write(&p, &s) {
                tracing::error!(
                    task_id = %task.task_id,
                    path = %p.display(),
                    error = %e,
                    "failed to persist upserted scheduled task"
                );
                return Some(ServerResponse::Error {
                    code: "ERR_SCHEDULER_STORAGE".into(),
                    message: e,
                });
            }
            Some(ServerResponse::ScheduledTasks {
                tasks: s.tasks.into_values().collect(),
            })
        }
        ClientRequest::ListScheduledTasks => {
            let _g = lock();
            Some(ServerResponse::ScheduledTasks {
                tasks: read(&p).tasks.into_values().collect(),
            })
        }
        ClientRequest::DeleteScheduledTask { task_id } => {
            if !human(origin) {
                return Some(ServerResponse::Error {
                    code: "ERR_ORIGIN_FORBIDDEN".into(),
                    message: "verified human required".into(),
                });
            }
            let _g = lock();
            let mut s = read(&p);
            if s.tasks.remove(task_id).is_none() {
                return Some(ServerResponse::Error {
                    code: "ERR_SCHEDULED_TASK_NOT_FOUND".into(),
                    message: task_id.clone(),
                });
            }
            s.runtime.remove(task_id);
            if let Err(e) = write(&p, &s) {
                return Some(ServerResponse::Error {
                    code: "ERR_SCHEDULER_STORAGE".into(),
                    message: e,
                });
            }
            Some(ServerResponse::ScheduledTaskDeleted {
                task_id: task_id.clone(),
            })
        }
        ClientRequest::RunScheduledTaskNow { task_id } => {
            if !human(origin) {
                return Some(ServerResponse::Error {
                    code: "ERR_ORIGIN_FORBIDDEN".into(),
                    message: "verified human required".into(),
                });
            }
            let fired_at = now_epoch_ms();
            let task = {
                let _g = lock();
                let mut s = read(&p);
                let Some(task) = s.tasks.get(task_id).cloned() else {
                    return Some(ServerResponse::Error {
                        code: "ERR_SCHEDULED_TASK_NOT_FOUND".into(),
                        message: task_id.clone(),
                    });
                };
                let rt = s.runtime.entry(task_id.clone()).or_default();
                rt.last_run_at_ms = Some(fired_at);
                rt.last_run_status = Some("running".into());
                if rt.project_id.is_none() {
                    rt.project_id = Some("prj_scheduled".into());
                }
                if let Err(e) = write(&p, &s) {
                    tracing::error!(
                        task_id = %task_id,
                        path = %p.display(),
                        error = %e,
                        "failed to persist running status before RunScheduledTaskNow"
                    );
                    return Some(ServerResponse::Error {
                        code: "ERR_SCHEDULER_STORAGE".into(),
                        message: e,
                    });
                }
                task
            };
            let result = execute_task(h, sessions, h.memory.as_ref(), &task).await;
            {
                let _g = lock();
                let mut s = read(&p);
                if s.tasks.contains_key(task_id) {
                    let rt = s.runtime.entry(task_id.clone()).or_default();
                    rt.last_run_at_ms = Some(fired_at);
                    rt.run_count += 1;
                    rt.project_id = Some("prj_scheduled".into());
                    match &result {
                        Ok(sid) => {
                            rt.last_run_session_id = Some(sid.to_string());
                            rt.last_run_status = Some("succeeded".into());
                        }
                        Err(e) => {
                            rt.last_run_status = Some(format!("failed: {e}"));
                        }
                    }
                    if let Err(e) = write(&p, &s) {
                        tracing::error!(
                            task_id = %task_id,
                            path = %p.display(),
                            error = %e,
                            "failed to persist RunScheduledTaskNow outcome"
                        );
                        return Some(ServerResponse::Error {
                            code: "ERR_SCHEDULER_STORAGE".into(),
                            message: e,
                        });
                    }
                }
            }
            match result {
                Ok(_) => Some(ServerResponse::ScheduledTaskRan {
                    task_id: task_id.clone(),
                    started: true,
                }),
                Err(e) => Some(ServerResponse::Error {
                    code: "ERR_SCHEDULED_TASK_RUN".into(),
                    message: e,
                }),
            }
        }
        _ => None,
    }
}

/// Resident scheduler ticker. Never returns; abort via [`SchedulerLoopGuard`].
pub(crate) async fn scheduler_loop(hub: NexusEcosystemHub, sessions: SessionManager, memory: MemoryEngine) {
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        if let Err(e) = fire_due_tasks(&hub, &sessions, &memory).await {
            tracing::error!(error = %e, "scheduled task tick encountered a persistence error");
        }
    }
}

/// Validates and submits the scheduled prompt to a session actor, never discarding errors.
async fn submit_scheduled_prompt(
    actor: &nexus_session::SessionActorHandle,
    expected_state_rev: u64,
    prompt: String,
) -> Result<(), String> {
    if prompt.trim().is_empty() {
        return Err("scheduled task prompt/title must not be empty".into());
    }
    let resp = actor
        .submit_prompt(
            CallerOrigin::VerifiedE2eHarness,
            CommandId::new(),
            expected_state_rev,
            prompt,
        )
        .await
        .map_err(|e| format!("submit_prompt failed: {e}"))?;
    match resp {
        ServerResponse::CommandApplied { .. } => Ok(()),
        ServerResponse::Error { code, message } => {
            Err(format!("submit_prompt rejected ({code}): {message}"))
        }
        other => Err(format!("unexpected submit_prompt response: {other:?}")),
    }
}

/// Creates a project-owned session, really submits the task prompt, and spawns the turn.
async fn execute_task(
    h: &NexusEcosystemHub,
    sessions: &SessionManager,
    memory: Option<&MemoryEngine>,
    task: &ScheduledTaskRecord,
) -> Result<SessionId, String> {
    if task.title.trim().is_empty() {
        return Err("scheduled task title must not be empty".into());
    }
    let title = format!("Scheduled: {}", task.title);
    let summary = sessions
        .create_session(
            CommandId::new(),
            ProjectId("prj_scheduled".into()),
            title,
            Vec::new(),
        )
        .await
        .map_err(|e| e.to_string())?;
    let sid = summary.session_id.clone();
    let actor = sessions
        .get_actor(&sid)
        .map_err(|e| format!("session actor unavailable for {sid}: {e}"))?;
    submit_scheduled_prompt(&actor, summary.state_rev, task.title.clone()).await?;
    if let Some(memory) = memory {
        h.spawn_turn_execution(sessions.clone(), memory.clone(), sid.clone(), task.title.clone());
    }
    Ok(sid)
}

fn resolve_scheduler_watch_root(hub: &NexusEcosystemHub) -> PathBuf {
    if let Some(storage) = hub.storage.as_ref()
        && let Ok(projects) = storage.list_workspace_projects()
        && let Some(first) = projects.first()
    {
        let p = PathBuf::from(&first.root_path);
        if p.is_dir() {
            return p;
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// One scheduler pass: advance due tasks (including `FileEvent` mtime polling) and really execute
/// them, propagating any store write error with explicit `tracing::error!` logging.
async fn fire_due_tasks(
    hub: &NexusEcosystemHub,
    sessions: &SessionManager,
    memory: &MemoryEngine,
) -> Result<usize, String> {
    let p = path(hub);
    let watch_root = resolve_scheduler_watch_root(hub);
    fire_due_tasks_at(&p, &watch_root, hub, sessions, memory).await
}

async fn fire_due_tasks_at(
    p: &Path,
    watch_root: &Path,
    hub: &NexusEcosystemHub,
    sessions: &SessionManager,
    memory: &MemoryEngine,
) -> Result<usize, String> {
    let now = now_epoch_ms();

    // Phase 1 (re-entrancy lock): select due tasks and mark `"running"` / advance `next_run_at_ms`
    // so a slow execution can never re-fire the same task in the same period.
    let due: Vec<(String, ScheduledTaskRecord)> = {
        let _g = lock();
        let mut s = read(p);
        let mut due = Vec::new();
        let mut dirty = false;
        for (id, task) in &s.tasks {
            let rt = s.runtime.entry(id.clone()).or_default();
            if rt.project_id.is_none() {
                rt.project_id = Some("prj_scheduled".into());
            }
            if !task.enabled {
                if rt.next_run_at_ms.is_some() {
                    rt.next_run_at_ms = None;
                    dirty = true;
                }
                continue;
            }
            match &task.trigger {
                ScheduleTrigger::FileEvent { glob } => {
                    if let Some(current_fp) = compute_file_event_fingerprint(watch_root, glob) {
                        match rt.file_event_fingerprint.as_deref() {
                            None => {
                                // Record initial baseline without spuriously firing on first scan.
                                rt.file_event_fingerprint = Some(current_fp);
                                dirty = true;
                            }
                            Some(prev_fp) if prev_fp != current_fp => {
                                rt.file_event_fingerprint = Some(current_fp);
                                rt.last_run_at_ms = Some(now);
                                rt.last_run_status = Some("running".into());
                                due.push((id.clone(), task.clone()));
                                dirty = true;
                            }
                            Some(_) => {}
                        }
                    }
                }
                _ => {
                    let already_ran_once =
                        matches!(task.trigger, ScheduleTrigger::Once { .. }) && rt.run_count > 0;
                    if rt.next_run_at_ms.is_none() && !already_ran_once {
                        rt.next_run_at_ms = initial_next(&task.trigger, now);
                        dirty = true;
                    }
                    let Some(next) = rt.next_run_at_ms else {
                        continue;
                    };
                    if now >= next {
                        rt.next_run_at_ms = next_after_fire(&task.trigger, now);
                        rt.last_run_at_ms = Some(now);
                        rt.last_run_status = Some("running".into());
                        due.push((id.clone(), task.clone()));
                        dirty = true;
                    }
                }
            }
        }
        if dirty && let Err(e) = write(p, &s) {
            tracing::error!(
                path = %p.display(),
                error = %e,
                "failed to persist scheduled task queue before execution"
            );
            return Err(e);
        }
        due
    };

    if due.is_empty() {
        return Ok(0);
    }

    let fired_count = due.len();
    // Phase 2: execute each due task outside the lock, then atomically persist the outcome.
    for (id, task) in due {
        let fired_at = now_epoch_ms();
        let result = execute_task(hub, sessions, Some(memory), &task).await;
        let _g = lock();
        let mut s = read(p);
        if !s.tasks.contains_key(&id) {
            continue; // task was deleted while executing — drop the outcome
        }
        let rt = s.runtime.entry(id.clone()).or_default();
        rt.last_run_at_ms = Some(fired_at);
        rt.run_count += 1;
        rt.project_id = Some("prj_scheduled".into());
        rt.next_run_at_ms = next_after_fire(&task.trigger, fired_at);
        match result {
            Ok(sid) => {
                rt.last_run_session_id = Some(sid.to_string());
                rt.last_run_status = Some("succeeded".into());
            }
            Err(e) => {
                tracing::error!(
                    task_id = %id,
                    error = %e,
                    "scheduled task execution failed"
                );
                rt.last_run_status = Some(format!("failed: {e}"));
            }
        }
        if let Err(e) = write(p, &s) {
            tracing::error!(
                task_id = %id,
                path = %p.display(),
                error = %e,
                "failed to persist scheduled task execution outcome"
            );
            return Err(e);
        }
    }
    Ok(fired_count)
}

const FILE_EVENT_IGNORED_DIRS: &[&str] = &[".git", "target", "node_modules", "dist", ".next"];
const FILE_EVENT_MAX_ENTRIES: usize = 2_000;

/// Lightweight workspace mtime/size fingerprint for `ScheduleTrigger::FileEvent { glob }`.
/// Returns a deterministic SHA-256 digest of all matching `(rel_path, len, mtime_ms)` entries.
fn compute_file_event_fingerprint(default_root: &Path, raw_glob: &str) -> Option<String> {
    let trimmed = raw_glob.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (scan_root, pattern) = split_glob_root_and_pattern(default_root, trimmed);
    if !scan_root.exists() {
        return None;
    }

    let mut records: Vec<(String, u64, u128)> = Vec::new();
    if scan_root.is_file() {
        if let Ok(meta) = std::fs::metadata(&scan_root) {
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let name = scan_root
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            records.push((name, meta.len(), mtime));
        }
    } else {
        let mut stack = vec![scan_root.clone()];
        let mut scanned = 0usize;
        while let Some(dir) = stack.pop() {
            if scanned >= FILE_EVENT_MAX_ENTRIES {
                break;
            }
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.filter_map(Result::ok) {
                if scanned >= FILE_EVENT_MAX_ENTRIES {
                    break;
                }
                scanned += 1;
                let path = entry.path();
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if ft.is_symlink() {
                    continue;
                }
                if ft.is_dir() {
                    let name = entry.file_name();
                    let name_str = name.to_string_lossy();
                    if !FILE_EVENT_IGNORED_DIRS.contains(&name_str.as_ref()) {
                        stack.push(path);
                    }
                } else if ft.is_file() {
                    let rel = path
                        .strip_prefix(&scan_root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .replace('\\', "/");
                    if glob_matches(&pattern, &rel)
                        && let Ok(meta) = entry.metadata()
                    {
                        let mtime = meta
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|d| d.as_millis())
                            .unwrap_or(0);
                        records.push((rel, meta.len(), mtime));
                    }
                }
            }
        }
    }

    records.sort_by(|a, b| a.0.cmp(&b.0));
    let mut payload = String::new();
    for (rel, len, mtime) in records {
        payload.push_str(&format!("{rel}|{len}|{mtime}\n"));
    }
    Some(crate::kernel::sha256_hex(payload.as_bytes()))
}

fn split_glob_root_and_pattern(default_root: &Path, raw_glob: &str) -> (PathBuf, String) {
    let normalized = raw_glob.replace('\\', "/");
    let has_wildcards = normalized.contains('*') || normalized.contains('?');
    let as_path = Path::new(&normalized);
    if as_path.is_absolute() {
        if !has_wildcards {
            if as_path.is_dir() {
                return (as_path.to_path_buf(), "**".to_string());
            }
            if let (Some(parent), Some(fname)) = (as_path.parent(), as_path.file_name()) {
                return (parent.to_path_buf(), fname.to_string_lossy().into_owned());
            }
            return (as_path.to_path_buf(), "**".to_string());
        }
        let mut prefix = PathBuf::new();
        let mut pat_parts: Vec<String> = Vec::new();
        let mut in_pattern = false;
        for comp in as_path.components() {
            let s = comp.as_os_str().to_string_lossy();
            if !in_pattern && (s.contains('*') || s.contains('?')) {
                in_pattern = true;
            }
            if in_pattern {
                pat_parts.push(s.into_owned());
            } else {
                prefix.push(comp);
            }
        }
        let pat = if pat_parts.is_empty() {
            "**".to_string()
        } else {
            pat_parts.join("/")
        };
        return (prefix, pat);
    }
    let clean_pat = normalized.trim_start_matches("./").to_string();
    (default_root.to_path_buf(), clean_pat)
}

fn glob_matches(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    glob_match_slice(&p, &t)
}

fn glob_match_slice(p: &[char], t: &[char]) -> bool {
    if p.is_empty() {
        return t.is_empty();
    }
    if p.len() >= 2 && p[0] == '*' && p[1] == '*' {
        let mut next_p = &p[2..];
        if next_p.first() == Some(&'/') {
            next_p = &next_p[1..];
        }
        if glob_match_slice(next_p, t) {
            return true;
        }
        if !t.is_empty() {
            return glob_match_slice(p, &t[1..]);
        }
        return false;
    }
    if p[0] == '*' {
        if glob_match_slice(&p[1..], t) {
            return true;
        }
        if !t.is_empty() && t[0] != '/' {
            return glob_match_slice(p, &t[1..]);
        }
        return false;
    }
    if t.is_empty() {
        return false;
    }
    if p[0] == '?' && t[0] != '/' || p[0] == t[0] {
        return glob_match_slice(&p[1..], &t[1..]);
    }
    false
}

/// First-fire candidate for a task with no persisted `next_run_at_ms`.
fn initial_next(trigger: &ScheduleTrigger, now: i64) -> Option<i64> {
    match trigger {
        ScheduleTrigger::Interval { .. } => Some(now), // fire immediately
        ScheduleTrigger::Once { run_at_ms } => Some(*run_at_ms),
        ScheduleTrigger::Cron { expr } => next_cron_after(expr, now),
        ScheduleTrigger::FileEvent { .. } => None,
    }
}

/// Fire time after a task has just fired at `now`.
fn next_after_fire(trigger: &ScheduleTrigger, now: i64) -> Option<i64> {
    match trigger {
        ScheduleTrigger::Interval { every_ms } => Some(now + *every_ms as i64),
        ScheduleTrigger::Once { .. } => None,
        ScheduleTrigger::Cron { expr } => next_cron_after(expr, now),
        ScheduleTrigger::FileEvent { .. } => None,
    }
}

// -----------------------------------------------------------------------------------------------
// 5-field cron (`minute hour day-of-month month day-of-week`) with `*`, `*/n`, `a-b`, `a,b`.
// -----------------------------------------------------------------------------------------------

#[derive(Clone)]
struct CronSchedule {
    minute: [bool; 60],
    hour: [bool; 24],
    dom: [bool; 32],
    month: [bool; 13],
    dow: [bool; 8],
    dom_star: bool,
    dow_star: bool,
}

impl Default for CronSchedule {
    fn default() -> Self {
        Self {
            minute: [false; 60],
            hour: [false; 24],
            dom: [false; 32],
            month: [false; 13],
            dow: [false; 8],
            dom_star: false,
            dow_star: false,
        }
    }
}

impl CronSchedule {
    fn matches(&self, month: u32, day: u32, hour: u32, minute: u32, weekday: u32) -> bool {
        if !self.minute[minute as usize]
            || !self.hour[hour as usize]
            || !self.month[month as usize]
        {
            return false;
        }
        let dom_ok = (day as usize) < self.dom.len() && self.dom[day as usize];
        let dow_ok = self.dow[weekday as usize];
        match (self.dom_star, self.dow_star) {
            // Vixie-style: when both day-of-month and day-of-week are restricted, a date matches
            // if either matches (OR). A `*` field matches everything.
            (true, true) => true,
            (true, false) => dow_ok,
            (false, true) => dom_ok,
            (false, false) => dom_ok || dow_ok,
        }
    }
}

fn parse_cron(expr: &str) -> Result<CronSchedule, String> {
    let fields: Vec<&str> = expr.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(format!(
            "cron expr must have 5 fields, got {}: {expr:?}",
            fields.len()
        ));
    }
    let minutes = expand_field(fields[0], 0, 59)?;
    let hours = expand_field(fields[1], 0, 23)?;
    let doms = expand_field(fields[2], 1, 31)?;
    let months = expand_field(fields[3], 1, 12)?;
    let dows = expand_field(fields[4], 0, 7)?;

    let mut cs = CronSchedule {
        dom_star: fields[2] == "*",
        dow_star: fields[4] == "*",
        ..CronSchedule::default()
    };
    for v in minutes {
        cs.minute[v as usize] = true;
    }
    for v in hours {
        cs.hour[v as usize] = true;
    }
    for v in doms {
        cs.dom[v as usize] = true;
    }
    for v in months {
        cs.month[v as usize] = true;
    }
    for v in dows {
        cs.dow[v as usize] = true;
        if v == 7 {
            cs.dow[0] = true; // 7 == Sunday == 0
        }
    }
    Ok(cs)
}

fn expand_field(s: &str, min: u32, max: u32) -> Result<Vec<u32>, String> {
    let mut out = Vec::new();
    for part in s.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err(format!("empty cron field part in {s:?}"));
        }
        if part == "*" {
            for v in min..=max {
                out.push(v);
            }
            continue;
        }
        let (base, step) = match part.find('/') {
            Some(i) => {
                let step: u32 = part[i + 1..]
                    .trim()
                    .parse()
                    .map_err(|_| format!("bad step in {part:?}"))?;
                if step == 0 {
                    return Err(format!("cron step 0 in {part:?}"));
                }
                (&part[..i], step)
            }
            None => (part, 1),
        };
        let (lo, hi) = if base.trim() == "*" {
            (min, max)
        } else if let Some(dash) = base.find('-') {
            let lo: u32 = base[..dash]
                .trim()
                .parse()
                .map_err(|_| format!("bad range in {part:?}"))?;
            let hi: u32 = base[dash + 1..]
                .trim()
                .parse()
                .map_err(|_| format!("bad range in {part:?}"))?;
            (lo, hi)
        } else {
            let v: u32 = base
                .trim()
                .parse()
                .map_err(|_| format!("bad value in {part:?}"))?;
            (v, v)
        };
        if lo < min || hi > max || lo > hi {
            return Err(format!(
                "cron range {lo}-{hi} out of bounds {min}..={max} in {part:?}"
            ));
        }
        let mut v = lo;
        while v <= hi {
            out.push(v);
            v += step;
        }
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// Earliest minute boundary strictly after `after_ms` (UTC) matching `expr`, or `None` if no match
/// within 8 years (e.g. an impossible date like Feb 30).
fn next_cron_after(expr: &str, after_ms: i64) -> Option<i64> {
    let cs = parse_cron(expr).ok()?;
    let mut ms = (after_ms.div_euclid(60_000) + 1) * 60_000;
    let max_iter = 8 * 366 * 24 * 60; // 8 years of minutes
    for _ in 0..max_iter {
        let (_, m, d, hour, minute, weekday) = utc_from_epoch_ms(ms);
        if cs.matches(m, d, hour, minute, weekday) {
            return Some(ms);
        }
        ms += 60_000;
    }
    None
}

/// UTC epoch-ms → `(year, month, day, hour, minute, weekday)` with `weekday` 0=Sun..6=Sat.
fn utc_from_epoch_ms(ms: i64) -> (i64, u32, u32, u32, u32, u32) {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = (rem / 3600) as u32;
    let minute = ((rem % 3600) / 60) as u32;
    let (y, m, d) = civil_from_days(days);
    let weekday = (days.rem_euclid(7) + 4).rem_euclid(7) as u32; // 1970-01-01 = Thursday
    (y, m, d, hour, minute, weekday)
}

// Howard Hinnant's `civil_from_days` (proleptic Gregorian).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cron_parse_supports_star_step_range_list() {
        assert!(parse_cron("* * * * *").is_ok());
        assert!(parse_cron("*/5 * * * *").is_ok());
        assert!(parse_cron("0 9-17 * * 1-5").is_ok());
        assert!(parse_cron("0,15,30,45 * * * *").is_ok());
        assert!(parse_cron("0 0 1,15 * *").is_ok());
        assert!(parse_cron("0 0 1 1 *").is_ok());
        assert!(parse_cron("0 0 * * 7").is_ok());
        assert!(parse_cron("0 0 1 1").is_err()); // 4 fields
        assert!(parse_cron("60 * * * *").is_err()); // minute 60 out of range
        assert!(parse_cron("* * * * 8").is_err()); // dow 8 out of range
    }

    #[test]
    fn cron_every_minute_fires_on_minute_boundaries() {
        // 2020-01-01 00:00:00 UTC == 1577836800000
        let base = 1_577_836_800_000i64;
        // Strictly after 00:00:00.000, the next `* * * * *` fire is 00:01:00.
        let next = next_cron_after("* * * * *", base).unwrap();
        assert_eq!(next, base + 60_000);
    }

    #[test]
    fn cron_step_range_matches_expected_minutes() {
        // `*/15 * * * *` from 00:00:00 → 00:15:00.
        let base = 1_577_836_800_000i64;
        let next = next_cron_after("*/15 * * * *", base).unwrap();
        assert_eq!(next, base + 15 * 60_000);
    }

    #[test]
    fn cron_impossible_date_returns_none() {
        // Feb 30 can never occur.
        assert!(next_cron_after("0 0 30 2 *", 1_577_836_800_000i64).is_none());
    }

    #[test]
    fn file_event_fingerprint_detects_real_file_changes_and_matches_globs() {
        let tmp = std::env::temp_dir().join(format!("nexus_file_event_{}", ulid::Ulid::new()));
        std::fs::create_dir_all(tmp.join("src")).unwrap();
        std::fs::write(tmp.join("src/lib.rs"), "pub fn a() {}\n").unwrap();
        std::fs::write(tmp.join("notes.txt"), "ignored\n").unwrap();

        let fp1 = compute_file_event_fingerprint(&tmp, "**/*.rs").expect("fingerprint");
        let fp1_repeat = compute_file_event_fingerprint(&tmp, "**/*.rs").expect("fingerprint");
        assert_eq!(fp1, fp1_repeat, "unchanged directory must yield identical fingerprint");

        // Unmatched file change must NOT perturb `**/*.rs` fingerprint
        std::fs::write(tmp.join("notes.txt"), "changed ignored file\n").unwrap();
        let fp_after_txt = compute_file_event_fingerprint(&tmp, "**/*.rs").expect("fingerprint");
        assert_eq!(fp1, fp_after_txt);

        // Matched `.rs` file change MUST change the fingerprint
        std::fs::write(tmp.join("src/lib.rs"), "pub fn a() { println!(\"changed\"); }\n").unwrap();
        let fp2 = compute_file_event_fingerprint(&tmp, "**/*.rs").expect("fingerprint");
        assert_ne!(fp1, fp2, "modifying a matching file must trigger FileEvent fingerprint change");

        // Absolute glob path must also work
        let abs_glob = format!("{}/**/*.rs", tmp.display());
        let fp_abs = compute_file_event_fingerprint(Path::new("/nonexistent"), &abs_glob)
            .expect("absolute glob fingerprint");
        assert_eq!(fp2, fp_abs);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn submit_scheduled_prompt_propagates_revision_conflict_instead_of_reporting_ok() {
        let tmp = std::env::temp_dir().join(format!("nexus_sched_fail_{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&tmp).unwrap();
        let storage = nexus_storage::SqliteStorage::open(nexus_storage::StorageConfig {
            root_dir: tmp.clone(),
            group_commit_interval_ms: 5,
            max_batch_size: 64,
            enforce_apfs: false,
        })
        .unwrap();
        let vault = std::sync::Arc::new(
            nexus_vault::NexusVault::open(
                tmp.join("vault.enc"),
                std::sync::Arc::new(nexus_vault::InMemoryKeyProvider::new()),
            )
            .unwrap(),
        );
        let policy = std::sync::Arc::new(
            nexus_policy::PolicyEngine::with_restored_audit(
                vault,
                std::sync::Arc::new(nexus_policy::AgentProcessRegistry::new()),
                Vec::new(),
                None,
            )
            .unwrap(),
        );
        let sessions = SessionManager::new(storage, policy, None).unwrap();
        let summary = sessions
            .create_session(
                CommandId::new(),
                ProjectId("prj_scheduled".into()),
                "Stale Rev Probe".into(),
                Vec::new(),
            )
            .await
            .unwrap();
        let actor = sessions.get_actor(&summary.session_id).unwrap();

        // Pass an intentionally stale expected_state_rev so submit_prompt fails cleanly
        let err = submit_scheduled_prompt(
            &actor,
            summary.state_rev + 99,
            "run nightly check".into(),
        )
        .await
        .expect_err("stale revision must return Err and never be silently reported as ok");
        assert!(
            err.contains("submit_prompt"),
            "error must report submit_prompt failure, got: {err}"
        );

        // Empty prompt must also fail
        let empty_err = submit_scheduled_prompt(&actor, summary.state_rev, "   ".into())
            .await
            .expect_err("empty prompt must fail");
        assert!(empty_err.contains("empty"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn write_propagates_storage_error_instead_of_swallowing() {
        // Writing to a path where parent is an existing regular file must return Err
        let tmp = std::env::temp_dir().join(format!("nexus_sched_ro_{}", ulid::Ulid::new()));
        std::fs::write(&tmp, b"not-a-directory").unwrap();
        let bad_store_path = tmp.join("v4-scheduled-tasks.json");
        let res = write(&bad_store_path, &Store::default());
        assert!(res.is_err(), "store write failure must be propagated, not swallowed");
        let _ = std::fs::remove_file(&tmp);
    }
}
