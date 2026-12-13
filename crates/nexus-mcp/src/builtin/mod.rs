//! Built-in first-party in-process MCP servers (`nexus-config`, `nexus-memory`, `nexus-session`,
//! `nexus-git-pr`, `nexus-artifacts`, `nexus-marketplace`, `nexus-ui-auto`, `nexus-computer-use`,
//! `nexus-web`, `nexus-rag`).

pub mod artifacts;
pub mod computer_use;
pub mod config;
pub mod git_pr;
pub mod marketplace;
pub mod memory;
pub mod rag;
pub mod session;
pub mod ui_auto;
pub mod web;

pub use artifacts::{
    ArtifactKind, ArtifactRecord, ArtifactStore, ArtifactsMcpBackend, ControlledPreviewTab,
    InMemoryArtifactsBackend, NexusArtifactsServer, validate_self_contained_html_card,
};
pub use computer_use::{
    ComputerUseIntentRouter, ComputerUseMcpBackend, ComputerUsePolicyGate,
    ERR_L2_COMPUTER_USE_SELF_TAMPER, InMemoryComputerUseBackend, LiveRwiBackend,
    NexusComputerUseServer, RwiDiscoveryConfig, SERVER_ID_COMPUTER_USE, SUBSTRATE_RWI,
    classify_rwi_tool_call, classify_rwi_tool_risk, normalize_rwi_tool_name,
    rwi_args_hit_self_tamper,
};
pub use config::{
    ConfigExplainEntry, ConfigPatchOutcome, ConfigVaultBacking, InMemorySecretVaultSink,
    NexusConfigServer, SecretPresenceSidecar, SecretVaultSink, TamperAuditAlert,
};
pub use git_pr::{
    GitPrMcpBackend, GitStatusSummary, GitTurnSnapshot, InMemoryGitPrBackend, NexusGitPrServer,
    PrChecksAndReviews, PrReviewReplyReceipt, WorktreeInfo,
};
pub use marketplace::{
    AuditFinding, AuditSeverity, InMemoryMarketplaceBackend, MarketplaceItem, MarketplaceKind,
    MarketplaceMcpBackend, NexusMarketplaceServer, PackageAuditInput, SupplyChainAuditReport,
    SupplyChainVerdict, audit_supply_chain_package,
};
pub use memory::{
    InMemoryMemoryBackend, MemoryMcpBackend, MemoryProposalInput, MemoryProposalResult,
    MemoryRecallResult, MemoryTier, NexusMemoryServer, TieredMemoryEntry, scan_memory_poisoning,
};
pub use rag::{InMemoryRagBackend, NexusRagServer, RagMcpBackend};
pub use session::{
    InMemorySessionBackend, MAX_CONTEXT_SLICE_TOKENS, MAX_INLINE_RESULT_TOKENS,
    MAX_SUBAGENT_DEPTH, NexusSessionServer, SessionHandoffRecord, SessionMailboxMessage,
    SessionMcpBackend, estimate_json_tokens,
};
pub use ui_auto::{
    InMemoryUiAutoBackend, NexusUiAutoServer, TriAlignmentReport, UiActionCommand, UiActionReceipt,
    UiAutoMcpBackend, WorkbenchUiState,
};
pub use web::{
    DEFAULT_FETCH_MAX_BYTES, HttpWebBackend, NexusWebServer, WebMcpBackend, html_to_markdown,
    validate_fetch_url,
};

use nexus_types::BenchmarkMetrics;
use parking_lot::Mutex;
use std::sync::Arc;

/// Pluggable backend bundle allowing `nexusd` (`T1`) to wire SQLite, Vault, Git, RWI Computer Use,
/// web search/fetch, hybrid RAG, and UI state into all 10 first-party in-process MCP servers at M2
/// while defaulting to standalone in-memory implementations for deterministic tests.
#[derive(Clone)]
pub struct BuiltinBackends {
    pub secret_vault: Arc<dyn SecretVaultSink>,
    pub config_vault_backing: Option<Arc<dyn ConfigVaultBacking>>,
    pub memory: Arc<dyn MemoryMcpBackend>,
    pub session: Arc<dyn SessionMcpBackend>,
    pub git_pr: Arc<dyn GitPrMcpBackend>,
    pub artifacts: Arc<dyn ArtifactsMcpBackend>,
    pub marketplace: Arc<dyn MarketplaceMcpBackend>,
    pub ui_auto: Arc<dyn UiAutoMcpBackend>,
    pub computer_use: Arc<dyn ComputerUseMcpBackend>,
    pub web: Arc<dyn WebMcpBackend>,
    pub rag: Arc<dyn RagMcpBackend>,
    pub metrics: Arc<Mutex<BenchmarkMetrics>>,
}

impl Default for BuiltinBackends {
    fn default() -> Self {
        let metrics = Arc::new(Mutex::new(BenchmarkMetrics::default()));
        Self {
            secret_vault: Arc::new(InMemorySecretVaultSink::new()),
            config_vault_backing: None,
            memory: Arc::new(InMemoryMemoryBackend::new()),
            session: Arc::new(InMemorySessionBackend::new()),
            git_pr: Arc::new(InMemoryGitPrBackend::new()),
            artifacts: Arc::new(InMemoryArtifactsBackend::new()),
            marketplace: Arc::new(InMemoryMarketplaceBackend::with_seed_catalog()),
            ui_auto: Arc::new(InMemoryUiAutoBackend::new_locked()),
            computer_use: Arc::new(InMemoryComputerUseBackend::new(metrics.clone())),
            web: Arc::new(HttpWebBackend::new()),
            rag: Arc::new(InMemoryRagBackend::new()),
            metrics,
        }
    }
}

impl BuiltinBackends {
    pub fn with_secret_vault(mut self, sink: Arc<dyn SecretVaultSink>) -> Self {
        self.secret_vault = sink;
        self
    }

    pub fn with_config_vault_backing(
        mut self,
        backing: Arc<dyn ConfigVaultBacking>,
    ) -> Self {
        self.config_vault_backing = Some(backing);
        self
    }

    pub fn with_memory(mut self, memory: Arc<dyn MemoryMcpBackend>) -> Self {
        self.memory = memory;
        self
    }

    pub fn with_session(mut self, session: Arc<dyn SessionMcpBackend>) -> Self {
        self.session = session;
        self
    }

    pub fn with_git_pr(mut self, git_pr: Arc<dyn GitPrMcpBackend>) -> Self {
        self.git_pr = git_pr;
        self
    }

    pub fn with_artifacts(mut self, artifacts: Arc<dyn ArtifactsMcpBackend>) -> Self {
        self.artifacts = artifacts;
        self
    }

    pub fn with_marketplace(mut self, marketplace: Arc<dyn MarketplaceMcpBackend>) -> Self {
        self.marketplace = marketplace;
        self
    }

    pub fn with_ui_auto(mut self, ui_auto: Arc<dyn UiAutoMcpBackend>) -> Self {
        self.ui_auto = ui_auto;
        self
    }

    pub fn with_computer_use(mut self, computer_use: Arc<dyn ComputerUseMcpBackend>) -> Self {
        self.computer_use = computer_use;
        self
    }

    pub fn with_web(mut self, web: Arc<dyn WebMcpBackend>) -> Self {
        self.web = web;
        self
    }

    pub fn with_rag(mut self, rag: Arc<dyn RagMcpBackend>) -> Self {
        self.rag = rag;
        self
    }
}
