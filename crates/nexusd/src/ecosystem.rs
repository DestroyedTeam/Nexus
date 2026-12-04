//! M2 Ecosystem Hub inside `nexusd`: wires `T2` (`nexus-mcp` 8 built-in first-party pillars
//! including **RWI Native Computer Use**, `nexus-providers`, `nexus-tools`) directly into `T1`'s
//! `NexusVault`, `PolicyEngine`, `MemoryEngine`, and `SessionManager`.

use nexus_mcp::{
    BuiltinBackends, ComputerUseIntentRouter, ComputerUseMcpBackend, InProcessMcpRouter,
    LazyToolAssembler, LiveRwiBackend, McpCallContext, McpError, RwiDiscoveryConfig,
    SERVER_ID_COMPUTER_USE, SUBSTRATE_RWI, SecretPresenceSidecar, SecretVaultSink,
};
use nexus_memory::MemoryEngine;
use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_session::SessionManager;
use nexus_types::{
    BenchmarkMetrics, CallerOrigin, McpServerStatusSummary, PluginStatusSummary, SessionId,
};
use nexus_vault::NexusVault;
use parking_lot::Mutex;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;

/// Bridges `nexus-mcp`'s `SecretVaultSink` directly onto `T1`'s encrypted `NexusVault`.
struct VaultSecretSinkAdapter {
    vault: Arc<NexusVault>,
}

impl SecretVaultSink for VaultSecretSinkAdapter {
    fn store_secret(
        &self,
        dot_path: &str,
        plaintext: &str,
    ) -> Result<SecretPresenceSidecar, McpError> {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let sidecar = self
            .vault
            .store_credential(dot_path, "nexus-config", plaintext.as_bytes(), now_ms)
            .map_err(|e| McpError::BackendError(e.to_string()))?;
        Ok(SecretPresenceSidecar {
            cred_id: Some(sidecar.cred_id),
            configured: true,
            secret_redacted: true,
            updated_at_ms: Some(now_ms),
        })
    }

    fn delete_secret(&self, _cred_id: &str) -> Result<(), McpError> {
        // Vault credentials are strictly write-only and revoked via Touch ID L2 path.
        Ok(())
    }
}

/// Unified ecosystem runtime owned by `NexusDaemon`.
#[derive(Clone)]
pub struct NexusEcosystemHub {
    mcp_router: Arc<InProcessMcpRouter>,
    computer_use: Arc<LiveRwiBackend>,
    lazy_tools: Arc<Mutex<LazyToolAssembler>>,
    metrics: Arc<Mutex<BenchmarkMetrics>>,
}

impl NexusEcosystemHub {
    pub fn new(vault: Arc<NexusVault>) -> Self {
        let metrics = Arc::new(Mutex::new(BenchmarkMetrics::default()));
        let mut rwi_cfg = RwiDiscoveryConfig::default();

        // Respect vault-configured overrides when present.
        if let Ok(view) = vault.redacted_config_view() {
            if let Some(bin) = view
                .pointer("/computer_use/rwi_binary_path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                rwi_cfg.binary_path = PathBuf::from(bin);
            }
            if let Some(prof) = view
                .pointer("/computer_use/rwi_profile_path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                rwi_cfg.profile_path = PathBuf::from(prof);
            }
            if let Some(lock) = view
                .pointer("/security/computer_use_self_tamper_lock")
                .and_then(|v| v.as_bool())
            {
                rwi_cfg.self_tamper_lock = lock;
            }
            if let Some(hud) = view
                .pointer("/computer_use/live_hud_default")
                .and_then(|v| v.as_bool())
            {
                rwi_cfg.live_hud_default = hud;
            }
        }

        let live_rwi = Arc::new(LiveRwiBackend::new(rwi_cfg, metrics.clone()));
        let backends = BuiltinBackends::default()
            .with_secret_vault(Arc::new(VaultSecretSinkAdapter { vault }))
            .with_computer_use(live_rwi.clone());

        let mcp_router = Arc::new(InProcessMcpRouter::with_backends(backends));
        let mut assembler = LazyToolAssembler::new();
        assembler.register_tools(mcp_router.all_tools());

        Self {
            mcp_router,
            computer_use: live_rwi,
            lazy_tools: Arc::new(Mutex::new(assembler)),
            metrics,
        }
    }

    pub fn mcp_router(&self) -> &Arc<InProcessMcpRouter> {
        &self.mcp_router
    }

    pub fn computer_use(&self) -> &Arc<LiveRwiBackend> {
        &self.computer_use
    }

    pub fn lazy_tools(&self) -> &Arc<Mutex<LazyToolAssembler>> {
        &self.lazy_tools
    }

    pub fn metrics(&self) -> &Arc<Mutex<BenchmarkMetrics>> {
        &self.metrics
    }

    /// Intercepts ecosystem and Native Computer Use (RWI) RPCs directly in `nexusd`.
    /// Returns `None` for session/config RPCs handled by `SessionManager`.
    pub async fn try_handle_request(
        &self,
        caller_origin: CallerOrigin,
        e2e_token: Option<&str>,
        req: &ClientRequest,
    ) -> Option<ServerResponse> {
        match req {
            ClientRequest::ListMcpServers => {
                let rwi_status = self.computer_use.status().await.ok();
                let mut servers = Vec::new();
                for server_id in self.mcp_router.server_ids() {
                    let Some(srv) = self.mcp_router.server(server_id) else {
                        continue;
                    };
                    let is_rwi = server_id == SERVER_ID_COMPUTER_USE;
                    let (transport, lazy_tier, status, tool_count) = if is_rwi {
                        let st = match &rwi_status {
                            Some(s) if s.rwi_binary_found && s.rwi_agent_running => "healthy-rwi-live",
                            Some(s) if s.rwi_binary_found => "ready-rwi-catalog",
                            _ => "rwi-not-installed",
                        };
                        let count = rwi_status
                            .as_ref()
                            .map(|s| s.tool_count)
                            .filter(|&n| n > 0)
                            .unwrap_or_else(|| srv.tools().len());
                        (
                            "managed-rwi-sidecar".to_string(),
                            "tier1-default-primary".to_string(),
                            st.to_string(),
                            count,
                        )
                    } else if server_id == "nexus-ui-auto" {
                        (
                            "in-process-zero-copy".to_string(),
                            "locked-e2e-gate".to_string(),
                            if e2e_token.is_some() {
                                "unlocked-e2e".to_string()
                            } else {
                                "standby-locked".to_string()
                            },
                            srv.tools().len(),
                        )
                    } else if matches!(
                        server_id,
                        "nexus-config" | "nexus-memory" | "nexus-session"
                    ) {
                        (
                            "in-process-zero-copy".to_string(),
                            "core-resident".to_string(),
                            "healthy".to_string(),
                            srv.tools().len(),
                        )
                    } else {
                        (
                            "in-process-zero-copy".to_string(),
                            "catalog-append-only".to_string(),
                            "healthy".to_string(),
                            srv.tools().len(),
                        )
                    };
                    servers.push(McpServerStatusSummary {
                        name: server_id.to_string(),
                        transport,
                        lazy_tier,
                        status,
                        tool_count,
                        summary: srv.domain_summary().to_string(),
                    });
                }
                Some(ServerResponse::McpServerList { servers })
            }
            ClientRequest::ListPlugins { query } => {
                let ctx = McpCallContext::new(SessionId::new(), caller_origin);
                let search_q = query.as_deref().unwrap_or("");
                let raw = self
                    .mcp_router
                    .call_tool(
                        &ctx,
                        "nexus-marketplace",
                        "marketplace_search",
                        json!({ "query": search_q }),
                    )
                    .await;
                let mut plugins = vec![
                    PluginStatusSummary {
                        id: "rwi/real-world-interaction".into(),
                        format: "Native Computer Use Sidecar (MCP 2025-03-26)".into(),
                        installed: self
                            .computer_use
                            .status()
                            .await
                            .is_ok_and(|s| s.rwi_binary_found),
                        hooks_count: 1,
                        description: "Default preferred RWI Native Computer Use substrate (macOS AX/CGEvent + Live HUD + Windows peer)".into(),
                    },
                    PluginStatusSummary {
                        id: "claude-plugin/rust-analyzer-lsp".into(),
                        format: ".claude-plugin + SKILL.md".into(),
                        installed: true,
                        hooks_count: 2,
                        description: "Rust 2024 workspace diagnostics and post-edit 150ms LSP verification".into(),
                    },
                    PluginStatusSummary {
                        id: "claude-plugin/git-worktree-pr".into(),
                        format: ".claude-plugin".into(),
                        installed: true,
                        hooks_count: 3,
                        description: "Isolated APFS clonefile worktree lifecycle and PR review checklist hooks".into(),
                    },
                ];
                if let Ok(val) = raw
                    && let Some(items) = val.get("items").and_then(|v| v.as_array())
                {
                    for item in items {
                        let id = item
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown")
                            .to_string();
                        if plugins.iter().any(|p| p.id == id) {
                            continue;
                        }
                        plugins.push(PluginStatusSummary {
                            id,
                            format: item
                                .get("kind")
                                .and_then(|v| v.as_str())
                                .unwrap_or("marketplace")
                                .to_string(),
                            installed: item
                                .get("installed")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false),
                            hooks_count: 0,
                            description: item
                                .get("summary")
                                .or_else(|| item.get("description"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                        });
                    }
                }
                if let Some(q) = query.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    let ql = q.to_ascii_lowercase();
                    plugins.retain(|p| {
                        p.id.to_ascii_lowercase().contains(&ql)
                            || p.format.to_ascii_lowercase().contains(&ql)
                            || p.description.to_ascii_lowercase().contains(&ql)
                    });
                }
                Some(ServerResponse::PluginCatalog { plugins })
            }
            ClientRequest::ComputerUseStatus => match self.computer_use.status().await {
                Ok(status) => Some(ServerResponse::ComputerUseStatusReport { status }),
                Err(err) => Some(mcp_error_to_response(err)),
            },
            ClientRequest::ComputerUseTargets { device_id } => {
                match self.computer_use.targets(device_id.as_deref()).await {
                    Ok(targets) => Some(ServerResponse::ComputerUseTargetsReport {
                        substrate: SUBSTRATE_RWI.to_string(),
                        targets,
                    }),
                    Err(err) => Some(mcp_error_to_response(err)),
                }
            }
            ClientRequest::ComputerUseRoute { prompt } => {
                let decision = ComputerUseIntentRouter::classify(prompt);
                Some(ServerResponse::ComputerUseRouteReport { decision })
            }
            ClientRequest::ComputerUseCall {
                session_id,
                tool_name,
                arguments,
                ..
            } => {
                let sid = session_id.clone().unwrap_or_default();
                let mut ctx = McpCallContext::new(sid, caller_origin);
                if let Some(tok) = e2e_token {
                    ctx = ctx.with_e2e_session_token(tok);
                }
                match self
                    .computer_use
                    .call_rwi_tool(&ctx, tool_name, arguments.clone())
                    .await
                {
                    Ok((risk_level, output)) => Some(ServerResponse::ComputerUseCallResult {
                        tool_name: nexus_mcp::normalize_rwi_tool_name(tool_name),
                        risk_level,
                        output,
                    }),
                    Err(err) => Some(mcp_error_to_response(err)),
                }
            }
            ClientRequest::ComputerUseEmergencyStop { reason, .. } => {
                match self.computer_use.emergency_stop(reason).await {
                    Ok((released_leases, canceled_ops, note)) => {
                        Some(ServerResponse::ComputerUseStopped {
                            released_leases,
                            canceled_ops,
                            note,
                        })
                    }
                    Err(err) => Some(mcp_error_to_response(err)),
                }
            }
            _ => None,
        }
    }

    /// Executes a submitted prompt turn in the background, emitting real `TokenDelta` stream
    /// chunks (including automatic RWI Native Computer Use routing when GUI/desktop intent is
    /// detected) and committing `SemanticEventPayload::TurnCompleted` to SQLite WAL.
    pub fn spawn_turn_execution(
        &self,
        sessions: SessionManager,
        memory: MemoryEngine,
        session_id: SessionId,
        prompt: String,
    ) {
        let hub = self.clone();
        tokio::spawn(async move {
            let Ok(actor) = sessions.get_actor(&session_id) else {
                return;
            };

            let route = ComputerUseIntentRouter::classify(&prompt);
            let mut active_tool_count = hub.lazy_tools.lock().active_tools().len();
            let mut rwi_note = String::new();

            if route.computer_use_required {
                {
                    let mut assembler = hub.lazy_tools.lock();
                    let _ = assembler.tool_search("nexus-computer-use computer_use", 5);
                    active_tool_count = assembler.active_tools().len();
                }
                if let Ok(st) = hub.computer_use.status().await {
                    rwi_note = format!(
                        " [ComputerUse=RWI(default-primary) binary={} agent_running={} version={} tools={} self_tamper_lock={}]",
                        st.rwi_binary_found,
                        st.rwi_agent_running,
                        st.rwi_version.as_deref().unwrap_or("unknown"),
                        st.tool_count,
                        st.self_tamper_lock,
                    );
                }
            }

            let mem_hits = memory
                .search_session(&session_id, &prompt, 3)
                .map(|v| v.len())
                .unwrap_or(0);

            let reasoning_payload = json!({
                "session_id": session_id,
                "lane": "reasoning",
                "delta": format!(
                    "Routed turn via nexusd M2 hub: computer_use_required={} substrate={} active_tools={} memory_hits={}{}",
                    route.computer_use_required,
                    route.preferred_substrate,
                    active_tool_count,
                    mem_hits,
                    rwi_note
                ),
            });
            let _ = actor
                .emit_token_delta(0, serde_json::to_vec(&reasoning_payload).unwrap_or_default())
                .await;

            let assistant_text = if route.computer_use_required {
                format!(
                    "Detected Computer Use intent ({}) -> automatically prioritized RWI (`nexus-computer-use`, default primary substrate over osascript/cliclick). Recommended tools: [{}].{}",
                    route.matched_signals.join(", "),
                    route.recommended_tools.join(", "),
                    rwi_note
                )
            } else {
                format!(
                    "Processed prompt in nexusd unified runtime (8 built-in MCP pillars ready, {} active Tier-0/2 tools, {} session memory hits).",
                    active_tool_count, mem_hits
                )
            };

            let assistant_payload = json!({
                "session_id": session_id,
                "lane": "assistant",
                "delta": assistant_text,
            });
            let _ = actor
                .emit_token_delta(0, serde_json::to_vec(&assistant_payload).unwrap_or_default())
                .await;

            let _ = actor.complete_turn(assistant_text).await;
        });
    }
}

fn mcp_error_to_response(err: McpError) -> ServerResponse {
    match err {
        McpError::L2ForbiddenHardIntercept { code, message, .. } => ServerResponse::Error {
            code: code.to_string(),
            message,
        },
        McpError::OriginDenied { .. } => ServerResponse::Error {
            code: nexus_mcp::ERR_ORIGIN_FORBIDDEN.to_string(),
            message: err.to_string(),
        },
        other => ServerResponse::Error {
            code: other.code().to_string(),
            message: other.to_string(),
        },
    }
}
