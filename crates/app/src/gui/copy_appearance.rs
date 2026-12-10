//! The words of Settings → Appearance and the theme editor.
//!
//! A module of its own rather than a section of [`copy`](super::copy) so the
//! redesign's several strands do not all edit one file. The strings are from
//! `design/redesign/SPEC.md` §6 and the mockups, frames 8 and 9; where a
//! string has a value in it, it is a function, as in `copy`.

#![allow(dead_code)]

use super::theme::{Moved, StatusKind};

pub const TITLE: &str = "Appearance";
pub const APPLIES_IMMEDIATELY: &str = "Changes apply immediately";

// -- mode -------------------------------------------------------------------

pub const MODE: &str = "Mode";
pub const MODE_LIGHT: &str = "Light";
pub const MODE_DARK: &str = "Dark";
pub const MODE_SYSTEM: &str = "System";

/// What the operating system is called in a sentence about it.
pub fn os_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "The desktop"
    }
}

/// The Mode card's one line. It says what System resolves to right now,
/// because "System" on its own does not tell anyone which theme they will get.
pub fn mode_body(mode: superbackup_core::model::Theme, system_dark: bool) -> String {
    use superbackup_core::model::Theme;
    let os = os_name();
    let now = if system_dark { "dark" } else { "light" };
    match mode {
        Theme::System => format!(
            "System follows {} and switches between your two choices below. {os} is {now} right now.",
            if os == "The desktop" { "the desktop" } else { os }
        ),
        Theme::Dark => format!("Always dark, whatever {os_l} is set to. {os} is {now} right now.", os_l = lower_os()),
        Theme::Light => format!("Always light, whatever {os_l} is set to. {os} is {now} right now.", os_l = lower_os()),
    }
}

fn lower_os() -> &'static str {
    match os_name() {
        "The desktop" => "the desktop",
        other => other,
    }
}

// -- theme groups -----------------------------------------------------------

pub const DARK_THEME: &str = "Dark theme";
pub const LIGHT_THEME: &str = "Light theme";
pub const IN_USE_NOW: &str = "In use now";

pub fn dark_theme_body() -> String {
    format!("Used when the mode is Dark, or System while {} is dark.", lower_os())
}
pub fn light_theme_body() -> String {
    format!("Used when the mode is Light, or System while {} is light.", lower_os())
}

pub const YOUR_THEMES: &str = "Your themes";
pub const YOUR_THEMES_BODY: &str =
    "Copies you have changed. A dark one can be chosen as the dark theme, a light one as the light theme.";
pub const YOUR_THEMES_UNAVAILABLE: &str =
    "This window was not told where its settings live, so it has nowhere to keep a theme.";
pub const NEW_THEME: &str = "New theme…";
pub const IMPORT_FILE: &str = "Import theme file…";
pub const OPEN_FOLDER: &str = "Open themes folder";
pub const EDIT: &str = "Edit";
pub const KIND_DARK: &str = "Dark";
pub const KIND_LIGHT: &str = "Light";

/// The tooltip of a card for a theme that still fails a contrast check.
pub fn hard_to_read(count: usize) -> String {
    match count {
        1 => "One pairing in this theme is still hard to read. Open it to see which.".to_string(),
        n => format!("{n} pairings in this theme are still hard to read. Open it to see which."),
    }
}

pub const BROKEN_TITLE: &str = "Could not be read";
pub fn broken_row(file: &str, reason: &str) -> String {
    format!("{file}: {reason}")
}

pub fn fell_back(default_name: &str) -> String {
    format!("The theme that was chosen here no longer exists, so {default_name} is being used.")
}

// -- accent -----------------------------------------------------------------

pub const ACCENT: &str = "Accent colour";
pub const ACCENT_BODY: &str =
    "Selection, focus and buttons. Overrides the theme's own accent in every theme until you set it back.";
pub const ACCENT_THEME_DEFAULT: &str = "Theme default";
pub const ACCENT_CUSTOM: &str = "Custom";
pub const ACCENT_PICK: &str = "Pick a colour";

pub fn accent_theme_default(name: &str) -> String {
    format!("Theme default — {name}")
}
pub fn accent_custom(hex: &str) -> String {
    format!("Custom — {hex}")
}
/// Said beside a custom accent that had to be moved to stay readable.
pub fn accent_adjusted(from: &str, to: &str) -> String {
    format!("Shown as {to} in this theme: {from} would be too faint here.")
}

// -- new theme --------------------------------------------------------------

pub const NEW_TITLE: &str = "New theme";
pub const NEW_BODY: &str =
    "A new theme starts as a copy of one you already have. You change the copy; the original stays as it is.";
pub const NEW_FROM: &str = "Start from";
pub const NEW_NAME: &str = "Name";
pub const NEW_CREATE: &str = "Create and edit";
pub fn new_default_name(base: &str) -> String {
    format!("{base} copy")
}
pub const MAKE_A_COPY: &str = "Make a copy to edit";

// -- editor -----------------------------------------------------------------

pub const EDITOR_TITLE: &str = "Edit theme";
pub const EDITOR_GONE: &str = "No theme is open";
pub const EDITOR_GONE_BODY: &str =
    "Choose a theme under Your themes on the Appearance page, or make a new one.";
pub const BACK_TO_APPEARANCE: &str = "Back to Appearance";
pub const SAVE: &str = "Save theme";
pub const CANCEL: &str = "Cancel";
pub const DELETE: &str = "Delete";
pub const IMPORT: &str = "Import…";
pub const EXPORT: &str = "Export…";
pub const NAME: &str = "Name";
pub const NAME_NEEDED: &str = "A theme needs a name.";
pub const KIND: &str = "Kind";
pub const SEEDS_HEADER: &str = "12 seed colours — everything else is worked out from these";
pub const LIVE_PREVIEW: &str = "Live preview";
pub const UPDATES_AS_YOU_PICK: &str = "Updates as you pick";
pub const RESET_SEED: &str = "Put this colour back to the one it was copied from";
/// What a screen reader calls the two halves of the colour picker.
pub const PICK_SHADE: &str = "Saturation and brightness";
pub const PICK_HUE: &str = "Hue";
pub const HEX_INVALID: &str = "Six hex digits, like #1E1E1E";

pub fn provenance(based_on: Option<&str>, file: &str) -> String {
    match based_on {
        Some(base) => format!("Copied from {base} · saved as {file} in the themes folder"),
        None => format!("Saved as {file} in the themes folder"),
    }
}

/// What each seed colours, in the words of the editor's second column.
pub fn seed_purpose(index: usize) -> &'static str {
    match index {
        0 => "Window shell, sidebar",
        1 => "Content panel",
        2 => "Cards, tables",
        3 => "Buttons, menus",
        4 => "Hairlines",
        5 => "Body text",
        6 => "Labels, timestamps",
        7 => "Selection, focus, buttons",
        8 => "Succeeded",
        9 => "Warnings",
        10 => "Failed, destructive",
        11 => "Running, information",
        _ => "",
    }
}

// -- readability ------------------------------------------------------------

pub const READABILITY: &str = "Readability";
pub const READABILITY_NOTE: &str =
    "A colour that would be too faint is nudged toward the text colour when the theme is built, and the row says so. A theme can always be saved.";
pub const ALL_CHECKS_PASS: &str = "All checks pass";
pub fn colours_adjusted(count: usize) -> String {
    match count {
        1 => "1 colour adjusted".to_string(),
        n => format!("{n} colours adjusted"),
    }
}
pub fn still_hard_to_read(count: usize) -> String {
    match count {
        1 => "1 still hard to read".to_string(),
        n => format!("{n} still hard to read"),
    }
}

pub const CHECK_BODY: &str = "Body text on cards";
pub const CHECK_LABELS: &str = "Labels on buttons";
pub const CHECK_OUTLINES: &str = "Control outlines";
pub const CHECK_ACCENT_TEXT: &str = "Accent as text";
pub const CHECK_ON_ACCENT: &str = "Text on accent buttons";
pub const CHECK_STATUS: &str = "Status marks";

/// "12.6 : 1".
pub fn ratio(value: f64) -> String {
    format!("{value:.1} : 1")
}

/// "Accent as text — adjusted from #7A4A2E to #B4683F to reach 4.5 : 1".
pub fn adjusted_row(label: &str, from: &str, to: &str, target: f64) -> String {
    format!("{label} — adjusted from {from} to {to} to reach {}", ratio(target))
}

/// The plain name of a colour the derivation moved.
pub fn moved_name(what: Moved) -> &'static str {
    match what {
        Moved::TextMuted => "Labels",
        Moved::Accent => "Accent as text",
        Moved::FocusRing => "Focus ring",
        Moved::AccentFill => "Accent buttons",
        Moved::Mark(StatusKind::Success) => "Succeeded mark",
        Moved::Mark(StatusKind::Warning) => "Warning mark",
        Moved::Mark(StatusKind::Danger) => "Failed mark",
        Moved::Mark(StatusKind::Info) => "Running mark",
        Moved::ProgressFill => "Progress bar",
    }
}

/// The picker's one line of feedback for the accent seed.
pub fn on_buttons(dark_text: bool, value: f64) -> String {
    format!("On buttons: {} text, {}", if dark_text { "dark" } else { "white" }, ratio(value))
}
/// The same for any other seed: how it reads against the panel.
pub fn against_panel(value: f64) -> String {
    format!("Against the content panel: {}", ratio(value))
}

// -- confirmations and outcomes ---------------------------------------------

pub fn delete_title(name: &str) -> String {
    format!("Delete {name}?")
}
pub const DELETE_BODY: &str =
    "The theme's file is removed from the themes folder. This cannot be undone.";
pub fn delete_in_use(default_name: &str) -> String {
    format!("It is in use now. The window will go back to {default_name}.")
}
pub const DELETE_CONFIRM: &str = "Delete theme";

pub const UNSAVED_TITLE: &str = "Leave without saving?";
pub const UNSAVED_BODY: &str = "The changes to this theme have not been saved.";
pub const UNSAVED_DISCARD: &str = "Discard changes";
pub const UNSAVED_KEEP: &str = "Keep editing";

pub fn saved(name: &str) -> String {
    format!("{name} saved")
}
pub fn deleted(name: &str) -> String {
    format!("{name} deleted")
}
pub fn exported(file: &str) -> String {
    format!("Exported to {file}")
}
pub fn imported(name: &str) -> String {
    format!("{name} imported")
}
pub fn imported_renamed(name: &str, id: &str) -> String {
    format!("{name} imported as \"{id}\", because that id was already in use")
}
pub fn imported_flagged(name: &str, count: usize) -> String {
    match count {
        1 => format!("{name} imported. One pairing in it is hard to read; the editor shows which."),
        n => {
            format!("{name} imported. {n} pairings in it are hard to read; the editor shows which.")
        }
    }
}
pub fn failed(what: &str, why: &str) -> String {
    format!("{what} did not work: {why}")
}
pub const WHAT_SAVE: &str = "Saving the theme";
pub const WHAT_DELETE: &str = "Deleting the theme";
pub const WHAT_EXPORT: &str = "Exporting the theme";
pub const WHAT_IMPORT: &str = "Importing the theme";
pub const WHAT_CREATE: &str = "Creating the theme";
pub const WHAT_PREFERENCE: &str = "Saving the appearance settings";
pub const WHAT_FOLDER: &str = "Opening the themes folder";

#[cfg(test)]
mod tests {
    use super::*;
    use superbackup_core::model::Theme;

    #[test]
    fn the_mode_line_says_what_system_resolves_to() {
        let dark = mode_body(Theme::System, true);
        assert!(dark.ends_with("is dark right now."), "{dark}");
        let light = mode_body(Theme::System, false);
        assert!(light.ends_with("is light right now."), "{light}");
        assert!(mode_body(Theme::Dark, false).starts_with("Always dark"));
        assert!(mode_body(Theme::Light, true).starts_with("Always light"));
    }

    #[test]
    fn counts_are_grammatical_in_the_singular() {
        assert_eq!(colours_adjusted(1), "1 colour adjusted");
        assert_eq!(colours_adjusted(3), "3 colours adjusted");
        assert!(hard_to_read(1).starts_with("One pairing"));
        assert!(hard_to_read(2).starts_with("2 pairings"));
    }

    #[test]
    fn an_adjusted_row_reads_as_the_specification_writes_it() {
        assert_eq!(
            adjusted_row(CHECK_ACCENT_TEXT, "#7A4A2E", "#B4683F", 4.5),
            "Accent as text — adjusted from #7A4A2E to #B4683F to reach 4.5 : 1"
        );
        assert_eq!(on_buttons(true, 9.44), "On buttons: dark text, 9.4 : 1");
    }

    #[test]
    fn every_seed_has_a_description() {
        for index in 0..crate::gui::theme::Seeds::COUNT {
            assert!(!seed_purpose(index).is_empty(), "seed {index}");
        }
    }
}
