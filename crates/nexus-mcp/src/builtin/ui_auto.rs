//! `nexus-ui-auto`: Read-only workbench state inspection, tri-channel goal verification,
//! and token-locked E2E automation hooks (`ui_act`, `ui_reset_fixture`).

use crate::error::{McpError, constant_time_eq};
use crate::router::{InProcessMcpServer, McpCallContext, McpToolDescriptor};
use async_trait::async_trait;
use nexus_types::CallerOrigin;
use parking_lot::RwLock;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

pub const E2E_VERIFICATION_BADGE: &str = "[E2E VERIFICATION INSTANCE]";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkbenchUiState {
    pub window_title_badge: String,
    pub active_route: String,
    pub rwi_ax_visible: bool,
    pub ui_stream_seq: u64,
    pub daemon_stream_seq: u64,
    pub ui_console_errors: u32,
    pub daemon_ledger_verified: bool,
    pub interactive_elements: Vec<String>,
}

impl WorkbenchUiState {
    pub fn ui_stream_seq_synced(&self) -> bool {
        self.ui_stream_seq == self.daemon_stream_seq
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TriAlignmentReport {
    pub aligned: bool,
    pub rwi_ax_visible: bool,
    pub ui_stream_seq_synced: bool,
    pub ui_console_errors: u32,
    pub daemon_ledger_verified: bool,
    pub failed_gates: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UiActionCommand {
    pub action: String,
    pub target_selector: String,
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UiActionReceipt {
    pub executed: bool,
    pub action: String,
    pub target_selector: String,
    pub new_ui_stream_seq: u64,
}

pub trait UiAutoMcpBackend: Send + Sync {
    fn read_state(&self) -> Result<WorkbenchUiState, McpError>;
    fn active_e2e_session_token(&self) -> Option<String>;
    fn perform_action(&self, cmd: UiActionCommand) -> Result<UiActionReceipt, McpError>;
    fn reset_fixture(&self, fixture_name: &str) -> Result<WorkbenchUiState, McpError>;
}

pub struct InMemoryUiAutoBackend {
    state: RwLock<WorkbenchUiState>,
    e2e_token: RwLock<Option<String>>,
}

impl Default for InMemoryUiAutoBackend {
    fn default() -> Self {
        Self::new_locked()
    }
}

impl InMemoryUiAutoBackend {
    /// Locked by default (no active `NEXUS_E2E_SESSION_TOKEN` and production window title).
    pub fn new_locked() -> Self {
        Self {
            state: RwLock::new(WorkbenchUiState {
                window_title_badge: "Nexus Workbench".to_string(),
                active_route: "/sessions".to_string(),
                rwi_ax_visible: true,
                ui_stream_seq: 10,
                daemon_stream_seq: 10,
                ui_console_errors: 0,
                daemon_ledger_verified: true,
                interactive_elements: vec![
                    "btn-new-session".to_string(),
                    "composer-input".to_string(),
                ],
            }),
            e2e_token: RwLock::new(None),
        }
    }

    pub fn new_e2e_instance(ephemeral_token: impl Into<String>) -> Self {
        let me = Self::new_locked();
        me.enable_e2e_mode(ephemeral_token);
        me
    }

    pub fn enable_e2e_mode(&self, ephemeral_token: impl Into<String>) {
        *self.e2e_token.write() = Some(ephemeral_token.into());
        self.state.write().window_title_badge = E2E_VERIFICATION_BADGE.to_string();
    }

    pub fn set_state(&self, new_state: WorkbenchUiState) {
        *self.state.write() = new_state;
    }
}

impl UiAutoMcpBackend for InMemoryUiAutoBackend {
    fn read_state(&self) -> Result<WorkbenchUiState, McpError> {
        Ok(self.state.read().clone())
    }

    fn active_e2e_session_token(&self) -> Option<String> {
        self.e2e_token.read().clone()
    }

    fn perform_action(&self, cmd: UiActionCommand) -> Result<UiActionReceipt, McpError> {
        let mut guard = self.state.write();
        guard.ui_stream_seq += 1;
        guard.daemon_stream_seq = guard.ui_stream_seq;
        Ok(UiActionReceipt {
            executed: true,
            action: cmd.action,
            target_selector: cmd.target_selector,
            new_ui_stream_seq: guard.ui_stream_seq,
        })
    }

    fn reset_fixture(&self, fixture_name: &str) -> Result<WorkbenchUiState, McpError> {
        let mut guard = self.state.write();
        guard.active_route = format!("/fixtures/{fixture_name}");
        guard.ui_stream_seq = 1;
        guard.daemon_stream_seq = 1;
        guard.ui_console_errors = 0;
        guard.daemon_ledger_verified = true;
        guard.rwi_ax_visible = true;
        Ok(guard.clone())
    }
}

pub struct NexusUiAutoServer {
    backend: Arc<dyn UiAutoMcpBackend>,
}

impl Default for NexusUiAutoServer {
    fn default() -> Self {
        Self::new(Arc::new(InMemoryUiAutoBackend::new_locked()))
    }
}

impl NexusUiAutoServer {
    pub fn new(backend: Arc<dyn UiAutoMcpBackend>) -> Self {
        Self { backend }
    }

    fn verify_e2e_unlock_gate(&self, ctx: &McpCallContext) -> Result<(), McpError> {
        if ctx.caller_origin != CallerOrigin::VerifiedE2eHarness {
            return Err(McpError::E2eLocked {
                reason: format!(
                    "caller_origin {:?} is not VerifiedE2eHarness",
                    ctx.caller_origin
                ),
            });
        }

        let Some(expected_token) = self.backend.active_e2e_session_token() else {
            return Err(McpError::E2eLocked {
                reason: "server has no active NEXUS_E2E_SESSION_TOKEN (locked by default)"
                    .to_string(),
            });
        };
        if expected_token.is_empty() {
            return Err(McpError::E2eLocked {
                reason: "empty server NEXUS_E2E_SESSION_TOKEN rejected".to_string(),
            });
        }

        let Some(provided_token) = &ctx.e2e_session_token else {
            return Err(McpError::E2eLocked {
                reason: "missing e2e_session_token in McpCallContext".to_string(),
            });
        };

        if !constant_time_eq(expected_token.as_bytes(), provided_token.as_bytes()) {
            return Err(McpError::E2eLocked {
                reason: "e2e_session_token mismatch".to_string(),
            });
        }

        let state = self.backend.read_state()?;
        if state.window_title_badge != E2E_VERIFICATION_BADGE {
            return Err(McpError::E2eLocked {
                reason: format!(
                    "window_title_badge '{}' must equal '{}'",
                    state.window_title_badge, E2E_VERIFICATION_BADGE
                ),
            });
        }

        Ok(())
    }
}

#[async_trait]
impl InProcessMcpServer for NexusUiAutoServer {
    fn server_id(&self) -> &str {
        "nexus-ui-auto"
    }

    fn domain_summary(&self) -> &str {
        "Read-only workbench state, tri-channel goal alignment verification, and token-locked E2E UI action hooks."
    }

    fn tools(&self) -> Vec<McpToolDescriptor> {
        vec![
            McpToolDescriptor::new(
                "nexus-ui-auto",
                "ui_read_state",
                "Read current Nexus workbench route, AX visibility, stream sequence, and console health.",
                json!({ "type": "object", "properties": {} }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-ui-auto",
                "ui_verify_goal_tri_alignment",
                "Verify tri-channel alignment (rwi_ax_visible && ui_stream_seq_synced && ui_console_errors == 0 && daemon_ledger_verified).",
                json!({ "type": "object", "properties": {} }),
                true,
            ),
            McpToolDescriptor::new(
                "nexus-ui-auto",
                "ui_act",
                "Execute a synthetic UI action (locked unless VerifiedE2eHarness + valid NEXUS_E2E_SESSION_TOKEN + E2E badge).",
                json!({
                    "type": "object",
                    "required": ["action", "target_selector"],
                    "properties": {
                        "action": { "type": "string" },
                        "target_selector": { "type": "string" },
                        "text": { "type": "string" }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-ui-auto",
                "ui_reset_fixture",
                "Reset workbench to a deterministic E2E test fixture (token-locked to VerifiedE2eHarness).",
                json!({
                    "type": "object",
                    "required": ["fixture_name"],
                    "properties": { "fixture_name": { "type": "string" } }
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
            "ui_read_state" => Ok(serde_json::to_value(self.backend.read_state()?)?),
            "ui_verify_goal_tri_alignment" => {
                let state = self.backend.read_state()?;
                let ui_stream_seq_synced = state.ui_stream_seq_synced();
                let mut failed_gates = Vec::new();
                if !state.rwi_ax_visible {
                    failed_gates.push("rwi_ax_visible == false".to_string());
                }
                if !ui_stream_seq_synced {
                    failed_gates.push(format!(
                        "ui_stream_seq ({}) != daemon_stream_seq ({})",
                        state.ui_stream_seq, state.daemon_stream_seq
                    ));
                }
                if state.ui_console_errors != 0 {
                    failed_gates.push(format!("ui_console_errors == {}", state.ui_console_errors));
                }
                if !state.daemon_ledger_verified {
                    failed_gates.push("daemon_ledger_verified == false".to_string());
                }
                let report = TriAlignmentReport {
                    aligned: failed_gates.is_empty(),
                    rwi_ax_visible: state.rwi_ax_visible,
                    ui_stream_seq_synced,
                    ui_console_errors: state.ui_console_errors,
                    daemon_ledger_verified: state.daemon_ledger_verified,
                    failed_gates,
                };
                Ok(serde_json::to_value(report)?)
            }
            "ui_act" => {
                self.verify_e2e_unlock_gate(ctx)?;
                let cmd: UiActionCommand =
                    serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                        tool_name: tool_name.to_string(),
                        message: e.to_string(),
                    })?;
                Ok(serde_json::to_value(self.backend.perform_action(cmd)?)?)
            }
            "ui_reset_fixture" => {
                self.verify_e2e_unlock_gate(ctx)?;
                #[derive(Deserialize)]
                struct Args {
                    fixture_name: String,
                }
                let p: Args = serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                    tool_name: tool_name.to_string(),
                    message: e.to_string(),
                })?;
                Ok(serde_json::to_value(
                    self.backend.reset_fixture(&p.fixture_name)?,
                )?)
            }
            _ => Err(McpError::ToolNotFound {
                server_id: self.server_id().to_string(),
                tool_name: tool_name.to_string(),
            }),
        }
    }
}
