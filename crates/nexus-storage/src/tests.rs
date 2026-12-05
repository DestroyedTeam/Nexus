//! Quality-gate unit & integration tests for `nexus-storage`.

use crate::{
    CasBlobStore, CheckpointRecord, DEFAULT_INLINE_LIMIT, EffectRecordStatus, ExternalizedText,
    FsStatInfo, MailboxEnvelope, ProjectRecord, SqliteStorage, StorageConfig, StorageError,
    inspect_filesystem, sanitize_fts5_query, validate_apfs_ssd, verify_local_apfs_ssd,
};
use nexus_protocol::{SemanticEvent, SemanticEventPayload};
use nexus_types::{
    CallerOrigin, ConfigRiskLevel, EffectCommit, EffectId, EffectIntent, MailboxMessageId,
    MemoryId, MemoryKind, MemoryRecord, MemoryScope, MemoryStatus, ProjectId, SessionId,
    SessionStatus, SessionSummary,
};
use rusqlite::{Connection, params};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};
use tempfile::TempDir;

#[test]
fn apfs_real_statfs_and_synthetic_rejections() {
    let tmp = TempDir::new().unwrap();
    // Non-existent nested child directory walks up to existing tempdir ancestor cleanly.
    let uncreated = tmp.path().join("deep/nested/nexus-db");
    let info = verify_local_apfs_ssd(&uncreated).expect("macOS tempdir must be local APFS");
    assert!(info.fstype.eq_ignore_ascii_case("apfs"));
    assert!(info.is_local);
    assert!(!info.mount_point.is_empty());

    let inspected = inspect_filesystem(tmp.path()).unwrap();
    assert_eq!(inspected.fstype, info.fstype);

    // Reject NFS / SMB / FUSE / exFAT mounts.
    for bad_fs in ["nfs", "smbfs", "macfuse", "fusefs", "exfat", "webdav"] {
        let fake = FsStatInfo {
            fstype: bad_fs.to_string(),
            mount_point: "/Volumes/nas".to_string(),
            is_local: false,
        };
        let err = validate_apfs_ssd(Path::new("/Volumes/nas/nexus"), &fake).unwrap_err();
        assert!(matches!(err, StorageError::UnsupportedFilesystem { .. }));
    }

    // Reject non-local APFS mount.
    let fake_remote_apfs = FsStatInfo {
        fstype: "apfs".to_string(),
        mount_point: "/Volumes/remote".to_string(),
        is_local: false,
    };
    assert!(matches!(
        validate_apfs_ssd(Path::new("/Volumes/remote/nexus"), &fake_remote_apfs),
        Err(StorageError::UnsupportedFilesystem { .. })
    ));

    // Reject iCloud synced paths (`Mobile Documents` and `CloudDocs`) even on local APFS!
    let local_apfs = FsStatInfo {
        fstype: "apfs".to_string(),
        mount_point: "/".to_string(),
        is_local: true,
    };
    let icloud_mobile_docs =
        Path::new("/Users/alice/Library/Mobile Documents/com~apple~CloudDocs/nexus");
    assert!(matches!(
        validate_apfs_ssd(icloud_mobile_docs, &local_apfs),
        Err(StorageError::UnsupportedFilesystem { .. })
    ));
    let icloud_direct = Path::new("/Users/alice/CloudDocs/nexus");
    assert!(matches!(
        validate_apfs_ssd(icloud_direct, &local_apfs),
        Err(StorageError::UnsupportedFilesystem { .. })
    ));
}

#[test]
fn blake3_cas_externalization_and_single_bit_tamper_detection() {
    let tmp = TempDir::new().unwrap();
    let cas = CasBlobStore::new(tmp.path()).unwrap();

    // <= 16 KiB stays inline
    let small = "inline short output".repeat(100);
    assert!(small.len() < DEFAULT_INLINE_LIMIT);
    let inline_ext = cas.externalize_text(&small, DEFAULT_INLINE_LIMIT).unwrap();
    assert!(matches!(inline_ext, ExternalizedText::Inline(_)));
    assert_eq!(cas.resolve_text(&inline_ext).unwrap(), small);

    // > 16 KiB externalizes to sharded `<root>/blobs/<hash[0..2]>/<hash>`
    let large = "cargo test output line 🦀
".repeat(1200);
    assert!(large.len() > DEFAULT_INLINE_LIMIT);
    let blob_ext = cas.externalize_text(&large, DEFAULT_INLINE_LIMIT).unwrap();

    // Serde roundtrip check on ExternalizedText
    let ext_json = serde_json::to_string(&blob_ext).unwrap();
    let blob_ext_back: ExternalizedText = serde_json::from_str(&ext_json).unwrap();
    assert_eq!(blob_ext, blob_ext_back);

    let hash = match &blob_ext {
        ExternalizedText::CasBlob {
            hash,
            byte_len,
            preview,
        } => {
            assert_eq!(hash.len(), 64);
            assert_eq!(*byte_len, large.len());
            assert!(preview.ends_with('…'));
            hash.clone()
        }
        ExternalizedText::Inline(_) => panic!("expected CasBlob for >16 KiB payload"),
    };

    let expected_path = tmp.path().join("blobs").join(&hash[0..2]).join(&hash);
    assert!(expected_path.is_file());
    assert_eq!(cas.resolve_text(&blob_ext).unwrap(), large);

    // Flip exactly 1 bit inside the stored CAS file on disk and assert CasTamperDetected!
    let mut raw = fs::read(&expected_path).unwrap();
    let mid = raw.len() / 2;
    raw[mid] ^= 0x01;
    fs::write(&expected_path, &raw).unwrap();

    let tamper_err = cas.get(&hash).unwrap_err();
    match tamper_err {
        StorageError::CasTamperDetected { expected, actual } => {
            assert_eq!(expected, hash);
            assert_ne!(actual, hash);
        }
        other => panic!("expected CasTamperDetected, got {other:?}"),
    }

    // Missing blob returns BlobNotFound
    let missing_hash = "a".repeat(64);
    assert!(matches!(
        cas.get(&missing_hash),
        Err(StorageError::BlobNotFound(_))
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn group_commit_coalesces_20_concurrent_events_and_effect_intent_flushes_immediately() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = StorageConfig::new(tmp.path());
    cfg.group_commit_interval_ms = 50;
    cfg.max_batch_size = 64;
    let storage = SqliteStorage::open(cfg).unwrap();

    let session_id = SessionId::new();
    let project_id = ProjectId::new();
    let summary = SessionSummary {
        session_id: session_id.clone(),
        project_id,
        title: "Concurrent Group Commit".to_string(),
        worktree_path: Some("/tmp/wt".to_string()),
        branch: Some("feat/nexus-backend".to_string()),
        status: SessionStatus::Running,
        state_rev: 0,
        last_ledger_seq: 0,
        last_stream_seq: 0,
        updated_at_ms: 1_700_000_000_000,
    };
    storage
        .upsert_session(&summary, &["zero GPL".to_string()], "initial summary")
        .await
        .unwrap();

    let commits_before = storage.batch_commit_count();
    let ops_before = storage.total_ops_committed();

    // Launch 20 concurrent append_semantic_event futures at once.
    let mut handles = Vec::with_capacity(20);
    for seq in 1..=20u64 {
        let st = storage.clone();
        let sid = session_id.clone();
        handles.push(tokio::spawn(async move {
            let ev = SemanticEvent {
                session_id: sid,
                ledger_seq: seq,
                state_rev: seq,
                payload: SemanticEventPayload::UserPromptCommitted {
                    prompt: format!("concurrent prompt step #{seq}"),
                },
            };
            st.append_semantic_event(&ev, None).await
        }));
    }

    for h in handles {
        let hash = h.await.unwrap().unwrap();
        assert_eq!(hash.len(), 64);
    }

    let commits_delta = storage.batch_commit_count() - commits_before;
    let ops_delta = storage.total_ops_committed() - ops_before;
    assert_eq!(ops_delta, 20);
    // All 20 concurrent writes coalesce cleanly into <= 2 group-commit batches (typically 1)!
    assert!(
        (1..=2).contains(&commits_delta),
        "expected 20 concurrent futures to coalesce into 1..=2 batches, got {commits_delta}"
    );

    // Verify all 20 events and their BLAKE3 hash chain are 100% valid even under concurrent arrival!
    let verified = storage.verify_ledger_chain(&session_id).unwrap();
    assert_eq!(verified, 20);
    let loaded = storage.load_events_after(&session_id, 15).unwrap();
    assert_eq!(loaded.len(), 5);
    assert_eq!(loaded[0].ledger_seq, 16);
    assert_eq!(loaded[4].ledger_seq, 20);

    // Now test CRITICAL EffectIntent invariant:
    // Queue a routine write onto a long group-commit window, then immediately call record_effect_intent
    // and assert it drains + commits synchronously in far less than the group-commit timer,
    // and is immediately visible to an independent external SQLite connection!
    let tmp_fast = TempDir::new().unwrap();
    let mut long_window_cfg = StorageConfig::new(tmp_fast.path());
    long_window_cfg.group_commit_interval_ms = 2_000; // 2s routine window to prove immediate drain!
    let fast_storage = SqliteStorage::open(long_window_cfg).unwrap();

    let queued_st = fast_storage.clone();
    let sid2 = session_id.clone();
    let routine_task = tokio::spawn(async move {
        let ev = SemanticEvent {
            session_id: sid2,
            ledger_seq: 1,
            state_rev: 1,
            payload: SemanticEventPayload::SessionCreated {
                title: "Drained Before Effect".to_string(),
            },
        };
        queued_st.append_semantic_event(&ev, None).await.unwrap()
    });

    // Give the routine write 5ms to park inside recv_timeout(2000ms).
    tokio::time::sleep(Duration::from_millis(5)).await;

    let mut pre_hashes = BTreeMap::new();
    pre_hashes.insert("src/lib.rs".to_string(), "deadbeef".repeat(8));
    let effect_id = EffectId::new();
    let intent = EffectIntent {
        effect_id: effect_id.clone(),
        session_id: session_id.clone(),
        superstep: 3,
        tool_name: "patch_file".to_string(),
        idempotency_key: "idem-step-3-patch-lib".to_string(),
        pre_file_hashes: pre_hashes,
        payload_summary: "Update src/lib.rs header".to_string(),
        recorded_at_ms: 1_700_000_001_000,
    };

    let t0 = Instant::now();
    let status = fast_storage
        .record_effect_intent(intent.clone())
        .await
        .unwrap();
    let elapsed = t0.elapsed();
    assert!(status.is_newly_recorded());
    assert!(
        elapsed < Duration::from_millis(500),
        "record_effect_intent must bypass the 2000ms timer and drain immediately, took {elapsed:?}"
    );
    // The routine write queued ahead of EffectIntent must also have drained and completed!
    let drained_hash = routine_task.await.unwrap();
    assert_eq!(drained_hash.len(), 64);

    // Independent raw rusqlite connection sees the committed EffectIntent immediately on disk.
    let ext_conn = Connection::open(fast_storage.db_path()).unwrap();
    let disk_count: i64 = ext_conn
        .query_row(
            "SELECT COUNT(*) FROM effect_journal WHERE idempotency_key = ?1",
            params!["idem-step-3-patch-lib"],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(disk_count, 1);

    // Duplicate idempotency_key via blocking flavor returns AlreadyExists without overwriting!
    let mut duplicate_intent = intent.clone();
    duplicate_intent.effect_id = EffectId::new();
    duplicate_intent.payload_summary = "attempted overwrite".to_string();
    let dup_status = fast_storage
        .record_effect_intent_blocking(duplicate_intent)
        .unwrap();
    match dup_status {
        EffectRecordStatus::AlreadyExists { existing } => {
            assert_eq!(existing.intent.effect_id, effect_id);
            assert_eq!(existing.intent.payload_summary, "Update src/lib.rs header");
            assert!(existing.commit.is_none());
        }
        EffectRecordStatus::Recorded => panic!("duplicate idempotency_key must not re-record"),
    }

    // In-flight list includes the uncommitted effect, then clears once committed.
    let inflight = fast_storage
        .list_inflight_effects(Some(&session_id))
        .unwrap();
    assert_eq!(inflight.len(), 1);

    let mut post_hashes = BTreeMap::new();
    post_hashes.insert("src/lib.rs".to_string(), "cafebabe".repeat(8));
    let commit = EffectCommit {
        effect_id: effect_id.clone(),
        succeeded: true,
        goal_verified: true,
        post_file_hashes: post_hashes,
        outcome_blob_hash: None,
        completed_at_ms: 1_700_000_002_000,
    };
    fast_storage.commit_effect_blocking(&commit).unwrap();

    assert!(
        fast_storage
            .list_inflight_effects(Some(&session_id))
            .unwrap()
            .is_empty()
    );
    let resolved = fast_storage
        .get_effect_by_key("idem-step-3-patch-lib")
        .unwrap()
        .unwrap();
    assert_eq!(resolved.commit, Some(commit));
    assert_eq!(fast_storage.get_effect(&effect_id).unwrap(), Some(resolved));
}

#[tokio::test]
async fn ledger_blake3_chain_detects_direct_sqlite_row_tampering() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = StorageConfig::new(tmp.path());
    cfg.group_commit_interval_ms = 5;
    let storage = SqliteStorage::open(cfg).unwrap();

    let session_id = SessionId::new();
    for (seq, text) in [
        (1u64, "Initialize clean-slate workspace"),
        (
            2u64,
            "Inspect crates/nexus-vault/src/lib.rs keychain bindings",
        ),
        (3u64, "Complete audit chain verification"),
    ] {
        let ev = SemanticEvent {
            session_id: session_id.clone(),
            ledger_seq: seq,
            state_rev: seq,
            payload: SemanticEventPayload::UserPromptCommitted {
                prompt: text.to_string(),
            },
        };
        storage.append_semantic_event(&ev, None).await.unwrap();
    }

    assert_eq!(storage.verify_ledger_chain(&session_id).unwrap(), 3);

    // Search session FTS with path punctuation (`crates/nexus-vault/src/lib.rs`)
    let fts_hits = storage
        .search_session_fts(&session_id, "crates/nexus-vault/src/lib.rs", 5)
        .unwrap();
    assert!(!fts_hits.is_empty());
    assert_eq!(fts_hits[0].0, 2);

    // Tamper directly with row #2 in SQLite behind the storage engine's back!
    let raw_conn = Connection::open(storage.db_path()).unwrap();
    raw_conn
        .execute(
            r#"UPDATE semantic_ledger
             SET payload_json = '{"event":"user_prompt_committed","prompt":"TAMPERED"}'
             WHERE session_id = ?1 AND ledger_seq = 2"#,
            params![session_id.as_str()],
        )
        .unwrap();

    let err = storage.verify_ledger_chain(&session_id).unwrap_err();
    match err {
        StorageError::LedgerChainTampered {
            session_id: tampered_sid,
            ledger_seq,
        } => {
            assert_eq!(tampered_sid, session_id.0);
            assert_eq!(ledger_seq, 2);
        }
        other => panic!("expected LedgerChainTampered at seq 2, got {other:?}"),
    }
}

#[tokio::test]
async fn memories_fts5_bm25_handles_paths_punctuation_and_updates_atomically() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = StorageConfig::new(tmp.path());
    cfg.group_commit_interval_ms = 5;
    let storage = SqliteStorage::open(cfg).unwrap();

    let project_id = ProjectId::new();
    let mem_vault = MemoryRecord {
        memory_id: MemoryId::new(),
        scope: MemoryScope::Project,
        project_id: Some(project_id.clone()),
        kind: MemoryKind::Architecture,
        title: "macOS Keychain & Secret Enclave".to_string(),
        summary_card: "Secrets live exclusively in crates/nexus-vault/src/lib.rs via Security.framework".to_string(),
        full_body: "Never write raw API keys to disk; bind secret handles in crates/nexus-vault/src/lib.rs.".to_string(),
        path_globs: vec!["crates/nexus-vault/**".to_string()],
        evidence_anchor: "crates/nexus-vault/src/lib.rs#L1-L40".to_string(),
        supersedes_id: None,
        confidence: 0.96,
        status: MemoryStatus::Active,
        created_at_ms: 1_700_000_000_100,
        last_verified_ms: 1_700_000_000_200,
        hit_count: 0,
    };

    let mem_ui = MemoryRecord {
        memory_id: MemoryId::new(),
        scope: MemoryScope::Global,
        project_id: None,
        kind: MemoryKind::Preference,
        title: "SwiftUI Native Sheets".to_string(),
        summary_card: "Prefer spring transitions for macOS sheets".to_string(),
        full_body: "Keep animations interruptible and respect reduced motion.".to_string(),
        path_globs: vec!["apps/desktop/**".to_string()],
        evidence_anchor: "apps/desktop/Sources/App.swift".to_string(),
        supersedes_id: None,
        confidence: 0.88,
        status: MemoryStatus::Active,
        created_at_ms: 1_700_000_000_150,
        last_verified_ms: 1_700_000_000_250,
        hit_count: 0,
    };

    storage.upsert_memory(&mem_vault).await.unwrap();
    storage.upsert_memory(&mem_ui).await.unwrap();

    // Punctuation-heavy query with slashes, hyphens, dots, colons, quotes, operators
    let hits = storage
        .search_memories_bm25(
            Some(MemoryScope::Project),
            Some(&project_id),
            r#"crates/nexus-vault/src/lib.rs:10-20 "AND" (NOT?)"#,
            10,
        )
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].0.memory_id, mem_vault.memory_id);
    assert!(hits[0].1 > 0.0);

    // Pure punctuation query returns empty Vec cleanly rather than SQLite FTS5 error.
    assert!(sanitize_fts5_query("...///---***").is_none());
    assert!(
        storage
            .search_memories_bm25(None, None, "...///---***", 10)
            .unwrap()
            .is_empty()
    );

    // Update memory title/body & verify FTS index updates in lockstep without stale ghost tokens.
    let mut updated_vault = mem_vault.clone();
    updated_vault.title = "Hardware Secure Enclave".to_string();
    updated_vault.summary_card = "Zero-plaintext credential broker".to_string();
    updated_vault.full_body = "Replaced legacy token cache with XPC broker.".to_string();
    updated_vault.path_globs = vec!["crates/nexus-enclave/**".to_string()];
    updated_vault.evidence_anchor = "crates/nexus-enclave/src/lib.rs".to_string();
    storage.upsert_memory(&updated_vault).await.unwrap();

    let stale_hits = storage
        .search_memories_bm25(None, None, "Security.framework", 10)
        .unwrap();
    assert!(stale_hits.is_empty(), "old FTS5 tokens must be purged on upsert");

    let fresh_hits = storage
        .search_memories_bm25(None, None, "crates/nexus-enclave/src/lib.rs", 10)
        .unwrap();
    assert_eq!(fresh_hits.len(), 1);
    assert_eq!(fresh_hits[0].0.title, "Hardware Secure Enclave");

    // Status update & hit counter
    storage
        .record_memory_hit(&updated_vault.memory_id)
        .await
        .unwrap();
    storage
        .update_memory_status(&updated_vault.memory_id, MemoryStatus::Stale, 1_700_000_999_000)
        .await
        .unwrap();

    let fetched = storage
        .get_memory(&updated_vault.memory_id)
        .unwrap()
        .unwrap();
    assert_eq!(fetched.hit_count, 1);
    assert_eq!(fetched.status, MemoryStatus::Stale);
    assert_eq!(fetched.last_verified_ms, 1_700_000_999_000);

    let stale_list = storage
        .list_memories(
            Some(MemoryScope::Project),
            Some(&project_id),
            Some(MemoryStatus::Stale),
        )
        .unwrap();
    assert_eq!(stale_list.len(), 1);
}

#[tokio::test]
async fn checkpoints_mailbox_projects_sessions_and_audit_roundtrip() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = StorageConfig::new(tmp.path());
    cfg.group_commit_interval_ms = 5;
    let storage = SqliteStorage::open(cfg).unwrap();

    // 1. Projects
    let project_id = ProjectId::new();
    let mut scripts = BTreeMap::new();
    scripts.insert("test".to_string(), "cargo test --workspace".to_string());
    let project = ProjectRecord {
        project_id: project_id.clone(),
        root_path: "/Users/dev/nexus".to_string(),
        name: "nexus".to_string(),
        toolchain_fingerprint: serde_json::json!({ "rust": "1.95.0", "edition": "2024" }),
        scripts,
        allowed_paths: vec!["crates/".to_string(), "apps/".to_string()],
        passport_summary: "Native macOS + Rust AI Harness".to_string(),
        updated_at_ms: 1_700_000_100_000,
    };
    storage.upsert_project(&project).await.unwrap();
    assert_eq!(storage.get_project(&project_id).unwrap(), Some(project.clone()));
    assert_eq!(
        storage.get_project_by_root("/Users/dev/nexus").unwrap(),
        Some(project.clone())
    );
    assert_eq!(storage.list_projects().unwrap().len(), 1);

    // 2. Sessions
    let s1 = SessionId::new();
    let s2 = SessionId::new();
    let sum1 = SessionSummary {
        session_id: s1.clone(),
        project_id: project_id.clone(),
        title: "Coordinator Session".to_string(),
        worktree_path: None,
        branch: Some("main".to_string()),
        status: SessionStatus::Running,
        state_rev: 4,
        last_ledger_seq: 10,
        last_stream_seq: 42,
        updated_at_ms: 1_700_000_200_000,
    };
    storage
        .upsert_session(
            &sum1,
            &["MIT OR Apache-2.0 only".to_string()],
            "Coordinating T1 storage build",
        )
        .await
        .unwrap();
    let got_session = storage.get_session(&s1).unwrap().unwrap();
    assert_eq!(got_session.summary, sum1);
    assert_eq!(got_session.pinned_constraints, vec!["MIT OR Apache-2.0 only"]);
    assert_eq!(got_session.rolling_summary, "Coordinating T1 storage build");
    assert_eq!(storage.list_sessions().unwrap().len(), 1);

    // 3. Checkpoints
    let cp1 = CheckpointRecord {
        checkpoint_id: "ckpt_01".to_string(),
        session_id: s1.clone(),
        superstep: 1,
        parent_checkpoint_id: None,
        state_rev: 2,
        state_json: r#"{"node":"plan"}"#.to_string(),
        created_at_ms: 1_700_000_201_000,
    };
    let cp2 = CheckpointRecord {
        checkpoint_id: "ckpt_02".to_string(),
        session_id: s1.clone(),
        superstep: 2,
        parent_checkpoint_id: Some("ckpt_01".to_string()),
        state_rev: 4,
        state_json: r#"{"node":"execute"}"#.to_string(),
        created_at_ms: 1_700_000_202_000,
    };
    storage.save_checkpoint(&cp1).await.unwrap();
    storage.save_checkpoint(&cp2).await.unwrap();
    assert_eq!(storage.get_checkpoint("ckpt_01").unwrap(), Some(cp1.clone()));
    assert_eq!(storage.latest_checkpoint(&s1).unwrap(), Some(cp2.clone()));
    assert_eq!(storage.list_checkpoints(&s1).unwrap(), vec![cp1, cp2]);

    // 4. SessionMailbox
    let msg_id = MailboxMessageId::new();
    let env = MailboxEnvelope {
        message_id: msg_id.clone(),
        from_session_id: s1.clone(),
        to_session_id: s2.clone(),
        kind: "subagent_handoff".to_string(),
        subject: "Storage ready".to_string(),
        payload_json: r#"{"ok":true}"#.to_string(),
        delivered: false,
        created_at_ms: 1_700_000_300_000,
        acked_at_ms: None,
    };
    storage.send_mailbox_message(&env).await.unwrap();
    let pending = storage.list_pending_mailbox(&s2).unwrap();
    assert_eq!(pending, vec![env]);
    storage
        .ack_mailbox_message(&msg_id, 1_700_000_305_000)
        .await
        .unwrap();
    assert!(storage.list_pending_mailbox(&s2).unwrap().is_empty());

    // 5. Audit Chain Storage
    let seq1 = storage
        .append_audit_row(
            1_700_000_400_000,
            CallerOrigin::VerifiedHumanSurface,
            12345,
            "config.patch",
            ConfigRiskLevel::L0Safe,
            "approved_auto",
            r#"{"field":"theme"}"#,
            "00".repeat(32),
            "11".repeat(32),
        )
        .await
        .unwrap();
    let seq2 = storage
        .append_audit_row(
            1_700_000_401_000,
            CallerOrigin::AgentSubprocess,
            12399,
            "vault.read_raw",
            ConfigRiskLevel::L2Forbidden,
            "denied_hard",
            r#"{"reason":"L2 boundary"}"#,
            "11".repeat(32),
            "22".repeat(32),
        )
        .await
        .unwrap();
    assert_eq!(seq1, 1);
    assert_eq!(seq2, 2);

    let audit_rows = storage.list_audit_rows().unwrap();
    assert_eq!(audit_rows.len(), 2);
    assert_eq!(audit_rows[0].caller_origin, CallerOrigin::VerifiedHumanSurface);
    assert_eq!(audit_rows[1].risk_level, ConfigRiskLevel::L2Forbidden);
}


#[tokio::test]
async fn persistence_across_reopen_and_genesis_deletion_tamper_detection() {
    let tmp = TempDir::new().unwrap();
    let session_id = SessionId::new();
    let mem_id = MemoryId::new();

    {
        let mut cfg = StorageConfig::new(tmp.path());
        cfg.group_commit_interval_ms = 5;
        let storage = SqliteStorage::open(cfg).unwrap();

        for seq in 1..=3u64 {
            let ev = SemanticEvent {
                session_id: session_id.clone(),
                ledger_seq: seq,
                state_rev: seq,
                payload: SemanticEventPayload::TurnCompleted {
                    summary: format!("completed turn {seq}"),
                    usage: None,
                },
            };
            storage.append_semantic_event(&ev, None).await.unwrap();
        }

        let mem = MemoryRecord {
            memory_id: mem_id.clone(),
            scope: MemoryScope::Global,
            project_id: None,
            kind: MemoryKind::CoreRule,
            title: "Durable Across Restarts".to_string(),
            summary_card: "Verify WAL shutdown & reopen".to_string(),
            full_body: "All committed WAL frames survive clean StorageInner Drop.".to_string(),
            path_globs: vec!["crates/nexus-storage/**".to_string()],
            evidence_anchor: "crates/nexus-storage/src/storage.rs".to_string(),
            supersedes_id: None,
            confidence: 1.0,
            status: MemoryStatus::Active,
            created_at_ms: 1_700_000_000_000,
            last_verified_ms: 1_700_000_000_000,
            hit_count: 2,
        };
        storage.upsert_memory(&mem).await.unwrap();
    }

    // Reopen on the same root directory and verify full durability + FTS5 + ledger chain.
    let reopened = SqliteStorage::open_in_dir(tmp.path()).unwrap();
    assert_eq!(reopened.verify_ledger_chain(&session_id).unwrap(), 3);
    assert!(reopened.get_memory(&mem_id).unwrap().is_some());
    let bm25_hits = reopened
        .search_memories_bm25(None, None, "crates/nexus-storage/src/storage.rs", 5)
        .unwrap();
    assert_eq!(bm25_hits.len(), 1);

    // Delete genesis row #1 directly in SQLite and verify row #2's broken prev_hash is caught!
    let raw_conn = Connection::open(reopened.db_path()).unwrap();
    raw_conn
        .execute(
            "DELETE FROM semantic_ledger WHERE session_id = ?1 AND ledger_seq = 1",
            params![session_id.as_str()],
        )
        .unwrap();
    assert!(matches!(
        reopened.verify_ledger_chain(&session_id),
        Err(StorageError::LedgerChainTampered { ledger_seq: 2, .. })
    ));
}
