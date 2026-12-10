//! What the terminal panel remembers between runs.
//!
//! Whether it was open, how tall, how big the text, which shell was last
//! chosen, and three switches. They live in `gui-state.json` in the data
//! directory, and deliberately not in `config.json`:
//!
//! * `config.json` belongs to the daemon. It is validated, versioned and
//!   written through the daemon, and a window dragging a splitter has no
//!   business taking that lock or bumping that file's modification time.
//! * These are properties of a *window on this machine*, not of the backup
//!   configuration. Somebody restoring their configuration onto a new machine
//!   does not want the terminal's height restored with it.
//!
//! The file is one JSON object with a key per part of the interface. This
//! module reads and writes only `terminal`, and carries everything else
//! through untouched, so the next part of the interface that wants to
//! remember something adds a key rather than a file.
//!
//! Nothing here is trusted. The file is the user's to edit and a half-written
//! or hand-mangled one must cost them their terminal height, not their
//! terminal: every value is clamped on the way in and anything unreadable is
//! the defaults.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "gui-state.json";
const KEY: &str = "terminal";

pub const FONT_MIN: f32 = 10.0;
pub const FONT_MAX: f32 = 24.0;
pub const FONT_DEFAULT: f32 = 13.0;

pub const HEIGHT_MIN: f32 = 160.0;
pub const HEIGHT_DEFAULT: f32 = 280.0;
/// What a dragged dock always leaves of the column above it: the content's
/// header and a little of the content.
pub const HEIGHT_RESERVE: f32 = 120.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub open: bool,
    pub height: f32,
    pub font_size: f32,
    /// The id of the shell last opened, which is the one `+` opens next.
    pub last_profile: Option<String>,
    /// Copy a selection as soon as it is made, the way PuTTY does.
    ///
    /// Off unless asked for: silently replacing what is on the clipboard is
    /// how a password copied a moment ago gets lost. There is no control for
    /// it in the window yet; it is honoured if set here.
    pub copy_on_select: bool,
    /// Ask before pasting more than one line.
    ///
    /// A paste with a line break in it is a command that runs the moment it
    /// lands. Into an administrator terminal the question is asked whatever
    /// this says.
    pub confirm_multiline_paste: bool,
    /// End administrator shells when the vault locks.
    pub close_elevated_on_lock: bool,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            open: false,
            height: HEIGHT_DEFAULT,
            font_size: FONT_DEFAULT,
            last_profile: None,
            copy_on_select: false,
            confirm_multiline_paste: true,
            close_elevated_on_lock: true,
        }
    }
}

impl Prefs {
    /// The same preferences with every number somewhere sensible.
    pub fn sanitised(mut self) -> Prefs {
        self.font_size = clamp_or(self.font_size, FONT_MIN, FONT_MAX, FONT_DEFAULT).round();
        // The upper bound depends on the window and is applied when drawing.
        self.height = clamp_or(self.height, HEIGHT_MIN, 10_000.0, HEIGHT_DEFAULT).round();
        // An id is a short name. Anything else is not one of ours.
        if self.last_profile.as_ref().is_some_and(|id| id.len() > 300 || id.contains('\0')) {
            self.last_profile = None;
        }
        self
    }
}

/// `NaN` compares false with everything, so `clamp` alone would let it
/// through — and a height of `NaN` is a panel that is never drawn again.
fn clamp_or(value: f32, min: f32, max: f32, default: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        default
    }
}

pub fn path_in(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE_NAME)
}

/// Read the preferences. Anything wrong with the file is the defaults.
pub fn load(data_dir: &Path) -> Prefs {
    let Ok(bytes) = std::fs::read(path_in(data_dir)) else {
        return Prefs::default();
    };
    parse(&bytes)
}

fn parse(bytes: &[u8]) -> Prefs {
    serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()
        .and_then(|mut whole| whole.get_mut(KEY).map(serde_json::Value::take))
        .and_then(|ours| serde_json::from_value::<Prefs>(ours).ok())
        .unwrap_or_default()
        .sanitised()
}

/// Write the preferences, keeping every other key in the file.
pub fn save(data_dir: &Path, prefs: &Prefs) -> superbackup_core::error::Result<()> {
    let path = path_in(data_dir);
    let existing = std::fs::read(&path).ok();
    let bytes = merged(existing.as_deref(), prefs);
    superbackup_core::paths::write_atomic(&path, &bytes)
}

fn merged(existing: Option<&[u8]>, prefs: &Prefs) -> Vec<u8> {
    let mut whole = existing
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::Value::Object(serde_json::Map::new()));
    if let Some(object) = whole.as_object_mut() {
        object.insert(
            KEY.to_string(),
            serde_json::to_value(prefs).unwrap_or(serde_json::Value::Null),
        );
    }
    let mut bytes = serde_json::to_vec_pretty(&whole).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of this test's own, under the system's temporary
    /// directory and nowhere near the real data directory.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Scratch {
            let dir = std::env::temp_dir().join(format!("sb-gui-state-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("a temporary directory");
            Scratch(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn what_is_saved_is_what_is_loaded() {
        let dir = Scratch::new();
        let prefs = Prefs {
            open: true,
            height: 333.0,
            font_size: 16.0,
            last_profile: Some("wsl:Ubuntu".into()),
            copy_on_select: true,
            confirm_multiline_paste: false,
            close_elevated_on_lock: false,
        };
        save(dir.path(), &prefs).expect("saved");
        assert_eq!(load(dir.path()), prefs);
    }

    /// What a restart can bring back is what is in this file, and there is
    /// no terminal in it: not a tab, not a command line, not whether one was
    /// an administrator's. If a key is added here, it is added to this list
    /// by somebody who has thought about what restoring it would start.
    #[test]
    fn no_terminal_is_remembered_so_none_can_be_restored() {
        let dir = Scratch::new();
        save(dir.path(), &Prefs::default()).expect("saved");
        let whole: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path_in(dir.path())).expect("the file"))
                .expect("JSON");
        let mut keys: Vec<&str> =
            whole[KEY].as_object().expect("an object").keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "close_elevated_on_lock",
                "confirm_multiline_paste",
                "copy_on_select",
                "font_size",
                "height",
                "last_profile",
                "open",
            ]
        );
    }

    #[test]
    fn a_missing_file_is_the_defaults() {
        let dir = Scratch::new();
        assert_eq!(load(dir.path()), Prefs::default());
    }

    #[test]
    fn a_file_that_is_not_json_is_the_defaults_and_not_an_error() {
        assert_eq!(parse(b"{ \"terminal\": { \"height\": "), Prefs::default());
        assert_eq!(parse(b""), Prefs::default());
        assert_eq!(parse(b"[1, 2, 3]"), Prefs::default());
        assert_eq!(parse(b"{\"terminal\": \"tall\"}"), Prefs::default());
    }

    #[test]
    fn a_key_this_version_does_not_know_does_not_cost_the_ones_it_does() {
        let prefs = parse(br#"{"terminal": {"font_size": 18, "wallpaper": "cats"}}"#);
        assert_eq!(prefs.font_size, 18.0);
        assert_eq!(prefs.height, HEIGHT_DEFAULT);
    }

    /// The two safety switches are on unless the file says otherwise — and a
    /// file written before they existed does not say.
    #[test]
    fn a_file_from_before_a_switch_existed_leaves_it_at_its_safe_default() {
        let prefs = parse(br#"{"terminal": {"open": true}}"#);
        assert!(prefs.open);
        assert!(prefs.confirm_multiline_paste);
        assert!(prefs.close_elevated_on_lock);
    }

    #[test]
    fn numbers_from_the_file_are_clamped_to_what_can_be_drawn() {
        let prefs = parse(br#"{"terminal": {"font_size": 400, "height": 3}}"#);
        assert_eq!(prefs.font_size, FONT_MAX);
        assert_eq!(prefs.height, HEIGHT_MIN);
        let prefs = parse(br#"{"terminal": {"font_size": -2, "height": 1e30}}"#);
        assert_eq!(prefs.font_size, FONT_MIN);
        assert_eq!(prefs.height, 10_000.0);
    }

    /// JSON has no NaN, but a number too large for an `f32` becomes infinity
    /// on the way in, and the struct can be built in code.
    #[test]
    fn a_number_that_is_not_a_number_is_the_default() {
        let prefs = Prefs { height: f32::NAN, font_size: f32::INFINITY, ..Prefs::default() };
        let prefs = prefs.sanitised();
        assert_eq!(prefs.height, HEIGHT_DEFAULT);
        assert_eq!(prefs.font_size, FONT_DEFAULT);
    }

    #[test]
    fn saving_keeps_what_other_parts_of_the_window_remember() {
        let existing = br#"{"git": {"roomy": true}, "terminal": {"height": 200}}"#;
        let bytes = merged(Some(existing), &Prefs { height: 400.0, ..Prefs::default() });
        let whole: serde_json::Value = serde_json::from_slice(&bytes).expect("valid JSON");
        assert_eq!(whole["git"]["roomy"], serde_json::Value::Bool(true));
        assert_eq!(whole["terminal"]["height"], serde_json::json!(400.0));
    }

    #[test]
    fn saving_over_a_file_that_is_not_an_object_replaces_it() {
        let bytes = merged(Some(b"[1, 2, 3]"), &Prefs::default());
        assert_eq!(parse(&bytes), Prefs::default());
        let bytes = merged(Some(b"not json at all"), &Prefs::default());
        assert_eq!(parse(&bytes), Prefs::default());
    }

    #[test]
    fn an_absurd_profile_id_is_forgotten() {
        let prefs = Prefs { last_profile: Some("x".repeat(5_000)), ..Prefs::default() };
        assert_eq!(prefs.sanitised().last_profile, None);
    }
}
