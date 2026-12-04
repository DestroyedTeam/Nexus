//! `nexus-artifacts`: first-class persistent session artifacts across all six canonical
//! `nexus_types::ArtifactKind` variants (Markdown / Html / Mermaid / Code / Image / Diff), with a
//! self-contained HTML card security guard (external script/network exfiltration blocked) and
//! controlled preview tab management.

use crate::error::{McpError, now_epoch_ms};
use crate::router::{InProcessMcpServer, McpCallContext, McpToolDescriptor};
use async_trait::async_trait;
use nexus_types::{ArtifactId, SessionId};
use parking_lot::RwLock;
use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};
use url::{Host, Url};

pub use nexus_types::{ArtifactKind, ArtifactRecord};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ControlledPreviewTab {
    pub tab_id: String,
    pub session_id: SessionId,
    pub target_url: String,
    pub open: bool,
}

/// Persistent artifact storage abstraction (SQLite-backed in `nexusd`, in-memory for tests).
pub trait ArtifactStore: Send + Sync {
    fn save(&self, record: &ArtifactRecord) -> Result<(), McpError>;
    fn list(&self, session_id: &SessionId) -> Result<Vec<ArtifactRecord>, McpError>;
}

/// Full artifact backend: persistent `ArtifactStore` + controlled preview-tab lifecycle.
pub trait ArtifactsMcpBackend: ArtifactStore + Send + Sync {
    fn open_preview(&self, tab: ControlledPreviewTab) -> Result<ControlledPreviewTab, McpError>;
    fn close_preview(&self, tab_id: &str) -> Result<bool, McpError>;
}

#[derive(Default)]
pub struct InMemoryArtifactsBackend {
    artifacts: RwLock<Vec<ArtifactRecord>>,
    tabs: RwLock<BTreeMap<String, ControlledPreviewTab>>,
}

impl InMemoryArtifactsBackend {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ArtifactStore for InMemoryArtifactsBackend {
    fn save(&self, record: &ArtifactRecord) -> Result<(), McpError> {
        self.artifacts.write().push(record.clone());
        Ok(())
    }

    fn list(&self, session_id: &SessionId) -> Result<Vec<ArtifactRecord>, McpError> {
        Ok(self
            .artifacts
            .read()
            .iter()
            .filter(|a| &a.session_id == session_id)
            .cloned()
            .collect())
    }
}

impl ArtifactsMcpBackend for InMemoryArtifactsBackend {
    fn open_preview(&self, tab: ControlledPreviewTab) -> Result<ControlledPreviewTab, McpError> {
        self.tabs.write().insert(tab.tab_id.clone(), tab.clone());
        Ok(tab)
    }

    fn close_preview(&self, tab_id: &str) -> Result<bool, McpError> {
        Ok(self.tabs.write().remove(tab_id).is_some())
    }
}

static EXTERNAL_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<(script|iframe|link|img|object|embed|video|audio|source|track)\b[^>]*?\b(src|href|data)\s*=\s*["']?([^"'\s>]+)"#)
        .expect("valid external attr regex")
});

static META_REFRESH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<meta\b[^>]*?http-equiv\s*=\s*["']?refresh"#)
        .expect("valid meta refresh regex")
});

static FORBIDDEN_HTML_TAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<\s*(form|base)\b"#).expect("valid forbidden HTML tag regex")
});

static CSS_IMPORT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)@\s*import\b"#).expect("valid CSS @import regex")
});

static CSS_URL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)\burl\s*\(\s*["']?\s*([^"')]+?)\s*["']?\s*\)"#)
        .expect("valid CSS url() regex")
});

static INLINE_NET_EXFIL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)\b(navigator\.sendBeacon|XMLHttpRequest|EventSource|new\s+WebSocket)\b|\bfetch\s*\(\s*["'`]https?://([^/"'`]+)"#)
        .expect("valid inline network exfil regex")
});

/// Validates that an HTML card uses self-contained inline CSS/JS and blocks external `<script src>`,
/// `<iframe src>`, `<link href="https://...">`, `<form>`, `<base>`, CSS `@import` / external `url(...)`,
/// meta refresh redirects, and unwhitelisted network/SSE beacons (`fetch`, `EventSource`, `WebSocket`, `XMLHttpRequest`).
pub fn validate_self_contained_html_card(
    html: &str,
    allowed_external_domains: &[String],
) -> Result<(), McpError> {
    if META_REFRESH_RE.is_match(html) {
        return Err(McpError::ArtifactSecurityViolation {
            reason: "meta http-equiv=refresh redirects are forbidden in HTML cards".to_string(),
        });
    }

    if let Some(caps) = FORBIDDEN_HTML_TAG_RE.captures(html) {
        let tag = caps
            .get(1)
            .map(|m| m.as_str().to_ascii_lowercase())
            .unwrap_or_default();
        return Err(McpError::ArtifactSecurityViolation {
            reason: format!(
                "<{tag}> elements are forbidden in self-contained HTML cards to prevent navigation/form exfiltration"
            ),
        });
    }

    if CSS_IMPORT_RE.is_match(html) {
        return Err(McpError::ArtifactSecurityViolation {
            reason: "CSS @import rules are forbidden in self-contained HTML cards; inline all styles".to_string(),
        });
    }

    for caps in CSS_URL_RE.captures_iter(html) {
        let raw_css_url = caps.get(1).map(|m| m.as_str().trim()).unwrap_or_default();
        if raw_css_url.is_empty()
            || raw_css_url.starts_with('#')
            || raw_css_url.to_ascii_lowercase().starts_with("data:")
        {
            continue;
        }
        let normalized = if raw_css_url.starts_with("//") {
            format!("https:{raw_css_url}")
        } else {
            raw_css_url.to_string()
        };
        if let Ok(parsed) = Url::parse(&normalized) {
            let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
            let whitelisted = allowed_external_domains
                .iter()
                .any(|d| d.eq_ignore_ascii_case(&host));
            if !whitelisted {
                return Err(McpError::ArtifactSecurityViolation {
                    reason: format!(
                        "blocked unwhitelisted external CSS url('{raw_css_url}') reference"
                    ),
                });
            }
        }
    }

    for caps in EXTERNAL_ATTR_RE.captures_iter(html) {
        let tag = caps
            .get(1)
            .map(|m| m.as_str().to_ascii_lowercase())
            .unwrap_or_default();
        let raw_url = caps.get(3).map(|m| m.as_str()).unwrap_or_default();

        if raw_url.starts_with("data:") || raw_url.starts_with('#') {
            if tag == "script" && raw_url.starts_with("data:") {
                return Err(McpError::ArtifactSecurityViolation {
                    reason: "external/data-URI <script src> is forbidden; use inline <script> only"
                        .to_string(),
                });
            }
            continue;
        }

        let normalized = if raw_url.starts_with("//") {
            format!("https:{raw_url}")
        } else {
            raw_url.to_string()
        };

        if let Ok(parsed) = Url::parse(&normalized) {
            let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
            let whitelisted = allowed_external_domains
                .iter()
                .any(|d| d.eq_ignore_ascii_case(&host));
            if !whitelisted {
                return Err(McpError::ArtifactSecurityViolation {
                    reason: format!(
                        "blocked unwhitelisted external <{tag}> reference to '{raw_url}'"
                    ),
                });
            }
        } else if tag == "script" || tag == "iframe" {
            return Err(McpError::ArtifactSecurityViolation {
                reason: format!("blocked external <{tag}> reference '{raw_url}'"),
            });
        }
    }

    for caps in INLINE_NET_EXFIL_RE.captures_iter(html) {
        if let Some(fetch_host) = caps.get(2) {
            let host = fetch_host.as_str().to_ascii_lowercase();
            let whitelisted = allowed_external_domains
                .iter()
                .any(|d| d.eq_ignore_ascii_case(&host));
            if !whitelisted {
                return Err(McpError::ArtifactSecurityViolation {
                    reason: format!("blocked inline fetch() exfiltration to host '{host}'"),
                });
            }
        } else if let Some(api) = caps.get(1) {
            return Err(McpError::ArtifactSecurityViolation {
                reason: format!(
                    "blocked inline network exfiltration primitive '{}' in self-contained HTML card",
                    api.as_str()
                ),
            });
        }
    }

    Ok(())
}

pub struct NexusArtifactsServer {
    backend: Arc<dyn ArtifactsMcpBackend>,
}

impl Default for NexusArtifactsServer {
    fn default() -> Self {
        Self::new(Arc::new(InMemoryArtifactsBackend::new()))
    }
}

impl NexusArtifactsServer {
    pub fn new(backend: Arc<dyn ArtifactsMcpBackend>) -> Self {
        Self { backend }
    }
}

fn new_record(
    session_id: SessionId,
    kind: ArtifactKind,
    title: String,
    language: Option<String>,
    content: String,
) -> ArtifactRecord {
    let now = now_epoch_ms();
    ArtifactRecord {
        artifact_id: ArtifactId::new(),
        session_id,
        title,
        kind,
        language,
        content,
        created_at_ms: now,
        updated_at_ms: now,
    }
}

#[async_trait]
impl InProcessMcpServer for NexusArtifactsServer {
    fn server_id(&self) -> &str {
        "nexus-artifacts"
    }

    fn domain_summary(&self) -> &str {
        "Persistent session artifacts (Markdown/Html/Mermaid/Code/Image/Diff), CSP-validated self-contained HTML cards, and loopback-controlled preview tabs."
    }

    fn tools(&self) -> Vec<McpToolDescriptor> {
        vec![
            McpToolDescriptor::new(
                "nexus-artifacts",
                "create_artifact",
                "Publish a persistent session artifact of any canonical kind (markdown/html/mermaid/code/image/diff).",
                json!({
                    "type": "object",
                    "required": ["kind", "title", "content"],
                    "properties": {
                        "kind": { "type": "string", "enum": ["markdown", "html", "mermaid", "code", "image", "diff"] },
                        "title": { "type": "string" },
                        "content": { "type": "string" },
                        "language": { "type": "string" },
                        "allowed_external_domains": { "type": "array", "items": { "type": "string" } }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-artifacts",
                "artifact_publish_markdown",
                "Publish a structured Markdown report artifact attached to the current session.",
                json!({
                    "type": "object",
                    "required": ["title", "markdown"],
                    "properties": {
                        "title": { "type": "string" },
                        "markdown": { "type": "string" }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-artifacts",
                "artifact_publish_html_card",
                "Publish a self-contained inline CSS/JS HTML card (blocks unwhitelisted external scripts/exfiltration).",
                json!({
                    "type": "object",
                    "required": ["title", "html"],
                    "properties": {
                        "title": { "type": "string" },
                        "html": { "type": "string" },
                        "allowed_external_domains": { "type": "array", "items": { "type": "string" } }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-artifacts",
                "artifact_list",
                "List published artifacts in the current session.",
                json!({ "type": "object", "properties": {} }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-artifacts",
                "preview_open_controlled",
                "Open a controlled local loopback or artifact preview tab.",
                json!({
                    "type": "object",
                    "required": ["target_url"],
                    "properties": { "target_url": { "type": "string" } }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-artifacts",
                "preview_close",
                "Close a controlled preview tab owned by this session.",
                json!({
                    "type": "object",
                    "required": ["tab_id"],
                    "properties": { "tab_id": { "type": "string" } }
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
            "create_artifact" => {
                #[derive(Deserialize)]
                struct Args {
                    kind: String,
                    title: String,
                    content: String,
                    #[serde(default)]
                    language: Option<String>,
                    #[serde(default)]
                    allowed_external_domains: Vec<String>,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                let kind = parse_artifact_kind(&p.kind).ok_or_else(|| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: format!(
                        "unknown artifact kind '{}' (markdown|html|mermaid|code|image|diff)",
                        p.kind
                    ),
                })?;
                if kind == ArtifactKind::Html {
                    validate_self_contained_html_card(&p.content, &p.allowed_external_domains)?;
                }
                let record = new_record(
                    ctx.session_id.clone(),
                    kind,
                    p.title,
                    p.language,
                    p.content,
                );
                self.backend.save(&record)?;
                Ok(serde_json::to_value(record)?)
            }
            "artifact_publish_markdown" => {
                #[derive(Deserialize)]
                struct Args {
                    title: String,
                    markdown: String,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                let record = new_record(
                    ctx.session_id.clone(),
                    ArtifactKind::Markdown,
                    p.title,
                    None,
                    p.markdown,
                );
                self.backend.save(&record)?;
                Ok(serde_json::to_value(record)?)
            }
            "artifact_publish_html_card" => {
                #[derive(Deserialize)]
                struct Args {
                    title: String,
                    html: String,
                    #[serde(default)]
                    allowed_external_domains: Vec<String>,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                validate_self_contained_html_card(&p.html, &p.allowed_external_domains)?;
                let record = new_record(
                    ctx.session_id.clone(),
                    ArtifactKind::Html,
                    p.title,
                    None,
                    p.html,
                );
                self.backend.save(&record)?;
                Ok(serde_json::to_value(record)?)
            }
            "artifact_list" => {
                let items = self.backend.list(&ctx.session_id)?;
                Ok(json!({ "artifacts": items }))
            }
            "preview_open_controlled" => {
                #[derive(Deserialize)]
                struct Args {
                    target_url: String,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                validate_controlled_preview_url(&p.target_url)?;
                let tab = ControlledPreviewTab {
                    tab_id: format!("tab_{}", ulid::Ulid::new()),
                    session_id: ctx.session_id.clone(),
                    target_url: p.target_url,
                    open: true,
                };
                Ok(serde_json::to_value(self.backend.open_preview(tab)?)?)
            }
            "preview_close" => {
                #[derive(Deserialize)]
                struct Args {
                    tab_id: String,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                let closed = self.backend.close_preview(&p.tab_id)?;
                Ok(json!({ "tab_id": p.tab_id, "closed": closed }))
            }
            _ => Err(McpError::ToolNotFound {
                server_id: self.server_id().to_string(),
                tool_name: tool_name.to_string(),
            }),
        }
    }
}

fn parse_artifact_kind(s: &str) -> Option<ArtifactKind> {
    match s {
        "markdown" => Some(ArtifactKind::Markdown),
        "html" => Some(ArtifactKind::Html),
        "mermaid" => Some(ArtifactKind::Mermaid),
        "code" => Some(ArtifactKind::Code),
        "image" => Some(ArtifactKind::Image),
        "diff" => Some(ArtifactKind::Diff),
        _ => None,
    }
}

fn validate_controlled_preview_url(target: &str) -> Result<(), McpError> {
    if target.starts_with("nexus-artifact://") {
        return Ok(());
    }
    let parsed = Url::parse(target).map_err(|e| McpError::ArtifactSecurityViolation {
        reason: format!("invalid preview URL '{target}': {e}"),
    })?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(McpError::ArtifactSecurityViolation {
            reason: "preview_open_controlled forbids userinfo (username/password) in preview URLs"
                .to_string(),
        });
    }
    match parsed.scheme() {
        "http" | "https" => {
            let is_loopback = match parsed.host() {
                Some(Host::Ipv4(ip)) => ip.is_loopback(),
                Some(Host::Ipv6(ip)) => ip.is_loopback(),
                Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
                None => false,
            };
            if is_loopback {
                Ok(())
            } else {
                let host = parsed.host_str().unwrap_or_default();
                Err(McpError::ArtifactSecurityViolation {
                    reason: format!(
                        "preview_open_controlled restricts HTTP(S) targets to loopback, got host '{host}'"
                    ),
                })
            }
        }
        other => Err(McpError::ArtifactSecurityViolation {
            reason: format!("unsupported preview URL scheme '{other}'"),
        }),
    }
}
