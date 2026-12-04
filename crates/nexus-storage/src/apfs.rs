//! Startup local APFS SSD verification to prevent SQLite WAL corruption over network,
//! FUSE, FAT/exFAT, or iCloud-synced (`Mobile Documents` / `CloudDocs`) mounts.

use crate::StorageError;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

/// Filesystem metadata inspected via `libc::statfs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsStatInfo {
    pub fstype: String,
    pub mount_point: String,
    pub is_local: bool,
}

const REJECTED_FILESYSTEMS: &[&str] = &[
    "nfs", "smbfs", "webdav", "afpfs", "fusefs", "macfuse", "osxfuse", "exfat", "msdos",
];

fn resolve_existing_ancestor(path: &Path) -> Result<PathBuf, StorageError> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };

    for ancestor in abs.ancestors() {
        if !ancestor.as_os_str().is_empty() && ancestor.exists() {
            return Ok(ancestor.to_path_buf());
        }
    }

    Err(StorageError::Io(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        format!("no existing ancestor directory found for '{}'", path.display()),
    )))
}

#[cfg(target_os = "macos")]
fn c_char_buf_to_string(buf: &[libc::c_char]) -> String {
    let bytes: &[u8] = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), buf.len()) };
    let nul_pos = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..nul_pos]).into_owned()
}

/// Inspect the filesystem backing `path` (walking up to the nearest existing ancestor if `path`
/// has not been created yet).
pub fn inspect_filesystem(path: &Path) -> Result<FsStatInfo, StorageError> {
    let existing = resolve_existing_ancestor(path)?;

    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let c_path = CString::new(existing.as_os_str().as_bytes()).map_err(|_| {
            StorageError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "path contains interior NUL byte",
            ))
        })?;

        let mut sfs: libc::statfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statfs(c_path.as_ptr(), &mut sfs) };
        if rc != 0 {
            return Err(StorageError::Io(std::io::Error::last_os_error()));
        }

        let fstype = c_char_buf_to_string(&sfs.f_fstypename);
        let mount_point = c_char_buf_to_string(&sfs.f_mntonname);
        let is_local = (sfs.f_flags & (libc::MNT_LOCAL as u32)) != 0;

        Ok(FsStatInfo {
            fstype,
            mount_point,
            is_local,
        })
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = existing;
        Ok(FsStatInfo {
            fstype: "unknown".to_string(),
            mount_point: "/".to_string(),
            is_local: true,
        })
    }
}

fn contains_icloud_component(path: &Path) -> bool {
    path.components().any(|comp| {
        if let Component::Normal(os) = comp {
            let s = os.to_string_lossy();
            let lower = s.to_ascii_lowercase();
            lower == "mobile documents" || lower == "clouddocs" || lower.ends_with("~clouddocs")
        } else {
            false
        }
    })
}

/// Validate that `path` and its inspected `FsStatInfo` represent a local macOS APFS volume
/// outside iCloud Drive and network/FUSE mounts.
pub fn validate_apfs_ssd(path: &Path, info: &FsStatInfo) -> Result<(), StorageError> {
    let display_path = path.display().to_string();

    if contains_icloud_component(path) || contains_icloud_component(Path::new(&info.mount_point)) {
        return Err(StorageError::UnsupportedFilesystem {
            path: display_path,
            fstype: info.fstype.clone(),
            reason: "iCloud-synced directory (Mobile Documents / CloudDocs) is unsafe for SQLite WAL"
                .to_string(),
        });
    }

    let fstype_lower = info.fstype.trim().to_ascii_lowercase();
    if REJECTED_FILESYSTEMS.contains(&fstype_lower.as_str()) || fstype_lower.starts_with("fuse") {
        return Err(StorageError::UnsupportedFilesystem {
            path: display_path,
            fstype: info.fstype.clone(),
            reason: format!(
                "network, virtual, or non-POSIX filesystem '{}' cannot host SQLite WAL safely",
                info.fstype
            ),
        });
    }

    if !info.is_local {
        return Err(StorageError::UnsupportedFilesystem {
            path: display_path,
            fstype: info.fstype.clone(),
            reason: "filesystem mount is not local (MNT_LOCAL flag missing)".to_string(),
        });
    }

    if !info.fstype.eq_ignore_ascii_case("apfs") {
        return Err(StorageError::UnsupportedFilesystem {
            path: display_path,
            fstype: info.fstype.clone(),
            reason: format!(
                "local APFS volume required for durable WAL & F_FULLFSYNC, found '{}'",
                info.fstype
            ),
        });
    }

    Ok(())
}

/// Inspect `path` via `statfs` and verify it resides on a local non-iCloud APFS SSD volume.
pub fn verify_local_apfs_ssd(path: &Path) -> Result<FsStatInfo, StorageError> {
    let info = inspect_filesystem(path)?;
    validate_apfs_ssd(path, &info)?;
    Ok(info)
}
