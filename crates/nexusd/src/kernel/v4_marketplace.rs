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
            let q = query.query.to_lowercase();
            let limit = query.limit.unwrap_or(20).clamp(1, 100) as usize;
            let mut ids: Vec<String> = CATALOG
                .iter()
                .filter(|(name, desc, tags)| {
                    q.is_empty()
                        || format!("{name} {desc} {tags}")
                            .to_lowercase()
                            .contains(&q.split_whitespace().collect::<Vec<_>>().join(" "))
                        || q.split_whitespace()
                            .any(|w| format!("{name} {desc} {tags}").to_lowercase().contains(w))
                })
                .map(|(n, _, _)| (*n).into())
                .collect();
            ids.truncate(limit);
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
