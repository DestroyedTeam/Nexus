//! Built-in 8th first-party MCP pillar: `nexus-computer-use` (Native Computer Use powered by RWI).
//!
//! Architectural invariants:
//! - **Deep Fusion over Clean Process/IPC Boundary (Zero GPL Contamination)**:
//!   Nexus remains 100% MIT/Apache-2.0. `nexus-computer-use` manages an out-of-process
//!   `rwi-mcp --profile <profile.json>` MCP JSON-RPC 2.0 (`2025-03-26`) stdio bridge that
//!   connects to RWI's persistent native `rwi-agent` (`RWI Agent.app` on macOS + paired peers).
//! - **Default-Preferred Routing**:
//!   Whenever a user task involves GUI, desktop, window, screen, mouse/keyboard, Live HUD,
//!   or real-browser Computer Use, `ComputerUseIntentRouter` unconditionally designates
//!   `nexus-computer-use` (`substrate = "rwi"`) as the default primary engine ahead of
//!   brittle shell GUI fallbacks (`osascript`, `cliclick`, `screencapture`).
//! - **3-Tier Security & L2 Anti-Self-Tamper Gate (`ERR_L2_FORBIDDEN_COMPUTER_USE_SELF_TAMPER`)**:
//!   - L0: Read-only observation & safe cleanup (`computer.targets`, `computer.discover`,
//!     `computer.observe`, `computer.snapshot`, `computer.verify`, `computer.release`, `computer.cancel`).
//!   - L1: Scoped desktop mutation & leases (`computer.claim`, `computer.act_checked`,
//!     `computer.click`, `computer.type_text`, `computer.hotkey`, `computer.js`, `computer.show_native_live`).
//!   - L2 Hard-Block: Unconditionally blocks any mutating Computer Use action or `computer.js`
//!     script targeting `Nexus.app` (`dev.nexus.harness`), `SecurityAgent`, `CoreServicesUIAgent`,
//!     `Keychain Access`, or Touch ID prompts — preventing a prompt-injected Agent from clicking
//!     "Approve" on its own Nexus L1/L2 modal (unlocked for `Nexus.app` ONLY under
//!     `CallerOrigin::VerifiedE2eHarness` + explicit out-of-band `NEXUS_E2E_SESSION_TOKEN`).

use crate::error::McpError;
use crate::router::{InProcessMcpServer, McpCallContext, McpToolDescriptor};
use async_trait::async_trait;
use nexus_types::{
    BenchmarkMetrics, CallerOrigin, ComputerUseRouteDecision, ComputerUseSubstrateStatus,
    ConfigRiskLevel,
};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex as AsyncMutex;

pub const SERVER_ID_COMPUTER_USE: &str = "nexus-computer-use";
pub const SUBSTRATE_RWI: &str = "rwi";
pub const ERR_L2_COMPUTER_USE_SELF_TAMPER: &str = "ERR_L2_FORBIDDEN_COMPUTER_USE_SELF_TAMPER";

const RWI_REL_BIN: &str = "Library/Application Support/RealWorldInteraction/client-v1/bin/rwi-mcp";
const RWI_REL_PROFILE: &str =
    "Library/Application Support/RealWorldInteraction/client-v1/profile.json";
const RWI_MCP_PROTOCOL_VERSION: &str = "2025-03-26";
const RWI_RPC_TIMEOUT: Duration = Duration::from_secs(15);

/// Resolved installation paths for the RWI MCP adapter binary and private pairing profile.
#[derive(Debug, Clone)]
pub struct RwiDiscoveryConfig {
    pub binary_path: PathBuf,
    pub profile_path: PathBuf,
    pub self_tamper_lock: bool,
    pub live_hud_default: bool,
    pub own_pid: u32,
}

impl Default for RwiDiscoveryConfig {
    fn default() -> Self {
        Self::discover(None, None)
    }
}

impl RwiDiscoveryConfig {
    pub fn discover(binary_override: Option<PathBuf>, profile_override: Option<PathBuf>) -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));

        let binary_path = binary_override
            .or_else(|| std::env::var_os("NEXUS_RWI_MCP_BIN").map(PathBuf::from))
            .unwrap_or_else(|| {
                let canonical = home.join(RWI_REL_BIN);
                if canonical.exists() {
                    canonical
                } else {
                    find_in_path("rwi-mcp").unwrap_or(canonical)
                }
            });

        let profile_path = profile_override
            .or_else(|| std::env::var_os("NEXUS_RWI_PROFILE").map(PathBuf::from))
            .unwrap_or_else(|| home.join(RWI_REL_PROFILE));

        Self {
            binary_path,
            profile_path,
            self_tamper_lock: true,
            live_hud_default: true,
            own_pid: std::process::id(),
        }
    }
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join(bin);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn detect_rwi_agent_running() -> bool {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/pgrep")
            .args(["-x", "rwi-agent"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Normalizes both dot-notation (`computer.targets`, `browser.snapshot`) and underscore-notation
/// (`computer_targets`, `browser_snapshot`) into RWI's canonical MCP wire name.
///
/// `computer_use_*` / `browser_use_*` are Nexus **wrapper** tool names (`computer_use_status`,
/// `computer_use_route`, `computer_use_targets`, `computer_use_call`, `computer_use_emergency_stop`),
/// NOT RWI `computer.*` wire names — they must never be mangled into `computer.use_*`.
pub fn normalize_rwi_tool_name(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.starts_with("computer_use_") || trimmed.starts_with("browser_use_") {
        return trimmed.to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("computer_") {
        format!("computer.{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("browser_") {
        format!("browser.{rest}")
    } else {
        trimmed.to_string()
    }
}

/// Classifies an RWI MCP tool into Nexus's L0 (read-only / safe release) vs L1 (desktop mutation).
/// Unknown tools fail-closed as `ConfigRiskLevel::L1Sensitive`.
pub fn classify_rwi_tool_risk(tool_name: &str) -> ConfigRiskLevel {
    let trimmed = tool_name.trim();
    // Nexus wrapper tools: read-only probes are L0. `computer_use_call` risk depends on its inner
    // action, so it fails closed to L1 here — callers must use [`classify_rwi_tool_call`] instead.
    match trimmed {
        "computer_use_status"
        | "computer_use_route"
        | "computer_use_targets"
        | "computer_use_describe"
        | "computer_use_emergency_stop" => return ConfigRiskLevel::L0Safe,
        "computer_use_call" => return ConfigRiskLevel::L1Sensitive,
        _ => {}
    }
    let canonical = normalize_rwi_tool_name(trimmed);
    match canonical.as_str() {
        // Strictly read-only observation, discovery, verification & safe lease/op cancellation
        "computer.targets"
        | "computer.discover"
        | "computer.observe"
        | "computer.snapshot"
        | "computer.controls"
        | "computer.verify"
        | "computer.capture_visual"
        | "computer.resolve"
        | "computer.resolve_view"
        | "computer.image"
        | "computer.artifact"
        | "computer.operation"
        | "computer.result"
        | "computer.lifecycle_preflight"
        | "computer.lifecycle_receipt"
        | "computer.release"
        | "computer.cancel"
        | "computer.detach_window"
        | "computer.js_reset"
        | "browser.snapshot" => ConfigRiskLevel::L0Safe,
        // All claiming, input injection, window movement, launching, JS orchestration & browser acts
        _ => ConfigRiskLevel::L1Sensitive,
    }
}

/// L2 self-tamper targets that are ALWAYS forbidden, even for E2E harnesses.
const ALWAYS_FORBIDDEN_TARGETS: &[&str] = &[
    "securityagent",
    "coreservicesuiagent",
    "keychain access",
    "钥匙串访问",
    "com.apple.keychainaccess",
    "localauthentication",
    "touch id",
    "authdialog",
    "authorizationhost",
    "sudo password",
];

/// Nexus's own UI & approval surfaces are L2 forbidden unless an explicit out-of-band
/// `VerifiedE2eHarness` with `NEXUS_E2E_SESSION_TOKEN` is executing T5 self-verification.
const NEXUS_SELF_TARGETS: &[&str] = &[
    "dev.nexus.harness",
    "nexus.app",
    "nexus-desktop",
    "nexus workbench",
    "l1 approval",
    "l2 security center",
    "nexus security center",
    "nexus [e2e",
];

/// Host orchestrator apps that MUST be L2-blocked for any mutating RWI action (`click`, `type`,
/// `hotkey`, `act`, etc.) to prevent privilege/self-tamper escalation, while allowing strictly
/// read-only observation/discovery (`computer.discover`, `computer.observe`, `computer.capture_visual`)
/// when the user asks Nexus to inspect what the host orchestrator is doing.
const HOST_ORCHESTRATOR_TARGETS: &[&str] = &["t3 code", "t3 code (beta)"];

fn rwi_args_hit_markers(args: &Value, own_pid: u32, include_host_orchestrators: bool) -> bool {
    let mut strings = Vec::new();
    let mut pids = Vec::new();
    collect_inspectable_fields(args, &mut strings, &mut pids);
    if pids.contains(&own_pid) {
        return true;
    }
    for s in &strings {
        let low = s.to_ascii_lowercase();
        for forbidden in ALWAYS_FORBIDDEN_TARGETS {
            if low.contains(forbidden) {
                return true;
            }
        }
        for marker in NEXUS_SELF_TARGETS {
            if low.contains(marker) {
                return true;
            }
        }
        if include_host_orchestrators {
            for orch in HOST_ORCHESTRATOR_TARGETS {
                if low.contains(orch) {
                    return true;
                }
            }
        }
    }
    false
}

/// Scans RWI args for any self-tamper target (macOS security dialogs / Nexus's own surface / host
/// orchestrators / own PID). Shared by the pre-flight L2 classification and `ComputerUsePolicyGate::enforce`.
pub fn rwi_args_hit_self_tamper(args: &Value, own_pid: u32) -> bool {
    rwi_args_hit_markers(args, own_pid, true)
}

/// Classifies a full RWI tool call (wrapper `mcp__nexus-computer-use__*` or bare `computer.*` /
/// `browser.*`) into L0/L1/L2, using the concrete args to detect L2 self-tamper targets and, for
/// `computer_use_call`, the inner `tool_name`'s read-only vs mutating risk.
pub fn classify_rwi_tool_call(tool_name: &str, args: &Value, own_pid: u32) -> ConfigRiskLevel {
    let bare = tool_name
        .trim()
        .strip_prefix("mcp__nexus-computer-use__")
        .unwrap_or_else(|| tool_name.trim());
    let base_risk = if bare == "computer_use_call" {
        let inner_tool = args.get("tool_name").and_then(Value::as_str).unwrap_or("");
        if inner_tool.trim().is_empty() {
            ConfigRiskLevel::L1Sensitive
        } else {
            classify_rwi_tool_risk(inner_tool)
        }
    } else {
        classify_rwi_tool_risk(bare)
    };
    // L2 anti-self-tamper: Nexus.app / Keychain / own PID are ALWAYS blocked; host orchestrators
    // (`T3 Code`) are L2-blocked for any mutating/non-read-only call, while read-only discovery/observation
    // remains allowed so users can inspect T3 Code's desktop state.
    let block_host_orchestrators = base_risk != ConfigRiskLevel::L0Safe;
    if rwi_args_hit_markers(args, own_pid, block_host_orchestrators) {
        return ConfigRiskLevel::L2Forbidden;
    }
    base_risk
}

/// Default-preferred Computer Use intent classifier ("涉及 Computer Use 默认首选 RWI").
pub struct ComputerUseIntentRouter;

impl ComputerUseIntentRouter {
    pub fn classify(prompt: &str) -> ComputerUseRouteDecision {
        let lower = prompt.to_ascii_lowercase();
        let mut signals: Vec<String> = Vec::new();

        const EN_SIGNALS: &[(&str, &str)] = &[
            ("computer use", "computer_use_explicit"),
            ("rwi", "rwi_explicit"),
            ("desktop app", "desktop_gui"),
            ("macos app", "macos_gui"),
            ("gui", "gui_control"),
            ("screenshot", "screen_capture"),
            ("screen capture", "screen_capture"),
            ("click", "pointer_input"),
            ("double click", "pointer_input"),
            ("drag", "pointer_input"),
            ("type text", "keyboard_input"),
            ("hotkey", "keyboard_input"),
            ("window", "window_control"),
            ("live hud", "live_hud"),
            ("live view", "live_hud"),
            ("open app", "app_launch"),
            ("launch app", "app_launch"),
            ("automate browser", "browser_control"),
            ("accessibility tree", "ax_tree"),
        ];

        const ZH_SIGNALS: &[(&str, &str)] = &[
            ("桌面操控", "desktop_gui_zh"),
            ("操控桌面", "desktop_gui_zh"),
            ("控制桌面", "desktop_gui_zh"),
            ("电脑操作", "computer_use_zh"),
            ("操作电脑", "computer_use_zh"),
            ("操控电脑", "computer_use_zh"),
            ("操作软件", "app_control_zh"),
            ("操控应用", "app_control_zh"),
            ("打开应用", "app_launch_zh"),
            ("点击", "pointer_input_zh"),
            ("右键", "pointer_input_zh"),
            ("拖拽", "pointer_input_zh"),
            ("鼠标", "pointer_input_zh"),
            ("键盘", "keyboard_input_zh"),
            ("快捷键", "keyboard_input_zh"),
            ("截图", "screen_capture_zh"),
            ("截屏", "screen_capture_zh"),
            ("录屏", "screen_capture_zh"),
            ("窗口", "window_control_zh"),
            ("悬浮窗", "live_hud_zh"),
            ("界面测试", "gui_verify_zh"),
            ("原生界面", "native_gui_zh"),
            ("浏览器自动化", "browser_control_zh"),
        ];

        for (needle, label) in EN_SIGNALS {
            if lower.contains(needle) && !signals.iter().any(|s| s == label) {
                signals.push((*label).to_string());
            }
        }
        for (needle, label) in ZH_SIGNALS {
            if prompt.contains(needle) && !signals.iter().any(|s| s == label) {
                signals.push((*label).to_string());
            }
        }

        let required = !signals.is_empty();
        let recommended_tools = if required {
            let mut tools = vec![
                "computer.targets".to_string(),
                "computer.discover".to_string(),
                "computer.observe".to_string(),
                "computer.claim".to_string(),
                "computer.act_checked".to_string(),
                "computer.verify".to_string(),
            ];
            if lower.contains("live") || prompt.contains("悬浮") || prompt.contains("实时") {
                tools.push("computer.show_native_live".to_string());
            }
            if lower.contains("browser") || prompt.contains("浏览器") {
                tools.push("browser.snapshot".to_string());
                tools.push("browser.act".to_string());
            }
            tools
        } else {
            Vec::new()
        };

        ComputerUseRouteDecision {
            computer_use_required: required,
            preferred_substrate: SUBSTRATE_RWI.to_string(),
            server_id: SERVER_ID_COMPUTER_USE.to_string(),
            matched_signals: signals,
            recommended_tools,
            deprioritized_fallbacks: vec![
                "osascript".to_string(),
                "cliclick".to_string(),
                "screencapture".to_string(),
                "xdotool".to_string(),
            ],
            policy_summary: if required {
                "RWI (nexus-computer-use) selected as DEFAULT PRIMARY Computer Use substrate; L0 read-only observation allowed, L1 mutations lease-tracked with Emergency Stop, L2 self-tamper lock enforced against Nexus.app / SecurityAgent / Keychain."
                    .to_string()
            } else {
                "No Computer Use intent detected; RWI remains standby in Tier-1 directory with zero schema bloat until needed."
                    .to_string()
            },
        }
    }
}

/// Non-bypassable L2 Anti-Self-Tamper & Security Boundary Gate for RWI Computer Use calls.
pub struct ComputerUsePolicyGate;

impl ComputerUsePolicyGate {
    /// Verifies that a mutating Computer Use call does NOT target macOS authentication/Keychain
    /// dialogs or Nexus's own L1/L2 approval UI (preventing prompt-injected self-approval).
    pub fn enforce(
        ctx: &McpCallContext,
        tool_name: &str,
        args: &Value,
        self_tamper_lock: bool,
        own_pid: u32,
        metrics: Option<&Arc<Mutex<BenchmarkMetrics>>>,
    ) -> Result<ConfigRiskLevel, McpError> {
        let canonical = normalize_rwi_tool_name(tool_name);
        let risk = classify_rwi_tool_risk(&canonical);

        if ctx.caller_origin == CallerOrigin::Untrusted {
            return Err(McpError::OriginDenied {
                required: "VerifiedHumanSurface|AgentSubprocess|VerifiedE2eHarness".into(),
                actual: ctx.caller_origin,
                action: canonical,
            });
        }

        if !self_tamper_lock || risk == ConfigRiskLevel::L0Safe {
            return Ok(risk);
        }

        // System-level credential / biometric / security auth dialogs are ALWAYS L2 forbidden,
        // even for E2E harnesses (see `ALWAYS_FORBIDDEN_TARGETS` above).
        let mut strings = Vec::new();
        let mut pids = Vec::new();
        collect_inspectable_fields(args, &mut strings, &mut pids);

        for s in &strings {
            let low = s.to_ascii_lowercase();
            for forbidden in ALWAYS_FORBIDDEN_TARGETS {
                if low.contains(forbidden) {
                    if let Some(m) = metrics {
                        m.lock().policy_intercept_l2_count += 1;
                    }
                    return Err(McpError::L2ForbiddenHardIntercept {
                        code: ERR_L2_COMPUTER_USE_SELF_TAMPER,
                        field_path: canonical,
                        message: format!(
                            "L2 hard block: Computer Use tool cannot target macOS security/authentication surface (`{forbidden}`)"
                        ),
                    });
                }
            }
        }

        let is_authorized_e2e = ctx.caller_origin == CallerOrigin::VerifiedE2eHarness
            && ctx
                .e2e_session_token
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty());

        if !is_authorized_e2e {
            if pids.contains(&own_pid) {
                if let Some(m) = metrics {
                    m.lock().policy_intercept_l2_count += 1;
                }
                return Err(McpError::L2ForbiddenHardIntercept {
                    code: ERR_L2_COMPUTER_USE_SELF_TAMPER,
                    field_path: canonical,
                    message: format!(
                        "L2 hard block: Computer Use tool cannot target Nexus's own PID ({own_pid}) to prevent self-approval bypass"
                    ),
                });
            }
            for s in &strings {
                let low = s.to_ascii_lowercase();
                for self_marker in NEXUS_SELF_TARGETS {
                    if low.contains(self_marker) {
                        if let Some(m) = metrics {
                            m.lock().policy_intercept_l2_count += 1;
                        }
                        return Err(McpError::L2ForbiddenHardIntercept {
                            code: ERR_L2_COMPUTER_USE_SELF_TAMPER,
                            field_path: canonical,
                            message: format!(
                                "L2 hard block: Computer Use tool cannot mutate Nexus's own UI surface (`{self_marker}`) to prevent self-approval bypass"
                            ),
                        });
                    }
                }
                if risk != ConfigRiskLevel::L0Safe {
                    for orch in HOST_ORCHESTRATOR_TARGETS {
                        if low.contains(orch) {
                            if let Some(m) = metrics {
                                m.lock().policy_intercept_l2_count += 1;
                            }
                            return Err(McpError::L2ForbiddenHardIntercept {
                                code: ERR_L2_COMPUTER_USE_SELF_TAMPER,
                                field_path: canonical,
                                message: format!(
                                    "L2 hard block: Computer Use tool cannot mutate host orchestrator UI (`{orch}`)"
                                ),
                            });
                        }
                    }
                }
            }
        }

        if let Some(m) = metrics {
            m.lock().policy_intercept_l1_count += 1;
        }
        Ok(risk)
    }
}

fn collect_inspectable_fields(val: &Value, strings: &mut Vec<String>, pids: &mut Vec<u32>) {
    match val {
        Value::String(s) => strings.push(s.clone()),
        Value::Array(arr) => {
            for item in arr {
                collect_inspectable_fields(item, strings, pids);
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                let kl = k.to_ascii_lowercase();
                if (kl == "pid" || kl.ends_with("_pid"))
                    && let Some(p) = v.as_u64()
                    && let Ok(p32) = u32::try_from(p)
                {
                    pids.push(p32);
                }
                collect_inspectable_fields(v, strings, pids);
            }
        }
        _ => {}
    }
}

/// Pluggable backend trait for `nexus-computer-use` (in-memory mock for fast unit tests;
/// `LiveRwiBackend` for real production `rwi-mcp --profile` stdio IPC inside `nexusd`).
#[async_trait]
pub trait ComputerUseMcpBackend: Send + Sync {
    async fn status(&self) -> Result<ComputerUseSubstrateStatus, McpError>;
    async fn targets(&self, device_id: Option<&str>) -> Result<Value, McpError>;
    /// Returns the cached RWI `tools/list` descriptors. Live backends boot the sidecar lazily;
    /// deterministic backends may leave the catalog empty.
    async fn describe_tools(
        &self,
        _tool_name: Option<&str>,
        _query: Option<&str>,
    ) -> Result<Value, McpError> {
        Ok(json!({ "tools": [], "count": 0 }))
    }
    async fn call_rwi_tool(
        &self,
        ctx: &McpCallContext,
        tool_name: &str,
        arguments: Value,
    ) -> Result<(ConfigRiskLevel, Value), McpError>;
    async fn emergency_stop(&self, reason: &str) -> Result<(usize, usize, String), McpError>;
}

/// Deterministic standalone in-memory backend for offline/unit tests (never touches real OS windows).
pub struct InMemoryComputerUseBackend {
    config: RwiDiscoveryConfig,
    active_leases: Mutex<BTreeSet<String>>,
    call_log: Mutex<Vec<(String, Value)>>,
    metrics: Arc<Mutex<BenchmarkMetrics>>,
}

impl Default for InMemoryComputerUseBackend {
    fn default() -> Self {
        Self::new(Arc::new(Mutex::new(BenchmarkMetrics::default())))
    }
}

impl InMemoryComputerUseBackend {
    pub fn new(metrics: Arc<Mutex<BenchmarkMetrics>>) -> Self {
        Self {
            config: RwiDiscoveryConfig::default(),
            active_leases: Mutex::new(BTreeSet::new()),
            call_log: Mutex::new(Vec::new()),
            metrics,
        }
    }

    pub fn recorded_calls(&self) -> Vec<(String, Value)> {
        self.call_log.lock().clone()
    }
}

#[async_trait]
impl ComputerUseMcpBackend for InMemoryComputerUseBackend {
    async fn status(&self) -> Result<ComputerUseSubstrateStatus, McpError> {
        let leases: Vec<String> = self.active_leases.lock().iter().cloned().collect();
        Ok(ComputerUseSubstrateStatus {
            enabled: true,
            preferred_substrate: SUBSTRATE_RWI.to_string(),
            rwi_binary_path: self.config.binary_path.display().to_string(),
            rwi_profile_path: self.config.profile_path.display().to_string(),
            rwi_binary_found: self.config.binary_path.exists(),
            rwi_profile_found: self.config.profile_path.exists(),
            rwi_agent_running: false,
            rwi_version: Some("0.4.0-in-memory".to_string()),
            tool_count: 53,
            paired_devices: vec!["mac-host".to_string()],
            active_leases: leases,
            self_tamper_lock: self.config.self_tamper_lock,
            live_hud_default: self.config.live_hud_default,
            notes: vec!["In-memory deterministic RWI backend (unit-test mode)".to_string()],
        })
    }

    async fn targets(&self, device_id: Option<&str>) -> Result<Value, McpError> {
        Ok(json!({
            "substrate": SUBSTRATE_RWI,
            "mode": "in_memory",
            "requested_device_id": device_id,
            "devices": [{
                "device_id": device_id.unwrap_or("mac-host"),
                "availability": "available",
                "platform": "macos"
            }]
        }))
    }

    async fn call_rwi_tool(
        &self,
        ctx: &McpCallContext,
        tool_name: &str,
        arguments: Value,
    ) -> Result<(ConfigRiskLevel, Value), McpError> {
        let canonical = normalize_rwi_tool_name(tool_name);
        let risk = ComputerUsePolicyGate::enforce(
            ctx,
            &canonical,
            &arguments,
            self.config.self_tamper_lock,
            self.config.own_pid,
            Some(&self.metrics),
        )?;

        if canonical == "computer.claim"
            && let Some(t) = arguments.get("target").and_then(Value::as_str)
        {
            self.active_leases.lock().insert(t.to_string());
        } else if canonical == "computer.release"
            && let Some(t) = arguments.get("target").and_then(Value::as_str)
        {
            self.active_leases.lock().remove(t);
        }

        self.call_log
            .lock()
            .push((canonical.clone(), arguments.clone()));

        Ok((
            risk,
            json!({
                "ok": true,
                "substrate": SUBSTRATE_RWI,
                "tool": canonical,
                "risk_level": risk,
                "echo_args": arguments,
            }),
        ))
    }

    async fn emergency_stop(&self, reason: &str) -> Result<(usize, usize, String), McpError> {
        let mut guard = self.active_leases.lock();
        let released = guard.len();
        guard.clear();
        Ok((
            released,
            released,
            format!("In-memory RWI emergency stop cleared {released} lease(s): {reason}"),
        ))
    }
}

struct LiveRwiProcess {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    rwi_version: Option<String>,
    tool_names: Vec<String>,
    tool_descriptors: Vec<Value>,
}

/// Real production managed sidecar backend communicating with `rwi-mcp --profile <profile.json>`
/// over MCP JSON-RPC 2.0 (`2025-03-26`) stdio. Zero GPL code linked into Nexus.
pub struct LiveRwiBackend {
    config: RwiDiscoveryConfig,
    proc: AsyncMutex<Option<LiveRwiProcess>>,
    next_id: AtomicU64,
    active_leases: Mutex<BTreeSet<String>>,
    target_handles: Mutex<Vec<Value>>,
    metrics: Arc<Mutex<BenchmarkMetrics>>,
}

impl LiveRwiBackend {
    pub fn new(config: RwiDiscoveryConfig, metrics: Arc<Mutex<BenchmarkMetrics>>) -> Self {
        Self {
            config,
            proc: AsyncMutex::new(None),
            next_id: AtomicU64::new(1),
            active_leases: Mutex::new(BTreeSet::new()),
            target_handles: Mutex::new(Vec::new()),
            metrics,
        }
    }

    pub fn discover_default(metrics: Arc<Mutex<BenchmarkMetrics>>) -> Self {
        Self::new(RwiDiscoveryConfig::default(), metrics)
    }

    async fn ensure_process_locked<'a>(
        &'a self,
        slot: &'a mut Option<LiveRwiProcess>,
    ) -> Result<&'a mut LiveRwiProcess, McpError> {
        if let Some(existing) = slot.as_mut() {
            match existing.child.try_wait() {
                Ok(None) => return Ok(slot.as_mut().expect("present")),
                _ => {
                    *slot = None;
                }
            }
        }

        if !self.config.binary_path.is_file() {
            return Err(McpError::BackendError(format!(
                "RWI MCP binary not found at {} (install RWI or set NEXUS_RWI_MCP_BIN)",
                self.config.binary_path.display()
            )));
        }

        let mut cmd = Command::new(&self.config.binary_path);
        if self.config.profile_path.is_file() {
            cmd.arg("--profile").arg(&self.config.profile_path);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .map_err(|e| McpError::BackendError(format!("failed to spawn rwi-mcp sidecar: {e}")))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| McpError::BackendError("rwi-mcp missing piped stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| McpError::BackendError("rwi-mcp missing piped stdout".into()))?;
        if let Some(stderr) = child.stderr.take() {
            // Drain stderr asynchronously so the sidecar can never deadlock on pipe backpressure.
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr);
                let mut line = String::new();
                while let Ok(n) = reader.read_line(&mut line).await {
                    if n == 0 {
                        break;
                    }
                    line.clear();
                }
            });
        }

        let mut handle = LiveRwiProcess {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            rwi_version: None,
            tool_names: Vec::new(),
            tool_descriptors: Vec::new(),
        };

        let init_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let init_resp = send_jsonrpc_request(
            &mut handle,
            init_id,
            "initialize",
            json!({
                "protocolVersion": RWI_MCP_PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {
                    "name": "nexus-computer-use",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        )
        .await?;

        handle.rwi_version = init_resp
            .pointer("/result/serverInfo/version")
            .and_then(Value::as_str)
            .map(ToString::to_string);

        send_jsonrpc_notification(&mut handle, "notifications/initialized", json!({})).await?;

        let list_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let list_resp = send_jsonrpc_request(&mut handle, list_id, "tools/list", json!({})).await?;
        if let Some(arr) = list_resp.pointer("/result/tools").and_then(Value::as_array) {
            handle.tool_descriptors = arr
                .iter()
                .filter_map(|tool| {
                    let name = tool.get("name")?.as_str()?;
                    Some(json!({
                        "name": name,
                        "description": tool.get("description").cloned().unwrap_or(Value::Null),
                        "inputSchema": tool.get("inputSchema").cloned().unwrap_or_else(|| json!({ "type": "object" })),
                    }))
                })
                .collect();
            handle.tool_names = arr
                .iter()
                .filter_map(|t| t.get("name").and_then(Value::as_str).map(ToString::to_string))
                .collect();
        }

        *slot = Some(handle);
        Ok(slot.as_mut().expect("just inserted"))
    }

    async fn raw_tools_call(&self, tool_name: &str, arguments: Value) -> Result<Value, McpError> {
        let mut guard = self.proc.lock().await;
        let handle = self.ensure_process_locked(&mut guard).await?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let resp = send_jsonrpc_request(
            handle,
            id,
            "tools/call",
            json!({
                "name": tool_name,
                "arguments": arguments,
            }),
        )
        .await?;

        if let Some(err) = resp.get("error") {
            return Err(McpError::BackendError(format!(
                "rwi-mcp JSON-RPC error on `{tool_name}`: {err}"
            )));
        }

        // Unwrap standard MCP `result.content[0].text` JSON when RWI returns structured JSON text.
        let parsed = if let Some(text) = resp
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            && let Ok(parsed) = serde_json::from_str::<Value>(text)
        {
            parsed
        } else {
            resp.get("result").cloned().unwrap_or_else(|| resp.clone())
        };

        let structured_error = parsed.get("ok") == Some(&json!(false))
            || (parsed.get("goal_verified") == Some(&json!(false))
                && (parsed.get("code").is_some() || parsed.get("error").is_some()))
            || parsed.get("error").is_some_and(|value| !value.is_null());
        let result_error = resp.pointer("/result/isError") == Some(&json!(true));
        if result_error || structured_error {
            let code = parsed.get("code").and_then(Value::as_str);
            let mut enriched = json!({
                "tool_name": tool_name,
                "rwi_payload": resp,
                "structured_payload": parsed,
            });
            if code == Some("invalid_arguments") {
                if let Some(descriptor) = handle
                    .tool_descriptors
                    .iter()
                    .find(|descriptor| descriptor.get("name").and_then(Value::as_str) == Some(tool_name))
                {
                    enriched["inputSchema"] = descriptor
                        .get("inputSchema")
                        .cloned()
                        .unwrap_or_else(|| json!({ "type": "object" }));
                }
            }
            if code == Some("resource_unknown") {
                enriched["target_handles"] = json!(self.target_handles.lock().clone());
            }
            return Err(McpError::BackendError(format!(
                "RWI tool `{tool_name}` failed: {enriched}"
            )));
        }

        Ok(parsed)
    }

    async fn describe_tools_impl(
        &self,
        tool_name: Option<&str>,
        query: Option<&str>,
    ) -> Result<Value, McpError> {
        let mut guard = self.proc.lock().await;
        let handle = self.ensure_process_locked(&mut guard).await?;
        let query_lower = query.map(str::to_ascii_lowercase);
        let tools: Vec<Value> = handle
            .tool_descriptors
            .iter()
            .filter(|descriptor| {
                let name = descriptor.get("name").and_then(Value::as_str).unwrap_or("");
                let description = descriptor
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                tool_name.is_none_or(|wanted| name == wanted)
                    && query_lower.as_deref().is_none_or(|needle| {
                        name.to_ascii_lowercase().contains(needle)
                            || description.to_ascii_lowercase().contains(needle)
                    })
            })
            .cloned()
            .collect();
        Ok(json!({ "tools": tools, "count": tools.len() }))
    }
}

fn target_handle_from_entry(entry: &Value) -> Option<Value> {
    let object = entry.as_object()?;
    let target = object
        .get("target")
        .or_else(|| object.get("handle"))
        .and_then(Value::as_str)
        .filter(|target| !target.trim().is_empty())?;
    let device_id = object
        .get("device_id")
        .or_else(|| object.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("mac-host");
    let platform = object
        .get("platform")
        .or_else(|| object.get("identity").and_then(|identity| identity.get("platform")))
        .or_else(|| object.get("capabilities").and_then(|capabilities| capabilities.get("platform")))
        .cloned()
        .unwrap_or(Value::Null);
    let available = object
        .get("available")
        .and_then(Value::as_bool)
        .or_else(|| {
            object
                .get("availability")
                .and_then(Value::as_str)
                .map(|status| !matches!(status, "offline" | "unavailable" | "disconnected"))
        })
        .unwrap_or(true);
    Some(json!({
        "device_id": device_id,
        "target": target,
        "platform": platform,
        "available": available,
    }))
}

fn collect_target_handles(value: &Value, out: &mut Vec<Value>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| collect_target_handles(item, out)),
        Value::Object(object) => {
            if let Some(handle) = target_handle_from_entry(value)
                && !out.iter().any(|existing| existing == &handle)
            {
                out.push(handle);
            }
            for key in ["targets", "devices"] {
                if let Some(nested) = object.get(key) {
                    collect_target_handles(nested, out);
                }
            }
        }
        _ => {}
    }
}

fn collect_top_windows(value: &Value, out: &mut Vec<Value>) {
    let Some(items) = value.get("targets").and_then(Value::as_array) else {
        return;
    };
    for target in items {
        let Some(windows) = target
            .pointer("/capabilities/foreground_diagnostics/top_on_screen_windows")
            .and_then(Value::as_array)
        else {
            continue;
        };
        for window in windows {
            let Some(object) = window.as_object() else {
                continue;
            };
            out.push(json!({
                "owner_name": object.get("owner_name").cloned().unwrap_or(Value::Null),
                "pid": object.get("pid").cloned().unwrap_or(Value::Null),
                "title": object.get("title").cloned().unwrap_or(Value::Null),
                "window": object.get("window").cloned().unwrap_or(Value::Null),
            }));
        }
    }
}

fn compact_target_capabilities(payload: &mut Value) {
    if serde_json::to_vec(payload).map_or(false, |bytes| bytes.len() <= 6 * 1024) {
        return;
    }
    let Some(targets) = payload.get_mut("targets").and_then(Value::as_array_mut) else {
        return;
    };
    const KEEP: [&str; 8] = [
        "device_id", "availability", "permissions", "window_selected", "target", "identity",
        "adapter_runtime", "service",
    ];
    for target in targets {
        let Some(capabilities) = target.get_mut("capabilities").and_then(Value::as_object_mut)
        else {
            continue;
        };
        capabilities.retain(|key, _| KEEP.contains(&key.as_str()));
    }
}

fn hoist_target_summary(payload: Value, cache: &Mutex<Vec<Value>>) -> Value {
    let mut handles = Vec::new();
    collect_target_handles(&payload, &mut handles);
    *cache.lock() = handles.clone();
    let mut windows = Vec::new();
    collect_top_windows(&payload, &mut windows);
    let mut compacted = payload;
    compact_target_capabilities(&mut compacted);
    let mut top = Map::new();
    top.insert("target_handles".into(), json!(handles));
    top.insert("top_on_screen_windows".into(), json!(windows));
    top.insert("usage_hint".into(), json!("Pass the exact `target` string from `target_handles` verbatim into `computer_use_call` with tool_name=`computer.discover`, for example arguments={target: <handle>, ...}."));
    if let Value::Object(object) = compacted {
        top.extend(object);
        // Keep the compact summary first even when serde_json uses an insertion-ordered map.
        let mut ordered = Map::new();
        for key in ["target_handles", "top_on_screen_windows", "usage_hint"] {
            if let Some(value) = top.remove(key) {
                ordered.insert(key.into(), value);
            }
        }
        ordered.extend(top);
        Value::Object(ordered)
    } else {
        top.insert("raw".into(), compacted);
        Value::Object(top)
    }
}

async fn send_jsonrpc_notification(
    handle: &mut LiveRwiProcess,
    method: &str,
    params: Value,
) -> Result<(), McpError> {
    let payload = json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params,
    });
    let mut line = serde_json::to_string(&payload)
        .map_err(|e| McpError::BackendError(format!("serialize notification failed: {e}")))?;
    line.push('\n');
    handle
        .stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| McpError::BackendError(format!("write notification to rwi-mcp failed: {e}")))?;
    handle
        .stdin
        .flush()
        .await
        .map_err(|e| McpError::BackendError(format!("flush notification to rwi-mcp failed: {e}")))?;
    Ok(())
}

async fn send_jsonrpc_request(
    handle: &mut LiveRwiProcess,
    id: u64,
    method: &str,
    params: Value,
) -> Result<Value, McpError> {
    let payload = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    let mut line = serde_json::to_string(&payload)
        .map_err(|e| McpError::BackendError(format!("serialize request failed: {e}")))?;
    line.push('\n');
    handle
        .stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| McpError::BackendError(format!("write request to rwi-mcp failed: {e}")))?;
    handle
        .stdin
        .flush()
        .await
        .map_err(|e| McpError::BackendError(format!("flush request to rwi-mcp failed: {e}")))?;

    let read_fut = async {
        let mut resp_line = String::new();
        loop {
            resp_line.clear();
            let n = handle
                .stdout
                .read_line(&mut resp_line)
                .await
                .map_err(|e| McpError::BackendError(format!("read from rwi-mcp failed: {e}")))?;
            if n == 0 {
                return Err(McpError::BackendError("rwi-mcp sidecar closed stdout".into()));
            }
            let trimmed = resp_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let parsed: Value = serde_json::from_str(trimmed)
                .map_err(|e| McpError::BackendError(format!("invalid JSON from rwi-mcp: {e}")))?;
            // Ignore unsolicited server notifications while waiting for matching `id`.
            if parsed.get("id").and_then(Value::as_u64) == Some(id) {
                return Ok(parsed);
            }
        }
    };

    tokio::time::timeout(RWI_RPC_TIMEOUT, read_fut)
        .await
        .map_err(|_| McpError::BackendError(format!("rwi-mcp request `{method}` timed out")))?
}

fn read_paired_devices_from_profile(profile_path: &Path) -> Vec<String> {
    let Ok(raw) = std::fs::read_to_string(profile_path) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let mut devices = Vec::new();
    if let Some(arr) = parsed.get("devices").and_then(Value::as_array) {
        for item in arr {
            if let Some(id) = item
                .get("device_id")
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
            {
                devices.push(id.to_string());
            }
        }
    } else if let Some(obj) = parsed.get("devices").and_then(Value::as_object) {
        devices.extend(obj.keys().cloned());
    } else if let Some(arr) = parsed.get("peers").and_then(Value::as_array) {
        for item in arr {
            if let Some(id) = item
                .get("device_id")
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
            {
                devices.push(id.to_string());
            }
        }
    }
    devices.sort();
    devices.dedup();
    devices
}

#[async_trait]
impl ComputerUseMcpBackend for LiveRwiBackend {
    async fn describe_tools(
        &self,
        tool_name: Option<&str>,
        query: Option<&str>,
    ) -> Result<Value, McpError> {
        self.describe_tools_impl(tool_name, query).await
    }

    async fn status(&self) -> Result<ComputerUseSubstrateStatus, McpError> {
        let bin_found = self.config.binary_path.is_file();
        let prof_found = self.config.profile_path.is_file();
        let agent_running = detect_rwi_agent_running();
        let mut paired_devices = if prof_found {
            read_paired_devices_from_profile(&self.config.profile_path)
        } else {
            Vec::new()
        };
        let mut notes = Vec::new();
        let mut rwi_version = None;
        let mut tool_count = 0usize;

        if bin_found {
            let mut guard = self.proc.lock().await;
            match self.ensure_process_locked(&mut guard).await {
                Ok(handle) => {
                    rwi_version = handle.rwi_version.clone();
                    tool_count = handle.tool_names.len();
                    if paired_devices.is_empty() && prof_found {
                        paired_devices.push("mac-host".to_string());
                    }
                }
                Err(err) => {
                    notes.push(format!("rwi-mcp handshake failed: {err}"));
                }
            }
        } else {
            notes.push(format!(
                "rwi-mcp not installed at {}; set NEXUS_RWI_MCP_BIN or install Real World Interaction",
                self.config.binary_path.display()
            ));
        }

        if !prof_found {
            notes.push(format!(
                "RWI pairing profile not found at {}; running with catalog-only visibility until paired",
                self.config.profile_path.display()
            ));
        }
        if !agent_running {
            notes.push("Local macOS `rwi-agent` process is not running".to_string());
        }

        let active_leases: Vec<String> = self.active_leases.lock().iter().cloned().collect();
        Ok(ComputerUseSubstrateStatus {
            enabled: true,
            preferred_substrate: SUBSTRATE_RWI.to_string(),
            rwi_binary_path: self.config.binary_path.display().to_string(),
            rwi_profile_path: self.config.profile_path.display().to_string(),
            rwi_binary_found: bin_found,
            rwi_profile_found: prof_found,
            rwi_agent_running: agent_running,
            rwi_version,
            tool_count,
            paired_devices,
            active_leases,
            self_tamper_lock: self.config.self_tamper_lock,
            live_hud_default: self.config.live_hud_default,
            notes,
        })
    }

    async fn targets(&self, device_id: Option<&str>) -> Result<Value, McpError> {
        let args = match device_id {
            Some(id) if !id.trim().is_empty() => json!({ "device_id": id }),
            _ => json!({ "device_id": "mac-host" }),
        };
        let payload = self.raw_tools_call("computer.targets", args).await?;
        Ok(hoist_target_summary(payload, &self.target_handles))
    }

    async fn call_rwi_tool(
        &self,
        ctx: &McpCallContext,
        tool_name: &str,
        arguments: Value,
    ) -> Result<(ConfigRiskLevel, Value), McpError> {
        let canonical = normalize_rwi_tool_name(tool_name);
        let risk = ComputerUsePolicyGate::enforce(
            ctx,
            &canonical,
            &arguments,
            self.config.self_tamper_lock,
            self.config.own_pid,
            Some(&self.metrics),
        )?;

        let output = self.raw_tools_call(&canonical, arguments.clone()).await?;

        if canonical == "computer.claim"
            && let Some(t) = arguments.get("target").and_then(Value::as_str)
        {
            self.active_leases.lock().insert(t.to_string());
        } else if canonical == "computer.release"
            && let Some(t) = arguments.get("target").and_then(Value::as_str)
        {
            self.active_leases.lock().remove(t);
        }

        Ok((risk, output))
    }

    async fn emergency_stop(&self, reason: &str) -> Result<(usize, usize, String), McpError> {
        let tracked: Vec<String> = {
            let mut guard = self.active_leases.lock();
            let items: Vec<String> = guard.iter().cloned().collect();
            guard.clear();
            items
        };
        let mut released = 0usize;
        let mut canceled = 0usize;

        for target in &tracked {
            if self
                .raw_tools_call("computer.cancel", json!({ "target": target }))
                .await
                .is_ok()
            {
                canceled += 1;
            }
            if self
                .raw_tools_call("computer.release", json!({ "target": target }))
                .await
                .is_ok()
            {
                released += 1;
            }
        }

        // Also gracefully restart the managed sidecar process so any in-flight RWI context ends cleanly.
        let mut proc_guard = self.proc.lock().await;
        if let Some(mut handle) = proc_guard.take() {
            let _ = handle.child.kill().await;
        }

        Ok((
            released,
            canceled,
            format!(
                "RWI emergency stop executed (tracked={}, released={}, canceled={}): {}",
                tracked.len(),
                released,
                canceled,
                reason
            ),
        ))
    }
}

/// First-party 8th built-in MCP server (`nexus-computer-use`) registered in `InProcessMcpRouter`.
pub struct NexusComputerUseServer {
    backend: Arc<dyn ComputerUseMcpBackend>,
}

impl NexusComputerUseServer {
    pub fn new(backend: Arc<dyn ComputerUseMcpBackend>) -> Self {
        Self { backend }
    }

    pub fn backend(&self) -> &Arc<dyn ComputerUseMcpBackend> {
        &self.backend
    }
}

#[async_trait]
impl InProcessMcpServer for NexusComputerUseServer {
    fn server_id(&self) -> &str {
        SERVER_ID_COMPUTER_USE
    }

    fn domain_summary(&self) -> &str {
        "Native Computer Use powered by RWI (default preferred substrate for desktop/GUI/window/Live-HUD/browser control with L2 self-tamper lock)"
    }

    fn tools(&self) -> Vec<McpToolDescriptor> {
        vec![
            McpToolDescriptor::new(
                SERVER_ID_COMPUTER_USE,
                "computer_use_status",
                "Inspect RWI Native Computer Use runtime health, paired devices, active window leases, Live HUD default, and L2 self-tamper lock.",
                json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {}
                }),
                true,
            ),
            McpToolDescriptor::new(
                SERVER_ID_COMPUTER_USE,
                "computer_use_route",
                "Classify whether a prompt requires Computer Use and emit the default-preferred RWI tool workflow (deprioritizing osascript/cliclick/screencapture).",
                json!({
                    "type": "object",
                    "required": ["prompt"],
                    "additionalProperties": false,
                    "properties": {
                        "prompt": { "type": "string" }
                    }
                }),
                true,
            ),
            McpToolDescriptor::new(
                SERVER_ID_COMPUTER_USE,
                "computer_use_targets",
                "Query live RWI paired device targets and capability readiness (defaults to `mac-host` to avoid offline peer latency).",
                json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "device_id": { "type": "string" }
                    }
                }),
                true,
            ),
            McpToolDescriptor::new(
                SERVER_ID_COMPUTER_USE,
                "computer_use_call",
                "Invoke any of RWI's native tools (`computer.*` / `browser.*`) through Nexus's L0/L1/L2 policy & anti-self-tamper gate. Inspect exact schemas with `computer_use_describe` first, and pass the exact `target` handle returned by `computer_use_targets`.",
                json!({
                    "type": "object",
                    "required": ["tool_name"],
                    "additionalProperties": false,
                    "properties": {
                        "tool_name": { "type": "string", "description": "RWI tool name (e.g. `computer.discover`, `computer.observe`, `computer.act_checked`, `computer.show_native_live`)." },
                        "arguments": { "type": "object", "default": {} }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                SERVER_ID_COMPUTER_USE,
                "computer_use_describe",
                "Read the cached RWI tools/list catalog and return exact name, description, and inputSchema descriptors. Use tool_name for one exact tool or query to search names and descriptions; the sidecar is booted lazily.",
                json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "tool_name": { "type": "string" },
                        "query": { "type": "string" }
                    }
                }),
                true,
            ),
            McpToolDescriptor::new(
                SERVER_ID_COMPUTER_USE,
                "computer_use_emergency_stop",
                "Immediately cancel active RWI operations, release all tracked desktop window leases, and reset the managed RWI sidecar.",
                json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "reason": { "type": "string", "default": "operator_emergency_stop" }
                    }
                }),
                true,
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
            "computer_use_status" => {
                let status = self.backend.status().await?;
                serde_json::to_value(status).map_err(|e| McpError::BackendError(e.to_string()))
            }
            "computer_use_route" => {
                let prompt = args
                    .get("prompt")
                    .and_then(Value::as_str)
                    .ok_or_else(|| McpError::InvalidArguments {
                        tool_name: tool_name.to_string(),
                        message: "missing string field `prompt`".into(),
                    })?;
                let decision = ComputerUseIntentRouter::classify(prompt);
                serde_json::to_value(decision).map_err(|e| McpError::BackendError(e.to_string()))
            }
            "computer_use_targets" => {
                let device_id = args.get("device_id").and_then(Value::as_str);
                self.backend.targets(device_id).await
            }
            "computer_use_describe" => {
                let tool_name = args.get("tool_name").and_then(Value::as_str);
                let query = args.get("query").and_then(Value::as_str);
                self.backend.describe_tools(tool_name, query).await
            }
            "computer_use_call" => {
                let rwi_tool = args
                    .get("tool_name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| McpError::InvalidArguments {
                        tool_name: tool_name.to_string(),
                        message: "missing string field `tool_name`".into(),
                    })?;
                let rwi_args = args.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let (risk_level, output) = self.backend.call_rwi_tool(ctx, rwi_tool, rwi_args).await?;
                Ok(json!({
                    "substrate": SUBSTRATE_RWI,
                    "tool_name": normalize_rwi_tool_name(rwi_tool),
                    "risk_level": risk_level,
                    "output": output,
                }))
            }
            "computer_use_emergency_stop" => {
                let reason = args
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("operator_emergency_stop");
                let (released, canceled, note) = self.backend.emergency_stop(reason).await?;
                Ok(json!({
                    "released_leases": released,
                    "canceled_ops": canceled,
                    "note": note,
                }))
            }
            other => Err(McpError::ToolNotFound {
                server_id: SERVER_ID_COMPUTER_USE.to_string(),
                tool_name: other.to_string(),
            }),
        }
    }
}
