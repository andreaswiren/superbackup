//! Settings › Containers & WSL (`SECTIONS_SPEC.md` §10.2, mockup S13) and
//! Settings › Terminal (`SPEC.md` §8.12).
//!
//! # What the Containers & WSL page is drawn from
//!
//! Two things, neither of them the daemon yet:
//!
//! * what was found — [`App::found`], a [`sections::Found`] that the gallery
//!   and the tests fill from fixtures and the application leaves empty until
//!   the daemon reports it;
//! * what was chosen — [`sections::ContainerPrefs`], kept in this person's
//!   `window.json` until the daemon has somewhere to hold it.
//!
//! So the page works, remembers, and decides which sidebar groups are shown;
//! what it cannot do is anything that needs the engine asked a question.

use egui::{Pos2, Rect, Sense, Stroke, Ui, Vec2};

use crate::gui::app::App;
use crate::gui::components::{self, MarkKind, SettingsCard};
use crate::gui::copy_sections as words;
use crate::gui::format;
use crate::gui::icons::Icon;
use crate::gui::nav::SettingsAnchor;
use crate::gui::sections::{
    Consistency, DockerContext, EngineState, ImageKeep, Visibility, WslInUse, STOP_TIMEOUTS,
    WSL_PLATFORM,
};
use crate::gui::theme::{self, radius, size, space, Type};
use crate::gui::widgets::{self, Button};

use super::settings::{card_gap, card_note, switch_row};

/// The window width from which the page is two columns of cards.
const TWO_COLUMNS: f32 = 1180.0;

/// `Auto · Always · Never`. Returns whether the choice changed.
fn visibility_control(ui: &mut Ui, value: &mut Visibility) -> bool {
    let mut index = Visibility::ALL.iter().position(|v| v == value).unwrap_or(0);
    let before = index;
    widgets::segmented(
        ui,
        &mut index,
        &[words::containers::AUTO, words::containers::ALWAYS, words::containers::NEVER],
    );
    if index == before {
        return false;
    }
    *value = Visibility::ALL[index];
    true
}

/// Shorten `text` from its middle until it fits `width`: the two ends of an
/// endpoint are the parts that tell one from another.
fn elide_middle(ui: &Ui, text: &str, ty: Type, width: f32) -> String {
    let fits = |s: &str| widgets::galley(ui, s, ty, egui::Color32::WHITE).size().x <= width;
    if fits(text) {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut keep = chars.len().saturating_sub(1);
    while keep > 2 {
        let head = keep.div_ceil(2);
        let tail = keep - head;
        let candidate: String = chars[..head]
            .iter()
            .chain(std::iter::once(&'…'))
            .chain(chars[chars.len() - tail..].iter())
            .collect();
        if fits(&candidate) {
            return candidate;
        }
        keep -= 1;
    }
    "…".to_string()
}

/// One Docker context: a radio, its name, where it listens, how it is.
/// Returns whether it was chosen this frame.
/// Whether the settings that belong to backing containers and distributions
/// up can be changed. They cannot: nothing reads them until that is built.
/// The controls are drawn, disabled, under a line that says so — and this is
/// the one word to change when they start to mean something.
const BACKUPS_LIVE: bool = false;

/// The line at the top of a card, or above the rows, that nothing reads yet.
fn parked_note(ui: &mut Ui, text: &str) {
    let t = theme::tokens(ui.ctx());
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
        Icon::Info.paint(ui.painter(), rect.translate(Vec2::new(0.0, 2.0)), t.text_muted);
        card_note(ui, text, t.text_secondary);
    });
}

fn context_row(ui: &mut Ui, context: &DockerContext, current: bool, choosable: bool) -> bool {
    let t = theme::tokens(ui.ctx());
    let sense = if choosable { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), sense);
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(
            Rect::from_min_size(rect.min, Vec2::new(rect.width(), 1.0)),
            0,
            t.border_subtle,
        );
        if choosable && response.hovered() {
            ui.painter().rect_filled(
                rect.shrink2(Vec2::new(0.0, 2.0)),
                radius::CONTROL,
                t.bg_surface_hover,
            );
        }
        let centre = Pos2::new(rect.left() + 10.0, rect.center().y);
        let ring = if current { t.accent } else { t.border_control };
        ui.painter().circle_stroke(centre, 6.5, Stroke::new(1.5_f32, ring));
        if current {
            ui.painter().circle_filled(centre, 3.5, t.accent);
        }

        let (kind, label) = match context.state {
            EngineState::Running => {
                (MarkKind::Running, words::engine::context_running(context.containers))
            }
            EngineState::NotRunning => {
                (MarkKind::Stopped, words::engine::STATUS_NOT_RUNNING.to_string())
            }
            EngineState::PermissionDenied => {
                (MarkKind::Failed, words::engine::STATUS_PERMISSION.to_string())
            }
        };
        let state = widgets::galley(ui, label, Type::Small, t.text_secondary);
        let state_x = rect.right() - 2.0 - (15.0 + state.size().x);
        components::paint_mark(ui, Pos2::new(state_x + 4.0, rect.center().y), kind);
        let h = state.size().y;
        ui.painter().galley(
            Pos2::new(state_x + 15.0, rect.center().y - h / 2.0),
            state,
            t.text_secondary,
        );

        let name_x = rect.left() + 28.0;
        // The name is what a person chooses by, so it gets its room first;
        // the address is in the tooltip and is drawn only where it fits.
        const NAME_W: f32 = 124.0;
        let name_w = NAME_W.min((state_x - 10.0 - name_x).max(0.0));
        let name_colour = if current { t.text_primary } else { t.text_secondary };
        let name = widgets::elide_to_width(ui, &context.name, Type::MonoSmall, name_w, false);
        let g = widgets::galley(ui, name, Type::MonoSmall, name_colour);
        let h = g.size().y;
        ui.painter().galley(Pos2::new(name_x, rect.center().y - h / 2.0), g, name_colour);

        let endpoint_x = name_x + NAME_W + 10.0;
        let room = state_x - 12.0 - endpoint_x;
        if room > 96.0 {
            let endpoint = elide_middle(ui, &context.endpoint, Type::MonoSmall, room);
            let g = widgets::galley(ui, endpoint, Type::MonoSmall, t.text_muted);
            let h = g.size().y;
            ui.painter().galley(Pos2::new(endpoint_x, rect.center().y - h / 2.0), g, t.text_muted);
        }
        if response.has_focus() {
            widgets::focus_ring(ui, rect.shrink(1.0), radius::CONTROL);
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::RadioButton, choosable, current, &context.name)
    });
    response.on_hover_text(&context.endpoint).clicked() && !current
}

impl App {
    // -- Containers & WSL ---------------------------------------------------

    pub(crate) fn settings_containers(&mut self, ui: &mut Ui) {
        if ui.ctx().screen_rect().width() >= TWO_COLUMNS {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.columns(2, |columns| {
                let [left, right] = columns else {
                    return;
                };
                self.docker_card(left);
                card_gap(left);
                self.container_backups_card(left);
                if WSL_PLATFORM {
                    self.wsl_card(right);
                    card_gap(right);
                }
                self.staging_card(right);
            });
        } else {
            self.docker_card(ui);
            card_gap(ui);
            self.container_backups_card(ui);
            card_gap(ui);
            // The card does not exist where WSL does not.
            if WSL_PLATFORM {
                self.wsl_card(ui);
                card_gap(ui);
            }
            self.staging_card(ui);
        }
    }

    fn docker_card(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        let marked = self.revealing(SettingsAnchor::ShowContainers);
        let docker = self.found.docker.clone();
        // What the daemon had to say about its search: a context it could
        // not read, a variable that overrides the choice.
        let notes = self.engines.notes.clone();
        let mut prefs = self.sections.prefs.clone();
        let card = SettingsCard::new(Icon::Container, words::containers::CARD_ENGINE)
            .marked(marked)
            .show(ui, |ui| {
                components::settings_row(
                    ui,
                    words::containers::SHOW,
                    Some(words::containers::SHOW_BODY),
                    |ui| {
                        visibility_control(ui, &mut prefs.show_containers);
                    },
                );
                switch_row(
                    ui,
                    words::containers::FOLLOW,
                    Some(words::containers::FOLLOW_BODY),
                    &mut prefs.containers.follow_context,
                    true,
                );
                components::settings_block(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let Some(view) = &docker else {
                        card_note(ui, words::containers::NO_CONTEXTS, t.text_muted);
                        return;
                    };
                    let following = prefs.containers.follow_context;
                    let current = match (&prefs.containers.context, following) {
                        (Some(chosen), false) => chosen.clone(),
                        _ => view.context.clone(),
                    };
                    for context in &view.contexts {
                        if context_row(ui, context, context.name == current, !following) {
                            prefs.containers.context = Some(context.name.clone());
                        }
                    }
                    for note in &notes {
                        ui.add_space(space::S);
                        card_note(ui, note, t.text_muted);
                    }
                });
            });
        if marked {
            self.revealed(&card.response);
        }
        self.sections.prefs = prefs;
    }

    fn container_backups_card(&mut self, ui: &mut Ui) {
        let c = &mut self.sections.prefs.containers;
        SettingsCard::new(Icon::ShieldCheck, words::containers::CARD_BACKUPS).show(ui, |ui| {
            // Nothing backs a container up yet, so nothing reads these. They
            // are shown as what they will be, and cannot be changed: a
            // switch that moves and does nothing is a lie about the program.
            components::settings_block(ui, |ui| {
                parked_note(ui, words::containers::PARKED_BACKUPS);
            });
            let modes = [
                words::containers::MODE_STOP,
                words::containers::MODE_PAUSE,
                words::containers::MODE_LIVE,
            ]
            .map(String::from);
            let mut index = Consistency::ALL.iter().position(|m| *m == c.consistency).unwrap_or(0);
            components::settings_row_enabled(
                ui,
                words::containers::MODE,
                Some(words::containers::MODE_BODY),
                BACKUPS_LIVE,
                |ui| {
                    if widgets::combo(
                        ui,
                        "container-consistency",
                        &mut index,
                        &modes,
                        250.0,
                        BACKUPS_LIVE,
                    ) {
                        c.consistency = Consistency::ALL[index];
                    }
                },
            );
            switch_row(
                ui,
                words::containers::DATABASES,
                Some(words::containers::DATABASES_BODY),
                &mut c.stop_databases,
                BACKUPS_LIVE,
            );
            let timeouts: Vec<String> =
                STOP_TIMEOUTS.iter().map(|s| words::containers::timeout(*s)).collect();
            let mut index =
                STOP_TIMEOUTS.iter().position(|s| *s == c.stop_timeout_seconds).unwrap_or(1);
            components::settings_row_enabled(
                ui,
                words::containers::TIMEOUT,
                Some(words::containers::TIMEOUT_BODY),
                BACKUPS_LIVE,
                |ui| {
                    if widgets::combo(
                        ui,
                        "container-stop-timeout",
                        &mut index,
                        &timeouts,
                        120.0,
                        BACKUPS_LIVE,
                    ) {
                        c.stop_timeout_seconds = STOP_TIMEOUTS[index];
                    }
                },
            );
            let keep = [words::containers::IMAGES_REFERENCE, words::containers::IMAGES_FULL]
                .map(String::from);
            let mut index = usize::from(c.images == ImageKeep::Full);
            components::settings_row_enabled(
                ui,
                words::containers::IMAGES,
                Some(words::containers::IMAGES_BODY),
                BACKUPS_LIVE,
                |ui| {
                    if widgets::combo(
                        ui,
                        "container-images",
                        &mut index,
                        &keep,
                        160.0,
                        BACKUPS_LIVE,
                    ) {
                        c.images = if index == 1 { ImageKeep::Full } else { ImageKeep::Reference };
                    }
                },
            );
        });
    }

    fn wsl_card(&mut self, ui: &mut Ui) {
        let marked = self.revealing(SettingsAnchor::ShowWsl);
        let managed = words::containers::managed_body(
            self.found.wsl.as_ref().map(|w| w.managed.as_slice()).unwrap_or(&[]),
        );
        let mut prefs = self.sections.prefs.clone();
        let card = SettingsCard::new(Icon::SquareTerminal, words::containers::CARD_WSL)
            .marked(marked)
            .show(ui, |ui| {
                components::settings_row(
                    ui,
                    words::containers::SHOW_WSL,
                    Some(words::containers::SHOW_WSL_BODY),
                    |ui| {
                        visibility_control(ui, &mut prefs.show_wsl);
                    },
                );
                let c = &mut prefs.containers;
                switch_row(
                    ui,
                    words::containers::MANAGED,
                    Some(managed.as_str()),
                    &mut c.wsl_skip_managed,
                    true,
                );
                components::settings_block(ui, |ui| {
                    parked_note(ui, words::containers::PARKED_WSL);
                });
                let choices = [
                    words::containers::IN_USE_WAIT,
                    words::containers::IN_USE_STOP,
                    words::containers::IN_USE_SKIP,
                ]
                .map(String::from);
                let mut index = WslInUse::ALL.iter().position(|m| *m == c.wsl_in_use).unwrap_or(0);
                components::settings_row_enabled(
                    ui,
                    words::containers::IN_USE,
                    Some(words::containers::IN_USE_BODY),
                    BACKUPS_LIVE,
                    |ui| {
                        if widgets::combo(
                            ui,
                            "wsl-in-use",
                            &mut index,
                            &choices,
                            230.0,
                            BACKUPS_LIVE,
                        ) {
                            c.wsl_in_use = WslInUse::ALL[index];
                        }
                    },
                );
                switch_row(
                    ui,
                    words::containers::RESTART,
                    Some(words::containers::RESTART_BODY),
                    &mut c.wsl_restart,
                    BACKUPS_LIVE,
                );
            });
        if marked {
            self.revealed(&card.response);
        }
        self.sections.prefs = prefs;
    }

    fn staging_card(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        let staging = self.found.staging.clone();
        let refused = self.screens.settings.staging_refused;
        let chosen = self.sections.prefs.containers.staging_dir.clone();
        let mut delete = self.sections.prefs.containers.staging_delete;
        let mut change = false;

        SettingsCard::new(Icon::FolderOpen, words::containers::CARD_STAGING).show(ui, |ui| {
            components::settings_block(ui, |ui| {
                // Nothing is exported yet, so nothing is staged: the folder
                // is shown and cannot be changed from here.
                parked_note(ui, words::containers::PARKED_STAGING);
                ui.add_space(space::S);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let button_w = widgets::galley(
                        ui,
                        words::containers::STAGING_CHANGE,
                        Type::BodyStrong,
                        t.text_primary,
                    )
                    .size()
                    .x + 26.0;
                    let box_w = (ui.available_width() - button_w - 8.0).max(80.0);
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::new(box_w, size::CONTROL_H), Sense::hover());
                    if ui.is_rect_visible(rect) {
                        ui.painter().rect(
                            rect,
                            radius::CONTROL,
                            t.bg_raised,
                            Stroke::new(1.0_f32, t.border_control),
                            egui::StrokeKind::Inside,
                        );
                        // A path is told apart by its end, so it loses its
                        // beginning when it does not fit.
                        let (text, ty, colour) = match &chosen {
                            Some(path) => {
                                (path.display().to_string(), Type::MonoSmall, t.text_primary)
                            }
                            None => (
                                words::containers::STAGING_DEFAULT.to_string(),
                                Type::Small,
                                t.text_muted,
                            ),
                        };
                        let shown =
                            widgets::elide_to_width(ui, &text, ty, box_w - 20.0, chosen.is_some());
                        let g = widgets::galley(ui, shown, ty, colour);
                        let h = g.size().y;
                        ui.painter().galley(
                            Pos2::new(rect.left() + 10.0, rect.center().y - h / 2.0),
                            g,
                            colour,
                        );
                        let name = text.clone();
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &name)
                        });
                    }
                    change = Button::secondary(words::containers::STAGING_CHANGE)
                        .blocked_when(!BACKUPS_LIVE, words::containers::PARKED_TOOLTIP)
                        .show(ui)
                        .clicked();
                });
                if let Some(why) = refused {
                    card_note(ui, why, t.danger.tint_text);
                }
                ui.add_space(space::XS);
                card_note(ui, words::containers::STAGING_BODY, t.text_secondary);

                if let Some(view) = &staging {
                    ui.add_space(space::S);
                    let room = view.has_room();
                    let used = if view.total_bytes == 0 {
                        0.0
                    } else {
                        1.0 - view.free_bytes as f32 / view.total_bytes as f32
                    };
                    let free = words::containers::staging_free(
                        &format::bytes(view.free_bytes),
                        &view.drive,
                    );
                    widgets::progress_bar(
                        ui,
                        ui.available_width(),
                        8.0,
                        Some(used),
                        if room { t.text_muted } else { t.danger.mark },
                        &free,
                    );
                    ui.add_space(2.0);
                    let width = ui.available_width();
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 18.0), Sense::hover());
                    let right_text = if room {
                        free
                    } else {
                        words::containers::staging_short(&view.largest_name)
                    };
                    let right_colour = if room { t.success.tint_text } else { t.danger.tint_text };
                    let right = widgets::galley(ui, right_text, Type::Small, right_colour);
                    let right_w = right.size().x + if room { 19.0 } else { 0.0 };
                    let h = right.size().y;
                    let right_x = rect.right() - right.size().x;
                    ui.painter().galley(
                        Pos2::new(right_x, rect.center().y - h / 2.0),
                        right,
                        right_colour,
                    );
                    if room {
                        Icon::Check.paint(
                            ui.painter(),
                            Rect::from_min_size(
                                Pos2::new(right_x - 19.0, rect.center().y - 6.5),
                                Vec2::splat(13.0),
                            ),
                            t.success.mark,
                        );
                    }
                    let left = words::containers::staging_largest(
                        &format::bytes(view.largest_bytes),
                        &view.largest_name,
                    );
                    let left = widgets::elide_to_width(
                        ui,
                        &left,
                        Type::Small,
                        (width - right_w - 12.0).max(0.0),
                        false,
                    );
                    let g = widgets::galley(ui, left, Type::Small, t.text_secondary);
                    let h = g.size().y;
                    ui.painter().galley(
                        Pos2::new(rect.left(), rect.center().y - h / 2.0),
                        g,
                        t.text_secondary,
                    );
                }
            });
            switch_row(
                ui,
                words::containers::STAGING_DELETE,
                Some(words::containers::STAGING_DELETE_BODY),
                &mut delete,
                BACKUPS_LIVE,
            );
        });
        self.sections.prefs.containers.staging_delete = delete;

        if change {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                self.choose_staging_folder(folder);
            }
        }
    }

    /// Take a staging folder, unless a job would back it up: an export staged
    /// inside a backed-up folder is copied by the very run that made it.
    pub fn choose_staging_folder(&mut self, folder: std::path::PathBuf) {
        let inside_a_job = self
            .data
            .jobs
            .iter()
            .flat_map(|job| job.sources.iter())
            .any(|source| folder.starts_with(&source.path));
        if inside_a_job {
            self.screens.settings.staging_refused = Some(words::containers::STAGING_INSIDE_JOB);
        } else {
            self.screens.settings.staging_refused = None;
            self.sections.prefs.containers.staging_dir = Some(folder);
        }
    }

    // -- Terminal -----------------------------------------------------------

    /// The terminal panel's own preferences. They are the panel's, kept in
    /// `gui-state.json` with its height; this page is a second way to reach
    /// them, not a second copy.
    pub(crate) fn settings_terminal(&mut self, ui: &mut Ui) {
        let choices = self.terminal.shell_choices();
        SettingsCard::new(Icon::SquareTerminal, words::terminal::CARD_SHELL).show(ui, |ui| {
            if choices.is_empty() {
                // Finding the shells means looking at the machine, which the
                // terminal does when it is first opened and this page does
                // not do on its behalf.
                components::settings_row(
                    ui,
                    words::terminal::SHELL,
                    Some(words::terminal::SHELL_LOOKING),
                    |_| {},
                );
            } else {
                let names: Vec<String> = choices.iter().map(|(_, name)| name.clone()).collect();
                let current = self.terminal.default_shell();
                let mut index = current
                    .and_then(|id| choices.iter().position(|(candidate, _)| *candidate == id))
                    .unwrap_or(0);
                components::settings_row(
                    ui,
                    words::terminal::SHELL,
                    Some(words::terminal::SHELL_BODY),
                    |ui| {
                        if widgets::combo(ui, "terminal-shell", &mut index, &names, 200.0, true) {
                            self.terminal
                                .set_default_shell(choices.get(index).map(|(id, _)| id.clone()));
                        }
                    },
                );
            }
            let before = self.terminal.font_size().round() as u32;
            let mut font = before;
            components::settings_row(
                ui,
                words::terminal::FONT,
                Some(words::terminal::FONT_BODY),
                |ui| {
                    widgets::number(
                        ui,
                        &mut font,
                        10..=24,
                        words::terminal::FONT_UNIT,
                        true,
                        words::terminal::FONT,
                    );
                },
            );
            if font != before {
                self.terminal.set_font_size(font as f32);
            }
        });

        card_gap(ui);
        SettingsCard::new(Icon::ClipboardPaste, words::terminal::CARD_SAFETY).show(ui, |ui| {
            let mut copy = self.terminal.copy_on_select();
            if switch_row(
                ui,
                words::terminal::COPY_ON_SELECT,
                Some(words::terminal::COPY_ON_SELECT_BODY),
                &mut copy,
                true,
            ) {
                self.terminal.set_copy_on_select(copy);
            }
            let mut confirm = self.terminal.confirm_multiline_paste();
            if switch_row(
                ui,
                words::terminal::CONFIRM_PASTE,
                Some(words::terminal::CONFIRM_PASTE_BODY),
                &mut confirm,
                true,
            ) {
                self.terminal.set_confirm_multiline_paste(confirm);
            }
        });

        // Administrator terminals exist on Windows only: elsewhere a shell
        // becomes root inside itself, where the panel cannot see it.
        if cfg!(windows) {
            card_gap(ui);
            SettingsCard::new(Icon::Shield, words::terminal::CARD_ELEVATED).show(ui, |ui| {
                let mut close = self.terminal.close_elevated_on_lock();
                if switch_row(
                    ui,
                    words::terminal::CLOSE_ON_LOCK,
                    Some(words::terminal::CLOSE_ON_LOCK_BODY),
                    &mut close,
                    true,
                ) {
                    self.terminal.set_close_elevated_on_lock(close);
                }
            });
        }
    }
}
