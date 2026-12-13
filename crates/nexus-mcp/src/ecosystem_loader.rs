//! Unified Plugin / Skill / MCP Registry Loader + 10-event Lifecycle Hook Engine.
//!
//! Natively parses:
//! 1. `.nexus-plugin` (`nexus-plugin.toml` or `plugin.json`)
//! 2. `.claude-plugin` (`.claude-plugin/plugin.json` + `skills/*/SKILL.md` + `hooks/hooks.json` + `.mcp.json`)
//! 3. `.codex-plugin` (`.codex-plugin/plugin.json` + optional `skills/*/SKILL.md` + `.mcp.json`)
//! 4. `marketplace.json` (multi-package catalog)
//! 5. `SKILL.md` (YAML frontmatter `--- ... ---` via `serde_yaml_ng` + Markdown body)
//! 6. Official MCP Registry `server.json`

use crate::error::McpError;
use nexus_types::PluginStatusSummary;
use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// All 10 canonical lifecycle hook events supported across `.nexus-plugin`, `.claude-plugin`,
/// and `.codex-plugin` packages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
pub enum HookLifecycleEvent {
    #[serde(alias = "session_start")]
    SessionStart,
    #[serde(alias = "session_end")]
    SessionEnd,
    #[serde(alias = "user_prompt_submit")]
    UserPromptSubmit,
    #[serde(alias = "pre_tool_use")]
    PreToolUse,
    #[serde(alias = "post_tool_use")]
    PostToolUse,
    #[serde(alias = "post_tool_use_failure")]
    PostToolUseFailure,
    #[serde(alias = "subagent_start")]
    SubagentStart,
    #[serde(alias = "subagent_stop")]
    SubagentStop,
    #[serde(alias = "pre_compact")]
    PreCompact,
    #[serde(alias = "stop")]
    Stop,
}

impl HookLifecycleEvent {
    pub const ALL: [Self; 10] = [
        Self::SessionStart,
        Self::SessionEnd,
        Self::UserPromptSubmit,
        Self::PreToolUse,
        Self::PostToolUse,
        Self::PostToolUseFailure,
        Self::SubagentStart,
        Self::SubagentStop,
        Self::PreCompact,
        Self::Stop,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ParsedSkillDoc {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
    pub instructions_markdown: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct McpServerMountDef {
    pub server_id: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub url: Option<String>,
}

/// Official MCP Registry `server.json` manifest representation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OfficialMcpRegistryServer {
    pub name: String,
    pub description: String,
    pub version: String,
    #[serde(default)]
    pub repository: Option<McpRegistryRepo>,
    #[serde(default)]
    pub packages: Vec<McpRegistryPackageEntry>,
    #[serde(default)]
    pub remotes: Vec<McpRegistryRemoteEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct McpRegistryRepo {
    pub url: String,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct McpRegistryPackageEntry {
    pub registry_name: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub runtime_hint: Option<String>,
    #[serde(default)]
    pub runtime_arguments: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct McpRegistryRemoteEntry {
    pub transport_type: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeclarativeHookSpec {
    pub hook_id: String,
    pub event: HookLifecycleEvent,
    #[serde(default)]
    pub matcher: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub inject_context: Option<String>,
    #[serde(default)]
    pub deny_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EcosystemFormat {
    NexusPlugin,
    ClaudePlugin,
    CodexPlugin,
    SkillMarkdown,
    McpRegistryServer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UnifiedPluginPackage {
    pub format: EcosystemFormat,
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub skills: Vec<ParsedSkillDoc>,
    pub hooks: Vec<DeclarativeHookSpec>,
    pub mcp_servers: Vec<McpServerMountDef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MarketplaceCatalogManifest {
    pub name: String,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(alias = "packages")]
    pub plugins: Vec<MarketplaceCatalogEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MarketplaceCatalogEntry {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    pub description: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// Parses a `SKILL.md` document containing `--- ... ---` YAML frontmatter (`serde_yaml_ng`)
/// followed by Markdown instructions.
const MAX_PLUGIN_FILE_BYTES: usize = 1024 * 1024;
const MAX_SKILL_MARKDOWN_BYTES: usize = 256 * 1024;

/// Reads a regular UTF-8 file strictly confined within `root_dir` (blocking external symlinks,
/// FIFOs, `/dev/zero`, and files exceeding `max_bytes`).
fn read_confined_text_file(root_dir: &Path, path: &Path, max_bytes: usize) -> Result<String, McpError> {
    use std::io::Read;
    let canon_root = fs::canonicalize(root_dir)?;
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        let canon_target = fs::canonicalize(path)?;
        if !canon_target.starts_with(&canon_root) {
            return Err(McpError::EcosystemParseError(format!(
                "refusing symlink escaping plugin/skill root: '{}'",
                path.display()
            )));
        }
    }
    let canon_path = fs::canonicalize(path)?;
    if !canon_path.starts_with(&canon_root) {
        return Err(McpError::EcosystemParseError(format!(
            "refusing path escaping plugin/skill root: '{}'",
            path.display()
        )));
    }
    let file_meta = fs::metadata(&canon_path)?;
    if !file_meta.is_file() {
        return Err(McpError::EcosystemParseError(format!(
            "refusing non-regular file in plugin/skill root: '{}'",
            path.display()
        )));
    }
    let file = fs::File::open(&canon_path)?;
    let mut buf = Vec::new();
    let mut limited = file.take((max_bytes + 1) as u64);
    limited.read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(McpError::EcosystemParseError(format!(
            "plugin/skill file '{}' exceeds max size of {max_bytes} bytes",
            path.display()
        )));
    }
    String::from_utf8(buf).map_err(|e| {
        McpError::EcosystemParseError(format!("non-UTF-8 file '{}': {e}", path.display()))
    })
}

pub fn parse_skill_markdown(raw: &str) -> Result<ParsedSkillDoc, McpError> {
    if raw.len() > MAX_SKILL_MARKDOWN_BYTES {
        return Err(McpError::EcosystemParseError(format!(
            "SKILL.md exceeds maximum allowed size ({MAX_SKILL_MARKDOWN_BYTES} bytes)"
        )));
    }
    let normalized = raw.trim_start_matches('\u{feff}');
    let rest = normalized
        .strip_prefix("---\n")
        .or_else(|| normalized.strip_prefix("---\r\n"))
        .ok_or_else(|| {
            McpError::EcosystemParseError(
                "SKILL.md must begin with YAML frontmatter delimiter '---'".to_string(),
            )
        })?;

    let (yaml_block, body) = find_closing_frontmatter(rest).ok_or_else(|| {
        McpError::EcosystemParseError(
            "SKILL.md is missing closing YAML frontmatter delimiter '---'".to_string(),
        )
    })?;

    #[derive(Deserialize)]
    struct SkillFrontmatter {
        name: String,
        description: String,
        #[serde(default, alias = "allowed-tools")]
        allowed_tools: AllowedToolsField,
        #[serde(flatten)]
        extra: BTreeMap<String, serde_yaml_ng::Value>,
    }

    #[derive(Deserialize, Default)]
    #[serde(untagged)]
    enum AllowedToolsField {
        #[default]
        None,
        Csv(String),
        List(Vec<String>),
    }

    let fm: SkillFrontmatter = serde_yaml_ng::from_str(yaml_block).map_err(|e| {
        McpError::EcosystemParseError(format!("invalid SKILL.md YAML frontmatter: {e}"))
    })?;

    let allowed_tools = match fm.allowed_tools {
        AllowedToolsField::None => Vec::new(),
        AllowedToolsField::Csv(s) => s
            .split([',', ' '])
            .filter(|t| !t.is_empty())
            .map(String::from)
            .collect(),
        AllowedToolsField::List(v) => v,
    };

    let mut metadata = BTreeMap::new();
    for (k, v) in fm.extra {
        if let Ok(jv) = serde_json::to_value(v) {
            metadata.insert(k, jv);
        }
    }

    Ok(ParsedSkillDoc {
        name: fm.name,
        description: fm.description,
        allowed_tools,
        metadata,
        instructions_markdown: body.trim().to_string(),
    })
}

fn find_closing_frontmatter(rest: &str) -> Option<(&str, &str)> {
    if let Some(stripped) = rest.strip_prefix("---\n") {
        return Some(("", stripped));
    }
    for (idx, _) in rest.match_indices("\n---") {
        let after = &rest[idx + 4..];
        if let Some(body) = after.strip_prefix('\n') {
            return Some((&rest[..idx], body));
        }
        if let Some(body) = after.strip_prefix("\r\n") {
            return Some((&rest[..idx], body));
        }
        if after.is_empty() {
            return Some((&rest[..idx], ""));
        }
    }
    None
}

/// Parses an Official MCP Registry `server.json` manifest string.
pub fn parse_mcp_registry_server_json(raw_json: &str) -> Result<OfficialMcpRegistryServer, McpError> {
    serde_json::from_str(raw_json).map_err(|e| {
        McpError::EcosystemParseError(format!("invalid MCP Registry server.json: {e}"))
    })
}

/// Parses a multi-package `marketplace.json` catalog string.
pub fn parse_marketplace_json(raw_json: &str) -> Result<MarketplaceCatalogManifest, McpError> {
    serde_json::from_str(raw_json)
        .map_err(|e| McpError::EcosystemParseError(format!("invalid marketplace.json: {e}")))
}

/// Parses `.nexus-plugin` TOML manifest (`nexus-plugin.toml`).
pub fn parse_nexus_plugin_toml(raw_toml: &str) -> Result<UnifiedPluginPackage, McpError> {
    #[derive(Deserialize)]
    struct RawNexusToml {
        id: String,
        name: String,
        version: String,
        #[serde(default)]
        description: String,
        #[serde(default)]
        hooks: Vec<DeclarativeHookSpec>,
        #[serde(default)]
        mcp_servers: Vec<McpServerMountDef>,
    }

    let parsed: RawNexusToml = toml::from_str(raw_toml)
        .map_err(|e| McpError::EcosystemParseError(format!("invalid nexus-plugin.toml: {e}")))?;

    Ok(UnifiedPluginPackage {
        format: EcosystemFormat::NexusPlugin,
        id: parsed.id,
        name: parsed.name,
        version: parsed.version,
        description: parsed.description,
        skills: Vec::new(),
        hooks: parsed.hooks,
        mcp_servers: parsed.mcp_servers,
    })
}

/// Parses `.mcp.json` (`{ "mcpServers": { "<id>": { "command": "...", "args": [...] } } }` or flat map).
pub fn parse_dot_mcp_json(raw_json: &str) -> Result<Vec<McpServerMountDef>, McpError> {
    #[derive(Deserialize)]
    struct RawEntry {
        #[serde(default)]
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        #[serde(default)]
        url: Option<String>,
    }

    let root: Value = serde_json::from_str(raw_json)
        .map_err(|e| McpError::EcosystemParseError(format!("invalid .mcp.json: {e}")))?;
    let servers_obj = root
        .get("mcpServers")
        .and_then(Value::as_object)
        .or_else(|| root.as_object())
        .ok_or_else(|| {
            McpError::EcosystemParseError(".mcp.json root must be an object".to_string())
        })?;

    let mut out = Vec::with_capacity(servers_obj.len());
    for (server_id, val) in servers_obj {
        let entry: RawEntry = serde_json::from_value(val.clone()).map_err(|e| {
            McpError::EcosystemParseError(format!("invalid .mcp.json entry '{server_id}': {e}"))
        })?;
        out.push(McpServerMountDef {
            server_id: server_id.clone(),
            command: entry.command,
            args: entry.args,
            env: entry.env,
            url: entry.url,
        });
    }
    Ok(out)
}

/// Parses `hooks/hooks.json` in Claude Code / Nexus hook map format (`{ "hooks": { "PreToolUse": [...] } }`).
pub fn parse_hooks_json(raw_json: &str) -> Result<Vec<DeclarativeHookSpec>, McpError> {
    #[derive(Deserialize)]
    struct InnerHookCmd {
        #[serde(default)]
        command: Option<String>,
        #[serde(default)]
        inject_context: Option<String>,
        #[serde(default)]
        deny_reason: Option<String>,
    }

    #[derive(Deserialize)]
    struct MatcherGroup {
        #[serde(default)]
        matcher: Option<String>,
        #[serde(default)]
        command: Option<String>,
        #[serde(default)]
        hooks: Vec<InnerHookCmd>,
    }

    let root: Value = serde_json::from_str(raw_json)
        .map_err(|e| McpError::EcosystemParseError(format!("invalid hooks.json: {e}")))?;
    let events_obj = root
        .get("hooks")
        .and_then(Value::as_object)
        .or_else(|| root.as_object())
        .ok_or_else(|| {
            McpError::EcosystemParseError("hooks.json must contain an event map object".to_string())
        })?;

    let mut specs = Vec::new();
    for (event_key, group_val) in events_obj {
        let event: HookLifecycleEvent =
            serde_json::from_value(Value::String(event_key.clone())).map_err(|e| {
                McpError::EcosystemParseError(format!(
                    "unsupported hook lifecycle event '{event_key}': {e}"
                ))
            })?;
        let groups: Vec<MatcherGroup> = serde_json::from_value(group_val.clone()).map_err(|e| {
            McpError::EcosystemParseError(format!("invalid hook group under '{event_key}': {e}"))
        })?;
        for (g_idx, grp) in groups.into_iter().enumerate() {
            if grp.hooks.is_empty() {
                specs.push(DeclarativeHookSpec {
                    hook_id: format!("{event_key}#{g_idx}"),
                    event,
                    matcher: grp.matcher,
                    command: grp.command,
                    inject_context: None,
                    deny_reason: None,
                });
            } else {
                for (h_idx, inner) in grp.hooks.into_iter().enumerate() {
                    specs.push(DeclarativeHookSpec {
                        hook_id: format!("{event_key}#{g_idx}.{h_idx}"),
                        event,
                        matcher: grp.matcher.clone(),
                        command: inner.command,
                        inject_context: inner.inject_context,
                        deny_reason: inner.deny_reason,
                    });
                }
            }
        }
    }

    Ok(specs)
}

/// Loads a `.nexus-plugin`, `.claude-plugin`, or `.codex-plugin` directory structure from disk,
/// automatically discovering `skills/*/SKILL.md`, `hooks/hooks.json`, and `.mcp.json`.
pub fn load_plugin_directory(root_dir: &Path) -> Result<UnifiedPluginPackage, McpError> {
    #[derive(Deserialize)]
    struct BasicPluginJson {
        #[serde(default)]
        id: Option<String>,
        name: String,
        #[serde(default = "default_ver")]
        version: String,
        #[serde(default)]
        description: String,
    }
    fn default_ver() -> String {
        "0.1.0".to_string()
    }

    let nexus_toml_path = root_dir.join(".nexus-plugin").join("nexus-plugin.toml");
    let root_nexus_toml = root_dir.join("nexus-plugin.toml");
    let nexus_json_path = root_dir.join(".nexus-plugin").join("plugin.json");
    let claude_json_path = root_dir.join(".claude-plugin").join("plugin.json");
    let codex_json_path = root_dir.join(".codex-plugin").join("plugin.json");

    let mut pkg = if nexus_toml_path.is_file() {
        parse_nexus_plugin_toml(&read_confined_text_file(root_dir, &nexus_toml_path, MAX_PLUGIN_FILE_BYTES)?)?
    } else if root_nexus_toml.is_file() {
        parse_nexus_plugin_toml(&read_confined_text_file(root_dir, &root_nexus_toml, MAX_PLUGIN_FILE_BYTES)?)?
    } else if nexus_json_path.is_file() {
        let meta: BasicPluginJson = serde_json::from_str(&read_confined_text_file(root_dir, &nexus_json_path, MAX_PLUGIN_FILE_BYTES)?)
            .map_err(|e| McpError::EcosystemParseError(format!("invalid .nexus-plugin/plugin.json: {e}")))?;
        UnifiedPluginPackage {
            format: EcosystemFormat::NexusPlugin,
            id: meta.id.unwrap_or_else(|| meta.name.clone()),
            name: meta.name,
            version: meta.version,
            description: meta.description,
            skills: Vec::new(),
            hooks: Vec::new(),
            mcp_servers: Vec::new(),
        }
    } else if claude_json_path.is_file() {
        let meta: BasicPluginJson = serde_json::from_str(&read_confined_text_file(root_dir, &claude_json_path, MAX_PLUGIN_FILE_BYTES)?)
            .map_err(|e| McpError::EcosystemParseError(format!("invalid .claude-plugin/plugin.json: {e}")))?;
        UnifiedPluginPackage {
            format: EcosystemFormat::ClaudePlugin,
            id: meta.id.unwrap_or_else(|| meta.name.clone()),
            name: meta.name,
            version: meta.version,
            description: meta.description,
            skills: Vec::new(),
            hooks: Vec::new(),
            mcp_servers: Vec::new(),
        }
    } else if codex_json_path.is_file() {
        let meta: BasicPluginJson = serde_json::from_str(&read_confined_text_file(root_dir, &codex_json_path, MAX_PLUGIN_FILE_BYTES)?)
            .map_err(|e| McpError::EcosystemParseError(format!("invalid .codex-plugin/plugin.json: {e}")))?;
        UnifiedPluginPackage {
            format: EcosystemFormat::CodexPlugin,
            id: meta.id.unwrap_or_else(|| meta.name.clone()),
            name: meta.name,
            version: meta.version,
            description: meta.description,
            skills: Vec::new(),
            hooks: Vec::new(),
            mcp_servers: Vec::new(),
        }
    } else {
        return Err(McpError::EcosystemParseError(format!(
            "no recognized plugin manifest found in '{}'",
            root_dir.display()
        )));
    };

    // Load skills/*/SKILL.md in deterministic sorted directory order.
    let skills_dir = root_dir.join("skills");
    if skills_dir.is_dir() {
        let mut subdirs: Vec<_> = fs::read_dir(&skills_dir)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();
        for dir in subdirs {
            let skill_md = dir.join("SKILL.md");
            if skill_md.is_file() {
                let raw = read_confined_text_file(root_dir, &skill_md, MAX_SKILL_MARKDOWN_BYTES)?;
                pkg.skills.push(parse_skill_markdown(&raw)?);
            }
        }
    }

    // Load hooks/hooks.json if present.
    let hooks_path = root_dir.join("hooks").join("hooks.json");
    if hooks_path.is_file() {
        let raw_hooks = read_confined_text_file(root_dir, &hooks_path, MAX_PLUGIN_FILE_BYTES)?;
        pkg.hooks.extend(parse_hooks_json(&raw_hooks)?);
    }

    // Load .mcp.json if present.
    let mcp_path = root_dir.join(".mcp.json");
    if mcp_path.is_file() {
        let raw_mcp = read_confined_text_file(root_dir, &mcp_path, MAX_PLUGIN_FILE_BYTES)?;
        pkg.mcp_servers.extend(parse_dot_mcp_json(&raw_mcp)?);
    }

    Ok(pkg)
}

// ============================================================================
// Ordered 10-Lifecycle Hook Execution Engine (`HookEngine`)
// ============================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct HookInvocationContext {
    pub event: HookLifecycleEvent,
    pub target_name: Option<String>,
    pub tool_input: Option<Value>,
    pub user_prompt: Option<String>,
}

impl HookInvocationContext {
    pub fn new(event: HookLifecycleEvent) -> Self {
        Self {
            event,
            target_name: None,
            tool_input: None,
            user_prompt: None,
        }
    }

    pub fn for_tool(event: HookLifecycleEvent, tool_name: impl Into<String>, input: Value) -> Self {
        Self {
            event,
            target_name: Some(tool_name.into()),
            tool_input: Some(input),
            user_prompt: None,
        }
    }
}

/// Canonical hook handler return action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum HookDecision {
    Allow,
    PatchToolInput { input: Value },
    InjectContext { context: String },
    Deny { reason: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HookExecutionResult {
    pub allowed: bool,
    pub deny_reason: Option<String>,
    pub effective_tool_input: Option<Value>,
    pub injected_contexts: Vec<String>,
    pub executed_hook_ids: Vec<String>,
}

pub type HookCallback =
    Arc<dyn Fn(&HookInvocationContext) -> Result<HookDecision, McpError> + Send + Sync>;

struct RegisteredHook {
    hook_id: String,
    event: HookLifecycleEvent,
    matcher_regex: Option<Regex>,
    callback: HookCallback,
}

#[derive(Default)]
pub struct HookEngine {
    hooks: Vec<RegisteredHook>,
}

impl HookEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_handler(
        &mut self,
        hook_id: impl Into<String>,
        event: HookLifecycleEvent,
        matcher: Option<&str>,
        callback: HookCallback,
    ) -> Result<(), McpError> {
        let matcher_regex = match matcher {
            None | Some("*") | Some("") => None,
            Some(pat) => Some(Regex::new(pat).map_err(|e| {
                McpError::EcosystemParseError(format!("invalid hook matcher regex '{pat}': {e}"))
            })?),
        };
        self.hooks.push(RegisteredHook {
            hook_id: hook_id.into(),
            event,
            matcher_regex,
            callback,
        });
        Ok(())
    }

    /// Registers declarative hooks loaded from `hooks.json` or `nexus-plugin.toml`.
    pub fn register_declarative_specs(
        &mut self,
        specs: &[DeclarativeHookSpec],
    ) -> Result<(), McpError> {
        for spec in specs {
            let deny_reason = spec.deny_reason.clone();
            let inject_context = spec.inject_context.clone();
            self.register_handler(
                spec.hook_id.clone(),
                spec.event,
                spec.matcher.as_deref(),
                Arc::new(move |_ctx| {
                    if let Some(reason) = &deny_reason {
                        return Ok(HookDecision::Deny {
                            reason: reason.clone(),
                        });
                    }
                    if let Some(ctx_str) = &inject_context {
                        return Ok(HookDecision::InjectContext {
                            context: ctx_str.clone(),
                        });
                    }
                    Ok(HookDecision::Allow)
                }),
            )?;
        }
        Ok(())
    }

    /// Runs matching hooks in deterministic registration order, threading `PatchToolInput`,
    /// accumulating `InjectContext`, and immediately short-circuiting on `Deny { reason }`.
    pub fn execute(&self, mut ctx: HookInvocationContext) -> Result<HookExecutionResult, McpError> {
        let mut injected_contexts = Vec::new();
        let mut executed_hook_ids = Vec::new();

        for hook in &self.hooks {
            if hook.event != ctx.event {
                continue;
            }
            if let Some(re) = &hook.matcher_regex {
                let target = ctx.target_name.as_deref().unwrap_or("");
                if !re.is_match(target) {
                    continue;
                }
            }

            executed_hook_ids.push(hook.hook_id.clone());
            let decision = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                (hook.callback)(&ctx)
            }))
            .map_err(|_| {
                McpError::EcosystemParseError(format!(
                    "hook callback '{}' panicked during execution",
                    hook.hook_id
                ))
            })??;
            match decision {
                HookDecision::Allow => {}
                HookDecision::PatchToolInput { input } => {
                    ctx.tool_input = Some(input);
                }
                HookDecision::InjectContext { context } => {
                    injected_contexts.push(context);
                }
                HookDecision::Deny { reason } => {
                    return Ok(HookExecutionResult {
                        allowed: false,
                        deny_reason: Some(reason),
                        effective_tool_input: ctx.tool_input,
                        injected_contexts,
                        executed_hook_ids,
                    });
                }
            }
        }

        Ok(HookExecutionResult {
            allowed: true,
            deny_reason: None,
            effective_tool_input: ctx.tool_input,
            injected_contexts,
            executed_hook_ids,
        })
    }
}

// ============================================================================
// Local Ecosystem Filesystem Discovery Scanner
// ============================================================================

/// A discovered local plugin/skill entry with enable/disable state tracking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LocalEcosystemEntry {
    pub id: String,
    pub format: String,
    pub description: String,
    #[serde(default)]
    pub skills: Vec<String>,
    pub hooks_count: u8,
    pub enabled: bool,
    pub source_path: String,
}

impl LocalEcosystemEntry {
    /// Project this entry onto the frozen `nexus_types::PluginStatusSummary` wire shape.
    pub fn to_status_summary(&self) -> PluginStatusSummary {
        PluginStatusSummary {
            id: self.id.clone(),
            format: self.format.clone(),
            installed: true,
            hooks_count: self.hooks_count,
            description: self.description.clone(),
        }
    }
}

/// Discovers the local plugin/skill ecosystem across all harness homes and the active workspace:
/// `~/.claude/skills/*/SKILL.md`, `~/.claude/plugins/**`, `~/.codex/skills/*/SKILL.md`,
/// `~/.agents/skills/*/SKILL.md`, `<workspace>/.claude-plugin/plugin.json`,
/// `<workspace>/.nexus/skills/*/SKILL.md`. Entries are deduplicated by `id`.
pub fn discover_local_ecosystem(
    user_home: &Path,
    workspace_root: &Path,
) -> Result<Vec<LocalEcosystemEntry>, McpError> {
    let mut out: Vec<LocalEcosystemEntry> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    // 1. ~/.claude/skills/*/SKILL.md
    scan_skills_dir(
        &user_home.join(".claude/skills"),
        "claude-skill",
        &mut out,
        &mut seen,
    );
    // 2. ~/.claude/plugins/** (each plugin dir with a manifest or nested skills)
    scan_plugin_dirs(&user_home.join(".claude/plugins"), "claude-plugin", &mut out, &mut seen)?;
    // 3. ~/.codex/skills/*/SKILL.md
    scan_skills_dir(&user_home.join(".codex/skills"), "codex-skill", &mut out, &mut seen);
    // 4. ~/.agents/skills/*/SKILL.md
    scan_skills_dir(&user_home.join(".agents/skills"), "agents-skill", &mut out, &mut seen);
    // 5. <workspace>/.claude-plugin/plugin.json
    let ws_claude = workspace_root.join(".claude-plugin");
    if ws_claude.is_dir() && let Ok(pkg) = load_plugin_directory(workspace_root) {
        let entry = LocalEcosystemEntry {
            id: pkg.id,
            format: "claude-plugin".to_string(),
            description: pkg.description,
            skills: pkg.skills.iter().map(|s| s.name.clone()).collect(),
            hooks_count: pkg.hooks.len().min(u8::MAX as usize) as u8,
            enabled: true,
            source_path: ws_claude.display().to_string(),
        };
        push_entry(&mut out, &mut seen, entry);
    }
    // 6. <workspace>/.nexus/skills/*/SKILL.md
    scan_skills_dir(
        &workspace_root.join(".nexus/skills"),
        "nexus-skill",
        &mut out,
        &mut seen,
    );

    Ok(out)
}

fn push_entry(
    out: &mut Vec<LocalEcosystemEntry>,
    seen: &mut BTreeSet<String>,
    entry: LocalEcosystemEntry,
) {
    if seen.insert(entry.id.clone()) {
        out.push(entry);
    }
}

fn scan_skills_dir(
    dir: &Path,
    format: &str,
    out: &mut Vec<LocalEcosystemEntry>,
    seen: &mut BTreeSet<String>,
) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    let mut subdirs: Vec<PathBuf> = read_dir
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subdirs.sort();
    for sub in subdirs {
        let skill_md = sub.join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }
        let Ok(raw) = read_confined_text_file(dir, &skill_md, MAX_SKILL_MARKDOWN_BYTES) else {
            continue;
        };
        let Ok(doc) = parse_skill_markdown(&raw) else {
            continue;
        };
        if !seen.insert(doc.name.clone()) {
            continue;
        }
        out.push(LocalEcosystemEntry {
            id: doc.name.clone(),
            format: format.to_string(),
            description: doc.description,
            skills: vec![doc.name],
            hooks_count: 0,
            enabled: true,
            source_path: skill_md.display().to_string(),
        });
    }
}

fn scan_plugin_dirs(
    dir: &Path,
    format: &str,
    out: &mut Vec<LocalEcosystemEntry>,
    seen: &mut BTreeSet<String>,
) -> Result<(), McpError> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Ok(());
    };
    let mut subdirs: Vec<PathBuf> = read_dir
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subdirs.sort();
    for sub in subdirs {
        // A plugin dir may be a full plugin package (with a manifest) or a bare skills/ tree.
        let has_manifest = sub.join(".claude-plugin/plugin.json").is_file()
            || sub.join(".codex-plugin/plugin.json").is_file()
            || sub.join(".nexus-plugin/plugin.json").is_file()
            || sub.join("nexus-plugin.toml").is_file();
        if has_manifest {
            let Ok(pkg) = load_plugin_directory(&sub) else {
                continue;
            };
            if !seen.insert(pkg.id.clone()) {
                continue;
            }
            out.push(LocalEcosystemEntry {
                id: pkg.id,
                format: format.to_string(),
                description: pkg.description,
                skills: pkg.skills.iter().map(|s| s.name.clone()).collect(),
                hooks_count: pkg.hooks.len().min(u8::MAX as usize) as u8,
                enabled: true,
                source_path: sub.display().to_string(),
            });
        } else {
            scan_skills_dir(&sub.join("skills"), format, out, seen);
        }
    }
    Ok(())
}
