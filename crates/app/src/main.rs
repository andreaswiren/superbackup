//! superbackup — one executable, several personalities.
//!
//! | Invocation | Role |
//! |---|---|
//! | `superbackup` | Tray icon + scheduler + IPC server, in one process |
//! | `superbackup gui` | Open the window, or focus the running instance |
//! | `superbackup daemon` | Headless scheduler + IPC server, no tray |
//! | `superbackup service run` | Service entry point, invoked by the OS |
//! | anything else | Thin client: ask the running instance, print the answer |
//!
//! There is one executable to install, sign and update, and a user's mental
//! model is "superbackup is running or it isn't" rather than "which of the four
//! superbackup processes is the broken one".
//!
//! The CLI never opens a repository or touches the vault. Only one process
//! ever holds that role, because two processes driving one Kopia repository
//! risks corrupting it. See `docs/ARCHITECTURE.md`.

// This binary is deliberately a **console** application on Windows, even though
// its default mode is a tray icon.
//
// The obvious choice is `windows_subsystem = "windows"`, and it was wrong. A
// GUI-subsystem process has no console, so `superbackup status` typed at a
// PowerShell prompt printed nothing at all — and worse, the shell does not
// *wait* for a GUI-subsystem process, so it returned immediately and never set
// an exit code. A CLI that prints nothing and reports no status is not a CLI,
// and this one is a headline feature that an agent is meant to drive.
//
// So: console subsystem, and the tray and GUI detach from the console at
// startup (see `detach_console`). The cost is one brief console flash when the
// tray is launched from Explorer or at login. The alternative cost was a silent
// CLI in every terminal, which is far worse.

mod build;
mod cli;
mod daemon;
mod gui;
mod service;
mod tray;

use std::process::ExitCode;

use clap::Parser;
use superbackup_core::paths::Paths;

/// Release the console this process was given, for modes that have a window
/// instead of a terminal.
///
/// The tray and the GUI are long-lived and must not hold a console open behind
/// them. `FreeConsole` closes it immediately; when the process was launched
/// from an existing terminal there is nothing to close and this is a no-op that
/// simply detaches.
#[cfg(windows)]
fn detach_console() {
    use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};

    // SAFETY: both calls take no memory we own. Hiding before freeing keeps the
    // window from lingering for a frame on slower machines.
    unsafe {
        let window = GetConsoleWindow();
        if !window.is_null() {
            ShowWindow(window, SW_HIDE);
        }
        FreeConsole();
    }
}

/// Is an instance already answering for this installation?
///
/// Asked once, at the one moment two of them could be started: after a first
/// run, when the setup window has already started one.
fn daemon_is_listening(paths: &Paths) -> bool {
    let endpoint = paths.ipc_endpoint();
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
        // No runtime to ask with. Saying "no" keeps the old behaviour, which
        // is the safe direction: at worst the single-instance guard refuses.
        return false;
    };
    runtime
        .block_on(superbackup_core::ipc::client::Client::connect_with(
            &endpoint,
            std::time::Duration::from_secs(2),
        ))
        .is_ok()
}

fn main() -> ExitCode {
    let parsed = cli::Cli::parse();

    // -- terminal dock: the elevated half of an administrator terminal.
    // Answered here, before a path is resolved or a file is read: it runs
    // with more rights than whoever started it and needs none of that.
    #[cfg(windows)]
    if let Some(cli::Command::PtyHost(args)) = &parsed.command {
        return cli::pty_host::run(args);
    }

    // Modes that own a window rather than a terminal give the console back.
    // `daemon` deliberately keeps it: it logs to stdout and is usually run in a
    // terminal on purpose.
    #[cfg(windows)]
    if matches!(parsed.command, None | Some(cli::Command::Gui(_))) {
        detach_console();
    }
    let global = parsed.global.clone();

    let paths = match resolve_paths(&global) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("superbackup: {e}");
            if let Some(hint) = e.hint() {
                eprintln!("  {hint}");
            }
            return ExitCode::from(cli::exit::USAGE as u8);
        }
    };

    if matches!(parsed.command, None | Some(cli::Command::Gui(_)) | Some(cli::Command::Daemon(_))) {
        remember_this_root(&paths, &global);
    }

    match parsed.command {
        // No subcommand: the tray, the scheduler and the IPC server, together.
        //
        // Except on a first run. The daemon refuses to start without a vault,
        // and a vault needs a passphrase only a human can supply — so before
        // this, double-clicking the executable on a fresh machine printed
        // "run `superbackup init`" to a console that had already been detached
        // and exited. No window, no tray icon, no message: the primary way the
        // application is launched did nothing at all. So a first run opens the
        // setup window instead, and the tray starts once it has a vault.
        None => {
            if superbackup_core::config::is_initialised(&paths) {
                daemon::run_foreground(paths, &global, daemon::Surface::Tray)
            } else {
                #[cfg(windows)]
                detach_console();
                let code = gui::open_or_focus(paths.clone(), &global, &Default::default());
                // Setup may have been abandoned; only go on if it finished.
                //
                // And only if nothing is already listening. The window starts
                // a daemon of its own the moment the vault exists, so that the
                // rest of setup has something to talk to — starting a second
                // one here would meet the first one's single-instance guard
                // and report a failure at the end of a setup that worked.
                if code == ExitCode::SUCCESS
                    && superbackup_core::config::is_initialised(&paths)
                    && !daemon_is_listening(&paths)
                {
                    daemon::run_foreground(paths, &global, daemon::Surface::Tray)
                } else {
                    code
                }
            }
        }

        Some(cli::Command::Daemon(args)) => {
            let surface =
                if args.no_tray { daemon::Surface::Headless } else { daemon::Surface::Tray };
            daemon::run_foreground(paths, &global, surface)
        }

        Some(cli::Command::Gui(ref args)) => gui::open_or_focus(paths, &global, args),

        Some(cli::Command::Service(cli::args::ServiceCommand::Run)) => {
            service::run_as_service(paths, &global)
        }

        // Answered in-process: these describe the binary itself and must work
        // with no daemon running, no configuration, and no vault.
        // Answered before anything else starts: this runs as a child of
        // ssh-keygen, which is waiting on one line of output, and a daemon
        // connection or a config read here would be a hang inside a key
        // generation. Nothing is logged — the whole point is the passphrase
        // going nowhere but ssh-keygen's own pipe.
        Some(cli::Command::Askpass) => {
            match std::env::var(superbackup_core::credentials::keygen::ASKPASS_ENV) {
                Ok(passphrase) => {
                    println!("{passphrase}");
                    ExitCode::SUCCESS
                }
                // No variable means this was run by hand, or by an ssh that
                // wanted a passphrase superbackup was not supplying. Refusing
                // is right: printing an empty line would be answering a prompt
                // this process knows nothing about.
                Err(_) => ExitCode::from(cli::exit::FAILED as u8),
            }
        }
        Some(cli::Command::Schema) => match cli::Schema::generate().to_json() {
            Ok(json) => {
                println!("{json}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("superbackup: could not render schema: {e}");
                ExitCode::from(cli::exit::FAILED as u8)
            }
        },

        Some(cli::Command::Version) => {
            let info = build::identity();
            if global.json {
                match serde_json::to_string_pretty(&info) {
                    Ok(s) => println!("{s}"),
                    Err(e) => {
                        eprintln!("superbackup: {e}");
                        return ExitCode::from(cli::exit::FAILED as u8);
                    }
                }
            } else {
                // `build::long()`, not a second hand-rolled format of the
                // same fields: this line is what gets pasted into a bug
                // report, and re-deriving it here is how it came to omit the
                // commit — leaving a build from a working tree three commits
                // past the tag indistinguishable from the release.
                println!("{}", build::long());
            }
            ExitCode::SUCCESS
        }

        // Everything else is a request to the running instance.
        Some(command) => cli::execute(command, global, paths),
    }
}

/// Honour `--home` / `SUPERBACKUP_HOME`, and pick the per-user or the
/// machine-wide layout.
///
/// With nothing named, an interactive launch reopens the installation it was
/// last pointed at rather than the default one. Two installations are
/// indistinguishable from the outside — same icon, same window, same "Locked"
/// screen — and the master passphrase of one is simply wrong for the other, so
/// landing on the wrong one presents as a passphrase that has stopped working.
/// See [`Paths::discover_last_used`].
fn resolve_paths(global: &cli::GlobalArgs) -> superbackup_core::Result<Paths> {
    let paths = match (&global.home, global.service) {
        (Some(root), service) => Paths::rooted_at(root.clone(), service),
        (None, true) => Paths::for_service()?,
        (None, false) => Paths::discover_last_used()?,
    };
    Ok(paths)
}

/// Write down which installation this launch opened, for the next one that is
/// given no `--home`.
///
/// Only for the surfaces that *are* the application — the tray, the window,
/// the daemon. A one-shot `superbackup status --home X` is a question about an
/// installation, not a move to it, and should not change where tomorrow's
/// double-click lands.
///
/// Only for a layout with a single root, which the per-user default has not:
/// its configuration and its data live in different trees, so there is nothing
/// to write down — and nothing needs writing down, because that is where a
/// launch with no pointer goes anyway.
///
/// Never for the service, which is given its root by whoever installed it.
fn remember_this_root(paths: &Paths, global: &cli::GlobalArgs) {
    if global.service || paths.service_scope {
        return;
    }
    let Some(root) = paths.root() else { return };
    if let Err(e) = superbackup_core::paths::remember_root(&root) {
        tracing::debug!(error = %e, "could not record the configuration root");
    }
}
