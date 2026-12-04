//! `nexus-session`: Long-lived `SessionMailbox` async delegation and Clean-Room `ContextSlice`
//! SubAgent dispatch enforcing `max_subagent_depth = 1`, `<= 4,000` input token slice cap,
//! zero parent history inheritance, disjoint `write_paths` locking, and `<= 1,200` token inline result cap.

use crate::error::{McpError, now_epoch_ms};
use crate::router::{InProcessMcpServer, McpCallContext, McpToolDescriptor};
use async_trait::async_trait;
use nexus_types::{
    ContextSlice, FileSpanRef, MailboxMessageId, ModelRole, SessionId, SubAgentRequest,
    SubAgentResult, SubAgentRunId,
};
use parking_lot::Mutex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const MAX_SUBAGENT_DEPTH: u8 = 1;
pub const MAX_CONTEXT_SLICE_TOKENS: u32 = 4_000;
pub const MAX_INLINE_RESULT_TOKENS: usize = 1_200;

/// Deterministic ~4-bytes-per-token estimator used across context slices, results, and tool schemas.
pub fn estimate_json_tokens(val: &Value) -> usize {
    let serialized = serde_json::to_string(val).unwrap_or_default();
    serialized.len().div_ceil(4)
}

pub fn estimate_str_tokens(text: &str) -> usize {
    text.len().div_ceil(4)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionMailboxMessage {
    pub message_id: MailboxMessageId,
    pub from_session_id: SessionId,
    pub to_session_id: SessionId,
    pub topic: String,
    pub payload: Value,
    pub reply_to: Option<MailboxMessageId>,
    pub created_at_ms: i64,
    pub delivered: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionHandoffRecord {
    pub from_session_id: SessionId,
    pub to_session_id: SessionId,
    pub summary: String,
    pub explicit_facts: Vec<String>,
    pub file_refs: Vec<FileSpanRef>,
    pub mailbox_message_id: MailboxMessageId,
    pub created_at_ms: i64,
}

/// Pluggable backend trait for `nexusd` (`T1`) M2 session graph & subagent runner wiring.
#[async_trait]
pub trait SessionMcpBackend: Send + Sync {
    async fn send_mailbox(&self, msg: SessionMailboxMessage) -> Result<(), McpError>;
    async fn poll_mailbox(
        &self,
        session_id: &SessionId,
        ack: bool,
    ) -> Result<Vec<SessionMailboxMessage>, McpError>;
    async fn record_handoff(&self, handoff: SessionHandoffRecord) -> Result<(), McpError>;
    async fn execute_clean_room_subagent(
        &self,
        request: SubAgentRequest,
    ) -> Result<SubAgentResult, McpError>;
    async fn store_artifact_blob(&self, blob_id: &str, payload: &str) -> Result<(), McpError>;
    async fn read_artifact_blob(&self, blob_id: &str) -> Result<Option<String>, McpError>;
}

type CustomSubAgentExecutor =
    Arc<dyn Fn(SubAgentRequest) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<SubAgentResult, McpError>> + Send>> + Send + Sync>;

#[derive(Default)]
pub struct InMemorySessionBackend {
    mailboxes: Mutex<BTreeMap<SessionId, Vec<SessionMailboxMessage>>>,
    handoffs: Mutex<Vec<SessionHandoffRecord>>,
    dispatched_requests: Mutex<Vec<SubAgentRequest>>,
    artifact_blobs: Mutex<BTreeMap<String, String>>,
    custom_executor: Mutex<Option<CustomSubAgentExecutor>>,
}

impl InMemorySessionBackend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_custom_executor(executor: CustomSubAgentExecutor) -> Self {
        let me = Self::new();
        *me.custom_executor.lock() = Some(executor);
        me
    }

    pub fn dispatched_requests(&self) -> Vec<SubAgentRequest> {
        self.dispatched_requests.lock().clone()
    }

    pub fn blob_snapshot(&self, blob_id: &str) -> Option<String> {
        self.artifact_blobs.lock().get(blob_id).cloned()
    }
}

#[async_trait]
impl SessionMcpBackend for InMemorySessionBackend {
    async fn send_mailbox(&self, msg: SessionMailboxMessage) -> Result<(), McpError> {
        self.mailboxes
            .lock()
            .entry(msg.to_session_id.clone())
            .or_default()
            .push(msg);
        Ok(())
    }

    async fn poll_mailbox(
        &self,
        session_id: &SessionId,
        ack: bool,
    ) -> Result<Vec<SessionMailboxMessage>, McpError> {
        let mut guard = self.mailboxes.lock();
        let Some(queue) = guard.get_mut(session_id) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for msg in queue.iter_mut() {
            if !msg.delivered {
                out.push(msg.clone());
                if ack {
                    msg.delivered = true;
                }
            }
        }
        Ok(out)
    }

    async fn record_handoff(&self, handoff: SessionHandoffRecord) -> Result<(), McpError> {
        self.handoffs.lock().push(handoff);
        Ok(())
    }

    async fn execute_clean_room_subagent(
        &self,
        request: SubAgentRequest,
    ) -> Result<SubAgentResult, McpError> {
        self.dispatched_requests.lock().push(request.clone());
        let custom = self.custom_executor.lock().clone();
        if let Some(exec) = custom {
            return exec(request).await;
        }
        let est_in = estimate_context_slice_tokens(&request.context_slice) as u64;
        Ok(SubAgentResult {
            run_id: request.run_id,
            succeeded: true,
            structured_output: json!({
                "status": "completed",
                "objective": request.context_slice.objective,
                "inherited_parent_history": false,
                "write_paths": request.write_paths,
            }),
            artifact_blobs: Vec::new(),
            input_tokens: est_in,
            output_tokens: 48,
            duration_ms: 5,
        })
    }

    async fn store_artifact_blob(&self, blob_id: &str, payload: &str) -> Result<(), McpError> {
        self.artifact_blobs
            .lock()
            .insert(blob_id.to_string(), payload.to_string());
        Ok(())
    }

    async fn read_artifact_blob(&self, blob_id: &str) -> Result<Option<String>, McpError> {
        Ok(self.artifact_blobs.lock().get(blob_id).cloned())
    }
}

pub struct NexusSessionServer {
    backend: Arc<dyn SessionMcpBackend>,
    active_write_locks: Arc<Mutex<BTreeMap<String, SubAgentRunId>>>,
}

impl Default for NexusSessionServer {
    fn default() -> Self {
        Self::new(Arc::new(InMemorySessionBackend::new()))
    }
}

impl NexusSessionServer {
    pub fn new(backend: Arc<dyn SessionMcpBackend>) -> Self {
        Self {
            backend,
            active_write_locks: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    pub fn backend(&self) -> &Arc<dyn SessionMcpBackend> {
        &self.backend
    }

    async fn handle_mailbox_send(&self, ctx: &McpCallContext, args: Value) -> Result<Value, McpError> {
        #[derive(Deserialize)]
        struct SendArgs {
            to_session_id: SessionId,
            topic: String,
            payload: Value,
            #[serde(default)]
            reply_to: Option<MailboxMessageId>,
        }

        let parsed: SendArgs =
            serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                tool_name: "session_mailbox_send".to_string(),
                message: e.to_string(),
            })?;

        let message_id = MailboxMessageId::new();
        let msg = SessionMailboxMessage {
            message_id: message_id.clone(),
            from_session_id: ctx.session_id.clone(),
            to_session_id: parsed.to_session_id,
            topic: parsed.topic,
            payload: parsed.payload,
            reply_to: parsed.reply_to,
            created_at_ms: now_epoch_ms(),
            delivered: false,
        };
        self.backend.send_mailbox(msg).await?;
        Ok(json!({
            "message_id": message_id,
            "queued": true,
        }))
    }

    async fn handle_mailbox_poll(&self, ctx: &McpCallContext, args: Value) -> Result<Value, McpError> {
        #[derive(Deserialize, Default)]
        struct PollArgs {
            #[serde(default = "default_true")]
            ack: bool,
        }
        fn default_true() -> bool {
            true
        }

        let parsed: PollArgs =
            serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                tool_name: "session_mailbox_poll".to_string(),
                message: e.to_string(),
            })?;

        let messages = self.backend.poll_mailbox(&ctx.session_id, parsed.ack).await?;
        Ok(json!({
            "session_id": ctx.session_id,
            "messages": messages,
        }))
    }

    async fn handle_handoff(&self, ctx: &McpCallContext, args: Value) -> Result<Value, McpError> {
        #[derive(Deserialize)]
        struct HandoffArgs {
            to_session_id: SessionId,
            summary: String,
            #[serde(default)]
            explicit_facts: Vec<String>,
            #[serde(default)]
            file_refs: Vec<FileSpanRef>,
        }

        let parsed: HandoffArgs =
            serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                tool_name: "session_handoff".to_string(),
                message: e.to_string(),
            })?;

        let message_id = MailboxMessageId::new();
        let now = now_epoch_ms();
        let record = SessionHandoffRecord {
            from_session_id: ctx.session_id.clone(),
            to_session_id: parsed.to_session_id.clone(),
            summary: parsed.summary.clone(),
            explicit_facts: parsed.explicit_facts.clone(),
            file_refs: parsed.file_refs.clone(),
            mailbox_message_id: message_id.clone(),
            created_at_ms: now,
        };
        self.backend.record_handoff(record.clone()).await?;
        self.backend
            .send_mailbox(SessionMailboxMessage {
                message_id: message_id.clone(),
                from_session_id: ctx.session_id.clone(),
                to_session_id: parsed.to_session_id,
                topic: "session.handoff".to_string(),
                payload: serde_json::to_value(&record)?,
                reply_to: None,
                created_at_ms: now,
                delivered: false,
            })
            .await?;

        Ok(json!({
            "status": "handed_off",
            "mailbox_message_id": message_id,
        }))
    }

    async fn handle_subagent_dispatch(
        &self,
        ctx: &McpCallContext,
        args: Value,
    ) -> Result<Value, McpError> {
        // 1. Enforce max_subagent_depth = 1 (ctx.subagent_depth MUST be 0).
        if ctx.subagent_depth >= MAX_SUBAGENT_DEPTH {
            return Err(McpError::SubAgentDepthExceeded {
                current_depth: ctx.subagent_depth,
                max_depth: MAX_SUBAGENT_DEPTH,
            });
        }

        // 2. Reject any attempt to smuggle parent transcript / implicit history inheritance.
        if let Some(obj) = args.as_object()
            && (obj.get("inherit_parent_history").and_then(Value::as_bool) == Some(true)
                || obj.contains_key("parent_transcript")
                || obj.contains_key("parent_messages"))
        {
            return Err(McpError::InvalidArguments {
                tool_name: "subagent_dispatch".to_string(),
                message: "clean-room subagent_dispatch forbids parent transcript inheritance"
                    .to_string(),
            });
        }

        #[derive(Deserialize)]
        struct DispatchArgs {
            role: ModelRole,
            context_slice: ContextSlice,
            #[serde(default)]
            allowed_tools: Vec<String>,
            #[serde(default)]
            write_paths: Vec<String>,
            #[serde(default = "default_token_budget")]
            token_budget: u32,
            #[serde(default = "default_timeout_ms")]
            timeout_ms: u64,
            #[serde(default)]
            output_schema: Option<Value>,
        }
        fn default_token_budget() -> u32 {
            16_000
        }
        fn default_timeout_ms() -> u64 {
            60_000
        }

        let parsed: DispatchArgs =
            serde_json::from_value(args).map_err(|e| McpError::InvalidArguments {
                tool_name: "subagent_dispatch".to_string(),
                message: e.to_string(),
            })?;

        // 3. Enforce ContextSlice <= 4,000 tokens (both declared max_input_tokens and actual slice payload).
        if parsed.context_slice.max_input_tokens > MAX_CONTEXT_SLICE_TOKENS {
            return Err(McpError::ContextSliceTooLarge {
                requested_tokens: parsed.context_slice.max_input_tokens,
                max_tokens: MAX_CONTEXT_SLICE_TOKENS,
            });
        }
        let estimated_slice_tokens = estimate_context_slice_tokens(&parsed.context_slice);
        if estimated_slice_tokens > MAX_CONTEXT_SLICE_TOKENS {
            return Err(McpError::ContextSliceTooLarge {
                requested_tokens: estimated_slice_tokens,
                max_tokens: MAX_CONTEXT_SLICE_TOKENS,
            });
        }

        // 4. Lexically normalize write_paths (resolving `.` and `..`, rejecting `..` escapes)
        //    and acquire disjoint write_paths lock across concurrent subagents.
        let mut normalized_paths: Vec<String> = Vec::with_capacity(parsed.write_paths.len());
        for raw in &parsed.write_paths {
            let norm = normalize_write_path(raw)?;
            if !norm.is_empty() && !normalized_paths.contains(&norm) {
                normalized_paths.push(norm);
            }
        }

        let run_id = SubAgentRunId::new();
        let _write_lock_guard =
            WritePathLockGuard::acquire(self.active_write_locks.clone(), &run_id, &normalized_paths)?;

        let request = SubAgentRequest {
            run_id: run_id.clone(),
            parent_session_id: ctx.session_id.clone(),
            role: parsed.role,
            context_slice: parsed.context_slice,
            allowed_tools: parsed.allowed_tools,
            write_paths: normalized_paths,
            token_budget: parsed.token_budget,
            timeout_ms: parsed.timeout_ms,
            output_schema: parsed.output_schema,
        };

        let mut result = self.backend.execute_clean_room_subagent(request).await?;

        // 5. Enforce inline structured_output size <= 1,200 estimated tokens; spill larger payloads to artifact_blobs.
        let serialized_output = serde_json::to_string(&result.structured_output)?;
        let output_est_tokens = serialized_output.len().div_ceil(4);
        if output_est_tokens > MAX_INLINE_RESULT_TOKENS {
            let hash = blake3::hash(serialized_output.as_bytes()).to_hex();
            let blob_id = format!("blob_{}", &hash.as_str()[..24]);
            self.backend
                .store_artifact_blob(&blob_id, &serialized_output)
                .await?;
            result.artifact_blobs.push(blob_id.clone());
            let preview_chars: String = serialized_output.chars().take(600).collect();
            result.structured_output = json!({
                "spilled_to_artifact_blob": blob_id,
                "original_estimated_tokens": output_est_tokens,
                "preview": preview_chars,
            });
        }

        Ok(serde_json::to_value(result)?)
    }
}

struct WritePathLockGuard {
    table: Arc<Mutex<BTreeMap<String, SubAgentRunId>>>,
    locked_paths: Vec<String>,
}

impl WritePathLockGuard {
    fn acquire(
        table: Arc<Mutex<BTreeMap<String, SubAgentRunId>>>,
        run_id: &SubAgentRunId,
        paths: &[String],
    ) -> Result<Self, McpError> {
        if paths.is_empty() {
            return Ok(Self {
                table,
                locked_paths: Vec::new(),
            });
        }
        let mut guard = table.lock();
        let mut conflicts = Vec::new();
        for candidate in paths {
            for existing in guard.keys() {
                if paths_overlap(candidate, existing) && !conflicts.contains(candidate) {
                    conflicts.push(candidate.clone());
                }
            }
        }
        if !conflicts.is_empty() {
            return Err(McpError::WritePathConflict {
                conflicting_paths: conflicts,
            });
        }
        for p in paths {
            guard.insert(p.clone(), run_id.clone());
        }
        Ok(Self {
            table: table.clone(),
            locked_paths: paths.to_vec(),
        })
    }
}

impl Drop for WritePathLockGuard {
    fn drop(&mut self) {
        if !self.locked_paths.is_empty() {
            let mut guard = self.table.lock();
            for p in &self.locked_paths {
                guard.remove(p);
            }
        }
    }
}

/// Lexically normalizes a workspace-relative `write_paths` entry (`a/b/../c.rs` -> `a/c.rs`),
/// rejecting absolute paths, NUL/backslash characters, and `..` traversals escaping the workspace root.
pub fn normalize_write_path(raw: &str) -> Result<String, McpError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(McpError::InvalidArguments {
            tool_name: "subagent_dispatch".to_string(),
            message: "write_paths entries must not be empty".to_string(),
        });
    }
    if trimmed.contains('\0') || trimmed.contains('\\') || trimmed.starts_with('/') {
        return Err(McpError::InvalidArguments {
            tool_name: "subagent_dispatch".to_string(),
            message: format!(
                "write_paths entry '{raw}' must be a clean POSIX workspace-relative path"
            ),
        });
    }

    let mut stack: Vec<&str> = Vec::new();
    for seg in trimmed.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if stack.pop().is_none() {
                    return Err(McpError::InvalidArguments {
                        tool_name: "subagent_dispatch".to_string(),
                        message: format!(
                            "write_paths entry '{raw}' escapes workspace root via '..'"
                        ),
                    });
                }
            }
            normal => stack.push(normal),
        }
    }

    if stack.is_empty() {
        // Explicit "." or "a/.." denotes locking the entire workspace root.
        Ok(".".to_string())
    } else {
        Ok(stack.join("/"))
    }
}

fn paths_overlap(a: &str, b: &str) -> bool {
    a == "."
        || b == "."
        || a == b
        || a.starts_with(&format!("{b}/"))
        || b.starts_with(&format!("{a}/"))
}

fn estimate_context_slice_tokens(slice: &ContextSlice) -> u32 {
    let val = serde_json::to_value(slice).unwrap_or(Value::Null);
    estimate_json_tokens(&val) as u32
}

#[async_trait]
impl InProcessMcpServer for NexusSessionServer {
    fn server_id(&self) -> &str {
        "nexus-session"
    }

    fn domain_summary(&self) -> &str {
        "SessionMailbox async cross-session delegation, structured handoff, and depth-1 Clean-Room ContextSlice SubAgent dispatch."
    }

    fn tools(&self) -> Vec<McpToolDescriptor> {
        vec![
            McpToolDescriptor::new(
                "nexus-session",
                "session_mailbox_send",
                "Send an asynchronous typed message to another long-lived Nexus session mailbox.",
                json!({
                    "type": "object",
                    "required": ["to_session_id", "topic", "payload"],
                    "properties": {
                        "to_session_id": { "type": "string" },
                        "topic": { "type": "string" },
                        "payload": {},
                        "reply_to": { "type": "string" }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-session",
                "session_mailbox_poll",
                "Poll pending inbound mailbox messages for the current session.",
                json!({
                    "type": "object",
                    "properties": {
                        "ack": { "type": "boolean" }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-session",
                "session_handoff",
                "Transfer bounded explicit facts and file span references to a target session.",
                json!({
                    "type": "object",
                    "required": ["to_session_id", "summary"],
                    "properties": {
                        "to_session_id": { "type": "string" },
                        "summary": { "type": "string" },
                        "explicit_facts": { "type": "array", "items": { "type": "string" } },
                        "file_refs": { "type": "array" }
                    }
                }),
                false,
            ),
            McpToolDescriptor::new(
                "nexus-session",
                "subagent_dispatch",
                "Dispatch a depth-1 clean-room SubAgent with zero parent history, <=4000 token ContextSlice, and disjoint write_paths.",
                json!({
                    "type": "object",
                    "required": ["role", "context_slice"],
                    "properties": {
                        "role": { "type": "string", "enum": ["session_primary", "subagent_explore", "subagent_implement", "subagent_review", "background_utility"] },
                        "context_slice": { "type": "object" },
                        "allowed_tools": { "type": "array", "items": { "type": "string" } },
                        "write_paths": { "type": "array", "items": { "type": "string" } },
                        "token_budget": { "type": "integer" },
                        "timeout_ms": { "type": "integer" }
                    }
                }),
                false,
            ),
        ]
    }

    async fn call_tool(
        &self,
        ctx: &McpCallContext,
        tool_name: &str,
        args: Value,
    ) -> Result<Value, McpError> {
        match tool_name {
            "session_mailbox_send" => self.handle_mailbox_send(ctx, args).await,
            "session_mailbox_poll" => self.handle_mailbox_poll(ctx, args).await,
            "session_handoff" => self.handle_handoff(ctx, args).await,
            "subagent_dispatch" => self.handle_subagent_dispatch(ctx, args).await,
            _ => Err(McpError::ToolNotFound {
                server_id: self.server_id().to_string(),
                tool_name: tool_name.to_string(),
            }),
        }
    }
}
