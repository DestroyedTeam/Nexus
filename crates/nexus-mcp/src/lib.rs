//! T2 Ecosystem: 8 in-process first-party MCP servers (including RWI Native Computer Use),
//! external MCP broker, OAuth 2.1, dual marketplaces, and 3-tier lazy tool hydration.

pub const CRATE_NAME: &str = "nexus-mcp";

pub mod broker;
pub mod builtin;
pub mod ecosystem_loader;
pub mod error;
pub mod lazy_loader;
pub mod oauth;
pub mod router;

pub use broker::{
    ExternalMcpBroker, ExternalMcpSpawnSpec, SeatbeltExecutionMode, SeatbeltProfileSpec,
    SpawnedMcpServerInfo, build_sanitized_environment, build_spawn_command_line,
    canonicalize_sbpl_path, is_pid_alive, is_process_group_alive, probe_sandbox_exec_available,
    select_test_seatbelt_mode,
};
pub use builtin::{
    ArtifactKind, ArtifactRecord, ArtifactsMcpBackend, BuiltinBackends, ComputerUseIntentRouter,
    ComputerUseMcpBackend, ComputerUsePolicyGate, ConfigExplainEntry, ConfigPatchOutcome,
    ERR_L2_COMPUTER_USE_SELF_TAMPER, GitPrMcpBackend, InMemoryArtifactsBackend,
    InMemoryComputerUseBackend, InMemoryGitPrBackend, InMemoryMarketplaceBackend,
    InMemoryMemoryBackend, InMemorySecretVaultSink, InMemorySessionBackend, InMemoryUiAutoBackend,
    LiveRwiBackend, MarketplaceMcpBackend, MemoryMcpBackend, MemoryTier, NexusArtifactsServer,
    NexusComputerUseServer, NexusConfigServer, NexusGitPrServer, NexusMarketplaceServer,
    NexusMemoryServer, NexusSessionServer, NexusUiAutoServer, RwiDiscoveryConfig,
    SERVER_ID_COMPUTER_USE, SUBSTRATE_RWI, SecretPresenceSidecar, SecretVaultSink,
    SessionMcpBackend, SupplyChainAuditReport, SupplyChainVerdict, UiAutoMcpBackend,
    classify_rwi_tool_risk, normalize_rwi_tool_name,
};
pub use ecosystem_loader::{
    DeclarativeHookSpec, EcosystemFormat, HookDecision, HookEngine, HookExecutionResult,
    HookInvocationContext, HookLifecycleEvent, MarketplaceCatalogManifest, McpServerMountDef,
    OfficialMcpRegistryServer, ParsedSkillDoc, UnifiedPluginPackage, load_plugin_directory,
    parse_dot_mcp_json, parse_hooks_json, parse_marketplace_json, parse_mcp_registry_server_json,
    parse_nexus_plugin_toml, parse_skill_markdown,
};
pub use error::{
    ERR_L2_FORBIDDEN_HARD_INTERCEPT, ERR_ORIGIN_FORBIDDEN, McpError, McpErrorEnvelope,
    constant_time_eq,
};
pub use lazy_loader::{
    CompactionEpochReport, DEFAULT_TOOL_SEARCH_LIMIT, HARD_INITIAL_TOKEN_CEILING,
    LazyToolAssembler, MAX_TOOL_SEARCH_LIMIT, TIER0_PINNED_COUNT, ToolSearchInput,
};
pub use oauth::{
    AuthorizationServerMetadata, AuthorizationUrlParams, DynamicClientRegistrationRequest,
    DynamicClientRegistrationResponse, OAuthFlowState, OAuthPkceStateMachine, OAuthTokenResponse,
    PkcePair, ProtectedResourceMetadata, build_authorization_url, compute_s256_code_challenge,
    parse_www_authenticate_resource_metadata, verify_csrf_state,
};
pub use router::{InProcessMcpRouter, InProcessMcpServer, McpCallContext, McpToolDescriptor};

#[cfg(test)]
mod tests;
