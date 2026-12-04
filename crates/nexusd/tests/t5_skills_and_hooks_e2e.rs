//! TDD Suite T5: Real `SKILL.md` discovery/invocation (`ListSkills`, `InvokeSkill`, `skill_load`),
//! `allowed_tools` scoping, live 10-event `HookEngine` shell command interception (`PreToolUse`
//! denying `*.secret` writes, `PostToolUse` logging), and persistent `TogglePlugin`.

mod v3_tdd_common;

use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_types::{CallerOrigin, CommandId, PermissionMode};
use serde_json::json;
use tempfile::TempDir;
use v3_tdd_common::{ScriptStep, ScriptedV3Provider, V3Harness, boot_v3};

#[tokio::test]
async fn t5_invoke_skill_injects_instructions_and_enforces_allowed_tools() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    let skill_dir = ws.path().join(".nexus/skills/strict-audit");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: strict-audit\ndescription: Read-only security audit skill\nallowed-tools:\n  - fs_read\n  - grep\n---\nALWAYS_EMIT_AUDIT_SENTINEL_V3 when reviewing code.\n",
    )
    .unwrap();

    // Register workspace project so daemon discovers workspace skills
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RegisterProject {
                command_id: CommandId::new(),
                name: "skill-ws".into(),
                root_path: ws.path().to_string_lossy().into_owned(),
            },
        )
        .await;

    let skills = match h
        .rpc(CallerOrigin::VerifiedHumanSurface, ClientRequest::ListSkills)
        .await
    {
        ServerResponse::SkillCatalog { skills } => skills,
        other => panic!("ListSkills failed: {other:?}"),
    };
    assert!(
        skills.iter().any(|s| s.name == "strict-audit"),
        "workspace SKILL.md must appear in ListSkills: {skills:?}"
    );

    let forbidden_write = ws.path().join("should_not_write.txt");
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            // Attempt a write outside allowed-tools (`fs_read`, `grep`) -> must be denied!
            ScriptStep::Tools(vec![(
                "fs_write".into(),
                json!({ "path": forbidden_write.to_string_lossy(), "content": "nope" }),
            )]),
            ScriptStep::Text("Audit completed under skill constraints.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("T5 Skill").await;
    let mut rx = h.subscribe();

    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                mode: PermissionMode::AutoEdit,
            },
        )
        .await;

    let inv = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::InvokeSkill {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                skill_id: "strict-audit".into(),
                arguments: Some("audit src/".into()),
            },
        )
        .await;
    assert!(
        matches!(inv, ServerResponse::SkillInvoked { .. }),
        "InvokeSkill failed: {inv:?}"
    );

    h.start_turn(&session.session_id, "Run audit now").await;
    let (_ans, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e.payload, SemanticEventPayload::SkillActivated { .. })),
        "expected SkillActivated event"
    );

    let first_req = &provider.requests()[0];
    let prompt_txt = V3Harness::request_all_text(first_req);
    assert!(
        prompt_txt.contains("ALWAYS_EMIT_AUDIT_SENTINEL_V3"),
        "SKILL.md instructions_markdown must be injected into LLM prompt:\n{prompt_txt}"
    );
    assert!(
        !forbidden_write.exists(),
        "skill allowed_tools must block fs_write when skill restricts to [fs_read, grep]"
    );
}

#[tokio::test]
async fn t5_pre_tool_use_shell_hook_blocks_secret_file_and_toggle_plugin_persists() {
    let mut h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    let hook_dir = ws.path().join(".claude-plugin/hooks");
    std::fs::create_dir_all(&hook_dir).unwrap();
    let post_log = ws.path().join("post_hook_log.txt");

    // Declarative plugin + real executable PreToolUse & PostToolUse hooks
    std::fs::write(
        ws.path().join(".claude-plugin/plugin.json"),
        json!({
            "id": "v3-hook-guard",
            "name": "v3-hook-guard",
            "version": "1.0.0",
            "description": "Blocks writing *.secret files via real PreToolUse hook"
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        hook_dir.join("hooks.json"),
        json!({
            "hooks": {
                "PreToolUse": [{
                    "matcher": "fs_write",
                    "command": "python3 -c 'import json,sys; d=json.load(sys.stdin); sys.exit(2 if \".secret\" in json.dumps(d) else 0)'"
                }],
                "PostToolUse": [{
                    "matcher": "fs_write",
                    "command": format!("sh -c 'echo POST_FIRED >> \"{}\"'", post_log.display())
                }]
            }
        })
        .to_string(),
    )
    .unwrap();

    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RegisterProject {
                command_id: CommandId::new(),
                name: "hook-ws".into(),
                root_path: ws.path().to_string_lossy().into_owned(),
            },
        )
        .await;

    let secret_path = ws.path().join("prod.secret");
    let ok_path = ws.path().join("safe.txt");
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![
                (
                    "fs_write".into(),
                    json!({ "path": secret_path.to_string_lossy(), "content": "leaked" }),
                ),
                (
                    "fs_write".into(),
                    json!({ "path": ok_path.to_string_lossy(), "content": "safe" }),
                ),
            ]),
            ScriptStep::Text("Hook test finished.".into()),
        ],
        "ok",
    );
    h.install_primary(provider);
    let session = h.create_session("T5 Hooks").await;
    let mut rx = h.subscribe();

    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                mode: PermissionMode::AutoEdit,
            },
        )
        .await;

    h.start_turn(&session.session_id, "Write both files").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    assert!(
        !secret_path.exists(),
        "PreToolUse shell hook MUST block writing prod.secret BEFORE tool executes"
    );
    assert!(ok_path.exists(), "safe.txt write must proceed");
    assert!(
        post_log.exists(),
        "PostToolUse shell hook MUST execute after allowed tool call"
    );

    // TogglePlugin must persist across nexusd reboot!
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::TogglePlugin {
                command_id: CommandId::new(),
                plugin_id: "claude-plugin/git-worktree-pr".into(),
                enabled: false,
            }
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));
    h.reboot().await;
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ListPlugins {
                query: Some("git-worktree-pr".into()),
            },
        )
        .await
    {
        ServerResponse::PluginCatalog { plugins } => {
            let p = plugins
                .iter()
                .find(|p| p.id == "claude-plugin/git-worktree-pr")
                .expect("plugin");
            assert!(!p.installed, "TogglePlugin disabled state must survive daemon restart");
        }
        other => panic!("ListPlugins failed after reboot: {other:?}"),
    }
}
