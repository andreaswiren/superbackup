//! Every string the terminal dock shows.
//!
//! Here rather than in `gui/copy.rs` so the dock can be read, reviewed and
//! translated as one piece — and so that two people changing the interface at
//! once are not both editing the same thousand-line file.

// Some of these are for the administrator terminals, which arrive separately.
#![allow(dead_code)]

pub const PANEL: &str = "Terminal";
pub const TOGGLE_TOOLTIP: &str = "Show or hide the terminal (Ctrl+`)";
pub const TOGGLE_TOOLTIP_ELEVATED: &str =
    "Show or hide the terminal (Ctrl+`). An administrator shell is running.";

pub const NEW_TERMINAL: &str = "New terminal";
pub const DEFAULT_SHORTCUT: &str = "Ctrl+Shift+T";
pub const MORE_TABS: &str = "More terminals";
pub const CLOSE_TAB: &str = "Close this terminal";
pub const CLOSE_PANE: &str = "Close this pane (Ctrl+Shift+W)";

pub const SPLIT_RIGHT: &str = "Split side by side (Ctrl+Shift+D)";
pub const SPLIT_DOWN: &str = "Split stacked (Ctrl+Shift+E)";
pub const SPLIT_FULL: &str = "Up to four panes in a tab";
pub const SPLIT_NO_ROOM: &str = "Not enough room to split";
pub const SPLIT_SHAPE: &str = "This pane can only be split the other way";
pub const FONT_SIZE: &str = "Text size";
pub const FONT_SMALLER: &str = "Smaller (Ctrl+-)";
pub const FONT_LARGER: &str = "Larger (Ctrl+=)";
pub const FONT_RESET: &str = "Reset";
pub const SEARCH: &str = "Find in this pane (Ctrl+Shift+F)";
pub const MAXIMISE: &str = "Maximise the terminal (Ctrl+Shift+M)";
pub const RESTORE: &str = "Restore the terminal's height (Ctrl+Shift+M)";
pub const HIDE: &str = "Collapse the terminal (Ctrl+`)";

pub const GROUP_WSL: &str = "WSL";
pub const GROUP_WSL_OTHER: &str = "WSL · set up by other software";
pub const LOOKING_FOR_WSL: &str = "Looking for WSL distributions…";
pub const NO_SHELLS: &str = "No shell was found on this machine.";
pub const GROUP_ELEVATED: &str = "Run as administrator — Windows asks first";
pub const NEED_ROOT: &str = "Need root? Run sudo inside a terminal.";

pub const ELEVATED_SUFFIX: &str = " (Administrator)";
pub const ELEVATED_WORD: &str = "Administrator";
pub const ELEVATED_TOOLTIP: &str =
    "This shell has administrator rights. Everything typed here runs with them.";
/// The first line of an administrator terminal, written by superbackup and
/// not by the shell.
pub const ELEVATED_BANNER: &str =
    "Administrator terminal — commands here run with administrator rights.";
pub const ELEVATION_DECLINED: &str = "Administrator terminal was not opened.";
pub const ELEVATION_LOST: &str = "the request was lost before Windows answered it";
pub const ELEVATION_WAITING: &str = "Waiting for Windows to grant administrator rights…";
pub const ELEVATED_CLOSED_ON_LOCK: &str =
    "Administrator terminals were closed because the vault locked.";

pub const SEARCH_PLACEHOLDER: &str = "Find";
pub const SEARCH_NONE: &str = "No matches";
pub const SEARCH_NEXT: &str = "Next match (Enter)";
pub const SEARCH_PREVIOUS: &str = "Previous match (Shift+Enter)";
pub const SEARCH_CASE: &str = "Match case";
pub const SEARCH_CLOSE: &str = "Close (Esc)";

pub const PASTE: &str = "Paste";
pub const CANCEL: &str = "Cancel";
pub const PASTE_ELEVATED_NOTE: &str = "This is an administrator terminal.";

pub const EMPTY_TITLE: &str = "No terminal open";
pub const EMPTY_CHOOSE: &str = "Choose a shell…";

pub fn empty_body(home: Option<&str>) -> String {
    match home {
        Some(home) => format!("Shells start in {home}."),
        None => "Shells start in your home folder.".to_string(),
    }
}

pub fn empty_action(shell: &str) -> String {
    format!("New {shell}")
}

pub fn wsl_item(distro: &str) -> String {
    format!("WSL · {distro}")
}

pub fn tab_with_count(label: &str, panes: usize) -> String {
    if panes > 1 {
        format!("{label} · {panes}")
    } else {
        label.to_string()
    }
}

pub fn toggle_with_count(sessions: usize) -> String {
    format!("{PANEL} {sessions}")
}

/// The line left in a pane whose shell has gone.
pub fn exited(code: u32) -> String {
    format!("[process exited with code {code}]")
}

pub fn killed(signal: &str) -> String {
    format!("[process ended by {signal}]")
}

pub const RESTART_HINT: &str = "Press Enter to start it again.";
/// An administrator shell is not started again with a key.
pub const ELEVATED_RESTART_HINT: &str = "Open another from the + menu.";

pub fn could_not_start(name: &str, reason: &str) -> String {
    format!("{name} could not be started: {reason}")
}

pub fn paste_question(lines: usize) -> String {
    format!("Paste {lines} lines?")
}

pub fn search_count(current: usize, total: usize, capped: bool) -> String {
    if capped {
        format!("{current} of {total}+")
    } else {
        format!("{current} of {total}")
    }
}
