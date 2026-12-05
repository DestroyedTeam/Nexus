//! Queryable public MCP/skill catalog and recursive local-package supply-chain audit.
use crate::ecosystem::NexusEcosystemHub;
use nexus_protocol::{ClientRequest, ServerResponse};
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
    h.vault.vault_path().parent().unwrap_or_else(|| Path::new(".")).join("marketplace-cache.json")
}
#[derive(Default, Serialize, Deserialize)]
struct MarketplaceCache { #[serde(default)] queries: std::collections::BTreeMap<String, Vec<String>> }
async fn search_online(h: &NexusEcosystemHub, query: &str, limit: usize) -> (Vec<String>, &'static str) {
    if std::env::var("NEXUS_MARKETPLACE_OFFLINE").as_deref() == Ok("1") {
        return (cached_or_seed(h, query, limit), "offline_fallback");
    }
    let client = match reqwest::Client::builder().timeout(std::time::Duration::from_secs(5)).build() {
        Ok(c) => c, Err(_) => return (cached_or_seed(h, query, limit), "offline_fallback")
    };
    #[derive(Deserialize)] struct RegistryRoot { #[serde(default)] servers: Vec<RegistryEntry> }
    #[derive(Deserialize)] struct RegistryEntry { server: RegistryServer }
    #[derive(Deserialize)] struct RegistryServer { name: String, #[serde(default)] description: String, #[serde(default)] version: String, #[serde(default)] repository: Option<serde_json::Value>, #[serde(default)] packages: Vec<serde_json::Value>, #[serde(default)] remotes: Vec<serde_json::Value> }
    #[derive(Deserialize)] struct GitHubRoot { #[serde(default)] items: Vec<GitHubRepo> }
    #[derive(Deserialize)] struct GitHubRepo { full_name: String }
    let registry = async { client.get("https://registry.modelcontextprotocol.io/v0.1/servers").query(&[("search", query), ("limit", "20")]).send().await?.error_for_status()?.json::<RegistryRoot>().await }.await;
    let github = async { client.get("https://api.github.com/search/repositories").query(&[("q", format!("{query} topic:mcp-server OR topic:agent-skill")), ("per_page", "10".into())]).header(reqwest::header::USER_AGENT, "Nexus-Harness/0.4").send().await?.error_for_status()?.json::<GitHubRoot>().await }.await;
    let mut ids = Vec::new();
    if let Ok(root) = registry { for e in root.servers { let s=e.server; let _metadata=(s.description,s.version,s.repository,s.packages,s.remotes); ids.push(s.name); } }
    if let Ok(root) = github { ids.extend(root.items.into_iter().map(|r|r.full_name)); }
    ids.sort(); ids.dedup(); ids.truncate(limit);
    if !ids.is_empty() {
        let cp=cache_path(h); let mut c: MarketplaceCache=std::fs::read(&cp).ok().and_then(|b|serde_json::from_slice(&b).ok()).unwrap_or_default(); c.queries.insert(query.to_lowercase(),ids.clone());
        if let Ok(b)=serde_json::to_vec(&c) { let _=super::v4_control_plane::durable_write(&cp,&b); }
        (ids,"registry.modelcontextprotocol.io+github.com")
    } else { (cached_or_seed(h,query,limit),"offline_fallback") }
}
fn cached_or_seed(h: &NexusEcosystemHub, query: &str, limit: usize) -> Vec<String> {
    let cp=cache_path(h); let c:MarketplaceCache=std::fs::read(cp).ok().and_then(|b|serde_json::from_slice(&b).ok()).unwrap_or_default();
    if let Some(v)=c.queries.get(&query.to_lowercase()) { return v.iter().take(limit).cloned().collect(); }
    let q=query.to_lowercase(); CATALOG.iter().filter(|(n,d,t)| q.is_empty() || format!("{n} {d} {t}").to_lowercase().contains(&q)).map(|(n,_,_)|n.to_string()).take(limit).collect()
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
        ClientRequest::SearchPublicMarketplace { query } => {
            let limit = query.limit.unwrap_or(20).clamp(1, 100) as usize;
            let (ids, _source) = search_online(h, &query.query, limit).await;
            Some(ServerResponse::MarketplaceSearchResults { package_ids: ids })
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
                content.extend_from_slice(package_id.as_bytes())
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
