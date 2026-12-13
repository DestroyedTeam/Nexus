//! Dual-root master key management (`VMK_Standard` + Touch ID `VMK_L2_Seal`),
//! monotonic Keychain generation anchor, and HKDF-SHA256 domain key hierarchy.

use crate::VaultError;
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use parking_lot::Mutex;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::{Zeroize, Zeroizing};

pub const KEYCHAIN_SERVICE_STANDARD: &str = "dev.nexus.harness.vmk.standard";
pub const KEYCHAIN_SERVICE_L2_SEAL: &str = "dev.nexus.harness.vmk.l2_seal";
pub const KEYCHAIN_SERVICE_GENERATION: &str = "dev.nexus.harness.vault.generation";
pub const KEYCHAIN_ACCOUNT_DEFAULT: &str = "nexusd-vault-v2";

/// Default Touch ID proof freshness window (5 minutes).
pub const DEFAULT_TOUCH_ID_MAX_AGE_MS: i64 = 5 * 60 * 1_000;

pub(crate) fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

const HKDF_SALT: &[u8] = b"dev.nexus.harness/nxv2/hkdf-root-salt";

type HmacSha256 = Hmac<Sha256>;

/// Cryptographic proof that macOS `LocalAuthentication` (Touch ID / system password)
/// authorized an L2 security mutation in `Nexus.app`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TouchIdProof {
    pub challenge: String,
    pub authenticated_at_ms: i64,
    pub seal_mac_hex: String,
}

impl TouchIdProof {
    /// Mints a verifiable Touch ID proof bound to `challenge` and `vmk_l2_seal`.
    pub fn sign(challenge: impl Into<String>, authenticated_at_ms: i64, vmk_l2_seal: &[u8; 32]) -> Self {
        let challenge = challenge.into();
        let seal_mac_hex = compute_touch_id_mac(&challenge, authenticated_at_ms, vmk_l2_seal);
        Self {
            challenge,
            authenticated_at_ms,
            seal_mac_hex,
        }
    }

    pub fn verify(&self, expected_challenge: Option<&str>, vmk_l2_seal: &[u8; 32]) -> Result<(), VaultError> {
        if let Some(exp) = expected_challenge
            && self.challenge != exp
        {
            return Err(VaultError::TouchIdVerificationFailed(
                "Touch ID challenge mismatch".to_string(),
            ));
        }
        let expected_hex = compute_touch_id_mac(&self.challenge, self.authenticated_at_ms, vmk_l2_seal);
        let expected_bytes = hex::decode(expected_hex)
            .map_err(|e| VaultError::TouchIdVerificationFailed(e.to_string()))?;
        let actual_bytes = hex::decode(&self.seal_mac_hex)
            .map_err(|_| VaultError::TouchIdVerificationFailed("malformed Touch ID MAC hex".into()))?;
        if !constant_time_eq(&expected_bytes, &actual_bytes) {
            return Err(VaultError::TouchIdVerificationFailed(
                "Touch ID cryptographic seal verification failed".to_string(),
            ));
        }
        Ok(())
    }

    /// Verifies MAC, challenge binding, timestamp freshness window (`max_age_ms`), and one-time
    /// challenge replay protection against `consumed_challenges`.
    pub fn verify_fresh(
        &self,
        expected_challenge: Option<&str>,
        vmk_l2_seal: &[u8; 32],
        now_ms: i64,
        max_age_ms: i64,
        consumed_challenges: &mut std::collections::BTreeSet<String>,
    ) -> Result<(), VaultError> {
        if self.challenge.trim().is_empty() {
            return Err(VaultError::TouchIdVerificationFailed(
                "Touch ID proof challenge must not be empty".to_string(),
            ));
        }
        self.verify(expected_challenge, vmk_l2_seal)?;
        let age = now_ms.saturating_sub(self.authenticated_at_ms);
        if age < -30_000 || age > max_age_ms {
            return Err(VaultError::TouchIdVerificationFailed(
                "Touch ID proof expired or outside freshness window".to_string(),
            ));
        }
        if !consumed_challenges.insert(self.challenge.clone()) {
            return Err(VaultError::TouchIdVerificationFailed(
                "Touch ID proof challenge already consumed (replay rejected)".to_string(),
            ));
        }
        Ok(())
    }
}

fn compute_touch_id_mac(challenge: &str, authenticated_at_ms: i64, vmk_l2_seal: &[u8; 32]) -> String {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(vmk_l2_seal).expect("32-byte HMAC key");
    mac.update(b"dev.nexus.harness/touch-id-proof/v2:");
    mac.update(challenge.as_bytes());
    mac.update(b":");
    mac.update(&authenticated_at_ms.to_be_bytes());
    hex::encode(mac.finalize().into_bytes())
}

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub(crate) fn full_fsync_file(file: &std::fs::File) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_FULLFSYNC) };
        if rc == 0 {
            return Ok(());
        }
    }
    file.sync_all()
}

pub(crate) fn best_effort_mlock(buf: &[u8]) {
    #[cfg(unix)]
    unsafe {
        let _ = libc::mlock(buf.as_ptr().cast::<libc::c_void>(), buf.len());
    }
}

/// Abstracts root key storage and anti-rollback generation anchoring.
/// Production uses macOS Data Protection Keychain; tests use isolated providers.
pub trait VaultKeyProvider: Send + Sync {
    /// Loads or initializes the 32-byte `VMK_Standard` master key.
    fn load_or_create_vmk_standard(&self) -> Result<Zeroizing<[u8; 32]>, VaultError>;

    /// Loads or initializes the 32-byte `VMK_L2_Seal` key.
    /// When `proof` is `Some`, validates human user-presence authorization for L2 mutations.
    fn load_or_create_vmk_l2_seal(
        &self,
        proof: Option<&TouchIdProof>,
    ) -> Result<Zeroizing<[u8; 32]>, VaultError>;

    /// Reads the monotonic anti-rollback generation anchor (`0` before first vault commit).
    fn read_generation_anchor(&self) -> Result<u64, VaultError>;

    /// Advances the anti-rollback generation anchor monotonically.
    fn write_generation_anchor(&self, generation: u64) -> Result<(), VaultError>;
}

/// HKDF-SHA256 derived subkeys from `VMK_Standard` and `VMK_L2_Seal`.
pub struct KeyHierarchy {
    vmk_standard: Box<Zeroizing<[u8; 32]>>,
}

impl Drop for KeyHierarchy {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.vmk_standard[..].zeroize();
        // SAFETY: the locked allocation remains stable until after Drop.
        unsafe { libc::munlock(self.vmk_standard.as_ptr().cast(), self.vmk_standard.len()); }
    }
}

impl KeyHierarchy {
    pub fn new(vmk_standard: Zeroizing<[u8; 32]>) -> Self {
        let vmk_standard = Box::new(vmk_standard);
        best_effort_mlock(&vmk_standard[..]);
        Self { vmk_standard }
    }

    /// Derives `K_cfg_domain` for a specific configuration domain (`general`, `routing`, etc.).
    pub fn derive_cfg_domain_key(&self, domain: &str) -> Zeroizing<[u8; 32]> {
        let hk = Hkdf::<Sha256>::new(Some(HKDF_SALT), &self.vmk_standard[..]);
        let mut out = Zeroizing::new([0u8; 32]);
        let info = format!("dev.nexus.harness/nxv2/K_cfg_domain/{domain}");
        hk.expand(info.as_bytes(), &mut out[..])
            .expect("32-byte HKDF expand cannot fail");
        out
    }

    /// Derives `K_cred_envelope` used to wrap per-credential random DEKs.
    pub fn derive_cred_envelope_key(&self) -> Zeroizing<[u8; 32]> {
        let hk = Hkdf::<Sha256>::new(Some(HKDF_SALT), &self.vmk_standard[..]);
        let mut out = Zeroizing::new([0u8; 32]);
        hk.expand(b"dev.nexus.harness/nxv2/K_cred_envelope", &mut out[..])
            .expect("32-byte HKDF expand cannot fail");
        out
    }

    /// Derives `K_audit_hmac` used by `nexus-policy` for tamper-evident chained HMAC audit logs.
    pub fn derive_audit_hmac_key(&self) -> Zeroizing<[u8; 32]> {
        let hk = Hkdf::<Sha256>::new(Some(HKDF_SALT), &self.vmk_standard[..]);
        let mut out = Zeroizing::new([0u8; 32]);
        hk.expand(b"dev.nexus.harness/nxv2/K_audit_hmac", &mut out[..])
            .expect("32-byte HKDF expand cannot fail");
        out
    }

    /// Derives `K_l2_seal` from `VMK_L2_Seal` to authenticate the L2 security baseline.
    pub fn derive_l2_seal_key(vmk_l2_seal: &[u8; 32]) -> Zeroizing<[u8; 32]> {
        let hk = Hkdf::<Sha256>::new(Some(HKDF_SALT), vmk_l2_seal);
        let mut out = Zeroizing::new([0u8; 32]);
        hk.expand(b"dev.nexus.harness/nxv2/K_l2_seal", &mut out[..])
            .expect("32-byte HKDF expand cannot fail");
        out
    }
}

/// Isolated in-memory key provider for deterministic unit and red-team tests.
pub struct InMemoryKeyProvider {
    state: Mutex<InMemoryKeyState>,
}

struct InMemoryKeyState {
    vmk_standard: Zeroizing<[u8; 32]>,
    vmk_l2_seal: Zeroizing<[u8; 32]>,
    generation: u64,
    consumed_challenges: BTreeSet<String>,
}

impl Default for InMemoryKeyProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryKeyProvider {
    pub fn new() -> Self {
        let mut std_key = Zeroizing::new([0u8; 32]);
        let mut l2_key = Zeroizing::new([0u8; 32]);
        rand::rng().fill_bytes(&mut std_key[..]);
        rand::rng().fill_bytes(&mut l2_key[..]);
        Self {
            state: Mutex::new(InMemoryKeyState {
                vmk_standard: std_key,
                vmk_l2_seal: l2_key,
                generation: 0,
                consumed_challenges: BTreeSet::new(),
            }),
        }
    }

    /// Mints a valid `TouchIdProof` in tests simulating a user completing macOS Touch ID.
    pub fn issue_touch_id_proof(&self, challenge: impl Into<String>, now_ms: i64) -> TouchIdProof {
        let guard = self.state.lock();
        TouchIdProof::sign(challenge, now_ms, &guard.vmk_l2_seal)
    }

    /// Test helper to inspect current anchored generation.
    pub fn current_generation(&self) -> u64 {
        self.state.lock().generation
    }
}

impl VaultKeyProvider for InMemoryKeyProvider {
    fn load_or_create_vmk_standard(&self) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        let guard = self.state.lock();
        Ok(guard.vmk_standard.clone())
    }

    fn load_or_create_vmk_l2_seal(
        &self,
        proof: Option<&TouchIdProof>,
    ) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        let mut guard = self.state.lock();
        if let Some(p) = proof {
            let l2_key = *guard.vmk_l2_seal;
            p.verify_fresh(
                None,
                &l2_key,
                now_epoch_ms(),
                DEFAULT_TOUCH_ID_MAX_AGE_MS,
                &mut guard.consumed_challenges,
            )?;
        }
        Ok(guard.vmk_l2_seal.clone())
    }

    fn read_generation_anchor(&self) -> Result<u64, VaultError> {
        Ok(self.state.lock().generation)
    }

    fn write_generation_anchor(&self, generation: u64) -> Result<(), VaultError> {
        let mut guard = self.state.lock();
        if generation < guard.generation {
            return Err(VaultError::VaultTamperLockdown {
                reason: format!(
                    "attempted non-monotonic generation anchor regression: {} < {}",
                    generation, guard.generation
                ),
            });
        }
        guard.generation = generation;
        Ok(())
    }
}

/// File-backed anchor provider for multi-process `kill -9` daemon integration tests
/// where touching the host user's interactive macOS Keychain is undesirable.
pub struct FileAnchorKeyProvider {
    anchor_dir: PathBuf,
    lock: Mutex<()>,
    consumed_challenges: Mutex<BTreeSet<String>>,
}

impl FileAnchorKeyProvider {
    pub fn new(anchor_dir: impl AsRef<Path>) -> Result<Self, VaultError> {
        let dir = anchor_dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir)?;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        let provider = Self {
            anchor_dir: dir,
            lock: Mutex::new(()),
            consumed_challenges: Mutex::new(BTreeSet::new()),
        };
        let _ = provider.load_or_create_vmk_standard()?;
        let _ = provider.load_or_create_vmk_l2_seal(None)?;
        Ok(provider)
    }

    pub fn issue_touch_id_proof(&self, challenge: impl Into<String>, now_ms: i64) -> Result<TouchIdProof, VaultError> {
        let l2 = self.load_or_create_vmk_l2_seal(None)?;
        Ok(TouchIdProof::sign(challenge, now_ms, &l2))
    }

    fn load_or_init_key_file(&self, filename: &str) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        let _guard = self.lock.lock();
        let path = self.anchor_dir.join(filename);
        if path.exists() {
            let mut raw = Zeroizing::new(fs::read(&path)?);
            if raw.len() != 32 {
                return Err(VaultError::KeychainError(format!(
                    "corrupted key anchor {}: expected 32 bytes, got {}",
                    path.display(),
                    raw.len()
                )));
            }
            let mut key = Zeroizing::new([0u8; 32]);
            key.copy_from_slice(&raw);
            raw.zeroize();
            return Ok(key);
        }
        let mut key = Zeroizing::new([0u8; 32]);
        rand::rng().fill_bytes(&mut key[..]);
        let tmp = self.anchor_dir.join(format!("{filename}.tmp"));
        {
            let mut f = OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&tmp)?;
            f.write_all(&key[..])?;
            full_fsync_file(&f)?;
        }
        fs::rename(&tmp, &path)?;
        Ok(key)
    }
}

impl VaultKeyProvider for FileAnchorKeyProvider {
    fn load_or_create_vmk_standard(&self) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        self.load_or_init_key_file("vmk_standard.bin")
    }

    fn load_or_create_vmk_l2_seal(
        &self,
        proof: Option<&TouchIdProof>,
    ) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        let key = self.load_or_init_key_file("vmk_l2_seal.bin")?;
        if let Some(p) = proof {
            let mut consumed = self.consumed_challenges.lock();
            p.verify_fresh(
                None,
                &key,
                now_epoch_ms(),
                DEFAULT_TOUCH_ID_MAX_AGE_MS,
                &mut consumed,
            )?;
        }
        Ok(key)
    }

    fn read_generation_anchor(&self) -> Result<u64, VaultError> {
        let _guard = self.lock.lock();
        self.read_anchor_locked()
    }
    fn write_generation_anchor(&self, generation: u64) -> Result<(), VaultError> {
        let _guard = self.lock.lock();
        let current = self.read_anchor_locked()?;
        if generation < current {
            return Err(VaultError::VaultTamperLockdown {
                reason: format!("generation anchor regression: {generation} < {current}"),
            });
        }

        let path = self.anchor_dir.join("generation.bin");
        let tmp = self.anchor_dir.join(format!("generation.{}.tmp", ulid::Ulid::new()));
        {
            let mut f = OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&tmp)?;
            f.write_all(&generation.to_be_bytes())?;
            full_fsync_file(&f)?;
        }
        fs::rename(&tmp, &path)?;
        fs::File::open(&self.anchor_dir)?.sync_all()?;
        Ok(())
    }
}
impl FileAnchorKeyProvider {
    fn read_anchor_locked(&self) -> Result<u64, VaultError> {

        let path = self.anchor_dir.join("generation.bin");
        if !path.exists() {
            return Ok(0);
        }
        let bytes = fs::read(&path)?;
        if bytes.len() != 8 {
            return Err(VaultError::VaultTamperLockdown {
                reason: "corrupted generation anchor length".to_string(),
            });
        }
        let mut arr = [0u8; 8];
        arr.copy_from_slice(&bytes);
        Ok(u64::from_be_bytes(arr))
    }


}

/// Returns `true` when `err` represents macOS `errSecMissingEntitlement` (`-34018`),
/// which occurs when an ad-hoc or locally signed binary attempts to access the
/// Data Protection Keychain (`kSecUseDataProtectionKeychain`) without an Apple
/// Developer provisioning profile carrying `keychain-access-groups`.
pub fn is_missing_entitlement_error(err: &VaultError) -> bool {
    match err {
        VaultError::KeychainError(msg) => {
            if msg.contains("-34018") {
                return true;
            }
            let lower = msg.to_ascii_lowercase();
            lower.contains("a required entitlement is not present")
                || lower.contains("errsecmissingentitlement")
        }
        _ => false,
    }
}

/// Production macOS Data Protection Keychain provider (`kSecUseDataProtectionKeychain`).
/// Requires signed entitlement (`keychain-access-groups`) in production `.app` / `nexusd` bundle;
/// binds `VMK_L2_Seal` with `kSecAccessControlUserPresence` (Touch ID / device passcode).
#[cfg(target_os = "macos")]
pub struct MacOsDataProtectionKeychainProvider {
    account: String,
    access_group: Option<String>,
    consumed_challenges: Mutex<BTreeSet<String>>,
}

#[cfg(target_os = "macos")]
impl MacOsDataProtectionKeychainProvider {
    pub fn new(account: impl Into<String>, access_group: Option<String>) -> Self {
        Self {
            account: account.into(),
            access_group,
            consumed_challenges: Mutex::new(BTreeSet::new()),
        }
    }

    /// Probes whether this binary can access the macOS Data Protection Keychain by
    /// attempting to load or initialize `VMK_Standard`.
    pub fn probe_access(&self) -> Result<(), VaultError> {
        self.load_or_create_vmk_standard().map(|_| ())
    }

    fn base_options(
        &self,
        service: &str,
        require_user_presence: bool,
    ) -> Result<security_framework::passwords::PasswordOptions, VaultError> {
        use security_framework::access_control::{ProtectionMode, SecAccessControl};
        use security_framework::passwords::{AccessControlOptions, PasswordOptions};

        let mut opts = PasswordOptions::new_generic_password(service, &self.account);
        opts.use_protected_keychain();
        opts.set_access_synchronized(Some(false));
        if let Some(group) = &self.access_group {
            opts.set_access_group(group);
        }
        let flags = if require_user_presence {
            AccessControlOptions::USER_PRESENCE.bits()
        } else {
            0
        };
        let acl = SecAccessControl::create_with_protection(
            Some(ProtectionMode::AccessibleWhenUnlockedThisDeviceOnly),
            flags,
        )
        .map_err(|e| VaultError::KeychainError(format!("SecAccessControl failed: {e}")))?;
        opts.set_access_control(acl);
        Ok(opts)
    }

    fn query_options(&self, service: &str) -> security_framework::passwords::PasswordOptions {
        let mut opts =
            security_framework::passwords::PasswordOptions::new_generic_password(service, &self.account);
        opts.use_protected_keychain();
        opts.set_access_synchronized(Some(false));
        if let Some(group) = &self.access_group {
            opts.set_access_group(group);
        }
        opts
    }

    fn load_or_create_32b_item(
        &self,
        service: &str,
        require_user_presence: bool,
    ) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        use security_framework::passwords::{generic_password, set_generic_password_options};
        use security_framework_sys::base::errSecItemNotFound;

        match generic_password(self.query_options(service)) {
            Ok(vec) => {
                let raw = Zeroizing::new(vec);
                if raw.len() != 32 {
                    return Err(VaultError::KeychainError(format!(
                        "Keychain item {service} length {} != 32",
                        raw.len()
                    )));
                }
                let mut arr = Zeroizing::new([0u8; 32]);
                arr.copy_from_slice(&raw);
                Ok(arr)
            }
            Err(err) if err.code() == errSecItemNotFound => {
                let mut generated = Zeroizing::new([0u8; 32]);
                rand::rng().fill_bytes(&mut generated[..]);
                let opts = self.base_options(service, require_user_presence)?;
                set_generic_password_options(&generated[..], opts).map_err(|e| {
                    VaultError::KeychainError(format!(
                        "SecItemAdd({service}): {e} (code {})",
                        e.code()
                    ))
                })?;
                Ok(generated)
            }
            Err(err) => Err(VaultError::KeychainError(format!(
                "SecItemCopyMatching({service}): {err} (code {})",
                err.code()
            ))),
        }
    }
}

#[cfg(target_os = "macos")]
impl VaultKeyProvider for MacOsDataProtectionKeychainProvider {
    fn load_or_create_vmk_standard(&self) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        self.load_or_create_32b_item(KEYCHAIN_SERVICE_STANDARD, false)
    }

    fn load_or_create_vmk_l2_seal(
        &self,
        proof: Option<&TouchIdProof>,
    ) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        let key = self.load_or_create_32b_item(KEYCHAIN_SERVICE_L2_SEAL, true)?;
        if let Some(p) = proof {
            let mut consumed = self.consumed_challenges.lock();
            p.verify_fresh(
                None,
                &key,
                now_epoch_ms(),
                DEFAULT_TOUCH_ID_MAX_AGE_MS,
                &mut consumed,
            )?;
        }
        Ok(key)
    }

    fn read_generation_anchor(&self) -> Result<u64, VaultError> {
        use security_framework::passwords::generic_password;
        use security_framework_sys::base::errSecItemNotFound;

        match generic_password(self.query_options(KEYCHAIN_SERVICE_GENERATION)) {
            Ok(bytes) => {
                if bytes.len() != 8 {
                    return Err(VaultError::VaultTamperLockdown {
                        reason: format!(
                            "Keychain generation anchor invalid length: {}",
                            bytes.len()
                        ),
                    });
                }
                let mut buf = [0u8; 8];
                buf.copy_from_slice(&bytes);
                Ok(u64::from_be_bytes(buf))
            }
            Err(e) if e.code() == errSecItemNotFound => Ok(0),
            Err(e) => Err(VaultError::KeychainError(format!(
                "Keychain read generation anchor failed: {e}"
            ))),
        }
    }

    fn write_generation_anchor(&self, generation: u64) -> Result<(), VaultError> {
        use security_framework::passwords::set_generic_password_options;

        let current = self.read_generation_anchor()?;
        if generation < current {
            return Err(VaultError::VaultTamperLockdown {
                reason: format!("Keychain generation regression {generation} < {current}"),
            });
        }
        let opts = self.base_options(KEYCHAIN_SERVICE_GENERATION, false)?;
        set_generic_password_options(&generation.to_be_bytes(), opts).map_err(|e| {
            VaultError::KeychainError(format!(
                "Keychain write generation anchor failed: {e} (code {})",
                e.code()
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_missing_entitlement_error_matches_entitlement_variants_and_rejects_others() {
        let adhoc_sec_item_add = VaultError::KeychainError(
            "SecItemAdd(dev.nexus.harness.vmk.standard): A required entitlement is not present."
                .to_string(),
        );
        assert!(is_missing_entitlement_error(&adhoc_sec_item_add));

        let osstatus_code = VaultError::KeychainError(
            "SecItemCopyMatching(dev.nexus.harness.vmk.standard): OSStatus -34018".to_string(),
        );
        assert!(is_missing_entitlement_error(&osstatus_code));

        let symbolic_name = VaultError::KeychainError(
            "SecItemAdd(dev.nexus.harness.vmk.standard): errSecMissingEntitlement".to_string(),
        );
        assert!(is_missing_entitlement_error(&symbolic_name));

        let case_insensitive = VaultError::KeychainError(
            "SecItemAdd: a REQUIRED entitlement IS NOT PRESENT".to_string(),
        );
        assert!(is_missing_entitlement_error(&case_insensitive));

        let unrelated_keychain = VaultError::KeychainError(
            "SecItemCopyMatching: User interaction is not allowed. (code -25308)".to_string(),
        );
        assert!(!is_missing_entitlement_error(&unrelated_keychain));

        let non_keychain = VaultError::CryptoError(
            "A required entitlement is not present (-34018)".to_string(),
        );
        assert!(!is_missing_entitlement_error(&non_keychain));
        assert!(!is_missing_entitlement_error(&VaultError::VaultLockedDown));
    }
}
