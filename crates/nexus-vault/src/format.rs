//! Binary `NXV2` (`vault.nxcfg`) split-domain `XChaCha20-Poly1305` wire container
//! with AAD-bound monotonic `Generation` and `VMK_L2_Seal` baseline MAC.

use crate::VaultError;
use crate::keys::{KeyHierarchy, constant_time_eq};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::BTreeMap;

pub const VAULT_MAGIC: &[u8; 4] = b"NXV2";
pub const VAULT_FORMAT_VERSION: u16 = 2;
const MANIFEST_DOMAIN: &str = "__nxv2_manifest__";

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct VaultManifest {
    pub generation: u64,
    pub revision: u64,
    pub l2_baseline_mac_hex: String,
    /// Maps domain name -> BLAKE3 hex of `(nonce || ciphertext)` to prevent domain stripping/swapping.
    pub domain_frame_digests: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub(crate) struct DecodedVaultContainer {
    pub generation: u64,
    pub revision: u64,
    pub domains: BTreeMap<String, Vec<u8>>,
}

pub(crate) fn compute_l2_baseline_mac(
    l2_seal_key: &[u8; 32],
    generation: u64,
    security_l2_bytes: &[u8],
) -> String {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(l2_seal_key).expect("32-byte HMAC key");
    mac.update(b"NXV2:L2_BASELINE_SEAL:");
    mac.update(&generation.to_be_bytes());
    mac.update(b":");
    mac.update(security_l2_bytes);
    hex::encode(mac.finalize().into_bytes())
}

pub(crate) fn encode_vault_container(
    keys: &KeyHierarchy,
    l2_seal_key: &[u8; 32],
    generation: u64,
    revision: u64,
    domains: &BTreeMap<String, Vec<u8>>,
) -> Result<Vec<u8>, VaultError> {
    let domain_count = u16::try_from(domains.len())
        .map_err(|_| VaultError::CryptoError("too many vault domains".into()))?;

    let security_l2_plain = domains
        .get("security_l2")
        .map(Vec::as_slice)
        .unwrap_or(b"{}");
    let l2_baseline_mac_hex = compute_l2_baseline_mac(l2_seal_key, generation, security_l2_plain);

    let mut encrypted_domains: Vec<(String, [u8; 24], Vec<u8>)> = Vec::with_capacity(domains.len());
    let mut domain_frame_digests = BTreeMap::new();

    for (name, plain_bytes) in domains {
        let domain_key = keys.derive_cfg_domain_key(name);
        let cipher = XChaCha20Poly1305::new((&domain_key[..]).into());
        let mut nonce = [0u8; 24];
        rand::rng().fill_bytes(&mut nonce);
        let aad = domain_aad(generation, name);
        let ct = cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: plain_bytes,
                    aad: &aad,
                },
            )
            .map_err(|_| VaultError::CryptoError(format!("encrypt domain {name} failed")))?;

        let mut hasher = blake3::Hasher::new();
        hasher.update(&nonce);
        hasher.update(&ct);
        domain_frame_digests.insert(name.clone(), hasher.finalize().to_hex().to_string());
        encrypted_domains.push((name.clone(), nonce, ct));
    }

    let manifest = VaultManifest {
        generation,
        revision,
        l2_baseline_mac_hex,
        domain_frame_digests,
    };
    let manifest_plain = serde_json::to_vec(&manifest)?;
    let manifest_key = keys.derive_cfg_domain_key(MANIFEST_DOMAIN);
    let manifest_cipher = XChaCha20Poly1305::new((&manifest_key[..]).into());
    let mut manifest_nonce = [0u8; 24];
    rand::rng().fill_bytes(&mut manifest_nonce);
    let m_aad = manifest_aad(generation, domain_count);
    let manifest_ct = manifest_cipher
        .encrypt(
            XNonce::from_slice(&manifest_nonce),
            Payload {
                msg: &manifest_plain,
                aad: &m_aad,
            },
        )
        .map_err(|_| VaultError::CryptoError("manifest AEAD encrypt failed".into()))?;

    let mut out = Vec::with_capacity(128 + manifest_ct.len() + encrypted_domains.len() * 128);
    out.extend_from_slice(VAULT_MAGIC);
    out.extend_from_slice(&VAULT_FORMAT_VERSION.to_be_bytes());
    out.extend_from_slice(&generation.to_be_bytes());
    out.extend_from_slice(&domain_count.to_be_bytes());
    out.extend_from_slice(&manifest_nonce);
    out.extend_from_slice(&(manifest_ct.len() as u32).to_be_bytes());
    out.extend_from_slice(&manifest_ct);

    for (name, nonce, ct) in encrypted_domains {
        let name_bytes = name.as_bytes();
        out.extend_from_slice(&(name_bytes.len() as u16).to_be_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&(ct.len() as u32).to_be_bytes());
        out.extend_from_slice(&ct);
    }

    Ok(out)
}

pub(crate) fn decode_vault_container(
    raw: &[u8],
    keys: &KeyHierarchy,
    l2_seal_key: &[u8; 32],
    expected_min_generation: u64,
) -> Result<DecodedVaultContainer, VaultError> {
    // Minimum header: 4(magic) + 2(ver) + 8(gen) + 2(count) + 24(nonce) + 4(len) + 16(poly1305) = 60B
    if raw.len() < 60 {
        return Err(VaultError::VaultTamperLockdown {
            reason: format!("vault.nxcfg truncated ({} bytes < 60)", raw.len()),
        });
    }
    if &raw[0..4] != VAULT_MAGIC {
        return Err(VaultError::VaultTamperLockdown {
            reason: "invalid NXV2 magic header".into(),
        });
    }
    let version = u16::from_be_bytes([raw[4], raw[5]]);
    if version != VAULT_FORMAT_VERSION {
        return Err(VaultError::VaultTamperLockdown {
            reason: format!("unsupported vault format version {version}"),
        });
    }
    let mut gen_bytes = [0u8; 8];
    gen_bytes.copy_from_slice(&raw[6..14]);
    let generation = u64::from_be_bytes(gen_bytes);
    if generation == 0 {
        return Err(VaultError::VaultTamperLockdown {
            reason: "generation 0 is illegal in persisted NXV2 container".into(),
        });
    }

    let domain_count = u16::from_be_bytes([raw[14], raw[15]]);
    let mut manifest_nonce = [0u8; 24];
    manifest_nonce.copy_from_slice(&raw[16..40]);
    let manifest_ct_len = u32::from_be_bytes([raw[40], raw[41], raw[42], raw[43]]) as usize;

    let mut cursor = 44usize;
    let manifest_end = cursor
        .checked_add(manifest_ct_len)
        .ok_or_else(|| VaultError::VaultTamperLockdown {
            reason: "manifest ciphertext length overflow".into(),
        })?;
    if manifest_end > raw.len() {
        return Err(VaultError::VaultTamperLockdown {
            reason: "manifest ciphertext extends past EOF".into(),
        });
    }
    let manifest_ct = &raw[cursor..manifest_end];
    cursor = manifest_end;

    let manifest_key = keys.derive_cfg_domain_key(MANIFEST_DOMAIN);
    let manifest_cipher = XChaCha20Poly1305::new((&manifest_key[..]).into());
    let m_aad = manifest_aad(generation, domain_count);
    let manifest_plain = manifest_cipher
        .decrypt(
            XNonce::from_slice(&manifest_nonce),
            Payload {
                msg: manifest_ct,
                aad: &m_aad,
            },
        )
        .map_err(|_| VaultError::VaultTamperLockdown {
            reason: "manifest XChaCha20-Poly1305 authentication failed (tamper detected)".into(),
        })?;

    // Check anti-rollback AFTER verifying authenticity (and ALSO if someone forged header generation,
    // AAD above already rejected it). Checking here ensures clean rollback reporting on valid old backups!
    if generation < expected_min_generation {
        return Err(VaultError::VaultTamperLockdown {
            reason: format!(
                "vault rollback attack detected: file generation {generation} < anchored generation {expected_min_generation}"
            ),
        });
    }

    let manifest: VaultManifest =
        serde_json::from_slice(&manifest_plain).map_err(|_| VaultError::VaultTamperLockdown {
            reason: "corrupted manifest JSON inside NXV2".into(),
        })?;
    if manifest.generation != generation || manifest.domain_frame_digests.len() != domain_count as usize
    {
        return Err(VaultError::VaultTamperLockdown {
            reason: "manifest generation or domain count mismatch".into(),
        });
    }

    let mut domains = BTreeMap::new();
    for _ in 0..domain_count {
        if cursor + 2 > raw.len() {
            return Err(VaultError::VaultTamperLockdown {
                reason: "truncated domain name length".into(),
            });
        }
        let name_len = u16::from_be_bytes([raw[cursor], raw[cursor + 1]]) as usize;
        cursor += 2;
        if cursor + name_len + 24 + 4 > raw.len() {
            return Err(VaultError::VaultTamperLockdown {
                reason: "truncated domain frame header".into(),
            });
        }
        let name = std::str::from_utf8(&raw[cursor..cursor + name_len])
            .map_err(|_| VaultError::VaultTamperLockdown {
                reason: "non-UTF8 domain name".into(),
            })?
            .to_string();
        cursor += name_len;

        let mut nonce = [0u8; 24];
        nonce.copy_from_slice(&raw[cursor..cursor + 24]);
        cursor += 24;

        let ct_len = u32::from_be_bytes([
            raw[cursor],
            raw[cursor + 1],
            raw[cursor + 2],
            raw[cursor + 3],
        ]) as usize;
        cursor += 4;

        let ct_end = cursor
            .checked_add(ct_len)
            .ok_or_else(|| VaultError::VaultTamperLockdown {
                reason: "domain ciphertext length overflow".into(),
            })?;
        if ct_end > raw.len() {
            return Err(VaultError::VaultTamperLockdown {
                reason: format!("domain '{name}' ciphertext truncated"),
            });
        }
        let ct = &raw[cursor..ct_end];
        cursor = ct_end;

        let expected_digest = manifest.domain_frame_digests.get(&name).ok_or_else(|| {
            VaultError::VaultTamperLockdown {
                reason: format!("unexpected unindexed domain '{name}'"),
            }
        })?;
        let mut hasher = blake3::Hasher::new();
        hasher.update(&nonce);
        hasher.update(ct);
        let actual_digest = hasher.finalize().to_hex().to_string();
        if !constant_time_eq(expected_digest.as_bytes(), actual_digest.as_bytes()) {
            return Err(VaultError::VaultTamperLockdown {
                reason: format!("domain '{name}' BLAKE3 frame digest mismatch"),
            });
        }

        let domain_key = keys.derive_cfg_domain_key(&name);
        let cipher = XChaCha20Poly1305::new((&domain_key[..]).into());
        let d_aad = domain_aad(generation, &name);
        let plain = cipher
            .decrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: ct,
                    aad: &d_aad,
                },
            )
            .map_err(|_| VaultError::VaultTamperLockdown {
                reason: format!("domain '{name}' XChaCha20-Poly1305 tag mismatch"),
            })?;

        if domains.insert(name.clone(), plain).is_some() {
            return Err(VaultError::VaultTamperLockdown {
                reason: format!("duplicate domain '{name}'"),
            });
        }
    }

    if cursor != raw.len() {
        return Err(VaultError::VaultTamperLockdown {
            reason: format!(
                "trailing unauthenticated bytes detected ({} extra bytes)",
                raw.len() - cursor
            ),
        });
    }

    let security_l2_plain = domains
        .get("security_l2")
        .map(Vec::as_slice)
        .unwrap_or(b"{}");
    let expected_l2_mac = compute_l2_baseline_mac(l2_seal_key, generation, security_l2_plain);
    if !constant_time_eq(
        expected_l2_mac.as_bytes(),
        manifest.l2_baseline_mac_hex.as_bytes(),
    ) {
        return Err(VaultError::VaultTamperLockdown {
            reason: "L2 security baseline seal verification failed".into(),
        });
    }

    Ok(DecodedVaultContainer {
        generation,
        revision: manifest.revision,
        domains,
    })
}

fn manifest_aad(generation: u64, domain_count: u16) -> [u8; 16] {
    let mut aad = [0u8; 16];
    aad[0..4].copy_from_slice(VAULT_MAGIC);
    aad[4..6].copy_from_slice(&VAULT_FORMAT_VERSION.to_be_bytes());
    aad[6..14].copy_from_slice(&generation.to_be_bytes());
    aad[14..16].copy_from_slice(&domain_count.to_be_bytes());
    aad
}

fn domain_aad(generation: u64, domain_name: &str) -> Vec<u8> {
    let name_bytes = domain_name.as_bytes();
    let mut aad = Vec::with_capacity(16 + name_bytes.len());
    aad.extend_from_slice(VAULT_MAGIC);
    aad.extend_from_slice(&VAULT_FORMAT_VERSION.to_be_bytes());
    aad.extend_from_slice(&generation.to_be_bytes());
    aad.extend_from_slice(&(name_bytes.len() as u16).to_be_bytes());
    aad.extend_from_slice(name_bytes);
    aad
}
