//! W1 Storage Regression Tests:
//! 1. Secret redaction across `semantic_ledger`, `session_fts`, `checkpoints`, `staged_diff_batches`, `effect_journal`.
//! 2. `staged_diff_batches` CAS-compressed storage (eliminating 4.66x Vec<u8> JSON bloat) + legacy compatibility.
//! 3. `checkpoints` bounded retention window + transparent CAS compression.
//! 4. `DeleteSession` removes `shadow-rewind/<session_id>`.
//! 5. `SCHEMA_VERSION` / `user_version` migration backup, downgrade guard, and `checkpoint_wal_truncate`.

use nexus_protocol::{SemanticEvent, SemanticEventPayload};
use nexus_storage::{
    CheckpointRecord, SCHEMA_VERSION, SqliteStorage, StagedDiffBatchRecord, StagedFileSnapshot,
    StorageConfig, StorageError,
};
use nexus_types::{
    DiffBatchId, EffectId, EffectIntent, ProjectId, SessionId, SessionStatus, SessionSummary,
    StagedDiffBatchSummary, StagedFileDiff,
};
use rusqlite::Connection;
use std::collections::BTreeMap;
use tempfile::TempDir;

fn open_test_storage(dir: &TempDir) -> SqliteStorage {
    SqliteStorage::open(StorageConfig {
        root_dir: dir.path().to_path_buf(),
        group_commit_interval_ms: 2,
        max_batch_size: 32,
        enforce_apfs: false,
    })
    .unwrap()
}

#[tokio::test]
async fn w1_storage_redacts_secrets_across_all_write_surfaces() {
    let dir = TempDir::new().unwrap();
    let storage = open_test_storage(&dir);
    let sid = SessionId::new();
    let pid = ProjectId::new();

    storage
        .upsert_session(
            &SessionSummary {
                session_id: sid.clone(),
                project_id: pid,
                title: "Redaction Test".into(),
                worktree_path: None,
                branch: None,
                status: SessionStatus::Idle,
                state_rev: 1,
                last_ledger_seq: 0,
                last_stream_seq: 0,
                updated_at_ms: 1000,
            },
            &[],
            "",
        )
        .await
        .unwrap();

    let sk = "sk-live-secret9876543210abcdef";
    let bearer = "Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.payload.sig";
    let gh = "gho_SuperSecretGitHubToken123456";
    let proxy = "https://alice:topsecretpass@proxy.internal:8080/path";

    storage
        .append_semantic_event(
            &SemanticEvent {
                session_id: sid.clone(),
                ledger_seq: 1,
                state_rev: 1,
                payload: SemanticEventPayload::UserPromptCommitted {
                    prompt: format!("Use {sk} and {bearer} and {gh} via {proxy} api_key=my_raw_key"),
                },
            },
            None,
        )
        .await
        .unwrap();

    storage
        .save_checkpoint(&CheckpointRecord {
            checkpoint_id: "ckpt_secret".into(),
            session_id: sid.clone(),
            superstep: 1,
            parent_checkpoint_id: None,
            state_rev: 1,
            state_json: format!(r#"{{"note":"{sk}","auth":"{bearer}","api_key":"raw_json_val"}}"#),
            created_at_ms: 1001,
        })
        .await
        .unwrap();

    storage
        .record_effect_intent(EffectIntent {
            effect_id: EffectId::new(),
            idempotency_key: "idem_redact_1".into(),
            session_id: sid.clone(),
            superstep: 1,
            tool_name: "pty_exec".into(),
            pre_file_hashes: BTreeMap::new(),
            payload_summary: format!("curl -H '{bearer}' -u {sk}"),
            recorded_at_ms: 1002,
        })
        .await
        .unwrap();

    storage.flush().await.unwrap();
    // Ledger hash chain must still verify cleanly after redaction!
    assert_eq!(storage.verify_ledger_chain(&sid).unwrap(), 1);

    // Inspect raw SQLite columns directly to prove zero plaintext secrets landed on disk.
    let conn = Connection::open(storage.db_path()).unwrap();
    let payload: String = conn
        .query_row(
            "SELECT payload_json FROM semantic_ledger WHERE session_id = ?1",
            [sid.as_str()],
            |r| r.get(0),
        )
        .unwrap();
    let fts_content: String = conn
        .query_row(
            "SELECT content FROM session_fts WHERE session_id = ?1",
            [sid.as_str()],
            |r| r.get(0),
        )
        .unwrap();
    let ckpt_state: String = conn
        .query_row(
            "SELECT state_json FROM checkpoints WHERE checkpoint_id = 'ckpt_secret'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let eff_summary: String = conn
        .query_row(
            "SELECT payload_summary FROM effect_journal WHERE idempotency_key = 'idem_redact_1'",
            [],
            |r| r.get(0),
        )
        .unwrap();

    for (surface, text) in [
        ("semantic_ledger", &payload),
        ("session_fts", &fts_content),
        ("checkpoints", &ckpt_state),
        ("effect_journal", &eff_summary),
    ] {
        for forbidden in [sk, "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9", gh, "topsecretpass", "my_raw_key", "raw_json_val"] {
            assert!(
                !text.contains(forbidden),
                "{surface} leaked secret '{forbidden}': {text}"
            );
        }
    }
}

#[tokio::test]
async fn w1_staged_diff_batches_use_compressed_cas_and_read_legacy_rows() {
    let dir = TempDir::new().unwrap();
    let storage = open_test_storage(&dir);
    let sid = SessionId::new();
    let batch_id = DiffBatchId::new();

    // 200 KiB repetitive JSON file (previously inflated to ~930 KiB JSON int array in SQLite!)
    let big_content = "{\"model\":\"auto/deepseek-v4.1-flash\",\"enabled\":true}\n"
        .repeat(4000)
        .into_bytes();
    let record = StagedDiffBatchRecord {
        summary: StagedDiffBatchSummary {
            batch_id: batch_id.clone(),
            session_id: sid.clone(),
            label: "edit config".into(),
            files: vec![StagedFileDiff {
                path: "models.json".into(),
                added_lines: 1,
                removed_lines: 1,
                unified_diff: "+new\n-old".into(),
                before_sha256: Some("aaa".into()),
                after_sha256: Some("bbb".into()),
            }],
            rollback_available: true,
            created_at_ms: 2000,
        },
        snapshots: vec![StagedFileSnapshot {
            path: "models.json".into(),
            before_bytes: Some(big_content.clone()),
            after_sha256: Some("bbb".into()),
        }],
        rolled_back: false,
    };

    storage.insert_staged_diff_batch(&record).await.unwrap();
    storage.flush().await.unwrap();

    // Raw SQLite column must store only compact CAS hash metadata (< 512 bytes), NOT 930 KiB!
    let conn = Connection::open(storage.db_path()).unwrap();
    let raw_snaps: String = conn
        .query_row(
            "SELECT snapshots_json FROM staged_diff_batches WHERE batch_id = ?1",
            [batch_id.as_str()],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        raw_snaps.len() < 512,
        "snapshots_json must use compact CAS blob hash, got {} bytes",
        raw_snaps.len()
    );
    assert!(raw_snaps.contains("before_blob_hash"));

    // Round-trip via get_staged_diff_batch reconstructs exact bytes!
    let loaded = storage.get_staged_diff_batch(&batch_id).unwrap().unwrap();
    assert_eq!(loaded.snapshots[0].before_bytes.as_deref(), Some(big_content.as_slice()));

    // Legacy inline `before_bytes` row must still decode cleanly for backward compatibility!
    let legacy_id = DiffBatchId::new();
    let legacy_snaps = serde_json::to_string(&vec![StagedFileSnapshot {
        path: "legacy.txt".into(),
        before_bytes: Some(b"hello legacy".to_vec()),
        after_sha256: None,
    }])
    .unwrap();
    conn.execute(
        "INSERT INTO staged_diff_batches (batch_id, session_id, label, files_json, snapshots_json, rolled_back, created_at_ms)
         VALUES (?1, ?2, 'legacy', '[]', ?3, 0, 100)",
        rusqlite::params![legacy_id.as_str(), sid.as_str(), legacy_snaps],
    )
    .unwrap();
    let legacy_loaded = storage.get_staged_diff_batch(&legacy_id).unwrap().unwrap();
    assert_eq!(
        legacy_loaded.snapshots[0].before_bytes.as_deref(),
        Some(b"hello legacy".as_slice())
    );
}

#[tokio::test]
async fn w1_checkpoints_bounded_window_shadow_rewind_delete_and_schema_downgrade_guard() {
    let dir = TempDir::new().unwrap();
    let storage = open_test_storage(&dir);
    let sid = SessionId::new();

    // Save 30 large checkpoints -> must compress into CAS and prune down to 16 rows.
    let large_state = format!(r#"{{"items":[{}]}}"#, r#"{"thought":"step reasoning"}"#.repeat(200));
    for step in 1..=30u64 {
        storage
            .save_checkpoint(&CheckpointRecord {
                checkpoint_id: format!("ckpt_{step:02}"),
                session_id: sid.clone(),
                superstep: step,
                parent_checkpoint_id: None,
                state_rev: step,
                state_json: large_state.clone(),
                created_at_ms: 1000 + step as i64,
            })
            .await
            .unwrap();
    }
    storage.flush().await.unwrap();

    let kept = storage.list_checkpoints(&sid).unwrap();
    assert_eq!(kept.len(), 16, "checkpoint retention must bound rows to 16");
    assert_eq!(kept.last().unwrap().superstep, 30);
    assert_eq!(kept.last().unwrap().state_json, large_state);

    // Shadow-rewind directory must be deleted when DeleteSession runs!
    let rewind_dir = dir.path().join("shadow-rewind").join(sid.as_str());
    std::fs::create_dir_all(&rewind_dir).unwrap();
    std::fs::write(rewind_dir.join("dummy.blob"), b"123").unwrap();
    assert!(rewind_dir.exists());

    storage
        .upsert_session(
            &SessionSummary {
                session_id: sid.clone(),
                project_id: ProjectId::new(),
                title: "Delete me".into(),
                worktree_path: None,
                branch: None,
                status: SessionStatus::Idle,
                state_rev: 1,
                last_ledger_seq: 0,
                last_stream_seq: 0,
                updated_at_ms: 1000,
            },
            &[],
            "",
        )
        .await
        .unwrap();
    assert!(storage.delete_session(&sid).await.unwrap());
    assert!(
        !rewind_dir.exists(),
        "DeleteSession must remove shadow-rewind/<session_id>"
    );

    // WAL checkpoint truncate must succeed and user_version must equal SCHEMA_VERSION.
    storage.checkpoint_wal_truncate().await.unwrap();
    let db_path = storage.db_path().to_path_buf();
    drop(storage);

    let conn = Connection::open(&db_path).unwrap();
    let ver: u32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ver, SCHEMA_VERSION);

    // Simulate a newer future DB version -> opening must refuse downgrade cleanly!
    conn.execute_batch("PRAGMA user_version = 999;").unwrap();
    drop(conn);
    let err = SqliteStorage::open(StorageConfig {
        root_dir: dir.path().to_path_buf(),
        group_commit_interval_ms: 2,
        max_batch_size: 32,
        enforce_apfs: false,
    })
    .unwrap_err();
    assert!(matches!(err, StorageError::SchemaDowngrade { found: 999, .. }));
}
