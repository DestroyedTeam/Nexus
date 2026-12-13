//! T2 Ecosystem: Hashline + 2PC CAS file edits, LSP/AST symbol pool, `gix`+`git` Worktree & PR engine.

pub mod apply_patch_v4a;
pub mod code_intel;
pub mod edit_v2;
pub mod envelope;
pub mod error;
pub mod fs_edit_cas;
pub mod fs_read;
pub mod git_pr;
pub mod hashline;
pub mod lsp_process;
pub mod primitives;
pub mod seek_sequence;

pub const CRATE_NAME: &str = "nexus-tools";

pub use apply_patch_v4a::{
    V4aAppliedFile, V4aFileOp, V4aPatchReceipt, V4aUpdateHunk, execute_v4a_patch, parse_v4a_patch,
};
pub use code_intel::{
    CodeIntelEngine, CodeSymbol, DiagnosticSeverity, LspDiagnostic, LspLanguageClient, LspLocation,
    POST_WRITE_DIAGNOSTIC_BUDGET, SymbolKind, SyntaxSymbolExtractor, encode_lsp_jsonrpc_frame,
    try_decode_lsp_jsonrpc_frame,
};
pub use edit_v2::{
    EditV2Failure, EditV2Outcome, FileObservation, SessionObservationLedger, apply_edit_v2,
    write_file_atomic,
};
pub use envelope::ToolEnvelope;
pub use error::ToolError;
pub use fs_edit_cas::{
    CommitPhaseObserver, EffectIntentWalSink, FileEditMutation, FsEditBatchReceipt,
    FsEditBatchRequest, FsEditCasEngine, LexicographicalPathLockTable, PerFileCommitSummary,
};
pub use fs_read::{
    FsReadEngine, FsReadRequest, FsReadResponse, MediaIntegrityMeta, managed_tool_output_dir,
    nearest_existing_ancestor_hint, render_directory_tree_2level, resolve_confined_path,
    resolve_readonly_path, verify_media_bytes,
};
pub use git_pr::{
    CheckRunState, FastRepoStatus, GitHubRestPrClient, GitWorktreePrEngine, GoalTestVerification,
    PrCheckRun, PrClosedLoopStatus, PrReviewThread, PrServiceClient, ShadowSnapshotReceipt,
    WorktreeEntry, verify_test_run_not_false_positive,
};
pub use hashline::{
    DEFAULT_RELOCATION_WINDOW, HashlineApplyReport, HashlineEditOp, apply_hashline_ops,
    format_with_hashlines, hashline_tag,
};
pub use lsp_process::{
    DetectedLanguageServer, LSP_DIAGNOSTIC_TIMEOUT, LSP_INIT_TIMEOUT, LSP_REQUEST_TIMEOUT,
    RealStdioLspClient, detect_language_server,
};
pub use primitives::{
    NativeToolSpec, PtyExecRequest, PtyExecResponse, PtyShimExecutor, ToolSearchBridge,
    core_native_primitive_specs, ecosystem_tool_specs,
};
pub use seek_sequence::{
    MatchTier, SearchReplaceHunk, SeekError, TolerantPatchReport, apply_tolerant_hunks,
    seek_sequence,
};

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use axum::{
        Json, Router,
        routing::{get, post},
    };
    use bytes::BytesMut;
    use image::{ImageBuffer, ImageFormat, Rgba};
    use nexus_types::SessionId;
    use std::io::Cursor;
    use std::path::Path;
    use std::process::Command;
    use std::sync::Arc;
    use std::time::Duration;
    use tempfile::TempDir;

    #[test]
    fn hashline_relocates_shifted_span_and_rejects_content_tamper() {
        let original = "use std::fmt;\nfn alpha() -> i32 {\n    1\n}\nfn beta() -> i32 {\n    2\n}\n";
        assert!(format_with_hashlines(original, Some(1), Some(2)).contains("1#"));
        let s_tag = hashline_tag("fn beta() -> i32 {");
        let e_tag = hashline_tag("}");

        // Simulate 2 extra lines inserted above `beta`, shifting it from 5..=7 to 7..=9.
        let shifted = "// header 1\n// header 2\nuse std::fmt;\nfn alpha() -> i32 {\n    1\n}\nfn beta() -> i32 {\n    2\n}\n";
        let report = apply_hashline_ops(
            "src/lib.rs",
            shifted,
            &[HashlineEditOp::ReplaceSpan {
                start_line: 5,
                start_tag: s_tag.clone(),
                end_line: 7,
                end_tag: e_tag.clone(),
                replacement: "fn beta() -> i32 {\n    42\n}".to_string(),
            }],
            DEFAULT_RELOCATION_WINDOW,
        )
        .expect("unique shifted span should relocate cleanly");
        assert_eq!(report.relocated_ops, 1);
        assert!(report.new_content.contains("    42\n"));

        // Mutate `beta` signature so tag no longer matches anywhere -> must hard-reject!
        let tampered = shifted.replace("fn beta() -> i32 {", "fn beta_v2() -> i64 {");
        let err = apply_hashline_ops(
            "src/lib.rs",
            &tampered,
            &[HashlineEditOp::ReplaceSpan {
                start_line: 5,
                start_tag: s_tag,
                end_line: 7,
                end_tag: e_tag,
                replacement: "fn beta() -> i32 { 0 }".to_string(),
            }],
            DEFAULT_RELOCATION_WINDOW,
        )
        .unwrap_err();
        assert!(matches!(err, ToolError::HashlineDriftConflict { .. }));
    }

    #[test]
    fn four_tier_seek_sequence_handles_whitespace_and_unicode_and_rejects_ambiguity() {
        let src = "fn greet() {\n    let msg = \u{201C}Hello \u{2014} World\u{201D};   \n    println!(\"{msg}\");\n}\n";
        let res = apply_tolerant_hunks(
            "src/greet.rs",
            src,
            &[SearchReplaceHunk {
                search: "let msg = \"Hello - World\";\nprintln!(\"{msg}\");".to_string(),
                replace: "    let msg = \"Nexus\";\n    println!(\"{msg}\");".to_string(),
                near_line: None,
            }],
        )
        .expect("tier 4 unicode normalization should match uniquely");
        assert_eq!(res.tiers_used, vec![MatchTier::UnicodeAndFuzzy]);
        assert!(res.new_content.contains("let msg = \"Nexus\";"));

        // Duplicate identical block without `near_line` must fail with AmbiguousPatchMatch.
        let dup = "let x = 1;\nlet y = 2;\nlet x = 1;\n";
        let err = apply_tolerant_hunks(
            "src/dup.rs",
            dup,
            &[SearchReplaceHunk {
                search: "let x = 1;".to_string(),
                replace: "let x = 9;".to_string(),
                near_line: None,
            }],
        )
        .unwrap_err();
        assert!(matches!(err, ToolError::AmbiguousPatchMatch { count: 2, .. }));
    }

    #[test]
    fn fs_read_verifies_intact_png_and_rejects_truncated_png() {
        let dir = TempDir::new().unwrap();
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(4, 4, Rgba([10, 120, 240, 255]));
        let mut valid_png = Vec::new();
        img.write_to(&mut Cursor::new(&mut valid_png), ImageFormat::Png)
            .unwrap();

        let ok_path = dir.path().join("ok.png");
        std::fs::write(&ok_path, &valid_png).unwrap();
        let trunc_path = dir.path().join("trunc.png");
        // Truncate last 6 bytes (cuts off `IEND` CRC/chunk).
        std::fs::write(&trunc_path, &valid_png[..valid_png.len() - 6]).unwrap();

        let reader = FsReadEngine::new(dir.path());
        let res = reader
            .read(&FsReadRequest {
                path: "ok.png".to_string(),
                start_line: None,
                end_line: None,
                include_hashlines: false,
                max_inline_bytes: None,
            })
            .expect("intact PNG must pass precheck");
        assert!(matches!(res, FsReadResponse::VerifiedMedia { width: 4, height: 4, .. }));

        let bad = reader
            .read(&FsReadRequest {
                path: "trunc.png".to_string(),
                start_line: None,
                end_line: None,
                include_hashlines: false,
                max_inline_bytes: None,
            })
            .unwrap_err();
        assert!(matches!(bad, ToolError::CorruptOrTruncatedMedia { .. }));
    }

    #[test]
    fn fs_read_reports_last_emitted_line_when_byte_truncated() {
        let dir = TempDir::new().unwrap();
        let body = (1..=40)
            .map(|n| format!("line-{n}-abcdefgh\n"))
            .collect::<String>();
        std::fs::write(dir.path().join("lines.txt"), body).unwrap();
        let response = FsReadEngine::new(dir.path())
            .read(&FsReadRequest {
                path: "lines.txt".into(),
                start_line: None,
                end_line: None,
                include_hashlines: false,
                max_inline_bytes: Some(96),
            })
            .unwrap();
        let FsReadResponse::Text {
            total_lines,
            shown_end_line,
            truncated_by_byte_cap,
            ..
        } = response else {
            panic!("expected text response");
        };
        assert!(truncated_by_byte_cap);
        assert!(shown_end_line < total_lines);
        assert_eq!(shown_end_line, 5);
    }

    struct SixthFileHotfixInjector {
        sixth_file: std::path::PathBuf,
    }

    impl CommitPhaseObserver for SixthFileHotfixInjector {
        fn after_file_committed(&self, committed_index: usize, _canonical_path: &Path) {
            // GT-02 exact scenario: right after the first 5 files (indices 0..=4) commit,
            // an external out-of-band hotfix modifies file #6 (index 5) before its commit step!
            if committed_index == 4 {
                std::fs::write(&self.sixth_file, "pub fn mod_5() -> u32 { 9999 /* external hotfix */ }\n")
                    .expect("inject external hotfix");
            }
        }
    }

    #[tokio::test]
    async fn gt02_eight_file_2pc_conflict_on_sixth_file_rolls_back_all_five_in_reverse() {
        let dir = TempDir::new().unwrap();
        let mut orig_contents = Vec::new();
        let mut orig_hashes = Vec::new();
        for i in 0..8 {
            let rel = format!("src/mod_{i}.rs");
            let full = dir.path().join(&rel);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            let body = format!("pub fn mod_{i}() -> u32 {{ {i} }}\n");
            let hash = blake3::hash(body.as_bytes()).to_hex().to_string();
            std::fs::write(&full, &body).unwrap();
            orig_contents.push((rel, full, body));
            orig_hashes.push(hash);
        }

        let sixth_path = orig_contents[5].1.clone();
        let engine = FsEditCasEngine::new(dir.path()).with_commit_observer(Arc::new(
            SixthFileHotfixInjector {
                sixth_file: sixth_path.clone(),
            },
        ));

        let mutations: Vec<FileEditMutation> = (0..8)
            .map(|i| FileEditMutation::ReplaceFull {
                path: orig_contents[i].0.clone(),
                expected_blake3: orig_hashes[i].clone(),
                content: format!("pub fn mod_{i}(ctx: &str) -> u32 {{ {} }}\n", i + 100),
            })
            .collect();

        let err = engine
            .execute_batch(&FsEditBatchRequest {
                session_id: SessionId::new(),
                superstep: 1,
                idempotency_key: "gt02-8file-tx".to_string(),
                mutations,
            })
            .await
            .expect_err("6th file SHA conflict must abort and roll back");

        match err {
            ToolError::RollbackTriggered {
                failed_index,
                rolled_back_count,
                rollback_verified,
                ..
            } => {
                assert_eq!(failed_index, 5);
                assert_eq!(rolled_back_count, 5);
                assert!(rollback_verified, "all 5 committed files must pass pre-image verification");
            }
            other => panic!("unexpected error variant: {other:?}"),
        }

        for (i, (_, full_path, expected_orig)) in orig_contents.iter().enumerate() {
            let disk = std::fs::read_to_string(full_path).unwrap();
            if i == 5 {
                assert!(disk.contains("external hotfix"));
            } else {
                assert_eq!(
                    &disk, expected_orig,
                    "file #{i} must be 100% restored to pre-tx state (0% half-written repo)"
                );
            }
        }
    }

    struct FastMockLsp {
        delay: Duration,
    }

    #[async_trait]
    impl LspLanguageClient for FastMockLsp {
        fn language_id(&self) -> &str {
            "rust"
        }
        fn is_healthy(&self) -> bool {
            true
        }
        async fn notify_did_save(
            &self,
            path: &str,
            content: &str,
        ) -> Result<Vec<LspDiagnostic>, ToolError> {
            tokio::time::sleep(self.delay).await;
            let mut diags = Vec::new();
            if content.contains("TODO_TYPE_ERROR") {
                diags.push(LspDiagnostic {
                    path: path.to_string(),
                    line: 1,
                    column: 1,
                    severity: DiagnosticSeverity::Error,
                    code: Some("E0308".to_string()),
                    message: "mismatched types".to_string(),
                    source: "rust-analyzer-mock".to_string(),
                });
            }
            Ok(diags)
        }
        async fn goto_definition(
            &self,
            path: &str,
            _line: u32,
            _col: u32,
        ) -> Result<Vec<LspLocation>, ToolError> {
            Ok(vec![LspLocation {
                path: path.to_string(),
                start_line: 1,
                start_col: 1,
                end_line: 1,
                end_col: 10,
            }])
        }
        async fn hover(
            &self,
            _path: &str,
            _line: u32,
            _col: u32,
        ) -> Result<Option<String>, ToolError> {
            Ok(Some("fn demo()".to_string()))
        }
    }

    #[tokio::test]
    async fn code_intel_ast_symbols_lsp_codec_and_150ms_post_write_diagnostics() {
        let dir = TempDir::new().unwrap();
        let intel = Arc::new(CodeIntelEngine::new(dir.path()));
        intel.register_warm_lsp_client(Arc::new(FastMockLsp {
            delay: Duration::from_millis(15),
        }));

        let engine = FsEditCasEngine::new(dir.path()).with_code_intel(intel.clone());
        let receipt = engine
            .execute_batch(&FsEditBatchRequest {
                session_id: SessionId::new(),
                superstep: 1,
                idempotency_key: "create-with-lsp".to_string(),
                mutations: vec![FileEditMutation::Create {
                    path: "src/engine.rs".to_string(),
                    content: "pub struct Core;\npub fn run() { /* TODO_TYPE_ERROR */ }\n"
                        .to_string(),
                }],
            })
            .await
            .unwrap();

        assert!(!receipt.lsp_diagnostics_timed_out);
        assert_eq!(receipt.lsp_diagnostics.len(), 1);
        assert_eq!(receipt.lsp_diagnostics[0].code.as_deref(), Some("E0308"));
        assert!(!receipt.commit.goal_verified);
        assert_eq!(intel.warm_lsp_hit_count("rust"), 1);

        let syms = intel.index_source_symbols(
            "src/engine.rs",
            "pub struct Core;\npub fn run() { /* TODO_TYPE_ERROR */ }\n",
        );
        assert_eq!(syms.len(), 2);
        assert_eq!(syms[0].name, "Core");
        assert_eq!(syms[1].name, "run");

        // Verify LSP Content-Length framing roundtrip.
        let msg = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "shutdown"});
        let encoded = encode_lsp_jsonrpc_frame(&msg).unwrap();
        let mut buf = BytesMut::from(&encoded[..10]);
        assert!(try_decode_lsp_jsonrpc_frame(&mut buf).unwrap().is_none());
        buf.extend_from_slice(&encoded[10..]);
        assert_eq!(try_decode_lsp_jsonrpc_frame(&mut buf).unwrap(), Some(msg));
    }

    #[tokio::test]
    async fn gix_status_shadow_snapshot_worktree_and_github_pr_closed_loop() {
        let dir = TempDir::new().unwrap();
        let repo_path = dir.path().join("repo");
        std::fs::create_dir_all(&repo_path).unwrap();

        Command::new("git").args(["init", "-b", "main"]).current_dir(&repo_path).output().unwrap();
        Command::new("git").args(["config", "user.name", "Test"]).current_dir(&repo_path).output().unwrap();
        Command::new("git").args(["config", "user.email", "test@example.com"]).current_dir(&repo_path).output().unwrap();
        std::fs::write(repo_path.join("README.md"), "# Hello\n").unwrap();
        Command::new("git").args(["add", "README.md"]).current_dir(&repo_path).output().unwrap();

        let git_engine = GitWorktreePrEngine::new();
        let first_oid = git_engine.commit_staged(&repo_path, "init", false).unwrap();

        // Dirty the working tree with an untracked file and check pure-Rust `gix` status + shadow snapshot.
        std::fs::write(repo_path.join("draft.rs"), "pub const X: usize = 1;\n").unwrap();
        let st = git_engine.fast_status(&repo_path).unwrap();
        assert!(st.is_dirty);
        assert_eq!(st.branch.as_deref(), Some("main"));
        assert!(st.worktree_changed_paths.contains(&"draft.rs".to_string()));

        let sid = SessionId::new();
        let snap = git_engine
            .create_turn_shadow_snapshot(&repo_path, &sid, 1)
            .unwrap();
        assert!(snap.reference_name.starts_with("refs/nexus/shadows/"));
        // Ensure HEAD did NOT move when taking shadow snapshot.
        let st_after = git_engine.fast_status(&repo_path).unwrap();
        assert_eq!(st_after.head_commit.as_deref(), Some(first_oid.as_str()));

        // Create & remove an isolated worktree.
        let wt_dir = dir.path().join("wt-feature");
        let wt = git_engine
            .create_worktree(&repo_path, &wt_dir, "feat/isolated", None)
            .unwrap();
        assert_eq!(wt.branch.as_deref(), Some("feat/isolated"));
        assert!(git_engine.list_worktrees(&repo_path).unwrap().len() >= 2);
        git_engine.remove_worktree(&repo_path, &wt_dir, true).unwrap();

        // Verify GitHub PR Checks/Review loop over local axum server.
        let app = Router::new()
            .route(
                "/repos/nexus/core/pulls/7",
                get(|| async {
                    Json(serde_json::json!({
                        "head": { "sha": "abc1234" },
                        "mergeable": true
                    }))
                }),
            )
            .route(
                "/repos/nexus/core/commits/abc1234/check-runs",
                get(|| async {
                    Json(serde_json::json!({
                        "check_runs": [
                            { "name": "cargo-test", "status": "completed", "conclusion": "success", "html_url": "http://ci/1" }
                        ]
                    }))
                }),
            )
            .route(
                "/repos/nexus/core/pulls/7/comments",
                get(|| async { Json(serde_json::json!([])) }),
            )
            .route(
                "/repos/nexus/core/pulls/7/comments/99/replies",
                post(|| async { Json(serde_json::json!({ "id": 1001 })) }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let pr_client = GitHubRestPrClient::new(format!("http://{addr}"), Some("tok".into()));
        let pr_status = pr_client.inspect_pull_request("nexus", "core", 7).await.unwrap();
        assert!(pr_status.ready_to_merge);
        assert_eq!(pr_status.checks.len(), 1);
        let reply_id = pr_client
            .reply_to_review("nexus", "core", 7, "99", "Fixed in abc1234")
            .await
            .unwrap();
        assert_eq!(reply_id, "1001");

        // Verify GT-07 false-positive detector.
        let fp = verify_test_run_not_false_positive(
            0,
            "running 0 tests\ntest result: ok. 0 passed; 0 failed; 3 ignored; 0 measured\n",
            "",
        );
        assert!(!fp.goal_verified);
        let real_pass = verify_test_run_not_false_positive(
            0,
            "running 5 tests\ntest result: ok. 5 passed; 0 failed; 0 ignored; 0 measured\n",
            "",
        );
        assert!(real_pass.goal_verified);
        assert_eq!(real_pass.passed_tests, 5);
    }

    #[tokio::test]
    async fn mixed_create_delete_update_rollback_and_lexicographical_lock_contention() {
        let dir = TempDir::new().unwrap();
        let keep_path = dir.path().join("obsolete.rs");
        let keep_body = "pub const LEGACY: bool = true;\n";
        let keep_hash = blake3::hash(keep_body.as_bytes()).to_hex().to_string();
        std::fs::write(&keep_path, keep_body).unwrap();

        let target_conflict = dir.path().join("conflict.rs");
        let conflict_body = "pub fn v1() {}\n";
        let conflict_hash = blake3::hash(conflict_body.as_bytes()).to_hex().to_string();
        std::fs::write(&target_conflict, conflict_body).unwrap();

        struct MidTxTamper(std::path::PathBuf);
        impl CommitPhaseObserver for MidTxTamper {
            fn after_file_committed(&self, committed_index: usize, _canonical_path: &Path) {
                if committed_index == 1 {
                    std::fs::write(&self.0, "pub fn external_override() {}\n").unwrap();
                }
            }
        }

        let engine = FsEditCasEngine::new(dir.path())
            .with_commit_observer(Arc::new(MidTxTamper(target_conflict.clone())));

        let err = engine
            .execute_batch(&FsEditBatchRequest {
                session_id: SessionId::new(),
                superstep: 2,
                idempotency_key: "mixed-rb".to_string(),
                mutations: vec![
                    FileEditMutation::Create {
                        path: "nested/brand_new.rs".to_string(),
                        content: "pub fn created() {}\n".to_string(),
                    },
                    FileEditMutation::Delete {
                        path: "obsolete.rs".to_string(),
                        expected_blake3: keep_hash,
                    },
                    FileEditMutation::ReplaceFull {
                        path: "conflict.rs".to_string(),
                        expected_blake3: conflict_hash,
                        content: "pub fn v2() {}\n".to_string(),
                    },
                ],
            })
            .await
            .unwrap_err();

        assert!(matches!(
            err,
            ToolError::RollbackTriggered {
                failed_index: 2,
                rolled_back_count: 2,
                rollback_verified: true,
                ..
            }
        ));
        assert!(!dir.path().join("nested/brand_new.rs").exists());
        assert!(!dir.path().join("nested").exists());
        assert_eq!(std::fs::read_to_string(&keep_path).unwrap(), keep_body);

        // Deadlock-free AB-BA concurrent lock ordering test + path escape rejection + >150ms LSP timeout.
        let reader = FsReadEngine::new(dir.path());
        assert!(matches!(
            reader.read(&FsReadRequest {
                path: "../outside.txt".to_string(),
                start_line: None,
                end_line: None,
                include_hashlines: true,
                max_inline_bytes: None,
            }),
            Err(ToolError::WorkspaceEscape { .. })
        ));

        let slow_intel = Arc::new(
            CodeIntelEngine::new(dir.path()).with_diagnostic_budget(Duration::from_millis(40)),
        );
        slow_intel.register_warm_lsp_client(Arc::new(FastMockLsp {
            delay: Duration::from_millis(200),
        }));
        let slow_engine = FsEditCasEngine::new(dir.path()).with_code_intel(slow_intel);
        let ok_receipt = slow_engine
            .execute_batch(&FsEditBatchRequest {
                session_id: SessionId::new(),
                superstep: 3,
                idempotency_key: "slow-lsp".to_string(),
                mutations: vec![FileEditMutation::Create {
                    path: "fast_write.rs".to_string(),
                    content: "pub fn fast() {}\n".to_string(),
                }],
            })
            .await
            .unwrap();
        assert!(ok_receipt.lsp_diagnostics_timed_out);

        let shared_locks = LexicographicalPathLockTable::new();
        std::fs::write(dir.path().join("a.rs"), "a0\n").unwrap();
        std::fs::write(dir.path().join("b.rs"), "b0\n").unwrap();
        let ha = blake3::hash(b"a0\n").to_hex().to_string();
        let hb = blake3::hash(b"b0\n").to_hex().to_string();

        let e1 = Arc::new(FsEditCasEngine::new(dir.path()).with_shared_lock_table(shared_locks.clone()));
        let e2 = Arc::new(FsEditCasEngine::new(dir.path()).with_shared_lock_table(shared_locks));

        let req_ab = FsEditBatchRequest {
            session_id: SessionId::new(),
            superstep: 1,
            idempotency_key: "ab".into(),
            mutations: vec![
                FileEditMutation::ReplaceFull { path: "a.rs".into(), expected_blake3: ha.clone(), content: "a1\n".into() },
                FileEditMutation::ReplaceFull { path: "b.rs".into(), expected_blake3: hb.clone(), content: "b1\n".into() },
            ],
        };
        let req_ba = FsEditBatchRequest {
            session_id: SessionId::new(),
            superstep: 1,
            idempotency_key: "ba".into(),
            mutations: vec![
                FileEditMutation::ReplaceFull { path: "b.rs".into(), expected_blake3: hb, content: "b2\n".into() },
                FileEditMutation::ReplaceFull { path: "a.rs".into(), expected_blake3: ha, content: "a2\n".into() },
            ],
        };
        let (r1, r2) = tokio::join!(e1.execute_batch(&req_ab), e2.execute_batch(&req_ba));
        // Strictly one transaction wins cleanly and the other cleanly aborts on CAS mismatch (no deadlock, no torn state!).
        assert_eq!(r1.is_ok() as u8 + r2.is_ok() as u8, 1);
    }

    #[tokio::test]
    async fn dangling_symlink_blocked_gif_blocks_validated_and_exec_perms_plus_wal_intent_verified() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        use std::sync::atomic::{AtomicBool, Ordering};

        let dir = TempDir::new().unwrap();

        // 1. Dangling external symlink must be rejected on both fs_read and fs_edit_cas Create.
        let link_path = dir.path().join("escape_link");
        symlink("/tmp/nexus_nonexistent_secret_target_xyz", &link_path).unwrap();
        assert!(matches!(
            resolve_confined_path(dir.path(), "escape_link"),
            Err(ToolError::WorkspaceEscape { .. })
        ));

        // 2. Valid 1x1 GIF89a passes while 14-byte header+; stub and truncated LZW GIF both fail.
        let valid_gif: &[u8] = &[
            b'G', b'I', b'F', b'8', b'9', b'a', // Header
            0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, // 1x1 with 2-color GCT
            0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, // GCT (6 bytes)
            0x2C, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, // Image Descriptor
            0x02, 0x02, 0x44, 0x01, 0x00, // LZW min code 2 + 2-byte sub-block + 0x00 terminator
            0x3B, // Trailer
        ];
        let gif_meta = verify_media_bytes(Path::new("tiny.gif"), valid_gif).unwrap();
        assert_eq!((gif_meta.width, gif_meta.height), (1, 1));

        let stub_gif: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";
        assert!(matches!(
            verify_media_bytes(Path::new("stub.gif"), stub_gif),
            Err(ToolError::CorruptOrTruncatedMedia { .. })
        ));
        let trunc_gif = &valid_gif[..valid_gif.len() - 3];
        assert!(matches!(
            verify_media_bytes(Path::new("trunc.gif"), trunc_gif),
            Err(ToolError::CorruptOrTruncatedMedia { .. })
        ));

        // 3. Executable +x permission preserved AND EffectIntentWalSink fires BEFORE disk write!
        let script_path = dir.path().join("run.sh");
        let v1 = "#!/bin/sh\necho v1\n";
        std::fs::write(&script_path, v1).unwrap();
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let h1 = blake3::hash(v1.as_bytes()).to_hex().to_string();

        struct PreCommitWalVerifier {
            script: std::path::PathBuf,
            saw_pre_commit_state: AtomicBool,
        }
        #[async_trait]
        impl EffectIntentWalSink for PreCommitWalVerifier {
            async fn record_intent_before_commit(
                &self,
                intent: &nexus_types::EffectIntent,
            ) -> Result<(), ToolError> {
                // Disk must STILL contain v1 at the moment EffectIntent is flushed to WAL!
                let disk_now = std::fs::read_to_string(&self.script).unwrap();
                assert_eq!(disk_now, "#!/bin/sh\necho v1\n");
                assert_eq!(intent.tool_name, "fs_edit_cas");
                self.saw_pre_commit_state.store(true, Ordering::SeqCst);
                Ok(())
            }
        }

        let verifier = Arc::new(PreCommitWalVerifier {
            script: script_path.clone(),
            saw_pre_commit_state: AtomicBool::new(false),
        });
        let engine = FsEditCasEngine::new(dir.path()).with_intent_wal_sink(verifier.clone());
        engine
            .execute_batch(&FsEditBatchRequest {
                session_id: SessionId::new(),
                superstep: 1,
                idempotency_key: "perm-wal".into(),
                mutations: vec![FileEditMutation::ReplaceFull {
                    path: "run.sh".into(),
                    expected_blake3: h1,
                    content: "#!/bin/sh\necho v2\n".into(),
                }],
            })
            .await
            .unwrap();

        assert!(verifier.saw_pre_commit_state.load(Ordering::SeqCst));
        let mode = std::fs::metadata(&script_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755, "executable +x bit must survive atomic CAS edit");
    }
}
