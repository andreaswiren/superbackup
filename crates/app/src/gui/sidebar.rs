//! The grouped sidebar (`SECTIONS_SPEC.md` §2–§3, mockups S1 and S19).
//!
//! Top to bottom: the machine block; a scrolling block holding Dashboard and
//! the groups, each under a header that folds; then, pinned, the engine card
//! and Settings. What rows there are is decided in
//! [`sections`](super::sections); this module only draws them and moves the
//! keyboard focus between them.
//!
//! Below 1100px, or when the `panel-left` button says so, the same list is a
//! 56px strip of icons: headers become hairlines, labels and counts move into
//! tooltips, the machine block is two initials and the engine card is one
//! icon with a dot.

// Driven by `crates/app/tests/gui_app.rs`, which compiles this tree as its
// own crate; see the note in `app.rs`.
#![allow(dead_code)]

use egui::{Align, FontId, Id, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

use super::app::App;
use super::components::{self, ChipTone, GroupHeader, NavRow, RowEnd};
use super::copy_sections as words;
use super::icons::Icon;
use super::nav::{ContainersPage, Group, Route, Section, SettingsAnchor, SettingsSection, WslPage};
use super::sections::{
    self, Chip, Counts, EngineCard, EngineHealth, EngineState, Entry, Trailing, WSL_PLATFORM,
};
use super::theme::{self, radius, size, space, Type};
use super::widgets::{self, Button};

/// Rows are 2px apart.
const ROW_GAP: f32 = 2.0;

/// The id of a sidebar row, so a test — or a shortcut — can put the keyboard
/// focus on it.
pub fn row_id(section: Section) -> Id {
    Id::new(("sb-nav-row", section))
}

/// The id of a group's header.
pub fn header_id(group: Group) -> Id {
    Id::new(("sb-nav-header", group))
}

/// One thing the keyboard can stand on.
#[derive(Clone, Copy, PartialEq)]
enum Stop {
    Row(Section),
    Header(Group),
}

impl Stop {
    fn id(self) -> Id {
        match self {
            Stop::Row(section) => row_id(section),
            Stop::Header(group) => header_id(group),
        }
    }
}

impl App {
    /// What the lists hold, for the counts and dots beside their rows.
    pub fn sidebar_counts(&self) -> Counts {
        Counts {
            jobs: self.data.jobs.len(),
            destinations: self.data.destinations.len(),
            destinations_attention: self
                .data
                .destinations
                .iter()
                .any(|d| self.screens.destinations.failed_probe(d.id)),
            activity_attention: self
                .data
                .events
                .iter()
                .any(|e| e.severity == superbackup_core::state::Severity::Error),
            git: self.screens.git.inventory.as_ref().map(|i| i.repos.len()),
        }
    }

    /// The sidebar as it stands: which groups, which rows, what beside each.
    pub fn sidebar_model(&self) -> sections::Sidebar {
        sections::sidebar(&self.sections.prefs, &self.found, &self.sidebar_counts(), WSL_PLATFORM)
    }

    /// Whether the sidebar is the 56px strip: because the window is narrow,
    /// or because the `panel-left` button was used to say so at any width.
    pub fn sidebar_collapsed(&self, window_width: f32) -> bool {
        self.sections.prefs.sidebar_collapsed.unwrap_or(window_width < size::RAIL_BREAKPOINT)
    }

    /// `Ctrl+B`, and the `panel-left` button.
    pub fn toggle_sidebar(&mut self, window_width: f32) {
        let collapsed = self.sidebar_collapsed(window_width);
        // Back to following the window when that is what the toggle arrives
        // at, so a forced state does not outlive its reason.
        let wanted = !collapsed;
        self.sections.prefs.sidebar_collapsed =
            (wanted != (window_width < size::RAIL_BREAKPOINT)).then_some(wanted);
    }

    pub fn toggle_group(&mut self, group: Group) {
        let folded = self.sections.prefs.is_folded(group);
        self.sections.prefs.set_folded(group, !folded);
    }

    /// Ask for the engine to be started. The daemon does the starting; until
    /// that request exists this notes that it was asked for and looks again.
    pub fn request_engine_start(&mut self) {
        self.engine_start_requested = true;
        self.refresh();
    }

    pub(crate) fn rail(&mut self, ui: &mut Ui, collapsed: bool) {
        ui.spacing_mut().item_spacing.y = 0.0;
        self.machine_block(ui, collapsed);

        let model = self.sidebar_model();
        let card = sections::engine_card(&self.sections.prefs, &self.found, WSL_PLATFORM);
        self.sidebar_keys(ui, &model, collapsed);

        // The foot is pinned: the engine card, then Settings. What is left
        // above it scrolls.
        let card_h = match (&card, collapsed) {
            (None, _) => 0.0,
            (Some(_), true) => size::RAIL_ITEM_H + ROW_GAP,
            (Some(card), false) => card_height(card) + 6.0,
        };
        let foot_h = card_h + size::RAIL_ITEM_H;
        let middle_h = (ui.available_height() - foot_h - space::XS).max(size::RAIL_ITEM_H);

        let current = self.nav.current().section();
        let mut go: Option<Route> = None;
        let mut fold: Option<Group> = None;
        let mut chip_clicked = false;
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), middle_h),
            Layout::top_down(Align::Min),
            |ui| {
                // A 6px bar that is only there while it is being used.
                let mut scroll = egui::style::ScrollStyle::floating();
                scroll.bar_width = 6.0;
                scroll.floating_allocated_width = 0.0;
                scroll.dormant_background_opacity = 0.0;
                scroll.dormant_handle_opacity = 0.0;
                scroll.active_background_opacity = 0.0;
                ui.spacing_mut().scroll = scroll;
                egui::ScrollArea::vertical()
                    .id_salt("sb-rail-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (index, entry) in model.entries.iter().enumerate() {
                            match entry {
                                Entry::Header(header) if collapsed => {
                                    let _ = header;
                                    components::group_rule(ui);
                                }
                                Entry::Header(header) => {
                                    let (clicked, chip) = self.group_header(ui, header);
                                    if clicked {
                                        fold = Some(header.group);
                                    }
                                    chip_clicked |= chip;
                                    ui.add_space(ROW_GAP);
                                }
                                Entry::Row(row) => {
                                    if index > 0 {
                                        ui.add_space(ROW_GAP);
                                    }
                                    if self.sidebar_row(ui, row, row.section == current, collapsed)
                                    {
                                        go = Some(row.section.route());
                                    }
                                }
                            }
                        }
                        // In the strip a folded group still shows its icons:
                        // there is no header left to unfold it with.
                        if collapsed {
                            for header in model.entries.iter().filter_map(|e| match e {
                                Entry::Header(h) if h.folded => Some(h),
                                _ => None,
                            }) {
                                for section in header.group.sections() {
                                    ui.add_space(ROW_GAP);
                                    let row =
                                        sections::Row { section, trailing: Trailing::Nothing };
                                    if self.sidebar_row(ui, &row, section == current, true) {
                                        go = Some(section.route());
                                    }
                                }
                            }
                        }
                    });
            },
        );
        ui.add_space(space::XS);

        if let Some(card) = &card {
            if collapsed {
                if let Some(route) = self.engine_icon(ui, card) {
                    go = Some(route);
                }
                ui.add_space(ROW_GAP);
            } else {
                if let Some(route) = self.engine_card(ui, card) {
                    go = Some(route);
                }
                ui.add_space(6.0);
            }
        }
        if self.sidebar_row(ui, &model.settings, current == Section::Settings, collapsed) {
            go = Some(Section::Settings.route());
        }

        if let Some(group) = fold {
            self.toggle_group(group);
        }
        if chip_clicked {
            self.go_setting(SettingsAnchor::ShowContainers);
        }
        if let Some(route) = go {
            self.go(route);
        }
    }

    /// Up and Down over rows and headers, Home and End, Left and Right to
    /// fold and unfold (`SECTIONS_SPEC.md` §15.2). Enter needs nothing here:
    /// the toolkit already turns it into a click on whatever has the focus.
    fn sidebar_keys(&mut self, ui: &mut Ui, model: &sections::Sidebar, collapsed: bool) {
        let mut stops: Vec<Stop> = Vec::new();
        for entry in &model.entries {
            match entry {
                Entry::Header(header) if !collapsed => stops.push(Stop::Header(header.group)),
                Entry::Header(_) => {}
                Entry::Row(row) => stops.push(Stop::Row(row.section)),
            }
        }
        stops.push(Stop::Row(Section::Settings));

        let Some(at) = stops.iter().position(|s| ui.memory(|m| m.has_focus(s.id()))) else {
            return;
        };
        // Otherwise the toolkit spends the arrows on moving focus by
        // geometry, which lands on whatever is nearest in the content.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                stops[at].id(),
                egui::EventFilter {
                    vertical_arrows: true,
                    horizontal_arrows: true,
                    ..Default::default()
                },
            )
        });
        use egui::{Key, Modifiers};
        let (mut target, mut fold) = (None, None);
        ui.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                target = Some((at + 1).min(stops.len() - 1));
            } else if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                target = Some(at.saturating_sub(1));
            } else if i.consume_key(Modifiers::NONE, Key::Home) {
                target = Some(0);
            } else if i.consume_key(Modifiers::NONE, Key::End) {
                target = Some(stops.len() - 1);
            } else if i.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                fold = Some(true);
            } else if i.consume_key(Modifiers::NONE, Key::ArrowRight) {
                fold = Some(false);
            }
        });
        if let Some(target) = target {
            ui.memory_mut(|m| m.request_focus(stops[target].id()));
        }
        if let (Some(fold), Stop::Header(group)) = (fold, stops[at]) {
            self.sections.prefs.set_folded(group, fold);
        }
    }

    /// Machine identity: 46px, or a 30px tile of two initials in the strip.
    fn machine_block(&mut self, ui: &mut Ui, collapsed: bool) {
        let t = theme::tokens(ui.ctx());
        // The hostname, not the editable label: this answers "which computer
        // am I looking at", and a renamed label would otherwise hide it. The
        // label is still shown when the two differ, since that is exactly
        // when the distinction matters.
        let hostname = self.data.machine_hostname();
        let label = self.data.machine_label();
        let primary = if hostname.is_empty() { label.to_string() } else { hostname.to_string() };
        let id = self.data.machine_slug().to_string();
        let tooltip = format!("{primary} · {id}");

        let clicked = if collapsed {
            ui.add_space(6.0);
            let (block, response) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
            let tile = block.shrink2(Vec2::new(5.0, 0.0));
            if ui.is_rect_visible(tile) {
                ui.painter().rect(
                    tile,
                    egui::CornerRadius::same(7),
                    t.bg_raised,
                    Stroke::new(1.0_f32, t.border_subtle),
                    StrokeKind::Inside,
                );
                let initials: String =
                    primary.chars().filter(|c| c.is_alphanumeric()).take(2).collect();
                let g = ui.fonts(|f| {
                    f.layout_no_wrap(
                        initials.to_uppercase(),
                        FontId::new(11.0, egui::FontFamily::Name("bold".into())),
                        t.text_secondary,
                    )
                });
                ui.painter().galley(tile.center() - g.size() / 2.0, g, t.text_secondary);
                if response.has_focus() {
                    widgets::focus_ring(ui, tile, egui::CornerRadius::same(7));
                }
            }
            ui.add_space(8.0);
            response.on_hover_text(tooltip).clicked()
        } else {
            let (block, response) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::click());
            let rect = block.shrink2(Vec2::new(8.0, 4.0));
            let mut child = ui.new_child(
                egui::UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)),
            );
            child.spacing_mut().item_spacing.y = 0.0;
            widgets::elided(
                &mut child,
                &primary,
                Type::BodyStrong,
                t.text_primary,
                rect.width(),
                false,
            );
            // The slug repeats the machine name before its identifier, which
            // is redundant under a line already showing the name. Show the
            // identifier itself, and the label alongside when it has been
            // changed.
            let compact = id.rsplit('-').next().unwrap_or(&id);
            let secondary = if !label.is_empty() && !label.eq_ignore_ascii_case(&primary) {
                format!("{label} · {compact}")
            } else {
                compact.to_string()
            };
            widgets::elided(
                &mut child,
                &secondary,
                Type::MonoSmall,
                t.text_muted,
                rect.width(),
                false,
            );
            ui.add_space(space::XS);
            response.on_hover_text(tooltip).clicked()
        };
        if clicked {
            self.go(Route::Settings(SettingsSection::General));
        }
    }

    /// A group's header. Returns whether it was clicked, and whether its chip
    /// was.
    fn group_header(&self, ui: &mut Ui, header: &sections::Header) -> (bool, bool) {
        let t = theme::tokens(ui.ctx());
        let chip_text;
        let mut widget = GroupHeader::new(header.group.title())
            .folded(header.folded)
            .dot(header.attention.then_some(t.danger.mark))
            .on(t.bg_rail);
        let tooltip = match &header.chip {
            Some(Chip::Context(context)) => {
                chip_text = context.clone();
                widget = widget.chip(&chip_text, ChipTone::Neutral);
                Some(words::nav::CHIP_CONTEXT_TOOLTIP)
            }
            // An engine that answers and says no is not off, and starting
            // it would change nothing.
            Some(Chip::Off)
                if self.found.docker.as_ref().map(|d| d.state)
                    == Some(EngineState::PermissionDenied) =>
            {
                widget = widget.chip(words::nav::CHIP_REFUSED, ChipTone::Danger);
                Some(words::engine::REFUSED)
            }
            Some(Chip::Off) => {
                widget = widget.chip(words::nav::CHIP_OFF, ChipTone::Danger);
                Some(words::nav::CHIP_OFF_TOOLTIP)
            }
            None => None,
        };
        let response = widget.show_with_id(ui, header_id(header.group));
        if response.gained_focus() {
            response.scroll_to_me(None);
        }
        let response = match tooltip {
            Some(text) => response.on_hover_text(text),
            None => response,
        };
        (response.clicked(), false)
    }

    /// One row. Returns whether it was picked.
    fn sidebar_row(
        &self,
        ui: &mut Ui,
        row: &sections::Row,
        selected: bool,
        collapsed: bool,
    ) -> bool {
        let t = theme::tokens(ui.ctx());
        let count;
        let end = match row.trailing {
            Trailing::Nothing => RowEnd::Nothing,
            Trailing::Count(n) => {
                count = n.to_string();
                RowEnd::Count(&count)
            }
            Trailing::Dot => RowEnd::Dot(t.danger.mark),
        };
        let response = NavRow {
            icon: Some(row.section.icon()),
            label: row.section.title(),
            value: None,
            selected,
            end,
            dirty: false,
            icon_only: collapsed,
            on: t.bg_rail,
            selected_fill: t.rail_selected_bg,
            height: size::RAIL_ITEM_H,
        }
        .show_with_id(ui, row_id(row.section));
        if response.gained_focus() {
            response.scroll_to_me(None);
        }
        let response = if collapsed { response.on_hover_text(row.tooltip()) } else { response };
        response.clicked()
    }

    /// The card at the foot of the sidebar: Docker over WSL. Returns where a
    /// click on it leads.
    fn engine_card(&mut self, ui: &mut Ui, card: &EngineCard) -> Option<Route> {
        let t = theme::tokens(ui.ctx());
        let mut go = None;
        let (rect, _) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), card_height(card)),
            Sense::hover(),
        );
        if !ui.is_rect_visible(rect) {
            return None;
        }
        ui.painter().rect(
            rect,
            radius::PANE,
            t.bg_canvas,
            Stroke::new(1.0_f32, t.border_subtle),
            StrokeKind::Inside,
        );
        let inner = rect.shrink2(Vec2::new(10.0, 8.0));
        let mut y = inner.top();
        let strong =
            |ui: &Ui, text: &str| widgets::galley(ui, text, Type::SmallStrong, t.text_primary);

        if let Some(docker) = &card.docker {
            let half_top = y;
            let line =
                Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), 18.0));
            let (kind, context, second) = match docker {
                Some(view) if view.is_running() => (
                    Some(components::MarkKind::Running),
                    view.context.as_str(),
                    if view.counted {
                        words::engine::running(view.running, view.containers)
                    } else {
                        words::engine::READING.to_string()
                    },
                ),
                Some(view) => (
                    Some(components::MarkKind::Failed),
                    view.context.as_str(),
                    match view.state {
                        EngineState::PermissionDenied => words::engine::REFUSED_SHORT.to_string(),
                        _ => words::engine::NOT_RUNNING.to_string(),
                    },
                ),
                None => (
                    Some(components::MarkKind::Stopped),
                    "",
                    if self.engines.service_account {
                        words::engine::UNSEEN_SHORT.to_string()
                    } else {
                        words::engine::NO_ENGINE_SHORT.to_string()
                    },
                ),
            };
            if let Some(kind) = kind {
                components::paint_mark(ui, Pos2::new(line.left() + 4.0, line.center().y), kind);
            }
            let name = strong(ui, words::engine::DOCKER);
            let name_w = name.size().x;
            let h = name.size().y;
            ui.painter().galley(
                Pos2::new(line.left() + 16.0, line.center().y - h / 2.0),
                name,
                t.text_primary,
            );
            let room = line.width() - 16.0 - name_w - 8.0 - 18.0;
            let context = widgets::elide_to_width(ui, context, Type::MonoSmall, room, false);
            let g = ui.fonts(|f| f.layout_no_wrap(context, FontId::monospace(11.5), t.text_muted));
            let h = g.size().y;
            ui.painter().galley(
                Pos2::new(line.left() + 16.0 + name_w + 8.0, line.center().y - h / 2.0),
                g,
                t.text_muted,
            );
            Icon::ChevronsUpDown.paint(
                ui.painter(),
                Rect::from_min_size(
                    Pos2::new(line.right() - 13.0, line.center().y - 6.5),
                    Vec2::splat(13.0),
                ),
                t.text_muted,
            );
            y += 18.0;
            let second =
                widgets::elide_to_width(ui, &second, Type::Small, inner.width() - 16.0, false);
            let g = widgets::galley(ui, second, Type::Small, t.text_secondary);
            ui.painter().galley(Pos2::new(inner.left() + 16.0, y), g, t.text_secondary);
            y += 16.0;

            // The whole half is the way to the contexts.
            let half = Rect::from_min_max(
                Pos2::new(rect.left(), half_top - 4.0),
                Pos2::new(rect.right(), y + 2.0),
            );
            let response = ui
                .interact(half, Id::new("sb-engine-docker"), Sense::click())
                .on_hover_text(words::engine::SWITCH);
            if response.has_focus() {
                widgets::focus_ring(ui, half.shrink(3.0), radius::CONTROL);
            }
            let popup = Id::new("sb-engine-menu");
            let contexts = docker.as_ref().map(|d| d.contexts.len()).unwrap_or(0);
            if response.clicked() {
                if contexts > 1 {
                    ui.memory_mut(|m| m.toggle_popup(popup));
                } else {
                    self.go_setting(SettingsAnchor::ShowContainers);
                }
            }
            if let Some(view) = docker {
                self.context_menu(ui, popup, &response, view);
            }

            if let Some(view) = docker.as_ref().filter(|v| !v.is_running()) {
                y += 6.0;
                let slot =
                    Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), 26.0));
                if view.can_start && view.state == EngineState::NotRunning {
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(slot));
                    let label = words::engine::start(&view.engine);
                    if Button::secondary(&label)
                        .icon(Icon::Play)
                        .compact()
                        .min_width(slot.width())
                        .show(&mut child)
                        .clicked()
                    {
                        self.request_engine_start();
                    }
                } else {
                    let hint = match view.state {
                        EngineState::PermissionDenied => words::engine::NOT_ALLOWED,
                        _ => words::engine::START_IT,
                    };
                    let g = widgets::galley(ui, hint, Type::Small, t.text_muted);
                    let h = g.size().y;
                    ui.painter().galley(
                        Pos2::new(inner.left() + 16.0, slot.center().y - h / 2.0),
                        g,
                        t.text_muted,
                    );
                }
                y += 26.0;
            }
        }

        if card.docker.is_some() && card.wsl.is_some() {
            y += 7.0;
            ui.painter().rect_filled(
                Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), 1.0)),
                0,
                t.border_subtle,
            );
            y += 8.0;
        }

        if let Some(wsl) = &card.wsl {
            let line =
                Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), 18.0));
            let (kind, version, right) = match wsl {
                Some(view) => (
                    components::MarkKind::Running,
                    view.version.to_string(),
                    words::engine::wsl_running(view.running, view.distributions),
                ),
                None => (
                    components::MarkKind::Stopped,
                    String::new(),
                    words::engine::NO_WSL_SHORT.to_string(),
                ),
            };
            components::paint_mark(ui, Pos2::new(line.left() + 4.0, line.center().y), kind);
            let name = strong(ui, words::engine::WSL);
            let name_w = name.size().x;
            let h = name.size().y;
            ui.painter().galley(
                Pos2::new(line.left() + 16.0, line.center().y - h / 2.0),
                name,
                t.text_primary,
            );
            let g = widgets::galley(ui, version, Type::Small, t.text_muted);
            let h = g.size().y;
            ui.painter().galley(
                Pos2::new(line.left() + 16.0 + name_w + 8.0, line.center().y - h / 2.0),
                g,
                t.text_muted,
            );
            let g = widgets::galley(ui, right, Type::Small, t.text_secondary);
            let (w, h) = (g.size().x, g.size().y);
            ui.painter().galley(
                Pos2::new(line.right() - w, line.center().y - h / 2.0),
                g,
                t.text_secondary,
            );
            let half = Rect::from_min_max(
                Pos2::new(rect.left(), line.top() - 4.0),
                Pos2::new(rect.right(), line.bottom() + 4.0),
            );
            let response = ui.interact(half, Id::new("sb-engine-wsl"), Sense::click());
            if response.has_focus() {
                widgets::focus_ring(ui, half.shrink(3.0), radius::CONTROL);
            }
            if response.clicked() {
                go = Some(Route::Wsl(WslPage::Distributions));
            }
        }
        go
    }

    /// The contexts on this machine, the current one ticked; whether to
    /// follow the `docker` command; and the way to the settings.
    fn context_menu(
        &mut self,
        ui: &mut Ui,
        popup: Id,
        anchor: &egui::Response,
        view: &sections::DockerView,
    ) {
        let t = theme::tokens(ui.ctx());
        let mut choose: Option<String> = None;
        let mut follow: Option<bool> = None;
        let mut settings = false;
        let following = self.sections.prefs.containers.follow_context;
        egui::popup::popup_above_or_below_widget(
            ui,
            popup,
            anchor,
            egui::AboveOrBelow::Above,
            egui::popup::PopupCloseBehavior::CloseOnClick,
            |ui| {
                ui.set_min_width(260.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                for context in &view.contexts {
                    let current = context.name == view.context;
                    let (rect, response) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
                    if response.hovered() {
                        ui.painter().rect_filled(rect, radius::CONTROL, t.bg_surface_hover);
                    }
                    let kind = match context.state {
                        EngineState::Running => components::MarkKind::Running,
                        EngineState::NotRunning => components::MarkKind::Stopped,
                        EngineState::PermissionDenied => components::MarkKind::Failed,
                    };
                    components::paint_mark(
                        ui,
                        Pos2::new(rect.left() + 12.0, rect.center().y),
                        kind,
                    );
                    let g = widgets::galley(ui, &context.name, Type::Body, t.text_primary);
                    let h = g.size().y;
                    ui.painter().galley(
                        Pos2::new(rect.left() + 26.0, rect.center().y - h / 2.0),
                        g,
                        t.text_primary,
                    );
                    if current {
                        Icon::Check.paint(
                            ui.painter(),
                            Rect::from_min_size(
                                Pos2::new(rect.right() - 22.0, rect.center().y - 7.0),
                                Vec2::splat(14.0),
                            ),
                            t.accent,
                        );
                    }
                    let name = context.name.clone();
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::RadioButton,
                            true,
                            current,
                            &name,
                        )
                    });
                    if response.on_hover_text(&context.endpoint).clicked() && !current {
                        choose = Some(context.name.clone());
                    }
                }
                ui.add_space(4.0);
                widgets::divider(ui);
                ui.add_space(4.0);
                let mut on = following;
                if widgets::checkbox(ui, &mut on, words::engine::MENU_FOLLOW, None, true).clicked()
                {
                    follow = Some(on);
                }
                ui.add_space(4.0);
                if widgets::link(ui, words::engine::MENU_SETTINGS).clicked() {
                    settings = true;
                }
            },
        );
        if let Some(name) = choose {
            self.sections.prefs.containers.follow_context = false;
            self.sections.prefs.containers.context = Some(name);
        }
        if let Some(on) = follow {
            self.sections.prefs.containers.follow_context = on;
        }
        if settings {
            self.go_setting(SettingsAnchor::ShowContainers);
        }
    }

    /// The engine card in the 56px strip: one icon, one dot, and the card's
    /// text as the tooltip.
    fn engine_icon(&mut self, ui: &mut Ui, card: &EngineCard) -> Option<Route> {
        let t = theme::tokens(ui.ctx());
        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), size::RAIL_ITEM_H),
            Sense::click(),
        );
        if ui.is_rect_visible(rect) {
            if response.hovered() {
                ui.painter().rect_filled(
                    rect,
                    radius::CONTROL,
                    theme::lerp(t.bg_rail, t.text_primary, 0.05),
                );
            }
            if response.has_focus() {
                widgets::focus_ring(ui, rect.shrink(2.0), radius::CONTROL);
            }
            Icon::Activity.paint(
                ui.painter(),
                Rect::from_center_size(rect.center(), Vec2::splat(16.0)),
                t.text_muted,
            );
            let dot = Pos2::new(rect.right() - 11.5, rect.top() + 9.5);
            ui.painter().circle_filled(dot, 5.0, t.bg_rail);
            match card.health() {
                EngineHealth::Good => ui.painter().circle_filled(dot, 3.5, t.success.mark),
                EngineHealth::Bad => ui.painter().circle_filled(dot, 3.5, t.danger.mark),
                EngineHealth::Nothing => {
                    ui.painter().circle_stroke(dot, 2.75, Stroke::new(1.5_f32, t.text_muted))
                }
            };
        }
        let summary = card.summary_for(self.engines.service_account);
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &summary));
        response.on_hover_text(&summary).clicked().then(|| {
            if card.docker.is_some() {
                Route::Containers(ContainersPage::Containers)
            } else {
                Route::Wsl(WslPage::Distributions)
            }
        })
    }
}

/// The card's height: it is pinned, so the scrolling block above it has to
/// know how much room it takes before anything is drawn.
fn card_height(card: &EngineCard) -> f32 {
    let mut h = 16.0;
    if let Some(docker) = &card.docker {
        h += 18.0 + 16.0;
        if docker.as_ref().is_some_and(|d| !d.is_running()) {
            h += 6.0 + 26.0;
        }
    }
    if card.docker.is_some() && card.wsl.is_some() {
        h += 15.0;
    }
    if card.wsl.is_some() {
        h += 18.0;
    }
    h
}

/// The status bar's Docker and WSL segments, following the visibility of
/// their groups. Returns where a click on one leads.
pub(crate) fn status_segments(app: &App, ui: &mut Ui, room_for_wsl: bool) -> Option<Route> {
    let t = theme::tokens(ui.ctx());
    let card = sections::engine_card(&app.sections.prefs, &app.found, WSL_PLATFORM)?;
    let mut go = None;
    if let Some(Some(docker)) = &card.docker {
        widgets::vertical_rule(ui, 12.0);
        let (colour, line) = if docker.is_running() && !docker.counted {
            (t.success.mark, words::engine::status_docker_reading(&docker.context))
        } else if docker.is_running() {
            (t.success.mark, words::engine::status_docker(&docker.context, docker.running))
        } else if docker.state == EngineState::PermissionDenied {
            (t.danger.mark, words::engine::status_docker_refused(&docker.context))
        } else {
            (t.danger.mark, words::engine::status_docker_off(&docker.context))
        };
        widgets::status_dot(ui, colour, &line, 6.0);
        if widgets::text(ui, &line, Type::Small, t.text_muted).interact(Sense::click()).clicked() {
            go = Some(Route::Containers(ContainersPage::Containers));
        }
    }
    if let (Some(Some(wsl)), true) = (&card.wsl, room_for_wsl) {
        widgets::vertical_rule(ui, 12.0);
        let line = words::engine::status_wsl(wsl.running);
        widgets::status_dot(ui, t.success.mark, &line, 6.0);
        if widgets::text(ui, &line, Type::Small, t.text_muted).interact(Sense::click()).clicked() {
            go = Some(Route::Wsl(WslPage::Distributions));
        }
    }
    go
}
