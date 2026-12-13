//! `SqliteStorage`: SQLite WAL engine with a dedicated 50ms group-commit writer thread
//! (`nexus-wal-writer`), immediate `F_FULLFSYNC` durability barrier for `EffectIntent`,
//! pooled lock-free WAL readers, and full persistence for Sessions, Effects, Checkpoints,
//! Mailbox, Projects, Memories (FTS5 BM25), and Audit HMAC rows.

use crate::StorageError;
use crate::apfs::verify_local_apfs_ssd;
use crate::cas::{CasBlobStore, full_fsync_file};
use crate::ledger::{
    append_event_in_tx, load_events_after_conn, search_session_fts_conn, verify_ledger_chain_conn,
};
use crate::schema::{
    configure_reader_connection, configure_writer_connection, initialize_schema,
    prepare_database_migration, sanitize_fts5_query,
};
use nexus_protocol::SemanticEvent;
use nexus_types::{
    CallerOrigin, ConfigRiskLevel, EffectCommit, EffectId, EffectIntent, MailboxMessageId,
    MemoryId, MemoryKind, MemoryRecord, MemoryScope, MemoryStatus, ProjectId, SessionId,
    SessionStatus, SessionSummary,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use tracing::warn;

mod v2;
mod v3;
pub use v2::{StagedDiffBatchRecord, StagedFileSnapshot};
pub use v3::{CrossSessionDocRow, SessionDocKind, SessionFtsHit};
pub(crate) use v3::v3_schema_sql;

/// Configuration for `SqliteStorage`.
#[derive(Debug, Clone)]
pub struct StorageConfig {
    pub root_dir: PathBuf,
    pub group_commit_interval_ms: u64,
    pub max_batch_size: usize,
    pub enforce_apfs: bool,
}

impl StorageConfig {
    pub fn new(root_dir: impl Into<PathBuf>) -> Self {
        Self {
            root_dir: root_dir.into(),
            group_commit_interval_ms: 50,
            max_batch_size: 64,
            enforce_apfs: true,
        }
    }
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            root_dir: PathBuf::from("."),
            group_commit_interval_ms: 50,
            max_batch_size: 64,
            enforce_apfs: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSession {
    pub summary: SessionSummary,
    pub pinned_constraints: Vec<String>,
    pub rolling_summary: String,
}

pub type SessionTimelineMeta = (i64, i64, Vec<(u64, i64)>);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredEffect {
    pub intent: EffectIntent,
    pub commit: Option<EffectCommit>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
pub enum EffectRecordStatus {
    Recorded,
    AlreadyExists { existing: StoredEffect },
}

impl EffectRecordStatus {
    pub fn is_newly_recorded(&self) -> bool {
        matches!(self, Self::Recorded)
    }

    pub fn is_already_exists(&self) -> bool {
        matches!(self, Self::AlreadyExists { .. })
    }

    pub fn existing(&self) -> Option<&StoredEffect> {
        match self {
            Self::Recorded => None,
            Self::AlreadyExists { existing } => Some(existing),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointRecord {
    pub checkpoint_id: String,
    pub session_id: SessionId,
    pub superstep: u64,
    pub parent_checkpoint_id: Option<String>,
    pub state_rev: u64,
    pub state_json: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailboxEnvelope {
    pub message_id: MailboxMessageId,
    pub from_session_id: SessionId,
    pub to_session_id: SessionId,
    pub kind: String,
    pub subject: String,
    pub payload_json: String,
    pub delivered: bool,
    pub created_at_ms: i64,
    pub acked_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectRecord {
    pub project_id: ProjectId,
    pub root_path: String,
    pub name: String,
    pub toolchain_fingerprint: serde_json::Value,
    pub scripts: BTreeMap<String, String>,
    pub allowed_paths: Vec<String>,
    pub passport_summary: String,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredAuditRow {
    pub seq: u64,
    pub recorded_at_ms: i64,
    pub caller_origin: CallerOrigin,
    pub pid: u32,
    pub action: String,
    pub risk_level: ConfigRiskLevel,
    pub decision: String,
    pub detail_json: String,
    pub prev_hmac: String,
    pub entry_hmac: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditRowInsert {
    pub recorded_at_ms: i64,
    pub caller_origin: CallerOrigin,
    pub pid: u32,
    pub action: String,
    pub risk_level: ConfigRiskLevel,
    pub decision: String,
    pub detail_json: String,
    pub prev_hmac: String,
    pub entry_hmac: String,
}

fn enum_to_str<T: Serialize>(value: &T) -> Result<String, StorageError> {
    match serde_json::to_value(value)? {
        serde_json::Value::String(s) => Ok(s),
        other => Ok(other.to_string()),
    }
}

fn enum_from_str<T: DeserializeOwned>(raw: &str) -> Result<T, StorageError> {
    Ok(serde_json::from_value(serde_json::Value::String(
        raw.to_owned(),
    ))?)
}

fn sql_decode_err(err: StorageError) -> rusqlite::Error {
    match err {
        StorageError::Sqlite(s) => s,
        other => rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            Box::new(other),
        ),
    }
}

enum WriteOp {
    UpsertSession {
        summary: SessionSummary,
        pinned_constraints: Vec<String>,
        rolling_summary: String,
    },
    DeleteSession {
        session_id: SessionId,
    },
    AppendSemanticEvent {
        event: SemanticEvent,
        index_text: Option<String>,
    },
    RecordEffectIntent {
        intent: EffectIntent,
    },
    CommitEffect {
        commit: EffectCommit,
    },
    SaveCheckpoint {
        record: CheckpointRecord,
    },
    SendMailboxMessage {
        envelope: MailboxEnvelope,
    },
    AckMailboxMessage {
        message_id: MailboxMessageId,
        acked_at_ms: i64,
    },
    UpsertProject {
        project: ProjectRecord,
    },
    UpsertMemory {
        record: MemoryRecord,
    },
    UpdateMemoryStatus {
        memory_id: MemoryId,
        status: MemoryStatus,
        last_verified_ms: i64,
    },
    RecordMemoryHit {
        memory_id: MemoryId,
    },
    AppendAuditRow {
        row: AuditRowInsert,
    },
    /// V2 workspace organization writes (projects/sections/session meta/permission rules/
    /// artifacts/staged diff batches), executed by `v2::execute_v2_op`.
    V2(Box<v2::V2WriteOp>),
    /// V3 per-session runtime documents, executed by `v3::execute_v3_op`.
    V3(Box<v3::V3WriteOp>),
    FlushBarrier,
    WalCheckpointTruncate,
    IncrementalVacuum { max_pages: u32 },
}

const CHECKPOINT_CAS_PREFIX: &str = "cas_nxz1:";
const CHECKPOINT_INLINE_THRESHOLD: usize = 2048;
/// Bounded per-session checkpoint retention window preventing O(N^2) SQLite growth.
pub const MAX_CHECKPOINTS_PER_SESSION: i64 = 16;
const WRITER_QUEUE_BOUND: usize = 4096;

impl WriteOp {
    fn requires_immediate_sync(&self) -> bool {
        matches!(
            self,
            WriteOp::RecordEffectIntent { .. }
                | WriteOp::FlushBarrier
                | WriteOp::WalCheckpointTruncate
        )
    }
}

enum WriteReply {
    Unit,
    EventHash(String),
    EffectStatus(Box<EffectRecordStatus>),
    AuditSeq(u64),
    /// Whether a conditional mutation (e.g. delete) affected at least one row.
    Changed(bool),
}

enum ReplyHandle {
    Async(oneshot::Sender<Result<WriteReply, StorageError>>),
    Sync(SyncSender<Result<WriteReply, StorageError>>),
}

impl ReplyHandle {
    fn send(self, result: Result<WriteReply, StorageError>) {
        match self {
            ReplyHandle::Async(tx) => {
                let _ = tx.send(result);
            }
            ReplyHandle::Sync(tx) => {
                let _ = tx.send(result);
            }
        }
    }
}

struct WriteRequest {
    op: WriteOp,
    reply: ReplyHandle,
}

enum WriterCommand {
    Request(Box<WriteRequest>),
    Shutdown,
}

struct ReaderPool {
    db_path: PathBuf,
    idle: Mutex<Vec<Connection>>,
}

struct PooledReader<'a> {
    pool: &'a ReaderPool,
    conn: Option<Connection>,
}

impl std::ops::Deref for PooledReader<'_> {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        self.conn.as_ref().expect("pooled connection active")
    }
}

impl Drop for PooledReader<'_> {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take()
            && let Ok(mut guard) = self.pool.idle.lock()
            && guard.len() < 8
        {
            guard.push(conn);
        }
    }
}

impl ReaderPool {
    fn new(db_path: PathBuf) -> Self {
        Self {
            db_path,
            idle: Mutex::new(Vec::new()),
        }
    }

    fn checkout(&self) -> Result<PooledReader<'_>, StorageError> {
        if let Ok(mut guard) = self.idle.lock()
            && let Some(conn) = guard.pop()
        {
            return Ok(PooledReader {
                pool: self,
                conn: Some(conn),
            });
        }

        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(&self.db_path, flags)?;
        configure_reader_connection(&conn)?;
        Ok(PooledReader {
            pool: self,
            conn: Some(conn),
        })
    }
}

struct StorageMetrics {
    batch_commits: AtomicU64,
    ops_committed: AtomicU64,
}

struct StorageInner {
    config: StorageConfig,
    db_path: PathBuf,
    cas: CasBlobStore,
    reader_pool: ReaderPool,
    writer_tx: Mutex<Option<SyncSender<WriterCommand>>>,
    writer_join: Mutex<Option<JoinHandle<()>>>,
    metrics: Arc<StorageMetrics>,
}

impl Drop for StorageInner {
    fn drop(&mut self) {
        if let Ok(mut tx_guard) = self.writer_tx.lock()
            && let Some(tx) = tx_guard.take()
        {
            let _ = tx.send(WriterCommand::Shutdown);
        }
        if let Ok(mut join_guard) = self.writer_join.lock()
            && let Some(handle) = join_guard.take()
        {
            let _ = handle.join();
        }
    }
}

/// Thread-safe handle to `<root_dir>/nexus.db` (WAL + 50ms group-commit writer + reader pool)
/// and its companion sharded BLAKE3 `CasBlobStore`.
#[derive(Clone)]
pub struct SqliteStorage {
    inner: Arc<StorageInner>,
}

impl std::fmt::Debug for SqliteStorage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteStorage")
            .field("db_path", &self.inner.db_path)
            .field(
                "batch_commits",
                &self.inner.metrics.batch_commits.load(Ordering::Relaxed),
            )
            .finish()
    }
}

impl SqliteStorage {
    /// Open or initialize `<root_dir>/nexus.db` and `<root_dir>/blobs`, verifying APFS SSD
    /// constraints when `config.enforce_apfs` is enabled, and spawn `nexus-wal-writer`.
    pub fn open(mut config: StorageConfig) -> Result<Self, StorageError> {
        if config.max_batch_size == 0 {
            config.max_batch_size = 64;
        }
        if config.enforce_apfs {
            verify_local_apfs_ssd(&config.root_dir)?;
        }

        fs::create_dir_all(&config.root_dir)?;
        let cas = CasBlobStore::new(&config.root_dir)?;
        let db_path = config.root_dir.join("nexus.db");

        let writer_conn = Connection::open(&db_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&db_path, fs::Permissions::from_mode(0o600));
        }
        configure_writer_connection(&writer_conn)?;
        prepare_database_migration(&writer_conn, &db_path)?;
        initialize_schema(&writer_conn)?;

        let (tx, rx) = mpsc::sync_channel::<WriterCommand>(WRITER_QUEUE_BOUND);
        let metrics = Arc::new(StorageMetrics {
            batch_commits: AtomicU64::new(0),
            ops_committed: AtomicU64::new(0),
        });

        let writer_db_path = db_path.clone();
        let writer_cas = cas.clone();
        let writer_interval = Duration::from_millis(config.group_commit_interval_ms);
        let writer_max_batch = config.max_batch_size;
        let writer_metrics = Arc::clone(&metrics);

        let join_handle = thread::Builder::new()
            .name("nexus-wal-writer".to_string())
            .spawn(move || {
                wal_writer_loop(
                    writer_conn,
                    writer_db_path,
                    writer_cas,
                    rx,
                    writer_interval,
                    writer_max_batch,
                    writer_metrics,
                );
            })?;

        let reader_pool = ReaderPool::new(db_path.clone());

        Ok(Self {
            inner: Arc::new(StorageInner {
                config,
                db_path,
                cas,
                reader_pool,
                writer_tx: Mutex::new(Some(tx)),
                writer_join: Mutex::new(Some(join_handle)),
                metrics,
            }),
        })
    }

    /// Convenience constructor opening `<root_dir>/nexus.db` with default 50ms group-commit settings.
    pub fn open_in_dir(root_dir: impl Into<PathBuf>) -> Result<Self, StorageError> {
        Self::open(StorageConfig::new(root_dir))
    }

    pub fn cas(&self) -> &CasBlobStore {
        &self.inner.cas
    }

    pub fn root_dir(&self) -> &Path {
        &self.inner.config.root_dir
    }

    pub fn db_path(&self) -> &Path {
        &self.inner.db_path
    }

    /// Number of SQLite `BEGIN IMMEDIATE ... COMMIT` transactions executed by `nexus-wal-writer`.
    pub fn batch_commit_count(&self) -> u64 {
        self.inner.metrics.batch_commits.load(Ordering::Acquire)
    }

    /// Total write operations committed across all coalesced batches.
    pub fn total_ops_committed(&self) -> u64 {
        self.inner.metrics.ops_committed.load(Ordering::Acquire)
    }

    fn enqueue(&self, req: WriteRequest) -> Result<(), StorageError> {
        let guard = self
            .inner
            .writer_tx
            .lock()
            .map_err(|_| StorageError::ChannelClosed)?;
        let Some(tx) = guard.as_ref() else {
            return Err(StorageError::ChannelClosed);
        };
        tx.send(WriterCommand::Request(Box::new(req)))
            .map_err(|_| StorageError::ChannelClosed)
    }

    async fn submit_async(&self, op: WriteOp) -> Result<WriteReply, StorageError> {
        let (tx, rx) = oneshot::channel();
        self.enqueue(WriteRequest {
            op,
            reply: ReplyHandle::Async(tx),
        })?;
        rx.await.map_err(|_| StorageError::ChannelClosed)?
    }

    fn submit_blocking(&self, op: WriteOp) -> Result<WriteReply, StorageError> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.enqueue(WriteRequest {
            op,
            reply: ReplyHandle::Sync(tx),
        })?;
        rx.recv().map_err(|_| StorageError::ChannelClosed)?
    }

    /// Immediately drain all queued routine writes and force a synchronous WAL flush barrier.
    pub async fn flush(&self) -> Result<(), StorageError> {
        let _ = self.submit_async(WriteOp::FlushBarrier).await?;
        Ok(())
    }

    pub fn flush_blocking(&self) -> Result<(), StorageError> {
        let _ = self.submit_blocking(WriteOp::FlushBarrier)?;
        Ok(())
    }

    /// Runs `PRAGMA wal_checkpoint(TRUNCATE)` on the writer connection so `nexus.db-wal`
    /// is flushed and truncated to zero frames (called during graceful shutdown / maintenance).
    pub async fn checkpoint_wal_truncate(&self) -> Result<(), StorageError> {
        // Release idle pooled readers so WAL checkpoint can truncate cleanly.
        if let Ok(mut idle) = self.inner.reader_pool.idle.lock() {
            idle.clear();
        }
        let _ = self.submit_async(WriteOp::WalCheckpointTruncate).await?;
        Ok(())
    }

    pub fn checkpoint_wal_truncate_blocking(&self) -> Result<(), StorageError> {
        if let Ok(mut idle) = self.inner.reader_pool.idle.lock() {
            idle.clear();
        }
        let _ = self.submit_blocking(WriteOp::WalCheckpointTruncate)?;
        Ok(())
    }

    /// Reclaims free SQLite pages incrementally (`PRAGMA incremental_vacuum(N)`).
    pub async fn incremental_vacuum(&self, max_pages: u32) -> Result<(), StorageError> {
        let _ = self
            .submit_async(WriteOp::IncrementalVacuum { max_pages })
            .await?;
        Ok(())
    }

    /// Stores a shadow-rewind workspace file snapshot in the globally deduplicated, compressed
    /// `CasBlobStore` (eliminating per-session duplicate blobs under `shadow-rewind/`).
    pub fn shadow_rewind_put_blob(&self, bytes: &[u8]) -> Result<String, StorageError> {
        self.inner.cas.put_compressed(bytes)
    }

    /// Retrieves a shadow-rewind workspace file snapshot from the shared `CasBlobStore`.
    pub fn shadow_rewind_get_blob(&self, hash: &str) -> Result<Vec<u8>, StorageError> {
        self.inner.cas.get_compressed(hash)
    }

    /// Deletes `<root_dir>/shadow-rewind/<session_id>` safely (single path component guard).
    pub fn cleanup_session_shadow_rewind(&self, session_id: &SessionId) {
        remove_session_shadow_rewind_dir(&self.inner.config.root_dir, session_id.as_str());
    }

    // =========================================================================
    // 1. Sessions & Semantic Ledger
    // =========================================================================

    pub async fn upsert_session(
        &self,
        summary: &SessionSummary,
        pinned_constraints: &[String],
        rolling_summary: &str,
    ) -> Result<(), StorageError> {
        let _ = self
            .submit_async(WriteOp::UpsertSession {
                summary: summary.clone(),
                pinned_constraints: pinned_constraints.to_vec(),
                rolling_summary: rolling_summary.to_owned(),
            })
            .await?;
        Ok(())
    }

    pub fn upsert_session_blocking(
        &self,
        summary: &SessionSummary,
        pinned_constraints: &[String],
        rolling_summary: &str,
    ) -> Result<(), StorageError> {
        let _ = self.submit_blocking(WriteOp::UpsertSession {
            summary: summary.clone(),
            pinned_constraints: pinned_constraints.to_vec(),
            rolling_summary: rolling_summary.to_owned(),
        })?;
        Ok(())
    }

    /// Permanently deletes a session and all of its dependent metadata, ledger, FTS, checkpoints,
    /// effects, artifacts, diff batches, and V3 documents in a single SQLite transaction.
    pub async fn delete_session(&self, session_id: &SessionId) -> Result<bool, StorageError> {
        match self
            .submit_async(WriteOp::DeleteSession {
                session_id: session_id.clone(),
            })
            .await?
        {
            WriteReply::Changed(changed) => Ok(changed),
            _ => unreachable!("DeleteSession returns Changed"),
        }
    }

    pub fn get_session(&self, session_id: &SessionId) -> Result<Option<StoredSession>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let mut stmt = conn.prepare_cached(
            "SELECT session_id, project_id, title, worktree_path, branch, status,
                    state_rev, last_ledger_seq, last_stream_seq, updated_at_ms,
                    pinned_constraints_json, rolling_summary
             FROM sessions
             WHERE session_id = ?1",
        )?;

        stmt.query_row(params![session_id.as_str()], decode_stored_session)
            .optional()
            .map_err(StorageError::from)
    }

    pub fn list_sessions(&self) -> Result<Vec<SessionSummary>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let mut stmt = conn.prepare_cached(
            "SELECT session_id, project_id, title, worktree_path, branch, status,
                    state_rev, last_ledger_seq, last_stream_seq, updated_at_ms
             FROM sessions
             ORDER BY updated_at_ms DESC, session_id ASC",
        )?;

        let rows = stmt.query_map([], decode_session_summary)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Append a `SemanticEvent` to the per-session BLAKE3 hash chain and index it into `session_fts`,
    /// coalescing within the 50ms group-commit window. Returns the 64-char hex `event_hash`.
    pub async fn append_semantic_event(
        &self,
        event: &SemanticEvent,
        index_text: Option<&str>,
    ) -> Result<String, StorageError> {
        match self
            .submit_async(WriteOp::AppendSemanticEvent {
                event: event.clone(),
                index_text: index_text.map(str::to_owned),
            })
            .await?
        {
            WriteReply::EventHash(hash) => Ok(hash),
            _ => unreachable!("AppendSemanticEvent returns EventHash"),
        }
    }

    pub fn append_semantic_event_blocking(
        &self,
        event: &SemanticEvent,
        index_text: Option<&str>,
    ) -> Result<String, StorageError> {
        match self.submit_blocking(WriteOp::AppendSemanticEvent {
            event: event.clone(),
            index_text: index_text.map(str::to_owned),
        })? {
            WriteReply::EventHash(hash) => Ok(hash),
            _ => unreachable!("AppendSemanticEvent returns EventHash"),
        }
    }

    pub fn load_events_after(
        &self,
        session_id: &SessionId,
        after_ledger_seq: u64,
    ) -> Result<Vec<SemanticEvent>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        load_events_after_conn(&conn, session_id, after_ledger_seq)
    }

    /// Return session creation/update metadata and non-fabricated event timestamps after a
    /// ledger cursor. Legacy rows retain their persisted `0` timestamp.
    pub fn get_session_timeline_meta(
        &self,
        session_id: &SessionId,
        after_ledger_seq: u64,
    ) -> Result<SessionTimelineMeta, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let (session_created_at_ms, session_updated_at_ms) = conn.query_row(
            "SELECT created_at_ms, updated_at_ms FROM sessions WHERE session_id = ?1",
            params![session_id.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let mut stmt = conn.prepare_cached(
            "SELECT ledger_seq, created_at_ms
             FROM semantic_ledger
             WHERE session_id = ?1 AND ledger_seq > ?2
             ORDER BY ledger_seq ASC",
        )?;
        let rows = stmt.query_map(params![session_id.as_str(), after_ledger_seq as i64], |row| {
            Ok((row.get::<_, i64>(0)? as u64, row.get(1)?))
        })?;
        let mut event_timestamps = Vec::new();
        for row in rows {
            event_timestamps.push(row?);
        }
        Ok((session_created_at_ms, session_updated_at_ms, event_timestamps))
    }

    pub fn verify_ledger_chain(&self, session_id: &SessionId) -> Result<u64, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        verify_ledger_chain_conn(&conn, session_id)
    }

    pub fn search_session_fts(
        &self,
        session_id: &SessionId,
        query: &str,
        limit: usize,
    ) -> Result<Vec<(u64, String, f64)>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        search_session_fts_conn(&conn, session_id, query, limit)
    }

    // =========================================================================
    // 2. Effects (2PC Idempotency + Immediate Synchronous Durability)
    // =========================================================================

    /// Drain all queued writes immediately, record `intent` idempotently into `effect_journal`,
    /// commit under `PRAGMA fullfsync = ON; PRAGMA synchronous = FULL`, and `F_FULLFSYNC` before returning.
    pub async fn record_effect_intent(
        &self,
        intent: EffectIntent,
    ) -> Result<EffectRecordStatus, StorageError> {
        match self
            .submit_async(WriteOp::RecordEffectIntent { intent })
            .await?
        {
            WriteReply::EffectStatus(status) => Ok(*status),
            _ => unreachable!("RecordEffectIntent returns EffectStatus"),
        }
    }

    /// Blocking flavor of `record_effect_intent` with identical immediate WAL + `F_FULLFSYNC` guarantees.
    pub fn record_effect_intent_blocking(
        &self,
        intent: EffectIntent,
    ) -> Result<EffectRecordStatus, StorageError> {
        match self.submit_blocking(WriteOp::RecordEffectIntent { intent })? {
            WriteReply::EffectStatus(status) => Ok(*status),
            _ => unreachable!("RecordEffectIntent returns EffectStatus"),
        }
    }

    pub async fn commit_effect(&self, commit: &EffectCommit) -> Result<(), StorageError> {
        let _ = self
            .submit_async(WriteOp::CommitEffect {
                commit: commit.clone(),
            })
            .await?;
        Ok(())
    }

    pub fn commit_effect_blocking(&self, commit: &EffectCommit) -> Result<(), StorageError> {
        let _ = self.submit_blocking(WriteOp::CommitEffect {
            commit: commit.clone(),
        })?;
        Ok(())
    }

    pub fn get_effect_by_key(
        &self,
        idempotency_key: &str,
    ) -> Result<Option<StoredEffect>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        query_effect_by_key(&conn, idempotency_key)
    }

    pub fn get_effect(&self, effect_id: &EffectId) -> Result<Option<StoredEffect>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let mut stmt = conn.prepare_cached(
            "SELECT effect_id, idempotency_key, session_id, superstep, tool_name,
                    pre_file_hashes_json, payload_summary, recorded_at_ms,
                    committed, succeeded, goal_verified, post_file_hashes_json,
                    outcome_blob_hash, completed_at_ms
             FROM effect_journal
             WHERE effect_id = ?1",
        )?;
        stmt.query_row(params![effect_id.as_str()], decode_stored_effect)
            .optional()
            .map_err(StorageError::from)
    }

    pub fn list_inflight_effects(
        &self,
        session_id: Option<&SessionId>,
    ) -> Result<Vec<EffectIntent>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let sid_opt = session_id.map(SessionId::as_str);
        let mut stmt = conn.prepare_cached(
            "SELECT effect_id, idempotency_key, session_id, superstep, tool_name,
                    pre_file_hashes_json, payload_summary, recorded_at_ms,
                    committed, succeeded, goal_verified, post_file_hashes_json,
                    outcome_blob_hash, completed_at_ms
             FROM effect_journal
             WHERE committed = 0 AND (?1 IS NULL OR session_id = ?1)
             ORDER BY recorded_at_ms ASC, superstep ASC, effect_id ASC",
        )?;

        let rows = stmt.query_map(params![sid_opt], decode_stored_effect)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?.intent);
        }
        Ok(out)
    }

    // =========================================================================
    // 3. Checkpoints
    // =========================================================================

    pub async fn save_checkpoint(&self, record: &CheckpointRecord) -> Result<(), StorageError> {
        let _ = self
            .submit_async(WriteOp::SaveCheckpoint {
                record: record.clone(),
            })
            .await?;
        Ok(())
    }

    pub fn save_checkpoint_blocking(&self, record: &CheckpointRecord) -> Result<(), StorageError> {
        let _ = self.submit_blocking(WriteOp::SaveCheckpoint {
            record: record.clone(),
        })?;
        Ok(())
    }

    pub fn get_checkpoint(
        &self,
        checkpoint_id: &str,
    ) -> Result<Option<CheckpointRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let cas = &self.inner.cas;
        let mut stmt = conn.prepare_cached(
            "SELECT checkpoint_id, session_id, superstep, parent_checkpoint_id,
                    state_rev, state_json, created_at_ms
             FROM checkpoints
             WHERE checkpoint_id = ?1",
        )?;
        stmt.query_row(params![checkpoint_id], |row| decode_checkpoint(row, cas))
            .optional()
            .map_err(StorageError::from)
    }

    pub fn latest_checkpoint(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<CheckpointRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let cas = &self.inner.cas;
        let mut stmt = conn.prepare_cached(
            "SELECT checkpoint_id, session_id, superstep, parent_checkpoint_id,
                    state_rev, state_json, created_at_ms
             FROM checkpoints
             WHERE session_id = ?1
             ORDER BY superstep DESC, state_rev DESC, created_at_ms DESC, rowid DESC
             LIMIT 1",
        )?;
        stmt.query_row(params![session_id.as_str()], |row| decode_checkpoint(row, cas))
            .optional()
            .map_err(StorageError::from)
    }

    pub fn list_checkpoints(
        &self,
        session_id: &SessionId,
    ) -> Result<Vec<CheckpointRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let cas = &self.inner.cas;
        let mut stmt = conn.prepare_cached(
            "SELECT checkpoint_id, session_id, superstep, parent_checkpoint_id,
                    state_rev, state_json, created_at_ms
             FROM checkpoints
             WHERE session_id = ?1
             ORDER BY superstep ASC, state_rev ASC, created_at_ms ASC",
        )?;
        let rows = stmt.query_map(params![session_id.as_str()], |row| decode_checkpoint(row, cas))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    // =========================================================================
    // 4. SessionMailbox
    // =========================================================================

    pub async fn send_mailbox_message(
        &self,
        envelope: &MailboxEnvelope,
    ) -> Result<(), StorageError> {
        let _ = self
            .submit_async(WriteOp::SendMailboxMessage {
                envelope: envelope.clone(),
            })
            .await?;
        Ok(())
    }

    pub fn send_mailbox_message_blocking(
        &self,
        envelope: &MailboxEnvelope,
    ) -> Result<(), StorageError> {
        let _ = self.submit_blocking(WriteOp::SendMailboxMessage {
            envelope: envelope.clone(),
        })?;
        Ok(())
    }

    pub fn list_pending_mailbox(
        &self,
        session_id: &SessionId,
    ) -> Result<Vec<MailboxEnvelope>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let mut stmt = conn.prepare_cached(
            "SELECT message_id, from_session_id, to_session_id, kind, subject,
                    payload_json, delivered, created_at_ms, acked_at_ms
             FROM session_mailbox
             WHERE to_session_id = ?1 AND acked_at_ms IS NULL
             ORDER BY created_at_ms ASC, rowid ASC",
        )?;
        let rows = stmt.query_map(params![session_id.as_str()], decode_mailbox)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub async fn ack_mailbox_message(
        &self,
        message_id: &MailboxMessageId,
        acked_at_ms: i64,
    ) -> Result<(), StorageError> {
        let _ = self
            .submit_async(WriteOp::AckMailboxMessage {
                message_id: message_id.clone(),
                acked_at_ms,
            })
            .await?;
        Ok(())
    }

    pub fn ack_mailbox_message_blocking(
        &self,
        message_id: &MailboxMessageId,
        acked_at_ms: i64,
    ) -> Result<(), StorageError> {
        let _ = self.submit_blocking(WriteOp::AckMailboxMessage {
            message_id: message_id.clone(),
            acked_at_ms,
        })?;
        Ok(())
    }

    // =========================================================================
    // 5. Projects
    // =========================================================================

    pub async fn upsert_project(&self, project: &ProjectRecord) -> Result<(), StorageError> {
        let _ = self
            .submit_async(WriteOp::UpsertProject {
                project: project.clone(),
            })
            .await?;
        Ok(())
    }

    pub fn upsert_project_blocking(&self, project: &ProjectRecord) -> Result<(), StorageError> {
        let _ = self.submit_blocking(WriteOp::UpsertProject {
            project: project.clone(),
        })?;
        Ok(())
    }

    pub fn get_project(&self, project_id: &ProjectId) -> Result<Option<ProjectRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let mut stmt = conn.prepare_cached(
            "SELECT project_id, root_path, name, toolchain_fingerprint_json,
                    scripts_json, allowed_paths_json, passport_summary, updated_at_ms
             FROM projects
             WHERE project_id = ?1",
        )?;
        stmt.query_row(params![project_id.as_str()], decode_project)
            .optional()
            .map_err(StorageError::from)
    }

    pub fn get_project_by_root(
        &self,
        root_path: &str,
    ) -> Result<Option<ProjectRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let mut stmt = conn.prepare_cached(
            "SELECT project_id, root_path, name, toolchain_fingerprint_json,
                    scripts_json, allowed_paths_json, passport_summary, updated_at_ms
             FROM projects
             WHERE root_path = ?1
             ORDER BY updated_at_ms DESC, project_id ASC
             LIMIT 1",
        )?;
        stmt.query_row(params![root_path], decode_project)
            .optional()
            .map_err(StorageError::from)
    }

    pub fn list_projects(&self) -> Result<Vec<ProjectRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let mut stmt = conn.prepare_cached(
            "SELECT project_id, root_path, name, toolchain_fingerprint_json,
                    scripts_json, allowed_paths_json, passport_summary, updated_at_ms
             FROM projects
             ORDER BY updated_at_ms DESC, project_id ASC",
        )?;
        let rows = stmt.query_map([], decode_project)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    // =========================================================================
    // 6. Memories + FTS5 BM25
    // =========================================================================

    pub async fn upsert_memory(&self, record: &MemoryRecord) -> Result<(), StorageError> {
        let _ = self
            .submit_async(WriteOp::UpsertMemory {
                record: record.clone(),
            })
            .await?;
        Ok(())
    }

    pub fn upsert_memory_blocking(&self, record: &MemoryRecord) -> Result<(), StorageError> {
        let _ = self.submit_blocking(WriteOp::UpsertMemory {
            record: record.clone(),
        })?;
        Ok(())
    }

    pub fn get_memory(&self, memory_id: &MemoryId) -> Result<Option<MemoryRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let mut stmt = conn.prepare_cached(
            "SELECT memory_id, scope, project_id, kind, title, summary_card, full_body,
                    path_globs_json, evidence_anchor, supersedes_id, confidence, status,
                    created_at_ms, last_verified_ms, hit_count
             FROM memories
             WHERE memory_id = ?1",
        )?;
        stmt.query_row(params![memory_id.as_str()], decode_memory)
            .optional()
            .map_err(StorageError::from)
    }

    pub async fn update_memory_status(
        &self,
        memory_id: &MemoryId,
        status: MemoryStatus,
        last_verified_ms: i64,
    ) -> Result<(), StorageError> {
        let _ = self
            .submit_async(WriteOp::UpdateMemoryStatus {
                memory_id: memory_id.clone(),
                status,
                last_verified_ms,
            })
            .await?;
        Ok(())
    }

    pub fn update_memory_status_blocking(
        &self,
        memory_id: &MemoryId,
        status: MemoryStatus,
        last_verified_ms: i64,
    ) -> Result<(), StorageError> {
        let _ = self.submit_blocking(WriteOp::UpdateMemoryStatus {
            memory_id: memory_id.clone(),
            status,
            last_verified_ms,
        })?;
        Ok(())
    }

    pub async fn record_memory_hit(&self, memory_id: &MemoryId) -> Result<(), StorageError> {
        let _ = self
            .submit_async(WriteOp::RecordMemoryHit {
                memory_id: memory_id.clone(),
            })
            .await?;
        Ok(())
    }

    pub fn record_memory_hit_blocking(&self, memory_id: &MemoryId) -> Result<(), StorageError> {
        let _ = self.submit_blocking(WriteOp::RecordMemoryHit {
            memory_id: memory_id.clone(),
        })?;
        Ok(())
    }

    pub fn list_memories(
        &self,
        scope: Option<MemoryScope>,
        project_id: Option<&ProjectId>,
        status: Option<MemoryStatus>,
    ) -> Result<Vec<MemoryRecord>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let scope_str = scope.as_ref().map(enum_to_str).transpose()?;
        let pid_str = project_id.map(ProjectId::as_str);
        let status_str = status.as_ref().map(enum_to_str).transpose()?;

        let mut stmt = conn.prepare_cached(
            "SELECT memory_id, scope, project_id, kind, title, summary_card, full_body,
                    path_globs_json, evidence_anchor, supersedes_id, confidence, status,
                    created_at_ms, last_verified_ms, hit_count
             FROM memories
             WHERE (?1 IS NULL OR scope = ?1)
               AND (?2 IS NULL OR project_id = ?2)
               AND (?3 IS NULL OR status = ?3)
             ORDER BY last_verified_ms DESC, created_at_ms DESC, memory_id ASC",
        )?;

        let rows = stmt.query_map(params![scope_str, pid_str, status_str], decode_memory)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Search `memories_fts` with weighted BM25 scoring (`title`, `summary_card`, `full_body`,
    /// `path_globs`, `evidence_anchor`), automatically sanitizing raw user text & file paths.
    pub fn search_memories_bm25(
        &self,
        scope: Option<MemoryScope>,
        project_id: Option<&ProjectId>,
        fts_query: &str,
        limit: usize,
    ) -> Result<Vec<(MemoryRecord, f64)>, StorageError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let Some(sanitized) = sanitize_fts5_query(fts_query) else {
            return Ok(Vec::new());
        };

        let conn = self.inner.reader_pool.checkout()?;
        let scope_str = scope.as_ref().map(enum_to_str).transpose()?;
        let pid_str = project_id.map(ProjectId::as_str);

        let mut stmt = conn.prepare_cached(
            "SELECT m.memory_id, m.scope, m.project_id, m.kind, m.title, m.summary_card,
                    m.full_body, m.path_globs_json, m.evidence_anchor, m.supersedes_id,
                    m.confidence, m.status, m.created_at_ms, m.last_verified_ms, m.hit_count,
                    bm25(memories_fts, 0.0, 5.0, 3.0, 1.0, 2.5, 2.0) AS rank_score
             FROM memories_fts
             INNER JOIN memories m ON m.rowid = memories_fts.rowid
             WHERE memories_fts MATCH ?1
               AND (?2 IS NULL OR m.scope = ?2)
               AND (?3 IS NULL OR m.project_id = ?3)
             ORDER BY rank_score ASC, m.last_verified_ms DESC, m.memory_id ASC
             LIMIT ?4",
        )?;

        let rows = stmt.query_map(
            params![sanitized, scope_str, pid_str, limit as i64],
            |row| {
                let record = decode_memory(row)?;
                let raw_bm25: f64 = row.get(15)?;
                let score = (-raw_bm25).max(0.0);
                Ok((record, score))
            },
        )?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    // =========================================================================
    // 7. Audit Chain Storage
    // =========================================================================

    #[allow(clippy::too_many_arguments)]
    pub async fn append_audit_row(
        &self,
        recorded_at_ms: i64,
        caller_origin: CallerOrigin,
        pid: u32,
        action: impl Into<String>,
        risk_level: ConfigRiskLevel,
        decision: impl Into<String>,
        detail_json: impl Into<String>,
        prev_hmac: impl Into<String>,
        entry_hmac: impl Into<String>,
    ) -> Result<u64, StorageError> {
        let row = AuditRowInsert {
            recorded_at_ms,
            caller_origin,
            pid,
            action: action.into(),
            risk_level,
            decision: decision.into(),
            detail_json: detail_json.into(),
            prev_hmac: prev_hmac.into(),
            entry_hmac: entry_hmac.into(),
        };
        match self.submit_async(WriteOp::AppendAuditRow { row }).await? {
            WriteReply::AuditSeq(seq) => Ok(seq),
            _ => unreachable!("AppendAuditRow returns AuditSeq"),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn append_audit_row_blocking(
        &self,
        recorded_at_ms: i64,
        caller_origin: CallerOrigin,
        pid: u32,
        action: impl Into<String>,
        risk_level: ConfigRiskLevel,
        decision: impl Into<String>,
        detail_json: impl Into<String>,
        prev_hmac: impl Into<String>,
        entry_hmac: impl Into<String>,
    ) -> Result<u64, StorageError> {
        let row = AuditRowInsert {
            recorded_at_ms,
            caller_origin,
            pid,
            action: action.into(),
            risk_level,
            decision: decision.into(),
            detail_json: detail_json.into(),
            prev_hmac: prev_hmac.into(),
            entry_hmac: entry_hmac.into(),
        };
        match self.submit_blocking(WriteOp::AppendAuditRow { row })? {
            WriteReply::AuditSeq(seq) => Ok(seq),
            _ => unreachable!("AppendAuditRow returns AuditSeq"),
        }
    }

    pub fn list_audit_rows(&self) -> Result<Vec<StoredAuditRow>, StorageError> {
        let conn = self.inner.reader_pool.checkout()?;
        let mut stmt = conn.prepare_cached(
            "SELECT seq, recorded_at_ms, caller_origin, pid, action,
                    risk_level, decision, detail_json, prev_hmac, entry_hmac
             FROM audit_log
             ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map([], decode_audit_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}

// =============================================================================
// Row Decoders
// =============================================================================

fn decode_session_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionSummary> {
    let status_str: String = row.get(5)?;
    let status: SessionStatus = enum_from_str(&status_str).map_err(sql_decode_err)?;
    Ok(SessionSummary {
        session_id: SessionId(row.get(0)?),
        project_id: ProjectId(row.get(1)?),
        title: row.get(2)?,
        worktree_path: row.get(3)?,
        branch: row.get(4)?,
        status,
        state_rev: row.get::<_, i64>(6)? as u64,
        last_ledger_seq: row.get::<_, i64>(7)? as u64,
        last_stream_seq: row.get::<_, i64>(8)? as u64,
        updated_at_ms: row.get(9)?,
    })
}

fn decode_stored_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredSession> {
    let summary = decode_session_summary(row)?;
    let pinned_json: String = row.get(10)?;
    let pinned_constraints: Vec<String> =
        serde_json::from_str(&pinned_json).map_err(|e| sql_decode_err(StorageError::Serde(e)))?;
    let rolling_summary: String = row.get(11)?;
    Ok(StoredSession {
        summary,
        pinned_constraints,
        rolling_summary,
    })
}

fn decode_stored_effect(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredEffect> {
    let effect_id = EffectId(row.get(0)?);
    let idempotency_key: String = row.get(1)?;
    let session_id = SessionId(row.get(2)?);
    let superstep = row.get::<_, i64>(3)? as u64;
    let tool_name: String = row.get(4)?;
    let pre_json: String = row.get(5)?;
    let pre_file_hashes: BTreeMap<String, String> =
        serde_json::from_str(&pre_json).map_err(|e| sql_decode_err(StorageError::Serde(e)))?;
    let payload_summary: String = row.get(6)?;
    let recorded_at_ms: i64 = row.get(7)?;
    let committed_flag: i64 = row.get(8)?;

    let intent = EffectIntent {
        effect_id: effect_id.clone(),
        session_id,
        superstep,
        tool_name,
        idempotency_key,
        pre_file_hashes,
        payload_summary,
        recorded_at_ms,
    };

    let commit = if committed_flag != 0 {
        let succeeded = row.get::<_, Option<i64>>(9)?.unwrap_or(0) != 0;
        let goal_verified = row.get::<_, Option<i64>>(10)?.unwrap_or(0) != 0;
        let post_json: String = row
            .get::<_, Option<String>>(11)?
            .unwrap_or_else(|| "{}".to_string());
        let post_file_hashes: BTreeMap<String, String> =
            serde_json::from_str(&post_json).map_err(|e| sql_decode_err(StorageError::Serde(e)))?;
        let outcome_blob_hash: Option<String> = row.get(12)?;
        let completed_at_ms: i64 = row.get::<_, Option<i64>>(13)?.unwrap_or(0);
        Some(EffectCommit {
            effect_id,
            succeeded,
            goal_verified,
            post_file_hashes,
            outcome_blob_hash,
            completed_at_ms,
        })
    } else {
        None
    };

    Ok(StoredEffect { intent, commit })
}

fn query_effect_by_key(
    conn: &Connection,
    idempotency_key: &str,
) -> Result<Option<StoredEffect>, StorageError> {
    let mut stmt = conn.prepare_cached(
        "SELECT effect_id, idempotency_key, session_id, superstep, tool_name,
                pre_file_hashes_json, payload_summary, recorded_at_ms,
                committed, succeeded, goal_verified, post_file_hashes_json,
                outcome_blob_hash, completed_at_ms
         FROM effect_journal
         WHERE idempotency_key = ?1",
    )?;
    stmt.query_row(params![idempotency_key], decode_stored_effect)
        .optional()
        .map_err(StorageError::from)
}

fn decode_checkpoint(
    row: &rusqlite::Row<'_>,
    cas: &CasBlobStore,
) -> rusqlite::Result<CheckpointRecord> {
    let raw_state: String = row.get(5)?;
    let state_json = if let Some(hash) = raw_state.strip_prefix(CHECKPOINT_CAS_PREFIX) {
        let bytes = cas.get_compressed(hash).map_err(sql_decode_err)?;
        String::from_utf8(bytes).map_err(|e| {
            sql_decode_err(StorageError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                e,
            )))
        })?
    } else {
        raw_state
    };
    Ok(CheckpointRecord {
        checkpoint_id: row.get(0)?,
        session_id: SessionId(row.get(1)?),
        superstep: row.get::<_, i64>(2)? as u64,
        parent_checkpoint_id: row.get(3)?,
        state_rev: row.get::<_, i64>(4)? as u64,
        state_json,
        created_at_ms: row.get(6)?,
    })
}

fn remove_session_shadow_rewind_dir(root_dir: &Path, session_id: &str) {
    if session_id.is_empty()
        || session_id.contains('/')
        || session_id.contains('\\')
        || session_id == "."
        || session_id == ".."
    {
        return;
    }
    let dir = root_dir.join("shadow-rewind").join(session_id);
    if dir.exists() {
        let _ = fs::remove_dir_all(&dir);
    }
}

fn decode_mailbox(row: &rusqlite::Row<'_>) -> rusqlite::Result<MailboxEnvelope> {
    Ok(MailboxEnvelope {
        message_id: MailboxMessageId(row.get(0)?),
        from_session_id: SessionId(row.get(1)?),
        to_session_id: SessionId(row.get(2)?),
        kind: row.get(3)?,
        subject: row.get(4)?,
        payload_json: row.get(5)?,
        delivered: row.get::<_, i64>(6)? != 0,
        created_at_ms: row.get(7)?,
        acked_at_ms: row.get(8)?,
    })
}

fn decode_project(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectRecord> {
    let tf_json: String = row.get(3)?;
    let scripts_json: String = row.get(4)?;
    let allowed_json: String = row.get(5)?;

    let toolchain_fingerprint: serde_json::Value =
        serde_json::from_str(&tf_json).map_err(|e| sql_decode_err(StorageError::Serde(e)))?;
    let scripts: BTreeMap<String, String> =
        serde_json::from_str(&scripts_json).map_err(|e| sql_decode_err(StorageError::Serde(e)))?;
    let allowed_paths: Vec<String> =
        serde_json::from_str(&allowed_json).map_err(|e| sql_decode_err(StorageError::Serde(e)))?;

    Ok(ProjectRecord {
        project_id: ProjectId(row.get(0)?),
        root_path: row.get(1)?,
        name: row.get(2)?,
        toolchain_fingerprint,
        scripts,
        allowed_paths,
        passport_summary: row.get(6)?,
        updated_at_ms: row.get(7)?,
    })
}

fn decode_memory(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryRecord> {
    let scope_str: String = row.get(1)?;
    let pid_opt: Option<String> = row.get(2)?;
    let kind_str: String = row.get(3)?;
    let globs_json: String = row.get(7)?;
    let supersedes_opt: Option<String> = row.get(9)?;
    let confidence_f64: f64 = row.get(10)?;
    let status_str: String = row.get(11)?;

    let scope: MemoryScope = enum_from_str(&scope_str).map_err(sql_decode_err)?;
    let kind: MemoryKind = enum_from_str(&kind_str).map_err(sql_decode_err)?;
    let status: MemoryStatus = enum_from_str(&status_str).map_err(sql_decode_err)?;
    let path_globs: Vec<String> =
        serde_json::from_str(&globs_json).map_err(|e| sql_decode_err(StorageError::Serde(e)))?;

    Ok(MemoryRecord {
        memory_id: MemoryId(row.get(0)?),
        scope,
        project_id: pid_opt.map(ProjectId),
        kind,
        title: row.get(4)?,
        summary_card: row.get(5)?,
        full_body: row.get(6)?,
        path_globs,
        evidence_anchor: row.get(8)?,
        supersedes_id: supersedes_opt.map(MemoryId),
        confidence: confidence_f64 as f32,
        status,
        created_at_ms: row.get(12)?,
        last_verified_ms: row.get(13)?,
        hit_count: row.get::<_, i64>(14)? as u64,
    })
}

fn decode_audit_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredAuditRow> {
    let origin_str: String = row.get(2)?;
    let risk_str: String = row.get(5)?;
    let caller_origin: CallerOrigin = enum_from_str(&origin_str).map_err(sql_decode_err)?;
    let risk_level: ConfigRiskLevel = enum_from_str(&risk_str).map_err(sql_decode_err)?;

    Ok(StoredAuditRow {
        seq: row.get::<_, i64>(0)? as u64,
        recorded_at_ms: row.get(1)?,
        caller_origin,
        pid: row.get::<_, i64>(3)? as u32,
        action: row.get(4)?,
        risk_level,
        decision: row.get(6)?,
        detail_json: row.get(7)?,
        prev_hmac: row.get(8)?,
        entry_hmac: row.get(9)?,
    })
}

// =============================================================================
// Background `nexus-wal-writer` Group-Commit Engine
// =============================================================================

fn wal_writer_loop(
    mut conn: Connection,
    db_path: PathBuf,
    cas: CasBlobStore,
    rx: mpsc::Receiver<WriterCommand>,
    interval: Duration,
    max_batch: usize,
    metrics: Arc<StorageMetrics>,
) {
    let mut batch: Vec<WriteRequest> = Vec::with_capacity(max_batch);

    loop {
        let first = match rx.recv() {
            Ok(WriterCommand::Request(req)) => *req,
            Ok(WriterCommand::Shutdown) | Err(_) => break,
        };

        let mut immediate_sync = first.op.requires_immediate_sync();
        let mut should_shutdown = false;
        batch.push(first);

        if immediate_sync {
            // Drain all already-queued writes immediately so EffectIntent commits after them
            // with zero artificial timer wait.
            while batch.len() < max_batch {
                match rx.try_recv() {
                    Ok(WriterCommand::Request(next)) => {
                        let next = *next;
                        immediate_sync |= next.op.requires_immediate_sync();
                        batch.push(next);
                    }
                    Ok(WriterCommand::Shutdown) => {
                        should_shutdown = true;
                        break;
                    }
                    Err(_) => break,
                }
            }
        } else if !interval.is_zero() {
            let deadline = Instant::now() + interval;
            while batch.len() < max_batch {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                match rx.recv_timeout(remaining) {
                    Ok(WriterCommand::Request(next)) => {
                        let next = *next;
                        let next_immediate = next.op.requires_immediate_sync();
                        batch.push(next);
                        if next_immediate {
                            immediate_sync = true;
                            // Drain any remaining queued items immediately and commit right now!
                            while batch.len() < max_batch {
                                match rx.try_recv() {
                                    Ok(WriterCommand::Request(queued)) => batch.push(*queued),
                                    Ok(WriterCommand::Shutdown) => {
                                        should_shutdown = true;
                                        break;
                                    }
                                    Err(_) => break,
                                }
                            }
                            break;
                        }
                    }
                    Ok(WriterCommand::Shutdown) => {
                        should_shutdown = true;
                        break;
                    }
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => {
                        should_shutdown = true;
                        break;
                    }
                }
            }
        } else {
            while batch.len() < max_batch {
                match rx.try_recv() {
                    Ok(WriterCommand::Request(next)) => {
                        let next = *next;
                        immediate_sync |= next.op.requires_immediate_sync();
                        batch.push(next);
                    }
                    Ok(WriterCommand::Shutdown) => {
                        should_shutdown = true;
                        break;
                    }
                    Err(_) => break,
                }
            }
        }

        commit_batch(&mut conn, &db_path, &cas, &mut batch, immediate_sync, &metrics);

        if should_shutdown {
            break;
        }
    }

    // Drain any final messages raced before channel close.
    let mut final_sync = false;
    while let Ok(cmd) = rx.try_recv() {
        if let WriterCommand::Request(req) = cmd {
            let req = *req;
            final_sync |= req.op.requires_immediate_sync();
            batch.push(req);
        }
    }
    if !batch.is_empty() {
        commit_batch(&mut conn, &db_path, &cas, &mut batch, final_sync, &metrics);
    }
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
}

/// Preserve arrival order of non-event writes while ordering concurrent `AppendSemanticEvent`
/// writes inside the same coalesced batch by `(session_id, ledger_seq)` so parallel tasks
/// produce a deterministic ascending BLAKE3 hash chain.
fn sort_semantic_events_in_batch(batch: &mut [WriteRequest]) {
    let event_slots: Vec<usize> = batch
        .iter()
        .enumerate()
        .filter_map(|(idx, req)| match &req.op {
            WriteOp::AppendSemanticEvent { .. } => Some(idx),
            _ => None,
        })
        .collect();

    if event_slots.len() <= 1 {
        return;
    }

    let mut extracted: Vec<WriteRequest> = Vec::with_capacity(event_slots.len());
    for &slot in &event_slots {
        let placeholder = WriteRequest {
            op: WriteOp::FlushBarrier,
            reply: ReplyHandle::Sync(mpsc::sync_channel(1).0),
        };
        extracted.push(std::mem::replace(&mut batch[slot], placeholder));
    }

    extracted.sort_by(|a, b| match (&a.op, &b.op) {
        (
            WriteOp::AppendSemanticEvent { event: ea, .. },
            WriteOp::AppendSemanticEvent { event: eb, .. },
        ) => ea
            .session_id
            .cmp(&eb.session_id)
            .then_with(|| ea.ledger_seq.cmp(&eb.ledger_seq)),
        _ => std::cmp::Ordering::Equal,
    });

    for (slot, item) in event_slots.into_iter().zip(extracted) {
        batch[slot] = item;
    }
}

fn force_wal_fullfsync(db_path: &Path) -> std::io::Result<()> {
    let mut wal_os = db_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    let wal_path = PathBuf::from(wal_os);
    if wal_path.exists() {
        let wal_file = OpenOptions::new().read(true).write(true).open(&wal_path)?;
        full_fsync_file(&wal_file)?;
    }
    let db_file = OpenOptions::new().read(true).write(true).open(db_path)?;
    full_fsync_file(&db_file)?;
    Ok(())
}

fn commit_batch(
    conn: &mut Connection,
    db_path: &Path,
    cas: &CasBlobStore,
    batch: &mut Vec<WriteRequest>,
    immediate_sync: bool,
    metrics: &StorageMetrics,
) {
    if batch.is_empty() {
        return;
    }

    sort_semantic_events_in_batch(batch);

    if immediate_sync && let Err(err) =
        conn.execute_batch("PRAGMA fullfsync = ON; PRAGMA synchronous = FULL;")
    {
        let msg = err.to_string();
        for req in batch.drain(..) {
            req.reply.send(Err(StorageError::Io(std::io::Error::other(
                msg.clone(),
            ))));
        }
        return;
    }

    let mut staged_replies: Vec<(ReplyHandle, Result<WriteReply, StorageError>)> =
        Vec::with_capacity(batch.len());
    let mut succeeded_ops = 0u64;

    let mut post_commit_wal_truncate = false;
    let mut post_commit_vacuum_pages: Option<u32> = None;

    let tx_outcome = (|| -> Result<(), rusqlite::Error> {
        let mut tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        for req in batch.drain(..) {
            match req.op {
                WriteOp::WalCheckpointTruncate => {
                    post_commit_wal_truncate = true;
                    succeeded_ops += 1;
                    staged_replies.push((req.reply, Ok(WriteReply::Unit)));
                }
                WriteOp::IncrementalVacuum { max_pages } => {
                    post_commit_vacuum_pages = Some(
                        post_commit_vacuum_pages.unwrap_or(0).max(max_pages),
                    );
                    succeeded_ops += 1;
                    staged_replies.push((req.reply, Ok(WriteReply::Unit)));
                }
                other_op => {
                    let op_res = (|| -> Result<WriteReply, StorageError> {
                        let sp = tx.savepoint()?;
                        let reply = execute_single_op(&sp, cas, other_op)?;
                        sp.commit()?;
                        Ok(reply)
                    })();
                    if op_res.is_ok() {
                        succeeded_ops += 1;
                    }
                    staged_replies.push((req.reply, op_res));
                }
            }
        }

        tx.commit()?;
        Ok(())
    })();

    if tx_outcome.is_ok() {
        if let Some(pages) = post_commit_vacuum_pages {
            let _ = conn.execute_batch(&format!("PRAGMA incremental_vacuum({pages});"));
        }
        if post_commit_wal_truncate {
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
    }

    if immediate_sync
        && let Err(err) = conn.execute_batch("PRAGMA fullfsync = OFF; PRAGMA synchronous = NORMAL;")
    {
        warn!("failed restoring PRAGMA synchronous = NORMAL: {err}");
    }

    match tx_outcome {
        Ok(()) => {
            if immediate_sync && let Err(sync_err) = force_wal_fullfsync(db_path) {
                let msg = sync_err.to_string();
                for (reply, _) in staged_replies {
                    reply.send(Err(StorageError::Io(std::io::Error::other(msg.clone()))));
                }
                return;
            }
            metrics.batch_commits.fetch_add(1, Ordering::Release);
            metrics
                .ops_committed
                .fetch_add(succeeded_ops, Ordering::Release);

            for (reply, res) in staged_replies {
                reply.send(res);
            }
        }
        Err(tx_err) => {
            let msg = tx_err.to_string();
            for (reply, _) in staged_replies {
                reply.send(Err(StorageError::Io(std::io::Error::other(msg.clone()))));
            }
            for req in batch.drain(..) {
                req.reply.send(Err(StorageError::Io(std::io::Error::other(msg.clone()))));
            }
        }
    }
}

fn execute_single_op(
    conn: &Connection,
    cas: &CasBlobStore,
    op: WriteOp,
) -> Result<WriteReply, StorageError> {
    match op {
        WriteOp::UpsertSession {
            summary,
            pinned_constraints,
            rolling_summary,
        } => {
            let status_str = enum_to_str(&summary.status)?;
            let pinned_json = serde_json::to_string(&pinned_constraints)?;
            conn.execute(
                "INSERT INTO sessions (
                     session_id, project_id, title, worktree_path, branch, status,
                     state_rev, last_ledger_seq, last_stream_seq, updated_at_ms,
                     created_at_ms, pinned_constraints_json, rolling_summary
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(session_id) DO UPDATE SET
                     project_id = excluded.project_id,
                     title = excluded.title,
                     worktree_path = excluded.worktree_path,
                     branch = excluded.branch,
                     status = excluded.status,
                     state_rev = excluded.state_rev,
                     last_ledger_seq = excluded.last_ledger_seq,
                     last_stream_seq = excluded.last_stream_seq,
                     updated_at_ms = excluded.updated_at_ms,
                     pinned_constraints_json = excluded.pinned_constraints_json,
                     rolling_summary = excluded.rolling_summary",
                params![
                    summary.session_id.as_str(),
                    summary.project_id.as_str(),
                    summary.title,
                    summary.worktree_path,
                    summary.branch,
                    status_str,
                    summary.state_rev as i64,
                    summary.last_ledger_seq as i64,
                    summary.last_stream_seq as i64,
                    summary.updated_at_ms,
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|duration| duration.as_millis() as i64)
                        .unwrap_or(0),
                    pinned_json,
                    rolling_summary,
                ],
            )?;
            Ok(WriteReply::Unit)
        }
        WriteOp::DeleteSession { session_id } => {
            let sid = session_id.as_str();
            let changed = conn.execute("DELETE FROM sessions WHERE session_id = ?1", params![sid])?;
            conn.execute("DELETE FROM session_meta WHERE session_id = ?1", params![sid])?;
            conn.execute("DELETE FROM semantic_ledger WHERE session_id = ?1", params![sid])?;
            conn.execute("DELETE FROM session_fts WHERE session_id = ?1", params![sid])?;
            conn.execute("DELETE FROM effect_journal WHERE session_id = ?1", params![sid])?;
            conn.execute("DELETE FROM checkpoints WHERE session_id = ?1", params![sid])?;
            conn.execute(
                "DELETE FROM session_mailbox WHERE from_session_id = ?1 OR to_session_id = ?1",
                params![sid],
            )?;
            conn.execute("DELETE FROM artifacts WHERE session_id = ?1", params![sid])?;
            conn.execute(
                "DELETE FROM staged_diff_batches WHERE session_id = ?1",
                params![sid],
            )?;
            for kind in SessionDocKind::ALL {
                conn.execute(
                    &format!("DELETE FROM {} WHERE session_id = ?1", kind.table()),
                    params![sid],
                )?;
            }
            remove_session_shadow_rewind_dir(cas.root_dir(), sid);
            Ok(WriteReply::Changed(changed > 0))
        }
        WriteOp::AppendSemanticEvent { event, index_text } => {
            let hash = append_event_in_tx(conn, &event, index_text.as_deref())?;
            Ok(WriteReply::EventHash(hash))
        }
        WriteOp::RecordEffectIntent { intent } => {
            if let Some(existing) = query_effect_by_key(conn, &intent.idempotency_key)? {
                return Ok(WriteReply::EffectStatus(Box::new(
                    EffectRecordStatus::AlreadyExists { existing },
                )));
            }
            let pre_json = serde_json::to_string(&intent.pre_file_hashes)?;
            conn.execute(
                "INSERT INTO effect_journal (
                     effect_id, idempotency_key, session_id, superstep, tool_name,
                     pre_file_hashes_json, payload_summary, recorded_at_ms, committed
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)",
                params![
                    intent.effect_id.as_str(),
                    intent.idempotency_key,
                    intent.session_id.as_str(),
                    intent.superstep as i64,
                    intent.tool_name,
                    pre_json,
                    crate::redact::redact_secrets(&intent.payload_summary),
                    intent.recorded_at_ms,
                ],
            )?;
            Ok(WriteReply::EffectStatus(Box::new(EffectRecordStatus::Recorded)))
        }
        WriteOp::CommitEffect { commit } => {
            let post_json = serde_json::to_string(&commit.post_file_hashes)?;
            let changed = conn.execute(
                "UPDATE effect_journal
                 SET committed = 1,
                     succeeded = ?2,
                     goal_verified = ?3,
                     post_file_hashes_json = ?4,
                     outcome_blob_hash = ?5,
                     completed_at_ms = ?6
                 WHERE effect_id = ?1",
                params![
                    commit.effect_id.as_str(),
                    i64::from(commit.succeeded),
                    i64::from(commit.goal_verified),
                    post_json,
                    commit.outcome_blob_hash,
                    commit.completed_at_ms,
                ],
            )?;
            if changed == 0 {
                return Err(StorageError::NotFound(format!(
                    "effect intent '{}' not found",
                    commit.effect_id
                )));
            }
            Ok(WriteReply::Unit)
        }
        WriteOp::SaveCheckpoint { record } => {
            let scrubbed_state = crate::redact::redact_json_string(&record.state_json);
            let stored_state = if scrubbed_state.len() > CHECKPOINT_INLINE_THRESHOLD {
                let hash = cas.put_compressed(scrubbed_state.as_bytes())?;
                format!("{CHECKPOINT_CAS_PREFIX}{hash}")
            } else {
                scrubbed_state
            };
            conn.execute(
                "INSERT INTO checkpoints (
                     checkpoint_id, session_id, superstep, parent_checkpoint_id,
                     state_rev, state_json, created_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(checkpoint_id) DO UPDATE SET
                     session_id = excluded.session_id,
                     superstep = excluded.superstep,
                     parent_checkpoint_id = excluded.parent_checkpoint_id,
                     state_rev = excluded.state_rev,
                     state_json = excluded.state_json,
                     created_at_ms = excluded.created_at_ms",
                params![
                    record.checkpoint_id,
                    record.session_id.as_str(),
                    record.superstep as i64,
                    record.parent_checkpoint_id,
                    record.state_rev as i64,
                    stored_state,
                    record.created_at_ms,
                ],
            )?;
            // Retain only the latest bounded window of checkpoints per session to prevent O(N^2) bloat.
            conn.execute(
                "DELETE FROM checkpoints
                 WHERE session_id = ?1
                   AND checkpoint_id NOT IN (
                       SELECT checkpoint_id FROM checkpoints
                       WHERE session_id = ?1
                       ORDER BY superstep DESC, state_rev DESC, created_at_ms DESC, rowid DESC
                       LIMIT ?2
                   )",
                params![record.session_id.as_str(), MAX_CHECKPOINTS_PER_SESSION],
            )?;
            Ok(WriteReply::Unit)
        }
        WriteOp::SendMailboxMessage { envelope } => {
            conn.execute(
                "INSERT INTO session_mailbox (
                     message_id, from_session_id, to_session_id, kind, subject,
                     payload_json, delivered, created_at_ms, acked_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(message_id) DO UPDATE SET
                     from_session_id = excluded.from_session_id,
                     to_session_id = excluded.to_session_id,
                     kind = excluded.kind,
                     subject = excluded.subject,
                     payload_json = excluded.payload_json,
                     delivered = excluded.delivered,
                     created_at_ms = excluded.created_at_ms,
                     acked_at_ms = excluded.acked_at_ms",
                params![
                    envelope.message_id.as_str(),
                    envelope.from_session_id.as_str(),
                    envelope.to_session_id.as_str(),
                    envelope.kind,
                    envelope.subject,
                    envelope.payload_json,
                    i64::from(envelope.delivered),
                    envelope.created_at_ms,
                    envelope.acked_at_ms,
                ],
            )?;
            Ok(WriteReply::Unit)
        }
        WriteOp::AckMailboxMessage {
            message_id,
            acked_at_ms,
        } => {
            let changed = conn.execute(
                "UPDATE session_mailbox
                 SET delivered = 1, acked_at_ms = ?2
                 WHERE message_id = ?1",
                params![message_id.as_str(), acked_at_ms],
            )?;
            if changed == 0 {
                return Err(StorageError::NotFound(format!(
                    "mailbox message '{}' not found",
                    message_id
                )));
            }
            Ok(WriteReply::Unit)
        }
        WriteOp::UpsertProject { project } => {
            let tf_json = serde_json::to_string(&project.toolchain_fingerprint)?;
            let scripts_json = serde_json::to_string(&project.scripts)?;
            let allowed_json = serde_json::to_string(&project.allowed_paths)?;
            conn.execute(
                "INSERT INTO projects (
                     project_id, root_path, name, toolchain_fingerprint_json,
                     scripts_json, allowed_paths_json, passport_summary, updated_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(project_id) DO UPDATE SET
                     root_path = excluded.root_path,
                     name = excluded.name,
                     toolchain_fingerprint_json = excluded.toolchain_fingerprint_json,
                     scripts_json = excluded.scripts_json,
                     allowed_paths_json = excluded.allowed_paths_json,
                     passport_summary = excluded.passport_summary,
                     updated_at_ms = excluded.updated_at_ms",
                params![
                    project.project_id.as_str(),
                    project.root_path,
                    project.name,
                    tf_json,
                    scripts_json,
                    allowed_json,
                    project.passport_summary,
                    project.updated_at_ms,
                ],
            )?;
            Ok(WriteReply::Unit)
        }
        WriteOp::UpsertMemory { record } => {
            let scope_str = enum_to_str(&record.scope)?;
            let kind_str = enum_to_str(&record.kind)?;
            let status_str = enum_to_str(&record.status)?;
            let globs_json = serde_json::to_string(&record.path_globs)?;
            let globs_text = record.path_globs.join(" ");

            conn.execute(
                "INSERT INTO memories (
                     memory_id, scope, project_id, kind, title, summary_card, full_body,
                     path_globs_json, evidence_anchor, supersedes_id, confidence, status,
                     created_at_ms, last_verified_ms, hit_count
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
                 ON CONFLICT(memory_id) DO UPDATE SET
                     scope = excluded.scope,
                     project_id = excluded.project_id,
                     kind = excluded.kind,
                     title = excluded.title,
                     summary_card = excluded.summary_card,
                     full_body = excluded.full_body,
                     path_globs_json = excluded.path_globs_json,
                     evidence_anchor = excluded.evidence_anchor,
                     supersedes_id = excluded.supersedes_id,
                     confidence = excluded.confidence,
                     status = excluded.status,
                     created_at_ms = excluded.created_at_ms,
                     last_verified_ms = excluded.last_verified_ms,
                     hit_count = excluded.hit_count",
                params![
                    record.memory_id.as_str(),
                    scope_str,
                    record.project_id.as_ref().map(ProjectId::as_str),
                    kind_str,
                    record.title,
                    record.summary_card,
                    record.full_body,
                    globs_json,
                    record.evidence_anchor,
                    record.supersedes_id.as_ref().map(MemoryId::as_str),
                    f64::from(record.confidence),
                    status_str,
                    record.created_at_ms,
                    record.last_verified_ms,
                    record.hit_count as i64,
                ],
            )?;

            let rowid: i64 = conn.query_row(
                "SELECT rowid FROM memories WHERE memory_id = ?1",
                params![record.memory_id.as_str()],
                |r| r.get(0),
            )?;
            conn.execute("DELETE FROM memories_fts WHERE rowid = ?1", params![rowid])?;
            conn.execute(
                "INSERT INTO memories_fts (
                     rowid, memory_id, title, summary_card, full_body, path_globs_text, evidence_anchor
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    rowid,
                    record.memory_id.as_str(),
                    record.title,
                    record.summary_card,
                    record.full_body,
                    globs_text,
                    record.evidence_anchor,
                ],
            )?;

            Ok(WriteReply::Unit)
        }
        WriteOp::UpdateMemoryStatus {
            memory_id,
            status,
            last_verified_ms,
        } => {
            let status_str = enum_to_str(&status)?;
            let changed = conn.execute(
                "UPDATE memories
                 SET status = ?2, last_verified_ms = ?3
                 WHERE memory_id = ?1",
                params![memory_id.as_str(), status_str, last_verified_ms],
            )?;
            if changed == 0 {
                return Err(StorageError::NotFound(format!(
                    "memory '{}' not found",
                    memory_id
                )));
            }
            Ok(WriteReply::Unit)
        }
        WriteOp::RecordMemoryHit { memory_id } => {
            let changed = conn.execute(
                "UPDATE memories
                 SET hit_count = hit_count + 1
                 WHERE memory_id = ?1",
                params![memory_id.as_str()],
            )?;
            if changed == 0 {
                return Err(StorageError::NotFound(format!(
                    "memory '{}' not found",
                    memory_id
                )));
            }
            Ok(WriteReply::Unit)
        }
        WriteOp::AppendAuditRow { row } => {
            let origin_str = enum_to_str(&row.caller_origin)?;
            let risk_str = enum_to_str(&row.risk_level)?;
            conn.execute(
                "INSERT INTO audit_log (
                     recorded_at_ms, caller_origin, pid, action,
                     risk_level, decision, detail_json, prev_hmac, entry_hmac
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    row.recorded_at_ms,
                    origin_str,
                    i64::from(row.pid),
                    row.action,
                    risk_str,
                    row.decision,
                    row.detail_json,
                    row.prev_hmac,
                    row.entry_hmac,
                ],
            )?;
            let seq = conn.last_insert_rowid() as u64;
            Ok(WriteReply::AuditSeq(seq))
        }
        WriteOp::V2(op) => v2::execute_v2_op(conn, cas, *op),
        WriteOp::V3(op) => v3::execute_v3_op(conn, *op),
        WriteOp::FlushBarrier
        | WriteOp::WalCheckpointTruncate
        | WriteOp::IncrementalVacuum { .. } => Ok(WriteReply::Unit),
    }
}
