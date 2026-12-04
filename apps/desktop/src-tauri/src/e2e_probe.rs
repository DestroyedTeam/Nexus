//! `nexus-ui-auto` White-Box Verification Gate.
//!
//! Hardened per independent Red-Team audit:
//! - Constant-time fixed-length BLAKE3 digest comparison (zero token length leakage)
//! - Non-blocking async metadata resolution inside Tokio tasks (zero `blocking_read`/`block_on`)
//! - Bounded 4 KiB socket line reads + `0o700` parent directory + socket-type verification
//! - Live `NSWindow` title readback & re-assertion so `[E2E VERIFICATION INSTANCE]` cannot drift

use serde::{Deserialize, Serialize};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::RwLock;
use zeroize::Zeroizing;

pub const E2E_TITLE_BANNER: &str = "Nexus [E2E VERIFICATION INSTANCE]";
pub const STANDARD_WINDOW_TITLE: &str = "Nexus";

pub type ProbeMetaFuture = Pin<Box<dyn Future<Output = (String, String, String, u64, String)> + Send>>;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiTelemetryReport {
    pub applied_stream_seq: u64,
    pub applied_ledger_seq: u64,
    pub active_session_id: Option<String>,
    pub state_rev: u64,
    pub console_error_count: u64,
    pub ax_interactive_count: u64,
    pub pending_approval_ids: Vec<String>,
    pub active_surface: String,
    pub ime_composing: bool,
    pub xterm_screen_reader_mode: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WhiteboxInspectionSnapshot {
    pub e2e_mode_active: bool,
    pub window_title: String,
    pub transport_mode: String,
    pub socket_path: String,
    pub daemon_boot_id: String,
    pub daemon_stream_seq: u64,
    pub ui: UiTelemetryReport,
    pub timestamp_ms: i64,
}

#[derive(Clone)]
pub struct E2eProbeGate {
    expected_token_hash: Option<blake3::Hash>,
    _token_guard: Option<Arc<Zeroizing<String>>>,
    telemetry: Arc<RwLock<UiTelemetryReport>>,
}

impl E2eProbeGate {
    pub fn from_env() -> Self {
        let raw = std::env::var("NEXUS_E2E_SESSION_TOKEN")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        let expected_token_hash = raw.as_ref().map(|t| blake3::hash(t.as_bytes()));
        let token_guard = raw.map(|t| Arc::new(Zeroizing::new(t)));

        Self {
            expected_token_hash,
            _token_guard: token_guard,
            telemetry: Arc::new(RwLock::new(UiTelemetryReport {
                active_surface: "workbench".to_string(),
                xterm_screen_reader_mode: true,
                ..Default::default()
            })),
        }
    }

    #[cfg(test)]
    pub fn with_token_for_test(token: Option<&str>) -> Self {
        let clean = token.filter(|t| !t.is_empty()).map(|t| t.to_string());
        Self {
            expected_token_hash: clean.as_ref().map(|t| blake3::hash(t.as_bytes())),
            _token_guard: clean.map(|t| Arc::new(Zeroizing::new(t))),
            telemetry: Arc::new(RwLock::new(UiTelemetryReport::default())),
        }
    }

    pub fn is_active(&self) -> bool {
        self.expected_token_hash.is_some()
    }

    pub fn enforced_window_title(&self) -> &'static str {
        if self.is_active() {
            E2E_TITLE_BANNER
        } else {
            STANDARD_WINDOW_TITLE
        }
    }

    /// Fixed-time 32-byte BLAKE3 digest equality (`blake3::Hash::eq` uses `constant_time_eq`),
    /// leaking neither token bytes nor token length.
    pub fn verify_token(&self, candidate: &str) -> Result<(), String> {
        let Some(expected_hash) = &self.expected_token_hash else {
            return Err(
                "ERR_E2E_LOCKED: NEXUS_E2E_SESSION_TOKEN was not injected at launch".to_string(),
            );
        };
        let candidate_hash = blake3::hash(candidate.as_bytes());
        if *expected_hash != candidate_hash {
            return Err("ERR_E2E_UNAUTHORIZED: invalid NEXUS_E2E_SESSION_TOKEN".to_string());
        }
        Ok(())
    }

    pub async fn record_telemetry(&self, report: UiTelemetryReport) {
        *self.telemetry.write().await = report;
    }

    pub async fn inspect(
        &self,
        token: &str,
        transport_mode: String,
        socket_path: String,
        daemon_boot_id: String,
        daemon_stream_seq: u64,
        live_window_title: String,
    ) -> Result<WhiteboxInspectionSnapshot, String> {
        self.verify_token(token)?;
        let ui = self.telemetry.read().await.clone();
        Ok(WhiteboxInspectionSnapshot {
            e2e_mode_active: true,
            window_title: live_window_title,
            transport_mode,
            socket_path,
            daemon_boot_id,
            daemon_stream_seq,
            ui,
            timestamp_ms: now_ms(),
        })
    }

    /// Optional external Unix socket listener (`NEXUS_E2E_PROBE_SOCK`) for `T5` / `nexus-ui-auto`.
    /// Uses purely async `meta_provider` (zero `blocking_read` / `block_on`) and 4 KiB bounded reads.
    pub fn spawn_optional_external_probe_socket<F>(&self, meta_provider: F)
    where
        F: Fn() -> ProbeMetaFuture + Send + Sync + 'static,
    {
        if !self.is_active() {
            return;
        }
        let Ok(sock_str) = std::env::var("NEXUS_E2E_PROBE_SOCK") else {
            return;
        };
        if sock_str.trim().is_empty() {
            return;
        }
        let sock_path = PathBuf::from(sock_str);
        let gate = self.clone();
        let meta_provider = Arc::new(meta_provider);

        tauri::async_runtime::spawn(async move {
            if let Some(parent) = sock_path.parent() {
                let _ = std::fs::create_dir_all(parent);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
                }
            }

            if let Ok(meta) = std::fs::symlink_metadata(&sock_path) {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::FileTypeExt;
                    if !meta.file_type().is_socket() {
                        tracing::error!(
                            "Refusing to remove non-socket path at NEXUS_E2E_PROBE_SOCK: {}",
                            sock_path.display()
                        );
                        return;
                    }
                }
                let _ = std::fs::remove_file(&sock_path);
            }

            let Ok(listener) = UnixListener::bind(&sock_path) else {
                return;
            };
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));
            }

            while let Ok((stream, _)) = listener.accept().await {
                let gate_clone = gate.clone();
                let meta_clone = meta_provider.clone();
                tokio::spawn(async move {
                    let (rd, mut wr) = stream.into_split();
                    let bounded_rd = rd.take(4096);
                    let mut lines = BufReader::new(bounded_rd).lines();
                    if let Ok(Some(line)) = lines.next_line().await {
                        #[derive(Deserialize)]
                        struct ProbeReq {
                            token: String,
                        }
                        let resp_json = match serde_json::from_str::<ProbeReq>(&line) {
                            Ok(req) => {
                                let (mode, path, boot_id, seq, live_title) = meta_clone().await;
                                match gate_clone
                                    .inspect(&req.token, mode, path, boot_id, seq, live_title)
                                    .await
                                {
                                    Ok(snap) => serde_json::to_string(&snap).unwrap_or_default(),
                                    Err(err) => serde_json::json!({ "error": err }).to_string(),
                                }
                            }
                            Err(err) => serde_json::json!({ "error": err.to_string() }).to_string(),
                        };
                        let _ = wr.write_all(format!("{resp_json}\n").as_bytes()).await;
                    }
                });
            }
        });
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
    async fn e2e_gate_remains_locked_without_token() {
        let gate = E2eProbeGate::with_token_for_test(None);
        assert!(!gate.is_active());
        assert_eq!(gate.enforced_window_title(), STANDARD_WINDOW_TITLE);
        let err = gate
            .inspect(
                "any",
                "loopback".into(),
                "/tmp/s".into(),
                "b1".into(),
                0,
                STANDARD_WINDOW_TITLE.into(),
            )
            .await
            .unwrap_err();
        assert!(err.contains("ERR_E2E_LOCKED"));
    }

    #[tokio::test]
    async fn e2e_gate_verifies_blake3_constant_time_token_and_reports_live_title() {
        let gate = E2eProbeGate::with_token_for_test(Some("tok_secret_123"));
        assert!(gate.is_active());
        assert_eq!(gate.enforced_window_title(), E2E_TITLE_BANNER);
        assert!(
            gate.inspect(
                "short",
                "loopback".into(),
                "/tmp/s".into(),
                "b1".into(),
                5,
                E2E_TITLE_BANNER.into(),
            )
            .await
            .is_err()
        );

        let ok = gate
            .inspect(
                "tok_secret_123",
                "loopback".into(),
                "/tmp/s".into(),
                "boot_ok".into(),
                42,
                E2E_TITLE_BANNER.into(),
            )
            .await
            .unwrap();
        assert!(ok.e2e_mode_active);
        assert_eq!(ok.window_title, E2E_TITLE_BANNER);
        assert_eq!(ok.daemon_stream_seq, 42);
    }
}
