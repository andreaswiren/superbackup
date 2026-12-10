//! WSL distributions: reading what there is, and building the commands that
//! would export and import them.
//!
//! # Nothing here runs `wsl.exe`
//!
//! This module **parses** what `wsl.exe` printed and **builds** command
//! lines. It does not spawn anything. That is a boundary, not an omission:
//!
//! - `wsl --export` force-stops the distribution it exports — every shell,
//!   editor server and dev server in it dies — and `wsl --unregister` deletes
//!   its disk with no undo. Code that can do those things should be small,
//!   obvious and elsewhere, behind the confirmations they deserve.
//! - A command line is data. Whether a distribution name can smuggle in a
//!   flag is a question a test can answer by reading the arguments, without
//!   a Windows machine and without anyone's distribution at stake.
//!
//! The one thing here that touches the system is a **read** of WSL's
//! registry key, which is where the size and the default user are.
//!
//! # Names
//!
//! A distribution's name reaches a command line. Every builder takes a
//! [`DistroName`], and the only way to get one is through
//! [`DistroName::parse`], which applies WSL's own rule and refuses anything
//! that begins with a dash.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Reading what wsl.exe printed
// ---------------------------------------------------------------------------

/// Turn `wsl.exe`'s output into text.
///
/// When its output is piped, `wsl.exe` writes UTF-16LE with no byte-order
/// mark — unless `WSL_UTF8=1` is set, when it writes UTF-8, and only on
/// versions new enough to know the variable. So the bytes are inspected:
/// a BOM settles it; otherwise text whose every other byte is zero is
/// UTF-16. Stray NULs and carriage returns are removed either way.
pub fn decode_output(bytes: &[u8]) -> String {
    let text = if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        decode_utf16le(rest)
    } else if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(rest).into_owned()
    } else if looks_like_utf16le(bytes) {
        decode_utf16le(bytes)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    text.chars().filter(|c| *c != '\0' && *c != '\r').collect()
}

fn decode_utf16le(bytes: &[u8]) -> String {
    // A trailing odd byte is not a character and is dropped.
    let units: Vec<u16> =
        bytes.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    String::from_utf16_lossy(&units)
}

/// ASCII text in UTF-16LE is a letter, a zero, a letter, a zero.
fn looks_like_utf16le(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(256)];
    if sample.len() < 4 {
        return false;
    }
    let zeros_at_odd = sample.iter().skip(1).step_by(2).filter(|b| **b == 0).count();
    let odd_positions = sample.len() / 2;
    // Most, not all: a name with a non-Latin letter has a non-zero high byte.
    zeros_at_odd * 2 > odd_positions
}

/// What `wsl -l -v` says a distribution is doing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DistroState {
    Running,
    Stopped,
    /// Being installed, converted, exported or removed. Not to be touched.
    Busy(String),
    /// A word this does not know — a translation, or a state added later.
    /// Treated as "might be running".
    Other(String),
}

impl DistroState {
    fn from_word(word: &str) -> DistroState {
        match word.to_ascii_lowercase().as_str() {
            "running" => DistroState::Running,
            "stopped" => DistroState::Stopped,
            "installing" | "uninstalling" | "converting" | "exporting" => {
                DistroState::Busy(word.to_string())
            }
            _ => DistroState::Other(word.to_string()),
        }
    }

    /// Whether exporting it would interrupt anything. `true` unless it is
    /// known to be stopped: when in doubt, warn.
    pub fn may_be_running(&self) -> bool {
        !matches!(self, DistroState::Stopped)
    }
}

/// One row of `wsl --list --verbose`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedDistro {
    pub name: String,
    pub state: DistroState,
    /// 1 or 2.
    pub generation: u8,
    /// Marked with `*`: what a bare `wsl` starts.
    pub is_default: bool,
}

/// Read `wsl --list --verbose`.
///
/// By shape, not by words. A row is an optional `*`, a name, a state and a
/// version number; the last two are taken from the right. A line that does
/// not end in a 1 or a 2 is not a row — which disposes of the header in
/// whatever language it is in, and of "there are no distributions" in
/// whatever language *that* is in.
pub fn parse_list_verbose(text: &str) -> Vec<ListedDistro> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut tokens: Vec<&str> = line.split_whitespace().collect();
        let is_default = tokens.first() == Some(&"*");
        if is_default {
            tokens.remove(0);
        } else if let Some(first) = tokens.first_mut() {
            // No space after the marker.
            if let Some(rest) = first.strip_prefix('*') {
                if !rest.is_empty() {
                    *first = rest;
                    out.extend(row(&tokens, true));
                    continue;
                }
            }
        }
        out.extend(row(&tokens, is_default));
    }
    out
}

fn row(tokens: &[&str], is_default: bool) -> Option<ListedDistro> {
    if tokens.len() < 3 {
        return None;
    }
    let generation = match tokens[tokens.len() - 1] {
        "1" => 1,
        "2" => 2,
        _ => return None,
    };
    let state = DistroState::from_word(tokens[tokens.len() - 2]);
    let name = tokens[..tokens.len() - 2].join(" ");
    Some(ListedDistro { name, state, generation, is_default })
}

/// WSL's own version, `2.6.2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct WslVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl WslVersion {
    pub const fn new(major: u32, minor: u32, patch: u32) -> WslVersion {
        WslVersion { major, minor, patch }
    }

    /// Read it from `wsl --version`.
    ///
    /// The label before the number is translated ("WSL version:",
    /// "WSL-version:"), so it is ignored: the answer is the first dotted
    /// number on the first line that has one. `None` for the inbox
    /// `wsl.exe`, which has no `--version` and prints its usage instead.
    pub fn parse(text: &str) -> Option<WslVersion> {
        let line = text.lines().find(|l| !l.trim().is_empty())?;
        line.split(|c: char| !(c.is_ascii_digit() || c == '.')).find_map(|candidate| {
            let mut parts = candidate.split('.').filter(|p| !p.is_empty());
            let major = parts.next()?.parse().ok()?;
            let minor = parts.next()?.parse().ok()?;
            let patch = parts.next()?.parse().ok()?;
            Some(WslVersion { major, minor, patch })
        })
    }
}

impl std::fmt::Display for WslVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// What this WSL can be asked to do.
///
/// From WSL's release notes. An unknown version — the inbox `wsl.exe` — gets
/// the minimum: plain tar export and import, which every version has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// `--vhd` on export and import, and `--import-in-place`. 0.58.
    pub vhd: bool,
    /// `WSL_UTF8=1` makes output UTF-8. 0.64.
    pub utf8_output: bool,
    /// `--manage <d> --set-sparse`. 2.0.0.
    pub set_sparse: bool,
    /// `--manage <d> --move`. 2.3.11.
    pub move_distro: bool,
    /// `--export --format`, with `tar.gz`. 2.4.4.
    pub export_format: bool,
    /// `--manage <d> --set-default-user`. 2.4.4.
    pub set_default_user: bool,
    /// `--export --format tar.xz`, and `--manage <d> --resize`. 2.5.1.
    pub export_xz: bool,
}

impl Capabilities {
    pub fn for_version(version: Option<WslVersion>) -> Capabilities {
        let Some(v) = version else {
            return Capabilities::default();
        };
        let since = |major, minor, patch| v >= WslVersion::new(major, minor, patch);
        Capabilities {
            vhd: since(0, 58, 0),
            utf8_output: since(0, 64, 0),
            set_sparse: since(2, 0, 0),
            move_distro: since(2, 3, 11),
            export_format: since(2, 4, 4),
            set_default_user: since(2, 4, 4),
            export_xz: since(2, 5, 1),
        }
    }
}

// ---------------------------------------------------------------------------
// Whose distribution is it
// ---------------------------------------------------------------------------

/// What a distribution is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DistroRole {
    /// Somebody's Linux.
    User,
    /// Where a container engine lives. Exporting it stops the engine and
    /// every container in it, and its contents are the engine's business —
    /// containers are backed up through the engine, not through this.
    Engine { product: &'static str },
}

/// Classify by name.
///
/// These are the names the products create. One of them can also be told to
/// live inside an ordinary distribution; see [`classify_with_hosts`].
pub fn classify(name: &str) -> DistroRole {
    let lower = name.to_ascii_lowercase();
    let product = if lower == "docker-desktop" || lower == "docker-desktop-data" {
        "Docker Desktop"
    } else if lower == "kiri" || lower.starts_with("kiri-") {
        "Kiri"
    } else if lower == "rancher-desktop" || lower == "rancher-desktop-data" {
        "Rancher Desktop"
    } else if lower.starts_with("podman-machine-") {
        "Podman"
    } else {
        return DistroRole::User;
    };
    DistroRole::Engine { product }
}

/// Classify by name, and by what the engines themselves say.
///
/// `engine_hosts` are distribution names engines reported living in (one
/// engine puts this on every container it lists). A distribution named there
/// is an engine host whatever it is called — exporting an `Ubuntu` that an
/// engine has moved into would take the engine down like any other.
pub fn classify_with_hosts(name: &str, engine_hosts: &[String]) -> DistroRole {
    match classify(name) {
        DistroRole::User if engine_hosts.iter().any(|h| h.eq_ignore_ascii_case(name)) => {
            DistroRole::Engine { product: "a container engine" }
        }
        role => role,
    }
}

// ---------------------------------------------------------------------------
// Names
// ---------------------------------------------------------------------------

/// Why a name was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WslError {
    #[error(
        "{0:?} is not a name WSL accepts for a distribution. Names are 1 to 255 letters, digits, \
         dots, dashes and underscores, and do not begin with a dash."
    )]
    BadName(String),

    #[error("{0:?} is not a Linux user name.")]
    BadUser(String),

    #[error("{0:?} is not a path that can be archived: {1}")]
    BadPath(String, &'static str),

    /// The installed WSL is too old for what was asked.
    #[error("This needs WSL {needs} or newer{}.", .found.map(|v| format!(" (this is {v})")).unwrap_or_default())]
    TooOld { needs: WslVersion, found: Option<WslVersion> },
}

/// A distribution name that is safe to put on a command line.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DistroName(String);

impl DistroName {
    /// WSL's own rule (`^[a-zA-Z0-9._-]{1,255}$`), and then some:
    ///
    /// - **no leading dash** — WSL would take it for an option;
    /// - not `.` or `..`, which are names of nothing;
    /// - not `Legacy`, which WSL reserves for the pre-2017 installation.
    pub fn parse(name: &str) -> Result<DistroName, WslError> {
        let acceptable = !name.is_empty()
            && name.len() <= 255
            && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            && !name.starts_with('-')
            && name != "."
            && name != ".."
            && !name.eq_ignore_ascii_case("legacy");
        if acceptable {
            Ok(DistroName(name.to_string()))
        } else {
            Err(WslError::BadName(name.to_string()))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for DistroName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether this can be a Linux user name on a command line.
///
/// Deliberately a little wider than the rule `adduser` applies by default
/// (lower case only): a distribution may have been set up with a name that
/// tool would have refused, and refusing to restore its default user would
/// be the wrong way to be strict. What matters here is what the name can
/// *not* be: empty, an option, or anything with a space or a shell character
/// in it.
pub fn valid_user(user: &str) -> bool {
    let mut chars = user.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    user.len() <= 32
        && (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

// ---------------------------------------------------------------------------
// Command lines
// ---------------------------------------------------------------------------

/// What running a command would do to the machine.
///
/// So that whatever does run these can refuse, confirm or warn by kind
/// instead of by reading arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Changes nothing.
    ReadOnly,
    /// Starts the distribution if it is stopped; stops nothing.
    RunsInside,
    /// **Force-stops the distribution**: everything running in it ends.
    StopsDistribution,
    /// Registers a new distribution. Fails if the name is taken.
    CreatesDistribution,
    /// Changes a setting of an existing distribution.
    ChangesDistribution,
    /// **Deletes the distribution and its disk. There is no undo.**
    DestroysDistribution,
}

/// A `wsl.exe` invocation, as data.
///
/// Arguments are separate strings and are meant to be handed to the process
/// API as they are. There is no shell anywhere, so nothing in them is
/// quoted, and nothing in them needs to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WslCommand {
    pub program: &'static str,
    pub args: Vec<OsString>,
    /// Environment to add. `WSL_UTF8=1` on everything whose output is read.
    pub env: Vec<(&'static str, &'static str)>,
    pub effect: Effect,
}

impl WslCommand {
    fn new(effect: Effect, args: Vec<OsString>) -> WslCommand {
        WslCommand { program: "wsl.exe", args, env: vec![("WSL_UTF8", "1")], effect }
    }

    /// The arguments as text, for tests and for showing a person what will
    /// run. Not for running: see the type's notes.
    pub fn args_lossy(&self) -> Vec<String> {
        self.args.iter().map(|a| a.to_string_lossy().into_owned()).collect()
    }
}

fn os(text: &str) -> OsString {
    OsString::from(text)
}

/// The archive format of an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// Uncompressed tar. The one to use for backups: the repository
    /// compresses and deduplicates, and both work far better on a plain tar
    /// than on a compressed one, where one changed byte changes everything
    /// after it.
    #[default]
    Tar,
    TarGz,
    TarXz,
    /// The whole virtual disk, byte for byte.
    Vhd,
}

/// Where an export goes, or an import comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stream {
    File(PathBuf),
    /// `-`: the process's standard output (export) or input (import).
    Stdio,
}

impl Stream {
    fn arg(&self) -> OsString {
        match self {
            Stream::File(path) => path.clone().into_os_string(),
            Stream::Stdio => os("-"),
        }
    }
}

pub fn list_verbose() -> WslCommand {
    WslCommand::new(Effect::ReadOnly, vec![os("--list"), os("--verbose")])
}

pub fn version() -> WslCommand {
    WslCommand::new(Effect::ReadOnly, vec![os("--version")])
}

/// `wsl --export`. **Stops the distribution.**
///
/// For [`ExportFormat::Tar`] no `--format` is passed at all, because tar is
/// what every version writes by default and older ones do not know the
/// option.
pub fn export(
    distro: &DistroName,
    to: &Stream,
    format: ExportFormat,
    caps: Capabilities,
    found: Option<WslVersion>,
) -> Result<WslCommand, WslError> {
    let mut args = vec![os("--export"), os(distro.as_str()), to.arg()];
    match format {
        ExportFormat::Tar => {}
        ExportFormat::TarGz => {
            if !caps.export_format {
                return Err(WslError::TooOld { needs: WslVersion::new(2, 4, 4), found });
            }
            args.extend([os("--format"), os("tar.gz")]);
        }
        ExportFormat::TarXz => {
            if !caps.export_xz {
                return Err(WslError::TooOld { needs: WslVersion::new(2, 5, 1), found });
            }
            args.extend([os("--format"), os("tar.xz")]);
        }
        ExportFormat::Vhd => {
            if caps.export_format {
                args.extend([os("--format"), os("vhd")]);
            } else if caps.vhd {
                // The spelling from before `--format` existed.
                args.push(os("--vhd"));
            } else {
                return Err(WslError::TooOld { needs: WslVersion::new(0, 58, 0), found });
            }
        }
    }
    Ok(WslCommand::new(Effect::StopsDistribution, args))
}

/// `wsl --import`: register `distro` from a tar, with its disk in
/// `install_dir`. Always as WSL 2. Fails, harmlessly, if the name is taken.
pub fn import(distro: &DistroName, install_dir: &Path, from: &Stream) -> WslCommand {
    WslCommand::new(
        Effect::CreatesDistribution,
        vec![
            os("--import"),
            os(distro.as_str()),
            install_dir.as_os_str().to_os_string(),
            from.arg(),
            os("--version"),
            os("2"),
        ],
    )
}

/// `wsl --import-in-place`: register an existing `.vhdx` where it lies.
pub fn import_in_place(
    distro: &DistroName,
    vhdx: &Path,
    caps: Capabilities,
    found: Option<WslVersion>,
) -> Result<WslCommand, WslError> {
    if !caps.vhd {
        return Err(WslError::TooOld { needs: WslVersion::new(0, 58, 0), found });
    }
    Ok(WslCommand::new(
        Effect::CreatesDistribution,
        vec![os("--import-in-place"), os(distro.as_str()), vhdx.as_os_str().to_os_string()],
    ))
}

/// `wsl --terminate`. **Stops the distribution.**
/// Start a distribution by running `true` in it: it boots, the command
/// exits, and WSL keeps it up for a while as it does after any command.
///
/// What a backup uses to put back a distribution its export stopped. It
/// starts the distribution and nothing in it — whatever was running there
/// before is not brought back, and the job says so.
pub fn start(distro: &DistroName) -> WslCommand {
    WslCommand::new(
        Effect::RunsInside,
        vec![os("--distribution"), os(distro.as_str()), os("--exec"), os("true")],
    )
}

pub fn terminate(distro: &DistroName) -> WslCommand {
    WslCommand::new(Effect::StopsDistribution, vec![os("--terminate"), os(distro.as_str())])
}

/// `wsl --unregister`. **Deletes the distribution and its disk.**
pub fn unregister(distro: &DistroName) -> WslCommand {
    WslCommand::new(Effect::DestroysDistribution, vec![os("--unregister"), os(distro.as_str())])
}

/// `wsl --manage <d> --set-default-user`: undo the one thing an import
/// always gets wrong, which is coming back with root as the default user.
pub fn set_default_user(
    distro: &DistroName,
    user: &str,
    caps: Capabilities,
    found: Option<WslVersion>,
) -> Result<WslCommand, WslError> {
    if !valid_user(user) {
        return Err(WslError::BadUser(user.to_string()));
    }
    if !caps.set_default_user {
        return Err(WslError::TooOld { needs: WslVersion::new(2, 4, 4), found });
    }
    Ok(WslCommand::new(
        Effect::ChangesDistribution,
        vec![os("--manage"), os(distro.as_str()), os("--set-default-user"), os(user)],
    ))
}

/// Ask a distribution which user has this id. Used at backup time, so the
/// default user can be recorded by name.
pub fn user_of_uid(distro: &DistroName, uid: u32) -> WslCommand {
    WslCommand::new(
        Effect::RunsInside,
        vec![
            os("-d"),
            os(distro.as_str()),
            os("-u"),
            os("root"),
            os("-e"),
            os("getent"),
            os("passwd"),
            os(&uid.to_string()),
        ],
    )
}

/// A tar of `paths`, made *inside* the running distribution and written to
/// standard output. Stops nothing.
///
/// `paths` are relative to `/`; `.` is the whole system.
///
/// # `-e`, not `--`
///
/// After `--`, `wsl.exe` hands the rest to the distribution's login shell,
/// which expands `$` and globs and splits on spaces. `-e` executes the
/// program directly with the arguments as given. With `-e` a path is a
/// path; with `--` it is a piece of shell script.
pub fn live_archive(distro: &DistroName, paths: &[String]) -> Result<WslCommand, WslError> {
    if paths.is_empty() {
        return Err(WslError::BadPath(String::new(), "nothing was chosen"));
    }
    let mut args = vec![
        os("-d"),
        os(distro.as_str()),
        os("-u"),
        os("root"),
        os("-e"),
        os("tar"),
        os("--numeric-owner"),
        os("--xattrs"),
        // Stay on the distribution's own disk: not /proc, not /sys, and
        // above all not /mnt/c, which is the whole Windows drive.
        os("--one-file-system"),
        os("-C"),
        os("/"),
        os("-cf"),
        os("-"),
        // Everything after this is a file name to tar, even if it looks
        // like an option.
        os("--"),
    ];
    for path in paths {
        args.push(os(&archive_path(path)?));
    }
    Ok(WslCommand::new(Effect::RunsInside, args))
}

/// A path for [`live_archive`], relative to `/`.
fn archive_path(path: &str) -> Result<String, WslError> {
    let refuse = |why| Err(WslError::BadPath(path.to_string(), why));
    let relative = path.trim_start_matches('/');
    if path.is_empty() {
        return refuse("it is empty");
    }
    if path.contains('\0') || path.contains('\n') {
        return refuse("it contains a character no file name has");
    }
    if relative.is_empty() || relative == "." {
        return Ok(".".to_string());
    }
    if relative.split('/').any(|segment| segment == "..") {
        return refuse("it climbs out with ..");
    }
    Ok(relative.trim_end_matches('/').to_string())
}

// ---------------------------------------------------------------------------
// The registry
// ---------------------------------------------------------------------------

/// What WSL keeps about a distribution under
/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss\{GUID}`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegisteredDistro {
    /// `{xxxxxxxx-…}`, the subkey's name.
    pub guid: String,
    pub name: String,
    /// The folder its disk is in. May begin with `\\?\`.
    pub base_path: Option<String>,
    /// `ext4.vhdx` unless it was imported in place.
    pub vhd_file_name: Option<String>,
    /// 1 or 2.
    pub generation: Option<u32>,
    /// The default user's id. **This is the only place it is stored** — it
    /// is not in an export.
    pub default_uid: Option<u32>,
    /// `ubuntu`, `debian`, … on WSL new enough to record it.
    pub flavor: Option<String>,
    pub os_version: Option<String>,
    pub is_default: bool,
}

impl RegisteredDistro {
    /// The virtual disk file, for a WSL 2 distribution.
    ///
    /// Its size is an *upper bound* on an export's: a virtual disk does not
    /// shrink when files are deleted from it.
    pub fn disk_path(&self) -> Option<PathBuf> {
        if self.generation == Some(1) {
            return None;
        }
        let base = self.base_path.as_deref()?.trim();
        if base.is_empty() {
            return None;
        }
        // `\\?\C:\…` is the same folder as `C:\…`; the prefix only turns off
        // path parsing, and joins and displays read better without it.
        let base = base.strip_prefix(r"\\?\").unwrap_or(base);
        let file = self.vhd_file_name.as_deref().map(str::trim).filter(|f| !f.is_empty());
        // Joined by hand with a backslash: this is a Windows path whichever
        // system the test that reads it runs on.
        Some(PathBuf::from(format!(
            "{}\\{}",
            base.trim_end_matches(['\\', '/']),
            file.unwrap_or("ext4.vhdx")
        )))
    }
}

/// Read every registered distribution. Windows only; see the counterpart
/// below for everywhere else.
///
/// A read of `HKEY_CURRENT_USER`. Nothing is written, and no distribution is
/// started by looking.
#[cfg(windows)]
pub fn registered() -> Vec<RegisteredDistro> {
    registry::read()
}

/// There is no WSL here, so there is nothing registered.
#[cfg(not(windows))]
pub fn registered() -> Vec<RegisteredDistro> {
    Vec::new()
}

/// The size in bytes of a distribution's virtual disk, if it can be read.
///
/// Takes the record instead of reading the registry itself so that a list of
/// distributions costs one registry read, not one per row.
pub fn disk_size(distro: &RegisteredDistro) -> Option<u64> {
    let path = distro.disk_path()?;
    std::fs::metadata(path).ok().map(|m| m.len())
}

#[cfg(windows)]
mod registry {
    //! The handful of registry reads WSL enumeration needs.
    //!
    //! `platform::win32` has the same wrappers and is private to `platform`;
    //! widening it for one caller would touch a module this work was asked
    //! to leave alone. This copy is read-only by construction: it opens keys
    //! with `KEY_READ` and has no function that writes.

    use super::RegisteredDistro;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_READ, REG_VALUE_TYPE,
    };

    const LXSS: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn from_wide(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    /// An open key, closed on drop.
    struct Key(HKEY);

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: `self.0` came from RegOpenKeyExW below and is closed
            // exactly once: `Key` is not `Copy` and nothing else closes it.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    impl Key {
        fn open(parent: HKEY, path: &str) -> Option<Key> {
            let wpath = wide(path);
            let mut handle = HKEY::default();
            // SAFETY: `wpath` is NUL-terminated UTF-16 that outlives the
            // call; `handle` is a valid out-parameter. `KEY_READ` only.
            let status = unsafe {
                RegOpenKeyExW(parent, PCWSTR(wpath.as_ptr()), None, KEY_READ, &mut handle)
            };
            (status == ERROR_SUCCESS).then_some(Key(handle))
        }

        fn string(&self, name: &str) -> Option<String> {
            let wname = wide(name);
            let mut kind = REG_VALUE_TYPE::default();
            let mut size: u32 = 0;
            // SAFETY: a null data pointer asks for the size; `size` and
            // `kind` are valid out-parameters.
            let status = unsafe {
                RegQueryValueExW(
                    self.0,
                    PCWSTR(wname.as_ptr()),
                    None,
                    Some(&mut kind),
                    None,
                    Some(&mut size),
                )
            };
            if status != ERROR_SUCCESS && status != ERROR_MORE_DATA {
                return None;
            }
            if size == 0 {
                return Some(String::new());
            }
            // `size` is in bytes; registry strings are UTF-16.
            let mut buf = vec![0u16; (size as usize).div_ceil(2) + 1];
            let mut cap = (buf.len() * 2) as u32;
            // SAFETY: `buf` has `cap` writable bytes and outlives the call;
            // the API writes at most `cap` bytes.
            let status = unsafe {
                RegQueryValueExW(
                    self.0,
                    PCWSTR(wname.as_ptr()),
                    None,
                    Some(&mut kind),
                    Some(buf.as_mut_ptr().cast::<u8>()),
                    Some(&mut cap),
                )
            };
            (status == ERROR_SUCCESS).then(|| from_wide(&buf))
        }

        fn dword(&self, name: &str) -> Option<u32> {
            let wname = wide(name);
            let mut value: u32 = 0;
            let mut size = std::mem::size_of::<u32>() as u32;
            // SAFETY: `value` is exactly `size` bytes of writable storage.
            let status = unsafe {
                RegQueryValueExW(
                    self.0,
                    PCWSTR(wname.as_ptr()),
                    None,
                    None,
                    Some(std::ptr::from_mut(&mut value).cast::<u8>()),
                    Some(&mut size),
                )
            };
            (status == ERROR_SUCCESS).then_some(value)
        }

        fn subkeys(&self) -> Vec<String> {
            // 256 is the documented maximum length of a key name.
            const MAX_KEY_NAME: usize = 256;
            let mut out = Vec::new();
            // Bounded, so a hive that never says "no more" cannot spin this.
            for index in 0..4096u32 {
                let mut buf = vec![0u16; MAX_KEY_NAME];
                let mut len = buf.len() as u32;
                // SAFETY: `buf` holds `len` writable UTF-16 units and
                // outlives the call; the unwanted out-parameters are `None`.
                let status = unsafe {
                    RegEnumKeyExW(
                        self.0,
                        index,
                        Some(PWSTR(buf.as_mut_ptr())),
                        &mut len,
                        None,
                        None,
                        None,
                        None,
                    )
                };
                if status != ERROR_SUCCESS {
                    break;
                }
                out.push(from_wide(&buf[..len as usize]));
            }
            out
        }
    }

    pub(super) fn read() -> Vec<RegisteredDistro> {
        // No key at all is a machine without WSL: nothing registered.
        let Some(root) = Key::open(HKEY_CURRENT_USER, LXSS) else {
            return Vec::new();
        };
        let default = root.string("DefaultDistribution").unwrap_or_default();
        let mut out = Vec::new();
        for guid in root.subkeys() {
            let Some(key) = Key::open(root.0, &guid) else {
                continue;
            };
            let Some(name) = key.string("DistributionName").filter(|n| !n.is_empty()) else {
                continue;
            };
            out.push(RegisteredDistro {
                is_default: !default.is_empty() && guid.eq_ignore_ascii_case(&default),
                guid,
                name,
                base_path: key.string("BasePath").filter(|s| !s.is_empty()),
                vhd_file_name: key.string("VhdFileName").filter(|s| !s.is_empty()),
                generation: key.dword("Version"),
                default_uid: key.dword("DefaultUid"),
                flavor: key.string("Flavor").filter(|s| !s.is_empty()),
                os_version: key.string("OsVersion").filter(|s| !s.is_empty()),
            });
        }
        out.sort_by_key(|a| a.name.to_lowercase());
        out
    }
}

// ---------------------------------------------------------------------------
// The two sources, joined
// ---------------------------------------------------------------------------

/// A distribution, with everything known about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Distro {
    pub name: String,
    pub role: DistroRole,
    /// `None` when `wsl.exe` did not list it (it was read from the registry
    /// only — WSL is not installed properly, or could not be run).
    pub state: Option<DistroState>,
    pub generation: Option<u8>,
    pub is_default: bool,
    pub registered: Option<RegisteredDistro>,
}

impl Distro {
    /// Whether this is offered for backup by default.
    pub fn is_backup_candidate(&self) -> bool {
        self.role == DistroRole::User
    }

    /// Whether [`DistroName::parse`] would take its name. A distribution
    /// with a name that fails this exists (WSL made it) but cannot be put on
    /// a command line by us.
    pub fn name_is_usable(&self) -> bool {
        DistroName::parse(&self.name).is_ok()
    }
}

/// Join the listing with the registry, by name, ignoring case as WSL does.
///
/// Sorted with the default first and then by name, engines last.
pub fn combine(
    listed: &[ListedDistro],
    registered: &[RegisteredDistro],
    engine_hosts: &[String],
) -> Vec<Distro> {
    let mut out: Vec<Distro> = Vec::new();
    for l in listed {
        let reg = registered.iter().find(|r| r.name.eq_ignore_ascii_case(&l.name));
        out.push(Distro {
            name: l.name.clone(),
            role: classify_with_hosts(&l.name, engine_hosts),
            state: Some(l.state.clone()),
            generation: Some(l.generation),
            is_default: l.is_default,
            registered: reg.cloned(),
        });
    }
    for r in registered {
        if !out.iter().any(|d| d.name.eq_ignore_ascii_case(&r.name)) {
            out.push(Distro {
                name: r.name.clone(),
                role: classify_with_hosts(&r.name, engine_hosts),
                state: None,
                generation: r.generation.and_then(|g| u8::try_from(g).ok()),
                is_default: r.is_default,
                registered: Some(r.clone()),
            });
        }
    }
    out.sort_by_key(|d| (d.role != DistroRole::User, !d.is_default, d.name.to_lowercase()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16le(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    /// The listing as `wsl.exe` wrote it to a pipe on a real machine, with
    /// the names changed: UTF-16LE, no BOM, CRLF, English headers.
    const LISTING: &str = "  NAME              STATE           VERSION\r\n\
                           * Ubuntu            Stopped         2\r\n\
                           \x20 docker-desktop    Stopped         2\r\n\
                           \x20 work-dev          Stopped         2\r\n\
                           \x20 kiri              Running         2\r\n\
                           \x20 old-debian        Stopped         1\r\n";

    fn names(list: &[ListedDistro]) -> Vec<&str> {
        list.iter().map(|d| d.name.as_str()).collect()
    }

    #[test]
    fn the_listing_reads_as_wsl_writes_it_to_a_pipe() {
        let listed = parse_list_verbose(&decode_output(&utf16le(LISTING)));
        assert_eq!(
            names(&listed),
            vec!["Ubuntu", "docker-desktop", "work-dev", "kiri", "old-debian"]
        );
        assert!(listed[0].is_default);
        assert_eq!(listed.iter().filter(|d| d.is_default).count(), 1);
        assert_eq!(listed[3].state, DistroState::Running);
        assert_eq!(listed[0].state, DistroState::Stopped);
        assert_eq!(listed[4].generation, 1);
        assert_eq!(listed[0].generation, 2);
    }

    /// The same bytes four ways: with a BOM, without, as UTF-8 (what
    /// `WSL_UTF8=1` gives), and UTF-8 with a BOM.
    #[test]
    fn every_encoding_wsl_might_use_decodes_to_the_same_text() {
        let expected = parse_list_verbose(&LISTING.replace('\r', ""));
        assert_eq!(expected.len(), 5);

        let mut with_bom = vec![0xFF, 0xFE];
        with_bom.extend(utf16le(LISTING));
        let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
        utf8_bom.extend(LISTING.as_bytes());

        for bytes in [utf16le(LISTING), with_bom, LISTING.as_bytes().to_vec(), utf8_bom] {
            assert_eq!(parse_list_verbose(&decode_output(&bytes)), expected);
        }
        assert_eq!(decode_output(b""), "");
        assert_eq!(
            decode_output(&utf16le("a")),
            "a",
            "too short to guess at: read as it is, NULs dropped"
        );
    }

    /// The header and the states in another language. The header is skipped
    /// because it does not end in a version number, and a state word nobody
    /// here knows is kept as it is and treated as "might be running".
    #[test]
    fn a_listing_in_another_language_still_parses_by_shape() {
        let translated = "  NAMN              LÄGE            VERSION\n\
                          * Ubuntu            Stoppad         2\n\
                          \x20 work-dev          Körs            2\n";
        let listed = parse_list_verbose(&decode_output(&utf16le(translated)));
        assert_eq!(names(&listed), vec!["Ubuntu", "work-dev"]);
        assert_eq!(listed[0].state, DistroState::Other("Stoppad".into()));
        assert!(listed[0].state.may_be_running(), "unknown is treated as possibly running");
        assert!(!DistroState::Stopped.may_be_running());
        assert!(DistroState::from_word("Installing").may_be_running());
    }

    /// What `wsl.exe` prints instead of a table is not a table.
    #[test]
    fn messages_that_are_not_a_listing_give_no_distributions() {
        for text in [
            "",
            "Windows Subsystem for Linux has no installed distributions.\n\
             Use 'wsl.exe --list --online' to list available distributions\n",
            "The Windows Subsystem for Linux optional component is not enabled. Please enable it and try again.\n",
            "  NAME   STATE   VERSION\n",
            "Error code: Wsl/WSL_E_DEFAULT_DISTRO_NOT_FOUND\n",
        ] {
            assert!(parse_list_verbose(text).is_empty(), "{text:?}");
        }
    }

    #[test]
    fn odd_rows_are_read_or_skipped_never_misread() {
        // No space after the marker; trailing spaces; a busy state.
        let listed =
            parse_list_verbose("*Ubuntu Running 2   \n  temp Installing 2\n  half Stopped\n");
        assert_eq!(names(&listed), vec!["Ubuntu", "temp"]);
        assert!(listed[0].is_default);
        assert_eq!(listed[1].state, DistroState::Busy("Installing".into()));
    }

    #[test]
    fn the_version_is_read_whatever_language_its_label_is_in() {
        let english =
            "WSL version: 2.6.2.0\r\nKernel version: 6.6.87.2-1\r\nWSLg version: 1.0.66\r\n";
        assert_eq!(WslVersion::parse(english), Some(WslVersion::new(2, 6, 2)));
        assert_eq!(WslVersion::parse("WSL-version: 2.4.4.0\n"), Some(WslVersion::new(2, 4, 4)));
        assert_eq!(WslVersion::parse("Version de WSL : 2.0.9.0\n"), Some(WslVersion::new(2, 0, 9)));
        assert_eq!(
            WslVersion::parse(&decode_output(&utf16le(english))),
            Some(WslVersion::new(2, 6, 2))
        );
        // The inbox wsl.exe has no --version: it prints its usage.
        assert_eq!(
            WslVersion::parse(
                "Invalid command line option: --version\nUsage: wsl.exe [Argument]\n"
            ),
            None
        );
        assert_eq!(WslVersion::parse(""), None);
        assert_eq!(WslVersion::new(2, 6, 2).to_string(), "2.6.2");
    }

    #[test]
    fn capabilities_follow_the_release_each_arrived_in() {
        let at = |a, b, c| Capabilities::for_version(Some(WslVersion::new(a, b, c)));
        assert_eq!(
            Capabilities::for_version(None),
            Capabilities::default(),
            "the inbox one: the minimum"
        );
        assert!(!Capabilities::default().vhd && !Capabilities::default().export_format);

        assert!(at(0, 58, 0).vhd && !at(0, 57, 9).vhd);
        assert!(at(0, 64, 0).utf8_output && !at(0, 63, 0).utf8_output);
        assert!(at(2, 0, 0).set_sparse && !at(1, 2, 5).set_sparse);
        assert!(at(2, 3, 11).move_distro && !at(2, 3, 10).move_distro);
        assert!(at(2, 4, 4).export_format && !at(2, 4, 3).export_format);
        assert!(at(2, 4, 4).set_default_user && !at(2, 3, 26).set_default_user);
        assert!(at(2, 5, 1).export_xz && !at(2, 4, 13).export_xz);
        let newest = at(2, 6, 2);
        assert!(newest.vhd && newest.export_format && newest.export_xz && newest.set_default_user);
    }

    #[test]
    fn engine_distributions_are_told_from_somebodys_linux() {
        for (name, product) in [
            ("docker-desktop", "Docker Desktop"),
            ("docker-desktop-data", "Docker Desktop"),
            ("kiri", "Kiri"),
            ("kiri-dev", "Kiri"),
            ("KIRI", "Kiri"),
            ("rancher-desktop", "Rancher Desktop"),
            ("podman-machine-default", "Podman"),
        ] {
            assert_eq!(classify(name), DistroRole::Engine { product }, "{name}");
        }
        for name in [
            "Ubuntu",
            "Ubuntu-24.04",
            "work-dev",
            "kirill",
            "docker",
            "my-docker-desktop",
            "podman",
        ] {
            assert_eq!(classify(name), DistroRole::User, "{name}");
        }
    }

    /// An engine can live in an ordinary distribution. If it says so, that
    /// distribution is not exported from under it.
    #[test]
    fn a_distribution_an_engine_says_it_lives_in_is_an_engine_host() {
        let hosts = vec!["ubuntu".to_string()];
        assert!(matches!(classify_with_hosts("Ubuntu", &hosts), DistroRole::Engine { .. }));
        assert_eq!(classify_with_hosts("Debian", &hosts), DistroRole::User);
        assert_eq!(classify_with_hosts("kiri", &hosts), DistroRole::Engine { product: "Kiri" });
        assert_eq!(classify_with_hosts("Ubuntu", &[]), DistroRole::User);
    }

    /// A name goes on a command line. Nothing that could be read as anything
    /// but a name gets to be a `DistroName`.
    #[test]
    fn a_name_that_could_be_read_as_anything_else_is_refused() {
        for good in ["Ubuntu", "Ubuntu-24.04", "work_dev", "a", "1", "x.y", &"n".repeat(255)] {
            assert_eq!(
                DistroName::parse(good).map(|n| n.as_str().to_string()).as_deref(),
                Ok(good)
            );
        }
        for bad in [
            "",
            "-",
            "--unregister",
            "-d",
            "name with space",
            "name;rm",
            "a&b",
            "a|b",
            "$(whoami)",
            "`id`",
            "a\"b",
            "a'b",
            "..",
            ".",
            "a/b",
            r"a\b",
            "Legacy",
            "legacy",
            "naïve",
            "a\nb",
            "a\0b",
            &"n".repeat(256),
        ] {
            let refused = DistroName::parse(bad).expect_err(bad);
            assert_eq!(refused, WslError::BadName(bad.to_string()));
        }
        assert!(DistroName::parse("x").expect("ok").to_string() == "x");
    }

    fn name(text: &str) -> DistroName {
        DistroName::parse(text).expect("a valid name")
    }

    fn newest() -> (Capabilities, Option<WslVersion>) {
        let v = WslVersion::new(2, 6, 2);
        (Capabilities::for_version(Some(v)), Some(v))
    }

    fn inbox() -> (Capabilities, Option<WslVersion>) {
        (Capabilities::for_version(None), None)
    }

    /// The command a backup would run, read as data.
    #[test]
    fn an_export_is_built_as_separate_arguments_and_says_it_stops_the_distribution() {
        let (caps, v) = newest();
        let target = Stream::File(PathBuf::from(r"C:\staging\run 1\Ubuntu.tar"));
        let command = export(&name("Ubuntu"), &target, ExportFormat::Tar, caps, v).expect("built");

        assert_eq!(command.program, "wsl.exe");
        assert_eq!(
            command.args_lossy(),
            vec!["--export", "Ubuntu", r"C:\staging\run 1\Ubuntu.tar"]
        );
        assert_eq!(command.args.len(), 3, "a path with a space is still one argument");
        assert_eq!(command.effect, Effect::StopsDistribution);
        assert_eq!(command.env, vec![("WSL_UTF8", "1")]);

        // To standard output, for streaming.
        let piped =
            export(&name("Ubuntu"), &Stream::Stdio, ExportFormat::Tar, caps, v).expect("built");
        assert_eq!(piped.args_lossy(), vec!["--export", "Ubuntu", "-"]);
    }

    /// Plain tar passes no `--format`, so it works on every version; the
    /// rest are refused where they would not be understood.
    #[test]
    fn export_formats_are_spelled_for_the_wsl_that_is_installed() {
        let to = Stream::Stdio;
        let (new_caps, new_v) = newest();
        let (old_caps, old_v) = inbox();
        let args =
            |format, caps, v| export(&name("d"), &to, format, caps, v).map(|c| c.args_lossy());

        assert_eq!(
            args(ExportFormat::Tar, old_caps, old_v),
            Ok(vec!["--export".into(), "d".into(), "-".into()])
        );
        assert_eq!(
            args(ExportFormat::TarGz, new_caps, new_v).expect("built")[3..],
            ["--format".to_string(), "tar.gz".to_string()]
        );
        assert_eq!(
            args(ExportFormat::TarXz, new_caps, new_v).expect("built")[3..],
            ["--format".to_string(), "tar.xz".to_string()]
        );
        assert_eq!(
            args(ExportFormat::Vhd, new_caps, new_v).expect("built")[3..],
            ["--format".to_string(), "vhd".to_string()]
        );

        // Between 0.58 and 2.4.4 the vhd export was spelled --vhd.
        let middle = WslVersion::new(2, 0, 9);
        let middle_caps = Capabilities::for_version(Some(middle));
        assert_eq!(
            args(ExportFormat::Vhd, middle_caps, Some(middle)).expect("built")[3..],
            ["--vhd".to_string()]
        );

        let refused = args(ExportFormat::TarGz, old_caps, old_v).expect_err("too old");
        assert_eq!(refused, WslError::TooOld { needs: WslVersion::new(2, 4, 4), found: None });
        assert_eq!(refused.to_string(), "This needs WSL 2.4.4 or newer.");
        let refused = args(ExportFormat::TarXz, middle_caps, Some(middle)).expect_err("too old");
        assert_eq!(refused.to_string(), "This needs WSL 2.5.1 or newer (this is 2.0.9).");
        assert!(args(ExportFormat::Vhd, old_caps, old_v).is_err());
    }

    #[test]
    fn import_registers_a_new_wsl_2_distribution_and_destroys_nothing() {
        let command = import(
            &name("Ubuntu-restored"),
            Path::new(r"C:\Users\someone\AppData\Local\superbackup\wsl\Ubuntu-restored"),
            &Stream::File(PathBuf::from(r"D:\restore\Ubuntu.tar")),
        );
        assert_eq!(
            command.args_lossy(),
            vec![
                "--import",
                "Ubuntu-restored",
                r"C:\Users\someone\AppData\Local\superbackup\wsl\Ubuntu-restored",
                r"D:\restore\Ubuntu.tar",
                "--version",
                "2"
            ]
        );
        assert_eq!(command.effect, Effect::CreatesDistribution);

        let piped = import(&name("x"), Path::new(r"C:\x"), &Stream::Stdio);
        assert_eq!(piped.args_lossy()[3], "-");

        let (caps, v) = newest();
        let in_place =
            import_in_place(&name("x"), Path::new(r"D:\disks\x.vhdx"), caps, v).expect("built");
        assert_eq!(in_place.args_lossy(), vec!["--import-in-place", "x", r"D:\disks\x.vhdx"]);
        let (old, old_v) = inbox();
        assert!(import_in_place(&name("x"), Path::new(r"D:\x.vhdx"), old, old_v).is_err());
    }

    /// The two commands that end things are labelled as what they are.
    #[test]
    fn the_commands_that_stop_or_destroy_say_so() {
        let stop = terminate(&name("Ubuntu"));
        assert_eq!(stop.args_lossy(), vec!["--terminate", "Ubuntu"]);
        assert_eq!(stop.effect, Effect::StopsDistribution);

        let destroy = unregister(&name("Ubuntu"));
        assert_eq!(destroy.args_lossy(), vec!["--unregister", "Ubuntu"]);
        assert_eq!(destroy.effect, Effect::DestroysDistribution);

        assert_eq!(list_verbose().effect, Effect::ReadOnly);
        assert_eq!(list_verbose().args_lossy(), vec!["--list", "--verbose"]);
        assert_eq!(version().args_lossy(), vec!["--version"]);
    }

    #[test]
    fn the_default_user_is_put_back_only_with_a_real_user_name() {
        let (caps, v) = newest();
        let command = set_default_user(&name("Ubuntu"), "dev", caps, v).expect("built");
        assert_eq!(command.args_lossy(), vec!["--manage", "Ubuntu", "--set-default-user", "dev"]);
        assert_eq!(command.effect, Effect::ChangesDistribution);

        for bad in ["", "-root", "a b", "a;b", "$(id)", "0day", &"u".repeat(33)] {
            assert_eq!(
                set_default_user(&name("Ubuntu"), bad, caps, v),
                Err(WslError::BadUser(bad.to_string())),
                "{bad:?}"
            );
        }
        for good in ["dev", "_apt", "www-data", "user1", "Dev", "first.last"] {
            assert!(set_default_user(&name("Ubuntu"), good, caps, v).is_ok(), "{good}");
        }
        let (old, old_v) = inbox();
        assert!(matches!(
            set_default_user(&name("Ubuntu"), "dev", old, old_v),
            Err(WslError::TooOld { .. })
        ));

        let ask = user_of_uid(&name("Ubuntu"), 1000);
        assert_eq!(
            ask.args_lossy(),
            vec!["-d", "Ubuntu", "-u", "root", "-e", "getent", "passwd", "1000"]
        );
        assert_eq!(ask.effect, Effect::RunsInside);
    }

    /// The live archive runs tar directly — no shell — stays on one
    /// filesystem, and cannot be given an option disguised as a path.
    #[test]
    fn a_live_archive_runs_tar_directly_and_treats_every_path_as_a_path() {
        let command = live_archive(&name("Ubuntu"), &["home".into(), "/etc/".into(), "/".into()])
            .expect("built");
        assert_eq!(
            command.args_lossy(),
            vec![
                "-d",
                "Ubuntu",
                "-u",
                "root",
                "-e",
                "tar",
                "--numeric-owner",
                "--xattrs",
                "--one-file-system",
                "-C",
                "/",
                "-cf",
                "-",
                "--",
                "home",
                "etc",
                "."
            ]
        );
        assert_eq!(command.effect, Effect::RunsInside);
        assert!(!command.args_lossy().contains(&"sh".to_string()));

        // Shell text is inert: it is one argument, after `--`, to a program
        // that was not started by a shell.
        let odd = live_archive(
            &name("Ubuntu"),
            &["home/$(reboot)".into(), "--checkpoint-action=exec=x".into()],
        )
        .expect("built");
        let args = odd.args_lossy();
        let separator = args.iter().position(|a| a == "--").expect("separator");
        assert_eq!(&args[separator + 1..], ["home/$(reboot)", "--checkpoint-action=exec=x"]);

        for bad in ["../etc", "home/../../x", "", "a\nb"] {
            assert!(
                matches!(
                    live_archive(&name("Ubuntu"), &[bad.to_string()]),
                    Err(WslError::BadPath(..))
                ),
                "{bad:?}"
            );
        }
        assert!(live_archive(&name("Ubuntu"), &[]).is_err());
    }

    #[test]
    fn the_disk_is_found_from_the_registrys_base_path() {
        let distro = RegisteredDistro {
            name: "Ubuntu".into(),
            base_path: Some(r"\\?\C:\Users\someone\AppData\Local\wsl\{0000}".into()),
            vhd_file_name: Some("ext4.vhdx".into()),
            generation: Some(2),
            ..RegisteredDistro::default()
        };
        assert_eq!(
            distro.disk_path().map(|p| p.to_string_lossy().into_owned()).as_deref(),
            Some(r"C:\Users\someone\AppData\Local\wsl\{0000}\ext4.vhdx")
        );

        // No file name recorded: the name every older WSL used.
        let older = RegisteredDistro {
            vhd_file_name: None,
            base_path: Some(r"D:\wsl\dev\".into()),
            ..distro.clone()
        };
        assert_eq!(
            older.disk_path().map(|p| p.to_string_lossy().into_owned()).as_deref(),
            Some(r"D:\wsl\dev\ext4.vhdx")
        );

        // WSL 1 has no disk file, and no base path means no answer.
        assert_eq!(RegisteredDistro { generation: Some(1), ..distro.clone() }.disk_path(), None);
        assert_eq!(RegisteredDistro { base_path: None, ..distro.clone() }.disk_path(), None);
        assert_eq!(disk_size(&RegisteredDistro::default()), None);
    }

    #[test]
    fn the_listing_and_the_registry_are_joined_by_name() {
        let listed = parse_list_verbose(&LISTING.replace('\r', ""));
        let registered = vec![
            RegisteredDistro {
                guid: "{1}".into(),
                name: "ubuntu".into(), // the registry and the listing may differ in case
                default_uid: Some(1000),
                flavor: Some("ubuntu".into()),
                generation: Some(2),
                is_default: true,
                ..RegisteredDistro::default()
            },
            RegisteredDistro {
                guid: "{2}".into(),
                name: "only-in-registry".into(),
                generation: Some(2),
                ..RegisteredDistro::default()
            },
        ];
        let all = combine(&listed, &registered, &[]);
        let order: Vec<&str> = all.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            order,
            vec!["Ubuntu", "old-debian", "only-in-registry", "work-dev", "docker-desktop", "kiri"],
            "the default first, then by name, engines last"
        );
        assert_eq!(all[0].registered.as_ref().and_then(|r| r.default_uid), Some(1000));
        assert_eq!(all[2].state, None, "not listed by wsl.exe");
        assert_eq!(all[2].generation, Some(2));
        let candidates: Vec<&str> =
            all.iter().filter(|d| d.is_backup_candidate()).map(|d| d.name.as_str()).collect();
        assert_eq!(candidates, vec!["Ubuntu", "old-debian", "only-in-registry", "work-dev"]);
        assert!(all.iter().all(Distro::name_is_usable));

        // Told that an engine lives in work-dev, it stops being a candidate.
        let hosted = combine(&listed, &registered, &["work-dev".to_string()]);
        assert!(!hosted
            .iter()
            .find(|d| d.name == "work-dev")
            .expect("listed")
            .is_backup_candidate());
    }

    /// Reading the registry is safe to do anywhere and never fails: no WSL
    /// is an empty list, on Windows and off it.
    #[test]
    fn reading_the_registry_never_fails_and_never_invents_a_distribution() {
        let found = registered();
        #[cfg(not(windows))]
        assert!(found.is_empty());
        for distro in &found {
            assert!(!distro.name.is_empty());
        }
        assert!(found.iter().filter(|d| d.is_default).count() <= 1);
    }
}
