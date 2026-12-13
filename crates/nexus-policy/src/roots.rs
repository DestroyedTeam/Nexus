//! Orthogonal `ApprovalPolicy × SandboxMode`, unified `PathPolicy` (`WritableRoots`),
//! per-call sandbox escalation (`sandbox_permissions` + `justification`), immutable
//! L2 Trust-Anchor floor, and token-aware structured command blacklist matching.

use crate::permissions::{parse_pty_command, split_shell_commands};
use crate::seatbelt::canonicalize_allowing_missing;
use nexus_types::PermissionMode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Orthogonal OS/filesystem confinement posture (decoupled from `ApprovalPolicy`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxMode {
    /// Strict read-only confinement: reads workspace + allowed roots; zero writes.
    ReadOnly,
    /// Safe default: writes restricted to `UnifiedWritableRoots` (`workspace_root`,
    /// `additional_roots`, `/tmp`, `$TMPDIR`) with macOS Seatbelt enforcement.
    WorkspaceWrite,
    /// Honest unrestricted posture (`FullAccess` or approved one-shot escalation):
    /// bypasses Seatbelt and workspace path confinement while keeping the immutable
    /// L2 Trust-Anchor floor (`vault.nxcfg`, `key_anchor`, `nexusd-ui.sock`, `Nexus.app`).
    Unsandboxed,
}

impl SandboxMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::WorkspaceWrite => "workspace_write",
            Self::Unsandboxed => "unsandboxed",
        }
    }

    /// Derives the default `SandboxMode` from a session `PermissionMode` and global
    /// `security.sandbox_enabled` setting.
    ///
    /// - `Plan` → `ReadOnly`
    /// - `FullAccess` → `Unsandboxed` (honestly exits sandbox while preserving L2 Trust-Anchor)
    /// - `Ask` / `AutoEdit` → `WorkspaceWrite` when sandbox is enabled, else `Unsandboxed`
    pub fn from_permission_mode(mode: PermissionMode, sandbox_enabled: bool) -> Self {
        match mode {
            PermissionMode::Plan => Self::ReadOnly,
            PermissionMode::FullAccess => Self::Unsandboxed,
            PermissionMode::Ask | PermissionMode::AutoEdit => {
                if sandbox_enabled {
                    Self::WorkspaceWrite
                } else {
                    Self::Unsandboxed
                }
            }
        }
    }
}

/// Parses a sandbox mode name from config, CLI, or tool arguments.
pub fn parse_sandbox_mode(raw: &str) -> Option<SandboxMode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "read_only" | "readonly" | "read-only" => Some(SandboxMode::ReadOnly),
        "workspace_write" | "workspacewrite" | "workspace-write" | "sandboxed" => {
            Some(SandboxMode::WorkspaceWrite)
        }
        "unsandboxed"
        | "danger_full_access"
        | "danger-full-access"
        | "unrestricted"
        | "full_access"
        | "require_escalated"
        | "escalate" => Some(SandboxMode::Unsandboxed),
        _ => None,
    }
}

/// Orthogonal approval posture (independent of OS sandbox confinement).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalPolicy {
    PlanOnly,
    Ask,
    AutoEdit,
    Never,
}

impl ApprovalPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PlanOnly => "plan_only",
            Self::Ask => "ask",
            Self::AutoEdit => "auto_edit",
            Self::Never => "never",
        }
    }

    pub fn from_permission_mode(mode: PermissionMode) -> Self {
        match mode {
            PermissionMode::Plan => Self::PlanOnly,
            PermissionMode::Ask => Self::Ask,
            PermissionMode::AutoEdit => Self::AutoEdit,
            PermissionMode::FullAccess => Self::Never,
        }
    }
}

/// Parsed per-call sandbox escalation request (`sandbox_permissions: "require_escalated"`
/// or `"unsandboxed"` + required one-sentence `justification`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxEscalationRequest {
    pub requested_mode: SandboxMode,
    pub justification: String,
}

/// Extracts an optional per-call sandbox escalation request from tool arguments.
///
/// Accepts:
/// - `sandbox_permissions`: `"require_escalated"` | `"unsandboxed"` | `"escalate"` | `"danger_full_access"`
/// - OR `dangerously_disable_sandbox: true` / `dangerouslyDisableSandbox: true`
///
/// Requires a non-empty `justification` string whenever escalation is requested.
pub fn parse_sandbox_escalation(args: &Value) -> Result<Option<SandboxEscalationRequest>, String> {
    let raw_perm = args
        .get("sandbox_permissions")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let disable_flag = args
        .get("dangerously_disable_sandbox")
        .and_then(Value::as_bool)
        .or_else(|| {
            args.get("dangerouslyDisableSandbox")
                .and_then(Value::as_bool)
        })
        .unwrap_or(false);

    let wants_escalation = if let Some(perm) = raw_perm {
        match perm.to_ascii_lowercase().as_str() {
            "workspace_write" | "workspace-write" | "default" | "sandboxed" => false,
            "require_escalated" | "unsandboxed" | "escalate" | "danger_full_access"
            | "danger-full-access" => true,
            other => {
                return Err(format!(
                    "invalid sandbox_permissions '{other}': expected 'workspace_write' or 'require_escalated'"
                ));
            }
        }
    } else {
        disable_flag
    };

    if !wants_escalation {
        return Ok(None);
    }

    let justification = args
        .get("justification")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if justification.is_empty() {
        return Err(
            "sandbox escalation requires a non-empty one-sentence `justification` explaining why unsandboxed execution is needed".into(),
        );
    }

    Ok(Some(SandboxEscalationRequest {
        requested_mode: SandboxMode::Unsandboxed,
        justification: justification.to_string(),
    }))
}

/// Narrow, non-overridable L2 Trust-Anchor floor enforced EVEN in `SandboxMode::Unsandboxed`.
///
/// Protects Nexus's own cryptographic/control-plane trust boundary (`vault.nxcfg`, `key_anchor`,
/// `nexusd-ui.sock`, and tampering with `/Applications/Nexus.app`) without false-positiving on
/// normal host developer files.
#[derive(Debug, Clone, Default)]
pub struct L2TrustAnchor {
    pub vault_cfg_path: Option<PathBuf>,
    pub key_anchor_path: Option<PathBuf>,
    pub ui_socket_path: Option<PathBuf>,
    pub nexus_app_bundle: Option<PathBuf>,
    pub extra_l2_denied: Vec<PathBuf>,
}

impl L2TrustAnchor {
    /// Builds the default trust anchor from Nexus's runtime data directory (if known).
    pub fn from_data_dir(data_dir: Option<&Path>) -> Self {
        let mut anchor = Self {
            nexus_app_bundle: canonicalize_allowing_missing(Path::new("/Applications/Nexus.app"))
                .ok(),
            ..Self::default()
        };
        if let Some(dir) = data_dir {
            anchor.vault_cfg_path = canonicalize_allowing_missing(&dir.join("vault.nxcfg")).ok();
            anchor.key_anchor_path = canonicalize_allowing_missing(&dir.join("key_anchor")).ok();
            anchor.ui_socket_path =
                canonicalize_allowing_missing(&dir.join("nexusd-ui.sock")).ok();
        }
        if let Some(home) = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)
            && let Ok(keychains) = canonicalize_allowing_missing(&home.join("Library/Keychains"))
        {
            anchor.extra_l2_denied.push(keychains);
        }
        anchor
    }

    /// Returns a non-empty reason if reading `canonical_path` violates the immutable L2 floor.
    pub fn l2_read_denial(&self, canonical_path: &Path) -> Option<&'static str> {
        if self.matches_secret_anchor(canonical_path) {
            return Some("Nexus L2 trust anchor (vault/key_anchor/ui_socket) cannot be read");
        }
        for denied in &self.extra_l2_denied {
            if canonical_path == denied || canonical_path.starts_with(denied) {
                return Some("path is protected by immutable L2 trust anchor");
            }
        }
        None
    }

    /// Returns a non-empty reason if writing `canonical_path` violates the immutable L2 floor.
    pub fn l2_write_denial(&self, canonical_path: &Path) -> Option<&'static str> {
        if self.matches_secret_anchor(canonical_path) {
            return Some("Nexus L2 trust anchor (vault/key_anchor/ui_socket) cannot be modified");
        }
        if let Some(ref app) = self.nexus_app_bundle
            && (canonical_path == app || canonical_path.starts_with(app))
        {
            return Some("tampering with /Applications/Nexus.app is blocked by L2 self-protection");
        }
        if let Some(name) = canonical_path.file_name().and_then(|s| s.to_str())
            && matches!(name, "vault.nxcfg" | "nexusd-ui.sock")
        {
            return Some("Nexus L2 trust anchor file cannot be modified");
        }
        for denied in &self.extra_l2_denied {
            if canonical_path == denied || canonical_path.starts_with(denied) {
                return Some("path is protected by immutable L2 trust anchor");
            }
        }
        None
    }

    fn matches_secret_anchor(&self, canonical_path: &Path) -> bool {
        if let Some(ref v) = self.vault_cfg_path
            && (canonical_path == v || canonical_path.starts_with(v))
        {
            return true;
        }
        if let Some(ref k) = self.key_anchor_path
            && (canonical_path == k || canonical_path.starts_with(k))
        {
            return true;
        }
        if let Some(ref s) = self.ui_socket_path
            && canonical_path == s
        {
            return true;
        }
        false
    }
}

/// Structured denial emitted by [`PathPolicy`] with machine-actionable escalation guidance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathPolicyDenial {
    pub code: String,
    pub reason: String,
    pub escalation_available: bool,
    pub hint: String,
}

impl PathPolicyDenial {
    pub fn to_error_json(&self) -> Value {
        json!({
            "ok": false,
            "code": self.code,
            "retryable": self.escalation_available,
            "error": self.reason,
            "hint": self.hint,
            "escalation_available": self.escalation_available,
        })
    }

    /// Formats the model-facing `[sandbox: ...]` marker lines recommended by Track 10.
    pub fn to_sandbox_marker(&self) -> String {
        if self.escalation_available {
            format!(
                "[sandbox: {}]\n[sandbox: escalation available — {}]",
                self.reason, self.hint
            )
        } else {
            format!("[sandbox: {}]", self.reason)
        }
    }
}

/// Single source of truth for readable/writable filesystem boundaries across Seatbelt, `pty_exec`,
/// `fs_read`/`read`, `edit`, `apply_patch`, `fs_edit_cas`, `fs_write`/`write`, `glob`, `grep`, and
/// `code_intel`.
#[derive(Debug, Clone)]
pub struct PathPolicy {
    pub sandbox_mode: SandboxMode,
    pub workspace_root: PathBuf,
    pub additional_roots: Vec<PathBuf>,
    pub temp_roots: Vec<PathBuf>,
    pub managed_spill_root: Option<PathBuf>,
    pub l2_anchor: L2TrustAnchor,
}

impl PathPolicy {
    pub fn new(
        sandbox_mode: SandboxMode,
        workspace_root: &Path,
        additional_roots: &[PathBuf],
        managed_spill_root: Option<&Path>,
        l2_anchor: L2TrustAnchor,
    ) -> Self {
        let ws = canonicalize_allowing_missing(workspace_root)
            .unwrap_or_else(|_| workspace_root.to_path_buf());
        let mut extra = Vec::new();
        let mut seen = BTreeSet::new();
        seen.insert(ws.clone());
        for raw in additional_roots {
            let expanded = expand_tilde(raw);
            if let Ok(canon) = canonicalize_allowing_missing(&expanded)
                && seen.insert(canon.clone())
            {
                extra.push(canon);
            }
        }

        let mut temp_roots = Vec::new();
        for candidate in [Some(PathBuf::from("/tmp")), Some(std::env::temp_dir())]
            .into_iter()
            .flatten()
        {
            if let Ok(canon) = canonicalize_allowing_missing(&candidate)
                && !temp_roots.contains(&canon)
            {
                temp_roots.push(canon);
            }
        }

        let spill = managed_spill_root
            .and_then(|p| canonicalize_allowing_missing(p).ok());

        Self {
            sandbox_mode,
            workspace_root: ws,
            additional_roots: extra,
            temp_roots,
            managed_spill_root: spill,
            l2_anchor,
        }
    }

    /// Parses `security.allowed_paths` (from vault config JSON) + optional project/session roots.
    pub fn extract_allowed_paths(cfg_view: &Value, extra_raw: &[String]) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(arr) = cfg_view
            .pointer("/security/allowed_paths")
            .and_then(Value::as_array)
        {
            for item in arr.iter().filter_map(Value::as_str) {
                let trimmed = item.trim();
                if !trimmed.is_empty() {
                    out.push(expand_tilde(Path::new(trimmed)));
                }
            }
        }
        for item in extra_raw {
            let trimmed = item.trim();
            if !trimmed.is_empty() {
                out.push(expand_tilde(Path::new(trimmed)));
            }
        }
        out
    }

    /// Unified writable roots shared identically by Seatbelt AND every file mutation tool.
    pub fn writable_roots(&self) -> Vec<PathBuf> {
        let mut out = Vec::with_capacity(1 + self.additional_roots.len() + self.temp_roots.len());
        out.push(self.workspace_root.clone());
        out.extend(self.additional_roots.iter().cloned());
        out.extend(self.temp_roots.iter().cloned());
        out
    }

    /// Extra writable roots beyond `workspace_root` (for `SeatbeltConfig::extra_writable_roots`).
    pub fn seatbelt_extra_writable_roots(&self) -> Vec<PathBuf> {
        let mut out = Vec::with_capacity(self.additional_roots.len() + self.temp_roots.len());
        out.extend(self.additional_roots.iter().cloned());
        out.extend(self.temp_roots.iter().cloned());
        out
    }

    fn resolve_target(&self, requested: &str) -> Result<PathBuf, PathPolicyDenial> {
        let trimmed = requested.trim();
        if trimmed.is_empty() {
            return Err(PathPolicyDenial {
                code: "FS_INVALID_PATH".into(),
                reason: "path must not be empty".into(),
                escalation_available: false,
                hint: "Provide a relative workspace path or an absolute path.".into(),
            });
        }
        let raw_path = expand_tilde(Path::new(trimmed));
        let joined = if raw_path.is_absolute() {
            raw_path
        } else {
            self.workspace_root.join(raw_path)
        };
        canonicalize_allowing_missing(&joined).map_err(|e| PathPolicyDenial {
            code: "FS_INVALID_PATH".into(),
            reason: format!("cannot resolve path '{requested}': {e}"),
            escalation_available: false,
            hint: "Check that the path syntax is valid UTF-8 and its parent is accessible.".into(),
        })
    }

    /// Validates a read access path (`read`/`fs_read`, `glob`, `grep`, `code_intel`).
    pub fn check_read(&self, requested: &str) -> Result<PathBuf, PathPolicyDenial> {
        let canon = self.resolve_target(requested)?;
        if let Some(reason) = self.l2_anchor.l2_read_denial(&canon) {
            return Err(PathPolicyDenial {
                code: crate::ERR_L2_FORBIDDEN_HARD_INTERCEPT.into(),
                reason: format!("{reason}: '{}'", canon.display()),
                escalation_available: false,
                hint: "This path is protected by Nexus's immutable L2 trust anchor and cannot be read.".into(),
            });
        }
        if self.sandbox_mode == SandboxMode::Unsandboxed {
            return Ok(canon);
        }
        if self.is_within_readable_roots(&canon) {
            return Ok(canon);
        }
        Err(PathPolicyDenial {
            code: "SANDBOX_READ_DENIED".into(),
            reason: format!(
                "file read denied under {} mode: '{}' is outside workspace '{}' and allowed_paths",
                self.sandbox_mode.as_str(),
                canon.display(),
                self.workspace_root.display()
            ),
            escalation_available: true,
            hint: "Retry this call with sandbox_permissions=\"require_escalated\" and a one-sentence justification, or add the directory to security.allowed_paths / switch to Full Access.".into(),
        })
    }

    /// Validates a write/mutation path (`edit`, `apply_patch`, `fs_edit_cas`, `write`/`fs_write`).
    pub fn check_write(&self, requested: &str) -> Result<PathBuf, PathPolicyDenial> {
        let canon = self.resolve_target(requested)?;
        if let Some(reason) = self.l2_anchor.l2_write_denial(&canon) {
            return Err(PathPolicyDenial {
                code: crate::ERR_L2_FORBIDDEN_HARD_INTERCEPT.into(),
                reason: format!("{reason}: '{}'", canon.display()),
                escalation_available: false,
                hint: "This path is protected by Nexus's immutable L2 trust anchor and cannot be modified.".into(),
            });
        }
        if let Some(ref spill) = self.managed_spill_root
            && (canon == *spill || canon.starts_with(spill))
        {
            return Err(PathPolicyDenial {
                code: "SANDBOX_WRITE_DENIED".into(),
                reason: format!(
                    "managed tool-output spill directory '{}' is read-only",
                    spill.display()
                ),
                escalation_available: false,
                hint: "Write to a file inside the workspace or /tmp instead.".into(),
            });
        }
        match self.sandbox_mode {
            SandboxMode::ReadOnly => Err(PathPolicyDenial {
                code: "SANDBOX_READ_ONLY".into(),
                reason: format!(
                    "file write denied under read_only mode: '{}'",
                    canon.display()
                ),
                escalation_available: false,
                hint: "Present the proposed change as a plan or wait for the operator to approve execution.".into(),
            }),
            SandboxMode::Unsandboxed => Ok(canon),
            SandboxMode::WorkspaceWrite => {
                if self.is_within_writable_roots(&canon) {
                    Ok(canon)
                } else {
                    Err(PathPolicyDenial {
                        code: "SANDBOX_WRITE_DENIED".into(),
                        reason: format!(
                            "file write denied under workspace_write mode: '{}' is outside workspace '{}' and allowed_paths",
                            canon.display(),
                            self.workspace_root.display()
                        ),
                        escalation_available: true,
                        hint: "Retry this call with sandbox_permissions=\"require_escalated\" and a one-sentence justification, or add the directory to security.allowed_paths / switch to Full Access.".into(),
                    })
                }
            }
        }
    }

    /// Validates a shell working directory (`pty_exec.cwd`).
    pub fn check_cwd(&self, requested: &str) -> Result<PathBuf, PathPolicyDenial> {
        let canon = self.resolve_target(requested)?;
        if let Some(reason) = self.l2_anchor.l2_read_denial(&canon) {
            return Err(PathPolicyDenial {
                code: crate::ERR_L2_FORBIDDEN_HARD_INTERCEPT.into(),
                reason: format!("{reason}: '{}'", canon.display()),
                escalation_available: false,
                hint: "Choose a working directory outside Nexus's L2 trust anchor.".into(),
            });
        }
        if self.sandbox_mode == SandboxMode::Unsandboxed || self.is_within_readable_roots(&canon) {
            return Ok(canon);
        }
        Err(PathPolicyDenial {
            code: "SANDBOX_CWD_DENIED".into(),
            reason: format!(
                "shell cwd denied under {} mode: '{}' is outside workspace '{}' and allowed_paths",
                self.sandbox_mode.as_str(),
                canon.display(),
                self.workspace_root.display()
            ),
            escalation_available: true,
            hint: "Retry pty_exec with sandbox_permissions=\"require_escalated\" and a one-sentence justification, or run from workspace_root.".into(),
        })
    }

    fn is_within_writable_roots(&self, canon: &Path) -> bool {
        if canon.starts_with(&self.workspace_root) {
            return true;
        }
        if self.additional_roots.iter().any(|r| canon.starts_with(r)) {
            return true;
        }
        self.temp_roots.iter().any(|r| canon.starts_with(r))
    }

    fn is_within_readable_roots(&self, canon: &Path) -> bool {
        if self.is_within_writable_roots(canon) {
            return true;
        }
        if let Some(ref spill) = self.managed_spill_root
            && canon.starts_with(spill)
        {
            return true;
        }
        false
    }

    /// Renders a truthful, structured `[Sandbox & Boundary Policy]` block for the system prompt.
    pub fn render_policy_context(&self, approval: ApprovalPolicy, allow_loopback: bool) -> String {
        let extras = if self.additional_roots.is_empty() {
            "none".to_string()
        } else {
            self.additional_roots
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let temps = self
            .temp_roots
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let escalation_note = match self.sandbox_mode {
            SandboxMode::Unsandboxed => {
                "OS Seatbelt and workspace path confinement are DISABLED (unsandboxed Full Access). Only the immutable L2 Trust-Anchor floor (vault.nxcfg, key_anchor, nexusd-ui.sock, /Applications/Nexus.app, and host-wipe command blacklist) remains enforced."
            }
            SandboxMode::WorkspaceWrite => {
                "OS Seatbelt and PathPolicy confine writes to workspace_root, allowed_paths, and temp dirs. If a legitimate command/path hits a sandbox denial, retry ONCE with `sandbox_permissions: \"require_escalated\"` and a one-sentence `justification` to prompt the human operator."
            }
            SandboxMode::ReadOnly => {
                "Read-only planning posture: all mutating file/shell/RWI calls are blocked until the human approves a plan or switches execution mode."
            }
        };
        format!(
            "[Sandbox & Boundary Policy]\n\
             - sandbox_mode: {}\n\
             - approval_policy: {}\n\
             - workspace_root: {}\n\
             - allowed_paths: {}\n\
             - writable_temp_dirs: {}\n\
             - web_fetch_loopback: {}\n\
             - notes: {}",
            self.sandbox_mode.as_str(),
            approval.as_str(),
            self.workspace_root.display(),
            extras,
            temps,
            if allow_loopback { "allowed" } else { "blocked_unless_escalated" },
            escalation_note,
        )
    }
}

/// Expands a leading `~` or `~/` using `$HOME`.
pub fn expand_tilde(path: &Path) -> PathBuf {
    let Some(s) = path.to_str() else {
        return path.to_path_buf();
    };
    if s == "~" {
        return std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| path.to_path_buf());
    }
    if let Some(rest) = s.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
    {
        return home.join(rest);
    }
    path.to_path_buf()
}

/// Token- and path-aware command blacklist evaluator.
///
/// Prevents naive substring false positives (such as `rm -rf /tmp/build`, `rg "mkfs" src/`, or
/// `echo "dd if=/dev/zero"`) while reliably blocking genuine host-destructive invocations:
/// - `rm` with recursive + force targeting `/`, `/*`, `~`, `$HOME`, or `$HOME/*`
/// - `mkfs` / `mkfs.*` / `newfs` executed as a command
/// - `dd` executed as a command writing to `/dev/*` or reading `/dev/zero` into a block device
/// - `shutdown` / `reboot` / `halt` / `diskutil eraseDisk` / fork bomb `:(){ :|:& };:`
/// - Custom blacklist entries matched against executed command heads/normalized subcommands.
pub fn match_structured_command_blacklist<'a>(
    args: &Value,
    blacklist_entries: &'a [String],
) -> Option<&'a str> {
    let argv = parse_pty_command(args).ok()?;
    let leaves = extract_executable_leaves(&argv);

    for entry in blacklist_entries {
        let pat = entry.trim();
        if pat.is_empty() {
            continue;
        }
        let pat_lower = pat.to_ascii_lowercase();
        if is_rm_root_pattern(&pat_lower) {
            if leaves.iter().any(|leaf| is_destructive_rm_root(leaf)) {
                return Some(entry.as_str());
            }
            continue;
        }
        if pat_lower == "mkfs" || pat_lower.starts_with("mkfs.") {
            if leaves.iter().any(|leaf| is_mkfs_command(leaf)) {
                return Some(entry.as_str());
            }
            continue;
        }
        if pat_lower.starts_with("dd ") && pat_lower.contains("if=/dev/zero") {
            if leaves.iter().any(|leaf| is_destructive_dd(leaf)) {
                return Some(entry.as_str());
            }
            continue;
        }
        if pat_lower.contains(":(){") {
            let joined = argv.join(" ");
            if joined.contains(":(){") {
                return Some(entry.as_str());
            }
            continue;
        }
        // Generic custom blacklist entry: match against each executed leaf command tokens,
        // skipping pure printing/search commands (`echo`, `printf`, `rg`, `grep`) so inspecting
        // or mentioning a string never triggers a false positive.
        let pat_tokens: Vec<String> = pat_lower
            .split_whitespace()
            .map(str::to_string)
            .collect();
        if pat_tokens.is_empty() {
            continue;
        }
        for leaf in &leaves {
            let Some(prog) = leaf.first().map(|s| basename_lower(s)) else {
                continue;
            };
            if matches!(prog.as_str(), "echo" | "printf" | "rg" | "grep") {
                continue;
            }
            let normalized_leaf: Vec<String> = std::iter::once(prog)
                .chain(leaf.iter().skip(1).map(|s| s.to_ascii_lowercase()))
                .collect();
            if pat_tokens.len() == 1 {
                if normalized_leaf.first() == Some(&pat_tokens[0]) {
                    return Some(entry.as_str());
                }
            } else if normalized_leaf.windows(pat_tokens.len()).any(|w| w == pat_tokens.as_slice()) {
                return Some(entry.as_str());
            }
        }
    }
    None
}

fn extract_executable_leaves(argv: &[String]) -> Vec<Vec<String>> {
    let Some(first) = argv.first() else {
        return Vec::new();
    };
    let prog = basename_lower(first);
    let is_shell = matches!(prog.as_str(), "sh" | "bash" | "zsh" | "dash" | "ksh")
        && argv
            .get(1)
            .is_some_and(|flag| flag.starts_with('-') && flag.contains('c'));
    if is_shell {
        let script = argv.get(2).map(String::as_str).unwrap_or("");
        let mut leaves = Vec::new();
        for sub in split_shell_commands(script) {
            let tokens = split_shell_words(&sub);
            let stripped = strip_env_and_wrappers(&tokens);
            if !stripped.is_empty() {
                leaves.push(stripped);
            }
        }
        leaves
    } else {
        let stripped = strip_env_and_wrappers(argv);
        if stripped.is_empty() {
            Vec::new()
        } else {
            vec![stripped]
        }
    }
}

fn strip_env_and_wrappers(tokens: &[String]) -> Vec<String> {
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        if tok.contains('=') && !tok.starts_with('=') && !tok.starts_with('-') {
            i += 1;
            continue;
        }
        let base = basename_lower(tok);
        if matches!(base.as_str(), "sudo" | "env" | "command" | "nohup" | "time") {
            i += 1;
            while i < tokens.len() && tokens[i].starts_with('-') {
                i += 1;
            }
            continue;
        }
        break;
    }
    tokens[i..].to_vec()
}

fn split_shell_words(input: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in input.chars() {
        if escaped {
            cur.push(c);
            escaped = false;
            continue;
        }
        if c == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else {
                cur.push(c);
            }
            continue;
        }
        if c == '\'' || c == '"' {
            quote = Some(c);
            continue;
        }
        if c.is_whitespace() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            continue;
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

fn basename_lower(raw: &str) -> String {
    Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(raw)
        .to_ascii_lowercase()
}

fn is_rm_root_pattern(pat_lower: &str) -> bool {
    let toks: Vec<&str> = pat_lower.split_whitespace().collect();
    toks.first() == Some(&"rm") && toks.iter().any(|t| *t == "/" || *t == "/*")
}

fn is_destructive_rm_root(leaf: &[String]) -> bool {
    let Some(first) = leaf.first() else {
        return false;
    };
    if basename_lower(first) != "rm" {
        return false;
    }
    let mut recursive = false;
    let mut force = false;
    let mut end_of_opts = false;
    let mut targets: Vec<&str> = Vec::new();

    for arg in leaf.iter().skip(1) {
        if !end_of_opts && arg == "--" {
            end_of_opts = true;
            continue;
        }
        if !end_of_opts && arg.starts_with("--") {
            if arg == "--recursive" {
                recursive = true;
            } else if arg == "--force" {
                force = true;
            }
            continue;
        }
        if !end_of_opts && arg.starts_with('-') && arg.len() > 1 {
            for ch in arg[1..].chars() {
                if matches!(ch, 'r' | 'R') {
                    recursive = true;
                } else if ch == 'f' {
                    force = true;
                }
            }
            continue;
        }
        targets.push(arg.as_str());
    }

    if !(recursive && force) {
        return false;
    }

    let home = std::env::var("HOME").ok();
    for raw_target in targets {
        let t = raw_target.trim();
        if t.is_empty() {
            continue;
        }
        let stripped = t.trim_end_matches('/');
        if stripped.is_empty()
            || t == "/"
            || t == "/*"
            || t == "~"
            || t == "~/"
            || t == "~/*"
            || t == "$HOME"
            || t == "${HOME}"
            || t == "$HOME/*"
            || t == "${HOME}/*"
        {
            return true;
        }
        if let Some(ref h) = home {
            let h_clean = h.trim_end_matches('/');
            if stripped == h_clean || t == format!("{h_clean}/*") {
                return true;
            }
        }
    }
    false
}

fn is_mkfs_command(leaf: &[String]) -> bool {
    let Some(first) = leaf.first() else {
        return false;
    };
    let prog = basename_lower(first);
    prog == "mkfs" || prog.starts_with("mkfs.") || prog == "newfs" || prog.starts_with("newfs_")
}

fn is_destructive_dd(leaf: &[String]) -> bool {
    let Some(first) = leaf.first() else {
        return false;
    };
    if basename_lower(first) != "dd" {
        return false;
    }
    let has_zero_or_rand = leaf.iter().skip(1).any(|a| {
        let l = a.to_ascii_lowercase();
        l == "if=/dev/zero" || l == "if=/dev/urandom" || l == "if=/dev/random"
    });
    let writes_device = leaf.iter().skip(1).any(|a| {
        let l = a.to_ascii_lowercase();
        l.starts_with("of=/dev/") && l != "of=/dev/null"
    });
    writes_device || (has_zero_or_rand && !leaf.iter().skip(1).any(|a| a.starts_with("of=")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn orthogonal_sandbox_mode_maps_full_access_to_unsandboxed_with_l2_floor() {
        assert_eq!(
            SandboxMode::from_permission_mode(PermissionMode::Plan, true),
            SandboxMode::ReadOnly
        );
        assert_eq!(
            SandboxMode::from_permission_mode(PermissionMode::Ask, true),
            SandboxMode::WorkspaceWrite
        );
        assert_eq!(
            SandboxMode::from_permission_mode(PermissionMode::AutoEdit, true),
            SandboxMode::WorkspaceWrite
        );
        assert_eq!(
            SandboxMode::from_permission_mode(PermissionMode::FullAccess, true),
            SandboxMode::Unsandboxed
        );
    }

    #[test]
    fn path_policy_honors_allowed_paths_and_unsandboxed_but_keeps_l2_floor() {
        let tmp = TempDir::new_in("/tmp").unwrap();
        let ws = tmp.path().join("ws");
        let allowed = tmp.path().join("extra_repo");
        let outside = tmp.path().join("outside");
        let data_dir = tmp.path().join("nexus_data");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(&allowed).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(&data_dir).unwrap();
        let vault_path = data_dir.join("vault.nxcfg");
        std::fs::write(&vault_path, b"sealed").unwrap();

        let anchor = L2TrustAnchor::from_data_dir(Some(&data_dir));

        // WorkspaceWrite: workspace + allowed_paths + /tmp allowed; outside denied with escalation hint.
        let ww = PathPolicy::new(
            SandboxMode::WorkspaceWrite,
            &ws,
            std::slice::from_ref(&allowed),
            None,
            anchor.clone(),
        );
        assert!(ww.check_write("src/lib.rs").is_ok());
        assert!(ww.check_write(allowed.join("a.rs").to_str().unwrap()).is_ok());
        let l2_err = ww.check_write(vault_path.to_str().unwrap()).unwrap_err();
        assert_eq!(l2_err.code, crate::ERR_L2_FORBIDDEN_HARD_INTERCEPT);
        assert!(!l2_err.escalation_available);

        // Unsandboxed (FullAccess): arbitrary host path allowed, L2 vault & Nexus.app STILL blocked!
        let full = PathPolicy::new(SandboxMode::Unsandboxed, &ws, &[], None, anchor);
        assert!(full.check_read(outside.join("notes.txt").to_str().unwrap()).is_ok());
        assert!(full.check_write(outside.join("notes.txt").to_str().unwrap()).is_ok());
        let vault_w = full.check_write(vault_path.to_str().unwrap()).unwrap_err();
        assert_eq!(vault_w.code, crate::ERR_L2_FORBIDDEN_HARD_INTERCEPT);
        let vault_r = full.check_read(vault_path.to_str().unwrap()).unwrap_err();
        assert_eq!(vault_r.code, crate::ERR_L2_FORBIDDEN_HARD_INTERCEPT);
        let app_w = full
            .check_write("/Applications/Nexus.app/Contents/Info.plist")
            .unwrap_err();
        assert_eq!(app_w.code, crate::ERR_L2_FORBIDDEN_HARD_INTERCEPT);
        if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
            let kc_path = PathBuf::from(home).join("Library/Keychains/login.keychain-db");
            let kc_r = full.check_read(kc_path.to_str().unwrap()).unwrap_err();
            assert_eq!(kc_r.code, crate::ERR_L2_FORBIDDEN_HARD_INTERCEPT);
            let kc_w = full.check_write(kc_path.to_str().unwrap()).unwrap_err();
            assert_eq!(kc_w.code, crate::ERR_L2_FORBIDDEN_HARD_INTERCEPT);
        }
    }

    #[test]
    fn structured_blacklist_blocks_rm_root_without_false_positive_on_tmp_or_rg() {
        let bl = vec![
            "rm -rf /".to_string(),
            "mkfs".to_string(),
            "dd if=/dev/zero".to_string(),
        ];

        // True positives
        assert!(match_structured_command_blacklist(&json!({"command": ["rm", "-rf", "/"]}), &bl).is_some());
        assert!(match_structured_command_blacklist(&json!({"command": "rm -rf /*"}), &bl).is_some());
        assert!(match_structured_command_blacklist(&json!({"command": "sudo rm -fr /"}), &bl).is_some());
        assert!(match_structured_command_blacklist(&json!({"command": ["mkfs.ext4", "/dev/disk2"]}), &bl).is_some());
        assert!(match_structured_command_blacklist(&json!({"command": "dd if=/dev/zero of=/dev/disk2"}), &bl).is_some());

        // False positives that naive substring matching previously broke!
        assert!(match_structured_command_blacklist(&json!({"command": "rm -rf /tmp/nexus_build_123"}), &bl).is_none());
        assert!(match_structured_command_blacklist(&json!({"command": ["rm", "-rf", "/tmp/x"]}), &bl).is_none());
        assert!(match_structured_command_blacklist(&json!({"command": ["rg", "mkfs", "src/"]}), &bl).is_none());
        assert!(match_structured_command_blacklist(&json!({"command": "echo 'dd if=/dev/zero'"}), &bl).is_none());
        assert!(match_structured_command_blacklist(&json!({"command": "dd if=/dev/zero of=/tmp/test.img bs=1m count=1"}), &bl).is_none());
    }

    #[test]
    fn sandbox_escalation_parser_requires_justification() {
        assert!(parse_sandbox_escalation(&json!({"command": "ls"})).unwrap().is_none());
        assert!(
            parse_sandbox_escalation(&json!({
                "command": "podman ps",
                "sandbox_permissions": "require_escalated"
            }))
            .is_err()
        );
        let req = parse_sandbox_escalation(&json!({
            "command": "podman ps",
            "sandbox_permissions": "require_escalated",
            "justification": "Check local Podman VM containers outside Seatbelt."
        }))
        .unwrap()
        .unwrap();
        assert_eq!(req.requested_mode, SandboxMode::Unsandboxed);
        assert!(req.justification.contains("Podman"));
    }
}
