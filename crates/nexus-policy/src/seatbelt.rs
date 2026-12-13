//! `codex-rs`-inspired macOS Seatbelt (`SBPL`) profile compiler.
//!
//! Security guarantees:
//! - Hardcodes `/usr/bin/sandbox-exec` (never consults `$PATH`).
//! - Uses parameterized `-D KEY=VALUE` bindings (`(param "KEY")`) with strict validation
//!   and realpath canonicalization (`/var` -> `/private/var`, `/tmp` -> `/private/tmp`).
//! - Hard-blocks outbound/bind/file access to `nexusd-ui.sock` (`Attack A4/A5` kernel MAC wall).
//! - Hard-blocks `file-read*` / `file-write*` on `vault.nxcfg` and sensitive `$HOME` paths (`~/.ssh`, etc.).
//! - Restricts `file-write*` to `workspace_root` (plus explicit temp dirs) with `require-not`
//!   carve-outs protecting `.git` and `.nexus` against reverse sandbox breakout!

use crate::PolicyError;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

pub const SANDBOX_EXEC_PATH: &str = "/usr/bin/sandbox-exec";

#[derive(Debug, Clone)]
pub struct SeatbeltConfig {
    pub workspace_root: PathBuf,
    pub nexus_data_dir: PathBuf,
    pub ui_socket_path: PathBuf,
    pub agent_socket_path: Option<PathBuf>,
    pub vault_cfg_path: PathBuf,
    pub extra_writable_roots: Vec<PathBuf>,
    pub denied_read_paths: Vec<PathBuf>,
    pub allow_outbound_network: bool,
}

#[derive(Debug, Clone)]
pub struct CompiledSeatbeltInvocation {
    pub executable: PathBuf,
    pub profile: String,
    pub params: BTreeMap<String, String>,
}

impl CompiledSeatbeltInvocation {
    /// Builds the `sandbox-exec` argument vector:
    /// `["-p", "<profile>", "-D", "K=V", ..., "--", program, args...]`
    /// Note: macOS `sandbox-exec` takes `command [args ...]` right after `-D` flags (no `--` needed,
    /// in fact `sandbox-exec` treats `--` or first non-option as command; passing program path directly is safest).
    pub fn build_command(&self, program: impl AsRef<str>, args: &[String]) -> Command {
        let mut cmd = Command::new(&self.executable);
        cmd.arg("-p").arg(&self.profile);
        for (k, v) in &self.params {
            cmd.arg("-D").arg(format!("{k}={v}"));
        }
        cmd.arg(program.as_ref());
        cmd.args(args);
        cmd
    }

    pub fn cli_args_for(&self, program: &str, args: &[String]) -> Vec<String> {
        let mut out = Vec::with_capacity(3 + self.params.len() * 2 + args.len());
        out.push("-p".to_string());
        out.push(self.profile.clone());
        for (k, v) in &self.params {
            out.push("-D".to_string());
            out.push(format!("{k}={v}"));
        }
        out.push(program.to_string());
        out.extend(args.iter().cloned());
        out
    }
}

pub struct SeatbeltCompiler;

impl SeatbeltCompiler {
    /// Compiles a strict `WorkspaceWrite` Seatbelt profile protecting both `.git` and `.nexus`.
    pub fn compile(cfg: &SeatbeltConfig) -> Result<CompiledSeatbeltInvocation, PolicyError> {
        Self::compile_with_options(cfg, true, false)
    }

    /// Compiles a `WorkspaceWrite` Seatbelt profile with configurable `.git` write protection
    /// (`protect_git_dir = false` enables normal `git add/commit/checkout` in developer workspaces
    /// while still hard-blocking `.nexus`, `vault.nxcfg`, `nexusd-ui.sock`, and `NEXUS_DATA_DIR`).
    pub fn compile_workspace(
        cfg: &SeatbeltConfig,
        protect_git_dir: bool,
    ) -> Result<CompiledSeatbeltInvocation, PolicyError> {
        Self::compile_with_options(cfg, protect_git_dir, false)
    }

    /// Compiles a `ReadOnly` Seatbelt profile that blocks all filesystem writes outside `/dev/*`.
    pub fn compile_readonly(cfg: &SeatbeltConfig) -> Result<CompiledSeatbeltInvocation, PolicyError> {
        Self::compile_with_options(cfg, true, true)
    }

    fn compile_with_options(
        cfg: &SeatbeltConfig,
        protect_git_dir: bool,
        read_only: bool,
    ) -> Result<CompiledSeatbeltInvocation, PolicyError> {
        let exec_path = PathBuf::from(SANDBOX_EXEC_PATH);
        if !exec_path.is_file() {
            return Err(PolicyError::SeatbeltError(format!(
                "mandatory macOS Seatbelt binary missing at {SANDBOX_EXEC_PATH}"
            )));
        }

        let ws_root = canonicalize_allowing_missing(&cfg.workspace_root)?;
        let ws_git = ws_root.join(".git");
        let ws_nexus = ws_root.join(".nexus");
        let data_dir = canonicalize_allowing_missing(&cfg.nexus_data_dir)?;
        let ui_sock = canonicalize_allowing_missing(&cfg.ui_socket_path)?;
        let vault_cfg = canonicalize_allowing_missing(&cfg.vault_cfg_path)?;

        let mut params = BTreeMap::new();
        insert_param(&mut params, "WORKSPACE_ROOT", &ws_root)?;
        insert_param(&mut params, "WORKSPACE_GIT_DIR", &ws_git)?;
        insert_param(&mut params, "WORKSPACE_NEXUS_DIR", &ws_nexus)?;
        insert_param(&mut params, "NEXUS_DATA_DIR", &data_dir)?;
        insert_param(&mut params, "UI_SOCKET_PATH", &ui_sock)?;
        insert_param(&mut params, "VAULT_CFG_PATH", &vault_cfg)?;

        let mut extra_write_clauses = String::new();
        if !read_only {
            for (idx, extra) in cfg.extra_writable_roots.iter().enumerate() {
                let canon = canonicalize_allowing_missing(extra)?;
                let key = format!("EXTRA_WRITABLE_{idx}");
                let git_key = format!("EXTRA_WRITABLE_{idx}_GIT");
                let nex_key = format!("EXTRA_WRITABLE_{idx}_NEXUS");
                insert_param(&mut params, &key, &canon)?;
                insert_param(&mut params, &nex_key, &canon.join(".nexus"))?;
                if protect_git_dir {
                    insert_param(&mut params, &git_key, &canon.join(".git"))?;
                    extra_write_clauses.push_str(&format!(
                        "\n    (require-all (subpath (param \"{key}\")) (require-not (subpath (param \"{git_key}\"))) (require-not (subpath (param \"{nex_key}\"))) (require-not (literal (param \"{git_key}\"))) (require-not (literal (param \"{nex_key}\"))))"
                    ));
                } else {
                    extra_write_clauses.push_str(&format!(
                        "\n    (require-all (subpath (param \"{key}\")) (require-not (subpath (param \"{nex_key}\"))) (require-not (literal (param \"{nex_key}\"))))"
                    ));
                }
            }
        }

        let mut denied_read_clauses = String::new();
        // Default sensitive user secret locations in $HOME (.ssh, .aws, .gnupg, Library/Keychains)
        let mut all_denied_reads = cfg.denied_read_paths.clone();
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            all_denied_reads.push(home.join(".ssh"));
            all_denied_reads.push(home.join(".aws"));
            all_denied_reads.push(home.join(".gnupg"));
            all_denied_reads.push(home.join("Library/Keychains"));
        }
        for (idx, p) in all_denied_reads.iter().enumerate() {
            let canon = canonicalize_allowing_missing(p)?;
            let key = format!("DENIED_READ_{idx}");
            insert_param(&mut params, &key, &canon)?;
            denied_read_clauses.push_str(&format!(
                "\n(deny file-read* file-write* (literal (param \"{key}\")) (subpath (param \"{key}\")))"
            ));
        }

        let mut agent_sock_allow = String::new();
        if let Some(agent_sock) = &cfg.agent_socket_path {
            let canon_agent = canonicalize_allowing_missing(agent_sock)?;
            insert_param(&mut params, "AGENT_SOCKET_PATH", &canon_agent)?;
            agent_sock_allow.push_str(
                "\n(allow network-outbound (remote unix-socket (path-literal (param \"AGENT_SOCKET_PATH\"))))"
            );
        }

        let network_section = if cfg.allow_outbound_network {
            format!(
                "(allow network-outbound)\n(allow network-inbound (local ip))\n{agent_sock_allow}\n(deny network-outbound (remote unix-socket (path-literal (param \"UI_SOCKET_PATH\"))))\n(deny network-bind (local unix-socket (path-literal (param \"UI_SOCKET_PATH\"))))"
            )
        } else {
            format!(
                "(deny network*)\n{agent_sock_allow}\n(deny network-outbound (remote unix-socket (path-literal (param \"UI_SOCKET_PATH\"))))\n(deny network-bind (local unix-socket (path-literal (param \"UI_SOCKET_PATH\"))))"
            )
        };

        let workspace_write_clause = if read_only {
            String::new()
        } else if protect_git_dir {
            "\n    (require-all\n        (subpath (param \"WORKSPACE_ROOT\"))\n        (require-not (literal (param \"WORKSPACE_GIT_DIR\")))\n        (require-not (subpath (param \"WORKSPACE_GIT_DIR\")))\n        (require-not (literal (param \"WORKSPACE_NEXUS_DIR\")))\n        (require-not (subpath (param \"WORKSPACE_NEXUS_DIR\"))))".to_string()
        } else {
            "\n    (require-all\n        (subpath (param \"WORKSPACE_ROOT\"))\n        (require-not (literal (param \"WORKSPACE_NEXUS_DIR\")))\n        (require-not (subpath (param \"WORKSPACE_NEXUS_DIR\"))))".to_string()
        };

        let git_deny_lines = if protect_git_dir || read_only {
            "\n    (literal (param \"WORKSPACE_GIT_DIR\"))\n    (subpath (param \"WORKSPACE_GIT_DIR\"))"
        } else {
            ""
        };

        let profile = format!(
            r#"(version 1)
(deny default)

;; Core OS execution, Mach IPC (including trustd & FSEvents), sysctl, signals, and PTY operations
(allow process*)
(allow signal (target same-sandbox))
(allow sysctl-read)
(allow mach-lookup)
(allow ipc-posix*)
(allow pseudo-tty)
(allow file-ioctl)

;; Broad read access for toolchains, system frameworks, and workspace, followed by explicit secret denies
(allow file-read*)
(deny file-read* file-write*
    (literal (param "VAULT_CFG_PATH"))
    (literal (param "UI_SOCKET_PATH"))
    (subpath (param "NEXUS_DATA_DIR"))){denied_read_clauses}

;; Scoped file-write*: ONLY workspace and safe ephemeral device/temp nodes
(allow file-write*
    (literal "/dev/null")
    (literal "/dev/zero")
    (literal "/dev/tty")
    (literal "/dev/dtracehelper")
    (regex #"^/dev/ttys[0-9]+$")
    (regex #"^/dev/pty[a-z0-9]+$"){workspace_write_clause}{extra_write_clauses})

;; Extra defensive belt-and-suspenders write block on .nexus, vault, and UI socket (and .git when protected)
(deny file-write*{git_deny_lines}
    (literal (param "WORKSPACE_NEXUS_DIR"))
    (subpath (param "WORKSPACE_NEXUS_DIR"))
    (literal (param "VAULT_CFG_PATH"))
    (literal (param "UI_SOCKET_PATH")))

;; Network & Unix Domain Socket isolation
{network_section}
"#
        );

        Ok(CompiledSeatbeltInvocation {
            executable: exec_path,
            profile,
            params,
        })
    }
}

fn insert_param(
    params: &mut BTreeMap<String, String>,
    key: &str,
    path: &Path,
) -> Result<(), PolicyError> {
    if key.is_empty()
        || !key
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        return Err(PolicyError::SeatbeltError(format!(
            "invalid Seatbelt parameter key '{key}'"
        )));
    }
    let val = path.to_str().ok_or_else(|| {
        PolicyError::SeatbeltError(format!("non-UTF8 path for Seatbelt parameter {key}"))
    })?;
    if val.contains('\0') || val.contains('\n') || val.contains('\r') {
        return Err(PolicyError::SeatbeltError(format!(
            "control character injection rejected in Seatbelt parameter {key}"
        )));
    }
    params.insert(key.to_string(), val.to_string());
    Ok(())
}

/// Resolves symlinks (`/tmp` -> `/private/tmp`, `/var` -> `/private/var`) even when leaf files
/// (like `nexusd-ui.sock`, `.git`, or `.nexus`) do not exist on disk yet.
pub fn canonicalize_allowing_missing(path: &Path) -> Result<PathBuf, PolicyError> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };

    // Normalize `.` and `..` lexically before locating longest existing prefix
    let mut normalized = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::Prefix(p) => normalized.push(p.as_os_str()),
            Component::RootDir => normalized.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(seg) => normalized.push(seg),
        }
    }

    let mut cur = normalized.as_path();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while !cur.exists() {
        if let Some(name) = cur.file_name() {
            tail.push(name.to_os_string());
        }
        match cur.parent() {
            Some(p) if !p.as_os_str().is_empty() => cur = p,
            _ => break,
        }
    }

    let mut resolved = if cur.exists() {
        std::fs::canonicalize(cur)?
    } else {
        cur.to_path_buf()
    };
    for seg in tail.into_iter().rev() {
        resolved.push(seg);
    }
    Ok(resolved)
}
