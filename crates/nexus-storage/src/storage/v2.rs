//! V2 workspace organization persistence: workspace Projects (`git_branch`), Sections,
//! per-session organization metadata, granular tool permission rules, session Artifacts, and
//! staged 2PC diff batches carrying exact pre-edit snapshots for rollback.
//!
//! Writes go through the shared `nexus-wal-writer` group-commit thread (`WriteOp::V2`);
//! reads use the pooled WAL readers, exactly like the V1 APIs in `storage.rs`.

use super::{SqliteStorage, WriteOp, WriteReply, enum_from_str, enum_to_str, sql_decode_err};
use crate::StorageError;
use crate::cas::CasBlobStore;
use nexus_types::{
    ArtifactId, ArtifactKind, ArtifactRecord, DiffBatchId, PermissionDecision, PermissionMode,
    PermissionRuleId, ProjectId, ProjectRecord, SectionId, SectionRecord, SessionId,
    SessionOrganizationMeta, StagedDiffBatchSummary, StagedFileDiff, ToolPermissionRule,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

/// Exact pre-edit snapshot of one file touched by a staged 2PC diff batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedFileSnapshot {
    /// Workspace-relative path.
    pub path: String,
    /// Exact pre-edit file bytes; `None` means the file did not exist before the batch.
    pub before_bytes: Option<Vec<u8>>,
    /// Lowercase hex SHA-256 of the post-edit file content (None if the edit deleted the file);
    /// used as CAS guard on rollback.
    pub after_sha256: Option<String>,
}

/// Compact on-disk representation of `StagedFileSnapshot` storing pre-edit bytes in the
/// deduplicated compressed `CasBlobStore` instead of a 4.66x JSON integer array.
/// Backward-compatible with legacy rows that stored inline `before_bytes`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedStagedFileSnapshot {
    path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before_blob_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before_bytes: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    after_sha256: Option<String>,
}

fn encode_snapshots_to_cas(
    cas: &CasBlobStore,
    snapshots: &[StagedFileSnapshot],
) -> Result<String, StorageError> {
    let mut persisted = Vec::with_capacity(snapshots.len());
    for snap in snapshots {
        let before_blob_hash = match &snap.before_bytes {
            Some(bytes) => Some(cas.put_compressed(bytes)?),
            None => None,
        };
        persisted.push(PersistedStagedFileSnapshot {
            path: snap.path.clone(),
            before_blob_hash,
            before_bytes: None,
            after_sha256: snap.after_sha256.clone(),
        });
    }
    Ok(serde_json::to_string(&persisted)?)
}

fn decode_snapshots_from_cas(
    cas: &CasBlobStore,
    raw: &str,
) -> Result<Vec<StagedFileSnapshot>, StorageError> {
    let persisted: Vec<PersistedStagedFileSnapshot> = serde_json::from_str(raw)?;
    let mut out = Vec::with_capacity(persisted.len());
    for item in persisted {
        let before_bytes = if let Some(hash) = item.before_blob_hash {
            Some(cas.get_compressed(&hash)?)
        } else {
            item.before_bytes
        };
        out.push(StagedFileSnapshot {
            path: item.path,
            before_bytes,
            after_sha256: item.after_sha256,
        });
    }
    Ok(out)
}

/// Persisted staged 2PC diff batch: wire summary plus rollback snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedDiffBatchRecord {
    /// `files` -> `files_json`; `batch_id`/`session_id`/`label`/`created_at_ms` columns.
    /// On decode `rollback_available` is derived as `!rolled_back`.
    pub summary: StagedDiffBatchSummary,
    /// -> `snapshots_json`.
    pub snapshots: Vec<StagedFileSnapshot>,
    pub rolled_back: bool,
}

pub(super) enum V2WriteOp {
    UpsertWorkspaceProject {
        project: ProjectRecord,
    },
    DeleteWorkspaceProject {
        project_id: ProjectId,
    },
    UpsertSection {
        section: SectionRecord,
    },
    DeleteSection {
        section_id: SectionId,
    },
    UpsertSessionMeta {
        meta: SessionOrganizationMeta,
        updated_at_ms: i64,
    },
    DeleteSessionMeta {
        session_id: SessionId,
    },
    UpsertPermissionRule {
        rule: ToolPermissionRule,
    },
    DeletePermissionRule {
        rule_id: PermissionRuleId,
    },
    UpsertArtifact {
        artifact: ArtifactRecord,
    },
    DeleteArtifact {
        artifact_id: ArtifactId,
    },
    InsertStagedDiffBatch {
        record: StagedDiffBatchRecord,
    },
    UpdateStagedDiffBatch { record: StagedDiffBatchRecord },
    MarkStagedDiffBatchRolledBack {
        batch_id: DiffBatchId,
    },
}

fn v2(op: V2WriteOp) -> WriteOp {
    WriteOp::V2(Box::new(op))
}

fn expect_unit(reply: WriteReply) -> Result<(), StorageError> {
    match reply {
        WriteReply::Unit => Ok(()),
        _ => unreachable!("V2 upsert/insert ops return Unit"),
    }
}

fn expect_changed(reply: WriteReply) -> Result<bool, StorageError> {
    match reply {
        WriteReply::Changed(changed) => Ok(changed),
        _ => unreachable!("V2 delete/mark ops return Changed"),
    }
}

fn json_decode<T: serde::de::DeserializeOwned>(raw: &str) -> rusqlite::Result<T> {
    serde_json::from_str(raw).map_err(|e| sql_decode_err(StorageError::Serde(e)))
}

const PROJECT_COLUMNS: &str = "project_id, name, root_path, git_branch, updated_at_ms";
const SECTION_COLUMNS: &str = "section_id, project_id, name, sort_order, collapsed, updated_at_ms";
const SESSION_META_COLUMNS: &str =
    "session_id, section_id, parent_session_id, forked_from_ledger_seq, permission_mode, pinned, archived";
const PERMISSION_RULE_COLUMNS: &str =
    "rule_id, tool_pattern, argument_pattern, decision, scope, note, created_at_ms";
const ARTIFACT_COLUMNS: &str =
    "artifact_id, session_id, title, kind, language, content, created_at_ms, updated_at_ms";
const STAGED_BATCH_COLUMNS: &str =
    "batch_id, session_id, label, files_json, snapshots_json, rolled_back, created_at_ms";

impl SqliteStorage {
    // =========================================================================
    // V2.1 Workspace Projects (shares the legacy `projects` table)
    // =========================================================================

    pub async fn upsert_workspace_project(
        &self,
        project: &ProjectRecord,
    ) -> Result<(), StorageError> {
        expect_unit(
            self.submit_async(v2(V2WriteOp::UpsertWorkspaceProject {
                project: project.clone(),
            }))
            .await?,
        )
    }

    pub fn upsert_workspace_project_blocking(
        &self,
        project: &ProjectRecord,
    ) -> Result<(), StorageError> {
        expect_unit(self.submit_blocking(v2(V2WriteOp::UpsertWorkspaceProject {
            project: project.clone(),
        }))?)
    }

    pub fn list_workspace_projects(&self) -> Result<Vec<ProjectRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        query_all(
            &conn,
            &format!(
                "SELECT {PROJECT_COLUMNS} FROM projects
                 ORDER BY updated_at_ms DESC, project_id ASC"
            ),
            [],
            decode_workspace_project,
        )
    }

    pub fn get_workspace_project(
        &self,
        project_id: &ProjectId,
    ) -> Result<Option<ProjectRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        query_one(
            &conn,
            &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE project_id = ?1"),
            params![project_id.as_str()],
            decode_workspace_project,
        )
    }

    pub fn get_workspace_project_by_root(
        &self,
        root_path: &str,
    ) -> Result<Option<ProjectRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        query_one(
            &conn,
            &format!(
                "SELECT {PROJECT_COLUMNS} FROM projects
                 WHERE root_path = ?1
                 ORDER BY updated_at_ms DESC, project_id ASC
                 LIMIT 1"
            ),
            params![root_path],
            decode_workspace_project,
        )
    }

    pub async fn delete_workspace_project(
        &self,
        project_id: &ProjectId,
    ) -> Result<bool, StorageError> {
        expect_changed(
            self.submit_async(v2(V2WriteOp::DeleteWorkspaceProject {
                project_id: project_id.clone(),
            }))
            .await?,
        )
    }

    // =========================================================================
    // V2.2 Sections
    // =========================================================================

    pub async fn upsert_section(&self, section: &SectionRecord) -> Result<(), StorageError> {
        expect_unit(
            self.submit_async(v2(V2WriteOp::UpsertSection {
                section: section.clone(),
            }))
            .await?,
        )
    }

    pub fn upsert_section_blocking(&self, section: &SectionRecord) -> Result<(), StorageError> {
        expect_unit(self.submit_blocking(v2(V2WriteOp::UpsertSection {
            section: section.clone(),
        }))?)
    }

    pub fn list_sections(
        &self,
        project_id: Option<&ProjectId>,
    ) -> Result<Vec<SectionRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        match project_id {
            Some(pid) => query_all(
                &conn,
                &format!(
                    "SELECT {SECTION_COLUMNS} FROM sections
                     WHERE project_id = ?1
                     ORDER BY sort_order ASC, name ASC, section_id ASC"
                ),
                params![pid.as_str()],
                decode_section,
            ),
            None => query_all(
                &conn,
                &format!(
                    "SELECT {SECTION_COLUMNS} FROM sections
                     ORDER BY sort_order ASC, name ASC, section_id ASC"
                ),
                [],
                decode_section,
            ),
        }
    }

    pub fn get_section(
        &self,
        section_id: &SectionId,
    ) -> Result<Option<SectionRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        query_one(
            &conn,
            &format!("SELECT {SECTION_COLUMNS} FROM sections WHERE section_id = ?1"),
            params![section_id.as_str()],
            decode_section,
        )
    }

    pub async fn delete_section(&self, section_id: &SectionId) -> Result<bool, StorageError> {
        expect_changed(
            self.submit_async(v2(V2WriteOp::DeleteSection {
                section_id: section_id.clone(),
            }))
            .await?,
        )
    }

    // =========================================================================
    // V2.3 Session organization meta (`active_subagents` is runtime-only)
    // =========================================================================

    pub async fn upsert_session_meta(
        &self,
        meta: &SessionOrganizationMeta,
        updated_at_ms: i64,
    ) -> Result<(), StorageError> {
        expect_unit(
            self.submit_async(v2(V2WriteOp::UpsertSessionMeta {
                meta: meta.clone(),
                updated_at_ms,
            }))
            .await?,
        )
    }

    pub fn upsert_session_meta_blocking(
        &self,
        meta: &SessionOrganizationMeta,
        updated_at_ms: i64,
    ) -> Result<(), StorageError> {
        expect_unit(self.submit_blocking(v2(V2WriteOp::UpsertSessionMeta {
            meta: meta.clone(),
            updated_at_ms,
        }))?)
    }

    pub fn get_session_meta(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<SessionOrganizationMeta>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        query_one(
            &conn,
            &format!("SELECT {SESSION_META_COLUMNS} FROM session_meta WHERE session_id = ?1"),
            params![session_id.as_str()],
            decode_session_meta,
        )
    }

    pub fn list_session_meta(&self) -> Result<Vec<SessionOrganizationMeta>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        query_all(
            &conn,
            &format!(
                "SELECT {SESSION_META_COLUMNS} FROM session_meta
                 ORDER BY updated_at_ms DESC, session_id ASC"
            ),
            [],
            decode_session_meta,
        )
    }

    pub async fn delete_session_meta(&self, session_id: &SessionId) -> Result<bool, StorageError> {
        expect_changed(
            self.submit_async(v2(V2WriteOp::DeleteSessionMeta {
                session_id: session_id.clone(),
            }))
            .await?,
        )
    }

    // =========================================================================
    // V2.4 Permission rules
    // =========================================================================

    pub async fn upsert_permission_rule(
        &self,
        rule: &ToolPermissionRule,
    ) -> Result<(), StorageError> {
        expect_unit(
            self.submit_async(v2(V2WriteOp::UpsertPermissionRule { rule: rule.clone() }))
                .await?,
        )
    }

    pub fn upsert_permission_rule_blocking(
        &self,
        rule: &ToolPermissionRule,
    ) -> Result<(), StorageError> {
        expect_unit(
            self.submit_blocking(v2(V2WriteOp::UpsertPermissionRule { rule: rule.clone() }))?,
        )
    }

    pub fn list_permission_rules(&self) -> Result<Vec<ToolPermissionRule>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        query_all(
            &conn,
            &format!(
                "SELECT {PERMISSION_RULE_COLUMNS} FROM permission_rules
                 ORDER BY created_at_ms ASC, rule_id ASC"
            ),
            [],
            decode_permission_rule,
        )
    }

    pub fn get_permission_rule(
        &self,
        rule_id: &PermissionRuleId,
    ) -> Result<Option<ToolPermissionRule>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        query_one(
            &conn,
            &format!("SELECT {PERMISSION_RULE_COLUMNS} FROM permission_rules WHERE rule_id = ?1"),
            params![rule_id.as_str()],
            decode_permission_rule,
        )
    }

    pub async fn delete_permission_rule(
        &self,
        rule_id: &PermissionRuleId,
    ) -> Result<bool, StorageError> {
        expect_changed(
            self.submit_async(v2(V2WriteOp::DeletePermissionRule {
                rule_id: rule_id.clone(),
            }))
            .await?,
        )
    }

    // =========================================================================
    // V2.5 Artifacts
    // =========================================================================

    pub async fn upsert_artifact(&self, artifact: &ArtifactRecord) -> Result<(), StorageError> {
        expect_unit(
            self.submit_async(v2(V2WriteOp::UpsertArtifact {
                artifact: artifact.clone(),
            }))
            .await?,
        )
    }

    pub fn upsert_artifact_blocking(&self, artifact: &ArtifactRecord) -> Result<(), StorageError> {
        expect_unit(self.submit_blocking(v2(V2WriteOp::UpsertArtifact {
            artifact: artifact.clone(),
        }))?)
    }

    pub fn list_artifacts(
        &self,
        session_id: Option<&SessionId>,
    ) -> Result<Vec<ArtifactRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        match session_id {
            Some(sid) => query_all(
                &conn,
                &format!(
                    "SELECT {ARTIFACT_COLUMNS} FROM artifacts
                     WHERE session_id = ?1
                     ORDER BY created_at_ms ASC, artifact_id ASC"
                ),
                params![sid.as_str()],
                decode_artifact,
            ),
            None => query_all(
                &conn,
                &format!(
                    "SELECT {ARTIFACT_COLUMNS} FROM artifacts
                     ORDER BY created_at_ms ASC, artifact_id ASC"
                ),
                [],
                decode_artifact,
            ),
        }
    }

    pub fn get_artifact(
        &self,
        artifact_id: &ArtifactId,
    ) -> Result<Option<ArtifactRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        query_one(
            &conn,
            &format!("SELECT {ARTIFACT_COLUMNS} FROM artifacts WHERE artifact_id = ?1"),
            params![artifact_id.as_str()],
            decode_artifact,
        )
    }

    pub async fn delete_artifact(&self, artifact_id: &ArtifactId) -> Result<bool, StorageError> {
        expect_changed(
            self.submit_async(v2(V2WriteOp::DeleteArtifact {
                artifact_id: artifact_id.clone(),
            }))
            .await?,
        )
    }

    // =========================================================================
    // V2.6 Staged 2PC diff batches (pre-edit snapshots for rollback)
    // =========================================================================

    pub async fn insert_staged_diff_batch(
        &self,
        record: &StagedDiffBatchRecord,
    ) -> Result<(), StorageError> {
        expect_unit(
            self.submit_async(v2(V2WriteOp::InsertStagedDiffBatch {
                record: record.clone(),
            }))
            .await?,
        )
    }

    pub async fn update_staged_diff_batch(&self, record: &StagedDiffBatchRecord) -> Result<(), StorageError> {
        expect_unit(self.submit_async(v2(V2WriteOp::UpdateStagedDiffBatch { record: record.clone() })).await?)
    }

    pub fn insert_staged_diff_batch_blocking(
        &self,
        record: &StagedDiffBatchRecord,
    ) -> Result<(), StorageError> {
        expect_unit(self.submit_blocking(v2(V2WriteOp::InsertStagedDiffBatch {
            record: record.clone(),
        }))?)
    }

    pub fn get_staged_diff_batch(
        &self,
        batch_id: &DiffBatchId,
    ) -> Result<Option<StagedDiffBatchRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let cas = &self.inner.cas;
        query_one(
            &conn,
            &format!("SELECT {STAGED_BATCH_COLUMNS} FROM staged_diff_batches WHERE batch_id = ?1"),
            params![batch_id.as_str()],
            |row| decode_staged_batch(row, cas),
        )
    }

    pub fn list_staged_diff_batches(
        &self,
        session_id: &SessionId,
    ) -> Result<Vec<StagedDiffBatchSummary>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        query_all(
            &conn,
            "SELECT batch_id, session_id, label, files_json, rolled_back, created_at_ms
             FROM staged_diff_batches
             WHERE session_id = ?1
             ORDER BY created_at_ms ASC, batch_id ASC",
            params![session_id.as_str()],
            |row| {
                let files_json: String = row.get(3)?;
                let files: Vec<StagedFileDiff> = json_decode(&files_json)?;
                Ok(StagedDiffBatchSummary {
                    batch_id: DiffBatchId(row.get(0)?),
                    session_id: SessionId(row.get(1)?),
                    label: row.get(2)?,
                    files,
                    rollback_available: row.get::<_, i64>(4)? == 0,
                    created_at_ms: row.get(5)?,
                })
            },
        )
    }

    pub async fn mark_staged_diff_batch_rolled_back(
        &self,
        batch_id: &DiffBatchId,
    ) -> Result<bool, StorageError> {
        expect_changed(
            self.submit_async(v2(V2WriteOp::MarkStagedDiffBatchRolledBack {
                batch_id: batch_id.clone(),
            }))
            .await?,
        )
    }
}

// =============================================================================
// Reader helpers & row decoders
// =============================================================================

fn query_all<T, P, F>(
    conn: &Connection,
    sql: &str,
    params: P,
    decode: F,
) -> Result<Vec<T>, StorageError>
where
    P: rusqlite::Params,
    F: FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
{
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map(params, decode)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn query_one<T, P, F>(
    conn: &Connection,
    sql: &str,
    params: P,
    decode: F,
) -> Result<Option<T>, StorageError>
where
    P: rusqlite::Params,
    F: FnOnce(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
{
    let mut stmt = conn.prepare_cached(sql)?;
    stmt.query_row(params, decode)
        .optional()
        .map_err(StorageError::from)
}

fn decode_workspace_project(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectRecord> {
    Ok(ProjectRecord {
        project_id: ProjectId(row.get(0)?),
        name: row.get(1)?,
        root_path: row.get(2)?,
        git_branch: row.get(3)?,
        updated_at_ms: row.get(4)?,
    })
}

fn decode_section(row: &rusqlite::Row<'_>) -> rusqlite::Result<SectionRecord> {
    Ok(SectionRecord {
        section_id: SectionId(row.get(0)?),
        project_id: ProjectId(row.get(1)?),
        name: row.get(2)?,
        sort_order: row.get(3)?,
        collapsed: row.get::<_, i64>(4)? != 0,
        updated_at_ms: row.get(5)?,
    })
}

fn decode_session_meta(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionOrganizationMeta> {
    let mode_str: String = row.get(4)?;
    let permission_mode: PermissionMode = enum_from_str(&mode_str).map_err(sql_decode_err)?;
    Ok(SessionOrganizationMeta {
        session_id: SessionId(row.get(0)?),
        section_id: row.get::<_, Option<String>>(1)?.map(SectionId),
        parent_session_id: row.get::<_, Option<String>>(2)?.map(SessionId),
        forked_from_ledger_seq: row.get::<_, Option<i64>>(3)?.map(|seq| seq as u64),
        permission_mode,
        pinned: row.get::<_, i64>(5)? != 0,
        archived: row.get::<_, i64>(6)? != 0,
        active_subagents: Vec::new(),
    })
}

fn decode_permission_rule(row: &rusqlite::Row<'_>) -> rusqlite::Result<ToolPermissionRule> {
    let decision_str: String = row.get(3)?;
    let decision: PermissionDecision = enum_from_str(&decision_str).map_err(sql_decode_err)?;
    Ok(ToolPermissionRule {
        rule_id: PermissionRuleId(row.get(0)?),
        tool_pattern: row.get(1)?,
        argument_pattern: row.get(2)?,
        decision,
        scope: row.get(4)?,
        note: row.get(5)?,
        created_at_ms: row.get(6)?,
    })
}

fn decode_artifact(row: &rusqlite::Row<'_>) -> rusqlite::Result<ArtifactRecord> {
    let kind_str: String = row.get(3)?;
    let kind: ArtifactKind = enum_from_str(&kind_str).map_err(sql_decode_err)?;
    Ok(ArtifactRecord {
        artifact_id: ArtifactId(row.get(0)?),
        session_id: SessionId(row.get(1)?),
        title: row.get(2)?,
        kind,
        language: row.get(4)?,
        content: row.get(5)?,
        created_at_ms: row.get(6)?,
        updated_at_ms: row.get(7)?,
    })
}

fn decode_staged_batch(
    row: &rusqlite::Row<'_>,
    cas: &CasBlobStore,
) -> rusqlite::Result<StagedDiffBatchRecord> {
    let files_json: String = row.get(3)?;
    let snapshots_json: String = row.get(4)?;
    let rolled_back = row.get::<_, i64>(5)? != 0;
    let snapshots = decode_snapshots_from_cas(cas, &snapshots_json).map_err(sql_decode_err)?;
    Ok(StagedDiffBatchRecord {
        summary: StagedDiffBatchSummary {
            batch_id: DiffBatchId(row.get(0)?),
            session_id: SessionId(row.get(1)?),
            label: row.get(2)?,
            files: json_decode(&files_json)?,
            rollback_available: !rolled_back,
            created_at_ms: row.get(6)?,
        },
        snapshots,
        rolled_back,
    })
}

// =============================================================================
// Writer-thread execution
// =============================================================================

pub(super) fn execute_v2_op(
    conn: &Connection,
    cas: &CasBlobStore,
    op: V2WriteOp,
) -> Result<WriteReply, StorageError> {
    match op {
        V2WriteOp::UpsertWorkspaceProject { project } => {
            // Legacy NOT NULL columns get neutral defaults on insert and are preserved on update.
            conn.execute(
                "INSERT INTO projects (
                     project_id, root_path, name, toolchain_fingerprint_json,
                     scripts_json, allowed_paths_json, passport_summary, updated_at_ms, git_branch
                 ) VALUES (?1, ?2, ?3, '{}', '{}', '[]', '', ?4, ?5)
                 ON CONFLICT(project_id) DO UPDATE SET
                     name = excluded.name,
                     root_path = excluded.root_path,
                     git_branch = excluded.git_branch,
                     updated_at_ms = excluded.updated_at_ms",
                params![
                    project.project_id.as_str(),
                    project.root_path,
                    project.name,
                    project.updated_at_ms,
                    project.git_branch,
                ],
            )?;
            Ok(WriteReply::Unit)
        }
        V2WriteOp::DeleteWorkspaceProject { project_id } => {
            let changed = conn.execute(
                "DELETE FROM projects WHERE project_id = ?1",
                params![project_id.as_str()],
            )?;
            Ok(WriteReply::Changed(changed > 0))
        }
        V2WriteOp::UpsertSection { section } => {
            conn.execute(
                "INSERT INTO sections (
                     section_id, project_id, name, sort_order, collapsed, updated_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(section_id) DO UPDATE SET
                     project_id = excluded.project_id,
                     name = excluded.name,
                     sort_order = excluded.sort_order,
                     collapsed = excluded.collapsed,
                     updated_at_ms = excluded.updated_at_ms",
                params![
                    section.section_id.as_str(),
                    section.project_id.as_str(),
                    section.name,
                    section.sort_order,
                    i64::from(section.collapsed),
                    section.updated_at_ms,
                ],
            )?;
            Ok(WriteReply::Unit)
        }
        V2WriteOp::DeleteSection { section_id } => {
            let changed = conn.execute(
                "DELETE FROM sections WHERE section_id = ?1",
                params![section_id.as_str()],
            )?;
            Ok(WriteReply::Changed(changed > 0))
        }
        V2WriteOp::UpsertSessionMeta {
            meta,
            updated_at_ms,
        } => {
            let mode_str = enum_to_str(&meta.permission_mode)?;
            conn.execute(
                "INSERT INTO session_meta (
                     session_id, section_id, parent_session_id, forked_from_ledger_seq,
                     permission_mode, pinned, archived, updated_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(session_id) DO UPDATE SET
                     section_id = excluded.section_id,
                     parent_session_id = excluded.parent_session_id,
                     forked_from_ledger_seq = excluded.forked_from_ledger_seq,
                     permission_mode = excluded.permission_mode,
                     pinned = excluded.pinned,
                     archived = excluded.archived,
                     updated_at_ms = excluded.updated_at_ms",
                params![
                    meta.session_id.as_str(),
                    meta.section_id.as_ref().map(SectionId::as_str),
                    meta.parent_session_id.as_ref().map(SessionId::as_str),
                    meta.forked_from_ledger_seq.map(|seq| seq as i64),
                    mode_str,
                    i64::from(meta.pinned),
                    i64::from(meta.archived),
                    updated_at_ms,
                ],
            )?;
            Ok(WriteReply::Unit)
        }
        V2WriteOp::DeleteSessionMeta { session_id } => {
            let changed = conn.execute(
                "DELETE FROM session_meta WHERE session_id = ?1",
                params![session_id.as_str()],
            )?;
            Ok(WriteReply::Changed(changed > 0))
        }
        V2WriteOp::UpsertPermissionRule { rule } => {
            let decision_str = enum_to_str(&rule.decision)?;
            conn.execute(
                "INSERT INTO permission_rules (
                     rule_id, tool_pattern, argument_pattern, decision, scope, note, created_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(rule_id) DO UPDATE SET
                     tool_pattern = excluded.tool_pattern,
                     argument_pattern = excluded.argument_pattern,
                     decision = excluded.decision,
                     scope = excluded.scope,
                     note = excluded.note,
                     created_at_ms = excluded.created_at_ms",
                params![
                    rule.rule_id.as_str(),
                    rule.tool_pattern,
                    rule.argument_pattern,
                    decision_str,
                    rule.scope,
                    rule.note,
                    rule.created_at_ms,
                ],
            )?;
            Ok(WriteReply::Unit)
        }
        V2WriteOp::DeletePermissionRule { rule_id } => {
            let changed = conn.execute(
                "DELETE FROM permission_rules WHERE rule_id = ?1",
                params![rule_id.as_str()],
            )?;
            Ok(WriteReply::Changed(changed > 0))
        }
        V2WriteOp::UpsertArtifact { artifact } => {
            let kind_str = enum_to_str(&artifact.kind)?;
            conn.execute(
                "INSERT INTO artifacts (
                     artifact_id, session_id, title, kind, language, content,
                     created_at_ms, updated_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(artifact_id) DO UPDATE SET
                     session_id = excluded.session_id,
                     title = excluded.title,
                     kind = excluded.kind,
                     language = excluded.language,
                     content = excluded.content,
                     created_at_ms = excluded.created_at_ms,
                     updated_at_ms = excluded.updated_at_ms",
                params![
                    artifact.artifact_id.as_str(),
                    artifact.session_id.as_str(),
                    artifact.title,
                    kind_str,
                    artifact.language,
                    artifact.content,
                    artifact.created_at_ms,
                    artifact.updated_at_ms,
                ],
            )?;
            Ok(WriteReply::Unit)
        }
        V2WriteOp::DeleteArtifact { artifact_id } => {
            let changed = conn.execute(
                "DELETE FROM artifacts WHERE artifact_id = ?1",
                params![artifact_id.as_str()],
            )?;
            Ok(WriteReply::Changed(changed > 0))
        }
        V2WriteOp::InsertStagedDiffBatch { record } => {
            let raw_files_json = serde_json::to_string(&record.summary.files)?;
            let files_json = crate::redact::redact_json_string(&raw_files_json);
            let snapshots_json = encode_snapshots_to_cas(cas, &record.snapshots)?;
            let label = crate::redact::redact_secrets(&record.summary.label);
            conn.execute(
                "INSERT INTO staged_diff_batches (
                     batch_id, session_id, label, files_json, snapshots_json,
                     rolled_back, created_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    record.summary.batch_id.as_str(),
                    record.summary.session_id.as_str(),
                    label,
                    files_json,
                    snapshots_json,
                    i64::from(record.rolled_back),
                    record.summary.created_at_ms,
                ],
            )?;
            Ok(WriteReply::Unit)
        }
        V2WriteOp::UpdateStagedDiffBatch { record } => {
            let raw_files_json = serde_json::to_string(&record.summary.files)?;
            let files_json = crate::redact::redact_json_string(&raw_files_json);
            let snapshots_json = encode_snapshots_to_cas(cas, &record.snapshots)?;
            let label = crate::redact::redact_secrets(&record.summary.label);
            let changed = conn.execute(
                "UPDATE staged_diff_batches SET files_json = ?2, snapshots_json = ?3, rolled_back = ?4, label = ?5 WHERE batch_id = ?1",
                params![record.summary.batch_id.as_str(), files_json, snapshots_json, i64::from(record.rolled_back), label],
            )?;
            if changed == 0 { return Err(StorageError::NotFound(format!("staged diff batch {}", record.summary.batch_id))); }
            Ok(WriteReply::Unit)
        }
        V2WriteOp::MarkStagedDiffBatchRolledBack { batch_id } => {
            let changed = conn.execute(
                "UPDATE staged_diff_batches
                 SET rolled_back = 1
                 WHERE batch_id = ?1 AND rolled_back = 0",
                params![batch_id.as_str()],
            )?;
            Ok(WriteReply::Changed(changed > 0))
        }
    }
}
