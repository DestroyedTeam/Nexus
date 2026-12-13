//! `PtySessionManager` and standalone Unix Domain Socket `PtyShimServer` / `PtyShimClient`.
//! Survives `nexusd` crashes (`kill -9`) and hot-upgrades without interrupting active PTY processes.

use crate::PtyShimError;
use crate::buffer::{DEFAULT_HEAD_TAIL_CAPACITY, HeadTailBuffer};
use crate::scm_rights::{recv_fds_with_payload, send_fds_with_payload};
use nexus_policy::{SeatbeltCompiler, SeatbeltConfig};
use parking_lot::Mutex;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Notify, broadcast};
use ulid::Ulid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtySpawnSpec {
    pub pty_id: Option<String>,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: BTreeMap<String, String>,
    pub rows: u16,
    pub cols: u16,
    pub yield_time_ms: u64,
    pub buffer_capacity: Option<usize>,
    pub seatbelt: Option<SeatbeltSpawnSpec>,
    #[serde(default)]
    pub resource_guard: Option<nexus_types::ResourceGuardConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeatbeltSpawnSpec {
    pub workspace_root: PathBuf,
    pub nexus_data_dir: PathBuf,
    pub ui_socket_path: PathBuf,
    pub agent_socket_path: Option<PathBuf>,
    pub vault_cfg_path: PathBuf,
    pub allow_outbound_network: bool,
    #[serde(default)]
    pub extra_writable_roots: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PtySpawnOutcome {
    ExitedInline {
        pty_id: String,
        child_pid: u32,
        tty_dev: Option<u32>,
        exit_code: u32,
        output: Vec<u8>,
        omitted_bytes: u64,
        duration_ms: u64,
    },
    Running {
        pty_id: String,
        child_pid: u32,
        tty_dev: Option<u32>,
        initial_output: Vec<u8>,
        omitted_bytes: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtyStatusSnapshot {
    pub pty_id: String,
    pub child_pid: u32,
    pub tty_dev: Option<u32>,
    pub exited: bool,
    pub exit_code: Option<u32>,
    pub output: Vec<u8>,
    pub total_bytes_pushed: u64,
    pub omitted_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ShimRpcRequest {
    Ping,
    Spawn { spec: Box<PtySpawnSpec> },
    Poll { pty_id: String },
    WriteStdin { pty_id: String, data: Vec<u8> },
    Resize { pty_id: String, rows: u16, cols: u16 },
    Kill { pty_id: String },
    ListActive,
    ExportMasterFd { pty_id: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ShimRpcResponse {
    Pong { shim_pid: u32 },
    Spawned { outcome: PtySpawnOutcome },
    Status { snapshot: PtyStatusSnapshot },
    Ack,
    ActiveList { pty_ids: Vec<String> },
    Error { message: String },
}

const MAX_ACTIVE_PTY_SESSIONS: usize = 128;
const MAX_EXITED_SNAPSHOTS: usize = 128;
const EXITED_SNAPSHOT_TTL: Duration = Duration::from_secs(120);

struct LivePtyEntry {
    pty_id: String,
    child_pid: u32,
    root_start: (u64, u64),
    tty_dev: Option<u32>,
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    killer: Mutex<Option<Box<dyn ChildKiller + Send + Sync>>>,
    buffer: Mutex<HeadTailBuffer>,
    exit_code: Mutex<Option<u32>>,
    exit_notify: Notify,
    output_tx: broadcast::Sender<Vec<u8>>,
    started_at: Instant,
    resource_events: Arc<Mutex<Vec<nexus_types::ResourcePressureEvent>>>,
    resource_guard: Option<nexus_types::ResourceGuardConfig>,
}

impl LivePtyEntry {
    /// Releases PTY master, writer, and killer OS handles immediately so zero `/dev/ptmx`
    /// file descriptors linger after child exit or kill.
    fn close_handles(&self) {
        let _ = self.writer.lock().take();
        let _ = self.master.lock().take();
        let _ = self.killer.lock().take();
    }

    fn snapshot(&self) -> PtyStatusSnapshot {
        let exit_code = *self.exit_code.lock();
        let buf = self.buffer.lock();
        PtyStatusSnapshot {
            pty_id: self.pty_id.clone(),
            child_pid: self.child_pid,
            tty_dev: self.tty_dev,
            exited: exit_code.is_some(),
            exit_code,
            output: buf.snapshot_bytes(),
            total_bytes_pushed: buf.total_bytes_pushed(),
            omitted_bytes: buf.omitted_bytes(),
        }
    }
}

struct ExitedPtyRecord {
    recorded_at: Instant,
    snapshot: PtyStatusSnapshot,
    resource_events: Vec<nexus_types::ResourcePressureEvent>,
}

#[derive(Clone, Default)]
pub struct PtySessionManager {
    sessions: Arc<Mutex<BTreeMap<String, Arc<LivePtyEntry>>>>,
    exited: Arc<Mutex<VecDeque<ExitedPtyRecord>>>,
}

impl PtySessionManager {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
            exited: Arc::new(Mutex::new(VecDeque::new())),
        }
    }

    /// Number of currently tracked live PTY entries (owning open PTY FDs).
    pub fn active_session_count(&self) -> usize {
        self.sessions.lock().len()
    }

    fn record_exited_snapshot(
        exited: &Mutex<VecDeque<ExitedPtyRecord>>,
        snapshot: PtyStatusSnapshot,
        resource_events: Vec<nexus_types::ResourcePressureEvent>,
    ) {
        let now = Instant::now();
        let mut guard = exited.lock();
        guard.retain(|rec| {
            now.duration_since(rec.recorded_at) < EXITED_SNAPSHOT_TTL
                && rec.snapshot.pty_id != snapshot.pty_id
        });
        while guard.len() >= MAX_EXITED_SNAPSHOTS {
            guard.pop_front();
        }
        guard.push_back(ExitedPtyRecord {
            recorded_at: now,
            snapshot,
            resource_events,
        });
    }

    /// Sweeps any exited `LivePtyEntry` from `sessions`, closing all PTY FDs and preserving
    /// an FD-free bounded status snapshot for late `poll()` / `resource_events()` calls.
    pub fn reap_exited(&self) -> usize {
        let exited_entries: Vec<Arc<LivePtyEntry>> = {
            let mut guard = self.sessions.lock();
            let done_ids: Vec<String> = guard
                .iter()
                .filter(|(_, e)| e.exit_code.lock().is_some())
                .map(|(id, _)| id.clone())
                .collect();
            done_ids
                .into_iter()
                .filter_map(|id| guard.remove(&id))
                .collect()
        };
        let count = exited_entries.len();
        for entry in exited_entries {
            let snap = entry.snapshot();
            let evs = entry.resource_events.lock().clone();
            entry.close_handles();
            Self::record_exited_snapshot(&self.exited, snap, evs);
        }
        let now = Instant::now();
        self.exited
            .lock()
            .retain(|rec| now.duration_since(rec.recorded_at) < EXITED_SNAPSHOT_TTL);
        count
    }

    /// Terminates every active PTY process tree and releases all PTY file descriptors.
    /// Invoked on `PtyShimServer::drop` so embedded `nexusd` shutdown leaves zero orphan trees.
    pub fn kill_all(&self) {
        let entries: Vec<Arc<LivePtyEntry>> = {
            let mut guard = self.sessions.lock();
            let drained: Vec<_> = guard.values().cloned().collect();
            guard.clear();
            drained
        };
        for entry in entries {
            kill_process_tree(&entry.pty_id, entry.child_pid, entry.root_start);
            if let Some(mut killer) = entry.killer.lock().take() {
                let _ = killer.kill();
            }
            {
                let mut ec = entry.exit_code.lock();
                if ec.is_none() {
                    *ec = Some(137);
                }
            }
            entry.exit_notify.notify_waiters();
            entry.close_handles();
        }
    }

    /// Structured pressure samples recorded for this PTY (checks live sessions then exited cache).
    pub fn resource_events(&self, pty_id: &str) -> Vec<nexus_types::ResourcePressureEvent> {
        if let Some(events) = self
            .sessions
            .lock()
            .get(pty_id)
            .map(|e| e.resource_events.lock().clone())
        {
            return events;
        }
        self.exited
            .lock()
            .iter()
            .rev()
            .find(|rec| rec.snapshot.pty_id == pty_id)
            .map(|rec| rec.resource_events.clone())
            .unwrap_or_default()
    }

    pub fn subscribe_output(&self, pty_id: &str) -> Result<broadcast::Receiver<Vec<u8>>, PtyShimError> {
        let guard = self.sessions.lock();
        let entry = guard
            .get(pty_id)
            .ok_or_else(|| PtyShimError::SessionNotFound(pty_id.to_string()))?;
        Ok(entry.output_tx.subscribe())
    }

    pub async fn spawn(&self, spec: PtySpawnSpec) -> Result<PtySpawnOutcome, PtyShimError> {
        // Reap any already-exited entries and enforce active PTY cap before allocating `/dev/ptmx`.
        self.reap_exited();
        if self.sessions.lock().len() >= MAX_ACTIVE_PTY_SESSIONS {
            return Err(PtyShimError::PtyBackend(format!(
                "active PTY session cap ({MAX_ACTIVE_PTY_SESSIONS}) reached"
            )));
        }

        let pty_id = spec
            .pty_id
            .clone()
            .unwrap_or_else(|| format!("pty_{}", Ulid::new()));

        let (actual_prog, actual_args) = if let Some(sb) = &spec.seatbelt {
            let compiled = SeatbeltCompiler::compile(&SeatbeltConfig {
                workspace_root: sb.workspace_root.clone(),
                nexus_data_dir: sb.nexus_data_dir.clone(),
                ui_socket_path: sb.ui_socket_path.clone(),
                agent_socket_path: sb.agent_socket_path.clone(),
                vault_cfg_path: sb.vault_cfg_path.clone(),
                extra_writable_roots: sb.extra_writable_roots.clone(),
                denied_read_paths: vec![],
                allow_outbound_network: sb.allow_outbound_network,
            })?;
            let cli_args = compiled.cli_args_for(&spec.program, &spec.args);
            (
                compiled.executable.to_string_lossy().into_owned(),
                cli_args,
            )
        } else {
            (spec.program.clone(), spec.args.clone())
        };

        let pty_system = native_pty_system();
        let size = PtySize {
            rows: spec.rows.max(1),
            cols: spec.cols.max(1),
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = pty_system
            .openpty(size)
            .map_err(|e| PtyShimError::PtyBackend(e.to_string()))?;

        let tty_dev = pair
            .master
            .tty_name()
            .and_then(|tty_path| std::fs::metadata(tty_path).ok())
            .map(|meta| meta.rdev() as u32);

        let mut cmd = CommandBuilder::new(&actual_prog);
        cmd.env("NEXUS_PTY_WATCHDOG_ID", &pty_id);
        cmd.args(&actual_args);
        if let Some(cwd) = &spec.cwd {
            cmd.cwd(cwd);
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }

        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| PtyShimError::PtyBackend(e.to_string()))?;
        // CRITICAL: drop slave handle in parent immediately so master reader sees EOF on child exit!
        drop(pair.slave);

        let child_pid = child.process_id().unwrap_or(0);
        let killer = child.clone_killer();
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| PtyShimError::PtyBackend(e.to_string()))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| PtyShimError::PtyBackend(e.to_string()))?;

        let (output_tx, _) = broadcast::channel(256);
        let cap = spec.buffer_capacity.unwrap_or(DEFAULT_HEAD_TAIL_CAPACITY);
        let root_start = process_table().into_iter().find(|row| row.pid == child_pid).map(|row| (row.start_sec, row.start_usec)).unwrap_or_default();
        let entry = Arc::new(LivePtyEntry {
            pty_id: pty_id.clone(),
            child_pid,
            root_start,
            tty_dev,
            master: Mutex::new(Some(pair.master)),
            writer: Mutex::new(Some(writer)),
            killer: Mutex::new(Some(killer)),
            buffer: Mutex::new(HeadTailBuffer::with_capacity(cap)),
            exit_code: Mutex::new(None),
            exit_notify: Notify::new(),
            output_tx,
            started_at: Instant::now(),
            resource_events: Arc::new(Mutex::new(Vec::new())),
            resource_guard: spec.resource_guard.clone(),
        });

        self.sessions.lock().insert(pty_id.clone(), entry.clone());
        if let Some(guard) = entry.resource_guard.clone() {
            let watched = entry.clone();
            std::thread::Builder::new().name(format!("pty-watch-{pty_id}")).spawn(move || monitor_resource_guard(watched, guard)).map_err(PtyShimError::Io)?;
        }

        // Spawn dedicated blocking reader thread draining PTY output into HeadTailBuffer
        let reader_entry = entry.clone();
        let reader_done = Arc::new(Notify::new());
        let reader_done_clone = reader_done.clone();
        let reader_eof = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let reader_eof_writer = reader_eof.clone();
        std::thread::Builder::new()
            .name(format!("pty-read-{pty_id}"))
            .spawn(move || {
                let mut chunk = [0u8; 8192];
                while let Ok(n) = reader.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    let slice = &chunk[..n];
                    reader_entry.buffer.lock().push(slice);
                    let _ = reader_entry.output_tx.send(slice.to_vec());
                }
                if let Ok(mut done) = reader_eof_writer.0.lock() {
                    *done = true;
                    reader_eof_writer.1.notify_all();
                }
                reader_done_clone.notify_waiters();
            })
            .map_err(PtyShimError::Io)?;

        // Spawn dedicated blocking waiter thread tracking child termination AND immediately
        // reaping PTY FDs + removing the entry from `sessions` upon exit.
        let wait_entry = entry.clone();
        let wait_sessions = self.sessions.clone();
        let wait_exited = self.exited.clone();
        std::thread::Builder::new()
            .name(format!("pty-wait-{pty_id}"))
            .spawn(move || {
                let code = match child.wait() {
                    Ok(status) => status.exit_code(),
                    Err(_) => 1,
                };
                // Wake immediately once reader drains PTY EOF (bounded at 25ms max).
                if let Ok(done) = reader_eof.0.lock() {
                    let _ = reader_eof
                        .1
                        .wait_timeout_while(done, Duration::from_millis(25), |eof| !*eof);
                }
                *wait_entry.exit_code.lock() = Some(code);
                wait_entry.exit_notify.notify_waiters();
                let snap = wait_entry.snapshot();
                let evs = wait_entry.resource_events.lock().clone();
                // Release PTY master/writer/killer FDs immediately and evict from `sessions`.
                wait_entry.close_handles();
                wait_sessions.lock().remove(&wait_entry.pty_id);
                Self::record_exited_snapshot(&wait_exited, snap, evs);
            })
            .map_err(PtyShimError::Io)?;

        let yield_dur = Duration::from_millis(spec.yield_time_ms);
        if yield_dur > Duration::ZERO {
            let _ = tokio::time::timeout(yield_dur, entry.exit_notify.notified()).await;
        }

        let maybe_code = *entry.exit_code.lock();
        if let Some(code) = maybe_code {
            let _ = tokio::time::timeout(Duration::from_millis(25), reader_done.notified()).await;
            let (output, omitted_bytes) = {
                let buf = entry.buffer.lock();
                (buf.snapshot_bytes(), buf.omitted_bytes())
            };
            let evs = entry.resource_events.lock().clone();
            let snap = entry.snapshot();
            entry.close_handles();
            self.sessions.lock().remove(&pty_id);
            Self::record_exited_snapshot(&self.exited, snap, evs);
            Ok(PtySpawnOutcome::ExitedInline {
                pty_id,
                child_pid,
                tty_dev,
                exit_code: code,
                output,
                omitted_bytes,
                duration_ms: entry.started_at.elapsed().as_millis() as u64,
            })
        } else {
            let buf = entry.buffer.lock();
            Ok(PtySpawnOutcome::Running {
                pty_id,
                child_pid,
                tty_dev,
                initial_output: buf.snapshot_bytes(),
                omitted_bytes: buf.omitted_bytes(),
            })
        }
    }

    pub fn poll(&self, pty_id: &str) -> Result<PtyStatusSnapshot, PtyShimError> {
        if let Some(entry) = self.sessions.lock().get(pty_id).cloned() {
            return Ok(entry.snapshot());
        }
        if let Some(rec) = self
            .exited
            .lock()
            .iter()
            .rev()
            .find(|r| r.snapshot.pty_id == pty_id)
        {
            return Ok(rec.snapshot.clone());
        }
        Err(PtyShimError::SessionNotFound(pty_id.to_string()))
    }

    pub fn write_stdin(&self, pty_id: &str, data: &[u8]) -> Result<(), PtyShimError> {
        let entry = self
            .sessions
            .lock()
            .get(pty_id)
            .cloned()
            .ok_or_else(|| PtyShimError::SessionNotFound(pty_id.to_string()))?;
        let mut guard = entry.writer.lock();
        let Some(w) = guard.as_mut() else {
            return Err(PtyShimError::PtyBackend("PTY writer closed".into()));
        };
        w.write_all(data)?;
        w.flush()?;
        Ok(())
    }

    pub fn resize(&self, pty_id: &str, rows: u16, cols: u16) -> Result<(), PtyShimError> {
        let entry = self
            .sessions
            .lock()
            .get(pty_id)
            .cloned()
            .ok_or_else(|| PtyShimError::SessionNotFound(pty_id.to_string()))?;
        let guard = entry.master.lock();
        let Some(m) = guard.as_ref() else {
            return Err(PtyShimError::PtyBackend("PTY master closed".into()));
        };
        m.resize(PtySize {
            rows: rows.max(1),
            cols: cols.max(1),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| PtyShimError::PtyBackend(e.to_string()))
    }

    /// Idempotently kills a PTY's entire process group + descendants, releases all PTY FDs,
    /// and removes the session entry. Killing an already-exited or unknown `pty_id` returns `Ok(())`.
    pub fn kill(&self, pty_id: &str) -> Result<(), PtyShimError> {
        let removed = self.sessions.lock().remove(pty_id);
        let Some(entry) = removed else {
            // Idempotent: already exited, reaped, or unknown -> clean Ack instead of ESRCH.
            return Ok(());
        };
        kill_process_tree(pty_id, entry.child_pid, entry.root_start);
        if let Some(mut killer) = entry.killer.lock().take()
            && let Err(err) = killer.kill()
            && err.raw_os_error() != Some(libc::ESRCH)
        {
            let _ = err;
        }
        {
            let mut ec = entry.exit_code.lock();
            if ec.is_none() {
                *ec = Some(137);
            }
        }
        entry.exit_notify.notify_waiters();
        let snap = entry.snapshot();
        let evs = entry.resource_events.lock().clone();
        entry.close_handles();
        Self::record_exited_snapshot(&self.exited, snap, evs);
        Ok(())
    }

    pub fn list_active(&self) -> Vec<String> {
        self.reap_exited();
        self.sessions
            .lock()
            .values()
            .filter(|e| e.exit_code.lock().is_none())
            .map(|e| e.pty_id.clone())
            .collect()
    }

    pub fn master_raw_fd(&self, pty_id: &str) -> Result<RawFd, PtyShimError> {
        let entry = self
            .sessions
            .lock()
            .get(pty_id)
            .cloned()
            .ok_or_else(|| PtyShimError::SessionNotFound(pty_id.to_string()))?;
        let guard = entry.master.lock();
        let fd = guard
            .as_ref()
            .and_then(|m| m.as_raw_fd())
            .ok_or_else(|| PtyShimError::PtyBackend("PTY master exposes no raw FD".into()))?;
        Ok(fd)
    }
}

#[derive(Clone)]
struct ProcRow { pid: u32, ppid: u32, pgid: u32, uid: u32, rss: u64, command: String, nfiles: u32, start_sec: u64, start_usec: u64 }

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Default)]
struct ProcBsdInfo {
    flags: u32, status: u32, xstatus: u32, pid: u32, ppid: u32,
    uid: u32, gid: u32, ruid: u32, rgid: u32, svuid: u32, svgid: u32, rfu: u32,
    comm: [u8; 16], name: [u8; 32], _nfiles: u32, pgid: u32, pjobc: u32,
    tdev: u32, tpgid: u32, nice: i32, start_sec: u64, start_usec: u64,
}
#[cfg(target_os = "macos")]
#[repr(C)]
struct RusageInfoV2 { uuid: [u8; 16], user: u64, system: u64, idle: u64, interrupts: u64, pageins: u64, wired: u64, resident: u64, physical: u64, rest: [u64; 24] }

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn proc_listallpids(buffer: *mut libc::c_void, buffersize: i32) -> i32;
    fn proc_pidinfo(pid: i32, flavor: i32, arg: u64, buffer: *mut libc::c_void, buffersize: i32) -> i32;
    fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut libc::c_void) -> i32;
}

fn process_table() -> Vec<ProcRow> {
    #[cfg(target_os = "macos")]
    unsafe {
        const PROC_PIDTBSDINFO: i32 = 3;
        const RUSAGE_INFO_V2: i32 = 2;
        let mut pids = vec![0i32; 32768];
        let count = proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * std::mem::size_of::<i32>()) as i32);
        if count <= 0 { return Vec::new(); }
        pids.truncate((count as usize).min(pids.len()));
        let mut rows = Vec::with_capacity(pids.len());
        for pid in pids.into_iter().filter(|pid| *pid > 0) {
            let mut info = ProcBsdInfo::default();
            if proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, (&mut info as *mut ProcBsdInfo).cast(), std::mem::size_of::<ProcBsdInfo>() as i32) <= 0 { continue; }
            let mut usage: RusageInfoV2 = std::mem::zeroed();
            let rss = if proc_pid_rusage(pid, RUSAGE_INFO_V2, (&mut usage as *mut RusageInfoV2).cast()) == 0 { usage.physical } else { 0 };
            let nul = info.comm.iter().position(|&b| b == 0).unwrap_or(info.comm.len());
            let command = String::from_utf8_lossy(&info.comm[..nul]).to_string();
            rows.push(ProcRow { pid: info.pid, ppid: info.ppid, pgid: info.pgid, uid: info.uid, rss, command, nfiles: 0, start_sec: info.start_sec, start_usec: info.start_usec });
        }
        rows
    }
    #[cfg(not(target_os = "macos"))]
    {
        let Ok(entries) = std::fs::read_dir("/proc") else { return Vec::new() };
        entries.filter_map(Result::ok).filter_map(|entry| {
            let pid = entry.file_name().to_string_lossy().parse::<u32>().ok()?;
            let stat = std::fs::read_to_string(entry.path().join("stat")).ok()?;
            let end = stat.rfind(')')?;
            let comm = stat.get(stat.find('(')? + 1..end)?.to_string();
            let fields: Vec<&str> = stat[end + 1..].split_whitespace().collect();
            let ppid = fields.get(1)?.parse().ok()?; let pgid = fields.get(2)?.parse().ok()?;
            let rss = std::fs::read_to_string(entry.path().join("statm")).ok()?.split_whitespace().nth(1)?.parse::<u64>().ok()?.saturating_mul(4096);
            let start_sec = fields.get(19)?.parse().ok()?;
            let nfiles = std::fs::read_dir(entry.path().join("fd")).ok()?.count() as u32;
            let uid = std::fs::read_to_string(entry.path().join("status")).ok()?.lines().find_map(|line| line.strip_prefix("Uid:").and_then(|s| s.split_whitespace().next()?.parse().ok()))?;
            Some(ProcRow { pid, ppid, pgid, uid, rss, command: comm, nfiles, start_sec, start_usec: 0 })
        }).collect()
    }
}

fn process_cookie_pids(tag: &str, rows: &[ProcRow]) -> Vec<u32> {
    let needle = format!("NEXUS_PTY_WATCHDOG_ID={tag}");
    rows.iter().filter_map(|row| {
        let pid = row.pid;
        #[cfg(target_os = "macos")]
        let matched = unsafe {
            let mut mib = [libc::CTL_KERN, 49, pid as i32];
            let mut size = 0usize;
            if libc::sysctl(mib.as_mut_ptr(), mib.len() as u32, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) != 0 || size == 0 { false }
            else {
                let mut buf = vec![0u8; size];
                if libc::sysctl(mib.as_mut_ptr(), mib.len() as u32, buf.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) != 0 { false }
                else { procargs_has_env(&buf, needle.as_bytes()) }
            }
        };
        #[cfg(not(target_os = "macos"))]
        let matched = std::fs::read(format!("/proc/{pid}/environ")).is_ok_and(|b| b.split(|c| *c == 0).any(|entry| entry == needle.as_bytes()));
        matched.then_some(pid)
    }).collect()
}

#[cfg(target_os = "macos")]
fn procargs_has_env(buf: &[u8], needle: &[u8]) -> bool {
    if buf.len() < 5 { return false; }
    let argc = i32::from_ne_bytes(buf[..4].try_into().unwrap_or([0; 4])).max(0) as usize;
    let mut pos = 4usize;
    let skip_string = |pos: &mut usize| {
        if *pos >= buf.len() { return false; }
        let Some(end) = buf[*pos..].iter().position(|b| *b == 0) else { return false; };
        *pos += end + 1; true
    };
    if !skip_string(&mut pos) { return false; }
    while pos < buf.len() && buf[pos] == 0 { pos += 1; }
    for _ in 0..argc { if !skip_string(&mut pos) { return false; } }
    buf[pos..].split(|b| *b == 0).any(|entry| entry == needle)
}

fn process_tree(root: u32, root_start: (u64,u64), tag: &str, include_detached: bool, known: &mut HashMap<u32,(u64,u64)>, rows: &[ProcRow]) -> Vec<u32> {
    let identity = |row: &ProcRow| (row.start_sec, row.start_usec);
    known.retain(|pid, id| rows.iter().any(|row| row.pid == *pid && identity(row) == *id));
    if root_start != (0,0) && rows.iter().any(|row| row.pid == root && identity(row) == root_start) { known.insert(root, root_start); }
    if include_detached {
        for pid in process_cookie_pids(tag, rows) { if let Some(row) = rows.iter().find(|row| row.pid == pid) { known.insert(pid, identity(row)); } }
    }
    loop {
        let before = known.len();
        for row in rows { if known.contains_key(&row.ppid) { known.insert(row.pid, identity(row)); } }
        if known.len() == before { break; }
    }
    known.retain(|pid, id| rows.iter().any(|row| row.pid == *pid && identity(row) == *id));
    let mut pids: Vec<_> = known.keys().copied().collect(); pids.sort_unstable(); pids
}
fn signal_tracked(sig: i32, expected: &HashMap<u32,(u64,u64)>) {
    let rows = process_table();
    for (pid, identity) in expected {
        if *pid > 1 && *pid != std::process::id() && rows.iter().any(|r| r.pid == *pid && (r.start_sec,r.start_usec) == *identity) {
            unsafe { libc::kill(*pid as i32, sig); }
        }
    }
}
fn tracked_processes_with_root(tag: &str, root: u32, root_start: (u64,u64)) -> HashMap<u32,(u64,u64)> {
    let rows = process_table(); let mut known = HashMap::new();
    process_tree(root, root_start, tag, true, &mut known, &rows); known
}
fn kill_process_tree(tag: &str, root: u32, root_start: (u64,u64)) {
    let own_pid = std::process::id();
    let own_pgid = unsafe { libc::getpgrp() } as u32;
    let rows = process_table();
    let root_pgid = rows
        .iter()
        .find(|r| r.pid == root && (root_start == (0, 0) || (r.start_sec, r.start_usec) == root_start))
        .map(|r| r.pgid)
        .filter(|&pgid| pgid > 1 && pgid != own_pgid && pgid != own_pid);

    // Phase 1: Freeze process group + tracked tree with SIGSTOP first to defeat fork races.
    if let Some(pgid) = root_pgid {
        unsafe {
            libc::kill(-(pgid as i32), libc::SIGSTOP);
        }
    }
    let mut pids = tracked_processes_with_root(tag, root, root_start);
    signal_tracked(libc::SIGSTOP, &pids);

    // Phase 2: Re-scan while frozen to catch any child forked right before SIGSTOP.
    let second_pass = tracked_processes_with_root(tag, root, root_start);
    pids.extend(second_pass);

    // Phase 3: Terminate entire process group and every tracked descendant with SIGKILL.
    if let Some(pgid) = root_pgid {
        unsafe {
            libc::kill(-(pgid as i32), libc::SIGKILL);
        }
    }
    signal_tracked(libc::SIGKILL, &pids);
}
fn process_fd_count(pid: u32) -> u32 {
    #[cfg(target_os = "macos")]
    unsafe {
        const PROC_PIDLISTFDS: i32 = 1;
        let size = proc_pidinfo(pid as i32, PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0);
        if size <= 0 { return 0; }
        let mut buffer = vec![0u8; size as usize];
        proc_pidinfo(pid as i32, PROC_PIDLISTFDS, 0, buffer.as_mut_ptr().cast(), size).max(0) as u32 / 8
    }
    #[cfg(not(target_os = "macos"))]
    { std::fs::read_dir(format!("/proc/{pid}/fd")).map(|entries| entries.count() as u32).unwrap_or(0) }
}
fn monitor_resource_guard(entry: Arc<LivePtyEntry>, guard: nexus_types::ResourceGuardConfig) {
    use nexus_types::ResourcePressureLevel as Level;
    let cap = guard.max_tree_rss_bytes.max(1); let interval = Duration::from_millis(guard.sample_interval_ms.clamp(25,250));
    let (mut prior_time, mut prior_rss) = (Instant::now(), 0u64); let mut paused_at = None; let mut known = HashMap::new();
    loop {
        let mut rows = process_table().into_iter().filter(|row| row.uid == unsafe { libc::geteuid() }).collect::<Vec<_>>();
        let _ = process_tree(entry.child_pid, entry.root_start, &entry.pty_id, guard.reap_detached_sessions, &mut known, &rows);
        for row in &mut rows { if known.contains_key(&row.pid) { row.nfiles = process_fd_count(row.pid); } }
        let members: Vec<u32> = known.keys().copied().collect();
        let live_descendants = rows.iter().filter(|r| members.contains(&r.pid) && r.pid != entry.child_pid).count();
        if entry.exit_code.lock().is_some() && live_descendants == 0 { break; }
        let total: u64 = rows.iter().filter(|row|members.contains(&row.pid)).map(|row|row.rss).sum();
        let total_fds: u64 = rows.iter().filter(|row|members.contains(&row.pid)).map(|row|row.nfiles as u64).sum();
        let culprit = rows.iter().filter(|row|members.contains(&row.pid)).max_by_key(|row|row.rss);
        let now=Instant::now(); let slope=total.saturating_sub(prior_rss) as f64 / now.duration_since(prior_time).as_secs_f64().max(0.001); prior_time=now; prior_rss=total;
        let over_child_limit = guard.max_child_procs > 0 && live_descendants > guard.max_child_procs as usize;
        let over_fd_limit = guard.max_open_fds > 0 && total_fds > guard.max_open_fds as u64;
        let level=if over_child_limit || over_fd_limit || total.saturating_mul(100)>=cap.saturating_mul(95)||paused_at.is_some_and(|at:Instant|at.elapsed()>=Duration::from_millis(250)){Some(Level::Killed95)}else if total.saturating_mul(100)>=cap.saturating_mul(80){Some(Level::Paused80)}else if total.saturating_mul(100)>=cap.saturating_mul(60){Some(Level::Warning60)}else{None};
        if let Some(level)=level { let (cpid,cpgid,ccmd)=culprit.map(|row|(row.pid,row.pgid,Some(row.command.clone()))).unwrap_or((entry.child_pid,entry.child_pid,None));
            entry.resource_events.lock().push(nexus_types::ResourcePressureEvent{pid:entry.child_pid,pgid:cpgid,tree_rss_bytes:total,slope_bytes_per_sec:slope,level,culprit_pid:Some(cpid),culprit_cmd:ccmd});
            match level {Level::Paused80 if paused_at.is_none()=>{signal_tracked(libc::SIGSTOP,&known);paused_at=Some(now);},Level::Killed95=>{signal_tracked(libc::SIGKILL,&known);break;},_=>{}}
        }
        std::thread::sleep(interval);
    }
}

/// Standalone Unix Domain Socket server run by `nexus-pty-shim --socket <path>`.
pub struct PtyShimServer {
    manager: PtySessionManager,
}

impl Drop for PtyShimServer {
    fn drop(&mut self) {
        self.manager.kill_all();
    }
}

impl Default for PtyShimServer {
    fn default() -> Self {
        Self::new()
    }
}

impl PtyShimServer {
    pub fn new() -> Self {
        Self {
            manager: PtySessionManager::new(),
        }
    }

    pub fn manager(&self) -> &PtySessionManager {
        &self.manager
    }

    pub async fn serve_unix_listener(&self, listener: UnixListener) -> Result<(), PtyShimError> {
        loop {
            let (stream, _) = listener.accept().await?;
            let mgr = self.manager.clone();
            tokio::spawn(async move {
                let _ = handle_shim_client(mgr, stream).await;
            });
        }
    }
}

async fn handle_shim_client(
    mgr: PtySessionManager,
    stream: UnixStream,
) -> Result<(), PtyShimError> {
    let raw_fd = stream.as_raw_fd();
    let (read_half, mut write_half) = stream.into_split();
    let mut lines = BufReader::new(read_half).lines();

    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let req: ShimRpcRequest = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                let err_json = serde_json::to_string(&ShimRpcResponse::Error {
                    message: e.to_string(),
                })?;
                write_half.write_all(err_json.as_bytes()).await?;
                write_half.write_all(b"\n").await?;
                continue;
            }
        };

        if let ShimRpcRequest::ExportMasterFd { pty_id } = req {
            match mgr.master_raw_fd(&pty_id) {
                Ok(pty_fd) => {
                    let mut payload = serde_json::to_vec(&ShimRpcResponse::Ack)?;
                    payload.push(b'\n');
                    tokio::task::block_in_place(|| {
                        send_fds_with_payload(raw_fd, &payload, &[pty_fd])
                    })?;
                }
                Err(e) => {
                    let err_json = serde_json::to_string(&ShimRpcResponse::Error {
                        message: e.to_string(),
                    })?;
                    write_half.write_all(err_json.as_bytes()).await?;
                    write_half.write_all(b"\n").await?;
                }
            }
            continue;
        }

        let resp = match req {
            ShimRpcRequest::Ping => ShimRpcResponse::Pong {
                shim_pid: std::process::id(),
            },
            ShimRpcRequest::Spawn { spec } => match mgr.spawn(*spec).await {
                Ok(outcome) => ShimRpcResponse::Spawned { outcome },
                Err(e) => ShimRpcResponse::Error {
                    message: e.to_string(),
                },
            },
            ShimRpcRequest::Poll { pty_id } => match mgr.poll(&pty_id) {
                Ok(snapshot) => ShimRpcResponse::Status { snapshot },
                Err(e) => ShimRpcResponse::Error {
                    message: e.to_string(),
                },
            },
            ShimRpcRequest::WriteStdin { pty_id, data } => match mgr.write_stdin(&pty_id, &data) {
                Ok(()) => ShimRpcResponse::Ack,
                Err(e) => ShimRpcResponse::Error {
                    message: e.to_string(),
                },
            },
            ShimRpcRequest::Resize { pty_id, rows, cols } => match mgr.resize(&pty_id, rows, cols) {
                Ok(()) => ShimRpcResponse::Ack,
                Err(e) => ShimRpcResponse::Error {
                    message: e.to_string(),
                },
            },
            ShimRpcRequest::Kill { pty_id } => match mgr.kill(&pty_id) {
                Ok(()) => ShimRpcResponse::Ack,
                Err(e) => ShimRpcResponse::Error {
                    message: e.to_string(),
                },
            },
            ShimRpcRequest::ListActive => ShimRpcResponse::ActiveList {
                pty_ids: mgr.list_active(),
            },
            ShimRpcRequest::ExportMasterFd { .. } => unreachable!(),
        };

        let mut encoded = serde_json::to_vec(&resp)?;
        encoded.push(b'\n');
        write_half.write_all(&encoded).await?;
        write_half.flush().await?;
    }
    Ok(())
}

/// Client used by `nexusd` (and crash-recovery / hot-upgrade) to talk to a surviving `nexus-pty-shim`.
#[derive(Clone)]
pub struct PtyShimClient {
    socket_path: PathBuf,
}

impl PtyShimClient {
    pub fn new(socket_path: impl AsRef<Path>) -> Self {
        Self {
            socket_path: socket_path.as_ref().to_path_buf(),
        }
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub async fn call(&self, req: &ShimRpcRequest) -> Result<ShimRpcResponse, PtyShimError> {
        let mut stream = UnixStream::connect(&self.socket_path).await?;
        let mut payload = serde_json::to_vec(req)?;
        payload.push(b'\n');
        stream.write_all(&payload).await?;
        stream.flush().await?;

        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        let n = reader.read_line(&mut line).await?;
        if n == 0 {
            return Err(PtyShimError::PtyBackend("unexpected EOF from nexus-pty-shim".into()));
        }
        Ok(serde_json::from_str(&line)?)
    }

    /// Requests the live PTY master `OwnedFd` from `nexus-pty-shim` over `SCM_RIGHTS`!
    pub fn export_master_fd_blocking(&self, pty_id: &str) -> Result<OwnedFd, PtyShimError> {
        let mut stream = std::os::unix::net::UnixStream::connect(&self.socket_path)?;
        let mut payload = serde_json::to_vec(&ShimRpcRequest::ExportMasterFd {
            pty_id: pty_id.to_string(),
        })?;
        payload.push(b'\n');
        stream.write_all(&payload)?;
        stream.flush()?;

        let (resp_bytes, mut fds) = recv_fds_with_payload(stream.as_raw_fd(), 4096)?;
        let resp: ShimRpcResponse = serde_json::from_slice(resp_bytes.trim_ascii())?;
        if let ShimRpcResponse::Error { message } = resp {
            return Err(PtyShimError::PtyBackend(message));
        }
        fds.pop()
            .ok_or_else(|| PtyShimError::PtyBackend("no FD attached in SCM_RIGHTS reply".into()))
    }
}
