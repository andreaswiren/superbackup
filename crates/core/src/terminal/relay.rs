//! A terminal whose shell is in another process.
//!
//! An administrator's shell cannot be started by a window that is not an
//! administrator's: Windows starts a second, elevated process, and that
//! process is the one that can. So the shell and its pseudo-terminal live
//! there, and this is the wire between the two — a handful of framed
//! messages over one connection:
//!
//! ```text
//!   window                                    host (elevated)
//!     ◀── Hello { version } ───────────────────
//!     ─── Start { version, size } ────────────▶   starts the shell
//!     ◀── Output(bytes) ───────────────────────   whatever the shell prints
//!     ─── Input(bytes) ───────────────────────▶   keys, pastes, replies
//!     ─── Resize(size) ───────────────────────▶
//!     ─── Close ──────────────────────────────▶   the pane was closed
//!     ◀── Exit { code } ───────────────────────   the shell ended
//!     ◀── Failed(why) ─────────────────────────   it never started
//! ```
//!
//! # What is *not* on the wire
//!
//! Which program to run. The window names a shell by its id when it asks
//! Windows to start the host, and the host looks that id up for itself
//! ([`super::elevation`]). There is no message that carries a command line, a
//! working directory or an environment, so there is nothing here for a
//! misbehaving window to put one in.
//!
//! # Who interprets the output
//!
//! The window. The host forwards bytes untouched and keeps no screen of its
//! own, so the questions a shell asks its terminal ("where is the cursor?")
//! are answered once, by the emulator that is actually drawing, and travel
//! back as `Input`. Two emulators would give two answers.
//!
//! # This file knows nothing about elevation
//!
//! It is written against `Read` and `Write`, which is what lets it be tested
//! on every platform with a real shell at the far end and no administrator
//! prompt anywhere. What the connection is, who may be on the other end of
//! it and why, is [`super::elevation`]'s business.

use std::io::{self, Read, Write};
use std::sync::{mpsc, Arc};

use crate::error::{Error, Result};

use super::emulator::Size;
use super::session::{Backend, ExitStatus, Session, Sink, Wake};

/// The protocol's version. Both ends are the same executable, so a mismatch
/// means one of them was replaced while the other was running.
pub const VERSION: u16 = 1;

/// The most one frame may carry.
///
/// A frame's length arrives before its contents, from the other process. A
/// bound on it is what stops four bytes of nonsense from becoming a
/// four-gigabyte allocation.
pub const MAX_PAYLOAD: usize = 64 * 1024;

/// How many frames of output may wait for the window to read them.
///
/// Bounded on purpose: when the window is slow, the queue fills, the thread
/// reading the shell's output blocks, and the shell itself is slowed — which
/// is what a terminal does. Unbounded, a `dir /s` would be read into memory
/// as fast as the disk could produce it.
const OUTPUT_QUEUE: usize = 64;

mod tag {
    pub const HELLO: u8 = 1;
    pub const START: u8 = 2;
    pub const OUTPUT: u8 = 3;
    pub const INPUT: u8 = 4;
    pub const RESIZE: u8 = 5;
    pub const CLOSE: u8 = 6;
    pub const EXIT: u8 = 7;
    pub const FAILED: u8 = 8;
}

/// One message.
#[derive(Clone, PartialEq, Eq)]
pub enum Frame {
    /// Host to window, first.
    Hello { version: u16 },
    /// Window to host, in answer.
    Start { version: u16, size: Size },
    /// Host to window: what the shell printed.
    Output(Vec<u8>),
    /// Window to host: what to write to the shell.
    Input(Vec<u8>),
    /// Window to host.
    Resize(Size),
    /// Window to host: stop the shell.
    Close,
    /// Host to window: the shell ended.
    Exit { code: u32 },
    /// Host to window: the shell could not be started.
    Failed(String),
}

impl std::fmt::Debug for Frame {
    /// The kind and the size. What somebody typed into a terminal, or what
    /// it printed, does not belong in a log line.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Frame::Hello { version } => write!(f, "Hello(v{version})"),
            Frame::Start { version, size } => {
                write!(f, "Start(v{version}, {}x{})", size.cols, size.rows)
            }
            Frame::Output(bytes) => write!(f, "Output({} bytes)", bytes.len()),
            Frame::Input(bytes) => write!(f, "Input({} bytes)", bytes.len()),
            Frame::Resize(size) => write!(f, "Resize({}x{})", size.cols, size.rows),
            Frame::Close => f.write_str("Close"),
            Frame::Exit { code } => write!(f, "Exit({code})"),
            Frame::Failed(_) => f.write_str("Failed"),
        }
    }
}

/// An error in the words it was written in.
///
/// These are shown to a person, in a pane or a notice, and this crate's
/// `Display` puts the error's category in front of a platform error, which
/// reads as a log line.
pub(crate) fn words(error: &Error) -> String {
    match error {
        Error::Platform(why) => why.clone(),
        other => other.to_string(),
    }
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

fn size_bytes(size: Size) -> [u8; 4] {
    let cols = size.cols.to_le_bytes();
    let rows = size.rows.to_le_bytes();
    [cols[0], cols[1], rows[0], rows[1]]
}

fn size_from(bytes: &[u8]) -> Size {
    Size {
        cols: u16::from_le_bytes([bytes[0], bytes[1]]),
        rows: u16::from_le_bytes([bytes[2], bytes[3]]),
    }
    .clamped()
}

impl Frame {
    /// Write one frame: a kind, a length, and that many bytes.
    ///
    /// Assembled first and written with one call, so that a frame is never
    /// half on the wire when something else goes wrong.
    pub fn write_to(&self, writer: &mut impl Write) -> io::Result<()> {
        let (tag, payload): (u8, Vec<u8>) = match self {
            Frame::Hello { version } => (tag::HELLO, version.to_le_bytes().to_vec()),
            Frame::Start { version, size } => {
                let mut payload = version.to_le_bytes().to_vec();
                payload.extend_from_slice(&size_bytes(*size));
                (tag::START, payload)
            }
            Frame::Output(bytes) => (tag::OUTPUT, bytes.clone()),
            Frame::Input(bytes) => (tag::INPUT, bytes.clone()),
            Frame::Resize(size) => (tag::RESIZE, size_bytes(*size).to_vec()),
            Frame::Close => (tag::CLOSE, Vec::new()),
            Frame::Exit { code } => (tag::EXIT, code.to_le_bytes().to_vec()),
            Frame::Failed(why) => {
                // Cut on a character boundary, well inside the limit.
                let mut end = why.len().min(MAX_PAYLOAD / 2);
                while !why.is_char_boundary(end) {
                    end -= 1;
                }
                (tag::FAILED, why.as_bytes()[..end].to_vec())
            }
        };
        if payload.len() > MAX_PAYLOAD {
            return Err(invalid("a terminal relay frame is too large to send"));
        }
        let mut bytes = Vec::with_capacity(5 + payload.len());
        bytes.push(tag);
        bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&payload);
        writer.write_all(&bytes)?;
        writer.flush()
    }

    /// Read one frame. `None` is the connection ending between frames, which
    /// is how the other side says it has gone.
    ///
    /// Everything else that is not a well-formed frame is an error, and the
    /// callers treat an error as the end too: there is no resynchronising
    /// with a peer that has started sending something else.
    pub fn read_from(reader: &mut impl Read) -> io::Result<Option<Frame>> {
        let mut head = [0u8; 5];
        let mut have = 0;
        while have < head.len() {
            match reader.read(&mut head[have..]) {
                Ok(0) if have == 0 => return Ok(None),
                Ok(0) => return Err(invalid("the terminal relay ended in the middle of a frame")),
                Ok(read) => have += read,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        let length = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
        if length > MAX_PAYLOAD {
            return Err(invalid("a terminal relay frame claims to be larger than any frame is"));
        }
        let mut payload = vec![0u8; length];
        reader.read_exact(&mut payload)?;

        let exactly = |wanted: usize| {
            if payload.len() == wanted {
                Ok(())
            } else {
                Err(invalid("a terminal relay frame has the wrong length for its kind"))
            }
        };
        let frame = match head[0] {
            tag::HELLO => {
                exactly(2)?;
                Frame::Hello { version: u16::from_le_bytes([payload[0], payload[1]]) }
            }
            tag::START => {
                exactly(6)?;
                Frame::Start {
                    version: u16::from_le_bytes([payload[0], payload[1]]),
                    size: size_from(&payload[2..6]),
                }
            }
            tag::OUTPUT => Frame::Output(payload),
            tag::INPUT => Frame::Input(payload),
            tag::RESIZE => {
                exactly(4)?;
                Frame::Resize(size_from(&payload))
            }
            tag::CLOSE => {
                exactly(0)?;
                Frame::Close
            }
            tag::EXIT => {
                exactly(4)?;
                Frame::Exit {
                    code: u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]),
                }
            }
            tag::FAILED => Frame::Failed(String::from_utf8_lossy(&payload).into_owned()),
            _ => {
                return Err(invalid("a terminal relay frame of a kind this version does not know"))
            }
        };
        Ok(Some(frame))
    }
}

/// Frames to the connection, until the queue closes or the connection does.
fn write_frames(mut writer: impl Write, queue: impl IntoIterator<Item = Frame>) {
    for frame in queue {
        if frame.write_to(&mut writer).is_err() {
            break;
        }
    }
}

// ---------------------------------------------------------------------------
// The window's end
// ---------------------------------------------------------------------------

/// The window's side of a relayed terminal.
struct RelayBackend {
    /// The writer thread's queue. `None` once the pane is closed.
    frames: Option<mpsc::Sender<Frame>>,
}

impl Backend for RelayBackend {
    fn write(&mut self, bytes: &[u8]) {
        if let Some(frames) = &self.frames {
            for chunk in bytes.chunks(MAX_PAYLOAD) {
                let _ = frames.send(Frame::Input(chunk.to_vec()));
            }
        }
    }

    fn resize(&mut self, size: Size) {
        if let Some(frames) = &self.frames {
            let _ = frames.send(Frame::Resize(size));
        }
    }

    /// Ask the host to stop, and stop sending. The host kills the shell and
    /// goes away; its end of the connection closing is what ends the reader.
    fn close(&mut self) {
        if let Some(frames) = self.frames.take() {
            let _ = frames.send(Frame::Close);
        }
    }
}

impl Drop for RelayBackend {
    fn drop(&mut self) {
        self.close();
    }
}

/// Turn a connection to a host into a terminal.
///
/// Blocks until the host has said hello, so this is called from a thread
/// that may wait — never from the window's.
pub fn attach<R, W>(reader: R, writer: W, size: Size, wake: Wake) -> Result<Session>
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    attach_after(reader, writer, size, &[], wake)
}

/// [`attach`], with something of the window's own on the screen first.
///
/// `first_words` are drawn before anything the host sends is read — not
/// "early", before. The order matters on Windows: a pseudoconsole begins by
/// asking where the cursor is, and starts drawing from the answer. Words
/// that are already there when it asks stay above the shell's prompt; words
/// written a moment later are in a row the pseudoconsole believes is its
/// own, and its next repaint removes them.
pub fn attach_after<R, W>(
    mut reader: R,
    mut writer: W,
    size: Size,
    first_words: &[u8],
    wake: Wake,
) -> Result<Session>
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    let relay = |what: &str, error: &dyn std::fmt::Display| {
        Error::Platform(format!("The administrator terminal {what}: {error}"))
    };
    match Frame::read_from(&mut reader) {
        Ok(Some(Frame::Hello { version })) if version == VERSION => {}
        Ok(Some(Frame::Hello { version })) => {
            return Err(Error::Platform(format!(
                "The administrator terminal speaks version {version} of its protocol and this \
                 window speaks version {VERSION}. Restart superbackup."
            )));
        }
        Ok(Some(Frame::Failed(why))) => return Err(Error::Platform(why)),
        Ok(Some(other)) => {
            return Err(relay("began with something unexpected", &format!("{other:?}")))
        }
        // A host that declines to serve this window says nothing at all; it
        // has no reason to explain itself to a listener it does not trust.
        Ok(None) => {
            return Err(Error::Platform(
                "The administrator terminal's host started and then closed without running a \
                 shell."
                    .into(),
            ))
        }
        Err(e) => return Err(relay("could not be heard", &e)),
    }
    let size = size.clamped();
    Frame::Start { version: VERSION, size }
        .write_to(&mut writer)
        .map_err(|e| relay("could not be answered", &e))?;

    let first_words = first_words.to_vec();
    Session::with_backend(size, wake, move |sink: Sink| {
        let (frames, queue) = mpsc::channel::<Frame>();
        if !first_words.is_empty() {
            // Nothing the window writes for itself asks a question, so
            // there is no answer to send anywhere.
            let _ = sink.output(&first_words);
        }

        let guard = sink.thread();
        std::thread::Builder::new()
            .name("sb-relay-write".into())
            .spawn(move || {
                let _guard = guard;
                write_frames(writer, queue);
            })
            .map_err(|e| relay("could not start a thread", &e))?;

        let guard = sink.thread();
        let replies = frames.clone();
        std::thread::Builder::new()
            .name("sb-relay-read".into())
            .spawn(move || {
                let _guard = guard;
                let status = read_host(&mut reader, &sink, &replies);
                sink.exited(status);
            })
            .map_err(|e| relay("could not start a thread", &e))?;

        Ok(Box::new(RelayBackend { frames: Some(frames) }) as Box<dyn Backend>)
    })
}

/// What the host says, until it stops saying anything.
fn read_host(reader: &mut impl Read, sink: &Sink, replies: &mpsc::Sender<Frame>) -> ExitStatus {
    // A host that goes away without a word did not exit cleanly, whatever
    // its shell did.
    let lost = ExitStatus { code: 1, signal: Some("its host went away".to_string()) };
    loop {
        match Frame::read_from(reader) {
            Ok(Some(Frame::Output(bytes))) => {
                let answer = sink.output(&bytes);
                if !answer.is_empty() {
                    let _ = replies.send(Frame::Input(answer));
                }
            }
            Ok(Some(Frame::Exit { code })) => return ExitStatus { code, signal: None },
            Ok(Some(Frame::Failed(why))) => {
                // The host's own words, in the pane, where the shell's would
                // have been. Control characters are dropped: this is text.
                let why: String = why.chars().filter(|c| !c.is_control()).collect();
                let _ = sink.output(format!("{why}\r\n").as_bytes());
                return ExitStatus { code: 1, signal: None };
            }
            // Anything else is a frame only a window sends, or no frame at
            // all. Either way there is nobody sensible left to listen to.
            Ok(Some(_)) | Ok(None) | Err(_) => return lost,
        }
    }
}

// ---------------------------------------------------------------------------
// The host's end
// ---------------------------------------------------------------------------

/// What the host is told by its threads.
enum Event {
    Frame(Frame),
    /// The connection ended, or stopped making sense.
    WindowGone,
    ShellExited(ExitStatus),
}

/// Where the host writes what its shell prints.
pub type Output = Box<dyn Fn(&[u8]) + Send + Sync>;

/// The host's queue of frames for the window.
#[derive(Clone)]
struct Frames(mpsc::SyncSender<Option<Frame>>);

impl Frames {
    /// Queue a frame, waiting if the window is behind. A window that has
    /// gone is not an error here: the read side is what notices.
    fn send(&self, frame: Frame) {
        let _ = self.0.send(Some(frame));
    }
}

/// Serve one terminal over one connection, until either end is finished.
///
/// `start` is given the size the window asked for, where to send the shell's
/// output, and a wake-up to call when the shell ends; it returns the running
/// shell — [`Session::spawn_piped`] in the real host, which decides for
/// itself *which* shell. Nothing read from the connection reaches `start`
/// but two numbers.
///
/// Returns when the shell has exited and the window has been told, or when
/// the window has gone and the shell has been stopped.
pub fn serve<R, W>(
    mut reader: R,
    writer: W,
    start: impl FnOnce(Size, Output, Wake) -> Result<Session>,
) -> Result<()>
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    let thread = |e: std::io::Error| {
        Error::Platform(format!("the terminal host could not start a thread: {e}"))
    };

    // `None` is "that was the last one". The queue cannot simply be closed
    // to say so: the shell's output is sent from a thread this function does
    // not own, which holds a sender for as long as the shell's threads live.
    let (queue_in, queue) = mpsc::sync_channel::<Option<Frame>>(OUTPUT_QUEUE);
    let writing = std::thread::Builder::new()
        .name("sb-host-write".into())
        .spawn(move || write_frames(writer, queue.into_iter().map_while(|frame| frame)))
        .map_err(thread)?;
    let frames = Frames(queue_in);
    // Whatever happens below, the writer is given the chance to send what is
    // queued — a `Failed` most of all — before this returns.
    let finish = |frames: Frames| {
        let _ = frames.0.send(None);
        let _ = writing.join();
    };

    frames.send(Frame::Hello { version: VERSION });
    let size = match Frame::read_from(&mut reader) {
        Ok(Some(Frame::Start { version, size })) if version == VERSION => size,
        Ok(Some(Frame::Start { version, .. })) => {
            let why = format!(
                "This window speaks version {version} of the terminal protocol and the \
                 administrator host speaks version {VERSION}. Restart superbackup."
            );
            frames.send(Frame::Failed(why.clone()));
            finish(frames);
            return Err(Error::Platform(why));
        }
        _ => {
            finish(frames);
            return Err(Error::Platform("the window did not ask for a terminal".into()));
        }
    };

    let (events, inbox) = mpsc::channel::<Event>();
    let (woken, wakes) = mpsc::channel::<()>();
    let wake: Wake = Arc::new(move || {
        let _ = woken.send(());
    });
    let output: Output = {
        let frames = frames.clone();
        Box::new(move |bytes: &[u8]| {
            for chunk in bytes.chunks(MAX_PAYLOAD) {
                frames.send(Frame::Output(chunk.to_vec()));
            }
        })
    };
    let session = match start(size, output, wake) {
        Ok(session) => Arc::new(session),
        Err(error) => {
            frames.send(Frame::Failed(words(&error)));
            finish(frames);
            return Err(error);
        }
    };

    // The shell ending. A piped session wakes for nothing else.
    {
        let session = session.clone();
        let events = events.clone();
        std::thread::Builder::new()
            .name("sb-host-wait".into())
            .spawn(move || {
                for () in wakes {
                    if let Some(status) = session.exit_status() {
                        let _ = events.send(Event::ShellExited(status));
                        break;
                    }
                }
            })
            .map_err(thread)?;
    }
    // The window's frames. This thread may still be blocked in a read when
    // `serve` returns after the shell has exited; the connection closing —
    // which in the real host is the process ending — is what releases it.
    std::thread::Builder::new()
        .name("sb-host-read".into())
        .spawn(move || loop {
            match Frame::read_from(&mut reader) {
                Ok(Some(frame)) => {
                    if events.send(Event::Frame(frame)).is_err() {
                        break;
                    }
                }
                Ok(None) | Err(_) => {
                    let _ = events.send(Event::WindowGone);
                    break;
                }
            }
        })
        .map_err(thread)?;

    for event in inbox {
        match event {
            Event::Frame(Frame::Input(bytes)) => session.write(&bytes),
            Event::Frame(Frame::Resize(size)) => session.resize(size),
            Event::ShellExited(status) => {
                frames.send(Frame::Exit { code: status.code });
                break;
            }
            // `Close`, the connection ending, or a frame a window has no
            // business sending: in every case the shell must not be left
            // running with nobody at the other end of it.
            Event::Frame(_) | Event::WindowGone => {
                let _ = session.close_and_wait(std::time::Duration::from_secs(5));
                break;
            }
        }
    }
    finish(frames);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::profile::{Group, Profile, ProfileKind};
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    const PATIENCE: Duration = Duration::from_secs(60);

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// One direction of a connection, in memory: bytes written to the
    /// `Sender` half are read from the `Receiver` half, and dropping the
    /// writer is the end of the stream.
    struct PipeReader {
        chunks: mpsc::Receiver<Vec<u8>>,
        pending: Vec<u8>,
    }
    struct PipeWriter(mpsc::Sender<Vec<u8>>);

    fn pipe() -> (PipeWriter, PipeReader) {
        let (tx, rx) = mpsc::channel();
        (PipeWriter(tx), PipeReader { chunks: rx, pending: Vec::new() })
    }

    impl Read for PipeReader {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.pending.is_empty() {
                match self.chunks.recv() {
                    Ok(chunk) => self.pending = chunk,
                    Err(_) => return Ok(0),
                }
            }
            let take = buffer.len().min(self.pending.len());
            buffer[..take].copy_from_slice(&self.pending[..take]);
            self.pending.drain(..take);
            Ok(take)
        }
    }

    impl Write for PipeWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0
                .send(bytes.to_vec())
                .map(|()| bytes.len())
                .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "the reader has gone"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// The plainest shell the platform has, told to run nothing of the
    /// user's. See the same function in `session`'s tests.
    fn plain_shell() -> (Profile, Vec<(String, String)>) {
        if cfg!(windows) {
            let root = std::env::var("SystemRoot").expect("SystemRoot");
            let profile = Profile {
                id: "test".into(),
                name: "test shell".into(),
                kind: ProfileKind::CommandPrompt,
                program: PathBuf::from(root).join("System32").join("cmd.exe"),
                args: vec!["/d".into()],
                group: Group::Shells,
            };
            (profile, Vec::new())
        } else {
            let profile = Profile {
                id: "test".into(),
                name: "test shell".into(),
                kind: ProfileKind::Unix,
                program: PathBuf::from("/bin/sh"),
                args: Vec::new(),
                group: Group::Shells,
            };
            let env = vec![
                ("ENV".to_string(), String::new()),
                ("HISTFILE".to_string(), "/dev/null".to_string()),
                ("PS1".to_string(), "$ ".to_string()),
            ];
            (profile, env)
        }
    }

    /// A command whose output is not in the command.
    ///
    /// These tests used to type `echo relay-ok` and wait for a line that was
    /// exactly `relay-ok`. That passed on Windows and macOS and timed out on
    /// Linux, every time, for a reason that had nothing to do with the relay:
    /// the command is typed before the shell has started, so the terminal
    /// echoes it at once, and `dash` then prints its prompt and the answer on
    /// one line — `$ relay-ok`, which is not a line that equals `relay-ok`. A
    /// shell with line editing redraws and happens to put it on its own line.
    ///
    /// Looking for the text anywhere would pass on the echo of what was
    /// typed, and prove nothing. So what is typed is spelt so that it does
    /// not contain what it prints, as `session`'s tests do it.
    fn echo_relay_ok() -> &'static [u8] {
        if cfg!(windows) {
            // `^` escapes the next character and is itself removed.
            b"echo relay-^ok\r"
        } else {
            // Two adjacent words, one of them quoted, are one word.
            b"echo relay-'ok'\r"
        }
    }

    fn round_trip(frame: Frame) -> Frame {
        let mut bytes = Vec::new();
        frame.write_to(&mut bytes).expect("written");
        Frame::read_from(&mut bytes.as_slice()).expect("read").expect("a frame")
    }

    #[test]
    fn every_kind_of_frame_survives_the_wire() {
        let size = Size { cols: 132, rows: 43 };
        for frame in [
            Frame::Hello { version: VERSION },
            Frame::Start { version: VERSION, size },
            Frame::Output(b"\x1b[32mok\x1b[0m\r\n".to_vec()),
            Frame::Output(Vec::new()),
            Frame::Input(vec![0, 3, 27, 255]),
            Frame::Resize(size),
            Frame::Close,
            Frame::Exit { code: 0xC000_013A },
            Frame::Failed("PowerShell 7 could not be started".into()),
        ] {
            assert_eq!(round_trip(frame.clone()), frame);
        }
    }

    #[test]
    fn the_end_of_the_connection_between_frames_is_not_an_error() {
        assert_eq!(Frame::read_from(&mut [].as_slice()).expect("no error"), None);
    }

    #[test]
    fn the_end_of_the_connection_inside_a_frame_is() {
        let mut bytes = Vec::new();
        Frame::Output(b"half of this".to_vec()).write_to(&mut bytes).expect("written");
        for cut in [1, 4, 5, bytes.len() - 1] {
            assert!(Frame::read_from(&mut &bytes[..cut]).is_err(), "cut at {cut}");
        }
    }

    /// The length is the other process's word. Four bytes of `0xff` must not
    /// become a four-gigabyte allocation.
    #[test]
    fn a_frame_that_claims_to_be_enormous_is_refused_before_anything_is_allocated() {
        let bytes = [tag::OUTPUT, 0xff, 0xff, 0xff, 0xff];
        assert!(Frame::read_from(&mut bytes.as_slice()).is_err());
        let just_over = (MAX_PAYLOAD as u32 + 1).to_le_bytes();
        let bytes = [tag::INPUT, just_over[0], just_over[1], just_over[2], just_over[3]];
        assert!(Frame::read_from(&mut bytes.as_slice()).is_err());
    }

    #[test]
    fn a_frame_of_an_unknown_kind_or_the_wrong_length_is_refused() {
        assert!(Frame::read_from(&mut [99u8, 0, 0, 0, 0].as_slice()).is_err());
        // A resize is four bytes, a close is none, an exit is four.
        assert!(Frame::read_from(&mut [tag::RESIZE, 2, 0, 0, 0, 80, 0].as_slice()).is_err());
        assert!(Frame::read_from(&mut [tag::CLOSE, 1, 0, 0, 0, 7].as_slice()).is_err());
        assert!(Frame::read_from(&mut [tag::EXIT, 0, 0, 0, 0].as_slice()).is_err());
        assert!(Frame::read_from(&mut [tag::HELLO, 0, 0, 0, 0].as_slice()).is_err());
    }

    #[test]
    fn a_size_of_nothing_is_made_a_size_of_something() {
        let mut bytes = Vec::new();
        Frame::Resize(Size { cols: 0, rows: 0 }).write_to(&mut bytes).expect("written");
        let Some(Frame::Resize(size)) = Frame::read_from(&mut bytes.as_slice()).expect("read")
        else {
            panic!("not a resize");
        };
        assert!(size.cols >= 1 && size.rows >= 1);
    }

    #[test]
    fn a_frame_does_not_print_what_was_typed() {
        let shown = format!("{:?}", Frame::Input(b"hunter2\r".to_vec()));
        assert!(!shown.contains("hunter2"), "{shown}");
        let shown = format!("{:?}", Frame::Output(b"secret".to_vec()));
        assert!(!shown.contains("secret"), "{shown}");
    }

    /// Both ends, a real shell at the far one, and no administrator anywhere:
    /// the relay does not know or care what rights its host has.
    struct Loop {
        session: Session,
        host: std::thread::JoinHandle<Result<()>>,
        /// What the host's `start` was asked for.
        asked: Arc<Mutex<Option<Size>>>,
    }

    fn connect(size: Size) -> Loop {
        connect_after(size, &[])
    }

    fn connect_after(size: Size, first_words: &[u8]) -> Loop {
        let (to_host, host_reads) = pipe();
        let (to_window, window_reads) = pipe();
        let asked = Arc::new(Mutex::new(None));
        let noted = asked.clone();
        let host = std::thread::spawn(move || {
            serve(host_reads, to_window, move |size, output, wake| {
                *noted.lock().expect("lock") = Some(size);
                let (profile, env) = plain_shell();
                Session::spawn_piped(&profile, size, None, &env, output, wake)
            })
        });
        let session = attach_after(window_reads, to_host, size, first_words, Arc::new(|| {}))
            .expect("a relayed terminal");
        Loop { session, host, asked }
    }

    /// The line that says a pane is an administrator's is the window's, and
    /// has to survive the shell starting up underneath it. On Windows that
    /// is a real question: see [`attach_after`].
    #[test]
    fn what_the_window_says_first_stays_above_what_the_shell_prints() {
        let relay = connect_after(Size { cols: 100, rows: 30 }, b"said-first\r\n");
        relay.session.write(echo_relay_ok());
        wait_until("the echo to come back", || {
            relay.session.snapshot().text().contains("relay-ok")
        });
        let shown = relay.session.snapshot().text();
        assert_eq!(shown.lines().next().map(str::trim), Some("said-first"), "{shown}");

        relay.session.write(b"exit 0\r");
        wait_until("the exit status", || relay.session.exit_status().is_some());
        relay.host.join().expect("the host thread").expect("a clean end");
    }

    #[test]
    fn a_shell_at_the_far_end_of_a_relay_runs_what_is_typed_and_reports_how_it_ended() {
        let size = Size { cols: 100, rows: 30 };
        let relay = connect(size);
        relay.session.write(echo_relay_ok());
        wait_until("the echo to come back", || {
            relay.session.snapshot().text().contains("relay-ok")
        });
        assert_eq!(*relay.asked.lock().expect("lock"), Some(size));

        relay.session.write(b"exit 7\r");
        wait_until("the exit status", || relay.session.exit_status().is_some());
        assert_eq!(relay.session.exit_status(), Some(ExitStatus { code: 7, signal: None }));
        relay.host.join().expect("the host thread").expect("a clean end");
    }

    #[test]
    fn closing_the_pane_stops_the_shell_at_the_far_end() {
        let relay = connect(Size::DEFAULT);
        relay.session.write(b"echo started\r");
        wait_until("the shell to answer", || relay.session.snapshot().text().contains("started"));
        relay.session.close();
        // `serve` returns only once its shell has been stopped.
        relay.host.join().expect("the host thread").expect("a clean end");
        assert!(relay.session.close_and_wait(PATIENCE), "a relay thread was left running");
    }

    #[test]
    fn a_window_that_disappears_stops_the_shell_too() {
        let (to_host, host_reads) = pipe();
        let (to_window, mut window_reads) = pipe();
        let host = std::thread::spawn(move || {
            serve(host_reads, to_window, |size, output, wake| {
                let (profile, env) = plain_shell();
                Session::spawn_piped(&profile, size, None, &env, output, wake)
            })
        });
        let mut to_host = to_host;
        assert_eq!(
            Frame::read_from(&mut window_reads).expect("read"),
            Some(Frame::Hello { version: VERSION })
        );
        Frame::Start { version: VERSION, size: Size::DEFAULT }
            .write_to(&mut to_host)
            .expect("sent");
        // No `Close`: the window's process has simply gone.
        drop(to_host);
        host.join().expect("the host thread").expect("a clean end");
    }

    #[test]
    fn a_shell_that_cannot_be_started_is_reported_in_the_pane() {
        let (to_host, host_reads) = pipe();
        let (to_window, window_reads) = pipe();
        let host = std::thread::spawn(move || {
            serve(host_reads, to_window, |_, _, _| {
                Err(Error::Platform("That shell is not one an administrator terminal runs.".into()))
            })
        });
        let session = attach(window_reads, to_host, Size::DEFAULT, Arc::new(|| {}))
            .expect("the connection itself is fine");
        wait_until("the failure", || session.exit_status().is_some());
        assert_eq!(session.exit_status(), Some(ExitStatus { code: 1, signal: None }));
        assert!(session.snapshot().text().contains("not one an administrator terminal runs"));
        assert!(host.join().expect("the host thread").is_err());
    }

    #[test]
    fn two_versions_do_not_talk_to_each_other() {
        // A host from the future.
        let (mut to_window, window_reads) = pipe();
        let (to_host, _host_reads) = pipe();
        Frame::Hello { version: VERSION + 1 }.write_to(&mut to_window).expect("sent");
        let refused = attach(window_reads, to_host, Size::DEFAULT, Arc::new(|| {}));
        assert!(refused.is_err());

        // A window from the future.
        let (mut to_host, host_reads) = pipe();
        let (to_window, mut window_reads) = pipe();
        Frame::Start { version: VERSION + 1, size: Size::DEFAULT }
            .write_to(&mut to_host)
            .expect("sent");
        let started = Arc::new(Mutex::new(false));
        let noted = started.clone();
        let outcome = serve(host_reads, to_window, move |_, _, _| {
            *noted.lock().expect("lock") = true;
            Err(Error::Platform("unreachable".into()))
        });
        assert!(outcome.is_err());
        assert!(
            !*started.lock().expect("lock"),
            "a shell was started for a window it cannot talk to"
        );
        assert_eq!(
            Frame::read_from(&mut window_reads).expect("read"),
            Some(Frame::Hello { version: VERSION })
        );
        assert!(matches!(
            Frame::read_from(&mut window_reads).expect("read"),
            Some(Frame::Failed(_))
        ));
    }

    /// The host acts on three kinds of frame. One of any other kind is a
    /// window that has stopped making sense, and its shell is stopped.
    #[test]
    fn a_frame_the_window_has_no_business_sending_ends_the_terminal() {
        let (mut to_host, host_reads) = pipe();
        let (to_window, _window_reads) = pipe();
        let host = std::thread::spawn(move || {
            serve(host_reads, to_window, |size, output, wake| {
                let (profile, env) = plain_shell();
                Session::spawn_piped(&profile, size, None, &env, output, wake)
            })
        });
        Frame::Start { version: VERSION, size: Size::DEFAULT }
            .write_to(&mut to_host)
            .expect("sent");
        Frame::Output(b"not yours to send".to_vec()).write_to(&mut to_host).expect("sent");
        host.join().expect("the host thread").expect("a clean end");
    }
}
