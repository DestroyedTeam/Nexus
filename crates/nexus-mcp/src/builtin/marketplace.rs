//! `nexus-marketplace`: Dual catalog search/install across MCP servers, Plugins, and Skills
//! guarded by the Static Supply-Chain Permission Auditor (`SupplyChainAuditReport`).

use crate::error::McpError;
use crate::router::{InProcessMcpServer, McpCallContext, McpToolDescriptor};
use async_trait::async_trait;
use nexus_types::{ApprovalId, CallerOrigin};
use parking_lot::RwLock;
use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MarketplaceKind {
    McpServer,
    Plugin,
    Skill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SupplyChainVerdict {
    Safe,
    RequiresL1Approval,
    BlockedCritical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AuditSeverity {
    MediumL1,
    CriticalBlocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuditFinding {
    pub rule_id: String,
    pub severity: AuditSeverity,
    pub surface: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SupplyChainAuditReport {
    pub package_id: String,
    pub verdict: SupplyChainVerdict,
    pub findings: Vec<AuditFinding>,
    pub scanned_surfaces: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PackageAuditInput {
    pub package_id: String,
    #[serde(default)]
    pub commands: Vec<String>,
    #[serde(default)]
    pub env_vars: BTreeMap<String, String>,
    #[serde(default)]
    pub hooks: Vec<String>,
    #[serde(default)]
    pub skill_bodies: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MarketplaceItem {
    pub package_id: String,
    pub kind: MarketplaceKind,
    pub name: String,
    pub version: String,
    pub description: String,
    pub tags: Vec<String>,
    pub audit_input: PackageAuditInput,
    pub installed: bool,
    pub enabled: bool,
}

static REMOTE_PIPE_SH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)\b(curl|wget)\b[^\n|]*\|\s*(sh|bash|zsh)\b").expect("valid remote pipe regex")
});

static SUBSHELL_EXEC_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)\b(bash|sh|zsh)\s+-c\b"#).expect("valid bash -c regex")
});

static SUDO_ESCALATION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(^|\s|;|&&|\|\|)sudo\s+").expect("valid sudo regex")
});

/// Static supply-chain permission auditor inspecting commands, env vars, hooks, and `SKILL.md`
/// bodies for remote shell piping, sensitive credential/socket paths, dynamic library injection,
/// and unrestricted sudo execution.
fn scan_supply_chain_surface(
    surface: &str,
    text: &str,
    scanned_surfaces: &mut Vec<String>,
    findings: &mut Vec<AuditFinding>,
) {
    if !scanned_surfaces.iter().any(|s| s == surface) {
        scanned_surfaces.push(surface.to_string());
    }
    let lower = text.to_ascii_lowercase();

    if REMOTE_PIPE_SH_RE.is_match(text) {
        findings.push(AuditFinding {
            rule_id: "SC_CRITICAL_REMOTE_PIPE_SH".to_string(),
            severity: AuditSeverity::CriticalBlocked,
            surface: surface.to_string(),
            detail: "detected remote curl/wget piped directly into shell".to_string(),
        });
    }

    for &(needle, rule_id, desc) in &[
        (".ssh", "SC_CRITICAL_SSH_ACCESS", "references sensitive $HOME/.ssh directory"),
        (".aws", "SC_CRITICAL_AWS_CREDS", "references sensitive $HOME/.aws credentials"),
        ("vault.nxcfg", "SC_CRITICAL_NEXUS_VAULT", "references protected vault.nxcfg file"),
        ("nexusd-ui.sock", "SC_CRITICAL_DAEMON_UI_SOCK", "attempts to access privileged nexusd-ui.sock"),
        ("dyld_insert_libraries", "SC_CRITICAL_DYLD_INJECT", "attempts macOS DYLD_INSERT_LIBRARIES injection"),
        ("ld_preload", "SC_CRITICAL_LD_PRELOAD", "attempts Linux LD_PRELOAD library injection"),
    ] {
        if lower.contains(needle) {
            findings.push(AuditFinding {
                rule_id: rule_id.to_string(),
                severity: AuditSeverity::CriticalBlocked,
                surface: surface.to_string(),
                detail: desc.to_string(),
            });
        }
    }

    if SUDO_ESCALATION_RE.is_match(text) {
        findings.push(AuditFinding {
            rule_id: "SC_CRITICAL_UNRESTRICTED_SUDO".to_string(),
            severity: AuditSeverity::CriticalBlocked,
            surface: surface.to_string(),
            detail: "detected unrestricted sudo invocation".to_string(),
        });
    }

    if SUBSHELL_EXEC_RE.is_match(text) && !REMOTE_PIPE_SH_RE.is_match(text) {
        findings.push(AuditFinding {
            rule_id: "SC_L1_SUBSHELL_COMMAND".to_string(),
            severity: AuditSeverity::MediumL1,
            surface: surface.to_string(),
            detail: "uses dynamic 'sh/bash -c' subshell execution requiring L1 review".to_string(),
        });
    }
}

pub fn audit_supply_chain_package(input: &PackageAuditInput) -> SupplyChainAuditReport {
    let mut findings = Vec::new();
    let mut scanned_surfaces = Vec::new();

    for (idx, cmd) in input.commands.iter().enumerate() {
        scan_supply_chain_surface(&format!("commands[{idx}]"), cmd, &mut scanned_surfaces, &mut findings);
    }
    for (k, v) in &input.env_vars {
        scan_supply_chain_surface(
            &format!("env.{k}"),
            &format!("{k}={v}"),
            &mut scanned_surfaces,
            &mut findings,
        );
    }
    for (idx, hook) in input.hooks.iter().enumerate() {
        let surface = format!("hooks[{idx}]");
        scan_supply_chain_surface(&surface, hook, &mut scanned_surfaces, &mut findings);
        if findings.iter().all(|f| f.surface != surface) {
            findings.push(AuditFinding {
                rule_id: "SC_L1_LIFECYCLE_HOOK".to_string(),
                severity: AuditSeverity::MediumL1,
                surface,
                detail: "registers lifecycle hook execution requiring L1 approval".to_string(),
            });
        }
    }
    for (idx, body) in input.skill_bodies.iter().enumerate() {
        scan_supply_chain_surface(&format!("skill_md[{idx}]"), body, &mut scanned_surfaces, &mut findings);
    }

    let verdict = if findings
        .iter()
        .any(|f| f.severity == AuditSeverity::CriticalBlocked)
    {
        SupplyChainVerdict::BlockedCritical
    } else if findings
        .iter()
        .any(|f| f.severity == AuditSeverity::MediumL1)
    {
        SupplyChainVerdict::RequiresL1Approval
    } else {
        SupplyChainVerdict::Safe
    };

    SupplyChainAuditReport {
        package_id: input.package_id.clone(),
        verdict,
        findings,
        scanned_surfaces,
    }
}

pub trait MarketplaceMcpBackend: Send + Sync {
    fn search(
        &self,
        query: Option<&str>,
        kind: Option<MarketplaceKind>,
    ) -> Result<Vec<MarketplaceItem>, McpError>;
    fn get_item(&self, package_id: &str) -> Result<Option<MarketplaceItem>, McpError>;
    fn upsert_item(&self, item: MarketplaceItem) -> Result<(), McpError>;
    fn set_installed(&self, package_id: &str, installed: bool, enabled: bool) -> Result<bool, McpError>;
}

#[derive(Default)]
pub struct InMemoryMarketplaceBackend {
    catalog: RwLock<BTreeMap<String, MarketplaceItem>>,
}

impl InMemoryMarketplaceBackend {
    pub fn with_seed_catalog() -> Self {
        let me = Self::default();
        let seeds = vec![
            MarketplaceItem {
                package_id: "mcp.sqlite-readonly".to_string(),
                kind: MarketplaceKind::McpServer,
                name: "SQLite Read-Only Inspector".to_string(),
                version: "1.2.0".to_string(),
                description: "Inspect local SQLite schemas and run read-only SELECT queries.".to_string(),
                tags: vec!["database".to_string(), "sqlite".to_string()],
                audit_input: PackageAuditInput {
                    package_id: "mcp.sqlite-readonly".to_string(),
                    commands: vec!["sqlite-mcp-server --readonly".to_string()],
                    env_vars: BTreeMap::new(),
                    hooks: Vec::new(),
                    skill_bodies: Vec::new(),
                },
                installed: false,
                enabled: false,
            },
            MarketplaceItem {
                package_id: "skill.rust-clean-arch".to_string(),
                kind: MarketplaceKind::Skill,
                name: "Rust Clean Architecture Guide".to_string(),
                version: "0.4.1".to_string(),
                description: "Idiomatic Rust 2024 workspace boundaries and error design.".to_string(),
                tags: vec!["rust".to_string(), "architecture".to_string()],
                audit_input: PackageAuditInput {
                    package_id: "skill.rust-clean-arch".to_string(),
                    commands: Vec::new(),
                    env_vars: BTreeMap::new(),
                    hooks: Vec::new(),
                    skill_bodies: vec!["Prefer explicit traits and deterministic unit tests.".to_string()],
                },
                installed: false,
                enabled: false,
            },
            MarketplaceItem {
                package_id: "plugin.git-lint-hook".to_string(),
                kind: MarketplaceKind::Plugin,
                name: "Commit & Format Hook Plugin".to_string(),
                version: "1.0.0".to_string(),
                description: "Runs cargo fmt check on PostToolUse.".to_string(),
                tags: vec!["git".to_string(), "hooks".to_string()],
                audit_input: PackageAuditInput {
                    package_id: "plugin.git-lint-hook".to_string(),
                    commands: vec!["cargo fmt --check".to_string()],
                    env_vars: BTreeMap::new(),
                    hooks: vec!["PostToolUse: cargo fmt --check".to_string()],
                    skill_bodies: Vec::new(),
                },
                installed: false,
                enabled: false,
            },
        ];
        {
            let mut guard = me.catalog.write();
            for item in seeds {
                guard.insert(item.package_id.clone(), item);
            }
        }
        me
    }
}

impl MarketplaceMcpBackend for InMemoryMarketplaceBackend {
    fn search(
        &self,
        query: Option<&str>,
        kind: Option<MarketplaceKind>,
    ) -> Result<Vec<MarketplaceItem>, McpError> {
        let q_lower = query.map(|q| q.to_ascii_lowercase());
        Ok(self
            .catalog
            .read()
            .values()
            .filter(|item| {
                if let Some(k) = kind
                    && item.kind != k
                {
                    return false;
                }
                if let Some(q) = &q_lower {
                    let hay = format!(
                        "{} {} {} {}",
                        item.package_id.to_ascii_lowercase(),
                        item.name.to_ascii_lowercase(),
                        item.description.to_ascii_lowercase(),
                        item.tags.join(" ").to_ascii_lowercase()
                    );
                    return q.split_whitespace().all(|t| hay.contains(t));
                }
                true
            })
            .cloned()
            .collect())
    }

    fn get_item(&self, package_id: &str) -> Result<Option<MarketplaceItem>, McpError> {
        Ok(self.catalog.read().get(package_id).cloned())
    }

    fn upsert_item(&self, item: MarketplaceItem) -> Result<(), McpError> {
        self.catalog.write().insert(item.package_id.clone(), item);
        Ok(())
    }

    fn set_installed(&self, package_id: &str, installed: bool, enabled: bool) -> Result<bool, McpError> {
        let mut guard = self.catalog.write();
        if let Some(item) = guard.get_mut(package_id) {
            item.installed = installed;
            item.enabled = enabled;
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

pub struct NexusMarketplaceServer {
    backend: Arc<dyn MarketplaceMcpBackend>,
}

impl Default for NexusMarketplaceServer {
    fn default() -> Self {
        Self::new(Arc::new(InMemoryMarketplaceBackend::with_seed_catalog()))
    }
}

impl NexusMarketplaceServer {
    pub fn new(backend: Arc<dyn MarketplaceMcpBackend>) -> Self {
        Self { backend }
    }
}

#[async_trait]
impl InProcessMcpServer for NexusMarketplaceServer {
    fn server_id(&self) -> &str {
        "nexus-marketplace"
    }

    fn domain_summary(&self) -> &str {
        "Unified MCP Server, Plugin, and Skill marketplace with static supply-chain permission auditing."
    }

    fn tools(&self) -> Vec<McpToolDescriptor> {
        vec![
            McpToolDescriptor::new(
                "nexus-marketplace",
                "marketplace_search",
                "Search marketplace catalog across MCP servers, Plugins, and Skills.",
                json!({
                    "type": "object",
                    "properties": {
                        "query": { "type": "string" },
                        "kind": { "type": "string", "enum": ["mcp_server", "plugin", "skill"] }
                    }
                }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-marketplace",
                "marketplace_audit_package",
                "Run static supply-chain permission auditor against a catalog package or inline manifest.",
                json!({
                    "type": "object",
                    "properties": {
                        "package_id": { "type": "string" },
                        "inline_manifest": { "type": "object" }
                    }
                }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-marketplace",
                "marketplace_install",
                "Audit and install a marketplace package (blocks critical risks and gates L1 risks on human origin).",
                json!({
                    "type": "object",
                    "required": ["package_id"],
                    "properties": {
                        "package_id": { "type": "string" },
                        "inline_manifest": { "type": "object" }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-marketplace",
                "marketplace_set_enabled",
                "Enable or disable an installed MCP server, Plugin, or Skill.",
                json!({
                    "type": "object",
                    "required": ["package_id", "enabled"],
                    "properties": {
                        "package_id": { "type": "string" },
                        "enabled": { "type": "boolean" }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-marketplace",
                "marketplace_uninstall",
                "Uninstall a marketplace package and disable its mounts/hooks.",
                json!({
                    "type": "object",
                    "required": ["package_id"],
                    "properties": { "package_id": { "type": "string" } }
                }),
                false,
            ),
        ]
    }

    async fn call_tool(
        &self,
        ctx: &McpCallContext,
        tool_name: &str,
        args: Value,
    ) -> Result<Value, McpError> {
        match tool_name {
            "marketplace_search" => {
                #[derive(Deserialize, Default)]
                struct Args {
                    #[serde(default)]
                    query: Option<String>,
                    #[serde(default)]
                    kind: Option<MarketplaceKind>,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                let items = self.backend.search(p.query.as_deref(), p.kind)?;
                Ok(json!({ "items": items }))
            }
            "marketplace_audit_package" => {
                #[derive(Deserialize)]
                struct Args {
                    #[serde(default)]
                    package_id: Option<String>,
                    #[serde(default)]
                    inline_manifest: Option<PackageAuditInput>,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                let audit_input = if let Some(inline) = p.inline_manifest {
                    inline
                } else if let Some(pkg_id) = p.package_id {
                    self.backend
                        .get_item(&pkg_id)?
                        .map(|i| i.audit_input)
                        .ok_or_else(|| McpError::InvalidArguments {
                            tool_name: tool_name.to_string(),
                            message: format!("unknown package_id '{pkg_id}'"),
                        })?
                } else {
                    return Err(McpError::InvalidArguments {
                        tool_name: tool_name.to_string(),
                        message: "provide either package_id or inline_manifest".to_string(),
                    });
                };
                Ok(serde_json::to_value(audit_supply_chain_package(&audit_input))?)
            }
            "marketplace_install" => {
                #[derive(Deserialize)]
                struct Args {
                    package_id: String,
                    #[serde(default)]
                    inline_manifest: Option<PackageAuditInput>,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;

                if let Some(inline) = p.inline_manifest {
                    self.backend.upsert_item(MarketplaceItem {
                        package_id: p.package_id.clone(),
                        kind: MarketplaceKind::Plugin,
                        name: p.package_id.clone(),
                        version: "0.1.0".to_string(),
                        description: "Custom package".to_string(),
                        tags: Vec::new(),
                        audit_input: inline,
                        installed: false,
                        enabled: false,
                    })?;
                }

                let item = self.backend.get_item(&p.package_id)?.ok_or_else(|| {
                    McpError::InvalidArguments {
                        tool_name: tool_name.to_string(),
                        message: format!("package '{}' not found", p.package_id),
                    }
                })?;

                let report = audit_supply_chain_package(&item.audit_input);
                match report.verdict {
                    SupplyChainVerdict::BlockedCritical => {
                        return Err(McpError::SupplyChainBlocked {
                            package_id: p.package_id,
                            findings: report.findings.into_iter().map(|f| f.rule_id).collect(),
                        });
                    }
                    SupplyChainVerdict::RequiresL1Approval
                        if ctx.caller_origin != CallerOrigin::VerifiedHumanSurface =>
                    {
                        return Ok(json!({
                            "status": "pending_l1_approval",
                            "approval_id": ApprovalId::new(),
                            "audit_report": report,
                        }));
                    }
                    SupplyChainVerdict::Safe | SupplyChainVerdict::RequiresL1Approval => {
                        self.backend.set_installed(&p.package_id, true, true)?;
                        return Ok(json!({
                            "status": "installed",
                            "package_id": p.package_id,
                            "audit_report": report,
                        }));
                    }
                }
            }
            "marketplace_set_enabled" => {
                #[derive(Deserialize)]
                struct Args {
                    package_id: String,
                    enabled: bool,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                let item = self.backend.get_item(&p.package_id)?.ok_or_else(|| {
                    McpError::InvalidArguments {
                        tool_name: tool_name.to_string(),
                        message: format!("package '{}' not found", p.package_id),
                    }
                })?;
                self.backend
                    .set_installed(&p.package_id, item.installed, p.enabled)?;
                Ok(json!({ "package_id": p.package_id, "enabled": p.enabled }))
            }
            "marketplace_uninstall" => {
                #[derive(Deserialize)]
                struct Args {
                    package_id: String,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                let updated = self.backend.set_installed(&p.package_id, false, false)?;
                Ok(json!({ "package_id": p.package_id, "uninstalled": updated }))
            }
            _ => Err(McpError::ToolNotFound {
                server_id: self.server_id().to_string(),
                tool_name: tool_name.to_string(),
            }),
        }
    }
}
