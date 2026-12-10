//! What the embedded terminal needs from the operating system, other than the
//! pseudo-terminal itself.
//!
//! The pseudo-terminal comes from `portable-pty` and lives in
//! [`crate::terminal::session`]. This file is the remainder: the handful of
//! questions that have a different answer on Windows, kept here so that
//! [`crate::terminal`] is plain portable Rust and every `cfg` in the feature
//! is in one place, in pairs.
//!
//! # Reading the environment a new login would get
//!
//! A shell started from a long-running window inherits that window's
//! environment, and the window's environment is a photograph taken when it
//! started. Install a command-line tool a minute later — `winget install
//! GitHub.cli` — and the installer adds a directory to `PATH` *in the
//! registry*, broadcasts `WM_SETTINGCHANGE`, and every already-running process
//! carries on with the old photograph. The new terminal says `gh` is "not
//! recognized as the name of a cmdlet", the user knows perfectly well they
//! just installed it, and the fix they are given by every forum is to restart
//! the application.
//!
//! So a new terminal does not use the photograph. [`registry_path`] reads the
//! two `Path` values as they are *now* — the machine's and the user's — and
//! [`crate::terminal::env`] merges them with the process's own. Only reads:
//! nothing in this module writes to the registry.
//!
//! Elsewhere there is nothing to read. A Unix login shell builds its `PATH`
//! from its own startup files every time it starts, which is the behaviour
//! Windows lacks.

/// The two `Path` values in the registry, exactly as stored.
///
/// Unexpanded: both are normally `REG_EXPAND_SZ` and hold references such as
/// `%SystemRoot%\system32` and `%USERPROFILE%\AppData\Local\Microsoft\WindowsApps`.
/// Expansion is [`crate::terminal::env::expand`]'s job, where it can be tested
/// without a registry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegistryPath {
    /// `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment`.
    pub machine: Option<String>,
    /// `HKCU\Environment`.
    pub user: Option<String>,
}

/// Where the machine-wide environment is kept.
#[cfg(windows)]
const MACHINE_ENVIRONMENT: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";

/// Where the per-user environment is kept.
#[cfg(windows)]
const USER_ENVIRONMENT: &str = "Environment";

/// `PATH` as a process started right now by the shell would be given it.
///
/// A value that cannot be read is `None`, and the caller falls back to what
/// this process already has: a policy that denies the read must cost the
/// freshness and nothing else.
#[cfg(windows)]
pub fn registry_path() -> RegistryPath {
    use super::win32::{Hive, RegKey};
    RegistryPath {
        machine: RegKey::open(Hive::LocalMachine, MACHINE_ENVIRONMENT)
            .and_then(|key| key.string("Path")),
        user: RegKey::open(Hive::CurrentUser, USER_ENVIRONMENT).and_then(|key| key.string("Path")),
    }
}

/// There is no registry, and a login shell rebuilds its own `PATH`.
#[cfg(not(windows))]
pub fn registry_path() -> RegistryPath {
    RegistryPath::default()
}

/// One environment variable as the registry defines it, unexpanded.
///
/// For the references inside a `Path` value that this process has never heard
/// of. An installer that sets `JAVA_HOME` and then adds `%JAVA_HOME%\bin` to
/// `Path` has written two values, and a process that predates both can expand
/// the second only by reading the first from the same place.
///
/// The user's value wins over the machine's, which is the order Windows
/// itself applies them in.
#[cfg(windows)]
pub fn registry_variable(name: &str) -> Option<String> {
    use super::win32::{Hive, RegKey};
    RegKey::open(Hive::CurrentUser, USER_ENVIRONMENT)
        .and_then(|key| key.string(name))
        .or_else(|| {
            RegKey::open(Hive::LocalMachine, MACHINE_ENVIRONMENT).and_then(|key| key.string(name))
        })
        .filter(|value| !value.is_empty())
}

/// Nothing to look up: see [`registry_path`].
#[cfg(not(windows))]
pub fn registry_variable(name: &str) -> Option<String> {
    let _ = name;
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reading is all this does, and reading must not fail.
    ///
    /// The machine `Path` exists on every Windows installation there has ever
    /// been, so its absence would mean the read is broken rather than that
    /// the value is missing. Elsewhere the answer is "nothing", always.
    #[test]
    fn the_registry_path_is_read_where_there_is_one_and_absent_where_there_is_not() {
        let path = registry_path();
        if cfg!(windows) {
            let machine = path.machine.expect("every Windows machine has a machine Path");
            assert!(
                machine.to_ascii_lowercase().contains("system32"),
                "the machine Path does not mention system32: {machine}"
            );
        } else {
            assert_eq!(path, RegistryPath::default());
        }
    }

    /// A variable nobody defined is not an empty string.
    #[test]
    fn a_variable_the_registry_does_not_define_is_absent() {
        assert_eq!(registry_variable("SUPERBACKUP_NO_SUCH_VARIABLE_7f3a"), None);
    }
}
