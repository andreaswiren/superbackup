//! Settings → Appearance, and the theme editor pushed over it
//! (`design/redesign/SPEC.md` §6, mockup frames 8 and 9).
//!
//! The page is five cards — mode, dark theme, light theme, your themes, accent
//! — and every control on it applies at once: there is no Save, because there
//! is nothing here a person would want to review before committing to. The
//! editor is the opposite, a form, because a theme half-way through being
//! recoloured is not something to write to disk on every drag of a picker.
//!
//! # The preview is the window
//!
//! While the editor is open the theme being edited is what the whole window
//! wears ([`Look::set_preview`](crate::gui::appearance::Look::set_preview)).
//! Nothing is saved by that: it replaces the derived palette and touches
//! neither the preference nor any file, so Cancel has nothing to undo — the
//! draft is dropped and the next frame derives the chosen theme again, which
//! is the same arithmetic on the same seeds and so the same colours exactly.
//!
//! # Every miniature is real
//!
//! A theme card's picture is painted from that theme's own derived tokens, the
//! same [`Tokens`] the window would get by choosing it, under the accent
//! currently in force. It is a dozen rectangles, but none of them is a guess
//! at what the theme looks like. The tokens are derived once per theme and
//! kept until the theme or the accent changes; the page does not re-derive ten
//! themes sixty times a second.

use std::collections::HashMap;

use egui::{Align, Color32, CornerRadius, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

use superbackup_core::model::Theme;

use crate::gui::app::App;
use crate::gui::appearance::Accent;
use crate::gui::copy;
use crate::gui::copy_appearance as words;
use crate::gui::icons::Icon;
use crate::gui::nav::{Route, SettingsSection};
use crate::gui::theme::{self, radius, space, Moved, Seeds, Tokens, Type, SEED_NAMES};
use crate::gui::theme_library::{self, Library, LibraryError};
use crate::gui::themes::{self, ThemeDef};
use crate::gui::widgets::{self, Button, ModalSize};

/// A theme card: a 68px miniature over a 28px name strip.
const CARD: Vec2 = Vec2::new(120.0, 96.0);
const CARD_PREVIEW_H: f32 = 68.0;
/// An accent swatch, and the square it is allocated in so its selection ring
/// (2px, at 2px distance) has somewhere to be.
const SWATCH: f32 = 28.0;
const SWATCH_CELL: f32 = 36.0;
/// The editor's left column.
const EDITOR_LEFT: f32 = 470.0;
const SEED_ROW_H: f32 = 36.0;
/// The colour popover: 12px padding around a 224px picker.
const POPOVER_W: f32 = 248.0;
const POPOVER_H: f32 = 262.0;

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct State {
    /// The theme open in the editor, if one is.
    pub editor: Option<Editor>,
    /// The "New theme" dialog.
    pub new_theme: Option<NewTheme>,
    /// The editor's Delete was pressed and is waiting for an answer.
    pub confirm_delete: bool,
    /// Where the user was going when the editor had unsaved changes.
    pub leaving: Option<Route>,
    /// The custom-accent popover: the hex text being typed, while it is open.
    pub accent_picker: Option<String>,
    /// Derived tokens for the theme cards. See the module documentation.
    cards: HashMap<String, CardTokens>,
    /// When the themes folder was last looked at for outside changes.
    folder_checked: Option<std::time::Instant>,
}

struct CardTokens {
    def: ThemeDef,
    accent: Option<Color32>,
    tokens: Tokens,
}

impl State {
    /// The palette a theme would give the window under `accent`.
    fn card_tokens(&mut self, def: &ThemeDef, accent: Option<Color32>) -> Tokens {
        match self.cards.get(&def.id) {
            Some(known) if known.def == *def && known.accent == accent => known.tokens,
            _ => {
                let tokens = def.tokens(accent);
                self.cards.insert(def.id.clone(), CardTokens { def: def.clone(), accent, tokens });
                tokens
            }
        }
    }
}

/// The "New theme" dialog's fields.
pub struct NewTheme {
    /// The id of the theme to copy.
    pub base: String,
    pub name: String,
    /// True until the user types in the name field: while it is, changing the
    /// base renames the copy to match.
    pub name_untouched: bool,
    pub error: Option<String>,
}

impl NewTheme {
    pub fn from(base: &ThemeDef) -> NewTheme {
        NewTheme {
            base: base.id.clone(),
            name: words::new_default_name(&base.name),
            name_untouched: true,
            error: None,
        }
    }
}

/// A theme being edited: what is on disk, what is on screen, and the text in
/// each hex field — which is not always a colour, because it is being typed.
pub struct Editor {
    pub saved: ThemeDef,
    pub draft: ThemeDef,
    pub hex: [String; Seeds::COUNT],
    /// The seed whose colour popover is open.
    pub picker: Option<usize>,
    /// The name and seeds of the theme this one was copied from, when that
    /// theme still exists. What the per-seed reset button restores.
    pub base: Option<(String, Seeds)>,
    /// The file's name, for the line under the name field.
    pub file: String,
    pub name_error: Option<String>,
}

impl Editor {
    pub fn open(library: &Library, id: &str) -> Result<Editor, LibraryError> {
        let saved = library.editable(id)?;
        let file = library
            .custom(id)
            .and_then(|c| c.file.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| format!("{id}.json"));
        let base = saved
            .based_on
            .as_deref()
            .and_then(|base| library.get(base))
            .map(|base| (base.name.clone(), base.seeds));
        Ok(Editor {
            hex: saved.seeds.to_array().map(theme::hex),
            draft: saved.clone(),
            saved,
            picker: None,
            base,
            file,
            name_error: None,
        })
    }

    pub fn dirty(&self) -> bool {
        self.draft != self.saved
    }

    /// Set a seed from a colour: the picker, or a reset.
    pub fn set_seed(&mut self, index: usize, colour: Color32) {
        self.draft.seeds.set(index, colour);
        self.hex[index] = theme::hex(colour);
    }

    /// The hex field of a seed was typed in. Applied when it is a colour;
    /// left alone, and marked, when it is not yet one.
    pub fn typed(&mut self, index: usize) {
        if let Ok(colour) = theme::parse_hex_typed(&self.hex[index]) {
            self.draft.seeds.set(index, colour);
        }
    }

    pub fn hex_is_valid(&self, index: usize) -> bool {
        theme::parse_hex_typed(&self.hex[index]).is_ok()
    }

    /// Put a seed back to the value in the theme this one was copied from.
    pub fn reset(&mut self, index: usize) {
        if let Some(base) = self.base.as_ref().map(|(_, seeds)| *seeds) {
            self.set_seed(index, base.get(index));
        }
    }

    pub fn can_reset(&self, index: usize) -> bool {
        self.base.as_ref().is_some_and(|(_, base)| base.get(index) != self.draft.seeds.get(index))
    }
}

/// What the Appearance page was asked to do this frame. Collected while the
/// page is drawn and carried out afterwards, so drawing borrows the app once.
enum Act {
    Mode(Theme),
    Pick(String),
    Accent(Accent),
    AccentLive(Color32),
    AccentCommit,
    ToggleAccentPicker,
    CloseAccentPicker,
    New(String),
    Edit(String),
    Import,
    OpenFolder,
}

/// The same for the editor's header buttons.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditorAct {
    Save,
    Cancel,
    Delete,
    Import,
    Export,
}

// ---------------------------------------------------------------------------
// The Appearance page
// ---------------------------------------------------------------------------

impl App {
    pub(crate) fn settings_appearance(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        self.watch_themes_folder(ui.ctx());
        let act = std::cell::RefCell::new(None::<Act>);

        ui.spacing_mut().item_spacing.y = space::L;

        if let Some(problem) = self.look.problem.clone() {
            widgets::banner(ui, widgets::BannerKind::Warning, &problem, None, |_| {});
        }

        let system_dark = self.look.system_dark();
        let dark_now = self.look.is_dark();
        let accent = self.look.prefs.accent.clone();

        // 1. Mode.
        let mode = self.look.prefs.mode;
        settings_card(
            ui,
            Mark::Icon(Icon::Eye),
            words::MODE,
            &words::mode_body(mode, system_dark),
            |ui| {
                let mut index = match mode {
                    Theme::Light => 0,
                    Theme::Dark => 1,
                    Theme::System => 2,
                };
                let before = index;
                widgets::segmented(
                    ui,
                    &mut index,
                    &[words::MODE_LIGHT, words::MODE_DARK, words::MODE_SYSTEM],
                );
                if index != before {
                    *act.borrow_mut() = Some(Act::Mode(match index {
                        0 => Theme::Light,
                        1 => Theme::Dark,
                        _ => Theme::System,
                    }));
                }
            },
            |_| {},
        );

        // 2 and 3. The theme for each kind.
        for dark in [true, false] {
            let (title, body, mark) = if dark {
                (words::DARK_THEME, words::dark_theme_body(), Mark::Dark)
            } else {
                (words::LIGHT_THEME, words::light_theme_body(), Mark::Light)
            };
            let chosen = self.look.prefs.theme_of_kind(&self.look.library, dark);
            let chosen_id = chosen.0.id.clone();
            let fell_back = chosen.1.then(|| words::fell_back(&chosen.0.name));
            let defs: Vec<ThemeDef> =
                self.look.library.of_kind(dark).into_iter().cloned().collect();
            let override_colour = accent.colour(dark);
            let cards: Vec<(ThemeDef, Tokens, usize)> = defs
                .into_iter()
                .map(|def| {
                    let tokens = self.screens.appearance.card_tokens(&def, override_colour);
                    let flagged =
                        self.look.library.custom(&def.id).map(|c| c.contrast.len()).unwrap_or(0);
                    (def, tokens, flagged)
                })
                .collect();
            settings_card(
                ui,
                mark,
                title,
                &body,
                |ui| {
                    if dark == dark_now {
                        widgets::badge(ui, t.info, Some(Icon::Circle), words::IN_USE_NOW);
                    }
                },
                |ui| {
                    if let Some(note) = &fell_back {
                        widgets::text(ui, note, Type::Small, t.warning.tint_text);
                        ui.add_space(space::S);
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                        for (def, tokens, flagged) in &cards {
                            let selected = def.id == chosen_id;
                            let response = theme_card(ui, def, tokens, selected, None, *flagged);
                            if response.clicked() && !selected {
                                *act.borrow_mut() = Some(Act::Pick(def.id.clone()));
                            }
                            let built_in = Library::is_built_in(&def.id);
                            response.context_menu(|ui| {
                                ui.set_min_width(190.0);
                                if built_in {
                                    if widgets::menu_item(ui, words::MAKE_A_COPY, true) {
                                        *act.borrow_mut() = Some(Act::New(def.id.clone()));
                                    }
                                } else if widgets::menu_item(ui, words::EDIT, true) {
                                    *act.borrow_mut() = Some(Act::Edit(def.id.clone()));
                                }
                            });
                        }
                    });
                },
            );
        }

        // 4. Your themes.
        let has_folder = self.look.library.dir().is_some();
        let custom: Vec<(ThemeDef, Tokens, usize)> = self
            .look
            .library
            .custom
            .iter()
            .map(|c| (c.def.clone(), c.contrast.len()))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|(def, flagged)| {
                let tokens = self.screens.appearance.card_tokens(&def, accent.colour(def.dark));
                (def, tokens, flagged)
            })
            .collect();
        let broken = self.look.library.broken.clone();
        let in_use = self.look.current().theme_id.clone();
        settings_card(
            ui,
            Mark::Icon(Icon::Pencil),
            words::YOUR_THEMES,
            if has_folder { words::YOUR_THEMES_BODY } else { words::YOUR_THEMES_UNAVAILABLE },
            |ui| {
                ui.spacing_mut().item_spacing.x = space::M;
                if Button::ghost(words::OPEN_FOLDER)
                    .icon(Icon::FolderOpen)
                    .compact()
                    .enabled(has_folder)
                    .show(ui)
                    .clicked()
                {
                    *act.borrow_mut() = Some(Act::OpenFolder);
                }
                if Button::secondary(words::IMPORT_FILE)
                    .icon(Icon::Download)
                    .compact()
                    .enabled(has_folder)
                    .show(ui)
                    .clicked()
                {
                    *act.borrow_mut() = Some(Act::Import);
                }
            },
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                    for (def, tokens, flagged) in &custom {
                        let response =
                            theme_card(ui, def, tokens, def.id == in_use, Some(def.dark), *flagged);
                        if response.on_hover_text(words::EDIT).clicked() {
                            *act.borrow_mut() = Some(Act::Edit(def.id.clone()));
                        }
                    }
                    if new_theme_tile(ui, has_folder).clicked() {
                        *act.borrow_mut() = Some(Act::New(in_use.clone()));
                    }
                });
                for file in &broken {
                    ui.add_space(space::S);
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        Icon::XOctagon.paint(ui.painter(), rect, t.danger.mark);
                        let name = file
                            .file
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        widgets::paragraph_at(
                            ui,
                            words::broken_row(&name, &file.reason),
                            Type::Small,
                            t.danger.tint_text,
                            ui.available_width(),
                        );
                    });
                }
            },
        );

        // 5. Accent.
        let current = self.look.current().clone();
        let own_accent = self
            .look
            .library
            .get(&current.theme_id)
            .map(|def| self.screens.appearance.card_tokens_own(def))
            .unwrap_or(current.tokens.accent);
        let picker_open = self.screens.appearance.accent_picker.is_some();
        let mut custom_anchor: Option<Rect> = None;
        settings_card(
            ui,
            Mark::Icon(Icon::Sparkles),
            words::ACCENT,
            words::ACCENT_BODY,
            |_| {},
            |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let default_selected = accent == Accent::ThemeDefault;
                    if swatch(
                        ui,
                        SwatchKind::ThemeDefault(own_accent),
                        default_selected,
                        words::ACCENT_THEME_DEFAULT,
                    )
                    .clicked()
                    {
                        *act.borrow_mut() = Some(Act::Accent(Accent::ThemeDefault));
                    }
                    for entry in &themes::built_in().accents {
                        let selected = accent == Accent::Swatch(entry.id.clone());
                        let colour = entry.for_kind(current.dark);
                        if swatch(ui, SwatchKind::Solid(colour), selected, &entry.name).clicked() {
                            *act.borrow_mut() = Some(Act::Accent(Accent::Swatch(entry.id.clone())));
                        }
                    }
                    let custom_colour = match &accent {
                        Accent::Custom(colour) => Some(*colour),
                        _ => None,
                    };
                    let response = swatch(
                        ui,
                        SwatchKind::Custom(custom_colour),
                        custom_colour.is_some(),
                        words::ACCENT_PICK,
                    );
                    custom_anchor = Some(response.rect);
                    if response.clicked() {
                        *act.borrow_mut() = Some(Act::ToggleAccentPicker);
                    }
                    ui.add_space(space::L);
                    let label = match &accent {
                        Accent::ThemeDefault => {
                            words::accent_theme_default(&accent_name(own_accent, current.dark))
                        }
                        Accent::Swatch(id) => themes::built_in()
                            .accent(id)
                            .map(|a| a.name.clone())
                            .unwrap_or_else(|| id.clone()),
                        Accent::Custom(colour) => words::accent_custom(&theme::hex(*colour)),
                    };
                    widgets::text(ui, label, Type::Small, t.text_secondary);
                });
                // A custom colour that had to be moved to stay readable here.
                if let Accent::Custom(picked) = &accent {
                    if current.tokens.accent != *picked {
                        ui.add_space(space::S);
                        widgets::text(
                            ui,
                            words::accent_adjusted(
                                &theme::hex(*picked),
                                &theme::hex(current.tokens.accent),
                            ),
                            Type::Small,
                            t.text_muted,
                        );
                    }
                }
            },
        );

        if picker_open {
            if let Some(anchor) = custom_anchor {
                let mut colour = match &accent {
                    Accent::Custom(colour) => *colour,
                    _ => current.tokens.accent,
                };
                let mut text = self.screens.appearance.accent_picker.clone().unwrap_or_default();
                let note = words::on_buttons(
                    current.tokens.text_oncolor != theme::WHITE,
                    theme::contrast(current.tokens.text_oncolor, current.tokens.accent_fill),
                );
                let out = colour_popover(
                    ui.ctx(),
                    egui::Id::new("appearance-accent-popover"),
                    anchor,
                    &mut colour,
                    &mut text,
                    Some(&note),
                );
                self.screens.appearance.accent_picker = Some(text);
                if out.changed {
                    *act.borrow_mut() = Some(Act::AccentLive(colour));
                } else if out.close {
                    *act.borrow_mut() = Some(Act::CloseAccentPicker);
                } else if !ui.ctx().input(|i| i.pointer.any_down()) {
                    act.borrow_mut().get_or_insert(Act::AccentCommit);
                }
            }
        }

        if let Some(act) = act.into_inner() {
            self.appearance_act(act);
        }
    }

    /// Re-read the themes folder when something outside the window changed
    /// it. Only while this page is on screen, and at most once a second.
    fn watch_themes_folder(&mut self, ctx: &egui::Context) {
        const EVERY: std::time::Duration = std::time::Duration::from_secs(1);
        if self.look.library.dir().is_none() {
            return;
        }
        let now = std::time::Instant::now();
        let due = self
            .screens
            .appearance
            .folder_checked
            .is_none_or(|last| now.duration_since(last) >= EVERY);
        if due {
            self.screens.appearance.folder_checked = Some(now);
            self.look.reload_library_if_changed();
        }
        ctx.request_repaint_after(EVERY * 2);
    }

    fn appearance_act(&mut self, act: Act) {
        let outcome = match act {
            Act::Mode(mode) => self.look.set_mode(mode),
            Act::Pick(id) => self.look.set_theme(&id),
            Act::Accent(accent) => {
                self.screens.appearance.accent_picker = None;
                self.look.set_accent(accent)
            }
            Act::AccentLive(colour) => {
                self.look.set_accent_live(Accent::Custom(colour));
                Ok(())
            }
            Act::AccentCommit => self.look.commit(),
            Act::ToggleAccentPicker => {
                let state = &mut self.screens.appearance;
                state.accent_picker = match state.accent_picker {
                    Some(_) => None,
                    None => Some(match &self.look.prefs.accent {
                        Accent::Custom(colour) => theme::hex(*colour),
                        _ => theme::hex(self.look.current().tokens.accent),
                    }),
                };
                self.look.commit()
            }
            Act::CloseAccentPicker => {
                self.screens.appearance.accent_picker = None;
                self.look.commit()
            }
            Act::New(base) => {
                if let Some(base) = self.look.library.get(&base) {
                    self.screens.appearance.new_theme = Some(NewTheme::from(base));
                }
                Ok(())
            }
            Act::Edit(id) => {
                self.open_theme_editor(&id);
                Ok(())
            }
            Act::Import => {
                self.import_theme();
                Ok(())
            }
            Act::OpenFolder => self.open_themes_folder(),
        };
        if let Err(why) = outcome {
            self.toasts.danger(words::failed(words::WHAT_PREFERENCE, &why), String::new());
        }
    }

    fn open_themes_folder(&mut self) -> Result<(), String> {
        let Some(dir) = self.look.library.dir().map(std::path::Path::to_path_buf) else {
            return Ok(());
        };
        // The folder is made by the first save, so it may not exist yet, and
        // "open the folder" on a folder that is not there opens nothing.
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("{}: {e}", dir.display()))
            .and_then(|()| open::that_detached(&dir).map_err(|e| e.to_string()))
            .map_err(|why| {
                self.toasts.danger(words::failed(words::WHAT_FOLDER, &why), String::new());
                String::new()
            })
            .or(Ok(()))
    }

    /// Open a custom theme in the editor and go there.
    pub(crate) fn open_theme_editor(&mut self, id: &str) {
        match Editor::open(&self.look.library, id) {
            Ok(editor) => {
                self.screens.appearance.editor = Some(editor);
                self.screens.appearance.confirm_delete = false;
                self.screens.appearance.leaving = None;
                self.go(Route::ThemeEditor);
            }
            // A built-in theme: offer the copy instead of an error.
            Err(LibraryError::BuiltIn(_)) => {
                if let Some(base) = self.look.library.get(id) {
                    self.screens.appearance.new_theme = Some(NewTheme::from(base));
                }
            }
            Err(error) => {
                self.toasts.danger(words::failed(words::WHAT_CREATE, &error.to_string()), "");
            }
        }
    }

    fn import_theme(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Theme", &["json"])
            .set_title(words::IMPORT_FILE)
            .pick_file()
        else {
            return;
        };
        self.import_theme_from(&path);
    }

    /// Import a theme file and open it in the editor. Separate from the dialog
    /// so that the part with consequences can be tested without one.
    pub(crate) fn import_theme_from(&mut self, path: &std::path::Path) {
        match self.look.library.import(path) {
            Ok(imported) => {
                self.look.library_changed();
                let name = self
                    .look
                    .library
                    .get(&imported.id)
                    .map(|d| d.name.clone())
                    .unwrap_or_else(|| imported.id.clone());
                if !imported.contrast.is_empty() {
                    self.toasts.warning(words::imported_flagged(&name, imported.contrast.len()));
                } else if imported.renamed_from.is_some() {
                    self.toasts.info(words::imported_renamed(&name, &imported.id));
                } else {
                    self.toasts.success(words::imported(&name));
                }
                self.open_theme_editor(&imported.id);
            }
            Err(error) => {
                self.toasts.danger(words::failed(words::WHAT_IMPORT, &error.to_string()), "");
            }
        }
    }

    // -----------------------------------------------------------------------
    // The editor
    // -----------------------------------------------------------------------

    /// Keep the editor, the route and the window's preview in step. Called at
    /// the top of every frame, before the palette is resolved.
    ///
    /// Two things happen here rather than in the editor's own drawing code,
    /// because both have to happen on frames where the editor is *not* drawn:
    /// the preview has to stop the moment the window is somewhere else, and
    /// "you have unsaved changes" has to catch every way of leaving — the
    /// sidebar, a keyboard shortcut, the back button, the tray — not only the
    /// editor's own Cancel.
    pub(crate) fn sync_theme_editor(&mut self) {
        let on_editor = matches!(self.nav.current(), Route::ThemeEditor);
        if !on_editor {
            let dirty = self.screens.appearance.editor.as_ref().is_some_and(Editor::dirty);
            if dirty {
                // Put the window back on the editor and ask, once.
                let wanted = self.nav.current().clone();
                self.nav.go(Route::ThemeEditor);
                self.screens.appearance.leaving = Some(wanted);
            } else {
                self.screens.appearance.editor = None;
                self.screens.appearance.confirm_delete = false;
            }
        }
        let preview = match (&self.screens.appearance.editor, self.nav.current()) {
            (Some(editor), Route::ThemeEditor) => Some(editor.draft.clone()),
            _ => None,
        };
        self.look.set_preview(preview);
    }

    /// The editor's header buttons, right to left.
    pub(crate) fn theme_editor_actions(&mut self, ui: &mut Ui) {
        let Some(editor) = &self.screens.appearance.editor else {
            return;
        };
        let name_ok = !editor.draft.name.trim().is_empty();
        let mut act = None;
        if Button::primary(words::SAVE)
            .icon(Icon::Check)
            .blocked_when(!name_ok, words::NAME_NEEDED)
            .show(ui)
            .clicked()
        {
            act = Some(EditorAct::Save);
        }
        if Button::secondary(words::CANCEL).show(ui).clicked() {
            act = Some(EditorAct::Cancel);
        }
        widgets::vertical_rule(ui, 18.0);
        if Button::ghost(words::EXPORT).icon(Icon::Download).show(ui).clicked() {
            act = Some(EditorAct::Export);
        }
        if Button::ghost(words::IMPORT).icon(Icon::FolderOpen).show(ui).clicked() {
            act = Some(EditorAct::Import);
        }
        if Button::danger_ghost(words::DELETE).icon(Icon::Trash).show(ui).clicked() {
            act = Some(EditorAct::Delete);
        }
        if let Some(act) = act {
            self.theme_editor_act(act);
        }
    }

    pub(crate) fn theme_editor_act(&mut self, act: EditorAct) {
        match act {
            EditorAct::Save => self.save_theme(),
            EditorAct::Cancel => self.close_theme_editor(),
            EditorAct::Delete => self.screens.appearance.confirm_delete = true,
            EditorAct::Import => self.import_theme(),
            EditorAct::Export => {
                let Some(editor) = &self.screens.appearance.editor else {
                    return;
                };
                let draft = editor.draft.clone();
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("Theme", &["json"])
                    .set_file_name(format!("{}.json", draft.id))
                    .set_title(words::EXPORT)
                    .save_file()
                else {
                    return;
                };
                self.export_theme_to(&draft, &path);
            }
        }
    }

    pub(crate) fn export_theme_to(&mut self, draft: &ThemeDef, path: &std::path::Path) {
        match theme_library::export_theme(draft, path) {
            Ok(()) => self.toasts.success(words::exported(&path.display().to_string())),
            Err(error) => {
                self.toasts.danger(words::failed(words::WHAT_EXPORT, &error.to_string()), "");
            }
        }
    }

    /// Write the draft over the theme's file. The editor stays open on the
    /// saved theme, no longer dirty, so the user can go on adjusting.
    pub(crate) fn save_theme(&mut self) {
        let Some(editor) = &mut self.screens.appearance.editor else {
            return;
        };
        match self.look.library.save(&editor.draft) {
            Ok(()) => {
                // The library trims the name; take back what it stored.
                if let Ok(stored) = self.look.library.editable(&editor.draft.id) {
                    editor.draft = stored.clone();
                    editor.saved = stored;
                }
                editor.name_error = None;
                let name = editor.saved.name.clone();
                self.look.library_changed();
                self.toasts.success(words::saved(&name));
            }
            Err(error) => {
                let why = error.to_string();
                if matches!(error, LibraryError::Theme(_)) {
                    editor.name_error = Some(why);
                } else {
                    self.toasts.danger(words::failed(words::WHAT_SAVE, &why), "");
                }
            }
        }
    }

    /// Leave the editor, dropping whatever was not saved. The window goes
    /// back to the chosen theme on the next frame — exactly, because nothing
    /// about the draft was ever anywhere but in the editor.
    pub(crate) fn close_theme_editor(&mut self) {
        self.screens.appearance.editor = None;
        self.screens.appearance.confirm_delete = false;
        self.screens.appearance.leaving = None;
        if matches!(self.nav.current(), Route::ThemeEditor) {
            self.go(Route::Settings(SettingsSection::Appearance));
        }
    }

    pub(crate) fn delete_open_theme(&mut self) {
        let Some(editor) = &self.screens.appearance.editor else {
            return;
        };
        let id = editor.saved.id.clone();
        let name = editor.saved.name.clone();
        match self.look.library.delete(&id) {
            Ok(()) => {
                self.look.library_changed();
                self.toasts.success(words::deleted(&name));
                self.close_theme_editor();
            }
            Err(error) => {
                self.screens.appearance.confirm_delete = false;
                self.toasts.danger(words::failed(words::WHAT_DELETE, &error.to_string()), "");
            }
        }
    }

    pub(crate) fn show_theme_editor(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        if self.screens.appearance.editor.is_none() {
            // Reached with nothing open: a stale route, or the render tests.
            let empty = copy::Empty {
                title: words::EDITOR_GONE,
                body: words::EDITOR_GONE_BODY,
                primary: Some(words::BACK_TO_APPEARANCE),
                secondary: None,
            };
            let (back, _) = widgets::empty_state(ui, Icon::Pencil, &empty, None);
            if back {
                self.go(Route::Settings(SettingsSection::Appearance));
            }
            return;
        }

        let current = self.look.current().clone();
        let mut popover: Option<(usize, Rect)> = None;
        // Two columns when the preview can have the width it needs to look
        // like the window it stands for; otherwise one, with the preview and
        // the readability card under the seeds.
        let wide = ui.available_width() >= EDITOR_LEFT + space::XL + 440.0;
        let left_width = if wide { EDITOR_LEFT } else { ui.available_width().min(620.0) };

        widgets::scroll_area(ui, "theme-editor", |ui| {
            let Some(editor) = &mut self.screens.appearance.editor else {
                return;
            };
            let draw_left = |ui: &mut Ui,
                             editor: &mut Editor,
                             popover: &mut Option<(usize, Rect)>| {
                ui.set_width(left_width);
                ui.horizontal_top(|ui| {
                    let name_width = (left_width - 160.0).max(160.0);
                    let error = editor.name_error.clone();
                    let response = widgets::Field::new()
                        .label(words::NAME)
                        .width(name_width)
                        .char_limit(themes::NAME_MAX)
                        .error(error.as_deref())
                        .show(ui, &mut editor.draft.name);
                    if response.changed() {
                        editor.name_error = None;
                    }
                    ui.add_space(space::L);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = space::S;
                        widgets::text(ui, words::KIND, Type::H3, t.text_primary);
                        let mut index = usize::from(editor.draft.dark);
                        widgets::segmented(ui, &mut index, &[words::KIND_LIGHT, words::KIND_DARK]);
                        editor.draft.dark = index == 1;
                    });
                });
                ui.add_space(space::S);
                widgets::paragraph_at(
                    ui,
                    words::provenance(editor.base.as_ref().map(|(n, _)| n.as_str()), &editor.file),
                    Type::Small,
                    t.text_muted,
                    left_width,
                );
                ui.add_space(space::L);

                widgets::card(ui, |ui| {
                    ui.set_width(left_width - 34.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    widgets::text(ui, words::SEEDS_HEADER, Type::Small, t.text_secondary);
                    ui.add_space(space::M);
                    for index in 0..Seeds::COUNT {
                        if let Some(anchor) = seed_row(ui, editor, index) {
                            *popover = Some((index, anchor));
                        }
                    }
                });
            };

            if wide {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| draw_left(ui, editor, &mut popover));
                    ui.add_space(space::XL);
                    ui.vertical(|ui| {
                        live_preview(ui, &current.tokens);
                        ui.add_space(space::L);
                        readability(ui, &current, editor.draft.high_contrast);
                    });
                });
            } else {
                draw_left(ui, editor, &mut popover);
                ui.add_space(space::L);
                live_preview(ui, &current.tokens);
                ui.add_space(space::L);
                readability(ui, &current, editor.draft.high_contrast);
            }
            ui.add_space(space::XXL);
        });

        // The popover is drawn last and outside the scroll area, so it is not
        // clipped by it and sits above the rows below the one it belongs to.
        if let Some(editor) = &mut self.screens.appearance.editor {
            match (editor.picker, popover) {
                (Some(index), Some((row, anchor))) if index == row => {
                    let mut colour = editor.draft.seeds.get(index);
                    let mut text = editor.hex[index].clone();
                    let note = seed_note(index, &current.tokens);
                    let out = colour_popover(
                        ui.ctx(),
                        egui::Id::new("theme-editor-popover"),
                        anchor,
                        &mut colour,
                        &mut text,
                        Some(&note),
                    );
                    if out.changed {
                        editor.set_seed(index, colour);
                    } else if text != editor.hex[index] {
                        editor.hex[index] = text;
                        editor.typed(index);
                    }
                    if out.close {
                        editor.picker = None;
                    }
                }
                // The row scrolled out of sight: its popover goes with it.
                (Some(_), _) => editor.picker = None,
                _ => {}
            }
        }
    }

    /// The dialogs this screen owns: new theme, delete, and leaving unsaved.
    /// Drawn from the frame rather than from the page, because two of them
    /// have to appear over a page that is not Appearance.
    pub(crate) fn appearance_dialogs(&mut self, ctx: &egui::Context) {
        let t = theme::tokens(ctx);

        // -- new theme ------------------------------------------------------
        if let Some(mut draft) = self.screens.appearance.new_theme.take() {
            let all: Vec<(String, String)> =
                self.look.library.all().iter().map(|d| (d.id.clone(), d.name.clone())).collect();
            let labels: Vec<String> = all.iter().map(|(_, name)| name.clone()).collect();
            let mut selected = all.iter().position(|(id, _)| *id == draft.base).unwrap_or(0);
            let mut create = false;
            let mut cancel = false;
            let (close, ()) = widgets::modal(
                ctx,
                "appearance-new-theme",
                ModalSize::Small,
                words::NEW_TITLE,
                None,
                false,
                |shell| {
                    shell.body(|ui| {
                        ui.spacing_mut().item_spacing.y = space::M;
                        widgets::paragraph_at(
                            ui,
                            words::NEW_BODY,
                            Type::Body,
                            t.text_secondary,
                            ui.available_width(),
                        );
                        ui.add_space(space::S);
                        widgets::text(ui, words::NEW_FROM, Type::H3, t.text_primary);
                        let width = ui.available_width() - 8.0;
                        if widgets::combo(ui, "new-theme-base", &mut selected, &labels, width, true)
                        {
                            if let Some((id, name)) = all.get(selected) {
                                draft.base = id.clone();
                                if draft.name_untouched {
                                    draft.name = words::new_default_name(name);
                                }
                            }
                        }
                        ui.add_space(space::S);
                        let error = draft.error.clone();
                        let response = widgets::Field::new()
                            .label(words::NEW_NAME)
                            .width(width)
                            .char_limit(themes::NAME_MAX)
                            .error(error.as_deref())
                            .show(ui, &mut draft.name);
                        if response.changed() {
                            draft.name_untouched = false;
                            draft.error = None;
                        }
                    });
                    shell.footer(|ui| {
                        create = Button::primary(words::NEW_CREATE)
                            .enabled(!draft.name.trim().is_empty())
                            .show(ui)
                            .clicked();
                        cancel = Button::ghost(words::CANCEL).show(ui).clicked();
                    });
                },
            );
            if create {
                match self.look.library.duplicate(&draft.base, &draft.name) {
                    Ok(id) => {
                        self.look.library_changed();
                        self.open_theme_editor(&id);
                    }
                    Err(error) => {
                        draft.error = Some(error.to_string());
                        self.screens.appearance.new_theme = Some(draft);
                    }
                }
            } else if !(close || cancel) {
                self.screens.appearance.new_theme = Some(draft);
            }
        }

        // -- delete ---------------------------------------------------------
        if self.screens.appearance.confirm_delete {
            let Some(editor) = &self.screens.appearance.editor else {
                self.screens.appearance.confirm_delete = false;
                return;
            };
            let id = editor.saved.id.clone();
            let name = editor.saved.name.clone();
            let dark = editor.saved.dark;
            let chosen =
                if dark { &self.look.prefs.dark_theme } else { &self.look.prefs.light_theme };
            let in_use = *chosen == id;
            let default_name = if dark { "Graphite" } else { "Paper" };
            let mut delete = false;
            let mut cancel = false;
            let (close, ()) = widgets::modal(
                ctx,
                "appearance-delete-theme",
                ModalSize::Small,
                &words::delete_title(&name),
                Some((Icon::AlertTriangle, t.danger.mark)),
                false,
                |shell| {
                    shell.body(|ui| {
                        ui.spacing_mut().item_spacing.y = space::M;
                        let width = ui.available_width();
                        widgets::paragraph_at(
                            ui,
                            words::DELETE_BODY,
                            Type::Body,
                            t.text_secondary,
                            width,
                        );
                        if in_use {
                            widgets::paragraph_at(
                                ui,
                                words::delete_in_use(default_name),
                                Type::Body,
                                t.text_secondary,
                                width,
                            );
                        }
                    });
                    shell.footer(|ui| {
                        delete = Button::danger(words::DELETE_CONFIRM).show(ui).clicked();
                        cancel = Button::ghost(words::CANCEL).show(ui).clicked();
                    });
                },
            );
            if delete {
                self.delete_open_theme();
            } else if close || cancel {
                self.screens.appearance.confirm_delete = false;
            }
        }

        // -- leaving with unsaved changes -----------------------------------
        if let Some(wanted) = self.screens.appearance.leaving.clone() {
            let mut discard = false;
            let mut keep = false;
            let (close, ()) = widgets::modal(
                ctx,
                "appearance-unsaved",
                ModalSize::Small,
                words::UNSAVED_TITLE,
                None,
                false,
                |shell| {
                    shell.body(|ui| {
                        widgets::paragraph_at(
                            ui,
                            words::UNSAVED_BODY,
                            Type::Body,
                            t.text_secondary,
                            ui.available_width(),
                        );
                    });
                    shell.footer(|ui| {
                        keep = Button::primary(words::UNSAVED_KEEP).show(ui).clicked();
                        discard = Button::danger_ghost(words::UNSAVED_DISCARD).show(ui).clicked();
                    });
                },
            );
            if discard {
                self.screens.appearance.editor = None;
                self.screens.appearance.leaving = None;
                self.screens.appearance.confirm_delete = false;
                self.go(wanted);
            } else if keep || close {
                self.screens.appearance.leaving = None;
            }
        }
    }
}

impl State {
    /// A theme's own accent, as the window would show it with no override.
    fn card_tokens_own(&mut self, def: &ThemeDef) -> Color32 {
        // Not cached with the cards: it is one derivation, only on this page,
        // and only when the cache would have missed anyway under an override.
        match self.cards.get(&def.id) {
            Some(known) if known.def == *def && known.accent.is_none() => known.tokens.accent,
            _ => def.tokens(None).accent,
        }
    }
}

/// What to call a theme's own accent: the swatch it matches, or its hex.
fn accent_name(colour: Color32, dark: bool) -> String {
    themes::built_in()
        .accents
        .iter()
        .find(|a| a.for_kind(dark) == colour)
        .map(|a| a.name.clone())
        .unwrap_or_else(|| theme::hex(colour))
}

/// The popover's one line of feedback for the seed being edited.
fn seed_note(index: usize, t: &Tokens) -> String {
    match SEED_NAMES[index] {
        "accent" => words::on_buttons(
            t.text_oncolor != theme::WHITE,
            theme::contrast(t.text_oncolor, t.accent_fill),
        ),
        "text" => words::against_panel(theme::contrast(t.text_primary, t.bg_canvas)),
        "text_muted" => words::against_panel(theme::contrast(t.text_muted, t.bg_canvas)),
        "success" => words::against_panel(theme::contrast(t.success.mark, t.bg_canvas)),
        "warning" => words::against_panel(theme::contrast(t.warning.mark, t.bg_canvas)),
        "danger" => words::against_panel(theme::contrast(t.danger.mark, t.bg_canvas)),
        "info" => words::against_panel(theme::contrast(t.info.mark, t.bg_canvas)),
        _ => words::against_panel(theme::contrast(t.text_primary, t.bg_canvas)),
    }
}

// ---------------------------------------------------------------------------
// Pieces
// ---------------------------------------------------------------------------

/// The glyph at the head of a settings card.
#[derive(Clone, Copy)]
enum Mark {
    Icon(Icon),
    /// A filled disc: the dark kind.
    Dark,
    /// A ring: the light kind.
    Light,
}

impl Mark {
    fn paint(self, ui: &Ui, rect: Rect, colour: Color32) {
        match self {
            Mark::Icon(icon) => icon.paint(ui.painter(), rect, colour),
            Mark::Dark => kind_mark(ui, rect, true, colour),
            Mark::Light => kind_mark(ui, rect, false, colour),
        }
    }
}

/// Which kind a theme is, as a mark that does not depend on colour: a filled
/// disc for dark, a ring for light.
fn kind_mark(ui: &Ui, rect: Rect, dark: bool, colour: Color32) {
    let r = rect.width().min(rect.height()) * 0.36;
    if dark {
        ui.painter().circle_filled(rect.center(), r, colour);
    } else {
        ui.painter().circle_stroke(rect.center(), r - 0.5, Stroke::new(1.5_f32, colour));
    }
}

/// A settings card: glyph, title, one line of explanation, something on the
/// right, and whatever the setting needs underneath.
fn settings_card(
    ui: &mut Ui,
    mark: Mark,
    title: &str,
    body: &str,
    trailing: impl FnOnce(&mut Ui),
    content: impl FnOnce(&mut Ui),
) {
    let t = theme::tokens(ui.ctx());
    egui::Frame::new()
        .fill(t.bg_surface)
        .stroke(Stroke::new(1.0_f32, t.border_subtle))
        .corner_radius(radius::CARD)
        .inner_margin(egui::Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::L;
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 36.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    trailing(ui);
                    ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                        mark.paint(ui, rect.translate(Vec2::new(0.0, 1.0)), t.text_secondary);
                        ui.add_space(space::M);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            widgets::text(ui, title, Type::BodyStrong, t.text_primary);
                            widgets::paragraph_at(
                                ui,
                                body,
                                Type::Small,
                                t.text_secondary,
                                ui.available_width(),
                            );
                        });
                    });
                },
            );
            content(ui);
        });
}

/// One theme, as a card: a live miniature over its name.
///
/// `kind` adds the light/dark mark before the name, for the "Your themes"
/// group where both kinds sit together. `flagged` is how many pairings the
/// theme still fails after derivation.
fn theme_card(
    ui: &mut Ui,
    def: &ThemeDef,
    theirs: &Tokens,
    selected: bool,
    kind: Option<bool>,
    flagged: usize,
) -> egui::Response {
    let t = theme::tokens(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(CARD, Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, radius::PANE, t.bg_raised);
        let preview = Rect::from_min_size(rect.min, Vec2::new(rect.width(), CARD_PREVIEW_H));
        miniature(painter, preview, theirs, CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 });

        let strip = Rect::from_min_max(Pos2::new(rect.left(), preview.bottom()), rect.max);
        let mut x = strip.left() + 8.0;
        if let Some(dark) = kind {
            let mark =
                Rect::from_center_size(Pos2::new(x + 6.0, strip.center().y), Vec2::splat(12.0));
            kind_mark(ui, mark, dark, t.text_muted);
            x += 18.0;
        }
        let mut right = strip.right() - 8.0;
        if selected {
            let check =
                Rect::from_center_size(Pos2::new(right - 7.0, strip.center().y), Vec2::splat(14.0));
            Icon::Check.paint(painter, check, t.accent);
            right -= 18.0;
        }
        if flagged > 0 {
            let warn =
                Rect::from_center_size(Pos2::new(right - 6.0, strip.center().y), Vec2::splat(12.0));
            Icon::AlertTriangle.paint(painter, warn, t.warning.mark);
            right -= 16.0;
        }
        let name = widgets::elide_to_width(ui, &def.name, Type::SmallStrong, right - x, false);
        let galley = widgets::galley(ui, name, Type::SmallStrong, t.text_primary);
        painter.galley(
            Pos2::new(x, strip.center().y - galley.size().y / 2.0),
            galley,
            t.text_primary,
        );

        let stroke = if selected {
            Stroke::new(2.0_f32, t.accent)
        } else if response.hovered() {
            Stroke::new(1.0_f32, theme::alpha(t.border_focus, 0.6))
        } else {
            Stroke::new(1.0_f32, t.border_control)
        };
        painter.rect_stroke(rect, radius::PANE, stroke, StrokeKind::Inside);
        if response.has_focus() {
            widgets::focus_ring(ui, rect, radius::PANE);
        }
    }
    // Arrow keys move between cards and Space or Enter chooses one. Both are
    // egui's own: it moves focus to the nearest focusable widget in the
    // arrow's direction, and turns Space and Enter on a focused widget into
    // a click. A card only has to be focusable, which `Sense::click` makes it.
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, &def.name)
    });
    if flagged > 0 {
        response.on_hover_text(words::hard_to_read(flagged))
    } else {
        response
    }
}

/// The picture on a theme card: the shell, four sidebar rows with one
/// selected, a panel with a title, a card with a progress bar, and a button —
/// each in the token the real thing uses.
pub(crate) fn miniature(painter: &egui::Painter, rect: Rect, m: &Tokens, corners: CornerRadius) {
    let s = rect.width() / CARD.x;
    let at = |x: f32, y: f32, w: f32, h: f32| {
        Rect::from_min_size(rect.min + Vec2::new(x * s, y * s), Vec2::new(w * s, h * s))
    };
    painter.rect_filled(rect, corners, m.bg_rail);

    // Sidebar: four rows, the second selected.
    for row in 0..4 {
        let y = 10.0 + row as f32 * 6.5;
        let colour = if row == 1 { m.rail_selected_marker } else { m.text_muted };
        painter.rect_filled(at(7.0, y, 22.0, 3.0), CornerRadius::same(1), colour);
    }

    // The content panel, running off the bottom edge as the real one does not
    // — the miniature is a corner of the window, not the whole of it.
    let panel = Rect::from_min_max(
        rect.min + Vec2::new(36.0 * s, 7.0 * s),
        Pos2::new(rect.right() - 6.0 * s, rect.bottom()),
    );
    let panel_corners = CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 };
    painter.rect_filled(panel, panel_corners, m.bg_canvas);
    painter.rect_stroke(
        panel,
        panel_corners,
        Stroke::new(1.0_f32, m.border_subtle),
        StrokeKind::Inside,
    );
    painter.rect_filled(at(43.0, 14.0, 32.0, 3.5), CornerRadius::same(1), m.text_primary);

    // A card with a progress bar.
    let card = at(43.0, 24.0, 64.0, 17.0);
    painter.rect_filled(card, CornerRadius::same(3), m.bg_surface);
    painter.rect_stroke(
        card,
        CornerRadius::same(3),
        Stroke::new(1.0_f32, m.border_subtle),
        StrokeKind::Inside,
    );
    painter.rect_filled(at(48.0, 31.0, 40.0, 3.0), CornerRadius::same(1), m.progress_track);
    painter.rect_filled(at(48.0, 31.0, 26.0, 3.0), CornerRadius::same(1), m.progress_fill);

    // The primary button.
    painter.rect_filled(at(83.0, 48.0, 24.0, 10.0), CornerRadius::same(3), m.accent_fill);
}

/// The dashed "New theme…" tile, the same size as a card.
fn new_theme_tile(ui: &mut Ui, enabled: bool) -> egui::Response {
    let t = theme::tokens(ui.ctx());
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(CARD, sense);
    if ui.is_rect_visible(rect) {
        let hovered = enabled && response.hovered();
        let colour = if !enabled {
            t.text_disabled
        } else if hovered {
            t.text_primary
        } else {
            t.text_secondary
        };
        let line = if hovered { t.border_focus } else { t.border_control };
        if hovered {
            ui.painter().rect_filled(rect, radius::PANE, t.bg_surface_hover);
        }
        dashed_rect(ui.painter(), rect.shrink(0.5), 8.0, Stroke::new(1.0_f32, line));
        let icon = Rect::from_center_size(rect.center() - Vec2::new(0.0, 10.0), Vec2::splat(16.0));
        Icon::Plus.paint(ui.painter(), icon, colour);
        let galley = widgets::galley(ui, words::NEW_THEME, Type::SmallStrong, colour);
        ui.painter().galley(
            Pos2::new(rect.center().x - galley.size().x / 2.0, rect.center().y + 6.0),
            galley,
            colour,
        );
        if response.has_focus() {
            widgets::focus_ring(ui, rect, radius::PANE);
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, words::NEW_THEME)
    });
    response
}

/// A rounded rectangle drawn in dashes. egui strokes are solid, so the
/// outline is walked as a polyline and dashed along its length.
fn dashed_rect(painter: &egui::Painter, rect: Rect, r: f32, stroke: Stroke) {
    let mut points = Vec::new();
    let corners = [
        (Pos2::new(rect.right() - r, rect.top() + r), -90.0_f32),
        (Pos2::new(rect.right() - r, rect.bottom() - r), 0.0),
        (Pos2::new(rect.left() + r, rect.bottom() - r), 90.0),
        (Pos2::new(rect.left() + r, rect.top() + r), 180.0),
    ];
    for (centre, start) in corners {
        for step in 0..=6 {
            let angle = (start + 90.0 * step as f32 / 6.0).to_radians();
            points.push(centre + Vec2::new(angle.cos(), angle.sin()) * r);
        }
    }
    if let Some(first) = points.first().copied() {
        points.push(first);
    }
    painter.extend(egui::Shape::dashed_line(&points, stroke, 4.0, 3.0));
}

enum SwatchKind {
    /// "Theme default": half the theme's own accent, half `bg_raised`.
    ThemeDefault(Color32),
    Solid(Color32),
    /// The custom swatch: dashed and empty until a colour has been picked.
    Custom(Option<Color32>),
}

/// One round accent swatch. The selected one has a 2px ring in the text
/// colour, 2px out from its edge.
fn swatch(ui: &mut Ui, kind: SwatchKind, selected: bool, label: &str) -> egui::Response {
    let t = theme::tokens(ui.ctx());
    let (cell, response) = ui.allocate_exact_size(Vec2::splat(SWATCH_CELL), Sense::click());
    if ui.is_rect_visible(cell) {
        let painter = ui.painter();
        let centre = cell.center();
        let r = SWATCH / 2.0;
        match kind {
            SwatchKind::Solid(colour) => {
                painter.circle_filled(centre, r, colour);
            }
            SwatchKind::ThemeDefault(colour) => {
                painter.circle_filled(centre, r, t.bg_raised);
                // The left half, as a fan round the centre.
                let mut half = vec![centre];
                for step in 0..=16 {
                    let angle = (90.0 + 180.0 * step as f32 / 16.0).to_radians();
                    half.push(centre + Vec2::new(angle.cos(), angle.sin()) * r);
                }
                painter.add(egui::Shape::convex_polygon(half, colour, Stroke::NONE));
                painter.circle_stroke(centre, r - 0.5, Stroke::new(1.0_f32, t.border_control));
            }
            SwatchKind::Custom(colour) => {
                if let Some(colour) = colour {
                    painter.circle_filled(centre, r, colour);
                }
                let ring: Vec<Pos2> = (0..=48)
                    .map(|step| {
                        let angle = std::f32::consts::TAU * step as f32 / 48.0;
                        centre + Vec2::new(angle.cos(), angle.sin()) * (r - 0.5)
                    })
                    .collect();
                let line = if response.hovered() { t.border_focus } else { t.border_control };
                painter.extend(egui::Shape::dashed_line(
                    &ring,
                    Stroke::new(1.0_f32, line),
                    3.0,
                    3.0,
                ));
                let glyph = match colour {
                    // Whatever reads on the picked colour.
                    Some(c) if theme::contrast(c, theme::WHITE) >= 3.0 => theme::WHITE,
                    Some(_) => theme::INK,
                    None => t.text_secondary,
                };
                Icon::Plus.paint(painter, Rect::from_center_size(centre, Vec2::splat(14.0)), glyph);
            }
        }
        if selected {
            painter.circle_stroke(centre, r + 3.0, Stroke::new(2.0_f32, t.text_primary));
        } else if response.hovered() {
            painter.circle_stroke(
                centre,
                r + 3.0,
                Stroke::new(1.0_f32, theme::alpha(t.border_focus, 0.6)),
            );
        }
        if response.has_focus() {
            widgets::focus_ring(ui, cell.shrink(1.0), CornerRadius::same(18));
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, label)
    });
    response.on_hover_text(label)
}

/// One row of the seed list. Returns where the row's colour popover should
/// hang, when this is the row it is open for.
fn seed_row(ui: &mut Ui, editor: &mut Editor, index: usize) -> Option<Rect> {
    let t = theme::tokens(ui.ctx());
    let open = editor.picker == Some(index);
    let (row, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), SEED_ROW_H), Sense::hover());
    if open {
        ui.painter().rect_filled(row.expand2(Vec2::new(6.0, 0.0)), radius::CONTROL, t.bg_raised);
    }
    // Five columns at fixed places, so twelve rows line up: swatch, name,
    // purpose (the one that gives way when the window is narrow), hex, reset.
    const SWATCH_W: f32 = 26.0;
    const NAME_W: f32 = 96.0;
    const HEX_W: f32 = 96.0;
    const HEX_PAD: Vec2 = Vec2::new(10.0, 6.0);
    const RESET_W: f32 = 24.0;
    let reset_rect = Rect::from_min_max(Pos2::new(row.right() - RESET_W, row.top()), row.max);
    let hex_outer = Rect::from_center_size(
        Pos2::new(reset_rect.left() - space::S - HEX_W / 2.0 - HEX_PAD.x, row.center().y),
        Vec2::new(HEX_W + 2.0 * HEX_PAD.x, SEED_ROW_H - 6.0),
    );
    let swatch_rect = Rect::from_center_size(
        Pos2::new(row.left() + SWATCH_W / 2.0, row.center().y),
        Vec2::splat(SWATCH_W),
    );
    let name_left = swatch_rect.right() + space::M + 2.0;
    let name_rect = Rect::from_min_max(
        Pos2::new(name_left, row.top()),
        Pos2::new((name_left + NAME_W).min(hex_outer.left() - space::M), row.bottom()),
    );
    let purpose_rect = Rect::from_min_max(
        Pos2::new(name_rect.right() + space::S, row.top()),
        Pos2::new(hex_outer.left() - space::M, row.bottom()),
    );
    let column = |ui: &mut Ui, rect: Rect| {
        ui.new_child(
            egui::UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)),
        )
    };

    // The swatch, which opens the picker.
    let colour = editor.draft.seeds.get(index);
    let swatch_response =
        ui.interact(swatch_rect, ui.id().with(("seed-swatch", index)), Sense::click());
    ui.painter().rect(
        swatch_rect,
        radius::CONTROL,
        colour,
        Stroke::new(1.0_f32, t.border_control),
        StrokeKind::Inside,
    );
    if swatch_response.has_focus() {
        widgets::focus_ring(ui, swatch_rect, radius::CONTROL);
    }
    swatch_response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::ColorButton,
            true,
            format!("{} {}", SEED_NAMES[index], theme::hex(colour)),
        )
    });
    if swatch_response.clicked() {
        editor.picker = if open { None } else { Some(index) };
    }

    widgets::text(&mut column(ui, name_rect), SEED_NAMES[index], Type::MonoSmall, t.text_primary);
    if purpose_rect.width() > 40.0 {
        widgets::elided(
            &mut column(ui, purpose_rect),
            words::seed_purpose(index),
            Type::Small,
            t.text_muted,
            purpose_rect.width(),
            false,
        );
    }

    let mut hex_ui = column(ui, hex_outer);
    let mut reset_ui = column(ui, reset_rect);
    let ui = &mut hex_ui;

    // The hex field. Typed text is applied as soon as it is a colour, and
    // marked — not applied — while it is not.
    let valid = editor.hex_is_valid(index);
    let edit = egui::TextEdit::singleline(&mut editor.hex[index])
        .desired_width(HEX_W)
        .font(Type::MonoSmall.font())
        .text_color(t.text_primary)
        .margin(egui::Margin::symmetric(HEX_PAD.x as i8, HEX_PAD.y as i8))
        .char_limit(7)
        .background_color(t.bg_input);
    let field = ui.add(edit);
    let field_rect = field.rect.expand2(HEX_PAD);
    let border = if !valid {
        Stroke::new(1.0_f32, t.danger.mark)
    } else if open || field.has_focus() {
        Stroke::new(1.0_f32, t.border_focus)
    } else {
        Stroke::new(1.0_f32, t.border_control)
    };
    ui.painter().rect_stroke(field_rect, radius::CONTROL, border, StrokeKind::Inside);
    if field.changed() {
        editor.typed(index);
    }
    if field.lost_focus() && !editor.hex_is_valid(index) {
        // Leaving the field with something that is not a colour puts back
        // the colour the seed actually has, rather than leaving a lie in it.
        editor.hex[index] = theme::hex(editor.draft.seeds.get(index));
    }
    let field = if valid { field } else { field.on_hover_text(words::HEX_INVALID) };
    field.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, SEED_NAMES[index])
    });

    if widgets::icon_button_compact(
        &mut reset_ui,
        Icon::RefreshCw,
        words::RESET_SEED,
        editor.can_reset(index),
    )
    .clicked()
    {
        editor.reset(index);
    }

    open.then_some(field_rect)
}

struct PopoverOut {
    changed: bool,
    close: bool,
}

/// The colour popover: a saturation/value square, a hue slider, the swatch
/// and its hex, and one line about how the colour reads. Positioned under
/// `anchor`, or above it when there is no room below.
fn colour_popover(
    ctx: &egui::Context,
    id: egui::Id,
    anchor: Rect,
    colour: &mut Color32,
    hex: &mut String,
    note: Option<&str>,
) -> PopoverOut {
    let t = theme::tokens(ctx);
    let screen = ctx.screen_rect();
    let mut pos = Pos2::new(anchor.right() - POPOVER_W, anchor.bottom() + 6.0);
    pos.x = pos.x.clamp(screen.left() + 8.0, (screen.right() - POPOVER_W - 8.0).max(8.0));
    if pos.y + POPOVER_H > screen.bottom() - 8.0 {
        pos.y = (anchor.top() - POPOVER_H - 6.0).max(screen.top() + 8.0);
    }

    let mut changed = false;
    // No fade: the popover is a tool, and a half-drawn one over twelve rows of
    // text is harder to read than one that is simply there.
    let area = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .fade_in(false)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(t.bg_raised)
                .stroke(Stroke::new(1.0_f32, t.border_strong))
                .corner_radius(radius::PANEL)
                .shadow(egui::epaint::Shadow {
                    offset: [0, 6],
                    blur: 20,
                    spread: 0,
                    color: theme::shadow(&t, 1),
                })
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    let inner = POPOVER_W - 24.0;
                    ui.set_width(inner);
                    ui.spacing_mut().item_spacing.y = space::M;
                    if pick_colour(ui, id.with("hsv"), colour, inner) {
                        *hex = theme::hex(*colour);
                        changed = true;
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = space::M;
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                        ui.painter().rect(
                            rect,
                            radius::CONTROL,
                            *colour,
                            Stroke::new(1.0_f32, t.border_control),
                            StrokeKind::Inside,
                        );
                        let before = hex.clone();
                        widgets::Field::new()
                            .mono()
                            .width(inner - 26.0 - space::M - 22.0)
                            .show(ui, hex);
                        if *hex != before {
                            if let Ok(typed) = theme::parse_hex_typed(hex) {
                                *colour = typed;
                                changed = true;
                            }
                        }
                    });
                    if let Some(note) = note {
                        widgets::text(ui, note, Type::Small, t.text_secondary);
                    }
                });
        });
    let close =
        area.response.clicked_elsewhere() || ctx.input(|i| i.key_pressed(egui::Key::Escape));
    PopoverOut { changed, close }
}

/// Where the picker is in hue, saturation and value, remembered between
/// frames beside the colour it stands for. RGB alone forgets the hue of a
/// colour dragged to grey or to black, and the square would jump to red under
/// the pointer; this is dropped as soon as the colour changes some other way
/// (a typed hex, a reset).
#[derive(Clone, Copy)]
struct Picked {
    colour: Color32,
    hue: f32,
    saturation: f32,
    value: f32,
}

impl Picked {
    fn of(colour: Color32) -> Self {
        let [hue, saturation, value] = theme::to_hsv(colour);
        Self { colour, hue, saturation, value }
    }
}

/// The picker itself (SPEC §6.2): a 140px saturation/value square and a 12px
/// hue bar beneath it, `width` wide. Both answer to the pointer and, when
/// focused, to the arrow keys. Returns whether `colour` changed.
///
/// Drawn here rather than with `egui::color_picker`, whose picker is a square
/// as tall as it is wide with a row of RGB drag-values above it — neither of
/// which the design has, and the hex field underneath already is the way to
/// type an exact value.
fn pick_colour(ui: &mut Ui, id: egui::Id, colour: &mut Color32, width: f32) -> bool {
    const SQUARE_H: f32 = 140.0;
    const HUE_H: f32 = 12.0;
    const GRID: usize = 24;
    const HUES: usize = 36;
    let t = theme::tokens(ui.ctx());
    let mut at = ui
        .data(|d| d.get_temp::<Picked>(id))
        .filter(|p| p.colour == *colour)
        .unwrap_or_else(|| Picked::of(*colour));
    let mut changed = false;
    let arrows = |ui: &Ui| {
        ui.input(|i| {
            let step = |plus: egui::Key, minus: egui::Key| {
                f32::from(u8::from(i.key_pressed(plus))) - f32::from(u8::from(i.key_pressed(minus)))
            };
            Vec2::new(
                step(egui::Key::ArrowRight, egui::Key::ArrowLeft),
                step(egui::Key::ArrowUp, egui::Key::ArrowDown),
            )
        })
    };
    // While one of the two has focus the arrows belong to it, not to egui's
    // own walk from widget to widget.
    let keep_arrows = |ui: &Ui, id: egui::Id| {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
    };

    // Saturation across, value up.
    let (square, response) =
        ui.allocate_exact_size(Vec2::new(width, SQUARE_H), Sense::click_and_drag());
    if let Some(pointer) = response.interact_pointer_pos() {
        at.saturation = ((pointer.x - square.left()) / square.width()).clamp(0.0, 1.0);
        at.value = 1.0 - ((pointer.y - square.top()) / square.height()).clamp(0.0, 1.0);
        changed = true;
    }
    if response.has_focus() {
        keep_arrows(ui, response.id);
        let step = arrows(ui);
        if step != Vec2::ZERO {
            at.saturation = (at.saturation + step.x * 0.02).clamp(0.0, 1.0);
            at.value = (at.value + step.y * 0.02).clamp(0.0, 1.0);
            changed = true;
        }
    }
    let mut mesh = egui::Mesh::default();
    for row in 0..=GRID {
        for col in 0..=GRID {
            let (across, down) = (col as f32 / GRID as f32, row as f32 / GRID as f32);
            mesh.colored_vertex(
                Pos2::new(
                    square.left() + across * square.width(),
                    square.top() + down * square.height(),
                ),
                theme::from_hsv(at.hue, across, 1.0 - down),
            );
            if row < GRID && col < GRID {
                let here = (row * (GRID + 1) + col) as u32;
                let below = here + GRID as u32 + 1;
                mesh.add_triangle(here, here + 1, below);
                mesh.add_triangle(here + 1, below + 1, below);
            }
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter().rect_stroke(
        square,
        CornerRadius::ZERO,
        Stroke::new(1.0_f32, t.border_control),
        StrokeKind::Inside,
    );
    let handle = Pos2::new(
        square.left() + at.saturation * square.width(),
        square.top() + (1.0 - at.value) * square.height(),
    );
    // Two rings, one of each extreme, so the handle shows on any colour.
    let painter = ui.painter().with_clip_rect(square.expand(8.0));
    painter.circle(
        handle,
        6.0,
        theme::from_hsv(at.hue, at.saturation, at.value),
        Stroke::new(2.0_f32, theme::WHITE),
    );
    painter.circle_stroke(handle, 7.5, Stroke::new(1.0_f32, theme::BLACK));
    if response.has_focus() {
        widgets::focus_ring(ui, square, CornerRadius::ZERO);
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::ColorButton, true, words::PICK_SHADE)
    });

    // Hue.
    let (bar, response) = ui.allocate_exact_size(Vec2::new(width, HUE_H), Sense::click_and_drag());
    if let Some(pointer) = response.interact_pointer_pos() {
        at.hue = ((pointer.x - bar.left()) / bar.width()).clamp(0.0, 1.0);
        changed = true;
    }
    if response.has_focus() {
        keep_arrows(ui, response.id);
        let step = arrows(ui);
        if step.x != 0.0 {
            at.hue = (at.hue + step.x / 120.0).clamp(0.0, 1.0);
            changed = true;
        }
    }
    let mut mesh = egui::Mesh::default();
    for stop in 0..=HUES {
        let across = stop as f32 / HUES as f32;
        let x = bar.left() + across * bar.width();
        let hue = theme::from_hsv(across, 1.0, 1.0);
        mesh.colored_vertex(Pos2::new(x, bar.top()), hue);
        mesh.colored_vertex(Pos2::new(x, bar.bottom()), hue);
        if stop < HUES {
            let here = (stop * 2) as u32;
            mesh.add_triangle(here, here + 2, here + 1);
            mesh.add_triangle(here + 2, here + 3, here + 1);
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    let thumb = Rect::from_center_size(
        Pos2::new(bar.left() + at.hue * bar.width(), bar.center().y),
        Vec2::new(6.0, HUE_H + 4.0),
    );
    ui.painter().rect(
        thumb,
        2.0,
        theme::WHITE,
        Stroke::new(1.0_f32, theme::BLACK),
        StrokeKind::Outside,
    );
    if response.has_focus() {
        widgets::focus_ring(ui, bar, CornerRadius::ZERO);
    }
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Slider, true, words::PICK_HUE));

    if changed {
        *colour = theme::from_hsv(at.hue, at.saturation, at.value);
    }
    at.colour = *colour;
    ui.data_mut(|d| d.insert_temp(id, at));
    changed
}

/// The right-hand column's picture: a fragment of the real shell — top bar,
/// sidebar rows, a panel with a header button, a running job, badges, a link
/// — drawn with the real widgets, which are reading the draft's tokens
/// because the whole window is.
fn live_preview(ui: &mut Ui, t: &Tokens) {
    ui.horizontal(|ui| {
        widgets::text(ui, words::LIVE_PREVIEW, Type::Small, t.text_secondary);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            widgets::text(ui, words::UPDATES_AS_YOU_PICK, Type::Small, t.text_muted);
        });
    });
    ui.add_space(space::S);

    let width = ui.available_width();
    let (outer, _) = ui.allocate_exact_size(Vec2::new(width, 300.0), Sense::hover());
    let painter = ui.painter().with_clip_rect(outer.intersect(ui.clip_rect()));
    painter.rect_filled(outer, radius::PANEL, t.bg_rail);

    // Top bar.
    let bar = Rect::from_min_size(outer.min, Vec2::new(outer.width(), 36.0));
    let word = widgets::galley(ui, copy::APP_NAME, Type::SmallStrong, t.text_primary);
    painter.galley(
        Pos2::new(bar.left() + 14.0, bar.center().y - word.size().y / 2.0),
        word,
        t.text_primary,
    );

    // Sidebar rows.
    let rail_w = 132.0_f32.min(outer.width() * 0.34);
    let rows = [
        (Icon::LayoutDashboard, "Dashboard", true, false),
        (Icon::Repeat, "Jobs", false, false),
        (Icon::History, "Restore", false, false),
        (Icon::List, "Activity", false, true),
    ];
    for (index, (icon, label, selected, attention)) in rows.into_iter().enumerate() {
        let row = Rect::from_min_size(
            Pos2::new(outer.left() + 8.0, bar.bottom() + 4.0 + index as f32 * 32.0),
            Vec2::new(rail_w - 8.0, 30.0),
        );
        if selected {
            painter.rect_filled(row, radius::CONTROL, t.rail_selected_bg);
        }
        let icon_colour = if selected { t.rail_selected_marker } else { t.text_muted };
        icon.paint(
            &painter,
            Rect::from_min_size(
                Pos2::new(row.left() + 8.0, row.center().y - 8.0),
                Vec2::splat(16.0),
            ),
            icon_colour,
        );
        let (ty, colour) = if selected {
            (Type::BodyStrong, t.text_primary)
        } else {
            (Type::Body, t.text_secondary)
        };
        let g = widgets::galley(ui, label, ty, colour);
        painter.galley(Pos2::new(row.left() + 34.0, row.center().y - g.size().y / 2.0), g, colour);
        if attention {
            painter.circle_filled(
                Pos2::new(row.right() - 10.0, row.center().y),
                3.0,
                t.danger.mark,
            );
        }
    }

    // The panel, and real widgets inside it.
    let panel = Rect::from_min_max(
        Pos2::new(outer.left() + rail_w + 8.0, bar.bottom()),
        Pos2::new(outer.right() - 8.0, outer.bottom() - 8.0),
    );
    crate::gui::shell::begin(&painter, panel, t);
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(panel.shrink2(Vec2::new(14.0, 10.0)))
            .layout(Layout::top_down(Align::Min)),
    );
    inner.set_clip_rect(panel.intersect(ui.clip_rect()));
    {
        let ui = &mut inner;
        ui.spacing_mut().item_spacing.y = space::M;
        ui.horizontal(|ui| {
            widgets::text(ui, "Dashboard", Type::H2, t.text_primary);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                Button::primary(copy::action::BACK_UP_NOW).icon(Icon::Play).compact().show(ui);
            });
        });
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::M;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::M;
                widgets::text(ui, "Workspace", Type::BodyStrong, t.text_primary);
                widgets::badge(ui, t.info, Some(Icon::RefreshCw), "Running");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    Button::secondary("Stop").icon(Icon::Square).compact().show(ui);
                });
            });
            let width = ui.available_width();
            widgets::progress_bar(ui, width, 6.0, Some(0.68), t.progress_fill, "68%");
            ui.horizontal(|ui| {
                widgets::text(ui, "18 GB of 27 GB", Type::MonoSmall, t.text_secondary);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    widgets::text(ui, "3m left", Type::Small, t.text_muted);
                });
            });
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::M;
            widgets::badge(ui, t.success, Some(Icon::CheckCircle), "Succeeded");
            widgets::badge(ui, t.warning, Some(Icon::AlertTriangle), "Warnings");
            widgets::badge(ui, t.danger, Some(Icon::XOctagon), "Failed");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                widgets::link(ui, "Open");
            });
        });
    }
    crate::gui::shell::finish(&painter, panel, t);
    painter.rect_stroke(
        outer,
        radius::PANEL,
        Stroke::new(1.0_f32, t.border_subtle),
        StrokeKind::Inside,
    );
}

/// One measured pairing on the Readability card.
struct Check {
    label: &'static str,
    ratio: f64,
    needed: f64,
    /// The colour that had to be moved for this pairing to pass, if one was.
    moved: Option<theme::Adjustment>,
    /// "or better", for the row that reports the worst of several.
    at_least: bool,
}

/// The six pairings the specification lists, measured on a palette.
fn checks(resolved: &crate::gui::appearance::Resolved, high_contrast: bool) -> Vec<Check> {
    let t = &resolved.tokens;
    let (body, mark) = if high_contrast { (7.0, 4.5) } else { (4.5, 3.0) };
    let moved =
        |what: fn(&Moved) -> bool| resolved.adjustments.iter().find(|a| what(&a.what)).copied();
    let worst = |colour: Color32, on: &[Color32]| {
        on.iter().map(|bg| theme::contrast(colour, *bg)).fold(f64::INFINITY, f64::min)
    };
    let surfaces = [t.bg_canvas, t.bg_surface];
    let marks = [t.success.mark, t.warning.mark, t.danger.mark, t.info.mark];
    vec![
        Check {
            label: words::CHECK_BODY,
            ratio: theme::contrast(t.text_primary, t.bg_surface),
            needed: body,
            moved: None,
            at_least: false,
        },
        Check {
            label: words::CHECK_LABELS,
            ratio: theme::contrast(t.text_muted, t.bg_raised),
            needed: 4.5,
            moved: moved(|m| matches!(m, Moved::TextMuted)),
            at_least: false,
        },
        Check {
            label: words::CHECK_OUTLINES,
            ratio: worst(t.border_control, &surfaces),
            needed: 3.0,
            moved: None,
            at_least: false,
        },
        Check {
            label: words::CHECK_ACCENT_TEXT,
            ratio: worst(t.accent, &surfaces),
            needed: 4.5,
            moved: moved(|m| matches!(m, Moved::Accent)),
            at_least: false,
        },
        Check {
            label: words::CHECK_ON_ACCENT,
            ratio: theme::contrast(t.text_oncolor, t.accent_fill),
            needed: 4.5,
            moved: moved(|m| matches!(m, Moved::AccentFill)),
            at_least: false,
        },
        Check {
            label: words::CHECK_STATUS,
            ratio: marks.iter().map(|m| worst(*m, &surfaces)).fold(f64::INFINITY, f64::min),
            needed: mark,
            moved: moved(|m| matches!(m, Moved::Mark(_))),
            at_least: true,
        },
    ]
}

/// The Readability card: six measured ratios, which of them needed a colour
/// moved, and what is still short. Never an obstacle to saving.
fn readability(ui: &mut Ui, resolved: &crate::gui::appearance::Resolved, high_contrast: bool) {
    let t = resolved.tokens;
    let rows = checks(resolved, high_contrast);
    let adjusted = resolved.adjustments.len();
    let failing = theme::contrast_failures(&t, high_contrast).len();
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = space::M;
        ui.horizontal(|ui| {
            widgets::text(ui, words::READABILITY, Type::BodyStrong, t.text_primary);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if failing > 0 {
                    widgets::badge(
                        ui,
                        t.danger,
                        Some(Icon::XOctagon),
                        &words::still_hard_to_read(failing),
                    );
                } else if adjusted > 0 {
                    widgets::badge(
                        ui,
                        t.warning,
                        Some(Icon::AlertTriangle),
                        &words::colours_adjusted(adjusted),
                    );
                } else {
                    widgets::badge(ui, t.success, Some(Icon::CheckCircle), words::ALL_CHECKS_PASS);
                }
            });
        });
        for row in &rows {
            let passes = row.ratio >= row.needed - 1e-9;
            let (icon, colour) = if !passes {
                (Icon::XOctagon, t.danger.mark)
            } else if row.moved.is_some() {
                (Icon::AlertTriangle, t.warning.mark)
            } else {
                (Icon::CheckCircle, t.success.mark)
            };
            let label = match row.moved {
                Some(adj) => words::adjusted_row(
                    row.label,
                    &theme::hex(adj.from),
                    &theme::hex(adj.to),
                    adj.target,
                ),
                None => row.label.to_string(),
            };
            let value = if row.at_least {
                format!("{} or better", words::ratio(row.ratio))
            } else {
                words::ratio(row.ratio)
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::M;
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                icon.paint(ui.painter(), rect, colour);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    widgets::text(ui, value, Type::MonoSmall, t.text_secondary);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        widgets::elided(
                            ui,
                            &label,
                            Type::Body,
                            t.text_primary,
                            ui.available_width(),
                            false,
                        )
                        .on_hover_text(&label);
                    });
                });
            });
        }
        // Colours that were moved but have no row of their own above.
        for adj in &resolved.adjustments {
            if matches!(adj.what, Moved::FocusRing | Moved::ProgressFill) {
                widgets::text(
                    ui,
                    words::adjusted_row(
                        words::moved_name(adj.what),
                        &theme::hex(adj.from),
                        &theme::hex(adj.to),
                        adj.target,
                    ),
                    Type::Small,
                    t.text_muted,
                );
            }
        }
        widgets::paragraph_at(
            ui,
            words::READABILITY_NOTE,
            Type::Small,
            t.text_muted,
            ui.available_width(),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::appearance::Resolved;

    fn graphite_copy() -> (Library, ThemeDef) {
        // No folder: an editor can still be built over a definition by hand.
        let mut def = themes::graphite();
        def.id = "mine".into();
        def.name = "Mine".into();
        def.based_on = Some("graphite".into());
        (Library::built_in_only(), def)
    }

    fn editor_on(def: ThemeDef, library: &Library) -> Editor {
        let base =
            def.based_on.as_deref().and_then(|b| library.get(b)).map(|b| (b.name.clone(), b.seeds));
        Editor {
            hex: def.seeds.to_array().map(theme::hex),
            draft: def.clone(),
            saved: def,
            picker: None,
            base,
            file: "mine.json".into(),
            name_error: None,
        }
    }

    #[test]
    fn typing_a_colour_applies_it_and_typing_half_of_one_does_not() {
        let (library, def) = graphite_copy();
        let mut editor = editor_on(def, &library);
        assert!(!editor.dirty());

        // Mid-typing: not a colour yet, so the seed keeps its value.
        editor.hex[7] = "#45B8".into();
        editor.typed(7);
        assert!(!editor.hex_is_valid(7));
        assert_eq!(editor.draft.seeds.accent, Seeds::graphite().accent);
        assert!(!editor.dirty());

        // Finished, and without the hash: the field accepts both.
        editor.hex[7] = "45b8ac".into();
        editor.typed(7);
        assert!(editor.hex_is_valid(7));
        assert_eq!(theme::hex(editor.draft.seeds.accent), "#45B8AC");
        assert!(editor.dirty());
    }

    #[test]
    fn a_seed_resets_to_the_theme_it_was_copied_from() {
        let (library, def) = graphite_copy();
        let mut editor = editor_on(def, &library);
        assert!(!editor.can_reset(1), "nothing to put back yet");
        editor.set_seed(1, Color32::from_rgb(0x20, 0x30, 0x40));
        assert_eq!(editor.hex[1], "#203040");
        assert!(editor.can_reset(1));
        editor.reset(1);
        assert_eq!(editor.draft.seeds.canvas, Seeds::graphite().canvas);
        assert_eq!(editor.hex[1], "#1E1E1E");
        assert!(!editor.dirty());
    }

    #[test]
    fn a_theme_whose_base_is_gone_has_nothing_to_reset_to() {
        let (library, mut def) = graphite_copy();
        def.based_on = Some("a-theme-that-was-deleted".into());
        let mut editor = editor_on(def, &library);
        editor.set_seed(0, Color32::from_rgb(1, 2, 3));
        assert!(!editor.can_reset(0));
        editor.reset(0);
        assert_eq!(editor.draft.seeds.shell, Color32::from_rgb(1, 2, 3));
    }

    #[test]
    fn a_built_in_theme_does_not_open_in_the_editor() {
        let library = Library::built_in_only();
        assert!(matches!(Editor::open(&library, "graphite"), Err(LibraryError::BuiltIn(_))));
        assert!(matches!(Editor::open(&library, "nope"), Err(LibraryError::Unknown(_))));
    }

    #[test]
    fn the_readability_rows_are_the_six_the_specification_lists() {
        let resolved = Resolved::of(&themes::graphite(), None, false);
        let rows = checks(&resolved, false);
        let labels: Vec<&str> = rows.iter().map(|r| r.label).collect();
        assert_eq!(
            labels,
            [
                "Body text on cards",
                "Labels on buttons",
                "Control outlines",
                "Accent as text",
                "Text on accent buttons",
                "Status marks"
            ]
        );
        for row in &rows {
            assert!(row.ratio >= row.needed, "{}: {:.2} < {}", row.label, row.ratio, row.needed);
            assert!(row.moved.is_none(), "{} was adjusted in a built-in theme", row.label);
        }
    }

    #[test]
    fn a_colour_that_had_to_move_is_named_on_its_row() {
        let brown = theme::parse_hex("#7A4A2E").expect("a brown");
        let resolved = Resolved::of(&themes::graphite(), Some(brown), false);
        let rows = checks(&resolved, false);
        let accent = rows.iter().find(|r| r.label == words::CHECK_ACCENT_TEXT).expect("the row");
        let moved = accent.moved.expect("the accent was too dark for Graphite");
        assert_eq!(moved.from, brown);
        assert_eq!(moved.to, resolved.tokens.accent);
        assert!(accent.ratio >= 4.5);
    }

    #[test]
    fn card_tokens_are_derived_once_per_theme_and_accent() {
        let mut state = State::default();
        let graphite = themes::graphite();
        let first = state.card_tokens(&graphite, None);
        assert_eq!(first, Tokens::dark());
        assert_eq!(state.cards.len(), 1);
        // Asking again is a lookup.
        assert_eq!(state.card_tokens(&graphite, None), first);
        // A different accent is a different palette, and replaces the entry.
        let teal = themes::built_in().accent("teal").expect("teal ships").dark;
        assert_eq!(state.card_tokens(&graphite, Some(teal)).accent, teal);
        assert_eq!(state.cards.len(), 1);
        // And so is an edited theme under the same id.
        let mut edited = graphite.clone();
        edited.seeds.canvas = Color32::from_rgb(0x20, 0x30, 0x40);
        assert_eq!(state.card_tokens(&edited, Some(teal)).bg_canvas, edited.seeds.canvas);
    }
}
