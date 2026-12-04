//! Chained `HMAC-SHA256` tamper-evident security audit log (`K_audit_hmac`).

use crate::PolicyError;
use hmac::{Hmac, Mac};
use nexus_types::{CallerOrigin, ConfigRiskLevel};
use parking_lot::Mutex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

type HmacSha256 = Hmac<Sha256>;

pub const GENESIS_AUDIT_HMAC: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuditChainEntry {
    pub seq: u64,
    pub recorded_at_ms: i64,
    pub caller_origin: CallerOrigin,
    pub pid: u32,
    pub action: String,
    pub risk_level: ConfigRiskLevel,
    pub decision: String,
    pub detail_json: String,
    pub prev_hmac: String,
    pub entry_hmac: String,
}

pub trait AuditSink: Send + Sync {
    fn persist_entry(&self, entry: &AuditChainEntry) -> Result<(), String>;
}

pub struct HmacAuditChain {
    key: Zeroizing<[u8; 32]>,
    state: Mutex<ChainState>,
    sink: Option<Box<dyn AuditSink>>,
}

struct ChainState {
    next_seq: u64,
    last_hmac: String,
    entries: Vec<AuditChainEntry>,
}

impl HmacAuditChain {
    pub fn new(key: Zeroizing<[u8; 32]>, sink: Option<Box<dyn AuditSink>>) -> Self {
        Self {
            key,
            state: Mutex::new(ChainState {
                next_seq: 1,
                last_hmac: GENESIS_AUDIT_HMAC.to_string(),
                entries: Vec::new(),
            }),
            sink,
        }
    }

    /// Restores chain tail from durable storage rows and immediately verifies every link.
    pub fn restore(
        key: Zeroizing<[u8; 32]>,
        existing: Vec<AuditChainEntry>,
        sink: Option<Box<dyn AuditSink>>,
    ) -> Result<Self, PolicyError> {
        verify_entries_with_key(&key, &existing)?;
        let (next_seq, last_hmac) = match existing.last() {
            Some(last) => (last.seq + 1, last.entry_hmac.clone()),
            None => (1, GENESIS_AUDIT_HMAC.to_string()),
        };
        Ok(Self {
            key,
            state: Mutex::new(ChainState {
                next_seq,
                last_hmac,
                entries: existing,
            }),
            sink,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn append(
        &self,
        recorded_at_ms: i64,
        caller_origin: CallerOrigin,
        pid: u32,
        action: impl Into<String>,
        risk_level: ConfigRiskLevel,
        decision: impl Into<String>,
        detail_json: impl Into<String>,
    ) -> Result<AuditChainEntry, PolicyError> {
        let action = action.into();
        let decision = decision.into();
        let detail_json = detail_json.into();

        let mut guard = self.state.lock();
        let seq = guard.next_seq;
        let prev_hmac = guard.last_hmac.clone();
        let entry_hmac = compute_entry_hmac(
            &self.key,
            seq,
            recorded_at_ms,
            caller_origin,
            pid,
            &action,
            risk_level,
            &decision,
            &detail_json,
            &prev_hmac,
        );

        let entry = AuditChainEntry {
            seq,
            recorded_at_ms,
            caller_origin,
            pid,
            action,
            risk_level,
            decision,
            detail_json,
            prev_hmac,
            entry_hmac: entry_hmac.clone(),
        };

        if let Some(sink) = &self.sink {
            sink.persist_entry(&entry)
                .map_err(PolicyError::AuditPersistenceFailed)?;
        }

        guard.next_seq += 1;
        guard.last_hmac = entry_hmac;
        guard.entries.push(entry.clone());
        Ok(entry)
    }

    pub fn snapshot(&self) -> Vec<AuditChainEntry> {
        self.state.lock().entries.clone()
    }

    pub fn verify_self(&self) -> Result<usize, PolicyError> {
        let entries = self.snapshot();
        verify_entries_with_key(&self.key, &entries)?;
        Ok(entries.len())
    }
}

pub fn verify_entries_with_key(
    key: &[u8; 32],
    entries: &[AuditChainEntry],
) -> Result<(), PolicyError> {
    let mut expected_prev = GENESIS_AUDIT_HMAC.to_string();
    for (idx, entry) in entries.iter().enumerate() {
        let expected_seq = (idx as u64) + 1;
        if entry.seq != expected_seq {
            return Err(PolicyError::AuditChainTampered {
                seq: entry.seq,
                reason: format!("expected contiguous seq {expected_seq}, got {}", entry.seq),
            });
        }
        if entry.prev_hmac != expected_prev {
            return Err(PolicyError::AuditChainTampered {
                seq: entry.seq,
                reason: "prev_hmac link broken".into(),
            });
        }
        let recomputed = compute_entry_hmac(
            key,
            entry.seq,
            entry.recorded_at_ms,
            entry.caller_origin,
            entry.pid,
            &entry.action,
            entry.risk_level,
            &entry.decision,
            &entry.detail_json,
            &entry.prev_hmac,
        );
        if !constant_time_hex_eq(&recomputed, &entry.entry_hmac) {
            return Err(PolicyError::AuditChainTampered {
                seq: entry.seq,
                reason: "HMAC-SHA256 authentication tag mismatch".into(),
            });
        }
        expected_prev = entry.entry_hmac.clone();
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn compute_entry_hmac(
    key: &[u8; 32],
    seq: u64,
    recorded_at_ms: i64,
    caller_origin: CallerOrigin,
    pid: u32,
    action: &str,
    risk_level: ConfigRiskLevel,
    decision: &str,
    detail_json: &str,
    prev_hmac: &str,
) -> String {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key).expect("32-byte HMAC key");
    mac.update(b"dev.nexus.harness/audit-v2:");
    mac.update(&seq.to_be_bytes());
    mac.update(&recorded_at_ms.to_be_bytes());
    mac.update(&pid.to_be_bytes());
    let origin_str = serde_json::to_string(&caller_origin).unwrap_or_default();
    let risk_str = serde_json::to_string(&risk_level).unwrap_or_default();
    for field in [
        origin_str.as_bytes(),
        action.as_bytes(),
        risk_str.as_bytes(),
        decision.as_bytes(),
        detail_json.as_bytes(),
        prev_hmac.as_bytes(),
    ] {
        mac.update(&(field.len() as u32).to_be_bytes());
        mac.update(field);
    }
    hex::encode(mac.finalize().into_bytes())
}

fn constant_time_hex_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut acc = 0u8;
    for (&x, &y) in a.as_bytes().iter().zip(b.as_bytes()) {
        acc |= x ^ y;
    }
    acc == 0
}
