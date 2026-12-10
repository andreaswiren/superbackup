//! A terminal, without a window: shells in pseudo-terminals, and what they
//! have drawn.
//!
//! The interface's terminal panel is a view of this module. Everything that
//! can be decided without pixels is decided here, where it can be tested by
//! reading bytes: which shells exist, what environment they start with, what
//! their output means, and what a key press sends back.
//!
//! ```text
//!  profile   which shells this machine has, and how each is started
//!  env       the environment a new one gets (a fresh PATH, on Windows)
//!  session   one running shell: the PTY, its threads, a clean ending
//!  emulator  the screen the shell thinks it is drawing on
//!  keys      keys, pastes and the mouse, as the bytes a shell expects
//!  relay     a session whose shell is in another process: the frames
//!  elevation an administrator's shell on Windows, and what guards it
//! ```
//!
//! The last two are how a window that is not an administrator's shows a
//! shell that is. [`elevation`] is the one to read first: it says what is
//! checked, what is not, and what a reader should not assume.
//!
//! # Why `portable-pty`
//!
//! A pseudo-terminal is three unrelated APIs: ConPTY on Windows, `openpty`
//! and a correctly ordered `setsid`/`TIOCSCTTY`/`fork` on Linux, and the same
//! with different constants on macOS. `portable-pty` is the implementation
//! WezTerm ships on all three, MIT-licensed, and it is the one place in this
//! feature where writing our own would mean writing `unsafe` process-creation
//! code three times and testing it on one machine. This crate contains no
//! `unsafe` for pseudo-terminals at all as a result. (What `unsafe` there is
//! for terminals is in `platform::pty`, and is the handful of Windows calls
//! an administrator terminal needs: asking for elevation, and finding out
//! which program is at the other end of a pipe.)
//!
//! Two things about it are worth knowing, and both are handled rather than
//! hoped about:
//!
//! * It does not close a pseudoconsole when the shell exits, so on Windows a
//!   thread reading its output never sees the end. [`session`] closes it,
//!   from the right thread; that module's documentation is the long version.
//! * On Windows it looks for a `conpty.dll` to load in preference to the
//!   system's own, by bare name, which means the ordinary DLL search order.
//!   For this process that crosses no boundary — anything able to plant that
//!   file is already running as the user. For a process running *elevated* it
//!   would, which is why an elevated terminal host restricts its DLL search
//!   to the system directory before it touches this crate.
//!
//! # Why `vt100` and not `alacritty_terminal`
//!
//! Both are maintained and both would work. The question was what each brings
//! into a binary that holds every backup key its user owns.
//!
//! `vt100` is a parser and a grid: itself, `vte`, `unicode-width` and
//! `itoa`. It does scrollback, wide and combining characters, 256-colour and
//! 24-bit colour, the alternate screen, bracketed paste, the mouse-reporting
//! modes, and cursor styles, and it reports the sequences it does not handle
//! through a callback — which is how this module answers the terminal's
//! questions ([`emulator`]) without patching it.
//!
//! `alacritty_terminal` is a terminal *application's* core. It has things
//! `vt100` lacks — re-wrapping text when the width changes, selection and
//! regex search built in — and it brings its own PTY layer, event loop,
//! `polling`, `signal-hook`, `rustix-openpty` and friends to do it: an order
//! of magnitude more code in the dependency tree, most of it duplicating
//! `portable-pty` and none of it reachable from a bottom panel in a backup
//! tool.
//!
//! What `vt100` costs, honestly: resizing truncates or pads lines instead of
//! re-wrapping them, so old output keeps the shape it was printed in; and a
//! handful of rarer sequences (synchronised output, hyperlinks, sixel) are
//! ignored. Selection and search are a few hundred lines here, written
//! against stable line ids so they survive scrolling. If the panel ever needs
//! to be a full terminal emulator, [`emulator::Emulator`] is the only type
//! that knows which crate is underneath.
//!
//! # What is deliberately not here
//!
//! No colours and no fonts. A cell says "palette entry 4" or "the default
//! background"; what that looks like is the window's theme's business, so a
//! terminal re-themes with the rest of the application for free.

pub mod elevation;
pub mod emulator;
pub mod env;
pub mod keys;
pub mod profile;
pub mod relay;
pub mod session;

pub use emulator::{
    Attrs, Cell, Color, Cursor, CursorShape, Emulator, LineId, Match, Modes, MouseEncoding,
    MouseMode, Point, Scroll, Size, Snapshot,
};
pub use profile::{Group, Profile, ProfileKind};
pub use session::{ExitStatus, Script, Session, Wake};
