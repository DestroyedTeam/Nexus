//! Multiplexed 9-byte `WireFrame` Unix Domain Socket client for `nexusd` integration & E2E verification.

use crate::NexusdError;
use bytes::{Bytes, BytesMut};
use nexus_protocol::{ClientRequest, FrameTag, ServerResponse, WireFrame};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

pub struct NexusUdsClient {
    stream: UnixStream,
    read_buf: BytesMut,
    next_channel_id: AtomicU32,
    pushed_frames: VecDeque<WireFrame>,
}

impl NexusUdsClient {
    pub async fn connect(socket_path: impl AsRef<Path>) -> Result<Self, NexusdError> {
        let stream = UnixStream::connect(socket_path).await?;
        Ok(Self {
            stream,
            read_buf: BytesMut::with_capacity(8192),
            next_channel_id: AtomicU32::new(1),
            pushed_frames: VecDeque::new(),
        })
    }

    /// Sends a `ControlRpc` `ClientRequest` and awaits its correlated `ServerResponse`
    /// while buffering any interleaved `SemanticEvent` / `TokenDelta` / `PtyStream` frames.
    pub async fn request(&mut self, req: &ClientRequest) -> Result<ServerResponse, NexusdError> {
        let channel_id = self.next_channel_id.fetch_add(1, Ordering::Relaxed);
        let payload = Bytes::from(serde_json::to_vec(req)?);
        let out_frame = WireFrame {
            tag: FrameTag::ControlRpc,
            channel_id,
            payload,
        };
        let encoded = out_frame
            .encode()
            .map_err(|e| NexusdError::Protocol(e.to_string()))?;
        self.stream.write_all(&encoded).await?;
        self.stream.flush().await?;

        loop {
            while let Some(frame) = WireFrame::try_decode(&mut self.read_buf)
                .map_err(|e| NexusdError::Protocol(e.to_string()))?
            {
                if frame.tag == FrameTag::ControlRpc && frame.channel_id == channel_id {
                    return Ok(serde_json::from_slice(&frame.payload)?);
                }
                self.pushed_frames.push_back(frame);
            }

            let n = self.stream.read_buf(&mut self.read_buf).await?;
            if n == 0 {
                return Err(NexusdError::Protocol(
                    "unexpected EOF awaiting ControlRpc response".into(),
                ));
            }
        }
    }

    /// Reads the next server-pushed `SemanticEvent`, `TokenDelta`, or `PtyStream` frame.
    pub async fn next_pushed_frame(&mut self) -> Result<WireFrame, NexusdError> {
        if let Some(buffered) = self.pushed_frames.pop_front() {
            return Ok(buffered);
        }
        loop {
            if let Some(frame) = WireFrame::try_decode(&mut self.read_buf)
                .map_err(|e| NexusdError::Protocol(e.to_string()))?
            {
                return Ok(frame);
            }
            let n = self.stream.read_buf(&mut self.read_buf).await?;
            if n == 0 {
                return Err(NexusdError::Protocol("EOF on pushed stream".into()));
            }
        }
    }
}
