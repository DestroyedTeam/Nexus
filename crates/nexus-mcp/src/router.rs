//! Zero-IPC in-process first-party MCP router (`InProcessMcpRouter`).
//!
//! Dispatches tool calls across all 10 built-in `nexus-*` MCP servers directly in-process
//! without socket framing or serialization round-trips on the hot path, while exposing
//! clean backend traits for `nexusd` (`T1`) M2 SQLite/Vault/Session wiring.

use crate::builtin::{
    ArtifactsMcpBackend, BuiltinBackends, GitPrMcpBackend, MarketplaceMcpBackend, MemoryMcpBackend,
    NexusArtifactsServer, NexusComputerUseServer, NexusConfigServer, NexusGitPrServer,
    NexusMarketplaceServer, NexusMemoryServer, NexusRagServer, NexusSessionServer, NexusUiAutoServer,
    NexusWebServer, SecretVaultSink, SessionMcpBackend, UiAutoMcpBackend,
};
use crate::error::McpError;
use async_trait::async_trait;
use nexus_types::{BenchmarkMetrics, CallerOrigin, ProjectId, SessionId};
use parking_lot::Mutex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Per-invocation security and session context resolved by `nexusd` and passed in-process
/// to every first-party MCP server call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpCallContext {
    pub session_id: SessionId,
    pub project_id: Option<ProjectId>,
    pub caller_origin: CallerOrigin,
    pub subagent_depth: u8,
    pub e2e_session_token: Option<String>,
    pub workspace_root: Option<PathBuf>,
}

impl McpCallContext {
    pub fn new(session_id: SessionId, caller_origin: CallerOrigin) -> Self {
        Self {
            session_id,
            project_id: None,
            caller_origin,
            subagent_depth: 0,
            e2e_session_token: None,
            workspace_root: None,
        }
    }

    pub fn with_project_id(mut self, project_id: ProjectId) -> Self {
        self.project_id = Some(project_id);
        self
    }

    pub fn with_subagent_depth(mut self, depth: u8) -> Self {
        self.subagent_depth = depth;
        self
    }

    pub fn with_e2e_session_token(mut self, token: impl Into<String>) -> Self {
        self.e2e_session_token = Some(token.into());
        self
    }

    pub fn with_workspace_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.workspace_root = Some(root.into());
        self
    }
}

/// Canonical tool descriptor exported by both built-in in-process and external brokered MCP servers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct McpToolDescriptor {
    pub server_id: String,
    pub tool_name: String,
    pub qualified_name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
    pub read_only: bool,
}

impl McpToolDescriptor {
    pub fn new(
        server_id: impl Into<String>,
        tool_name: impl Into<String>,
        description: impl Into<String>,
        input_schema: serde_json::Value,
        read_only: bool,
    ) -> Self {
        let server_id = server_id.into();
        let tool_name = tool_name.into();
        let qualified_name = format!("mcp__{server_id}__{tool_name}");
        Self {
            server_id,
            tool_name,
            qualified_name,
            description: description.into(),
            input_schema,
            read_only,
        }
    }
}

/// Trait implemented by all 10 first-party in-process MCP servers.
#[async_trait]
pub trait InProcessMcpServer: Send + Sync {
    fn server_id(&self) -> &str;
    fn domain_summary(&self) -> &str;
    fn tools(&self) -> Vec<McpToolDescriptor>;
    async fn call_tool(
        &self,
        ctx: &McpCallContext,
        tool_name: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, McpError>;
}

/// Zero-IPC in-process router owning the 10 built-in MCP servers (plus any additional
/// custom in-process servers) in deterministic registration order.
#[derive(Clone)]
pub struct InProcessMcpRouter {
    registration_order: Vec<String>,
    servers: BTreeMap<String, Arc<dyn InProcessMcpServer>>,
    metrics: Arc<Mutex<BenchmarkMetrics>>,
}

impl Default for InProcessMcpRouter {
    fn default() -> Self {
        Self::with_default_builtins()
    }
}

impl InProcessMcpRouter {
    pub fn new_empty() -> Self {
        Self {
            registration_order: Vec::new(),
            servers: BTreeMap::new(),
            metrics: Arc::new(Mutex::new(BenchmarkMetrics::default())),
        }
    }

    /// Constructs a router with all 10 built-in first-party MCP servers backed by working
    /// standalone in-memory reference backends.
    pub fn with_default_builtins() -> Self {
        Self::with_backends(BuiltinBackends::default())
    }

    /// Constructs a router with caller-supplied `nexusd` (`T1`) M2 backends (all 10 first-party pillars).
    pub fn with_backends(backends: BuiltinBackends) -> Self {
        let metrics = backends.metrics.clone();
        let mut router = Self {
            registration_order: Vec::with_capacity(10),
            servers: BTreeMap::new(),
            metrics: metrics.clone(),
        };

        let mut config_server =
            NexusConfigServer::with_vault_and_metrics(backends.secret_vault, metrics.clone());
        if let Some(backing) = backends.config_vault_backing {
            config_server = config_server.with_vault_backing(backing);
        }
        router.register(Arc::new(config_server));
        router.register(Arc::new(NexusMemoryServer::new(backends.memory)));
        router.register(Arc::new(NexusSessionServer::new(backends.session)));
        router.register(Arc::new(NexusGitPrServer::new(backends.git_pr)));
        router.register(Arc::new(NexusArtifactsServer::new(backends.artifacts)));
        router.register(Arc::new(NexusMarketplaceServer::new(backends.marketplace)));
        router.register(Arc::new(NexusUiAutoServer::new(backends.ui_auto)));
        router.register(Arc::new(NexusComputerUseServer::new(backends.computer_use)));
        router.register(Arc::new(NexusWebServer::new(backends.web)));
        router.register(Arc::new(NexusRagServer::new(backends.rag)));
        router
    }

    /// Builder convenience for overriding individual backends cleanly.
    pub fn builder() -> BuiltinBackends {
        BuiltinBackends::default()
    }

    pub fn register(&mut self, server: Arc<dyn InProcessMcpServer>) {
        let id = server.server_id().to_string();
        if !self.servers.contains_key(&id) {
            self.registration_order.push(id.clone());
        }
        self.servers.insert(id, server);
    }

    pub fn server(&self, server_id: &str) -> Option<&Arc<dyn InProcessMcpServer>> {
        self.servers.get(server_id)
    }

    pub fn server_ids(&self) -> Vec<&str> {
        self.registration_order.iter().map(String::as_str).collect()
    }

    pub fn server_count(&self) -> usize {
        self.servers.len()
    }

    /// Deterministic 1-line-per-domain capability directory used by Tier-1 lazy loading.
    pub fn domain_directory(&self) -> Vec<(String, String)> {
        self.registration_order
            .iter()
            .filter_map(|id| {
                self.servers
                    .get(id)
                    .map(|srv| (id.clone(), srv.domain_summary().to_string()))
            })
            .collect()
    }

    pub fn all_tools(&self) -> Vec<McpToolDescriptor> {
        let mut out = Vec::new();
        for id in &self.registration_order {
            if let Some(srv) = self.servers.get(id) {
                out.extend(srv.tools());
            }
        }
        out
    }

    pub async fn call_tool(
        &self,
        ctx: &McpCallContext,
        server_id: &str,
        tool_name: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, McpError> {
        let srv = self
            .servers
            .get(server_id)
            .ok_or_else(|| McpError::ServerNotFound(server_id.to_string()))?;
        srv.call_tool(ctx, tool_name, args).await
    }

    /// Dispatches a qualified tool name (`mcp__<server>__<tool>`, `<server>__<tool>`, or `<server>/<tool>`).
    pub async fn call_qualified(
        &self,
        ctx: &McpCallContext,
        qualified_name: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, McpError> {
        let stripped = qualified_name
            .strip_prefix("mcp__")
            .unwrap_or(qualified_name);
        let (server_id, tool_name) = stripped
            .split_once("__")
            .or_else(|| stripped.split_once('/'))
            .ok_or_else(|| McpError::InvalidArguments {
                tool_name: qualified_name.to_string(),
                message: "expected qualified name 'mcp__<server_id>__<tool_name>'".to_string(),
            })?;
        self.call_tool(ctx, server_id, tool_name, args).await
    }

    pub fn metrics_snapshot(&self) -> BenchmarkMetrics {
        self.metrics.lock().clone()
    }

    pub fn shared_metrics(&self) -> Arc<Mutex<BenchmarkMetrics>> {
        self.metrics.clone()
    }
}

/// Re-export helper trait bundle check for `nexusd` M2 dependency injection.
pub trait NexusM2BackendBundle {
    fn secret_vault(&self) -> Arc<dyn SecretVaultSink>;
    fn memory(&self) -> Arc<dyn MemoryMcpBackend>;
    fn session(&self) -> Arc<dyn SessionMcpBackend>;
    fn git_pr(&self) -> Arc<dyn GitPrMcpBackend>;
    fn artifacts(&self) -> Arc<dyn ArtifactsMcpBackend>;
    fn marketplace(&self) -> Arc<dyn MarketplaceMcpBackend>;
    fn ui_auto(&self) -> Arc<dyn UiAutoMcpBackend>;
}
