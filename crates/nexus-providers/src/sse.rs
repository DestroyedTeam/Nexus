//! Incremental, UTF-8-safe Server-Sent Events (`text/event-stream`) parser handling arbitrary
//! byte splits across TCP frames, multi-byte UTF-8 codepoint boundaries, `\r\n` / `\n` line endings,
//! `event:` + multi-line `data:` framing, and `[DONE]` termination markers.

use crate::traits::ProviderError;
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use std::collections::VecDeque;
use std::pin::Pin;
use std::task::{Context, Poll};

const MAX_SSE_BYTES: usize = 8 * 1024 * 1024;

/// Decoded Server-Sent Event frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseFrame {
    Event {
        event: Option<String>,
        data: String,
    },
    Done,
}

/// Stateful byte-level incremental SSE parser.
///
/// Buffers raw bytes until a `\n` delimiter arrives so multi-byte UTF-8 sequences split across
/// TCP packets are never decoded prematurely.
#[derive(Debug, Default)]
pub struct SseParser {
    raw_buf: Vec<u8>,
    started: bool,
    current_event: Option<String>,
    data: String,
    ready: VecDeque<SseFrame>,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a raw byte chunk into the parser and enqueues zero or more complete [`SseFrame`]s.
    pub fn feed_bytes(&mut self, chunk: &[u8]) -> Result<(), ProviderError> {
        for segment in chunk.split_inclusive(|byte| *byte == b'\n') {
            if self.raw_buf.len().saturating_add(segment.len()) > MAX_SSE_BYTES {
                return Err(ProviderError::Protocol("SSE line exceeds size limit".into()));
            }
            self.raw_buf.extend_from_slice(segment);
            if !segment.ends_with(b"\n") {
                continue;
            }
            let mut line_bytes = std::mem::take(&mut self.raw_buf);
            // Pop '\n'
            line_bytes.pop();
            // Pop optional '\r'
            if line_bytes.last() == Some(&b'\r') {
                line_bytes.pop();
            }
            self.process_line_bytes(&line_bytes)?;
        }
        Ok(())
    }

    /// Flushes any trailing unterminated line and pending event at EOF.
    pub fn finish_eof(&mut self) -> Result<(), ProviderError> {
        if !self.raw_buf.is_empty() {
            let mut tail = std::mem::take(&mut self.raw_buf);
            if tail.last() == Some(&b'\r') {
                tail.pop();
            }
            self.process_line_bytes(&tail)?;
        }
        self.dispatch_pending_event();
        Ok(())
    }

    pub fn pop_frame(&mut self) -> Option<SseFrame> {
        self.ready.pop_front()
    }

    fn process_line_bytes(&mut self, line_bytes: &[u8]) -> Result<(), ProviderError> {
        let mut line = std::str::from_utf8(line_bytes)
            .map_err(|err| ProviderError::Protocol(format!("invalid UTF-8 in SSE line: {err}")))?;

        if !self.started {
            self.started = true;
            if let Some(stripped) = line.strip_prefix('\u{feff}') {
                line = stripped;
            }
        }

        // Blank line dispatches the accumulated SSE event.
        if line.is_empty() {
            self.dispatch_pending_event();
            return Ok(());
        }

        // Comment / heartbeat line starting with ':'
        if line.starts_with(':') {
            return Ok(());
        }

        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };

        match field {
            "event" => {
                self.current_event = Some(value.to_string());
            }
            "data" => {
                if self.data.len() + value.len() + 1 > MAX_SSE_BYTES {
                    return Err(ProviderError::Protocol("SSE event exceeds size limit".into()));
                }
                self.data.push_str(value);
                self.data.push('\n');
            }
            "id" | "retry" => {}
            _ => {}
        }

        Ok(())
    }

    fn dispatch_pending_event(&mut self) {
        let event = self.current_event.take();
        let mut data = std::mem::take(&mut self.data);
        data.pop(); // SSE joins data fields with LF, excluding the last delimiter.
        if data.trim() == "[DONE]" {
            self.ready.push_back(SseFrame::Done);
        } else if !data.trim().is_empty() {
            self.ready.push_back(SseFrame::Event { event, data });
        }
    }
}

/// Stream adapter turning any `Stream<Item = Result<Bytes, ProviderError>>` into `SseFrame` items.
pub struct SseEventStream<S> {
    inner: Pin<Box<S>>,
    parser: SseParser,
    eof_flushed: bool,
}

impl<S> SseEventStream<S>
where
    S: Stream<Item = Result<Bytes, ProviderError>> + Send,
{
    pub fn new(inner: S) -> Self {
        Self {
            inner: Box::pin(inner),
            parser: SseParser::new(),
            eof_flushed: false,
        }
    }
}

impl<S> Stream for SseEventStream<S>
where
    S: Stream<Item = Result<Bytes, ProviderError>> + Send,
{
    type Item = Result<SseFrame, ProviderError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            if let Some(frame) = self.parser.pop_frame() {
                return Poll::Ready(Some(Ok(frame)));
            }
            if self.eof_flushed {
                return Poll::Ready(None);
            }

            match self.inner.as_mut().poll_next(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Some(Ok(bytes))) => {
                    if let Err(err) = self.parser.feed_bytes(&bytes) {
                        self.eof_flushed = true;
                        return Poll::Ready(Some(Err(err)));
                    }
                }
                Poll::Ready(Some(Err(err))) => {
                    self.eof_flushed = true;
                    return Poll::Ready(Some(Err(err)));
                }
                Poll::Ready(None) => {
                    self.eof_flushed = true;
                    if let Err(err) = self.parser.finish_eof() {
                        return Poll::Ready(Some(Err(err)));
                    }
                }
            }
        }
    }
}

/// Converts a `reqwest::Response` byte stream into an [`SseEventStream`].
pub fn response_into_sse_stream(
    response: reqwest::Response,
) -> SseEventStream<impl Stream<Item = Result<Bytes, ProviderError>> + Send> {
    let byte_stream = response
        .bytes_stream()
        .map(|res| res.map_err(|err| ProviderError::Transport(err.to_string())));
    SseEventStream::new(byte_stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_single_byte_splits_across_multibyte_utf8_and_crlf() {
        let payload = "\u{feff}: keepalive\r\nevent: content_block_delta\r\ndata: {\"text\":\"你好🚀世界\"}\r\n\r\ndata: line1\ndata: line2\n\ndata: [DONE]\r\n\r\n";
        let mut parser = SseParser::new();
        for &byte in payload.as_bytes() {
            parser.feed_bytes(&[byte]).unwrap();
        }
        parser.finish_eof().unwrap();

        assert_eq!(
            parser.pop_frame(),
            Some(SseFrame::Event {
                event: Some("content_block_delta".into()),
                data: "{\"text\":\"你好🚀世界\"}".into(),
            })
        );
        assert_eq!(
            parser.pop_frame(),
            Some(SseFrame::Event {
                event: None,
                data: "line1\nline2".into(),
            })
        );
        assert_eq!(parser.pop_frame(), Some(SseFrame::Done));
        assert_eq!(parser.pop_frame(), None);
    }
}
