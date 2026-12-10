//! One running shell: a pseudo-terminal, the threads that serve it, and the
//! emulator its output is fed to.
//!
//! # Shape
//!
//! ```text
//!   window ── write(bytes) ──▶ queue ──▶ writer thread ──▶ PTY ──▶ shell
//!   window ◀─ snapshot() ── Emulator ◀── reader thread ◀── PTY ◀── shell
//!                                        waiter thread ── child.wait()
//! ```
//!
//! Nothing the window calls blocks. `write` puts bytes on a queue; `resize`
//! and `snapshot` take a mutex that is only ever held for one chunk of output
//! or one copy of the grid. The three blocking operations a terminal has —
//! reading output, writing input to a shell that is not reading, and waiting
//! for the shell to exit — each have a thread of their own.
//!
//! # Repaints are coalesced
//!
//! The reader calls `wake` when output arrives, and a window that repainted
//! for every chunk of a `dir /s` would spend the flood painting. So there is
//! a `dirty` flag: the first chunk after a [`Session::snapshot`] wakes the
//! window, and every chunk after that is silent until the window has looked
//! again. However fast the shell writes, the window is asked to repaint at
//! most once per frame it actually draws.
//!
//! # Ending a session, which is the hard part
//!
//! A pseudo-terminal has no "the shell has finished" signal on Windows. The
//! read end of a ConPTY's output pipe stays open for as long as the
//! pseudoconsole exists, whether or not anything is attached to it, so a
//! thread reading it blocks for ever after the shell exits — and closing the
//! pseudoconsole from the thread that is supposed to be reading it deadlocks
//! on older builds, because the close waits for the output to be drained.
//! That is the famous hang, and it is two bugs: nobody closes the
//! pseudoconsole when the shell exits, or somebody closes it from the wrong
//! thread.
//!
//! So:
//!
//! * The **waiter** blocks in `child.wait()`. When the shell exits it gives
//!   the last of the output a moment to arrive, then closes the
//!   pseudo-terminal. That is what ends the reader. Only then is the exit
//!   status published, so "it has exited" always means "and you have seen
//!   everything it printed".
//! * [`Session::close`] — and dropping a session — closes the pseudo-terminal
//!   and kills the shell from a short-lived thread, never from the caller's.
//!   On Windows closing the pseudoconsole is what terminates everything
//!   attached to it, the shell's own children included; on Unix the kill is a
//!   `SIGHUP` to the shell, which is the session leader, and the kernel hangs
//!   up its foreground job with it. The waiter then sees the exit, the reader
//!   sees the end, and the writer's queue closes.
//! * If this process dies instead, its handles die with it: the pseudoconsole
//!   closes, and the shell is terminated by the operating system. No shell
//!   outlives the window that owned it.
//!
//! One honest limit, on Unix only: a program that deliberately detaches from
//! the terminal but keeps it open (`nohup … &` with its output still on the
//! tty) keeps the reader parked until it exits, because that is what a
//! pseudo-terminal *is* there. The thread holds nothing but a file
//! descriptor.
//!
//! [`Session::close_and_wait`] exists so the tests can assert all of this
//! rather than hope.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};

use crate::error::{Error, Result};

use super::emulator::{Emulator, Modes, Size, Snapshot};
use super::profile::Profile;

/// How to tell the window there is something new to draw.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// How much output is interpreted under one hold of the emulator's lock.
///
/// Large enough that a flood is not mostly lock traffic; small enough that
/// the window, waiting to copy the grid, is never waiting long.
const READ_CHUNK: usize = 64 * 1024;

/// How long the last of a shell's output is given to arrive after it exits.
const DRAIN_GRACE: Duration = Duration::from_millis(60);

/// How long the waiter waits for the reader to notice the end.
///
/// Bounded because of the Unix case in the module documentation: a detached
/// grandchild can keep the reader alive indefinitely, and the exit status
/// must not wait on it.
const READER_GRACE: Duration = Duration::from_secs(2);

/// How a shell ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitStatus {
    pub code: u32,
    /// The signal that ended it, on platforms that have them.
    pub signal: Option<String>,
}

impl ExitStatus {
    pub fn success(&self) -> bool {
        self.code == 0 && self.signal.is_none()
    }
}

impl From<portable_pty::ExitStatus> for ExitStatus {
    fn from(status: portable_pty::ExitStatus) -> ExitStatus {
        ExitStatus { code: status.exit_code(), signal: status.signal().map(str::to_string) }
    }
}

/// Lock a mutex whether or not a thread panicked while holding it.
///
/// The emulator interprets bytes from arbitrary programs. If that ever
/// panics, the reader thread dies with the lock held and the mutex is
/// poisoned — and a poisoned mutex that the window `unwrap`s is a terminal
/// bug that takes the backup window down with it. The grid is plain data;
/// whatever state it was left in can still be drawn.
fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A count of the threads still serving a session.
#[derive(Default)]
struct Threads {
    live: Mutex<usize>,
    changed: Condvar,
}

/// Held by a thread for as long as it runs.
pub struct ThreadGuard(Arc<Shared>);

impl std::fmt::Debug for ThreadGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ThreadGuard")
    }
}

impl Drop for ThreadGuard {
    fn drop(&mut self) {
        *lock(&self.0.threads.live) -= 1;
        self.0.threads.changed.notify_all();
    }
}

struct Shared {
    emulator: Mutex<Emulator>,
    exit: Mutex<Option<ExitStatus>>,
    /// Output has arrived since the window last looked.
    dirty: AtomicBool,
    wake: Wake,
    threads: Threads,
    /// Where output goes *instead of* the emulator, for a session that is
    /// the far end of a relay. See [`Session::spawn_piped`].
    tap: Option<Tap>,
}

/// Somewhere to hand a shell's output on to, uninterpreted.
type Tap = Box<dyn Fn(&[u8]) + Send + Sync>;

impl Shared {
    /// Dirty from the start: a new terminal has never been drawn.
    fn new(size: Size, wake: Wake) -> Arc<Shared> {
        Shared::build(size, wake, None)
    }

    fn build(size: Size, wake: Wake, tap: Option<Tap>) -> Arc<Shared> {
        Arc::new(Shared {
            emulator: Mutex::new(Emulator::new(size.clamped())),
            exit: Mutex::new(None),
            dirty: AtomicBool::new(true),
            wake,
            threads: Threads::default(),
            tap,
        })
    }

    fn touch(&self) {
        if !self.dirty.swap(true, Ordering::SeqCst) {
            (self.wake)();
        }
    }
}

/// Where a backend delivers what the shell says.
///
/// A backend is whatever is on the far side of a [`Session`]: a local
/// pseudo-terminal, a relay to one in another process, or a script.
#[derive(Clone)]
pub struct Sink(Arc<Shared>);

impl std::fmt::Debug for Sink {
    /// Nothing inside is worth printing, and the grid is somebody's terminal.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sink")
    }
}

impl Sink {
    /// Feed output to the emulator. Returns what must be written back to the
    /// shell — the answers to anything it asked.
    pub fn output(&self, bytes: &[u8]) -> Vec<u8> {
        if let Some(tap) = &self.0.tap {
            // Somebody else is drawing this terminal, and they will answer
            // whatever it asks. Two interpreters would give two answers.
            tap(bytes);
            return Vec::new();
        }
        let replies = lock(&self.0.emulator).process(bytes);
        self.0.touch();
        replies
    }

    /// Record that the shell has ended. Always wakes the window: an exit is
    /// worth a repaint even in a tab nobody is looking at.
    pub fn exited(&self, status: ExitStatus) {
        *lock(&self.0.exit) = Some(status);
        self.0.dirty.store(true, Ordering::SeqCst);
        (self.0.wake)();
    }

    /// Register a thread, so that [`Session::close_and_wait`] waits for it.
    pub fn thread(&self) -> ThreadGuard {
        *lock(&self.0.threads.live) += 1;
        ThreadGuard(self.0.clone())
    }
}

/// The far side of a session.
///
/// None of these may block: they are called from the window's thread.
pub trait Backend: Send {
    /// Send input to the shell.
    fn write(&mut self, bytes: &[u8]);
    /// Tell the shell its terminal changed size.
    fn resize(&mut self, size: Size);
    /// Begin ending the session. Idempotent.
    fn close(&mut self);
}

/// One terminal.
pub struct Session {
    shared: Arc<Shared>,
    backend: Mutex<Box<dyn Backend>>,
    pid: Option<u32>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("pid", &self.pid)
            .field("exit", &self.exit_status())
            .finish_non_exhaustive()
    }
}

impl Session {
    /// Start `profile`'s shell in a pseudo-terminal of `size`.
    ///
    /// `cwd` is where it starts; without one, or with one that is not a
    /// directory any more, it starts in the user's home. `env` is added on
    /// top of the environment [`super::env::child_environment`] builds.
    pub fn spawn(
        profile: &Profile,
        size: Size,
        cwd: Option<&Path>,
        env: &[(String, String)],
        wake: Wake,
    ) -> Result<Session> {
        let size = size.clamped();
        let mut pid = None;
        let mut session = Session::with_backend(size, wake, |sink| {
            let (backend, child_pid) = PtyBackend::start(profile, size, cwd, env, sink)?;
            pid = child_pid;
            Ok(Box::new(backend))
        })?;
        session.pid = pid;
        Ok(session)
    }

    /// Start `profile`'s shell and hand its output on instead of
    /// interpreting it.
    ///
    /// For the far end of a relay ([`super::relay`]): the window that draws
    /// the terminal is in another process, so every byte the shell prints is
    /// passed to `output` untouched, this session's own screen stays blank,
    /// and nothing is answered here. `wake` is called when the shell ends and
    /// for nothing else.
    ///
    /// `output` is called on the thread that reads the pseudo-terminal. If
    /// it blocks, the shell is slowed, which is the point: that is how a
    /// reader that cannot keep up tells a writer.
    pub fn spawn_piped(
        profile: &Profile,
        size: Size,
        cwd: Option<&Path>,
        env: &[(String, String)],
        output: impl Fn(&[u8]) + Send + Sync + 'static,
        wake: Wake,
    ) -> Result<Session> {
        let size = size.clamped();
        let shared = Shared::build(size, wake, Some(Box::new(output)));
        let (backend, pid) = PtyBackend::start(profile, size, cwd, env, Sink(shared.clone()))?;
        Ok(Session { shared, backend: Mutex::new(Box::new(backend)), pid })
    }

    /// A session around any backend. `make` is handed the [`Sink`] its
    /// threads will deliver output to.
    pub fn with_backend(
        size: Size,
        wake: Wake,
        make: impl FnOnce(Sink) -> Result<Box<dyn Backend>>,
    ) -> Result<Session> {
        let shared = Shared::new(size, wake);
        let backend = make(Sink(shared.clone()))?;
        Ok(Session { shared, backend: Mutex::new(backend), pid: None })
    }

    /// A session with no shell behind it.
    ///
    /// What is "typed" is recorded in the returned [`Script`] and what the
    /// "shell" says is whatever is passed to [`Session::feed`]. This is what
    /// the screenshot gallery and the interface's tests run against: a real
    /// shell prints the date, the machine's name and whatever the user's
    /// profile script feels like, and none of that belongs in a test.
    pub fn scripted(size: Size, wake: Wake) -> (Session, Script) {
        let script = Script::default();
        let backend: Box<dyn Backend> = Box::new(script.clone());
        let shared = Shared::new(size, wake);
        (Session { shared, backend: Mutex::new(backend), pid: None }, script)
    }

    /// Deliver output as if the shell had written it.
    ///
    /// For scripted sessions, and for the one line a real session's owner
    /// writes into it locally (a note that the shell has exited).
    pub fn feed(&self, bytes: &[u8]) {
        let replies = Sink(self.shared.clone()).output(bytes);
        if !replies.is_empty() {
            self.write(&replies);
        }
    }

    /// Mark a scripted session's shell as having ended.
    pub fn finish(&self, status: ExitStatus) {
        Sink(self.shared.clone()).exited(status);
    }

    /// Send input to the shell. Never blocks; input to a shell that has
    /// exited goes nowhere.
    pub fn write(&self, bytes: &[u8]) {
        if !bytes.is_empty() {
            lock(&self.backend).write(bytes);
        }
    }

    /// Change the terminal's size, here and for the shell.
    pub fn resize(&self, size: Size) {
        let size = size.clamped();
        {
            let mut emulator = lock(&self.shared.emulator);
            if emulator.size() == size {
                return;
            }
            emulator.resize(size);
        }
        lock(&self.backend).resize(size);
        self.shared.touch();
    }

    pub fn size(&self) -> Size {
        lock(&self.shared.emulator).size()
    }

    /// Copy the screen out for drawing, and arm the next wake-up.
    ///
    /// The flag is cleared *before* the copy. Cleared after, output arriving
    /// between the two would be neither in the copy nor announced, and the
    /// last line of a command would sit undrawn until something else moved.
    pub fn snapshot(&self) -> Snapshot {
        self.shared.dirty.store(false, Ordering::SeqCst);
        lock(&self.shared.emulator).snapshot()
    }

    /// As [`Session::snapshot`], but `None` when nothing has changed since
    /// the snapshot whose generation is given — so a window that repainted
    /// because the mouse moved does not copy an unchanged grid.
    pub fn snapshot_if_changed(&self, generation: u64) -> Option<Snapshot> {
        self.shared.dirty.store(false, Ordering::SeqCst);
        let emulator = lock(&self.shared.emulator);
        (emulator.generation() != generation).then(|| emulator.snapshot())
    }

    /// Work on the emulator directly: scrolling, searching, copying text.
    pub fn with_emulator<R>(&self, work: impl FnOnce(&mut Emulator) -> R) -> R {
        work(&mut lock(&self.shared.emulator))
    }

    pub fn title(&self) -> String {
        lock(&self.shared.emulator).title().to_string()
    }

    /// How many times the shell has rung the bell.
    pub fn bells(&self) -> u64 {
        lock(&self.shared.emulator).bells()
    }

    pub fn modes(&self) -> Modes {
        lock(&self.shared.emulator).modes()
    }

    /// How the shell ended, once it has and all its output has been read.
    pub fn exit_status(&self) -> Option<ExitStatus> {
        lock(&self.shared.exit).clone()
    }

    pub fn is_running(&self) -> bool {
        self.exit_status().is_none()
    }

    /// The shell's process id, for a session that has a local process.
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Begin ending the session: close the terminal and stop the shell.
    ///
    /// Returns at once. Dropping the session does the same.
    pub fn close(&self) {
        lock(&self.backend).close();
    }

    /// End the session and wait for every thread serving it to finish.
    ///
    /// False if they had not all finished within `timeout`. The window never
    /// calls this — it has no reason to wait — but a test that cannot ask the
    /// question cannot notice a thread left blocked on a dead pipe.
    pub fn close_and_wait(&self, timeout: Duration) -> bool {
        self.close();
        let deadline = Instant::now() + timeout;
        let mut live = lock(&self.shared.threads.live);
        while *live > 0 {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            live = self
                .shared
                .threads
                .changed
                .wait_timeout(live, remaining)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        true
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

/// What a scripted session was asked to do.
#[derive(Debug, Clone, Default)]
pub struct Script {
    written: Arc<Mutex<Vec<u8>>>,
    size: Arc<Mutex<Option<Size>>>,
    closed: Arc<AtomicBool>,
}

impl Script {
    /// Everything written so far, leaving it in place.
    pub fn written(&self) -> Vec<u8> {
        lock(&self.written).clone()
    }

    /// Everything written since the last call.
    pub fn take_written(&self) -> Vec<u8> {
        std::mem::take(&mut lock(&self.written))
    }

    /// The last size the shell was told about, if it was ever told.
    pub fn resized_to(&self) -> Option<Size> {
        *lock(&self.size)
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

impl Backend for Script {
    fn write(&mut self, bytes: &[u8]) {
        lock(&self.written).extend_from_slice(bytes);
    }

    fn resize(&mut self, size: Size) {
        *lock(&self.size) = Some(size);
    }

    fn close(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

/// The master side of the pseudo-terminal, shared between the window (which
/// resizes it), the waiter and whoever closes the session (either of which
/// may be the one to close it).
type SharedMaster = Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>;

/// A shell in a local pseudo-terminal.
struct PtyBackend {
    /// The writer thread's queue. `None` once the session is closing.
    input: Option<mpsc::Sender<Vec<u8>>>,
    master: SharedMaster,
    killer: Option<Box<dyn ChildKiller + Send + Sync>>,
    sink: Sink,
}

impl PtyBackend {
    fn start(
        profile: &Profile,
        size: Size,
        cwd: Option<&Path>,
        env: &[(String, String)],
        sink: Sink,
    ) -> Result<(PtyBackend, Option<u32>)> {
        let failed = |what: &str, error: &dyn std::fmt::Display| {
            Error::Platform(format!("{what} for {}: {error}", profile.name))
        };

        let pair = native_pty_system()
            .openpty(PtySize { rows: size.rows, cols: size.cols, pixel_width: 0, pixel_height: 0 })
            .map_err(|e| failed("a terminal could not be created", &e))?;

        let launch = profile.launch(cwd.filter(|dir| dir.is_dir()));
        let mut command = CommandBuilder::new(&launch.program);
        command.args(&launch.args);
        // Not the environment `CommandBuilder` assembled for itself: the one
        // this crate builds, tests and documents. See `terminal::env`.
        command.env_clear();
        for (name, value) in super::env::child_environment(env) {
            command.env(name, value);
        }
        if let Some(dir) = launch.cwd.or_else(home_dir) {
            command.cwd(dir);
        }

        let mut child = pair
            .slave
            .spawn_command(command)
            .map_err(|e| failed("the shell could not be started", &e))?;
        // The child has its own handle on the slave side. Ours would keep the
        // terminal open after the shell exits, which on Unix is exactly what
        // stops the reader from ever seeing the end.
        drop(pair.slave);

        let pid = child.process_id();
        let mut killer = child.clone_killer();
        let streams = pair
            .master
            .try_clone_reader()
            .and_then(|reader| pair.master.take_writer().map(|writer| (reader, writer)));
        let (reader, writer) = match streams {
            Ok(streams) => streams,
            Err(e) => {
                let _ = killer.kill();
                return Err(failed("the terminal's streams could not be opened", &e));
            }
        };

        let master: SharedMaster = Arc::new(Mutex::new(Some(pair.master)));
        let (input, queue) = mpsc::channel::<Vec<u8>>();
        let (reader_done, reader_finished) = mpsc::channel::<()>();

        let spawned = (|| -> std::io::Result<()> {
            let guard = sink.thread();
            let replies = input.clone();
            let output = sink.clone();
            std::thread::Builder::new().name("sb-term-read".into()).spawn(move || {
                let _guard = guard;
                read_loop(reader, &output, &replies);
                let _ = reader_done.send(());
            })?;

            let guard = sink.thread();
            std::thread::Builder::new().name("sb-term-write".into()).spawn(move || {
                let _guard = guard;
                write_loop(writer, queue);
            })?;

            let guard = sink.thread();
            let exited = sink.clone();
            let waiter_master = master.clone();
            std::thread::Builder::new().name("sb-term-wait".into()).spawn(move || {
                let _guard = guard;
                let status = child
                    .wait()
                    .map(ExitStatus::from)
                    .unwrap_or(ExitStatus { code: 1, signal: None });
                // See the module documentation: closing the terminal here is
                // what lets the reader finish, and it must not be done on the
                // reader's own thread.
                std::thread::sleep(DRAIN_GRACE);
                drop(lock(&waiter_master).take());
                let _ = reader_finished.recv_timeout(READER_GRACE);
                exited.exited(status);
            })?;
            Ok(())
        })();

        let mut backend = PtyBackend { input: Some(input), master, killer: Some(killer), sink };
        if let Err(e) = spawned {
            // Whatever did start is stopped the ordinary way.
            backend.close();
            return Err(failed("the terminal's threads could not be started", &e));
        }
        Ok((backend, pid))
    }
}

/// Output: PTY to emulator, until the PTY ends.
fn read_loop(mut reader: Box<dyn Read + Send>, sink: &Sink, replies: &mpsc::Sender<Vec<u8>>) {
    let mut buffer = vec![0u8; READ_CHUNK];
    loop {
        match reader.read(&mut buffer) {
            // The end: every handle on the other side is closed.
            Ok(0) => break,
            Ok(read) => {
                let answer = sink.output(&buffer[..read]);
                if !answer.is_empty() {
                    let _ = replies.send(answer);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            // A broken pipe on Windows and `EIO` on Linux are how a closed
            // pseudo-terminal says "the end". Neither is worth reporting.
            Err(_) => break,
        }
    }
}

/// Input: queue to PTY, until the queue closes or the PTY stops taking it.
fn write_loop(mut writer: Box<dyn Write + Send>, queue: mpsc::Receiver<Vec<u8>>) {
    for bytes in queue {
        if writer.write_all(&bytes).and_then(|()| writer.flush()).is_err() {
            break;
        }
    }
}

impl Backend for PtyBackend {
    fn write(&mut self, bytes: &[u8]) {
        if let Some(input) = &self.input {
            let _ = input.send(bytes.to_vec());
        }
    }

    fn resize(&mut self, size: Size) {
        if let Some(master) = lock(&self.master).as_ref() {
            let _ = master.resize(PtySize {
                rows: size.rows,
                cols: size.cols,
                pixel_width: 0,
                pixel_height: 0,
            });
        }
    }

    fn close(&mut self) {
        self.input = None;
        let Some(mut killer) = self.killer.take() else {
            return;
        };
        let master = self.master.clone();
        let guard = self.sink.thread();
        let work = move || {
            let _guard = guard;
            // The terminal first: on Windows that is what ends everything
            // attached to it. Then the shell itself, in case it was not
            // listening.
            drop(lock(&master).take());
            let _ = killer.kill();
        };
        // Off the caller's thread, because closing a pseudoconsole can take
        // as long as its clients take to leave.
        if let Err(error) = std::thread::Builder::new().name("sb-term-close".into()).spawn(work) {
            tracing::warn!(%error, "could not start a thread to close a terminal");
            // The closure was consumed by the failed spawn, and with it the
            // master's last reference from here; the process handles close
            // when this backend is dropped.
        }
    }
}

impl Drop for PtyBackend {
    fn drop(&mut self) {
        self.close();
    }
}

/// Where a terminal starts when nobody said.
fn home_dir() -> Option<PathBuf> {
    directories::UserDirs::new().map(|dirs| dirs.home_dir().to_path_buf()).filter(|d| d.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::profile::{Group, ProfileKind};
    use std::sync::atomic::AtomicUsize;

    /// The far end of a relay keeps no screen and answers no questions: the
    /// window in the other process does both.
    #[test]
    fn a_piped_shell_hands_its_output_on_and_interprets_none_of_it() {
        let (profile, env) = plain_shell();
        let heard = Arc::new(Mutex::new(Vec::<u8>::new()));
        let wakes = Arc::new(AtomicUsize::new(0));
        let session = {
            let heard = heard.clone();
            let wakes = wakes.clone();
            Session::spawn_piped(
                &profile,
                Size::DEFAULT,
                None,
                &env,
                move |bytes| lock(&heard).extend_from_slice(bytes),
                Arc::new(move || {
                    wakes.fetch_add(1, Ordering::SeqCst);
                }),
            )
            .expect("a shell")
        };
        session.write(b"echo piped-ok\r");
        // A pseudoconsole asks where the cursor is before it passes anything
        // on, and waits to be told. Nobody is drawing here, so the test
        // answers as the far window would — which is the arrangement under
        // test: the question comes out of the tap and the answer goes in as
        // ordinary input.
        let mut answered = 0;
        wait_until("the echo to be handed on", || {
            let text = String::from_utf8_lossy(&lock(&heard)).into_owned();
            let asked = text.matches("\x1b[6n").count();
            while answered < asked {
                session.write(b"\x1b[1;1R");
                answered += 1;
            }
            // Once as it was typed, once as the answer.
            text.matches("piped-ok").count() >= 2
        });
        assert_eq!(session.snapshot().text().trim(), "", "the far end drew a screen of its own");
        assert_eq!(wakes.load(Ordering::SeqCst), 0, "output woke somebody who is not drawing");

        session.write(b"exit\r");
        wait_until("the exit", || session.exit_status().is_some());
        assert!(wakes.load(Ordering::SeqCst) >= 1, "nobody was told the shell had ended");
        assert!(session.close_and_wait(PATIENCE));
    }

    /// Generous, because a CI runner starting a console host from cold can
    /// take seconds; bounded, because a test that can hang is a test that
    /// will.
    const PATIENCE: Duration = Duration::from_secs(60);

    fn no_wake() -> Wake {
        Arc::new(|| {})
    }

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A shell that reads no startup files and writes no history.
    ///
    /// The tests must not run the developer's profile script or append to
    /// their shell history, so this is not one of the discovered profiles: it
    /// is the plainest shell the platform has, told to stay out of the home
    /// directory.
    fn plain_shell() -> (Profile, Vec<(String, String)>) {
        if cfg!(windows) {
            let root = std::env::var("SystemRoot").expect("SystemRoot");
            let profile = Profile {
                id: "test".into(),
                name: "test shell".into(),
                kind: ProfileKind::CommandPrompt,
                program: PathBuf::from(root).join("System32").join("cmd.exe"),
                // No AutoRun commands from the registry.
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

    fn spawn_plain(wake: Wake) -> Session {
        let (profile, env) = plain_shell();
        let cwd = std::env::temp_dir();
        Session::spawn(&profile, Size { cols: 100, rows: 30 }, Some(&cwd), &env, wake)
            .expect("the platform's own shell starts")
    }

    /// The command as typed must not contain the text it prints, or seeing
    /// that text proves only that the shell echoes what is typed.
    fn echo_marker() -> &'static str {
        if cfg!(windows) {
            // `^` escapes the next character and is itself removed.
            "echo sb-^marker-^7f3a\r"
        } else {
            // Two adjacent quoted strings are one word.
            "echo sb-'marker'-'7f3a'\r"
        }
    }

    /// The whole path, once: a real shell in a real pseudo-terminal runs a
    /// command, its output is interpreted into the grid, it exits with the
    /// status it was asked for, and nothing is left running.
    #[test]
    fn a_real_shell_runs_a_command_and_reports_how_it_ended() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = wakes.clone();
        let session = spawn_plain(Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }));
        assert!(session.pid().is_some());
        assert!(session.is_running());

        session.write(echo_marker().as_bytes());
        wait_until("the command's output", || session.snapshot().text().contains("sb-marker-7f3a"));
        assert!(wakes.load(Ordering::SeqCst) > 0, "output arrived without waking the window");

        session.write(b"exit 7\r");
        wait_until("the shell to exit", || session.exit_status().is_some());
        assert_eq!(session.exit_status(), Some(ExitStatus { code: 7, signal: None }));

        assert!(
            session.close_and_wait(PATIENCE),
            "a thread was still serving a terminal whose shell had exited"
        );
    }

    /// The hang this module's documentation is about: a shell that is still
    /// running when its terminal is closed.
    #[test]
    fn closing_a_terminal_stops_its_shell_and_every_thread_serving_it() {
        let session = spawn_plain(no_wake());
        let pid = session.pid().expect("a local shell has a process id");
        wait_until("the shell's prompt", || !session.snapshot().text().trim().is_empty());
        assert!(process_exists(pid), "the shell was not running to begin with");

        assert!(session.close_and_wait(PATIENCE), "closing a terminal left a thread blocked on it");
        wait_until("the shell process to be gone", || !process_exists(pid));
        // Input after the end goes nowhere, quietly.
        session.write(b"echo too late\r");
        session.close();
    }

    #[test]
    fn dropping_a_terminal_stops_its_shell() {
        let session = spawn_plain(no_wake());
        let pid = session.pid().expect("a local shell has a process id");
        wait_until("the shell's prompt", || !session.snapshot().text().trim().is_empty());
        drop(session);
        wait_until("the shell process to be gone", || !process_exists(pid));
    }

    #[test]
    fn a_shell_that_does_not_exist_is_an_error_and_not_a_session() {
        let profile = Profile {
            id: "missing".into(),
            name: "Missing".into(),
            kind: ProfileKind::Unix,
            program: std::env::temp_dir().join("superbackup-no-such-shell-7f3a"),
            args: Vec::new(),
            group: Group::Shells,
        };
        let outcome = Session::spawn(&profile, Size::DEFAULT, None, &[], no_wake());
        let error = outcome.expect_err("there is no such program");
        assert!(error.to_string().contains("Missing"), "{error}");
    }

    fn process_exists(pid: u32) -> bool {
        use sysinfo::{Pid, ProcessesToUpdate, System};
        let mut system = System::new();
        let pid = Pid::from_u32(pid);
        system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
        system.process(pid).is_some()
    }

    #[test]
    fn a_scripted_session_shows_what_it_is_fed_and_records_what_is_typed() {
        let (session, script) = Session::scripted(Size { cols: 40, rows: 5 }, no_wake());
        session.feed(b"PS C:\\> \x1b[32mgit\x1b[0m status");
        assert_eq!(session.snapshot().row_text(0), "PS C:\\> git status");

        session.write(b"ls\r");
        assert_eq!(script.take_written(), b"ls\r");
        assert_eq!(script.take_written(), b"");

        session.resize(Size { cols: 60, rows: 10 });
        assert_eq!(script.resized_to(), Some(Size { cols: 60, rows: 10 }));
        assert_eq!(session.size(), Size { cols: 60, rows: 10 });

        assert!(session.is_running());
        session.finish(ExitStatus { code: 0, signal: None });
        assert!(!session.is_running());

        drop(session);
        assert!(script.is_closed());
    }

    /// The shell asked a question in its output; the answer goes to its input.
    #[test]
    fn a_question_in_the_output_is_answered_on_the_input() {
        let (session, script) = Session::scripted(Size::DEFAULT, no_wake());
        session.feed(b"abc\x1b[6n");
        assert_eq!(script.take_written(), b"\x1b[1;4R");
    }

    /// However much arrives between two frames, the window is woken once.
    #[test]
    fn a_flood_of_output_wakes_the_window_once_per_look() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = wakes.clone();
        let (session, _script) = Session::scripted(
            Size::DEFAULT,
            Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            }),
        );
        // A new session is dirty until first drawn, so nothing has been
        // announced yet.
        let _ = session.snapshot();
        for n in 0..1_000 {
            session.feed(format!("line {n}\r\n").as_bytes());
        }
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        let _ = session.snapshot();
        session.feed(b"more");
        assert_eq!(wakes.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn an_unchanged_screen_is_not_copied_again() {
        let (session, _script) = Session::scripted(Size::DEFAULT, no_wake());
        session.feed(b"x");
        let first = session.snapshot();
        assert!(session.snapshot_if_changed(first.generation).is_none());
        session.feed(b"y");
        let second = session.snapshot_if_changed(first.generation).expect("it changed");
        assert_eq!(second.row_text(0), "xy");
    }

    #[test]
    fn resizing_to_the_size_it_already_is_tells_the_shell_nothing() {
        let (session, script) = Session::scripted(Size { cols: 80, rows: 24 }, no_wake());
        session.resize(Size { cols: 80, rows: 24 });
        assert_eq!(script.resized_to(), None);
    }

    /// A panic while interpreting output must not take the window with it.
    #[test]
    fn a_poisoned_lock_is_still_a_lock() {
        let mutex = Arc::new(Mutex::new(5));
        let poisoner = mutex.clone();
        let _ = std::thread::spawn(move || {
            let _held = poisoner.lock().expect("first lock");
            panic!("poisoning the mutex on purpose");
        })
        .join();
        assert!(mutex.is_poisoned());
        assert_eq!(*lock(&mutex), 5);
    }
}
