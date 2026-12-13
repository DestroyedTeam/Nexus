//! V3 flagship-parity per-session runtime documents: weighted annotations, structured plans,
//! live todo checklists, compaction checkpoints, the durable FIFO prompt queue, and session
//! runtime state (model override, cost ledger, `/goal` contract), plus cross-session FTS5 search.
//!
//! Every document kind lives in its own dedicated table keyed by `(session_id, doc_key)` with a
//! JSON payload, so the daemon kernel owns the typed schema while storage stays a durable,
//! group-committed key/value store. Writes go through the shared `nexus-wal-writer` thread
//! (`WriteOp::V3`); reads use pooled WAL readers.

use super::{SqliteStorage, WriteOp, WriteReply};
use crate::StorageError;
use crate::ledger::{
    contains_cjk, escape_sqlite_like_pattern, extract_like_terms, text_matches_all_terms,
};
use crate::schema::sanitize_fts5_query;
use nexus_types::{ProjectId, SessionId};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use std::collections::HashSet;

/// Durable per-session V3 document kinds (one dedicated SQLite table each).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionDocKind {
    /// `session_annotations`: weighted live annotations / pinned constraints (key = annotation id).
    Annotation,
    /// `session_plans`: structured Plan-mode drafts (key = plan id, plus `current`).
    Plan,
    /// `session_todos`: live `todo_write` checklist (key = `current`).
    Todos,
    /// `session_compactions`: rolling compaction checkpoint (key = `current`).
    Compaction,
    /// `session_prompt_queue`: serialized FIFO follow-up prompts (key = `current`).
    PromptQueue,
    /// `session_runtime_state`: model override, cost ledger, goal contract (key = facet name).
    RuntimeState,
}

impl SessionDocKind {
    pub const ALL: [SessionDocKind; 6] = [
        SessionDocKind::Annotation,
        SessionDocKind::Plan,
        SessionDocKind::Todos,
        SessionDocKind::Compaction,
        SessionDocKind::PromptQueue,
        SessionDocKind::RuntimeState,
    ];

    /// Allow-listed table name (never user-controlled → safe to interpolate into SQL).
    pub fn table(self) -> &'static str {
        match self {
            SessionDocKind::Annotation => "session_annotations",
            SessionDocKind::Plan => "session_plans",
            SessionDocKind::Todos => "session_todos",
            SessionDocKind::Compaction => "session_compactions",
            SessionDocKind::PromptQueue => "session_prompt_queue",
            SessionDocKind::RuntimeState => "session_runtime_state",
        }
    }
}

/// DDL for every V3 document table (idempotent).
pub(crate) fn v3_schema_sql() -> String {
    let mut sql = String::new();
    for kind in SessionDocKind::ALL {
        let t = kind.table();
        sql.push_str(&format!(
            "CREATE TABLE IF NOT EXISTS {t} (
                 session_id TEXT NOT NULL,
                 doc_key TEXT NOT NULL,
                 doc_json TEXT NOT NULL,
                 updated_at_ms INTEGER NOT NULL,
                 PRIMARY KEY (session_id, doc_key)
             );
             CREATE INDEX IF NOT EXISTS idx_{t}_updated ON {t}(session_id, updated_at_ms ASC);\n"
        ));
    }
    sql
}

/// One cross-session FTS5 hit: `(session_id, ledger_seq, content, score)` (higher = better).
pub type SessionFtsHit = (SessionId, u64, String, f64);

/// Cross-session V3 document row joined with `sessions.project_id` for global analytics/leaderboards.
#[derive(Debug, Clone)]
pub struct CrossSessionDocRow {
    pub session_id: SessionId,
    pub project_id: ProjectId,
    pub updated_at_ms: i64,
    pub doc: Value,
}

pub(super) enum V3WriteOp {
    UpsertDoc {
        kind: SessionDocKind,
        session_id: SessionId,
        key: String,
        json: String,
        updated_at_ms: i64,
    },
    DeleteDoc {
        kind: SessionDocKind,
        session_id: SessionId,
        key: String,
    },
}

fn v3(op: V3WriteOp) -> WriteOp {
    WriteOp::V3(Box::new(op))
}

impl SqliteStorage {
    /// Durably upserts one V3 session document.
    pub async fn upsert_session_doc(
        &self,
        kind: SessionDocKind,
        session_id: &SessionId,
        key: &str,
        doc: &Value,
        updated_at_ms: i64,
    ) -> Result<(), StorageError> {
        match self
            .submit_async(v3(V3WriteOp::UpsertDoc {
                kind,
                session_id: session_id.clone(),
                key: key.to_string(),
                json: serde_json::to_string(doc)?,
                updated_at_ms,
            }))
            .await?
        {
            WriteReply::Unit => Ok(()),
            _ => unreachable!("V3 upsert returns Unit"),
        }
    }

    /// Blocking variant of [`Self::upsert_session_doc`].
    pub fn upsert_session_doc_blocking(
        &self,
        kind: SessionDocKind,
        session_id: &SessionId,
        key: &str,
        doc: &Value,
        updated_at_ms: i64,
    ) -> Result<(), StorageError> {
        match self.submit_blocking(v3(V3WriteOp::UpsertDoc {
            kind,
            session_id: session_id.clone(),
            key: key.to_string(),
            json: serde_json::to_string(doc)?,
            updated_at_ms,
        }))? {
            WriteReply::Unit => Ok(()),
            _ => unreachable!("V3 upsert returns Unit"),
        }
    }

    /// Deletes one V3 session document; returns whether a row was removed.
    pub async fn delete_session_doc(
        &self,
        kind: SessionDocKind,
        session_id: &SessionId,
        key: &str,
    ) -> Result<bool, StorageError> {
        match self
            .submit_async(v3(V3WriteOp::DeleteDoc {
                kind,
                session_id: session_id.clone(),
                key: key.to_string(),
            }))
            .await?
        {
            WriteReply::Changed(c) => Ok(c),
            _ => unreachable!("V3 delete returns Changed"),
        }
    }

    pub fn get_session_doc(
        &self,
        kind: SessionDocKind,
        session_id: &SessionId,
        key: &str,
    ) -> Result<Option<Value>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let sql = format!(
            "SELECT doc_json FROM {} WHERE session_id = ?1 AND doc_key = ?2",
            kind.table()
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        let raw: Option<String> = stmt
            .query_row(params![session_id.as_str(), key], |row| row.get(0))
            .optional()?;
        match raw {
            Some(r) => Ok(Some(serde_json::from_str(&r)?)),
            None => Ok(None),
        }
    }

    /// Lists every document of `kind` for a session ordered by `updated_at_ms`, then key.
    pub fn list_session_docs(
        &self,
        kind: SessionDocKind,
        session_id: &SessionId,
    ) -> Result<Vec<(String, Value)>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let sql = format!(
            "SELECT doc_key, doc_json FROM {} WHERE session_id = ?1
             ORDER BY updated_at_ms ASC, doc_key ASC",
            kind.table()
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![session_id.as_str()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (k, raw) = row?;
            out.push((k, serde_json::from_str(&raw)?));
        }
        Ok(out)
    }

    /// Lists every document across all sessions matching `doc_key`, joined with `sessions.project_id`.
    pub fn list_all_session_docs_for_key(
        &self,
        kind: SessionDocKind,
        doc_key: &str,
    ) -> Result<Vec<CrossSessionDocRow>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let sql = format!(
            "SELECT d.session_id, COALESCE(s.project_id, ''), d.updated_at_ms, d.doc_json
             FROM {} d
             LEFT JOIN sessions s ON s.session_id = d.session_id
             WHERE d.doc_key = ?1
             ORDER BY d.updated_at_ms DESC, d.session_id ASC",
            kind.table()
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![doc_key], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (sid, pid, updated_at_ms, raw) = row?;
            if let Ok(doc) = serde_json::from_str::<Value>(&raw) {
                out.push(CrossSessionDocRow {
                    session_id: SessionId(sid),
                    project_id: ProjectId(pid),
                    updated_at_ms,
                    doc,
                });
            }
        }
        Ok(out)
    }

    /// Cross-session SQLite FTS5 BM25 search over every indexed ledger event (`SearchSessions`).
    pub fn search_all_sessions_fts(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SessionFtsHit>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        search_all_sessions_fts_conn(&conn, query, limit)
    }
}

fn search_all_sessions_fts_conn(
    conn: &Connection,
    query: &str,
    limit: usize,
) -> Result<Vec<SessionFtsHit>, StorageError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let Some(fts_expr) = sanitize_fts5_query(query) else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare_cached(
        "SELECT session_id, ledger_seq, content, bm25(session_fts) AS rank_score
         FROM session_fts
         WHERE session_fts MATCH ?1
         ORDER BY rank_score ASC, ledger_seq ASC
         LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![fts_expr, limit as i64], |row| {
        let sid: String = row.get(0)?;
        let seq = row.get::<_, i64>(1)? as u64;
        let content: String = row.get(2)?;
        let raw_bm25: f64 = row.get(3)?;
        Ok((SessionId(sid), seq, content, (-raw_bm25).max(0.0)))
    })?;
    let mut hits = Vec::new();
    let mut seen: HashSet<(SessionId, u64)> = HashSet::new();
    for hit in rows {
        let (sid, seq, content, score) = hit?;
        if seen.insert((sid.clone(), seq)) {
            hits.push((sid, seq, content, score));
        }
    }

    let trimmed = query.trim();
    if (contains_cjk(trimmed) || hits.is_empty()) && hits.len() < limit && !trimmed.is_empty() {
        let pattern = format!("%{}%", escape_sqlite_like_pattern(trimmed));
        let fetch_limit = (limit.saturating_sub(hits.len())).saturating_mul(4).max(16) as i64;

        // 1) Title match on `sessions.title` (also catches renamed sessions whose title isn't in FTS)
        let mut title_stmt = conn.prepare_cached(
            "SELECT session_id, last_ledger_seq, title
             FROM sessions
             WHERE title LIKE ?1 ESCAPE '\\'
             ORDER BY updated_at_ms DESC, session_id ASC
             LIMIT ?2",
        )?;
        let title_rows = title_stmt.query_map(params![&pattern, fetch_limit], |row| {
            let sid = SessionId(row.get::<_, String>(0)?);
            let seq = row.get::<_, i64>(1)? as u64;
            let title: String = row.get(2)?;
            Ok((sid, seq, title))
        })?;
        for row in title_rows {
            let (sid, seq, title) = row?;
            if seen.insert((sid.clone(), seq)) {
                hits.push((sid, seq, title, 1.5));
                if hits.len() >= limit {
                    return Ok(hits);
                }
            }
        }

        // 2) Substring match on `session_fts.content`
        let mut fts_like_stmt = conn.prepare_cached(
            "SELECT session_id, ledger_seq, content
             FROM session_fts
             WHERE content LIKE ?1 ESCAPE '\\'
             ORDER BY ledger_seq DESC
             LIMIT ?2",
        )?;
        let fts_like_rows = fts_like_stmt.query_map(params![&pattern, fetch_limit], |row| {
            let sid = SessionId(row.get::<_, String>(0)?);
            let seq = row.get::<_, i64>(1)? as u64;
            let content: String = row.get(2)?;
            Ok((sid, seq, content))
        })?;
        for row in fts_like_rows {
            let (sid, seq, content) = row?;
            if seen.insert((sid.clone(), seq)) {
                hits.push((sid, seq, content, 1.0));
                if hits.len() >= limit {
                    return Ok(hits);
                }
            }
        }

        // 3) Substring match on `semantic_ledger` (index_text / payload_json)
        let mut ledger_like_stmt = conn.prepare_cached(
            "SELECT session_id, ledger_seq,
                    CASE WHEN TRIM(index_text) != '' THEN index_text ELSE payload_json END
             FROM semantic_ledger
             WHERE index_text LIKE ?1 ESCAPE '\\' OR payload_json LIKE ?1 ESCAPE '\\'
             ORDER BY ledger_seq DESC
             LIMIT ?2",
        )?;
        let ledger_like_rows =
            ledger_like_stmt.query_map(params![&pattern, fetch_limit], |row| {
                let sid = SessionId(row.get::<_, String>(0)?);
                let seq = row.get::<_, i64>(1)? as u64;
                let content: String = row.get(2)?;
                Ok((sid, seq, content))
            })?;
        for row in ledger_like_rows {
            let (sid, seq, content) = row?;
            if seen.insert((sid.clone(), seq)) {
                hits.push((sid, seq, content, 0.9));
                if hits.len() >= limit {
                    return Ok(hits);
                }
            }
        }

        // 4) Multi-term whitespace query fallback (e.g. "满减 折扣" when terms are non-adjacent)
        let terms = extract_like_terms(trimmed);
        if terms.len() > 1 && hits.len() < limit {
            let first_pat = format!("%{}%", escape_sqlite_like_pattern(&terms[0]));
            let mut title_multi = conn.prepare_cached(
                "SELECT session_id, last_ledger_seq, title
                 FROM sessions
                 WHERE title LIKE ?1 ESCAPE '\\'
                 ORDER BY updated_at_ms DESC, session_id ASC
                 LIMIT ?2",
            )?;
            let tm_rows = title_multi.query_map(params![&first_pat, fetch_limit], |row| {
                Ok((
                    SessionId(row.get::<_, String>(0)?),
                    row.get::<_, i64>(1)? as u64,
                    row.get::<_, String>(2)?,
                ))
            })?;
            for row in tm_rows {
                let (sid, seq, title) = row?;
                if text_matches_all_terms(&title, &terms) && seen.insert((sid.clone(), seq)) {
                    hits.push((sid, seq, title, 1.2));
                    if hits.len() >= limit {
                        return Ok(hits);
                    }
                }
            }

            let mut ledger_multi = conn.prepare_cached(
                "SELECT session_id, ledger_seq,
                        CASE WHEN TRIM(index_text) != '' THEN index_text ELSE payload_json END
                 FROM semantic_ledger
                 WHERE index_text LIKE ?1 ESCAPE '\\' OR payload_json LIKE ?1 ESCAPE '\\'
                 ORDER BY ledger_seq DESC
                 LIMIT ?2",
            )?;
            let lm_rows = ledger_multi.query_map(params![&first_pat, fetch_limit], |row| {
                Ok((
                    SessionId(row.get::<_, String>(0)?),
                    row.get::<_, i64>(1)? as u64,
                    row.get::<_, String>(2)?,
                ))
            })?;
            for row in lm_rows {
                let (sid, seq, content) = row?;
                if text_matches_all_terms(&content, &terms) && seen.insert((sid.clone(), seq)) {
                    hits.push((sid, seq, content, 0.8));
                    if hits.len() >= limit {
                        break;
                    }
                }
            }
        }
    }

    Ok(hits)
}

pub(super) fn execute_v3_op(conn: &Connection, op: V3WriteOp) -> Result<WriteReply, StorageError> {
    match op {
        V3WriteOp::UpsertDoc {
            kind,
            session_id,
            key,
            json,
            updated_at_ms,
        } => {
            conn.execute(
                &format!(
                    "INSERT INTO {} (session_id, doc_key, doc_json, updated_at_ms)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(session_id, doc_key) DO UPDATE SET
                         doc_json = excluded.doc_json,
                         updated_at_ms = excluded.updated_at_ms",
                    kind.table()
                ),
                params![session_id.as_str(), key, json, updated_at_ms],
            )?;
            Ok(WriteReply::Unit)
        }
        V3WriteOp::DeleteDoc {
            kind,
            session_id,
            key,
        } => {
            let changed = conn.execute(
                &format!(
                    "DELETE FROM {} WHERE session_id = ?1 AND doc_key = ?2",
                    kind.table()
                ),
                params![session_id.as_str(), key],
            )?;
            Ok(WriteReply::Changed(changed > 0))
        }
    }
}

#[cfg(test)]
mod cjk_search_tests {
    use crate::{SqliteStorage, StorageConfig};
    use nexus_protocol::{SemanticEvent, SemanticEventPayload};
    use nexus_types::{ProjectId, SessionId, SessionStatus, SessionSummary};
    use tempfile::TempDir;

    #[tokio::test]
    async fn cjk_fts_and_like_fallback_hit_titles_and_bodies() {
        let tmp = TempDir::new().unwrap();
        let storage = SqliteStorage::open(StorageConfig {
            root_dir: tmp.path().join("db"),
            group_commit_interval_ms: 5,
            max_batch_size: 32,
            enforce_apfs: false,
        })
        .unwrap();

        let s_body = SessionSummary {
            session_id: SessionId("ses_body".into()),
            project_id: ProjectId("prj_cjk".into()),
            title: "促销逻辑排查".into(),
            worktree_path: None,
            branch: None,
            status: SessionStatus::Idle,
            state_rev: 1,
            last_ledger_seq: 1,
            last_stream_seq: 0,
            updated_at_ms: 1000,
        };
        let s_title = SessionSummary {
            session_id: SessionId("ses_title".into()),
            project_id: ProjectId("prj_cjk".into()),
            title: "双十一满减计算器".into(),
            worktree_path: None,
            branch: None,
            status: SessionStatus::Idle,
            state_rev: 1,
            last_ledger_seq: 1,
            last_stream_seq: 0,
            updated_at_ms: 2000,
        };
        storage.upsert_session(&s_body, &[], "").await.unwrap();
        storage.upsert_session(&s_title, &[], "").await.unwrap();
        storage
            .append_semantic_event(
                &SemanticEvent {
                    session_id: s_body.session_id.clone(),
                    ledger_seq: 1,
                    state_rev: 1,
                    payload: SemanticEventPayload::UserPromptCommitted {
                        prompt: "帮我检查满减叠加折扣的边界条件".into(),
                    },
                },
                None,
            )
            .await
            .unwrap();

        let hits_mj = storage.search_all_sessions_fts("满减", 10).unwrap();
        assert!(hits_mj.iter().any(|h| h.0 == s_title.session_id));
        assert!(hits_mj.iter().any(|h| h.0 == s_body.session_id));

        let hits_zk = storage.search_all_sessions_fts("折扣", 10).unwrap();
        assert!(hits_zk.iter().any(|h| h.0 == s_body.session_id));

        let per_sess = storage
            .search_session_fts(&s_body.session_id, "折扣", 10)
            .unwrap();
        assert!(!per_sess.is_empty());

        let multi = storage.search_all_sessions_fts("满减 折扣", 10).unwrap();
        assert!(multi.iter().any(|h| h.0 == s_body.session_id));

        assert!(storage.search_all_sessions_fts("***", 10).unwrap().is_empty());
        assert!(storage.search_all_sessions_fts("%%%", 10).unwrap().is_empty());
    }
}
