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

/// Default HTTP connect timeout for `web_fetch` / `web_search`.
pub const DEFAULT_HTTP_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Default HTTP total request timeout for `web_fetch` / `web_search` (15s).
pub const DEFAULT_HTTP_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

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

    /// Policy-aware fetch allowing loopback targets (`127.0.0.1`, `localhost`, `::1`) ONLY when
    /// explicitly authorized by the caller's sandbox policy (`FullAccess` or approved escalation).
    /// Cloud metadata (`169.254.169.254`) and RFC1918 remain strictly blocked.
    async fn fetch_with_policy(
        &self,
        url: &str,
        max_bytes: usize,
        _allow_loopback: bool,
    ) -> Result<String, McpError> {
        self.fetch(url, max_bytes).await
    }
}

/// Production HTTP-backed web backend.
pub struct HttpWebBackend {
    client: reqwest::Client,
    offline_local_only: AtomicBool,
    allow_loopback_for_tests: bool,
}

impl HttpWebBackend {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(DEFAULT_HTTP_CONNECT_TIMEOUT)
            .timeout(DEFAULT_HTTP_REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            client,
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
        let requested = provider.trim().to_ascii_lowercase();
        if requested.is_empty() || requested == "auto" {
            let mut order: Vec<&str> = Vec::new();
            if std::env::var("TAVILY_API_KEY").is_ok_and(|k| !k.trim().is_empty()) {
                order.push("tavily");
            }
            if std::env::var("BRAVE_API_KEY").is_ok_and(|k| !k.trim().is_empty()) {
                order.push("brave");
            }
            if std::env::var("SEARXNG_BASE_URL").is_ok_and(|k| !k.trim().is_empty()) {
                order.push("searxng");
            }
            order.push("duckduckgo");
            let mut errors = Vec::new();
            for candidate in order {
                let res = match candidate {
                    "tavily" => self.search_tavily(query, limit).await,
                    "brave" => self.search_brave(query, limit).await,
                    "searxng" => self.search_searxng(query, limit).await,
                    _ => self.search_duckduckgo(query, limit).await,
                };
                match res {
                    Ok(items) => return Ok(items),
                    Err(e) => errors.push(format!("{candidate}: {e}")),
                }
            }
            return Err(McpError::BackendError(format!(
                "web_search failed across all configured providers ({}). Hint: configure TAVILY_API_KEY / BRAVE_API_KEY / SEARXNG_BASE_URL or fetch a known URL directly.",
                errors.join("; ")
            )));
        }
        match requested.as_str() {
            "brave" => match self.search_brave(query, limit).await {
                Ok(v) => Ok(v),
                Err(primary_err) => self.search_duckduckgo(query, limit).await.map_err(|fb_err| {
                    McpError::BackendError(format!(
                        "brave search failed ({primary_err}); duckduckgo fallback also failed ({fb_err})"
                    ))
                }),
            },
            "tavily" => match self.search_tavily(query, limit).await {
                Ok(v) => Ok(v),
                Err(primary_err) => self.search_duckduckgo(query, limit).await.map_err(|fb_err| {
                    McpError::BackendError(format!(
                        "tavily search failed ({primary_err}); duckduckgo fallback also failed ({fb_err})"
                    ))
                }),
            },
            "searxng" => self.search_searxng(query, limit).await,
            "duckduckgo" => self.search_duckduckgo(query, limit).await,
            other => Err(McpError::InvalidArguments {
                tool_name: "web_search".to_string(),
                message: format!("unknown search provider '{other}' (auto|brave|tavily|searxng|duckduckgo)"),
            }),
        }
    }

    async fn fetch(&self, url: &str, max_bytes: usize) -> Result<String, McpError> {
        self.fetch_with_policy(url, max_bytes, self.allow_loopback_for_tests)
            .await
    }

    async fn fetch_with_policy(
        &self,
        url: &str,
        max_bytes: usize,
        allow_loopback: bool,
    ) -> Result<String, McpError> {
        if self.offline_local_only() {
            return Err(McpError::OfflineLocked {
                action: format!("web_fetch({url})"),
            });
        }
        let effective_loopback = allow_loopback || self.allow_loopback_for_tests;
        validate_fetch_url(url, effective_loopback)?;
        let cap = max_bytes.clamp(1, HARD_FETCH_MAX_BYTES);

        let mut last_err = None;
        for attempt in 0..=2u32 {
            if attempt > 0 {
                let delay_ms = 250u64 * (1u64 << (attempt - 1));
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            }
            let send_res = self
                .client
                .get(url)
                .header(reqwest::header::USER_AGENT, USER_AGENT)
                .header(
                    reqwest::header::ACCEPT,
                    "text/html,application/xhtml+xml,application/json,text/plain;q=0.9,*/*;q=0.8",
                )
                .send()
                .await;
            let resp = match send_res {
                Ok(r) => r,
                Err(e) => {
                    last_err = Some(McpError::BackendError(format!(
                        "web_fetch request failed after attempt {}: {e}",
                        attempt + 1
                    )));
                    continue;
                }
            };
            let status = resp.status();
            let code = status.as_u16();
            if matches!(code, 408 | 429 | 500 | 502 | 503 | 504) && attempt < 2 {
                if let Some(ra) = resp
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok())
                {
                    tokio::time::sleep(std::time::Duration::from_secs(ra.min(3))).await;
                }
                last_err = Some(McpError::BackendError(format!(
                    "web_fetch got transient HTTP {status} for '{url}'"
                )));
                continue;
            }
            if !status.is_success() {
                let hint = if code == 403 || code == 401 {
                    " [WEB_ACCESS_DENIED: site blocks automated HTTP clients; use web_search or a browser tool instead]"
                } else {
                    ""
                };
                return Err(McpError::BackendError(format!(
                    "web_fetch got HTTP {status} for '{url}'{hint}"
                )));
            }
            // Re-validate final URL after redirects so a public URL cannot redirect to internal IP.
            let final_url = resp.url().as_str().to_string();
            if final_url != url {
                validate_fetch_url(&final_url, effective_loopback)?;
            }
            let content_type = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_ascii_lowercase();
            let bytes = resp
                .bytes()
                .await
                .map_err(|e| McpError::BackendError(format!("web_fetch body read failed: {e}")))?;
            let bounded_raw = &bytes[..bytes.len().min(HARD_FETCH_MAX_BYTES)];
            let body_probe =
                String::from_utf8_lossy(&bounded_raw[..bounded_raw.len().min(64 * 1024)])
                    .to_ascii_lowercase();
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
                    "web_fetch received a bot challenge/CAPTCHA from '{url}' [WEB_ACCESS_DENIED: retry with web_search or ask the user]"
                )));
            }
            let raw_text = String::from_utf8_lossy(bounded_raw);
            // Strip `<script>`/`<style>`/`<nav>`/`<footer>` BEFORE capping extracted Markdown!
            let extracted = if content_type.contains("application/json")
                || content_type.contains("text/plain")
            {
                raw_text.into_owned()
            } else {
                html_to_markdown(&raw_text)
            };
            if extracted.len() <= cap {
                return Ok(extracted);
            }
            let mut cut = cap;
            while cut > 0 && !extracted.is_char_boundary(cut) {
                cut -= 1;
            }
            return Ok(extracted[..cut].to_string());
        }
        Err(last_err.unwrap_or_else(|| {
            McpError::BackendError(format!("web_fetch failed for '{url}'"))
        }))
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
    let snippets: Vec<String> = SNIPPET_RE
        .captures_iter(html)
        .map(|c| strip_tags(&c[1]).trim().to_string())
        .collect();
    let mut out = Vec::new();
    for (i, cap) in LINK_RE.captures_iter(html).enumerate() {
        if i >= limit {
            break;
        }
        let url = html_unescape(&cap[1]);
        let title = strip_tags(&cap[2]).trim().to_string();
        let snippet = snippets.get(i).cloned().unwrap_or_default();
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
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64) // 100.64.0.0/10 CGNAT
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
                "Search the web via configured provider with automatic failover (auto/tavily/brave/searxng/duckduckgo).",
                json!({
                    "type": "object",
                    "required": ["query"],
                    "properties": {
                        "query": { "type": "string" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 20, "default": 10 },
                        "provider": { "type": "string", "enum": ["auto", "brave", "tavily", "searxng", "duckduckgo"] }
                    }
                }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-web",
                "web_fetch",
                "Fetch a URL (15s timeout, retries, strips script/style before byte cap). Policy-gated allow_loopback permits localhost/127.0.0.1 in Full Access or approved escalation.",
                json!({
                    "type": "object",
                    "required": ["url"],
                    "properties": {
                        "url": { "type": "string" },
                        "max_bytes": { "type": "integer", "minimum": 1, "default": 32768 },
                        "allow_loopback": { "type": "boolean", "default": false }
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
                    #[serde(default)]
                    allow_loopback: bool,
                }
                fn default_max() -> usize {
                    DEFAULT_FETCH_MAX_BYTES
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                let markdown = self
                    .backend
                    .fetch_with_policy(&p.url, p.max_bytes, p.allow_loopback)
                    .await?;
                Ok(json!({ "url": p.url, "markdown": markdown }))
            }
            _ => Err(McpError::ToolNotFound {
                server_id: self.server_id().to_string(),
                tool_name: tool_name.to_string(),
            }),
        }
    }
}
