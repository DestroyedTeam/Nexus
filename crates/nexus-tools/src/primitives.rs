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

/// Returns the 5 pinned core native tool specifications in deterministic canonical order
/// so Prompt Cache prefixes never shift.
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
            name: "fs_edit_cas".to_string(),
            description: "Atomic 2PC multi-file edit with expected_blake3 CAS, Hashline span anchors, 4-tier patch seek, reverse rollback, and 150ms LSP diagnostics.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["idempotency_key", "mutations"],
                "properties": {
                    "idempotency_key": { "type": "string" },
                    "mutations": { "type": "array", "minItems": 1 }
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
                    "action": { "type": "string", "enum": ["symbols", "goto_definition", "hover"] },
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
                    "command": { "type": "array", "items": { "type": "string" } },
                    "cwd": { "type": "string" },
                    "yield_time_ms": { "type": "integer" }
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
