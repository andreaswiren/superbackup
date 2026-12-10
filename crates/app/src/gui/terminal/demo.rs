//! What a terminal that is not a terminal shows.
//!
//! A test window and the screenshot gallery must never start a real shell: a
//! real one prints the date, the machine's name and whatever the developer's
//! profile script feels like, reads their start-up files and appends to their
//! history. So a window that was not opened by the application itself runs
//! *scripted* sessions, and this is the script: a fixed list of shells to
//! offer, and fixed bytes for each to have "printed".
//!
//! The bytes are ordinary terminal output — the same escape sequences a real
//! `git` and `cargo` emit — so a screenshot of a scripted pane exercises the
//! interpreter, the palette and the painter exactly as a real one would.

use std::path::PathBuf;

use superbackup_core::terminal::{Group, Profile, ProfileKind};

fn shell(
    id: &str,
    name: &str,
    kind: ProfileKind,
    program: &str,
    args: &[&str],
    group: Group,
) -> Profile {
    Profile {
        id: id.to_string(),
        name: name.to_string(),
        kind,
        program: PathBuf::from(program),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        group,
    }
}

/// The shells a scripted window offers: a plausible Windows machine, the
/// same on every platform the gallery is rendered on.
pub fn profiles() -> Vec<Profile> {
    let wsl = |name: &str, group| {
        shell(
            &format!("wsl:{name}"),
            name,
            ProfileKind::Wsl { distro: name.to_string() },
            r"C:\Windows\System32\wsl.exe",
            &["-d", name],
            group,
        )
    };
    vec![
        shell(
            "pwsh",
            "PowerShell 7",
            ProfileKind::PowerShell7,
            r"C:\Program Files\PowerShell\7\pwsh.exe",
            &["-NoLogo"],
            Group::Shells,
        ),
        shell(
            "powershell",
            "Windows PowerShell",
            ProfileKind::WindowsPowerShell,
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
            &["-NoLogo"],
            Group::Shells,
        ),
        shell(
            "cmd",
            "Command Prompt",
            ProfileKind::CommandPrompt,
            r"C:\Windows\System32\cmd.exe",
            &[],
            Group::Shells,
        ),
        wsl("Ubuntu", Group::Wsl),
        wsl("dev-ubuntu", Group::Wsl),
        wsl("docker-desktop", Group::WslOther),
    ]
}

/// What a scripted shell has on screen when it opens.
pub fn transcript(profile: &Profile, elevated: bool) -> Vec<u8> {
    let text = match (&profile.kind, elevated) {
        (ProfileKind::Wsl { .. } | ProfileKind::Unix, _) => UNIX,
        (ProfileKind::CommandPrompt, _) => CMD,
        (_, true) => ELEVATED,
        (_, false) => POWERSHELL,
    };
    text.replace('\n', "\r\n").into_bytes()
}

// Every line below fits in 52 columns: a scripted shell "printed" its text
// before the pane it is in had a size, and what a terminal has already
// printed is not re-flowed when it is made narrower. A real shell is told
// its size and repaints its own prompt; a recording cannot.

const POWERSHELL: &str = "\x1b]0;superbackup\x07\
\x1b[32mPS\x1b[0m C:\\src\\superbackup> \x1b[93mgit\x1b[0m status --short --branch
## \x1b[32mmain\x1b[0m...\x1b[31morigin/main\x1b[0m [ahead \x1b[32m2\x1b[0m]
 \x1b[31mM\x1b[0m crates/app/src/gui/app.rs
 \x1b[31mM\x1b[0m crates/core/src/platform/mod.rs
\x1b[32mA\x1b[0m  crates/core/src/terminal/session.rs
\x1b[31m??\x1b[0m crates/app/src/gui/terminal/
\x1b[32mPS\x1b[0m C:\\src\\superbackup> \x1b[93mcargo\x1b[0m test --lib terminal
\x1b[1;32m   Compiling\x1b[0m superbackup-core v0.11.1
\x1b[1;32m    Finished\x1b[0m `test` profile in 12.41s
\x1b[1;32m     Running\x1b[0m unittests src\\lib.rs

running 90 tests
test keys::tests::tab_is_sent_as_tab ... \x1b[32mok\x1b[0m
test session::tests::a_shell_reports_its_exit ... \x1b[32mok\x1b[0m
test profile::tests::wsl_is_listed_by_name ... \x1b[32mok\x1b[0m

test result: \x1b[32mok\x1b[0m. 90 passed; 0 failed; 0 ignored

\x1b[32mPS\x1b[0m C:\\src\\superbackup> ";

const UNIX: &str = "\x1b]0;dev@box: ~/superbackup\x07\
\x1b[1;32mdev@box\x1b[0m:\x1b[1;34m~/superbackup\x1b[0m$ ls --color
\x1b[1;34massets\x1b[0m  \x1b[1;34mcrates\x1b[0m  \x1b[1;34mdesign\x1b[0m  Cargo.toml  \x1b[1;32mrelease.sh\x1b[0m
\x1b[1;32mdev@box\x1b[0m:\x1b[1;34m~/superbackup\x1b[0m$ kopia snapshot list | tail -3
  2026-12-09 21:00 \x1b[36mk3f9a1c07\x1b[0m \x1b[2m4.1 GB\x1b[0m (latest-2)
  2026-12-10 03:00 \x1b[36mk81be02d4\x1b[0m \x1b[2m4.1 GB\x1b[0m (latest-1)
  2026-12-10 09:00 \x1b[36mkd20c7e9a\x1b[0m \x1b[2m4.1 GB\x1b[0m (latest)
\x1b[1;32mdev@box\x1b[0m:\x1b[1;34m~/superbackup\x1b[0m$ ./colours.sh
\x1b[48;5;196m  \x1b[48;5;208m  \x1b[48;5;226m  \x1b[48;5;46m  \x1b[48;5;51m  \x1b[48;5;21m  \x1b[48;5;129m  \x1b[0m \x1b[38;2;255;140;0mtruecolour\x1b[0m \x1b[4munderlined\x1b[0m \x1b[3mitalic\x1b[0m
\x1b[31mred\x1b[0m \x1b[32mgreen\x1b[0m \x1b[33myellow\x1b[0m \x1b[34mblue\x1b[0m \x1b[35mmagenta\x1b[0m \x1b[36mcyan\x1b[0m \x1b[1mbold\x1b[0m \x1b[2mdim\x1b[0m \x1b[7m inverse \x1b[0m
\x1b[1;32mdev@box\x1b[0m:\x1b[1;34m~/superbackup\x1b[0m$ ";

const CMD: &str = "\x1b]0;Command Prompt\x07\
Microsoft Windows [Version 10.0.26100.2314]
(c) Microsoft Corporation. All rights reserved.

C:\\Users\\dev>where kopia
C:\\Users\\dev\\AppData\\Local\\superbackup\\bin\\kopia.exe

C:\\Users\\dev>";

const ELEVATED: &str = "\x1b]0;Administrator: PowerShell 7\x07\
\x1b[32mPS\x1b[0m C:\\Windows\\System32> \x1b[93mGet-Service\x1b[0m superbackup

\x1b[32mStatus   Name               DisplayName\x1b[0m
\x1b[32m------   ----               -----------\x1b[0m
Running  superbackup        superbackup

\x1b[32mPS\x1b[0m C:\\Windows\\System32> ";

#[cfg(test)]
mod tests {
    use super::*;
    use superbackup_core::terminal::{Emulator, Size};

    /// The widest a pane is in the gallery's split shots, less a margin.
    const WIDEST: usize = 52;

    #[test]
    fn no_scripted_line_is_wider_than_a_split_pane() {
        for profile in profiles() {
            for elevated in [false, true] {
                let mut emulator = Emulator::new(Size { cols: 200, rows: 50 });
                let _ = emulator.process(&transcript(&profile, elevated));
                for line in emulator.snapshot().text().lines() {
                    assert!(
                        line.trim_end().chars().count() <= WIDEST,
                        "{} prints a line of {} columns: {line}",
                        profile.id,
                        line.trim_end().chars().count()
                    );
                }
            }
        }
    }
}
