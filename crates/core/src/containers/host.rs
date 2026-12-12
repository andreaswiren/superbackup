//! What this process can see of the machine's engines and distributions.
//!
//! Everything else under [`crate::containers`] is told where to look: the
//! client is given an address, the WSL parser is given text. This is the one
//! file that looks for itself — at the real environment, the real home
//! folder, the real `wsl.exe` — and so it is the one thing a test must never
//! be handed. Hence the trait: the daemon holds a [`Host`], production gives
//! it [`SystemHost`], and tests give it something that answers from memory.
//! [`NoHost`] is the third kind, which sees nothing at all, and is what the
//! daemon holds until it is told otherwise.
//!
//! # What it does to the machine
//!
//! Reads, and only reads:
//!
//! - the process environment and the Docker configuration folder, to find
//!   engines the way the `docker` command would;
//! - `PATH`, to see whether there is a `docker` command;
//! - `wsl.exe --list --verbose` and `wsl.exe --version`. Those two and no
//!   others: [`run_read_only`] refuses any [`WslCommand`] that is not marked
//!   [`Effect::ReadOnly`] before it gets as far as starting a process, so the
//!   commands that export, stop or delete a distribution cannot be run
//!   through here by mistake however they were built;
//! - the registry under `HKCU\…\Lxss`, and the size of each distribution's
//!   virtual disk file.
//!
//! Five things do more than read, and each has an entry point of its own on
//! [`Host`], a function of its own here, and a predicate of its own that
//! judges the command by every word on its line: [`run_export`],
//! [`run_start`], and — for a restore — [`run_import`], [`run_unregister`]
//! and [`run_set_user`]. None of them will run another's command.
//!
//! # The account
//!
//! Docker contexts and WSL registrations both belong to a *user*. A daemon
//! running as a Windows service under the system account has a profile of
//! its own with no contexts in it, and WSL shows it no distributions
//! whatever the person at the keyboard has installed. [`Account`] is how the
//! rest of the application finds out, so that it can say "I cannot see them
//! from here" instead of "you have none".

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::Duration;

use super::docker::{discover, Discovery, TargetOs};
use super::wsl::{self, Effect, RegisteredDistro, WslCommand};

/// How long a read-only `wsl.exe` call may take.
///
/// It answers in a fraction of a second when WSL is healthy. When the WSL
/// service is wedged it does not answer at all, and a list on screen must
/// not wait for that.
pub const WSL_READ_TIMEOUT: Duration = Duration::from_secs(10);

/// The most output kept from one `wsl.exe` call. A listing is a few hundred
/// bytes.
const MAX_WSL_OUTPUT: usize = 1024 * 1024;

/// Whose eyes this process is looking through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Account {
    /// A person's own account: their contexts and distributions are visible.
    User,
    /// A service account. Engines at well-known addresses may still answer;
    /// contexts and WSL distributions are somebody else's and are not seen.
    Service,
}

/// What a `wsl.exe` call printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WslOutput {
    /// Whether it exited with success. `wsl.exe` exits with failure for
    /// "there are no distributions", so this alone decides nothing.
    pub success: bool,
    /// Standard output, as bytes: see [`wsl::decode_output`].
    pub stdout: Vec<u8>,
}

/// A future in a box, so that [`Host`] can be used as a trait object.
pub type Pending<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The machine, as far as containers and WSL are concerned.
pub trait Host: Send + Sync + std::fmt::Debug + 'static {
    /// Where engines might be. Reads files; opens no socket.
    fn discover(&self) -> Discovery;

    /// Whether there is a `docker` command to open a terminal with.
    fn docker_cli(&self) -> bool;

    fn account(&self) -> Account;

    /// Whether this is a kind of machine that can have WSL at all.
    fn has_wsl(&self) -> bool;

    /// Run one of the read-only `wsl.exe` commands and return what it
    /// printed. Must refuse anything that is not [`Effect::ReadOnly`].
    fn run_wsl<'a>(&'a self, command: &'a WslCommand) -> Pending<'a, std::io::Result<WslOutput>>;

    /// Export a distribution, which **stops it**: every terminal, server and
    /// editor session in it ends.
    ///
    /// Its own entry point, apart from [`Host::run_wsl`], so that nothing
    /// which only means to look can arrive here by accident, and so that the
    /// one place an export is started can be found by name. Implementations
    /// refuse any command that is not an export. Dropping the returned future
    /// stops the export.
    ///
    /// The default refuses: a host that was not written to export does not.
    fn export_distro<'a>(
        &'a self,
        _command: &'a WslCommand,
    ) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(async {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "this host cannot export a distribution",
            ))
        })
    }

    /// Start a distribution that a backup stopped, by running nothing in it.
    ///
    /// Implementations refuse any command that is not [`wsl::start`]'s.
    fn start_distro<'a>(
        &'a self,
        _command: &'a WslCommand,
    ) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(async {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "this host cannot start a distribution",
            ))
        })
    }

    /// Register a new distribution from a tar: `wsl --import`.
    ///
    /// Its own entry point, as an export has, and for the same reason: the
    /// one place a distribution is created can be found by name, and nothing
    /// that means to look, export or start can arrive here. Implementations
    /// refuse any command that is not exactly what [`wsl::import`] builds.
    /// Dropping the returned future stops the import.
    ///
    /// The default refuses: a host that was not written to import does not.
    fn import_distro<'a>(
        &'a self,
        _command: &'a WslCommand,
    ) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(async {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "this host cannot import a distribution",
            ))
        })
    }

    /// Unregister a distribution, which **deletes it and its disk. There is
    /// no undo.**
    ///
    /// Reached only from a restore that was asked, in so many words, to
    /// replace a distribution. Implementations refuse any command that is
    /// not exactly `--unregister <name>`, and refuse the names a container
    /// engine keeps for itself whatever they were handed.
    ///
    /// The default refuses.
    fn unregister_distro<'a>(
        &'a self,
        _command: &'a WslCommand,
    ) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(async {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "this host cannot unregister a distribution",
            ))
        })
    }

    /// Set the user a distribution opens as: `wsl --manage <name>
    /// --set-default-user <user>`. An import always comes back opening as
    /// root; this is how a restore puts that right.
    ///
    /// Implementations refuse any command that is not exactly that.
    ///
    /// The default refuses.
    fn set_distro_user<'a>(
        &'a self,
        _command: &'a WslCommand,
    ) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(async {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "this host cannot change a distribution",
            ))
        })
    }

    /// The distributions registered for this account.
    fn registered_distros(&self) -> Vec<RegisteredDistro>;

    /// The size of a distribution's virtual disk file.
    fn disk_size(&self, distro: &RegisteredDistro) -> Option<u64>;
}

/// A host on which there is nothing to see.
///
/// What the daemon starts with, and what it keeps under test: a test daemon
/// that looked at the developer's own Docker would pass or fail according to
/// what they happened to have running.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoHost;

impl Host for NoHost {
    fn discover(&self) -> Discovery {
        Discovery::default()
    }

    fn docker_cli(&self) -> bool {
        false
    }

    fn account(&self) -> Account {
        Account::User
    }

    fn has_wsl(&self) -> bool {
        false
    }

    fn run_wsl<'a>(&'a self, _command: &'a WslCommand) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(async {
            Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "this host runs nothing"))
        })
    }

    fn registered_distros(&self) -> Vec<RegisteredDistro> {
        Vec::new()
    }

    fn disk_size(&self, _distro: &RegisteredDistro) -> Option<u64> {
        None
    }
}

/// The real machine.
#[derive(Debug, Clone, Copy)]
pub struct SystemHost {
    service_scope: bool,
}

impl SystemHost {
    /// `service_scope` is whether this process is the system-wide service
    /// instance rather than something a user started.
    pub fn new(service_scope: bool) -> SystemHost {
        SystemHost { service_scope }
    }
}

impl Host for SystemHost {
    fn discover(&self) -> Discovery {
        // A variable that is not Unicode cannot be an address or a context
        // name this application would use, so it is left out rather than
        // mangled.
        let env: BTreeMap<String, String> = std::env::vars_os()
            .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
            .collect();
        // With no home folder there are no contexts to read; the environment
        // and the well-known addresses are still looked at.
        let home = directories::BaseDirs::new()
            .map(|dirs| dirs.home_dir().to_path_buf())
            .unwrap_or_default();
        discover(&env, &home, TargetOs::host())
    }

    fn docker_cli(&self) -> bool {
        which::which("docker").is_ok()
    }

    fn account(&self) -> Account {
        let user = whoami::username().unwrap_or_default();
        let profile = std::env::var("USERPROFILE").ok();
        account_of(TargetOs::host(), self.service_scope, &user, profile.as_deref())
    }

    fn has_wsl(&self) -> bool {
        cfg!(windows)
    }

    fn run_wsl<'a>(&'a self, command: &'a WslCommand) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(run_read_only(command))
    }

    fn export_distro<'a>(
        &'a self,
        command: &'a WslCommand,
    ) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(run_export(command))
    }

    fn start_distro<'a>(
        &'a self,
        command: &'a WslCommand,
    ) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(run_start(command))
    }

    fn import_distro<'a>(
        &'a self,
        command: &'a WslCommand,
    ) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(run_import(command))
    }

    fn unregister_distro<'a>(
        &'a self,
        command: &'a WslCommand,
    ) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(run_unregister(command))
    }

    fn set_distro_user<'a>(
        &'a self,
        command: &'a WslCommand,
    ) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(run_set_user(command))
    }

    fn registered_distros(&self) -> Vec<RegisteredDistro> {
        wsl::registered()
    }

    fn disk_size(&self, distro: &RegisteredDistro) -> Option<u64> {
        wsl::disk_size(distro)
    }
}

/// Decide whose account this is, from what the process can tell about
/// itself.
///
/// On Windows the question is not "is this the service" but "is this a
/// *service account*": the service installed under a person's own account
/// sees their contexts and distributions perfectly well, and is the
/// recommended way to back them up unattended. So the name and the profile
/// folder decide, and `service_scope` does not.
///
/// Elsewhere there is no such distinction to read, and the system-wide
/// service is taken to be running as root or as an account of its own.
pub fn account_of(
    os: TargetOs,
    service_scope: bool,
    username: &str,
    profile: Option<&str>,
) -> Account {
    if os != TargetOs::Windows {
        return if service_scope { Account::Service } else { Account::User };
    }
    let name = username.trim().to_ascii_uppercase();
    // `MACHINE$` is how the system account is named by the calls that report
    // a network identity.
    let service_name = matches!(name.as_str(), "SYSTEM" | "LOCAL SERVICE" | "NETWORK SERVICE")
        || name.ends_with('$');
    let service_profile = profile.is_some_and(|path| {
        let path = path.to_ascii_lowercase().replace('/', "\\");
        path.contains("\\config\\systemprofile") || path.contains("\\serviceprofiles\\")
    });
    if service_name || service_profile {
        Account::Service
    } else {
        Account::User
    }
}

/// Where `wsl.exe` is.
///
/// By its full path when Windows says where it lives, so that a `wsl.exe`
/// planted earlier on `PATH` is not what answers.
fn wsl_program(program: &str) -> PathBuf {
    if cfg!(windows) {
        if let Some(root) = std::env::var_os("SystemRoot") {
            let system = PathBuf::from(root).join("System32").join(program);
            if system.is_file() {
                return system;
            }
        }
    }
    PathBuf::from(program)
}

/// Run a `wsl.exe` command that changes nothing, and return what it printed.
///
/// **Refuses everything else.** The check is on [`WslCommand::effect`],
/// which every builder in [`wsl`] sets, and it comes first: a command that
/// stops, exports, imports, alters or unregisters a distribution is turned
/// away before a process is created, on every platform. There is no flag to
/// lift this. Whatever eventually runs those commands will be a different
/// function, written for the purpose and reviewed as such.
///
/// No window, no standard input, nothing inherited but the environment, and
/// killed if it has not answered in [`WSL_READ_TIMEOUT`].
/// How long a distribution is given to boot when it is started again.
pub const WSL_START_TIMEOUT: Duration = Duration::from_secs(120);

/// Whether [`run_read_only`] will run this: it says it changes nothing,
/// **and** its verb is one of the three that list things. A command is
/// judged by what is on its command line, not only by what it claims.
pub fn is_read_only(command: &WslCommand) -> bool {
    command.effect == Effect::ReadOnly
        && matches!(
            command.args.first().and_then(|a| a.to_str()),
            Some("--list" | "--version" | "--status")
        )
}

/// Whether [`run_export`] will run this: an export, by its declared effect
/// and by its verb, with a distribution and a destination.
pub fn is_export(command: &WslCommand) -> bool {
    command.effect == Effect::StopsDistribution
        && command.args.first().and_then(|a| a.to_str()) == Some("--export")
        && command.args.len() >= 3
}

/// Whether [`run_start`] will run this: exactly what [`wsl::start`] builds,
/// `--distribution <name> --exec true`, and no other program.
pub fn is_start(command: &WslCommand) -> bool {
    let args: Vec<Option<&str>> = command.args.iter().map(|a| a.to_str()).collect();
    command.effect == Effect::RunsInside
        && matches!(
            args.as_slice(),
            [Some("--distribution"), Some(_), Some("--exec"), Some("true")]
        )
}

/// How long `wsl --unregister` may take. It deletes one file.
pub const WSL_UNREGISTER_TIMEOUT: Duration = Duration::from_secs(300);

/// How long `wsl --manage … --set-default-user` may take.
pub const WSL_MANAGE_TIMEOUT: Duration = Duration::from_secs(60);

/// The arguments as text, or `None` if any of them is not Unicode.
fn words(command: &WslCommand) -> Option<Vec<&str>> {
    command.args.iter().map(|a| a.to_str()).collect()
}

/// Whether [`run_import`] will run this: exactly what [`wsl::import`]
/// builds — `--import <name> <folder> <file> --version 2` — with a name
/// that is a name, a folder and a file that are not options, and a file
/// that is a file and not this process's standard input.
pub fn is_import(command: &WslCommand) -> bool {
    if command.effect != Effect::CreatesDistribution || command.args.len() != 6 {
        return false;
    }
    let text = |i: usize| command.args.get(i).and_then(|a| a.to_str());
    let plain_path = |i: usize| {
        command.args.get(i).is_some_and(|a| {
            let lossy = a.to_string_lossy();
            !lossy.is_empty() && !lossy.starts_with('-')
        })
    };
    text(0) == Some("--import")
        && text(1).is_some_and(|name| wsl::DistroName::parse(name).is_ok())
        && plain_path(2)
        && plain_path(3)
        && text(4) == Some("--version")
        && text(5) == Some("2")
}

/// Whether [`run_unregister`] will run this: `--unregister <name>` and
/// nothing after it, declared as what it is, for a name that is a name and
/// is **not** one a container engine keeps for itself.
pub fn is_unregister(command: &WslCommand) -> bool {
    command.effect == Effect::DestroysDistribution
        && match words(command).as_deref() {
            Some(["--unregister", name]) => {
                wsl::DistroName::parse(name).is_ok() && wsl::classify(name) == wsl::DistroRole::User
            }
            _ => false,
        }
}

/// Whether [`run_set_user`] will run this: `--manage <name>
/// --set-default-user <user>`, with a name that is a name and a user that
/// is a Linux user name.
pub fn is_set_user(command: &WslCommand) -> bool {
    command.effect == Effect::ChangesDistribution
        && match words(command).as_deref() {
            Some(["--manage", name, "--set-default-user", user]) => {
                wsl::DistroName::parse(name).is_ok() && wsl::valid_user(user)
            }
            _ => false,
        }
}

fn refuse(what: &str, command: &WslCommand) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        format!("refusing to run a wsl.exe command that is not {what} ({:?})", command.effect),
    )
}

/// Run `wsl.exe --export`, and nothing else.
///
/// **This stops the distribution.** It is the only function in the
/// application that does, it is reached only through
/// [`Host::export_distro`], and it checks twice that what it was handed is an
/// export: by the effect the builder declared, and by the verb actually on
/// the command line. A `--terminate`, `--unregister` or `--shutdown` carries
/// a different verb and is refused whatever effect it claims.
///
/// No time limit: a large distribution takes as long as its disk does. The
/// caller stops it by dropping the future, which ends the process.
pub async fn run_export(command: &WslCommand) -> std::io::Result<WslOutput> {
    if !is_export(command) {
        return Err(refuse("an export", command));
    }
    if !cfg!(windows) {
        return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "WSL is part of Windows"));
    }
    let status = wsl_process(command).stdout(std::process::Stdio::null()).status().await?;
    Ok(WslOutput { success: status.success(), stdout: Vec::new() })
}

/// Run the command [`wsl::start`] builds, and nothing else.
///
/// It boots the named distribution by executing `true` in it. Nothing is
/// passed to a shell, and the only thing taken from outside is the name,
/// which [`wsl::DistroName`] has already vetted.
pub async fn run_start(command: &WslCommand) -> std::io::Result<WslOutput> {
    if !is_start(command) {
        return Err(refuse("a plain start", command));
    }
    if !cfg!(windows) {
        return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "WSL is part of Windows"));
    }
    let status = tokio::time::timeout(
        WSL_START_TIMEOUT,
        wsl_process(command).stdout(std::process::Stdio::null()).status(),
    )
    .await
    .map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("wsl.exe did not answer within {} seconds", WSL_START_TIMEOUT.as_secs()),
        )
    })??;
    Ok(WslOutput { success: status.success(), stdout: Vec::new() })
}

/// Run `wsl.exe --import`, and nothing else.
///
/// It registers a new distribution and writes its disk into the folder
/// named. WSL itself refuses when the name is taken, so this cannot replace
/// anything; the restore checks first all the same. Reached only through
/// [`Host::import_distro`], and checked twice, as an export is: by the
/// effect the builder declared and by every word on the command line.
///
/// No time limit: a large distribution takes as long as its disk does. The
/// caller stops it by dropping the future, which ends the process.
pub async fn run_import(command: &WslCommand) -> std::io::Result<WslOutput> {
    if !is_import(command) {
        return Err(refuse("an import", command));
    }
    if !cfg!(windows) {
        return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "WSL is part of Windows"));
    }
    let status = wsl_process(command).stdout(std::process::Stdio::null()).status().await?;
    Ok(WslOutput { success: status.success(), stdout: Vec::new() })
}

/// Run `wsl.exe --unregister <name>`, and nothing else.
///
/// **This deletes the distribution and its disk, and there is no undo.** It
/// is the only function in the application that does. It is reached only
/// through [`Host::unregister_distro`], which only a restore that was asked
/// to replace a distribution calls, and it refuses a container engine's own
/// distribution whatever the caller believed about it.
pub async fn run_unregister(command: &WslCommand) -> std::io::Result<WslOutput> {
    if !is_unregister(command) {
        return Err(refuse("the removal of one ordinary distribution", command));
    }
    if !cfg!(windows) {
        return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "WSL is part of Windows"));
    }
    let status = tokio::time::timeout(
        WSL_UNREGISTER_TIMEOUT,
        wsl_process(command).stdout(std::process::Stdio::null()).status(),
    )
    .await
    .map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("wsl.exe did not answer within {} seconds", WSL_UNREGISTER_TIMEOUT.as_secs()),
        )
    })??;
    Ok(WslOutput { success: status.success(), stdout: Vec::new() })
}

/// Run `wsl.exe --manage <name> --set-default-user <user>`, and nothing
/// else.
pub async fn run_set_user(command: &WslCommand) -> std::io::Result<WslOutput> {
    if !is_set_user(command) {
        return Err(refuse("setting a distribution's default user", command));
    }
    if !cfg!(windows) {
        return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "WSL is part of Windows"));
    }
    let status = tokio::time::timeout(
        WSL_MANAGE_TIMEOUT,
        wsl_process(command).stdout(std::process::Stdio::null()).status(),
    )
    .await
    .map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("wsl.exe did not answer within {} seconds", WSL_MANAGE_TIMEOUT.as_secs()),
        )
    })??;
    Ok(WslOutput { success: status.success(), stdout: Vec::new() })
}

/// A `wsl.exe` process for `command`, with no window and no input.
fn wsl_process(command: &WslCommand) -> tokio::process::Command {
    let mut process = tokio::process::Command::new(wsl_program(command.program));
    process
        .args(&command.args)
        .envs(command.env.iter().copied())
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        process.creation_flags(CREATE_NO_WINDOW);
    }
    process
}

pub async fn run_read_only(command: &WslCommand) -> std::io::Result<WslOutput> {
    if !is_read_only(command) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "refusing to run a wsl.exe command that is not read-only ({:?})",
                command.effect
            ),
        ));
    }
    if !cfg!(windows) {
        return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "WSL is part of Windows"));
    }
    let mut process = tokio::process::Command::new(wsl_program(command.program));
    process
        .args(&command.args)
        .envs(command.env.iter().copied())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        // A console program started from a windowed one gets a console of
        // its own, which flashes on screen, unless told not to.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        process.creation_flags(CREATE_NO_WINDOW);
    }
    let output =
        tokio::time::timeout(WSL_READ_TIMEOUT, process.output()).await.map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("wsl.exe did not answer within {} seconds", WSL_READ_TIMEOUT.as_secs()),
            )
        })??;
    let mut stdout = output.stdout;
    stdout.truncate(MAX_WSL_OUTPUT);
    Ok(WslOutput { success: output.status.success(), stdout })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::containers::wsl::{DistroName, ExportFormat, Stream};
    use std::path::Path;

    #[test]
    fn a_service_account_is_recognised_by_what_it_is_not_by_how_it_was_started() {
        use Account::{Service, User};
        let windows = TargetOs::Windows;
        // The system account, however it is spelled.
        assert_eq!(account_of(windows, true, "SYSTEM", None), Service);
        assert_eq!(account_of(windows, true, "system", None), Service);
        assert_eq!(account_of(windows, true, "AWPC34$", None), Service);
        assert_eq!(account_of(windows, false, "LOCAL SERVICE", None), Service);
        assert_eq!(
            account_of(windows, true, "", Some(r"C:\WINDOWS\system32\config\systemprofile")),
            Service
        );
        assert_eq!(
            account_of(windows, true, "x", Some(r"C:\Windows\ServiceProfiles\NetworkService")),
            Service
        );
        // The service, installed under a person's own account: it sees what
        // they see, so it is not a service account for this purpose.
        assert_eq!(account_of(windows, true, "andrea", Some(r"C:\Users\andrea")), User);
        assert_eq!(account_of(windows, false, "andrea", Some(r"C:\Users\andrea")), User);

        // Elsewhere, the system-wide service is the only signal there is.
        assert_eq!(account_of(TargetOs::Linux, true, "root", None), Service);
        assert_eq!(account_of(TargetOs::Linux, false, "root", None), User);
        assert_eq!(account_of(TargetOs::MacOs, false, "me", None), User);
    }

    /// The safety property of this file, on every platform: nothing but a
    /// read-only command gets as far as a process.
    #[tokio::test]
    async fn only_read_only_commands_are_ever_run() {
        let distro = DistroName::parse("Ubuntu").expect("a valid name");
        let dangerous = [
            wsl::terminate(&distro),
            wsl::unregister(&distro),
            wsl::export(
                &distro,
                &Stream::File(Path::new("out.tar").into()),
                ExportFormat::Tar,
                wsl::Capabilities::default(),
                None,
            )
            .expect("a plain export is always buildable"),
            wsl::import(&distro, Path::new("somewhere"), &Stream::File(Path::new("in.tar").into())),
            wsl::user_of_uid(&distro, 1000),
        ];
        for command in dangerous {
            assert_ne!(command.effect, Effect::ReadOnly, "{:?}", command.args_lossy());
            let refused = run_read_only(&command).await.expect_err("must be refused");
            assert_eq!(
                refused.kind(),
                std::io::ErrorKind::InvalidInput,
                "{:?} was not refused for what it does: {refused}",
                command.args_lossy()
            );
        }
        // And the two that are run are the two that read.
        assert_eq!(wsl::list_verbose().effect, Effect::ReadOnly);
        assert_eq!(wsl::version().effect, Effect::ReadOnly);
    }

    fn every_command() -> Vec<(&'static str, WslCommand)> {
        let distro = DistroName::parse("Ubuntu").expect("a valid name");
        let caps = wsl::Capabilities::for_version(Some(wsl::WslVersion::new(2, 5, 7)));
        vec![
            ("list", wsl::list_verbose()),
            ("version", wsl::version()),
            ("start", wsl::start(&distro)),
            ("terminate", wsl::terminate(&distro)),
            ("unregister", wsl::unregister(&distro)),
            (
                "export",
                wsl::export(
                    &distro,
                    &Stream::File(Path::new("out.tar").into()),
                    ExportFormat::Tar,
                    wsl::Capabilities::default(),
                    None,
                )
                .expect("a plain export is always buildable"),
            ),
            (
                "import",
                wsl::import(
                    &distro,
                    Path::new("somewhere"),
                    &Stream::File(Path::new("in.tar").into()),
                ),
            ),
            (
                "set_user",
                wsl::set_default_user(&distro, "andreas", caps, None).expect("new enough"),
            ),
            ("user_of_uid", wsl::user_of_uid(&distro, 1000)),
        ]
    }

    /// Each entry point runs its own command and no other. The table is
    /// every command this application can build; each predicate must accept
    /// exactly one row of it.
    #[test]
    fn each_entry_point_accepts_its_own_command_and_no_other() {
        type Predicate = fn(&WslCommand) -> bool;
        let predicates: [(&str, Predicate, &[&str]); 6] = [
            ("read-only", is_read_only, &["list", "version"]),
            ("export", is_export, &["export"]),
            ("start", is_start, &["start"]),
            ("import", is_import, &["import"]),
            ("unregister", is_unregister, &["unregister"]),
            ("set-user", is_set_user, &["set_user"]),
        ];
        for (what, accepts, own) in predicates {
            for (name, command) in every_command() {
                assert_eq!(
                    accepts(&command),
                    own.contains(&name),
                    "the {what} entry point and the {name} command: {:?}",
                    command.args_lossy()
                );
            }
        }
    }

    #[tokio::test]
    async fn import_unregister_and_set_user_refuse_anything_else_before_a_process_exists() {
        for (name, command) in every_command() {
            if name != "import" {
                let refused = run_import(&command).await.expect_err(name);
                assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput, "{name}: {refused}");
            }
            if name != "unregister" {
                let refused = run_unregister(&command).await.expect_err(name);
                assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput, "{name}: {refused}");
            }
            if name != "set_user" {
                let refused = run_set_user(&command).await.expect_err(name);
                assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput, "{name}: {refused}");
            }
        }
    }

    /// A command is judged by every word on its line, not by what it says
    /// it is.
    #[test]
    fn a_command_that_claims_the_right_effect_with_the_wrong_words_is_refused() {
        let made = |effect: Effect, args: &[&str]| WslCommand {
            program: "wsl.exe",
            args: args.iter().map(std::ffi::OsString::from).collect(),
            env: Vec::new(),
            effect,
        };
        let import = |args: &[&str]| made(Effect::CreatesDistribution, args);
        // The shape `wsl::import` builds is accepted...
        assert!(is_import(&import(&["--import", "Ubuntu", "dir", "in.tar", "--version", "2"])));
        for bad in [
            // ...a name that would be read as an option is not,
            &["--import", "--unregister", "dir", "in.tar", "--version", "2"][..],
            &["--import", "-x", "dir", "in.tar", "--version", "2"],
            // nor a folder or a file that would be,
            &["--import", "Ubuntu", "--vhd", "in.tar", "--version", "2"],
            &["--import", "Ubuntu", "dir", "-", "--version", "2"],
            &["--import", "Ubuntu", "dir", "--vhd", "--version", "2"],
            // nor WSL 1, nor anything extra, nor another verb.
            &["--import", "Ubuntu", "dir", "in.tar", "--version", "1"],
            &["--import", "Ubuntu", "dir", "in.tar", "--version", "2", "--vhd"],
            &["--import-in-place", "Ubuntu", "dir", "in.tar", "--version", "2"],
            &["--unregister", "Ubuntu"],
        ] {
            assert!(!is_import(&import(bad)), "{bad:?}");
        }

        let unregister = |args: &[&str]| made(Effect::DestroysDistribution, args);
        assert!(is_unregister(&unregister(&["--unregister", "Ubuntu"])));
        for bad in [
            &["--unregister"][..],
            &["--unregister", "Ubuntu", "Debian"],
            &["--unregister", "--all"],
            &["--unregister", ""],
            &["--shutdown"],
            &["--terminate", "Ubuntu"],
        ] {
            assert!(!is_unregister(&unregister(bad)), "{bad:?}");
        }
        // The right words with the wrong claim are refused too.
        assert!(!is_unregister(&made(Effect::ReadOnly, &["--unregister", "Ubuntu"])));

        let manage = |args: &[&str]| made(Effect::ChangesDistribution, args);
        assert!(is_set_user(&manage(&["--manage", "Ubuntu", "--set-default-user", "andreas"])));
        for bad in [
            &["--manage", "Ubuntu", "--set-default-user", "-x"][..],
            &["--manage", "Ubuntu", "--set-default-user", "a b"],
            &["--manage", "Ubuntu", "--move", "elsewhere"],
            &["--manage", "Ubuntu", "--set-sparse", "true"],
            &["--set-default", "Ubuntu"],
        ] {
            assert!(!is_set_user(&manage(bad)), "{bad:?}");
        }
    }

    /// A container engine's own distribution is never unregistered, whatever
    /// the caller thought it was doing.
    #[tokio::test]
    async fn an_engine_s_own_distribution_is_never_unregistered() {
        for name in [
            "docker-desktop",
            "docker-desktop-data",
            "Docker-Desktop",
            "kiri",
            "kiri-data",
            "rancher-desktop",
            "podman-machine-default",
        ] {
            let command = wsl::unregister(&DistroName::parse(name).expect("a valid name"));
            assert!(!is_unregister(&command), "{name}");
            let refused = run_unregister(&command).await.expect_err(name);
            assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput, "{name}: {refused}");
        }
    }

    #[tokio::test]
    async fn a_host_that_was_not_written_to_change_distributions_does_not() {
        let host = NoHost;
        let distro = DistroName::parse("Ubuntu").expect("a valid name");
        let import =
            wsl::import(&distro, Path::new("somewhere"), &Stream::File(Path::new("in.tar").into()));
        for refused in [
            host.import_distro(&import).await,
            host.unregister_distro(&wsl::unregister(&distro)).await,
            host.set_distro_user(&wsl::unregister(&distro)).await,
        ] {
            assert_eq!(refused.expect_err("refused").kind(), std::io::ErrorKind::Unsupported);
        }
    }

    #[tokio::test]
    async fn a_host_with_nothing_on_it_reports_nothing_and_runs_nothing() {
        let host = NoHost;
        assert!(host.discover().candidates.is_empty());
        assert!(!host.docker_cli());
        assert!(!host.has_wsl());
        assert!(host.registered_distros().is_empty());
        assert!(host.run_wsl(&wsl::list_verbose()).await.is_err());
    }

    #[cfg(not(windows))]
    #[tokio::test]
    async fn off_windows_there_is_no_wsl_to_run() {
        let refused = run_read_only(&wsl::list_verbose()).await.expect_err("no wsl here");
        assert_eq!(refused.kind(), std::io::ErrorKind::Unsupported);
        assert!(!SystemHost::new(false).has_wsl());
    }
}
