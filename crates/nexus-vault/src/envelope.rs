//! Per-credential envelope encryption (`K_cred_envelope` wraps independent random 32-byte `DEK`s)
//! and `role("secret")` redacted existence sidecars.

use crate::VaultError;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::RngCore;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// Public non-sensitive metadata exposed to `nexus-config` MCP and UI surfaces (`role("secret")`).
/// Never contains or leaks raw credential material.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CredentialSidecar {
    pub cred_id: String,
    pub label: String,
    pub present: bool,
    pub updated_at_ms: i64,
    /// Keyed BLAKE3 prefix so operators can tell whether two slots hold the same secret
    /// without exposing raw bytes or enabling offline dictionary guessing on short secrets.
    pub fingerprint_prefix: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct SealedCredentialRecord {
    pub cred_id: String,
    pub label: String,
    pub updated_at_ms: i64,
    pub fingerprint_prefix: String,
    pub wrapped_dek_nonce_hex: String,
    pub wrapped_dek_ct_hex: String,
    pub secret_nonce_hex: String,
    pub secret_ct_hex: String,
}

impl SealedCredentialRecord {
    pub fn seal(
        cred_id: &str,
        label: &str,
        plaintext: &[u8],
        cred_envelope_kek: &[u8; 32],
        generation: u64,
        now_ms: i64,
    ) -> Result<Self, VaultError> {
        let mut dek = Zeroizing::new([0u8; 32]);
        rand::rng().fill_bytes(&mut dek[..]);

        let mut dek_nonce = [0u8; 24];
        let mut secret_nonce = [0u8; 24];
        rand::rng().fill_bytes(&mut dek_nonce);
        rand::rng().fill_bytes(&mut secret_nonce);

        let kek_cipher = XChaCha20Poly1305::new(cred_envelope_kek.into());
        let dek_aad = Self::dek_aad(cred_id, generation);
        let wrapped_dek = kek_cipher
            .encrypt(
                XNonce::from_slice(&dek_nonce),
                Payload {
                    msg: &dek[..],
                    aad: &dek_aad,
                },
            )
            .map_err(|_| VaultError::CryptoError("DEK envelope wrap failed".into()))?;

        let dek_cipher = XChaCha20Poly1305::new((&dek[..]).into());
        let secret_aad = Self::secret_aad(cred_id, generation);
        let secret_ct = dek_cipher
            .encrypt(
                XNonce::from_slice(&secret_nonce),
                Payload {
                    msg: plaintext,
                    aad: &secret_aad,
                },
            )
            .map_err(|_| VaultError::CryptoError("credential secret encrypt failed".into()))?;

        let keyed_fp = blake3::keyed_hash(cred_envelope_kek, plaintext);
        let fingerprint_prefix = keyed_fp.to_hex()[..12].to_string();

        Ok(Self {
            cred_id: cred_id.to_string(),
            label: label.to_string(),
            updated_at_ms: now_ms,
            fingerprint_prefix,
            wrapped_dek_nonce_hex: hex::encode(dek_nonce),
            wrapped_dek_ct_hex: hex::encode(wrapped_dek),
            secret_nonce_hex: hex::encode(secret_nonce),
            secret_ct_hex: hex::encode(secret_ct),
        })
    }

    pub fn unseal(
        &self,
        cred_envelope_kek: &[u8; 32],
        generation: u64,
    ) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        let dek_nonce = decode_24(&self.wrapped_dek_nonce_hex)?;
        let secret_nonce = decode_24(&self.secret_nonce_hex)?;
        let wrapped_dek = hex::decode(&self.wrapped_dek_ct_hex).map_err(|_| {
            VaultError::VaultTamperLockdown {
                reason: format!("corrupted wrapped DEK hex for {}", self.cred_id),
            }
        })?;
        let secret_ct = hex::decode(&self.secret_ct_hex).map_err(|_| {
            VaultError::VaultTamperLockdown {
                reason: format!("corrupted credential ciphertext hex for {}", self.cred_id),
            }
        })?;

        let kek_cipher = XChaCha20Poly1305::new(cred_envelope_kek.into());
        let dek_aad = Self::dek_aad(&self.cred_id, generation);
        let dek_vec = Zeroizing::new(
            kek_cipher
                .decrypt(
                    XNonce::from_slice(&dek_nonce),
                    Payload {
                        msg: &wrapped_dek,
                        aad: &dek_aad,
                    },
                )
                .map_err(|_| VaultError::VaultTamperLockdown {
                    reason: format!("DEK AEAD tag mismatch for credential {}", self.cred_id),
                })?,
        );
        if dek_vec.len() != 32 {
            return Err(VaultError::VaultTamperLockdown {
                reason: format!("unsealed DEK invalid length {} != 32", dek_vec.len()),
            });
        }
        let mut dek = Zeroizing::new([0u8; 32]);
        dek.copy_from_slice(&dek_vec);

        let dek_cipher = XChaCha20Poly1305::new((&dek[..]).into());
        let secret_aad = Self::secret_aad(&self.cred_id, generation);
        let plaintext = dek_cipher
            .decrypt(
                XNonce::from_slice(&secret_nonce),
                Payload {
                    msg: &secret_ct,
                    aad: &secret_aad,
                },
            )
            .map_err(|_| VaultError::VaultTamperLockdown {
                reason: format!("credential payload AEAD tag mismatch for {}", self.cred_id),
            })?;

        Ok(Zeroizing::new(plaintext))
    }

    pub fn rewrap_for_generation(
        &self,
        cred_envelope_kek: &[u8; 32],
        old_generation: u64,
        new_generation: u64,
    ) -> Result<Self, VaultError> {
        let plain = self.unseal(cred_envelope_kek, old_generation)?;
        Self::seal(
            &self.cred_id,
            &self.label,
            &plain,
            cred_envelope_kek,
            new_generation,
            self.updated_at_ms,
        )
    }

    pub fn to_sidecar(&self) -> CredentialSidecar {
        CredentialSidecar {
            cred_id: self.cred_id.clone(),
            label: self.label.clone(),
            present: true,
            updated_at_ms: self.updated_at_ms,
            fingerprint_prefix: self.fingerprint_prefix.clone(),
        }
    }

    fn dek_aad(cred_id: &str, generation: u64) -> Vec<u8> {
        let mut aad = Vec::with_capacity(32 + cred_id.len());
        aad.extend_from_slice(b"NXV2:CRED:DEK:");
        aad.extend_from_slice(&generation.to_be_bytes());
        aad.push(b':');
        aad.extend_from_slice(cred_id.as_bytes());
        aad
    }

    fn secret_aad(cred_id: &str, generation: u64) -> Vec<u8> {
        let mut aad = Vec::with_capacity(32 + cred_id.len());
        aad.extend_from_slice(b"NXV2:CRED:SECRET:");
        aad.extend_from_slice(&generation.to_be_bytes());
        aad.push(b':');
        aad.extend_from_slice(cred_id.as_bytes());
        aad
    }
}

fn decode_24(hex_str: &str) -> Result<[u8; 24], VaultError> {
    let raw = hex::decode(hex_str).map_err(|_| VaultError::VaultTamperLockdown {
        reason: "invalid 24-byte XNonce hex".into(),
    })?;
    if raw.len() != 24 {
        return Err(VaultError::VaultTamperLockdown {
            reason: format!("invalid XNonce byte length {} != 24", raw.len()),
        });
    }
    let mut out = [0u8; 24];
    out.copy_from_slice(&raw);
    Ok(out)
}
