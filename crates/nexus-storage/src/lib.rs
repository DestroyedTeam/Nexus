//! T1 Backend: SQLite WAL group-commit ledger, FTS5 BM25 index, APFS SSD guard,
//! two-phase `EffectIntent` synchronous journal, and BLAKE3 CAS blob store.

pub mod apfs;
pub mod cas;
pub mod ledger;
pub mod redact;
pub mod schema;
pub mod storage;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_v2;

use thiserror::Error;

pub const CRATE_NAME: &str = "nexus-storage";

pub use apfs::{FsStatInfo, inspect_filesystem, validate_apfs_ssd, verify_local_apfs_ssd};
pub use cas::{CasBlobStore, DEFAULT_INLINE_LIMIT, ExternalizedText};
pub use ledger::{GENESIS_PREV_HASH, compute_ledger_event_hash, default_event_index_text};
pub use redact::{redact_json_string, redact_json_value, redact_secrets};
pub use schema::{SCHEMA_VERSION, initialize_schema, prepare_database_migration, sanitize_fts5_query};
pub use storage::{
    AuditRowInsert, CheckpointRecord, CrossSessionDocRow, EffectRecordStatus, MailboxEnvelope,
    ProjectRecord, SessionDocKind, SessionFtsHit, SqliteStorage, StagedDiffBatchRecord,
    SessionTimelineMeta, StagedFileSnapshot, StorageConfig, StoredAuditRow, StoredEffect, StoredSession,
};

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("unsupported filesystem at '{path}' (fstype='{fstype}'): {reason}")]
    UnsupportedFilesystem {
        path: String,
        fstype: String,
        reason: String,
    },
    #[error("CAS blob tamper detected: expected {expected}, actual {actual}")]
    CasTamperDetected {
        expected: String,
        actual: String,
    },
    #[error("CAS blob not found: {0}")]
    BlobNotFound(String),
    #[error("ledger hash chain tampered for session '{session_id}' at seq {ledger_seq}")]
    LedgerChainTampered {
        session_id: String,
        ledger_seq: u64,
    },
    #[error("record not found: {0}")]
    NotFound(String),
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("database schema version {found} is newer than supported version {supported}; downgrade refused")]
    SchemaDowngrade { found: u32, supported: u32 },
    #[error("storage writer channel closed")]
    ChannelClosed,
}
