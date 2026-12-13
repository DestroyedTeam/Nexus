//! `nexus-config`: Bilingual (`en` + `zh`) explainable configuration schema, `role("secret")`
//! write-only Vault sidecar redaction, `expected_revision` optimistic CAS with L0/L1/L2-gated
//! rollback, zeroizing pending-secret staging, and the non-bypassable L0 / L1 / L2 policy gate.

use crate::error::{ERR_L2_FORBIDDEN_HARD_INTERCEPT, McpError, now_epoch_ms};
use crate::router::{InProcessMcpServer, McpCallContext, McpToolDescriptor};
use async_trait::async_trait;
use nexus_types::{
    ApprovalDecision, ApprovalId, ApprovalRequest, BenchmarkMetrics, CallerOrigin, ConfigApplyMode,
    ConfigFieldMeta, ConfigPatchOp, ConfigRiskLevel, SessionId,
};
use parking_lot::{Mutex, RwLock};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{Ordering, compiler_fence};
use ulid::Ulid;

/// Redacted presence sidecar returned for every `role("secret")` field.
/// Plaintext secret values are NEVER stored in config state or echoed to any MCP caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SecretPresenceSidecar {
    pub secret_redacted: bool,
    pub configured: bool,
    pub cred_id: Option<String>,
    pub updated_at_ms: Option<i64>,
}

impl SecretPresenceSidecar {
    pub fn unconfigured() -> Self {
        Self {
            secret_redacted: true,
            configured: false,
            cred_id: None,
            updated_at_ms: None,
        }
    }

    pub fn configured(cred_id: impl Into<String>, updated_at_ms: i64) -> Self {
        Self {
            secret_redacted: true,
            configured: true,
            cred_id: Some(cred_id.into()),
            updated_at_ms: Some(updated_at_ms),
        }
    }
}

/// Write-only sink allowing `nexus-config` to hand off plaintext secrets directly to
/// `nexus-vault` (`T1`) and persist only the opaque `cred_id` sidecar.
pub trait SecretVaultSink: Send + Sync {
    fn store_secret(
        &self,
        dot_path: &str,
        plaintext: &str,
    ) -> Result<SecretPresenceSidecar, McpError>;
    fn delete_secret(&self, cred_id: &str) -> Result<(), McpError>;
}

/// Standalone reference vault sink storing Blake3 digests keyed by `cred_id` for unit tests.
#[derive(Default)]
pub struct InMemorySecretVaultSink {
    digests_by_cred_id: Mutex<BTreeMap<String, String>>,
}

impl InMemorySecretVaultSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stored_cred_count(&self) -> usize {
        self.digests_by_cred_id.lock().len()
    }

    pub fn verify_digest_matches(&self, cred_id: &str, expected_plaintext: &str) -> bool {
        let expected_hash = blake3::hash(expected_plaintext.as_bytes()).to_hex().to_string();
        self.digests_by_cred_id
            .lock()
            .get(cred_id)
            .is_some_and(|actual| actual == &expected_hash)
    }
}

impl SecretVaultSink for InMemorySecretVaultSink {
    fn store_secret(
        &self,
        dot_path: &str,
        plaintext: &str,
    ) -> Result<SecretPresenceSidecar, McpError> {
        if plaintext.trim().is_empty() {
            return Err(McpError::InvalidArguments {
                tool_name: "config_propose_patch".to_string(),
                message: format!("secret value for '{dot_path}' must not be empty"),
            });
        }
        let cred_id = format!("cred_{}", Ulid::new());
        let digest = blake3::hash(plaintext.as_bytes()).to_hex().to_string();
        self.digests_by_cred_id.lock().insert(cred_id.clone(), digest);
        Ok(SecretPresenceSidecar::configured(cred_id, now_epoch_ms()))
    }

    fn delete_secret(&self, cred_id: &str) -> Result<(), McpError> {
        self.digests_by_cred_id.lock().remove(cred_id);
        Ok(())
    }
}

/// Heap secret wrapper that redacts `fmt::Debug` and volatile-wipes UTF-8 bytes on `Drop`
/// so staged secrets mixed into `pending_l1` batches never leak in debug dumps or linger in memory.
#[derive(Clone)]
struct ZeroizingSecretString(String);

impl ZeroizingSecretString {
    fn new(plaintext: String) -> Self {
        Self(plaintext)
    }

    fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ZeroizingSecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"<SECRET_REDACTED>\"")
    }
}

impl Drop for ZeroizingSecretString {
    fn drop(&mut self) {
        // SAFETY: Overwriting UTF-8 bytes with `0x00` (ASCII NUL) preserves valid UTF-8 invariants
        // while `write_volatile` + `compiler_fence` prevents dead-store elimination.
        unsafe {
            for b in self.0.as_bytes_mut() {
                std::ptr::write_volatile(b, 0u8);
            }
        }
        compiler_fence(Ordering::SeqCst);
    }
}

#[derive(Clone)]
enum StagedConfigPatchOp {
    Plain(ConfigPatchOp),
    SecretSet {
        path: Vec<String>,
        secret: ZeroizingSecretString,
    },
}

impl fmt::Debug for StagedConfigPatchOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Plain(op) => f.debug_tuple("Plain").field(op).finish(),
            Self::SecretSet { path, secret } => f
                .debug_struct("SecretSet")
                .field("path", path)
                .field("secret", secret)
                .finish(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigExplainEntry {
    pub meta: ConfigFieldMeta,
    pub apply_mode: ConfigApplyMode,
    pub description_en: String,
    pub current_value: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TamperAuditAlert {
    pub alert_id: String,
    pub session_id: SessionId,
    pub caller_origin: CallerOrigin,
    pub field_path: String,
    pub error_code: String,
    pub detail: String,
    pub recorded_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ConfigPatchOutcome {
    AppliedL0 {
        revision: u64,
        previous_revision: u64,
        applied_paths: Vec<String>,
    },
    PendingL1Approval {
        approval_id: ApprovalId,
        current_revision: u64,
        request: ApprovalRequest,
    },
}

#[derive(Debug, Clone)]
struct SchemaFieldSpec {
    meta: ConfigFieldMeta,
    description_en: String,
    default_value: Option<Value>,
}

#[derive(Debug, Clone)]
struct ConfigSnapshot {
    revision: u64,
    values: BTreeMap<String, Value>,
    secret_sidecars: BTreeMap<String, SecretPresenceSidecar>,
}

#[derive(Debug, Clone)]
struct StagedL1Patch {
    request: ApprovalRequest,
    ops: Vec<StagedConfigPatchOp>,
}

const MAX_ROLLBACK_STACK_LEN: usize = 64;
const MAX_PENDING_L1_LEN: usize = 64;
const PENDING_L1_TTL_MS: i64 = 30 * 60 * 1000;

/// Optional persistent backing hook allowing `nexusd` to bridge `NexusConfigServer` directly onto
/// `NexusVault` + `PolicyEngine` without split-brain ephemeral RAM divergence.
pub trait ConfigVaultBacking: Send + Sync {
    fn read_canonical_view(&self) -> Result<Value, McpError>;
    fn apply_canonical_ops(
        &self,
        expected_revision: u64,
        ops: &[ConfigPatchOp],
    ) -> Result<u64, McpError>;
}

#[derive(Clone)]
struct ConfigServerState {
    revision: u64,
    values: BTreeMap<String, Value>,
    secret_sidecars: BTreeMap<String, SecretPresenceSidecar>,
    deleted_cred_ids: BTreeSet<String>,
    rollback_stack: Vec<ConfigSnapshot>,
    pending_l1: BTreeMap<ApprovalId, StagedL1Patch>,
    tamper_alerts: Vec<TamperAuditAlert>,
}

pub struct NexusConfigServer {
    schema: Vec<SchemaFieldSpec>,
    state: RwLock<ConfigServerState>,
    vault_sink: Arc<dyn SecretVaultSink>,
    vault_backing: Option<Arc<dyn ConfigVaultBacking>>,
    metrics: Arc<Mutex<BenchmarkMetrics>>,
}

impl Default for NexusConfigServer {
    fn default() -> Self {
        Self::new(Arc::new(InMemorySecretVaultSink::new()))
    }
}

impl NexusConfigServer {
    pub fn new(vault_sink: Arc<dyn SecretVaultSink>) -> Self {
        Self::with_vault_and_metrics(vault_sink, Arc::new(Mutex::new(BenchmarkMetrics::default())))
    }

    pub fn with_vault_and_metrics(
        vault_sink: Arc<dyn SecretVaultSink>,
        metrics: Arc<Mutex<BenchmarkMetrics>>,
    ) -> Self {
        let schema = build_canonical_schema();
        let mut values = BTreeMap::new();
        let mut secret_sidecars = BTreeMap::new();
        for spec in &schema {
            let dot = spec.meta.path.join(".");
            if spec.meta.is_secret {
                if !dot.contains('*') {
                    secret_sidecars.insert(dot, SecretPresenceSidecar::unconfigured());
                }
            } else if let Some(default_val) = &spec.default_value {
                values.insert(dot, default_val.clone());
            }
        }

        Self {
            schema,
            state: RwLock::new(ConfigServerState {
                revision: 1,
                values,
                secret_sidecars,
                deleted_cred_ids: BTreeSet::new(),
                rollback_stack: Vec::new(),
                pending_l1: BTreeMap::new(),
                tamper_alerts: Vec::new(),
            }),
            vault_sink,
            vault_backing: None,
            metrics,
        }
    }

    pub fn with_vault_backing(mut self, backing: Arc<dyn ConfigVaultBacking>) -> Self {
        self.vault_backing = Some(backing);
        let mut guard = self.state.write();
        let _ = self.sync_from_vault_backing_locked(&mut guard);
        drop(guard);
        self
    }

    fn sync_from_vault_backing_locked(&self, guard: &mut ConfigServerState) -> Result<(), McpError> {
        let Some(backing) = &self.vault_backing else {
            return Ok(());
        };
        let view = backing.read_canonical_view()?;
        if let Some(rev) = view.pointer("/_meta/revision").and_then(Value::as_u64) {
            guard.revision = rev;
        }
        let mut flattened = BTreeMap::new();
        let mut prefix = Vec::new();
        flatten_canonical_view(&mut prefix, &view, &mut flattened);

        let mut synced_values = BTreeMap::new();
        for spec in &self.schema {
            let dot = spec.meta.path.join(".");
            if !spec.meta.is_secret
                && let Some(default_val) = &spec.default_value
            {
                synced_values.insert(dot, default_val.clone());
            }
        }
        for (dot, val) in flattened {
            let segs: Vec<String> = dot.split('.').map(String::from).collect();
            if !self.resolve_field_spec(&segs).meta.is_secret
                && val.as_str() != Some("<REDACTED>")
            {
                synced_values.insert(dot, val);
            }
        }
        guard.values = synced_values;
        Ok(())
    }

    pub fn current_revision(&self) -> u64 {
        if let Some(backing) = &self.vault_backing
            && let Ok(view) = backing.read_canonical_view()
            && let Some(rev) = view.pointer("/_meta/revision").and_then(Value::as_u64)
        {
            return rev;
        }
        self.state.read().revision
    }

    pub fn tamper_alerts(&self) -> Vec<TamperAuditAlert> {
        self.state.read().tamper_alerts.clone()
    }

    pub fn pending_l1_approvals(&self) -> Vec<ApprovalRequest> {
        self.state
            .read()
            .pending_l1
            .values()
            .map(|s| s.request.clone())
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn debug_dump_pending_l1(&self) -> String {
        format!("{:?}", self.state.read().pending_l1)
    }

    pub fn metrics_snapshot(&self) -> BenchmarkMetrics {
        self.metrics.lock().clone()
    }

    fn record_l2_tamper_alert(
        &self,
        ctx: &McpCallContext,
        dot_path: &str,
        action_label: &str,
        reason: Option<&str>,
    ) -> McpError {
        let detail = format!(
            "MCP boundary blocked L2Forbidden {action_label} on '{dot_path}' (caller_origin={:?}, reason={reason:?})",
            ctx.caller_origin
        );
        {
            let mut state = self.state.write();
            state.tamper_alerts.push(TamperAuditAlert {
                alert_id: format!("alrt_{}", Ulid::new()),
                session_id: ctx.session_id.clone(),
                caller_origin: ctx.caller_origin,
                field_path: dot_path.to_string(),
                error_code: ERR_L2_FORBIDDEN_HARD_INTERCEPT.to_string(),
                detail,
                recorded_at_ms: now_epoch_ms(),
            });
        }
        self.metrics.lock().policy_intercept_l2_count += 1;
        McpError::l2_hard_intercept(
            dot_path,
            "L2 security/vault settings require native Nexus.app Touch ID surface outside MCP",
        )
    }

    fn resolve_field_spec(&self, path: &[String]) -> SchemaFieldSpec {
        for spec in &self.schema {
            if path_matches_pattern(&spec.meta.path, path) {
                let mut cloned = spec.clone();
                cloned.meta.path = path.to_vec();
                return cloned;
            }
        }

        let dot = path.join(".");
        let lower = dot.to_ascii_lowercase();
        let is_secret = path.last().is_some_and(|leaf| {
            let l = leaf.to_ascii_lowercase();
            l == "api_key"
                || l == "refresh_token"
                || l == "access_token"
                || l == "client_secret"
                || l == "secret_key"
                || l == "password"
                || l == "token"
                || l == "bearer_token"
                || l == "private_key"
                || l == "auth_token"
                || l == "signing_key"
        });

        let mut risk_level = if lower == "security"
            || lower.starts_with("security.")
            || lower == "vault"
            || lower.starts_with("vault.")
            || lower == "credentials"
            || lower.starts_with("credentials.")
            || lower == "policy.rules"
            || lower.starts_with("policy.rules.")
            || lower == "policy.risk_classification_table"
            || lower.starts_with("policy.risk_")
        {
            ConfigRiskLevel::L2Forbidden
        } else {
            ConfigRiskLevel::L1Sensitive
        };

        // Any parent/container prefix of a registered field (e.g. `["security"]`, `["vault"]`,
        // `["policy"]`) OR nested child path underneath a registered field inherits at least the
        // highest risk level of all overlapping schema entries so whole-object `Set`/`Unset`
        // mutations can NEVER bypass `L2Forbidden` leaf protections.
        for spec in &self.schema {
            let is_parent_of_registered = path.len() < spec.meta.path.len()
                && pattern_has_prefix(&spec.meta.path, path);
            let is_child_of_registered = path.len() > spec.meta.path.len()
                && pattern_has_prefix(path, &spec.meta.path);
            if (is_parent_of_registered || is_child_of_registered)
                && spec.meta.risk_level > risk_level
            {
                risk_level = spec.meta.risk_level;
            }
        }

        SchemaFieldSpec {
            meta: ConfigFieldMeta {
                path: path.to_vec(),
                title: format!("动态配置项 ({dot})"),
                title_en: format!("Dynamic Setting ({dot})"),
                description_zh: format!("未预置扩展配置项 `{dot}`，默认按安全最小权限策略管控。"),
                description_en: format!(
                    "Unregistered extension configuration key `{dot}` governed by fail-closed policy."
                ),
                risk_level,
                is_secret,
                volatile_hot_reload: false,
                apply_mode: ConfigApplyMode::RestartRequired,
                category: category_for_dot_path(&dot).to_string(),
            },
            description_en: format!(
                "Unregistered extension configuration key `{dot}` governed by fail-closed policy."
            ),
            default_value: None,
        }
    }

    fn handle_explain(&self, args: Value) -> Result<Value, McpError> {
        #[derive(Deserialize, Default)]
        struct ExplainArgs {
            #[serde(default)]
            path: Option<PathSelector>,
            #[serde(default)]
            locale: Option<String>,
        }

        let parsed: ExplainArgs =
            serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                tool_name: "config_explain".to_string(),
                message: e.to_string(),
            })?;
        let locale = parsed.locale.unwrap_or_else(|| "both".to_string());

        let target_specs: Vec<SchemaFieldSpec> = if let Some(sel) = parsed.path {
            let path = sel.into_validated_segments("config_explain", true)?;
            vec![self.resolve_field_spec(&path)]
        } else {
            self.schema.clone()
        };

        if self.vault_backing.is_some() {
            let mut guard = self.state.write();
            self.sync_from_vault_backing_locked(&mut guard)?;
        }
        let guard = self.state.read();
        let mut entries = Vec::with_capacity(target_specs.len());
        for spec in target_specs {
            let dot = spec.meta.path.join(".");
            let current_value = if spec.meta.is_secret {
                let sidecar = guard
                    .secret_sidecars
                    .get(&dot)
                    .cloned()
                    .unwrap_or_else(SecretPresenceSidecar::unconfigured);
                serde_json::to_value(sidecar)?
            } else {
                let raw = guard
                    .values
                    .get(&dot)
                    .cloned()
                    .or_else(|| spec.default_value.clone())
                    .unwrap_or(Value::Null);
                redact_nested_json_secrets(&raw)
            };

            let mut meta = spec.meta.clone();
            let description_en = match locale.as_str() {
                "zh" => String::new(),
                _ => spec.description_en.clone(),
            };
            if locale == "en" {
                meta.description_zh = spec.description_en;
            }

            let apply_mode = meta.apply_mode;
            entries.push(ConfigExplainEntry {
                meta,
                apply_mode,
                description_en,
                current_value,
            });
        }

        let overall_apply_mode = if entries
            .iter()
            .any(|e| e.apply_mode == ConfigApplyMode::RestartRequired)
        {
            ConfigApplyMode::RestartRequired
        } else {
            ConfigApplyMode::HotReload
        };

        Ok(json!({
            "revision": guard.revision,
            "locale": locale,
            "apply_mode": overall_apply_mode.as_str(),
            "fields": entries,
        }))
    }

    fn handle_get_view(&self, args: Value) -> Result<Value, McpError> {
        #[derive(Deserialize, Default)]
        struct GetViewArgs {
            #[serde(default)]
            prefix: Option<PathSelector>,
        }

        let parsed: GetViewArgs =
            serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                tool_name: "config_get_view".to_string(),
                message: e.to_string(),
            })?;
        let prefix_dot = match parsed.prefix {
            Some(sel) => sel.into_validated_segments("config_get_view", true)?.join("."),
            None => String::new(),
        };

        if self.vault_backing.is_some() {
            let mut guard = self.state.write();
            self.sync_from_vault_backing_locked(&mut guard)?;
        }
        let guard = self.state.read();
        let mut tree = Map::new();
        let mut secrets_map = BTreeMap::new();

        for (dot, val) in &guard.values {
            if prefix_dot.is_empty()
                || dot == &prefix_dot
                || dot.starts_with(&format!("{prefix_dot}."))
            {
                let segs: Vec<&str> = dot.split('.').collect();
                insert_nested_value(&mut tree, &segs, redact_nested_json_secrets(val));
            }
        }

        for (dot, sidecar) in &guard.secret_sidecars {
            if prefix_dot.is_empty()
                || dot == &prefix_dot
                || dot.starts_with(&format!("{prefix_dot}."))
            {
                let redacted_val = serde_json::to_value(sidecar)?;
                let segs: Vec<&str> = dot.split('.').collect();
                insert_nested_value(&mut tree, &segs, redacted_val);
                secrets_map.insert(dot.clone(), sidecar.clone());
            }
        }

        // Also include declared wildcard secret templates in `secret_templates` metadata
        let secret_templates: Vec<String> = self
            .schema
            .iter()
            .filter(|s| s.meta.is_secret)
            .map(|s| s.meta.path.join("."))
            .collect();

        let view_apply_mode = if prefix_dot.is_empty() {
            ConfigApplyMode::HotReload
        } else {
            let segs: Vec<String> = prefix_dot.split('.').map(String::from).collect();
            self.resolve_field_spec(&segs).meta.apply_mode
        };

        Ok(json!({
            "revision": guard.revision,
            "apply_mode": view_apply_mode.as_str(),
            "values": Value::Object(tree),
            "secrets": secrets_map,
            "secret_templates": secret_templates,
        }))
    }

    fn handle_propose_patch(
        &self,
        ctx: &McpCallContext,
        args: Value,
    ) -> Result<Value, McpError> {
        #[derive(Deserialize)]
        struct ProposeArgs {
            expected_revision: u64,
            ops: Vec<ConfigPatchOp>,
            #[serde(default)]
            reason: Option<String>,
        }

        let parsed: ProposeArgs =
            serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                tool_name: "config_propose_patch".to_string(),
                message: e.to_string(),
            })?;

        if parsed.ops.is_empty() {
            return Err(McpError::InvalidArguments {
                tool_name: "config_propose_patch".to_string(),
                message: "ops must contain at least one ConfigPatchOp".to_string(),
            });
        }

        // Step 1: Validate canonical path segments & enforce non-bypassable L2 hard-intercept
        // BEFORE any state mutation, staging, or origin check (even VerifiedHumanSurface / Untrusted
        // probing L2 triggers ERR_L2_FORBIDDEN_HARD_INTERCEPT + tamper audit).
        let mut highest_risk = ConfigRiskLevel::L0Safe;
        for op in &parsed.ops {
            let path = op_path(op);
            validate_config_path_segments("config_propose_patch", path, false)?;
            let spec = self.resolve_field_spec(path);
            if spec.meta.risk_level == ConfigRiskLevel::L2Forbidden {
                let dot = path.join(".");
                return Err(self.record_l2_tamper_alert(
                    ctx,
                    &dot,
                    "mutation",
                    parsed.reason.as_deref(),
                ));
            }
            validate_config_mcp_op(op)?;
            if spec.meta.risk_level > highest_risk {
                highest_risk = spec.meta.risk_level;
            }
        }
        // Only VerifiedHumanSurface may directly commit pure write-only secret ops; AgentSubprocess
        // is ALWAYS routed through L1 human approval before mutating Vault credentials (C-02).
        let all_secret_ops = parsed
            .ops
            .iter()
            .all(|op| self.resolve_field_spec(op_path(op)).meta.is_secret);
        let human_direct_secret =
            ctx.caller_origin == CallerOrigin::VerifiedHumanSurface && all_secret_ops;

        if ctx.caller_origin == CallerOrigin::Untrusted {
            return Err(McpError::OriginDenied {
                required: "AgentSubprocess or VerifiedHumanSurface".to_string(),
                actual: ctx.caller_origin,
                action: "config_propose_patch".to_string(),
            });
        }

        let staged_ops = self.prepare_staged_ops(parsed.ops)?;
        let mut guard = self.state.write();
        self.sync_from_vault_backing_locked(&mut guard)?;

        // Step 2: Optimistic CAS check on `expected_revision`.
        if parsed.expected_revision != guard.revision {
            return Err(McpError::RevisionConflict {
                expected: parsed.expected_revision,
                actual: guard.revision,
            });
        }

        // Step 3: Route L1Sensitive vs L0Safe (prune expired L1 approvals & enforce cap).
        let now_ms = now_epoch_ms();
        guard
            .pending_l1
            .retain(|_, staged| staged.request.expires_at_ms.is_none_or(|exp| exp > now_ms));
        if highest_risk == ConfigRiskLevel::L1Sensitive && !human_direct_secret {
            if guard.pending_l1.len() >= MAX_PENDING_L1_LEN
                && let Some(oldest_key) = guard.pending_l1.keys().next().cloned()
            {
                guard.pending_l1.remove(&oldest_key);
            }
            let approval_id = ApprovalId::new();
            let touched_paths: Vec<String> = staged_ops
                .iter()
                .map(|op| staged_op_path(op).join("."))
                .collect();
            let redacted_preview = build_redacted_diff_preview(&staged_ops);
            let sanitized_summary = sanitize_summary_against_staged_secrets(
                parsed
                    .reason
                    .unwrap_or_else(|| "Sensitive configuration mutation staged for human approval".to_string()),
                &staged_ops,
            );
            let request = ApprovalRequest {
                approval_id: approval_id.clone(),
                session_id: ctx.session_id.clone(),
                expected_state_rev: guard.revision,
                risk_level: ConfigRiskLevel::L1Sensitive,
                title: format!("Approve L1 Config Patch ({})", touched_paths.join(", ")),
                summary: sanitized_summary,
                diff_preview: Some(redacted_preview),
                created_at_ms: now_ms,
                expires_at_ms: Some(now_ms + PENDING_L1_TTL_MS),
            };
            guard.pending_l1.insert(
                approval_id.clone(),
                StagedL1Patch {
                    request: request.clone(),
                    ops: staged_ops,
                },
            );
            self.metrics.lock().policy_intercept_l1_count += 1;
            let outcome = ConfigPatchOutcome::PendingL1Approval {
                approval_id,
                current_revision: guard.revision,
                request,
            };
            let restart_keys: Vec<String> = touched_paths
                .iter()
                .filter(|dot| {
                    let segs: Vec<String> = dot.split('.').map(String::from).collect();
                    self.resolve_field_spec(&segs).meta.apply_mode
                        == ConfigApplyMode::RestartRequired
                })
                .cloned()
                .collect();
            let apply_mode = if restart_keys.is_empty() {
                ConfigApplyMode::HotReload
            } else {
                ConfigApplyMode::RestartRequired
            };
            let mut val = serde_json::to_value(outcome)?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert("apply_mode".into(), json!(apply_mode.as_str()));
                obj.insert("restart_required".into(), json!(!restart_keys.is_empty()));
                obj.insert("restart_required_keys".into(), json!(restart_keys));
            }
            return Ok(val);
        }

        // Step 4: Transactional clone-then-commit + bounded rollback stack.
        let snapshot = ConfigSnapshot {
            revision: guard.revision,
            values: guard.values.clone(),
            secret_sidecars: guard.secret_sidecars.clone(),
        };
        let mut candidate = guard.clone();
        let applied_paths = self.apply_staged_ops_locked(&mut candidate, &staged_ops)?;
        let prev_rev = candidate.revision;
        let plain_ops: Vec<ConfigPatchOp> = staged_ops
            .iter()
            .filter_map(|op| match op {
                StagedConfigPatchOp::Plain(p) => Some(p.clone()),
                StagedConfigPatchOp::SecretSet { .. } => None,
            })
            .collect();
        let next_rev = if let Some(backing) = &self.vault_backing
            && !plain_ops.is_empty()
        {
            backing.apply_canonical_ops(prev_rev, &plain_ops)?
        } else {
            prev_rev + 1
        };
        candidate.rollback_stack.push(snapshot);
        if candidate.rollback_stack.len() > MAX_ROLLBACK_STACK_LEN {
            let overflow = candidate.rollback_stack.len() - MAX_ROLLBACK_STACK_LEN;
            candidate.rollback_stack.drain(..overflow);
        }
        candidate.revision = next_rev;
        *guard = candidate;

        let restart_keys: Vec<String> = applied_paths
            .iter()
            .filter(|dot| {
                let segs: Vec<String> = dot.split('.').map(String::from).collect();
                self.resolve_field_spec(&segs).meta.apply_mode == ConfigApplyMode::RestartRequired
            })
            .cloned()
            .collect();
        let apply_mode = if restart_keys.is_empty() {
            ConfigApplyMode::HotReload
        } else {
            ConfigApplyMode::RestartRequired
        };

        let outcome = ConfigPatchOutcome::AppliedL0 {
            revision: guard.revision,
            previous_revision: prev_rev,
            applied_paths,
        };
        let mut val = serde_json::to_value(outcome)?;
        if let Some(obj) = val.as_object_mut() {
            obj.insert("apply_mode".into(), json!(apply_mode.as_str()));
            obj.insert("restart_required".into(), json!(!restart_keys.is_empty()));
            obj.insert("restart_required_keys".into(), json!(restart_keys));
        }
        Ok(val)
    }

    fn handle_resolve_l1_approval(
        &self,
        ctx: &McpCallContext,
        args: Value,
    ) -> Result<Value, McpError> {
        if ctx.caller_origin != CallerOrigin::VerifiedHumanSurface {
            return Err(McpError::OriginDenied {
                required: "VerifiedHumanSurface".to_string(),
                actual: ctx.caller_origin,
                action: "config_resolve_l1_approval".to_string(),
            });
        }

        #[derive(Deserialize)]
        struct ResolveArgs {
            approval_id: ApprovalId,
            decision: ApprovalDecision,
            #[serde(default)]
            expected_revision: Option<u64>,
        }

        let parsed: ResolveArgs =
            serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                tool_name: "config_resolve_l1_approval".to_string(),
                message: e.to_string(),
            })?;

        let mut guard = self.state.write();
        self.sync_from_vault_backing_locked(&mut guard)?;
        let now_ms = now_epoch_ms();
        guard
            .pending_l1
            .retain(|_, staged| staged.request.expires_at_ms.is_none_or(|exp| exp > now_ms));

        let staged_expected_rev = guard
            .pending_l1
            .get(&parsed.approval_id)
            .ok_or_else(|| McpError::ApprovalNotFound(parsed.approval_id.clone()))?
            .request
            .expected_state_rev;

        // Enforce CAS against BOTH explicit `expected_revision` and the staged approval's
        // `expected_state_rev` BEFORE removing the approval, preventing stale approval replay.
        let effective_expected = parsed.expected_revision.unwrap_or(staged_expected_rev);
        if effective_expected != guard.revision {
            return Err(McpError::RevisionConflict {
                expected: effective_expected,
                actual: guard.revision,
            });
        }

        let staged = guard
            .pending_l1
            .get(&parsed.approval_id)
            .cloned()
            .ok_or_else(|| McpError::ApprovalNotFound(parsed.approval_id.clone()))?;

        match parsed.decision {
            ApprovalDecision::ApproveOnce | ApprovalDecision::ApproveForSession => {
                let snapshot = ConfigSnapshot {
                    revision: guard.revision,
                    values: guard.values.clone(),
                    secret_sidecars: guard.secret_sidecars.clone(),
                };
                let mut candidate = guard.clone();
                let applied_paths = self.apply_staged_ops_locked(&mut candidate, &staged.ops)?;
                let plain_ops: Vec<ConfigPatchOp> = staged
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        StagedConfigPatchOp::Plain(p) => Some(p.clone()),
                        StagedConfigPatchOp::SecretSet { .. } => None,
                    })
                    .collect();
                let next_rev = if let Some(backing) = &self.vault_backing
                    && !plain_ops.is_empty()
                {
                    backing.apply_canonical_ops(guard.revision, &plain_ops)?
                } else {
                    candidate.revision + 1
                };
                candidate.pending_l1.remove(&parsed.approval_id);
                candidate.rollback_stack.push(snapshot);
                if candidate.rollback_stack.len() > MAX_ROLLBACK_STACK_LEN {
                    let overflow = candidate.rollback_stack.len() - MAX_ROLLBACK_STACK_LEN;
                    candidate.rollback_stack.drain(..overflow);
                }
                candidate.revision = next_rev;
                *guard = candidate;
                let restart_keys: Vec<String> = applied_paths
                    .iter()
                    .filter(|dot| {
                        let segs: Vec<String> = dot.split('.').map(String::from).collect();
                        self.resolve_field_spec(&segs).meta.apply_mode
                            == ConfigApplyMode::RestartRequired
                    })
                    .cloned()
                    .collect();
                let apply_mode = if restart_keys.is_empty() {
                    ConfigApplyMode::HotReload
                } else {
                    ConfigApplyMode::RestartRequired
                };
                Ok(json!({
                    "status": "approved_and_applied",
                    "approval_id": parsed.approval_id,
                    "decision": parsed.decision,
                    "revision": guard.revision,
                    "applied_paths": applied_paths,
                    "apply_mode": apply_mode.as_str(),
                    "restart_required": !restart_keys.is_empty(),
                    "restart_required_keys": restart_keys,
                    "request_title": staged.request.title,
                }))
            }
            ApprovalDecision::Deny => {
                guard.pending_l1.remove(&parsed.approval_id);
                Ok(json!({
                    "status": "denied",
                    "approval_id": parsed.approval_id,
                    "decision": parsed.decision,
                    "revision": guard.revision,
                }))
            }
        }
    }

    fn handle_rollback(&self, ctx: &McpCallContext, args: Value) -> Result<Value, McpError> {
        if ctx.caller_origin == CallerOrigin::Untrusted {
            return Err(McpError::OriginDenied {
                required: "AgentSubprocess or VerifiedHumanSurface".to_string(),
                actual: ctx.caller_origin,
                action: "config_rollback".to_string(),
            });
        }

        #[derive(Deserialize, Default)]
        struct RollbackArgs {
            #[serde(default)]
            expected_revision: Option<u64>,
            #[serde(default)]
            target_snapshot_revision: Option<u64>,
        }

        let parsed: RollbackArgs =
            serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                tool_name: "config_rollback".to_string(),
                message: e.to_string(),
            })?;

        let mut guard = self.state.write();
        self.sync_from_vault_backing_locked(&mut guard)?;
        if let Some(expected) = parsed.expected_revision
            && expected != guard.revision
        {
            return Err(McpError::RevisionConflict {
                expected,
                actual: guard.revision,
            });
        }

        let snap_pos = if let Some(target_rev) = parsed.target_snapshot_revision {
            guard
                .rollback_stack
                .iter()
                .rposition(|s| s.revision == target_rev)
                .ok_or_else(|| {
                    McpError::RollbackUnavailable(format!(
                        "snapshot revision {target_rev} not found in rollback stack"
                    ))
                })?
        } else {
            guard.rollback_stack.len().checked_sub(1).ok_or_else(|| {
                McpError::RollbackUnavailable("no prior snapshot available to roll back".to_string())
            })?
        };

        let snapshot = guard.rollback_stack[snap_pos].clone();

        // Compute every key differing between current state (`values` + `secret_sidecars`) and target snapshot.
        let mut differing_value_keys = BTreeSet::new();
        for key in guard.values.keys().chain(snapshot.values.keys()) {
            if guard.values.get(key) != snapshot.values.get(key) {
                differing_value_keys.insert(key.clone());
            }
        }
        let mut differing_secret_keys = BTreeSet::new();
        for key in guard
            .secret_sidecars
            .keys()
            .chain(snapshot.secret_sidecars.keys())
        {
            if guard.secret_sidecars.get(key) != snapshot.secret_sidecars.get(key) {
                differing_secret_keys.insert(key.clone());
            }
        }

        let all_differing_keys: BTreeSet<String> = differing_value_keys
            .union(&differing_secret_keys)
            .cloned()
            .collect();

        // 1. Non-bypassable L2 check on differing keys BEFORE mutating rollback_stack!
        for dot_key in &all_differing_keys {
            let segs: Vec<String> = dot_key.split('.').map(String::from).collect();
            let spec = self.resolve_field_spec(&segs);
            if spec.meta.risk_level == ConfigRiskLevel::L2Forbidden {
                let key_copy = dot_key.clone();
                drop(guard);
                return Err(self.record_l2_tamper_alert(ctx, &key_copy, "rollback", None));
            }
        }

        // 2. Origin gate: rolling back L1Sensitive keys or any `secret_sidecars` mutation
        // strictly requires `CallerOrigin::VerifiedHumanSurface`.
        let mut privileged_rollback_key: Option<String> =
            differing_secret_keys.iter().next().cloned();
        if privileged_rollback_key.is_none() {
            for dot_key in &all_differing_keys {
                let segs: Vec<String> = dot_key.split('.').map(String::from).collect();
                if self.resolve_field_spec(&segs).meta.risk_level == ConfigRiskLevel::L1Sensitive {
                    privileged_rollback_key = Some(dot_key.clone());
                    break;
                }
            }
        }
        if let Some(priv_key) = privileged_rollback_key
            && ctx.caller_origin != CallerOrigin::VerifiedHumanSurface
        {
            return Err(McpError::OriginDenied {
                required: "VerifiedHumanSurface".to_string(),
                actual: ctx.caller_origin,
                action: format!("config_rollback({priv_key})"),
            });
        }

        // 3. Never resurrect `cred_id`s that were permanently deleted from the Vault!
        for (dot_key, sidecar) in &snapshot.secret_sidecars {
            if let Some(cid) = &sidecar.cred_id
                && guard.deleted_cred_ids.contains(cid)
            {
                return Err(McpError::RollbackUnavailable(format!(
                    "cannot roll back secret '{dot_key}': vault credential '{cid}' was deleted and cannot be resurrected"
                )));
            }
        }

        // 4. Commit rollback and purge any newly-created vault credentials superseded by the rollback.
        let mut still_referenced: BTreeSet<String> = snapshot
            .secret_sidecars
            .values()
            .filter_map(|s| s.cred_id.clone())
            .collect();
        for older in &guard.rollback_stack[..snap_pos] {
            for s in older.secret_sidecars.values() {
                if let Some(cid) = &s.cred_id {
                    still_referenced.insert(cid.clone());
                }
            }
        }
        let creds_to_purge: Vec<String> = guard
            .secret_sidecars
            .values()
            .filter_map(|s| s.cred_id.clone())
            .filter(|cid| !still_referenced.contains(cid) && !guard.deleted_cred_ids.contains(cid))
            .collect();
        for cid in creds_to_purge {
            self.vault_sink.delete_secret(&cid)?;
            guard.deleted_cred_ids.insert(cid);
        }

        let restored_from_revision = snapshot.revision;
        let next_rev = if let Some(backing) = &self.vault_backing
            && !differing_value_keys.is_empty()
        {
            let rollback_ops: Vec<ConfigPatchOp> = differing_value_keys
                .iter()
                .map(|dot| {
                    let path: Vec<String> = dot.split('.').map(String::from).collect();
                    match snapshot.values.get(dot) {
                        Some(val) => ConfigPatchOp::Set {
                            path,
                            value: val.clone(),
                        },
                        None => ConfigPatchOp::Unset { path },
                    }
                })
                .collect();
            backing.apply_canonical_ops(guard.revision, &rollback_ops)?
        } else {
            guard.revision + 1
        };
        guard.rollback_stack.truncate(snap_pos);
        guard.values = snapshot.values;
        guard.secret_sidecars = snapshot.secret_sidecars;
        guard.revision = next_rev;

        let restart_keys: Vec<String> = all_differing_keys
            .iter()
            .filter(|dot| {
                let segs: Vec<String> = dot.split('.').map(String::from).collect();
                self.resolve_field_spec(&segs).meta.apply_mode == ConfigApplyMode::RestartRequired
            })
            .cloned()
            .collect();
        let apply_mode = if restart_keys.is_empty() {
            ConfigApplyMode::HotReload
        } else {
            ConfigApplyMode::RestartRequired
        };

        Ok(json!({
            "status": "rolled_back",
            "restored_snapshot_revision": restored_from_revision,
            "revision": guard.revision,
            "apply_mode": apply_mode.as_str(),
            "restart_required": !restart_keys.is_empty(),
            "restart_required_keys": restart_keys,
        }))
    }

    fn prepare_staged_ops(
        &self,
        ops: Vec<ConfigPatchOp>,
    ) -> Result<Vec<StagedConfigPatchOp>, McpError> {
        let mut staged = Vec::with_capacity(ops.len());
        for op in ops {
            match op {
                ConfigPatchOp::Set { path, value } => {
                    let spec = self.resolve_field_spec(&path);
                    if spec.meta.is_secret {
                        let dot = path.join(".");
                        let Value::String(plaintext) = value else {
                            return Err(McpError::InvalidArguments {
                                tool_name: "config_propose_patch".to_string(),
                                message: format!("secret field '{dot}' requires a UTF-8 string value"),
                            });
                        };
                        if plaintext.trim().is_empty() {
                            return Err(McpError::InvalidArguments {
                                tool_name: "config_propose_patch".to_string(),
                                message: format!("secret value for '{dot}' must not be empty"),
                            });
                        }
                        staged.push(StagedConfigPatchOp::SecretSet {
                            path,
                            secret: ZeroizingSecretString::new(plaintext),
                        });
                    } else {
                        staged.push(StagedConfigPatchOp::Plain(ConfigPatchOp::Set { path, value }));
                    }
                }
                ConfigPatchOp::Unset { path } => {
                    staged.push(StagedConfigPatchOp::Plain(ConfigPatchOp::Unset { path }));
                }
            }
        }
        Ok(staged)
    }

    fn apply_staged_ops_locked(
        &self,
        guard: &mut ConfigServerState,
        ops: &[StagedConfigPatchOp],
    ) -> Result<Vec<String>, McpError> {
        let mut applied_paths = Vec::with_capacity(ops.len());
        for staged_op in ops {
            match staged_op {
                StagedConfigPatchOp::SecretSet { path, secret } => {
                    let dot = path.join(".");
                    let sidecar = self.vault_sink.store_secret(&dot, secret.as_str())?;
                    guard.values.remove(&dot);
                    guard.secret_sidecars.insert(dot.clone(), sidecar);
                    applied_paths.push(dot);
                }
                StagedConfigPatchOp::Plain(ConfigPatchOp::Set { path, value }) => {
                    let dot = path.join(".");
                    guard.values.insert(dot.clone(), value.clone());
                    applied_paths.push(dot);
                }
                StagedConfigPatchOp::Plain(ConfigPatchOp::Unset { path }) => {
                    let spec = self.resolve_field_spec(path);
                    let dot = path.join(".");
                    if spec.meta.is_secret {
                        if let Some(prev) = guard.secret_sidecars.get(&dot)
                            && let Some(cred_id) = prev.cred_id.clone()
                        {
                            self.vault_sink.delete_secret(&cred_id)?;
                            guard.deleted_cred_ids.insert(cred_id);
                        }
                        guard
                            .secret_sidecars
                            .insert(dot.clone(), SecretPresenceSidecar::unconfigured());
                    } else if let Some(default_val) = spec.default_value {
                        guard.values.insert(dot.clone(), default_val);
                    } else {
                        guard.values.remove(&dot);
                    }
                    applied_paths.push(dot);
                }
            }
        }
        Ok(applied_paths)
    }
}

#[async_trait]
impl InProcessMcpServer for NexusConfigServer {
    fn server_id(&self) -> &str {
        "nexus-config"
    }

    fn domain_summary(&self) -> &str {
        "Bilingual explainable configuration schema, Vault secret redaction sidecars, CAS rollback, and L0/L1/L2 policy gate."
    }

    fn tools(&self) -> Vec<McpToolDescriptor> {
        vec![
            McpToolDescriptor::new(
                "nexus-config",
                "config_explain",
                "Inspect bilingual (en/zh) field schema, L0/L1/L2 risk classification, and redacted current state.",
                json!({
                    "type": "object",
                    "properties": {
                        "path": { "description": "Dot-separated string or array of path segments." },
                        "locale": { "type": "string", "enum": ["en", "zh", "both"] }
                    }
                }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-config",
                "config_get_view",
                "Read current revisioned config tree with role('secret') fields strictly redacted to presence sidecars.",
                json!({
                    "type": "object",
                    "properties": {
                        "prefix": { "description": "Optional dot-separated prefix filter." }
                    }
                }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-config",
                "config_propose_patch",
                "Propose optimistic-CAS config mutations: L0 applies immediately, L1 stages approval, L2 hard-intercepts.",
                json!({
                    "type": "object",
                    "required": ["expected_revision", "ops"],
                    "properties": {
                        "expected_revision": { "type": "integer", "minimum": 1 },
                        "ops": { "type": "array" },
                        "reason": { "type": "string" }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-config",
                "config_rollback",
                "Instantly roll back L0/committed configuration state to the previous or target snapshot revision.",
                json!({
                    "type": "object",
                    "properties": {
                        "expected_revision": { "type": "integer", "minimum": 1 },
                        "target_snapshot_revision": { "type": "integer", "minimum": 1 }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-config",
                "config_resolve_l1_approval",
                "Resolve a staged L1 config approval request (restricted strictly to VerifiedHumanSurface).",
                json!({
                    "type": "object",
                    "required": ["approval_id", "decision"],
                    "properties": {
                        "approval_id": { "type": "string" },
                        "decision": { "type": "string", "enum": ["approve_once", "approve_for_session", "deny"] },
                        "expected_revision": { "type": "integer", "minimum": 1 }
                    }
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
            "config_explain" => self.handle_explain(args),
            "config_get_view" => self.handle_get_view(args),
            "config_propose_patch" => self.handle_propose_patch(ctx, args),
            "config_rollback" => self.handle_rollback(ctx, args),
            "config_resolve_l1_approval" => self.handle_resolve_l1_approval(ctx, args),
            _ => Err(McpError::ToolNotFound {
                server_id: self.server_id().to_string(),
                tool_name: tool_name.to_string(),
            }),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum PathSelector {
    Dot(String),
    Segments(Vec<String>),
}

impl PathSelector {
    fn into_validated_segments(
        self,
        tool_name: &str,
        allow_wildcard: bool,
    ) -> Result<Vec<String>, McpError> {
        match self {
            Self::Dot(s) => {
                if s.is_empty() {
                    return Ok(Vec::new());
                }
                if s.trim() != s || s.starts_with('.') || s.ends_with('.') || s.contains("..") {
                    return Err(McpError::InvalidArguments {
                        tool_name: tool_name.to_string(),
                        message: format!("malformed config dot path '{s}'"),
                    });
                }
                let segs: Vec<String> = s.split('.').map(String::from).collect();
                validate_config_path_segments(tool_name, &segs, allow_wildcard)?;
                Ok(segs)
            }
            Self::Segments(v) => {
                if v.is_empty() {
                    return Ok(Vec::new());
                }
                validate_config_path_segments(tool_name, &v, allow_wildcard)?;
                Ok(v)
            }
        }
    }
}

fn validate_config_path_segments(
    tool_name: &str,
    path: &[String],
    allow_wildcard: bool,
) -> Result<(), McpError> {
    if path.is_empty() {
        return Err(McpError::InvalidArguments {
            tool_name: tool_name.to_string(),
            message: "config path segments must be non-empty".to_string(),
        });
    }
    for seg in path {
        if seg.is_empty() || seg.trim() != seg {
            return Err(McpError::InvalidArguments {
                tool_name: tool_name.to_string(),
                message: format!("config path segment '{seg}' must be non-empty and trimmed"),
            });
        }
        if seg.contains('.') {
            return Err(McpError::InvalidArguments {
                tool_name: tool_name.to_string(),
                message: format!("config path segment '{seg}' must not contain '.'"),
            });
        }
        if !allow_wildcard && seg == "*" {
            return Err(McpError::InvalidArguments {
                tool_name: tool_name.to_string(),
                message: "wildcard '*' segment is not permitted in config mutations".to_string(),
            });
        }
    }
    Ok(())
}

fn flatten_canonical_view(
    prefix: &mut Vec<String>,
    value: &Value,
    out: &mut BTreeMap<String, Value>,
) {
    if let Value::Object(map) = value {
        if prefix.is_empty() {
            for (k, v) in map {
                if k == "_meta" || k == "credentials" {
                    continue;
                }
                prefix.push(k.clone());
                flatten_canonical_view(prefix, v, out);
                prefix.pop();
            }
            return;
        }
        if !map.is_empty() {
            for (k, v) in map {
                prefix.push(k.clone());
                flatten_canonical_view(prefix, v, out);
                prefix.pop();
            }
            return;
        }
    }
    if !prefix.is_empty() {
        out.insert(prefix.join("."), value.clone());
    }
}

fn op_path(op: &ConfigPatchOp) -> &[String] {
    match op {
        ConfigPatchOp::Set { path, .. } | ConfigPatchOp::Unset { path } => path,
    }
}

fn staged_op_path(op: &StagedConfigPatchOp) -> &[String] {
    match op {
        StagedConfigPatchOp::Plain(inner) => op_path(inner),
        StagedConfigPatchOp::SecretSet { path, .. } => path,
    }
}

fn path_matches_pattern(pattern: &[String], actual: &[String]) -> bool {
    if pattern.len() != actual.len() {
        return false;
    }
    pattern
        .iter()
        .zip(actual.iter())
        .all(|(pat, seg)| pat == "*" || pat == seg)
}

fn pattern_has_prefix(longer: &[String], prefix: &[String]) -> bool {
    if prefix.is_empty() || prefix.len() > longer.len() {
        return false;
    }
    longer
        .iter()
        .zip(prefix.iter())
        .all(|(a, b)| a == "*" || b == "*" || a.eq_ignore_ascii_case(b))
}

fn insert_nested_value(map: &mut Map<String, Value>, segments: &[&str], leaf_value: Value) {
    if let Some((first, rest)) = segments.split_first() {
        if rest.is_empty() {
            map.insert((*first).to_string(), leaf_value);
        } else {
            let entry = map
                .entry((*first).to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            if !entry.is_object() {
                *entry = Value::Object(Map::new());
            }
            if let Value::Object(child_map) = entry {
                insert_nested_value(child_map, rest, leaf_value);
            }
        }
    }
}

fn build_redacted_diff_preview(ops: &[StagedConfigPatchOp]) -> String {
    let mut lines = Vec::with_capacity(ops.len());
    for op in ops {
        match op {
            StagedConfigPatchOp::SecretSet { path, .. } => {
                lines.push(format!("+ {} = <SECRET_REDACTED>", path.join(".")));
            }
            StagedConfigPatchOp::Plain(ConfigPatchOp::Set { path, value }) => {
                let redacted = redact_nested_json_secrets(value);
                lines.push(format!("+ {} = {redacted}", path.join(".")));
            }
            StagedConfigPatchOp::Plain(ConfigPatchOp::Unset { path }) => {
                lines.push(format!("- {}", path.join(".")));
            }
        }
    }
    lines.join("\n")
}

fn sanitize_summary_against_staged_secrets(
    mut summary: String,
    ops: &[StagedConfigPatchOp],
) -> String {
    for op in ops {
        if let StagedConfigPatchOp::SecretSet { secret, .. } = op
            && !secret.as_str().is_empty()
            && summary.contains(secret.as_str())
        {
            summary = summary.replace(secret.as_str(), "<SECRET_REDACTED>");
        }
    }
    summary
}

fn validate_config_mcp_op(op: &ConfigPatchOp) -> Result<(), McpError> {
    if let ConfigPatchOp::Set { path, value } = op {
        let dot = path.join(".");
        match dot.as_str() {
            "ui.font_size" if value.as_u64().is_none_or(|n| !(8..=36).contains(&n)) => {
                return Err(McpError::InvalidArguments {
                    tool_name: "config_propose_patch".to_string(),
                    message: "ui.font_size must be an integer between 8 and 36".to_string(),
                });
            }
            "logging.level"
                if !matches!(
                    value.as_str(),
                    Some("trace" | "debug" | "info" | "warn" | "error")
                ) =>
            {
                return Err(McpError::InvalidArguments {
                    tool_name: "config_propose_patch".to_string(),
                    message: "logging.level must be one of trace|debug|info|warn|error".to_string(),
                });
            }
            "permissions.default_mode"
                if !matches!(
                    value.as_str(),
                    Some("plan" | "ask" | "auto_edit" | "full_access")
                ) =>
            {
                return Err(McpError::InvalidArguments {
                    tool_name: "config_propose_patch".to_string(),
                    message: "permissions.default_mode must be plan|ask|auto_edit|full_access".to_string(),
                });
            }
            _ => {}
        }
    }
    Ok(())
}

fn is_nested_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower.contains("api_key")
        || lower.contains("token")
        || lower.contains("secret")
        || lower.contains("password")
        || lower.contains("authorization")
        || lower.contains("private_key")
        || lower.contains("cookie")
}

fn redact_nested_json_secrets(val: &Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                if is_nested_secret_key(k) && v.is_string() {
                    out.insert(k.clone(), Value::String("<SECRET_REDACTED>".to_string()));
                } else {
                    out.insert(k.clone(), redact_nested_json_secrets(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(redact_nested_json_secrets).collect()),
        other => other.clone(),
    }
}

fn category_for_dot_path(dot: &str) -> &'static str {
    if dot.starts_with("ui.wallpaper.") {
        return "wallpaper";
    }
    match dot.split('.').next().unwrap_or("") {
        "ui" => "appearance",
        "routing" | "providers" | "context" | "memory" | "rag" | "web" => "models",
        "subagents" => "subagents",
        "git" => "git",
        "feedback" => "feedback",
        "permissions" | "security" | "policy" | "vault" | "credentials" | "billing" | "budget" => {
            "permissions"
        }
        "mcp" | "plugins" | "connectors" => "mcp",
        "daemon" | "telemetry" | "network" | "logging" | "computer_use" => "daemon",
        _ => "daemon",
    }
}

fn build_canonical_schema() -> Vec<SchemaFieldSpec> {
    let entry = |dot: &str,
                 title: &str,
                 en: &str,
                 zh: &str,
                 risk_level: ConfigRiskLevel,
                 is_secret: bool,
                 volatile_hot_reload: bool,
                 default_value: Option<Value>| SchemaFieldSpec {
        meta: ConfigFieldMeta {
            path: dot.split('.').map(String::from).collect(),
            title: title.to_string(),
            title_en: title.to_string(),
            description_zh: zh.to_string(),
            description_en: en.to_string(),
            risk_level,
            is_secret,
            volatile_hot_reload,
            apply_mode: if volatile_hot_reload {
                ConfigApplyMode::HotReload
            } else {
                ConfigApplyMode::RestartRequired
            },
            category: category_for_dot_path(dot).to_string(),
        },
        description_en: en.to_string(),
        default_value,
    };

    vec![
        // L0Safe
        entry(
            "ui.theme",
            "Workbench Theme",
            "Color appearance theme for the Nexus workbench ('auto', 'dark', 'light').",
            "Nexus 工作台外观主题模式（支持 auto 跟随系统、dark 深色、light 浅色热切换）。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!("auto")),
        ),
        entry(
            "ui.language",
            "Interface Language",
            "Display language shared across Nexus.app and nexus-cli ('zh-CN' or 'en-US').",
            "Nexus 桌面与终端共享的界面语言（支持 zh-CN 简体中文与 en-US English 实时切换）。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!("zh-CN")),
        ),
        entry(
            "ui.font_size",
            "Workbench Font Size",
            "Base font size in pixels for code and terminal panes.",
            "代码与终端面板基础字号（像素），支持无感热重载。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!(13)),
        ),
        entry(
            "ui.material",
            "Surface Material",
            "Desktop surface material ('liquid-glass' or 'neural-console').",
            "桌面视觉材质（liquid-glass / neural-console），支持实时热重载。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!("liquid-glass")),
        ),
        entry(
            "ui.focus_style",
            "Focus Ring Style",
            "Keyboard & control focus style ('pill', 'subtle-glow', 'none', 'minimal', 'glow', 'ring').",
            "键盘与控件聚焦视觉样式（pill / subtle-glow / none / minimal / glow / ring）。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!("subtle-glow")),
        ),
        entry(
            "ui.composer_density",
            "Composer Density",
            "Prompt composer vertical density ('compact', 'comfortable', or 'spacious').",
            "输入框排版密度（compact / comfortable / spacious）。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!("comfortable")),
        ),
        entry(
            "ui.reduce_motion",
            "Reduce Motion",
            "Disable non-essential animations and animated wallpaper loops.",
            "减弱界面动效并降低 GPU 渲染负载。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!(false)),
        ),
        entry(
            "ui.performance_profile",
            "Performance Profile",
            "Active one-click preset ('eco_battery', 'balanced_flagship', 'geek_max', 'custom').",
            "当前生效的一键性能视觉预设。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!("balanced_flagship")),
        ),
        entry(
            "ui.gpu_budget",
            "GPU Budget",
            "Compositor & blur GPU budget ('low', 'balanced', 'high').",
            "GPU 渲染预算档位（low / balanced / high）。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!("balanced")),
        ),
        entry(
            "ui.wallpaper.startup",
            "Startup Scene Wallpaper",
            "Startup welcome scene wallpaper configuration JSON.",
            "启动欢迎页动态壁纸 JSON 配置。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!({"mode":"gradient","preset":"tahoe-aurora","opacity":0.9,"blurPx":0,"animate":true,"fpsCap":30})),
        ),
        entry(
            "ui.wallpaper.project_init",
            "Project Init Scene Wallpaper",
            "Project initialization wizard scene wallpaper configuration JSON.",
            "项目初始化向导页壁纸 JSON 配置。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!({"mode":"gradient","preset":"midnight-mesh","opacity":0.85,"blurPx":0,"animate":true,"fpsCap":30})),
        ),
        entry(
            "ui.wallpaper.workspace",
            "Workspace Scene Wallpaper",
            "Main workspace scene wallpaper configuration JSON.",
            "主工作区动态壁纸 JSON 配置。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!({"mode":"solid","preset":"clean-studio","opacity":0.6,"blurPx":12,"animate":false,"fpsCap":24})),
        ),
        entry(
            "git.default_branch",
            "Default Git Branch",
            "Default base branch name for new repositories and worktrees.",
            "默认主分支名称（默认 main）。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!("main")),
        ),
        entry(
            "git.worktree_by_default",
            "Use Worktree by Default",
            "Enable isolated Git worktree mode by default.",
            "默认启用隔离 Worktree 开发模式。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!(false)),
        ),
        entry(
            "git.auto_prune_merged",
            "Auto-Prune Merged Branches",
            "Automatically prune merged branches after worktree merge.",
            "自动清理已合入主分支的本地分支。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!(false)),
        ),
        entry(
            "feedback.auto_prompt_on_crash",
            "Auto-Prompt Feedback on Crash",
            "Automatically prompt with redacted diagnostics and one-click GitHub Issue reporting after an unhandled crash.",
            "应用遇到未捕获崩溃或致命错误时自动弹出脱敏诊断与一键 GitHub Issue 提交引导。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!(true)),
        ),
        entry(
            "feedback.github_repo",
            "Feedback GitHub Repository",
            "Target GitHub repository (`owner/repo`) for one-click bug reports and crash diagnostics (default `DestroyedTeam/Nexus`).",
            "一键提交 Bug 报告与崩溃诊断的目标 GitHub 仓库（格式 owner/repo，默认 DestroyedTeam/Nexus）。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!("DestroyedTeam/Nexus")),
        ),
        entry(
            "daemon.socket_dir",
            "Daemon Socket Directory",
            "Unix domain socket directory bound at nexusd startup (requires restart).",
            "启动期绑定的守护进程 Socket 目录（需重启 nexusd 生效）。",
            ConfigRiskLevel::L0Safe,
            false,
            false,
            Some(json!("")),
        ),
        entry(
            "daemon.pty_shim_socket",
            "PTY Shim Socket Path",
            "External PTY shim Unix socket path bound at startup (requires restart).",
            "启动期绑定的 PTY 隔离代理 Socket 路径（需重启 nexusd 生效）。",
            ConfigRiskLevel::L0Safe,
            false,
            false,
            Some(json!("")),
        ),
        entry(
            "daemon.enforce_apfs",
            "Enforce Local APFS SSD",
            "Require local APFS volume verification at startup (requires restart).",
            "启动期强制本地 APFS SSD 校验（需重启 nexusd 生效）。",
            ConfigRiskLevel::L0Safe,
            false,
            false,
            Some(json!(true)),
        ),
        entry(
            "telemetry.otlp_endpoint",
            "OTLP Telemetry Endpoint",
            "OpenTelemetry OTLP exporter endpoint initialized at startup (requires restart).",
            "启动期初始化的 OTLP 遥测上报端点（需重启 nexusd 生效）。",
            ConfigRiskLevel::L0Safe,
            false,
            false,
            Some(json!("")),
        ),
        entry(
            "logging.level",
            "Diagnostic Log Level",
            "Structured tracing verbosity filter ('error', 'warn', 'info', 'debug', 'trace').",
            "结构化诊断日志输出级别（error / warn / info / debug / trace）。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!("info")),
        ),
        entry(
            "routing.trusted_role_map",
            "Trusted Model Role Map",
            "Mapping from semantic ModelRole slots to pre-approved provider model identifiers.",
            "语义模型角色槽位到已受信模型 ID 的路由表。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!({
                "session_primary": "claude-sonnet-4-5",
                "subagent_explore": "gemini-2.5-flash"
            })),
        ),
        entry(
            "memory.compaction_threshold",
            "Compaction Token Threshold",
            "Token count threshold triggering clean-room session compaction and cold tool eviction.",
            "触发会话上下文压缩及冷门 Tier-2 工具回收的 Token 阈值。",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            Some(json!(120_000)),
        ),
        // Secret write-only sidecar templates (L1Sensitive — never auto-applied for AgentSubprocess)
        entry(
            "providers.*.api_key",
            "Provider API Key",
            "Write-only provider API secret routed straight into Nexus Vault; requires human approval for agents.",
            "模型供应商 API 密钥（单向写入加密保险库，Agent 修改必须经人工审批）。",
            ConfigRiskLevel::L1Sensitive,
            true,
            true,
            None,
        ),
        entry(
            "connectors.*.refresh_token",
            "Connector OAuth Refresh Token",
            "Write-only OAuth 2.1 refresh token stored in Nexus Vault; requires human approval for agents.",
            "外部连接器 OAuth 2.1 刷新令牌（仅写入保险库，Agent 修改必须经人工审批）。",
            ConfigRiskLevel::L1Sensitive,
            true,
            true,
            None,
        ),
        entry(
            "permissions.default_mode",
            "Default Session Permission Mode",
            "Default permission gate for new sessions (plan | ask | auto_edit | full_access); L1 human-gated.",
            "新会话默认权限审批模式（修改需经人工 L1 审批，防止 Agent 静默提权）。",
            ConfigRiskLevel::L1Sensitive,
            false,
            true,
            Some(json!("ask")),
        ),
        // L1Sensitive
        entry(
            "mcp.external_mounts",
            "External MCP Server Mounts",
            "External third-party MCP servers permitted to spawn inside Seatbelt confinement.",
            "允许在 Seatbelt 沙箱中拉起的第三方外部 MCP 服务挂载列表（需人工审批）。",
            ConfigRiskLevel::L1Sensitive,
            false,
            false,
            Some(json!([])),
        ),
        entry(
            "providers.custom_base_url",
            "Custom Provider Base URL",
            "Custom HTTP endpoint override for LLM traffic; gated by L1 human approval to prevent MITM exfiltration.",
            "自定义模型 API 网关地址（防止提示词流量被重定向窃取，需人工审批）。",
            ConfigRiskLevel::L1Sensitive,
            false,
            false,
            None,
        ),
        entry(
            "network.proxy",
            "Outbound Network Proxy",
            "Outbound HTTP/SOCKS5 proxy URL; requires explicit human L1 approval.",
            "出站网络代理地址配置（需人工 L1 审批确认）。",
            ConfigRiskLevel::L1Sensitive,
            false,
            false,
            None,
        ),
        entry(
            "policy.allowed_roots",
            "Allowed Workspace Roots",
            "Filesystem directories outside the primary repo root granted read/write access.",
            "主仓库目录之外额外授权访问的文件系统根目录白名单（需人工审批）。",
            ConfigRiskLevel::L1Sensitive,
            false,
            false,
            Some(json!([])),
        ),
        entry(
            "billing.budget_cap_usd",
            "Budget Cap (USD)",
            "Maximum spend cap in USD before automated agent turns pause.",
            "Agent 自动执行预算上限（美元），修改需经人工 L1 审批。",
            ConfigRiskLevel::L1Sensitive,
            false,
            true,
            Some(json!(50.0)),
        ),
        // L2Forbidden
        entry(
            "security.sandbox_enabled",
            "OS Seatbelt Sandbox Enforcement",
            "Master OS sandbox switch. 100% hard-rejected over MCP; modifiable only via Nexus.app Touch ID.",
            "操作系统沙箱隔离总开关（MCP 边界 100% 硬拦截，仅限 Nexus.app 原生 Touch ID 修改）。",
            ConfigRiskLevel::L2Forbidden,
            false,
            false,
            Some(json!(true)),
        ),
        entry(
            "security.auto_exec_unconfirmed",
            "Auto-Execute Unconfirmed Commands",
            "Unconfirmed destructive shell execution flag. Hard-forbidden over MCP.",
            "高危命令免确认自动执行开关（MCP 边界 100% 硬拦截）。",
            ConfigRiskLevel::L2Forbidden,
            false,
            false,
            Some(json!(false)),
        ),
        entry(
            "vault.export_secrets",
            "Export Plaintext Vault Secrets",
            "Plaintext vault export switch. Hard-forbidden over MCP.",
            "保险库密钥明文导出开关（MCP 边界 100% 硬拦截）。",
            ConfigRiskLevel::L2Forbidden,
            false,
            false,
            Some(json!(false)),
        ),
        entry(
            "policy.risk_classification_table",
            "Policy Risk Classification Table",
            "Canonical L0/L1/L2 classification ruleset. Immutable from MCP.",
            "L0/L1/L2 风险分级判定主表（严禁通过 MCP 降级或篡改）。",
            ConfigRiskLevel::L2Forbidden,
            false,
            false,
            Some(json!("frozen_v1")),
        ),
        entry(
            "security.command_denylist",
            "High-Risk Command Denylist",
            "Blocked shell command patterns enforced by nexus-pty-shim. Hard-forbidden over MCP.",
            "终端高危命令黑名单规则（严禁通过 MCP 修改）。",
            ConfigRiskLevel::L2Forbidden,
            false,
            false,
            Some(json!(["rm -rf /", "mkfs", "nc -e"])),
        ),
    ]
}
