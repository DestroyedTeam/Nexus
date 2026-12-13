//! Shared secret redaction for all SQLite persistence surfaces (`semantic_ledger`,
//! `session_fts`, `checkpoints`, `staged_diff_batches`, `effect_journal`, and logs).
//!
//! Zero external regex dependencies: deterministic linear-time byte scanning plus recursive
//! JSON string-leaf scrubbing that preserves valid JSON syntax.

use serde_json::{Map, Value};

fn is_word_boundary_before(bytes: &[u8], pos: usize) -> bool {
    pos == 0 || !(bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_')
}

fn is_kv_boundary_before(bytes: &[u8], pos: usize) -> bool {
    pos == 0 || !bytes[pos - 1].is_ascii_alphabetic()
}

fn is_sensitive_json_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "api_key"
            | "apikey"
            | "api-key"
            | "access_token"
            | "access-token"
            | "refresh_token"
            | "refresh-token"
            | "client_secret"
            | "client-secret"
            | "secret_key"
            | "secret-key"
            | "private_key"
            | "private-key"
            | "auth_token"
            | "bearer_token"
            | "signing_key"
            | "password"
            | "passwd"
            | "authorization"
            | "x-api-key"
            | "cookie"
            | "set-cookie"
    ) || lower.ends_with("_api_key")
        || lower.ends_with("_secret")
        || lower.ends_with("_token")
        || lower.ends_with("_password")
}

/// Scrubs API keys (`sk-*`, `AIza*`, `AKIA*`), GitHub/Slack tokens, `Bearer` credentials,
/// PEM private keys, URL basic-auth credentials, and secret `KEY=VALUE` assignments.
pub fn redact_secrets(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0usize;

    while i < len {
        let rest = &bytes[i..];

        // 0. PEM private key blocks
        if rest.starts_with(b"-----BEGIN ")
            && let Some(hdr_end) = input[i..].find("PRIVATE KEY-----")
            && hdr_end < 64
        {
            let search_from = i + hdr_end + "PRIVATE KEY-----".len();
            if let Some(end_rel) = input[search_from..].find("-----END ")
                && let Some(tail_rel) = input[search_from + end_rel..].find("-----")
            {
                let after_end = search_from + end_rel + tail_rel + 5;
                let end_line = input[after_end..]
                    .find("-----")
                    .map(|p| after_end + p + 5)
                    .unwrap_or(after_end);
                out.push_str("[REDACTED:PRIVATE_KEY]");
                i = end_line.min(len);
                continue;
            }
        }

        // 1. `sk-[A-Za-z0-9_-]{8,}`
        if is_word_boundary_before(bytes, i) && rest.starts_with(b"sk-") {
            let mut j = i + 3;
            while j < len
                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_' || bytes[j] == b'-')
            {
                j += 1;
            }
            if j - (i + 3) >= 8 {
                out.push_str("[REDACTED:API_KEY]");
                i = j;
                continue;
            }
        }

        // 2. GitHub PAT / OAuth tokens
        if is_word_boundary_before(bytes, i) {
            let gh_prefix = [
                b"github_pat_".as_slice(),
                b"gho_".as_slice(),
                b"ghp_".as_slice(),
                b"ghu_".as_slice(),
                b"ghs_".as_slice(),
                b"ghr_".as_slice(),
            ]
            .into_iter()
            .find(|p| rest.starts_with(p));
            if let Some(pref) = gh_prefix {
                let mut j = i + pref.len();
                while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                    j += 1;
                }
                if j > i + pref.len() {
                    out.push_str("[REDACTED:GH_TOKEN]");
                    i = j;
                    continue;
                }
            }
        }

        // 3. Google API key `AIza[A-Za-z0-9_-]{8,}`
        if is_word_boundary_before(bytes, i) && rest.starts_with(b"AIza") {
            let mut j = i + 4;
            while j < len
                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_' || bytes[j] == b'-')
            {
                j += 1;
            }
            if j - (i + 4) >= 8 {
                out.push_str("[REDACTED:API_KEY]");
                i = j;
                continue;
            }
        }

        // 4. AWS access key `AKIA[0-9A-Z]{16}`
        if is_word_boundary_before(bytes, i) && rest.starts_with(b"AKIA") && rest.len() >= 20 {
            let candidate = &rest[4..20];
            if candidate
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            {
                out.push_str("[REDACTED:AWS_KEY]");
                i += 20;
                continue;
            }
        }

        // 5. Slack tokens (`xoxb-`, `xoxp-`, `xoxa-`, `xoxr-`)
        if is_word_boundary_before(bytes, i) {
            let slack_prefix = [
                b"xoxb-".as_slice(),
                b"xoxp-".as_slice(),
                b"xoxa-".as_slice(),
                b"xoxr-".as_slice(),
            ]
            .into_iter()
            .find(|p| rest.starts_with(p));
            if let Some(pref) = slack_prefix {
                let mut j = i + pref.len();
                while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-') {
                    j += 1;
                }
                if j > i + pref.len() {
                    out.push_str("[REDACTED:SLACK_TOKEN]");
                    i = j;
                    continue;
                }
            }
        }

        // 6. `Bearer <token>` (case-insensitive)
        if is_word_boundary_before(bytes, i)
            && rest.len() >= 7
            && rest[..6].eq_ignore_ascii_case(b"bearer")
            && matches!(rest[6], b' ' | b'\t')
        {
            let mut j = i + 6;
            while j < len && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            if input[j..].starts_with("[REDACTED") {
                out.push_str(&input[i..j]);
                i = j;
                continue;
            }
            let tok_start = j;
            while j < len
                && (bytes[j].is_ascii_alphanumeric()
                    || matches!(bytes[j], b'.' | b'_' | b'-' | b'+' | b'/' | b'='))
            {
                j += 1;
            }
            if j > tok_start {
                out.push_str("Bearer [REDACTED:BEARER]");
                i = j;
                continue;
            }
        }

        // 7. URL basic auth `http(s)://user:pass@host`
        if (rest.starts_with(b"http://") || rest.starts_with(b"https://"))
            && let Some(scheme_end) = input[i..].find("://")
        {
            let auth_start = i + scheme_end + 3;
            let mut auth_end = auth_start;
            while auth_end < len
                && !bytes[auth_end].is_ascii_whitespace()
                && !matches!(bytes[auth_end], b'/' | b'?' | b'#' | b'"' | b'\'' | b'>' | b')')
            {
                auth_end += 1;
            }
            let authority = &input[auth_start..auth_end];
            if let Some(at_pos) = authority.rfind('@')
                && authority[..at_pos].contains(':')
                && !authority[..at_pos].contains("[REDACTED]")
            {
                out.push_str(&input[i..auth_start]);
                out.push_str("[REDACTED]@");
                out.push_str(&authority[at_pos + 1..]);
                i = auth_end;
                continue;
            }
        }

        // 8. Secret `KEY=VALUE` / `ENV_VAR=VALUE` assignments
        if is_kv_boundary_before(bytes, i) {
            let kv_prefix = [
                b"client_secret=".as_slice(),
                b"client-secret=".as_slice(),
                b"access_token=".as_slice(),
                b"access-token=".as_slice(),
                b"refresh_token=".as_slice(),
                b"refresh-token=".as_slice(),
                b"secret_key=".as_slice(),
                b"secret-key=".as_slice(),
                b"private_key=".as_slice(),
                b"auth_token=".as_slice(),
                b"password=".as_slice(),
                b"api_key=".as_slice(),
                b"api-key=".as_slice(),
                b"token=".as_slice(),
            ]
            .into_iter()
            .find(|p| rest.len() >= p.len() && rest[..p.len()].eq_ignore_ascii_case(p));
            if let Some(pref) = kv_prefix {
                let val_start = i + pref.len();
                if val_start < len {
                    let quote = match bytes[val_start] {
                        b'"' => Some(b'"'),
                        b'\'' => Some(b'\''),
                        _ => None,
                    };
                    if let Some(q) = quote {
                        let mut j = val_start + 1;
                        while j < len && bytes[j] != q && bytes[j] != b'\r' && bytes[j] != b'\n' {
                            j += 1;
                        }
                        if j > val_start + 1 {
                            out.push_str(&input[i..val_start]);
                            out.push(q as char);
                            out.push_str("[REDACTED]");
                            if j < len && bytes[j] == q {
                                out.push(q as char);
                                j += 1;
                            }
                            i = j;
                            continue;
                        }
                    } else if input[val_start..].starts_with("[REDACTED") {
                        out.push_str(&input[i..val_start]);
                        i = val_start;
                        continue;
                    } else {
                        let mut j = val_start;
                        while j < len
                            && !bytes[j].is_ascii_whitespace()
                            && !matches!(
                                bytes[j],
                                b'&' | b';' | b',' | b'"' | b'\'' | b')' | b'}' | b']' | b'>' | b'`'
                            )
                        {
                            j += 1;
                        }
                        if j > val_start {
                            out.push_str(&input[i..val_start]);
                            out.push_str("[REDACTED]");
                            i = j;
                            continue;
                        }
                    }
                }
            }
        }

        // Advance one UTF-8 character safely
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// Recursively redacts secrets in a `serde_json::Value` tree, scrubbing both secret-named keys
/// and string values without breaking JSON structure.
pub fn redact_json_value(value: &Value) -> Value {
    match value {
        Value::String(s) => Value::String(redact_secrets(s)),
        Value::Array(arr) => Value::Array(arr.iter().map(redact_json_value).collect()),
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                if is_sensitive_json_key(k) {
                    match v {
                        Value::String(s) if !s.is_empty() && !s.starts_with("[REDACTED") => {
                            out.insert(k.clone(), Value::String("[REDACTED]".to_string()));
                        }
                        _ => {
                            out.insert(k.clone(), redact_json_value(v));
                        }
                    }
                } else {
                    out.insert(k.clone(), redact_json_value(v));
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// Parses `raw_json` if valid JSON, scrubs secrets recursively while preserving valid JSON
/// serialization, or falls back to `redact_secrets(raw_json)` for non-JSON payloads.
pub fn redact_json_string(raw_json: &str) -> String {
    match serde_json::from_str::<Value>(raw_json) {
        Ok(val) => {
            let scrubbed = redact_json_value(&val);
            serde_json::to_string(&scrubbed).unwrap_or_else(|_| redact_secrets(raw_json))
        }
        Err(_) => redact_secrets(raw_json),
    }
}
