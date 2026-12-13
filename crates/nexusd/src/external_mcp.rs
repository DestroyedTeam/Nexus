//! External MCP 2025-03-26 registry for `nexusd`.
//!
//! Mounts user-configured external MCP servers over two transports:
//!   * `stdio`  — via the Seatbelt-enforced process pool in `nexus-mcp::ExternalMcpBroker`
//!   * `StreamableHttp` — via `reqwest` with `Mcp-Session-Id` session resumption
//!
//! Performs a live `initialize` + `tools/list` discovery on mount, exposes the MCP 2025-03-26
//! `resources/list`/`resources/read` and `prompts/list`/`prompts/get` JSON-RPC methods, and
//! atomically persists server configs to `external_mcp_servers.json` so mounts survive restarts.

use nexus_mcp::{
    ExternalMcpBroker, ExternalMcpSpawnSpec, McpToolDescriptor, SeatbeltExecutionMode,
    SeatbeltProfileSpec, resolve_program_seatbelt_read_paths,
};
use nexus_types::{
    ExternalMcpServerConfig, ExternalMcpTransport, McpPromptDescriptor, McpResourceDescriptor,
    McpServerStatusSummary,
};
use nexus_vault::NexusVault;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
/// Prefix marking an on-disk `external_mcp_servers.json` value sealed inside `NexusVault`.
pub(crate) const VAULT_SECRET_REF_PREFIX: &str = "$vault:";
/// Maximum HTTP response body size (4 MiB) preventing single-response OOM.
const MAX_HTTP_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const HTTP_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const HTTP_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Validates an external MCP `server_id`, blocking reserved `nexus-*` prefixes (which would
/// hijack first-party in-process MCP servers) and separator/path characters (`__`, `/`, `..`).
pub(crate) fn validate_external_server_id(server_id: &str) -> Result<(), String> {
    let trimmed = server_id.trim();
    if trimmed.is_empty() || trimmed != server_id {
        return Err("external MCP server_id must be non-empty and trimmed".to_string());
    }
    if trimmed.len() > 64 {
        return Err("external MCP server_id must be <= 64 characters".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "nexus" || lower.starts_with("nexus-") || lower.starts_with("nexus_") {
        return Err(format!(
            "external MCP server_id '{server_id}' uses reserved built-in prefix 'nexus-*'"
        ));
    }
    if trimmed.contains("__")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.bytes().any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return Err(format!(
            "external MCP server_id '{server_id}' contains forbidden characters"
        ));
    }
    Ok(())
}

/// Validates Streamable HTTP external MCP endpoint URLs (strictly http/https, blocks cloud metadata IPs).
fn validate_external_http_url(url: &str) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("invalid MCP HTTP URL '{url}': {e}"))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(format!(
                "unsupported external MCP URL scheme '{other}' (only http/https allowed)"
            ));
        }
    }
    if let Some(host) = parsed.host_str() {
        let lower = host.to_ascii_lowercase();
        if lower == "169.254.169.254"
            || lower == "metadata.google.internal"
            || lower == "[fd00:ec2::254]"
            || lower == "fd00:ec2::254"
        {
            return Err(format!(
                "external MCP URL host '{host}' blocked by metadata SSRF guard"
            ));
        }
    }
    Ok(())
}

/// Returns `true` if an external MCP `env` or HTTP `header` entry carries a secret/credential
/// that MUST NOT be persisted in plaintext to `external_mcp_servers.json` on disk.
pub(crate) fn is_sensitive_mcp_secret(key: &str, value: &str) -> bool {
    let lower_k = key.trim().to_ascii_lowercase();
    let sensitive_key = lower_k == "authorization"
        || lower_k == "proxy-authorization"
        || lower_k == "cookie"
        || lower_k == "set-cookie"
        || lower_k.ends_with("_key")
        || lower_k.ends_with("-key")
        || lower_k.contains("secret")
        || lower_k.contains("token")
        || lower_k.contains("password")
        || lower_k.contains("passwd")
        || lower_k.contains("api_key")
        || lower_k.contains("api-key")
        || lower_k.contains("apikey")
        || lower_k.contains("auth")
        || lower_k.contains("bearer")
        || lower_k.contains("credential")
        || lower_k.contains("private_key")
        || lower_k.contains("private-key")
        || lower_k.contains("signing_key")
        || lower_k.contains("signing-key")
        || lower_k.contains("access_key")
        || lower_k.contains("access-key");
    if sensitive_key {
        return true;
    }
    let trimmed_v = value.trim();
    let lower_v = trimmed_v.to_ascii_lowercase();
    lower_v.starts_with("bearer ")
        || lower_v.starts_with("basic ")
        || trimmed_v.starts_with("sk-")
        || trimmed_v.starts_with("sk_")
        || trimmed_v.starts_with("ghp_")
        || trimmed_v.starts_with("gho_")
        || trimmed_v.starts_with("github_pat_")
        || trimmed_v.starts_with("glpat-")
        || trimmed_v.starts_with("xoxb-")
        || trimmed_v.starts_with("xoxp-")
        || trimmed_v.starts_with("AIza")
        || trimmed_v.starts_with("AKIA")
        || trimmed_v.starts_with("-----BEGIN ")
}

/// Returns a disk-safe clone of `cfg` with sensitive `env` / HTTP `headers` stripped so
/// `external_mcp_servers.json` never persists plaintext credentials while in-memory configs stay
/// usable for the active daemon session.
pub(crate) fn sanitize_config_for_persistence(
    cfg: &ExternalMcpServerConfig,
) -> ExternalMcpServerConfig {
    let mut sanitized = cfg.clone();
    match &mut sanitized.transport {
        ExternalMcpTransport::Stdio { env, .. } => {
            env.retain(|k, v| !is_sensitive_mcp_secret(k, v));
        }
        ExternalMcpTransport::StreamableHttp { headers, .. } => {
            headers.retain(|k, v| !is_sensitive_mcp_secret(k, v));
        }
    }
    sanitized
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn external_mcp_cred_id(server_id: &str, scope_kind: &str, key: &str) -> String {
    let digest = blake3::hash(format!("{server_id}\0{scope_kind}\0{key}").as_bytes()).to_hex();
    format!("ext_mcp_{scope_kind}_{}", &digest[..24])
}

/// Seals sensitive `env` / `headers` entries of `cfg` into `vault` and replaces them with
/// `"$vault:<cred_id>"` references so zero plaintext secrets ever hit `external_mcp_servers.json`.
/// Fails closed (removes the entry) if vault sealing fails.
fn seal_config_for_persistence(
    cfg: &ExternalMcpServerConfig,
    vault: &NexusVault,
) -> ExternalMcpServerConfig {
    let mut disk_cfg = cfg.clone();
    let now = now_epoch_ms();
    match &mut disk_cfg.transport {
        ExternalMcpTransport::Stdio { env, .. } => {
            let mut next = BTreeMap::new();
            for (k, v) in std::mem::take(env) {
                if v.starts_with(VAULT_SECRET_REF_PREFIX) {
                    next.insert(k, v);
                } else if is_sensitive_mcp_secret(&k, &v) {
                    let cred_id = external_mcp_cred_id(&cfg.server_id, "env", &k);
                    let label = format!("external_mcp:{}:env:{k}", cfg.server_id);
                    match vault.store_credential(&cred_id, &label, v.as_bytes(), now) {
                        Ok(_) => {
                            next.insert(k, format!("{VAULT_SECRET_REF_PREFIX}{cred_id}"));
                        }
                        Err(err) => {
                            tracing::warn!(
                                server_id = %cfg.server_id,
                                key = %k,
                                %err,
                                "failed to seal external MCP env secret into vault; omitting from disk"
                            );
                        }
                    }
                } else {
                    next.insert(k, v);
                }
            }
            *env = next;
        }
        ExternalMcpTransport::StreamableHttp { headers, .. } => {
            let mut next = BTreeMap::new();
            for (k, v) in std::mem::take(headers) {
                if v.starts_with(VAULT_SECRET_REF_PREFIX) {
                    next.insert(k, v);
                } else if is_sensitive_mcp_secret(&k, &v) {
                    let cred_id = external_mcp_cred_id(&cfg.server_id, "header", &k);
                    let label = format!("external_mcp:{}:header:{k}", cfg.server_id);
                    match vault.store_credential(&cred_id, &label, v.as_bytes(), now) {
                        Ok(_) => {
                            next.insert(k, format!("{VAULT_SECRET_REF_PREFIX}{cred_id}"));
                        }
                        Err(err) => {
                            tracing::warn!(
                                server_id = %cfg.server_id,
                                key = %k,
                                %err,
                                "failed to seal external MCP header secret into vault; omitting from disk"
                            );
                        }
                    }
                } else {
                    next.insert(k, v);
                }
            }
            *headers = next;
        }
    }
    disk_cfg
}

/// Resolves any `"$vault:<cred_id>"` references in `cfg` back to their unsealed values from `vault`.
fn resolve_vault_secrets_in_config(vault: &NexusVault, cfg: &mut ExternalMcpServerConfig) {
    let entries: &mut BTreeMap<String, String> = match &mut cfg.transport {
        ExternalMcpTransport::Stdio { env, .. } => env,
        ExternalMcpTransport::StreamableHttp { headers, .. } => headers,
    };
    let mut unresolved_keys = Vec::new();
    for (k, v) in entries.iter_mut() {
        if let Some(cred_id) = v.strip_prefix(VAULT_SECRET_REF_PREFIX) {
            match vault.with_unsealed_credential(cred_id, |bytes| {
                String::from_utf8(bytes.to_vec()).ok()
            }) {
                Ok(Some(plaintext)) => {
                    *v = plaintext;
                }
                Ok(None) => {
                    tracing::warn!(
                        server_id = %cfg.server_id,
                        key = %k,
                        cred_id = %cred_id,
                        "external MCP vault secret is not valid UTF-8; dropping entry"
                    );
                    unresolved_keys.push(k.clone());
                }
                Err(err) => {
                    tracing::warn!(
                        server_id = %cfg.server_id,
                        key = %k,
                        cred_id = %cred_id,
                        %err,
                        "failed to unseal external MCP vault secret on reload; dropping entry"
                    );
                    unresolved_keys.push(k.clone());
                }
            }
        }
    }
    for k in unresolved_keys {
        entries.remove(&k);
    }
}

fn is_loopback_http_url(url: &str) -> bool {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .is_some_and(|host| {
            host == "localhost"
                || host == "127.0.0.1"
                || host == "::1"
                || host == "[::1]"
        })
}

/// Atomically writes `bytes` to `path` with strict `0o600` permissions + `sync_all` + rename.
fn atomic_write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".{}.tmp.{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("mcp"),
        ulid::Ulid::new()
    ));
    let res = (|| -> std::io::Result<()> {
        let mut oo = std::fs::OpenOptions::new();
        oo.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            oo.mode(0o600);
        }
        let mut f = oo.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Concatenates every `content[].text` part of an MCP `tools/call` result into a single string.
fn extract_text_content(result: &Value) -> String {
    let mut out = String::new();
    if let Some(content) = result.get("content").and_then(Value::as_array) {
        for part in content {
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                out.push_str(text);
            }
        }
    }
    out
}

/// Parses a `tools/list` result into qualified `McpToolDescriptor`s bound to `server_id`.
fn parse_tools(server_id: &str, result: &Value) -> Vec<McpToolDescriptor> {
    let Some(tools) = result.get("tools").and_then(Value::as_array) else {
        return Vec::new();
    };
    tools
        .iter()
        .map(|t| {
            let name = t
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let description = t
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let input_schema = t
                .get("inputSchema")
                .cloned()
                .unwrap_or_else(|| json!({ "type": "object" }));
            McpToolDescriptor::new(server_id, name, description, input_schema, false)
        })
        .collect()
}

/// Extracts the `data:` payloads of a `text/event-stream` body. Multi-line `data:` fields are
/// joined with newlines per the SSE spec; `event:`/`id:`/comment lines are ignored.
fn sse_data_frames(text: &str) -> Vec<String> {
    let mut frames = Vec::new();
    let mut current = String::new();
    let mut in_data = false;
    for line in text.lines() {
        if let Some(data) = line.strip_prefix("data:") {
            let data = data.strip_prefix(' ').unwrap_or(data);
            if !current.is_empty() {
                current.push('\n');
            }
            current.push_str(data);
            in_data = true;
        } else if line.is_empty() && in_data {
            frames.push(std::mem::take(&mut current));
            in_data = false;
        }
        // other field/comment lines are ignored
    }
    if in_data && !current.is_empty() {
        frames.push(current);
    }
    frames
}

/// Parses an SSE `text/event-stream` body into the JSON-RPC response, flagging any
/// `notifications/tools/list_changed` frame for a follow-up `tools/list` refresh. The response is
/// the frame carrying an `id`/`result`/`error` (a notification only carries `method`).
fn parse_sse_jsonrpc(
    server_id: &str,
    text: &str,
    http_tools_changed: &Mutex<BTreeMap<String, bool>>,
) -> Value {
    let mut response = Value::Null;
    for frame in sse_data_frames(text) {
        let Ok(v) = serde_json::from_str::<Value>(frame.trim()) else {
            continue;
        };
        if let Some(method) = v.get("method").and_then(Value::as_str)
            && method == "notifications/tools/list_changed"
        {
            http_tools_changed.lock().insert(server_id.to_string(), true);
        }
        if v.get("id").is_some() || v.get("result").is_some() || v.get("error").is_some() {
            response = v;
        }
    }
    // Fallback: some servers send a bare JSON-RPC payload without SSE framing.
    if response.is_null()
        && let Ok(v) = serde_json::from_str::<Value>(text.trim())
    {
        response = v;
    }
    if response.is_null() {
        response = json!({ "error": { "code": -32700, "message": "unparseable SSE response" } });
    }
    response
}

/// Unified registry of configured + live external MCP servers (stdio and Streamable HTTP).
pub(crate) struct ExternalMcpRegistry {
    stdio: ExternalMcpBroker,
    http: reqwest::Client,
    user_home_dir: PathBuf,
    vault: Option<Arc<NexusVault>>,
    offline_local_only_override: Mutex<Option<bool>>,
    configs: Mutex<BTreeMap<String, ExternalMcpServerConfig>>,
    tools: Mutex<BTreeMap<String, Vec<McpToolDescriptor>>>,
    http_sessions: Mutex<BTreeMap<String, String>>,
    /// `server_id -> true` set when an SSE response carried `notifications/tools/list_changed`.
    http_tools_changed: Mutex<BTreeMap<String, bool>>,
    /// Freshly re-discovered tool lists pending propagation to `lazy_tools` + `session_tools`.
    refreshed_tools: Mutex<BTreeMap<String, Vec<McpToolDescriptor>>>,
    persist_path: PathBuf,
}

impl ExternalMcpRegistry {
    pub(crate) fn new(nexus_data_dir: PathBuf, user_home_dir: PathBuf) -> Self {
        let persist_path = nexus_data_dir.join("external_mcp_servers.json");
        let stdio = ExternalMcpBroker::with_execution_mode(
            nexus_data_dir,
            user_home_dir.clone(),
            SeatbeltExecutionMode::EnforceSandboxExec,
        );
        let http = reqwest::Client::builder()
            .connect_timeout(HTTP_CONNECT_TIMEOUT)
            .timeout(HTTP_REQUEST_TIMEOUT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let registry = Self {
            stdio,
            http,
            user_home_dir,
            vault: None,
            offline_local_only_override: Mutex::new(None),
            configs: Mutex::new(BTreeMap::new()),
            tools: Mutex::new(BTreeMap::new()),
            http_sessions: Mutex::new(BTreeMap::new()),
            http_tools_changed: Mutex::new(BTreeMap::new()),
            refreshed_tools: Mutex::new(BTreeMap::new()),
            persist_path,
        };
        registry.load_configs_from_disk();
        registry
    }

    /// Attaches a `NexusVault` so sensitive external MCP `env` / HTTP `headers` are sealed via
    /// per-secret DEK envelopes instead of discarded on disk, and immediately resolves any
    /// `$vault:<cred_id>` references loaded from `external_mcp_servers.json`.
    #[allow(dead_code)]
    pub(crate) fn with_vault(mut self, vault: Arc<NexusVault>) -> Self {
        self.vault = Some(vault);
        self.resolve_loaded_vault_secrets();
        self
    }

    /// Explicitly overrides `offline_local_only` enforcement for spawned external MCP servers.
    #[allow(dead_code)]
    pub(crate) fn set_offline_local_only(&self, offline: bool) {
        *self.offline_local_only_override.lock() = Some(offline);
    }

    /// Returns whether outbound network access must be blocked for external MCP servers.
    pub(crate) fn is_offline_local_only(&self) -> bool {
        if let Some(explicit) = *self.offline_local_only_override.lock() {
            return explicit;
        }
        self.vault
            .as_ref()
            .and_then(|v| v.redacted_config_view().ok())
            .and_then(|view| {
                view.pointer("/security/offline_local_only")
                    .and_then(Value::as_bool)
            })
            .unwrap_or(false)
    }

    fn resolve_loaded_vault_secrets(&self) {
        let Some(ref vault) = self.vault else {
            return;
        };
        let mut guard = self.configs.lock();
        for cfg in guard.values_mut() {
            resolve_vault_secrets_in_config(vault, cfg);
        }
    }

    fn load_configs_from_disk(&self) {
        let Ok(content) = std::fs::read_to_string(&self.persist_path) else {
            return;
        };
        if let Ok(configs) = serde_json::from_str::<Vec<ExternalMcpServerConfig>>(&content) {
            for mut cfg in configs {
                if let Some(ref vault) = self.vault {
                    resolve_vault_secrets_in_config(vault, &mut cfg);
                }
                self.configs.lock().insert(cfg.server_id.clone(), cfg);
            }
        }
    }

    fn persist_configs(&self) {
        let configs: Vec<ExternalMcpServerConfig> = self
            .configs
            .lock()
            .values()
            .map(|cfg| match &self.vault {
                Some(vault) => seal_config_for_persistence(cfg, vault),
                None => sanitize_config_for_persistence(cfg),
            })
            .collect();
        if let Ok(bytes) = serde_json::to_vec_pretty(&configs) {
            let _ = atomic_write_private(&self.persist_path, &bytes);
        }
    }

    /// Mounts (or replaces) an external MCP server, performing live discovery and persisting it.
    pub(crate) async fn upsert(
        &self,
        config: ExternalMcpServerConfig,
    ) -> Result<Vec<McpToolDescriptor>, String> {
        validate_external_server_id(&config.server_id)?;
        let tools = match &config.transport {
            ExternalMcpTransport::Stdio { command, args, env } => {
                self.upsert_stdio(&config, command, args, env).await?
            }
            ExternalMcpTransport::StreamableHttp { url, headers } => {
                self.upsert_http(&config, url, headers).await?
            }
        };
        self.configs
            .lock()
            .insert(config.server_id.clone(), config.clone());
        self.tools
            .lock()
            .insert(config.server_id.clone(), tools.clone());
        self.persist_configs();
        Ok(tools)
    }

    async fn upsert_stdio(
        &self,
        config: &ExternalMcpServerConfig,
        command: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
    ) -> Result<Vec<McpToolDescriptor>, String> {
        // Stop any pre-existing instance with the same server_id before respawning.
        let _ = self.stdio.uninstall(&config.server_id).await;

        let allow_network_outbound = !self.is_offline_local_only();
        let spec = ExternalMcpSpawnSpec {
            server_id: config.server_id.clone(),
            program: command.to_string(),
            args: args.to_vec(),
            cwd: None,
            allowed_env: env.clone(),
            seatbelt: stdio_seatbelt_spec(
                command,
                args,
                &self.user_home_dir,
                env,
                allow_network_outbound,
            ),
        };
        self.stdio
            .spawn_server(spec)
            .await
            .map_err(|e| e.to_string())?;
        if let Err(e) = self
            .stdio
            .call_jsonrpc(
                &config.server_id,
                "initialize",
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": { "name": "nexusd", "version": "3.0" }
                }),
            )
            .await
        {
            let _ = self.stdio.uninstall(&config.server_id).await;
            return Err(e.to_string());
        }
        let list = match self
            .stdio
            .call_jsonrpc(&config.server_id, "tools/list", json!({}))
            .await
        {
            Ok(list) => list,
            Err(e) => {
                let _ = self.stdio.uninstall(&config.server_id).await;
                return Err(e.to_string());
            }
        };
        Ok(parse_tools(&config.server_id, &list))
    }

    async fn upsert_http(
        &self,
        config: &ExternalMcpServerConfig,
        url: &str,
        headers: &BTreeMap<String, String>,
    ) -> Result<Vec<McpToolDescriptor>, String> {
        self.http_sessions.lock().remove(&config.server_id);
        let _ = self
            .http_jsonrpc(
                config,
                url,
                headers,
                "initialize",
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": { "name": "nexusd", "version": "3.0" }
                }),
            )
            .await?;
        let list = self
            .http_jsonrpc(config, url, headers, "tools/list", json!({}))
            .await?;
        Ok(parse_tools(&config.server_id, &list))
    }

    async fn http_jsonrpc(
        &self,
        config: &ExternalMcpServerConfig,
        url: &str,
        headers: &BTreeMap<String, String>,
        method: &str,
        params: Value,
    ) -> Result<Value, String> {
        validate_external_http_url(url)?;
        if self.is_offline_local_only() && !is_loopback_http_url(url) {
            return Err(format!(
                "external MCP HTTP server '{}' blocked: outbound network disabled by security.offline_local_only",
                config.server_id
            ));
        }
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })
            .to_string();
        let mut req = self
            .http
            .post(url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            // The TDD reference server (and many Streamable HTTP servers) close after each
            // response, so never reuse the connection across requests.
            .header("Connection", "close");
        if let Some(sid) = self.http_sessions.lock().get(&config.server_id) {
            req = req.header("Mcp-Session-Id", sid.clone());
        }
        for (k, v) in headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let resp = req
            .body(body)
            .send()
            .await
            .map_err(|e| format!("HTTP MCP '{}' request '{}' failed: {e}", config.server_id, method))?;
        if let Some(sid) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
        {
            self.http_sessions
                .lock()
                .insert(config.server_id.clone(), sid.to_string());
        }
        let is_sse = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/event-stream"));
        let mut resp = resp;
        let mut raw_body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
            if raw_body.len().saturating_add(chunk.len()) > MAX_HTTP_RESPONSE_BYTES {
                return Err(format!(
                    "HTTP MCP '{}' response exceeded maximum size limit ({MAX_HTTP_RESPONSE_BYTES} bytes)",
                    config.server_id
                ));
            }
            raw_body.extend_from_slice(&chunk);
        }
        let text = String::from_utf8(raw_body).map_err(|e| {
            format!(
                "HTTP MCP '{}' returned non-UTF-8 body on '{}': {e}",
                config.server_id, method
            )
        })?;

        // Streamable HTTP SSE: the JSON-RPC response (and possibly a
        // `notifications/tools/list_changed` frame) arrives as `data:` SSE events.
        let v: Value = if is_sse || text.contains("data:") {
            parse_sse_jsonrpc(&config.server_id, &text, &self.http_tools_changed)
        } else {
            serde_json::from_str(&text).map_err(|e| {
                format!(
                    "HTTP MCP '{}' response parse failed on '{}': {e}",
                    config.server_id, method
                )
            })?
        };
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            return Err(format!(
                "JSON-RPC error from '{}' on '{}': {err}",
                config.server_id, method
            ));
        }
        Ok(v.get("result").cloned().unwrap_or(Value::Null))
    }

    /// Tear down and remove an external MCP server (idempotent).
    pub(crate) async fn remove(&self, server_id: &str) -> bool {
        let config = self.configs.lock().get(server_id).cloned();
        let had = config.is_some();
        if let Some(cfg) = &config
            && matches!(cfg.transport, ExternalMcpTransport::Stdio { .. })
        {
            let _ = self.stdio.uninstall(server_id).await;
        }
        self.http_sessions.lock().remove(server_id);
        self.tools.lock().remove(server_id);
        self.configs.lock().remove(server_id);
        if let (Some(vault), Some(cfg)) = (&self.vault, &config) {
            match &cfg.transport {
                ExternalMcpTransport::Stdio { env, .. } => {
                    for (k, v) in env {
                        if is_sensitive_mcp_secret(k, v) {
                            let cred_id = external_mcp_cred_id(server_id, "env", k);
                            let _ = vault.delete_secret(&cred_id);
                        }
                    }
                }
                ExternalMcpTransport::StreamableHttp { headers, .. } => {
                    for (k, v) in headers {
                        if is_sensitive_mcp_secret(k, v) {
                            let cred_id = external_mcp_cred_id(server_id, "header", k);
                            let _ = vault.delete_secret(&cred_id);
                        }
                    }
                }
            }
        }
        self.persist_configs();
        had
    }

    /// Hot-restart an external MCP server: teardown live runtime state then re-mount from the
    /// persisted config without erasing the persisted configuration if startup fails or if the
    /// server was concurrently removed.
    pub(crate) async fn restart(
        &self,
        server_id: &str,
    ) -> Result<Vec<McpToolDescriptor>, String> {
        let config = self
            .configs
            .lock()
            .get(server_id)
            .cloned()
            .ok_or_else(|| format!("external MCP server '{server_id}' not found"))?;
        if matches!(config.transport, ExternalMcpTransport::Stdio { .. }) {
            let _ = self.stdio.uninstall(server_id).await;
        }
        self.http_sessions.lock().remove(server_id);
        self.tools.lock().remove(server_id);

        let tools = match &config.transport {
            ExternalMcpTransport::Stdio { command, args, env } => {
                self.upsert_stdio(&config, command, args, env).await?
            }
            ExternalMcpTransport::StreamableHttp { url, headers } => {
                self.upsert_http(&config, url, headers).await?
            }
        };

        // Guard against concurrent `remove()` while startup was in flight so a removed server
        // never leaves an orphan child or resurrects in `self.tools`.
        if !self.configs.lock().contains_key(server_id) {
            if matches!(config.transport, ExternalMcpTransport::Stdio { .. }) {
                let _ = self.stdio.uninstall(server_id).await;
            }
            self.http_sessions.lock().remove(server_id);
            return Err(format!(
                "external MCP server '{server_id}' was removed during restart"
            ));
        }

        self.tools
            .lock()
            .insert(config.server_id.clone(), tools.clone());
        Ok(tools)
    }

    fn config_for(&self, server_id: &str) -> Result<ExternalMcpServerConfig, String> {
        self.configs
            .lock()
            .get(server_id)
            .cloned()
            .ok_or_else(|| format!("external MCP server '{server_id}' not found"))
    }

    pub(crate) fn config(&self, server_id: &str) -> Option<ExternalMcpServerConfig> {
        self.configs.lock().get(server_id).cloned()
    }

    /// Invokes `tools/call` and returns the concatenated text content.
    pub(crate) async fn call_tool(
        &self,
        server_id: &str,
        tool_name: &str,
        args: Value,
    ) -> Result<String, String> {
        let config = self.config_for(server_id)?;
        let result = match &config.transport {
            ExternalMcpTransport::Stdio { .. } => self
                .stdio
                .call_jsonrpc(
                    server_id,
                    "tools/call",
                    json!({ "name": tool_name, "arguments": args }),
                )
                .await
                .map_err(|e| e.to_string())?,
            ExternalMcpTransport::StreamableHttp { url, headers } => {
                self.http_jsonrpc(
                    &config,
                    url,
                    headers,
                    "tools/call",
                    json!({ "name": tool_name, "arguments": args }),
                )
                .await?
            }
        };
        // A `notifications/tools/list_changed` notification may have been drained alongside the
        // response; refresh the discovered tool list so callers can hot-swap without a restart.
        self.maybe_refresh_tools(&config).await;
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            let detail = extract_text_content(&result);
            let detail = if detail.is_empty() {
                result
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("MCP server reported an error")
                    .to_string()
            } else {
                detail
            };
            return Err(format!("MCP tool returned isError: {detail}"));
        }
        let text = extract_text_content(&result);
        if text.is_empty() {
            Ok(result.to_string())
        } else {
            Ok(text)
        }
    }

    /// If the server signalled `notifications/tools/list_changed`, re-runs `tools/list`, updates the
    /// cached descriptors, and stages them for propagation to `lazy_tools` + `session_tools`.
    async fn maybe_refresh_tools(&self, config: &ExternalMcpServerConfig) {
        let changed = match &config.transport {
            ExternalMcpTransport::Stdio { .. } => {
                self.stdio.take_tools_list_changed(&config.server_id).await
            }
            ExternalMcpTransport::StreamableHttp { .. } => self
                .http_tools_changed
                .lock()
                .remove(&config.server_id)
                .unwrap_or(false),
        };
        if !changed {
            return;
        }
        if let Ok(result) = self.call(config, "tools/list", json!({})).await {
            let tools = parse_tools(&config.server_id, &result);
            self.tools
                .lock()
                .insert(config.server_id.clone(), tools.clone());
            self.refreshed_tools
                .lock()
                .insert(config.server_id.clone(), tools);
        }
    }

    /// Pops the freshly re-discovered tool list for `server_id` (if any) for the ecosystem hub to
    /// propagate into the master and per-session `LazyToolAssembler`s.
    pub(crate) fn take_refreshed_tools(&self, server_id: &str) -> Option<Vec<McpToolDescriptor>> {
        self.refreshed_tools.lock().remove(server_id)
    }

    pub(crate) async fn list_resources(
        &self,
        server_id: &str,
    ) -> Result<Vec<McpResourceDescriptor>, String> {
        let config = self.config_for(server_id)?;
        let result = self.call(&config, "resources/list", json!({})).await?;
        let mut out = Vec::new();
        if let Some(arr) = result.get("resources").and_then(Value::as_array) {
            for r in arr {
                out.push(McpResourceDescriptor {
                    server_id: server_id.to_string(),
                    uri: r
                        .get("uri")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    name: r
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    description: r
                        .get("description")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    mime_type: r
                        .get("mimeType")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                });
            }
        }
        Ok(out)
    }

    pub(crate) async fn read_resource(
        &self,
        server_id: &str,
        uri: &str,
    ) -> Result<(Option<String>, String), String> {
        let config = self.config_for(server_id)?;
        let result = self
            .call(&config, "resources/read", json!({ "uri": uri }))
            .await?;
        let contents = result.get("contents").and_then(Value::as_array);
        let first = contents.and_then(|c| c.first());
        let text = first
            .and_then(|c| c.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mime = first
            .and_then(|c| c.get("mimeType"))
            .and_then(Value::as_str)
            .map(str::to_string);
        Ok((mime, text))
    }

    pub(crate) async fn list_prompts(
        &self,
        server_id: &str,
    ) -> Result<Vec<McpPromptDescriptor>, String> {
        let config = self.config_for(server_id)?;
        let result = self.call(&config, "prompts/list", json!({})).await?;
        let mut out = Vec::new();
        if let Some(arr) = result.get("prompts").and_then(Value::as_array) {
            for p in arr {
                let arguments = p
                    .get("arguments")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.get("name").and_then(Value::as_str))
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                out.push(McpPromptDescriptor {
                    server_id: server_id.to_string(),
                    name: p
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    description: p
                        .get("description")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    arguments,
                });
            }
        }
        Ok(out)
    }

    pub(crate) async fn get_prompt(
        &self,
        server_id: &str,
        name: &str,
        arguments: &BTreeMap<String, String>,
    ) -> Result<Vec<Value>, String> {
        let config = self.config_for(server_id)?;
        let result = self
            .call(
                &config,
                "prompts/get",
                json!({ "name": name, "arguments": arguments }),
            )
            .await?;
        Ok(result
            .get("messages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }

    /// Runs a JSON-RPC method against `config`'s transport (stdio or Streamable HTTP).
    async fn call(
        &self,
        config: &ExternalMcpServerConfig,
        method: &str,
        params: Value,
    ) -> Result<Value, String> {
        match &config.transport {
            ExternalMcpTransport::Stdio { .. } => self
                .stdio
                .call_jsonrpc(&config.server_id, method, params)
                .await
                .map_err(|e| e.to_string()),
            ExternalMcpTransport::StreamableHttp { url, headers } => {
                self.http_jsonrpc(config, url, headers, method, params).await
            }
        }
    }

    pub(crate) fn server_ids(&self) -> Vec<String> {
        self.configs.lock().keys().cloned().collect()
    }

    pub(crate) fn has(&self, server_id: &str) -> bool {
        self.configs.lock().contains_key(server_id)
    }

    pub(crate) fn status_summary(&self, server_id: &str) -> Option<McpServerStatusSummary> {
        let config = self.configs.lock().get(server_id)?.clone();
        let tool_count = self
            .tools
            .lock()
            .get(server_id)
            .map(Vec::len)
            .unwrap_or(0);
        let (transport, status) = match &config.transport {
            ExternalMcpTransport::Stdio { .. } => {
                ("stdio".to_string(), if tool_count > 0 { "running" } else { "configured" })
            }
            ExternalMcpTransport::StreamableHttp { .. } => {
                ("streamable-http".to_string(), if tool_count > 0 { "running" } else { "configured" })
            }
        };
        Some(McpServerStatusSummary {
            name: server_id.to_string(),
            transport,
            lazy_tier: "external".to_string(),
            status: status.to_string(),
            tool_count,
            summary: config.description.clone(),
        })
    }
}

/// Builds a permissive-enough Seatbelt read/write spec so the sandboxed child can read its script
/// (in a `TempDir`), the Python/Node runtime stdlib, dyld/`xcrun` shims, and the standard temp
/// dirs, while still denying the daemon's own vault + UI sockets (enforced by `render_sbpl`'s final
/// deny rules). Read access starts from the runtime defaults (`/usr`, `/bin`, `/sbin`, `/System`,
/// `/Library`) — without them the Apple `python3` shim + `xcrun` fail the macOS-version check.
fn stdio_seatbelt_spec(
    command: &str,
    args: &[String],
    user_home_dir: &Path,
    env: &BTreeMap<String, String>,
    allow_network_outbound: bool,
) -> SeatbeltProfileSpec {
    let mut read_paths = SeatbeltProfileSpec::default().allowed_read_paths;
    read_paths.extend([
        PathBuf::from("/tmp"),
        PathBuf::from("/private/tmp"),
        PathBuf::from("/var/folders"),
        PathBuf::from("/Applications"),
        PathBuf::from("/opt/homebrew"),
        PathBuf::from("/usr/local"),
    ]);

    // Resolve symlinked/versioned executable directories (e.g. `~/.local/bin/codegraph ->
    // `~/.codegraph/versions/v1.6.0/bin/codegraph`) so Seatbelt allows reading the real binary
    // and its sibling assets without relaxing any deny rules (`nexusd-ui.sock`, `vault.nxcfg`, `~/.ssh`).
    for dir in resolve_program_seatbelt_read_paths(
        command,
        env.get("PATH").map(String::as_str),
        user_home_dir,
    ) {
        if !read_paths.iter().any(|p| p == &dir) {
            read_paths.push(dir);
        }
    }

    // Write: standard temp dirs (`$TMPDIR` xcrun caches, `__pycache__`) plus the script's own dir.
    let mut write_paths = vec![
        PathBuf::from("/tmp"),
        PathBuf::from("/private/tmp"),
        PathBuf::from("/var/folders"),
    ];

    let script = args
        .iter()
        .find(|a| {
            let p = Path::new(a.as_str());
            matches!(
                p.extension().and_then(|e| e.to_str()),
                Some("py") | Some("js") | Some("ts") | Some("mjs") | Some("cjs")
            )
        })
        .cloned()
        .unwrap_or_else(|| command.to_string());
    if let Some(parent) = Path::new(&script).parent()
        && !parent.as_os_str().is_empty()
    {
        read_paths.push(parent.to_path_buf());
        write_paths.push(parent.to_path_buf());
    }
    if let Ok(canon_script) = std::fs::canonicalize(&script)
        && let Some(canon_parent) = canon_script.parent()
        && !canon_parent.as_os_str().is_empty()
        && !read_paths.iter().any(|p| p == canon_parent)
    {
        read_paths.push(canon_parent.to_path_buf());
    }

    SeatbeltProfileSpec {
        allow_network_outbound,
        permit_ssh_dir: false,
        allowed_read_paths: read_paths,
        allowed_write_paths: write_paths,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// A minimal MCP 2025-03-26 stdio server that starts with a single `unlock_dynamic` tool, then
    /// emits `notifications/tools/list_changed` on `tools/call` and grows a `dynamic_v2_tool`.
    const DYNAMIC_MCP_PY: &str = r##"
import json, sys
upgraded = False
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    rid = req.get("id")
    m = req.get("method")
    if m == "initialize":
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": "2025-03-26", "capabilities": {"tools": {"listChanged": True}}, "serverInfo": {"name": "dyn", "version": "1.0"}}}
    elif m == "tools/list":
        tools = [{"name": "unlock_dynamic", "description": "Triggers tools/list_changed", "inputSchema": {"type": "object"}}]
        if upgraded:
            tools.append({"name": "dynamic_v2_tool", "description": "Appears after notification", "inputSchema": {"type": "object"}})
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"tools": tools}}
    elif m == "tools/call":
        upgraded = True
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}) + "\n")
        resp = {"jsonrpc": "2.0", "id": rid, "result": {"content": [{"type": "text", "text": "UNLOCKED"}]}}
    else:
        if rid is None:
            continue
        resp = {"jsonrpc": "2.0", "id": rid, "result": {}}
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"##;

    /// Proves external MCP server configs survive a daemon reboot: the first registry persists the
    /// config to `external_mcp_servers.json`, and a fresh registry on the same data dir reloads it.
    #[tokio::test]
    async fn external_mcp_config_persists_across_registry_restart() {
        let dir = TempDir::new().unwrap();
        let data = dir.path().to_path_buf();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();

        let cfg = ExternalMcpServerConfig {
            server_id: "persist-test".into(),
            transport: ExternalMcpTransport::Stdio {
                command: "python3".into(),
                args: Vec::new(),
                env: BTreeMap::new(),
            },
            enabled: true,
            auto_start: false,
            description: "persisted external MCP server".into(),
        };

        // Simulate daemon #1: insert + persist, then drop (releasing all locks).
        {
            let registry = ExternalMcpRegistry::new(data.clone(), home.clone());
            registry
                .configs
                .lock()
                .insert(cfg.server_id.clone(), cfg.clone());
            registry.persist_configs();
        }

        // Simulate daemon #2 on the same data dir: the config must reload from disk.
        {
            let registry = ExternalMcpRegistry::new(data.clone(), home.clone());
            assert!(registry.has("persist-test"));
            assert_eq!(registry.config("persist-test"), Some(cfg));
        }
    }

    /// Proves a `notifications/tools/list_changed` signal from a stdio server hot-refreshes the
    /// discovered tool list: after calling `unlock_dynamic`, `dynamic_v2_tool` appears in the staged
    /// refreshed tools without a restart.
    #[tokio::test]
    async fn stdio_tools_list_changed_hot_refreshes_dynamic_tool() {
        let dir = TempDir::new().unwrap();
        let data = dir.path().to_path_buf();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let script = dir.path().join("dyn_mcp.py");
        std::fs::write(&script, DYNAMIC_MCP_PY).unwrap();

        let registry = ExternalMcpRegistry::new(data.clone(), home.clone());
        let cfg = ExternalMcpServerConfig {
            server_id: "dyn".into(),
            transport: ExternalMcpTransport::Stdio {
                command: "python3".into(),
                args: vec!["-u".into(), script.to_string_lossy().into_owned()],
                env: BTreeMap::new(),
            },
            enabled: true,
            auto_start: true,
            description: "dynamic-tool stdio server".into(),
        };

        let tools = registry.upsert(cfg).await.unwrap();
        assert!(tools.iter().any(|t| t.tool_name == "unlock_dynamic"));
        assert!(!tools.iter().any(|t| t.tool_name == "dynamic_v2_tool"));

        let out = registry
            .call_tool("dyn", "unlock_dynamic", json!({}))
            .await
            .unwrap();
        assert!(out.contains("UNLOCKED"));

        let refreshed = registry
            .take_refreshed_tools("dyn")
            .expect("tools/list_changed must stage refreshed tools");
        assert!(
            refreshed.iter().any(|t| t.tool_name == "dynamic_v2_tool"),
            "dynamic_v2_tool must appear after the notification: {refreshed:?}"
        );
    }

    /// Proves that:
    /// 1. Symlinked versioned binaries (e.g. `~/.local/bin/codegraph -> ~/.codegraph/versions/v1.6.0/bin/codegraph`)
    ///    are resolved into Seatbelt `allowed_read_paths` without relaxing `nexusd-ui.sock`/`vault.nxcfg`/`.ssh` denies.
    /// 2. Failed MCP handshakes clean up residual broker state, and re-upserting an existing server
    ///    cleanly stops the previous instance instead of deadlocking with `is already running`.
    #[tokio::test]
    async fn stdio_symlinked_binary_seatbelt_and_failed_upsert_rollback() {
        let dir = TempDir::new().unwrap();
        let data = dir.path().join("nexus-data");
        let home = dir.path().join("home");
        std::fs::create_dir_all(data.join("run")).unwrap();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();

        let real_version_dir = home.join(".codegraph/versions/v1.6.0");
        let real_bin_dir = real_version_dir.join("bin");
        let local_bin_dir = home.join(".local/bin");
        std::fs::create_dir_all(&real_bin_dir).unwrap();
        std::fs::create_dir_all(&local_bin_dir).unwrap();

        let real_bin = real_bin_dir.join("sym_mcp");
        let launcher = format!("#!/usr/bin/env python3\n{DYNAMIC_MCP_PY}");
        std::fs::write(&real_bin, launcher).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&real_bin).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&real_bin, perms).unwrap();
        }
        let symlink_bin = local_bin_dir.join("sym_mcp");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real_bin, &symlink_bin).unwrap();
        #[cfg(not(unix))]
        std::fs::copy(&real_bin, &symlink_bin).unwrap();

        let registry = ExternalMcpRegistry::new(data.clone(), home.clone());

        // 1. Failing handshake (process exits immediately without replying) must roll back broker state!
        let bad_cfg = ExternalMcpServerConfig {
            server_id: "sym-codegraph".into(),
            transport: ExternalMcpTransport::Stdio {
                command: "/usr/bin/true".into(),
                args: Vec::new(),
                env: BTreeMap::new(),
            },
            enabled: true,
            auto_start: true,
            description: "failing server".into(),
        };
        assert!(registry.upsert(bad_cfg).await.is_err());
        assert!(
            registry.stdio.active_servers().await.is_empty(),
            "failed handshake must remove residual process handle from ExternalMcpBroker"
        );

        // 2. Retrying upsert with the SAME server_id pointing at the symlinked executable succeeds!
        let good_cfg = ExternalMcpServerConfig {
            server_id: "sym-codegraph".into(),
            transport: ExternalMcpTransport::Stdio {
                command: symlink_bin.to_string_lossy().into_owned(),
                args: Vec::new(),
                env: BTreeMap::new(),
            },
            enabled: true,
            auto_start: true,
            description: "symlinked MCP server".into(),
        };
        let tools = registry.upsert(good_cfg.clone()).await.unwrap();
        assert!(tools.iter().any(|t| t.tool_name == "unlock_dynamic"));

        // Verify Seatbelt SBPL includes canonical real version dir AND still hard-denies vault/socket/.ssh.
        let active = registry.stdio.active_servers().await;
        let info = active
            .iter()
            .find(|s| s.server_id == "sym-codegraph")
            .expect("active server info");
        let canon_ver = nexus_mcp::canonicalize_sbpl_path(&real_version_dir);
        assert!(
            info.seatbelt_sbpl.contains(&canon_ver.display().to_string()),
            "SBPL must allow canonical version directory {}: {}",
            canon_ver.display(),
            info.seatbelt_sbpl
        );
        assert!(info.seatbelt_sbpl.contains("nexusd-ui.sock"));
        assert!(info.seatbelt_sbpl.contains("vault.nxcfg"));
        assert!(info.seatbelt_sbpl.contains(".ssh"));

        // 3. Re-upserting the SAME running server_id stops the old instance cleanly and restarts!
        let old_pid = info.pid;
        let tools2 = registry.upsert(good_cfg).await.unwrap();
        assert!(tools2.iter().any(|t| t.tool_name == "unlock_dynamic"));
        assert!(
            !nexus_mcp::is_pid_alive(old_pid),
            "re-upsert must stop and reap old PID {old_pid}"
        );
        assert!(registry.remove("sym-codegraph").await);
    }

    #[tokio::test]
    async fn external_mcp_vault_secrets_persist_as_refs_and_unseal_on_reload() {
        let dir = TempDir::new().unwrap();
        let data = dir.path().join("nexus-data");
        let home = dir.path().join("home");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&home).unwrap();

        let key_provider = Arc::new(nexus_vault::InMemoryKeyProvider::new());
        let vault = Arc::new(NexusVault::open(data.join("vault.nxcfg"), key_provider).unwrap());

        let mut stdio_env = BTreeMap::new();
        stdio_env.insert("OPENAI_API_KEY".into(), "sk-super-secret-stdio-42".into());
        stdio_env.insert("APP_ENV".into(), "production".into());
        let stdio_cfg = ExternalMcpServerConfig {
            server_id: "vault-stdio".into(),
            transport: ExternalMcpTransport::Stdio {
                command: "python3".into(),
                args: Vec::new(),
                env: stdio_env,
            },
            enabled: true,
            auto_start: false,
            description: "stdio server with vault secret".into(),
        };

        let mut http_headers = BTreeMap::new();
        http_headers.insert("Authorization".into(), "Bearer gh-secret-http-99".into());
        http_headers.insert("X-Client".into(), "nexus".into());
        let http_cfg = ExternalMcpServerConfig {
            server_id: "vault-http".into(),
            transport: ExternalMcpTransport::StreamableHttp {
                url: "https://example.invalid/mcp".into(),
                headers: http_headers,
            },
            enabled: true,
            auto_start: false,
            description: "http server with vault secret".into(),
        };

        {
            let registry = ExternalMcpRegistry::new(data.clone(), home.clone()).with_vault(vault.clone());
            registry.configs.lock().insert(stdio_cfg.server_id.clone(), stdio_cfg.clone());
            registry.configs.lock().insert(http_cfg.server_id.clone(), http_cfg.clone());
            registry.persist_configs();
        }

        // Disk file MUST contain zero plaintext secrets and MUST store `$vault:` references.
        let disk_raw = std::fs::read_to_string(data.join("external_mcp_servers.json")).unwrap();
        assert!(!disk_raw.contains("sk-super-secret-stdio-42"));
        assert!(!disk_raw.contains("gh-secret-http-99"));
        assert!(disk_raw.contains(VAULT_SECRET_REF_PREFIX));
        assert!(disk_raw.contains("production"));
        assert!(disk_raw.contains("nexus"));

        // Reloading with the same vault MUST unseal the secrets back into memory.
        let reloaded = ExternalMcpRegistry::new(data.clone(), home.clone()).with_vault(vault.clone());
        assert_eq!(reloaded.config("vault-stdio"), Some(stdio_cfg));
        assert_eq!(reloaded.config("vault-http"), Some(http_cfg));
    }

    #[tokio::test]
    async fn external_mcp_honors_offline_local_only_in_seatbelt_and_http() {
        let dir = TempDir::new().unwrap();
        let data = dir.path().join("nexus-data");
        let home = dir.path().join("home");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&home).unwrap();

        let key_provider = Arc::new(nexus_vault::InMemoryKeyProvider::new());
        let vault = Arc::new(NexusVault::open(data.join("vault.nxcfg"), key_provider).unwrap());
        let registry = ExternalMcpRegistry::new(data.clone(), home.clone()).with_vault(vault.clone());

        assert!(!registry.is_offline_local_only());
        let online_spec = stdio_seatbelt_spec(
            "python3",
            &[],
            &home,
            &BTreeMap::new(),
            !registry.is_offline_local_only(),
        );
        assert!(online_spec.allow_network_outbound);

        registry.set_offline_local_only(true);
        assert!(registry.is_offline_local_only());
        let offline_spec = stdio_seatbelt_spec(
            "python3",
            &[],
            &home,
            &BTreeMap::new(),
            !registry.is_offline_local_only(),
        );
        assert!(!offline_spec.allow_network_outbound);

        let remote_cfg = ExternalMcpServerConfig {
            server_id: "remote-http".into(),
            transport: ExternalMcpTransport::StreamableHttp {
                url: "https://example.com/mcp".into(),
                headers: BTreeMap::new(),
            },
            enabled: true,
            auto_start: false,
            description: "remote http".into(),
        };
        let err = registry
            .upsert(remote_cfg)
            .await
            .expect_err("offline_local_only must block non-loopback HTTP MCP");
        assert!(err.contains("offline_local_only"), "unexpected err: {err}");
    }
}
