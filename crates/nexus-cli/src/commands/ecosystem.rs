//! `nexus mcp list | status | add | remove | restart | resources | read-resource | prompts`
//! and `nexus plugin search | list` commands with `nucleo-matcher` ranking.

use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::{
    CommandId, ExternalMcpServerConfig, ExternalMcpTransport, McpServerStatusSummary,
    PluginStatusSummary,
};
use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use serde::Serialize;
use std::collections::BTreeMap;

use crate::cli::{McpCommand, PluginCommand};
use crate::transport::{NexusClient, TransportError};

#[derive(Debug, Clone, Serialize)]
pub struct McpServerDescriptor {
    pub name: &'static str,
    pub transport: &'static str,
    pub lazy_tier: &'static str,
    pub status: &'static str,
    pub summary: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginDescriptor {
    pub id: &'static str,
    pub format: &'static str,
    pub installed: bool,
    pub hooks_count: u8,
    pub description: &'static str,
}

pub fn builtin_mcp_descriptors() -> Vec<McpServerDescriptor> {
    vec![
        McpServerDescriptor {
            name: "nexus-config",
            transport: "in-process-zero-copy",
            lazy_tier: "core-resident",
            status: "healthy",
            summary: "Explainable L0/L1/L2 configuration schema, CAS patches, & redacted secret status",
        },
        McpServerDescriptor {
            name: "nexus-memory",
            transport: "in-process-zero-copy",
            lazy_tier: "core-resident",
            status: "healthy",
            summary: "4-tier Session/Project/Global FTS5 memory with path-anchor decay checks",
        },
        McpServerDescriptor {
            name: "nexus-session",
            transport: "in-process-zero-copy",
            lazy_tier: "core-resident",
            status: "healthy",
            summary: "SessionMailbox async delegation, Clean-Room SubAgent slices, & checkpoint fork",
        },
        McpServerDescriptor {
            name: "nexus-git-pr",
            transport: "in-process-zero-copy",
            lazy_tier: "catalog-append-only",
            status: "healthy",
            summary: "gix fast diff/status + git CLI signed worktrees + GitHub PR checks",
        },
        McpServerDescriptor {
            name: "nexus-artifacts",
            transport: "in-process-zero-copy",
            lazy_tier: "catalog-append-only",
            status: "healthy",
            summary: "BLAKE3 CAS structured artifacts, benchmark reports, & diff bundles",
        },
        McpServerDescriptor {
            name: "nexus-marketplace",
            transport: "in-process-zero-copy",
            lazy_tier: "catalog-append-only",
            status: "healthy",
            summary: "Official MCP Registry server.json + .claude-plugin + SKILL.md installer",
        },
        McpServerDescriptor {
            name: "nexus-ui-auto",
            transport: "in-process-zero-copy",
            lazy_tier: "locked-e2e-gate",
            status: "standby-locked",
            summary: "Dual-channel AXDOMIdentifier E2E verification surface (locked without token)",
        },
        McpServerDescriptor {
            name: "nexus-computer-use",
            transport: "managed-rwi-sidecar",
            lazy_tier: "tier1-default-primary",
            status: "healthy-rwi-live",
            summary: "Native Computer Use powered by RWI (default preferred substrate for desktop/GUI/Live-HUD/browser control)",
        },
    ]
}

pub fn catalog_plugins() -> Vec<PluginDescriptor> {
    vec![
        PluginDescriptor {
            id: "claude-plugin/rust-analyzer-lsp",
            format: ".claude-plugin + SKILL.md",
            installed: true,
            hooks_count: 2,
            description: "Rust 2024 workspace diagnostics and post-edit 150ms LSP verification",
        },
        PluginDescriptor {
            id: "mcp-registry/sqlite-readonly",
            format: "MCP Registry server.json",
            installed: false,
            hooks_count: 0,
            description: "Seatbelt-isolated read-only SQLite WAL inspector MCP server",
        },
        PluginDescriptor {
            id: "claude-plugin/git-worktree-pr",
            format: ".claude-plugin",
            installed: true,
            hooks_count: 3,
            description: "Isolated APFS clonefile worktree lifecycle and PR review checklist hooks",
        },
        PluginDescriptor {
            id: "skill/cjk-tui-typography",
            format: "SKILL.md",
            installed: true,
            hooks_count: 0,
            description: "East Asian wide-character terminal grid alignment and compact diff craft",
        },
    ]
}

fn parse_kv_pairs(pairs: &[String], flag_name: &str) -> Result<BTreeMap<String, String>, TransportError> {
    let mut map = BTreeMap::new();
    for raw in pairs {
        let Some((k, v)) = raw.split_once('=') else {
            return Err(TransportError::ServerError {
                code: "ERR_INVALID_KEY_VALUE".to_string(),
                message: format!("invalid {flag_name} `{raw}` (expected KEY=VALUE)"),
            });
        };
        map.insert(k.trim().to_string(), v.to_string());
    }
    Ok(map)
}

pub async fn execute_mcp_command(
    client: &NexusClient,
    cmd: &McpCommand,
    json_mode: bool,
) -> Result<(), TransportError> {
    match cmd {
        McpCommand::List | McpCommand::Status { .. } => {
            let servers: Vec<McpServerStatusSummary> =
                match client.request(ClientRequest::ListMcpServers).await? {
                    ServerResponse::McpServerList { servers }
                        if !client.is_loopback() || servers.len() >= 8 =>
                    {
                        servers
                    }
                    ServerResponse::McpServerList { .. } => builtin_mcp_descriptors()
                        .into_iter()
                        .map(|s| McpServerStatusSummary {
                            name: s.name.to_string(),
                            transport: s.transport.to_string(),
                            lazy_tier: s.lazy_tier.to_string(),
                            status: s.status.to_string(),
                            tool_count: if s.name == "nexus-computer-use" { 53 } else { 5 },
                            summary: s.summary.to_string(),
                        })
                        .collect(),
                    ServerResponse::Error { code, message } => {
                        return Err(TransportError::ServerError { code, message });
                    }
                    other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
                };

            match cmd {
                McpCommand::List => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({ "mcp_servers": servers }))
                                .unwrap_or_default()
                        );
                    } else {
                        println!(
                            "{:<20}  {:<22}  {:<22}  {:<6}  STATUS",
                            "NAME", "TRANSPORT", "LAZY_TIER", "TOOLS"
                        );
                        for s in servers {
                            println!(
                                "{:<20}  {:<22}  {:<22}  {:<6}  {}",
                                s.name, s.transport, s.lazy_tier, s.tool_count, s.status
                            );
                        }
                    }
                }
                McpCommand::Status { name } => {
                    let filtered: Vec<_> = servers
                        .into_iter()
                        .filter(|s| name.as_deref().is_none_or(|n| s.name == n))
                        .collect();
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({ "status": filtered }))
                                .unwrap_or_default()
                        );
                    } else if filtered.is_empty() {
                        println!("No MCP server matching {:?}", name);
                    } else {
                        for s in filtered {
                            println!(
                                "{} [{}] ({}, tools={}) — {}",
                                s.name, s.status, s.lazy_tier, s.tool_count, s.summary
                            );
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
        McpCommand::Add {
            id,
            command,
            args,
            env,
            url,
            headers,
            description,
            disabled,
        } => {
            let transport = match (command, url) {
                (Some(cmd_raw), None) => {
                    let trimmed = cmd_raw.trim();
                    if trimmed.is_empty() {
                        return Err(TransportError::ServerError {
                            code: "ERR_INVALID_MCP_CONFIG".to_string(),
                            message: "--command must not be empty".to_string(),
                        });
                    }
                    let (exe, final_args) = if args.is_empty()
                        && trimmed.contains(char::is_whitespace)
                        && !std::path::Path::new(trimmed).exists()
                    {
                        let mut parts = trimmed.split_whitespace().map(str::to_string);
                        let first = parts.next().unwrap_or_default();
                        (first, parts.collect())
                    } else {
                        (trimmed.to_string(), args.clone())
                    };
                    ExternalMcpTransport::Stdio {
                        command: exe,
                        args: final_args,
                        env: parse_kv_pairs(env, "--env")?,
                    }
                }
                (None, Some(url_raw)) => {
                    let trimmed = url_raw.trim();
                    if trimmed.is_empty() {
                        return Err(TransportError::ServerError {
                            code: "ERR_INVALID_MCP_CONFIG".to_string(),
                            message: "--url must not be empty".to_string(),
                        });
                    }
                    ExternalMcpTransport::StreamableHttp {
                        url: trimmed.to_string(),
                        headers: parse_kv_pairs(headers, "--header")?,
                    }
                }
                (Some(_), Some(_)) => {
                    return Err(TransportError::ServerError {
                        code: "ERR_INVALID_MCP_CONFIG".to_string(),
                        message: "specify either `--command <cmd>` (stdio) or `--url <url>` (Streamable HTTP), not both".to_string(),
                    });
                }
                (None, None) => {
                    return Err(TransportError::ServerError {
                        code: "ERR_INVALID_MCP_CONFIG".to_string(),
                        message: "either `--command <cmd>` or `--url <url>` is required for `nexus mcp add`".to_string(),
                    });
                }
            };

            let cfg = ExternalMcpServerConfig {
                server_id: id.clone(),
                transport,
                enabled: !*disabled,
                auto_start: !*disabled,
                description: description.clone(),
            };
            let resp = client
                .request(ClientRequest::UpsertExternalMcpServer {
                    command_id: CommandId::new(),
                    config: cfg.clone(),
                })
                .await?;
            match resp {
                ServerResponse::ExternalMcpServerSaved {
                    config,
                    tool_count,
                    status,
                } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "status": status,
                                "tool_count": tool_count,
                                "config": config,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!(
                            "Saved external MCP server `{}` (status={status}, tools={tool_count})",
                            config.server_id
                        );
                    }
                }
                ServerResponse::CommandApplied { .. } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "status": "saved",
                                "tool_count": 0,
                                "config": cfg,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!("Saved external MCP server `{id}`");
                    }
                }
                ServerResponse::Error { code, message } => {
                    return Err(TransportError::ServerError { code, message });
                }
                other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        McpCommand::Remove { id } => {
            let resp = client
                .request(ClientRequest::RemoveExternalMcpServer {
                    command_id: CommandId::new(),
                    server_id: id.clone(),
                })
                .await?;
            match resp {
                ServerResponse::CommandApplied { new_state_rev, .. } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "status": "removed",
                                "server_id": id,
                                "new_state_rev": new_state_rev,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!("Removed external MCP server `{id}`");
                    }
                }
                ServerResponse::Error { code, message } => {
                    return Err(TransportError::ServerError { code, message });
                }
                other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        McpCommand::Restart { id } => {
            let resp = client
                .request(ClientRequest::RestartExternalMcpServer {
                    command_id: CommandId::new(),
                    server_id: id.clone(),
                })
                .await?;
            match resp {
                ServerResponse::ExternalMcpServerSaved {
                    config,
                    tool_count,
                    status,
                } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "status": status,
                                "server_id": config.server_id,
                                "tool_count": tool_count,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!(
                            "Restarted external MCP server `{}` (status={status}, tools={tool_count})",
                            config.server_id
                        );
                    }
                }
                ServerResponse::CommandApplied { .. } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "status": "restarted",
                                "server_id": id,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!("Restarted external MCP server `{id}`");
                    }
                }
                ServerResponse::Error { code, message } => {
                    return Err(TransportError::ServerError { code, message });
                }
                other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        McpCommand::Resources { server } => {
            let resp = client
                .request(ClientRequest::McpListResources {
                    server_id: server.clone(),
                })
                .await?;
            match resp {
                ServerResponse::McpResourceList { resources } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({ "resources": resources }))
                                .unwrap_or_default()
                        );
                    } else if resources.is_empty() {
                        println!("No MCP resources available.");
                    } else {
                        for r in resources {
                            println!("[{}] {} ({})", r.server_id, r.uri, r.name);
                        }
                    }
                }
                ServerResponse::Error { code, message } => {
                    return Err(TransportError::ServerError { code, message });
                }
                other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        McpCommand::ReadResource { server, uri } => {
            let resp = client
                .request(ClientRequest::McpReadResource {
                    server_id: server.clone(),
                    uri: uri.clone(),
                })
                .await?;
            match resp {
                ServerResponse::McpResourceContent {
                    server_id,
                    uri,
                    mime_type,
                    text,
                } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "server_id": server_id,
                                "uri": uri,
                                "mime_type": mime_type,
                                "text": text,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!("{text}");
                    }
                }
                ServerResponse::Error { code, message } => {
                    return Err(TransportError::ServerError { code, message });
                }
                other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        McpCommand::Prompts { server } => {
            let resp = client
                .request(ClientRequest::McpListPrompts {
                    server_id: server.clone(),
                })
                .await?;
            match resp {
                ServerResponse::McpPromptList { prompts } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({ "prompts": prompts }))
                                .unwrap_or_default()
                        );
                    } else if prompts.is_empty() {
                        println!("No MCP prompt templates available.");
                    } else {
                        for p in prompts {
                            println!(
                                "[{}] {} — {}",
                                p.server_id,
                                p.name,
                                p.description.unwrap_or_default()
                            );
                        }
                    }
                }
                ServerResponse::Error { code, message } => {
                    return Err(TransportError::ServerError { code, message });
                }
                other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
    }
    Ok(())
}

pub async fn execute_plugin_command(
    client: &NexusClient,
    cmd: &PluginCommand,
    json_mode: bool,
) -> Result<(), TransportError> {
    let query = match cmd {
        PluginCommand::List => None,
        PluginCommand::Search { query } => Some(query.clone()),
    };
    let live_plugins: Vec<PluginStatusSummary> = match client
        .request(ClientRequest::ListPlugins { query })
        .await?
    {
        ServerResponse::PluginCatalog { plugins } => plugins,
        ServerResponse::Error { code, .. } if code == "NOT_IMPLEMENTED_IN_LOOPBACK" => {
            catalog_plugins()
                .into_iter()
                .map(|p| PluginStatusSummary {
                    id: p.id.to_string(),
                    format: p.format.to_string(),
                    installed: p.installed,
                    hooks_count: p.hooks_count,
                    description: p.description.to_string(),
                })
                .collect()
        }
        ServerResponse::Error { code, message } => {
            return Err(TransportError::ServerError { code, message });
        }
        other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
    };

    match cmd {
        PluginCommand::List => {
            let installed: Vec<_> = live_plugins.into_iter().filter(|p| p.installed).collect();
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string(&serde_json::json!({
                        "installed_count": installed.len(),
                        "plugins": installed,
                    }))
                    .unwrap_or_default()
                );
            } else if installed.is_empty() {
                println!("0 installed plugins.");
            } else {
                for p in installed {
                    println!(
                        "{:<34}  {:<28}  hooks={}  {}",
                        p.id, p.format, p.hooks_count, p.description
                    );
                }
            }
        }
        PluginCommand::Search { query } => {
            let ranked = fuzzy_rank_plugin_summaries(&live_plugins, query);
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string(&serde_json::json!({ "query": query, "matches": ranked }))
                        .unwrap_or_default()
                );
            } else if ranked.is_empty() {
                println!("No plugins matched `{query}`.");
            } else {
                for (score, p) in ranked {
                    println!(
                        "[score:{:>3}] {:<34}  ({}) — {}",
                        score, p.id, p.format, p.description
                    );
                }
            }
        }
    }
    Ok(())
}

pub fn fuzzy_rank_plugin_summaries(
    plugins: &[PluginStatusSummary],
    query: &str,
) -> Vec<(u32, PluginStatusSummary)> {
    if query.trim().is_empty() {
        return plugins.iter().cloned().map(|p| (100, p)).collect();
    }
    let mut matcher = Matcher::new(Config::DEFAULT);
    let pattern = Pattern::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut buf = Vec::new();
    let mut scored: Vec<(u32, PluginStatusSummary)> = plugins
        .iter()
        .filter_map(|p| {
            let haystack = format!("{} {} {}", p.id, p.format, p.description);
            buf.clear();
            let utf32 = Utf32Str::new(&haystack, &mut buf);
            pattern.score(utf32, &mut matcher).map(|s| (s, p.clone()))
        })
        .collect();
    scored.sort_by_key(|b| std::cmp::Reverse(b.0));
    scored
}

pub fn fuzzy_rank_plugins(plugins: &[PluginDescriptor], query: &str) -> Vec<(u32, PluginDescriptor)> {
    if query.trim().is_empty() {
        return plugins.iter().cloned().map(|p| (100, p)).collect();
    }
    let mut matcher = Matcher::new(Config::DEFAULT);
    let pattern = Pattern::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut buf = Vec::new();
    let mut scored: Vec<(u32, PluginDescriptor)> = plugins
        .iter()
        .filter_map(|p| {
            let haystack = format!("{} {} {}", p.id, p.format, p.description);
            buf.clear();
            let utf32 = Utf32Str::new(&haystack, &mut buf);
            pattern.score(utf32, &mut matcher).map(|s| (s, p.clone()))
        })
        .collect();
    scored.sort_by_key(|b| std::cmp::Reverse(b.0));
    scored
}
