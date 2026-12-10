//! The engine's long answers: archives, logs, events.
//!
//! # Never the whole thing in memory
//!
//! A volume archive is as big as the volume. Everything here hands bytes on
//! as they arrive and keeps nothing; the two parsers ([`Demux`] and
//! [`LineSplitter`]) hold at most one header or one unfinished line.
//!
//! # Idle, not total
//!
//! There is no deadline on a stream as a whole — forty gigabytes
//! legitimately takes a while. What is bounded is *silence*: an engine that
//! sends nothing for [`ARCHIVE_IDLE`] has stopped, and waiting longer only
//! keeps somebody's containers down.

use std::collections::VecDeque;
use std::pin::Pin;
use std::time::Duration;

use hyper::body::{Body, Incoming};
use tokio::io::{AsyncWrite, AsyncWriteExt};

pub use hyper::body::Bytes;

use super::transport::{describe_hyper_error, Driver};
use super::types::EngineEvent;
use super::{EngineError, EngineResult};

/// How long an archive or image stream may say nothing before it is given up.
pub const ARCHIVE_IDLE: Duration = Duration::from_secs(300);

/// A response body, read a piece at a time.
pub struct ByteStream {
    body: Incoming,
    /// Dropping this closes the connection, which is how a half-read archive
    /// is cancelled.
    _driver: Driver,
    idle: Option<Duration>,
    what: String,
    read: u64,
}

impl std::fmt::Debug for ByteStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ByteStream").field("what", &self.what).field("read", &self.read).finish()
    }
}

impl ByteStream {
    pub(crate) fn new(
        body: Incoming,
        driver: Driver,
        idle: Option<Duration>,
        what: impl Into<String>,
    ) -> ByteStream {
        ByteStream { body, _driver: driver, idle, what: what.into(), read: 0 }
    }

    /// The next piece, or `None` when the engine has sent everything.
    ///
    /// An engine that closes the connection early is an **error**, not an
    /// end: a truncated archive that reads as a complete one is the worst
    /// thing this module could produce.
    pub async fn next(&mut self) -> EngineResult<Option<Bytes>> {
        loop {
            let frame = std::future::poll_fn(|cx| Pin::new(&mut self.body).poll_frame(cx));
            let frame = match self.idle {
                Some(limit) => match tokio::time::timeout(limit, frame).await {
                    Ok(frame) => frame,
                    Err(_) => {
                        return Err(EngineError::Timeout { what: self.what.clone(), after: limit })
                    }
                },
                None => frame.await,
            };
            match frame {
                None => return Ok(None),
                Some(Err(e)) => return Err(describe_hyper_error(&self.what, e)),
                Some(Ok(frame)) => {
                    // Trailers are not data; skip them and keep reading.
                    if let Ok(data) = frame.into_data() {
                        if data.is_empty() {
                            continue;
                        }
                        self.read += data.len() as u64;
                        return Ok(Some(data));
                    }
                }
            }
        }
    }

    /// Bytes handed out so far.
    pub fn bytes_read(&self) -> u64 {
        self.read
    }

    /// Write everything that is left into `sink`, and flush it.
    pub async fn copy_to<W: AsyncWrite + Unpin>(&mut self, sink: &mut W) -> EngineResult<u64> {
        let mut written = 0u64;
        while let Some(piece) = self.next().await? {
            sink.write_all(&piece).await.map_err(|e| {
                EngineError::io(format!("writing what arrived while {}", self.what), e)
            })?;
            written += piece.len() as u64;
        }
        sink.flush()
            .await
            .map_err(|e| EngineError::io(format!("writing what arrived while {}", self.what), e))?;
        Ok(written)
    }

    /// Read a *small* answer whole. Refuses to grow past `limit`.
    pub(crate) async fn collect(mut self, limit: usize) -> EngineResult<Vec<u8>> {
        let mut out = Vec::new();
        while let Some(piece) = self.next().await? {
            if out.len() + piece.len() > limit {
                return Err(EngineError::protocol(
                    self.what.clone(),
                    format!("the answer is larger than the {limit} bytes this could sensibly be"),
                ));
            }
            out.extend_from_slice(&piece);
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------
// Logs
// ---------------------------------------------------------------------------

/// Which of the container's streams a piece of log came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogSource {
    Stdout,
    Stderr,
    /// The container has a terminal, so the engine sends one merged stream.
    Terminal,
}

/// A piece of a container's log. Not necessarily a whole line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogChunk {
    pub source: LogSource,
    pub bytes: Vec<u8>,
}

/// Takes apart the engine's multiplexed log format.
///
/// A container without a terminal has its stdout and stderr interleaved in
/// one response as frames: one byte saying which stream, three zero bytes, a
/// big-endian length, then that many bytes. Frames do not line up with reads
/// from the connection, so this keeps the unfinished header between calls.
#[derive(Debug, Default)]
pub struct Demux {
    header: Vec<u8>,
    remaining: usize,
    source: Option<LogSource>,
}

impl Demux {
    pub fn new() -> Demux {
        Demux::default()
    }

    /// Feed bytes as they arrived; get back the payload pieces in order.
    ///
    /// A large frame comes out in as many pieces as it arrived in — nothing
    /// waits for a frame to be complete.
    pub fn feed(&mut self, mut data: &[u8]) -> Result<Vec<LogChunk>, String> {
        let mut out = Vec::new();
        while !data.is_empty() {
            if self.remaining == 0 {
                let want = 8 - self.header.len();
                let take = want.min(data.len());
                self.header.extend_from_slice(&data[..take]);
                data = &data[take..];
                if self.header.len() < 8 {
                    break;
                }
                let source = match self.header[0] {
                    // 0 is stdin, which the engine echoes for an attached
                    // container; it reads as output.
                    0 | 1 => LogSource::Stdout,
                    2 => LogSource::Stderr,
                    other => {
                        return Err(format!(
                            "a log frame names stream {other}, which is not one the engine has"
                        ))
                    }
                };
                if self.header[1..4] != [0, 0, 0] {
                    return Err("the log is not in the engine's framed format".to_string());
                }
                let len = u32::from_be_bytes([
                    self.header[4],
                    self.header[5],
                    self.header[6],
                    self.header[7],
                ]);
                self.header.clear();
                self.remaining = len as usize;
                self.source = Some(source);
                continue;
            }
            let take = self.remaining.min(data.len());
            if let Some(source) = self.source {
                out.push(LogChunk { source, bytes: data[..take].to_vec() });
            }
            data = &data[take..];
            self.remaining -= take;
        }
        Ok(out)
    }

    /// True when the input stopped on a frame boundary.
    pub fn is_at_boundary(&self) -> bool {
        self.header.is_empty() && self.remaining == 0
    }
}

/// A container's log as it arrives.
#[derive(Debug)]
pub struct LogStream {
    inner: ByteStream,
    /// `None` for a container with a terminal: its log is not framed.
    demux: Option<Demux>,
    pending: VecDeque<LogChunk>,
}

impl LogStream {
    pub(crate) fn new(inner: ByteStream, framed: bool) -> LogStream {
        LogStream { inner, demux: framed.then(Demux::new), pending: VecDeque::new() }
    }

    pub async fn next(&mut self) -> EngineResult<Option<LogChunk>> {
        loop {
            if let Some(chunk) = self.pending.pop_front() {
                return Ok(Some(chunk));
            }
            let Some(piece) = self.inner.next().await? else {
                return Ok(None);
            };
            match &mut self.demux {
                None => {
                    return Ok(Some(LogChunk {
                        source: LogSource::Terminal,
                        bytes: piece.to_vec(),
                    }))
                }
                Some(demux) => {
                    let chunks = demux.feed(&piece).map_err(|detail| {
                        EngineError::protocol("reading a container's log", detail)
                    })?;
                    self.pending.extend(chunks);
                }
            }
        }
    }

    /// Everything, as text. For a `tail` of a known size, not for `follow`.
    pub async fn read_to_string(mut self, limit: usize) -> EngineResult<String> {
        let mut out = Vec::new();
        while let Some(chunk) = self.next().await? {
            if out.len() + chunk.bytes.len() > limit {
                let room = limit.saturating_sub(out.len());
                out.extend_from_slice(&chunk.bytes[..room]);
                break;
            }
            out.extend_from_slice(&chunk.bytes);
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }
}

// ---------------------------------------------------------------------------
// Lines and events
// ---------------------------------------------------------------------------

/// The longest single line accepted from an engine: 1 MiB.
///
/// Event and progress lines are a few hundred bytes. Something that sends a
/// megabyte without a newline is not speaking this protocol, and buffering
/// it forever is how a misbehaving engine would exhaust the daemon's memory.
const MAX_LINE: usize = 1024 * 1024;

/// Cuts a byte stream into lines, across however the bytes were delivered.
#[derive(Debug, Default)]
pub struct LineSplitter {
    partial: Vec<u8>,
}

impl LineSplitter {
    pub fn new() -> LineSplitter {
        LineSplitter::default()
    }

    /// Feed bytes; get back every line they completed, without its ending.
    /// Empty lines are dropped.
    pub fn feed(&mut self, data: &[u8]) -> Result<Vec<Vec<u8>>, String> {
        let mut out = Vec::new();
        for &byte in data {
            if byte == b'\n' {
                let mut line = std::mem::take(&mut self.partial);
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if !line.is_empty() {
                    out.push(line);
                }
            } else {
                if self.partial.len() >= MAX_LINE {
                    return Err(format!("a line longer than {MAX_LINE} bytes"));
                }
                self.partial.push(byte);
            }
        }
        Ok(out)
    }

    /// The unfinished last line, if the stream ended without a newline.
    pub fn finish(&mut self) -> Option<Vec<u8>> {
        let line = std::mem::take(&mut self.partial);
        (!line.iter().all(u8::is_ascii_whitespace)).then_some(line)
    }
}

/// What the engine says is happening, one object at a time.
///
/// Stays open until dropped. Used to keep a list on screen current without
/// polling.
#[derive(Debug)]
pub struct EventStream {
    inner: ByteStream,
    lines: LineSplitter,
    pending: VecDeque<EngineEvent>,
}

impl EventStream {
    pub(crate) fn new(inner: ByteStream) -> EventStream {
        EventStream { inner, lines: LineSplitter::new(), pending: VecDeque::new() }
    }

    /// The next event. `None` when the engine closed the subscription, which
    /// in practice means it is shutting down.
    pub async fn next(&mut self) -> EngineResult<Option<EngineEvent>> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Ok(Some(event));
            }
            let Some(piece) = self.inner.next().await? else {
                return Ok(None);
            };
            let lines = self
                .lines
                .feed(&piece)
                .map_err(|detail| EngineError::protocol("listening for engine events", detail))?;
            for line in lines {
                // A line that is not an event is skipped, not fatal: the
                // subscription is a convenience for keeping a list fresh, and
                // one engine's odd line must not end it.
                if let Ok(event) = serde_json::from_slice::<EngineEvent>(&line) {
                    self.pending.push_back(event);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(stream: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![stream, 0, 0, 0];
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn text(chunks: &[LogChunk], source: LogSource) -> String {
        let bytes: Vec<u8> =
            chunks.iter().filter(|c| c.source == source).flat_map(|c| c.bytes.clone()).collect();
        String::from_utf8(bytes).expect("utf-8")
    }

    #[test]
    fn interleaved_stdout_and_stderr_come_apart() {
        let mut wire = frame(1, b"listening on 8080\n");
        wire.extend(frame(2, b"warning: no config\n"));
        wire.extend(frame(1, b"ready\n"));

        let mut demux = Demux::new();
        let chunks = demux.feed(&wire).expect("framed");
        assert_eq!(text(&chunks, LogSource::Stdout), "listening on 8080\nready\n");
        assert_eq!(text(&chunks, LogSource::Stderr), "warning: no config\n");
        assert!(demux.is_at_boundary());
    }

    /// The connection delivers bytes wherever it likes: in the middle of a
    /// header, in the middle of a payload, one at a time.
    #[test]
    fn frames_survive_being_delivered_one_byte_at_a_time() {
        let mut wire = frame(1, b"first line\n");
        wire.extend(frame(2, b"second\n"));
        wire.extend(frame(1, b""));
        wire.extend(frame(1, b"third\n"));

        let mut demux = Demux::new();
        let mut chunks = Vec::new();
        for byte in &wire {
            chunks.extend(demux.feed(std::slice::from_ref(byte)).expect("framed"));
        }
        assert_eq!(text(&chunks, LogSource::Stdout), "first line\nthird\n");
        assert_eq!(text(&chunks, LogSource::Stderr), "second\n");
        assert!(demux.is_at_boundary());

        // And cut mid-payload, the demux knows it is not at a boundary.
        let mut cut = Demux::new();
        cut.feed(&wire[..12]).expect("framed");
        assert!(!cut.is_at_boundary());
    }

    /// A frame bigger than one read is handed on as it arrives, not held.
    #[test]
    fn a_large_frame_is_not_buffered_until_it_is_complete() {
        let payload = vec![b'x'; 100_000];
        let wire = frame(1, &payload);
        let mut demux = Demux::new();
        let first = demux.feed(&wire[..50_000]).expect("framed");
        assert_eq!(first.iter().map(|c| c.bytes.len()).sum::<usize>(), 50_000 - 8);
        let rest = demux.feed(&wire[50_000..]).expect("framed");
        assert_eq!(rest.iter().map(|c| c.bytes.len()).sum::<usize>(), 50_008);
        assert!(demux.is_at_boundary());
    }

    /// A terminal's raw output fed to the demux by mistake is noticed, not
    /// turned into garbage with a four-gigabyte length.
    #[test]
    fn output_that_is_not_framed_is_refused() {
        assert!(Demux::new().feed(b"plain text from a tty\n").is_err());
        assert!(Demux::new().feed(&[1, 0, 9, 0, 0, 0, 0, 1, b'x']).is_err());
        assert!(Demux::new().feed(&[7, 0, 0, 0, 0, 0, 0, 1, b'x']).is_err());
    }

    #[test]
    fn lines_are_cut_wherever_the_bytes_were() {
        let mut splitter = LineSplitter::new();
        assert_eq!(splitter.feed(b"{\"a\":").expect("ok"), Vec::<Vec<u8>>::new());
        assert_eq!(
            splitter.feed(b"1}\r\n{\"b\":2}\n\n{\"c\"").expect("ok"),
            vec![b"{\"a\":1}".to_vec(), b"{\"b\":2}".to_vec()]
        );
        assert_eq!(splitter.feed(b":3}").expect("ok"), Vec::<Vec<u8>>::new());
        assert_eq!(splitter.finish(), Some(b"{\"c\":3}".to_vec()));
        assert_eq!(splitter.finish(), None);
    }

    /// An engine that never sends a newline cannot make this grow forever.
    #[test]
    fn a_line_with_no_end_is_refused_before_it_eats_the_memory() {
        let mut splitter = LineSplitter::new();
        let blob = vec![b'a'; 64 * 1024];
        let mut refused = false;
        for _ in 0..32 {
            if splitter.feed(&blob).is_err() {
                refused = true;
                break;
            }
        }
        assert!(refused, "2 MiB without a newline was accepted");
    }
}
