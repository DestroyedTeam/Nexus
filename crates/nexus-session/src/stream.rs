//! Dual-layer hot event stream:
//! - Bounded `16 MiB` in-memory `HotStreamRingBuffer` (`stream_seq`: `TokenDelta` & `PtyStream`, zero disk `fsync`)
//! - Backend `vt100` (`0.16`) shadow terminal screen for instant late-attach terminal state recovery

use bytes::Bytes;
use nexus_protocol::{FrameTag, WireFrame};
use std::collections::{BTreeMap, VecDeque};

pub const DEFAULT_HOT_RING_BYTES: usize = 16 * 1024 * 1024; // 16 MiB per session

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotStreamChunk {
    pub stream_seq: u64,
    pub tag: FrameTag,
    pub channel_id: u32,
    pub payload: Bytes,
}

impl HotStreamChunk {
    pub fn to_wire_frame(&self) -> WireFrame {
        WireFrame {
            tag: self.tag,
            channel_id: self.channel_id,
            payload: self.payload.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct HotStreamCatchUp {
    pub chunks: Vec<HotStreamChunk>,
    pub evicted_gap: bool,
    pub earliest_retained_seq: Option<u64>,
    pub last_stream_seq: u64,
    /// Deprecated channel-0 composite snapshot; always `None` now that per-PTY snapshots
    /// are emitted on their own `pty_id` channels via `chunks` and `pty_vt_snapshots`.
    pub vt_ansi_snapshot: Option<Vec<u8>>,
    /// Per-PTY (`channel_id > 0`) isolated `vt100` ANSI snapshots for late-attach recovery.
    pub pty_vt_snapshots: BTreeMap<u32, Vec<u8>>,
}

pub struct HotStreamRingBuffer {
    max_bytes: usize,
    used_bytes: usize,
    last_stream_seq: u64,
    ring: VecDeque<HotStreamChunk>,
}

impl Default for HotStreamRingBuffer {
    fn default() -> Self {
        Self::with_capacity_bytes(DEFAULT_HOT_RING_BYTES)
    }
}

impl HotStreamRingBuffer {
    pub fn with_capacity_bytes(max_bytes: usize) -> Self {
        Self {
            max_bytes: max_bytes.max(1024),
            used_bytes: 0,
            last_stream_seq: 0,
            ring: VecDeque::new(),
        }
    }

    pub fn last_stream_seq(&self) -> u64 {
        self.last_stream_seq
    }

    pub fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    pub fn len(&self) -> usize {
        self.ring.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ring.is_empty()
    }

    /// Appends a hot stream chunk (`TokenDelta` or `PtyStream`), evicting oldest entries
    /// once total payload bytes exceed `max_bytes` (16 MiB).
    pub fn push(&mut self, tag: FrameTag, channel_id: u32, payload: Bytes) -> HotStreamChunk {
        self.last_stream_seq += 1;
        let seq = self.last_stream_seq;
        let item_len = payload.len();

        // If a single frame exceeds max_bytes, clear ring and store truncated/single frame up to cap
        if item_len >= self.max_bytes {
            self.ring.clear();
            let capped = payload.slice(0..self.max_bytes);
            self.used_bytes = capped.len();
            let chunk = HotStreamChunk {
                stream_seq: seq,
                tag,
                channel_id,
                payload: capped,
            };
            self.ring.push_back(chunk.clone());
            return chunk;
        }

        while self.used_bytes + item_len > self.max_bytes {
            if let Some(evicted) = self.ring.pop_front() {
                self.used_bytes = self.used_bytes.saturating_sub(evicted.payload.len());
            } else {
                self.used_bytes = 0;
                break;
            }
        }

        self.used_bytes += item_len;
        let chunk = HotStreamChunk {
            stream_seq: seq,
            tag,
            channel_id,
            payload,
        };
        self.ring.push_back(chunk.clone());
        chunk
    }

    pub fn slices_after(&self, after_stream_seq: u64) -> (Vec<HotStreamChunk>, bool, Option<u64>) {
        let earliest = self.ring.front().map(|c| c.stream_seq);
        let evicted_gap = match earliest {
            Some(first_seq) => after_stream_seq + 1 < first_seq,
            None => self.last_stream_seq > after_stream_seq,
        };
        let chunks = self
            .ring
            .iter()
            .filter(|c| c.stream_seq > after_stream_seq)
            .cloned()
            .collect();
        (chunks, evicted_gap, earliest)
    }
}

/// Backend `vt100` (`80x24` resizable) shadow screen mirroring live PTY ANSI state.
pub struct VtShadowScreen {
    parser: vt100::Parser,
    has_activity: bool,
}

impl Default for VtShadowScreen {
    fn default() -> Self {
        Self::new(24, 80)
    }
}

impl VtShadowScreen {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self {
            parser: vt100::Parser::new(rows.max(1), cols.max(1), 0),
            has_activity: false,
        }
    }

    pub fn feed_pty_bytes(&mut self, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.has_activity = true;
            self.parser.process(bytes);
        }
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.parser.screen_mut().set_size(rows.max(1), cols.max(1));
    }

    pub fn size(&self) -> (u16, u16) {
        self.parser.screen().size()
    }

    pub fn plain_contents(&self) -> String {
        self.parser.screen().contents()
    }

    pub fn cursor_position(&self) -> (u16, u16) {
        self.parser.screen().cursor_position()
    }

    /// Exports compact ANSI escape sequence repainting the exact current terminal grid, colors, and cursor.
    pub fn formatted_ansi_snapshot(&self) -> Option<Vec<u8>> {
        self.has_activity
            .then(|| self.parser.screen().state_formatted())
    }
}
