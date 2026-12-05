//! `PtySessionManager` and standalone Unix Domain Socket `PtyShimServer` / `PtyShimClient`.
//! Survives `nexusd` crashes (`kill -9`) and hot-upgrades without interrupting active PTY processes.

use crate::PtyShimError;
use crate::buffer::{DEFAULT_HEAD_TAIL_CAPACITY, HeadTailBuffer};
use crate::scm_rights::{recv_fds_with_payload, send_fds_with_payload};
use nexus_policy::{SeatbeltCompiler, SeatbeltConfig};
use parking_lot::Mutex;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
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

struct LivePtyEntry {
    pty_id: String,
    child_pid: u32,
    tty_dev: Option<u32>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    buffer: Mutex<HeadTailBuffer>,
    exit_code: Mutex<Option<u32>>,
    exit_notify: Notify,
    output_tx: broadcast::Sender<Vec<u8>>,
    started_at: Instant,
    resource_events: Arc<Mutex<Vec<nexus_types::ResourcePressureEvent>>>,
    resource_guard: Option<nexus_types::ResourceGuardConfig>,
}

#[derive(Clone, Default)]
pub struct PtySessionManager {
    sessions: Arc<Mutex<BTreeMap<String, Arc<LivePtyEntry>>>>,
}

impl PtySessionManager {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    /// Structured pressure samples recorded for this PTY. V3 keeps no watchdog ledger yet.
    pub fn resource_events(&self, pty_id: &str) -> Vec<nexus_types::ResourcePressureEvent> {
        self.sessions.lock().get(pty_id).map(|e| e.resource_events.lock().clone()).unwrap_or_default()
    }

    pub fn subscribe_output(&self, pty_id: &str) -> Result<broadcast::Receiver<Vec<u8>>, PtyShimError> {
        let guard = self.sessions.lock();
        let entry = guard
            .get(pty_id)
            .ok_or_else(|| PtyShimError::SessionNotFound(pty_id.to_string()))?;
        Ok(entry.output_tx.subscribe())
    }

    pub async fn spawn(&self, spec: PtySpawnSpec) -> Result<PtySpawnOutcome, PtyShimError> {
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
                extra_writable_roots: vec![],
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
        let entry = Arc::new(LivePtyEntry {
            pty_id: pty_id.clone(),
            child_pid,
            tty_dev,
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            killer: Mutex::new(killer),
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
                reader_done_clone.notify_waiters();
            })
            .map_err(PtyShimError::Io)?;

        // Spawn dedicated blocking waiter thread tracking child termination
        let wait_entry = entry.clone();
        std::thread::Builder::new()
            .name(format!("pty-wait-{pty_id}"))
            .spawn(move || {
                let code = match child.wait() {
                    Ok(status) => status.exit_code(),
                    Err(_) => 1,
                };
                // Give reader thread a brief window to drain trailing kernel PTY buffer
                std::thread::sleep(Duration::from_millis(15));
                *wait_entry.exit_code.lock() = Some(code);
                wait_entry.exit_notify.notify_waiters();
            })
            .map_err(PtyShimError::Io)?;

        let yield_dur = Duration::from_millis(spec.yield_time_ms);
        if yield_dur > Duration::ZERO {
            let _ = tokio::time::timeout(yield_dur, entry.exit_notify.notified()).await;
        }

        let maybe_code = *entry.exit_code.lock();
        if let Some(code) = maybe_code {
            let _ = tokio::time::timeout(Duration::from_millis(25), reader_done.notified()).await;
            let buf = entry.buffer.lock();
            Ok(PtySpawnOutcome::ExitedInline {
                pty_id,
                child_pid,
                tty_dev,
                exit_code: code,
                output: buf.snapshot_bytes(),
                omitted_bytes: buf.omitted_bytes(),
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
        let entry = self
            .sessions
            .lock()
            .get(pty_id)
            .cloned()
            .ok_or_else(|| PtyShimError::SessionNotFound(pty_id.to_string()))?;
        let exit_code = *entry.exit_code.lock();
        let buf = entry.buffer.lock();
        Ok(PtyStatusSnapshot {
            pty_id: entry.pty_id.clone(),
            child_pid: entry.child_pid,
            tty_dev: entry.tty_dev,
            exited: exit_code.is_some(),
            exit_code,
            output: buf.snapshot_bytes(),
            total_bytes_pushed: buf.total_bytes_pushed(),
            omitted_bytes: buf.omitted_bytes(),
        })
    }

    pub fn write_stdin(&self, pty_id: &str, data: &[u8]) -> Result<(), PtyShimError> {
        let entry = self
            .sessions
            .lock()
            .get(pty_id)
            .cloned()
            .ok_or_else(|| PtyShimError::SessionNotFound(pty_id.to_string()))?;
        let mut w = entry.writer.lock();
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
        entry
            .master
            .lock()
            .resize(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| PtyShimError::PtyBackend(e.to_string()))
    }

    pub fn kill(&self, pty_id: &str) -> Result<(), PtyShimError> {
        let entry = self
            .sessions
            .lock()
            .get(pty_id)
            .cloned()
            .ok_or_else(|| PtyShimError::SessionNotFound(pty_id.to_string()))?;
        kill_process_tree(pty_id, entry.child_pid);
        entry.killer.lock().kill()?;
        Ok(())
    }

    pub fn list_active(&self) -> Vec<String> {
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
        let fd = entry
            .master
            .lock()
            .as_raw_fd()
            .ok_or_else(|| PtyShimError::PtyBackend("PTY master exposes no raw FD".into()))?;
        Ok(fd)
    }
}

fn process_table() -> Vec<(u32, u32, u64, String)> {
    let Ok(out) = std::process::Command::new("ps").args(["-axo", "pid=,ppid=,rss=,command="]).output() else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|line| {
        let mut cols = line.split_whitespace();
        Some((cols.next()?.parse().ok()?, cols.next()?.parse().ok()?, cols.next()?.parse::<u64>().ok()? * 1024, cols.collect::<Vec<_>>().join(" ")))
    }).collect()
}
fn tagged_processes(tag: &str) -> Vec<u32> {
    let Ok(out) = std::process::Command::new("ps").args(["eww", "-A"]).output() else { return Vec::new() };
    let marker = format!("NEXUS_PTY_WATCHDOG_ID={tag}");
    String::from_utf8_lossy(&out.stdout).lines().filter(|l| l.contains(&marker)).filter_map(|l| l.split_whitespace().next()?.parse().ok()).collect()
}
fn tracked_process_tree(tag: &str, root: u32) -> Vec<u32> {
    let rows = process_table(); let mut pids = vec![root]; pids.extend(tagged_processes(tag));
    let mut changed = true;
    while changed { changed = false; for (pid, ppid, _, _) in &rows { if pids.contains(ppid) && !pids.contains(pid) { pids.push(*pid); changed = true; } } }
    pids.sort_unstable(); pids.dedup(); pids
}
fn signal_tracked(root: u32, sig: i32, pids: &[u32]) {
    if root > 1 { unsafe { libc::kill(-(root as i32), sig); } }
    for pid in pids.iter().copied().filter(|p| *p > 1 && *p != std::process::id()) { unsafe { libc::kill(pid as i32, sig); } }
}
fn kill_process_tree(tag: &str, root: u32) { let pids = tracked_process_tree(tag, root); signal_tracked(root, libc::SIGKILL, &pids); }
fn monitor_resource_guard(entry: Arc<LivePtyEntry>, guard: nexus_types::ResourceGuardConfig) {
    use nexus_types::ResourcePressureLevel as Level;
    let cap = guard.max_tree_rss_bytes.max(1); let interval = Duration::from_millis(guard.sample_interval_ms.clamp(25,250));
    let (mut prior_time, mut prior_rss) = (Instant::now(), 0u64); let mut paused_at = None;
    loop {
        if entry.exit_code.lock().is_some() { break; }
        let rows = process_table(); let tagged = if guard.reap_detached_sessions { tagged_processes(&entry.pty_id) } else { Vec::new() };
        let mut members = vec![entry.child_pid]; members.extend(tagged);
        let mut changed=true; while changed { changed=false; for (pid,ppid,_,_) in &rows { if members.contains(ppid) && !members.contains(pid) {members.push(*pid);changed=true;} } }
        let total: u64 = rows.iter().filter(|(pid,_,_,_)|members.contains(pid)).map(|(_,_,rss,_)|*rss).sum();
        let culprit = rows.iter().filter(|(pid,_,_,_)|members.contains(pid)).max_by_key(|(_,_,rss,_)|*rss);
        let now=Instant::now(); let slope=total.saturating_sub(prior_rss) as f64 / now.duration_since(prior_time).as_secs_f64().max(0.001); prior_time=now; prior_rss=total;
        let level=if total*100>=cap.saturating_mul(95)||paused_at.is_some_and(|at:Instant|at.elapsed()>=Duration::from_millis(250)){Some(Level::Killed95)}else if total*100>=cap.saturating_mul(80){Some(Level::Paused80)}else if total*100>=cap.saturating_mul(60){Some(Level::Warning60)}else{None};
        if let Some(level)=level { let (cpid,ccmd)=culprit.map(|(p,_,_,c)|(*p,Some(c.clone()))).unwrap_or((entry.child_pid,None));
            entry.resource_events.lock().push(nexus_types::ResourcePressureEvent{pid:entry.child_pid,pgid:entry.child_pid,tree_rss_bytes:total,slope_bytes_per_sec:slope,level,culprit_pid:Some(cpid),culprit_cmd:ccmd});
            match level {Level::Paused80 if paused_at.is_none()=>{signal_tracked(entry.child_pid,libc::SIGSTOP,&members);paused_at=Some(now);},Level::Killed95=>{signal_tracked(entry.child_pid,libc::SIGKILL,&members);break;},_=>{}}
        }
        std::thread::sleep(interval);
    }
}

/// Standalone Unix Domain Socket server run by `nexus-pty-shim --socket <path>`.
pub struct PtyShimServer {
    manager: PtySessionManager,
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
