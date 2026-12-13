//! Persistent Magpie-first `RoleModelRouter` pool management.
//!
//! The `Arc<RoleModelRouter>` lives on `KernelRuntime` for the whole daemon lifetime; this module
//! only (re)populates its five `ModelRole` pools when the vault / credential / env inputs change,
//! so circuit-breaker cooldowns, health counters, sticky cache, and billing survive every turn.

use crate::ecosystem::NexusEcosystemHub;
use nexus_providers::{
    InMemorySecretResolver, LocalEngineKind, LocalInferenceProvider, MAGPIE_CRED_ID, MagpieGatewayConfig, ModelProvider,
    RoleModelRouter, RoutingPolicy, build_magpie_provider, discovered_magpie_models_snapshot,
    is_magpie_model_slot,
    magpie_provider_id, resolve_magpie_base_url,
};
use nexus_types::ModelRole;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

pub(crate) const ALL_ROLES: [ModelRole; 5] = [
    ModelRole::SessionPrimary,
    ModelRole::SubagentExplore,
    ModelRole::SubagentImplement,
    ModelRole::SubagentReview,
    ModelRole::BackgroundUtility,
];

/// Credential ids whose presence changes which providers can be routed.
const PROBED_CRED_IDS: [&str; 7] = [
    MAGPIE_CRED_ID,
    "openai.api_key",
    "anthropic.api_key",
    "gemini.api_key",
    "deepseek.api_key",
    "openrouter.api_key",
    "providers.openai.base_url",
];

impl NexusEcosystemHub {
    /// The persistent resilience router shared by every turn, SubAgent, and health RPC.
    pub fn router(&self) -> Arc<RoleModelRouter> {
        Arc::clone(&self.kernel.router)
    }

    /// Installs role pools programmatically (embedding hosts / tests) and disables vault-driven
    /// pool refresh. Router health, sinks and billing are preserved.
    pub fn install_manual_role_pools(&self, pools: Vec<(ModelRole, Vec<Arc<dyn ModelProvider>>)>) {
        self.kernel.manual_pools.store(true, Ordering::SeqCst);
        self.kernel.router.clear_role_pools();
        for (role, providers) in pools {
            self.kernel.router.set_role_pool(role, providers);
        }
    }

    /// Applies resilience knobs (`max_retries`, breaker threshold, backoff) to the persistent router.
    pub fn configure_router(
        &self,
        max_retries: u32,
        circuit_breaker_threshold: u32,
        retry_base_delay: Duration,
    ) {
        self.kernel.router.update_config(|c| {
            c.max_retries = max_retries;
            c.circuit_breaker_threshold = circuit_breaker_threshold.max(1);
            c.retry_base_delay = retry_base_delay;
        });
    }

    /// Ensures the persistent router's role pools reflect current vault/env inputs. Returns the
    /// number of `SessionPrimary` candidates (0 → offline fallback).
    pub(crate) fn refresh_router_pools(&self, cfg_view: &Value) -> usize {
        let router = &self.kernel.router;
        let policy = RoutingPolicy::from_config_view(cfg_view);
        let offline_local_only = cfg_view
            .pointer("/security/offline_local_only")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        if self.kernel.manual_pools.load(Ordering::SeqCst) {
            router.set_project_offline_local_only(offline_local_only);
            return router.role_pool_ids(ModelRole::SessionPrimary).len();
        }

        let resolver = self.build_secret_resolver(cfg_view);
        let probes: Vec<String> = PROBED_CRED_IDS
            .iter()
            .map(|id| match resolver.probe_secret(id) {
                Some(v) => format!("{id}={}", &crate::kernel::sha256_hex(v.as_bytes())[..12]),
                None => format!("{id}=-"),
            })
            .collect();
        let cfg_url = cfg_view
            .pointer("/providers/magpie/base_url")
            .and_then(Value::as_str);
        let has_explicit_gateway = cfg_url.is_some_and(|v| !v.trim().is_empty())
            || std::env::var(nexus_providers::MAGPIE_BASE_URL_ENV)
                .ok()
                .is_some_and(|v| !v.trim().is_empty());
        let implicit_gateway_allowed = self.allow_env_secrets.load(Ordering::SeqCst);
        let default_gateway_reachable = !offline_local_only
            && !has_explicit_gateway
            && resolver.probe_secret(MAGPIE_CRED_ID).is_none()
            && implicit_gateway_allowed
            && std::net::TcpStream::connect_timeout(
                &"127.0.0.1:3333".parse().expect("valid Magpie loopback address"),
                Duration::from_millis(25),
            )
            .is_ok();
        let env_flags = json!({
            "ollama": std::env::var("NEXUS_ENABLE_OLLAMA").ok(),
            "cli_sub": std::env::var("NEXUS_ENABLE_CLI_SUBSCRIPTION").ok(),
            "magpie_base_env": std::env::var(nexus_providers::MAGPIE_BASE_URL_ENV).ok(),
            "allow_env": implicit_gateway_allowed,
            "default_gateway_reachable": default_gateway_reachable,
        });
        let fingerprint_src = json!({
            "routing": cfg_view.pointer("/routing"),
            "providers": cfg_view.pointer("/providers"),
            "offline": offline_local_only,
            "probes": probes,
            "env": env_flags,
            "discovered_magpie_models": discovered_magpie_models_snapshot(),
        });
        let fingerprint = crate::kernel::sha256_hex(fingerprint_src.to_string().as_bytes());

        router.update_config(|c| {
            c.project_offline_local_only = offline_local_only;
            c.first_token_timeout = Duration::from_millis(u64::from(policy.first_token_timeout_ms));
            c.max_retries = policy.max_retries;
            c.circuit_breaker_threshold = policy.circuit_breaker_threshold.max(1);
        });

        {
            let guard = self.kernel.pool_fingerprint.lock();
            let cached_pool_len = router.role_pool_ids(ModelRole::SessionPrimary).len();
            if guard.as_deref() == Some(fingerprint.as_str())
                && (cached_pool_len > 0 || offline_local_only)
            {
                return cached_pool_len;
            }
        }

        // --- Rebuild pools (providers are cheap config handles; router state is untouched) ---
        let magpie_cfg = {
            // A cold daemon has no discovered catalog yet. Do not interpret that lack of
            // discovery as an explicit offline decision: the default Magpie slot must still be
            // represented in the pool so the first request either reaches the gateway or reports
            // its real transport/auth failure instead of silently taking the local preview path.
            if offline_local_only
                || (!has_explicit_gateway
                    && resolver.probe_secret(MAGPIE_CRED_ID).is_none()
                    && (!default_gateway_reachable || !implicit_gateway_allowed))
            {
                None
            } else {
            let base_url = resolve_magpie_base_url(cfg_url)
                .unwrap_or_else(|| nexus_providers::DEFAULT_MAGPIE_BASE_URL.to_string());
            let secret_resolver: Arc<dyn nexus_providers::SecretEnvelopeResolver> =
                if resolver.probe_secret(MAGPIE_CRED_ID).is_some() {
                    resolver.clone()
                } else if nexus_providers::validate_loopback_endpoint(&base_url).is_ok() {
                    let local = Arc::new(InMemorySecretResolver::new());
                    local.insert(MAGPIE_CRED_ID, "magpie");
                    local
                } else {
                    resolver.clone()
                };
            Some(MagpieGatewayConfig {
                base_url,
                cred_id: MAGPIE_CRED_ID.to_string(),
                secret_resolver: Some(secret_resolver),
            })
            }
        };
        let ollama_enabled = std::env::var("NEXUS_ENABLE_OLLAMA").as_deref() == Ok("1");

        let mut magpie_cache: BTreeMap<String, Arc<dyn ModelProvider>> = BTreeMap::new();
        let mut slot_provider = |slot: &str| -> Option<Arc<dyn ModelProvider>> {
            if is_magpie_model_slot(slot) {
                let cfg = magpie_cfg.as_ref()?;
                let id = magpie_provider_id(slot);
                if let Some(p) = magpie_cache.get(&id) {
                    return Some(Arc::clone(p));
                }
                let p: Arc<dyn ModelProvider> = Arc::new(build_magpie_provider(cfg, slot).ok()?);
                magpie_cache.insert(id, Arc::clone(&p));
                return Some(p);
            }
            if let Some(model) = slot.strip_prefix("ollama/")
                && ollama_enabled
            {
                let id = format!("ollama/{model}");
                if let Some(p) = magpie_cache.get(&id) {
                    return Some(Arc::clone(p));
                }
                let p: Arc<dyn ModelProvider> = Arc::new(
                    LocalInferenceProvider::new(
                        &id,
                        LocalEngineKind::Ollama,
                        model,
                        "http://127.0.0.1:11434",
                    )
                    .ok()?,
                );
                magpie_cache.insert(id, Arc::clone(&p));
                return Some(p);
            }
            None
        };

        let direct =
            self.build_direct_api_candidates(cfg_view, &policy.session_primary, resolver.clone());
        let primary_is_magpie = is_magpie_model_slot(&policy.session_primary);

        router.clear_role_pools();
        for role in ALL_ROLES {
            let mut pool: Vec<Arc<dyn ModelProvider>> = Vec::new();
            let chain: Vec<Arc<dyn ModelProvider>> = policy
                .chain_for(role)
                .iter()
                .filter_map(|slot| slot_provider(slot))
                .collect();
            let push_unique = |pool: &mut Vec<Arc<dyn ModelProvider>>,
                               p: Arc<dyn ModelProvider>| {
                if !pool.iter().any(|x| x.id() == p.id()) {
                    pool.push(p);
                }
            };
            // Magpie-first when the primary slot is a Magpie gateway model; otherwise the user's
            // explicitly selected direct API / CLI provider leads and Magpie becomes failover.
            if primary_is_magpie || role != ModelRole::SessionPrimary {
                for p in chain {
                    push_unique(&mut pool, p);
                }
                for p in direct.iter().cloned() {
                    push_unique(&mut pool, p);
                }
            } else {
                for p in direct.iter().cloned() {
                    push_unique(&mut pool, p);
                }
                for p in chain {
                    push_unique(&mut pool, p);
                }
            }
            if !pool.is_empty() {
                router.set_role_pool(role, pool);
            }
        }

        *self.kernel.pool_fingerprint.lock() = Some(fingerprint);
        router.role_pool_ids(ModelRole::SessionPrimary).len()
    }

    /// Registers a session-only Magpie provider without changing the shared role-pool ordering.
    pub(crate) fn register_session_magpie_provider(
        &self,
        cfg_view: &Value,
        model_id: &str,
    ) -> Option<String> {
        if self.kernel.manual_pools.load(Ordering::SeqCst) {
            return None;
        }
        let offline_local_only = cfg_view
            .pointer("/security/offline_local_only")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if offline_local_only || !is_magpie_model_slot(model_id) {
            return None;
        }
        let resolver = self.build_secret_resolver(cfg_view);
        let cfg_url = cfg_view.pointer("/providers/magpie/base_url").and_then(Value::as_str);
        let base_url = resolve_magpie_base_url(cfg_url)
            .unwrap_or_else(|| nexus_providers::DEFAULT_MAGPIE_BASE_URL.to_string());
        if nexus_providers::validate_loopback_endpoint(&base_url).is_err()
            && resolver.probe_secret(MAGPIE_CRED_ID).is_none()
        {
            return None;
        }
        let secret_resolver: Arc<dyn nexus_providers::SecretEnvelopeResolver> =
            if resolver.probe_secret(MAGPIE_CRED_ID).is_some() {
                resolver
            } else {
                let local = Arc::new(InMemorySecretResolver::new());
                local.insert(MAGPIE_CRED_ID, "magpie");
                local
            };
        let cfg = MagpieGatewayConfig {
            base_url,
            cred_id: MAGPIE_CRED_ID.to_string(),
            secret_resolver: Some(secret_resolver),
        };
        let provider = Arc::new(build_magpie_provider(&cfg, model_id).ok()?);
        let id = provider.id().to_string();
        self.kernel.router.register_provider(provider);
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_vault::{InMemoryKeyProvider, NexusVault};
    use tempfile::TempDir;

    #[test]
    fn refresh_router_pools_wires_first_token_timeout_ms() {
        let dir = TempDir::new().unwrap();
        let vault = Arc::new(
            NexusVault::open(
                dir.path().join("vault.nxcfg"),
                Arc::new(InMemoryKeyProvider::new()),
            )
            .unwrap(),
        );
        let hub = NexusEcosystemHub::new(vault);
        hub.set_env_secret_fallback(false);
        let cfg = json!({
            "routing": {
                "first_token_timeout_ms": 12345,
                "max_retries": 2,
                "circuit_breaker_threshold": 4
            },
            "security": {
                "offline_local_only": true
            }
        });
        hub.refresh_router_pools(&cfg);
        let rc = hub.router().config();
        assert_eq!(rc.first_token_timeout, Duration::from_millis(12_345));
        assert_eq!(rc.max_retries, 2);
        assert_eq!(rc.circuit_breaker_threshold, 4);
    }
}
