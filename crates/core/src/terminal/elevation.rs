//! Administrator terminals: a shell with more rights than the window it is
//! shown in.
//!
//! Windows only. Elsewhere the way to get a root shell is to type `sudo`
//! into an ordinary one, and nothing in this file starts anything.
//!
//! # The shape
//!
//! ```text
//!   window (your rights)                      host (administrator)
//!   ───────────────────                       ────────────────────
//!   opens a pipe with a random name
//!   asks Windows to start
//!     superbackup pty-host
//!       --handover <name> --profile <id>  ──▶  the elevation prompt
//!                                              … the person says yes …
//!                                              connects to <name>
//!                                              checks who is listening
//!   checks who connected                       looks <id> up for itself
//!   ◀──────────── the relay (super::relay) ──▶ runs the shell
//! ```
//!
//! The host is this same executable, started a second time by Windows'
//! own `runas` verb. It is the only thing that is elevated: the window is
//! not, and never becomes so.
//!
//! # What the window can ask for
//!
//! One of three words: `pwsh`, `powershell` or `cmd`. That is the whole of
//! what crosses from the side with fewer rights to the side with more, and
//! it is deliberately not a command line. The host looks the word up
//! ([`resolve`]) in directories it asks Windows for
//! ([`crate::platform::pty::trusted_directories`]) — `System32` and
//! `Program Files`, which only an administrator can write to — and runs
//! what it finds there with arguments of its own choosing, in the
//! administrator's home directory. It does not search `PATH`, which under
//! the consent prompt is still the user's `PATH` and may well name
//! directories the user can write to, and it does not read `SystemRoot` or
//! `ProgramFiles` from the environment, which a user can define for
//! themselves. (PowerShell 7 installed anywhere but `Program Files` — the
//! Store's copy, a `scoop` shim — is for the same reason not offered as an
//! administrator shell at all.)
//!
//! Even so, the two values that are put on the command line are checked
//! before they are ([`host_arguments`]): a channel name must be exactly what
//! [`new_channel_name`] produces and an id must be one of the three words.
//! Neither can hold a quote or a space, so neither can end one argument and
//! begin another. "We generated it ourselves" is a property of today's
//! caller.
//!
//! # Why the window listens and the host connects
//!
//! Somebody has to listen, because `runas` starts a process with no
//! inherited handles and no environment of the caller's choosing: a name on
//! the command line is the only thing that can be passed.
//!
//! If the *elevated* side listened, there would be an administrator's
//! process on the machine accepting connections and running a shell for
//! whoever made one. Its access list would have to admit the user — the
//! window runs as the user — and so would admit every other program running
//! as the user, for as long as it listened. That is an elevation service.
//!
//! With the window listening, the elevated host makes exactly one outgoing
//! connection, to the one name it was started with, and never accepts
//! anything. A program that wants an administrator shell out of it has to
//! get Windows to start a host in the first place, which means getting a
//! person to say yes to the prompt. This is the same arrangement, and the
//! same access list (the account, `SYSTEM`, `Administrators`), as
//! [`crate::platform::handover`].
//!
//! # What each side checks about the other
//!
//! *The host checks that the listener is superbackup.* The pipe tells it
//! the process id of whoever created it, and the host compares that
//! process's program with its own. Without this, any program running as
//! the user could listen on a pipe, ask Windows to start
//! `superbackup pty-host` against it, and show the person a prompt that
//! says "superbackup" for a shell that no window of superbackup's will
//! ever display. If the host cannot find out who is listening, it stops.
//!
//! *The window checks that the connection is from the process Windows just
//! started*, by process id, which it knows because it kept that process
//! open. The pipe's access list already limits who can connect; this
//! narrows "a program running as the user, or an administrator" to "the
//! one I asked for".
//!
//! *The host goes away with the window.* The connection closing is the
//! first signal and a wait on the window's process the second; either ends
//! the host, and the host ending closes the pseudoconsole, which is what
//! terminates the shell and everything it started.
//!
//! *The host loads libraries from `System32` only*, from before it parses
//! its arguments ([`crate::platform::pty::restrict_dll_search`]). See the
//! note about `conpty.dll` in [`crate::terminal`].
//!
//! # What this does not protect against — read this part
//!
//! **An administrator terminal in this window is weaker than one in a
//! window of its own that is itself elevated.** Windows stops an ordinary
//! program from sending keystrokes to an elevated window. It does not stop
//! one from sending keystrokes to *this* window, which is not elevated —
//! and this window forwards what it is sent to an elevated shell. So for as
//! long as an administrator pane is open, any program running as the same
//! user can, in principle, type into it: by synthesising input to the
//! window, or by tampering with the window's process, which Windows also
//! permits between two programs of the same user at the same integrity
//! level. The prompt is asked once, when the pane is opened; nothing asks
//! again for each command.
//!
//! In other words: opening an administrator pane is consenting to
//! elevation for the life of the pane, for everything that can reach this
//! window. That is the trade of having it docked here, and it is the
//! reason the interface treats these panes as it does — a section of their
//! own in the menu so that one is not opened by a slip, a marking that
//! cannot be missed for as long as one is open, no way for a split, a
//! restored layout or another part of the program to produce one, a
//! question before every paste of more than a line, and closing them when
//! the vault locks. Those shorten the exposure and prevent accidents. They
//! do not remove it. Someone who needs an administrator shell that other
//! programs cannot type into should open one from the Start menu.
//!
//! The other honest limits:
//!
//! * The check that the listener "is superbackup" compares program paths.
//!   A program able to tamper with a running superbackup, as above, passes
//!   it. It stops a stranger borrowing the name on the prompt; it does not
//!   make the window trustworthy.
//! * If superbackup is installed somewhere its user can write to, the
//!   elevated host is a program its user can replace, and the libraries
//!   Windows loads beside it before any of this code runs are too. That is
//!   true of every elevated thing this executable does, and of any program
//!   installed that way.
//! * An elevated shell runs the start-up scripts an administrator shell
//!   always runs on Windows — the PowerShell profile in the user's
//!   Documents, a command-processor `AutoRun` — and those are files and
//!   registry values the user's programs can write.
//! * The host does not narrow the impersonation level it offers the pipe.
//!   Windows does that itself: a process cannot impersonate a client of
//!   higher integrity than its own beyond identifying it.
//! * From a standard account, where the prompt asks for *another*
//!   account's password, the host runs as that other account. It may then
//!   be unable to ask which program is listening, in which case it stops
//!   and no terminal opens. That path has not been exercised.
//!
//! None of this has been run through a real elevation prompt by the tests,
//! which must not raise one. The relay is tested end to end with a real
//! shell ([`super::relay`]), and the pipe, its access list, both identity
//! checks and the host's own entry point are tested here against a host
//! running in the test's own process.

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use crate::error::{Error, Result};
use crate::platform::pty::TrustedDirectories;

use super::emulator::Size;
use super::profile::{Group, Profile, ProfileKind};
use super::session::{Session, Wake};

/// What every channel name begins with.
pub const CHANNEL_PREFIX: &str = "superbackup-pty-";

/// The hidden subcommand that is the host.
pub const HOST_COMMAND: &str = "pty-host";

/// The shells that may be asked for as administrator, by id.
///
/// The ids are the same as the ordinary profiles' so that the window can say
/// "this one, elevated" — but the *profile* behind an id here is this
/// module's own ([`shells`]), not the one the ordinary list found.
pub const ELEVATABLE: [&str; 3] = ["pwsh", "powershell", "cmd"];

/// How opening an administrator terminal ended.
#[derive(Debug)]
pub enum Elevation {
    Opened(Session),
    /// The person said no to the prompt. Not an error, and not reported as
    /// one.
    Declined,
    Failed(String),
}

/// A channel name nobody can guess: the prefix and 32 hexadecimal digits.
///
/// Not a secret — it goes on a command line, which every process can read.
/// Being unguessable only keeps two terminals from colliding; what keeps
/// strangers out is the pipe's access list.
pub fn new_channel_name() -> String {
    format!("{CHANNEL_PREFIX}{}", uuid::Uuid::new_v4().simple())
}

/// Whether `name` is exactly the shape [`new_channel_name`] produces.
///
/// It arrives on a command line and becomes part of a pipe's path, in a
/// process running as an administrator.
pub fn is_channel_name(name: &str) -> bool {
    name.strip_prefix(CHANNEL_PREFIX).is_some_and(|token| {
        token.len() == 32 && token.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// The administrator shells, given where Windows says it keeps things.
///
/// Full paths under directories only an administrator can write to, and
/// nothing found by searching. See the module documentation.
pub fn shells(dirs: &TrustedDirectories, exists: &dyn Fn(&Path) -> bool) -> Vec<Profile> {
    let mut out = Vec::new();
    let mut offer = |id: &str, name: &str, kind: ProfileKind, program: PathBuf, args: &[&str]| {
        if exists(&program) {
            out.push(Profile {
                id: id.to_string(),
                name: name.to_string(),
                kind,
                program,
                args: args.iter().map(|arg| arg.to_string()).collect(),
                group: Group::Shells,
            });
        }
    };
    if let Some(program_files) = &dirs.program_files {
        offer(
            "pwsh",
            "PowerShell 7",
            ProfileKind::PowerShell7,
            program_files.join("PowerShell").join("7").join("pwsh.exe"),
            &["-NoLogo"],
        );
    }
    offer(
        "powershell",
        "Windows PowerShell",
        ProfileKind::WindowsPowerShell,
        dirs.system.join("WindowsPowerShell").join("v1.0").join("powershell.exe"),
        &["-NoLogo"],
    );
    offer("cmd", "Command Prompt", ProfileKind::CommandPrompt, dirs.system.join("cmd.exe"), &[]);
    out
}

/// The shells this machine can open as administrator. Empty off Windows.
pub fn profiles() -> Vec<Profile> {
    crate::platform::pty::trusted_directories()
        .map(|dirs| shells(&dirs, &|path| path.is_file()))
        .unwrap_or_default()
}

/// The administrator shell with this id, looked up now, by whoever is
/// asking.
///
/// This is what the elevated host calls. It is given an id by a process
/// with fewer rights than it has, and trusts nothing else about that
/// process's idea of what the id means.
pub fn resolve(id: &str) -> Option<Profile> {
    if !ELEVATABLE.contains(&id) {
        return None;
    }
    profiles().into_iter().find(|profile| profile.id == id)
}

/// The arguments the host is started with.
///
/// Two values go on a command line that will run as an administrator, and
/// both are held to an exact shape first: a channel name is the prefix and
/// 32 hexadecimal digits, and a profile id is one of three fixed words.
/// Neither shape admits a quote, a space, a control character or anything a
/// command processor gives meaning to, so the quoting below cannot be
/// escaped from — and the check is on the shape, not on a list of bad
/// characters, so there is no character somebody forgot.
pub fn host_arguments(channel: &str, profile_id: &str) -> Result<String> {
    if !is_channel_name(channel) {
        return Err(Error::Platform(
            "that is not a terminal channel name, and superbackup will not put it on an \
             elevated command line"
                .into(),
        ));
    }
    if !ELEVATABLE.contains(&profile_id) {
        return Err(Error::Platform(
            "that is not a shell superbackup opens as administrator, and it will not be put on \
             an elevated command line"
                .into(),
        ));
    }
    Ok(format!("{HOST_COMMAND} --handover \"{channel}\" --profile \"{profile_id}\""))
}

/// Whether two paths name the same program.
///
/// Resolved first, so that `C:\PROGRA~1\…` and a path through a junction
/// compare equal to what they point at, and compared without regard to
/// case, as Windows compares them.
pub fn same_program(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase(),
        _ => false,
    }
}

/// Ask for an administrator terminal running the shell with this id.
///
/// Returns at once. The answer arrives on the channel — after the person
/// has answered the prompt, which may be a while — and `wake` is called
/// when it has.
///
/// `first_words` are the window's own, drawn in the terminal before
/// anything the shell prints: the line that says what kind of terminal this
/// is. They are never sent to the host. See [`relay::attach_after`] for why
/// they are handed over here and not written by the caller afterwards.
///
/// [`relay::attach_after`]: super::relay::attach_after
pub fn open(
    profile_id: &str,
    size: Size,
    first_words: &[u8],
    wake: Wake,
) -> mpsc::Receiver<Elevation> {
    let (answer, receiver) = mpsc::channel();
    let id = profile_id.to_string();
    let first_words = first_words.to_vec();
    let announce = wake.clone();
    let work = move || {
        let _ = answer.send(imp::elevate(&id, size, &first_words, wake));
        announce();
    };
    if let Err(error) = std::thread::Builder::new().name("sb-elevate".into()).spawn(work) {
        // The closure went with the failed spawn, and the sender with it:
        // the receiver reports a hang-up, which the caller treats as a
        // failure.
        tracing::warn!(%error, "could not start a thread to open an administrator terminal");
    }
    receiver
}

/// The host: connect to the window that asked for this process, check that
/// it is superbackup, and run a shell for it until either goes away.
///
/// Called by the hidden `pty-host` subcommand, in the elevated process,
/// with the two values from its command line.
#[cfg(windows)]
pub fn host_main(channel: &str, profile_id: &str) -> Result<()> {
    let this = std::env::current_exe()
        .map_err(|e| Error::Platform(format!("superbackup cannot find its own path: {e}")))?;
    imp::host(channel, profile_id, &this, true, resolve)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::time::{Duration, Instant};

    use interprocess::local_socket::traits::{Listener as _, Stream as _, StreamCommon as _};
    use interprocess::local_socket::{
        GenericFilePath, Listener, ListenerNonblockingMode, ListenerOptions, Stream, ToFsName,
    };
    use interprocess::os::windows::local_socket::ListenerOptionsExt;

    use crate::platform::pty::{self, Elevated};
    use crate::terminal::relay;

    /// How long a host that Windows has started is given to connect.
    ///
    /// It has nothing to do first but load. Long enough for a cold disk and
    /// an antivirus scan of the executable; short enough that a host which
    /// crashed on the way up is not waited for all afternoon.
    const CONNECT_PATIENCE: Duration = Duration::from_secs(30);

    fn endpoint(name: &str) -> Result<String> {
        if !is_channel_name(name) {
            return Err(Error::Platform("that is not a terminal channel name".into()));
        }
        Ok(format!(r"\\.\pipe\{name}"))
    }

    /// The window's end: a pipe only this account, `SYSTEM` and the
    /// administrators group may open, that does not block in `accept`.
    pub(super) fn listen(name: &str) -> Result<Listener> {
        let endpoint = endpoint(name)?;
        let fs_name = endpoint
            .as_str()
            .to_fs_name::<GenericFilePath>()
            .map_err(|e| Error::Platform(format!("terminal channel name: {e}")))?;
        ListenerOptions::new()
            .name(fs_name)
            .security_descriptor(crate::ipc::security::owner_only_descriptor()?)
            .nonblocking(ListenerNonblockingMode::Accept)
            .create_sync()
            .map_err(|e| Error::io("opening the channel for an administrator terminal", e))
    }

    /// Wait for the host to connect, without waiting for ever.
    ///
    /// `gone` is asked between attempts whether there is still anything to
    /// wait for.
    pub(super) fn accept(listener: &Listener, gone: &dyn Fn() -> bool) -> Result<Stream> {
        let deadline = Instant::now() + CONNECT_PATIENCE;
        loop {
            match listener.accept() {
                Ok(stream) => return Ok(stream),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(Error::io("waiting for the administrator terminal", e)),
            }
            if gone() {
                return Err(Error::Platform(
                    "The administrator terminal's host stopped before it connected.".into(),
                ));
            }
            if Instant::now() >= deadline {
                return Err(Error::Platform(
                    "The administrator terminal's host started and then never connected.".into(),
                ));
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// The process at the other end of a connection.
    fn peer(stream: &Stream) -> Option<u32> {
        stream.peer_creds().ok().and_then(|creds| creds.pid())
    }

    pub(super) fn elevate(id: &str, size: Size, first_words: &[u8], wake: Wake) -> Elevation {
        let failed = |error: Error| Elevation::Failed(relay::words(&error));
        if resolve(id).is_none() {
            return Elevation::Failed("That shell cannot be opened as administrator here.".into());
        }
        let name = new_channel_name();
        let listener = match listen(&name) {
            Ok(listener) => listener,
            Err(error) => return failed(error),
        };
        let arguments = match host_arguments(&name, id) {
            Ok(arguments) => arguments,
            Err(error) => return failed(error),
        };
        let executable = match std::env::current_exe() {
            Ok(executable) => executable,
            Err(e) => {
                return Elevation::Failed(format!("superbackup cannot find its own path: {e}"))
            }
        };
        let process = match pty::request_elevated(&executable, &arguments) {
            Elevated::Started(process) => process,
            Elevated::Declined => return Elevation::Declined,
            Elevated::Failed(why) => return Elevation::Failed(why),
        };
        let stream = match accept(&listener, &|| process.has_exited()) {
            Ok(stream) => stream,
            Err(error) => return failed(error),
        };
        // One host per channel. Nothing else is ever accepted on it.
        drop(listener);

        match (process.pid(), peer(&stream)) {
            (Some(started), Some(connected)) if started == connected => {}
            (Some(_), Some(_)) => {
                return Elevation::Failed(
                    "Something other than the administrator terminal's host connected to its \
                     channel, so the terminal was not opened."
                        .into(),
                );
            }
            // Windows would not say which process it started, or which one
            // connected. The pipe's access list is then the only check on
            // who this is; that is said out loud rather than passed over.
            _ => tracing::warn!(
                "could not confirm that the administrator terminal's connection came from the \
                 process Windows started"
            ),
        }

        let (reader, writer) = stream.split();
        match relay::attach_after(reader, writer, size, first_words, wake) {
            Ok(session) => Elevation::Opened(session),
            Err(error) => failed(error),
        }
    }

    /// The host's whole life. `window_must_be` is the program the listener
    /// has to be running, and `find` turns an id into a shell.
    ///
    /// The last two parameters exist for the tests, which run this in their
    /// own process: there "the window's process" is the test itself, so the
    /// host must not exit when it does, and the shell must be one that runs
    /// nothing of the developer's (the real Command Prompt runs whatever the
    /// registry's `AutoRun` says).
    pub(super) fn host(
        channel: &str,
        profile_id: &str,
        window_must_be: &Path,
        leave_with_window: bool,
        find: impl FnOnce(&str) -> Option<Profile>,
    ) -> Result<()> {
        let endpoint = endpoint(channel)?;
        // Before anything is connected to: an id this host would not run is
        // not worth a connection.
        if !ELEVATABLE.contains(&profile_id) {
            return Err(Error::Platform(
                "that is not a shell superbackup runs as administrator".into(),
            ));
        }
        let fs_name = endpoint
            .as_str()
            .to_fs_name::<GenericFilePath>()
            .map_err(|e| Error::Platform(format!("terminal channel name: {e}")))?;
        let stream = Stream::connect(fs_name)
            .map_err(|e| Error::io("connecting to the window that asked for a terminal", e))?;

        // Who is listening? Asked of the pipe, not of the command line.
        let window = peer(&stream).ok_or_else(|| {
            Error::Platform(
                "Windows would not say which program opened the terminal channel, so nothing \
                 was run for it"
                    .into(),
            )
        })?;
        let listening = pty::process_image(window).ok_or_else(|| {
            Error::Platform(
                "the program that opened the terminal channel could not be identified, so \
                 nothing was run for it"
                    .into(),
            )
        })?;
        if !same_program(&listening, window_must_be) {
            return Err(Error::Platform(
                "the terminal channel was opened by a program that is not superbackup, so \
                 nothing was run for it"
                    .into(),
            ));
        }

        if leave_with_window {
            let watch = move || {
                if pty::wait_for_exit(window) {
                    // The pseudoconsole closes with this process, and the
                    // shell with the pseudoconsole.
                    std::process::exit(0);
                }
            };
            if let Err(error) =
                std::thread::Builder::new().name("sb-host-parent".into()).spawn(watch)
            {
                tracing::warn!(%error, "could not watch the window's process; the connection closing will have to do");
            }
        }

        let (reader, writer) = stream.split();
        let id = profile_id.to_string();
        relay::serve(reader, writer, move |size, output, wake| {
            let profile = find(&id).ok_or_else(|| {
                Error::Platform("That shell is not installed where an administrator's is.".into())
            })?;
            Session::spawn_piped(&profile, size, None, &[], output, wake)
        })
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{Elevation, Size, Wake};

    /// There is no elevation prompt. See the module documentation.
    pub(super) fn elevate(id: &str, size: Size, first_words: &[u8], wake: Wake) -> Elevation {
        let _ = (id, size, first_words, wake);
        Elevation::Failed("Administrator terminals are only available on Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs() -> TrustedDirectories {
        TrustedDirectories { system: PathBuf::from("S"), program_files: Some(PathBuf::from("P")) }
    }

    #[test]
    fn a_new_channel_name_is_a_channel_name_and_no_two_are_alike() {
        let a = new_channel_name();
        let b = new_channel_name();
        assert!(is_channel_name(&a), "{a}");
        assert!(is_channel_name(&b), "{b}");
        assert_ne!(a, b);
    }

    #[test]
    fn anything_else_is_not_a_channel_name() {
        let good = format!("{CHANNEL_PREFIX}{}", "0123456789abcdef0123456789abcdef");
        assert!(is_channel_name(&good));
        for bad in [
            String::new(),
            CHANNEL_PREFIX.to_string(),
            format!("{CHANNEL_PREFIX}0123"),
            // One short, one long.
            good[..good.len() - 1].to_string(),
            format!("{good}0"),
            // Not hexadecimal, and not lower case.
            format!("{CHANNEL_PREFIX}{}", "g123456789abcdef0123456789abcdef"),
            format!("{CHANNEL_PREFIX}{}", "0123456789ABCDEF0123456789ABCDEF"),
            // The handover's prefix, and somebody else's pipe.
            format!("superbackup-handover-{}", "0123456789abcdef0123456789abcdef"),
            format!("{CHANNEL_PREFIX}{}", r"..\..\other-pipe-0123456789abcdef"),
            format!("{good} "),
            format!(" {good}"),
            format!("{good}\n"),
            format!("{good}\" --profile \"cmd"),
        ] {
            assert!(!is_channel_name(&bad), "{bad:?} was accepted");
        }
    }

    /// The command line, read back. It is two fixed words and two quoted
    /// values of a known shape, and nothing else at all.
    #[test]
    fn the_hosts_command_line_is_exactly_a_channel_and_one_of_three_words() {
        let channel = format!("{CHANNEL_PREFIX}{}", "0123456789abcdef0123456789abcdef");
        for id in ELEVATABLE {
            let line = host_arguments(&channel, id).expect("a command line");
            assert_eq!(line, format!("pty-host --handover \"{channel}\" --profile \"{id}\""));
            // Exactly four quotes, and nothing a command processor reads.
            assert_eq!(line.matches('"').count(), 4, "{line}");
            assert!(!line.contains(['&', '|', '^', '<', '>', '%', '\n', '\r', '\0']), "{line}");
        }
    }

    #[test]
    fn a_value_that_is_not_the_right_shape_never_reaches_the_command_line() {
        let channel = format!("{CHANNEL_PREFIX}{}", "0123456789abcdef0123456789abcdef");
        for id in [
            "",
            "bash",
            "wsl:Ubuntu",
            "CMD",
            "cmd ",
            "cmd\" --handover \"x",
            "cmd & calc",
            "cmd\n",
            "argv",
            r"C:\Windows\System32\cmd.exe",
        ] {
            assert!(host_arguments(&channel, id).is_err(), "{id:?} was put on a command line");
        }
        for channel in [
            "",
            "superbackup-pty-",
            "x\" --profile \"cmd",
            "superbackup-pty-0123456789abcdef0123456789abcdef & calc",
            "superbackup-pty-0123456789abcdef0123456789abcde\n",
        ] {
            assert!(host_arguments(channel, "cmd").is_err(), "{channel:?} was accepted");
        }
    }

    #[test]
    fn administrator_shells_are_named_by_full_paths_under_the_trusted_directories() {
        let found = shells(&dirs(), &|_| true);
        let ids: Vec<&str> = found.iter().map(|profile| profile.id.as_str()).collect();
        assert_eq!(ids, ["pwsh", "powershell", "cmd"]);
        assert_eq!(
            found[0].program,
            PathBuf::from("P").join("PowerShell").join("7").join("pwsh.exe")
        );
        assert_eq!(
            found[1].program,
            PathBuf::from("S").join("WindowsPowerShell").join("v1.0").join("powershell.exe")
        );
        assert_eq!(found[2].program, PathBuf::from("S").join("cmd.exe"));
        for profile in &found {
            assert!(ELEVATABLE.contains(&profile.id.as_str()));
            assert!(!profile.is_wsl());
        }
    }

    #[test]
    fn a_shell_that_is_not_there_is_not_offered() {
        let only_cmd = shells(&dirs(), &|path| path.ends_with("cmd.exe"));
        assert_eq!(only_cmd.len(), 1);
        assert_eq!(only_cmd[0].id, "cmd");
        let no_program_files = shells(
            &TrustedDirectories { system: PathBuf::from("S"), program_files: None },
            &|_| true,
        );
        assert!(no_program_files.iter().all(|profile| profile.id != "pwsh"));
    }

    #[test]
    fn only_the_three_words_resolve_and_only_on_windows() {
        for id in ["", "bash", "wsl:Ubuntu", "argv", "Cmd", "cmd.exe"] {
            assert_eq!(resolve(id), None, "{id:?} resolved to a shell");
        }
        if cfg!(windows) {
            let cmd = resolve("cmd").expect("every Windows machine has a Command Prompt");
            assert!(cmd.program.is_absolute());
            assert!(cmd.program.is_file());
        } else {
            assert!(profiles().is_empty());
            assert_eq!(resolve("cmd"), None);
        }
    }

    #[test]
    fn two_spellings_of_one_program_are_the_same_program_and_two_programs_are_not() {
        let this = std::env::current_exe().expect("this program's path");
        assert!(same_program(&this, &this));
        let shouted = PathBuf::from(this.to_string_lossy().to_uppercase());
        if cfg!(windows) {
            assert!(same_program(&this, &shouted));
        }
        assert!(!same_program(&this, Path::new("no-such-program-7f3a")));
        let other = if cfg!(windows) {
            PathBuf::from(std::env::var("SystemRoot").expect("SystemRoot")).join("System32/cmd.exe")
        } else {
            PathBuf::from("/bin/sh")
        };
        assert!(!same_program(&this, &other));
    }

    #[test]
    fn nothing_is_opened_where_there_is_no_elevation_prompt() {
        if cfg!(windows) {
            return;
        }
        let answer = open("cmd", Size::DEFAULT, b"", std::sync::Arc::new(|| {}));
        let outcome = answer.recv_timeout(std::time::Duration::from_secs(30)).expect("an answer");
        assert!(matches!(outcome, Elevation::Failed(_)), "{outcome:?}");
    }

    /// The pipe, its access list, both identity checks and the host's entry
    /// point — everything but the prompt. The "host" is a thread in this
    /// process, so it has this process's rights and the shell it starts is
    /// an ordinary one; the window's check that the connection came from
    /// the process it started holds because there is only one process.
    #[cfg(windows)]
    mod over_a_real_pipe {
        use super::super::*;
        use crate::terminal::relay;
        use interprocess::local_socket::traits::{Stream as _, StreamCommon as _};
        use std::sync::Arc;
        use std::time::{Duration, Instant};

        const PATIENCE: Duration = Duration::from_secs(60);

        /// The Command Prompt, told to run nothing from the registry: a
        /// test must not execute the developer's `AutoRun`.
        fn plain(id: &str) -> Option<Profile> {
            let mut profile = resolve(id)?;
            profile.args = vec!["/d".into()];
            Some(profile)
        }

        fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
            let deadline = Instant::now() + PATIENCE;
            while !done() {
                assert!(Instant::now() < deadline, "timed out waiting for {what}");
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        #[test]
        fn a_host_that_finds_superbackup_listening_runs_the_shell_it_was_asked_for() {
            let name = new_channel_name();
            let listener = imp::listen(&name).expect("a channel");
            let this = std::env::current_exe().expect("this program's path");
            let host = {
                let name = name.clone();
                std::thread::spawn(move || imp::host(&name, "cmd", &this, false, plain))
            };
            let stream = imp::accept(&listener, &|| false).expect("the host to connect");
            assert_eq!(
                stream.peer_creds().expect("peer").pid(),
                Some(std::process::id()),
                "the pipe did not say who connected"
            );
            let (reader, writer) = stream.split();
            let session = relay::attach(reader, writer, Size::DEFAULT, Arc::new(|| {}))
                .expect("a relayed terminal");

            session.write(b"echo over-the-pipe\r");
            wait_until("the echo", || {
                session.snapshot().text().lines().any(|line| line.trim() == "over-the-pipe")
            });
            session.write(b"exit 3\r");
            wait_until("the exit status", || session.exit_status().is_some());
            assert_eq!(session.exit_status().map(|status| status.code), Some(3));
            host.join().expect("the host thread").expect("a clean end");
        }

        /// The check that stops a stranger borrowing superbackup's name on
        /// the elevation prompt: the listener here is this test, and the
        /// host has been told superbackup is some other program.
        #[test]
        fn a_host_that_finds_some_other_program_listening_runs_nothing() {
            let name = new_channel_name();
            let listener = imp::listen(&name).expect("a channel");
            let somebody_else =
                std::path::PathBuf::from(std::env::var("SystemRoot").expect("SystemRoot"))
                    .join("System32")
                    .join("cmd.exe");
            let host = {
                let name = name.clone();
                std::thread::spawn(move || imp::host(&name, "cmd", &somebody_else, false, plain))
            };
            let refusal = host.join().expect("the host thread").expect_err("a refusal");
            assert!(refusal.to_string().contains("not superbackup"), "{refusal}");
            // And it said nothing on the way out: no greeting, no shell.
            // (Whether the window ever sees the connection at all depends on
            // which of the two was quicker; a pipe that was opened and
            // closed again may be reported as either.)
            if let Ok(stream) = imp::accept(&listener, &|| true) {
                let (mut reader, _writer) = stream.split();
                assert!(!matches!(relay::Frame::read_from(&mut reader), Ok(Some(_))));
            }
        }

        #[test]
        fn a_host_refuses_a_channel_or_a_shell_it_was_not_meant_to_be_given() {
            let this = std::env::current_exe().expect("this program's path");
            assert!(imp::host(r"..\..\some-other-pipe", "cmd", &this, false, plain).is_err());
            assert!(imp::host("", "cmd", &this, false, plain).is_err());
            // A well-formed name nobody is listening on.
            assert!(imp::host(&new_channel_name(), "cmd", &this, false, plain).is_err());
            // A shell that is not one of the three is refused before any
            // connection is made: nothing is listening here either, and the
            // error is about the shell.
            let refusal = imp::host(&new_channel_name(), "wsl:Ubuntu", &this, false, plain)
                .expect_err("a refusal");
            assert!(refusal.to_string().contains("not a shell"), "{refusal}");
        }

        #[test]
        fn waiting_for_a_host_that_has_gone_stops_at_once() {
            let listener = imp::listen(&new_channel_name()).expect("a channel");
            let began = Instant::now();
            assert!(imp::accept(&listener, &|| true).is_err());
            assert!(began.elapsed() < Duration::from_secs(5));
        }

        #[test]
        fn a_channel_name_is_used_once() {
            let name = new_channel_name();
            let _first = imp::listen(&name).expect("a channel");
            assert!(imp::listen(&name).is_err(), "a second listener took the same name");
        }
    }
}
