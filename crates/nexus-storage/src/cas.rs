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
            let mut oo = OpenOptions::new();
            oo.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                oo.mode(0o600);
            }
            let mut file = oo.open(&tmp_path)?;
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

    /// Atomically stores `bytes` in the compressed CAS pool (`<root>/blobs/z/<hash[0..2]>/<hash>`),
    /// keyed by the 64-char hex BLAKE3 digest of the *uncompressed* content. Deduplicates identical
    /// snapshots across sessions and batches with 0o600 permissions + `F_FULLFSYNC`.
    pub fn put_compressed(&self, bytes: &[u8]) -> Result<String, StorageError> {
        let hash = blake3::hash(bytes).to_hex().to_string();
        let shard_dir = self.blobs_dir.join("z").join(&hash[0..2]);
        let final_path = shard_dir.join(&hash);

        if final_path.exists() && self.get_compressed(&hash).is_ok() {
            return Ok(hash);
        }

        let encoded = compress_nxz(bytes);
        fs::create_dir_all(&shard_dir)?;
        let tmp_path = self.blobs_dir.join(format!("tmp_z_{}", Ulid::new()));

        let write_res = (|| -> Result<(), StorageError> {
            let mut oo = OpenOptions::new();
            oo.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                oo.mode(0o600);
            }
            let mut file = oo.open(&tmp_path)?;
            file.write_all(&encoded)?;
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

    /// Reads and decompresses a blob stored by `put_compressed` (falling back to uncompressed
    /// `get` if present), verifying the BLAKE3 digest of the reconstructed bytes.
    pub fn get_compressed(&self, hash: &str) -> Result<Vec<u8>, StorageError> {
        let expected = normalize_blake3_hex(hash)?;
        let compressed_path = self.blobs_dir.join("z").join(&expected[0..2]).join(&expected);

        let raw_on_disk = match fs::read(&compressed_path) {
            Ok(data) => data,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return self.get(&expected);
            }
            Err(err) => return Err(StorageError::Io(err)),
        };

        let decoded = decompress_nxz(&raw_on_disk).map_err(|msg| {
            StorageError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, msg))
        })?;
        let actual = blake3::hash(&decoded).to_hex().to_string();
        if actual != expected {
            return Err(StorageError::CasTamperDetected { expected, actual });
        }
        Ok(decoded)
    }
}

const NXZ_MAGIC_RAW: &[u8; 4] = b"NXZ0";
const NXZ_MAGIC_LZ: &[u8; 4] = b"NXZ1";

/// Pure-Rust fast LZ77 block compressor (`NXZ1`), falling back to `NXZ0` raw framing when
/// incompressible. Eliminates external compression crate churn while shrinking JSON/source
/// snapshots 4x–10x on disk.
pub(crate) fn compress_nxz(input: &[u8]) -> Vec<u8> {
    if input.len() < 32 || input.len() > (64 * 1024 * 1024) {
        let mut raw = Vec::with_capacity(8 + input.len());
        raw.extend_from_slice(NXZ_MAGIC_RAW);
        raw.extend_from_slice(&(input.len() as u32).to_le_bytes());
        raw.extend_from_slice(input);
        return raw;
    }

    const TABLE_BITS: usize = 14;
    const TABLE_SIZE: usize = 1 << TABLE_BITS;
    let mut table = vec![u32::MAX; TABLE_SIZE];
    let mut out = Vec::with_capacity(8 + input.len() / 2);
    out.extend_from_slice(NXZ_MAGIC_LZ);
    out.extend_from_slice(&(input.len() as u32).to_le_bytes());

    let mut pos = 0usize;
    let mut lit_start = 0usize;
    let limit = input.len().saturating_sub(4);

    let hash4 = |b: &[u8], p: usize| -> usize {
        let v = u32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]]);
        ((v.wrapping_mul(2654435761)) >> (32 - TABLE_BITS)) as usize
    };

    let flush_literals = |out: &mut Vec<u8>, lits: &[u8]| {
        let mut off = 0usize;
        while off < lits.len() {
            let chunk = (lits.len() - off).min(128);
            out.push((chunk - 1) as u8);
            out.extend_from_slice(&lits[off..off + chunk]);
            off += chunk;
        }
    };

    while pos <= limit {
        let h = hash4(input, pos);
        let prev = table[h];
        table[h] = pos as u32;

        if prev != u32::MAX {
            let prev = prev as usize;
            let dist = pos - prev;
            if dist > 0 && dist <= 65535 && input[prev..prev + 4] == input[pos..pos + 4] {
                let mut mlen = 4usize;
                let max_len = (input.len() - pos).min(130);
                while mlen < max_len && input[prev + mlen] == input[pos + mlen] {
                    mlen += 1;
                }
                if pos > lit_start {
                    flush_literals(&mut out, &input[lit_start..pos]);
                }
                // Match token: 0x80 | (mlen - 3) [len in 3..=130], followed by u16 LE distance.
                out.push(0x80 | ((mlen - 3) as u8));
                out.extend_from_slice(&(dist as u16).to_le_bytes());
                pos += mlen;
                lit_start = pos;
                continue;
            }
        }
        pos += 1;
    }

    if lit_start < input.len() {
        flush_literals(&mut out, &input[lit_start..]);
    }

    if out.len() >= 8 + input.len() {
        let mut raw = Vec::with_capacity(8 + input.len());
        raw.extend_from_slice(NXZ_MAGIC_RAW);
        raw.extend_from_slice(&(input.len() as u32).to_le_bytes());
        raw.extend_from_slice(input);
        raw
    } else {
        out
    }
}

pub(crate) fn decompress_nxz(encoded: &[u8]) -> Result<Vec<u8>, String> {
    if encoded.len() < 8 {
        return Err("truncated NXZ header".to_string());
    }
    let magic = &encoded[0..4];
    let expected_len = u32::from_le_bytes([encoded[4], encoded[5], encoded[6], encoded[7]]) as usize;
    if expected_len > 128 * 1024 * 1024 {
        return Err(format!("NXZ uncompressed size {expected_len} exceeds safety limit"));
    }
    if magic == NXZ_MAGIC_RAW {
        let body = &encoded[8..];
        if body.len() != expected_len {
            return Err("NXZ0 length mismatch".to_string());
        }
        return Ok(body.to_vec());
    }
    if magic != NXZ_MAGIC_LZ {
        return Err("invalid NXZ magic".to_string());
    }
    let mut out = Vec::with_capacity(expected_len);
    let mut i = 8usize;
    while i < encoded.len() {
        let tag = encoded[i];
        i += 1;
        if (tag & 0x80) == 0 {
            let lit_len = (tag as usize) + 1;
            if i + lit_len > encoded.len() {
                return Err("truncated NXZ1 literal run".to_string());
            }
            out.extend_from_slice(&encoded[i..i + lit_len]);
            i += lit_len;
        } else {
            let match_len = ((tag & 0x7F) as usize) + 3;
            if i + 2 > encoded.len() {
                return Err("truncated NXZ1 match distance".to_string());
            }
            let dist = u16::from_le_bytes([encoded[i], encoded[i + 1]]) as usize;
            i += 2;
            if dist == 0 || dist > out.len() {
                return Err("invalid NXZ1 back-reference distance".to_string());
            }
            for _ in 0..match_len {
                let b = out[out.len() - dist];
                out.push(b);
            }
        }
    }
    if out.len() != expected_len {
        return Err(format!(
            "NXZ1 decoded size mismatch: expected {expected_len}, got {}",
            out.len()
        ));
    }
    Ok(out)
}
