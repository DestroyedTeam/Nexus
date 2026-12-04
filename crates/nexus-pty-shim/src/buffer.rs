//! Bounded `1 MiB` (`512 KiB` head + `512 KiB` tail) PTY output buffer preventing OOM
//! on noisy compiler/log bursts while preserving initial context and final exit diagnostics.

use std::collections::VecDeque;

pub const DEFAULT_HEAD_TAIL_CAPACITY: usize = 1024 * 1024; // 1 MiB total

#[derive(Debug, Clone)]
pub struct HeadTailBuffer {
    head_cap: usize,
    tail_cap: usize,
    head: Vec<u8>,
    tail: VecDeque<u8>,
    total_bytes_pushed: u64,
}

impl Default for HeadTailBuffer {
    fn default() -> Self {
        Self::with_capacity(DEFAULT_HEAD_TAIL_CAPACITY)
    }
}

impl HeadTailBuffer {
    pub fn with_capacity(total_cap: usize) -> Self {
        let clamped = total_cap.max(64);
        let head_cap = clamped / 2;
        let tail_cap = clamped - head_cap;
        Self {
            head_cap,
            tail_cap,
            head: Vec::with_capacity(head_cap.min(8192)),
            tail: VecDeque::with_capacity(tail_cap.min(8192)),
            total_bytes_pushed: 0,
        }
    }

    pub fn push(&mut self, chunk: &[u8]) {
        if chunk.is_empty() {
            return;
        }
        self.total_bytes_pushed = self.total_bytes_pushed.saturating_add(chunk.len() as u64);

        let head_remaining = self.head_cap.saturating_sub(self.head.len());
        let to_head = head_remaining.min(chunk.len());
        if to_head > 0 {
            self.head.extend_from_slice(&chunk[..to_head]);
        }

        let rest = &chunk[to_head..];
        if rest.is_empty() {
            return;
        }
        if rest.len() >= self.tail_cap {
            self.tail.clear();
            let start = rest.len() - self.tail_cap;
            self.tail.extend(rest[start..].iter().copied());
        } else {
            let overflow = (self.tail.len() + rest.len()).saturating_sub(self.tail_cap);
            for _ in 0..overflow {
                self.tail.pop_front();
            }
            self.tail.extend(rest.iter().copied());
        }
    }

    pub fn total_bytes_pushed(&self) -> u64 {
        self.total_bytes_pushed
    }

    pub fn stored_bytes(&self) -> usize {
        self.head.len() + self.tail.len()
    }

    pub fn omitted_bytes(&self) -> u64 {
        self.total_bytes_pushed
            .saturating_sub(self.stored_bytes() as u64)
    }

    /// Reconstructs raw captured bytes with an explicit truncation marker if middle bytes were dropped.
    pub fn snapshot_bytes(&self) -> Vec<u8> {
        let omitted = self.omitted_bytes();
        if omitted == 0 {
            let mut out = Vec::with_capacity(self.head.len() + self.tail.len());
            out.extend_from_slice(&self.head);
            let (s1, s2) = self.tail.as_slices();
            out.extend_from_slice(s1);
            out.extend_from_slice(s2);
            return out;
        }
        let marker = format!(
            "\r\n[... {omitted} bytes omitted by Nexus 1MiB HeadTailBuffer ...]\r\n"
        );
        let mut out = Vec::with_capacity(self.head.len() + marker.len() + self.tail.len());
        out.extend_from_slice(&self.head);
        out.extend_from_slice(marker.as_bytes());
        let (s1, s2) = self.tail.as_slices();
        out.extend_from_slice(s1);
        out.extend_from_slice(s2);
        out
    }

    pub fn snapshot_lossy_utf8(&self) -> String {
        String::from_utf8_lossy(&self.snapshot_bytes()).into_owned()
    }
}
