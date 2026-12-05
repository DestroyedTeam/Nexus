//! Phase 2.5 (M2-K1 ~ M2-K4) + Phase 3 (`v0.2.0-M3`) comprehensive backend integration tests.

mod v3_tdd_common;

use async_trait::async_trait;
use futures_util::stream;
use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_providers::{
    CanonicalRequest, CanonicalStreamChunk, FinishReason, ModelProvider, ProviderError,
    ProviderLocality, ProviderStream, ProviderTrack, TokenUsage,
};
use nexus_storage::SessionDocKind;
use nexus_types::{
    CallerOrigin, CommandId, ProjectId, ProjectInitKind, ScheduleTrigger, ScheduledTaskRecord,
    SessionCostSummary, SessionId, SubAgentGovernanceConfig,
};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use v3_tdd_common::boot_v3;

enum CustomStep {
    ToolWithUsage {
        name: String,
        args: Value,
        usage: TokenUsage,
    },
    TextWithUsage {
        text: String,
        usage: TokenUsage,
    },
}

struct RecursiveSubAgentProvider {
    id: String,
    family: String,
    steps: Mutex<VecDeque<CustomStep>>,
    seen_tools_per_call: Mutex<Vec<Vec<String>>>,
}

impl RecursiveSubAgentProvider {
    fn new(steps: Vec<CustomStep>) -> Arc<Self> {
        Arc::new(Self {
            id: "auto/deepseek-v4-pro".into(),
            family: "deepseek".into(),
            steps: Mutex::new(steps.into()),
            seen_tools_per_call: Mutex::new(Vec::new()),
        })
    }

    fn seen_tools(&self) -> Vec<Vec<String>> {
        self.seen_tools_per_call.lock().clone()
    }
}

#[async_trait]
impl ModelProvider for RecursiveSubAgentProvider {
    fn id(&self) -> &str {
        &self.id
    }
    fn model_id(&self) -> &str {
        &self.id
    }
    fn model_family(&self) -> &str {
        &self.family
    }
    fn track(&self) -> ProviderTrack {
        ProviderTrack::TrackADirectHttp
    }
    fn locality(&self) -> ProviderLocality {
        ProviderLocality::RemoteCloud
    }

    async fn stream_completion(
        &self,
        req: CanonicalRequest,
    ) -> Result<ProviderStream, ProviderError> {
        let tool_names: Vec<String> = req.tools.iter().map(|t| t.name.clone()).collect();
        self.seen_tools_per_call.lock().push(tool_names);
        let step = self
            .steps
            .lock()
            .pop_front()
            .unwrap_or(CustomStep::TextWithUsage {
                text: "done".into(),
                usage: TokenUsage {
                    input_tokens: 10,
                    output_tokens: 5,
                    ..TokenUsage::default()
                },
            });
        match step {
            CustomStep::ToolWithUsage { name, args, usage } => {
                let call_id = format!("call_{}", ulid::Ulid::new());
                Ok(Box::pin(stream::iter(vec![
                    Ok(CanonicalStreamChunk::ToolCallStart {
                        index: 0,
                        call_id: call_id.clone(),
                        name,
                    }),
                    Ok(CanonicalStreamChunk::ToolCallArgumentsDelta {
                        index: 0,
                        call_id: Some(call_id),
                        arguments_delta: args.to_string(),
                    }),
                    Ok(CanonicalStreamChunk::UsageDelta { usage }),
                    Ok(CanonicalStreamChunk::Finish {
                        reason: FinishReason::ToolCalls,
                    }),
                ])))
            }
            CustomStep::TextWithUsage { text, usage } => Ok(Box::pin(stream::iter(vec![
                Ok(CanonicalStreamChunk::TextDelta { index: 0, text }),
                Ok(CanonicalStreamChunk::UsageDelta { usage }),
                Ok(CanonicalStreamChunk::Finish {
                    reason: FinishReason::Stop,
                }),
            ]))),
        }
    }

    async fn health_probe(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

fn run_git(cwd: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?} failed in {}: {}",
        cwd.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_temp_git_repo(root: &Path) {
    std::fs::create_dir_all(root).unwrap();
    run_git(root, &["init", "-b", "main"]);
    run_git(root, &["config", "user.name", "Nexus Tester"]);
    run_git(root, &["config", "user.email", "tester@nexus.local"]);
    std::fs::write(root.join("README.md"), "# Seed\n").unwrap();
    std::fs::write(root.join("shared.txt"), "line-1\n").unwrap();
    run_git(root, &["add", "-A"]);
    run_git(root, &["commit", "-m", "initial commit"]);
}

/// M2-K1: LLM-driven L1 -> L2 -> L3 recursive SubAgent execution, dynamic `max_depth` enforcement,
/// real token writeback into `SubAgentTreeNode` & parent session cost (without double counting),
/// and full `output_log` population.
#[tokio::test]
async fn m2_k1_subagent_llm_recursion_depth_tokens_and_output_log() {
    let h = boot_v3().await;

    // Configure dynamic governance `max_depth = 3`.
    let gov_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSubAgentGovernance {
                command_id: CommandId::new(),
                config: SubAgentGovernanceConfig {
                    max_depth: 3,
                    max_concurrent_per_session: 6,
                    max_total_per_session: 12,
                },
            },
        )
        .await;
    assert!(matches!(gov_resp, ServerResponse::SubAgentGovernance { .. }));

    let u = |i, o| TokenUsage {
        input_tokens: i,
        output_tokens: o,
        ..TokenUsage::default()
    };

    // Call sequence:
    // 0. Root turn -> calls `dispatch_subagent` (spawns L1)
    // 1. L1 step 0 -> calls `dispatch_subagent` (spawns L2)
    // 2. L2 step 0 -> calls `dispatch_subagent` (spawns L3)
    // 3. L3 step 0 -> attempts `dispatch_subagent` (MUST be denied because L3 == max_depth 3!)
    // 4. L3 step 1 -> returns final L3 summary
    // 5. L2 step 1 -> returns final L2 summary
    // 6. L1 step 1 -> returns final L1 summary
    // 7. Root turn step 1 -> returns final root answer
    let provider = RecursiveSubAgentProvider::new(vec![
        CustomStep::ToolWithUsage {
            name: "dispatch_subagent".into(),
            args: json!({"role": "subagent_explore", "objective": "L1 explore"}),
            usage: u(100, 20),
        },
        CustomStep::ToolWithUsage {
            name: "dispatch_subagent".into(),
            args: json!({"role": "subagent_explore", "objective": "L2 explore"}),
            usage: u(200, 30),
        },
        CustomStep::ToolWithUsage {
            name: "dispatch_subagent".into(),
            args: json!({"role": "subagent_explore", "objective": "L3 explore"}),
            usage: u(300, 40),
        },
        CustomStep::ToolWithUsage {
            name: "dispatch_subagent".into(),
            args: json!({"role": "subagent_explore", "objective": "L4 forbidden"}),
            usage: u(400, 50),
        },
        CustomStep::TextWithUsage {
            text: "L3 leaf output log payload".into(),
            usage: u(410, 55),
        },
        CustomStep::TextWithUsage {
            text: "L2 synthesized output log".into(),
            usage: u(310, 45),
        },
        CustomStep::TextWithUsage {
            text: "L1 synthesized output log".into(),
            usage: u(210, 35),
        },
        CustomStep::TextWithUsage {
            text: "Root complete".into(),
            usage: u(110, 25),
        },
    ]);
    h.install_primary(provider.clone());

    let session = h.create_session("M2-K1 recursive subagent").await;
    let mut events = h.subscribe();
    h.start_turn(&session.session_id, "Run 3-level subagent tree")
        .await;

    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(ev) = events.recv().await
                && ev.session_id == session.session_id
                && matches!(ev.payload, SemanticEventPayload::TurnCompleted { .. })
            {
                break;
            }
        }
    })
    .await
    .expect("root turn must complete");

    // Verify tool visibility: L1 (call 1) and L2 (call 2) MUST see `dispatch_subagent`,
    // whereas L3 (call 3, at max_depth=3) MUST have `dispatch_subagent` stripped!
    let seen = provider.seen_tools();
    assert!(seen.len() >= 8, "expected >=8 LLM calls, got {}", seen.len());
    assert!(
        seen[1].iter().any(|t| t == "dispatch_subagent"),
        "L1 (depth 1 < max_depth 3) must retain dispatch_subagent: {:?}",
        seen[1]
    );
    assert!(
        seen[2].iter().any(|t| t == "dispatch_subagent"),
        "L2 (depth 2 < max_depth 3) must retain dispatch_subagent: {:?}",
        seen[2]
    );
    assert!(
        !seen[3].iter().any(|t| t == "dispatch_subagent"),
        "L3 (depth 3 == max_depth 3) must strip dispatch_subagent: {:?}",
        seen[3]
    );

    // Inspect SubAgent tree via ListSubAgentTree.
    let tree_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ListSubAgentTree {
                session_id: session.session_id.clone(),
            },
        )
        .await;
    let nodes = match tree_resp {
        ServerResponse::SubAgentTree { nodes, .. } => nodes,
        other => panic!("expected SubAgentTree, got {other:?}"),
    };
    // Exactly 3 nodes (L1, L2, L3); L4 must have been rejected!
    assert_eq!(nodes.len(), 3, "expected L1+L2+L3 only (L4 rejected): {nodes:?}");
    let depths: Vec<u8> = nodes.iter().map(|n| n.depth).collect();
    assert_eq!(depths, vec![1, 2, 3]);
    assert!(nodes[0].parent_run_id.is_none());
    assert_eq!(nodes[1].parent_run_id.as_ref(), Some(&nodes[0].run_id));
    assert_eq!(nodes[2].parent_run_id.as_ref(), Some(&nodes[1].run_id));

    for node in &nodes {
        assert_eq!(node.status, "completed");
        assert!(node.token_usage_in > 0, "node {} missing token_usage_in", node.run_id);
        assert!(node.token_usage_out > 0, "node {} missing token_usage_out", node.run_id);
        assert!(node.output_log.is_some(), "node {} missing output_log", node.run_id);
    }
    assert!(nodes[2].output_log.as_deref().unwrap().contains("L3 leaf output log"));

    // Parent session cost must equal exact sum of Root + L1 + L2 + L3 without double counting!
    // Input:  (100+110) + (200+210) + (300+310) + (400+410) = 2040
    // Output: (20+25)   + (30+35)   + (40+45)   + (50+55)   = 300
    let cost_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetSessionCost {
                session_id: session.session_id.clone(),
            },
        )
        .await;
    match cost_resp {
        ServerResponse::SessionCostReport { cost } => {
            assert_eq!(cost.total_input_tokens, 2040);
            assert_eq!(cost.total_output_tokens, 300);
        }
        other => panic!("expected SessionCostReport, got {other:?}"),
    }
}

/// M2-K2: Scheduled task server metadata (`prompt`, `project_id`, `session_id`) survives restart,
/// `ListScheduledTasksEx` exposes `next_run_at_ms`, and `RunScheduledTaskNowEx` executes with the
/// bound project + real prompt and settles status to `"succeeded"` after turn completion.
#[tokio::test]
async fn m2_k2_scheduled_task_ex_persists_meta_and_runs_bound_project_prompt() {
    let mut h = boot_v3().await;
    let proj_dir = tempfile::tempdir().unwrap();
    let reg = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RegisterProject {
                command_id: CommandId::new(),
                name: "SchedProj".into(),
                root_path: proj_dir.path().to_string_lossy().into_owned(),
            },
        )
        .await;
    let project_id = match reg {
        ServerResponse::ProjectRegistered { project } => project.project_id.0,
        other => panic!("RegisterProject failed: {other:?}"),
    };

    let task = ScheduledTaskRecord {
        task_id: "nightly-audit-ex".into(),
        title: "Nightly Audit".into(),
        trigger: ScheduleTrigger::Cron {
            expr: "*/15 * * * *".into(),
        },
        enabled: true,
    };
    let real_prompt = "Inspect Cargo.toml and verify workspace health for SchedProj".to_string();
    let up = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UpsertScheduledTaskEx {
                task: task.clone(),
                prompt: real_prompt.clone(),
                project_id: Some(project_id.clone()),
                session_id: Some("ses_anchor_1".into()),
            },
        )
        .await;
    match up {
        ServerResponse::ScheduledTasksExResult { tasks } => {
            let found = tasks
                .iter()
                .find(|t| t.record.task_id == task.task_id)
                .expect("upserted task must appear");
            assert_eq!(found.prompt, real_prompt);
            assert_eq!(found.project_id.as_deref(), Some(project_id.as_str()));
            assert_eq!(found.session_id.as_deref(), Some("ses_anchor_1"));
            assert!(found.next_run_at_ms.is_some());
        }
        other => panic!("expected ScheduledTasksExResult, got {other:?}"),
    }

    // Reboot daemon and verify metadata + next_run_at_ms survive from SQLite + store.
    h.reboot().await;
    let listed = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ListScheduledTasksEx {
                project_id: Some(project_id.clone()),
                session_id: None,
            },
        )
        .await;
    match listed {
        ServerResponse::ScheduledTasksExResult { tasks } => {
            assert_eq!(tasks.len(), 1);
            assert_eq!(tasks[0].prompt, real_prompt);
            assert_eq!(tasks[0].project_id.as_deref(), Some(project_id.as_str()));
            assert!(tasks[0].next_run_at_ms.is_some());
        }
        other => panic!("expected ScheduledTasksExResult after reboot, got {other:?}"),
    }

    // Trigger via RunScheduledTaskNowEx and verify bound project & real prompt execution.
    let trig = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RunScheduledTaskNowEx {
                task_id: task.task_id.clone(),
            },
        )
        .await;
    let triggered_sid = match trig {
        ServerResponse::ScheduledTaskTriggered { task: enr } => {
            assert_eq!(enr.project_id.as_deref(), Some(project_id.as_str()));
            assert_eq!(enr.prompt, real_prompt);
            enr.last_session_id
                .expect("RunScheduledTaskNowEx must record last_session_id")
        }
        other => panic!("expected ScheduledTaskTriggered, got {other:?}"),
    };

    // Wait briefly for the local fallback turn to settle to `succeeded` with `run_count >= 1`.
    let mut settled = None;
    for _ in 0..40 {
        if let ServerResponse::ScheduledTasksExResult { tasks } = h
            .rpc(
                CallerOrigin::VerifiedHumanSurface,
                ClientRequest::ListScheduledTasksEx {
                    project_id: Some(project_id.clone()),
                    session_id: None,
                },
            )
            .await
            && let Some(t) = tasks.into_iter().find(|t| t.record.task_id == task.task_id)
            && t.last_run_status == "succeeded"
            && t.run_count >= 1
        {
            settled = Some(t);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let settled = settled.expect("scheduled task must transition to succeeded after turn completes");
    assert_eq!(settled.last_session_id.as_deref(), Some(triggered_sid.as_str()));

    // Verify the spawned session belongs to the bound project and committed the real prompt.
    let sid = SessionId(triggered_sid);
    let stored = h.daemon.storage().get_session(&sid).unwrap().expect("session stored");
    assert_eq!(stored.summary.project_id.0, project_id);
    let ledger = h.daemon.storage().load_events_after(&sid, 0).unwrap();
    assert!(
        ledger.iter().any(|ev| matches!(
            &ev.payload,
            SemanticEventPayload::UserPromptCommitted { prompt } if prompt == &real_prompt
        )),
        "scheduled session must commit the real prompt, not just task.title"
    );
}

/// M2-K3: `InitWorkspaceProject` expands `~/` to `$HOME/...`, persists `worktree_by_default`,
/// executes `init_script` in the project directory, and returns stdout/status.
#[tokio::test]
async fn m2_k3_init_workspace_project_tilde_expansion_config_and_init_script() {
    let h = boot_v3().await;
    let home = std::env::var("HOME").expect("HOME must be set on macOS");
    let unique_rel = format!(".nexus_m2k3_test_{}", ulid::Ulid::new());
    let tilde_path = format!("~/{unique_rel}");
    let expected_abs = PathBuf::from(&home).join(&unique_rel);

    let resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::InitWorkspaceProject {
                command_id: CommandId::new(),
                kind: ProjectInitKind::InitBlank,
                name: "TildeInitDemo".into(),
                local_path: PathBuf::from(&tilde_path),
                remote_url: None,
                default_branch: Some("main".into()),
                worktree_by_default: true,
                init_script: Some("pwd && echo INIT_SCRIPT_OK_42 > .init_marker && cat .init_marker".into()),
            },
        )
        .await;

    // Ensure cleanup even on assertion failure.
    let cleanup = || {
        let _ = std::fs::remove_dir_all(&expected_abs);
    };

    let (project_id, root_path) = match resp {
        ServerResponse::WorkspaceProjectInitialized {
            project,
            initialized_git,
            init_script_ok,
            init_script_output,
            ..
        } => {
            assert!(initialized_git);
            assert!(
                !project.root_path.contains('~'),
                "root_path must not contain literal '~': {}",
                project.root_path
            );
            let canon_expected = std::fs::canonicalize(&expected_abs).unwrap_or_else(|_| expected_abs.clone());
            assert_eq!(PathBuf::from(&project.root_path), canon_expected);
            assert_eq!(init_script_ok, Some(true));
            let out = init_script_output.unwrap_or_default();
            assert!(
                out.contains("INIT_SCRIPT_OK_42"),
                "init_script output missing expected marker: {out}"
            );
            assert!(expected_abs.join(".init_marker").is_file());
            (project.project_id, project.root_path)
        }
        other => {
            cleanup();
            panic!("expected WorkspaceProjectInitialized, got {other:?}");
        }
    };

    // Confirm literal `~` directory was NOT created in cwd.
    assert!(
        !Path::new("~").join(&unique_rel).exists(),
        "must never create a literal `~` directory"
    );

    // Confirm `worktree_by_default` and `init_script` persisted and readable via GetProjectWorkspaceConfig.
    let cfg_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetProjectWorkspaceConfig {
                project_id: project_id.clone(),
            },
        )
        .await;
    match cfg_resp {
        ServerResponse::ProjectWorkspaceConfigResult { config: Some(cfg) } => {
            assert_eq!(cfg.project_id, project_id.0);
            assert!(cfg.worktree_by_default);
            assert!(cfg.init_script.as_deref().unwrap().contains("INIT_SCRIPT_OK_42"));
        }
        other => {
            cleanup();
            panic!("expected ProjectWorkspaceConfigResult(Some), got {other:?}");
        }
    }

    // Make an initial commit in the project so CreateSession can auto-provision a worktree!
    let proj_path = PathBuf::from(&root_path);
    run_git(&proj_path, &["config", "user.name", "Nexus Tester"]);
    run_git(&proj_path, &["config", "user.email", "tester@nexus.local"]);
    run_git(&proj_path, &["add", "-A"]);
    run_git(&proj_path, &["commit", "-m", "seed"]);

    let created_ses = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id,
                title: "Auto worktree session".into(),
                workspace_root: None,
                permission_mode: None,
            },
        )
        .await;
    match created_ses {
        ServerResponse::SessionCreated { summary } => {
            let wp = summary
                .worktree_path
                .expect("worktree_by_default project must provision an isolated worktree");
            assert!(
                wp.contains(".nexus-worktrees/ses-"),
                "expected isolated session worktree path, got {wp}"
            );
            assert!(Path::new(&wp).is_dir());
        }
        other => {
            cleanup();
            panic!("expected SessionCreated, got {other:?}");
        }
    }

    cleanup();
}

/// Phase 3 Task 5: Git/Worktree advanced RPCs (`GitMergeWorktree` clean + conflict abort +
/// `GitPruneMergedBranches` distinguishing active vs merged branches & pruning worktrees).
#[tokio::test]
async fn m3_git_merge_conflict_abort_and_prune_merged_branches() {
    let h = boot_v3().await;
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    init_temp_git_repo(&repo);
    let repo_str = repo.to_string_lossy().into_owned();

    // 1. Create a clean feature worktree `feat-clean`, commit a new file, and merge with delete_source_worktree=true.
    let wt_clean = repo.join(".nexus-worktrees/feat-clean");
    let wt_create = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GitCreateWorktree {
                command_id: CommandId::new(),
                workspace_root: repo.clone(),
                worktree_path: wt_clean.clone(),
                branch: "feat-clean".into(),
                base_ref: Some("main".into()),
            },
        )
        .await;
    assert!(matches!(wt_create, ServerResponse::CommandApplied { .. }));
    std::fs::write(wt_clean.join("clean.rs"), "pub fn clean() {}\n").unwrap();
    run_git(&wt_clean, &["add", "clean.rs"]);
    run_git(&wt_clean, &["commit", "-m", "add clean.rs"]);

    let merge_ok = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GitMergeWorktree {
                repo_path: repo_str.clone(),
                source_branch: "feat-clean".into(),
                target_branch: "main".into(),
                delete_source_worktree: true,
            },
        )
        .await;
    match merge_ok {
        ServerResponse::GitMergeWorktreeResult {
            merged,
            conflicts,
            status,
            ..
        } => {
            assert!(merged, "clean merge must succeed");
            assert!(conflicts.is_empty());
            assert!(repo.join("clean.rs").is_file());
            assert!(!wt_clean.exists(), "source worktree must be removed");
            assert!(!status.branches.iter().any(|b| b.name == "feat-clean"));
        }
        other => panic!("expected GitMergeWorktreeResult, got {other:?}"),
    }

    // 2. Create a conflicting branch `feat-conflict` vs `main` and verify clean merge --abort!
    run_git(&repo, &["checkout", "-b", "feat-conflict"]);
    std::fs::write(repo.join("shared.txt"), "conflict-from-feature\n").unwrap();
    run_git(&repo, &["add", "shared.txt"]);
    run_git(&repo, &["commit", "-m", "feature edit"]);

    run_git(&repo, &["checkout", "main"]);
    std::fs::write(repo.join("shared.txt"), "conflict-from-main\n").unwrap();
    run_git(&repo, &["add", "shared.txt"]);
    run_git(&repo, &["commit", "-m", "main edit"]);

    let merge_conflict = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GitMergeWorktree {
                repo_path: repo_str.clone(),
                source_branch: "feat-conflict".into(),
                target_branch: "main".into(),
                delete_source_worktree: false,
            },
        )
        .await;
    match merge_conflict {
        ServerResponse::GitMergeWorktreeResult {
            merged,
            conflicts,
            status,
            ..
        } => {
            assert!(!merged, "conflicting merge must return merged=false");
            assert!(
                conflicts.iter().any(|f| f == "shared.txt"),
                "must report shared.txt in conflicts: {conflicts:?}"
            );
            assert!(
                !status.is_dirty,
                "repository must be clean after automatic git merge --abort"
            );
        }
        other => panic!("expected GitMergeWorktreeResult, got {other:?}"),
    }

    // 3. Create one already-merged branch with a worktree (`merged-wt`) while `feat-conflict` stays unmerged.
    let wt_merged = repo.join(".nexus-worktrees/merged-wt");
    run_git(&repo, &["branch", "merged-wt", "main"]);
    run_git(
        &repo,
        &["worktree", "add", &wt_merged.to_string_lossy(), "merged-wt"],
    );

    // Dry-run must distinguish merged vs active and prune nothing.
    let dry = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GitPruneMergedBranches {
                repo_path: repo_str.clone(),
                base_branch: Some("main".into()),
                dry_run: true,
            },
        )
        .await;
    match dry {
        ServerResponse::GitPruneMergedResult {
            base_branch,
            active_branches,
            merged_branches,
            pruned_branches,
            pruned_worktrees,
            dry_run,
            ..
        } => {
            assert_eq!(base_branch, "main");
            assert!(dry_run);
            assert!(merged_branches.contains(&"merged-wt".to_string()));
            assert!(!merged_branches.contains(&"main".to_string()));
            assert!(active_branches.contains(&"feat-conflict".to_string()));
            assert!(pruned_branches.is_empty());
            assert!(pruned_worktrees.is_empty());
        }
        other => panic!("expected GitPruneMergedResult, got {other:?}"),
    }

    // Real prune must remove `merged-wt` branch + worktree, while preserving `main` and `feat-conflict`.
    let pruned = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GitPruneMergedBranches {
                repo_path: repo_str,
                base_branch: Some("main".into()),
                dry_run: false,
            },
        )
        .await;
    match pruned {
        ServerResponse::GitPruneMergedResult {
            pruned_branches,
            pruned_worktrees,
            active_branches,
            status,
            ..
        } => {
            assert!(pruned_branches.contains(&"merged-wt".to_string()));
            assert_eq!(pruned_worktrees.len(), 1);
            assert!(active_branches.contains(&"feat-conflict".to_string()));
            assert!(status.branches.iter().any(|b| b.name == "main"));
            assert!(status.branches.iter().any(|b| b.name == "feat-conflict"));
            assert!(!status.branches.iter().any(|b| b.name == "merged-wt"));
        }
        other => panic!("expected GitPruneMergedResult, got {other:?}"),
    }
}

/// Phase 3 Tasks 6 & 7: Issue worktree session provisioning + PR session linking + graceful degradation.
#[tokio::test]
async fn m3_pr_and_issue_console_worktree_session_and_link_persistence() {
    let h = boot_v3().await;
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("gh-repo");
    init_temp_git_repo(&repo);
    let repo_str = repo.to_string_lossy().into_owned();

    // Register project
    let project_id = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RegisterProject {
                command_id: CommandId::new(),
                name: "GhConsoleRepo".into(),
                root_path: repo_str.clone(),
            },
        )
        .await
    {
        ServerResponse::ProjectRegistered { project } => project.project_id.0,
        other => panic!("RegisterProject failed: {other:?}"),
    };

    // PrList on local repo with no GitHub remote degrades gracefully (never panics or returns hard error).
    let pr_list = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::PrList {
                repo_path: repo_str.clone(),
                state: Some("open".into()),
                limit: Some(10),
            },
        )
        .await;
    assert!(matches!(pr_list, ServerResponse::PrListResult { .. }));

    // IssueOpenWorktreeSession creates `.nexus-worktrees/issue-77`, branch `issue-77`, and linked session!
    let issue_wt = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::IssueOpenWorktreeSession {
                repo_path: repo_str.clone(),
                project_id: project_id.clone(),
                number: 77,
                title: "Fix race in reconnect".into(),
                body: Some("Repro details".into()),
            },
        )
        .await;
    let info = match issue_wt {
        ServerResponse::IssueWorktreeSessionResult { info } => info,
        other => panic!("expected IssueWorktreeSessionResult, got {other:?}"),
    };
    assert_eq!(info.issue_number, 77);
    assert_eq!(info.branch, "issue-77");
    assert!(Path::new(&info.worktree_path).is_dir());
    assert!(info.worktree_path.contains(".nexus-worktrees/issue-77"));

    // Verify `linked_issue` persisted in session_runtime_state
    let linked_issue = h
        .daemon
        .storage()
        .get_session_doc(
            SessionDocKind::RuntimeState,
            &SessionId(info.session_id.clone()),
            "linked_issue",
        )
        .unwrap()
        .expect("linked_issue doc must be persisted");
    assert_eq!(linked_issue["issue_number"].as_u64(), Some(77));

    // PrLinkSession persists `linked_pr` in session_runtime_state
    let link_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::PrLinkSession {
                session_id: info.session_id.clone(),
                repo_path: repo_str,
                pr_number: 108,
                pr_url: "https://github.com/acme/repo/pull/108".into(),
                pr_title: "feat: fix reconnect".into(),
            },
        )
        .await;
    assert!(matches!(link_resp, ServerResponse::PrActionResult { ok: true, .. }));
    let linked_pr = h
        .daemon
        .storage()
        .get_session_doc(
            SessionDocKind::RuntimeState,
            &SessionId(info.session_id),
            "linked_pr",
        )
        .unwrap()
        .expect("linked_pr doc must be persisted");
    assert_eq!(linked_pr["pr_number"].as_u64(), Some(108));
}

/// Phase 3 Task 8: `UsageLeaderboard` cross-session SQLite aggregation across multiple projects,
/// descending cost ordering, and strict bounded `cache_hit_pct = cached / (input + cached) * 100`.
#[tokio::test]
async fn m3_usage_leaderboard_multi_project_ranking_and_bounded_cache_hit_pct() {
    let h = boot_v3().await;
    let dir_a = tempfile::tempdir().unwrap();
    let dir_b = tempfile::tempdir().unwrap();

    let pid_a = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RegisterProject {
                command_id: CommandId::new(),
                name: "Alpha Heavy".into(),
                root_path: dir_a.path().to_string_lossy().into_owned(),
            },
        )
        .await
    {
        ServerResponse::ProjectRegistered { project } => project.project_id,
        other => panic!("register A failed: {other:?}"),
    };
    let pid_b = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RegisterProject {
                command_id: CommandId::new(),
                name: "Beta Light".into(),
                root_path: dir_b.path().to_string_lossy().into_owned(),
            },
        )
        .await
    {
        ServerResponse::ProjectRegistered { project } => project.project_id,
        other => panic!("register B failed: {other:?}"),
    };

    let create_for = |pid: ProjectId, title: &str| {
        ClientRequest::CreateSession {
            command_id: CommandId::new(),
            project_id: pid,
            title: title.into(),
            workspace_root: None,
            permission_mode: None,
        }
    };
    let ses_a1 = match h.rpc(CallerOrigin::VerifiedHumanSurface, create_for(pid_a.clone(), "A1")).await {
        ServerResponse::SessionCreated { summary } => summary.session_id,
        other => panic!("{other:?}"),
    };
    let ses_a2 = match h.rpc(CallerOrigin::VerifiedHumanSurface, create_for(pid_a.clone(), "A2")).await {
        ServerResponse::SessionCreated { summary } => summary.session_id,
        other => panic!("{other:?}"),
    };
    let ses_b1 = match h.rpc(CallerOrigin::VerifiedHumanSurface, create_for(pid_b.clone(), "B1")).await {
        ServerResponse::SessionCreated { summary } => summary.session_id,
        other => panic!("{other:?}"),
    };

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;

    // Seed SQLite cost docs where cache_read_tokens > input_tokens (old naive `cached/input` would exceed 100%!).
    let write_cost = |sid: &SessionId, inp: u64, out: u64, cached: u64, cost: f64, model: &str| {
        let mut by_model = BTreeMap::new();
        by_model.insert(model.to_string(), inp + out);
        SessionCostSummary {
            session_id: sid.clone(),
            total_input_tokens: inp,
            total_output_tokens: out,
            total_cache_read_tokens: cached,
            total_cache_creation_tokens: 50,
            estimated_cost_usd: cost,
            by_model_tokens: by_model,
        }
    };

    let st = h.daemon.storage();
    st.upsert_session_doc(
        SessionDocKind::RuntimeState,
        &ses_a1,
        "cost",
        &serde_json::to_value(write_cost(&ses_a1, 1000, 500, 3000, 1.25, "auto/deepseek-v4-pro")).unwrap(),
        now_ms,
    )
    .await
    .unwrap();
    st.upsert_session_doc(
        SessionDocKind::RuntimeState,
        &ses_a2,
        "cost",
        &serde_json::to_value(write_cost(&ses_a2, 1000, 500, 1000, 0.75, "auto/deepseek-v4-pro")).unwrap(),
        now_ms,
    )
    .await
    .unwrap();
    st.upsert_session_doc(
        SessionDocKind::RuntimeState,
        &ses_b1,
        "cost",
        &serde_json::to_value(write_cost(&ses_b1, 200, 100, 800, 0.40, "group/kimi-k3.1-pro")).unwrap(),
        now_ms,
    )
    .await
    .unwrap();

    let resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UsageLeaderboard { days: Some(14) },
        )
        .await;
    let lb = match resp {
        ServerResponse::UsageLeaderboardResult { leaderboard } => leaderboard,
        other => panic!("expected UsageLeaderboardResult, got {other:?}"),
    };

    assert_eq!(lb.window_days, 14);
    assert_eq!(lb.total_sessions, 3);
    assert_eq!(lb.total_input_tokens, 2200);
    assert_eq!(lb.total_output_tokens, 1100);
    assert_eq!(lb.total_cache_read_tokens, 4800);
    // Global cache_hit_pct = 4800 / (2200 + 4800) * 100 = 68.5714... (strictly <= 100.0)
    let expected_global_pct = 4800.0 / (2200.0 + 4800.0) * 100.0;
    assert!((lb.cache_hit_pct - expected_global_pct).abs() < 1e-6);
    assert!(lb.cache_hit_pct <= 100.0);
    assert!(lb.estimated_cache_savings_usd > 0.0);
    assert_eq!(lb.projects.len(), 2);

    // Project A ($2.00) must rank before Project B ($0.40)
    assert_eq!(lb.projects[0].project_id, pid_a.0);
    assert_eq!(lb.projects[0].project_name, "Alpha Heavy");
    assert_eq!(lb.projects[0].session_count, 2);
    assert!((lb.projects[0].estimated_cost_usd - 2.00).abs() < 1e-6);
    // Project A cache_hit_pct = 4000 / (2000 + 4000) * 100 = 66.6666...
    let expected_a_pct = 4000.0 / 6000.0 * 100.0;
    assert!((lb.projects[0].cache_hit_pct - expected_a_pct).abs() < 1e-6);
    assert_eq!(
        lb.projects[0].top_model.as_deref(),
        Some("auto/deepseek-v4-pro")
    );

    assert_eq!(lb.projects[1].project_id, pid_b.0);
    // Project B cache_hit_pct = 800 / (200 + 800) * 100 = 80.0 (never 400%!)
    assert!((lb.projects[1].cache_hit_pct - 80.0).abs() < 1e-6);
    assert!(lb.projects[1].cache_hit_pct <= 100.0);
    assert!(!lb.daily_trend.is_empty());
}
