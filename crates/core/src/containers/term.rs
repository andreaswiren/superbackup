//! The command line behind "open terminal".
//!
//! # Why a command line and not a connection
//!
//! The terminal panel already knows how to run a local program in a
//! pseudo-terminal. A shell inside a container is, from where it sits, a
//! local program too: `docker exec -it`. So "open terminal" needs no second
//! transport — only the right arguments, and the certainty that nothing in
//! them is anything other than what it appears to be.
//!
//! # An argv, never a string
//!
//! These functions return a program and a list of arguments, to be handed to
//! the process API as they are. There is no shell between superbackup and
//! `docker`, so there is nothing to quote and nothing to escape — and the
//! one place a shell *is* involved (inside the container, to prefer bash)
//! runs a constant.
//!
//! Everything that reaches the argument list is validated to be exactly its
//! kind: a container **id** (hex, so nothing a user typed), a context name
//! by Docker's rule, a distribution name by WSL's.

use std::ffi::OsString;

use super::docker::Endpoint;
use super::wsl::{valid_user, DistroName, WslError};

/// A program to run in a terminal tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalCommand {
    /// Looked up on `PATH` by whoever spawns it.
    pub program: OsString,
    pub args: Vec<OsString>,
    /// What to call the tab.
    pub title: String,
}

impl TerminalCommand {
    /// The arguments as text, for tests and for showing what will run.
    pub fn args_lossy(&self) -> Vec<String> {
        self.args.iter().map(|a| a.to_string_lossy().into_owned()).collect()
    }
}

/// Which engine the `docker` command should talk to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineTarget {
    /// A Docker context, by name: `docker --context <name>`. Preferred when
    /// the engine was found through one, because the context carries
    /// whatever else the CLI needs.
    Context(String),
    /// An address: `docker --host <address>`.
    Host(Endpoint),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TermError {
    #[error("{0:?} is not a container id.")]
    BadContainerId(String),

    #[error("{0:?} is not a Docker context name.")]
    BadContext(String),

    #[error(transparent)]
    Wsl(#[from] WslError),
}

/// Run inside the container: bash if the image has it, otherwise sh.
///
/// One `exec`, not a probe followed by a second one. A constant — nothing is
/// ever interpolated into it.
const PREFER_BASH: &str = "command -v bash >/dev/null 2>&1 && exec bash; exec sh";

/// A container id: 12 to 64 hex digits, as the engine prints them.
fn valid_container_id(id: &str) -> bool {
    (12..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Docker's rule for context names.
fn valid_context(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    name.len() <= 128
        && first.is_ascii_alphanumeric()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+' | '-'))
}

/// Something safe to put in a tab's title: no control characters, not long.
fn title_of(text: &str, fallback: &str) -> String {
    let cleaned: String = text.chars().filter(|c| !c.is_control()).take(48).collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned.to_string()
    }
}

/// A shell inside a running container.
///
/// The container is addressed by **id**; `display_name` is used only for
/// the tab's title and is never an argument. `windows_container` chooses
/// `cmd.exe` over the `sh` script, for an engine running Windows containers.
///
/// Needs the `docker` command on `PATH`. An image with no shell at all
/// fails inside the terminal with the engine's own message, which is the
/// right place for it.
pub fn container_shell(
    engine: &EngineTarget,
    container_id: &str,
    display_name: &str,
    windows_container: bool,
) -> Result<TerminalCommand, TermError> {
    if !valid_container_id(container_id) {
        return Err(TermError::BadContainerId(container_id.to_string()));
    }
    let mut args: Vec<OsString> = Vec::new();
    match engine {
        EngineTarget::Context(name) => {
            if !valid_context(name) {
                return Err(TermError::BadContext(name.clone()));
            }
            args.push("--context".into());
            args.push(name.into());
        }
        EngineTarget::Host(endpoint) => {
            // An `Endpoint` only exists if it parsed, and its URL is built
            // from the parsed parts, not from what was typed.
            args.push("--host".into());
            args.push(endpoint.url().into());
        }
    }
    args.push("exec".into());
    args.push("-it".into());
    args.push(container_id.into());
    if windows_container {
        args.push("cmd.exe".into());
    } else {
        args.push("sh".into());
        args.push("-c".into());
        args.push(PREFER_BASH.into());
    }
    Ok(TerminalCommand {
        program: "docker".into(),
        args,
        title: title_of(display_name, &container_id[..12]),
    })
}

/// A shell in a WSL distribution, starting in the user's home directory.
///
/// Starts the distribution if it is stopped — which is what opening a
/// terminal in it means.
pub fn wsl_shell(distro: &str, user: Option<&str>) -> Result<TerminalCommand, TermError> {
    let name = DistroName::parse(distro)?;
    let mut args: Vec<OsString> = vec!["-d".into(), name.as_str().into()];
    if let Some(user) = user {
        // Anything that is not plainly a user name could be an option.
        if !valid_user(user) {
            return Err(TermError::Wsl(WslError::BadUser(user.to_string())));
        }
        args.push("-u".into());
        args.push(user.into());
    }
    args.push("--cd".into());
    args.push("~".into());
    Ok(TerminalCommand { program: "wsl.exe".into(), args, title: name.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn context(name: &str) -> EngineTarget {
        EngineTarget::Context(name.to_string())
    }

    #[test]
    fn a_container_shell_is_one_exec_that_prefers_bash() {
        let command =
            container_shell(&context("desktop-linux"), ID, "shop-web-1", false).expect("built");
        assert_eq!(command.program, OsString::from("docker"));
        assert_eq!(
            command.args_lossy(),
            vec![
                "--context",
                "desktop-linux",
                "exec",
                "-it",
                ID,
                "sh",
                "-c",
                "command -v bash >/dev/null 2>&1 && exec bash; exec sh"
            ]
        );
        assert_eq!(command.title, "shop-web-1");
    }

    #[test]
    fn an_engine_without_a_context_is_addressed_by_its_endpoint() {
        let endpoint = Endpoint::parse("npipe:////./pipe/docker_engine").expect("parses");
        let command =
            container_shell(&EngineTarget::Host(endpoint), &ID[..12], "", false).expect("built");
        assert_eq!(&command.args_lossy()[..2], ["--host", "npipe:////./pipe/docker_engine"]);
        assert_eq!(command.title, &ID[..12], "no name: the short id");
    }

    #[test]
    fn a_windows_container_gets_cmd_instead_of_a_shell_script() {
        let command = container_shell(&context("default"), ID, "iis", true).expect("built");
        let args = command.args_lossy();
        assert_eq!(args.last().map(String::as_str), Some("cmd.exe"));
        assert!(!args.contains(&"sh".to_string()));
    }

    /// The id is the only thing that names the container, and it can only be
    /// an id.
    #[test]
    fn anything_that_is_not_an_id_never_reaches_the_command_line() {
        for bad in [
            "",
            "web",
            "shop-web-1",
            "0123456789a",     // eleven digits
            &format!("{ID}0"), // sixty-five
            "0123456789ab; rm -rf /",
            "--privileged",
            "0123456789ag",
            "0123456789ab\n",
        ] {
            assert_eq!(
                container_shell(&context("default"), bad, "x", false),
                Err(TermError::BadContainerId(bad.to_string())),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn a_context_name_that_could_be_an_option_is_refused() {
        for bad in ["", "-H", "--host=tcp://evil", "a b", "a;b", "a/b"] {
            assert_eq!(
                container_shell(&context(bad), ID, "x", false),
                Err(TermError::BadContext(bad.to_string())),
                "{bad:?}"
            );
        }
        for good in ["default", "desktop-linux", "kiri", "rancher-desktop", "my.ctx_1+a"] {
            assert!(container_shell(&context(good), ID, "x", false).is_ok(), "{good}");
        }
    }

    /// The display name is for people. It is cleaned for the title and is
    /// not an argument at all.
    #[test]
    fn the_display_name_only_ever_becomes_the_title() {
        let hostile = "web\u{1b}]0;gotcha\u{7}; rm -rf /";
        let command = container_shell(&context("default"), ID, hostile, false).expect("built");
        assert!(!command.title.contains('\u{1b}') && !command.title.contains('\u{7}'));
        assert!(command.args_lossy().iter().all(|a| !a.contains("gotcha")));
        let long =
            container_shell(&context("default"), ID, &"n".repeat(500), false).expect("built");
        assert_eq!(long.title.chars().count(), 48);
    }

    #[test]
    fn a_wsl_shell_opens_in_the_home_directory() {
        let command = wsl_shell("Ubuntu-24.04", None).expect("built");
        assert_eq!(command.program, OsString::from("wsl.exe"));
        assert_eq!(command.args_lossy(), vec!["-d", "Ubuntu-24.04", "--cd", "~"]);
        assert_eq!(command.title, "Ubuntu-24.04");

        let as_user = wsl_shell("Ubuntu", Some("dev")).expect("built");
        assert_eq!(as_user.args_lossy(), vec!["-d", "Ubuntu", "-u", "dev", "--cd", "~"]);
    }

    #[test]
    fn a_wsl_shell_refuses_a_name_or_user_that_is_not_one() {
        for bad in ["", "--unregister", "a b", "Ubuntu; calc", "Legacy"] {
            assert!(
                matches!(wsl_shell(bad, None), Err(TermError::Wsl(WslError::BadName(_)))),
                "{bad:?}"
            );
        }
        for bad in ["", "-u", "a b", "root;id"] {
            assert!(
                matches!(wsl_shell("Ubuntu", Some(bad)), Err(TermError::Wsl(WslError::BadUser(_)))),
                "{bad:?}"
            );
        }
    }
}
