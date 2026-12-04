//! Unified error types and canonical error codes for `nexus-mcp`.

use nexus_types::{ApprovalId, CallerOrigin};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

/// Non-bypassable hard-intercept error code returned whenever any MCP caller attempts
/// to mutate an `L2Forbidden` configuration path.
pub const ERR_L2_FORBIDDEN_HARD_INTERCEPT: &str = "ERR_L2_FORBIDDEN_HARD_INTERCEPT";

/// Canonical error code returned when a caller origin lacks authority for a privileged operation.
pub const ERR_ORIGIN_FORBIDDEN: &str = "ERR_ORIGIN_FORBIDDEN";

/// Canonical error code returned when a network-egress operation is refused by the
/// `offline_local_only` L2 security lock (`/security/offline_local_only`).
pub const ERR_OFFLINE_LOCKED: &str = "ERR_OFFLINE_LOCKED";

#[derive(Debug, Error)]
pub enum McpError {
    #[error("MCP server not found: {0}")]
    ServerNotFound(String),

    #[error("tool '{tool_name}' not found on MCP server '{server_id}'")]
    ToolNotFound {
        server_id: String,
        tool_name: String,
    },

    #[error("invalid arguments for tool '{tool_name}': {message}")]
    InvalidArguments {
        tool_name: String,
        message: String,
    },

    #[error("optimistic CAS revision conflict: expected {expected}, actual {actual}")]
    RevisionConflict { expected: u64, actual: u64 },

    #[error("[{code}] L2 forbidden path '{field_path}' rejected at MCP boundary: {message}")]
    L2ForbiddenHardIntercept {
        code: &'static str,
        field_path: String,
        message: String,
    },

    #[error("[ERR_ORIGIN_FORBIDDEN] caller origin {actual:?} denied for '{action}' (requires {required})")]
    OriginDenied {
        required: String,
        actual: CallerOrigin,
        action: String,
    },

    #[error("pending L1 approval not found or already resolved: {0}")]
    ApprovalNotFound(ApprovalId),

    #[error("config rollback unavailable: {0}")]
    RollbackUnavailable(String),

    #[error("subagent depth {current_depth} exceeds max_subagent_depth={max_depth} (nested subagents forbidden)")]
    SubAgentDepthExceeded { current_depth: u8, max_depth: u8 },

    #[error("context slice token budget {requested_tokens} exceeds clean-room limit {max_tokens}")]
    ContextSliceTooLarge {
        requested_tokens: u32,
        max_tokens: u32,
    },

    #[error("concurrent subagent write_paths conflict on: {conflicting_paths:?}")]
    WritePathConflict { conflicting_paths: Vec<String> },

    #[error("artifact security policy violation: {reason}")]
    ArtifactSecurityViolation { reason: String },

    #[error("marketplace package '{package_id}' blocked by supply-chain auditor: {findings:?}")]
    SupplyChainBlocked {
        package_id: String,
        findings: Vec<String>,
    },

    #[error("nexus-ui-auto action locked: {reason}")]
    E2eLocked { reason: String },

    #[error("OAuth 2.1 protocol error: {0}")]
    OAuthError(String),

    #[error("external MCP broker error: {0}")]
    BrokerError(String),

    #[error("ecosystem manifest parse error: {0}")]
    EcosystemParseError(String),

    #[error("[ERR_OFFLINE_LOCKED] offline_local_only lock is active; {action} requires network egress")]
    OfflineLocked { action: String },

    #[error("MCP backend error: {0}")]
    BackendError(String),

    #[error("JSON serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpErrorEnvelope {
    pub code: String,
    pub message: String,
}

impl McpError {
    pub fn l2_hard_intercept(field_path: impl Into<String>, message: impl Into<String>) -> Self {
        Self::L2ForbiddenHardIntercept {
            code: ERR_L2_FORBIDDEN_HARD_INTERCEPT,
            field_path: field_path.into(),
            message: message.into(),
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::ServerNotFound(_) => "ERR_MCP_SERVER_NOT_FOUND",
            Self::ToolNotFound { .. } => "ERR_MCP_TOOL_NOT_FOUND",
            Self::InvalidArguments { .. } => "ERR_INVALID_ARGUMENTS",
            Self::RevisionConflict { .. } => "ERR_REVISION_CONFLICT",
            Self::L2ForbiddenHardIntercept { code, .. } => code,
            Self::OriginDenied { .. } => ERR_ORIGIN_FORBIDDEN,
            Self::ApprovalNotFound(_) => "ERR_APPROVAL_NOT_FOUND",
            Self::RollbackUnavailable(_) => "ERR_ROLLBACK_UNAVAILABLE",
            Self::SubAgentDepthExceeded { .. } => "ERR_SUBAGENT_DEPTH_EXCEEDED",
            Self::ContextSliceTooLarge { .. } => "ERR_CONTEXT_SLICE_TOO_LARGE",
            Self::WritePathConflict { .. } => "ERR_WRITE_PATH_CONFLICT",
            Self::ArtifactSecurityViolation { .. } => "ERR_ARTIFACT_SECURITY_VIOLATION",
            Self::SupplyChainBlocked { .. } => "ERR_SUPPLY_CHAIN_BLOCKED",
            Self::E2eLocked { .. } => "ERR_E2E_LOCKED",
            Self::OAuthError(_) => "ERR_OAUTH",
            Self::BrokerError(_) => "ERR_BROKER",
            Self::EcosystemParseError(_) => "ERR_ECOSYSTEM_PARSE",
            Self::OfflineLocked { .. } => ERR_OFFLINE_LOCKED,
            Self::BackendError(_) => "ERR_BACKEND",
            Self::Serde(_) => "ERR_SERDE",
            Self::Io(_) => "ERR_IO",
        }
    }

    pub fn to_envelope(&self) -> McpErrorEnvelope {
        McpErrorEnvelope {
            code: self.code().to_string(),
            message: self.to_string(),
        }
    }
}

pub(crate) fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Constant-time byte slice equality check used for ephemeral E2E tokens and OAuth CSRF states.
pub fn constant_time_eq(lhs: &[u8], rhs: &[u8]) -> bool {
    if lhs.len() != rhs.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&a, &b) in lhs.iter().zip(rhs.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}
