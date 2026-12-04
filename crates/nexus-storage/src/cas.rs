//! Content-Addressable Storage (BLAKE3 CAS) blob pool with sharded layout,
//! `F_FULLFSYNC` atomic writes, >16 KiB text externalization, and read-time tamper verification.

use crate::StorageError;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use ulid::Ulid;

/// Default byte threshold (`16 KiB`) above which text payloads are externalized to CAS blobs.
pub const DEFAULT_INLINE_LIMIT: usize = 16 * 1024;

const PREVIEW_MAX_BYTES: usize = 256;

/// Representation of potentially large text payloads that spill over `DEFAULT_INLINE_LIMIT`
/// into the sharded BLAKE3 blob pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExternalizedText {
    Inline(String),
    CasBlob {
        hash: String,
        byte_len: usize,
        preview: String,
    },
}

/// Sharded BLAKE3 content-addressable blob store at `<root>/blobs/<hash[0..2]>/<hash>`.
#[derive(Debug, Clone)]
pub struct CasBlobStore {
    root_dir: PathBuf,
    blobs_dir: PathBuf,
}

pub(crate) fn full_fsync_file(file: &File) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_FULLFSYNC) };
        if rc == 0 {
            return Ok(());
        }
    }
    file.sync_all()
}

fn normalize_blake3_hex(hash: &str) -> Result<String, StorageError> {
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(StorageError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("invalid 64-character BLAKE3 hex digest: '{hash}'"),
        )));
    }
    Ok(hash.to_ascii_lowercase())
}

fn truncate_preview(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end + 3);
    out.push_str(&text[..end]);
    out.push('…');
    out
}

impl CasBlobStore {
    /// Initialize `<root_dir>/blobs`.
    pub fn new(root_dir: impl AsRef<Path>) -> Result<Self, StorageError> {
        let root_dir = root_dir.as_ref().to_path_buf();
        let blobs_dir = root_dir.join("blobs");
        fs::create_dir_all(&blobs_dir)?;
        Ok(Self {
            root_dir,
            blobs_dir,
        })
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    pub fn blobs_dir(&self) -> &Path {
        &self.blobs_dir
    }

    /// Resolve the sharded path `<root>/blobs/<hash[0..2]>/<hash>` after validating `hash`.
    pub fn blob_path(&self, hash: &str) -> Result<PathBuf, StorageError> {
        let normalized = normalize_blake3_hex(hash)?;
        Ok(self.blobs_dir.join(&normalized[0..2]).join(&normalized))
    }

    /// Atomically write `bytes` into the CAS pool via `<root>/blobs/tmp_<ulid>` + `F_FULLFSYNC`
    /// + `rename`, returning its 64-character lowercase hex BLAKE3 digest.
    pub fn put(&self, bytes: &[u8]) -> Result<String, StorageError> {
        let hash = blake3::hash(bytes).to_hex().to_string();
        let shard_dir = self.blobs_dir.join(&hash[0..2]);
        let final_path = shard_dir.join(&hash);

        // Deduplicate if an intact verified copy already exists on disk.
        if final_path.exists() && self.get(&hash).is_ok() {
            return Ok(hash);
        }

        fs::create_dir_all(&shard_dir)?;
        let tmp_path = self.blobs_dir.join(format!("tmp_{}", Ulid::new()));

        let write_res = (|| -> Result<(), StorageError> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)?;
            file.write_all(bytes)?;
            file.flush()?;
            full_fsync_file(&file)?;
            drop(file);
            fs::rename(&tmp_path, &final_path)?;
            Ok(())
        })();

        if write_res.is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
        write_res?;

        Ok(hash)
    }

    /// Read a blob by its 64-char hex BLAKE3 hash and verify its cryptographic integrity.
    /// Any bit-rot or tampering returns `StorageError::CasTamperDetected`.
    pub fn get(&self, hash: &str) -> Result<Vec<u8>, StorageError> {
        let expected = normalize_blake3_hex(hash)?;
        let final_path = self.blobs_dir.join(&expected[0..2]).join(&expected);

        let bytes = match fs::read(&final_path) {
            Ok(data) => data,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(StorageError::BlobNotFound(expected));
            }
            Err(err) => return Err(StorageError::Io(err)),
        };

        let actual = blake3::hash(&bytes).to_hex().to_string();
        if actual != expected {
            return Err(StorageError::CasTamperDetected { expected, actual });
        }

        Ok(bytes)
    }

    /// Keep `text` inline if `text.len() <= max_inline_bytes`, otherwise spill to a CAS blob.
    pub fn externalize_text(
        &self,
        text: &str,
        max_inline_bytes: usize,
    ) -> Result<ExternalizedText, StorageError> {
        if text.len() <= max_inline_bytes {
            Ok(ExternalizedText::Inline(text.to_owned()))
        } else {
            let hash = self.put(text.as_bytes())?;
            let preview = truncate_preview(text, PREVIEW_MAX_BYTES);
            Ok(ExternalizedText::CasBlob {
                hash,
                byte_len: text.len(),
                preview,
            })
        }
    }

    /// Reconstruct full UTF-8 text from an `ExternalizedText`, verifying CAS integrity if externalized.
    pub fn resolve_text(&self, ext: &ExternalizedText) -> Result<String, StorageError> {
        match ext {
            ExternalizedText::Inline(s) => Ok(s.clone()),
            ExternalizedText::CasBlob { hash, .. } => {
                let bytes = self.get(hash)?;
                String::from_utf8(bytes).map_err(|err| {
                    StorageError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, err))
                })
            }
        }
    }
}
