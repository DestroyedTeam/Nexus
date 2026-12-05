//! V2 workspace organization persistence tests: Projects (`git_branch`), Sections, Session
//! meta, Permission rules, Artifacts, and staged 2PC diff batches.

use crate::{
    ProjectRecord as LegacyProjectRecord, SqliteStorage, StagedDiffBatchRecord, StagedFileSnapshot,
    StorageConfig,
};
use nexus_types::{
    ArtifactId, ArtifactKind, ArtifactRecord, DiffBatchId, PermissionDecision, PermissionMode,
    PermissionRuleId, ProjectId, ProjectRecord, SectionId, SectionRecord, SessionId,
    SessionOrganizationMeta, StagedDiffBatchSummary, StagedFileDiff, SubAgentRunId,
    ToolPermissionRule,
};
use rusqlite::{Connection, params};
use std::collections::BTreeMap;
use std::path::Path;
use tempfile::TempDir;

fn open(dir: &Path) -> SqliteStorage {
    let mut cfg = StorageConfig::new(dir);
    cfg.group_commit_interval_ms = 5;
    cfg.enforce_apfs = false;
    SqliteStorage::open(cfg).unwrap()
}

fn project(name: &str, root: &str, branch: Option<&str>, ts: i64) -> ProjectRecord {
    ProjectRecord {
        project_id: ProjectId::new(),
        name: name.to_string(),
        root_path: root.to_string(),
        git_branch: branch.map(str::to_string),
        updated_at_ms: ts,
    }
}

#[tokio::test]
async fn workspace_projects_crud_and_persistence() {
    let tmp = TempDir::new().unwrap();
    let a = project("alpha", "/work/alpha", Some("main"), 100);
    let b = project("beta", "/work/beta", None, 200);
    {
        let storage = open(tmp.path());
        storage.upsert_workspace_project(&a).await.unwrap();
        storage.upsert_workspace_project_blocking(&b).unwrap();

        assert_eq!(
            storage.list_workspace_projects().unwrap(),
            vec![b.clone(), a.clone()]
        );
        assert_eq!(
            storage.get_workspace_project(&a.project_id).unwrap(),
            Some(a.clone())
        );
        assert_eq!(
            storage.get_workspace_project_by_root("/work/beta").unwrap(),
            Some(b.clone())
        );
        assert_eq!(
            storage.get_workspace_project_by_root("/nope").unwrap(),
            None
        );

        let mut a2 = a.clone();
        a2.name = "alpha-renamed".into();
        a2.git_branch = Some("feat/x".into());
        a2.updated_at_ms = 300;
        storage.upsert_workspace_project(&a2).await.unwrap();
        assert_eq!(
            storage.get_workspace_project(&a.project_id).unwrap(),
            Some(a2)
        );

        assert!(
            storage
                .delete_workspace_project(&b.project_id)
                .await
                .unwrap()
        );
        assert!(
            !storage
                .delete_workspace_project(&b.project_id)
                .await
                .unwrap()
        );
        assert_eq!(storage.get_workspace_project(&b.project_id).unwrap(), None);
    }

    let reopened = open(tmp.path());
    let all = reopened.list_workspace_projects().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].name, "alpha-renamed");
    assert_eq!(all[0].git_branch.as_deref(), Some("feat/x"));
}

#[tokio::test]
async fn legacy_project_api_coexists_with_workspace_upsert() {
    let tmp = TempDir::new().unwrap();
    let storage = open(tmp.path());

    let legacy = LegacyProjectRecord {
        project_id: ProjectId::new(),
        root_path: "/work/legacy".into(),
        name: "legacy".into(),
        toolchain_fingerprint: serde_json::json!({"rust": "1.90"}),
        scripts: BTreeMap::from([("test".to_string(), "cargo test".to_string())]),
        allowed_paths: vec!["/work/legacy".into()],
        passport_summary: "passport".into(),
        updated_at_ms: 10,
    };
    storage.upsert_project(&legacy).await.unwrap();

    // V2 view of the legacy row: no git branch yet.
    let v2 = storage
        .get_workspace_project(&legacy.project_id)
        .unwrap()
        .unwrap();
    assert_eq!(v2.git_branch, None);
    assert_eq!(v2.name, "legacy");

    // V2 upsert on the same row must preserve the legacy columns.
    let update = ProjectRecord {
        project_id: legacy.project_id.clone(),
        name: "renamed".into(),
        root_path: "/work/legacy".into(),
        git_branch: Some("main".into()),
        updated_at_ms: 20,
    };
    storage.upsert_workspace_project(&update).await.unwrap();
    let got = storage.get_project(&legacy.project_id).unwrap().unwrap();
    assert_eq!(got.name, "renamed");
    assert_eq!(got.updated_at_ms, 20);
    assert_eq!(got.toolchain_fingerprint, legacy.toolchain_fingerprint);
    assert_eq!(got.scripts, legacy.scripts);
    assert_eq!(got.allowed_paths, legacy.allowed_paths);
    assert_eq!(got.passport_summary, legacy.passport_summary);

    // Legacy upsert afterwards preserves git_branch (column not touched by legacy API).
    let mut legacy2 = legacy.clone();
    legacy2.passport_summary = "passport v2".into();
    legacy2.updated_at_ms = 30;
    storage.upsert_project(&legacy2).await.unwrap();
    let v2_after = storage
        .get_workspace_project(&legacy.project_id)
        .unwrap()
        .unwrap();
    assert_eq!(v2_after.git_branch.as_deref(), Some("main"));

    // Fresh V2-only project is readable through the legacy API with neutral defaults.
    let fresh = project("fresh", "/work/fresh", None, 40);
    storage.upsert_workspace_project(&fresh).await.unwrap();
    let legacy_view = storage.get_project(&fresh.project_id).unwrap().unwrap();
    assert_eq!(legacy_view.toolchain_fingerprint, serde_json::json!({}));
    assert!(legacy_view.scripts.is_empty());
    assert!(legacy_view.allowed_paths.is_empty());
    assert_eq!(legacy_view.passport_summary, "");
    assert_eq!(storage.list_projects().unwrap().len(), 2);
}

#[tokio::test]
async fn git_branch_column_migrates_on_legacy_db() {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("nexus.db");
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE projects (
                 project_id TEXT PRIMARY KEY,
                 root_path TEXT NOT NULL,
                 name TEXT NOT NULL,
                 toolchain_fingerprint_json TEXT NOT NULL,
                 scripts_json TEXT NOT NULL,
                 allowed_paths_json TEXT NOT NULL,
                 passport_summary TEXT NOT NULL,
                 updated_at_ms INTEGER NOT NULL
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO projects VALUES (?1, '/old', 'old', '{}', '{}', '[]', 'p', 5)",
            params!["prj_old"],
        )
        .unwrap();
        assert!(!crate::schema::table_has_column(&conn, "projects", "git_branch").unwrap());
    }

    let storage = open(tmp.path());
    let old = storage
        .get_workspace_project(&ProjectId("prj_old".into()))
        .unwrap()
        .unwrap();
    assert_eq!(old.git_branch, None);
    assert_eq!(old.root_path, "/old");

    let mut updated = old.clone();
    updated.git_branch = Some("develop".into());
    updated.updated_at_ms = 6;
    storage.upsert_workspace_project(&updated).await.unwrap();
    assert_eq!(
        storage.get_workspace_project(&old.project_id).unwrap(),
        Some(updated)
    );
    assert_eq!(
        storage
            .get_project(&old.project_id)
            .unwrap()
            .unwrap()
            .passport_summary,
        "p"
    );
    drop(storage);

    // Re-running schema init on an already migrated DB is idempotent.
    let again = open(tmp.path());
    assert_eq!(again.list_workspace_projects().unwrap().len(), 1);
}

#[tokio::test]
async fn sections_crud_ordering_and_persistence() {
    let tmp = TempDir::new().unwrap();
    let p1 = ProjectId::new();
    let p2 = ProjectId::new();
    let mk = |pid: &ProjectId, name: &str, order: i32, collapsed: bool| SectionRecord {
        section_id: SectionId::new(),
        project_id: pid.clone(),
        name: name.to_string(),
        sort_order: order,
        collapsed,
        updated_at_ms: 1,
    };
    let s_b = mk(&p1, "bravo", 1, false);
    let s_a = mk(&p1, "alpha", 1, true);
    let s_first = mk(&p1, "zulu", -3, false);
    let s_other = mk(&p2, "other", 0, false);
    {
        let storage = open(tmp.path());
        storage.upsert_section(&s_b).await.unwrap();
        storage.upsert_section_blocking(&s_a).unwrap();
        storage.upsert_section(&s_first).await.unwrap();
        storage.upsert_section(&s_other).await.unwrap();

        assert_eq!(
            storage.list_sections(Some(&p1)).unwrap(),
            vec![s_first.clone(), s_a.clone(), s_b.clone()]
        );
        assert_eq!(storage.list_sections(None).unwrap().len(), 4);
        assert_eq!(
            storage.get_section(&s_a.section_id).unwrap(),
            Some(s_a.clone())
        );

        let mut s_a2 = s_a.clone();
        s_a2.collapsed = false;
        s_a2.name = "alpha2".into();
        storage.upsert_section(&s_a2).await.unwrap();
        assert_eq!(storage.get_section(&s_a.section_id).unwrap(), Some(s_a2));

        assert!(storage.delete_section(&s_b.section_id).await.unwrap());
        assert!(!storage.delete_section(&s_b.section_id).await.unwrap());
    }
    let reopened = open(tmp.path());
    assert_eq!(reopened.list_sections(Some(&p1)).unwrap().len(), 2);
    assert_eq!(
        reopened.get_section(&s_other.section_id).unwrap(),
        Some(s_other)
    );
}

#[tokio::test]
async fn session_meta_crud_and_persistence() {
    let tmp = TempDir::new().unwrap();
    let meta = SessionOrganizationMeta {
        session_id: SessionId::new(),
        section_id: Some(SectionId::new()),
        parent_session_id: Some(SessionId::new()),
        forked_from_ledger_seq: Some(42),
        permission_mode: PermissionMode::AutoEdit,
        pinned: true,
        archived: false,
        active_subagents: vec![SubAgentRunId::new()],
    };
    let bare = SessionOrganizationMeta {
        session_id: SessionId::new(),
        section_id: None,
        parent_session_id: None,
        forked_from_ledger_seq: None,
        permission_mode: PermissionMode::default(),
        pinned: false,
        archived: true,
        active_subagents: Vec::new(),
    };
    let expected = SessionOrganizationMeta {
        active_subagents: Vec::new(),
        ..meta.clone()
    };
    {
        let storage = open(tmp.path());
        storage.upsert_session_meta(&meta, 10).await.unwrap();
        storage.upsert_session_meta_blocking(&bare, 20).unwrap();

        assert_eq!(
            storage.get_session_meta(&meta.session_id).unwrap(),
            Some(expected.clone())
        );
        assert_eq!(
            storage.get_session_meta(&bare.session_id).unwrap(),
            Some(bare.clone())
        );
        assert_eq!(storage.list_session_meta().unwrap().len(), 2);

        let mut changed = expected.clone();
        changed.permission_mode = PermissionMode::FullAccess;
        changed.pinned = false;
        changed.section_id = None;
        storage.upsert_session_meta(&changed, 30).await.unwrap();
        assert_eq!(
            storage.get_session_meta(&meta.session_id).unwrap(),
            Some(changed)
        );

        assert!(storage.delete_session_meta(&bare.session_id).await.unwrap());
        assert!(!storage.delete_session_meta(&bare.session_id).await.unwrap());
    }
    let reopened = open(tmp.path());
    let all = reopened.list_session_meta().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].permission_mode, PermissionMode::FullAccess);
    assert_eq!(all[0].forked_from_ledger_seq, Some(42));

    // Enum stored as serde snake_case text.
    let conn = Connection::open(tmp.path().join("nexus.db")).unwrap();
    let raw: String = conn
        .query_row("SELECT permission_mode FROM session_meta", [], |r| r.get(0))
        .unwrap();
    assert_eq!(raw, "full_access");
}

#[tokio::test]
async fn permission_rules_crud_and_persistence() {
    let tmp = TempDir::new().unwrap();
    let r1 = ToolPermissionRule {
        rule_id: PermissionRuleId::new(),
        tool_pattern: "pty_exec".into(),
        argument_pattern: Some("cargo test*".into()),
        decision: PermissionDecision::Allow,
        scope: "global".into(),
        note: "tests are fine".into(),
        created_at_ms: 2,
    };
    let r0 = ToolPermissionRule {
        rule_id: PermissionRuleId::new(),
        tool_pattern: "rm*".into(),
        argument_pattern: None,
        decision: PermissionDecision::Deny,
        scope: "prj_x".into(),
        note: String::new(),
        created_at_ms: 1,
    };
    {
        let storage = open(tmp.path());
        storage.upsert_permission_rule(&r1).await.unwrap();
        storage.upsert_permission_rule_blocking(&r0).unwrap();
        assert_eq!(
            storage.list_permission_rules().unwrap(),
            vec![r0.clone(), r1.clone()]
        );
        assert_eq!(
            storage.get_permission_rule(&r1.rule_id).unwrap(),
            Some(r1.clone())
        );

        let mut r1b = r1.clone();
        r1b.decision = PermissionDecision::Ask;
        storage.upsert_permission_rule(&r1b).await.unwrap();
        assert_eq!(storage.get_permission_rule(&r1.rule_id).unwrap(), Some(r1b));

        assert!(storage.delete_permission_rule(&r0.rule_id).await.unwrap());
        assert!(!storage.delete_permission_rule(&r0.rule_id).await.unwrap());
    }
    let reopened = open(tmp.path());
    let rules = reopened.list_permission_rules().unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].decision, PermissionDecision::Ask);
}

#[tokio::test]
async fn artifacts_crud_and_persistence() {
    let tmp = TempDir::new().unwrap();
    let s1 = SessionId::new();
    let s2 = SessionId::new();
    let mk = |sid: &SessionId, kind: ArtifactKind, ts: i64| ArtifactRecord {
        artifact_id: ArtifactId::new(),
        session_id: sid.clone(),
        title: format!("art-{ts}"),
        kind,
        language: (kind == ArtifactKind::Code).then(|| "rust".to_string()),
        content: format!("content {ts} ✓"),
        created_at_ms: ts,
        updated_at_ms: ts,
    };
    let a2 = mk(&s1, ArtifactKind::Code, 2);
    let a1 = mk(&s1, ArtifactKind::Mermaid, 1);
    let b1 = mk(&s2, ArtifactKind::Html, 3);
    {
        let storage = open(tmp.path());
        storage.upsert_artifact(&a2).await.unwrap();
        storage.upsert_artifact_blocking(&a1).unwrap();
        storage.upsert_artifact(&b1).await.unwrap();

        assert_eq!(
            storage.list_artifacts(Some(&s1)).unwrap(),
            vec![a1.clone(), a2.clone()]
        );
        assert_eq!(storage.list_artifacts(None).unwrap().len(), 3);
        assert_eq!(
            storage.get_artifact(&b1.artifact_id).unwrap(),
            Some(b1.clone())
        );

        let mut a2b = a2.clone();
        a2b.content = "updated".into();
        a2b.updated_at_ms = 99;
        storage.upsert_artifact(&a2b).await.unwrap();
        assert_eq!(storage.get_artifact(&a2.artifact_id).unwrap(), Some(a2b));

        assert!(storage.delete_artifact(&a1.artifact_id).await.unwrap());
        assert!(!storage.delete_artifact(&a1.artifact_id).await.unwrap());
    }
    let reopened = open(tmp.path());
    let s1_arts = reopened.list_artifacts(Some(&s1)).unwrap();
    assert_eq!(s1_arts.len(), 1);
    assert_eq!(s1_arts[0].content, "updated");
    assert_eq!(s1_arts[0].language.as_deref(), Some("rust"));
    assert_eq!(reopened.get_artifact(&b1.artifact_id).unwrap(), Some(b1));
}

#[tokio::test]
async fn staged_diff_batches_snapshots_and_rollback_marking() {
    let tmp = TempDir::new().unwrap();
    let session = SessionId::new();
    let non_utf8: Vec<u8> = vec![0xff, 0xfe, 0x00, 0x80, b'\n', 0xc3, 0x28];
    let mk = |label: &str, ts: i64, snapshots: Vec<StagedFileSnapshot>| StagedDiffBatchRecord {
        summary: StagedDiffBatchSummary {
            batch_id: DiffBatchId::new(),
            session_id: session.clone(),
            label: label.to_string(),
            files: snapshots
                .iter()
                .map(|s| StagedFileDiff {
                    path: s.path.clone(),
                    before_sha256: s.before_bytes.as_ref().map(|_| "aa".repeat(32)),
                    after_sha256: s.after_sha256.clone(),
                    unified_diff: format!("--- a/{0}\n+++ b/{0}\n", s.path),
                    added_lines: 1,
                    removed_lines: 0,
                })
                .collect(),
            rollback_available: true,
            created_at_ms: ts,
        },
        snapshots,
        rolled_back: false,
    };
    let b1 = mk(
        "first",
        10,
        vec![
            StagedFileSnapshot {
                path: "bin/data.bin".into(),
                before_bytes: Some(non_utf8.clone()),
                after_sha256: Some("bb".repeat(32)),
            },
            StagedFileSnapshot {
                path: "src/new.rs".into(),
                before_bytes: None,
                after_sha256: Some("cc".repeat(32)),
            },
            StagedFileSnapshot {
                path: "src/gone.rs".into(),
                before_bytes: Some(Vec::new()),
                after_sha256: None,
            },
        ],
    );
    let b2 = mk(
        "second",
        20,
        vec![StagedFileSnapshot {
            path: "README.md".into(),
            before_bytes: Some(b"hello\r\n".to_vec()),
            after_sha256: Some("dd".repeat(32)),
        }],
    );
    let other_session_batch = StagedDiffBatchRecord {
        summary: StagedDiffBatchSummary {
            session_id: SessionId::new(),
            batch_id: DiffBatchId::new(),
            ..b2.summary.clone()
        },
        ..b2.clone()
    };
    {
        let storage = open(tmp.path());
        storage.insert_staged_diff_batch(&b2).await.unwrap();
        storage.insert_staged_diff_batch_blocking(&b1).unwrap();
        storage
            .insert_staged_diff_batch(&other_session_batch)
            .await
            .unwrap();
        // Duplicate insert is rejected (INSERT, not upsert).
        assert!(storage.insert_staged_diff_batch(&b1).await.is_err());

        assert_eq!(
            storage.get_staged_diff_batch(&b1.summary.batch_id).unwrap(),
            Some(b1.clone())
        );
        let listed = storage.list_staged_diff_batches(&session).unwrap();
        assert_eq!(listed, vec![b1.summary.clone(), b2.summary.clone()]);

        assert!(
            storage
                .mark_staged_diff_batch_rolled_back(&b1.summary.batch_id)
                .await
                .unwrap()
        );
        assert!(
            !storage
                .mark_staged_diff_batch_rolled_back(&b1.summary.batch_id)
                .await
                .unwrap()
        );
        assert!(
            !storage
                .mark_staged_diff_batch_rolled_back(&DiffBatchId::new())
                .await
                .unwrap()
        );
        assert_eq!(
            storage.get_staged_diff_batch(&DiffBatchId::new()).unwrap(),
            None
        );
    }

    let reopened = open(tmp.path());
    let got = reopened
        .get_staged_diff_batch(&b1.summary.batch_id)
        .unwrap()
        .unwrap();
    assert!(got.rolled_back);
    assert!(!got.summary.rollback_available);
    assert_eq!(got.snapshots, b1.snapshots);
    assert_eq!(
        got.snapshots[0].before_bytes.as_deref(),
        Some(non_utf8.as_slice())
    );
    assert_eq!(got.snapshots[1].before_bytes, None);
    assert_eq!(got.snapshots[2].before_bytes, Some(Vec::new()));
    assert_eq!(got.summary.files, b1.summary.files);

    let listed = reopened.list_staged_diff_batches(&session).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].batch_id, b1.summary.batch_id);
    assert!(!listed[0].rollback_available);
    assert!(listed[1].rollback_available);
}

// =============================================================================
// V3 per-session runtime documents + cross-session FTS5 search
// =============================================================================

#[tokio::test]
async fn v3_session_docs_crud_isolation_and_persistence() {
    use crate::SessionDocKind;
    use serde_json::json;
    let tmp = TempDir::new().unwrap();
    let s1 = SessionId::new();
    let s2 = SessionId::new();
    {
        let st = open(tmp.path());
        st.upsert_session_doc(SessionDocKind::Annotation, &s1, "ann_b", &json!({"w": 0.5}), 20)
            .await
            .unwrap();
        st.upsert_session_doc(SessionDocKind::Annotation, &s1, "ann_a", &json!({"w": 4.5}), 10)
            .await
            .unwrap();
        st.upsert_session_doc(SessionDocKind::Annotation, &s2, "ann_x", &json!({"w": 1.0}), 5)
            .await
            .unwrap();
        st.upsert_session_doc(SessionDocKind::Todos, &s1, "current", &json!([1, 2]), 1)
            .await
            .unwrap();
        // Upsert overwrites in place.
        st.upsert_session_doc(SessionDocKind::Todos, &s1, "current", &json!([1, 2, 3]), 2)
            .await
            .unwrap();
        let listed = st.list_session_docs(SessionDocKind::Annotation, &s1).unwrap();
        assert_eq!(
            listed.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            vec!["ann_a", "ann_b"]
        );
        assert!(
            st.delete_session_doc(SessionDocKind::Annotation, &s1, "ann_b")
                .await
                .unwrap()
        );
        assert!(
            !st.delete_session_doc(SessionDocKind::Annotation, &s1, "ann_b")
                .await
                .unwrap()
        );
        st.flush().await.unwrap();
    }
    let st = open(tmp.path());
    assert_eq!(
        st.get_session_doc(SessionDocKind::Todos, &s1, "current").unwrap(),
        Some(json!([1, 2, 3]))
    );
    assert_eq!(st.list_session_docs(SessionDocKind::Annotation, &s1).unwrap().len(), 1);
    assert_eq!(st.list_session_docs(SessionDocKind::Annotation, &s2).unwrap().len(), 1);
    assert!(st.get_session_doc(SessionDocKind::Plan, &s1, "current").unwrap().is_none());
}

#[tokio::test]
async fn v3_search_all_sessions_fts_spans_sessions() {
    use nexus_protocol::{SemanticEvent, SemanticEventPayload};
    let tmp = TempDir::new().unwrap();
    let st = open(tmp.path());
    let a = SessionId::new();
    let b = SessionId::new();
    for (sid, text) in [(&a, "HyperNovaSentinel99 verdict"), (&b, "unrelated prose")] {
        st.append_semantic_event(
            &SemanticEvent {
                session_id: sid.clone(),
                ledger_seq: 1,
                state_rev: 1,
                payload: SemanticEventPayload::UserPromptCommitted {
                    prompt: text.into(),
                },
            },
            None,
        )
        .await
        .unwrap();
    }
    st.flush().await.unwrap();
    let hits = st.search_all_sessions_fts("HyperNovaSentinel99", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].0, a);
    assert_eq!(hits[0].1, 1);
    assert!(st.search_all_sessions_fts("***", 10).unwrap().is_empty());
    assert!(st.search_all_sessions_fts("HyperNovaSentinel99", 0).unwrap().is_empty());
}
