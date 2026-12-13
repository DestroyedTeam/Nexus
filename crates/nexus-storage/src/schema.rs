//! SQLite WAL schema initialization, connection PRAGMA tuning, and FTS5 safe token query sanitizer.

use crate::StorageError;
use nexus_types::APP_NAMESPACE;
use rusqlite::{Connection, params};

pub const SCHEMA_VERSION: u32 = 2;

pub(crate) fn configure_writer_connection(conn: &Connection) -> Result<(), StorageError> {
    conn.execute_batch(
        "PRAGMA auto_vacuum = INCREMENTAL;
         PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA wal_autocheckpoint = 1000;
         PRAGMA temp_store = MEMORY;",
    )?;
    Ok(())
}

/// Checks `PRAGMA user_version` against `SCHEMA_VERSION`, refuses downgrades, and takes a
/// pre-migration safety backup `<db_path>.v<old>.bak` before upgrading an existing on-disk DB.
pub fn prepare_database_migration(
    conn: &Connection,
    db_path: &std::path::Path,
) -> Result<(), StorageError> {
    let current_ver: u32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if current_ver > SCHEMA_VERSION {
        return Err(StorageError::SchemaDowngrade {
            found: current_ver,
            supported: SCHEMA_VERSION,
        });
    }
    if current_ver < SCHEMA_VERSION && db_path.exists() {
        let has_existing_tables: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'sessions'",
            [],
            |row| row.get(0),
        )?;
        if has_existing_tables > 0 {
            let backup_name = format!(
                "{}.v{current_ver}.bak",
                db_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("nexus.db")
            );
            let backup_path = db_path.with_file_name(backup_name);
            if !backup_path.exists() {
                let _ = std::fs::copy(db_path, &backup_path);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&backup_path, std::fs::Permissions::from_mode(0o600));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn configure_reader_connection(conn: &Connection) -> Result<(), StorageError> {
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA foreign_keys = ON;
         PRAGMA query_only = ON;
         PRAGMA temp_store = MEMORY;",
    )?;
    Ok(())
}

/// Create all `nexus.db` tables, FTS5 virtual indices, and secondary B-tree indices idempotently
/// inside an atomic `BEGIN IMMEDIATE ... COMMIT` migration transaction.
pub fn initialize_schema(conn: &Connection) -> Result<(), StorageError> {
    let current_ver: u32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if current_ver > SCHEMA_VERSION {
        return Err(StorageError::SchemaDowngrade {
            found: current_ver,
            supported: SCHEMA_VERSION,
        });
    }
    let started_tx = conn.is_autocommit();
    if started_tx {
        conn.execute_batch("BEGIN IMMEDIATE")?;
    }
    let result = initialize_schema_inner(conn);
    if started_tx {
        match result {
            Ok(()) => conn.execute_batch("COMMIT")?,
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                return Err(err);
            }
        }
    } else {
        result?;
    }
    Ok(())
}

fn initialize_schema_inner(conn: &Connection) -> Result<(), StorageError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS nexus_meta (
             key TEXT PRIMARY KEY,
             value TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS projects (
             project_id TEXT PRIMARY KEY,
             root_path TEXT NOT NULL,
             name TEXT NOT NULL,
             toolchain_fingerprint_json TEXT NOT NULL,
             scripts_json TEXT NOT NULL,
             allowed_paths_json TEXT NOT NULL,
             passport_summary TEXT NOT NULL,
             updated_at_ms INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_projects_root_path
             ON projects(root_path, updated_at_ms DESC);
         CREATE INDEX IF NOT EXISTS idx_projects_updated
             ON projects(updated_at_ms DESC);

         CREATE TABLE IF NOT EXISTS sessions (
             session_id TEXT PRIMARY KEY,
             project_id TEXT NOT NULL,
             title TEXT NOT NULL,
             worktree_path TEXT,
             branch TEXT,
             status TEXT NOT NULL,
             state_rev INTEGER NOT NULL,
             last_ledger_seq INTEGER NOT NULL,
             last_stream_seq INTEGER NOT NULL,
             updated_at_ms INTEGER NOT NULL,
             created_at_ms INTEGER NOT NULL DEFAULT 0,
             pinned_constraints_json TEXT NOT NULL,
             rolling_summary TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_sessions_updated
             ON sessions(updated_at_ms DESC);
         CREATE INDEX IF NOT EXISTS idx_sessions_project
             ON sessions(project_id, updated_at_ms DESC);

         CREATE TABLE IF NOT EXISTS semantic_ledger (
             session_id TEXT NOT NULL,
             ledger_seq INTEGER NOT NULL,
             state_rev INTEGER NOT NULL,
             payload_json TEXT NOT NULL,
             index_text TEXT NOT NULL,
             prev_hash TEXT NOT NULL,
             event_hash TEXT NOT NULL,
             created_at_ms INTEGER NOT NULL DEFAULT 0,
             PRIMARY KEY (session_id, ledger_seq)
         );
         CREATE VIRTUAL TABLE IF NOT EXISTS session_fts USING fts5(
             session_id UNINDEXED,
             ledger_seq UNINDEXED,
             content,
             tokenize = 'unicode61'
         );

         CREATE TABLE IF NOT EXISTS effect_journal (
             effect_id TEXT PRIMARY KEY,
             idempotency_key TEXT NOT NULL UNIQUE,
             session_id TEXT NOT NULL,
             superstep INTEGER NOT NULL,
             tool_name TEXT NOT NULL,
             pre_file_hashes_json TEXT NOT NULL,
             payload_summary TEXT NOT NULL,
             recorded_at_ms INTEGER NOT NULL,
             committed INTEGER NOT NULL DEFAULT 0,
             succeeded INTEGER,
             goal_verified INTEGER,
             post_file_hashes_json TEXT,
             outcome_blob_hash TEXT,
             completed_at_ms INTEGER
         );
         CREATE INDEX IF NOT EXISTS idx_effects_inflight
             ON effect_journal(committed, session_id, recorded_at_ms ASC);

         CREATE TABLE IF NOT EXISTS checkpoints (
             checkpoint_id TEXT PRIMARY KEY,
             session_id TEXT NOT NULL,
             superstep INTEGER NOT NULL,
             parent_checkpoint_id TEXT,
             state_rev INTEGER NOT NULL,
             state_json TEXT NOT NULL,
             created_at_ms INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_checkpoints_session_latest
             ON checkpoints(session_id, superstep DESC, state_rev DESC, created_at_ms DESC);

         CREATE TABLE IF NOT EXISTS session_mailbox (
             message_id TEXT PRIMARY KEY,
             from_session_id TEXT NOT NULL,
             to_session_id TEXT NOT NULL,
             kind TEXT NOT NULL,
             subject TEXT NOT NULL,
             payload_json TEXT NOT NULL,
             delivered INTEGER NOT NULL DEFAULT 0,
             created_at_ms INTEGER NOT NULL,
             acked_at_ms INTEGER
         );
         CREATE INDEX IF NOT EXISTS idx_mailbox_pending
             ON session_mailbox(to_session_id, acked_at_ms, created_at_ms ASC);

         CREATE TABLE IF NOT EXISTS memories (
             memory_id TEXT PRIMARY KEY,
             scope TEXT NOT NULL,
             project_id TEXT,
             kind TEXT NOT NULL,
             title TEXT NOT NULL,
             summary_card TEXT NOT NULL,
             full_body TEXT NOT NULL,
             path_globs_json TEXT NOT NULL,
             evidence_anchor TEXT NOT NULL,
             supersedes_id TEXT,
             confidence REAL NOT NULL,
             status TEXT NOT NULL,
             created_at_ms INTEGER NOT NULL,
             last_verified_ms INTEGER NOT NULL,
             hit_count INTEGER NOT NULL DEFAULT 0
         );
         CREATE INDEX IF NOT EXISTS idx_memories_filter
             ON memories(scope, project_id, status, last_verified_ms DESC);
         CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
             memory_id UNINDEXED,
             title,
             summary_card,
             full_body,
             path_globs_text,
             evidence_anchor,
             tokenize = 'unicode61'
         );

         CREATE TABLE IF NOT EXISTS audit_log (
             seq INTEGER PRIMARY KEY AUTOINCREMENT,
             recorded_at_ms INTEGER NOT NULL,
             caller_origin TEXT NOT NULL,
             pid INTEGER NOT NULL,
             action TEXT NOT NULL,
             risk_level TEXT NOT NULL,
             decision TEXT NOT NULL,
             detail_json TEXT NOT NULL,
             prev_hmac TEXT NOT NULL,
             entry_hmac TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS sections (
             section_id TEXT PRIMARY KEY,
             project_id TEXT NOT NULL,
             name TEXT NOT NULL,
             sort_order INTEGER NOT NULL,
             collapsed INTEGER NOT NULL,
             updated_at_ms INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_sections_project
             ON sections(project_id, sort_order ASC);

         CREATE TABLE IF NOT EXISTS session_meta (
             session_id TEXT PRIMARY KEY,
             section_id TEXT,
             parent_session_id TEXT,
             forked_from_ledger_seq INTEGER,
             permission_mode TEXT NOT NULL,
             pinned INTEGER NOT NULL,
             archived INTEGER NOT NULL DEFAULT 0,
             updated_at_ms INTEGER NOT NULL
         );

         CREATE TABLE IF NOT EXISTS permission_rules (
             rule_id TEXT PRIMARY KEY,
             tool_pattern TEXT NOT NULL,
             argument_pattern TEXT,
             decision TEXT NOT NULL,
             scope TEXT NOT NULL,
             note TEXT NOT NULL,
             created_at_ms INTEGER NOT NULL
         );

         CREATE TABLE IF NOT EXISTS artifacts (
             artifact_id TEXT PRIMARY KEY,
             session_id TEXT NOT NULL,
             title TEXT NOT NULL,
             kind TEXT NOT NULL,
             language TEXT,
             content TEXT NOT NULL,
             created_at_ms INTEGER NOT NULL,
             updated_at_ms INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_artifacts_session
             ON artifacts(session_id, created_at_ms ASC);

         CREATE TABLE IF NOT EXISTS staged_diff_batches (
             batch_id TEXT PRIMARY KEY,
             session_id TEXT NOT NULL,
             label TEXT NOT NULL,
             files_json TEXT NOT NULL,
             snapshots_json TEXT NOT NULL,
             rolled_back INTEGER NOT NULL DEFAULT 0,
             created_at_ms INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_staged_diff_batches_session
             ON staged_diff_batches(session_id, created_at_ms ASC);",
    )?;

    // V3 flagship-parity per-session runtime documents (annotations, plans, todos,
    // compaction checkpoints, prompt queue, runtime state).
    conn.execute_batch(&crate::storage::v3_schema_sql())?;

    // V2 migration: legacy `projects` rows gain an optional `git_branch` column.
    if !table_has_column(conn, "projects", "git_branch")?
        && let Err(err) = conn.execute_batch("ALTER TABLE projects ADD COLUMN git_branch TEXT")
        // Tolerate a concurrent opener having added the column between check and ALTER.
        && !table_has_column(conn, "projects", "git_branch")?
    {
        return Err(err.into());
    }

    // V4.1 migration: legacy `session_meta` rows gain a non-null `archived` flag (default 0).
    if !table_has_column(conn, "session_meta", "archived")?
        && let Err(err) = conn.execute_batch(
            "ALTER TABLE session_meta ADD COLUMN archived INTEGER NOT NULL DEFAULT 0",
        )
        && !table_has_column(conn, "session_meta", "archived")?
    {
        return Err(err.into());
    }

    // G11-H migration: preserve historical zero timestamps while adding real event/session
    // creation timestamps to existing databases. The ALTERs are intentionally idempotent.
    for (table, column, sql) in [
        (
            "semantic_ledger",
            "created_at_ms",
            "ALTER TABLE semantic_ledger ADD COLUMN created_at_ms INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "sessions",
            "created_at_ms",
            "ALTER TABLE sessions ADD COLUMN created_at_ms INTEGER NOT NULL DEFAULT 0",
        ),
    ] {
        if !table_has_column(conn, table, column)?
            && let Err(err) = conn.execute_batch(sql)
            && !table_has_column(conn, table, column)?
        {
            return Err(err.into());
        }
    }

    conn.execute(
        "INSERT INTO nexus_meta (key, value) VALUES ('schema_version', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![SCHEMA_VERSION.to_string()],
    )?;
    conn.execute(
        "INSERT INTO nexus_meta (key, value) VALUES ('app_namespace', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![APP_NAMESPACE],
    )?;
    conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))?;

    Ok(())
}

/// Return whether `table` currently has a column named `column` (via `PRAGMA table_info`).
pub(crate) fn table_has_column(
    conn: &Connection,
    table: &str,
    column: &str,
) -> Result<bool, StorageError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let names = stmt.query_map([], |row| row.get::<_, String>(1))?;
    for name in names {
        if name?.eq_ignore_ascii_case(column) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Convert arbitrary raw user text or file paths (such as `crates/nexus-vault/src/lib.rs`,
/// `foo-bar:baz*`, or `AND OR NOT`) into a safe FTS5 `MATCH` expression of double-quoted
/// `unicode61`-aligned alphanumeric tokens joined with `OR`.
///
/// Returns `None` when the input contains no searchable alphanumeric tokens.
pub fn sanitize_fts5_query(raw: &str) -> Option<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();

    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            current.push(ch);
        } else if !current.is_empty() {
            let tok = std::mem::take(&mut current);
            if !tokens.iter().any(|existing| existing.eq_ignore_ascii_case(&tok)) {
                tokens.push(tok);
            }
        }
    }
    if !current.is_empty() && !tokens.iter().any(|existing| existing.eq_ignore_ascii_case(&current))
    {
        tokens.push(current);
    }

    if tokens.is_empty() {
        return None;
    }

    let quoted: Vec<String> = tokens
        .into_iter()
        .take(64)
        .map(|tok| format!("\"{}\"", tok.replace('"', "\"\"")))
        .collect();

    Some(quoted.join(" OR "))
}
