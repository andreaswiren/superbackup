//! Docker containers and WSL distributions, as things to back up.
//!
//! # What this module is
//!
//! The engine room for two features that look alike from the outside — pick
//! some containers, or a Linux distribution, and get them back later — and
//! are nothing alike underneath. Neither is a folder. A container is an
//! image, a configuration document, some volumes that only exist inside the
//! engine, and a network or two; a distribution is a virtual disk that WSL
//! will only hand over after stopping everything running in it.
//!
//! # What uses it
//!
//! The daemon lists, inspects, starts and stops containers and lists
//! distributions through this module (`containers.*` and `wsl.*` in
//! [`crate::ipc::protocol`]), and that is all so far: there is no job type
//! and nothing is backed up or restored. That order is deliberate. Every
//! decision in here was made against measurements written up in
//! `docs/design/CONTAINERS.md`, and the planner, the manifest and the journal
//! are meant to be reviewed as pure logic before any of them is allowed to
//! stop somebody's database.
//!
//! # The parts
//!
//! | Module | What it does | Talks to the outside? |
//! |---|---|---|
//! | [`docker`] | Finds engines, speaks the Engine API | the engine's pipe or socket |
//! | [`plan`] | Turns a selection into ordered steps, and a manifest into a restore | no — pure |
//! | [`manifest`] | The versioned index written into every snapshot | no — pure |
//! | [`journal`] | Remembers which containers a run stopped, across a crash | one file |
//! | [`wsl`] | Reads WSL's listing and registry, builds `wsl.exe` command lines | reads only; **executes nothing** |
//! | [`term`] | Builds the command line for "open terminal" | no — pure |
//! | [`powers`] | Says what a recorded container would be allowed to do, before it is made | reads the staged descriptions |
//! | [`view`] | Decides what of all this may be told to another process | no — pure |
//! | [`host`] | Looks at the real machine: finds engines, runs the two read-only `wsl.exe` calls | reads only |
//!
//! # The rule everything here follows
//!
//! **Nothing the user did not ask for is touched.** A container outside the
//! selection is never stopped, even when stopping it would make a copy
//! safer; the planner says so in a warning instead. A helper container is
//! always labelled as ours and only something carrying that label is ever
//! removed. A distribution name never reaches a command line without passing
//! the same rule WSL itself applies to names.

pub mod backup;
pub mod docker;
pub mod host;
pub mod journal;
pub mod manifest;
pub mod plan;
pub mod powers;
pub mod restore;
pub mod restore_body;
pub mod tarsafe;
pub mod term;
pub mod view;
pub mod wsl;
pub mod wsl_backup;
pub mod wsl_restore;
