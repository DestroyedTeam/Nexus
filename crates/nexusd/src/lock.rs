//! Exclusive `flock(LOCK_EX | LOCK_NB)` single-instance daemon lock and macOS runtime hardening.

use crate::NexusdError;
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

pub struct SingleInstanceLock {
    file: File,
    path: PathBuf,
}

impl SingleInstanceLock {
    /// Acquires a non-blocking exclusive `flock` on `<lock_path>`.
    /// Fails immediately with `NexusdError::AlreadyRunning` if another `nexusd` owns it.
    pub fn acquire(lock_path: impl AsRef<Path>) -> Result<Self, NexusdError> {
        let path = lock_path.as_ref().to_path_buf();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(&path)?;

        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EWOULDBLOCK)
                || err.raw_os_error() == Some(libc::EAGAIN)
            {
                return Err(NexusdError::AlreadyRunning {
                    lock_path: path.display().to_string(),
                });
            }
            return Err(NexusdError::Io(err));
        }

        file.set_len(0)?;
        file.seek(SeekFrom::Start(0))?;
        writeln!(file, "pid={}", std::process::id())?;
        file.flush()?;

        Ok(Self { file, path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Explicitly unlocks `flock` right before handing off sockets to an upgraded `nexusd`.
    pub fn release_for_hot_upgrade(self) -> Result<(), NexusdError> {
        let rc = unsafe { libc::flock(self.file.as_raw_fd(), libc::LOCK_UN) };
        if rc != 0 {
            return Err(NexusdError::Io(std::io::Error::last_os_error()));
        }
        Ok(())
    }
}

impl Drop for SingleInstanceLock {
    fn drop(&mut self) {
        unsafe {
            let _ = libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

/// Optional production anti-debugger attach (`PT_DENY_ATTACH = 31` on macOS).
#[cfg(target_os = "macos")]
pub fn enable_macos_pt_deny_attach() -> std::io::Result<()> {
    const PT_DENY_ATTACH: libc::c_int = 31;
    unsafe extern "C" {
        fn ptrace(
            request: libc::c_int,
            pid: libc::pid_t,
            addr: *mut libc::c_char,
            data: libc::c_int,
        ) -> libc::c_int;
    }
    let rc = unsafe { ptrace(PT_DENY_ATTACH, 0, std::ptr::null_mut(), 0) };
    if rc == -1 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
