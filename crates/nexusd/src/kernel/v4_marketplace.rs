//! Queryable public MCP/skill catalog and recursive local-package supply-chain audit.
use crate::ecosystem::NexusEcosystemHub;
use nexus_protocol::{ClientRequest, MarketplaceSearchItem, ServerResponse};
use nexus_types::{CallerOrigin, SupplyChainAuditReport};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{Mutex as StdMutex, OnceLock},
};

#[derive(Default, Serialize, Deserialize)]
struct Installed {
    #[serde(default)]
    packages: Vec<String>,
    #[serde(default)]
    sources: std::collections::BTreeMap<String, InstalledSource>,
}
#[derive(Default, Serialize, Deserialize)]
struct InstalledSource {
    source_url: String,
    version: Option<String>,
    sha256: String,
}
static LOCK: OnceLock<StdMutex<()>> = OnceLock::new();
fn path(h: &NexusEcosystemHub) -> PathBuf {
    h.vault
        .vault_path()
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("v4-marketplace.json")
}
fn cache_path(h: &NexusEcosystemHub) -> PathBuf {
    h.vault
        .vault_path()
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("marketplace-cache.json")
}
#[derive(Default, Serialize, Deserialize)]
struct MarketplaceCache {
    #[serde(default)]
    queries: std::collections::BTreeMap<String, Vec<MarketplaceSearchItem>>,
}
async fn search_online(
    h: &NexusEcosystemHub,
    query: &str,
    limit: usize,
) -> (Vec<MarketplaceSearchItem>, String) {
    if std::env::var("NEXUS_MARKETPLACE_OFFLINE").as_deref() == Ok("1") {
        return cached_or_seed(h, query, limit);
    }
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
    {
        Ok(c) => c,
        Err(_) => return cached_or_seed(h, query, limit),
    };
    #[derive(Deserialize)]
    struct RegistryRoot {
        #[serde(default)]
        servers: Vec<RegistryEntry>,
    }
    #[derive(Deserialize)]
    struct RegistryEntry {
        server: RegistryServer,
    }
    #[derive(Deserialize)]
    struct RegistryServer {
        name: String,
        #[serde(default)]
        description: String,
        #[serde(default)]
        version: String,
        #[serde(default)]
        repository: Option<serde_json::Value>,
        #[serde(default)]
        packages: Vec<serde_json::Value>,
        #[serde(default)]
        remotes: Vec<serde_json::Value>,
    }
    #[derive(Deserialize)]
    struct GitHubRoot {
        #[serde(default)]
        items: Vec<GitHubRepo>,
    }
    #[derive(Deserialize)]
    struct GitHubRepo {
        full_name: String,
        #[serde(default)]
        description: Option<String>,
    }
    let registry = async {
        client
            .get("https://registry.modelcontextprotocol.io/v0.1/servers")
            .query(&[("search", query), ("limit", "20")])
            .send()
            .await?
            .error_for_status()?
            .json::<RegistryRoot>()
            .await
    };
    let github = async {
        client
            .get("https://api.github.com/search/repositories")
            .query(&[
                (
                    "q",
                    format!("{query} topic:mcp-server OR topic:agent-skill"),
                ),
                ("per_page", "10".into()),
            ])
            .header(reqwest::header::USER_AGENT, "Nexus-Harness/0.4")
            .send()
            .await?
            .error_for_status()?
            .json::<GitHubRoot>()
            .await
    };
    let (registry, github) = tokio::join!(registry, github);
    let mut items = Vec::new();
    let mut registry_ok = false;
    if let Ok(root) = registry {
        registry_ok = true;
        for e in root.servers {
            let s = e.server;
            let source_url = s
                .repository
                .as_ref()
                .and_then(|v| v.get("url"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned);
            let _distribution_metadata = (s.packages, s.remotes);
            items.push(MarketplaceSearchItem {
                package_id: s.name.clone(),
                name: s.name,
                source: "registry.modelcontextprotocol.io".into(),
                source_url,
                version: (!s.version.is_empty()).then_some(s.version),
                description: s.description,
            });
        }
    }
    if let Ok(root) = github {
        for r in root.items {
            items.push(MarketplaceSearchItem {
                package_id: r.full_name.clone(),
                name: r.full_name.clone(),
                source: "github.com".into(),
                source_url: Some(format!("https://github.com/{}", r.full_name)),
                version: None,
                description: r.description.unwrap_or_default(),
            });
        }
    }
    items.sort_by(|a, b| a.package_id.cmp(&b.package_id));
    items.dedup_by(|a, b| a.package_id == b.package_id);
    items.truncate(limit);
    if registry_ok || !items.is_empty() {
        let cp = cache_path(h);
        let mut c: MarketplaceCache = std::fs::read(&cp)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        c.queries.insert(query.to_lowercase(), items.clone());
        if let Ok(b) = serde_json::to_vec(&c) {
            let _ = super::v4_control_plane::durable_write(&cp, &b);
        }
        let has_registry_items = items
            .iter()
            .any(|item| item.source == "registry.modelcontextprotocol.io");
        (
            items,
            if has_registry_items {
                "live_registry"
            } else {
                "live_github"
            }
            .into(),
        )
    } else {
        cached_or_seed(h, query, limit)
    }
}
fn cached_or_seed(
    h: &NexusEcosystemHub,
    query: &str,
    limit: usize,
) -> (Vec<MarketplaceSearchItem>, String) {
    let cp = cache_path(h);
    let c: MarketplaceCache = std::fs::read(cp)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    if let Some(v) = c.queries.get(&query.to_lowercase()) {
        return (
            v.iter().take(limit).cloned().collect(),
            "cached_registry".into(),
        );
    }
    (seed_items(query, limit), "offline_fallback".into())
}
fn seed_items(query: &str, limit: usize) -> Vec<MarketplaceSearchItem> {
    let q = query.to_lowercase();
    CATALOG
        .iter()
        .filter(|(n, d, t)| {
            let hay = format!("{n} {d} {t}").to_lowercase();
            q.is_empty() || q.split_whitespace().any(|word| hay.contains(word))
        })
        .map(|(n, d, _)| MarketplaceSearchItem {
            package_id: (*n).into(),
            name: (*n).into(),
            source: "offline_fallback".into(),
            source_url: None,
            version: None,
            description: (*d).into(),
        })
        .take(limit)
        .collect()
}
fn read(p: &Path) -> Installed {
    std::fs::read(p)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
fn write(p: &Path, s: &Installed) -> Result<(), String> {
    let b = serde_json::to_vec(s).map_err(|e| e.to_string())?;
    super::v4_control_plane::durable_write(p, &b)
}
fn scan(root: &Path, path: &Path, bytes: &mut Vec<u8>, tag: &mut bool) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    match (meta.file_type().is_symlink(), meta.is_dir(), meta.is_file()) {
        (true, _, _) => Ok(()),
        (_, true, _) => {
            let mut entries = std::fs::read_dir(path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .map(|e| e.map_err(|e| e.to_string()))
                .collect::<Result<Vec<_>, _>>()?;
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                scan(root, &e.path(), bytes, tag)?
            }
            Ok(())
        }
        (_, _, true) => {
            let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            bytes.extend_from_slice(
                path.strip_prefix(root)
                    .unwrap_or(path)
                    .to_string_lossy()
                    .as_bytes(),
            );
            bytes.push(0);
            match std::str::from_utf8(&data) {
                Ok(text) => {
                    if text
                        .chars()
                        .any(|c| ('\u{e0000}'..='\u{e007f}').contains(&c))
                    {
                        *tag = true
                    }
                    let cleaned: String = text
                        .chars()
                        .filter(|c| !('\u{e0000}'..='\u{e007f}').contains(c))
                        .collect();
                    bytes.extend_from_slice(cleaned.as_bytes())
                }
                Err(_) => bytes.extend_from_slice(&data),
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
fn digest(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}
const CATALOG: &[(&str, &str, &str)] = &[
    (
        "modelcontextprotocol/servers",
        "reference MCP server implementations",
        "mcp tools official",
    ),
    (
        "modelcontextprotocol/filesystem",
        "filesystem MCP server",
        "files storage mcp",
    ),
    (
        "modelcontextprotocol/fetch",
        "fetch MCP server",
        "web fetch mcp",
    ),
    (
        "safe-calculator-mcp",
        "safe calculator MCP server",
        "safe calculator math mcp",
    ),
    (
        "skills.sh/code-review",
        "code review skill",
        "skills code review",
    ),
];
pub(crate) async fn handle(
    h: &NexusEcosystemHub,
    origin: CallerOrigin,
    req: &ClientRequest,
) -> Option<ServerResponse> {
    let p = path(h);
    match req {
        ClientRequest::SearchPublicMarketplace { query }
        | ClientRequest::SearchMarketplaceDetailed { query } => {
            let limit = query.limit.unwrap_or(20).clamp(1, 100) as usize;
            let detailed = matches!(req, ClientRequest::SearchMarketplaceDetailed { .. });
            let (items, source) = search_online(h, &query.query, limit).await;
            // Preserve the legacy id-only response contract for frozen clients. The detailed V4.1
            // endpoint above reports empty live results honestly and never disguises seeds as live.
            let items = if !detailed && items.is_empty() {
                seed_items(&query.query, limit)
            } else {
                items
            };
            let ids = items.iter().map(|i| i.package_id.clone()).collect();
            if detailed {
                Some(ServerResponse::MarketplaceSearchDetailedResults {
                    package_ids: ids,
                    source,
                    items,
                })
            } else {
                Some(ServerResponse::MarketplaceSearchResults { package_ids: ids })
            }
        }
        ClientRequest::InstallMarketplacePackage {
            package_id,
            local_source_path,
        } => {
            if !matches!(
                origin,
                CallerOrigin::VerifiedHumanSurface | CallerOrigin::VerifiedE2eHarness
            ) {
                return Some(ServerResponse::Error {
                    code: "ERR_ORIGIN_FORBIDDEN".into(),
                    message: "verified human required".into(),
                });
            }
            let mut content = Vec::new();
            let mut injected = false;
            if let Some(source) = local_source_path {
                if let Err(e) = scan(source, source, &mut content, &mut injected) {
                    return Some(ServerResponse::Error {
                        code: "ERR_MARKETPLACE_SOURCE".into(),
                        message: e,
                    });
                }
            } else {
                return Some(ServerResponse::Error {
                    code: "ERR_MARKETPLACE_SOURCE".into(),
                    message: "an explicit local path or HTTPS source URL is required".into(),
                });
            }
            let sha = digest(&content);
            let passed = !injected;
            if passed {
                let _g = LOCK
                    .get_or_init(|| StdMutex::new(()))
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let mut state = read(&p);
                if !state.packages.contains(package_id) {
                    state.packages.push(package_id.clone())
                }
                if let Err(e) = write(&p, &state) {
                    return Some(ServerResponse::Error {
                        code: "ERR_MARKETPLACE_STORAGE".into(),
                        message: e,
                    });
                }
            }
            Some(ServerResponse::MarketplacePackageInstalled {
                package_id: package_id.clone(),
                installed: passed,
                audit: SupplyChainAuditReport {
                    passed,
                    risk_score: if injected { 1.0 } else { 0.0 },
                    findings: if injected {
                        vec!["Unicode Tag characters stripped; installation rejected".into()]
                    } else {
                        vec![]
                    },
                    unicode_tag_injection_stripped: injected,
                    sha256: sha,
                },
            })
        }
        ClientRequest::InstallMarketplacePackageFromUrl {
            package_id,
            source_url,
            version,
        } => {
            if !matches!(
                origin,
                CallerOrigin::VerifiedHumanSurface | CallerOrigin::VerifiedE2eHarness
            ) {
                return Some(ServerResponse::Error {
                    code: "ERR_ORIGIN_FORBIDDEN".into(),
                    message: "verified human required".into(),
                });
            }
            let Ok(url) = reqwest::Url::parse(source_url) else {
                return Some(ServerResponse::Error {
                    code: "ERR_MARKETPLACE_SOURCE".into(),
                    message: "invalid source URL".into(),
                });
            };
            if url.scheme() != "https"
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return Some(ServerResponse::Error {
                    code: "ERR_MARKETPLACE_SOURCE".into(),
                    message: "only credential-free HTTPS source URLs are allowed".into(),
                });
            }
            let client = match reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::none())
                .build()
            {
                Ok(c) => c,
                Err(e) => {
                    return Some(ServerResponse::Error {
                        code: "ERR_MARKETPLACE_SOURCE".into(),
                        message: e.to_string(),
                    });
                }
            };
            let mut response = match client.get(url.clone()).send().await {
                Ok(r) if r.status().is_success() => r,
                Ok(r) => {
                    return Some(ServerResponse::Error {
                        code: "ERR_MARKETPLACE_SOURCE".into(),
                        message: format!("source returned HTTP {}", r.status()),
                    });
                }
                Err(e) => {
                    return Some(ServerResponse::Error {
                        code: "ERR_MARKETPLACE_SOURCE".into(),
                        message: e.to_string(),
                    });
                }
            };
            if response
                .content_length()
                .is_some_and(|n| n > 20 * 1024 * 1024)
            {
                return Some(ServerResponse::Error {
                    code: "ERR_MARKETPLACE_SOURCE".into(),
                    message: "package exceeds 20 MiB limit".into(),
                });
            }
            let mut body = Vec::new();
            loop {
                match response.chunk().await {
                    Ok(Some(chunk)) if body.len() + chunk.len() <= 20 * 1024 * 1024 => {
                        body.extend_from_slice(&chunk)
                    }
                    Ok(Some(_)) => {
                        return Some(ServerResponse::Error {
                            code: "ERR_MARKETPLACE_SOURCE".into(),
                            message: "package exceeds 20 MiB limit".into(),
                        });
                    }
                    Ok(None) => break,
                    Err(e) => {
                        return Some(ServerResponse::Error {
                            code: "ERR_MARKETPLACE_SOURCE".into(),
                            message: e.to_string(),
                        });
                    }
                }
            }
            let sha = digest(&body);
            let text = String::from_utf8_lossy(&body);
            let has_tags = text
                .chars()
                .any(|c| ('\u{e0000}'..='\u{e007f}').contains(&c));
            let static_audit = nexus_mcp::builtin::marketplace::audit_supply_chain_package(
                &nexus_mcp::builtin::marketplace::PackageAuditInput {
                    package_id: package_id.clone(),
                    skill_bodies: vec![text.to_string()],
                    ..Default::default()
                },
            );
            let blocked = has_tags
                || static_audit.verdict
                    == nexus_mcp::builtin::marketplace::SupplyChainVerdict::BlockedCritical;
            let audit = SupplyChainAuditReport {
                passed: !blocked,
                risk_score: if blocked {
                    1.0
                } else if static_audit.verdict
                    == nexus_mcp::builtin::marketplace::SupplyChainVerdict::RequiresL1Approval
                {
                    0.5
                } else {
                    0.0
                },
                findings: static_audit
                    .findings
                    .into_iter()
                    .map(|f| format!("{}: {}", f.rule_id, f.detail))
                    .collect(),
                unicode_tag_injection_stripped: has_tags,
                sha256: sha,
            };
            let dangerous = blocked;
            if !dangerous {
                let _g = LOCK
                    .get_or_init(|| StdMutex::new(()))
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let mut state = read(&p);
                if !state.packages.contains(package_id) {
                    state.packages.push(package_id.clone());
                }
                state.sources.insert(
                    package_id.clone(),
                    InstalledSource {
                        source_url: source_url.clone(),
                        version: version.clone(),
                        sha256: audit.sha256.clone(),
                    },
                );
                let package_dir = cache_path(h)
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join("marketplace-packages");
                if let Err(e) = std::fs::create_dir_all(&package_dir).and_then(|_| {
                    std::fs::write(
                        package_dir.join(format!("{}.pkg", digest(package_id.as_bytes()))),
                        &body,
                    )
                }) {
                    return Some(ServerResponse::Error {
                        code: "ERR_MARKETPLACE_STORAGE".into(),
                        message: e.to_string(),
                    });
                }
                if let Err(e) = write(&p, &state) {
                    return Some(ServerResponse::Error {
                        code: "ERR_MARKETPLACE_STORAGE".into(),
                        message: e,
                    });
                }
            }
            Some(ServerResponse::MarketplacePackageInstalledDetailed {
                package_id: package_id.clone(),
                installed: !dangerous,
                audit,
                source_url: Some(source_url.clone()),
                version: version.clone(),
            })
        }
        ClientRequest::UninstallMarketplacePackage { package_id } => {
            if !matches!(
                origin,
                CallerOrigin::VerifiedHumanSurface | CallerOrigin::VerifiedE2eHarness
            ) {
                return Some(ServerResponse::Error {
                    code: "ERR_ORIGIN_FORBIDDEN".into(),
                    message: "verified human required".into(),
                });
            }
            let _g = LOCK
                .get_or_init(|| StdMutex::new(()))
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut state = read(&p);
            state.packages.retain(|x| x != package_id);
            if let Err(e) = write(&p, &state) {
                return Some(ServerResponse::Error {
                    code: "ERR_MARKETPLACE_STORAGE".into(),
                    message: e,
                });
            }
            Some(ServerResponse::MarketplacePackageUninstalled {
                package_id: package_id.clone(),
            })
        }
        _ => None,
    }
}
