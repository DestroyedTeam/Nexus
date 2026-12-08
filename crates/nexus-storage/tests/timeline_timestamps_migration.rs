use nexus_protocol::{SemanticEvent, SemanticEventPayload};
use nexus_storage::{GENESIS_PREV_HASH, SqliteStorage, StorageConfig, compute_ledger_event_hash};
use nexus_types::{ProjectId, SessionId, SessionStatus, SessionSummary};
use rusqlite::{Connection, params};
use tempfile::TempDir;

#[test]
fn legacy_db_migrates_idempotently_preserves_blake3_chain_and_avoids_fabricating_timestamps() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("nexus.db");

    // 1. Construct a legacy SQLite DB matching pre-v0.2.5 schema WITHOUT created_at_ms columns.
    let sid = SessionId("ses_legacy_timeline_01".to_string());
    let legacy_updated_ms: i64 = 1_765_141_380_000;
    let payload1 = SemanticEventPayload::UserPromptCommitted {
        prompt: "Legacy prompt before upgrade".to_string(),
    };
    let payload1_json = serde_json::to_string(&payload1).unwrap();
    let hash1 = compute_ledger_event_hash(
        sid.as_str(),
        1,
        1,
        GENESIS_PREV_HASH,
        &payload1_json,
    );
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE nexus_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE sessions (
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
                 pinned_constraints_json TEXT NOT NULL,
                 rolling_summary TEXT NOT NULL
             );
             CREATE TABLE semantic_ledger (
                 session_id TEXT NOT NULL,
                 ledger_seq INTEGER NOT NULL,
                 state_rev INTEGER NOT NULL,
                 payload_json TEXT NOT NULL,
                 index_text TEXT NOT NULL,
                 prev_hash TEXT NOT NULL,
                 event_hash TEXT NOT NULL,
                 PRIMARY KEY (session_id, ledger_seq)
             );
             CREATE VIRTUAL TABLE session_fts USING fts5(
                 session_id UNINDEXED,
                 ledger_seq UNINDEXED,
                 content,
                 tokenize = 'unicode61'
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (
                session_id, project_id, title, worktree_path, branch, status,
                state_rev, last_ledger_seq, last_stream_seq, updated_at_ms,
                pinned_constraints_json, rolling_summary
             ) VALUES (?1, 'prj_default', 'Legacy Session', NULL, NULL, '\"idle\"', 1, 1, 0, ?2, '[]', '')",
            params![sid.as_str(), legacy_updated_ms],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO semantic_ledger (
                session_id, ledger_seq, state_rev, payload_json, index_text, prev_hash, event_hash
             ) VALUES (?1, 1, 1, ?2, 'Legacy prompt before upgrade', ?3, ?4)",
            params![sid.as_str(), payload1_json, GENESIS_PREV_HASH, hash1],
        )
        .unwrap();
    }

    // 2. Open with upgraded SqliteStorage (runs idempotent ALTER TABLE migration).
    let mut cfg = StorageConfig::new(dir.path());
    cfg.enforce_apfs = false;
    let storage = SqliteStorage::open(cfg).unwrap();

    // 3. Existing BLAKE3 hash chain MUST verify 100% intact.
    assert_eq!(storage.verify_ledger_chain(&sid).unwrap(), 1);

    // 4. V6 zero fabrication: legacy session created_at_ms and legacy event created_at_ms MUST stay 0.
    let (created_at_ms, updated_at_ms, timestamps) =
        storage.get_session_timeline_meta(&sid, 0).unwrap();
    assert_eq!(created_at_ms, 0, "legacy session created_at_ms must not be fabricated");
    assert_eq!(updated_at_ms, legacy_updated_ms);
    assert_eq!(timestamps, vec![(1, 0)], "legacy ledger row must keep created_at_ms = 0");

    // 5. Appending a new event writes a real epoch ms timestamp and advances sessions.updated_at_ms.
    let new_ev = SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 2,
        state_rev: 2,
        payload: SemanticEventPayload::AssistantSegment {
            superstep: 1,
            segment_id: "seg-1".to_string(),
            text: "Fresh reply after upgrade".to_string(),
            is_final: true,
        },
    };
    storage
        .append_semantic_event_blocking(&new_ev, Some("Fresh reply after upgrade"))
        .unwrap();

    assert_eq!(storage.verify_ledger_chain(&sid).unwrap(), 2);
    let (created_after, updated_after, timestamps_after) =
        storage.get_session_timeline_meta(&sid, 0).unwrap();
    assert_eq!(created_after, 0);
    assert!(updated_after >= legacy_updated_ms);
    assert_eq!(timestamps_after.len(), 2);
    assert_eq!(timestamps_after[0], (1, 0));
    assert_eq!(timestamps_after[1].0, 2);
    assert!(
        timestamps_after[1].1 > 1_700_000_000_000,
        "new event must record real epoch ms, got {}",
        timestamps_after[1].1
    );

    // 6. Newly created session records real sessions.created_at_ms > 0.
    let new_sid = SessionId("ses_fresh_timeline_02".to_string());
    let summary = SessionSummary {
        session_id: new_sid.clone(),
        project_id: ProjectId("prj_default".to_string()),
        title: "Fresh Session".to_string(),
        worktree_path: None,
        branch: None,
        status: SessionStatus::Idle,
        state_rev: 1,
        last_ledger_seq: 0,
        last_stream_seq: 0,
        updated_at_ms: 1_796_700_000_000,
    };
    storage
        .upsert_session_blocking(&summary, &[], "")
        .unwrap();
    let (fresh_created, fresh_updated, _) =
        storage.get_session_timeline_meta(&new_sid, 0).unwrap();
    assert!(fresh_created > 1_700_000_000_000);
    assert_eq!(fresh_updated, 1_796_700_000_000);
}
