//! T1 Backend: Unified `nexusd` daemon entrypoint (`dev.nexus.harness`).

use nexus_types::{APP_NAMESPACE, PROTOCOL_VERSION};
use nexus_vault::FileAnchorKeyProvider;
#[cfg(target_os = "macos")]
use nexus_vault::{KEYCHAIN_ACCOUNT_DEFAULT, MacOsDataProtectionKeychainProvider};
use nexusd::{DaemonConfig, NexusDaemon};
use std::path::PathBuf;
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut data_dir: Option<PathBuf> = std::env::var_os("NEXUS_APP_SUPPORT_DIR").map(PathBuf::from);
    let mut socket_dir: Option<PathBuf> = std::env::var_os("NEXUS_UI_SOCKET")
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(PathBuf::from));
    let mut pty_shim_socket: Option<PathBuf> = std::env::var_os("NEXUS_PTY_SHIM_SOCKET")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let mut enforce_apfs_override: Option<bool> = std::env::var("NEXUS_ENFORCE_APFS")
        .ok()
        .and_then(|v| match v.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" => Some(true),
            "0" | "false" | "no" => Some(false),
            _ => None,
        });
    let mut use_file_key_anchor =
        std::env::var("NEXUS_FILE_KEY_ANCHOR").as_deref() == Ok("1");
    let mut serve_mode = std::env::var("NEXUS_AUTO_SERVE").as_deref() == Ok("1")
        || std::env::var_os("NEXUS_UI_SOCKET").is_some();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--serve" => serve_mode = true,
            "--data-dir" => {
                data_dir = args.next().map(PathBuf::from);
                serve_mode = true;
            }
            "--socket-dir" => {
                socket_dir = args.next().map(PathBuf::from);
                serve_mode = true;
            }
            "--pty-shim-socket" => pty_shim_socket = args.next().map(PathBuf::from),
            "--enforce-apfs" => enforce_apfs_override = Some(true),
            "--no-enforce-apfs" => enforce_apfs_override = Some(false),
            "--file-key-anchor" => use_file_key_anchor = true,
            "--version" | "-V" | "--help" | "-h" => {
                println!(
                    "nexusd {} (namespace: {}, protocol v{})",
                    env!("CARGO_PKG_VERSION"),
                    APP_NAMESPACE,
                    PROTOCOL_VERSION
                );
                return Ok(());
            }
            _ => {}
        }
    }

    if !serve_mode {
        println!(
            "nexusd {} (namespace: {}, protocol v{})",
            env!("CARGO_PKG_VERSION"),
            APP_NAMESPACE,
            PROTOCOL_VERSION
        );
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    if std::env::var("NEXUSD_HARDENED_RUNTIME").as_deref() == Ok("1") {
        let _ = nexusd::enable_macos_pt_deny_attach();
    }

    let default_base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("Library/Application Support")
        .join(APP_NAMESPACE);

    let resolved_data = data_dir.unwrap_or_else(|| default_base.clone());
    let socket_dir_overridden = socket_dir.is_some();
    let resolved_sock = socket_dir.unwrap_or_else(|| resolved_data.join("run"));

    let mut cfg = DaemonConfig::new(&resolved_data, &resolved_sock);
    cfg.socket_dir_overridden = socket_dir_overridden;
    cfg.pty_shim_socket_overridden = pty_shim_socket.is_some();
    cfg.pty_shim_socket = pty_shim_socket;
    if let Some(enforce) = enforce_apfs_override {
        cfg.enforce_apfs = enforce;
        cfg.enforce_apfs_overridden = true;
    }
    cfg.otlp_endpoint = std::env::var("NEXUS_OTLP_ENDPOINT")
        .ok()
        .or_else(|| std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT").ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    cfg.proxy_url = std::env::var("HTTPS_PROXY")
        .ok()
        .or_else(|| std::env::var("https_proxy").ok())
        .or_else(|| std::env::var("HTTP_PROXY").ok())
        .or_else(|| std::env::var("http_proxy").ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    cfg.e2e_session_token = std::env::var("NEXUS_E2E_SESSION_TOKEN").ok();

    let provider: Arc<dyn nexus_vault::VaultKeyProvider> = if use_file_key_anchor {
        Arc::new(FileAnchorKeyProvider::new(resolved_data.join("key_anchor"))?)
    } else {
        #[cfg(target_os = "macos")]
        {
            let force_keychain = std::env::var("NEXUS_USE_KEYCHAIN").as_deref() == Ok("1");
            let has_entitlement = macos_entitlements::has_keychain_entitlement();
            if should_attempt_macos_keychain(use_file_key_anchor, force_keychain, has_entitlement) {
                let keychain = MacOsDataProtectionKeychainProvider::new(
                    KEYCHAIN_ACCOUNT_DEFAULT,
                    None,
                );
                match keychain.probe_access() {
                    Ok(()) => Arc::new(keychain),
                    Err(err) if nexus_vault::is_missing_entitlement_error(&err) => {
                        let anchor_dir = resolved_data.join("key_anchor");
                        tracing::debug!(
                            error = %err,
                            anchor_dir = %anchor_dir.display(),
                            "macOS Data Protection Keychain probe returned missing entitlement; falling back to FileAnchorKeyProvider"
                        );
                        Arc::new(FileAnchorKeyProvider::new(anchor_dir)?)
                    }
                    Err(err) => return Err(err.into()),
                }
            } else {
                let anchor_dir = resolved_data.join("key_anchor");
                tracing::debug!(
                    anchor_dir = %anchor_dir.display(),
                    "macOS binary lacks keychain-access-groups/application-identifier entitlement; skipping Data Protection Keychain probe (zero secd -34018) and using FileAnchorKeyProvider"
                );
                Arc::new(FileAnchorKeyProvider::new(anchor_dir)?)
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Arc::new(FileAnchorKeyProvider::new(resolved_data.join("key_anchor"))?)
        }
    };

    let daemon = NexusDaemon::boot(cfg, provider, None).await?;
    let shutdown_tx = daemon.shutdown_handle();
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            match signal(SignalKind::terminate()) {
                Ok(mut sigterm) => {
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => {
                            tracing::info!("received SIGINT; initiating graceful nexusd shutdown");
                        }
                        _ = sigterm.recv() => {
                            tracing::info!("received SIGTERM; initiating graceful nexusd shutdown");
                        }
                    }
                }
                Err(_) => {
                    let _ = tokio::signal::ctrl_c().await;
                    tracing::info!("received SIGINT; initiating graceful nexusd shutdown");
                }
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
            tracing::info!("received Ctrl-C; initiating graceful nexusd shutdown");
        }
        let _ = shutdown_tx.send(true);
    });
    daemon.run().await?;
    Ok(())
}

/// Pure decision helper determining whether `nexusd` should probe macOS Data Protection
/// Keychain (`SecItemAdd`) on startup. Skipping the probe when the binary lacks a
/// `keychain-access-groups` / `application-identifier` entitlement eliminates spurious
/// `secd -34018` (`errSecMissingEntitlement`) log entries on every cold boot while
/// keeping full Keychain support on properly entitled Apple-signed builds.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn should_attempt_macos_keychain(
    use_file_key_anchor: bool,
    force_keychain_env: bool,
    has_entitlement: bool,
) -> bool {
    if use_file_key_anchor {
        return false;
    }
    force_keychain_env || has_entitlement
}

#[cfg(target_os = "macos")]
mod macos_entitlements {
    use std::ffi::{CString, c_char, c_void};

    type CFAllocatorRef = *const c_void;
    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFArrayRef = *const c_void;
    type CFErrorRef = *const c_void;
    type SecTaskRef = *const c_void;
    type CFTypeID = usize;
    type CFIndex = isize;
    type CFStringEncoding = u32;

    const K_CF_STRING_ENCODING_UTF8: CFStringEncoding = 0x0800_0100;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: CFTypeRef);
        fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
        fn CFArrayGetTypeID() -> CFTypeID;
        fn CFArrayGetCount(the_array: CFArrayRef) -> CFIndex;
        fn CFStringGetTypeID() -> CFTypeID;
        fn CFStringGetLength(the_string: CFStringRef) -> CFIndex;
        fn CFStringCreateWithCString(
            alloc: CFAllocatorRef,
            c_str: *const c_char,
            encoding: CFStringEncoding,
        ) -> CFStringRef;
    }

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecTaskCreateFromSelf(allocator: CFAllocatorRef) -> SecTaskRef;
        fn SecTaskCopyValueForEntitlement(
            task: SecTaskRef,
            entitlement: CFStringRef,
            error: *mut CFErrorRef,
        ) -> CFTypeRef;
    }

    struct CfGuard(CFTypeRef);

    impl Drop for CfGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn copy_entitlement(task: SecTaskRef, key: &str) -> Option<CfGuard> {
        let c_key = CString::new(key).ok()?;
        let cf_key = unsafe {
            CFStringCreateWithCString(
                std::ptr::null(),
                c_key.as_ptr(),
                K_CF_STRING_ENCODING_UTF8,
            )
        };
        if cf_key.is_null() {
            return None;
        }
        let _key_guard = CfGuard(cf_key);
        let mut cf_err: CFErrorRef = std::ptr::null();
        let val = unsafe { SecTaskCopyValueForEntitlement(task, cf_key, &mut cf_err) };
        let _err_guard = CfGuard(cf_err);
        if val.is_null() {
            None
        } else {
            Some(CfGuard(val))
        }
    }

    fn is_non_empty_array(val: &CfGuard) -> bool {
        unsafe {
            CFGetTypeID(val.0) == CFArrayGetTypeID() && CFArrayGetCount(val.0 as CFArrayRef) > 0
        }
    }

    fn is_non_empty_string(val: &CfGuard) -> bool {
        unsafe {
            CFGetTypeID(val.0) == CFStringGetTypeID()
                && CFStringGetLength(val.0 as CFStringRef) > 0
        }
    }

    /// Inspects the current macOS process code-signing entitlements in-process via
    /// `SecTaskCreateFromSelf` + `SecTaskCopyValueForEntitlement` (zero subprocesses,
    /// zero `SecItemAdd` calls). Returns `true` only when the binary carries a non-empty
    /// `keychain-access-groups` array or `(com.apple.)application-identifier` string.
    pub fn has_keychain_entitlement() -> bool {
        let task = unsafe { SecTaskCreateFromSelf(std::ptr::null()) };
        if task.is_null() {
            return false;
        }
        let _task_guard = CfGuard(task);

        if let Some(groups) = copy_entitlement(task, "keychain-access-groups")
            && is_non_empty_array(&groups)
        {
            return true;
        }
        for key in ["application-identifier", "com.apple.application-identifier"] {
            if let Some(app_id) = copy_entitlement(task, key)
                && is_non_empty_string(&app_id)
            {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::should_attempt_macos_keychain;

    #[test]
    fn keychain_selection_skips_probe_when_entitlement_missing() {
        assert!(!should_attempt_macos_keychain(false, false, false));
        assert!(should_attempt_macos_keychain(false, false, true));
        assert!(should_attempt_macos_keychain(false, true, false));
        assert!(!should_attempt_macos_keychain(true, true, true));
        assert!(!should_attempt_macos_keychain(true, false, true));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_test_binary_lacks_keychain_entitlement_without_secd_error() {
        // Test binaries are ad-hoc signed without provisioning-profile entitlements;
        // verifying this returns `false` confirms we avoid triggering `secd -34018`.
        assert!(!super::macos_entitlements::has_keychain_entitlement());
    }
}
