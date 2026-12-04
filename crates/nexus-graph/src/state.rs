//! Pure `MIT OR Apache-2.0` chunked `Arc` Copy-on-Write sequence (`CowSequence<T>`)
//! and `GraphState` supporting `O(1)`-style structural sharing across Superstep Checkpoints
//! and Time-Travel forks (replacing `MPL-2.0` `im`).

use crate::GraphError;
use nexus_storage::{CheckpointRecord, SqliteStorage};
use nexus_types::{ApprovalRequest, BenchmarkMetrics, EffectId, GraphNodeStatus, SessionId};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Instant;
use ulid::Ulid;

const CHUNK_WIDTH: usize = 32;

/// Persistent chunked Copy-on-Write vector with `Arc` structural sharing.
/// Historical full chunks (`Arc<[T; 32]>`) are never copied on `push` or `clone`.
#[derive(Debug, Clone)]
pub struct CowSequence<T> {
    frozen_chunks: Arc<Vec<Arc<[T]>>>,
    tail: Arc<Vec<T>>,
    len: usize,
}

impl<T: Clone> Default for CowSequence<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone> CowSequence<T> {
    pub fn new() -> Self {
        Self {
            frozen_chunks: Arc::new(Vec::new()),
            tail: Arc::new(Vec::new()),
            len: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Appends an item while sharing all frozen chunks by `Arc` pointer.
    pub fn push(&mut self, item: T) {
        let tail_mut = Arc::make_mut(&mut self.tail);
        tail_mut.push(item);
        self.len += 1;
        if tail_mut.len() >= CHUNK_WIDTH {
            let full_slice: Arc<[T]> = Arc::from(std::mem::take(tail_mut).into_boxed_slice());
            Arc::make_mut(&mut self.frozen_chunks).push(full_slice);
        }
    }

    pub fn to_vec(&self) -> Vec<T> {
        let mut out = Vec::with_capacity(self.len);
        for chunk in self.frozen_chunks.iter() {
            out.extend_from_slice(chunk);
        }
        out.extend_from_slice(&self.tail);
        out
    }

    pub fn from_vec(items: Vec<T>) -> Self {
        let mut seq = Self::new();
        for item in items {
            seq.push(item);
        }
        seq
    }

    pub fn shared_frozen_chunk_count(&self) -> usize {
        self.frozen_chunks.len()
    }
}

impl<T: Clone + PartialEq> PartialEq for CowSequence<T> {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.to_vec() == other.to_vec()
    }
}

impl<T: Clone + Eq> Eq for CowSequence<T> {}

impl<T: Clone + Serialize> Serialize for CowSequence<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_vec().serialize(serializer)
    }
}

impl<'de, T: Clone + Deserialize<'de>> Deserialize<'de> for CowSequence<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let vec = Vec::<T>::deserialize(deserializer)?;
        Ok(Self::from_vec(vec))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GraphTurnItem {
    UserPrompt {
        prompt: String,
    },
    ReasonThought {
        summary: String,
    },
    EffectScheduled {
        effect_id: EffectId,
        tool_name: String,
        idempotency_key: String,
    },
    EffectCompleted {
        effect_id: EffectId,
        succeeded: bool,
        goal_verified: bool,
        summary: String,
        outcome_blob_hash: Option<String>,
    },
    SubgraphMerged {
        subgraph_kind: String,
        summary: String,
    },
    AssistantResponse {
        content: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphState {
    pub session_id: SessionId,
    pub superstep: u64,
    pub state_rev: u64,
    pub active_node: String,
    pub status: GraphNodeStatus,
    pub items: CowSequence<GraphTurnItem>,
    #[serde(
        serialize_with = "serialize_arc_vec",
        deserialize_with = "deserialize_arc_vec"
    )]
    pub pinned_constraints: Arc<Vec<String>>,
    pub pending_approval: Option<ApprovalRequest>,
    pub last_checkpoint_id: Option<String>,
    pub metrics: BenchmarkMetrics,
}

impl GraphState {
    pub fn new(session_id: SessionId, pinned_constraints: Vec<String>) -> Self {
        Self {
            session_id,
            superstep: 0,
            state_rev: 1,
            active_node: "reason".to_string(),
            status: GraphNodeStatus::Pending,
            items: CowSequence::new(),
            pinned_constraints: Arc::new(pinned_constraints),
            pending_approval: None,
            last_checkpoint_id: None,
            metrics: BenchmarkMetrics::default(),
        }
    }

    /// Saves an immutable Superstep Checkpoint into SQLite WAL ledger.
    pub async fn save_checkpoint(
        &mut self,
        storage: &SqliteStorage,
        now_ms: i64,
    ) -> Result<CheckpointRecord, GraphError> {
        let checkpoint_id = format!("chk_{}", Ulid::new());
        let state_json = serde_json::to_string(self)?;
        let rec = CheckpointRecord {
            checkpoint_id: checkpoint_id.clone(),
            session_id: self.session_id.clone(),
            superstep: self.superstep,
            parent_checkpoint_id: self.last_checkpoint_id.clone(),
            state_rev: self.state_rev,
            state_json,
            created_at_ms: now_ms,
        };
        storage.save_checkpoint(&rec).await?;
        self.last_checkpoint_id = Some(checkpoint_id);
        Ok(rec)
    }

    /// Restores or forks (`Time-Travel Fork` when `fork_session_id` is `Some`) from any historical
    /// Superstep Checkpoint in `< 50 ms`, recording `checkpoint_restore_us` telemetry (`GT-04`).
    pub fn restore_or_fork(
        storage: &SqliteStorage,
        checkpoint_id: &str,
        fork_session_id: Option<SessionId>,
    ) -> Result<Self, GraphError> {
        let started = Instant::now();
        let rec = storage
            .get_checkpoint(checkpoint_id)?
            .ok_or_else(|| GraphError::CheckpointNotFound(checkpoint_id.to_string()))?;
        let mut state: GraphState = serde_json::from_str(&rec.state_json)?;
        if let Some(new_sid) = fork_session_id {
            state.session_id = new_sid;
            state.state_rev = 1;
            state.pending_approval = None;
            state.status = GraphNodeStatus::Pending;
        }
        state.last_checkpoint_id = Some(rec.checkpoint_id);
        state.metrics.checkpoint_restore_us = started.elapsed().as_micros() as u64;
        Ok(state)
    }
}

fn serialize_arc_vec<S: serde::Serializer>(
    val: &Arc<Vec<String>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    val.as_slice().serialize(serializer)
}

fn deserialize_arc_vec<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Arc<Vec<String>>, D::Error> {
    let vec = Vec::<String>::deserialize(deserializer)?;
    Ok(Arc::new(vec))
}
