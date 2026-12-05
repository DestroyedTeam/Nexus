//! On-demand `nexusd` launcher using macOS `flock(LOCK_EX | LOCK_NB)` startup lock,
//! `kqueue(EVFILT_VNODE)` socket readiness notification, and `statfs` APFS verification.

use nexus_types::APP_NAMESPACE;
use serde::{Deserialize, Serialize};
use std::ffi::{CStr, CString};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::TransportError;

pub const MACOS_SUN_PATH_LIMIT: usize = 104;

#[derive(Debug, Clone)]
pub struct SpawnOptions {
    pub auto_spawn: bool,
    pub daemon_bin: Option<PathBuf>,
    pub startup_timeout: Duration,
}

impl Default for SpawnOptions {
    fn default() -> Self {
        Self {
            auto_spawn: true,
            daemon_bin: std::env::var_os("NEXUSD_BIN").map(PathBuf::from),
            startup_timeout: Duration::from_millis(3_000),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsHealthReport {
    pub checked_path: String,
    pub fs_type: String,
    pub is_local: bool,
    pub is_apfs: bool,
}

pub fn default_app_support_dir() -> PathBuf {
    if let Some(override_dir) = std::env::var_os("NEXUS_APP_SUPPORT_DIR") {
        return PathBuf::from(override_dir);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join("Library")
        .join("Application Support")
        .join(APP_NAMESPACE)
}

pub fn default_ui_socket_path() -> PathBuf {
    if let Some(sock) = std::env::var_os("NEXUS_UI_SOCKET") {
        return PathBuf::from(sock);
    }
    default_app_support_dir().join("run").join("nexusd-ui.sock")
}

pub fn default_agent_socket_path() -> PathBuf {
    if let Some(sock) = std::env::var_os("NEXUS_AGENT_SOCKET")
        && !sock.is_empty()
    {
        return PathBuf::from(sock);
    }
    if let Some(ui_sock) = std::env::var_os("NEXUS_UI_SOCKET")
        && !ui_sock.is_empty()
    {
        let p = PathBuf::from(ui_sock);
        if let Some(parent) = p.parent()
            && !parent.as_os_str().is_empty()
        {
            return parent.join("nexusd-agent.sock");
        }
    }
    default_app_support_dir()
        .join("run")
        .join("nexusd-agent.sock")
}

pub fn normalized_parent_dir(socket_path: &Path) -> &Path {
    match socket_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

pub fn startup_lock_path_for(socket_path: &Path) -> PathBuf {
    normalized_parent_dir(socket_path).join("nexusd.start.lock")
}

pub fn validate_uds_socket_path(socket_path: &Path) -> Result<(), TransportError> {
    let byte_len = socket_path.as_os_str().as_bytes().len();
    if byte_len == 0 || byte_len >= MACOS_SUN_PATH_LIMIT {
        return Err(TransportError::SocketUnavailable {
            path: socket_path.display().to_string(),
            hint: format!(
                "Unix Domain Socket path length ({byte_len} bytes) must be 1..{} bytes",
                MACOS_SUN_PATH_LIMIT - 1
            ),
        });
    }
    if let Ok(meta) = std::fs::symlink_metadata(socket_path)
        && !meta.file_type().is_socket()
    {
        return Err(TransportError::SocketUnavailable {
            path: socket_path.display().to_string(),
            hint: "target path exists and is NOT a Unix Domain Socket; refusing to touch or overwrite".to_string(),
        });
    }
    Ok(())
}

/// Inspects the underlying filesystem via `statfs` to ensure Nexus runs on local APFS storage.
pub fn inspect_filesystem(path: &Path) -> Result<FsHealthReport, TransportError> {
    let mut probe = if path.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        path.to_path_buf()
    };
    while !probe.exists() {
        if !probe.pop() || probe.as_os_str().is_empty() {
            probe = PathBuf::from("/");
            break;
        }
    }

    #[cfg(target_os = "macos")]
    {
        let c_path = CString::new(probe.as_os_str().as_bytes())
            .map_err(|e| TransportError::Io(io::Error::new(io::ErrorKind::InvalidInput, e)))?;
        let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statfs(c_path.as_ptr(), &mut stat) };
        if rc != 0 {
            return Err(TransportError::Io(io::Error::last_os_error()));
        }
        let fs_type = unsafe { CStr::from_ptr(stat.f_fstypename.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        let is_local = (stat.f_flags & (libc::MNT_LOCAL as u32)) != 0;
        let is_apfs = fs_type.eq_ignore_ascii_case("apfs");
        Ok(FsHealthReport {
            checked_path: probe.display().to_string(),
            fs_type,
            is_local,
            is_apfs,
        })
    }

    #[cfg(not(target_os = "macos"))]
    {
        Ok(FsHealthReport {
            checked_path: probe.display().to_string(),
            fs_type: "unix".to_string(),
            is_local: true,
            is_apfs: false,
        })
    }
}

pub fn resolve_nexusd_binary(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(bin) = explicit
        && bin.exists()
    {
        return Some(bin.to_path_buf());
    }
    if let Some(env_bin) = std::env::var_os("NEXUSD_BIN") {
        let p = PathBuf::from(env_bin);
        if p.exists() {
            return Some(p);
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("nexusd");
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for entry in std::env::split_paths(&path_var) {
            let candidate = entry.join("nexusd");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

struct RawFdGuard(libc::c_int);

impl Drop for RawFdGuard {
    fn drop(&mut self) {
        if self.0 >= 0 {
            unsafe {
                libc::close(self.0);
            }
        }
    }
}

struct FlockGuard {
    file: File,
    locked: bool,
}

impl FlockGuard {
    fn open_and_try_lock(lock_path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_CLOEXEC)
            .open(lock_path)?;
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | LOCK_NB_FLAG) };
        if rc == 0 {
            Ok(Self { file, locked: true })
        } else {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EWOULDBLOCK)
                || err.raw_os_error() == Some(libc::EAGAIN)
            {
                Ok(Self {
                    file,
                    locked: false,
                })
            } else {
                Err(err)
            }
        }
    }
}

const LOCK_NB_FLAG: libc::c_int = libc::LOCK_NB;

impl Drop for FlockGuard {
    fn drop(&mut self) {
        if self.locked {
            unsafe {
                let _ = libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
            }
        }
    }
}

/// Connects to `nexusd-ui.sock`, auto-spawning `nexusd` on demand with `flock` single-instance
/// coordination and `kqueue(EVFILT_VNODE)` directory event wakeup.
pub async fn ensure_daemon_and_connect(
    socket_path: &Path,
    options: &SpawnOptions,
) -> Result<tokio::net::UnixStream, TransportError> {
    validate_uds_socket_path(socket_path)?;

    if let Ok(stream) = tokio::net::UnixStream::connect(socket_path).await {
        return Ok(stream);
    }

    if !options.auto_spawn {
        return Err(TransportError::SocketUnavailable {
            path: socket_path.display().to_string(),
            hint: "nexusd is not running (auto-spawn disabled; pass --loopback or start nexusd)"
                .to_string(),
        });
    }

    let sock = socket_path.to_path_buf();
    let opts = options.clone();
    let std_stream = tokio::task::spawn_blocking(move || blocking_spawn_and_wait(&sock, &opts))
        .await
        .map_err(|e| TransportError::Io(io::Error::other(e.to_string())))??;

    std_stream.set_nonblocking(true)?;
    Ok(tokio::net::UnixStream::from_std(std_stream)?)
}

fn blocking_spawn_and_wait(
    socket_path: &Path,
    options: &SpawnOptions,
) -> Result<std::os::unix::net::UnixStream, TransportError> {
    validate_uds_socket_path(socket_path)?;
    if let Ok(s) = std::os::unix::net::UnixStream::connect(socket_path) {
        return Ok(s);
    }

    let run_dir = normalized_parent_dir(socket_path);
    if !run_dir.exists() {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(run_dir)?;
    }

    let kq_guard = register_dir_kqueue(run_dir)?;
    let lock_path = startup_lock_path_for(socket_path);
    let lock_guard = FlockGuard::open_and_try_lock(&lock_path)?;

    match std::os::unix::net::UnixStream::connect(socket_path) {
        Ok(s) => return Ok(s),
        Err(conn_err) => {
            if lock_guard.locked {
                if let Ok(meta) = std::fs::symlink_metadata(socket_path) {
                    if !meta.file_type().is_socket() {
                        return Err(TransportError::SocketUnavailable {
                            path: socket_path.display().to_string(),
                            hint: "target path is not a Unix Domain Socket".to_string(),
                        });
                    }
                    if conn_err.kind() == io::ErrorKind::ConnectionRefused {
                        let _ = std::fs::remove_file(socket_path);
                    }
                }

                let Some(daemon_bin) = resolve_nexusd_binary(options.daemon_bin.as_deref()) else {
                    return Err(TransportError::SocketUnavailable {
                        path: socket_path.display().to_string(),
                        hint: "nexusd binary not found in NEXUSD_BIN, sibling target dir, or PATH; use --loopback before T1 merges".to_string(),
                    });
                };

                let mut cmd = Command::new(&daemon_bin);
                if daemon_bin
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|name| name == "nexusd")
                {
                    cmd.arg("--serve")
                        .arg("--socket-dir")
                        .arg(normalized_parent_dir(socket_path))
                        .arg("--data-dir")
                        .arg(default_app_support_dir());
                }
                let mut child = cmd
                    .env("NEXUS_UI_SOCKET", socket_path)
                    .env("NEXUS_APP_SUPPORT_DIR", default_app_support_dir())
                    .env("NEXUS_AUTO_SERVE", "1")
                    .process_group(0)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| TransportError::DaemonSpawnFailed {
                        bin: daemon_bin.display().to_string(),
                        source: e,
                    })?;

                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
        }
    }

    let deadline = Instant::now() + options.startup_timeout;
    loop {
        if let Ok(s) = std::os::unix::net::UnixStream::connect(socket_path) {
            return Ok(s);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(TransportError::StartupTimeout {
                path: socket_path.display().to_string(),
                waited_ms: options.startup_timeout.as_millis() as u64,
            });
        }
        let slice = (deadline - now).min(Duration::from_millis(25));
        wait_kqueue_slice(&kq_guard, slice);
    }
}

#[cfg(target_os = "macos")]
fn register_dir_kqueue(run_dir: &Path) -> io::Result<(RawFdGuard, RawFdGuard)> {
    let c_dir = CString::new(run_dir.as_os_str().as_bytes())
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let dir_fd = unsafe { libc::open(c_dir.as_ptr(), libc::O_EVTONLY | libc::O_CLOEXEC) };
    if dir_fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let dir_guard = RawFdGuard(dir_fd);

    let kq = unsafe { libc::kqueue() };
    if kq < 0 {
        return Err(io::Error::last_os_error());
    }
    unsafe {
        let _ = libc::fcntl(kq, libc::F_SETFD, libc::FD_CLOEXEC);
    }
    let kq_guard = RawFdGuard(kq);

    let change = libc::kevent {
        ident: dir_guard.0 as libc::uintptr_t,
        filter: libc::EVFILT_VNODE,
        flags: libc::EV_ADD | libc::EV_ENABLE | libc::EV_CLEAR,
        fflags: libc::NOTE_WRITE | libc::NOTE_EXTEND | libc::NOTE_ATTRIB | libc::NOTE_RENAME,
        data: 0,
        udata: std::ptr::null_mut(),
    };
    let rc = unsafe {
        libc::kevent(
            kq_guard.0,
            &change,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((kq_guard, dir_guard))
}

#[cfg(target_os = "macos")]
fn wait_kqueue_slice(guards: &(RawFdGuard, RawFdGuard), slice: Duration) {
    let mut event: libc::kevent = unsafe { std::mem::zeroed() };
    let ts = libc::timespec {
        tv_sec: slice.as_secs() as libc::time_t,
        tv_nsec: slice.subsec_nanos() as libc::c_long,
    };
    unsafe {
        let _ = libc::kevent(
            guards.0.0,
            std::ptr::null(),
            0,
            &mut event,
            1,
            &ts,
        );
    }
}

#[cfg(not(target_os = "macos"))]
fn register_dir_kqueue(_run_dir: &Path) -> io::Result<(RawFdGuard, RawFdGuard)> {
    Ok((RawFdGuard(-1), RawFdGuard(-1)))
}

#[cfg(not(target_os = "macos"))]
fn wait_kqueue_slice(_guards: &(RawFdGuard, RawFdGuard), slice: Duration) {
    std::thread::sleep(slice);
}
