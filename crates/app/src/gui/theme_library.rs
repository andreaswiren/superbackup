//! The themes a person made: one JSON file each, in a folder they own.
//!
//! # Where
//!
//! `<config dir>/themes/<id>.json`, where the config directory is the one
//! [`Paths`](superbackup_core::paths::Paths) resolves for this user — on
//! Windows `%APPDATA%\superbackup\…\themes\`, or `<home>/config/themes/` for an
//! installation opened with `--home`. Never the machine-wide service root and
//! never the install directory: a theme is one person's taste, two accounts on
//! one PC must not overwrite each other's, and nothing about a colour scheme
//! should need administrator rights to save. [`super::appearance::home_for`]
//! is what turns a `Paths` into that directory and what refuses the service
//! root.
//!
//! # One file per theme
//!
//! The alternative — one `themes.json` holding all of them — makes every save
//! a rewrite of everybody else's theme, makes sharing one a copy-and-paste out
//! of the middle of a file, and makes a single bad comma lose the lot. A
//! folder of small files has none of those problems, and "send me your theme"
//! is attaching a file. A file has the shape of one entry of the built-in
//! `themes.json`, plus a `schema` line (SPEC §4.6).
//!
//! # A bad file is reported, not obeyed and not fatal
//!
//! The folder belongs to the user, so anything can be in it: a half-edited
//! file, a theme from a newer version, a download that is not a theme at all.
//! [`Library::load`] reads what it can, and lists what it could not under
//! [`Library::broken`] with a reason written for the person who has to fix it.
//! One broken file never costs the others, and never stops the window opening
//! — the worst outcome of a bad theme file is that one theme is missing.
//!
//! Nothing here is trusted further than its colours: a file is bounded in
//! size before it is read, an `id` is never used to build a path until it has
//! been reduced to `a–z 0–9 -`, and every write is
//! [`write_atomic`](superbackup_core::paths::write_atomic), so a crash while
//! saving leaves the old theme or the new one and never half of each.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use serde::ser::{SerializeMap, SerializeStruct};
use serde::{Serialize, Serializer};

use superbackup_core::paths::write_atomic;

use super::theme::{self, ContrastFailure, Seeds, SEED_NAMES};
use super::themes::{self, ThemeDef, ThemeEntry, ThemeError, THEME_SCHEMA};

/// The folder's name under the config directory.
pub const FOLDER: &str = "themes";

/// The largest file that will be read as a theme. A real one is about 600
/// bytes; this is generous enough for a long description and small enough that
/// a mis-dropped video is refused before it is read into memory.
pub const MAX_FILE_BYTES: u64 = 64 * 1024;

/// How many files the folder is read for. Past this the rest are ignored and
/// the library says so: nobody has three hundred themes, and a folder that
/// does is a folder something else has been writing into.
pub const MAX_FILES: usize = 256;

/// The longest id, in characters. Ids become file names.
const ID_MAX: usize = 48;

/// A custom theme, and the file it lives in.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomTheme {
    pub def: ThemeDef,
    pub file: PathBuf,
    /// What still fails contrast *after* derivation has nudged everything it
    /// can. Usually empty. When it is not, the theme is still listed and still
    /// usable — it is the person's theme — and the interface flags it.
    pub contrast: Vec<ContrastFailure>,
}

/// A file in the folder that is not a usable theme, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenFile {
    pub file: PathBuf,
    pub reason: String,
}

/// What went wrong with something the user asked the library to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryError {
    /// This window has nowhere to keep themes (it was not told its paths).
    NoFolder,
    /// The operating system refused. `doing` is what was being attempted, in
    /// words: "reading", "saving".
    Io {
        doing: &'static str,
        path: PathBuf,
        error: String,
    },
    TooLarge {
        path: PathBuf,
        bytes: u64,
    },
    Theme(ThemeError),
    /// A built-in theme cannot be changed or deleted, only copied.
    BuiltIn(String),
    /// No theme has this id.
    Unknown(String),
}

impl std::fmt::Display for LibraryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LibraryError::NoFolder => {
                write!(f, "this window has no themes folder to save into")
            }
            LibraryError::Io { doing, path, error } => {
                write!(f, "{doing} {} failed: {error}", path.display())
            }
            LibraryError::TooLarge { path, bytes } => write!(
                f,
                "{} is {bytes} bytes. A theme file is a few hundred; this is not one",
                path.display()
            ),
            LibraryError::Theme(error) => write!(f, "{error}"),
            LibraryError::BuiltIn(name) => {
                write!(f, "{name} is built in and cannot be changed. Make a copy and edit that")
            }
            LibraryError::Unknown(id) => write!(f, "there is no theme with the id \"{id}\""),
        }
    }
}

impl std::error::Error for LibraryError {}

impl From<ThemeError> for LibraryError {
    fn from(error: ThemeError) -> LibraryError {
        LibraryError::Theme(error)
    }
}

/// The result of bringing a theme file in from somewhere else.
#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    /// The id it has here, which is not always the one in the file.
    pub id: String,
    /// The id the file asked for, when that was taken and it was given
    /// another (`-2`, `-3`, …).
    pub renamed_from: Option<String>,
    /// Pairings that still miss their contrast threshold. An import is never
    /// refused for these — the file is the person's own — but it is flagged.
    pub contrast: Vec<ContrastFailure>,
}

/// The custom themes, and the folder they came from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Library {
    dir: Option<PathBuf>,
    pub custom: Vec<CustomTheme>,
    pub broken: Vec<BrokenFile>,
    /// What the folder looked like when it was last read: each theme file's
    /// name, size and modification time. Comparing this is how the Appearance
    /// screen notices an edit made in another program without re-reading every
    /// file on every frame.
    seen: Vec<(String, u64, Option<std::time::SystemTime>)>,
}

impl Library {
    /// A library with only the built-in themes and nowhere to save others.
    /// What a test window and the screenshot harness get.
    pub fn built_in_only() -> Library {
        Library::default()
    }

    /// Read the folder. A folder that does not exist yet is an empty library,
    /// not an error — it is created by the first save, so a user who never
    /// makes a theme never gets an empty directory for it.
    pub fn load(dir: impl Into<PathBuf>) -> Library {
        let mut library = Library { dir: Some(dir.into()), ..Library::default() };
        library.reload();
        library
    }

    /// The folder custom themes are kept in, when this window has one.
    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Read the folder again, replacing what was known.
    pub fn reload(&mut self) {
        self.custom.clear();
        self.broken.clear();
        self.seen.clear();
        let Some(dir) = self.dir.clone() else {
            return;
        };
        let files = theme_files(&dir);
        self.seen = fingerprint(&files);
        for (index, file) in files.iter().enumerate() {
            if index >= MAX_FILES {
                self.broken.push(BrokenFile {
                    file: dir.clone(),
                    reason: format!(
                        "this folder holds {} theme files; only the first {MAX_FILES} were read",
                        files.len()
                    ),
                });
                break;
            }
            match read_theme(file) {
                Ok(def) => match self.refuse_loaded_id(&def.id) {
                    Some(reason) => self.broken.push(BrokenFile { file: file.clone(), reason }),
                    None => {
                        let contrast = flagged(&def);
                        self.custom.push(CustomTheme { def, file: file.clone(), contrast });
                    }
                },
                Err(error) => {
                    self.broken.push(BrokenFile { file: file.clone(), reason: error.to_string() })
                }
            }
        }
        self.custom.sort_by_key(|a| a.def.name.to_lowercase());
    }

    /// Re-read the folder if anything in it has changed since the last read.
    /// Returns whether it did. Cheap when nothing changed: one directory
    /// listing and a `stat` per theme file, no file contents.
    pub fn reload_if_changed(&mut self) -> bool {
        let Some(dir) = self.dir.as_deref() else {
            return false;
        };
        if fingerprint(&theme_files(dir)) == self.seen {
            return false;
        }
        self.reload();
        true
    }

    /// Why a file found in the folder cannot keep the id it claims, if it
    /// cannot. Hand-dropped files are not silently renamed: settings refer to
    /// themes by id, and an id that changes depending on what else is in the
    /// folder is not an id.
    fn refuse_loaded_id(&self, id: &str) -> Option<String> {
        if id.is_empty() || slug(id) != id {
            return Some(format!(
                "its \"id\" is \"{}\". An id is lower-case letters, digits and hyphens, like \"graphite-warm\"",
                id.chars().take(ID_MAX).collect::<String>()
            ));
        }
        if let Some(built_in) = themes::built_in().theme(id) {
            return Some(format!(
                "its \"id\" is \"{id}\", which is the built-in theme {}. Change the id in the file to something else",
                built_in.name
            ));
        }
        self.custom.iter().find(|c| c.def.id == id).map(|other| {
            format!(
                "its \"id\" is \"{id}\", which {} already uses. Two themes cannot share an id",
                file_name(&other.file)
            )
        })
    }

    /// A theme by id: built-in first, then custom.
    pub fn get(&self, id: &str) -> Option<&ThemeDef> {
        themes::built_in().theme(id).or_else(|| self.custom(id).map(|c| &c.def))
    }

    pub fn custom(&self, id: &str) -> Option<&CustomTheme> {
        self.custom.iter().find(|c| c.def.id == id)
    }

    pub fn is_built_in(id: &str) -> bool {
        themes::built_in().theme(id).is_some()
    }

    /// Every theme of one kind, in the order the Appearance screen lists them:
    /// the built-in ones as shipped, then the user's by name.
    pub fn of_kind(&self, dark: bool) -> Vec<&ThemeDef> {
        themes::built_in()
            .themes
            .iter()
            .chain(self.custom.iter().map(|c| &c.def))
            .filter(|t| t.dark == dark)
            .collect()
    }

    /// Every theme, built-in first.
    pub fn all(&self) -> Vec<&ThemeDef> {
        themes::built_in().themes.iter().chain(self.custom.iter().map(|c| &c.def)).collect()
    }

    /// An id nothing else uses, starting from `wanted`: `warm`, then `warm-2`,
    /// `warm-3`… Checked against the built-in themes, the loaded custom themes
    /// and the files on disk, because a broken file still occupies its name.
    fn free_id(&self, wanted: &str) -> String {
        let base = match slug(wanted) {
            s if s.is_empty() => "theme".to_string(),
            s => s,
        };
        let taken = |id: &str| {
            self.get(id).is_some()
                || self.dir.as_ref().is_some_and(|d| d.join(format!("{id}.json")).exists())
        };
        if !taken(&base) {
            return base;
        }
        (2..)
            .map(|n| format!("{base}-{n}"))
            .find(|id| !taken(id))
            .unwrap_or_else(|| format!("{base}-{}", uuid::Uuid::new_v4().simple()))
    }

    fn folder(&self) -> Result<&Path, LibraryError> {
        self.dir.as_deref().ok_or(LibraryError::NoFolder)
    }

    /// Write a theme into the folder and take it into the list.
    fn store(&mut self, def: ThemeDef) -> Result<(), LibraryError> {
        let file = match self.custom(&def.id) {
            Some(existing) => existing.file.clone(),
            None => self.folder()?.join(format!("{}.json", def.id)),
        };
        write_theme(&file, &def)?;
        let contrast = flagged(&def);
        let entry = CustomTheme { def, file, contrast };
        match self.custom.iter_mut().find(|c| c.def.id == entry.def.id) {
            Some(slot) => *slot = entry,
            None => self.custom.push(entry),
        }
        self.custom.sort_by_key(|a| a.def.name.to_lowercase());
        if let Some(dir) = self.dir.as_deref() {
            self.seen = fingerprint(&theme_files(dir));
        }
        Ok(())
    }

    /// Start a new theme as a copy of an existing one — the only way a theme
    /// is created, because twelve blank colour fields are not a starting
    /// point. Returns the new theme's id.
    pub fn duplicate(&mut self, base_id: &str, name: &str) -> Result<String, LibraryError> {
        self.folder()?;
        let base =
            self.get(base_id).cloned().ok_or_else(|| LibraryError::Unknown(base_id.to_string()))?;
        let name = checked_name(name)?;
        let id = self.free_id(&name);
        self.store(ThemeDef {
            id: id.clone(),
            name,
            description: String::new(),
            based_on: Some(base.id.clone()),
            ..base
        })?;
        Ok(id)
    }

    /// Save a changed theme over itself: its name, its kind, its seeds. The
    /// id and the file stay what they were, so a renamed theme is still the
    /// one the settings point at.
    pub fn save(&mut self, def: &ThemeDef) -> Result<(), LibraryError> {
        if Library::is_built_in(&def.id) {
            return Err(LibraryError::BuiltIn(def.name.clone()));
        }
        if self.custom(&def.id).is_none() {
            return Err(LibraryError::Unknown(def.id.clone()));
        }
        let name = checked_name(&def.name)?;
        self.store(ThemeDef { name, ..def.clone() })
    }

    /// Give a theme another name. See [`Library::save`] for what stays put.
    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), LibraryError> {
        let mut def = self.editable(id)?;
        def.name = name.to_string();
        self.save(&def)
    }

    /// A custom theme by id, cloned for editing, or the reason it cannot be.
    pub fn editable(&self, id: &str) -> Result<ThemeDef, LibraryError> {
        if let Some(built_in) = themes::built_in().theme(id) {
            return Err(LibraryError::BuiltIn(built_in.name.clone()));
        }
        self.custom(id).map(|c| c.def.clone()).ok_or_else(|| LibraryError::Unknown(id.to_string()))
    }

    /// Delete a theme's file. The caller has already asked; this does not.
    pub fn delete(&mut self, id: &str) -> Result<(), LibraryError> {
        self.editable(id)?;
        let Some(position) = self.custom.iter().position(|c| c.def.id == id) else {
            return Err(LibraryError::Unknown(id.to_string()));
        };
        let file = self.custom[position].file.clone();
        match std::fs::remove_file(&file) {
            Ok(()) => {}
            // Already gone is what was asked for.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(LibraryError::Io {
                    doing: "deleting",
                    path: file,
                    error: e.to_string(),
                })
            }
        }
        self.custom.remove(position);
        if let Some(dir) = self.dir.as_deref() {
            self.seen = fingerprint(&theme_files(dir));
        }
        Ok(())
    }

    /// Write a theme to a file somewhere else, in the same form the folder
    /// uses. Works for built-in themes too: exporting Graphite is how somebody
    /// gets a file to start from in a text editor.
    pub fn export(&self, id: &str, to: &Path) -> Result<(), LibraryError> {
        let def = self.get(id).ok_or_else(|| LibraryError::Unknown(id.to_string()))?;
        write_theme(to, def)
    }

    /// Bring a theme file in. Validated exactly as a file in the folder is —
    /// schema, twelve colours, name length — and then *copied* into the
    /// folder under an id nothing else uses; the original is not touched.
    ///
    /// An id that is taken, by a built-in theme or by one of the user's, gets
    /// `-2`, `-3`… rather than a refusal: importing a friend's "Graphite Warm"
    /// when you already have your own is a reasonable thing to do.
    pub fn import(&mut self, from: &Path) -> Result<Imported, LibraryError> {
        self.folder()?;
        let mut def = read_theme(from)?;
        let asked = def.id.clone();
        let wanted = if slug(&asked).is_empty() { def.name.clone() } else { asked.clone() };
        let id = self.free_id(&wanted);
        def.id = id.clone();
        let contrast = flagged(&def);
        self.store(def)?;
        Ok(Imported { renamed_from: (asked != id).then_some(asked), id, contrast })
    }
}

/// What a theme still fails after derivation. See [`CustomTheme::contrast`].
fn flagged(def: &ThemeDef) -> Vec<ContrastFailure> {
    theme::contrast_failures(&def.tokens(None), def.high_contrast)
}

/// A name as it will be stored, or why it cannot be.
fn checked_name(name: &str) -> Result<String, ThemeError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ThemeError::NameEmpty);
    }
    let chars = name.chars().count();
    if chars > themes::NAME_MAX {
        return Err(ThemeError::NameTooLong(chars));
    }
    Ok(name.to_string())
}

/// Reduce anything to an id: lower-case ASCII letters, digits and single
/// hyphens, at most [`ID_MAX`] long. `"Graphite Warm!"` → `graphite-warm`;
/// `"../../etc"` → `etc`. May be empty, when there was nothing to keep.
pub fn slug(value: &str) -> String {
    let mut out = String::new();
    for c in value.chars() {
        if out.len() >= ID_MAX {
            break;
        }
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The theme files in a folder, sorted by name so that the order themes load
/// in — and therefore which of two files claiming one id wins — does not
/// depend on the filesystem. Dot-files are skipped: `write_atomic` leaves its
/// temporary file under a dotted name if it is interrupted, and that is a
/// half-written theme, not a theme.
fn theme_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            let name = file_name(p);
            !name.starts_with('.')
                && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"))
                && p.is_file()
        })
        .collect();
    files.sort();
    files
}

fn fingerprint(files: &[PathBuf]) -> Vec<(String, u64, Option<std::time::SystemTime>)> {
    files
        .iter()
        .map(|f| {
            let meta = std::fs::metadata(f).ok();
            (
                file_name(f),
                meta.as_ref().map(|m| m.len()).unwrap_or(0),
                meta.and_then(|m| m.modified().ok()),
            )
        })
        .collect()
}

/// Read and validate one theme file.
pub fn read_theme(file: &Path) -> Result<ThemeDef, LibraryError> {
    let io = |doing: &'static str, e: std::io::Error| LibraryError::Io {
        doing,
        path: file.to_path_buf(),
        error: e.to_string(),
    };
    let bytes = std::fs::metadata(file).map_err(|e| io("reading", e))?.len();
    if bytes > MAX_FILE_BYTES {
        return Err(LibraryError::TooLarge { path: file.to_path_buf(), bytes });
    }
    let text = std::fs::read_to_string(file).map_err(|e| io("reading", e))?;
    Ok(parse_theme(&text)?)
}

/// Validate the text of a theme file.
pub fn parse_theme(text: &str) -> Result<ThemeDef, ThemeError> {
    // A byte-order mark is what Notepad puts at the top of a file saved as
    // "UTF-8 with BOM", and serde_json calls it an unexpected character.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let entry: ThemeEntry =
        serde_json::from_str(text).map_err(|e| ThemeError::NotATheme(e.to_string()))?;
    // A missing schema is read as this one: an entry lifted straight out of
    // the built-in `themes.json` has none. A *different* schema is refused,
    // because guessing at a future format is how a theme half-loads.
    if let Some(schema) = &entry.schema {
        if schema != THEME_SCHEMA {
            return Err(ThemeError::WrongSchema(schema.chars().take(64).collect()));
        }
    }
    entry.into_def()
}

/// A theme as it is written to disk: the fields in the order a person reading
/// the file expects them, and the seeds in the order the editor lists them
/// rather than the alphabetical order a map would give.
struct ThemeOut<'a>(&'a ThemeDef);

struct SeedsOut<'a>(&'a Seeds);

impl Serialize for SeedsOut<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(Seeds::COUNT))?;
        for (name, colour) in SEED_NAMES.iter().zip(self.0.to_array()) {
            map.serialize_entry(name, &theme::hex(colour))?;
        }
        map.end()
    }
}

impl Serialize for ThemeOut<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let def = self.0;
        let mut out = serializer.serialize_struct("Theme", 8)?;
        out.serialize_field("schema", THEME_SCHEMA)?;
        out.serialize_field("id", &def.id)?;
        out.serialize_field("name", &def.name)?;
        out.serialize_field("dark", &def.dark)?;
        if def.high_contrast {
            out.serialize_field("high_contrast", &true)?;
        }
        if let Some(based_on) = &def.based_on {
            out.serialize_field("based_on", based_on)?;
        }
        if !def.description.is_empty() {
            out.serialize_field("description", &def.description)?;
        }
        out.serialize_field("seeds", &SeedsOut(&def.seeds))?;
        out.end()
    }
}

/// The text of a theme file.
pub fn theme_json(def: &ThemeDef) -> String {
    let mut text = serde_json::to_string_pretty(&ThemeOut(def)).unwrap_or_default();
    text.push('\n');
    text
}

/// Write a theme to a file of the caller's choosing. What the editor's
/// Export uses, so that what is exported is what is on screen rather than
/// what was last saved.
pub fn export_theme(def: &ThemeDef, to: &Path) -> Result<(), LibraryError> {
    write_theme(to, def)
}

fn write_theme(file: &Path, def: &ThemeDef) -> Result<(), LibraryError> {
    write_atomic(file, theme_json(def).as_bytes()).map_err(|e| LibraryError::Io {
        doing: "saving",
        path: file.to_path_buf(),
        error: e.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::theme::{hex, parse_hex};

    /// A folder under the system temporary directory, removed when the test
    /// ends. Tests here never touch the real configuration.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let dir = std::env::temp_dir()
                .join(format!("sb-themes-{tag}-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&dir).expect("create a scratch directory");
            Scratch(dir)
        }
        fn themes(&self) -> PathBuf {
            self.0.join(FOLDER)
        }
        fn write(&self, name: &str, contents: &str) -> PathBuf {
            let dir = self.themes();
            std::fs::create_dir_all(&dir).expect("create the scratch themes folder");
            let path = dir.join(name);
            std::fs::write(&path, contents).expect("write a scratch theme");
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn file_text(id: &str, name: &str) -> String {
        let def = ThemeDef { id: id.into(), name: name.into(), ..themes::graphite() };
        theme_json(&def)
    }

    #[test]
    fn a_folder_that_does_not_exist_is_an_empty_library_and_is_not_created() {
        let scratch = Scratch::new("missing");
        let library = Library::load(scratch.themes());
        assert!(library.custom.is_empty());
        assert!(library.broken.is_empty());
        assert!(!scratch.themes().exists(), "reading must not create the folder");
        // The built-in themes are there regardless.
        assert_eq!(library.all().len(), 10);
        assert_eq!(library.of_kind(true).len(), 7);
        assert_eq!(library.of_kind(false).len(), 3);
    }

    #[test]
    fn a_theme_file_is_written_in_the_documented_shape() {
        let text = file_text("graphite-warm", "Graphite Warm");
        let value: serde_json::Value = serde_json::from_str(&text).expect("valid JSON");
        assert_eq!(value["schema"], "superbackup.theme/1");
        assert_eq!(value["id"], "graphite-warm");
        assert_eq!(value["name"], "Graphite Warm");
        assert_eq!(value["dark"], true);
        assert_eq!(value["seeds"]["accent"], "#E08A5C");
        assert_eq!(value["seeds"].as_object().map(|o| o.len()), Some(12));
        // Keys in reading order, seeds in the editor's order — not alphabetical.
        let at = |needle: &str| text.find(needle).unwrap_or_else(|| panic!("no {needle}"));
        assert!(at("\"schema\"") < at("\"id\""));
        assert!(at("\"id\"") < at("\"name\""));
        assert!(at("\"shell\"") < at("\"canvas\""));
        assert!(at("\"canvas\"") < at("\"accent\""));
        assert!(text.ends_with("}\n"));
        // Flags that are off are not written.
        assert!(!text.contains("high_contrast"));
    }

    #[test]
    fn what_is_written_reads_back_identically() {
        let mut def = ThemeDef {
            id: "mine".into(),
            name: "Mine".into(),
            high_contrast: true,
            description: "Mine, all mine.".into(),
            based_on: Some("contrast".into()),
            ..themes::paper()
        };
        def.seeds.accent = parse_hex("#123ABC").expect("a colour");
        assert_eq!(parse_theme(&theme_json(&def)), Ok(def));
    }

    #[test]
    fn every_built_in_theme_survives_export_and_parse() {
        for def in &themes::built_in().themes {
            assert_eq!(parse_theme(&theme_json(def)).as_ref(), Ok(def), "{}", def.id);
        }
    }

    #[test]
    fn an_entry_copied_out_of_the_built_in_file_loads_without_a_schema_line() {
        let text = r##"{ "id": "copied", "name": "Copied", "dark": true,
            "description": "ignored extras are fine", "some_future_key": [1, 2, 3],
            "seeds": { "shell": "#161616", "canvas": "#1E1E1E", "surface": "#262626",
              "raised": "#2F2F2F", "border": "#383838", "text": "#EDEDED",
              "text_muted": "#9C9C9C", "accent": "#e08a5c", "success": "#5FBF77",
              "warning": "#E2B341", "danger": "#F26D6D", "info": "#56B9B0" } }"##;
        let def = parse_theme(text).expect("loads");
        assert_eq!(def.seeds, Seeds::graphite(), "lower-case hex is the same colour");
        assert!(!def.high_contrast);
    }

    #[test]
    fn a_file_from_a_future_schema_is_refused_by_name() {
        let text = file_text("x", "X").replace("superbackup.theme/1", "superbackup.theme/2");
        let error = parse_theme(&text).expect_err("a newer schema");
        assert_eq!(error, ThemeError::WrongSchema("superbackup.theme/2".into()));
        assert!(error.to_string().contains("superbackup.theme/1"));
    }

    #[test]
    fn a_byte_order_mark_does_not_make_a_theme_unreadable() {
        let text = format!("\u{feff}{}", file_text("bom", "Saved in Notepad"));
        assert_eq!(parse_theme(&text).map(|d| d.name), Ok("Saved in Notepad".to_string()));
    }

    /// The requirement in one test: three files, one of them rubbish, and the
    /// two good ones load while the third is named with its reason.
    #[test]
    fn a_broken_file_is_reported_and_costs_none_of_the_others() {
        let scratch = Scratch::new("broken");
        scratch.write("alpha.json", &file_text("alpha", "Alpha"));
        let bad = scratch.write("broken.json", "{ \"id\": \"broken\", \"name\": ");
        scratch.write("zeta.json", &file_text("zeta", "Zeta"));

        let library = Library::load(scratch.themes());
        let names: Vec<&str> = library.custom.iter().map(|c| c.def.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "Zeta"]);
        assert_eq!(library.broken.len(), 1);
        assert_eq!(library.broken[0].file, bad);
        assert!(
            library.broken[0].reason.starts_with("this is not a theme file:"),
            "{}",
            library.broken[0].reason
        );
        // serde's account names the place, which is what someone fixing it needs.
        assert!(library.broken[0].reason.contains("line 1"), "{}", library.broken[0].reason);
    }

    #[test]
    fn each_kind_of_bad_file_says_what_is_wrong_with_it() {
        let scratch = Scratch::new("reasons");
        scratch.write("a-missing-seed.json", &file_text("a", "A").replace("\"info\"", "\"inf\""));
        scratch.write("b-short-hex.json", &file_text("b", "B").replace("#E08A5C", "#E08"));
        scratch.write("c-long-name.json", &file_text("c", &"n".repeat(41)));
        scratch.write("d-built-in-id.json", &file_text("graphite", "My Graphite"));
        scratch.write("e-bad-id.json", &file_text("../../evil", "Evil"));
        scratch.write("f-not-json.json", "this is a shopping list");
        scratch.write("g-good.json", &file_text("good", "Good"));
        scratch.write("h-same-id.json", &file_text("good", "Good again"));

        let library = Library::load(scratch.themes());
        assert_eq!(library.custom.len(), 1);
        assert_eq!(library.custom[0].def.id, "good");
        let reason = |file: &str| {
            library
                .broken
                .iter()
                .find(|b| file_name(&b.file) == file)
                .unwrap_or_else(|| panic!("{file} was not reported"))
                .reason
                .clone()
        };
        assert!(reason("a-missing-seed.json").contains("\"info\" is missing"));
        assert!(reason("b-short-hex.json").contains("\"accent\""));
        assert!(reason("b-short-hex.json").contains("three-digit shorthand"));
        assert!(reason("c-long-name.json").contains("41 characters"));
        assert!(reason("d-built-in-id.json").contains("built-in theme Graphite"));
        assert!(reason("e-bad-id.json").contains("lower-case letters, digits and hyphens"));
        assert!(reason("f-not-json.json").contains("not a theme file"));
        assert!(reason("h-same-id.json").contains("g-good.json already uses"));
        assert_eq!(library.broken.len(), 7);
    }

    #[test]
    fn things_in_the_folder_that_are_not_theme_files_are_ignored() {
        let scratch = Scratch::new("ignored");
        scratch.write("notes.txt", "remember to pick a nicer green");
        scratch.write(".mine.json.tmp-1234-deadbeef", &file_text("half", "Half written"));
        scratch.write(".hidden.json", &file_text("hidden", "Hidden"));
        std::fs::create_dir_all(scratch.themes().join("folder.json")).expect("a directory");
        scratch.write("REAL.JSON", &file_text("real", "Real"));

        let library = Library::load(scratch.themes());
        assert_eq!(library.custom.len(), 1, "{:?}", library.broken);
        assert_eq!(library.custom[0].def.id, "real");
        assert!(library.broken.is_empty(), "{:?}", library.broken);
    }

    #[test]
    fn a_file_too_large_to_be_a_theme_is_refused_unread() {
        let scratch = Scratch::new("large");
        let big = scratch.write("big.json", &"x".repeat(MAX_FILE_BYTES as usize + 1));
        let error = read_theme(&big).expect_err("too large");
        assert!(
            matches!(error, LibraryError::TooLarge { bytes, .. } if bytes == MAX_FILE_BYTES + 1)
        );
        let library = Library::load(scratch.themes());
        assert_eq!(library.broken.len(), 1);
        assert!(library.broken[0].reason.contains("not one"));
    }

    #[test]
    fn a_theme_is_created_by_copying_one_and_lands_in_its_own_file() {
        let scratch = Scratch::new("create");
        let mut library = Library::load(scratch.themes());
        let id = library.duplicate("graphite", "  Graphite Warm ").expect("created");
        assert_eq!(id, "graphite-warm");

        let file = scratch.themes().join("graphite-warm.json");
        assert!(file.is_file());
        let made = library.custom(&id).expect("listed");
        assert_eq!(made.file, file);
        assert_eq!(made.def.name, "Graphite Warm");
        assert_eq!(made.def.based_on.as_deref(), Some("graphite"));
        assert_eq!(made.def.seeds, Seeds::graphite());
        assert!(made.def.dark);
        assert!(made.contrast.is_empty());

        // And it is really on disk: a fresh read of the folder finds the same.
        assert_eq!(Library::load(scratch.themes()).custom, library.custom);
        // Nothing but the theme is left behind by the atomic write.
        let left: Vec<String> = std::fs::read_dir(scratch.themes())
            .expect("the folder")
            .map(|e| e.expect("an entry").file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, ["graphite-warm.json"]);
    }

    #[test]
    fn two_themes_with_one_name_get_two_ids_and_none_takes_a_built_in_one() {
        let scratch = Scratch::new("ids");
        let mut library = Library::load(scratch.themes());
        assert_eq!(library.duplicate("paper", "Warm").as_deref(), Ok("warm"));
        assert_eq!(library.duplicate("paper", "Warm").as_deref(), Ok("warm-2"));
        assert_eq!(library.duplicate("paper", "warm!").as_deref(), Ok("warm-3"));
        // A theme called Graphite is allowed; the id "graphite" is not available.
        assert_eq!(library.duplicate("ash", "Graphite").as_deref(), Ok("graphite-2"));
        // A name with nothing an id can keep still gets one.
        assert_eq!(library.duplicate("ash", "夜").as_deref(), Ok("theme"));
        assert_eq!(library.custom.len(), 5);
    }

    #[test]
    fn a_new_theme_needs_a_usable_name_and_a_real_base() {
        let scratch = Scratch::new("refuse");
        let mut library = Library::load(scratch.themes());
        assert_eq!(
            library.duplicate("graphite", "   "),
            Err(LibraryError::Theme(ThemeError::NameEmpty))
        );
        assert_eq!(
            library.duplicate("graphite", &"x".repeat(41)),
            Err(LibraryError::Theme(ThemeError::NameTooLong(41)))
        );
        assert_eq!(
            library.duplicate("no-such-theme", "X"),
            Err(LibraryError::Unknown("no-such-theme".into()))
        );
        assert!(!scratch.themes().exists(), "a refused theme must leave nothing behind");
        // And a window with no folder says so rather than pretending.
        assert_eq!(
            Library::built_in_only().duplicate("graphite", "X"),
            Err(LibraryError::NoFolder)
        );
    }

    #[test]
    fn editing_seeds_and_renaming_keep_the_id_and_the_file() {
        let scratch = Scratch::new("edit");
        let mut library = Library::load(scratch.themes());
        let id = library.duplicate("graphite", "Mine").expect("created");
        let file = library.custom(&id).expect("listed").file.clone();

        let mut def = library.editable(&id).expect("editable");
        def.seeds.accent = parse_hex("#45B8AC").expect("teal");
        def.dark = true;
        library.save(&def).expect("saved");
        library.rename(&id, "Mine, in teal").expect("renamed");

        let reread = Library::load(scratch.themes());
        let found = reread.custom(&id).expect("still there under the same id");
        assert_eq!(found.file, file);
        assert_eq!(found.def.name, "Mine, in teal");
        assert_eq!(hex(found.def.seeds.accent), "#45B8AC");
        assert_eq!(reread.custom.len(), 1, "a rename must not leave the old file behind");

        assert_eq!(
            library.rename(&id, ""),
            Err(LibraryError::Theme(ThemeError::NameEmpty)),
            "an empty name is refused and the theme keeps its name"
        );
        assert_eq!(library.custom(&id).map(|c| c.def.name.as_str()), Some("Mine, in teal"));
    }

    #[test]
    fn a_built_in_theme_can_be_copied_and_exported_but_never_changed_or_deleted() {
        let scratch = Scratch::new("builtin");
        let mut library = Library::load(scratch.themes());
        let graphite = themes::built_in().theme("graphite").expect("ships").clone();
        assert_eq!(library.save(&graphite), Err(LibraryError::BuiltIn("Graphite".into())));
        assert_eq!(library.delete("graphite"), Err(LibraryError::BuiltIn("Graphite".into())));
        assert_eq!(library.rename("paper", "Mine"), Err(LibraryError::BuiltIn("Paper".into())));
        assert!(library.save(&graphite).expect_err("refused").to_string().contains("Make a copy"));

        let out = scratch.0.join("exported").join("graphite.json");
        library.export("graphite", &out).expect("exported");
        assert_eq!(read_theme(&out).map(|d| d.seeds), Ok(Seeds::graphite()));
    }

    #[test]
    fn deleting_removes_the_file_and_only_that_file() {
        let scratch = Scratch::new("delete");
        let mut library = Library::load(scratch.themes());
        let keep = library.duplicate("graphite", "Keep").expect("created");
        let drop = library.duplicate("graphite", "Drop").expect("created");
        library.delete(&drop).expect("deleted");

        assert!(library.custom(&drop).is_none());
        assert!(library.custom(&keep).is_some());
        assert!(!scratch.themes().join("drop.json").exists());
        assert!(scratch.themes().join("keep.json").exists());
        assert_eq!(library.delete(&drop), Err(LibraryError::Unknown(drop)));

        // A file somebody already removed by hand is deleted, not an error.
        std::fs::remove_file(scratch.themes().join("keep.json")).expect("removed by hand");
        assert_eq!(library.delete(&keep), Ok(()));
        assert!(library.custom.is_empty());
    }

    #[test]
    fn an_exported_theme_imports_into_another_library_as_the_same_theme() {
        let from = Scratch::new("export");
        let to = Scratch::new("import");
        let mut source = Library::load(from.themes());
        let id = source.duplicate("sage", "Sage, deeper").expect("created");
        let mut def = source.editable(&id).expect("editable");
        def.seeds.shell = parse_hex("#C9D4C5").expect("a colour");
        source.save(&def).expect("saved");

        let sent = from.0.join("sent to a friend.json");
        source.export(&id, &sent).expect("exported");

        let mut target = Library::load(to.themes());
        let imported = target.import(&sent).expect("imported");
        assert_eq!(imported.id, "sage-deeper");
        assert_eq!(imported.renamed_from, None);
        assert_eq!(target.custom(&imported.id).map(|c| &c.def), Some(&def));
        // Copied in, not moved: the file that was sent is still there.
        assert!(sent.is_file());
        assert!(to.themes().join("sage-deeper.json").is_file());
    }

    #[test]
    fn an_imported_theme_whose_id_is_taken_gets_a_suffix_instead_of_a_refusal() {
        let scratch = Scratch::new("collide");
        let mut library = Library::load(scratch.themes());
        let incoming = scratch.0.join("incoming.json");

        // Collides with a built-in theme.
        std::fs::write(&incoming, file_text("graphite", "Their Graphite")).expect("write");
        let first = library.import(&incoming).expect("imported");
        assert_eq!(first.id, "graphite-2");
        assert_eq!(first.renamed_from.as_deref(), Some("graphite"));

        // Collides with the one just imported.
        let second = library.import(&incoming).expect("imported again");
        assert_eq!(second.id, "graphite-3");
        assert_eq!(library.custom.len(), 2);
        assert!(themes::built_in().theme("graphite").is_some(), "the built-in is untouched");

        // An id that is a path is reduced to an id before it is a file name.
        std::fs::write(&incoming, file_text("..\\..\\Startup\\evil", "Evil")).expect("write");
        let third = library.import(&incoming).expect("imported");
        assert_eq!(third.id, "startup-evil");
        assert!(scratch.themes().join("startup-evil.json").is_file());
        assert_eq!(std::fs::read_dir(scratch.themes()).expect("the folder").count(), 3);
    }

    #[test]
    fn an_import_is_validated_like_any_other_theme_file() {
        let scratch = Scratch::new("validate");
        let mut library = Library::load(scratch.themes());
        let incoming = scratch.0.join("incoming.json");
        std::fs::create_dir_all(&scratch.0).expect("scratch");

        std::fs::write(&incoming, "not a theme").expect("write");
        assert!(matches!(
            library.import(&incoming),
            Err(LibraryError::Theme(ThemeError::NotATheme(_)))
        ));
        std::fs::write(&incoming, file_text("x", &"n".repeat(41))).expect("write");
        assert_eq!(
            library.import(&incoming),
            Err(LibraryError::Theme(ThemeError::NameTooLong(41)))
        );
        std::fs::write(&incoming, file_text("x", "X").replace("#E08A5C", "copper")).expect("write");
        assert!(matches!(
            library.import(&incoming),
            Err(LibraryError::Theme(ThemeError::BadSeed { seed: "accent", .. }))
        ));
        assert!(matches!(
            library.import(&scratch.0.join("no such file.json")),
            Err(LibraryError::Io { doing: "reading", .. })
        ));
        assert!(library.custom.is_empty());
        assert!(!scratch.themes().exists(), "a refused import must write nothing");
    }

    /// "An imported theme failing contrast is allowed but flagged."
    #[test]
    fn a_theme_that_cannot_be_made_readable_is_imported_and_flagged() {
        let scratch = Scratch::new("flagged");
        let mut library = Library::load(scratch.themes());
        std::fs::create_dir_all(&scratch.0).expect("scratch");

        // Text the same grey as every surface: nothing derivation does can
        // rescue this, and it is still the person's file.
        let grey = parse_hex("#808080").expect("grey");
        let unreadable = ThemeDef {
            id: "fog".into(),
            name: "Fog".into(),
            seeds: Seeds::from_array([grey; Seeds::COUNT]),
            ..themes::graphite()
        };
        let incoming = scratch.0.join("fog.json");
        std::fs::write(&incoming, theme_json(&unreadable)).expect("write");

        let imported = library.import(&incoming).expect("allowed");
        assert!(!imported.contrast.is_empty(), "and flagged");
        assert!(imported.contrast.iter().any(|f| f.what == "text_primary on bg_surface"));
        assert_eq!(library.custom("fog").map(|c| c.contrast.len()), Some(imported.contrast.len()));
        // The flag survives a restart: it is recomputed on load, not stored.
        let reread = Library::load(scratch.themes());
        assert!(!reread.custom("fog").expect("still there").contrast.is_empty());
    }

    #[test]
    fn a_change_made_in_another_program_is_noticed_without_rereading_every_frame() {
        let scratch = Scratch::new("watch");
        let mut library = Library::load(scratch.themes());
        assert!(!library.reload_if_changed(), "nothing has changed");

        scratch.write("dropped-in.json", &file_text("dropped-in", "Dropped in"));
        assert!(library.reload_if_changed());
        assert_eq!(library.custom.len(), 1);
        assert!(!library.reload_if_changed(), "and now it is up to date again");

        // The library's own writes are not mistaken for somebody else's.
        library.duplicate("paper", "Made here").expect("created");
        assert!(!library.reload_if_changed());

        std::fs::remove_file(scratch.themes().join("dropped-in.json")).expect("removed");
        assert!(library.reload_if_changed());
        assert_eq!(library.custom.len(), 1);
    }

    #[test]
    fn an_id_is_reduced_to_letters_digits_and_single_hyphens() {
        assert_eq!(slug("Graphite Warm!"), "graphite-warm");
        assert_eq!(slug("  --Already--Slugged--  "), "already-slugged");
        assert_eq!(slug("../../etc/passwd"), "etc-passwd");
        assert_eq!(slug("C:\\Windows\\System32"), "c-windows-system32");
        assert_eq!(slug("ÅÄÖ"), "");
        assert_eq!(slug("graphite-warm"), "graphite-warm");
        assert!(slug(&"a".repeat(500)).len() <= 48);
        assert!(!slug(&format!("{}-b", "a".repeat(47))).ends_with('-'));
    }
}
