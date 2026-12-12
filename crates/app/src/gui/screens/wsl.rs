//! The WSL section: the distributions and a distribution's page
//! (`SECTIONS_SPEC.md` §9, mockup S10).
//!
//! What the daemon reads is what is here: each distribution's name, state,
//! WSL version, the size of its disk file, and whether a container engine
//! made it for itself. Two things can be done from here: opening a
//! terminal in a distribution — which starts it, as any `wsl -d` does — and
//! `Back up…`, which opens the sheet that makes a job for one
//! ([`super::backup`]). A distribution a container engine made for itself
//! is never backed up, and has no such button.
//!
//! # What the mockup draws that is not here
//!
//! `Stop` and `Start`: the daemon stops and starts no distribution, and
//! stopping one closes everything running in it. `Restore…`, the `Last
//! backed up` column and the snapshot timeline: nothing restores a
//! distribution from the window. The page's `Folders` and `Backups` tabs
//! are left out for the same reasons, which leaves one page without tabs.

use egui::{Align, Layout, Sense, Ui, Vec2};
use superbackup_core::containers::view::{DistroKind, DistroRow, DistroRunState};

use super::engines::{notice, Notice};
use crate::gui::app::App;
use crate::gui::components::{self, MarkKind};
use crate::gui::copy_sections as words;
use crate::gui::engines::Wsl;
use crate::gui::format;
use crate::gui::icons::Icon;
use crate::gui::list::{self, ButtonState, Column, Elide, Line, ListState, Pill, RowKey, Table};
use crate::gui::nav::{Route, WslPage};
use crate::gui::theme::{self, space, Type};
use crate::gui::widgets::{self, Button};

/// What the section remembers between frames.
#[derive(Default)]
pub struct State {
    pub list: ListState,
}

/// The key of the group row above the distributions an engine made.
const MANAGED: &str = "managed";

fn state_of(distro: &DistroRow) -> (MarkKind, &str) {
    match distro.state {
        DistroRunState::Running => (MarkKind::Running, words::wsl::RUNNING),
        DistroRunState::Stopped => (MarkKind::Stopped, words::wsl::STOPPED),
        DistroRunState::Busy => {
            (MarkKind::Paused, distro.state_text.as_deref().unwrap_or(words::wsl::BUSY))
        }
        DistroRunState::Unknown => {
            (MarkKind::Stopped, distro.state_text.as_deref().unwrap_or(words::wsl::UNKNOWN))
        }
    }
}

/// A distribution's state as a word, for a sentence about it.
pub(crate) fn state_word(distro: &DistroRow) -> &str {
    state_of(distro).1
}

fn disk(distro: &DistroRow) -> String {
    match distro.disk_bytes {
        Some(bytes) => format::bytes(bytes),
        None => words::list::NEVER.to_string(),
    }
}

/// What a row's terminal button is, and what it says.
fn shell_button<'a>(distro: &DistroRow, pending: bool) -> (ButtonState<'a>, &'static str) {
    if !distro.name_usable {
        (ButtonState::Dimmed(words::wsl::NAME_UNUSABLE), words::wsl::TERMINAL)
    } else if pending {
        (ButtonState::Busy, words::wsl::TERMINAL)
    } else if distro.state == DistroRunState::Running {
        (ButtonState::Ready, words::wsl::TERMINAL)
    } else {
        (ButtonState::Ready, words::wsl::TERMINAL_STARTS)
    }
}

impl App {
    pub(crate) fn distributions_list(&mut self, ui: &mut Ui) {
        const NAME: usize = 0;
        const VERSION: usize = 1;
        const STATE: usize = 2;
        const DISK: usize = 3;
        const ACTIONS: usize = 4;

        let t = theme::tokens(ui.ctx());
        let keys = self.list_keys();
        let separate = self.sections.prefs.containers.wsl_skip_managed;
        let mut state = std::mem::take(&mut self.screens.wsl.list);
        let mut open: Option<String> = None;
        let mut shell: Option<String> = None;
        let mut back_up: Option<String> = None;
        let mut clear = false;
        {
            let engines = &self.engines;
            let (own, managed) = engines.distros(separate);
            state.retain(|key| own.iter().chain(&managed).any(|d| d.name == key));
            let running = own.iter().filter(|d| d.state == DistroRunState::Running).count();
            let pills = [
                Pill { label: words::docker::ALL, count: own.len(), dot: None },
                Pill { label: words::docker::RUNNING, count: running, dot: Some(t.success.mark) },
                Pill { label: words::docker::STOPPED, count: own.len() - running, dot: None },
            ];
            let wanted = |d: &&DistroRow| {
                let passes = match state.filter {
                    1 => d.state == DistroRunState::Running,
                    2 => d.state != DistroRunState::Running,
                    _ => true,
                };
                passes
                    && list::matches(
                        &state.query,
                        &[
                            &d.name,
                            d.flavor.as_deref().unwrap_or(""),
                            d.managed_by.as_deref().unwrap_or(""),
                        ],
                    )
            };
            let mut shown: Vec<&DistroRow> = own.iter().copied().filter(wanted).collect();
            // The default first, then by name: the order `wsl -l` has.
            shown.sort_by_key(|d| (!d.default, d.name.to_lowercase()));
            if matches!(state.sort, Some((_, true))) {
                shown.reverse();
            }
            let mut theirs: Vec<&DistroRow> = managed.iter().copied().filter(wanted).collect();
            theirs.sort_by_key(|d| d.name.to_lowercase());

            let mut lines: Vec<Line> = Vec::new();
            let mut at: Vec<Option<&DistroRow>> = Vec::new();
            for d in &shown {
                lines.push(Line::row(d.name.as_str()));
                at.push(Some(*d));
            }
            if !theirs.is_empty() {
                let folded = state.folded.contains(MANAGED);
                lines.push(Line::Group {
                    key: MANAGED.to_string(),
                    title: words::wsl::MANAGED_TITLE.to_string(),
                    count: theirs.len(),
                    note: words::wsl::MANAGED_SUB.to_string(),
                });
                at.push(None);
                if !folded {
                    for d in &theirs {
                        lines.push(Line::Row { key: d.name.clone(), tickable: false });
                        at.push(Some(*d));
                    }
                }
            }

            list::pills(ui, "distributions", &mut state, &pills, words::list::FILTER);
            ui.add_space(10.0);

            if own.is_empty() && managed.is_empty() {
                let n = Notice::new(
                    Icon::SquareTerminal,
                    words::wsl::NONE_TITLE,
                    words::wsl::NONE_BODY,
                )
                .actions(&[words::state::OPEN_TERMINAL]);
                if notice(ui, &n).is_some() {
                    shell = Some(String::new());
                }
            } else if lines.is_empty() {
                let title = if state.query.trim().is_empty() {
                    words::list::none_in_filter(pills[state.filter.min(2)].label, "distributions")
                } else {
                    words::list::nothing_matches(state.query.trim())
                };
                let n = Notice::new(Icon::SearchX, title, "").actions(&[words::list::CLEAR_FILTER]);
                if notice(ui, &n).is_some() {
                    clear = true;
                }
            } else {
                let columns = [
                    Column::flex(NAME, words::wsl::NAME, 1.0, 200.0, 1).sortable(),
                    Column::fixed(VERSION, words::wsl::VERSION, 84.0, 2),
                    Column::fixed(STATE, words::wsl::STATE, 110.0, 1),
                    Column::fixed(DISK, words::wsl::ON_DISK, 90.0, 2).right(),
                    Column::fixed(ACTIONS, words::wsl::ACTIONS, 64.0, 1),
                ];
                let note = if theirs.is_empty() { 0.0 } else { 26.0 };
                let below = list::FOOT
                    + note
                    + if theirs.is_empty() { 0.0 } else { ui.spacing().item_spacing.y };
                let table = Table {
                    id: "distributions",
                    columns: &columns,
                    lines: &lines,
                    ticks: false,
                    keys,
                    dim: false,
                };
                let open_cell = &mut open;
                let shell_cell = &mut shell;
                let back_up_cell = &mut back_up;
                let outcome = table.show(ui, &mut state, below, |ui, index, column| {
                    let Some(d) = at[index] else { return };
                    let theirs = separate && d.kind == DistroKind::Engine;
                    let ink = if theirs { t.text_muted } else { t.text_secondary };
                    match column {
                        NAME if theirs => {
                            let (rect, _) =
                                ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                            Icon::Lock.paint(ui.painter(), rect, t.text_muted);
                            let by = d.managed_by.as_deref().unwrap_or(words::wsl::MANAGED_UNKNOWN);
                            let name = widgets::galley(ui, &d.name, Type::BodyStrong, t.text_muted);
                            let width = name.size().x.min((ui.available_width() * 0.5).max(60.0));
                            ui.allocate_ui_with_layout(
                                Vec2::new(width, list::ROW),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    list::text(
                                        ui,
                                        &d.name,
                                        Type::BodyStrong,
                                        t.text_muted,
                                        Elide::End,
                                    )
                                },
                            );
                            list::text(
                                ui,
                                &words::wsl::managed_row(by),
                                Type::Small,
                                t.text_muted,
                                Elide::End,
                            );
                        }
                        NAME => {
                            let (rect, _) =
                                ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                            Icon::SquareTerminal.paint(ui.painter(), rect, t.text_muted);
                            if d.default {
                                let badge = widgets::galley(
                                    ui,
                                    words::wsl::DEFAULT,
                                    Type::SmallStrong,
                                    t.text_primary,
                                )
                                .size()
                                .x + 30.0;
                                let room = (ui.available_width() - badge).max(40.0);
                                let name =
                                    widgets::galley(ui, &d.name, Type::BodyStrong, t.text_primary);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(name.size().x.min(room), list::ROW),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        if list::link(
                                            ui,
                                            &d.name,
                                            words::wsl::OPEN_PAGE,
                                            Elide::End,
                                        )
                                        .clicked()
                                        {
                                            *open_cell = Some(d.name.clone());
                                        }
                                    },
                                );
                                widgets::neutral_badge(ui, words::wsl::DEFAULT, Some(Icon::Star))
                                    .on_hover_text(words::wsl::DEFAULT_TOOLTIP);
                            } else if list::link(ui, &d.name, words::wsl::OPEN_PAGE, Elide::End)
                                .clicked()
                            {
                                *open_cell = Some(d.name.clone());
                            }
                        }
                        VERSION => {
                            let version = match d.version {
                                Some(version) => words::wsl::wsl_n(version),
                                None => words::list::NEVER.to_string(),
                            };
                            list::text(ui, &version, Type::Small, ink, Elide::End);
                        }
                        STATE => {
                            let (kind, label) = state_of(d);
                            let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                            components::paint_mark(ui, dot.center(), kind);
                            list::text(ui, label, Type::Small, ink, Elide::End);
                        }
                        DISK => {
                            list::text(ui, &disk(d), Type::Small, ink, Elide::End);
                        }
                        ACTIONS if !theirs => {
                            let pending = engines.terminal_pending.contains(&d.name);
                            let (button, label) = shell_button(d, pending);
                            if list::row_button(ui, Icon::SquareTerminal, label, button).clicked() {
                                *shell_cell = Some(d.name.clone());
                            }
                            let state = if d.name_usable {
                                ButtonState::Ready
                            } else {
                                ButtonState::Dimmed(words::backup::NAME_UNUSABLE)
                            };
                            if list::row_button(
                                ui,
                                Icon::Archive,
                                words::backup::BACK_UP_KEY,
                                state,
                            )
                            .clicked()
                            {
                                *back_up_cell = Some(d.name.clone());
                            }
                        }
                        _ => {}
                    }
                });
                if let Some(column) = outcome.sort {
                    state.sort_by(column, false);
                }
                let own_row = |name: &str| shown.iter().any(|d| d.name == name);
                if let Some(name) = outcome.open {
                    if own_row(&name) {
                        open = Some(name);
                    }
                }
                if let Some((name, key)) = outcome.key {
                    if shown.iter().any(|d| d.name == name && d.name_usable) {
                        match key {
                            RowKey::Terminal => shell = Some(name),
                            RowKey::Backup => back_up = Some(name),
                            _ => {}
                        }
                    }
                }
                if !theirs.is_empty() {
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), note),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add_space(4.0);
                            let width = ui.available_width();
                            widgets::elided(
                                ui,
                                words::wsl::MANAGED_NOTE,
                                Type::Small,
                                t.text_muted,
                                width,
                                false,
                            );
                        },
                    );
                }
                // The count is of the person's own, as the header's and the
                // sidebar's are; the others are said beside it.
                let mut what = words::docker::count(own.len(), "distribution", "distributions");
                if !managed.is_empty() {
                    what = format!("{what} · {}", words::wsl::managed_count(managed.len()));
                }
                if let Some(at) = engines.wsl_refreshed_at {
                    what = words::list::refreshed(
                        &what,
                        &at.with_timezone(&chrono::Local).format("%H:%M:%S").to_string(),
                    );
                }
                if own.is_empty() {
                    what = format!("{what} · {}", words::wsl::ONLY_MANAGED);
                }
                list::footer(ui, &what, false, words::wsl::KEYS);
            }
        }
        if clear {
            state.filter = 0;
            state.query.clear();
        }
        self.screens.wsl.list = state;
        match shell {
            // "Install one with…": a shell to type it in.
            Some(name) if name.is_empty() => self.terminal.set_open(true),
            Some(name) => self.distro_terminal(&name),
            None => {}
        }
        if let Some(name) = open {
            self.go(Route::Distribution(name));
        }
        if let Some(name) = back_up {
            self.back_up_distribution(Some(&name));
        }
    }

    /// Beside the list's title: how many, and which WSL.
    pub(crate) fn wsl_header_note(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        let Wsl::Ready(reply) = self.engines.wsl_state() else { return };
        let line = words::wsl::version_line(reply.version.as_deref(), reply.kernel.as_deref());
        let Some(view) = &self.found.wsl else { return };
        widgets::count_pill(ui, &view.distributions.to_string());
        let room = ui.available_width() - 200.0;
        if room > 120.0 && !line.is_empty() {
            widgets::elided(ui, &line, Type::Small, t.text_muted, room.min(360.0), false);
        }
    }

    pub(crate) fn distribution_actions(&mut self, ui: &mut Ui, name: &str) {
        let t = theme::tokens(ui.ctx());
        let Some(distro) = self.engines.distro(name).cloned() else { return };
        let pending = self.engines.terminal_pending.contains(name);
        // A distribution an engine made for itself is never backed up.
        if distro.kind == DistroKind::User
            && Button::primary(words::backup::BACK_UP)
                .icon(Icon::Archive)
                .blocked_when(!distro.name_usable, words::backup::NAME_UNUSABLE)
                .show(ui)
                .clicked()
        {
            self.back_up_distribution(Some(name));
        }
        let tooltip = if distro.state == DistroRunState::Running {
            words::wsl::TERMINAL
        } else {
            words::wsl::TERMINAL_STARTS
        };
        if Button::secondary(words::docker::OPEN_TERMINAL)
            .icon(Icon::SquareTerminal)
            .busy(pending)
            .tooltip(tooltip)
            .blocked_when(!distro.name_usable, words::wsl::NAME_UNUSABLE)
            .show(ui)
            .clicked()
        {
            self.distro_terminal(name);
        }
        let (kind, label) = state_of(&distro);
        let status = match kind {
            MarkKind::Running => t.success,
            MarkKind::Paused => t.warning,
            MarkKind::Failed => t.danger,
            MarkKind::Stopped => t.neutral,
        };
        widgets::badge(ui, status, None, label);
    }

    pub(crate) fn show_distribution(&mut self, ui: &mut Ui, name: &str) {
        if self.wsl_notice(ui) {
            return;
        }
        let t = theme::tokens(ui.ctx());
        let Some(distro) = self.engines.distro(name).cloned() else {
            let n = Notice::new(
                Icon::SquareTerminal,
                words::wsl::PAGE_GONE_TITLE,
                words::wsl::PAGE_GONE_BODY,
            )
            .actions(&[words::wsl::BACK_TO_LIST]);
            if notice(ui, &n).is_some() {
                self.go(Route::Wsl(WslPage::Distributions));
            }
            return;
        };
        widgets::scroll_area(ui, "distribution", |ui| {
            let width = (ui.available_width() - widgets::SCROLL_RESERVE).min(760.0);
            ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(width);
                widgets::card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    widgets::text(ui, words::wsl::CARD_DETAILS, Type::H3, t.text_primary);
                    ui.add_space(space::M);
                    let system = match (&distro.flavor, &distro.os_version) {
                        (Some(flavor), Some(version)) => format!("{flavor} {version}"),
                        (Some(flavor), None) => flavor.clone(),
                        (None, Some(version)) => version.clone(),
                        (None, None) => words::wsl::NOT_SAID.to_string(),
                    };
                    widgets::kv(ui, words::wsl::SYSTEM, &system, false);
                    let version = match distro.version {
                        Some(version) => words::wsl::wsl_n(version),
                        None => words::wsl::NOT_SAID.to_string(),
                    };
                    widgets::kv(ui, words::wsl::VERSION, &version, false);
                    let user = match distro.default_uid {
                        Some(0) => format!("root · {}", words::wsl::uid(0)),
                        Some(uid) => words::wsl::uid(uid),
                        None => words::wsl::NOT_SAID.to_string(),
                    };
                    widgets::kv(ui, words::wsl::DEFAULT_USER, &user, false);
                    widgets::kv(
                        ui,
                        words::wsl::DEFAULT_ROW,
                        if distro.default { words::wsl::YES } else { words::wsl::NO },
                        false,
                    );
                    if distro.kind == DistroKind::Engine {
                        widgets::kv(
                            ui,
                            words::wsl::MANAGED_BY,
                            distro.managed_by.as_deref().unwrap_or(words::wsl::MANAGED_UNKNOWN),
                            false,
                        );
                    }
                    widgets::kv(ui, words::wsl::DISK, &disk(&distro), false);
                    let location = distro.disk_path.as_deref().unwrap_or(words::wsl::NOT_SAID);
                    widgets::kv(ui, words::wsl::LOCATION, location, true);
                    ui.add_space(space::M);
                    widgets::paragraph(ui, words::wsl::DISK_NOTE, Type::Small, t.text_muted);
                });
                ui.add_space(space::XL);
                widgets::paragraph(ui, words::wsl::PAGE_NOTE, Type::Small, t.text_muted);
            });
        });
    }
}
