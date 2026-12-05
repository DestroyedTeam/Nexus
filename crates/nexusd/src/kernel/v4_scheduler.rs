//! Durable scheduled-task records with explicit manual-run session creation.
use crate::ecosystem::NexusEcosystemHub;
use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_session::SessionManager;
use nexus_types::{CallerOrigin, CommandId, ProjectId, ScheduledTaskRecord};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Mutex as StdMutex, OnceLock},
};
#[derive(Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    tasks: BTreeMap<String, ScheduledTaskRecord>,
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
            let _g = LOCK
                .get_or_init(|| StdMutex::new(()))
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut s = read(&p);
            s.tasks.insert(task.task_id.clone(), task.clone());
            if let Err(e) = write(&p, &s) {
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
            let _g = LOCK
                .get_or_init(|| StdMutex::new(()))
                .lock()
                .unwrap_or_else(|e| e.into_inner());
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
            let _g = LOCK
                .get_or_init(|| StdMutex::new(()))
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut s = read(&p);
            if s.tasks.remove(task_id).is_none() {
                return Some(ServerResponse::Error {
                    code: "ERR_SCHEDULED_TASK_NOT_FOUND".into(),
                    message: task_id.clone(),
                });
            }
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
            let _g = LOCK
                .get_or_init(|| StdMutex::new(()))
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let s = read(&p);
            let Some(task) = s.tasks.get(task_id) else {
                return Some(ServerResponse::Error {
                    code: "ERR_SCHEDULED_TASK_NOT_FOUND".into(),
                    message: task_id.clone(),
                });
            };
            let title = format!("Scheduled: {}", task.title);
            drop(_g);
            match sessions
                .create_session(
                    CommandId::new(),
                    ProjectId("prj_scheduled".into()),
                    title,
                    Vec::new(),
                )
                .await
            {
                Ok(_) => Some(ServerResponse::ScheduledTaskRan {
                    task_id: task_id.clone(),
                    started: true,
                }),
                Err(e) => Some(ServerResponse::Error {
                    code: "ERR_SCHEDULED_TASK_RUN".into(),
                    message: e.to_string(),
                }),
            }
        }
        _ => None,
    }
}
