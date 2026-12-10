//! Which shells this machine has, and how each one is started.
//!
//! # A profile is an id, not a command line
//!
//! Everything that asks for a terminal names a [`Profile`] by its
//! [`id`](Profile::id) — `pwsh`, `cmd`, `wsl:Ubuntu` — and the program and
//! arguments are worked out here, from this list, every time. That is a
//! convenience for the window and a requirement for the elevated host
//! ([`crate::terminal`] explains why): a process running as an administrator
//! is told *which* of the shells it can find for itself to start, and is never
//! handed a command line to run.
//!
//! # Discovery is slow, so it is not done on the window's thread
//!
//! Finding `pwsh.exe` is a few `stat` calls. Listing WSL distributions means
//! running `wsl.exe --list --quiet`, which starts the WSL service if it is not
//! running, routinely takes a second or two, and can simply not return while
//! WSL is shutting down. [`discover_in_background`] therefore reports twice:
//! the local shells at once, and the whole list when `wsl.exe` has answered or
//! been given up on ([`WSL_TIMEOUT`]).
//!
//! # `wsl.exe` writes UTF-16
//!
//! `wsl --list` prints UTF-16LE to a pipe, with or without a byte-order mark
//! depending on the build, and with `\r\n` line endings. Read as UTF-8 that is
//! every name interleaved with NULs — which is how a distribution called
//! `Ubuntu` becomes `U\0b\0u\0n\0t\0u\0`, matches nothing, and is then passed
//! to `wsl -d` and reported as not existing. [`parse_wsl_list`] decodes it
//! properly and is tested against the bytes `wsl.exe` actually produces.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long `wsl.exe --list` is given to answer.
///
/// Long enough for the WSL service to start from cold on an ordinary machine;
/// short enough that the `+` menu is not waiting on it when it never will.
pub const WSL_TIMEOUT: Duration = Duration::from_secs(5);

/// Distribution names that are plumbing rather than somewhere to work.
///
/// Docker Desktop, Rancher Desktop and Podman each register a distribution to
/// run their engine in. They are real, a shell in one is occasionally exactly
/// what is needed, and they are not what anybody means by "open a WSL
/// terminal" — so they are listed, below the others, rather than hidden.
const UTILITY_PREFIXES: [&str; 3] = ["docker-desktop", "rancher-desktop", "podman-machine"];

/// What kind of shell a profile starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileKind {
    /// `pwsh.exe`.
    PowerShell7,
    /// `powershell.exe`, the one that ships with Windows.
    WindowsPowerShell,
    /// `cmd.exe`.
    CommandPrompt,
    /// A WSL distribution, started through `wsl.exe -d`.
    Wsl { distro: String },
    /// A Unix shell, on a Unix machine.
    Unix,
}

/// Where a profile is listed in the `+` menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// The machine's own shells.
    Shells,
    /// WSL distributions somebody installed to work in.
    Wsl,
    /// WSL distributions another program installed for itself.
    WslOther,
}

/// One shell that can be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Stable across runs: `pwsh`, `powershell`, `cmd`, `wsl:<distro>`,
    /// `shell:<path>`. This is what is remembered as "the last one used" and
    /// what an elevated host is asked for.
    pub id: String,
    /// What the menu and the tab say.
    pub name: String,
    pub kind: ProfileKind,
    /// The executable, as a full path wherever one could be found.
    pub program: PathBuf,
    /// Arguments that are always passed.
    pub args: Vec<String>,
    pub group: Group,
}

/// A program, its arguments, and the directory to start it in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// The process's working directory, when the shell takes it that way.
    pub cwd: Option<PathBuf>,
}

impl Profile {
    /// How to start this shell in `cwd`.
    ///
    /// A WSL shell is the exception to "set the working directory and start
    /// it". Its working directory is inside the distribution, so it is passed
    /// to `wsl.exe` as `--cd`, which translates a Windows path into its
    /// `/mnt/c/…` form — and with no directory named it starts in the Linux
    /// home (`--cd ~`) rather than in `/mnt/c/Users/<name>`, because a
    /// terminal that opens on the slow side of the filesystem boundary is the
    /// first thing every WSL user changes.
    pub fn launch(&self, cwd: Option<&Path>) -> Launch {
        let mut args = self.args.clone();
        match &self.kind {
            ProfileKind::Wsl { .. } => {
                args.push("--cd".into());
                args.push(match cwd {
                    Some(dir) => dir.display().to_string(),
                    None => "~".into(),
                });
                Launch { program: self.program.clone(), args, cwd: None }
            }
            _ => Launch { program: self.program.clone(), args, cwd: cwd.map(Path::to_path_buf) },
        }
    }

    /// Whether this is a WSL distribution of either group.
    pub fn is_wsl(&self) -> bool {
        matches!(self.kind, ProfileKind::Wsl { .. })
    }

    fn wsl(wsl_exe: &Path, distro: &str) -> Profile {
        let utility =
            UTILITY_PREFIXES.iter().any(|prefix| distro.to_ascii_lowercase().starts_with(prefix));
        Profile {
            id: format!("wsl:{distro}"),
            name: format!("WSL · {distro}"),
            kind: ProfileKind::Wsl { distro: distro.to_string() },
            program: wsl_exe.to_path_buf(),
            args: vec!["-d".into(), distro.to_string()],
            group: if utility { Group::WslOther } else { Group::Wsl },
        }
    }
}

/// Is this a name a WSL distribution can have?
///
/// WSL itself allows letters, digits, `.`, `_` and `-`. Holding the parsed
/// list to that does two jobs: a line of localised prose ("Windows Subsystem
/// for Linux has no installed distributions.") is not mistaken for a
/// distribution, and nothing with a space, a quote or a shell metacharacter
/// can ever become an argument — which matters most on the command line of
/// the elevated host.
pub fn is_distro_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The distribution names in the output of `wsl.exe --list --quiet`.
///
/// Accepts what `wsl.exe` has been seen to write: UTF-16LE with a byte-order
/// mark, UTF-16LE without one, and UTF-8 (which newer builds produce when
/// `WSL_UTF8=1` is set, and which is what a test double naturally writes).
/// Lines end in `\r\n` or `\n`; stray NULs and blank lines are ignored.
/// Anything that is not a plausible name ([`is_distro_name`]) is dropped, and
/// a name listed twice is listed once.
pub fn parse_wsl_list(bytes: &[u8]) -> Vec<String> {
    let text = decode_console_output(bytes);
    let mut names: Vec<String> = Vec::new();
    for line in text.lines() {
        let name = line.trim_matches(|c: char| c.is_whitespace() || c == '\0' || c == '\u{feff}');
        if is_distro_name(name) && !names.iter().any(|known| known == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// Decode a pipe's worth of output that is UTF-16LE or UTF-8.
///
/// There is no header to say which. A byte-order mark settles it; without
/// one, ASCII text in UTF-16LE has a NUL in every second byte and UTF-8 text
/// has none at all, which is as reliable a tell as this needs.
fn decode_console_output(bytes: &[u8]) -> String {
    let utf16 = |bytes: &[u8]| {
        let units: Vec<u16> =
            bytes.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    let looks_utf16 = bytes.len() >= 2 && bytes.iter().skip(1).step_by(2).any(|&b| b == 0);
    if looks_utf16 {
        utf16(bytes)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// The shells that can be found without running anything.
///
/// Fast enough to call from anywhere, though the window still calls it from a
/// thread: "a few `stat` calls" is not a promise a network home directory
/// keeps.
pub fn local_profiles() -> Vec<Profile> {
    if cfg!(windows) {
        windows_shells(&|name| std::env::var(name).ok(), &|path| path.is_file(), &|name| {
            which::which(name).ok()
        })
    } else {
        unix_shells(
            std::env::var("SHELL").ok().as_deref(),
            &|path| path.is_file(),
            &|name| which::which(name).ok(),
            cfg!(target_os = "macos"),
        )
    }
}

/// The Windows shells, given a way to ask about the machine.
///
/// PowerShell 7 is looked for on `PATH` first and then where its installer
/// puts it, because a window started before it was installed has a `PATH`
/// that does not mention it yet (see [`crate::terminal::env`]).
///
/// Windows PowerShell and the Command Prompt are named by their full paths
/// under the system directory and are not searched for at all. They are part
/// of Windows, they are always there, and "the first `cmd.exe` on `PATH`" is
/// a question with a wrong answer on a machine somebody has been careless
/// with.
pub fn windows_shells(
    env: &dyn Fn(&str) -> Option<String>,
    exists: &dyn Fn(&Path) -> bool,
    on_path: &dyn Fn(&str) -> Option<PathBuf>,
) -> Vec<Profile> {
    let mut out = Vec::new();

    let program_files = env("ProgramFiles").map(PathBuf::from);
    let pwsh = on_path("pwsh.exe").or_else(|| {
        program_files
            .as_ref()
            .map(|dir| dir.join("PowerShell").join("7").join("pwsh.exe"))
            .filter(|path| exists(path))
    });
    if let Some(program) = pwsh {
        out.push(Profile {
            id: "pwsh".into(),
            name: "PowerShell 7".into(),
            kind: ProfileKind::PowerShell7,
            program,
            // No logo: three lines of copyright at the top of every pane is
            // three lines of a small panel.
            args: vec!["-NoLogo".into()],
            group: Group::Shells,
        });
    }

    let system32 = env("SystemRoot").map(|root| PathBuf::from(root).join("System32"));
    if let Some(system32) = system32 {
        let powershell = system32.join("WindowsPowerShell").join("v1.0").join("powershell.exe");
        if exists(&powershell) {
            out.push(Profile {
                id: "powershell".into(),
                name: "Windows PowerShell".into(),
                kind: ProfileKind::WindowsPowerShell,
                program: powershell,
                args: vec!["-NoLogo".into()],
                group: Group::Shells,
            });
        }
        let cmd = system32.join("cmd.exe");
        if exists(&cmd) {
            out.push(Profile {
                id: "cmd".into(),
                name: "Command Prompt".into(),
                kind: ProfileKind::CommandPrompt,
                program: cmd,
                args: Vec::new(),
                group: Group::Shells,
            });
        }
    }
    out
}

/// The Unix shells: the user's own first, then the usual three if installed.
///
/// `$SHELL` first because it is the one the user chose; the others are there
/// so that somebody whose login shell is `zsh` can still open `bash` to run a
/// script that assumes it. A shell reached by two routes is listed once.
///
/// On macOS each is started as a login shell, which is what every terminal
/// there does and what `~/.zprofile` — where Homebrew puts itself on `PATH` —
/// depends on.
pub fn unix_shells(
    shell: Option<&str>,
    exists: &dyn Fn(&Path) -> bool,
    on_path: &dyn Fn(&str) -> Option<PathBuf>,
    login: bool,
) -> Vec<Profile> {
    let mut found: Vec<PathBuf> = Vec::new();
    if let Some(path) = shell.map(PathBuf::from).filter(|path| path.is_absolute() && exists(path)) {
        found.push(path);
    }
    for name in ["bash", "zsh", "fish"] {
        if let Some(path) = on_path(name) {
            let same_shell = found.iter().any(|known| known.file_name() == path.file_name());
            if !same_shell {
                found.push(path);
            }
        }
    }
    found
        .into_iter()
        .map(|program| {
            let name = program
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "shell".into());
            Profile {
                id: format!("shell:{}", program.display()),
                name,
                kind: ProfileKind::Unix,
                program,
                args: if login { vec!["-l".into()] } else { Vec::new() },
                group: Group::Shells,
            }
        })
        .collect()
}

/// Where `wsl.exe` is, on a machine that has it.
///
/// The full path under the system directory, for the same reason `cmd.exe`
/// is: it is a Windows component, and the copy to run is Windows' own.
pub fn wsl_executable() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let root = std::env::var("SystemRoot").ok()?;
    let path = PathBuf::from(root).join("System32").join("wsl.exe");
    path.is_file().then_some(path)
}

/// The WSL distributions, by asking `wsl.exe`. Blocks for up to `timeout`.
///
/// Empty on a machine without WSL, when `wsl.exe` reports a failure (which is
/// how it says "no distributions installed"), and when it does not answer in
/// time — in which case the process is killed rather than left behind. None of
/// those is an error to show anybody: a machine with no WSL simply has no WSL
/// section in its menu.
pub fn wsl_profiles(timeout: Duration) -> Vec<Profile> {
    let Some(wsl_exe) = wsl_executable() else {
        return Vec::new();
    };
    match run_with_timeout(&wsl_exe, &["--list", "--quiet"], timeout) {
        Some(output) => {
            parse_wsl_list(&output).iter().map(|name| Profile::wsl(&wsl_exe, name)).collect()
        }
        None => Vec::new(),
    }
}

/// Run a program, collect its standard output, and give up after `timeout`.
///
/// `None` for anything other than "it ran, exited successfully, and here is
/// what it printed".
///
/// The output is read on a thread of its own. Waiting for the process and
/// then reading would deadlock on anything that prints more than a pipe
/// holds; reading and then waiting has no way to stop. With the reader
/// elsewhere, this thread can watch the clock and kill the child — at which
/// point the pipe closes and the reader finishes by itself.
fn run_with_timeout(program: &Path, args: &[&str], timeout: Duration) -> Option<Vec<u8>> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    hide_console_window(&mut command);
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;

    let (sender, receiver) = std::sync::mpsc::channel();
    let reader =
        std::thread::Builder::new().name("sb-term-discover-read".into()).spawn(move || {
            let mut buffer = Vec::new();
            // Capped. This is a list of names, and whatever is on the other end
            // of the pipe does not get to fill memory with it.
            let _ = stdout.by_ref().take(256 * 1024).read_to_end(&mut buffer);
            let _ = sender.send(buffer);
        });
    if reader.is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }

    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if std::time::Instant::now() >= deadline => break None,
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(_) => break None,
        }
    };
    let Some(status) = status else {
        tracing::debug!(program = %program.display(), "gave up waiting for shell discovery");
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    if !status.success() {
        return None;
    }
    // The process has exited, so its end of the pipe is closed and the reader
    // is at most a moment behind.
    receiver.recv_timeout(Duration::from_secs(2)).ok()
}

/// Keep a console program started from a window from flashing a console.
#[cfg(windows)]
fn hide_console_window(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    /// `CREATE_NO_WINDOW`, from `winbase.h`.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

/// Nothing to hide: a child of a windowed process gets no terminal here.
#[cfg(not(windows))]
fn hide_console_window(command: &mut std::process::Command) {
    let _ = command;
}

/// Every profile, found the slow way. Blocks; see [`discover_in_background`].
pub fn discover() -> Vec<Profile> {
    let mut profiles = local_profiles();
    profiles.extend(wsl_profiles(WSL_TIMEOUT));
    sort(&mut profiles);
    profiles
}

/// Group order, and discovery order within a group.
fn sort(profiles: &mut [Profile]) {
    profiles.sort_by_key(|profile| profile.group);
}

/// How far a background discovery has got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovered {
    pub profiles: Vec<Profile>,
    /// False while `wsl.exe` has still to answer.
    pub complete: bool,
}

/// Find the shells without making the caller wait.
///
/// The receiver gets the local shells first (`complete: false`) and then the
/// full list. `wake` is called after each, so a window that repaints on
/// demand knows to look.
///
/// If the thread cannot be started the receiver simply never yields, and the
/// caller is left with whatever it had — which for a menu is "no shells
/// found", shown as such.
pub fn discover_in_background(
    wake: impl Fn() + Send + 'static,
) -> std::sync::mpsc::Receiver<Discovered> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new().name("sb-term-discover".into()).spawn(move || {
        let mut profiles = local_profiles();
        sort(&mut profiles);
        let has_wsl = wsl_executable().is_some();
        if sender.send(Discovered { profiles: profiles.clone(), complete: !has_wsl }).is_err() {
            return;
        }
        wake();
        if has_wsl {
            profiles.extend(wsl_profiles(WSL_TIMEOUT));
            sort(&mut profiles);
            let _ = sender.send(Discovered { profiles, complete: true });
            wake();
        }
    });
    if let Err(error) = spawned {
        tracing::warn!(%error, "could not start shell discovery");
    }
    receiver
}

/// Find one profile by id, running only as much discovery as that id needs.
///
/// This is what the elevated host calls. It does not trust a list somebody
/// else made: it looks for the shell itself, and an id it cannot match to a
/// shell it found is refused.
pub fn resolve(id: &str) -> Option<Profile> {
    let mut candidates = local_profiles();
    if id.starts_with("wsl:") {
        candidates.extend(wsl_profiles(WSL_TIMEOUT));
    }
    candidates.into_iter().find(|profile| profile.id == id)
}

/// The profile a new terminal uses when nobody chose one.
///
/// The remembered one if it still exists, otherwise the first in the list —
/// which is PowerShell 7 where it is installed, Windows PowerShell where it
/// is not, and `$SHELL` elsewhere.
pub fn default_profile<'a>(
    profiles: &'a [Profile],
    remembered: Option<&str>,
) -> Option<&'a Profile> {
    remembered
        .and_then(|id| profiles.iter().find(|profile| profile.id == id))
        .or_else(|| profiles.first())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16le(text: &str, bom: bool) -> Vec<u8> {
        let mut out = if bom { vec![0xFF, 0xFE] } else { Vec::new() };
        for unit in text.encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out
    }

    /// The bytes `wsl.exe --list --quiet` writes on this project's own
    /// development machine: UTF-16LE, no byte-order mark, `\r\n`.
    #[test]
    fn the_list_wsl_writes_is_read_as_names_rather_than_as_nuls() {
        let bytes = utf16le("Ubuntu\r\ndocker-desktop\r\ndev-ubuntu\r\n", false);
        assert_eq!(parse_wsl_list(&bytes), ["Ubuntu", "docker-desktop", "dev-ubuntu"]);
    }

    #[test]
    fn a_byte_order_mark_is_not_part_of_the_first_name() {
        let bytes = utf16le("Ubuntu-24.04\r\nDebian\r\n", true);
        assert_eq!(parse_wsl_list(&bytes), ["Ubuntu-24.04", "Debian"]);
    }

    /// Some builds pad the output with NULs, and older ones end it with one.
    #[test]
    fn stray_nuls_blank_lines_and_bare_newlines_are_ignored() {
        let bytes = utf16le("\r\nUbuntu\0\r\n\r\n\0\nkiri\n\0", false);
        assert_eq!(parse_wsl_list(&bytes), ["Ubuntu", "kiri"]);
    }

    #[test]
    fn utf8_output_is_read_too() {
        assert_eq!(parse_wsl_list(b"Ubuntu\ndev-ubuntu\n"), ["Ubuntu", "dev-ubuntu"]);
        assert_eq!(parse_wsl_list(b"\xEF\xBB\xBFUbuntu\r\n"), ["Ubuntu"]);
        assert_eq!(parse_wsl_list(b""), Vec::<String>::new());
    }

    /// What `wsl.exe` prints when there is nothing to list is a sentence.
    #[test]
    fn a_line_of_prose_is_not_a_distribution() {
        let bytes = utf16le(
            "Windows Subsystem for Linux has no installed distributions.\r\n\
             Use 'wsl.exe --list --online' to list available distributions\r\n",
            false,
        );
        assert_eq!(parse_wsl_list(&bytes), Vec::<String>::new());
    }

    /// A name becomes an argument to `wsl.exe`, sometimes on an elevated
    /// command line.
    #[test]
    fn a_name_that_could_be_more_than_a_name_is_dropped() {
        for bad in [
            "Ubuntu --exec calc.exe",
            "--exec",
            "-d",
            "a\"b",
            "a&b",
            "a|b",
            "a;b",
            "a/b",
            "a\\b",
            "ünïcode",
            "",
        ] {
            assert!(!is_distro_name(bad), "{bad:?} must not be accepted as a distribution");
            assert_eq!(parse_wsl_list(bad.as_bytes()), Vec::<String>::new(), "{bad:?}");
        }
        assert!(is_distro_name("Ubuntu-24.04"));
        assert!(is_distro_name("dev_ubuntu.2"));
    }

    #[test]
    fn a_name_listed_twice_is_one_distribution() {
        assert_eq!(parse_wsl_list(b"Ubuntu\nUbuntu\n"), ["Ubuntu"]);
    }

    #[test]
    fn utility_distributions_are_listed_in_a_group_of_their_own() {
        let wsl = Path::new("wsl.exe");
        assert_eq!(Profile::wsl(wsl, "Ubuntu").group, Group::Wsl);
        assert_eq!(Profile::wsl(wsl, "docker-desktop").group, Group::WslOther);
        assert_eq!(Profile::wsl(wsl, "docker-desktop-data").group, Group::WslOther);
        assert_eq!(Profile::wsl(wsl, "Docker-Desktop").group, Group::WslOther);
        assert_eq!(Profile::wsl(wsl, "rancher-desktop").group, Group::WslOther);
        // Not hidden: still a profile, with an id and a name.
        let docker = Profile::wsl(wsl, "docker-desktop");
        assert_eq!(docker.id, "wsl:docker-desktop");
        assert_eq!(docker.name, "WSL · docker-desktop");
    }

    #[test]
    fn a_wsl_shell_starts_in_the_linux_home_unless_a_folder_is_named() {
        let profile = Profile::wsl(Path::new("wsl.exe"), "Ubuntu");
        let home = profile.launch(None);
        assert_eq!(home.args, ["-d", "Ubuntu", "--cd", "~"]);
        assert_eq!(home.cwd, None, "the directory is wsl.exe's to translate, not the process's");

        let folder = PathBuf::from("projects").join("api");
        let there = profile.launch(Some(&folder));
        assert_eq!(there.args, ["-d", "Ubuntu", "--cd", &folder.display().to_string()]);
        assert_eq!(there.cwd, None);
    }

    #[test]
    fn every_other_shell_is_given_its_folder_as_a_working_directory() {
        let shells = windows_shells(
            &|name| match name {
                "SystemRoot" => Some("W".into()),
                _ => None,
            },
            &|_| true,
            &|_| None,
        );
        let cmd = shells.iter().find(|p| p.id == "cmd").expect("cmd");
        let folder = PathBuf::from("repo");
        let launch = cmd.launch(Some(&folder));
        assert_eq!(launch.cwd.as_deref(), Some(folder.as_path()));
        assert!(launch.args.is_empty());
    }

    /// Built with `join`, compared with `join`: the separator is the host's.
    #[test]
    fn the_windows_shells_are_found_where_windows_keeps_them() {
        let shells = windows_shells(
            &|name| match name {
                "SystemRoot" => Some("W".into()),
                "ProgramFiles" => Some("P".into()),
                _ => None,
            },
            &|_| true,
            &|_| None,
        );
        let ids: Vec<&str> = shells.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["pwsh", "powershell", "cmd"]);
        assert_eq!(
            shells[0].program,
            PathBuf::from("P").join("PowerShell").join("7").join("pwsh.exe")
        );
        assert_eq!(shells[2].program, PathBuf::from("W").join("System32").join("cmd.exe"));
        assert_eq!(shells[0].name, "PowerShell 7");
        assert_eq!(shells[1].name, "Windows PowerShell");
        assert_eq!(shells[2].name, "Command Prompt");
    }

    #[test]
    fn powershell_7_on_the_path_is_preferred_to_the_default_location() {
        let elsewhere = PathBuf::from("scoop").join("pwsh.exe");
        let found = elsewhere.clone();
        let shells = windows_shells(
            &|name| (name == "SystemRoot").then(|| "W".to_string()),
            &|_| true,
            &move |_| Some(found.clone()),
        );
        assert_eq!(shells[0].program, elsewhere);
    }

    #[test]
    fn a_machine_without_powershell_7_does_not_offer_it() {
        let shells = windows_shells(
            &|name| match name {
                "SystemRoot" => Some("W".into()),
                "ProgramFiles" => Some("P".into()),
                _ => None,
            },
            &|path| !path.ends_with("pwsh.exe"),
            &|_| None,
        );
        let ids: Vec<&str> = shells.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["powershell", "cmd"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_users_own_shell_is_first_and_listed_once() {
        let shells = unix_shells(
            Some("/usr/bin/zsh"),
            &|_| true,
            &|name| Some(PathBuf::from("/bin").join(name)),
            false,
        );
        let names: Vec<&str> = shells.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["zsh", "bash", "fish"]);
        assert_eq!(shells[0].program, PathBuf::from("/usr/bin/zsh"));
        assert_eq!(shells[0].id, "shell:/usr/bin/zsh");
        assert!(shells[0].args.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_variable_that_names_nothing_is_ignored() {
        let shells = unix_shells(
            Some("/nonexistent/sh"),
            &|path| path != Path::new("/nonexistent/sh"),
            &|name| (name == "bash").then(|| PathBuf::from("/bin/bash")),
            true,
        );
        assert_eq!(shells.len(), 1);
        assert_eq!(shells[0].name, "bash");
        assert_eq!(shells[0].args, ["-l"], "a macOS terminal starts a login shell");
    }

    #[test]
    fn the_remembered_shell_is_the_default_while_it_still_exists() {
        let wsl = Path::new("wsl.exe");
        let profiles = vec![Profile::wsl(wsl, "Ubuntu"), Profile::wsl(wsl, "Debian")];
        assert_eq!(default_profile(&profiles, Some("wsl:Debian")).map(|p| p.id.as_str()), {
            Some("wsl:Debian")
        });
        assert_eq!(default_profile(&profiles, Some("wsl:Removed")).map(|p| p.id.as_str()), {
            Some("wsl:Ubuntu")
        });
        assert_eq!(default_profile(&profiles, None).map(|p| p.id.as_str()), Some("wsl:Ubuntu"));
        assert_eq!(default_profile(&[], Some("pwsh")), None);
    }

    /// This machine has at least one shell, whatever it is.
    #[test]
    fn this_machine_has_a_shell() {
        let profiles = local_profiles();
        assert!(!profiles.is_empty(), "no shell was found on this machine");
        for profile in &profiles {
            assert!(profile.program.is_file(), "{} does not exist", profile.program.display());
            assert_eq!(resolve(&profile.id).as_ref(), Some(profile));
        }
        assert_eq!(resolve("no-such-shell"), None);
    }

    /// A program that never answers costs the timeout and nothing more.
    #[test]
    fn a_discovery_command_that_hangs_is_given_up_on_and_killed() {
        let Some(profile) = local_profiles().into_iter().next() else {
            return;
        };
        // Any shell, started with nothing on stdin it will act on and nothing
        // to make it exit: it sits there, which is the behaviour under test.
        let args: &[&str] = match profile.kind {
            ProfileKind::PowerShell7 | ProfileKind::WindowsPowerShell => {
                &["-NoProfile", "-Command", "Start-Sleep 60"]
            }
            // `exec`, so that the process killed is the one holding the pipe
            // and no `sleep` is left behind as somebody's orphan.
            ProfileKind::Unix => &["-c", "exec sleep 60"],
            // Never the first profile on a real machine, and `cmd` has no
            // way to wait that does not involve a second process.
            ProfileKind::CommandPrompt | ProfileKind::Wsl { .. } => return,
        };
        let started = std::time::Instant::now();
        let output = run_with_timeout(&profile.program, args, Duration::from_millis(400));
        assert_eq!(output, None);
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "giving up took {:?}",
            started.elapsed()
        );
    }
}
