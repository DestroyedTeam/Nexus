//! `nexus-vault`: Zero-trust encrypted configuration & credential vault (`vault.nxcfg`).
//!
//! Defends against:
//! - **A1 (Disk plaintext / 1-bit ciphertext tamper)**: Split-domain `XChaCha20-Poly1305` (`NXV2`),
//!   manifest BLAKE3 frame digests, and L2 baseline HMAC seal trigger `VaultTamperLockdown`.
//! - **A2 (Stale ciphertext rollback / vault deletion)**: Monotonic `Generation` bound in AEAD AAD
//!   and anchored in macOS Data Protection Keychain (`VaultKeyProvider`).
//! - **Credential exfiltration**: Per-credential independent 32-byte DEK envelope encryption
//!   under `K_cred_envelope`, `Zeroizing` RAM lifetime, and `role("secret")` redacted sidecars.

pub mod envelope;
pub mod format;
pub mod keys;
pub mod schema;
pub mod vault;

pub use envelope::CredentialSidecar;
pub use format::{VAULT_FORMAT_VERSION, VAULT_MAGIC};
#[cfg(target_os = "macos")]
pub use keys::MacOsDataProtectionKeychainProvider;
pub use keys::{
    FileAnchorKeyProvider, InMemoryKeyProvider, KEYCHAIN_ACCOUNT_DEFAULT,
    KEYCHAIN_SERVICE_GENERATION, KEYCHAIN_SERVICE_L2_SEAL, KEYCHAIN_SERVICE_STANDARD,
    KeyHierarchy, TouchIdProof, VaultKeyProvider, is_missing_entitlement_error,
};
pub use schema::{
    REDACTED_SECRET_SENTINEL, apply_mode_for_path, builtin_config_catalog, category_for_path,
    classify_config_path, classify_patch_ops, explain_config_path, is_valid_github_repo_slug,
    normalize_language_code, normalize_theme_mode,
};
pub use vault::NexusVault;

use nexus_types::ConfigRiskLevel;
use thiserror::Error;

pub const CRATE_NAME: &str = "nexus-vault";

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("VAULT_TAMPER_LOCKDOWN: {reason}")]
    VaultTamperLockdown { reason: String },

    #[error("vault is locked down due to prior tamper or rollback detection")]
    VaultLockedDown,

    #[error("optimistic CAS revision conflict: expected {expected}, actual {actual}")]
    RevisionConflict { expected: u64, actual: u64 },

    #[error("unknown configuration path: {0}")]
    UnknownConfigPath(String),

    #[error("invalid configuration value at '{path}': {reason}")]
    InvalidConfigValue { path: String, reason: String },

    #[error("patch risk {actual:?} exceeds allowed tier {allowed:?} for this entrypoint")]
    ForbiddenRiskTier {
        actual: ConfigRiskLevel,
        allowed: ConfigRiskLevel,
    },

    #[error("rollback target revision {0} not found in L0 history")]
    RollbackRevisionNotFound(u64),

    #[error("credential not found: {0}")]
    CredentialNotFound(String),

    #[error("Touch ID / LocalAuthentication verification failed: {0}")]
    TouchIdVerificationFailed(String),

    #[error("Keychain error: {0}")]
    KeychainError(String),

    #[error("cryptographic failure: {0}")]
    CryptoError(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_types::ConfigPatchOp;
    use serde_json::json;
    use std::fs;
    use std::sync::Arc;
    use tempfile::TempDir;

    #[test]
    fn nxv2_header_envelope_credentials_and_l0_instant_rollback() {
        let tmp = TempDir::new().unwrap();
        let vault_path = tmp.path().join("vault.nxcfg");
        let provider = Arc::new(InMemoryKeyProvider::new());

        let vault = NexusVault::open(&vault_path, provider.clone()).unwrap();
        let disk_bytes = fs::read(&vault_path).unwrap();
        assert_eq!(&disk_bytes[0..4], b"NXV2");
        assert_eq!(vault.current_generation().unwrap(), 1);
        assert_eq!(vault.current_revision().unwrap(), 1);

        // Store two sensitive API keys -> verify zero plaintext on disk or in redacted view
        let canary_secret = b"sk-nexus-canary-ultra-secret-99887766";
        let sidecar = vault
            .store_credential("openai.api_key", "OpenAI Primary", canary_secret, 1_700_000_000)
            .unwrap();
        assert!(sidecar.present);
        assert_eq!(sidecar.fingerprint_prefix.len(), 12);

        let raw_after_cred = fs::read(&vault_path).unwrap();
        assert!(
            !raw_after_cred
                .windows(canary_secret.len())
                .any(|w| w == canary_secret),
            "canary secret MUST NEVER appear in plaintext inside vault.nxcfg"
        );

        let view = vault.redacted_config_view().unwrap();
        let view_str = serde_json::to_string(&view).unwrap();
        assert!(!view_str.contains("sk-nexus-canary"));
        assert!(view_str.contains(REDACTED_SECRET_SENTINEL));

        // Scoped ephemeral unseal recovers exact bytes
        vault
            .with_unsealed_credential("openai.api_key", |unsealed| {
                assert_eq!(unsealed, canary_secret);
            })
            .unwrap();

        // L0 patch + instant rollback (< 1ms) preserves credentials & L2 baseline
        let rev_before = vault.current_revision().unwrap();
        let rev_after = vault
            .apply_l0_patch(
                rev_before,
                &[ConfigPatchOp::Set {
                    path: vec!["ui".into(), "theme".into()],
                    value: json!("light"),
                }],
            )
            .unwrap();
        assert_eq!(
            vault.redacted_config_view().unwrap()["ui"]["theme"],
            json!("light")
        );

        let rolled_rev = vault.rollback_l0(1).unwrap();
        assert!(rolled_rev > rev_after);
        assert_eq!(
            vault.redacted_config_view().unwrap()["ui"]["theme"],
            json!("auto")
        );
        assert_eq!(
            vault.redacted_config_view().unwrap()["ui"]["language"],
            json!("zh-CN")
        );
        // Credential still intact across L0 rollback and re-generations!
        vault
            .with_unsealed_credential("openai.api_key", |unsealed| {
                assert_eq!(unsealed, canary_secret);
            })
            .unwrap();
    }

    #[test]
    fn attack_a1_every_region_single_bit_tamper_triggers_lockdown() {
        let tmp = TempDir::new().unwrap();
        let vault_path = tmp.path().join("vault.nxcfg");
        let provider = Arc::new(InMemoryKeyProvider::new());

        let vault = NexusVault::open(&vault_path, provider.clone()).unwrap();
        vault
            .store_credential("anthropic.key", "Anthropic", b"sk-ant-canary-42", 12345)
            .unwrap();

        let clean_bytes = fs::read(&vault_path).unwrap();
        // Probe single-bit flips across magic, version, generation, manifest nonce, manifest ct,
        // domain headers, domain nonces, domain ciphertexts, and EOF!
        let sample_offsets = [
            0,
            3,
            5,
            13,
            15,
            20,
            42,
            50,
            clean_bytes.len() / 3,
            clean_bytes.len() / 2,
            (clean_bytes.len() * 3) / 4,
            clean_bytes.len() - 1,
        ];

        for &idx in &sample_offsets {
            let mut tampered = clean_bytes.clone();
            tampered[idx] ^= 0x01;
            fs::write(&vault_path, &tampered).unwrap();

            let reopened = NexusVault::open(&vault_path, provider.clone());
            assert!(
                matches!(reopened, Err(VaultError::VaultTamperLockdown { .. })),
                "1-bit flip at byte offset {idx} MUST trigger VaultTamperLockdown"
            );
        }

        // Also verify live Vault instance latches into locked_down state when disk is tampered
        let err = vault.verify_disk_integrity().unwrap_err();
        assert!(matches!(err, VaultError::VaultTamperLockdown { .. }));
        assert!(vault.is_locked_down());
        assert!(matches!(
            vault.redacted_config_view(),
            Err(VaultError::VaultLockedDown)
        ));
    }

    #[test]
    fn attack_a2_stale_ciphertext_rollback_and_deletion_trigger_lockdown() {
        let tmp = TempDir::new().unwrap();
        let vault_path = tmp.path().join("vault.nxcfg");
        let anchor_dir = tmp.path().join("keychain_anchor");
        let provider = Arc::new(FileAnchorKeyProvider::new(&anchor_dir).unwrap());

        let vault = NexusVault::open(&vault_path, provider.clone()).unwrap();
        // Attacker snapshots valid generation-1 ciphertext
        let gen1_backup = fs::read(&vault_path).unwrap();
        assert_eq!(vault.current_generation().unwrap(), 1);

        // Human updates L2 policy with valid Touch ID proof -> advances to generation 2
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let proof = provider
            .issue_touch_id_proof("enable-strict-offline", now_ms)
            .unwrap();
        let rev = vault.current_revision().unwrap();
        vault
            .apply_touch_id_l2_patch(
                rev,
                &[ConfigPatchOp::Set {
                    path: vec!["security".into(), "offline_local_only".into()],
                    value: json!(true),
                }],
                &proof,
            )
            .unwrap();
        assert_eq!(vault.current_generation().unwrap(), 2);

        // Forged Touch ID proof MUST be rejected
        let forged = TouchIdProof {
            challenge: "disable-sandbox".into(),
            authenticated_at_ms: 1_700_001_000,
            seal_mac_hex: "00".repeat(32),
        };
        let cur_rev = vault.current_revision().unwrap();
        assert!(matches!(
            vault.apply_touch_id_l2_patch(
                cur_rev,
                &[ConfigPatchOp::Set {
                    path: vec!["security".into(), "sandbox_enabled".into()],
                    value: json!(false),
                }],
                &forged,
            ),
            Err(VaultError::TouchIdVerificationFailed(_))
        ));

        // Attack A2-a: Attacker overwrites vault.nxcfg with valid older gen-1 backup
        fs::write(&vault_path, &gen1_backup).unwrap();
        assert!(matches!(
            NexusVault::open(&vault_path, provider.clone()),
            Err(VaultError::VaultTamperLockdown { .. })
        ));

        // Attack A2-b: Attacker deletes vault.nxcfg hoping daemon resets to defaults
        fs::remove_file(&vault_path).unwrap();
        assert!(matches!(
            NexusVault::open(&vault_path, provider),
            Err(VaultError::VaultTamperLockdown { .. })
        ));
    }
}
