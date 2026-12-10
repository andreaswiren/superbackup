//! `superbackup pty-host`: the elevated half of an administrator terminal.
//!
//! Windows only, hidden, and not for people. The window's terminal dock asks
//! Windows to start this behind the elevation prompt; it connects back to
//! the window that asked, runs one shell in a pseudo-terminal, and relays
//! it until either of them goes away.
//!
//! Everything that matters about it — what it will and will not run, what
//! it checks about the window, why the window listens and this connects, and
//! what none of that protects against — is in
//! `superbackup_core::terminal::elevation`. This file is the dozen lines
//! between the command line and that.
//!
//! # What is on its command line
//!
//! A channel's name and a shell's id. There is no flag that takes a program,
//! an argument list, a directory or an environment, and the tests below read
//! the parser to keep it that way: a process with fewer rights builds this
//! command line, so anything it could say here it could say to an
//! administrator.

use std::process::ExitCode;

use superbackup_core::platform::pty::restrict_dll_search;
use superbackup_core::terminal::elevation;

use super::args::PtyHostArgs;

/// Run the host. Returns when the shell has exited or the window has gone.
///
/// Nothing is read before this: no configuration, no paths, no daemon. The
/// host needs none of them and an elevated process should open nothing it
/// does not need.
pub fn run(args: &PtyHostArgs) -> ExitCode {
    // First, before anything can ask for a library by name. See
    // `restrict_dll_search` for which library and why.
    if !restrict_dll_search() {
        eprintln!("superbackup: could not restrict where libraries are loaded from");
        return ExitCode::from(super::exit::FAILED as u8);
    }
    match elevation::host_main(&args.handover, &args.profile) {
        Ok(()) => ExitCode::SUCCESS,
        // To a console nobody can see: the window is told by the connection
        // closing, and says so itself.
        Err(error) => {
            eprintln!("superbackup: {error}");
            ExitCode::from(super::exit::FAILED as u8)
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::*;
    use crate::cli::{Cli, Command};

    const CHANNEL: &str = "superbackup-pty-0123456789abcdef0123456789abcdef";

    /// The command line as the window builds it, split the way it was put
    /// together: on the spaces between arguments, with the quotes removed.
    /// The values cannot contain either, which is the point of the checks
    /// in `host_arguments`, and is asserted here by counting the pieces.
    fn argv(line: &str) -> Vec<String> {
        let pieces: Vec<String> =
            line.split(' ').map(|piece| piece.trim_matches('"').to_string()).collect();
        assert_eq!(pieces.len(), 5, "{line}");
        std::iter::once("superbackup".to_string()).chain(pieces).collect()
    }

    #[test]
    fn the_command_line_the_window_builds_is_the_one_the_host_reads() {
        for id in elevation::ELEVATABLE {
            let line = elevation::host_arguments(CHANNEL, id).expect("a command line");
            let parsed = Cli::try_parse_from(argv(&line)).expect("the host's own arguments");
            let Some(Command::PtyHost(args)) = parsed.command else {
                panic!("{line} did not reach the host");
            };
            assert_eq!(args.handover, CHANNEL);
            assert_eq!(args.profile, id);
        }
    }

    /// Two values, both required, and nothing else that takes one. If this
    /// fails, somebody has given a less privileged process another thing to
    /// say to an elevated one.
    #[test]
    fn the_host_takes_a_channel_and_a_shell_id_and_nothing_else_of_its_own() {
        let mut cli = Cli::command();
        cli.build();
        let host = cli.find_subcommand(elevation::HOST_COMMAND).expect("the host subcommand");
        assert!(host.is_hide_set(), "the host is not for people and must not be listed");
        let mut own: Vec<&str> = host
            .get_arguments()
            .filter(|arg| !arg.is_global_set())
            .map(|arg| arg.get_id().as_str())
            .filter(|id| !matches!(*id, "help" | "version"))
            .collect();
        own.sort_unstable();
        assert_eq!(own, ["handover", "profile"]);
        assert_eq!(host.get_subcommands().count(), 0);

        for incomplete in [
            vec!["superbackup", "pty-host"],
            vec!["superbackup", "pty-host", "--handover", CHANNEL],
            vec!["superbackup", "pty-host", "--profile", "cmd"],
        ] {
            assert!(
                Cli::try_parse_from(incomplete.clone()).is_err(),
                "{incomplete:?} was accepted"
            );
        }
        for extra in [
            vec!["--command", "calc.exe"],
            vec!["--cwd", r"C:\Users\Public"],
            vec!["--", "calc.exe"],
            vec!["calc.exe"],
        ] {
            let mut line =
                vec!["superbackup", "pty-host", "--handover", CHANNEL, "--profile", "cmd"];
            line.extend(extra.iter().copied());
            assert!(Cli::try_parse_from(line.clone()).is_err(), "{line:?} was accepted");
        }
    }

    /// Run by hand with nothing listening, the host has nobody to serve and
    /// fails. Nothing is started and nothing is elevated: the channel names
    /// are refused or unanswered.
    ///
    /// This calls what [`run`] calls rather than `run` itself, which would
    /// narrow the library search of the whole test process on its way in.
    #[test]
    fn a_host_with_nobody_to_serve_fails_and_starts_nothing() {
        for (handover, profile) in [
            // Not a channel name at all.
            (r"..\..\pipe\somebody-elses", "cmd"),
            // A well-formed one that nobody opened.
            (CHANNEL, "cmd"),
            // A shell the host does not run.
            (CHANNEL, r"C:\Windows\System32\calc.exe"),
        ] {
            assert!(
                elevation::host_main(handover, profile).is_err(),
                "a host was started for {handover:?} and {profile:?}"
            );
        }
    }
}
