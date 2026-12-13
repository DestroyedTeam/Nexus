//! External MCP process/connection pool (`ExternalMcpBroker`) with macOS Seatbelt SBPL
//! confinement enforcement, canonical symlink-safe path rendering, minimal sanitized environment
//! injection, background `stderr` ring-buffer draining, stdio JSON-RPC 2.0 client transport,
//! and zero-orphan process-group teardown.

use crate::error::McpError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

/// Maximum `stderr` bytes retained per spawned external MCP server in the non-blocking drain ring.
pub const MAX_STDERR_RING_BYTES: usize = 64 * 1024;
/// Hard per-frame stdout line cap (4 MiB) preventing single-payload OOM crashes of `nexusd`.
pub const MAX_JSONRPC_LINE_BYTES: usize = 4 * 1024 * 1024;

/// Maximum wall-clock wait per newline-delimited stdio JSON-RPC request/response roundtrip.
pub const DEFAULT_JSONRPC_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum number of leaked/unreaped process groups tracked in the bounded orphan audit ring.
const MAX_TRACKED_UNREAPED_ORPHANS: usize = 256;

#[cfg(unix)]
unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

/// Checks whether a Unix PID still exists in the OS process table (`kill(pid, 0) == 0`).
#[cfg(unix)]
pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    // SAFETY: `kill(pid, 0)` performs a standard POSIX existence/permission check without sending a signal.
    let rc = unsafe { kill(pid as i32, 0) };
    if rc == 0 {
        return true;
    }
    let err = std::io::Error::last_os_error();
    err.raw_os_error() == Some(1) // EPERM means alive under another UID; ESRCH (3) means gone.
}

#[cfg(not(unix))]
pub fn is_pid_alive(_pid: u32) -> bool {
    false
}

/// Checks whether any member of a Unix process group `pgid` still exists (`kill(-pgid, 0) == 0`).
#[cfg(unix)]
pub fn is_process_group_alive(pgid: u32) -> bool {
    if pgid == 0 || pgid > i32::MAX as u32 {
        return false;
    }
    // SAFETY: `kill(-pgid, 0)` probes whether any process in process group `pgid` remains alive.
    let rc = unsafe { kill(-(pgid as i32), 0) };
    if rc == 0 {
        return true;
    }
    let err = std::io::Error::last_os_error();
    err.raw_os_error() == Some(1)
}

#[cfg(not(unix))]
pub fn is_process_group_alive(_pgid: u32) -> bool {
    false
}

/// Canonicalizes a path for macOS Seatbelt SBPL matching, resolving symlinks such as `/var` ->
/// `/private/var` and `/tmp` -> `/private/tmp` even when leaf path segments do not yet exist on disk.
pub fn canonicalize_sbpl_path(path: &Path) -> PathBuf {
    let base = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };

    let mut lexical = PathBuf::new();
    for comp in base.components() {
        match comp {
            Component::Prefix(p) => lexical.push(p.as_os_str()),
            Component::RootDir => lexical.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = lexical.pop();
            }
            Component::Normal(seg) => lexical.push(seg),
        }
    }

    let mut probe = lexical.as_path();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(canon_prefix) = std::fs::canonicalize(probe) {
            let mut resolved = canon_prefix;
            for seg in tail.into_iter().rev() {
                resolved.push(seg);
            }
            return rewrite_macos_firmlink_symlinks(resolved);
        }
        if let Some(name) = probe.file_name() {
            tail.push(name.to_os_string());
        }
        match probe.parent() {
            Some(parent) if !parent.as_os_str().is_empty() && parent != probe => {
                probe = parent;
            }
            _ => break,
        }
    }

    rewrite_macos_firmlink_symlinks(lexical)
}

fn rewrite_macos_firmlink_symlinks(path: PathBuf) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        for (alias, real) in [
            ("/var", "/private/var"),
            ("/tmp", "/private/tmp"),
            ("/etc", "/private/etc"),
        ] {
            if let Ok(rest) = path.strip_prefix(alias) {
                return Path::new(real).join(rest);
            }
        }
    }
    path
}

/// Execution mode governing how `ExternalMcpBroker` enforces Seatbelt confinement on child servers.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SeatbeltExecutionMode {
    /// Default on macOS: wraps every external MCP subprocess in `/usr/bin/sandbox-exec -p <sbpl> -- <program> ...`.
    #[cfg_attr(target_os = "macos", default)]
    EnforceSandboxExec,
    /// Explicit test-only fallback for CI/test hosts already running inside a non-nestable outer sandbox (`EPERM`).
    #[cfg_attr(not(target_os = "macos"), default)]
    DirectForAlreadySandboxedTestHost,
}

/// Probes whether the current macOS host process is permitted to invoke `/usr/bin/sandbox-exec`
/// (returns `false` on non-macOS platforms or inside non-nestable outer sandboxes).
pub fn probe_sandbox_exec_available() -> bool {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/sandbox-exec")
            .args(["-p", "(version 1)(allow default)", "--", "/usr/bin/true"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|st| st.success())
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Selects `EnforceSandboxExec` whenever `/usr/bin/sandbox-exec` is available in the test runner,
/// falling back to `DirectForAlreadySandboxedTestHost` only when nested `sandbox-exec` is blocked by an outer sandbox.
pub fn select_test_seatbelt_mode() -> SeatbeltExecutionMode {
    if probe_sandbox_exec_available() {
        SeatbeltExecutionMode::EnforceSandboxExec
    } else {
        SeatbeltExecutionMode::DirectForAlreadySandboxedTestHost
    }
}

/// Seatbelt SBPL confinement specification generated for every external MCP child process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SeatbeltProfileSpec {
    pub allow_network_outbound: bool,
    pub permit_ssh_dir: bool,
    pub allowed_read_paths: Vec<PathBuf>,
    pub allowed_write_paths: Vec<PathBuf>,
}

impl Default for SeatbeltProfileSpec {
    fn default() -> Self {
        Self {
            allow_network_outbound: false,
            permit_ssh_dir: false,
            allowed_read_paths: vec![
                PathBuf::from("/usr"),
                PathBuf::from("/bin"),
                PathBuf::from("/sbin"),
                PathBuf::from("/System"),
                PathBuf::from("/Library"),
            ],
            allowed_write_paths: Vec::new(),
        }
    }
}

impl SeatbeltProfileSpec {
    /// Renders a canonical macOS Seatbelt `(version 1)` SBPL policy including baseline `dyld` read
    /// rules while explicitly denying access to `<nexus_data_dir>/run/nexusd-ui.sock`,
    /// `<nexus_data_dir>/vault.nxcfg`, and `$HOME/.ssh` (unless `permit_ssh_dir` is set).
    pub fn render_sbpl(&self, nexus_data_dir: &Path, user_home_dir: &Path) -> String {
        let canon_data_dir = canonicalize_sbpl_path(nexus_data_dir);
        let canon_home_dir = canonicalize_sbpl_path(user_home_dir);
        let ui_run_sock = canon_data_dir.join("run").join("nexusd-ui.sock");
        let ui_root_sock = canon_data_dir.join("nexusd-ui.sock");
        let agent_run_sock = canon_data_dir.join("run").join("nexusd-agent.sock");
        let agent_root_sock = canon_data_dir.join("nexusd-agent.sock");
        let vault_cfg = canon_data_dir.join("vault.nxcfg");
        let key_anchor_dir = canon_data_dir.join("key_anchor");
        let ext_mcp_cfg = canon_data_dir.join("external_mcp_servers.json");
        let nexus_db = canon_data_dir.join("nexus.db");
        let nexus_db_wal = canon_data_dir.join("nexus.db-wal");
        let nexus_db_shm = canon_data_dir.join("nexus.db-shm");
        let ssh_dir = canon_home_dir.join(".ssh");
        let aws_dir = canon_home_dir.join(".aws");
        let gnupg_dir = canon_home_dir.join(".gnupg");
        let kube_dir = canon_home_dir.join(".kube");

        let mut lines = vec![
            "(version 1)".to_string(),
            "(deny default)".to_string(),
            "(allow process-exec process-fork signal)".to_string(),
            "(allow sysctl-read mach-lookup)".to_string(),
            "(allow file-read-metadata)".to_string(),
            "(allow file-read* (literal \"/\") (literal \"/dev/null\") (literal \"/dev/urandom\") (literal \"/dev/random\") (subpath \"/Library\") (subpath \"/private/var/select\"))".to_string(),
            "(allow file-write-data (literal \"/dev/null\"))".to_string(),
        ];

        for rp in &self.allowed_read_paths {
            let canon_rp = canonicalize_sbpl_path(rp);
            lines.push(format!(
                "(allow file-read* (subpath \"{}\"))",
                escape_sbpl_path(&canon_rp)
            ));
        }
        for wp in &self.allowed_write_paths {
            let canon_wp = canonicalize_sbpl_path(wp);
            lines.push(format!(
                "(allow file-read* file-write* (subpath \"{}\"))",
                escape_sbpl_path(&canon_wp)
            ));
        }

        if self.allow_network_outbound {
            lines.push("(allow network-outbound)".to_string());
        } else {
            lines.push("(deny network-outbound)".to_string());
        }

        // Non-bypassable explicit deny rules placed after broad allow rules so Seatbelt's
        // last-matching literal/subpath/regex deny blocks privileged daemon & vault assets.
        lines.push(format!(
            "(deny file-read* file-write* network-outbound (literal \"{}\") (literal \"{}\") (regex #\".*/nexusd-ui\\.sock$\"))",
            escape_sbpl_path(&ui_run_sock),
            escape_sbpl_path(&ui_root_sock),
        ));
        lines.push(format!(
            "(deny file-read* file-write* network-outbound (literal \"{}\") (literal \"{}\") (regex #\".*/nexusd-agent\\.sock$\"))",
            escape_sbpl_path(&agent_run_sock),
            escape_sbpl_path(&agent_root_sock),
        ));
        lines.push(format!(
            "(deny file-read* file-write* (literal \"{}\") (subpath \"{}\") (literal \"{}\") (literal \"{}\") (literal \"{}\") (literal \"{}\") (regex #\".*/vault\\.nxcfg$\"))",
            escape_sbpl_path(&vault_cfg),
            escape_sbpl_path(&key_anchor_dir),
            escape_sbpl_path(&ext_mcp_cfg),
            escape_sbpl_path(&nexus_db),
            escape_sbpl_path(&nexus_db_wal),
            escape_sbpl_path(&nexus_db_shm),
        ));
        if !self.permit_ssh_dir {
            lines.push(format!(
                "(deny file-read* file-write* (subpath \"{}\"))",
                escape_sbpl_path(&ssh_dir),
            ));
        }
        lines.push(format!(
            "(deny file-read* file-write* (subpath \"{}\") (subpath \"{}\") (subpath \"{}\"))",
            escape_sbpl_path(&aws_dir),
            escape_sbpl_path(&gnupg_dir),
            escape_sbpl_path(&kube_dir),
        ));

        lines.join("\n")
    }
}

fn escape_sbpl_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

fn is_safe_executable_read_dir(dir: &Path, user_home_dir: &Path) -> bool {
    let canon = canonicalize_sbpl_path(dir);
    let canon_home = canonicalize_sbpl_path(user_home_dir);
    if canon == canon_home {
        return false;
    }
    let s = canon.to_string_lossy();
    !matches!(
        s.as_ref(),
        "" | "/" | "/Users" | "/home" | "/private" | "/var" | "/private/var" | "/opt" | "/usr" | "/System" | "/Library"
    )
}

/// Resolves an external MCP command (either an explicit path or a bare command name searched on
/// `env_path`, host `PATH`, and `<user_home_dir>/.local/bin`) and returns its symlink parent dir
/// plus the canonicalized real binary's parent and grandparent directories (e.g.,
/// `~/.codegraph/versions/v1.6.0/bin` and `~/.codegraph/versions/v1.6.0`) so macOS Seatbelt can
/// execute symlinked versioned binaries without relaxing any deny rules.
pub fn resolve_program_seatbelt_read_paths(
    program: &str,
    env_path: Option<&str>,
    user_home_dir: &Path,
) -> Vec<PathBuf> {
    let trimmed = program.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let candidate: Option<PathBuf> = if trimmed.contains('/')
        || trimmed.contains(std::path::MAIN_SEPARATOR)
    {
        let p = PathBuf::from(trimmed);
        if p.exists() || p.symlink_metadata().is_ok() {
            Some(p)
        } else {
            None
        }
    } else {
        let mut search_dirs: Vec<PathBuf> = Vec::new();
        if let Some(ep) = env_path {
            search_dirs.extend(std::env::split_paths(ep));
        }
        if let Some(host_path) = std::env::var_os("PATH") {
            search_dirs.extend(std::env::split_paths(&host_path));
        }
        search_dirs.push(user_home_dir.join(".local/bin"));
        search_dirs
            .into_iter()
            .map(|d| d.join(trimmed))
            .find(|p| p.is_file())
    };

    let Some(bin_path) = candidate else {
        return Vec::new();
    };

    let mut out: Vec<PathBuf> = Vec::new();
    let mut push_if_safe = |dir: &Path| {
        if is_safe_executable_read_dir(dir, user_home_dir) {
            let canon = canonicalize_sbpl_path(dir);
            if !out.iter().any(|existing| existing == &canon) {
                out.push(canon);
            }
        }
    };

    if let Some(sym_parent) = bin_path.parent()
        && !sym_parent.as_os_str().is_empty()
    {
        push_if_safe(sym_parent);
    }

    if let Ok(canon_bin) = std::fs::canonicalize(&bin_path)
        && let Some(real_parent) = canon_bin.parent()
    {
        push_if_safe(real_parent);
        if let Some(grandparent) = real_parent.parent() {
            push_if_safe(grandparent);
        }
    }

    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalMcpSpawnSpec {
    pub server_id: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<PathBuf>,
    #[serde(default)]
    pub allowed_env: BTreeMap<String, String>,
    #[serde(default)]
    pub seatbelt: SeatbeltProfileSpec,
}

/// Builds the exact OS program and argv vector for `mode`, wrapping in `/usr/bin/sandbox-exec -p <sbpl> -- <program> ...`
/// whenever `SeatbeltExecutionMode::EnforceSandboxExec` is active.
pub fn build_spawn_command_line(
    mode: SeatbeltExecutionMode,
    sbpl: &str,
    spec: &ExternalMcpSpawnSpec,
) -> (String, Vec<String>) {
    match mode {
        SeatbeltExecutionMode::EnforceSandboxExec => {
            let mut argv = Vec::with_capacity(3 + 1 + spec.args.len());
            argv.push("-p".to_string());
            argv.push(sbpl.to_string());
            argv.push("--".to_string());
            argv.push(spec.program.clone());
            argv.extend(spec.args.iter().cloned());
            ("/usr/bin/sandbox-exec".to_string(), argv)
        }
        SeatbeltExecutionMode::DirectForAlreadySandboxedTestHost => {
            (spec.program.clone(), spec.args.clone())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnedMcpServerInfo {
    pub server_id: String,
    pub pid: u32,
    pub process_group_id: u32,
    pub execution_mode: SeatbeltExecutionMode,
    pub effective_program: String,
    pub effective_args: Vec<String>,
    pub sanitized_env_keys: Vec<String>,
    pub seatbelt_sbpl: String,
}

/// Live health snapshot for one managed external MCP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerHealth {
    pub server_id: String,
    pub pid: u32,
    pub process_group_id: u32,
    pub alive: bool,
    pub stderr_tail: String,
}

#[derive(Default)]
struct BoundedStderrRing {
    bytes: VecDeque<u8>,
}

impl BoundedStderrRing {
    fn push_chunk(&mut self, chunk: &[u8]) {
        if chunk.len() >= MAX_STDERR_RING_BYTES {
            self.bytes.clear();
            let tail = &chunk[chunk.len() - MAX_STDERR_RING_BYTES..];
            self.bytes.extend(tail.iter().copied());
            return;
        }
        let overflow = (self.bytes.len() + chunk.len()).saturating_sub(MAX_STDERR_RING_BYTES);
        if overflow > 0 {
            drop(self.bytes.drain(..overflow));
        }
        self.bytes.extend(chunk.iter().copied());
    }

    fn snapshot_lossy(&self) -> String {
        let contiguous: Vec<u8> = self.bytes.iter().copied().collect();
        String::from_utf8_lossy(&contiguous).into_owned()
    }
}

async fn read_bounded_line<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> std::io::Result<usize> {
    let mut total = 0usize;
    loop {
        let buf = reader.fill_buf().await?;
        if buf.is_empty() {
            return Ok(total);
        }
        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if total.saturating_add(take) > max_bytes {
                reader.consume(take);
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("JSON-RPC stdout line exceeded maximum frame limit ({max_bytes} bytes)"),
                ));
            }
            out.extend_from_slice(&buf[..take]);
            reader.consume(take);
            total += take;
            return Ok(total);
        }
        let len = buf.len();
        if total.saturating_add(len) > max_bytes {
            reader.consume(len);
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("JSON-RPC stdout line exceeded maximum frame limit ({max_bytes} bytes)"),
            ));
        }
        out.extend_from_slice(buf);
        reader.consume(len);
        total += len;
    }
}

fn spawn_stderr_drain_task(
    mut stderr: ChildStderr,
    ring: Arc<parking_lot::Mutex<BoundedStderrRing>>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut buf = [0u8; 4096];
        loop {
            match stderr.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    ring.lock().push_chunk(&buf[..n]);
                }
            }
        }
    })
}

struct ChildRpcTransport {
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_request_id: u64,
}

struct ManagedChild {
    info: SpawnedMcpServerInfo,
    child: Child,
    transport: Arc<Mutex<ChildRpcTransport>>,
    stderr_ring: Arc<parking_lot::Mutex<BoundedStderrRing>>,
    stderr_task: JoinHandle<()>,
    /// Set whenever a server-initiated `notifications/tools/list_changed` frame is drained during
    /// any `call_jsonrpc` roundtrip; consumed via `take_tools_list_changed` to trigger live refresh.
    tools_list_changed: Arc<AtomicBool>,
}

/// Builds a minimal sanitized environment map for external MCP subprocesses, stripping ambient
/// host secrets, `DYLD_*` / `LD_*` library injection vars, and internal `NEXUS_E2E_*` tokens.
pub fn build_sanitized_environment(
    explicit_env: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, McpError> {
    let mut env_out = BTreeMap::new();
    env_out.insert(
        "PATH".to_string(),
        "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin".to_string(),
    );
    env_out.insert("LANG".to_string(), "en_US.UTF-8".to_string());
    if let Ok(tmpdir) = std::env::var("TMPDIR") {
        let canon_tmp = canonicalize_sbpl_path(Path::new(&tmpdir));
        env_out.insert("TMPDIR".to_string(), canon_tmp.to_string_lossy().into_owned());
    }

    for (key, val) in explicit_env {
        let upper = key.to_ascii_uppercase();
        if upper.starts_with("DYLD_")
            || upper.starts_with("LD_")
            || matches!(
                upper.as_str(),
                "NEXUS_E2E_SESSION_TOKEN"
                    | "NEXUS_UI_SOCK"
                    | "NEXUS_AGENT_SOCK"
                    | "NODE_OPTIONS"
                    | "PYTHONSTARTUP"
                    | "PYTHONPATH"
                    | "RUBYOPT"
                    | "PERL5OPT"
                    | "BASH_ENV"
                    | "ENV"
                    | "GIT_SSH_COMMAND"
                    | "HTTP_PROXY"
                    | "HTTPS_PROXY"
                    | "ALL_PROXY"
            )
        {
            return Err(McpError::BrokerError(format!(
                "forbidden environment variable '{key}' rejected by ExternalMcpBroker"
            )));
        }
        env_out.insert(key.clone(), val.clone());
    }

    Ok(env_out)
}

pub struct ExternalMcpBroker {
    nexus_data_dir: PathBuf,
    user_home_dir: PathBuf,
    execution_mode: SeatbeltExecutionMode,
    active: Mutex<BTreeMap<String, ManagedChild>>,
    unreaped_orphans: Mutex<VecDeque<(u32, u32)>>,
}

impl ExternalMcpBroker {
    pub fn new(nexus_data_dir: impl Into<PathBuf>, user_home_dir: impl Into<PathBuf>) -> Self {
        Self::with_execution_mode(
            nexus_data_dir,
            user_home_dir,
            SeatbeltExecutionMode::default(),
        )
    }

    pub fn with_execution_mode(
        nexus_data_dir: impl Into<PathBuf>,
        user_home_dir: impl Into<PathBuf>,
        execution_mode: SeatbeltExecutionMode,
    ) -> Self {
        Self {
            nexus_data_dir: nexus_data_dir.into(),
            user_home_dir: user_home_dir.into(),
            execution_mode,
            active: Mutex::new(BTreeMap::new()),
            unreaped_orphans: Mutex::new(VecDeque::new()),
        }
    }

    pub fn execution_mode(&self) -> SeatbeltExecutionMode {
        self.execution_mode
    }

    /// Spawns an external MCP server inside its own isolated process group (`pgid == pid`),
    /// enforcing Seatbelt via `/usr/bin/sandbox-exec` (unless `DirectForAlreadySandboxedTestHost`
    /// is explicitly configured), clearing inherited environment variables, and continuously
    /// draining `stderr` into a bounded 64 KiB ring buffer so verbose logs never deadlock stdio.
    /// If an instance with the same `server_id` already exists, stops and reaps it cleanly first.
    pub async fn spawn_server(
        &self,
        mut spec: ExternalMcpSpawnSpec,
    ) -> Result<SpawnedMcpServerInfo, McpError> {
        // Stop and reap any previous instance with the same server_id before respawning so a
        // prior crashed/half-initialized handle never deadlocks retries with "is already running".
        let previous = {
            let mut guard = self.active.lock().await;
            guard.remove(&spec.server_id)
        };
        if let Some(mut old) = previous {
            let survived = terminate_and_reap(&mut old).await;
            if survived {
                record_unreaped_orphan(
                    &mut *self.unreaped_orphans.lock().await,
                    old.info.pid,
                    old.info.process_group_id,
                );
            }
        }

        let mut sanitized_env = build_sanitized_environment(&spec.allowed_env)?;
        let extra_read_paths = resolve_program_seatbelt_read_paths(
            &spec.program,
            sanitized_env.get("PATH").map(String::as_str),
            &self.user_home_dir,
        );
        for dir in &extra_read_paths {
            if !spec
                .seatbelt
                .allowed_read_paths
                .iter()
                .any(|p| canonicalize_sbpl_path(p) == *dir)
            {
                spec.seatbelt.allowed_read_paths.push(dir.clone());
            }
        }
        // If the command is a bare executable name resolved via host PATH / ~/.local/bin, ensure
        // its parent directory is visible on the sanitized PATH when caller did not override PATH.
        if !spec.allowed_env.contains_key("PATH")
            && !spec.program.contains('/')
            && !spec.program.contains(std::path::MAIN_SEPARATOR)
            && let Some(first_dir) = extra_read_paths.first()
            && let Some(cur_path) = sanitized_env.get_mut("PATH")
        {
            let dir_str = first_dir.to_string_lossy();
            if !cur_path.split(':').any(|seg| seg == dir_str.as_ref()) {
                cur_path.push(':');
                cur_path.push_str(&dir_str);
            }
        }

        let sbpl = spec
            .seatbelt
            .render_sbpl(&self.nexus_data_dir, &self.user_home_dir);

        let (effective_program, effective_args) =
            build_spawn_command_line(self.execution_mode, &sbpl, &spec);

        let mut cmd = Command::new(&effective_program);
        cmd.args(&effective_args)
            .env_clear()
            .envs(&sanitized_env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if let Some(cwd) = &spec.cwd {
            cmd.current_dir(cwd);
        }

        #[cfg(unix)]
        {
            // Isolate the external MCP server and any grandchild workers into their own PGID.
            cmd.process_group(0);
        }

        let mut child = cmd.spawn().map_err(|e| {
            McpError::BrokerError(format!(
                "failed to spawn external MCP server '{}' ('{}'): {e}",
                spec.server_id, effective_program
            ))
        })?;

        let pid = match child.id() {
            Some(pid) => pid,
            None => {
                let _ = child.start_kill();
                let _ = child.wait().await;
                return Err(McpError::BrokerError(format!(
                    "spawned external MCP server '{}' exited without PID",
                    spec.server_id
                )));
            }
        };

        let (stdin, stdout, stderr) = match (
            child.stdin.take(),
            child.stdout.take(),
            child.stderr.take(),
        ) {
            (Some(stdin), Some(stdout), Some(stderr)) => (stdin, stdout, stderr),
            _ => {
                let _ = child.start_kill();
                let _ = child.wait().await;
                return Err(McpError::BrokerError(format!(
                    "external MCP server '{}' missing piped stdio handles",
                    spec.server_id
                )));
            }
        };

        let stderr_ring = Arc::new(parking_lot::Mutex::new(BoundedStderrRing::default()));
        let stderr_task = spawn_stderr_drain_task(stderr, stderr_ring.clone());
        let transport = Arc::new(Mutex::new(ChildRpcTransport {
            stdin,
            stdout: BufReader::new(stdout),
            next_request_id: 1,
        }));

        let info = SpawnedMcpServerInfo {
            server_id: spec.server_id.clone(),
            pid,
            process_group_id: pid,
            execution_mode: self.execution_mode,
            effective_program,
            effective_args,
            sanitized_env_keys: sanitized_env.keys().cloned().collect(),
            seatbelt_sbpl: sbpl,
        };

        let mut guard = self.active.lock().await;
        if let Some(mut racer) = guard.insert(
            spec.server_id,
            ManagedChild {
                info: info.clone(),
                child,
                transport,
                stderr_ring,
                stderr_task,
                tools_list_changed: Arc::new(AtomicBool::new(false)),
            },
        ) {
            drop(guard);
            let survived = terminate_and_reap(&mut racer).await;
            if survived {
                record_unreaped_orphan(
                    &mut *self.unreaped_orphans.lock().await,
                    racer.info.pid,
                    racer.info.process_group_id,
                );
            }
        }
        Ok(info)
    }

    /// Executes a newline-delimited MCP JSON-RPC 2.0 request/response roundtrip over the
    /// external server's `stdin`/`stdout` pipes while ignoring asynchronous server notifications.
    pub async fn call_jsonrpc(
        &self,
        server_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, McpError> {
        if method.trim().is_empty() || method.contains('\n') || method.contains('\r') {
            return Err(McpError::BrokerError(
                "JSON-RPC method name must be non-empty and single-line".to_string(),
            ));
        }

        let (transport, stderr_ring, tools_list_changed) = {
            let guard = self.active.lock().await;
            let managed = guard
                .get(server_id)
                .ok_or_else(|| McpError::ServerNotFound(server_id.to_string()))?;
            (
                managed.transport.clone(),
                managed.stderr_ring.clone(),
                managed.tools_list_changed.clone(),
            )
        };

        tokio::time::timeout(DEFAULT_JSONRPC_TIMEOUT, async move {
            let mut rpc = transport.lock().await;
            let request_id = rpc.next_request_id;
            rpc.next_request_id = rpc.next_request_id.wrapping_add(1).max(1);

            let wire_line = serde_json::to_string(&json!({
                "jsonrpc": "2.0",
                "id": request_id,
                "method": method,
                "params": params,
            }))?;

            rpc.stdin
                .write_all(wire_line.as_bytes())
                .await
                .map_err(|e| {
                    let stderr_tail = stderr_ring.lock().snapshot_lossy();
                    McpError::BrokerError(format!(
                        "failed writing JSON-RPC '{method}' to '{server_id}': {e} (stderr: {stderr_tail})"
                    ))
                })?;
            rpc.stdin.write_all(b"\n").await.map_err(|e| {
                McpError::BrokerError(format!(
                    "failed writing JSON-RPC newline to '{server_id}': {e}"
                ))
            })?;
            rpc.stdin.flush().await.map_err(|e| {
                McpError::BrokerError(format!(
                    "failed flushing JSON-RPC stdin to '{server_id}': {e}"
                ))
            })?;

            let mut raw_line = Vec::with_capacity(4096);
            loop {
                raw_line.clear();
                let n = read_bounded_line(&mut rpc.stdout, &mut raw_line, MAX_JSONRPC_LINE_BYTES)
                    .await
                    .map_err(|e| {
                        McpError::BrokerError(format!(
                            "failed reading JSON-RPC stdout from '{server_id}': {e}"
                        ))
                    })?;
                if n == 0 {
                    let stderr_tail = stderr_ring.lock().snapshot_lossy();
                    return Err(McpError::BrokerError(format!(
                        "external MCP server '{server_id}' closed stdout before replying to '{method}' (stderr: {stderr_tail})"
                    )));
                }
                let line_str = std::str::from_utf8(&raw_line).map_err(|e| {
                    McpError::BrokerError(format!(
                        "non-UTF-8 JSON-RPC frame from '{server_id}': {e}"
                    ))
                })?;
                let trimmed = line_str.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let envelope: Value = serde_json::from_str(trimmed).map_err(|e| {
                    McpError::BrokerError(format!(
                        "invalid JSON-RPC frame from '{server_id}': {e}"
                    ))
                })?;

                // Skip server-initiated JSON-RPC notifications (messages with `method` and no `id`),
                // but record `notifications/tools/list_changed` so callers can trigger live refresh.
                let Some(resp_id_val) = envelope.get("id") else {
                    if let Some(method) = envelope.get("method").and_then(Value::as_str) {
                        if method == "notifications/tools/list_changed" {
                            tools_list_changed.store(true, Ordering::SeqCst);
                        }
                        continue;
                    }
                    return Err(McpError::BrokerError(format!(
                        "malformed JSON-RPC response missing 'id' from '{server_id}'"
                    )));
                };
                if resp_id_val.is_null() && envelope.get("method").is_some() {
                    if envelope.get("method").and_then(Value::as_str)
                        == Some("notifications/tools/list_changed")
                    {
                        tools_list_changed.store(true, Ordering::SeqCst);
                    }
                    continue;
                }
                if resp_id_val.as_u64() != Some(request_id) {
                    continue;
                }

                if let Some(err_obj) = envelope.get("error")
                    && !err_obj.is_null()
                {
                    return Err(McpError::BrokerError(format!(
                        "JSON-RPC error from '{server_id}' on '{method}': {err_obj}"
                    )));
                }

                return Ok(envelope.get("result").cloned().unwrap_or(Value::Null));
            }
        })
        .await
        .map_err(|_| {
            McpError::BrokerError(format!(
                "JSON-RPC request '{method}' to external MCP server '{server_id}' timed out after {:?}",
                DEFAULT_JSONRPC_TIMEOUT
            ))
        })?
    }

    /// Atomically reads-and-clears the `notifications/tools/list_changed` flag for `server_id`,
    /// returning `true` exactly once per received notification so callers can refresh tool lists.
    pub async fn take_tools_list_changed(&self, server_id: &str) -> bool {
        let flag = {
            let guard = self.active.lock().await;
            let Some(managed) = guard.get(server_id) else {
                return false;
            };
            managed.tools_list_changed.clone()
        };
        flag.swap(false, Ordering::SeqCst)
    }

    /// Returns a UTF-8 lossy snapshot of the most recent `<= 64 KiB` drained from `server_id`'s `stderr`.
    pub async fn recent_stderr(&self, server_id: &str) -> Result<String, McpError> {
        let ring = {
            let guard = self.active.lock().await;
            let managed = guard
                .get(server_id)
                .ok_or_else(|| McpError::ServerNotFound(server_id.to_string()))?;
            managed.stderr_ring.clone()
        };
        Ok(ring.lock().snapshot_lossy())
    }

    pub async fn active_servers(&self) -> Vec<SpawnedMcpServerInfo> {
        self.active
            .lock()
            .await
            .values()
            .map(|m| m.info.clone())
            .collect()
    }

    /// Terminates an external MCP server's entire process group (`SIGKILL` to `-pgid` and `pid`),
    /// awaits child reaping so no zombie remains, and verifies zero surviving process-group orphans.
    pub async fn uninstall(&self, server_id: &str) -> Result<bool, McpError> {
        let removed = self.active.lock().await.remove(server_id);
        let Some(mut managed) = removed else {
            return Ok(false);
        };
        let survived = terminate_and_reap(&mut managed).await;
        if survived {
            record_unreaped_orphan(
                &mut *self.unreaped_orphans.lock().await,
                managed.info.pid,
                managed.info.process_group_id,
            );
        }
        Ok(true)
    }

    /// Returns a live health snapshot for a managed external MCP server (PID liveness + stderr tail).
    pub async fn health(&self, server_id: &str) -> Result<McpServerHealth, McpError> {
        let info = self
            .active_servers()
            .await
            .into_iter()
            .find(|s| s.server_id == server_id)
            .ok_or_else(|| McpError::ServerNotFound(server_id.to_string()))?;
        let alive = is_pid_alive(info.pid);
        let stderr_tail = self.recent_stderr(server_id).await.unwrap_or_default();
        Ok(McpServerHealth {
            server_id: server_id.to_string(),
            pid: info.pid,
            process_group_id: info.process_group_id,
            alive,
            stderr_tail,
        })
    }

    /// Restarts a managed external MCP server: tears down any running instance, then respawns
    /// using `spec` (its `server_id` is forced to `server_id` for consistency).
    pub async fn restart(
        &self,
        server_id: &str,
        mut spec: ExternalMcpSpawnSpec,
    ) -> Result<SpawnedMcpServerInfo, McpError> {
        spec.server_id = server_id.to_string();
        self.uninstall(server_id).await?;
        self.spawn_server(spec).await
    }

    pub async fn shutdown_all(&self) -> Result<usize, McpError> {
        let drained: Vec<ManagedChild> = {
            let mut guard = self.active.lock().await;
            let keys: Vec<String> = guard.keys().cloned().collect();
            keys.into_iter().filter_map(|k| guard.remove(&k)).collect()
        };
        let count = drained.len();
        let mut orphans = self.unreaped_orphans.lock().await;
        for mut managed in drained {
            if terminate_and_reap(&mut managed).await {
                record_unreaped_orphan(
                    &mut orphans,
                    managed.info.pid,
                    managed.info.process_group_id,
                );
            }
        }
        Ok(count)
    }

    /// Returns the number of leaked/orphaned processes across both exited active children whose
    /// process groups still have live grandchildren and any post-uninstall unreaped survivors,
    /// without retaining dead PIDs that could suffer OS PID wrap-around.
    pub async fn orphan_process_count(&self) -> usize {
        let mut active_group_orphans = 0usize;
        {
            let mut active = self.active.lock().await;
            for managed in active.values_mut() {
                if let Ok(Some(_status)) = managed.child.try_wait()
                    && is_process_group_alive(managed.info.process_group_id)
                {
                    active_group_orphans += 1;
                }
            }
        }

        let mut unreaped = self.unreaped_orphans.lock().await;
        unreaped.retain(|&(pid, pgid)| is_pid_alive(pid) || is_process_group_alive(pgid));
        active_group_orphans + unreaped.len()
    }
}

fn record_unreaped_orphan(
    ring: &mut VecDeque<(u32, u32)>,
    pid: u32,
    pgid: u32,
) {
    ring.retain(|&(p, g)| is_pid_alive(p) || is_process_group_alive(g));
    if ring.iter().any(|&(p, g)| p == pid && g == pgid) {
        return;
    }
    if ring.len() >= MAX_TRACKED_UNREAPED_ORPHANS {
        ring.pop_front();
    }
    ring.push_back((pid, pgid));
}

async fn terminate_and_reap(managed: &mut ManagedChild) -> bool {
    let pid = managed.info.pid;
    let pgid = managed.info.process_group_id;
    #[cfg(unix)]
    if pgid > 0 && pgid <= i32::MAX as u32 {
        // SAFETY: Sending SIGKILL (9) to the negative process group ID kills both the MCP leader
        // and any forked helper children in that isolated process group.
        unsafe {
            let _ = kill(-(pgid as i32), 9);
            let _ = kill(pid as i32, 9);
        }
    }
    let _ = managed.child.start_kill();
    let _ = managed.child.wait().await;
    managed.stderr_task.abort();
    let _ = (&mut managed.stderr_task).await;
    is_pid_alive(pid) || is_process_group_alive(pgid)
}

impl Drop for ExternalMcpBroker {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.active.try_lock() {
            for (_, mut managed) in std::mem::take(&mut *guard) {
                #[cfg(unix)]
                {
                    let pid = managed.info.pid;
                    let pgid = managed.info.process_group_id;
                    if pgid > 0 && pgid <= i32::MAX as u32 {
                        // SAFETY: Sending SIGKILL to `-pgid` and `pid` tears down the isolated process group.
                        unsafe {
                            let _ = kill(-(pgid as i32), 9);
                            let _ = kill(pid as i32, 9);
                        }
                    }
                }
                let _ = managed.child.start_kill();
                let _ = managed.child.try_wait();
                managed.stderr_task.abort();
            }
        }
    }
}
