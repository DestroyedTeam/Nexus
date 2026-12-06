//! T2 Ecosystem: 10 in-process first-party MCP servers (including RWI Native Computer Use,
//! native web search/fetch, and hybrid RAG), external MCP broker, OAuth 2.1, dual marketplaces,
//! and 3-tier lazy tool hydration.

pub const CRATE_NAME: &str = "nexus-mcp";

pub mod broker;
pub mod builtin;
pub mod ecosystem_loader;
pub mod error;
pub mod lazy_loader;
pub mod oauth;
pub mod router;

pub use broker::{
    ExternalMcpBroker, ExternalMcpSpawnSpec, McpServerHealth, SeatbeltExecutionMode,
    SeatbeltProfileSpec, SpawnedMcpServerInfo, build_sanitized_environment,
    build_spawn_command_line, canonicalize_sbpl_path, is_pid_alive, is_process_group_alive,
    probe_sandbox_exec_available, resolve_program_seatbelt_read_paths, select_test_seatbelt_mode,
};
pub use builtin::{
    ArtifactKind, ArtifactRecord, ArtifactStore, ArtifactsMcpBackend, BuiltinBackends,
    ComputerUseIntentRouter, ComputerUseMcpBackend, ComputerUsePolicyGate, ConfigExplainEntry,
    ConfigPatchOutcome, DEFAULT_FETCH_MAX_BYTES, ERR_L2_COMPUTER_USE_SELF_TAMPER, GitPrMcpBackend,
    HttpWebBackend, InMemoryArtifactsBackend, InMemoryComputerUseBackend, InMemoryGitPrBackend,
    InMemoryMarketplaceBackend, InMemoryMemoryBackend, InMemoryRagBackend, InMemorySecretVaultSink,
    InMemorySessionBackend, InMemoryUiAutoBackend, LiveRwiBackend, MarketplaceMcpBackend,
    MemoryMcpBackend, MemoryTier, NexusArtifactsServer, NexusComputerUseServer, NexusConfigServer,
    NexusGitPrServer, NexusMarketplaceServer, NexusMemoryServer, NexusRagServer, NexusSessionServer,
    NexusUiAutoServer, NexusWebServer, RagMcpBackend, RwiDiscoveryConfig, SERVER_ID_COMPUTER_USE,
    SUBSTRATE_RWI, SecretPresenceSidecar, SecretVaultSink, SessionMcpBackend, SupplyChainAuditReport,
    SupplyChainVerdict, UiAutoMcpBackend, WebMcpBackend, classify_rwi_tool_call,
    classify_rwi_tool_risk, html_to_markdown, normalize_rwi_tool_name, rwi_args_hit_self_tamper,
    validate_fetch_url,
};
pub use ecosystem_loader::{
    DeclarativeHookSpec, EcosystemFormat, HookDecision, HookEngine, HookExecutionResult,
    HookInvocationContext, HookLifecycleEvent, LocalEcosystemEntry, MarketplaceCatalogManifest,
    McpServerMountDef, OfficialMcpRegistryServer, ParsedSkillDoc, UnifiedPluginPackage,
    discover_local_ecosystem, load_plugin_directory, parse_dot_mcp_json, parse_hooks_json,
    parse_marketplace_json, parse_mcp_registry_server_json, parse_nexus_plugin_toml,
    parse_skill_markdown,
};
pub use error::{
    ERR_L2_FORBIDDEN_HARD_INTERCEPT, ERR_OFFLINE_LOCKED, ERR_ORIGIN_FORBIDDEN, McpError,
    McpErrorEnvelope, constant_time_eq,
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
