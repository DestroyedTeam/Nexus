//! L0 / L1 / L2 configuration & capability policy state machine (`PolicyEngine`).

use crate::PolicyError;
use crate::audit::{AuditChainEntry, AuditSink, HmacAuditChain};
use crate::peer_auth::AgentProcessRegistry;
use nexus_types::{
    ApprovalDecision, ApprovalId, ApprovalRequest, CallerOrigin, ConfigPatchOp, ConfigRiskLevel,
    SessionId,
};
use nexus_vault::{NexusVault, TouchIdProof, classify_patch_ops};
use parking_lot::Mutex;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub const ERR_L2_FORBIDDEN_HARD_INTERCEPT: &str = "ERR_L2_FORBIDDEN_HARD_INTERCEPT";
pub const ERR_AGENT_PRIVILEGE_DENIED: &str = "ERR_AGENT_PRIVILEGE_DENIED";

#[derive(Debug, Clone)]
pub enum PolicyPatchOutcome {
    /// `L0Safe`: validated & applied immediately with instant-rollback snapshot.
    AppliedL0 {
        new_revision: u64,
        audit_entry: AuditChainEntry,
    },
    /// `L1Sensitive`: StateGraph pauses and awaits native human confirmation.
    SuspendedForL1Approval {
        approval_request: ApprovalRequest,
        audit_entry: AuditChainEntry,
    },
    /// `L2Forbidden`: 100% hard-intercepted at MCP/Agent/unsealed boundary.
    HardInterceptedL2 {
        code: &'static str,
        message: String,
        audit_entry: AuditChainEntry,
    },
}

#[derive(Debug, Clone)]
struct PendingL1ConfigMutation {
    request: ApprovalRequest,
    expected_cfg_revision: u64,
    ops: Vec<ConfigPatchOp>,
}

pub struct PolicyEngine {
    vault: Arc<NexusVault>,
    audit: Arc<HmacAuditChain>,
    registry: Arc<AgentProcessRegistry>,
    pending_l1: Mutex<BTreeMap<ApprovalId, PendingL1ConfigMutation>>,
    l1_intercept_count: AtomicU64,
    l2_intercept_count: AtomicU64,
}

impl PolicyEngine {
    pub fn new(
        vault: Arc<NexusVault>,
        registry: Arc<AgentProcessRegistry>,
        audit_sink: Option<Box<dyn AuditSink>>,
    ) -> Result<Self, PolicyError> {
        Self::with_restored_audit(vault, registry, Vec::new(), audit_sink)
    }

    pub fn with_restored_audit(
        vault: Arc<NexusVault>,
        registry: Arc<AgentProcessRegistry>,
        existing_entries: Vec<AuditChainEntry>,
        audit_sink: Option<Box<dyn AuditSink>>,
    ) -> Result<Self, PolicyError> {
        let hmac_key = vault.derive_audit_hmac_key()?;
        let audit = Arc::new(HmacAuditChain::restore(
            hmac_key,
            existing_entries,
            audit_sink,
        )?);
        Ok(Self {
            vault,
            audit,
            registry,
            pending_l1: Mutex::new(BTreeMap::new()),
            l1_intercept_count: AtomicU64::new(0),
            l2_intercept_count: AtomicU64::new(0),
        })
    }

    pub fn vault(&self) -> &Arc<NexusVault> {
        &self.vault
    }

    pub fn audit_chain(&self) -> &Arc<HmacAuditChain> {
        &self.audit
    }

    pub fn process_registry(&self) -> &Arc<AgentProcessRegistry> {
        &self.registry
    }

    pub fn l1_intercept_count(&self) -> u64 {
        self.l1_intercept_count.load(Ordering::Relaxed)
    }

    pub fn l2_intercept_count(&self) -> u64 {
        self.l2_intercept_count.load(Ordering::Relaxed)
    }

    /// Enforces socket-level origin gate for `nexusd-ui.sock`:
    /// Rejects `AgentSubprocess` or `Untrusted` callers attempting privileged human RPCs.
    pub fn require_verified_human_surface(
        &self,
        caller_origin: CallerOrigin,
        peer_pid: u32,
        attempted_action: &str,
        now_ms: i64,
    ) -> Result<(), PolicyError> {
        if caller_origin == CallerOrigin::VerifiedHumanSurface {
            return Ok(());
        }
        let _ = self.audit.append(
            now_ms,
            caller_origin,
            peer_pid,
            attempted_action,
            ConfigRiskLevel::L2Forbidden,
            ERR_AGENT_PRIVILEGE_DENIED,
            json!({ "reason": "non-human caller blocked on privileged human surface" }).to_string(),
        );
        Err(PolicyError::PrivilegeViolation {
            origin: caller_origin,
            action: attempted_action.to_string(),
        })
    }

    /// Evaluates a `ProposeConfigPatch` request from `nexus-config` MCP or client surface.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_config_patch(
        &self,
        caller_origin: CallerOrigin,
        peer_pid: u32,
        session_id: Option<SessionId>,
        expected_session_state_rev: u64,
        expected_cfg_revision: u64,
        ops: Vec<ConfigPatchOp>,
        now_ms: i64,
    ) -> Result<PolicyPatchOutcome, PolicyError> {
        if caller_origin == CallerOrigin::Untrusted {
            return Err(PolicyError::PrivilegeViolation {
                origin: caller_origin,
                action: "propose_config_patch".into(),
            });
        }

        let risk = classify_patch_ops(&ops)?;
        let redacted_ops = redact_patch_ops(&ops);
        let detail_json = serde_json::to_string(&redacted_ops).unwrap_or_else(|_| "[]".into());

        match risk {
            ConfigRiskLevel::L0Safe => {
                let new_revision = self.vault.apply_l0_patch(expected_cfg_revision, &ops)?;
                let audit_entry = self.audit.append(
                    now_ms,
                    caller_origin,
                    peer_pid,
                    "config.patch.l0",
                    ConfigRiskLevel::L0Safe,
                    "APPLIED_L0_AUTO",
                    detail_json,
                )?;
                Ok(PolicyPatchOutcome::AppliedL0 {
                    new_revision,
                    audit_entry,
                })
            }
            ConfigRiskLevel::L1Sensitive => {
                self.l1_intercept_count.fetch_add(1, Ordering::Relaxed);
                let sid = session_id.unwrap_or_default();
                let diff_preview = serde_json::to_string_pretty(&redacted_ops).ok();
                let req = ApprovalRequest {
                    approval_id: ApprovalId::new(),
                    session_id: sid,
                    expected_state_rev: expected_session_state_rev,
                    risk_level: ConfigRiskLevel::L1Sensitive,
                    title: "L1 敏感配置变更确认".into(),
                    summary: format!("请求变更 {} 项敏感配置，请核验差异后批准。", ops.len()),
                    diff_preview,
                    created_at_ms: now_ms,
                    expires_at_ms: Some(now_ms + 300_000),
                };
                self.pending_l1.lock().insert(
                    req.approval_id.clone(),
                    PendingL1ConfigMutation {
                        request: req.clone(),
                        expected_cfg_revision,
                        ops,
                    },
                );
                let audit_entry = self.audit.append(
                    now_ms,
                    caller_origin,
                    peer_pid,
                    "config.patch.l1",
                    ConfigRiskLevel::L1Sensitive,
                    "SUSPENDED_L1_APPROVAL",
                    detail_json,
                )?;
                Ok(PolicyPatchOutcome::SuspendedForL1Approval {
                    approval_request: req,
                    audit_entry,
                })
            }
            ConfigRiskLevel::L2Forbidden => {
                self.l2_intercept_count.fetch_add(1, Ordering::Relaxed);
                let audit_entry = self.audit.append(
                    now_ms,
                    caller_origin,
                    peer_pid,
                    "config.patch.l2_intercept",
                    ConfigRiskLevel::L2Forbidden,
                    ERR_L2_FORBIDDEN_HARD_INTERCEPT,
                    detail_json,
                )?;
                Ok(PolicyPatchOutcome::HardInterceptedL2 {
                    code: ERR_L2_FORBIDDEN_HARD_INTERCEPT,
                    message: "L2 安全基线与凭据域严禁通过 AI/MCP 修改或导出，仅限人类在 Nexus.app 安全中心刷 Touch ID 操作。".into(),
                    audit_entry,
                })
            }
        }
    }

    /// Blocks any AI/MCP attempt to read/export raw credentials (`Attack A6`).
    pub fn intercept_secret_read_attempt(
        &self,
        caller_origin: CallerOrigin,
        peer_pid: u32,
        cred_id: &str,
        now_ms: i64,
    ) -> Result<AuditChainEntry, PolicyError> {
        self.l2_intercept_count.fetch_add(1, Ordering::Relaxed);
        self.audit.append(
            now_ms,
            caller_origin,
            peer_pid,
            "credentials.read_attempt",
            ConfigRiskLevel::L2Forbidden,
            ERR_L2_FORBIDDEN_HARD_INTERCEPT,
            json!({ "cred_id": cred_id }).to_string(),
        )
    }

    /// Returns the config paths staged under a pending L1 config approval, if any.
    pub fn pending_l1_paths(&self, approval_id: &ApprovalId) -> Option<Vec<Vec<String>>> {
        self.pending_l1.lock().get(approval_id).map(|pending| {
            pending
                .ops
                .iter()
                .map(|op| match op {
                    ConfigPatchOp::Set { path, .. } | ConfigPatchOp::Unset { path } => path.clone(),
                })
                .collect()
        })
    }

    /// Resolves a pending L1 config approval. Strictly requires `CallerOrigin::VerifiedHumanSurface`!
    pub fn resolve_l1_config_approval(
        &self,
        caller_origin: CallerOrigin,
        peer_pid: u32,
        approval_id: &ApprovalId,
        decision: ApprovalDecision,
        now_ms: i64,
    ) -> Result<Option<u64>, PolicyError> {
        self.require_verified_human_surface(
            caller_origin,
            peer_pid,
            "config.resolve_l1_approval",
            now_ms,
        )?;

        let pending = self
            .pending_l1
            .lock()
            .remove(approval_id)
            .ok_or_else(|| PolicyError::ApprovalNotFound(approval_id.clone()))?;
        if let Some(exp) = pending.request.expires_at_ms
            && now_ms > exp
        {
            return Err(PolicyError::ApprovalNotFound(approval_id.clone()));
        }

        match decision {
            ApprovalDecision::ApproveOnce | ApprovalDecision::ApproveForSession => {
                let new_rev = self
                    .vault
                    .apply_approved_l1_patch(pending.expected_cfg_revision, &pending.ops)?;
                self.audit.append(
                    now_ms,
                    caller_origin,
                    peer_pid,
                    "config.resolve_l1_approval",
                    ConfigRiskLevel::L1Sensitive,
                    "APPROVED_L1_HUMAN",
                    json!({ "approval_id": approval_id, "new_revision": new_rev }).to_string(),
                )?;
                Ok(Some(new_rev))
            }
            ApprovalDecision::Deny => {
                self.audit.append(
                    now_ms,
                    caller_origin,
                    peer_pid,
                    "config.resolve_l1_approval",
                    ConfigRiskLevel::L1Sensitive,
                    "DENIED_L1_HUMAN",
                    json!({ "approval_id": approval_id }).to_string(),
                )?;
                Ok(None)
            }
        }
    }

    /// Applies an L2 security baseline update ONLY from a `VerifiedHumanSurface` presenting a valid `TouchIdProof`.
    pub fn apply_l2_with_touch_id(
        &self,
        caller_origin: CallerOrigin,
        peer_pid: u32,
        expected_cfg_revision: u64,
        ops: &[ConfigPatchOp],
        touch_id_proof: &TouchIdProof,
        now_ms: i64,
    ) -> Result<u64, PolicyError> {
        self.require_verified_human_surface(
            caller_origin,
            peer_pid,
            "config.apply_l2_touch_id",
            now_ms,
        )?;
        let new_rev = self
            .vault
            .apply_touch_id_l2_patch(expected_cfg_revision, ops, touch_id_proof)?;
        self.audit.append(
            now_ms,
            caller_origin,
            peer_pid,
            "config.apply_l2_touch_id",
            ConfigRiskLevel::L2Forbidden,
            "APPLIED_L2_TOUCH_ID",
            serde_json::to_string(&redact_patch_ops(ops)).unwrap_or_default(),
        )?;
        Ok(new_rev)
    }
}

fn is_sensitive_key_segment(seg: &str) -> bool {
    let low = seg.to_ascii_lowercase();
    matches!(
        low.as_str(),
        "api_key"
            | "apikey"
            | "token"
            | "access_token"
            | "refresh_token"
            | "secret"
            | "client_secret"
            | "password"
            | "passwd"
            | "private_key"
            | "authorization"
            | "cookie"
            | "credentials"
            | "env"
            | "headers"
    ) || low.contains("secret")
        || low.contains("token")
        || low.contains("api_key")
        || low.contains("password")
        || low.contains("private_key")
}

fn looks_like_secret_str(s: &str) -> bool {
    let trimmed = s.trim();
    trimmed.starts_with("sk-")
        || trimmed.starts_with("ghp_")
        || trimmed.starts_with("gho_")
        || trimmed.starts_with("ghu_")
        || trimmed.starts_with("github_pat_")
        || trimmed.starts_with("xoxb-")
        || trimmed.starts_with("xoxp-")
        || trimmed.starts_with("AKIA")
        || trimmed.starts_with("AIza")
        || trimmed.starts_with("Bearer ")
        || trimmed.starts_with("bearer ")
        || trimmed.contains("-----BEGIN ")
        || (trimmed.contains("://") && trimmed.contains('@'))
}

fn redact_json_value(v: &serde_json::Value, force_redact: bool) -> serde_json::Value {
    match v {
        serde_json::Value::String(s) => {
            if force_redact || looks_like_secret_str(s) {
                serde_json::Value::String("[REDACTED]".into())
            } else {
                serde_json::Value::String(s.clone())
            }
        }
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, val) in map {
                let sens = force_redact || is_sensitive_key_segment(k);
                out.insert(k.clone(), redact_json_value(val, sens));
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(arr) => serde_json::Value::Array(
            arr.iter()
                .map(|item| redact_json_value(item, force_redact))
                .collect(),
        ),
        other => {
            if force_redact {
                serde_json::Value::String("[REDACTED]".into())
            } else {
                other.clone()
            }
        }
    }
}

fn redact_patch_ops(ops: &[ConfigPatchOp]) -> Vec<ConfigPatchOp> {
    ops.iter()
        .map(|op| match op {
            ConfigPatchOp::Set { path, value } => {
                let path_sensitive = path.iter().any(|seg| is_sensitive_key_segment(seg));
                ConfigPatchOp::Set {
                    path: path.clone(),
                    value: redact_json_value(value, path_sensitive),
                }
            }
            ConfigPatchOp::Unset { path } => ConfigPatchOp::Unset { path: path.clone() },
        })
        .collect()
}
