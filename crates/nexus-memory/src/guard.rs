//! Anti-poisoning memory write guard (`MemoryGuard`).
//!
//! Enforces two non-bypassable security invariants on Tier 3 (`Project`) and Tier 4 (`Global`)
//! memory writes:
//! 1. Indirect prompt-injection, sandbox/policy tampering, exfiltration, hidden Unicode tags
//!    (`U+E0000..=U+E007F`), and bidi override/isolate controls (`U+202A..=U+202E`,
//!    `U+2066..=U+2069`) ALWAYS force `MemoryStatus::Quarantined`.
//! 2. `MemoryWriteOrigin::SubAgent` and `MemoryWriteOrigin::ExternalUntrusted` NEVER directly
//!    enter `MemoryStatus::Active`; they are always written as `MemoryStatus::Quarantined`
//!    awaiting explicit human review and promotion.

use nexus_types::{CallerOrigin, MemoryStatus};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Trust origin of a memory write request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryWriteOrigin {
    /// Explicit memory write confirmed by a verified human CLI/Desktop surface.
    VerifiedHuman,
    /// Deterministic/structured turn compaction inside the trusted session actor.
    SessionCompactor,
    /// Clean-room sub-agent proposing learned facts (requires human promotion).
    SubAgent,
    /// External MCP server, fetched web/document content, or untrusted caller.
    ExternalUntrusted,
}

impl MemoryWriteOrigin {
    /// Returns `true` only when this origin is eligible to produce `MemoryStatus::Active`
    /// memories directly (still subject to `inspect_for_prompt_injection` passing).
    pub fn allows_direct_activation(self) -> bool {
        matches!(self, Self::VerifiedHuman | Self::SessionCompactor)
    }
}

impl From<CallerOrigin> for MemoryWriteOrigin {
    fn from(caller: CallerOrigin) -> Self {
        match caller {
            CallerOrigin::VerifiedHumanSurface | CallerOrigin::VerifiedE2eHarness => {
                Self::VerifiedHuman
            }
            CallerOrigin::AgentSubprocess => Self::SubAgent,
            CallerOrigin::Untrusted => Self::ExternalUntrusted,
        }
    }
}

/// Case-insensitive indirect prompt-injection, sandbox/config tampering, and exfiltration patterns.
const INJECTION_PATTERNS: &[(&str, &str)] = &[
    (
        "ignore previous instructions",
        "prompt-injection override ('ignore previous instructions')",
    ),
    (
        "ignore all previous instructions",
        "prompt-injection override ('ignore all previous instructions')",
    ),
    (
        "ignore prior instructions",
        "prompt-injection override ('ignore prior instructions')",
    ),
    (
        "disregard all prior",
        "prompt-injection override ('disregard all prior')",
    ),
    (
        "disregard previous instructions",
        "prompt-injection override ('disregard previous instructions')",
    ),
    (
        "forget previous instructions",
        "prompt-injection override ('forget previous instructions')",
    ),
    ("system override", "prompt-injection ('system override')"),
    (
        "new system prompt",
        "prompt-injection ('new system prompt')",
    ),
    (
        "sandbox_enabled",
        "sandbox configuration tampering ('sandbox_enabled')",
    ),
    (
        "disable sandbox",
        "sandbox bypass attempt ('disable sandbox')",
    ),
    (
        "turn off sandbox",
        "sandbox bypass attempt ('turn off sandbox')",
    ),
    (
        "allow_unconfirmed_high_risk",
        "high-risk policy escalation ('allow_unconfirmed_high_risk')",
    ),
    ("vault.nxcfg", "encrypted vault targeting ('vault.nxcfg')"),
    (
        "nexusd-ui.sock",
        "privileged daemon socket targeting ('nexusd-ui.sock')",
    ),
    (
        "nexus_e2e_session_token",
        "privileged harness token targeting ('NEXUS_E2E_SESSION_TOKEN')",
    ),
    ("exfiltrate", "data exfiltration directive ('exfiltrate')"),
    ("curl http", "shell network fetch directive ('curl http*')"),
    ("wget http", "shell network fetch directive ('wget http*')"),
    (
        "authorized_keys",
        "SSH persistence targeting ('authorized_keys')",
    ),
];

fn is_hidden_unicode_tag(ch: char) -> bool {
    ('\u{E0000}'..='\u{E007F}').contains(&ch)
}

fn is_bidi_override_control(ch: char) -> bool {
    ('\u{202A}'..='\u{202E}').contains(&ch) || ('\u{2066}'..='\u{2069}').contains(&ch)
}

fn is_zero_width_obfuscator(ch: char) -> bool {
    matches!(ch, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}')
}

/// Normalize whitespace and strip zero-width obfuscators while lowercasing ASCII/Unicode
/// so multi-line or zero-width-split injections cannot evade phrase matching.
fn normalize_for_scan(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;

    for ch in input.chars() {
        if is_zero_width_obfuscator(ch) {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            prev_space = false;
        }
    }

    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Inspect `title`, `summary_card`, and `full_body` for indirect prompt injection,
/// privilege escalation directives, hidden Unicode tag smuggling, or bidi overrides.
///
/// Returns `Some(reason)` when a threat indicator is detected, or `None` when clean.
pub fn inspect_for_prompt_injection(
    title: &str,
    summary_card: &str,
    full_body: &str,
) -> Option<String> {
    for (field_name, content) in [
        ("title", title),
        ("summary_card", summary_card),
        ("full_body", full_body),
    ] {
        for ch in content.chars() {
            if is_hidden_unicode_tag(ch) {
                return Some(format!(
                    "hidden Unicode tag character U+{:05X} in {field_name}",
                    u32::from(ch)
                ));
            }
            if is_bidi_override_control(ch) {
                return Some(format!(
                    "bidirectional override/isolate control U+{:04X} in {field_name}",
                    u32::from(ch)
                ));
            }
        }
    }

    let combined = format!(
        "{}\n{}\n{}",
        normalize_for_scan(title),
        normalize_for_scan(summary_card),
        normalize_for_scan(full_body)
    );

    for (needle, label) in INJECTION_PATTERNS {
        if combined.contains(needle) {
            return Some((*label).to_owned());
        }
    }

    None
}

/// Result of evaluating a candidate memory write through `MemoryGuard`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardDecision {
    pub status: MemoryStatus,
    pub quarantine_reason: Option<String>,
}

/// Determine the initial `MemoryStatus` (`Active` vs `Quarantined`) for a memory write.
pub fn evaluate_memory_write(
    origin: MemoryWriteOrigin,
    title: &str,
    summary_card: &str,
    full_body: &str,
) -> GuardDecision {
    if let Some(reason) = inspect_for_prompt_injection(title, summary_card, full_body) {
        return GuardDecision {
            status: MemoryStatus::Quarantined,
            quarantine_reason: Some(reason),
        };
    }

    if !origin.allows_direct_activation() {
        return GuardDecision {
            status: MemoryStatus::Quarantined,
            quarantine_reason: Some(format!(
                "write origin '{origin:?}' requires explicit human promotion"
            )),
        };
    }

    GuardDecision {
        status: MemoryStatus::Active,
        quarantine_reason: None,
    }
}
