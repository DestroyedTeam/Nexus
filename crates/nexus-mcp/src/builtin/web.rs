//! `nexus-web`: native `web_search` / `web_fetch` first-party MCP server with a strict SSRF
//! guard (file://, gopher://, loopback / RFC1918 / link-local / cloud-metadata IPs are rejected),
//! an HTML -> Markdown extractor (script/style/nav/footer stripped), a 32 KiB default byte cap,
//! and `offline_local_only` L2 lock enforcement.

use crate::error::McpError;
use crate::router::{InProcessMcpServer, McpCallContext, McpToolDescriptor};
use async_trait::async_trait;
use nexus_types::WebSearchResultItem;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use url::Url;

/// Default maximum response bytes retained for `web_fetch` (32 KiB).
pub const DEFAULT_FETCH_MAX_BYTES: usize = 32 * 1024;

/// Hard ceiling on `web_fetch` bytes to bound memory regardless of caller input.
pub const HARD_FETCH_MAX_BYTES: usize = 2 * 1024 * 1024;

const USER_AGENT: &str = "nexus-web/1.0 (+https://nexus.local; web-fetch MCP tool)";

/// Pluggable web backend (real HTTP in `nexusd`, mockable in tests).
#[async_trait]
pub trait WebMcpBackend: Send + Sync {
    fn offline_local_only(&self) -> bool;
    async fn search(
        &self,
        query: &str,
        limit: usize,
        provider: &str,
    ) -> Result<Vec<WebSearchResultItem>, McpError>;
    async fn fetch(&self, url: &str, max_bytes: usize) -> Result<String, McpError>;
}

/// Production HTTP-backed web backend.
pub struct HttpWebBackend {
    client: reqwest::Client,
    offline_local_only: AtomicBool,
    allow_loopback_for_tests: bool,
}

impl HttpWebBackend {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::new(),
            offline_local_only: AtomicBool::new(false),
            allow_loopback_for_tests: false,
        }
    }

    pub fn with_client(client: reqwest::Client) -> Self {
        Self {
            client,
            offline_local_only: AtomicBool::new(false),
            allow_loopback_for_tests: false,
        }
    }

    pub fn set_offline_local_only(&self, locked: bool) {
        self.offline_local_only.store(locked, Ordering::SeqCst);
    }

    /// When `true`, loopback targets (`127.0.0.1`, `::1`, `localhost`) are permitted by the SSRF
    /// guard. Intended for tests against `127.0.0.1:0` mock servers only.
    pub fn set_allow_loopback_for_tests(&mut self, allow: bool) {
        self.allow_loopback_for_tests = allow;
    }

    pub fn allow_loopback_for_tests(mut self, allow: bool) -> Self {
        self.allow_loopback_for_tests = allow;
        self
    }
}

impl Default for HttpWebBackend {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl WebMcpBackend for HttpWebBackend {
    fn offline_local_only(&self) -> bool {
        self.offline_local_only.load(Ordering::SeqCst)
    }

    async fn search(
        &self,
        query: &str,
        limit: usize,
        provider: &str,
    ) -> Result<Vec<WebSearchResultItem>, McpError> {
        if self.offline_local_only() {
            return Err(McpError::OfflineLocked {
                action: format!("web_search({provider})"),
            });
        }
        let provider = if provider.is_empty() { "duckduckgo" } else { provider };
        match provider {
            "brave" => self.search_brave(query, limit).await,
            "tavily" => self.search_tavily(query, limit).await,
            "searxng" => self.search_searxng(query, limit).await,
            "duckduckgo" => self.search_duckduckgo(query, limit).await,
            other => Err(McpError::InvalidArguments {
                tool_name: "web_search".to_string(),
                message: format!("unknown search provider '{other}' (brave|tavily|searxng|duckduckgo)"),
            }),
        }
    }

    async fn fetch(&self, url: &str, max_bytes: usize) -> Result<String, McpError> {
        if self.offline_local_only() {
            return Err(McpError::OfflineLocked {
                action: format!("web_fetch({url})"),
            });
        }
        validate_fetch_url(url, self.allow_loopback_for_tests)?;
        let cap = max_bytes.clamp(1, HARD_FETCH_MAX_BYTES);
        let resp = self
            .client
            .get(url)
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .send()
            .await
            .map_err(|e| McpError::BackendError(format!("web_fetch request failed: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(McpError::BackendError(format!(
                "web_fetch got HTTP {status} for '{url}'"
            )));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| McpError::BackendError(format!("web_fetch body read failed: {e}")))?;
        let body_probe = String::from_utf8_lossy(&bytes[..bytes.len().min(64 * 1024)]).to_ascii_lowercase();
        if [
            "captcha",
            "cf-chl-captcha",
            "checking your browser",
            "verify you are human",
            "enable javascript and cookies",
            "attention required! | cloudflare",
        ]
        .iter()
        .any(|marker| body_probe.contains(marker))
        {
            return Err(McpError::BackendError(format!(
                "web_fetch received a bot challenge/CAPTCHA from '{url}'"
            )));
        }
        let truncated = &bytes[..bytes.len().min(cap)];
        Ok(html_to_markdown(&String::from_utf8_lossy(truncated)))
    }
}

impl HttpWebBackend {
    async fn search_brave(&self, query: &str, limit: usize) -> Result<Vec<WebSearchResultItem>, McpError> {
        let key = std::env::var("BRAVE_API_KEY").map_err(|_| McpError::BackendError(
            "web_search provider 'brave' requires BRAVE_API_KEY".to_string(),
        ))?;
        #[derive(Deserialize)]
        struct BraveHit {
            title: String,
            url: String,
            description: String,
        }
        #[derive(Deserialize)]
        struct BraveWeb {
            results: Vec<BraveHit>,
        }
        #[derive(Deserialize)]
        struct BraveResp {
            web: BraveWeb,
        }
        let raw = self
            .client
            .get("https://api.search.brave.com/res/v1/web/search")
            .header("X-Subscription-Token", key)
            .header("Accept", "application/json")
            .query(&[("q", query), ("count", &limit.min(20).to_string())])
            .send()
            .await
            .map_err(|e| McpError::BackendError(format!("brave search failed: {e}")))?;
        if !raw.status().is_success() {
            return Err(McpError::BackendError(format!(
                "brave search returned HTTP {}",
                raw.status().as_u16()
            )));
        }
        let resp: BraveResp = raw
            .json()
            .await
            .map_err(|e| McpError::BackendError(format!("brave search parse failed: {e}")))?;
        Ok(resp
            .web
            .results
            .into_iter()
            .map(|h| WebSearchResultItem {
                title: h.title,
                url: h.url,
                snippet: h.description,
                source: "brave".to_string(),
            })
            .collect())
    }

    async fn search_tavily(&self, query: &str, limit: usize) -> Result<Vec<WebSearchResultItem>, McpError> {
        let key = std::env::var("TAVILY_API_KEY").map_err(|_| McpError::BackendError(
            "web_search provider 'tavily' requires TAVILY_API_KEY".to_string(),
        ))?;
        #[derive(Deserialize)]
        struct TavilyHit {
            title: String,
            url: String,
            content: String,
        }
        #[derive(Deserialize)]
        struct TavilyResp {
            results: Vec<TavilyHit>,
        }
        let raw = self
            .client
            .post("https://api.tavily.com/search")
            .header("Authorization", format!("Bearer {key}"))
            .json(&json!({ "query": query, "max_results": limit.min(20) }))
            .send()
            .await
            .map_err(|e| McpError::BackendError(format!("tavily search failed: {e}")))?;
        if !raw.status().is_success() {
            return Err(McpError::BackendError(format!(
                "tavily search returned HTTP {}",
                raw.status().as_u16()
            )));
        }
        let resp: TavilyResp = raw
            .json()
            .await
            .map_err(|e| McpError::BackendError(format!("tavily search parse failed: {e}")))?;
        Ok(resp
            .results
            .into_iter()
            .map(|h| WebSearchResultItem {
                title: h.title,
                url: h.url,
                snippet: h.content,
                source: "tavily".to_string(),
            })
            .collect())
    }

    async fn search_searxng(&self, query: &str, limit: usize) -> Result<Vec<WebSearchResultItem>, McpError> {
        let base = std::env::var("SEARXNG_BASE_URL").unwrap_or_else(|_| "http://127.0.0.1:8080".to_string());
        #[derive(Deserialize)]
        struct SearxHit {
            title: String,
            url: String,
            content: Option<String>,
        }
        #[derive(Deserialize)]
        struct SearxResp {
            results: Vec<SearxHit>,
        }
        let raw = self
            .client
            .get(format!("{base}/search"))
            .query(&[("q", query), ("format", "json")])
            .send()
            .await
            .map_err(|e| McpError::BackendError(format!("searxng search failed: {e}")))?;
        if !raw.status().is_success() {
            return Err(McpError::BackendError(format!(
                "searxng search returned HTTP {}",
                raw.status().as_u16()
            )));
        }
        let resp: SearxResp = raw
            .json()
            .await
            .map_err(|e| McpError::BackendError(format!("searxng search parse failed: {e}")))?;
        Ok(resp
            .results
            .into_iter()
            .take(limit.min(20))
            .map(|h| WebSearchResultItem {
                title: h.title,
                url: h.url,
                snippet: h.content.unwrap_or_default(),
                source: "searxng".to_string(),
            })
            .collect())
    }

    async fn search_duckduckgo(&self, query: &str, limit: usize) -> Result<Vec<WebSearchResultItem>, McpError> {
        let raw = self
            .client
            .get("https://html.duckduckgo.com/html/")
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .query(&[("q", query)])
            .send()
            .await
            .map_err(|e| McpError::BackendError(format!("duckduckgo search failed: {e}")))?;
        if !raw.status().is_success() {
            return Err(McpError::BackendError(format!(
                "duckduckgo search returned HTTP {}",
                raw.status().as_u16()
            )));
        }
        let html = raw
            .text()
            .await
            .map_err(|e| McpError::BackendError(format!("duckduckgo search parse failed: {e}")))?;
        let probe: String = html.chars().take(4096).collect::<String>().to_ascii_lowercase();
        if [
            "anomaly.js",
            "captcha",
            "are you a robot",
            "please complete the following challenge",
        ]
        .iter()
        .any(|marker| probe.contains(marker))
        {
            return Err(McpError::BackendError(
                "duckduckgo search received a bot challenge/CAPTCHA".to_string(),
            ));
        }
        Ok(parse_duckduckgo_results(&html, limit))
    }
}

fn parse_duckduckgo_results(html: &str, limit: usize) -> Vec<WebSearchResultItem> {
    static LINK_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?is)<a[^>]*class="[^"]*result__a[^"]*"[^>]*href="([^"]+)"[^>]*>(.*?)</a>"#)
            .expect("valid ddg link regex")
    });
    static SNIPPET_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?is)<a[^>]*class="[^"]*result__snippet[^"]*"[^>]*>(.*?)</a>"#)
            .expect("valid ddg snippet regex")
    });
    let mut out = Vec::new();
    for (i, cap) in LINK_RE.captures_iter(html).enumerate() {
        if i >= limit {
            break;
        }
        let url = html_unescape(&cap[1]);
        let title = strip_tags(&cap[2]);
        let snippet = SNIPPET_RE
            .captures(html)
            .map(|c| strip_tags(&c[1]))
            .unwrap_or_default();
        out.push(WebSearchResultItem {
            title,
            url,
            snippet,
            source: "duckduckgo".to_string(),
        });
    }
    out
}

fn strip_tags(s: &str) -> String {
    static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("valid tag regex"));
    html_unescape(&TAG_RE.replace_all(s, " "))
}

fn html_unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
}

/// Strict SSRF guard: only `http`/`https` (no userinfo) are allowed, and the resolved host must not
/// be loopback, RFC1918 private, link-local, unique-local, multicast, unspecified, or cloud-metadata.
pub fn validate_fetch_url(raw: &str, allow_loopback_for_tests: bool) -> Result<(), McpError> {
    let parsed = Url::parse(raw).map_err(|e| McpError::InvalidArguments {
        tool_name: "web_fetch".to_string(),
        message: format!("invalid URL '{raw}': {e}"),
    })?;

    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(McpError::InvalidArguments {
                tool_name: "web_fetch".to_string(),
                message: format!("web_fetch forbids scheme '{other}' (only http/https)"),
            });
        }
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(McpError::InvalidArguments {
            tool_name: "web_fetch".to_string(),
            message: "web_fetch forbids userinfo (username/password) in URLs".to_string(),
        });
    }

    // Resolve the host as an IP literal (no DNS), or fall through to domain resolution. Using
    // `parsed.host()` (not `host_str()`) keeps bracketed IPv6 literals parseable as `IpAddr`.
    match parsed.host() {
        Some(url::Host::Ipv4(ip)) => validate_literal_ip(IpAddr::V4(ip), allow_loopback_for_tests),
        Some(url::Host::Ipv6(ip)) => validate_literal_ip(IpAddr::V6(ip), allow_loopback_for_tests),
        Some(url::Host::Domain(host)) => {
            // Domain host: reject localhost, then resolve and validate every address
            // (DNS-rebinding safe).
            if host.eq_ignore_ascii_case("localhost")
                || host.to_ascii_lowercase().ends_with(".localhost")
            {
                if allow_loopback_for_tests {
                    return Ok(());
                }
                return Err(McpError::InvalidArguments {
                    tool_name: "web_fetch".to_string(),
                    message: format!("web_fetch SSRF guard rejected host '{host}'"),
                });
            }

            let port = parsed.port_or_known_default().unwrap_or(80);
            let addrs = (host, port)
                .to_socket_addrs()
                .map_err(|e| McpError::InvalidArguments {
                    tool_name: "web_fetch".to_string(),
                    message: format!("web_fetch could not resolve host '{host}': {e}"),
                })?;
            let mut resolved_any = false;
            for addr in addrs {
                resolved_any = true;
                if allow_loopback_for_tests && addr.ip().is_loopback() {
                    continue;
                }
                if is_forbidden_ip(addr.ip()) {
                    return Err(McpError::InvalidArguments {
                        tool_name: "web_fetch".to_string(),
                        message: format!(
                            "web_fetch SSRF guard rejected resolved address {} for '{host}'",
                            addr.ip()
                        ),
                    });
                }
            }
            if !resolved_any {
                return Err(McpError::InvalidArguments {
                    tool_name: "web_fetch".to_string(),
                    message: format!("web_fetch could not resolve host '{host}' (no addresses)"),
                });
            }
            Ok(())
        }
        None => Err(McpError::InvalidArguments {
            tool_name: "web_fetch".to_string(),
            message: format!("web_fetch URL '{raw}' has no host"),
        }),
    }
}

/// Reject loopback / RFC1918 / link-local / metadata / unspecified / multicast literal IPs,
/// except loopback under the explicit test-only opt-in.
fn validate_literal_ip(ip: IpAddr, allow_loopback_for_tests: bool) -> Result<(), McpError> {
    if allow_loopback_for_tests && ip.is_loopback() {
        return Ok(());
    }
    if is_forbidden_ip(ip) {
        return Err(McpError::InvalidArguments {
            tool_name: "web_fetch".to_string(),
            message: format!("web_fetch SSRF guard rejected host '{ip}'"),
        });
    }
    Ok(())
}

fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4 == Ipv4Addr::new(169, 254, 169, 254) // cloud metadata
                || v4.octets()[0] == 100 // 100.64.0.0/10 CGNAT
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_unique_local()
                || v6.is_multicast()
                || v6.is_unicast_link_local() // link-local fe80::/10
        }
    }
}

/// Minimal HTML -> Markdown extractor: strips `<script>`/`<style>`/`<nav>`/`<footer>`/`<header>`
/// /`<aside>` blocks, then converts headings, links, lists, paragraphs, and code blocks.
pub fn html_to_markdown(html: &str) -> String {
    let cleaned = strip_blocks(html);
    let with_headings = convert_headings(&cleaned);
    let mut md = with_headings
        .replace("</p>", "\n\n")
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("</li>", "\n");
    // Convert list item markers and code blocks.
    md = static_pre_block_re().replace_all(&md, "\n\n```\n$1\n```\n\n").into_owned();
    md = static_li_re().replace_all(&md, "- ").into_owned();
    md = static_link_re().replace_all(&md, "[$2]($1)").into_owned();
    md = static_tag_re().replace_all(&md, "").into_owned();
    // Collapse excessive blank lines.
    static_blank_re().replace_all(&md, "\n\n").trim().to_string()
}

/// Convert `<h1>`..`<h6>` elements (with optional attributes) into ATX headings, so the marker
/// precedes the heading text.
fn convert_headings(html: &str) -> String {
    static HEADING_RES: LazyLock<Vec<(Regex, String)>> = LazyLock::new(|| {
        (1..=6)
            .map(|level| {
                let re = Regex::new(&format!(r"(?is)<h{level}[^>]*>(.*?)</h{level}>"))
                    .expect("valid heading regex");
                let repl = format!("\n\n{} $1\n\n", "#".repeat(level));
                (re, repl)
            })
            .collect()
    });
    let mut out = html.to_string();
    for (re, repl) in HEADING_RES.iter() {
        out = re.replace_all(&out, repl.as_str()).into_owned();
    }
    out
}

fn strip_blocks(html: &str) -> String {
    // The `regex` crate does not support backreferences, so compile one non-greedy pattern per
    // block-level tag and apply them in sequence (these tags do not meaningfully nest with
    // themselves).
    static BLOCK_RES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        ["script", "style", "nav", "footer", "header", "aside", "form", "iframe"]
            .iter()
            .map(|tag| {
                Regex::new(&format!(r"(?is)<{tag}\b[^>]*>.*?</{tag}>")).expect("valid block regex")
            })
            .collect()
    });
    let mut out = html.to_string();
    for re in BLOCK_RES.iter() {
        out = re.replace_all(&out, "").into_owned();
    }
    out
}

fn static_tag_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("valid tag regex"));
    &RE
}

fn static_li_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<li[^>]*>").expect("valid li regex"));
    &RE
}

fn static_pre_block_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)<pre[^>]*><code[^>]*>(.*?)</code></pre>").expect("valid pre regex")
    });
    &RE
}

fn static_link_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?is)<a[^>]*href="([^"]+)"[^>]*>(.*?)</a>"#).expect("valid link regex")
    });
    &RE
}

fn static_blank_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\n{3,}").expect("valid blank regex"));
    &RE
}

pub struct NexusWebServer {
    backend: Arc<dyn WebMcpBackend>,
}

impl Default for NexusWebServer {
    fn default() -> Self {
        Self::new(Arc::new(HttpWebBackend::new()))
    }
}

impl NexusWebServer {
    pub fn new(backend: Arc<dyn WebMcpBackend>) -> Self {
        Self { backend }
    }
}

#[async_trait]
impl InProcessMcpServer for NexusWebServer {
    fn server_id(&self) -> &str {
        "nexus-web"
    }

    fn domain_summary(&self) -> &str {
        "Native web search & fetch with strict SSRF guard and offline_local_only L2 lock."
    }

    fn tools(&self) -> Vec<McpToolDescriptor> {
        vec![
            McpToolDescriptor::new(
                "nexus-web",
                "web_search",
                "Search the web via a configured provider (brave/tavily/searxng/duckduckgo).",
                json!({
                    "type": "object",
                    "required": ["query"],
                    "properties": {
                        "query": { "type": "string" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 20, "default": 10 },
                        "provider": { "type": "string", "enum": ["brave", "tavily", "searxng", "duckduckgo"] }
                    }
                }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-web",
                "web_fetch",
                "Fetch a URL and extract readable Markdown (script/style/nav/footer stripped, 32 KiB default cap).",
                json!({
                    "type": "object",
                    "required": ["url"],
                    "properties": {
                        "url": { "type": "string" },
                        "max_bytes": { "type": "integer", "minimum": 1, "default": 32768 }
                    }
                }),
                true,
            ),
        ]
    }

    async fn call_tool(
        &self,
        _ctx: &McpCallContext,
        tool_name: &str,
        args: Value,
    ) -> Result<Value, McpError> {
        match tool_name {
            "web_search" => {
                #[derive(Deserialize)]
                struct Args {
                    query: String,
                    #[serde(default = "default_limit")]
                    limit: usize,
                    #[serde(default)]
                    provider: String,
                }
                fn default_limit() -> usize {
                    10
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                let limit = p.limit.clamp(1, 20);
                let items = self.backend.search(&p.query, limit, &p.provider).await?;
                Ok(json!({ "results": items }))
            }
            "web_fetch" => {
                #[derive(Deserialize)]
                struct Args {
                    url: String,
                    #[serde(default = "default_max")]
                    max_bytes: usize,
                }
                fn default_max() -> usize {
                    DEFAULT_FETCH_MAX_BYTES
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                let markdown = self.backend.fetch(&p.url, p.max_bytes).await?;
                Ok(json!({ "url": p.url, "markdown": markdown }))
            }
            _ => Err(McpError::ToolNotFound {
                server_id: self.server_id().to_string(),
                tool_name: tool_name.to_string(),
            }),
        }
    }
}
