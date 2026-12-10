//! How the window looks, as a preference: the mode, a theme for dark, a theme
//! for light, and an optional accent — and where that is written down.
//!
//! ```text
//! appearance.mode         = "system" | "light" | "dark"
//! appearance.dark_theme   = "graphite"              (theme id; built-in or custom)
//! appearance.light_theme  = "paper"
//! appearance.accent       = null | "copper" | "#RRGGBB"
//! ```
//!
//! # Why this is a file the window owns, and not a daemon setting
//!
//! Every other setting lives in `config.json`, is held by the daemon, and
//! reaches the window as a reply to `settings.get`. The old `theme` setting
//! did too. That was the first thing tried here, and it fails the three things
//! a theme has to do:
//!
//! 1. **Apply before the first painted frame.** A daemon setting arrives one
//!    round trip after the window opens. Until then the window can only guess,
//!    so a light-theme user gets a dark flash on every launch — more visible
//!    than ever now that the default theme and the user's can differ in every
//!    colour rather than in two palettes.
//! 2. **Apply on the lock screen, and with no daemon at all.** The lock screen
//!    is the *first* thing most launches show, and "the daemon is not running"
//!    is precisely when the window most needs to look like itself rather than
//!    like a fallback. A preference that needs the daemon to be read is absent
//!    in both.
//! 3. **Change without asking for the master passphrase.** `settings.update`
//!    is a configuration change, and a configuration change on a vault that
//!    opened itself at login asks for the passphrase to prove a person is
//!    present. That is right for a bandwidth limit and absurd for a colour.
//!
//! There is also a question of whose it is. `config.json` describes the
//! installation and can be synchronised between machines; a machine-wide
//! service has one too. A theme is one person's preference on one screen.
//!
//! So appearance is a small file of its own, `appearance.json`, beside
//! `config.json` in the user's config directory, read synchronously before the
//! first frame and written atomically by the window when the user changes it.
//! Custom themes sit next to it in `themes/` (see
//! [`theme_library`](super::theme_library)). Neither is a secret, and neither
//! is ever under the machine-wide service root: [`home_for`] sees to that.
//!
//! # Old configurations
//!
//! `Settings::theme` (`"system"`, `"light"`, `"dark"`) still exists in the
//! core model and still loads; nothing was removed. It keeps its meaning as
//! the **mode**, and it is how an installation that has never had an
//! `appearance.json` starts out: `"dark"` is the mode Dark with Graphite,
//! `"light"` is Light with Paper, `"system"` follows the OS between the two.
//! [`Look::open`] reads it straight from `config.json` so that even the first
//! frame of the first launch after upgrading is right, and until the user
//! changes something on the Appearance page the window goes on following
//! whatever the daemon reports for it. The first change writes
//! `appearance.json`, and from then on that file is the only authority.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use egui::Color32;
use serde::{Deserialize, Serialize};

use superbackup_core::model::Theme;
use superbackup_core::paths::{write_atomic, Paths};

use super::theme::{self, Adjustment, Tokens};
use super::theme_library::{self, Library};
use super::themes::{self, ThemeDef, DEFAULT_DARK, DEFAULT_LIGHT};

/// The file's name, in the config directory.
pub const FILE_NAME: &str = "appearance.json";
pub const SCHEMA: &str = "superbackup.appearance/1";

/// The largest `appearance.json` that will be read. It is four values.
const MAX_FILE_BYTES: u64 = 16 * 1024;

/// The accent in force across every theme.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Accent {
    /// Each theme uses the accent it was designed with.
    #[default]
    ThemeDefault,
    /// One of the eight named swatches, by id. Resolved to its dark or light
    /// value according to the theme it lands on.
    Swatch(String),
    /// One colour from the picker. Nudged per theme until it is readable.
    Custom(Color32),
}

impl Accent {
    /// As stored: `null`, `"copper"`, or `"#RRGGBB"`.
    fn to_stored(&self) -> Option<String> {
        match self {
            Accent::ThemeDefault => None,
            Accent::Swatch(id) => Some(id.clone()),
            Accent::Custom(colour) => Some(theme::hex(*colour)),
        }
    }

    /// From the stored form. A value starting with `#` is a colour and must
    /// be a valid one; anything else is taken as a swatch id, whether or not
    /// this version ships a swatch by that name — an unknown id resolves to
    /// the theme's own accent, and is kept so that a newer version's choice
    /// survives being opened by an older one.
    fn from_stored(stored: Option<&str>) -> Result<Accent, String> {
        match stored.map(str::trim) {
            None | Some("") => Ok(Accent::ThemeDefault),
            Some(value) if value.starts_with('#') => {
                theme::parse_hex(value).map(Accent::Custom).map_err(|e| format!("the accent: {e}"))
            }
            Some(id) => Ok(Accent::Swatch(id.chars().take(64).collect())),
        }
    }

    /// The colour this means on a theme of the given kind, or `None` for the
    /// theme's own.
    pub fn colour(&self, dark: bool) -> Option<Color32> {
        match self {
            Accent::ThemeDefault => None,
            Accent::Swatch(id) => themes::built_in().accent(id).map(|a| a.for_kind(dark)),
            Accent::Custom(colour) => Some(*colour),
        }
    }
}

/// The four values of SPEC §4.5.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Appearance {
    /// System, Light or Dark — the existing `Theme` setting, with its meaning.
    pub mode: Theme,
    /// The theme used whenever the window is dark.
    pub dark_theme: String,
    /// The theme used whenever the window is light.
    pub light_theme: String,
    pub accent: Accent,
}

impl Default for Appearance {
    fn default() -> Appearance {
        Appearance {
            mode: Theme::System,
            dark_theme: DEFAULT_DARK.to_string(),
            light_theme: DEFAULT_LIGHT.to_string(),
            accent: Accent::ThemeDefault,
        }
    }
}

/// `appearance.json` as written. Every field optional on the way in, so a
/// file from an older version, or one a person trimmed by hand, still loads.
#[derive(Debug, Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    schema: Option<String>,
    #[serde(default)]
    mode: Option<Theme>,
    #[serde(default)]
    dark_theme: Option<String>,
    #[serde(default)]
    light_theme: Option<String>,
    #[serde(default)]
    accent: Option<String>,
}

impl Appearance {
    /// What an installation that only ever had the old `theme` setting gets:
    /// that setting as the mode, and the two default themes.
    pub fn from_legacy(theme: Theme) -> Appearance {
        Appearance { mode: theme, ..Appearance::default() }
    }

    pub fn to_json(&self) -> String {
        let stored = Stored {
            schema: Some(SCHEMA.to_string()),
            mode: Some(self.mode),
            dark_theme: Some(self.dark_theme.clone()),
            light_theme: Some(self.light_theme.clone()),
            accent: self.accent.to_stored(),
        };
        let mut text = serde_json::to_string_pretty(&stored).unwrap_or_default();
        text.push('\n');
        text
    }

    pub fn from_json(text: &str) -> Result<Appearance, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let stored: Stored = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if let Some(schema) = &stored.schema {
            if schema != SCHEMA {
                return Err(format!(
                    "its \"schema\" is \"{}\", and this version reads \"{SCHEMA}\"",
                    schema.chars().take(64).collect::<String>()
                ));
            }
        }
        let default = Appearance::default();
        let id = |value: Option<String>, fallback: String| match value {
            Some(id) if !id.trim().is_empty() => id.trim().chars().take(64).collect(),
            _ => fallback,
        };
        Ok(Appearance {
            mode: stored.mode.unwrap_or(default.mode),
            dark_theme: id(stored.dark_theme, default.dark_theme),
            light_theme: id(stored.light_theme, default.light_theme),
            accent: Accent::from_stored(stored.accent.as_deref())?,
        })
    }

    /// Whether the window is dark right now.
    pub fn is_dark(&self, system_dark: bool) -> bool {
        match self.mode {
            Theme::Dark => true,
            Theme::Light => false,
            Theme::System => system_dark,
        }
    }

    /// The chosen theme of one kind, or that kind's default when the choice no
    /// longer resolves — a deleted custom theme, a file that broke, or a theme
    /// whose kind was flipped in the editor after it was picked. The window is
    /// never left without a theme, and a dark slot never shows a light one.
    pub fn theme_of_kind<'a>(&self, library: &'a Library, dark: bool) -> (&'a ThemeDef, bool) {
        let chosen = if dark { &self.dark_theme } else { &self.light_theme };
        if let Some(found) = library.get(chosen).filter(|t| t.dark == dark) {
            return (found, false);
        }
        let default = if dark { DEFAULT_DARK } else { DEFAULT_LIGHT };
        let built_in = themes::built_in();
        let fallback = built_in
            .theme(default)
            .or_else(|| built_in.themes.iter().find(|t| t.dark == dark))
            .or_else(|| built_in.themes.first());
        match fallback {
            Some(found) => (found, chosen != default),
            // `built_in()` always holds at least Graphite and Paper.
            None => unreachable!("the built-in theme list is never empty"),
        }
    }

    /// The palette in force: `from_seeds(theme_for(mode, system_is_dark),
    /// accent)`, in the specification's words.
    pub fn resolve(&self, library: &Library, system_dark: bool) -> Resolved {
        let dark = self.is_dark(system_dark);
        let (def, fell_back) = self.theme_of_kind(library, dark);
        Resolved::of(def, self.accent.colour(def.dark), fell_back)
    }
}

/// A theme turned into a palette, with the account of how.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    /// The id of the theme the tokens came from.
    pub theme_id: String,
    pub theme_name: String,
    pub dark: bool,
    pub tokens: Tokens,
    /// Colours the derivation had to move. Empty for a built-in theme with its
    /// own accent.
    pub adjustments: Vec<Adjustment>,
    /// True when the chosen theme could not be found and a default stood in.
    pub fell_back: bool,
}

impl Resolved {
    pub fn of(def: &ThemeDef, accent: Option<Color32>, fell_back: bool) -> Resolved {
        let report = theme::derive_with_report(&def.seeds, def.dark, accent, def.high_contrast);
        Resolved {
            theme_id: def.id.clone(),
            theme_name: def.name.clone(),
            dark: def.dark,
            tokens: report.tokens,
            adjustments: report.adjustments,
            fell_back,
        }
    }
}

// ---------------------------------------------------------------------------
// Where it is kept
// ---------------------------------------------------------------------------

/// The directory appearance belongs in for a window opened on `paths`: the
/// user's own config directory.
///
/// Usually that is simply `paths.config_dir`. The exception is a window opened
/// on the machine-wide service installation (`--service`), whose config
/// directory is under `%PROGRAMDATA%` or `/var/lib` — shared between every
/// account on the machine and often not writable. Appearance for that window
/// goes to the same person's ordinary per-user directory instead, and if even
/// that cannot be found the window simply does not persist a theme.
pub fn home_for(paths: &Paths) -> Option<PathBuf> {
    if !paths.service_scope {
        return Some(paths.config_dir.clone());
    }
    Paths::discover().ok().filter(|p| !p.service_scope).map(|p| p.config_dir)
}

/// Where a preference came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// `appearance.json`.
    File,
    /// No appearance file: the mode was taken from the old `theme` setting in
    /// `config.json`.
    Legacy,
    /// Neither exists. A first run.
    Default,
}

/// What [`load`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loaded {
    pub appearance: Appearance,
    pub origin: Origin,
    /// Set when `appearance.json` exists and could not be used. The window
    /// then starts from the defaults and says so on the Appearance page; the
    /// bad file is left where it is until the user's next change replaces it.
    pub problem: Option<String>,
}

/// Read the preference for a config directory. Never fails: a missing file is
/// a first run, and an unreadable one is reported in [`Loaded::problem`]
/// rather than keeping the window from opening.
pub fn load(config_dir: &Path) -> Loaded {
    let file = config_dir.join(FILE_NAME);
    let problem = match read_bounded(&file) {
        Ok(Some(text)) => match Appearance::from_json(&text) {
            Ok(appearance) => {
                return Loaded { appearance, origin: Origin::File, problem: None };
            }
            Err(why) => Some(format!("{} could not be used ({why})", file.display())),
        },
        Ok(None) => None,
        Err(why) => Some(format!("{} could not be read ({why})", file.display())),
    };
    if let Some(problem) = &problem {
        tracing::warn!(%problem, "falling back to the default appearance");
    }
    match legacy_mode(config_dir) {
        Some(theme) => {
            Loaded { appearance: Appearance::from_legacy(theme), origin: Origin::Legacy, problem }
        }
        None => Loaded { appearance: Appearance::default(), origin: Origin::Default, problem },
    }
}

/// Write the preference. Atomic, so a crash mid-write leaves the old choice.
pub fn save(config_dir: &Path, appearance: &Appearance) -> Result<(), String> {
    let file = config_dir.join(FILE_NAME);
    write_atomic(&file, appearance.to_json().as_bytes())
        .map_err(|e| format!("saving {} failed: {e}", file.display()))
}

fn read_bounded(file: &Path) -> Result<Option<String>, String> {
    let meta = match std::fs::metadata(file) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!("it is {} bytes, which is not an appearance file", meta.len()));
    }
    std::fs::read_to_string(file).map(Some).map_err(|e| e.to_string())
}

/// The old `theme` setting, read straight out of `config.json`.
///
/// Read as loose JSON rather than through the configuration loader on
/// purpose. The loader migrates, normalises and validates, and can refuse a
/// file for reasons that have nothing to do with a colour scheme; all that is
/// wanted here is one string, before the first frame, from a file that may be
/// from any version. Anything unexpected is simply "no legacy setting".
fn legacy_mode(config_dir: &Path) -> Option<Theme> {
    let file = config_dir.join("config.json");
    let meta = std::fs::metadata(&file).ok()?;
    // The loader's own ceiling is far below this; it is only a guard against
    // reading something enormous for the sake of one word.
    if meta.len() > 8 * 1024 * 1024 {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).ok()?).ok()?;
    serde_json::from_value(value.get("settings")?.get("theme")?.clone()).ok()
}

// ---------------------------------------------------------------------------
// The window's copy
// ---------------------------------------------------------------------------

/// Everything the window holds about how it looks: the preference, the theme
/// library, and the palette currently derived from them.
///
/// The palette is derived when something that feeds it changes — the
/// preference, the library, the OS light/dark setting, or the draft in the
/// theme editor — and at no other time. [`Look::refresh`] is called every
/// frame and is a comparison of two booleans on all but those frames.
#[derive(Debug, Clone)]
pub struct Look {
    pub prefs: Appearance,
    pub library: Library,
    /// The config directory, when this window has one. `None` for a test
    /// window or the screenshot harness: nothing is read and nothing written.
    home: Option<PathBuf>,
    /// True once the preference came from `appearance.json` or was changed in
    /// this window. Until then the mode follows the old daemon setting.
    explicit: bool,
    /// The old setting as last seen from the daemon, so that only a *change*
    /// in it is followed — see [`Look::follow_legacy`].
    legacy_seen: Theme,
    /// A problem to show on the Appearance page: an unreadable preference
    /// file, or a failed save.
    pub problem: Option<String>,
    /// A theme being edited, shown in place of the chosen one so the whole
    /// window previews it. Never saved from here.
    preview: Option<ThemeDef>,
    /// An accent is being shown that has not been saved. See
    /// [`Look::set_accent_live`].
    uncommitted: bool,
    dirty: bool,
    system_dark: Option<bool>,
    current: Resolved,
    /// The palette the caller was last given. See [`Look::refresh`].
    handed_out: Option<Tokens>,
}

impl Look {
    /// A look that reads and writes nothing: the built-in themes, the default
    /// preference.
    pub fn unsaved() -> Look {
        let prefs = Appearance::default();
        let library = Library::built_in_only();
        let current = prefs.resolve(&library, true);
        Look {
            prefs,
            library,
            home: None,
            explicit: false,
            legacy_seen: Theme::System,
            problem: None,
            preview: None,
            uncommitted: false,
            dirty: true,
            system_dark: None,
            current,
            handed_out: None,
        }
    }

    /// Read the preference and the custom themes for a window opened on
    /// `paths`. Synchronous and before the first frame, deliberately: two
    /// small local files, and the alternative is painting the wrong theme.
    pub fn open(paths: &Paths) -> Look {
        match home_for(paths) {
            Some(home) => Look::open_at(home),
            None => Look::unsaved(),
        }
    }

    /// As [`Look::open`], against a named config directory.
    pub fn open_at(home: PathBuf) -> Look {
        let loaded = load(&home);
        let library = Library::load(home.join(theme_library::FOLDER));
        let current = loaded.appearance.resolve(&library, true);
        Look {
            prefs: loaded.appearance,
            library,
            home: Some(home),
            explicit: loaded.origin == Origin::File,
            legacy_seen: Theme::System,
            problem: loaded.problem,
            preview: None,
            uncommitted: false,
            dirty: true,
            system_dark: None,
            current,
            handed_out: None,
        }
    }

    /// The config directory this look persists into.
    pub fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    /// Whether the preference is this window's own yet, or still the old
    /// daemon setting's.
    pub fn is_explicit(&self) -> bool {
        self.explicit
    }

    /// Keep following the old `theme` setting, for as long as the user has
    /// never chosen anything on the Appearance page.
    ///
    /// Called every frame with whatever the window currently believes the
    /// daemon's setting is. Only a *change* in that value is acted on. Before
    /// the daemon's first reply the window holds the default, `System`, and
    /// acting on that would undo the mode [`Look::open`] had just read from
    /// `config.json` — a dark-theme user would get one correct frame and then
    /// a flash of whatever the OS prefers until the reply arrived.
    pub fn follow_legacy(&mut self, daemon_theme: Theme) {
        if daemon_theme == self.legacy_seen {
            return;
        }
        self.legacy_seen = daemon_theme;
        if !self.explicit && self.prefs.mode != daemon_theme {
            self.prefs.mode = daemon_theme;
            self.dirty = true;
        }
    }

    /// Bring the palette up to date. Returns the new tokens when they changed
    /// — the caller rebuilds `egui::Style` then, and only then.
    pub fn refresh(&mut self, system_dark: bool) -> Option<Tokens> {
        if self.dirty || self.system_dark != Some(system_dark) {
            self.dirty = false;
            self.system_dark = Some(system_dark);
            self.current = match &self.preview {
                Some(draft) => Resolved::of(draft, self.prefs.accent.colour(draft.dark), false),
                None => self.prefs.resolve(&self.library, system_dark),
            };
        }
        // Compared with what was last *handed out*, not with what was last
        // derived: the first call of a new `Look` always reports, so the style
        // is installed even when the palette happens to equal a placeholder.
        if self.handed_out == Some(self.current.tokens) {
            return None;
        }
        self.handed_out = Some(self.current.tokens);
        self.handed_out
    }

    /// Force the next [`Look::refresh`] to report its tokens.
    pub fn invalidate(&mut self) {
        self.handed_out = None;
    }

    /// The palette in force and where it came from.
    pub fn current(&self) -> &Resolved {
        &self.current
    }

    /// What the OS reported at the last refresh.
    pub fn system_dark(&self) -> bool {
        self.system_dark.unwrap_or(true)
    }

    /// Whether the window is dark right now.
    pub fn is_dark(&self) -> bool {
        self.prefs.is_dark(self.system_dark())
    }

    /// The preference changed in this window: it is now explicit, the palette
    /// is stale, and the file is rewritten. A failed write is kept as
    /// [`Look::problem`] and returned; the change still applies to this
    /// window, because refusing to show a theme for want of a disk would be
    /// the less useful failure.
    fn changed(&mut self) -> Result<(), String> {
        self.explicit = true;
        self.dirty = true;
        let Some(home) = &self.home else {
            return Ok(());
        };
        match save(home, &self.prefs) {
            Ok(()) => {
                self.problem = None;
                Ok(())
            }
            Err(why) => {
                self.problem = Some(why.clone());
                Err(why)
            }
        }
    }

    pub fn set_mode(&mut self, mode: Theme) -> Result<(), String> {
        if self.prefs.mode == mode && self.explicit {
            return Ok(());
        }
        self.prefs.mode = mode;
        self.changed()
    }

    /// Choose the theme for one kind. The id's own kind decides the slot, so
    /// a dark theme can never be stored as the light choice.
    pub fn set_theme(&mut self, id: &str) -> Result<(), String> {
        let Some(dark) = self.library.get(id).map(|t| t.dark) else {
            return Err(format!("there is no theme with the id \"{id}\""));
        };
        let slot = if dark { &mut self.prefs.dark_theme } else { &mut self.prefs.light_theme };
        if slot == id && self.explicit {
            return Ok(());
        }
        *slot = id.to_string();
        self.changed()
    }

    pub fn set_accent(&mut self, accent: Accent) -> Result<(), String> {
        if self.prefs.accent == accent && self.explicit {
            return Ok(());
        }
        self.prefs.accent = accent;
        self.changed()
    }

    /// Show an accent without writing it down yet.
    ///
    /// A colour picker reports a new colour on every frame of a drag. Each one
    /// should be *seen* at once and none of them is the choice until the
    /// pointer lets go, so the file is not rewritten sixty times a second:
    /// the caller shows them with this and calls [`Look::commit`] at the end.
    pub fn set_accent_live(&mut self, accent: Accent) {
        if self.prefs.accent != accent {
            self.prefs.accent = accent;
            self.dirty = true;
            self.uncommitted = true;
        }
    }

    /// Write down what [`Look::set_accent_live`] has been showing.
    pub fn commit(&mut self) -> Result<(), String> {
        if !self.uncommitted {
            return Ok(());
        }
        self.uncommitted = false;
        self.changed()
    }

    /// Show a theme that is being edited in place of the chosen one, or stop.
    pub fn set_preview(&mut self, draft: Option<ThemeDef>) {
        if self.preview != draft {
            self.preview = draft;
            self.dirty = true;
        }
    }

    pub fn previewing(&self) -> bool {
        self.preview.is_some()
    }

    /// The library changed — a theme was saved, deleted, imported, or the
    /// folder was edited from outside. The palette may be stale, and a slot
    /// that pointed at a theme which no longer exists (or no longer has that
    /// kind) is moved to the default, so the preference file never goes on
    /// naming something that is gone.
    pub fn library_changed(&mut self) {
        self.dirty = true;
        let mut repointed = false;
        for dark in [true, false] {
            let (resolved, fell_back) = self.prefs.theme_of_kind(&self.library, dark);
            if fell_back {
                let id = resolved.id.clone();
                let slot =
                    if dark { &mut self.prefs.dark_theme } else { &mut self.prefs.light_theme };
                *slot = id;
                repointed = true;
            }
        }
        if repointed && self.explicit {
            let _ = self.changed();
        }
    }

    /// Re-read the themes folder if another program changed it.
    pub fn reload_library_if_changed(&mut self) -> bool {
        if self.library.reload_if_changed() {
            self.library_changed();
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::theme::{contrast_failures, parse_hex};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let dir = std::env::temp_dir()
                .join(format!("sb-look-{tag}-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&dir).expect("create a scratch config directory");
            Scratch(dir)
        }
        fn write(&self, name: &str, contents: &str) {
            std::fs::write(self.0.join(name), contents).expect("write a scratch file");
        }
        fn read(&self, name: &str) -> String {
            std::fs::read_to_string(self.0.join(name)).expect("read a scratch file")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_defaults_are_system_graphite_paper_and_the_themes_own_accent() {
        let a = Appearance::default();
        assert_eq!(a.mode, Theme::System);
        assert_eq!(a.dark_theme, "graphite");
        assert_eq!(a.light_theme, "paper");
        assert_eq!(a.accent, Accent::ThemeDefault);
        // And that is what the data file's own "defaults" block says.
        let shipped: serde_json::Value =
            serde_json::from_str(include_str!("../../../../design/redesign/themes.json"))
                .expect("themes.json");
        assert_eq!(shipped["defaults"]["dark_theme"], "graphite");
        assert_eq!(shipped["defaults"]["light_theme"], "paper");
        assert_eq!(shipped["defaults"]["mode"], "system");
        assert!(shipped["defaults"]["accent"].is_null());
    }

    #[test]
    fn the_file_is_the_four_documented_values() {
        let a = Appearance {
            mode: Theme::Dark,
            dark_theme: "plum".into(),
            light_theme: "sand".into(),
            accent: Accent::Swatch("teal".into()),
        };
        let value: serde_json::Value = serde_json::from_str(&a.to_json()).expect("valid JSON");
        assert_eq!(value["schema"], "superbackup.appearance/1");
        assert_eq!(value["mode"], "dark");
        assert_eq!(value["dark_theme"], "plum");
        assert_eq!(value["light_theme"], "sand");
        assert_eq!(value["accent"], "teal");
        assert_eq!(value.as_object().map(|o| o.len()), Some(5));
    }

    #[test]
    fn the_accent_is_stored_as_null_a_swatch_id_or_a_colour() {
        let stored = |accent: Accent| -> serde_json::Value {
            let a = Appearance { accent, ..Appearance::default() };
            serde_json::from_str::<serde_json::Value>(&a.to_json()).expect("JSON")["accent"].clone()
        };
        assert!(stored(Accent::ThemeDefault).is_null());
        assert_eq!(stored(Accent::Swatch("copper".into())), "copper");
        let custom = parse_hex("#7A4A2E").expect("a colour");
        assert_eq!(stored(Accent::Custom(custom)), "#7A4A2E");

        for accent in [Accent::ThemeDefault, Accent::Swatch("fern".into()), Accent::Custom(custom)]
        {
            let a = Appearance { accent, ..Appearance::default() };
            assert_eq!(Appearance::from_json(&a.to_json()), Ok(a));
        }
    }

    #[test]
    fn every_mode_and_choice_round_trips_through_the_file() {
        for mode in [Theme::System, Theme::Light, Theme::Dark] {
            let a = Appearance {
                mode,
                dark_theme: "my-own-dark".into(),
                light_theme: "sage".into(),
                accent: Accent::Swatch("iris".into()),
            };
            assert_eq!(Appearance::from_json(&a.to_json()), Ok(a));
        }
    }

    #[test]
    fn a_trimmed_or_older_file_fills_in_what_it_leaves_out() {
        assert_eq!(Appearance::from_json("{}"), Ok(Appearance::default()));
        assert_eq!(
            Appearance::from_json(r#"{ "mode": "light", "some_future_key": true }"#),
            Ok(Appearance { mode: Theme::Light, ..Appearance::default() })
        );
        assert_eq!(
            Appearance::from_json(r#"{ "dark_theme": "  ", "accent": "" }"#),
            Ok(Appearance::default())
        );
        // A swatch this version does not ship is kept, and resolves to the
        // theme's own accent rather than to an error.
        let future = Appearance::from_json(r#"{ "accent": "ultraviolet" }"#).expect("loads");
        assert_eq!(future.accent, Accent::Swatch("ultraviolet".into()));
        assert_eq!(future.accent.colour(true), None);
    }

    #[test]
    fn a_file_that_cannot_be_trusted_is_refused_with_a_reason() {
        assert!(Appearance::from_json("not json").is_err());
        assert!(Appearance::from_json(r#"{ "mode": "sepia" }"#).is_err());
        let wrong = Appearance::from_json(r#"{ "schema": "superbackup.appearance/9" }"#);
        assert!(wrong.expect_err("a future schema").contains("superbackup.appearance/1"));
        let bad = Appearance::from_json(r##"{ "accent": "#12" }"##).expect_err("half a colour");
        assert!(bad.contains("the accent") && bad.contains("exactly six"), "{bad}");
    }

    // -- old configurations ---------------------------------------------------

    /// The compatibility promise, end to end: a `config.json` written before
    /// any of this existed still loads in the core model, and its `theme`
    /// becomes the mode with the default theme of each kind.
    #[test]
    fn an_old_configs_theme_setting_still_loads_and_becomes_the_mode() {
        use superbackup_core::model::Settings;
        for (written, mode) in
            [("dark", Theme::Dark), ("light", Theme::Light), ("system", Theme::System)]
        {
            // The core model is untouched: the old document deserialises as it
            // always did, and serialises the same word back.
            let settings: Settings =
                serde_json::from_str(&format!(r#"{{ "theme": "{written}" }}"#)).expect("loads");
            assert_eq!(settings.theme, mode);
            let back = serde_json::to_value(&settings).expect("serialises");
            assert_eq!(back["theme"], written);

            // And a config directory holding only that file opens with it.
            let scratch = Scratch::new("legacy");
            scratch.write(
                "config.json",
                &format!(
                    r#"{{ "schema_version": 1, "machine": {{}}, "settings": {{ "theme": "{written}", "auto_lock_minutes": 30 }} }}"#
                ),
            );
            let loaded = load(&scratch.0);
            assert_eq!(loaded.origin, Origin::Legacy);
            assert_eq!(loaded.problem, None);
            assert_eq!(loaded.appearance, Appearance::from_legacy(mode));
            assert_eq!(loaded.appearance.dark_theme, "graphite");
            assert_eq!(loaded.appearance.light_theme, "paper");
            assert_eq!(loaded.appearance.accent, Accent::ThemeDefault);
        }
    }

    #[test]
    fn old_dark_is_graphite_old_light_is_paper_and_old_system_follows_the_os() {
        let library = Library::built_in_only();
        let dark = Appearance::from_legacy(Theme::Dark);
        assert_eq!(dark.resolve(&library, false).theme_id, "graphite");
        assert_eq!(dark.resolve(&library, false).tokens, Tokens::dark());
        let light = Appearance::from_legacy(Theme::Light);
        assert_eq!(light.resolve(&library, true).theme_id, "paper");
        assert_eq!(light.resolve(&library, true).tokens, Tokens::light());
        let system = Appearance::from_legacy(Theme::System);
        assert_eq!(system.resolve(&library, true).theme_id, "graphite");
        assert_eq!(system.resolve(&library, false).theme_id, "paper");
    }

    #[test]
    fn a_first_run_has_neither_file_and_gets_the_defaults() {
        let scratch = Scratch::new("first-run");
        let loaded = load(&scratch.0);
        assert_eq!(loaded.origin, Origin::Default);
        assert_eq!(loaded.appearance, Appearance::default());
        assert_eq!(loaded.problem, None);
        // Reading must not create anything.
        assert_eq!(std::fs::read_dir(&scratch.0).expect("scratch").count(), 0);
    }

    #[test]
    fn a_config_that_cannot_be_read_as_json_is_simply_no_legacy_setting() {
        for contents in ["", "{", r#"{ "settings": 4 }"#, r#"{ "settings": { "theme": "sepia" } }"#]
        {
            let scratch = Scratch::new("odd-config");
            scratch.write("config.json", contents);
            assert_eq!(load(&scratch.0).origin, Origin::Default, "{contents:?}");
        }
    }

    /// The round trip the file exists for: saved, read back the same, and from
    /// then on the old setting is not consulted at all.
    #[test]
    fn a_saved_preference_reads_back_and_outranks_the_old_setting() {
        let scratch = Scratch::new("round-trip");
        scratch.write("config.json", r#"{ "settings": { "theme": "light" } }"#);
        let chosen = Appearance {
            mode: Theme::Dark,
            dark_theme: "umber".into(),
            light_theme: "sand".into(),
            accent: Accent::Custom(parse_hex("#45B8AC").expect("teal")),
        };
        save(&scratch.0, &chosen).expect("saved");

        let loaded = load(&scratch.0);
        assert_eq!(loaded.origin, Origin::File);
        assert_eq!(loaded.appearance, chosen);
        // `config.json` was not touched by any of it.
        assert_eq!(scratch.read("config.json"), r#"{ "settings": { "theme": "light" } }"#);
        // And the atomic write left only the file itself.
        let mut names: Vec<String> = std::fs::read_dir(&scratch.0)
            .expect("scratch")
            .map(|e| e.expect("an entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["appearance.json", "config.json"]);
    }

    #[test]
    fn a_damaged_preference_file_is_reported_and_the_window_still_gets_a_theme() {
        let scratch = Scratch::new("damaged");
        scratch.write("config.json", r#"{ "settings": { "theme": "dark" } }"#);
        scratch.write(FILE_NAME, "{ \"mode\": ");
        let loaded = load(&scratch.0);
        // Falls back to what the installation had before, not to nothing.
        assert_eq!(loaded.origin, Origin::Legacy);
        assert_eq!(loaded.appearance.mode, Theme::Dark);
        let problem = loaded.problem.expect("the damage is reported");
        assert!(problem.contains("appearance.json"), "{problem}");
        // The bad file is left alone until the user chooses something.
        assert_eq!(scratch.read(FILE_NAME), "{ \"mode\": ");

        scratch.write(FILE_NAME, &"x".repeat(MAX_FILE_BYTES as usize + 1));
        assert!(load(&scratch.0).problem.expect("too large").contains("bytes"));
    }

    // -- resolution -----------------------------------------------------------

    #[test]
    fn the_mode_picks_which_of_the_two_chosen_themes_is_in_force() {
        let library = Library::built_in_only();
        let a = Appearance {
            mode: Theme::System,
            dark_theme: "plum".into(),
            light_theme: "sage".into(),
            accent: Accent::ThemeDefault,
        };
        assert_eq!(a.resolve(&library, true).theme_id, "plum");
        assert_eq!(a.resolve(&library, false).theme_id, "sage");
        let forced = Appearance { mode: Theme::Light, ..a.clone() };
        assert_eq!(forced.resolve(&library, true).theme_id, "sage");
        let forced = Appearance { mode: Theme::Dark, ..a };
        assert_eq!(forced.resolve(&library, false).theme_id, "plum");
    }

    #[test]
    fn a_choice_that_no_longer_resolves_falls_back_to_the_default_of_its_kind() {
        let library = Library::built_in_only();
        let a = Appearance {
            mode: Theme::System,
            dark_theme: "a-theme-i-deleted".into(),
            // A dark theme in the light slot: hand-edited, or a custom theme
            // whose kind was flipped after it was chosen.
            light_theme: "carbon".into(),
            accent: Accent::ThemeDefault,
        };
        let dark = a.resolve(&library, true);
        assert_eq!((dark.theme_id.as_str(), dark.fell_back), ("graphite", true));
        let light = a.resolve(&library, false);
        assert_eq!((light.theme_id.as_str(), light.fell_back), ("paper", true));
        assert!(!light.dark, "the light slot never shows a dark theme");
        assert!(!Appearance::default().resolve(&library, true).fell_back);
    }

    #[test]
    fn a_swatch_uses_its_dark_value_on_dark_themes_and_its_light_value_on_light() {
        let library = Library::built_in_only();
        let a = Appearance { accent: Accent::Swatch("teal".into()), ..Appearance::default() };
        let teal = themes::built_in().accent("teal").expect("teal ships").clone();
        assert_eq!(a.resolve(&library, true).tokens.accent, teal.dark);
        assert_eq!(a.resolve(&library, false).tokens.accent, teal.light);
        // The override replaces the accent and nothing else.
        assert_eq!(a.resolve(&library, true).tokens.bg_canvas, Tokens::dark().bg_canvas);
        assert_eq!(a.resolve(&library, true).tokens.success, Tokens::dark().success);
    }

    #[test]
    fn a_custom_accent_is_nudged_per_theme_and_the_nudge_is_reported() {
        let library = Library::built_in_only();
        let brown = parse_hex("#7A4A2E").expect("a brown");
        let a = Appearance { accent: Accent::Custom(brown), ..Appearance::default() };
        for system_dark in [true, false] {
            let resolved = a.resolve(&library, system_dark);
            assert_eq!(contrast_failures(&resolved.tokens, false), Vec::new());
            if system_dark {
                // Too dark to read on Graphite: moved, and said so.
                assert_ne!(resolved.tokens.accent, brown);
                assert!(resolved
                    .adjustments
                    .iter()
                    .any(|adj| adj.what == theme::Moved::Accent && adj.from == brown));
            } else {
                // Perfectly readable on Paper: used exactly as picked.
                assert_eq!(resolved.tokens.accent, brown);
            }
        }
    }

    // -- the window's copy ----------------------------------------------------

    #[test]
    fn the_palette_is_derived_when_something_changes_and_not_otherwise() {
        let mut look = Look::unsaved();
        assert!(look.refresh(true).is_some(), "the first call installs a palette");
        for _ in 0..100 {
            assert_eq!(look.refresh(true), None, "an idle frame derives nothing");
        }
        // The OS flips to light while the mode is System.
        let light = look.refresh(false).expect("the OS setting is followed live");
        assert!(!light.dark);
        assert_eq!(look.current().theme_id, "paper");
        assert_eq!(look.refresh(false), None);

        look.set_theme("sand").expect("chosen");
        assert_eq!(look.refresh(false).map(|t| t.bg_canvas), Some(look.current().tokens.bg_canvas));
        assert_eq!(look.current().theme_id, "sand");
        // Choosing the theme for the kind that is *not* showing changes nothing
        // visible, and that is intended: it is for when the mode flips.
        look.set_theme("plum").expect("chosen");
        assert_eq!(look.refresh(false), None);
        assert_eq!(look.refresh(true).map(|t| t.dark), Some(true));
        assert_eq!(look.current().theme_id, "plum");
    }

    #[test]
    fn a_theme_lands_in_the_slot_of_its_own_kind() {
        let mut look = Look::unsaved();
        look.set_theme("sage").expect("a light theme");
        look.set_theme("carbon").expect("a dark theme");
        assert_eq!(look.prefs.light_theme, "sage");
        assert_eq!(look.prefs.dark_theme, "carbon");
        assert!(look.set_theme("no-such-theme").is_err());
        assert_eq!(look.prefs.dark_theme, "carbon");
    }

    #[test]
    fn a_change_is_written_at_once_and_a_reopened_window_starts_with_it() {
        let scratch = Scratch::new("persist");
        let mut look = Look::open_at(scratch.0.clone());
        assert!(!look.is_explicit());
        assert!(!scratch.0.join(FILE_NAME).exists(), "opening writes nothing");

        look.set_mode(Theme::Light).expect("saved");
        look.set_theme("sand").expect("saved");
        look.set_accent(Accent::Swatch("rose".into())).expect("saved");
        assert!(look.is_explicit());

        let mut reopened = Look::open_at(scratch.0.clone());
        assert!(reopened.is_explicit());
        assert_eq!(reopened.prefs, look.prefs);
        // The very first refresh of the new window is already the saved theme —
        // before any daemon has said anything.
        let first = reopened.refresh(true).expect("the first frame's palette");
        assert!(!first.dark);
        assert_eq!(reopened.current().theme_id, "sand");
        // Rose as Sand shows it: the swatch's light value, moved as far as
        // Sand's warmer surfaces need and no further.
        let rose = themes::built_in().accent("rose").expect("rose ships").light;
        let sand = themes::built_in().theme("sand").expect("sand ships");
        assert_eq!(first, sand.tokens(Some(rose)));
        assert_ne!(first.accent, sand.tokens(None).accent, "the override is in force");
    }

    /// Until the user chooses, the old daemon setting is followed — but only
    /// when it changes, so the default the window holds before the daemon's
    /// first reply cannot undo what was read from `config.json`.
    #[test]
    fn the_old_setting_is_followed_until_the_user_chooses_and_never_after() {
        let scratch = Scratch::new("follow");
        scratch.write("config.json", r#"{ "settings": { "theme": "dark" } }"#);
        let mut look = Look::open_at(scratch.0.clone());
        assert_eq!(look.prefs.mode, Theme::Dark, "read from config.json before any frame");

        // Frames before the daemon replies: the window still holds `System`.
        look.follow_legacy(Theme::System);
        assert_eq!(look.prefs.mode, Theme::Dark, "the placeholder must not win");
        // The reply arrives and agrees.
        look.follow_legacy(Theme::Dark);
        assert_eq!(look.prefs.mode, Theme::Dark);
        // Another client changes the old setting: followed.
        look.follow_legacy(Theme::Light);
        assert_eq!(look.prefs.mode, Theme::Light);
        assert!(!scratch.0.join(FILE_NAME).exists(), "following is not choosing");

        // The user chooses. From here the daemon's value is history.
        look.set_mode(Theme::Dark).expect("saved");
        look.follow_legacy(Theme::System);
        look.follow_legacy(Theme::Light);
        assert_eq!(look.prefs.mode, Theme::Dark);
    }

    #[test]
    fn a_window_with_no_paths_changes_its_look_and_writes_nothing() {
        let mut look = Look::unsaved();
        assert_eq!(look.home(), None);
        look.set_mode(Theme::Light).expect("applies");
        look.set_accent(Accent::Swatch("gold".into())).expect("applies");
        assert!(!look.refresh(true).expect("changed").dark);
        assert_eq!(look.problem, None);
    }

    #[test]
    fn a_failed_save_is_reported_and_the_change_still_applies_here() {
        let scratch = Scratch::new("unwritable");
        // A *file* where the config directory should be: nothing can be
        // created inside it, on any platform, without touching permissions.
        let not_a_dir = scratch.0.join("not-a-directory");
        std::fs::write(&not_a_dir, "in the way").expect("write the obstacle");
        let mut look = Look::open_at(not_a_dir);

        let error = look.set_mode(Theme::Light).expect_err("cannot be saved");
        assert!(error.contains("appearance.json"), "{error}");
        assert_eq!(look.problem.as_deref(), Some(error.as_str()));
        assert_eq!(look.prefs.mode, Theme::Light, "the window still changes");
        assert!(!look.refresh(true).expect("changed").dark);
    }

    #[test]
    fn deleting_the_theme_in_use_puts_the_slot_back_on_its_default() {
        let scratch = Scratch::new("deleted");
        let mut look = Look::open_at(scratch.0.clone());
        let id = look.library.duplicate("plum", "Mine").expect("created");
        look.set_mode(Theme::Dark).expect("saved");
        look.set_theme(&id).expect("saved");
        look.refresh(true);
        assert_eq!(look.current().theme_id, id);

        look.library.delete(&id).expect("deleted");
        look.library_changed();
        assert_eq!(look.prefs.dark_theme, "graphite");
        assert_eq!(look.refresh(true), Some(Tokens::dark()));
        // And the file no longer names a theme that is gone.
        assert_eq!(load(&scratch.0).appearance.dark_theme, "graphite");
    }

    #[test]
    fn a_draft_previews_over_the_chosen_theme_and_cancelling_restores_it_exactly() {
        let mut look = Look::unsaved();
        let before = look.refresh(true).expect("the first palette");
        assert_eq!(before, Tokens::dark());

        let mut draft = themes::graphite();
        draft.id = "draft".into();
        draft.seeds.canvas = parse_hex("#203040").expect("a colour");
        look.set_preview(Some(draft.clone()));
        assert!(look.previewing());
        let shown = look.refresh(true).expect("the draft is shown");
        assert_eq!(shown.bg_canvas, draft.seeds.canvas);
        // Setting the same draft again derives nothing.
        look.set_preview(Some(draft));
        assert_eq!(look.refresh(true), None);

        look.set_preview(None);
        assert_eq!(look.refresh(true), Some(before), "cancel restores exactly");
        // Nothing about the draft reached the preference.
        assert_eq!(look.prefs, Appearance::default());
        assert!(!look.is_explicit());
    }

    #[test]
    fn a_colour_being_dragged_is_shown_at_once_and_written_once() {
        let scratch = Scratch::new("drag");
        let mut look = Look::open_at(scratch.0.clone());
        look.refresh(true);
        for step in 0..30_u8 {
            let colour = Color32::from_rgb(200, 100 + step, 60);
            look.set_accent_live(Accent::Custom(colour));
            look.refresh(true);
            // On screen at once: the palette is the one this colour gives.
            // (Compared with the derivation rather than with the previous
            // step, because two neighbouring colours that both have to be
            // nudged can land on the same readable one.)
            assert_eq!(look.current().tokens, themes::graphite().tokens(Some(colour)), "{step}");
            assert!(!scratch.0.join(FILE_NAME).exists(), "and none of them is on disk");
        }
        look.commit().expect("saved");
        let saved = load(&scratch.0).appearance.accent;
        assert_eq!(saved, Accent::Custom(Color32::from_rgb(200, 129, 60)));
        // Committing again, with nothing new shown, writes nothing.
        std::fs::remove_file(scratch.0.join(FILE_NAME)).expect("removed");
        look.commit().expect("nothing to do");
        assert!(!scratch.0.join(FILE_NAME).exists());
    }

    #[test]
    fn the_service_installations_window_keeps_its_look_out_of_the_machine_wide_root() {
        let scratch = Scratch::new("scope");
        let user = Paths::rooted_at(scratch.0.join("user"), false);
        assert_eq!(home_for(&user), Some(user.config_dir.clone()));

        let service = Paths::rooted_at(scratch.0.join("machine"), true);
        let home = home_for(&service);
        assert_ne!(home, Some(service.config_dir.clone()), "never the service root");
    }
}
