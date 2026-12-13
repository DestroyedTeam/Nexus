//! Unified self-correcting machine-actionable tool response envelope (Core Toolchain v2).

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Standardized response envelope ensuring every tool failure provides actionable recovery hints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolEnvelope {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl ToolEnvelope {
    pub fn ok(data: Value) -> Self {
        Self {
            ok: true,
            code: None,
            retryable: None,
            error: None,
            hint: None,
            details: None,
            data: Some(data),
        }
    }

    pub fn err(
        code: impl Into<String>,
        retryable: bool,
        error: impl Into<String>,
        hint: impl Into<String>,
        details: Option<Value>,
    ) -> Self {
        Self {
            ok: false,
            code: Some(code.into()),
            retryable: Some(retryable),
            error: Some(error.into()),
            hint: Some(hint.into()),
            details,
            data: None,
        }
    }

    pub fn to_json_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| {
            json!({
                "ok": self.ok,
                "error": self.error.as_deref().unwrap_or("serialization error"),
            })
        })
    }

    pub fn to_json_string(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| {
            json!({
                "ok": self.ok,
                "error": self.error.as_deref().unwrap_or("serialization error"),
            })
            .to_string()
        })
    }
}
