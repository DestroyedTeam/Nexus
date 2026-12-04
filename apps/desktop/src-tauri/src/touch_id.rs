//! `L2` Security Center hardware unlock bridge (`objc2-local-authentication` Touch ID / Passcode)
//! and strictly Write-Only (`role("secret")`) credential envelope tracker.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use zeroize::Zeroizing;

const UNLOCK_TTL_MS: i64 = 120_000; // 2-minute hardware session window

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TouchIdAuthMethod {
    Biometrics,
    DevicePasscode,
    DevFallback,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BiometricCapabilityInfo {
    pub biometrics_available: bool,
    pub device_owner_auth_available: bool,
    pub dev_fallback_permitted: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TouchIdUnlockReceipt {
    pub unlocked: bool,
    pub method: TouchIdAuthMethod,
    pub seal_ticket_nonce: String,
    pub expires_at_ms: i64,
    pub reason_echo: String,
}

/// Redacted presence metadata only (`role("secret")` write-only contract).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretPresenceRecord {
    pub cred_id: String,
    pub provider_label: String,
    pub env_key: String,
    pub configured: bool,
    pub vault_generation: u64,
    pub last_rotated_ms: i64,
    #[serde(default)]
    pub fingerprint_prefix: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct L2SecurityPolicyState {
    pub vault_generation: u64,
    pub seatbelt_strict_enforced: bool,
    pub audit_token_lineage_enforced: bool,
    pub offline_local_only_lock: bool,
    pub deny_unverified_mcp_exec: bool,
    pub keychain_anti_rollback_guard: bool,
}

#[derive(Clone)]
pub struct L2SecurityBridge {
    dev_fallback_permitted: bool,
    ticket_hashes: Arc<RwLock<Vec<(blake3::Hash, i64)>>>,
    secrets_presence: Arc<RwLock<BTreeMap<String, SecretPresenceRecord>>>,
    policy_state: Arc<RwLock<L2SecurityPolicyState>>,
}

impl L2SecurityBridge {
    pub fn new(dev_fallback_permitted: bool) -> Self {
        let now = now_ms();
        let mut initial = BTreeMap::new();
        for (cred_id, label, env_key, configured) in [
            ("openai.api_key", "OpenAI Responses Direct", "OPENAI_API_KEY", false),
            ("anthropic.api_key", "Anthropic Claude Direct", "ANTHROPIC_API_KEY", false),
            ("gemini.api_key", "Google Gemini Direct", "GEMINI_API_KEY", false),
            ("deepseek.api_key", "DeepSeek V4 Direct", "DEEPSEEK_API_KEY", false),
        ] {
            initial.insert(
                cred_id.to_string(),
                SecretPresenceRecord {
                    cred_id: cred_id.to_string(),
                    provider_label: label.to_string(),
                    env_key: env_key.to_string(),
                    configured,
                    vault_generation: 1,
                    last_rotated_ms: now,
                    fingerprint_prefix: String::new(),
                },
            );
        }

        Self {
            dev_fallback_permitted,
            ticket_hashes: Arc::new(RwLock::new(Vec::new())),
            secrets_presence: Arc::new(RwLock::new(initial)),
            policy_state: Arc::new(RwLock::new(L2SecurityPolicyState {
                vault_generation: 4,
                seatbelt_strict_enforced: true,
                audit_token_lineage_enforced: true,
                offline_local_only_lock: false,
                deny_unverified_mcp_exec: true,
                keychain_anti_rollback_guard: true,
            })),
        }
    }

    pub fn probe_capability(&self) -> BiometricCapabilityInfo {
        #[cfg(target_os = "macos")]
        {
            let (bio_ok, owner_ok, detail) = macos_la::probe_policies();
            BiometricCapabilityInfo {
                biometrics_available: bio_ok,
                device_owner_auth_available: owner_ok,
                dev_fallback_permitted: self.dev_fallback_permitted,
                detail,
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            BiometricCapabilityInfo {
                biometrics_available: false,
                device_owner_auth_available: false,
                dev_fallback_permitted: self.dev_fallback_permitted,
                detail: "LocalAuthentication requires macOS".to_string(),
            }
        }
    }

    pub async fn authenticate(
        &self,
        reason: &str,
        prefer_dev_fallback: bool,
    ) -> Result<TouchIdUnlockReceipt, String> {
        let clean_reason = if reason.trim().is_empty() {
            "解锁 Nexus L2 零信任安全中心并重签 VMK_L2_Seal"
        } else {
            reason.trim()
        };

        let mock_env = std::env::var("NEXUS_TOUCH_ID_MOCK").unwrap_or_default();
        let method = if self.dev_fallback_permitted && (prefer_dev_fallback || mock_env == "pass") {
            TouchIdAuthMethod::DevFallback
        } else {
            #[cfg(target_os = "macos")]
            {
                match macos_la::evaluate_human_presence(clean_reason).await {
                    Ok(m) => m,
                    Err(err) if self.dev_fallback_permitted && prefer_dev_fallback => {
                        tracing::warn!("Touch ID unavailable ({err}), using explicit dev fallback");
                        TouchIdAuthMethod::DevFallback
                    }
                    Err(err) => return Err(format!("ERR_TOUCH_ID_REJECTED: {err}")),
                }
            }
            #[cfg(not(target_os = "macos"))]
            {
                if self.dev_fallback_permitted {
                    TouchIdAuthMethod::DevFallback
                } else {
                    return Err("ERR_TOUCH_ID_UNSUPPORTED_OS".to_string());
                }
            }
        };

        let expires_at_ms = now_ms() + UNLOCK_TTL_MS;
        let nonce = format!("l2seal_{}", ulid::Ulid::new());
        let nonce_hash = blake3::hash(nonce.as_bytes());
        self.ticket_hashes.write().await.push((nonce_hash, expires_at_ms));

        Ok(TouchIdUnlockReceipt {
            unlocked: true,
            method,
            seal_ticket_nonce: nonce,
            expires_at_ms,
            reason_echo: clean_reason.to_string(),
        })
    }

    /// Constant-time BLAKE3 digest scan over active unexpired Touch ID tickets.
    async fn verify_active_ticket(&self, ticket_nonce: &str) -> Result<(), String> {
        let now = now_ms();
        let candidate_hash = blake3::hash(ticket_nonce.as_bytes());
        let mut guard = self.ticket_hashes.write().await;
        guard.retain(|(_, exp)| *exp > now);

        let mut matched = false;
        for (stored_hash, exp) in guard.iter() {
            if *exp > now && *stored_hash == candidate_hash {
                matched = true;
            }
        }
        if matched {
            Ok(())
        } else {
            Err("ERR_L2_SEAL_LOCKED: Touch ID ticket missing or expired; re-authenticate".to_string())
        }
    }

    /// Public verification helper so `commands.rs` can enforce active Touch ID tickets
    /// before forwarding live L2 writes to `nexusd`.
    pub async fn verify_ticket(&self, ticket_nonce: &str) -> Result<(), String> {
        self.verify_active_ticket(ticket_nonce).await
    }

    pub async fn list_secret_presence(&self) -> Vec<SecretPresenceRecord> {
        self.secrets_presence.read().await.values().cloned().collect()
    }

    pub async fn list_secret_sidecars_fallback(&self) -> Vec<nexus_types::SecretSidecarSummary> {
        self.secrets_presence
            .read()
            .await
            .values()
            .filter(|r| r.configured)
            .map(|r| nexus_types::SecretSidecarSummary {
                cred_id: r.cred_id.clone(),
                provider_scope: r.provider_label.clone(),
                created_by: "loopback_fallback".to_string(),
                updated_at_ms: r.last_rotated_ms,
                fingerprint_prefix: r.fingerprint_prefix.clone(),
            })
            .collect()
    }

    pub async fn seal_secret_fallback(
        &self,
        cred_id: String,
        provider_scope: String,
        secret_buf: Zeroizing<String>,
    ) -> Result<nexus_types::SecretSidecarSummary, String> {
        if secret_buf.trim().len() < 6 {
            return Err("ERR_SECRET_TOO_SHORT: credential must be at least 6 characters".to_string());
        }
        let fp = blake3::hash(secret_buf.trim().as_bytes()).to_hex()[..12].to_string();
        drop(secret_buf);

        let mut policy = self.policy_state.write().await;
        policy.vault_generation += 1;
        let next_gen = policy.vault_generation;
        drop(policy);

        let ts = now_ms();
        let rec = SecretPresenceRecord {
            cred_id: cred_id.clone(),
            provider_label: provider_scope.clone(),
            env_key: cred_id.to_ascii_uppercase().replace('.', "_"),
            configured: true,
            vault_generation: next_gen,
            last_rotated_ms: ts,
            fingerprint_prefix: fp.clone(),
        };
        self.secrets_presence
            .write()
            .await
            .insert(cred_id.clone(), rec);

        Ok(nexus_types::SecretSidecarSummary {
            cred_id,
            provider_scope,
            created_by: "loopback_fallback".to_string(),
            updated_at_ms: ts,
            fingerprint_prefix: fp,
        })
    }

    pub async fn get_l2_policy_state(&self) -> L2SecurityPolicyState {
        self.policy_state.read().await.clone()
    }

    /// Write-Only credential envelope seal: receives `Zeroizing<String>` directly from IPC
    /// deserialization, verifies active Touch ID ticket, advances `vault_generation`, and zeroes on drop.
    pub async fn seal_write_only_secret(
        &self,
        ticket_nonce: &str,
        cred_id: String,
        provider_label: String,
        env_key: String,
        secret_buf: Zeroizing<String>,
    ) -> Result<SecretPresenceRecord, String> {
        self.verify_active_ticket(ticket_nonce).await?;

        if secret_buf.trim().len() < 6 {
            return Err("ERR_SECRET_TOO_SHORT: credential must be at least 6 characters".to_string());
        }

        let fp = blake3::hash(secret_buf.trim().as_bytes()).to_hex()[..12].to_string();
        let mut policy = self.policy_state.write().await;
        policy.vault_generation += 1;
        let next_gen = policy.vault_generation;
        drop(policy);
        drop(secret_buf);

        let record = SecretPresenceRecord {
            cred_id: cred_id.clone(),
            provider_label,
            env_key,
            configured: true,
            vault_generation: next_gen,
            last_rotated_ms: now_ms(),
            fingerprint_prefix: fp,
        };
        self.secrets_presence
            .write()
            .await
            .insert(cred_id, record.clone());

        Ok(record)
    }

    pub async fn update_l2_policy_toggle(
        &self,
        ticket_nonce: &str,
        field: &str,
        enabled: bool,
    ) -> Result<L2SecurityPolicyState, String> {
        self.verify_active_ticket(ticket_nonce).await?;
        let mut guard = self.policy_state.write().await;
        match field {
            "seatbelt_strict_enforced" => guard.seatbelt_strict_enforced = enabled,
            "audit_token_lineage_enforced" => guard.audit_token_lineage_enforced = enabled,
            "offline_local_only_lock" => guard.offline_local_only_lock = enabled,
            "deny_unverified_mcp_exec" => guard.deny_unverified_mcp_exec = enabled,
            "keychain_anti_rollback_guard" => guard.keychain_anti_rollback_guard = enabled,
            other => return Err(format!("ERR_UNKNOWN_L2_POLICY_FIELD: {other}")),
        }
        guard.vault_generation += 1;
        Ok(guard.clone())
    }
}

#[cfg(target_os = "macos")]
mod macos_la {
    use super::TouchIdAuthMethod;
    use block2::RcBlock;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSError, NSString};
    use objc2_local_authentication::{LAContext, LAPolicy};

    pub fn probe_policies() -> (bool, bool, String) {
        unsafe {
            let context = LAContext::new();
            let bio: Result<(), Retained<NSError>> = msg_send![
                &context,
                canEvaluatePolicy: LAPolicy::DeviceOwnerAuthenticationWithBiometrics,
                error: _
            ];
            let owner: Result<(), Retained<NSError>> = msg_send![
                &context,
                canEvaluatePolicy: LAPolicy::DeviceOwnerAuthentication,
                error: _
            ];
            let detail = match (&bio, &owner) {
                (Ok(()), _) => "Touch ID hardware enrolled & ready (coreautha)".to_string(),
                (Err(_), Ok(())) => "System Passcode / Apple Watch authentication ready".to_string(),
                (Err(e1), Err(_)) => e1.localizedDescription().to_string(),
            };
            (bio.is_ok(), owner.is_ok(), detail)
        }
    }

    pub async fn evaluate_human_presence(reason: &str) -> Result<TouchIdAuthMethod, String> {
        let reason_owned = reason.to_string();
        let (async_tx, async_rx) = tokio::sync::oneshot::channel::<Result<TouchIdAuthMethod, String>>();

        std::thread::spawn(move || {
            let (done_tx, done_rx) = std::sync::mpsc::channel::<Result<TouchIdAuthMethod, String>>();
            let done_cell = std::sync::Mutex::new(Some(done_tx));

            let context_guard = unsafe {
                let context = LAContext::new();
                let bio_ok: Result<(), Retained<NSError>> = msg_send![
                    &context,
                    canEvaluatePolicy: LAPolicy::DeviceOwnerAuthenticationWithBiometrics,
                    error: _
                ];
                let (policy, method) = if bio_ok.is_ok() {
                    (
                        LAPolicy::DeviceOwnerAuthenticationWithBiometrics,
                        TouchIdAuthMethod::Biometrics,
                    )
                } else {
                    let owner_ok: Result<(), Retained<NSError>> = msg_send![
                        &context,
                        canEvaluatePolicy: LAPolicy::DeviceOwnerAuthentication,
                        error: _
                    ];
                    if let Err(err) = owner_ok {
                        let _ = async_tx.send(Err(err.localizedDescription().to_string()));
                        return;
                    }
                    (
                        LAPolicy::DeviceOwnerAuthentication,
                        TouchIdAuthMethod::DevicePasscode,
                    )
                };

                let ns_reason = NSString::from_str(&reason_owned);
                let block = RcBlock::new(move |success: Bool, error: *mut NSError| {
                    let outcome = if success.as_bool() {
                        Ok(method)
                    } else if let Some(err_ref) = error.as_ref() {
                        Err(err_ref.localizedDescription().to_string())
                    } else {
                        Err("User cancelled authentication".to_string())
                    };
                    if let Ok(mut guard) = done_cell.lock()
                        && let Some(sender) = guard.take()
                    {
                        let _ = sender.send(outcome);
                    }
                });

                let _: () = msg_send![
                    &context,
                    evaluatePolicy: policy,
                    localizedReason: &*ns_reason,
                    reply: &*block
                ];
                context
            };

            let outcome = done_rx
                .recv()
                .unwrap_or_else(|_| Err("Touch ID callback channel dropped".to_string()));
            drop(context_guard);
            let _ = async_tx.send(outcome);
        });

        async_rx
            .await
            .map_err(|_| "Touch ID worker thread cancelled".to_string())?
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn l2_secret_sealing_is_write_only_and_requires_ticket() {
        let bridge = L2SecurityBridge::new(true);

        let denied = bridge
            .seal_write_only_secret(
                "forged_ticket",
                "cred_openai_responses".into(),
                "OpenAI".into(),
                "OPENAI_API_KEY".into(),
                Zeroizing::new("sk-test-super-secret-value".into()),
            )
            .await;
        assert!(denied.is_err());

        let receipt = bridge
            .authenticate("Unit test L2 unlock", true)
            .await
            .unwrap();
        assert!(receipt.unlocked);
        assert_eq!(receipt.method, TouchIdAuthMethod::DevFallback);

        let sealed = bridge
            .seal_write_only_secret(
                &receipt.seal_ticket_nonce,
                "cred_gemini_vertex".into(),
                "Google Gemini Direct (Track A)".into(),
                "GEMINI_API_KEY".into(),
                Zeroizing::new("AIzaSyTestWriteOnlyEnvelopeKey999".into()),
            )
            .await
            .unwrap();
        assert!(sealed.configured);
        assert_eq!(sealed.vault_generation, 5);

        let dumped = serde_json::to_string(&bridge.list_secret_presence().await).unwrap();
        assert!(!dumped.contains("AIzaSyTestWriteOnlyEnvelopeKey999"));
    }
}
