//! High-level `NexusVault`: atomic `.tmp -> F_FULLFSYNC -> rename` persistence,
//! split-domain encryption, lockdown state latch, L0 instant rollback, and credential unsealing.

use crate::VaultError;
use crate::envelope::{CredentialSidecar, SealedCredentialRecord};
use crate::format::{decode_vault_container, encode_vault_container};
use crate::keys::{
    DEFAULT_TOUCH_ID_MAX_AGE_MS, KeyHierarchy, TouchIdProof, VaultKeyProvider, full_fsync_file,
    now_epoch_ms,
};
use crate::schema::{
    REDACTED_SECRET_SENTINEL, classify_patch_ops, domain_for_path,
};
use nexus_types::{ConfigPatchOp, ConfigRiskLevel};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use ulid::Ulid;
use zeroize::Zeroizing;

const MAX_L0_ROLLBACK_SNAPSHOTS: usize = 32;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CredentialsDomainDoc {
    records: BTreeMap<String, SealedCredentialRecord>,
}

#[derive(Debug, Clone)]
struct L0Snapshot {
    revision: u64,
    general: Value,
    routing: Value,
}

#[derive(Clone)]
struct VaultInner {
    generation: u64,
    revision: u64,
    general: Value,
    routing: Value,
    extensions_l1: Value,
    security_l2: Value,
    credentials: CredentialsDomainDoc,
    l0_history: VecDeque<L0Snapshot>,
}

/// Zero-trust encrypted configuration & credential vault (`vault.nxcfg`).
pub struct NexusVault {
    vault_path: PathBuf,
    provider: Arc<dyn VaultKeyProvider>,
    keys: KeyHierarchy,
    locked_down: AtomicBool,
    consumed_touch_id_challenges: Mutex<BTreeSet<String>>,
    inner: RwLock<VaultInner>,
}

impl NexusVault {
    /// Opens an existing `vault.nxcfg` (verifying AEAD tags, L2 seal, and Keychain anti-rollback generation)
    /// or initializes a fresh Generation-1 vault when `anchored_generation == 0`.
    pub fn open(
        vault_path: impl AsRef<Path>,
        provider: Arc<dyn VaultKeyProvider>,
    ) -> Result<Self, VaultError> {
        let vault_path = vault_path.as_ref().to_path_buf();
        if let Some(parent) = vault_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let vmk_std = provider.load_or_create_vmk_standard()?;
        let vmk_l2 = provider.load_or_create_vmk_l2_seal(None)?;
        let keys = KeyHierarchy::new(vmk_std);
        let l2_seal_key = KeyHierarchy::derive_l2_seal_key(&vmk_l2);
        let anchored_gen = provider.read_generation_anchor()?;

        if !vault_path.exists() {
            if anchored_gen > 0 {
                return Err(VaultError::VaultTamperLockdown {
                    reason: format!(
                        "vault.nxcfg deleted while Keychain generation anchor is {anchored_gen}"
                    ),
                });
            }
            let initial = Self::default_inner();
            let vault = Self {
                vault_path,
                provider,
                keys,
                locked_down: AtomicBool::new(false),
                consumed_touch_id_challenges: Mutex::new(BTreeSet::new()),
                inner: RwLock::new(initial),
            };
            vault.persist_locked(&mut vault.inner.write(), &l2_seal_key)?;
            return Ok(vault);
        }

        let raw = fs::read(&vault_path)?;
        let decoded = decode_vault_container(&raw, &keys, &l2_seal_key, anchored_gen)?;
        if decoded.generation > anchored_gen {
            // Crash-recovery heal: valid authenticated NXV2 committed rename right before anchor write
            provider.write_generation_anchor(decoded.generation)?;
        }

        let defaults = Self::default_inner();
        let general = merge_missing_defaults(defaults.general, parse_domain_json(&decoded.domains, "general")?);
        let routing = merge_missing_defaults(defaults.routing, parse_domain_json(&decoded.domains, "routing")?);
        let extensions_l1 = merge_missing_defaults(defaults.extensions_l1, parse_domain_json(&decoded.domains, "extensions_l1")?);
        let security_l2 = merge_missing_defaults(defaults.security_l2, parse_domain_json(&decoded.domains, "security_l2")?);
        let credentials: CredentialsDomainDoc = match decoded.domains.get("credentials") {
            Some(bytes) => serde_json::from_slice(bytes).map_err(|_| {
                VaultError::VaultTamperLockdown {
                    reason: "corrupted credentials envelope domain JSON".into(),
                }
            })?,
            None => CredentialsDomainDoc::default(),
        };

        let mut l0_history = VecDeque::new();
        l0_history.push_back(L0Snapshot {
            revision: decoded.revision,
            general: general.clone(),
            routing: routing.clone(),
        });

        Ok(Self {
            vault_path,
            provider,
            keys,
            locked_down: AtomicBool::new(false),
            consumed_touch_id_challenges: Mutex::new(BTreeSet::new()),
            inner: RwLock::new(VaultInner {
                generation: decoded.generation,
                revision: decoded.revision,
                general,
                routing,
                extensions_l1,
                security_l2,
                credentials,
                l0_history,
            }),
        })
    }

    /// Reloads `vault.nxcfg` from disk to verify integrity on demand; latches `locked_down` on tamper!
    pub fn verify_disk_integrity(&self) -> Result<(u64, u64), VaultError> {
        self.ensure_not_locked_down()?;
        let anchored_gen = match self.provider.read_generation_anchor() {
            Ok(g) => g,
            Err(e) => {
                if matches!(e, VaultError::VaultTamperLockdown { .. }) {
                    self.locked_down.store(true, Ordering::SeqCst);
                }
                return Err(e);
            }
        };
        if !self.vault_path.exists() {
            self.locked_down.store(true, Ordering::SeqCst);
            return Err(VaultError::VaultTamperLockdown {
                reason: "vault.nxcfg missing during disk integrity check".into(),
            });
        }
        let raw = fs::read(&self.vault_path)?;
        let vmk_l2 = self.provider.load_or_create_vmk_l2_seal(None)?;
        let l2_seal_key = KeyHierarchy::derive_l2_seal_key(&vmk_l2);
        match decode_vault_container(&raw, &self.keys, &l2_seal_key, anchored_gen) {
            Ok(decoded) => Ok((decoded.generation, decoded.revision)),
            Err(err) => {
                if matches!(err, VaultError::VaultTamperLockdown { .. }) {
                    self.locked_down.store(true, Ordering::SeqCst);
                }
                Err(err)
            }
        }
    }

    pub fn is_locked_down(&self) -> bool {
        self.locked_down.load(Ordering::SeqCst)
    }

    pub fn vault_path(&self) -> &Path {
        &self.vault_path
    }

    /// Derives `K_audit_hmac` for `nexus-policy`'s chained HMAC audit log.
    pub fn derive_audit_hmac_key(&self) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        self.ensure_not_locked_down()?;
        Ok(self.keys.derive_audit_hmac_key())
    }

    pub fn current_revision(&self) -> Result<u64, VaultError> {
        self.ensure_not_locked_down()?;
        Ok(self.inner.read().revision)
    }

    pub fn current_generation(&self) -> Result<u64, VaultError> {
        self.ensure_not_locked_down()?;
        Ok(self.inner.read().generation)
    }

    /// Returns a merged, redacted JSON view of the configuration (`role("secret")` never exposes raw keys).
    pub fn redacted_config_view(&self) -> Result<Value, VaultError> {
        self.ensure_not_locked_down()?;
        let guard = self.inner.read();
        let mut root = Map::new();
        merge_object(&mut root, &guard.general);
        merge_object(&mut root, &guard.routing);
        merge_object(&mut root, &guard.extensions_l1);
        merge_object(&mut root, &guard.security_l2);
        redact_sensitive_config_values(&mut root);

        let mut creds_obj = Map::new();
        for (cred_id, rec) in &guard.credentials.records {
            creds_obj.insert(
                cred_id.clone(),
                json!({
                    "value": REDACTED_SECRET_SENTINEL,
                    "sidecar": rec.to_sidecar(),
                }),
            );
        }
        root.insert("credentials".into(), Value::Object(creds_obj));
        root.insert("_meta".into(), json!({
            "revision": guard.revision,
            "generation": guard.generation,
        }));
        Ok(Value::Object(root))
    }

    /// Returns the redacted value and metadata for a specific config path (`["ui", "theme"]`).
    /// Never exposes plaintext credential bytes (`credentials.*` always returns the redacted sidecar).
    pub fn get_redacted_field(
        &self,
        path: &[String],
    ) -> Result<(Value, bool, ConfigRiskLevel, Option<nexus_types::ConfigFieldMeta>), VaultError> {
        let risk = crate::schema::classify_config_path(path)?;
        let meta = crate::schema::explain_config_path(path);
        let is_secret = path.first().map(String::as_str) == Some("credentials")
            || crate::schema::credential_leaf(path)
            || meta.as_ref().is_some_and(|m| m.is_secret);
        if is_secret {
            return Ok((
                Value::String(REDACTED_SECRET_SENTINEL.to_string()),
                true,
                ConfigRiskLevel::L2Forbidden,
                meta,
            ));
        }
        let view = self.redacted_config_view()?;
        let mut cur = &view;
        for seg in path {
            match cur.get(seg) {
                Some(next) => cur = next,
                None => return Ok((Value::Null, false, risk, meta)),
            }
        }
        Ok((cur.clone(), false, risk, meta))
    }

    /// Returns ordered L0 snapshot history (newest first) for `nexus config history`.
    pub fn list_revision_history(
        &self,
        limit: usize,
    ) -> Result<(u64, Vec<nexus_types::ConfigRevisionSummary>), VaultError> {
        self.ensure_not_locked_down()?;
        let guard = self.inner.read();
        let current_rev = guard.revision;
        let current_gen = guard.generation;
        let mut entries: Vec<nexus_types::ConfigRevisionSummary> = guard
            .l0_history
            .iter()
            .rev()
            .take(limit)
            .map(|snap| {
                let theme = snap
                    .general
                    .pointer("/ui/theme")
                    .and_then(Value::as_str)
                    .unwrap_or("auto");
                let lang = snap
                    .general
                    .pointer("/ui/language")
                    .and_then(Value::as_str)
                    .unwrap_or("zh-CN");
                let primary = snap
                    .routing
                    .pointer("/routing/session_primary")
                    .and_then(Value::as_str)
                    .unwrap_or("auto/deepseek-v4-pro");
                nexus_types::ConfigRevisionSummary {
                    revision: snap.revision,
                    generation: current_gen,
                    risk_level: ConfigRiskLevel::L0Safe,
                    author_surface: if snap.revision == 1 {
                        "nexusd-bootstrap".to_string()
                    } else {
                        "nexus-vault (NXV2)".to_string()
                    },
                    summary: format!(
                        "ui.theme={theme}, ui.language={lang}, routing.session_primary={primary}"
                    ),
                }
            })
            .collect();
        if entries.is_empty() {
            entries.push(nexus_types::ConfigRevisionSummary {
                revision: current_rev,
                generation: current_gen,
                risk_level: ConfigRiskLevel::L0Safe,
                author_surface: "nexusd-bootstrap".to_string(),
                summary: "Active encrypted vault snapshot".to_string(),
            });
        }
        Ok((current_rev, entries))
    }

    pub fn list_credential_sidecars(&self) -> Result<Vec<CredentialSidecar>, VaultError> {
        self.ensure_not_locked_down()?;
        let guard = self.inner.read();
        Ok(guard.credentials.records.values().map(|r| r.to_sidecar()).collect())
    }

    /// Applies an `L0Safe` patch atomically with CAS revision check and records an instant-rollback snapshot.
    pub fn apply_l0_patch(
        &self,
        expected_revision: u64,
        ops: &[ConfigPatchOp],
    ) -> Result<u64, VaultError> {
        self.ensure_not_locked_down()?;
        let risk = classify_patch_ops(ops)?;
        if risk != ConfigRiskLevel::L0Safe {
            return Err(VaultError::ForbiddenRiskTier {
                actual: risk,
                allowed: ConfigRiskLevel::L0Safe,
            });
        }
        let vmk_l2 = self.provider.load_or_create_vmk_l2_seal(None)?;
        let l2_seal_key = KeyHierarchy::derive_l2_seal_key(&vmk_l2);

        let mut live = self.inner.write();
        let mut guard = live.clone();
        if guard.revision != expected_revision {
            return Err(VaultError::RevisionConflict {
                expected: expected_revision,
                actual: guard.revision,
            });
        }
        for op in ops {
            apply_op_to_inner(&mut guard, op);
        }
        guard.revision += 1;
        let new_rev = guard.revision;
        let snap = L0Snapshot {
            revision: new_rev,
            general: guard.general.clone(),
            routing: guard.routing.clone(),
        };
        guard.l0_history.push_back(snap);
        while guard.l0_history.len() > MAX_L0_ROLLBACK_SNAPSHOTS {
            guard.l0_history.pop_front();
        }
        self.persist_locked(&mut guard, &l2_seal_key)?;
        *live = guard;
        Ok(new_rev)
    }

    /// Instant `< 1ms` L0 rollback to a prior `target_revision` while keeping L2 security baseline
    /// and advancing anti-rollback `generation` monotonically.
    pub fn rollback_l0(&self, target_revision: u64) -> Result<u64, VaultError> {
        self.ensure_not_locked_down()?;
        let vmk_l2 = self.provider.load_or_create_vmk_l2_seal(None)?;
        let l2_seal_key = KeyHierarchy::derive_l2_seal_key(&vmk_l2);

        let mut live = self.inner.write();
        let mut guard = live.clone();
        let found = guard
            .l0_history
            .iter()
            .find(|s| s.revision == target_revision)
            .cloned()
            .ok_or(VaultError::RollbackRevisionNotFound(target_revision))?;

        // L0 rollback must never restore an old privileged permission mode.
        let permissions = guard.general.get("permissions").cloned();
        guard.general = found.general;
        if let Some(value) = permissions { guard.general["permissions"] = value; }
        guard.routing = found.routing;
        guard.revision += 1;
        let new_rev = guard.revision;
        let snap = L0Snapshot {
            revision: new_rev,
            general: guard.general.clone(),
            routing: guard.routing.clone(),
        };
        guard.l0_history.push_back(snap);
        if guard.l0_history.len() > MAX_L0_ROLLBACK_SNAPSHOTS { guard.l0_history.pop_front(); }
        self.persist_locked(&mut guard, &l2_seal_key)?;
        *live = guard;
        Ok(new_rev)
    }

    /// Applies an `L1Sensitive` patch AFTER `nexus-policy` verified a `VerifiedHumanSurface` approval.
    pub fn apply_approved_l1_patch(
        &self,
        expected_revision: u64,
        ops: &[ConfigPatchOp],
    ) -> Result<u64, VaultError> {
        self.ensure_not_locked_down()?;
        let risk = classify_patch_ops(ops)?;
        if risk > ConfigRiskLevel::L1Sensitive {
            return Err(VaultError::ForbiddenRiskTier {
                actual: risk,
                allowed: ConfigRiskLevel::L1Sensitive,
            });
        }
        let vmk_l2 = self.provider.load_or_create_vmk_l2_seal(None)?;
        let l2_seal_key = KeyHierarchy::derive_l2_seal_key(&vmk_l2);

        let mut live = self.inner.write();
        let mut guard = live.clone();
        if guard.revision != expected_revision {
            return Err(VaultError::RevisionConflict {
                expected: expected_revision,
                actual: guard.revision,
            });
        }
        for op in ops {
            apply_op_to_inner(&mut guard, op);
        }
        guard.revision += 1;
        let new_rev = guard.revision;
        let snap = L0Snapshot {
            revision: new_rev,
            general: guard.general.clone(),
            routing: guard.routing.clone(),
        };
        guard.l0_history.push_back(snap);
        while guard.l0_history.len() > MAX_L0_ROLLBACK_SNAPSHOTS {
            guard.l0_history.pop_front();
        }
        self.persist_locked(&mut guard, &l2_seal_key)?;
        *live = guard;
        Ok(new_rev)
    }

    /// Applies an `L2Forbidden` security baseline change ONLY when presented with a valid `TouchIdProof`
    /// verified against `VMK_L2_Seal`.
    pub fn apply_touch_id_l2_patch(
        &self,
        expected_revision: u64,
        ops: &[ConfigPatchOp],
        proof: &TouchIdProof,
    ) -> Result<u64, VaultError> {
        self.ensure_not_locked_down()?;
        let _ = classify_patch_ops(ops)?;
        let vmk_l2 = self.provider.load_or_create_vmk_l2_seal(Some(proof))?;
        {
            let mut consumed = self.consumed_touch_id_challenges.lock();
            proof.verify_fresh(
                None,
                &vmk_l2,
                now_epoch_ms(),
                DEFAULT_TOUCH_ID_MAX_AGE_MS,
                &mut consumed,
            )?;
        }
        let l2_seal_key = KeyHierarchy::derive_l2_seal_key(&vmk_l2);

        let mut live = self.inner.write();
        let mut guard = live.clone();
        if guard.revision != expected_revision {
            return Err(VaultError::RevisionConflict {
                expected: expected_revision,
                actual: guard.revision,
            });
        }
        for op in ops {
            if let ConfigPatchOp::Set { path, .. } | ConfigPatchOp::Unset { path } = op
                && (path.first().map(String::as_str) == Some("credentials") || crate::schema::credential_leaf(path))
            {
                return Err(VaultError::InvalidConfigValue {
                    path: path.join("."),
                    reason: "use store_credential() for envelope-encrypted secrets".into(),
                });
            }
            apply_op_to_inner(&mut guard, op);
        }
        guard.revision += 1;
        let new_rev = guard.revision;
        let snap = L0Snapshot {
            revision: new_rev,
            general: guard.general.clone(),
            routing: guard.routing.clone(),
        };
        guard.l0_history.push_back(snap);
        while guard.l0_history.len() > MAX_L0_ROLLBACK_SNAPSHOTS {
            guard.l0_history.pop_front();
        }
        self.persist_locked(&mut guard, &l2_seal_key)?;
        *live = guard;
        Ok(new_rev)
    }

    /// Stores a credential using per-secret random 32-byte DEK envelope encryption (`K_cred_envelope`).
    /// Write-only from config view; returns only redacted `CredentialSidecar`.
    pub fn store_credential(
        &self,
        cred_id: &str,
        label: &str,
        secret_bytes: &[u8],
        now_ms: i64,
    ) -> Result<CredentialSidecar, VaultError> {
        self.ensure_not_locked_down()?;
        let vmk_l2 = self.provider.load_or_create_vmk_l2_seal(None)?;
        let l2_seal_key = KeyHierarchy::derive_l2_seal_key(&vmk_l2);
        let kek = self.keys.derive_cred_envelope_key();

        let mut live = self.inner.write();
        let mut guard = live.clone();
        let target_gen = guard.generation + 1;
        let mut rewrapped = BTreeMap::new();
        for (existing_id, existing_rec) in &guard.credentials.records {
            if existing_id != cred_id {
                rewrapped.insert(
                    existing_id.clone(),
                    existing_rec.rewrap_for_generation(&kek, guard.generation, target_gen)?,
                );
            }
        }
        let sealed = SealedCredentialRecord::seal(
            cred_id,
            label,
            secret_bytes,
            &kek,
            target_gen,
            now_ms,
        )?;
        let sidecar = sealed.to_sidecar();
        rewrapped.insert(cred_id.to_string(), sealed);
        guard.credentials.records = rewrapped;
        guard.revision += 1;
        let new_rev = guard.revision;
        let snap = L0Snapshot {
            revision: new_rev,
            general: guard.general.clone(),
            routing: guard.routing.clone(),
        };
        guard.l0_history.push_back(snap);
        while guard.l0_history.len() > MAX_L0_ROLLBACK_SNAPSHOTS {
            guard.l0_history.pop_front();
        }
        self.persist_locked_with_rewrapped_creds(&mut guard, &l2_seal_key, target_gen)?;
        *live = guard;
        Ok(sidecar)
    }

    /// Unseals a single credential into a stack-scoped `Zeroizing` buffer for the duration of `f`
    /// (e.g., constructing an outbound HTTPS `Authorization` header in `nexus-providers`),
    /// then immediately zeroes DEK and plaintext in RAM.
    pub fn with_unsealed_credential<R, F>(&self, cred_id: &str, f: F) -> Result<R, VaultError>
    where
        F: FnOnce(&[u8]) -> R,
    {
        self.ensure_not_locked_down()?;
        let guard = self.inner.read();
        let rec = guard
            .credentials
            .records
            .get(cred_id)
            .ok_or_else(|| VaultError::CredentialNotFound(cred_id.to_string()))?;
        let kek = self.keys.derive_cred_envelope_key();
        let secret = rec.unseal(&kek, guard.generation)?;
        Ok(f(&secret))
    }

    /// Remove the envelope and rewrap remaining credentials in a single generation.
    pub fn delete_secret(&self, cred_id: &str) -> Result<(), VaultError> {
        self.ensure_not_locked_down()?;
        let vmk = self.provider.load_or_create_vmk_l2_seal(None)?;
        let key = KeyHierarchy::derive_l2_seal_key(&vmk);
        let mut live = self.inner.write();
        let mut candidate = live.clone();
        candidate.credentials.records.remove(cred_id)
            .ok_or_else(|| VaultError::CredentialNotFound(cred_id.into()))?;
        candidate.revision += 1;
        self.persist_locked(&mut candidate, &key)?;
        *live = candidate;
        Ok(())
    }

    fn ensure_not_locked_down(&self) -> Result<(), VaultError> {
        if self.locked_down.load(Ordering::SeqCst) {
            return Err(VaultError::VaultLockedDown);
        }
        Ok(())
    }

    fn persist_locked(
        &self,
        guard: &mut VaultInner,
        l2_seal_key: &[u8; 32],
    ) -> Result<(), VaultError> {
        let next_gen = guard.generation + 1;
        if !guard.credentials.records.is_empty() {
            let kek = self.keys.derive_cred_envelope_key();
            let mut rewrapped = BTreeMap::new();
            for (id, rec) in &guard.credentials.records {
                rewrapped.insert(
                    id.clone(),
                    rec.rewrap_for_generation(&kek, guard.generation, next_gen)?,
                );
            }
            guard.credentials.records = rewrapped;
        }
        self.persist_locked_with_rewrapped_creds(guard, l2_seal_key, next_gen)
    }

    fn persist_locked_with_rewrapped_creds(
        &self,
        guard: &mut VaultInner,
        l2_seal_key: &[u8; 32],
        next_gen: u64,
    ) -> Result<(), VaultError> {
        // Verify disk was not rolled back beneath us before advancing generation
        let anchored = self.provider.read_generation_anchor()?;
        if anchored > guard.generation {
            self.locked_down.store(true, Ordering::SeqCst);
            return Err(VaultError::VaultTamperLockdown {
                reason: format!(
                    "external generation advance detected ({anchored} > {})",
                    guard.generation
                ),
            });
        }

        let mut domains = BTreeMap::new();
        domains.insert("general".to_string(), serde_json::to_vec(&guard.general)?);
        domains.insert("routing".to_string(), serde_json::to_vec(&guard.routing)?);
        domains.insert(
            "extensions_l1".to_string(),
            serde_json::to_vec(&guard.extensions_l1)?,
        );
        domains.insert(
            "security_l2".to_string(),
            serde_json::to_vec(&guard.security_l2)?,
        );
        domains.insert(
            "credentials".to_string(),
            serde_json::to_vec(&guard.credentials)?,
        );

        let encoded =
            encode_vault_container(&self.keys, l2_seal_key, next_gen, guard.revision, &domains)?;

        let parent = self
            .vault_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = self
            .vault_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("vault.nxcfg");
        let tmp_path = parent.join(format!("{file_name}.tmp.{}", Ulid::new()));

        let backup = tmp_path.with_extension(format!("restore.{}", Ulid::new()));
        let had_prior = self.vault_path.try_exists()?;
        let result = (|| -> Result<(), VaultError> {
            let mut file = OpenOptions::new().create_new(true).write(true).mode(0o600).open(&tmp_path)?;
            file.write_all(&encoded)?;
            full_fsync_file(&file)?;
            if had_prior { fs::hard_link(&self.vault_path, &backup)?; }
            fs::rename(&tmp_path, &self.vault_path)?;
            let sync = || std::fs::File::open(parent)?.sync_all();
            if let Err(err) = sync().map_err(VaultError::from).and_then(|_| self.provider.write_generation_anchor(next_gen)) {
                // A provider may fail after publishing the new anchor. Never roll disk back below it.
                match self.provider.read_generation_anchor() {
                    Ok(n) if n == next_gen => return Ok(()),
                    Ok(n) if n == guard.generation => {
                        let restored = if had_prior { fs::rename(&backup, &self.vault_path) }
                            else { fs::remove_file(&self.vault_path) };
                        if restored.and_then(|_| sync()).is_err() { self.locked_down.store(true, Ordering::Release); }
                    }
                    _ => self.locked_down.store(true, Ordering::Release),
                }
                return Err(err);
            }
            Ok(())
        })();
        let _ = fs::remove_file(&tmp_path);
        if !self.is_locked_down() { let _ = fs::remove_file(&backup); }
        result?;
        guard.generation = next_gen;
        Ok(())
    }

    fn default_inner() -> VaultInner {
        let general = json!({
            "ui": {
                "theme": "auto",
                "appearance_mode": "auto",
                "theme_preset": "tahoe-glass",
                "language": "zh-CN",
                "font_size": 14,
                "font_family": "system",
                "mono_font_family": "sf-mono",
                "density": "comfortable",
                "material": "liquid-glass",
                "focus_style": "subtle-glow",
                "composer_density": "comfortable",
                "reduce_motion": false,
                "performance_profile": "balanced_flagship",
                "gpu_budget": "balanced",
                "wallpaper": {
                    "startup": {
                        "mode": "gradient",
                        "preset": "tahoe-aurora",
                        "color": "#0b1020",
                        "gradient": "radial-gradient(circle at 20% 20%, rgba(56,189,248,0.22), transparent 55%), radial-gradient(circle at 80% 30%, rgba(168,85,247,0.18), transparent 50%)",
                        "mediaUrl": "",
                        "opacity": 0.9,
                        "blurPx": 0,
                        "animate": true,
                        "fpsCap": 30
                    },
                    "project_init": {
                        "mode": "gradient",
                        "preset": "midnight-mesh",
                        "color": "#090d18",
                        "gradient": "linear-gradient(135deg, rgba(14,165,233,0.16), rgba(99,102,241,0.14))",
                        "mediaUrl": "",
                        "opacity": 0.85,
                        "blurPx": 0,
                        "animate": true,
                        "fpsCap": 30
                    },
                    "workspace": {
                        "mode": "solid",
                        "preset": "clean-studio",
                        "color": "transparent",
                        "gradient": "",
                        "mediaUrl": "",
                        "opacity": 0.6,
                        "blurPx": 12,
                        "animate": false,
                        "fpsCap": 24
                    }
                }
            },
            "git": {
                "default_branch": "main",
                "worktree_by_default": false,
                "auto_prune_merged": false
            },
            "feedback": {
                "auto_prompt_on_crash": true,
                "github_repo": "DestroyedTeam/Nexus"
            },
            "daemon": {
                "socket_dir": "",
                "pty_shim_socket": "",
                "enforce_apfs": true
            },
            "telemetry": {
                "otlp_endpoint": ""
            },
            "permissions": {
                "default_mode": "ask"
            },
            "rag": {
                "embedding_provider": "auto",
                "embedding_model": "text-embedding-3-small",
                "rerank_enabled": true,
                "top_k": 8
            },
            "web": {
                "search_provider": "auto"
            },
            "context": { "compaction_threshold_pct": 80 },
            "logging": { "level": "info" },
            "computer_use": {
                "enabled": true,
                "preferred_substrate": "rwi",
                "live_hud_default": true
            }
        });
        let routing = json!({
            "routing": {
                "session_primary": "auto/deepseek-v4-pro",
                "subagent_explore": "auto/deepseek-v4.1-flash",
                "subagent_implement": "auto/deepseek-v4-pro",
                "subagent_review": "group/kimi-k3.1-pro",
                "background_utility": "auto/deepseek-v4.1-flash",
                "fallback_chain": [
                    "auto/deepseek-v4-pro",
                    "group/glm-5.4",
                    "group/kimi-k3.1-pro",
                    "ollama/qwen3-coder"
                ],
                "max_retries": 3,
                "circuit_breaker_threshold": 3
            }
        });
        let extensions_l1 = json!({
            "mcp": { "servers": {} },
            "plugins": { "enabled": [] },
            "providers": {
                "magpie": { "base_url": "" }
            },
            "network": {},
            "computer_use": {
                "rwi_binary_path": null,
                "rwi_profile_path": null
            },
            "security": { "allowed_paths": [] },
            "budget": { "max_session_tokens": 200000 }
        });
        let security_l2 = json!({
            "security": {
                "sandbox_enabled": true,
                "allow_unconfirmed_high_risk": false,
                "offline_local_only": false,
                "computer_use_self_tamper_lock": true,
                "command_blacklist": ["rm -rf /", "mkfs", "dd if=/dev/zero"]
            },
            "policy": {
                "rules": "builtin-v2-locked"
            }
        });
        let mut l0_history = VecDeque::new();
        l0_history.push_back(L0Snapshot {
            revision: 1,
            general: general.clone(),
            routing: routing.clone(),
        });
        VaultInner {
            generation: 0,
            revision: 1,
            general,
            routing,
            extensions_l1,
            security_l2,
            credentials: CredentialsDomainDoc::default(),
            l0_history,
        }
    }
}

fn parse_domain_json(domains: &BTreeMap<String, Vec<u8>>, key: &str) -> Result<Value, VaultError> {
    match domains.get(key) {
        Some(bytes) => serde_json::from_slice(bytes).map_err(|_| VaultError::VaultTamperLockdown {
            reason: format!("corrupted JSON inside decrypted domain '{key}'"),
        }),
        None => Ok(json!({})),
    }
}

fn apply_op_to_inner(inner: &mut VaultInner, op: &ConfigPatchOp) {
    let path = match op {
        ConfigPatchOp::Set { path, .. } | ConfigPatchOp::Unset { path } => path,
    };
    let target = match domain_for_path(path) {
        "routing" => &mut inner.routing,
        "extensions_l1" => &mut inner.extensions_l1,
        "security_l2" => &mut inner.security_l2,
        _ => &mut inner.general,
    };
    match op {
        ConfigPatchOp::Set { path, value } => {
            let normalized_val = match (path.join(".").as_str(), value.as_str()) {
                ("ui.theme" | "ui.appearance_mode", Some(s)) => {
                    json!(crate::schema::normalize_theme_mode(s).unwrap_or("auto"))
                }
                ("ui.language", Some(s)) => {
                    json!(crate::schema::normalize_language_code(s).unwrap_or("zh-CN"))
                }
                _ => value.clone(),
            };
            set_nested_value(target, path, normalized_val)
        }
        ConfigPatchOp::Unset { path } => unset_nested_value(target, path),
    }
}

fn set_nested_value(root: &mut Value, path: &[String], val: Value) {
    if path.is_empty() {
        return;
    }
    let mut cur = root;
    for seg in &path[..path.len() - 1] {
        if !cur.is_object() {
            *cur = Value::Object(Map::new());
        }
        cur = cur
            .as_object_mut()
            .expect("object")
            .entry(seg.clone())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    if !cur.is_object() {
        *cur = Value::Object(Map::new());
    }
    cur.as_object_mut()
        .expect("object")
        .insert(path[path.len() - 1].clone(), val);
}

fn unset_nested_value(root: &mut Value, path: &[String]) {
    if path.is_empty() {
        return;
    }
    let mut cur = root;
    for seg in &path[..path.len() - 1] {
        let Some(obj) = cur.as_object_mut() else {
            return;
        };
        let Some(next) = obj.get_mut(seg) else {
            return;
        };
        cur = next;
    }
    if let Some(obj) = cur.as_object_mut() {
        obj.remove(&path[path.len() - 1]);
    }
}

fn merge_missing_defaults(mut defaults: Value, persisted: Value) -> Value {
    match (&mut defaults, persisted) {
        (Value::Object(dst), Value::Object(src)) => {
            merge_object(dst, &Value::Object(src));
            defaults
        }
        (_, other) => other,
    }
}

fn redact_url_userinfo(raw: &str) -> String {
    let Some(scheme_end) = raw.find("://") else {
        return raw.to_string();
    };
    let rest = &raw[scheme_end + 3..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let Some(at_pos) = authority.rfind('@') else {
        return raw.to_string();
    };
    let mut out = String::with_capacity(raw.len());
    out.push_str(&raw[..scheme_end + 3]);
    out.push_str("[REDACTED]@");
    out.push_str(&rest[at_pos + 1..]);
    out
}

fn is_sensitive_env_or_header_key(key: &str) -> bool {
    let u = key.to_ascii_uppercase();
    u.contains("KEY")
        || u.contains("TOKEN")
        || u.contains("SECRET")
        || u.contains("PASS")
        || u.contains("AUTH")
        || u.contains("COOKIE")
        || u.contains("PRIVATE")
}

fn redact_sensitive_config_values(root: &mut Map<String, Value>) {
    for path in [
        &["network", "proxy_url"][..],
        &["providers", "custom_base_url"][..],
        &["providers", "magpie", "base_url"][..],
        &["telemetry", "otlp_endpoint"][..],
    ] {
        let mut cur: Option<&mut Value> = None;
        for (idx, seg) in path.iter().enumerate() {
            cur = if idx == 0 {
                root.get_mut(*seg)
            } else {
                cur.and_then(|v| v.as_object_mut()).and_then(|m| m.get_mut(*seg))
            };
        }
        if let Some(Value::String(s)) = cur {
            let redacted = redact_url_userinfo(s);
            if redacted != *s {
                *s = redacted;
            }
        }
    }
    if let Some(servers) = root
        .get_mut("mcp")
        .and_then(Value::as_object_mut)
        .and_then(|m| m.get_mut("servers"))
    {
        fn scrub_mcp_node(val: &mut Value) {
            match val {
                Value::Object(map) => {
                    for (k, v) in map.iter_mut() {
                        if k.eq_ignore_ascii_case("env") || k.eq_ignore_ascii_case("headers") {
                            if let Some(env_map) = v.as_object_mut() {
                                for (ek, ev) in env_map.iter_mut() {
                                    if is_sensitive_env_or_header_key(ek) && ev.is_string() {
                                        *ev = Value::String(REDACTED_SECRET_SENTINEL.to_string());
                                    }
                                }
                            }
                        } else if k.eq_ignore_ascii_case("url") {
                            if let Some(s) = v.as_str() {
                                *v = Value::String(redact_url_userinfo(s));
                            }
                        } else {
                            scrub_mcp_node(v);
                        }
                    }
                }
                Value::Array(arr) => {
                    for item in arr {
                        scrub_mcp_node(item);
                    }
                }
                _ => {}
            }
        }
        scrub_mcp_node(servers);
    }
}

fn merge_object(dst: &mut Map<String, Value>, src: &Value) {
    let Some(src_obj) = src.as_object() else {
        return;
    };
    for (k, v) in src_obj {
        match (dst.get_mut(k), v) {
            (Some(Value::Object(existing)), Value::Object(_)) => {
                let existing_val = Value::Object(std::mem::take(existing));
                let mut merged = match existing_val {
                    Value::Object(m) => m,
                    _ => unreachable!(),
                };
                merge_object(&mut merged, v);
                dst.insert(k.clone(), Value::Object(merged));
            }
            _ => {
                dst.insert(k.clone(), v.clone());
            }
        }
    }
}

#[cfg(test)]
mod w1_vault_tests {
    use super::*;
    #[test]
    fn failed_persist_preserves_generation_revision_and_secret() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("state");
        let path = base.join("vault.nxcfg");
        let provider = Arc::new(crate::keys::InMemoryKeyProvider::new());
        let vault = NexusVault::open(&path, provider.clone()).unwrap();
        vault.store_credential("a", "fixture", b"one", 1).unwrap();
        let rev = vault.current_revision().unwrap();
        let generation = vault.current_generation().unwrap();
        let saved = dir.path().join("saved");
        fs::rename(&base, &saved).unwrap();
        fs::write(&base, b"not a directory").unwrap();
        assert!(vault.store_credential("a", "fixture", b"two", 2).is_err());
        assert!(vault.delete_secret("a").is_err());
        assert_eq!(vault.current_revision().unwrap(), rev);
        assert_eq!(vault.current_generation().unwrap(), generation);
        vault.with_unsealed_credential("a", |v| assert_eq!(v, b"one")).unwrap();
        fs::remove_file(base.clone()).unwrap();
        fs::rename(saved, base).unwrap();
        vault.delete_secret("a").unwrap();
        let reopened = NexusVault::open(path, provider).unwrap();
        assert!(reopened.list_credential_sidecars().unwrap().is_empty());
    }

    #[test]
    fn touch_id_proof_rejects_replay_and_stale_timestamps() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.nxcfg");
        let provider = Arc::new(crate::keys::InMemoryKeyProvider::new());
        let vault = NexusVault::open(&path, provider.clone()).unwrap();

        let now = now_epoch_ms();
        let fresh = provider.issue_touch_id_proof("challenge-fresh-1", now);
        let rev = vault.current_revision().unwrap();
        let rev2 = vault
            .apply_touch_id_l2_patch(
                rev,
                &[ConfigPatchOp::Set {
                    path: vec!["security".into(), "offline_local_only".into()],
                    value: json!(true),
                }],
                &fresh,
            )
            .expect("fresh TouchIdProof must succeed");

        // Replaying the exact same proof MUST be rejected.
        let replay_err = vault
            .apply_touch_id_l2_patch(
                rev2,
                &[ConfigPatchOp::Set {
                    path: vec!["security".into(), "offline_local_only".into()],
                    value: json!(false),
                }],
                &fresh,
            )
            .expect_err("replayed TouchIdProof must be rejected");
        assert!(
            matches!(replay_err, VaultError::TouchIdVerificationFailed(ref msg) if msg.contains("replay")),
            "expected replay rejection, got: {replay_err:?}"
        );

        // Stale/expired proof (> 5 minutes old) MUST be rejected.
        let expired = provider.issue_touch_id_proof(
            "challenge-expired-2",
            now - DEFAULT_TOUCH_ID_MAX_AGE_MS - 60_000,
        );
        let expired_err = vault
            .apply_touch_id_l2_patch(
                rev2,
                &[ConfigPatchOp::Set {
                    path: vec!["security".into(), "offline_local_only".into()],
                    value: json!(false),
                }],
                &expired,
            )
            .expect_err("expired TouchIdProof must be rejected");
        assert!(
            matches!(expired_err, VaultError::TouchIdVerificationFailed(ref msg) if msg.contains("expired")),
            "expected freshness rejection, got: {expired_err:?}"
        );
    }
}
