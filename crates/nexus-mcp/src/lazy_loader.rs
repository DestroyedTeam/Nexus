//! KV-Cache-friendly Append-Only 3-Tier Lazy Tool Assembler (`LazyToolAssembler`).
//!
//! - **Tier 0**: 5 pinned core native primitives (`fs_read`, `fs_edit_cas`, `code_intel`,
//!   `pty_exec`, `tool_search`) in fixed immutable order (`~2.4k–2.8k` tokens) matching `nexus-tools` 1:1.
//! - **Tier 1**: Static deterministic 1-line/domain capability directory (`~900` tokens, 100% cache hit).
//! - **Tier 2**: `tool_search(query, limit)` over 50,000+ indexed tools mounting schemas in
//!   strict **Append-Only** order so `[0..prev_len)` prefix bytes never shift across turns.
//! - Cold Tier-2 tools are reclaimed ONLY on `advance_compaction_epoch(&used_tool_names)`.

use crate::error::McpError;
use crate::router::McpToolDescriptor;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub const TIER0_PINNED_COUNT: usize = 5;
pub const HARD_INITIAL_TOKEN_CEILING: usize = 3_800;
pub const DEFAULT_TOOL_SEARCH_LIMIT: usize = 6;
pub const MAX_TOOL_SEARCH_LIMIT: usize = 20;

/// Deserializable JSON arguments for `tool_search`, accepting canonical `limit` as well as
/// legacy/alias `top_k`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolSearchInput {
    pub query: String,
    #[serde(alias = "top_k", default = "default_tool_search_limit")]
    pub limit: usize,
}

fn default_tool_search_limit() -> usize {
    DEFAULT_TOOL_SEARCH_LIMIT
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CompactionEpochReport {
    pub compaction_epoch: u64,
    pub evicted_tier2_count: usize,
    pub retained_tier2_count: usize,
    pub active_tool_count: usize,
    pub active_token_estimate: usize,
}

#[derive(Debug, Clone)]
struct CatalogEntry {
    descriptor: McpToolDescriptor,
    token_estimate: usize,
    term_count: u16,
}

#[derive(Clone)]
pub struct LazyToolAssembler {
    tier0_tools: Vec<McpToolDescriptor>,
    tier0_tokens: usize,
    tier1_directory: String,
    tier1_tokens: usize,
    /// Dense catalog of Tier-2 discoverable tools (supports 50,000+ entries).
    catalog: Vec<CatalogEntry>,
    catalog_by_qualified: HashMap<String, u32>,
    inverted_index: HashMap<String, Vec<u32>>,
    /// Active tool window sent to the LLM: `[0..5)` is always Tier-0; `[5..)` grows append-only.
    active_tools: Vec<McpToolDescriptor>,
    mounted_qualified: HashSet<String>,
    mounted_tier2_tokens: usize,
    compaction_epoch: u64,
}

impl Default for LazyToolAssembler {
    fn default() -> Self {
        Self::new()
    }
}

impl LazyToolAssembler {
    pub fn new() -> Self {
        let tier0_tools = build_pinned_tier0_tools();
        let tier0_tokens: usize = tier0_tools.iter().map(estimate_descriptor_tokens).sum();
        let tier1_directory = build_deterministic_tier1_directory();
        let tier1_tokens = tier1_directory.len().div_ceil(4);

        let mut mounted_qualified = HashSet::with_capacity(16);
        for t in &tier0_tools {
            mounted_qualified.insert(t.qualified_name.clone());
        }

        Self {
            active_tools: tier0_tools.clone(),
            tier0_tools,
            tier0_tokens,
            tier1_directory,
            tier1_tokens,
            catalog: Vec::new(),
            catalog_by_qualified: HashMap::new(),
            inverted_index: HashMap::new(),
            mounted_qualified,
            mounted_tier2_tokens: 0,
            compaction_epoch: 0,
        }
    }

    /// Constructs a slim v4 `LazyToolAssembler` that demotes legacy `fs_edit_cas` out of Tier-0
    /// into the Tier-2 searchable catalog (`tool_search`), keeping it discoverable and callable
    /// while eliminating its bulky nested CAS schema from cold turn-1 tool windows.
    pub fn new_v4_slim() -> Self {
        let mut assembler = Self::new();
        assembler.demote_tier0_tool("fs_edit_cas");
        assembler.rebuild_tier1_directory_from_catalog();
        assembler
    }

    /// Demotes a pinned Tier-0 tool by `tool_name` into the Tier-2 searchable catalog so it is no
    /// longer sent on cold turn-1 prompts unless hydrated via `tool_search`.
    pub fn demote_tier0_tool(&mut self, tool_name: &str) -> bool {
        let Some(pos) = self
            .tier0_tools
            .iter()
            .position(|t| t.tool_name == tool_name || t.qualified_name == tool_name)
        else {
            return false;
        };
        let removed = self.tier0_tools.remove(pos);
        self.active_tools
            .retain(|t| t.qualified_name != removed.qualified_name);
        self.mounted_qualified.remove(&removed.qualified_name);
        self.tier0_tokens = self.tier0_tools.iter().map(estimate_descriptor_tokens).sum();
        self.register_tool(removed);
        true
    }

    pub fn with_capacity(expected_tier2_tools: usize) -> Self {
        let mut me = Self::new();
        me.catalog.reserve(expected_tier2_tools);
        me.catalog_by_qualified.reserve(expected_tier2_tools);
        me.inverted_index.reserve(expected_tier2_tools / 4 + 64);
        me
    }

    pub fn tier0_tools(&self) -> &[McpToolDescriptor] {
        &self.tier0_tools
    }

    pub fn tier0_token_estimate(&self) -> usize {
        self.tier0_tokens
    }

    /// Rebuilds the Tier-1 directory string dynamically from the actually registered Tier-2
    /// catalog so ZERO ghost/filtered servers or tools are ever advertised to the model.
    pub fn rebuild_tier1_directory_from_catalog(&mut self) {
        use std::collections::BTreeMap;
        let mut by_server: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for entry in &self.catalog {
            by_server
                .entry(entry.descriptor.server_id.as_str())
                .or_default()
                .push(entry.descriptor.tool_name.as_str());
        }
        let mut lines = vec![
            "# Nexus Tier-1 Capability Directory (Live Registered Tools — Hydrate via `tool_search`)"
                .to_string(),
        ];
        if by_server.is_empty() {
            lines.push("No deferred Tier-2 tools registered.".to_string());
        } else {
            for (server_id, mut tool_names) in by_server {
                tool_names.sort_unstable();
                tool_names.dedup();
                let preview: Vec<&str> = tool_names.iter().copied().take(16).collect();
                let more = if tool_names.len() > 16 {
                    format!(" (+{} more)", tool_names.len() - 16)
                } else {
                    String::new()
                };
                lines.push(format!("- {server_id}: `{}`{more}", preview.join("`, `")));
            }
        }
        lines.push(
            "Lazy Hydration Rule: Call `tool_search({\"query\": \"<domain or keywords>\", \"limit\": 6})` to mount exact JSON schemas before calling any Tier-2 tool."
                .to_string(),
        );
        self.tier1_directory = lines.join("\n");
        self.tier1_tokens = self.tier1_directory.len().div_ceil(4);
    }

    /// Returns all currently registered Tier-2 server IDs (sorted, deduplicated).
    pub fn registered_server_ids(&self) -> Vec<String> {
        let mut set: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for entry in &self.catalog {
            set.insert(entry.descriptor.server_id.clone());
        }
        set.into_iter().collect()
    }

    pub fn tier1_directory_prompt(&self) -> &str {
        &self.tier1_directory
    }

    pub fn tier1_token_estimate(&self) -> usize {
        self.tier1_tokens
    }

    /// Total active prompt footprint (`Tier 0 + Tier 1 + currently mounted Tier 2`).
    /// Before any `tool_search`, this equals `Tier 0 + Tier 1` (`< 3,800` tokens even with 50k+ tools indexed).
    pub fn active_prompt_token_estimate(&self) -> usize {
        self.tier0_tokens + self.tier1_tokens + self.mounted_tier2_tokens
    }

    pub fn catalog_len(&self) -> usize {
        self.catalog.len()
    }

    pub fn active_tools(&self) -> &[McpToolDescriptor] {
        &self.active_tools
    }

    pub fn compaction_epoch(&self) -> u64 {
        self.compaction_epoch
    }

    /// Serializes `[0..prefix_len)` of the active tool array to canonical UTF-8 JSON bytes
    /// so tests and telemetry can verify 100% byte-identical KV-cache prefixes across turns.
    pub fn active_prefix_json_bytes(&self, prefix_len: usize) -> Vec<u8> {
        let bounded = prefix_len.min(self.active_tools.len());
        serde_json::to_vec(&self.active_tools[..bounded]).unwrap_or_default()
    }

    /// Registers a single discoverable Tier-2 tool into the inverted index without touching
    /// the active prompt prefix (`Tier 0 + Tier 1`).
    pub fn register_tool(&mut self, descriptor: McpToolDescriptor) {
        if self.mounted_qualified.contains(&descriptor.qualified_name)
            || self.catalog_by_qualified.contains_key(&descriptor.qualified_name)
        {
            return;
        }
        let idx = self.catalog.len() as u32;
        let mut terms = Vec::with_capacity(16);
        tokenize_into(&descriptor.server_id, &mut terms);
        tokenize_into(&descriptor.tool_name, &mut terms);
        tokenize_into(&descriptor.description, &mut terms);
        terms.sort_unstable();
        terms.dedup();

        for term in &terms {
            self.inverted_index
                .entry(term.clone())
                .or_default()
                .push(idx);
        }

        let approx_schema_bytes = fast_value_byte_estimate(&descriptor.input_schema);
        let approx_total_bytes = descriptor.server_id.len()
            + descriptor.tool_name.len()
            + descriptor.qualified_name.len()
            + descriptor.description.len()
            + approx_schema_bytes
            + 64;

        self.catalog_by_qualified
            .insert(descriptor.qualified_name.clone(), idx);
        self.catalog.push(CatalogEntry {
            descriptor,
            token_estimate: approx_total_bytes.div_ceil(4),
            term_count: terms.len().min(u16::MAX as usize) as u16,
        });
    }

    pub fn register_tools<I>(&mut self, tools: I)
    where
        I: IntoIterator<Item = McpToolDescriptor>,
    {
        let iter = tools.into_iter();
        let (lower, _) = iter.size_hint();
        if lower > 0 {
            self.catalog.reserve(lower);
            self.catalog_by_qualified.reserve(lower);
        }
        for tool in iter {
            self.register_tool(tool);
        }
    }

    /// Removes every catalog entry and active-window tool bound to `server_id` (used when an
    /// external MCP server is uninstalled). Tier-0 pinned primitives are never removed. Rebuilds
    /// the inverted index and qualified-name map so later `tool_search` cannot re-mount the server.
    pub fn remove_server_tools(&mut self, server_id: &str) -> usize {
        // Drop from the active window (Tier-0 primitives carry `qualified_name == tool_name`).
        let before = self.active_tools.len();
        self.active_tools.retain(|t| {
            t.server_id != server_id || t.qualified_name == t.tool_name
        });
        self.mounted_qualified
            .retain(|q| !q.starts_with(&format!("mcp__{server_id}__")));
        for t in &self.tier0_tools {
            self.mounted_qualified.insert(t.qualified_name.clone());
        }
        self.mounted_tier2_tokens = self
            .active_tools
            .iter()
            .skip(self.tier0_tools.len())
            .map(estimate_descriptor_tokens)
            .sum();

        // Rebuild the dense catalog + inverted index + qualified-name map without the server.
        let kept: Vec<CatalogEntry> = self
            .catalog
            .drain(..)
            .filter(|e| e.descriptor.server_id != server_id)
            .collect();
        self.catalog = kept;
        self.catalog_by_qualified.clear();
        self.inverted_index.clear();
        for (idx, entry) in self.catalog.iter().enumerate() {
            self.catalog_by_qualified
                .insert(entry.descriptor.qualified_name.clone(), idx as u32);
            let mut terms = Vec::with_capacity(16);
            tokenize_into(&entry.descriptor.server_id, &mut terms);
            tokenize_into(&entry.descriptor.tool_name, &mut terms);
            tokenize_into(&entry.descriptor.description, &mut terms);
            terms.sort_unstable();
            terms.dedup();
            for term in terms {
                self.inverted_index
                    .entry(term)
                    .or_default()
                    .push(idx as u32);
            }
        }

        before - self.active_tools.len()
    }

    /// Parses a JSON `tool_search` invocation payload accepting both `limit` (canonical `nexus-tools`
    /// parameter) and `top_k` (backward-compatible alias), clamped to `1..=MAX_TOOL_SEARCH_LIMIT`.
    pub fn tool_search_from_value(
        &mut self,
        args: Value,
    ) -> Result<Vec<McpToolDescriptor>, McpError> {
        let parsed: ToolSearchInput =
            serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                tool_name: "tool_search".to_string(),
                message: e.to_string(),
            })?;
        if parsed.limit == 0 {
            return Ok(Vec::new());
        }
        let bounded = parsed.limit.min(MAX_TOOL_SEARCH_LIMIT);
        Ok(self.tool_search(&parsed.query, bounded))
    }

    /// Searches the Tier-2 catalog and mounts up to `limit` matching tools onto `active_tools`
    /// in **strict Append-Only order**.
    ///
    /// Already-mounted tools keep their exact index in `[0..prev_len)` and are NEVER moved,
    /// re-sorted, or duplicated.
    pub fn tool_search(&mut self, query: &str, limit: usize) -> Vec<McpToolDescriptor> {
        if limit == 0 || self.catalog.is_empty() {
            return Vec::new();
        }

        let mut query_terms = Vec::new();
        tokenize_into(query, &mut query_terms);
        query_terms.sort_unstable();
        query_terms.dedup();

        if query_terms.is_empty() {
            return Vec::new();
        }

        let total_docs = (self.catalog.len() as f64).max(1.0);
        let mut scores: HashMap<u32, f64> = HashMap::new();

        for term in &query_terms {
            if let Some(postings) = self.inverted_index.get(term) {
                let df = (postings.len() as f64).max(1.0);
                let idf = ((total_docs + 1.0) / df).ln() + 1.0;
                for &doc_idx in postings {
                    let entry = &self.catalog[doc_idx as usize];
                    let mut bonus = idf;
                    if entry.descriptor.tool_name.eq_ignore_ascii_case(term) {
                        bonus += 12.0;
                    } else if entry
                        .descriptor
                        .tool_name
                        .to_ascii_lowercase()
                        .contains(term.as_str())
                    {
                        bonus += 4.0;
                    }
                    if entry
                        .descriptor
                        .server_id
                        .to_ascii_lowercase()
                        .contains(term.as_str())
                    {
                        bonus += 3.0;
                    }
                    let norm = 1.0 + (entry.term_count as f64) * 0.02;
                    *scores.entry(doc_idx).or_insert(0.0) += bonus / norm;
                }
            }
        }

        // Prefix/substring fallback when exact inverted-index lookup yields zero hits.
        if scores.is_empty() {
            for (doc_idx, entry) in self.catalog.iter().enumerate() {
                let hay = format!(
                    "{} {} {}",
                    entry.descriptor.server_id,
                    entry.descriptor.tool_name,
                    entry.descriptor.description
                )
                .to_ascii_lowercase();
                let mut hit_score = 0.0;
                for term in &query_terms {
                    if term.len() >= 2 && hay.contains(term.as_str()) {
                        hit_score += 2.0;
                    }
                }
                if hit_score > 0.0 {
                    scores.insert(doc_idx as u32, hit_score);
                }
            }
        }

        let mut ranked: Vec<(u32, f64)> = scores.into_iter().collect();
        ranked.sort_by(|(idx_a, score_a), (idx_b, score_b)| {
            score_b
                .total_cmp(score_a)
                .then_with(|| idx_a.cmp(idx_b))
        });
        ranked.truncate(limit);

        let mut matched_descriptors = Vec::with_capacity(ranked.len());
        for (doc_idx, _) in ranked {
            let entry = &self.catalog[doc_idx as usize];
            if self
                .mounted_qualified
                .insert(entry.descriptor.qualified_name.clone())
            {
                self.mounted_tier2_tokens += entry.token_estimate;
                self.active_tools.push(entry.descriptor.clone());
            }
            matched_descriptors.push(entry.descriptor.clone());
        }

        matched_descriptors
    }

    /// Reclaims cold Tier-2 tools ONLY at explicit session compaction boundaries while keeping
    /// all 5 Tier-0 tools pinned in `[0..5)` and preserving relative order of retained hot tools.
    pub fn advance_compaction_epoch(
        &mut self,
        used_tool_names: &HashSet<String>,
    ) -> CompactionEpochReport {
        self.compaction_epoch += 1;

        let mut next_active = Vec::with_capacity(self.tier0_tools.len() + used_tool_names.len());
        let mut next_mounted =
            HashSet::with_capacity(self.tier0_tools.len() + used_tool_names.len());

        for t0 in &self.tier0_tools {
            next_mounted.insert(t0.qualified_name.clone());
            next_active.push(t0.clone());
        }

        let prev_tier2_count = self
            .active_tools
            .len()
            .saturating_sub(self.tier0_tools.len());
        let mut retained_tier2_count = 0usize;
        let mut next_tier2_tokens = 0usize;

        for tool in self.active_tools.iter().skip(self.tier0_tools.len()) {
            let was_used = used_tool_names.contains(&tool.qualified_name)
                || used_tool_names.contains(&tool.tool_name);
            if was_used && next_mounted.insert(tool.qualified_name.clone()) {
                let tok = self
                    .catalog_by_qualified
                    .get(&tool.qualified_name)
                    .map(|&idx| self.catalog[idx as usize].token_estimate)
                    .unwrap_or_else(|| estimate_descriptor_tokens(tool));
                next_tier2_tokens += tok;
                next_active.push(tool.clone());
                retained_tier2_count += 1;
            }
        }

        let evicted_tier2_count = prev_tier2_count.saturating_sub(retained_tier2_count);
        self.active_tools = next_active;
        self.mounted_qualified = next_mounted;
        self.mounted_tier2_tokens = next_tier2_tokens;

        CompactionEpochReport {
            compaction_epoch: self.compaction_epoch,
            evicted_tier2_count,
            retained_tier2_count,
            active_tool_count: self.active_tools.len(),
            active_token_estimate: self.active_prompt_token_estimate(),
        }
    }

    /// Resets the active tool window back to just the pinned Tier-0 tools (dropping every mounted
    /// Tier-2 schema) while leaving the dense search catalog intact. Used to guarantee strict
    /// per-session isolation: a fresh session assembler starts exactly here.
    pub fn reset_active_window(&mut self) {
        self.active_tools = self.tier0_tools.clone();
        self.mounted_qualified.clear();
        for t in &self.tier0_tools {
            self.mounted_qualified.insert(t.qualified_name.clone());
        }
        self.mounted_tier2_tokens = 0;
    }
}

fn estimate_descriptor_tokens(desc: &McpToolDescriptor) -> usize {
    serde_json::to_string(desc)
        .map(|s| s.len().div_ceil(4))
        .unwrap_or(128)
}

fn fast_value_byte_estimate(v: &Value) -> usize {
    match v {
        Value::Null => 4,
        Value::Bool(b) => {
            if *b {
                4
            } else {
                5
            }
        }
        Value::Number(n) => n.to_string().len(),
        Value::String(s) => s.len() + 2,
        Value::Array(arr) => 2 + arr.iter().map(|e| fast_value_byte_estimate(e) + 1).sum::<usize>(),
        Value::Object(map) => {
            2 + map
                .iter()
                .map(|(k, val)| k.len() + 4 + fast_value_byte_estimate(val))
                .sum::<usize>()
        }
    }
}

fn tokenize_into(input: &str, out: &mut Vec<String>) {
    let mut buf = String::new();
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            buf.push(ch.to_ascii_lowercase());
        } else if !buf.is_empty() {
            if buf.len() >= 2 {
                out.push(std::mem::take(&mut buf));
            } else {
                buf.clear();
            }
        }
    }
    if buf.len() >= 2 {
        out.push(buf);
    }
}

fn build_pinned_tier0_tools() -> Vec<McpToolDescriptor> {
    let hashline_op_item_schema = json!({
        "type": "object",
        "required": ["op"],
        "additionalProperties": false,
        "properties": {
            "op": {
                "type": "string",
                "enum": ["replace_span", "insert_after", "insert_before", "delete_span"],
                "description": "Hashline span operation type."
            },
            "start_line": { "type": "integer", "minimum": 1, "description": "1-based inclusive start line for replace_span or delete_span." },
            "start_tag": { "type": "string", "description": "4-hex BLAKE3 tag for start_line." },
            "end_line": { "type": "integer", "minimum": 1, "description": "1-based inclusive end line for replace_span or delete_span." },
            "end_tag": { "type": "string", "description": "4-hex BLAKE3 tag for end_line." },
            "anchor_line": { "type": "integer", "minimum": 1, "description": "1-based anchor line for insert_after or insert_before." },
            "anchor_tag": { "type": "string", "description": "4-hex BLAKE3 tag for anchor_line." },
            "replacement": { "type": "string", "description": "Replacement text for replace_span." },
            "content": { "type": "string", "description": "Inserted text for insert_after or insert_before." }
        }
    });

    let hunk_item_schema = json!({
        "type": "object",
        "required": ["search", "replace"],
        "additionalProperties": false,
        "properties": {
            "search": { "type": "string", "description": "Unique existing multi-line or single-line snippet to match." },
            "replace": { "type": "string", "description": "Replacement text for the matched hunk." },
            "near_line": { "type": "integer", "minimum": 1, "description": "Optional 1-based line hint to disambiguate identical blocks." }
        }
    });

    let mutation_item_schema = json!({
        "type": "object",
        "required": ["kind", "path"],
        "additionalProperties": false,
        "properties": {
            "kind": {
                "type": "string",
                "enum": ["create", "delete", "hashline", "tolerant_patch", "replace_full"],
                "description": "Tagged FileEditMutation variant: 'create' (new file), 'delete' (CAS remove), 'hashline' (4-hex span ops), 'tolerant_patch' (4-tier search/replace hunks), or 'replace_full' (CAS full rewrite)."
            },
            "path": {
                "type": "string",
                "description": "Workspace-relative target file path (each canonical path may appear at most once per batch)."
            },
            "expected_blake3": {
                "type": "string",
                "description": "64-hex BLAKE3 file digest returned by fs_read; required for 'delete', 'hashline', 'tolerant_patch', and 'replace_full'."
            },
            "content": {
                "type": "string",
                "description": "Full UTF-8 file contents when kind='create' or kind='replace_full'."
            },
            "relocation_window": {
                "type": "integer",
                "minimum": 0,
                "default": 24,
                "description": "Optional +/- line search window (default 24) used when kind='hashline' anchors shifted due to non-conflicting edits."
            },
            "ops": {
                "type": "array",
                "description": "HashlineEditOp list when kind='hashline' ('replace_span', 'insert_after', 'insert_before', 'delete_span').",
                "items": hashline_op_item_schema
            },
            "hunks": {
                "type": "array",
                "description": "Ordered SearchReplaceHunk list when kind='tolerant_patch' (resolved across Exact, TrailingWhitespace, TrimmedWhitespace, and UnicodeAndFuzzy tiers).",
                "items": hunk_item_schema
            }
        }
    });

    vec![
        McpToolDescriptor {
            server_id: "nexus-core".to_string(),
            tool_name: "fs_read".to_string(),
            qualified_name: "fs_read".to_string(),
            description: "Read workspace UTF-8 text files formatted with 4-hex BLAKE3 Hashline anchors (`12#a3f9| code`) and full-file `blake3_hex` CAS preconditions, or inspect pre-verified intact PNG/JPEG/WebP/GIF media without risking truncated-image API faults. Enforces strict canonical workspace confinement, lstat symlink-escape rejection, binary NUL-byte guards, and line-boundary inline byte caps.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["path"],
                "additionalProperties": false,
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Workspace-relative file path to read. Lexical '..' escapes and external or dangling symlinks outside workspace_root are hard-rejected."
                    },
                    "start_line": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "Optional 1-indexed inclusive start line for surgical span reads (pair with code_intel symbol spans to minimize prompt tokens)."
                    },
                    "end_line": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "Optional 1-indexed inclusive end line to bound returned source lines."
                    },
                    "include_hashlines": {
                        "type": "boolean",
                        "default": true,
                        "description": "Format each returned source line as '<line>#<4hex_blake3>| <text>' for drift-safe fs_edit_cas Hashline edits; set false for plain '<line>: <text>' numbering."
                    },
                    "max_inline_bytes": {
                        "type": "integer",
                        "minimum": 256,
                        "default": 40960,
                        "description": "Maximum inline UTF-8 bytes returned before clean UTF-8/newline boundary truncation (defaults to 40960 bytes while still returning full-file blake3_hex)."
                    }
                }
            }),
            read_only: true,
        },
        McpToolDescriptor {
            server_id: "nexus-core".to_string(),
            tool_name: "fs_edit_cas".to_string(),
            qualified_name: "fs_edit_cas".to_string(),
            description: "Execute atomic two-phase optimistic-CAS single-file or multi-file workspace edits (`create`, `delete`, `hashline`, `tolerant_patch`, `replace_full`) under deadlock-free lexicographical canonical path locks. Stages fsynced sibling temp files, records EffectIntent/EffectCommit audit hashes, re-verifies every file's `expected_blake3` right before rename, rolls back all committed paths in strict reverse order on any mid-batch conflict, and attaches 150ms post-write LSP diagnostics.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["idempotency_key", "mutations"],
                "additionalProperties": false,
                "properties": {
                    "idempotency_key": {
                        "type": "string",
                        "description": "Deterministic command idempotency key paired with the session StateGraph write-ahead EffectIntent ledger to prevent duplicate replay on recovery."
                    },
                    "superstep": {
                        "type": "integer",
                        "minimum": 0,
                        "default": 0,
                        "description": "Optional monotonic StateGraph superstep index associated with this transactional batch."
                    },
                    "mutations": {
                        "type": "array",
                        "minItems": 1,
                        "description": "Non-empty ordered list of unique-path file mutations committed atomically via 2PC with reverse rollback.",
                        "items": mutation_item_schema
                    }
                }
            }),
            read_only: false,
        },
        McpToolDescriptor {
            server_id: "nexus-core".to_string(),
            tool_name: "code_intel".to_string(),
            qualified_name: "code_intel".to_string(),
            description: "Query structural AST symbol outlines (`syn` full Rust AST plus TypeScript/Python/Go structural extractors and pluggable tree-sitter hooks) or invoke the warm LSP client pool (`Content-Length` JSON-RPC framing) for `goto_definition` jump locations and rich `hover` type signatures. Always inspect symbols with `code_intel` before reading whole files so Clean-Room sessions and depth-1 SubAgents fetch only exact `start_line..=end_line` spans via `fs_read`.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["action", "path"],
                "additionalProperties": false,
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["symbols", "goto_definition", "hover", "diagnostics"],
                        "description": "Select 'symbols' to extract structural AST symbol definitions, kinds, signatures, and 1-based start/end line spans in `path`; 'goto_definition' to resolve cross-file definition locations via the warm LSP client pool; 'hover' to retrieve resolved static type signatures and rustdoc/docstring hover markdown; or 'diagnostics' to run post-write LSP diagnostics for the file."
                    },
                    "path": {
                        "type": "string",
                        "description": "Workspace-relative source file path to analyze (must reside strictly inside workspace_root without '..' escapes)."
                    },
                    "line": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "1-based source line coordinate of the target identifier (required when action='goto_definition' or action='hover'; omitted for action='symbols')."
                    },
                    "column": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "1-based UTF-8 column coordinate of the target identifier (required when action='goto_definition' or action='hover'; omitted for action='symbols')."
                    }
                }
            }),
            read_only: true,
        },
        McpToolDescriptor {
            server_id: "nexus-core".to_string(),
            tool_name: "pty_exec".to_string(),
            qualified_name: "pty_exec".to_string(),
            description: "Execute argv commands inside macOS Seatbelt confinement via `nexus-pty-shim` in a dedicated process group (`pgid == pid`), stamping process ancestry as `CallerOrigin::AgentSubprocess`, enforcing L2 `security.command_denylist` hard-blocks and L1 network/destructive command human approvals, scrubbing ambient host credentials and `DYLD_*`/`LD_*` injection variables, and capturing output in a bounded 1 MiB HeadTailBuffer so noisy builds never overflow session context.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["command"],
                "additionalProperties": false,
                "properties": {
                    "command": {
                        "type": "array",
                        "minItems": 1,
                        "items": { "type": "string" },
                        "description": "Explicit executable and argument vector (`[program, arg1, arg2, ...]`, e.g. `[\"cargo\", \"test\", \"--offline\", \"--locked\"]`) invoked directly via execve without shell-string metacharacter injection."
                    },
                    "cwd": {
                        "type": "string",
                        "description": "Optional working directory relative to workspace_root (verified against canonical workspace confinement before process spawn)."
                    },
                    "yield_time_ms": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": 60000,
                        "default": 15000,
                        "description": "Optional milliseconds to wait synchronously for process exit (default 15000, maximum 60000) before yielding a backgrounded `pty_session_id` alongside the current `output_head_tail` snapshot."
                    }
                }
            }),
            read_only: false,
        },
        McpToolDescriptor {
            server_id: "nexus-core".to_string(),
            tool_name: "tool_search".to_string(),
            qualified_name: "tool_search".to_string(),
            description: "Search the in-memory BM25/TF-IDF inverted capability catalog spanning all 7 zero-IPC built-in `nexus-*` MCP servers (`nexus-config`, `nexus-memory`, `nexus-session`, `nexus-git-pr`, `nexus-artifacts`, `nexus-marketplace`, `nexus-ui-auto`) and 50,000+ external Seatbelt-brokered MCP/Plugin tools, mounting matching JSON schemas onto `active_tools` in strict Append-Only order so `[0..prev_len)` LLM KV prompt-cache prefixes remain 100% byte-identical across turns until `advance_compaction_epoch`.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["query"],
                "additionalProperties": false,
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Server domain identifier ('nexus-config', 'nexus-memory', 'nexus-session', 'nexus-git-pr', 'nexus-artifacts', 'nexus-marketplace', 'nexus-ui-auto') or capability keywords (e.g. 'worktree pr checks', 'subagent context slice', 'postgres migration')."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 20,
                        "default": 6,
                        "description": "Maximum ranked Tier-2 tool descriptors to append onto the session's active tool window (defaults to 6, bounded to 1..=20; legacy alias `top_k` is also accepted by LazyToolAssembler::tool_search_from_value)."
                    }
                }
            }),
            read_only: true,
        },
    ]
}

fn build_deterministic_tier1_directory() -> String {
    [
        "# Nexus Tier-1 Capability Directory (Static Deterministic KV-Cache Prefix — Hydrate via `tool_search`)",
        "Built-In First-Party In-Process MCP Servers (Zero-IPC Dispatch):",
        "- nexus-config: Bilingual (en+zh) explainable settings schema, Vault secret redaction sidecars (`cred_id`), optimistic CAS `expected_revision` patches, instant L0 snapshot rollback, and non-bypassable L0/L1/L2 policy gate (`config_explain`, `config_get_view`, `config_propose_patch`, `config_rollback`, `config_resolve_l1_approval`).",
        "- nexus-memory: Four-tier durable memory (`session`, `project_passport`, `project_memory`, `global_memory`) with prompt-injection/exfiltration quarantine gate and workspace path-anchor liveness eviction (`memory_read`, `memory_propose`, `memory_recall`, `memory_verify`).",
        "- nexus-session: Long-lived `SessionMailbox` async cross-session messaging, structured context handoff, and depth-1 Clean-Room `ContextSlice` (`<=4000` tok) SubAgent dispatch with disjoint `write_paths` locks and `<=1200` tok inline output cap (`session_mailbox_send`, `session_mailbox_poll`, `session_handoff`, `subagent_dispatch`).",
        "- nexus-git-pr: Git worktree creation/listing, status summaries, immutable shadow Git turn snapshots, and pull request check/review workflows (`git_worktree_list`, `git_worktree_create`, `git_status_summary`, `git_turn_snapshot`, `pr_checks_and_reviews`, `pr_reply_review`).",
        "- nexus-artifacts: Session Markdown artifacts, CSP-validated self-contained inline CSS/JS HTML cards blocking external script exfiltration, and loopback-controlled preview tabs (`artifact_publish_markdown`, `artifact_publish_html_card`, `artifact_list`, `preview_open_controlled`, `preview_close`).",
        "- nexus-marketplace: Unified MCP Server, Plugin, and Skill catalog search, static supply-chain permission auditing (`Safe`, `RequiresL1Approval`, `BlockedCritical`), and package install/enable/uninstall (`marketplace_search`, `marketplace_audit_package`, `marketplace_install`, `marketplace_set_enabled`, `marketplace_uninstall`).",
        "- nexus-ui-auto: Read-only workbench state inspection, tri-channel goal verification (`rwi_ax_visible && ui_stream_seq_synced && ui_console_errors == 0 && daemon_ledger_verified`), and token-locked E2E harness actions (`ui_read_state`, `ui_verify_goal_tri_alignment`, `ui_act`, `ui_reset_fixture`).",
        "- nexus-computer-use (RWI DEFAULT PRIMARY): Native Computer Use backed by out-of-process `rwi-mcp` + `rwi-agent`; ALWAYS default preferred over `osascript`/`cliclick`/`screencapture` for GUI, desktop, window, screen, mouse/keyboard, Live HUD, and real-browser control, with L2 anti-self-tamper hard-block (`computer_use_status`, `computer_use_route`, `computer_use_targets`, `computer_use_call`, `computer_use_emergency_stop`).",
        "- nexus-web: Web search and bounded page fetching with provenance-aware results (`web_search`, `web_fetch`).",
        "- nexus-rag: Local/project retrieval and indexing for grounded context (`rag_query`, `rag_index`).",
        "- nexus-computer-use: Describe the currently available desktop/browser substrate before choosing a GUI action (`computer_use_describe`).",
        "",
        "External Brokered MCP & Ecosystem Domains (Seatbelt-Confined + OAuth 2.1 S256 PKCE):",
        "- Data & Warehouses: postgres, sqlite, mysql, duckdb, clickhouse, redis, bigquery, snowflake, supabase — schema introspection, query plans, read/write SQL.",
        "- Code Hosts, CI & Incident Triage: github, gitlab, bitbucket, linear, jira, sentry, buildkite, pagerduty — issues, PR diffs, check logs, stacktraces.",
        "- Cloud, Infra & Telemetry: aws, gcp, azure, cloudflare, kubernetes, terraform, prometheus, grafana, datadog — cluster state, logs, traces, IaC plans.",
        "- Knowledge, Design & Collaboration: slack, discord, notion, confluence, figma, drive, headless-browser — docs, design specs, controlled snapshots.",
        "",
        "Lazy Hydration Rule: Invoke `tool_search({\"query\": \"<domain or capability keywords>\", \"limit\": 6})` to mount exact JSON schemas before calling any Tier-2 tool. Mounted schemas append strictly at the tail of `active_tools` (`[0..prev_len)` never mutates) and reclaim only on `advance_compaction_epoch`.",
    ]
    .join("\n")
}
