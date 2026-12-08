//! macOS `LOCAL_PEERTOKEN` (`audit_token_t`) unforgeable kernel peer authentication,
//! `(pid, start_tvsec, start_tvusec)` ancestry walk, and controlling TTY (`e_tdev`) inspection.

use crate::PolicyError;
use nexus_types::CallerOrigin;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CStr;
use std::os::unix::io::AsRawFd;

const MAX_ANCESTRY_DEPTH: usize = 64;
const NODEV_U32: u32 = u32::MAX;

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct AuditToken {
    pub val: [u32; 8],
}

#[cfg(target_os = "macos")]
#[link(name = "bsm")]
unsafe extern "C" {
    fn audit_token_to_euid(atoken: AuditToken) -> libc::uid_t;
    fn audit_token_to_ruid(atoken: AuditToken) -> libc::uid_t;
    fn audit_token_to_pid(atoken: AuditToken) -> libc::pid_t;
    fn audit_token_to_pidversion(atoken: AuditToken) -> libc::c_int;
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn proc_pidpath_audittoken(
        audittoken: *const AuditToken,
        buffer: *mut libc::c_void,
        buffersize: u32,
    ) -> libc::c_int;
}

/// PID-reuse-immune process incarnation identity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub start_tvsec: u64,
    pub start_tvusec: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessNodeInfo {
    pub identity: ProcessIdentity,
    pub ppid: u32,
    pub uid: u32,
    pub controlling_tty_dev: Option<u32>,
    pub comm: String,
    pub exe_path: Option<String>,
}

/// Unforgeable peer credentials extracted from a Unix Domain Socket connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedPeerCredentials {
    pub pid: u32,
    pub euid: u32,
    pub ruid: u32,
    pub pidversion: i32,
    pub exe_path: Option<String>,
    pub ancestry: Vec<ProcessNodeInfo>,
    pub origin: CallerOrigin,
}

/// Live registry of `nexusd`-spawned Agent subtrees (`nexus-pty-shim`, external MCP servers)
/// and pseudo-terminal device IDs (`e_tdev`).
pub struct AgentProcessRegistry {
    state: RwLock<RegistryState>,
}

#[derive(Default)]
struct RegistryState {
    /// Registered agent root processes indexed by PID -> exact `(start_tvsec, start_tvusec)`
    agent_roots: BTreeMap<u32, ProcessIdentity>,
    /// Controlling TTY `dev_t` numbers allocated by `nexus-pty-shim` for Agent commands
    agent_tty_devs: BTreeSet<u32>,
    /// Optional ephemeral E2E token (`NEXUS_E2E_SESSION_TOKEN`)
    e2e_session_token: Option<String>,
}

impl Default for AgentProcessRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentProcessRegistry {
    pub fn new() -> Self {
        Self {
            state: RwLock::new(RegistryState::default()),
        }
    }

    /// Registers a live child PID (e.g., `nexus-pty-shim` or an external MCP server or bash tool)
    /// as an Agent subtree root, capturing its exact `(pid, start_time)` and controlling TTY.
    pub fn register_agent_root_pid(&self, pid: u32) -> Result<ProcessIdentity, PolicyError> {
        let node = inspect_process_node(pid)?;
        let mut guard = self.state.write();
        guard.agent_roots.insert(pid, node.identity.clone());
        if let Some(tdev) = node.controlling_tty_dev {
            guard.agent_tty_devs.insert(tdev);
        }
        Ok(node.identity)
    }

    /// Explicitly registers a `ProcessIdentity` (useful when start_time was captured at spawn).
    pub fn register_agent_identity(&self, identity: ProcessIdentity) {
        self.state.write().agent_roots.insert(identity.pid, identity);
    }

    /// Registers a PTY slave device ID (`st_rdev` / `e_tdev`) allocated for an Agent terminal.
    pub fn register_agent_tty_dev(&self, tdev: u32) {
        if tdev != 0 && tdev != NODEV_U32 {
            self.state.write().agent_tty_devs.insert(tdev);
        }
    }

    pub fn unregister_agent_root_pid(&self, pid: u32) {
        self.state.write().agent_roots.remove(&pid);
    }

    pub fn set_e2e_session_token(&self, token: Option<String>) {
        self.state.write().e2e_session_token = token;
    }

    /// Inspects a live Unix Domain Socket stream (`tokio::net::UnixStream` or `std::os::unix::net::UnixStream`)
    /// using macOS `LOCAL_PEERTOKEN` (`audit_token_t`) + ancestry chain + `e_tdev`.
    pub fn authenticate_unix_peer<S: AsRawFd>(
        &self,
        stream: &S,
        presented_e2e_token: Option<&str>,
    ) -> Result<VerifiedPeerCredentials, PolicyError> {
        let raw_fd = stream.as_raw_fd();
        let (pid, euid, ruid, pidversion, token_exe_path) = extract_peer_audit_token(raw_fd)?;
        self.classify_peer(pid, euid, ruid, pidversion, token_exe_path, presented_e2e_token)
    }

    /// Classifies an extracted peer identity by walking `(pid -> ppid -> ... -> 1)`.
    pub fn classify_peer(
        &self,
        pid: u32,
        euid: u32,
        ruid: u32,
        pidversion: i32,
        token_exe_path: Option<String>,
        presented_e2e_token: Option<&str>,
    ) -> Result<VerifiedPeerCredentials, PolicyError> {
        let daemon_euid = unsafe { libc::geteuid() };
        if euid != daemon_euid {
            return Ok(VerifiedPeerCredentials {
                pid,
                euid,
                ruid,
                pidversion,
                exe_path: token_exe_path,
                ancestry: Vec::new(),
                origin: CallerOrigin::Untrusted,
            });
        }

        let ancestry = walk_process_ancestry(pid);
        let guard = self.state.read();

        // Check if ANY node in ancestry (from peer itself up to launchd) belongs to an Agent subtree
        // or holds an Agent PTY controlling terminal `e_tdev` or is `nexus-pty-shim`.
        let mut is_agent_descendant = false;
        for node in &ancestry {
            if let Some(registered) = guard.agent_roots.get(&node.identity.pid)
                && registered == &node.identity
            {
                is_agent_descendant = true;
                break;
            }
            if let Some(tdev) = node.controlling_tty_dev
                && guard.agent_tty_devs.contains(&tdev)
            {
                is_agent_descendant = true;
                break;
            }
            if node.comm == "nexus-pty-shim"
                || node
                    .exe_path
                    .as_deref()
                    .is_some_and(|p| p.ends_with("/nexus-pty-shim"))
            {
                is_agent_descendant = true;
                break;
            }
        }

        let origin = if is_agent_descendant {
            // Even if an Agent subprocess stole an E2E token from env, Agent lineage ALWAYS demotes it!
            CallerOrigin::AgentSubprocess
        } else if let (Some(expected), Some(presented)) =
            (guard.e2e_session_token.as_deref(), presented_e2e_token)
            && !expected.is_empty()
            && expected == presented
        {
            CallerOrigin::VerifiedE2eHarness
        } else if ancestry.is_empty() {
            // Peer exited before ancestry could be verified -> fail-closed
            CallerOrigin::Untrusted
        } else {
            CallerOrigin::VerifiedHumanSurface
        };

        let exe_path = token_exe_path.or_else(|| ancestry.first().and_then(|n| n.exe_path.clone()));

        Ok(VerifiedPeerCredentials {
            pid,
            euid,
            ruid,
            pidversion,
            exe_path,
            ancestry,
            origin,
        })
    }
}

#[cfg(target_os = "macos")]
fn extract_peer_audit_token(
    fd: libc::c_int,
) -> Result<(u32, u32, u32, i32, Option<String>), PolicyError> {
    let mut token = AuditToken { val: [0u32; 8] };
    let mut last_err = None;
    let mut pid_raw = 0;

    for attempt in 0..5 {
        token = AuditToken { val: [0u32; 8] };
        let mut len = std::mem::size_of::<AuditToken>() as libc::socklen_t;
        let rc = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_LOCAL,
                libc::LOCAL_PEERTOKEN,
                (&raw mut token).cast::<libc::c_void>(),
                &raw mut len,
            )
        };
        if rc == 0 && len as usize == std::mem::size_of::<AuditToken>() {
            pid_raw = unsafe { audit_token_to_pid(token) };
            if pid_raw > 0 {
                last_err = None;
                break;
            }
            last_err = Some(format!("invalid peer pid {pid_raw} in audit_token_t"));
        } else {
            let err = std::io::Error::last_os_error();
            let transient = matches!(
                err.raw_os_error(),
                Some(libc::EINTR | libc::EAGAIN | libc::ENOTCONN | libc::EINVAL)
            );
            last_err = Some(format!("getsockopt(LOCAL_PEERTOKEN) failed: {err}"));
            if !transient {
                break;
            }
        }
        if attempt < 4 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    if let Some(msg) = last_err {
        return Err(PolicyError::PeerAuthFailed(msg));
    }
    let euid = unsafe { audit_token_to_euid(token) };
    let ruid = unsafe { audit_token_to_ruid(token) };
    let pidversion = unsafe { audit_token_to_pidversion(token) };

    let mut path_buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let path_len = unsafe {
        proc_pidpath_audittoken(
            &raw const token,
            path_buf.as_mut_ptr().cast::<libc::c_void>(),
            path_buf.len() as u32,
        )
    };
    let exe_path = if path_len > 0 {
        String::from_utf8(path_buf[..(path_len as usize)].to_vec()).ok()
    } else {
        None
    };

    Ok((pid_raw as u32, euid, ruid, pidversion, exe_path))
}

#[cfg(target_os = "macos")]
pub fn inspect_process_node(pid: u32) -> Result<ProcessNodeInfo, PolicyError> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let expected_size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    for attempt in 0..5 {
        info = unsafe { std::mem::zeroed() };
        let ret = unsafe {
            libc::proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDTBSDINFO,
                0,
                (&raw mut info).cast::<libc::c_void>(),
                expected_size,
            )
        };
        if ret == expected_size {
            break;
        }
        let err = std::io::Error::last_os_error();
        let transient = matches!(
            err.raw_os_error(),
            Some(libc::EINTR | libc::EAGAIN | libc::EBUSY)
        );
        if !transient || attempt == 4 {
            return Err(PolicyError::PeerAuthFailed(format!(
                "proc_pidinfo(PROC_PIDTBSDINFO, pid={pid}) returned {ret}: {err}"
            )));
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    let comm = unsafe { CStr::from_ptr(info.pbi_comm.as_ptr()) }
        .to_string_lossy()
        .into_owned();

    const PROC_FLAG_CONTROLT: u32 = 0x80;
    let has_ctty = (info.pbi_flags & PROC_FLAG_CONTROLT) != 0
        && info.e_tdev != NODEV_U32
        && info.e_tdev != 0;
    let controlling_tty_dev = has_ctty.then_some(info.e_tdev);

    let mut path_buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let path_len = unsafe {
        libc::proc_pidpath(
            pid as libc::c_int,
            path_buf.as_mut_ptr().cast::<libc::c_void>(),
            path_buf.len() as u32,
        )
    };
    let exe_path = if path_len > 0 {
        String::from_utf8(path_buf[..(path_len as usize)].to_vec()).ok()
    } else {
        None
    };

    Ok(ProcessNodeInfo {
        identity: ProcessIdentity {
            pid: info.pbi_pid,
            start_tvsec: info.pbi_start_tvsec,
            start_tvusec: info.pbi_start_tvusec,
        },
        ppid: info.pbi_ppid,
        uid: info.pbi_uid,
        controlling_tty_dev,
        comm,
        exe_path,
    })
}

pub fn walk_process_ancestry(start_pid: u32) -> Vec<ProcessNodeInfo> {
    let mut chain = Vec::new();
    let mut visited = BTreeSet::new();
    let mut cur = start_pid;
    for _ in 0..MAX_ANCESTRY_DEPTH {
        if cur == 0 || !visited.insert(cur) {
            break;
        }
        let Ok(node) = inspect_process_node(cur) else {
            break;
        };
        let next_ppid = node.ppid;
        chain.push(node);
        if cur == 1 || next_ppid == 0 || next_ppid == cur {
            break;
        }
        cur = next_ppid;
    }
    chain
}
