//! The themes themselves: the ten that ship and the eight accent swatches.
//!
//! [`theme`](super::theme) knows how to turn twelve seed colours into a
//! palette. This module knows *which* seeds: it holds the built-in themes,
//! read once from `design/redesign/themes.json`, which is compiled into the
//! binary. That file is the design team's data, not a transcription of it —
//! the same bytes their reference implementation reads — so a seed cannot
//! drift between the document and the program by somebody mistyping a digit.
//!
//! A theme is data, and nothing here paints.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::OnceLock;

use egui::Color32;
use serde::{Deserialize, Serialize};

use super::theme::{self, HexError, Seeds, Tokens, SEED_NAMES};

/// The built-in themes and swatches, as the design team wrote them.
const BUILT_IN_JSON: &str = include_str!("../../../../design/redesign/themes.json");

/// The schema string of the built-in collection.
pub const COLLECTION_SCHEMA: &str = "superbackup.themes/1";
/// The schema string of one theme file (SPEC §4.6).
pub const THEME_SCHEMA: &str = "superbackup.theme/1";

/// The theme used for dark when nothing else is chosen, or when the chosen
/// one no longer exists.
pub const DEFAULT_DARK: &str = "graphite";
/// The same for light.
pub const DEFAULT_LIGHT: &str = "paper";

/// The longest name a theme may have, in characters (SPEC §6.2).
pub const NAME_MAX: usize = 40;

/// One theme: twelve seeds, the two flags that select the derivation rules,
/// and what to call it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeDef {
    /// Stable, lower-case, used in settings and as the file name of a custom
    /// theme. Never shown where the name will do.
    pub id: String,
    pub name: String,
    pub dark: bool,
    /// Raises the contrast thresholds from 4.5 / 3.0 to 7.0 / 4.5.
    pub high_contrast: bool,
    pub description: String,
    /// The theme a custom theme was copied from. `None` for a built-in.
    pub based_on: Option<String>,
    pub seeds: Seeds,
}

impl ThemeDef {
    /// The palette this theme derives to, under an optional accent override.
    ///
    /// Derivation is cheap but not free; the window calls this when the theme
    /// changes and keeps the result. The Appearance screen calls it once per
    /// card when it opens, for the same reason.
    pub fn tokens(&self, accent: Option<Color32>) -> Tokens {
        theme::derive(&self.seeds, self.dark, accent, self.high_contrast)
    }
}

/// One of the eight named accents. Each has a value for dark themes and one
/// for light, because a copper bright enough to read on Graphite is far too
/// pale to read on Paper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccentSwatch {
    pub id: String,
    pub name: String,
    pub dark: Color32,
    pub light: Color32,
}

impl AccentSwatch {
    /// The value to use on a theme of this kind.
    pub fn for_kind(&self, dark: bool) -> Color32 {
        if dark {
            self.dark
        } else {
            self.light
        }
    }
}

/// Everything `themes.json` holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltIns {
    pub themes: Vec<ThemeDef>,
    pub accents: Vec<AccentSwatch>,
}

impl BuiltIns {
    pub fn theme(&self, id: &str) -> Option<&ThemeDef> {
        self.themes.iter().find(|t| t.id == id)
    }

    pub fn accent(&self, id: &str) -> Option<&AccentSwatch> {
        self.accents.iter().find(|a| a.id == id)
    }
}

/// Why a theme could not be read. Written for the person whose file it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeError {
    /// Not JSON at all, or JSON of the wrong shape. Carries the parser's own
    /// account, which names the line and column.
    NotATheme(String),
    WrongSchema(String),
    MissingSeed(&'static str),
    BadSeed {
        seed: &'static str,
        error: HexError,
    },
    NameEmpty,
    NameTooLong(usize),
}

impl std::fmt::Display for ThemeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ThemeError::NotATheme(why) => write!(f, "this is not a theme file: {why}"),
            ThemeError::WrongSchema(found) => write!(
                f,
                "its \"schema\" is \"{found}\", and this version of superbackup reads \"{THEME_SCHEMA}\""
            ),
            ThemeError::MissingSeed(seed) => write!(
                f,
                "the colour \"{seed}\" is missing. A theme needs all twelve: {}",
                SEED_NAMES.join(", ")
            ),
            ThemeError::BadSeed { seed, error } => write!(f, "the colour \"{seed}\": {error}"),
            ThemeError::NameEmpty => write!(f, "the theme has no name"),
            ThemeError::NameTooLong(chars) => write!(
                f,
                "the name is {chars} characters long; the most a theme name can be is {NAME_MAX}"
            ),
        }
    }
}

impl std::error::Error for ThemeError {}

/// One theme as it is written down — an entry of `themes.json`, and the whole
/// of a custom theme's file. Unknown keys are ignored, so a file written by a
/// newer version still opens in an older one.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ThemeEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub id: String,
    pub name: String,
    pub dark: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub high_contrast: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub based_on: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// A map rather than a struct, so that a missing seed is reported by name
    /// and in this program's words instead of serde's.
    pub seeds: BTreeMap<String, String>,
}

impl ThemeEntry {
    /// Check the colours and the name, and produce the theme.
    pub(crate) fn into_def(self) -> Result<ThemeDef, ThemeError> {
        let name = self.name.trim().to_string();
        if name.is_empty() {
            return Err(ThemeError::NameEmpty);
        }
        let chars = name.chars().count();
        if chars > NAME_MAX {
            return Err(ThemeError::NameTooLong(chars));
        }
        let mut colours = [Color32::PLACEHOLDER; Seeds::COUNT];
        for (slot, seed) in colours.iter_mut().zip(SEED_NAMES) {
            let value = self.seeds.get(seed).ok_or(ThemeError::MissingSeed(seed))?;
            *slot = theme::parse_hex(value).map_err(|error| ThemeError::BadSeed { seed, error })?;
        }
        Ok(ThemeDef {
            id: self.id,
            name,
            dark: self.dark,
            high_contrast: self.high_contrast,
            description: self.description.unwrap_or_default(),
            based_on: self.based_on,
            seeds: Seeds::from_array(colours),
        })
    }
}

#[derive(Debug, Deserialize)]
struct AccentEntry {
    id: String,
    name: String,
    dark: String,
    light: String,
}

#[derive(Debug, Deserialize)]
struct Collection {
    schema: String,
    accents: Vec<AccentEntry>,
    themes: Vec<ThemeEntry>,
}

/// Read a collection in the shape of `themes.json`.
fn parse_collection(json: &str) -> Result<BuiltIns, String> {
    let collection: Collection = serde_json::from_str(json).map_err(|e| e.to_string())?;
    if collection.schema != COLLECTION_SCHEMA {
        return Err(format!(
            "schema is \"{}\", expected \"{COLLECTION_SCHEMA}\"",
            collection.schema
        ));
    }
    let mut themes = Vec::new();
    for entry in collection.themes {
        let id = entry.id.clone();
        themes.push(entry.into_def().map_err(|e| format!("theme \"{id}\": {e}"))?);
    }
    let mut accents = Vec::new();
    for entry in collection.accents {
        let colour = |value: &str| {
            theme::parse_hex(value).map_err(|e| format!("accent \"{}\": {e}", entry.id))
        };
        accents.push(AccentSwatch {
            dark: colour(&entry.dark)?,
            light: colour(&entry.light)?,
            id: entry.id,
            name: entry.name,
        });
    }
    Ok(BuiltIns { themes, accents })
}

/// The built-in themes and accents.
///
/// Parsed on first use and kept. The data is compiled in and a test parses it,
/// so the failure branch is unreachable in a build that passed its tests — but
/// a theme list is not worth a panic at start-up, so if it is ever reached the
/// window gets Graphite and Paper from the constants and says so in the log.
pub fn built_in() -> &'static BuiltIns {
    static BUILT_IN: OnceLock<BuiltIns> = OnceLock::new();
    BUILT_IN.get_or_init(|| match parse_collection(BUILT_IN_JSON) {
        Ok(found) => found,
        Err(why) => {
            tracing::error!(%why, "the built-in themes could not be read; using Graphite and Paper");
            BuiltIns { themes: vec![graphite(), paper()], accents: Vec::new() }
        }
    })
}

/// Graphite from the constants, for when nothing else can be had.
pub fn graphite() -> ThemeDef {
    ThemeDef {
        id: DEFAULT_DARK.to_string(),
        name: "Graphite".to_string(),
        dark: true,
        high_contrast: false,
        description: String::new(),
        based_on: None,
        seeds: Seeds::graphite(),
    }
}

/// Paper from the constants.
pub fn paper() -> ThemeDef {
    ThemeDef {
        id: DEFAULT_LIGHT.to_string(),
        name: "Paper".to_string(),
        dark: false,
        high_contrast: false,
        description: String::new(),
        based_on: None,
        seeds: Seeds::paper(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::theme::{contrast_failures, derive_with_report};

    fn collection() -> BuiltIns {
        parse_collection(BUILT_IN_JSON).expect("themes.json parses")
    }

    #[test]
    fn ten_themes_ship_seven_dark_and_three_light() {
        let all = collection();
        assert_eq!(all.themes.len(), 10);
        assert_eq!(all.themes.iter().filter(|t| t.dark).count(), 7);
        assert_eq!(all.themes.iter().filter(|t| !t.dark).count(), 3);
        let ids: Vec<&str> = all.themes.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "graphite", "ash", "carbon", "umber", "plum", "slate", "contrast", "paper", "sand",
                "sage"
            ]
        );
        // Exactly one asks for the higher thresholds.
        let strict: Vec<&str> =
            all.themes.iter().filter(|t| t.high_contrast).map(|t| t.id.as_str()).collect();
        assert_eq!(strict, ["contrast"]);
        for t in &all.themes {
            assert!(!t.description.is_empty(), "{} has no description", t.id);
            assert!(t.based_on.is_none(), "{} is built in and copied from nothing", t.id);
        }
    }

    #[test]
    fn the_defaults_exist_and_are_the_kind_their_name_says() {
        let all = collection();
        assert!(all.theme(DEFAULT_DARK).expect("graphite ships").dark);
        assert!(!all.theme(DEFAULT_LIGHT).expect("paper ships").dark);
        // And the data file agrees with the constants the fallbacks are cut from.
        assert_eq!(all.theme(DEFAULT_DARK).map(|t| t.seeds), Some(graphite().seeds));
        assert_eq!(all.theme(DEFAULT_LIGHT).map(|t| t.seeds), Some(paper().seeds));
        assert_eq!(all.theme(DEFAULT_DARK).map(|t| t.name.as_str()), Some("Graphite"));
        assert_eq!(all.theme(DEFAULT_LIGHT).map(|t| t.name.as_str()), Some("Paper"));
        assert_eq!(all.theme(DEFAULT_DARK).map(|t| t.tokens(None)), Some(Tokens::dark()));
        assert_eq!(all.theme(DEFAULT_LIGHT).map(|t| t.tokens(None)), Some(Tokens::light()));
    }

    #[test]
    fn eight_accents_ship_each_with_a_value_for_either_kind() {
        let all = collection();
        let ids: Vec<&str> = all.accents.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["copper", "gold", "rose", "orchid", "iris", "azure", "teal", "fern"]);
        let copper = all.accent("copper").expect("copper");
        // Copper is Graphite's own accent and Paper's own accent.
        assert_eq!(copper.for_kind(true), Seeds::graphite().accent);
        assert_eq!(copper.for_kind(false), Seeds::paper().accent);
    }

    /// Every theme that ships, alone and under each of the eight accents,
    /// passes every contrast rule — walked through this module's own data and
    /// API rather than the fixture, so it is the shipped file that is tested.
    #[test]
    fn every_shipped_theme_is_readable_under_every_shipped_accent() {
        let all = collection();
        for t in &all.themes {
            let mut accents: Vec<(String, Option<Color32>)> = vec![("its own".into(), None)];
            accents.extend(all.accents.iter().map(|a| (a.id.clone(), Some(a.for_kind(t.dark)))));
            for (accent_name, accent) in accents {
                let failures = contrast_failures(&t.tokens(accent), t.high_contrast);
                assert!(failures.is_empty(), "{} with {accent_name} accent: {failures:?}", t.id);
            }
        }
    }

    /// "Seeds nudged: none" (SPEC §5.1): each shipped theme's own colours are
    /// used exactly as written.
    #[test]
    fn no_shipped_theme_has_a_seed_adjusted() {
        for t in &collection().themes {
            let report = derive_with_report(&t.seeds, t.dark, None, t.high_contrast);
            assert!(report.adjustments.is_empty(), "{}: {:?}", t.id, report.adjustments);
        }
    }

    /// The only blue-leaning theme is the one that says it is. "Blue-leaning"
    /// is the old palette's signature — blue above green above red in the
    /// shell — which is what made a dark gray read as navy. Plum has more blue
    /// than green too, but more red than either: that is purple, and it is
    /// meant.
    #[test]
    fn only_slate_leans_blue() {
        for t in &collection().themes {
            let shell = t.seeds.shell;
            let leans_blue = shell.b() > shell.g() && shell.g() > shell.r();
            assert_eq!(leans_blue, t.id == "slate", "{} has shell {}", t.id, theme::hex(shell));
        }
    }

    #[test]
    fn the_built_in_set_is_parsed_once_and_is_whole() {
        let a = built_in();
        let b = built_in();
        assert!(std::ptr::eq(a, b));
        assert_eq!(a.themes.len(), 10);
        assert_eq!(a.accents.len(), 8);
    }

    #[test]
    fn a_theme_entry_with_a_missing_or_malformed_colour_says_which() {
        let entry = |seeds: serde_json::Value| -> Result<ThemeDef, ThemeError> {
            let entry: ThemeEntry = serde_json::from_value(serde_json::json!({
                "id": "x", "name": "X", "dark": true, "seeds": seeds
            }))
            .expect("the entry has the right shape");
            entry.into_def()
        };
        let mut seeds = serde_json::Map::new();
        for name in SEED_NAMES {
            seeds.insert(name.to_string(), "#123456".into());
        }
        assert!(entry(seeds.clone().into()).is_ok());

        let mut missing = seeds.clone();
        missing.remove("accent");
        let error = entry(missing.into()).expect_err("no accent");
        assert_eq!(error, ThemeError::MissingSeed("accent"));
        assert!(error.to_string().contains("\"accent\" is missing"));

        let mut short = seeds.clone();
        short.insert("warning".into(), "#abc".into());
        let error = entry(short.into()).expect_err("shorthand");
        assert!(matches!(
            error,
            ThemeError::BadSeed { seed: "warning", error: HexError::Shorthand(_) }
        ));
        let said = error.to_string();
        assert!(said.contains("\"warning\"") && said.contains("#AABBCC"), "{said}");
    }

    #[test]
    fn a_theme_name_is_trimmed_and_bounded() {
        let entry = |name: &str| -> Result<ThemeDef, ThemeError> {
            let seeds: BTreeMap<String, String> =
                SEED_NAMES.iter().map(|n| (n.to_string(), "#123456".to_string())).collect();
            ThemeEntry {
                schema: None,
                id: "x".into(),
                name: name.into(),
                dark: false,
                high_contrast: false,
                based_on: None,
                description: None,
                seeds,
            }
            .into_def()
        };
        assert_eq!(entry("  Warm  ").map(|t| t.name), Ok("Warm".to_string()));
        assert_eq!(entry("   ").map(|t| t.name), Err(ThemeError::NameEmpty));
        assert!(entry(&"n".repeat(NAME_MAX)).is_ok());
        assert_eq!(
            entry(&"n".repeat(NAME_MAX + 1)).map(|t| t.name),
            Err(ThemeError::NameTooLong(NAME_MAX + 1))
        );
        // Characters, not bytes: forty of anything is forty.
        assert!(entry(&"å".repeat(NAME_MAX)).is_ok());
    }
}
