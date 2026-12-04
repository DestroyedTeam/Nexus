//! Wire-frame lane codecs for the 9-byte multiplexed `nexus-protocol` stream.

use bytes::Bytes;
use nexus_protocol::{FrameTag, ProtocolError, SemanticEvent, ServerResponse, WireFrame};
use nexus_types::{BenchmarkMetrics, GraphNodeStatus, ModelRole, SessionId, SubAgentRunId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenLane {
    Assistant,
    Reasoning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenDeltaEvent {
    pub session_id: Option<SessionId>,
    pub stream_seq: u64,
    pub lane: TokenLane,
    pub delta: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtyStreamEvent {
    pub session_id: Option<SessionId>,
    pub channel_id: u32,
    pub stream_seq: u64,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubAgentCapsule {
    pub run_id: SubAgentRunId,
    pub role: ModelRole,
    pub label: String,
    pub progress_pct: u8,
    pub used_tokens: u32,
    pub budget_tokens: u32,
    pub finished: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetrySnapshot {
    pub session_id: Option<SessionId>,
    pub graph_mode: String,
    pub current_node: String,
    pub node_status: GraphNodeStatus,
    pub subagents: Vec<SubAgentCapsule>,
    pub metrics: BenchmarkMetrics,
}

impl Default for TelemetrySnapshot {
    fn default() -> Self {
        Self {
            session_id: None,
            graph_mode: "Fast-Loop".to_string(),
            current_node: "ReasonNode ⇄ ActNode".to_string(),
            node_status: GraphNodeStatus::Pending,
            subagents: Vec::new(),
            metrics: BenchmarkMetrics::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ConnectionStatus {
    Connecting,
    Connected {
        mode: String,
        daemon_boot_id: String,
        daemon_version: String,
        catchup_events: usize,
    },
    Reconnecting {
        attempt: u32,
        reason: String,
    },
    Disconnected {
        reason: String,
    },
}

#[derive(Debug, Clone)]
pub enum ClientStreamItem {
    ConnectionChanged(ConnectionStatus),
    Semantic(SemanticEvent),
    TokenDelta(TokenDeltaEvent),
    PtyOutput(PtyStreamEvent),
    Telemetry(TelemetrySnapshot),
}

#[derive(Debug, Deserialize)]
struct FlexibleTokenWire {
    #[serde(default)]
    session_id: Option<SessionId>,
    #[serde(default)]
    stream_seq: Option<u64>,
    #[serde(default)]
    lane: Option<TokenLane>,
    #[serde(default)]
    reasoning: Option<bool>,
    #[serde(default)]
    delta: Option<String>,
    #[serde(default)]
    text: Option<String>,
}

pub fn encode_control_request(
    channel_id: u32,
    req: &nexus_protocol::ClientRequest,
) -> Result<WireFrame, ProtocolError> {
    let payload = serde_json::to_vec(req)?;
    Ok(WireFrame {
        tag: FrameTag::ControlRpc,
        channel_id,
        payload: Bytes::from(payload),
    })
}

pub fn encode_control_response(
    channel_id: u32,
    resp: &ServerResponse,
) -> Result<WireFrame, ProtocolError> {
    let payload = serde_json::to_vec(resp)?;
    Ok(WireFrame {
        tag: FrameTag::ControlRpc,
        channel_id,
        payload: Bytes::from(payload),
    })
}

pub fn encode_semantic_event(
    channel_id: u32,
    ev: &SemanticEvent,
) -> Result<WireFrame, ProtocolError> {
    let payload = serde_json::to_vec(ev)?;
    Ok(WireFrame {
        tag: FrameTag::SemanticEvent,
        channel_id,
        payload: Bytes::from(payload),
    })
}

pub fn encode_token_delta(
    channel_id: u32,
    ev: &TokenDeltaEvent,
) -> Result<WireFrame, ProtocolError> {
    let payload = serde_json::to_vec(ev)?;
    Ok(WireFrame {
        tag: FrameTag::TokenDelta,
        channel_id,
        payload: Bytes::from(payload),
    })
}

pub fn encode_pty_chunk(channel_id: u32, raw_ansi: impl Into<Bytes>) -> WireFrame {
    WireFrame {
        tag: FrameTag::PtyStream,
        channel_id,
        payload: raw_ansi.into(),
    }
}

pub fn decode_token_delta_frame(
    frame: &WireFrame,
    fallback_session: Option<&SessionId>,
    fallback_seq: u64,
) -> TokenDeltaEvent {
    if let Ok(parsed) = serde_json::from_slice::<FlexibleTokenWire>(&frame.payload)
        && (parsed.delta.is_some() || parsed.text.is_some())
    {
        let lane = parsed.lane.unwrap_or_else(|| {
            if parsed.reasoning.unwrap_or(frame.channel_id == 1) {
                TokenLane::Reasoning
            } else {
                TokenLane::Assistant
            }
        });
        return TokenDeltaEvent {
            session_id: parsed.session_id.or_else(|| fallback_session.cloned()),
            stream_seq: parsed.stream_seq.unwrap_or(fallback_seq),
            lane,
            delta: parsed.delta.or(parsed.text).unwrap_or_default(),
        };
    }

    let lane = if frame.channel_id == 1 {
        TokenLane::Reasoning
    } else {
        TokenLane::Assistant
    };
    TokenDeltaEvent {
        session_id: fallback_session.cloned(),
        stream_seq: fallback_seq,
        lane,
        delta: String::from_utf8_lossy(&frame.payload).into_owned(),
    }
}

pub fn decode_pty_frame(
    frame: &WireFrame,
    fallback_session: Option<&SessionId>,
    fallback_seq: u64,
) -> PtyStreamEvent {
    PtyStreamEvent {
        session_id: fallback_session.cloned(),
        channel_id: frame.channel_id,
        stream_seq: fallback_seq,
        data: frame.payload.to_vec(),
    }
}
