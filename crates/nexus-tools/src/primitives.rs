//! Compact 5 Core Native Primitives (`~2,400 tokens` budget) + M2 `nexusd` Trait Seams.

use crate::error::ToolError;
use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NativeToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PtyExecRequest {
    pub command: Vec<String>,
    pub cwd: Option<String>,
    pub yield_time_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PtyExecResponse {
    pub pty_session_id: String,
    pub exit_code: Option<i32>,
    pub output_head_tail: String,
}

/// Trait seam implemented by `T1`'s `nexus-pty-shim` host when wired into `nexusd` at M2.
#[async_trait]
pub trait PtyShimExecutor: Send + Sync {
    async fn exec_pty(&self, req: PtyExecRequest) -> Result<PtyExecResponse, ToolError>;
}

/// Trait seam bridging the `tool_search` primitive into `nexus-mcp`'s 3-tier lazy tool loader.
#[async_trait]
pub trait ToolSearchBridge: Send + Sync {
    async fn search_and_mount(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<NativeToolSpec>, ToolError>;
}

/// Returns the 6 V2 ecosystem tool specifications (hybrid RAG, native web search/fetch,
/// ask-user, and persistent artifacts) in deterministic canonical order.
pub fn ecosystem_tool_specs() -> Vec<NativeToolSpec> {
    vec![
        NativeToolSpec {
            name: "rag_index".to_string(),
            description: "Index a workspace document into the hybrid RAG knowledge base (incremental, content-hash skip).".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string" }
                }
            }),
        },
        NativeToolSpec {
            name: "rag_query".to_string(),
            description: "Query the hybrid RAG knowledge base (BM25 + dense RRF fusion, optional rerank).".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 10 }
                }
            }),
        },
        NativeToolSpec {
            name: "web_search".to_string(),
            description: "Search the web via a configured provider (brave/tavily/searxng/duckduckgo).".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 20, "default": 10 },
                    "provider": { "type": "string", "enum": ["brave", "tavily", "searxng", "duckduckgo"] }
                }
            }),
        },
        NativeToolSpec {
            name: "web_fetch".to_string(),
            description: "Fetch a URL and extract readable Markdown (script/style/nav/footer stripped, 32 KiB default cap).".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["url"],
                "properties": {
                    "url": { "type": "string" },
                    "max_bytes": { "type": "integer", "minimum": 1, "default": 32768 }
                }
            }),
        },
        NativeToolSpec {
            name: "ask_user_question".to_string(),
            description: "Ask the user a single clarifying question with optional mutually-exclusive choices.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["question"],
                "properties": {
                    "question": { "type": "string" },
                    "options": { "type": "array", "items": { "type": "string" }, "maxItems": 4 }
                }
            }),
        },
        NativeToolSpec {
            name: "create_artifact".to_string(),
            description: "Publish a persistent session artifact of any canonical kind (markdown/html/mermaid/code/image/diff).".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["kind", "title", "content"],
                "properties": {
                    "kind": { "type": "string", "enum": ["markdown", "html", "mermaid", "code", "image", "diff"] },
                    "title": { "type": "string" },
                    "content": { "type": "string" },
                    "language": { "type": "string" },
                    "allowed_external_domains": { "type": "array", "items": { "type": "string" } }
                }
            }),
        },
    ]
}

/// Computes a standard line-level unified diff and `(added_lines, removed_lines)` counts
/// between optional `before` and `after` file bytes using `similar::TextDiff`.
/// For binary (non-UTF-8) payloads, emits a concise binary-change notice.
pub fn compute_unified_diff_bytes(
    path_label: &str,
    before: Option<&[u8]>,
    after: Option<&[u8]>,
) -> (String, usize, usize) {
    let old_str = match before {
        None => Some(""),
        Some(b) => std::str::from_utf8(b).ok(),
    };
    let new_str = match after {
        None => Some(""),
        Some(b) => std::str::from_utf8(b).ok(),
    };
    let (Some(old), Some(new)) = (old_str, new_str) else {
        let diff = format!(
            "--- a/{path_label}\n+++ b/{path_label}\nBinary files differ ({} -> {} bytes)\n",
            before.map_or(0, <[u8]>::len),
            after.map_or(0, <[u8]>::len),
        );
        return (diff, 0, 0);
    };
    if old == new {
        return (String::new(), 0, 0);
    }
    let header_old = if before.is_some() {
        format!("a/{path_label}")
    } else {
        "/dev/null".to_string()
    };
    let header_new = if after.is_some() {
        format!("b/{path_label}")
    } else {
        "/dev/null".to_string()
    };
    let diff = similar::TextDiff::from_lines(old, new)
        .unified_diff()
        .context_radius(3)
        .header(&header_old, &header_new)
        .to_string();
    let mut added = 0usize;
    let mut removed = 0usize;
    for line in diff.lines() {
        if line.starts_with('+') && !line.starts_with("+++") {
            added += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            removed += 1;
        }
    }
    (diff, added, removed)
}

/// Legacy `fs_edit_cas` primitive specification retained for deferred Tier-2 hydration and
/// backward compatibility with existing callers/tests.
pub fn legacy_cas_primitive_spec() -> NativeToolSpec {
    NativeToolSpec {
        name: "fs_edit_cas".to_string(),
        description: "Atomic 2PC multi-file edit (deferred legacy CAS primitive). `expected_blake3` must come from fs_read; prefer `edit`, `apply_patch`, or `write` for routine edits.".to_string(),
        input_schema: json!({
            "type": "object",
            "required": ["idempotency_key", "mutations"],
            "properties": {
                "idempotency_key": { "type": "string" },
                "mutations": {
                    "type": "array",
                    "minItems": 1,
                    "description": "Non-empty JSON array of mutations. expected_blake3 comes from fs_read.",
                    "items": {
                        "oneOf": [
                            {
                                "type": "object",
                                "required": ["kind", "path", "content"],
                                "properties": {
                                    "kind": { "const": "create" },
                                    "path": { "type": "string", "minLength": 1 },
                                    "content": { "type": "string" }
                                },
                                "additionalProperties": false
                            },
                            {
                                "type": "object",
                                "required": ["kind", "path", "expected_blake3"],
                                "properties": {
                                    "kind": { "const": "delete" },
                                    "path": { "type": "string", "minLength": 1 },
                                    "expected_blake3": { "type": "string", "minLength": 1, "description": "BLAKE3 from fs_read" }
                                },
                                "additionalProperties": false
                            },
                            {
                                "type": "object",
                                "required": ["kind", "path", "expected_blake3", "content"],
                                "properties": {
                                    "kind": { "const": "replace_full" },
                                    "path": { "type": "string", "minLength": 1 },
                                    "expected_blake3": { "type": "string", "minLength": 1, "description": "BLAKE3 from fs_read" },
                                    "content": { "type": "string" }
                                },
                                "additionalProperties": false
                            },
                            {
                                "type": "object",
                                "required": ["kind", "path", "expected_blake3", "ops"],
                                "properties": {
                                    "kind": { "const": "hashline" },
                                    "path": { "type": "string", "minLength": 1 },
                                    "expected_blake3": { "type": "string", "minLength": 1, "description": "BLAKE3 from fs_read" },
                                    "relocation_window": { "type": "integer", "minimum": 1 },
                                    "ops": { "type": "array", "minItems": 1, "items": { "type": "object", "required": ["op"], "properties": { "op": { "type": "string", "enum": ["replace_span", "insert_after", "insert_before", "delete_span"] }, "start_line": { "type": "integer", "minimum": 1 }, "start_tag": { "type": "string", "minLength": 1 }, "end_line": { "type": "integer", "minimum": 1 }, "end_tag": { "type": "string", "minLength": 1 }, "anchor_line": { "type": "integer", "minimum": 1 }, "anchor_tag": { "type": "string", "minLength": 1 }, "replacement": { "type": "string" }, "content": { "type": "string" } }, "additionalProperties": false } }
                                },
                                "additionalProperties": false
                            },
                            {
                                "type": "object",
                                "required": ["kind", "path", "expected_blake3", "hunks"],
                                "description": "seek_sequence search/replace mutation (wire kind: tolerant_patch)",
                                "properties": {
                                    "kind": { "const": "tolerant_patch" },
                                    "path": { "type": "string", "minLength": 1 },
                                    "expected_blake3": { "type": "string", "minLength": 1, "description": "BLAKE3 from fs_read" },
                                    "hunks": { "type": "array", "minItems": 1, "items": { "type": "object", "required": ["search", "replace"], "properties": { "search": { "type": "string", "minLength": 1 }, "replace": { "type": "string" }, "near_line": { "type": "integer", "minimum": 1 } }, "additionalProperties": false } }
                                },
                                "additionalProperties": false
                            }
                        ]
                    }
                }
            }
        }),
    }
}

/// Returns the pinned core native tool specifications in deterministic canonical order
/// so Prompt Cache prefixes never shift (`fs_edit_cas` is demoted out of Tier-0 in favor of
/// `edit` / `apply_patch` / `write`).
pub fn core_native_primitive_specs() -> Vec<NativeToolSpec> {
    vec![
        NativeToolSpec {
            name: "fs_read".to_string(),
            description: "Read workspace text with 4-hex Hashline anchors + BLAKE3 CAS hash, or pre-verified intact images.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string" },
                    "start_line": { "type": "integer", "minimum": 1 },
                    "end_line": { "type": "integer", "minimum": 1 },
                    "include_hashlines": { "type": "boolean", "default": true }
                }
            }),
        },
        NativeToolSpec {
            name: "edit".to_string(),
            description: "Preferred flat file edit: replace `old_string` with `new_string` in `path` using server-side CAS (no BLAKE3 hash needed).".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["path", "old_string", "new_string"],
                "properties": {
                    "path": { "type": "string" },
                    "old_string": { "type": "string" },
                    "new_string": { "type": "string" },
                    "replace_all": { "type": "boolean", "default": false }
                }
            }),
        },
        NativeToolSpec {
            name: "apply_patch".to_string(),
            description: "Atomic multi-file Codex V4A patch supporting `*** Add File:`, `*** Update File:`, `*** Move to:`, and `*** Delete File:` with automatic rollback.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["patch"],
                "properties": {
                    "patch": { "type": "string" }
                }
            }),
        },
        NativeToolSpec {
            name: "write".to_string(),
            description: "Write UTF-8 `content` to `path`, creating parent directories as needed. Overwriting an existing file requires prior read unless `force: true`.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["path", "content"],
                "properties": {
                    "path": { "type": "string" },
                    "content": { "type": "string" },
                    "create_only": { "type": "boolean", "default": false },
                    "force": { "type": "boolean", "default": false }
                }
            }),
        },
        NativeToolSpec {
            name: "code_intel".to_string(),
            description: "Query AST symbol spans or warm LSP goto_definition / hover / diagnostics.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["action", "path"],
                "properties": {
                    "action": { "type": "string", "enum": ["symbols", "goto_definition", "hover", "diagnostics"] },
                    "path": { "type": "string" },
                    "line": { "type": "integer" },
                    "column": { "type": "integer" }
                }
            }),
        },
        NativeToolSpec {
            name: "pty_exec".to_string(),
            description: "Execute a command inside macOS Seatbelt via nexus-pty-shim with 1MiB HeadTailBuffer.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["command"],
                "properties": {
                    "command": { "oneOf": [
                        { "type": "array", "minItems": 1, "items": { "type": "string", "minLength": 1 } },
                        { "type": "string", "minLength": 1 }
                    ] },
                    "args": { "type": "array", "items": { "type": "string" } },
                    "cwd": { "type": "string" },
                    "yield_time_ms": { "type": "integer" },
                    "run_in_background": { "type": "boolean" },
                    "sandbox_permissions": { "type": "string", "enum": ["workspace_write", "require_escalated"] },
                    "justification": { "type": "string" }
                }
            }),
        },
        NativeToolSpec {
            name: "tool_search".to_string(),
            description: "Search built-in & external MCP capability catalogs and append matching tool schemas lazily.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "default": 6, "maximum": 20 }
                }
            }),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fs_edit_cas_schema_describes_non_empty_mutation_items() {
        let core = core_native_primitive_specs();
        assert!(core.iter().any(|s| s.name == "edit"));
        assert!(core.iter().any(|s| s.name == "apply_patch"));
        assert!(core.iter().any(|s| s.name == "write"));
        assert!(!core.iter().any(|s| s.name == "fs_edit_cas"));

        let spec = legacy_cas_primitive_spec();
        assert_eq!(spec.name, "fs_edit_cas");
        let mutations = &spec.input_schema["properties"]["mutations"];
        assert_eq!(mutations["minItems"], 1);
        assert!(mutations["items"]["oneOf"].is_array());
        assert!(mutations.to_string().contains("expected_blake3"));
        assert!(mutations.to_string().contains("hunks"));
    }

    #[test]
    fn compute_unified_diff_bytes_produces_real_hunks_and_counts() {
        let (diff, added, removed) = compute_unified_diff_bytes(
            "src/lib.rs",
            Some(b"fn a() {}\nfn b() {}\n"),
            Some(b"fn a() {}\nfn b_v2() {}\nfn c() {}\n"),
        );
        assert!(diff.contains("--- a/src/lib.rs"));
        assert!(diff.contains("+++ b/src/lib.rs"));
        assert!(diff.contains("-fn b() {}"));
        assert!(diff.contains("+fn b_v2() {}"));
        assert!(diff.contains("+fn c() {}"));
        assert_eq!(added, 2);
        assert_eq!(removed, 1);
    }
}
