//! The structural components of `SECTIONS_SPEC.md` §3.7 that more than one
//! screen is built from: the folding group header, the sub-navigation, the
//! settings card and its rows, underline tabs, the state mark, and what the
//! two choosers are made of — the choice card, the choice row, the chip and
//! the numbered steps.
//!
//! They are here rather than in [`widgets`](super::widgets) because they are
//! compositions of what is there, and because the job editor and the two
//! choosers are built on them next. Nothing in this module knows what Settings
//! is: it is handed labels, icons and closures, and reports what was clicked.
//!
//! # Using the sub-navigation
//!
//! ```ignore
//! let picked = Subnav::new("job-editor")
//!     .group("Job")                                   // optional headers
//!     .item(SubnavItem::new("Sources").icon(Icon::Folder).value("3 folders"))
//!     .item(SubnavItem::new("Schedule").icon(Icon::Calendar).value("Daily at 02:00").dirty(true))
//!     .show(ui, selected_index);
//! if let Some(index) = picked { selected_index = index; }
//! ```
//!
//! * Items are numbered in the order they were added, headers not counted.
//! * A second line ([`SubnavItem::value`]) on any item makes every row of
//!   that list 46px rather than 30 — the two-line form of S16.
//! * `show` takes the whole height it is offered and scrolls inside it. Put
//!   it in a `ui.horizontal_top` beside the content, as Settings does.
//! * Up and Down move between items, Home and End go to the ends, Enter or
//!   Space picks the focused one. The caller decides what "picked" means.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]

use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Galley, Id, Layout, Pos2, Rect, Response,
    Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, WidgetType,
};

use super::icons::Icon;
use super::theme::{self, radius, size, Tokens, Type};
use super::widgets;

/// Width of the sub-navigation column (`SECTIONS_SPEC.md` §10.1).
pub const SUBNAV_W: f32 = 196.0;
/// A group header, in the sidebar and in a sub-navigation.
pub const GROUP_HEADER_H: f32 = 28.0;
const ROW_GAP: f32 = 2.0;

// ---------------------------------------------------------------------------
// Capitals
// ---------------------------------------------------------------------------

/// A group label: 10.5px capitals, tracked by 0.6px.
///
/// `SPEC.md` says egui cannot track letters; the version in the lockfile can,
/// through a layout job, and capitals without tracking read as shouting.
pub fn caps(ui: &Ui, label: &str, colour: Color32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.append(
        &label.to_uppercase(),
        0.0,
        TextFormat {
            font_id: FontId::new(10.5, FontFamily::Name("bold".into())),
            extra_letter_spacing: 0.6,
            color: colour,
            ..Default::default()
        },
    );
    ui.fonts(|f| f.layout_job(job))
}

// ---------------------------------------------------------------------------
// Group header
// ---------------------------------------------------------------------------

/// A chip on a group header: a short mono label on a raised fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipTone {
    Neutral,
    /// The thing the group is about is off.
    Danger,
}

/// The header of a folding group: capitals on the left, then — from the right
/// — a chevron and an optional chip. The whole header is the click target.
///
/// Height 28; the label sits on the bottom 18 of it, so the 10 above reads as
/// the gap between groups.
pub struct GroupHeader<'a> {
    label: &'a str,
    folded: Option<bool>,
    chip: Option<(&'a str, ChipTone)>,
    dot: Option<Color32>,
    fill: Option<Color32>,
}

impl<'a> GroupHeader<'a> {
    pub fn new(label: &'a str) -> Self {
        GroupHeader { label, folded: None, chip: None, dot: None, fill: None }
    }

    /// Make it fold: a chevron at the right end, down when open and right
    /// when folded, and a header that answers a click. Without this it is a
    /// label and nothing else.
    pub fn folded(mut self, folded: bool) -> Self {
        self.folded = Some(folded);
        self
    }

    pub fn chip(mut self, text: &'a str, tone: ChipTone) -> Self {
        self.chip = Some((text, tone));
        self
    }

    /// A 6px dot after the label: something inside a folded group wants
    /// looking at.
    pub fn dot(mut self, colour: Option<Color32>) -> Self {
        self.dot = colour;
        self
    }

    /// The surface the header sits on, so its hover can be mixed from it.
    pub fn on(mut self, fill: Color32) -> Self {
        self.fill = Some(fill);
        self
    }

    /// Draw it with the id the caller chose, so keyboard focus can be moved
    /// to it by name.
    pub fn show_with_id(self, ui: &mut Ui, id: Id) -> Response {
        let t = theme::tokens(ui.ctx());
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), GROUP_HEADER_H), Sense::hover());
        let sense = if self.folded.is_some() { Sense::click() } else { Sense::hover() };
        let response = ui.interact(rect, id, sense);
        if ui.is_rect_visible(rect) {
            // The label's own line: the bottom 18px.
            let line = Rect::from_min_max(Pos2::new(rect.left(), rect.top() + 10.0), rect.max);
            let hovered = self.folded.is_some() && response.hovered();
            if hovered {
                let base = self.fill.unwrap_or(t.bg_rail);
                ui.painter().rect_filled(
                    line,
                    radius::CONTROL,
                    theme::lerp(base, t.text_primary, 0.05),
                );
            }
            if response.has_focus() {
                widgets::focus_ring(ui, line.shrink(2.0), radius::CONTROL);
            }
            let colour = if hovered { t.text_secondary } else { t.text_muted };
            let label = caps(ui, self.label, colour);
            let label_w = label.size().x;
            let label_h = label.size().y;
            ui.painter().galley(
                Pos2::new(line.left() + 8.0, line.center().y - label_h / 2.0),
                label,
                colour,
            );
            if let Some(dot) = self.dot {
                ui.painter().circle_filled(
                    Pos2::new(line.left() + 8.0 + label_w + 8.0, line.center().y),
                    3.0,
                    dot,
                );
            }
            let mut right = line.right() - 6.0;
            if let Some(folded) = self.folded {
                let icon = if folded { Icon::ChevronRight } else { Icon::ChevronDown };
                icon.paint(
                    ui.painter(),
                    Rect::from_min_size(
                        Pos2::new(right - 12.0, line.center().y - 6.0),
                        Vec2::splat(12.0),
                    ),
                    colour,
                );
                right -= 12.0 + 6.0;
            }
            if let Some((text, tone)) = self.chip {
                let (fill, ink) = match tone {
                    ChipTone::Neutral => (t.bg_raised, t.text_secondary),
                    ChipTone::Danger => (t.danger.tint_bg, t.danger.tint_text),
                };
                let g =
                    ui.fonts(|f| f.layout_no_wrap(text.to_string(), FontId::monospace(10.5), ink));
                let w = g.size().x + 12.0;
                let chip = Rect::from_min_size(
                    Pos2::new(right - w, line.center().y - 8.0),
                    Vec2::new(w, 16.0),
                );
                // A long context name gives way to the label, not the other
                // way round.
                if chip.left() > line.left() + 8.0 + label_w + 6.0 {
                    ui.painter().rect_filled(chip, CornerRadius::same(4), fill);
                    let h = g.size().y;
                    ui.painter().galley(
                        Pos2::new(chip.left() + 6.0, chip.center().y - h / 2.0),
                        g,
                        ink,
                    );
                }
            }
        }
        let label = self.label;
        match self.folded {
            Some(folded) => response.widget_info(|| {
                WidgetInfo::selected(WidgetType::CollapsingHeader, true, !folded, label)
            }),
            None => response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, label)),
        }
        response
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let id = ui.auto_id_with(("group-header", self.label));
        self.show_with_id(ui, id)
    }
}

/// A group header reduced to what a 56px strip has room for: a hairline with
/// 7px above and below.
pub fn group_rule(ui: &mut Ui) {
    let t = theme::tokens(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 15.0), Sense::hover());
    ui.painter().rect_filled(
        Rect::from_min_max(
            Pos2::new(rect.left() + 8.0, rect.center().y - 0.5),
            Pos2::new(rect.right() - 8.0, rect.center().y + 0.5),
        ),
        0,
        t.border_subtle,
    );
}

// ---------------------------------------------------------------------------
// Navigation row
// ---------------------------------------------------------------------------

/// What sits at the right-hand end of a navigation row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RowEnd<'a> {
    Nothing,
    /// A count, in mono.
    Count(&'a str),
    /// A 6px dot.
    Dot(Color32),
}

/// One row of the sidebar or of a sub-navigation: a 16px icon, a label, and
/// something at the right-hand end.
pub struct NavRow<'a> {
    pub icon: Option<Icon>,
    pub label: &'a str,
    /// A second line under the label: makes the row 46px.
    pub value: Option<&'a str>,
    pub selected: bool,
    pub end: RowEnd<'a>,
    /// A 6px accent dot straight after the label: unsaved changes.
    pub dirty: bool,
    /// Icon only, centred, for the collapsed sidebar.
    pub icon_only: bool,
    /// The fill of what the row sits on, and of a selected row.
    pub on: Color32,
    pub selected_fill: Color32,
    pub height: f32,
}

impl NavRow<'_> {
    pub fn show_with_id(self, ui: &mut Ui, id: Id) -> Response {
        let t = theme::tokens(ui.ctx());
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), self.height), Sense::hover());
        let response = ui.interact(rect, id, Sense::click());
        if ui.is_rect_visible(rect) {
            let hovered = response.hovered();
            if self.selected {
                ui.painter().rect_filled(rect, radius::CONTROL, self.selected_fill);
            } else if hovered {
                ui.painter().rect_filled(
                    rect,
                    radius::CONTROL,
                    theme::lerp(self.on, t.text_primary, 0.05),
                );
            }
            if response.has_focus() {
                widgets::focus_ring(ui, rect.shrink(2.0), radius::CONTROL);
            }
            let label_colour =
                if self.selected || hovered { t.text_primary } else { t.text_secondary };
            let icon_colour = if self.selected {
                t.rail_selected_marker
            } else if hovered {
                t.text_secondary
            } else {
                t.text_muted
            };
            let two_line = self.value.is_some();
            let mut x = rect.left() + 8.0;
            if let Some(icon) = self.icon {
                let icon_x = if self.icon_only { rect.center().x - 8.0 } else { x };
                let icon_y = if two_line { rect.top() + 7.0 } else { rect.center().y - 8.0 };
                icon.paint(
                    ui.painter(),
                    Rect::from_min_size(Pos2::new(icon_x, icon_y), Vec2::splat(16.0)),
                    icon_colour,
                );
                x += 16.0 + 10.0;
            }
            if self.icon_only {
                if let RowEnd::Dot(colour) = self.end {
                    // Collapsed, the dot rides the icon's corner; there is no
                    // right-hand end of a label for it to sit at.
                    ui.painter().circle_filled(
                        Pos2::new(rect.center().x + 9.0, rect.center().y - 8.0),
                        3.0,
                        colour,
                    );
                }
            } else {
                // The right-hand end first, so the label knows what is left.
                let mut right = rect.right() - 8.0;
                match self.end {
                    RowEnd::Nothing => {}
                    RowEnd::Count(text) => {
                        let g = ui.fonts(|f| {
                            f.layout_no_wrap(
                                text.to_string(),
                                FontId::monospace(11.5),
                                t.text_muted,
                            )
                        });
                        let (w, h) = (g.size().x, g.size().y);
                        ui.painter().galley(
                            Pos2::new(right - w, rect.center().y - h / 2.0),
                            g,
                            t.text_muted,
                        );
                        right -= w + 8.0;
                    }
                    RowEnd::Dot(colour) => {
                        ui.painter().circle_filled(
                            Pos2::new(right - 3.0, rect.center().y),
                            3.0,
                            colour,
                        );
                        right -= 6.0 + 8.0;
                    }
                }
                let room = (right - x - if self.dirty { 14.0 } else { 0.0 }).max(0.0);
                let style = if self.selected { Type::BodyStrong } else { Type::Body };
                let text = widgets::elide_to_width(ui, self.label, style, room, false);
                let g = widgets::galley(ui, text, style, label_colour);
                let (label_w, label_h) = (g.size().x, g.size().y);
                let label_y =
                    if two_line { rect.top() + 5.0 } else { rect.center().y - label_h / 2.0 };
                ui.painter().galley(Pos2::new(x, label_y), g, label_colour);
                if self.dirty {
                    ui.painter().circle_filled(
                        Pos2::new(x + label_w + 8.0, label_y + label_h / 2.0),
                        3.0,
                        t.accent,
                    );
                }
                if let Some(value) = self.value {
                    let text = widgets::elide_to_width(ui, value, Type::Small, right - x, false);
                    let g = widgets::galley(ui, text, Type::Small, t.text_muted);
                    ui.painter().galley(Pos2::new(x, label_y + label_h), g, t.text_muted);
                }
            }
        }
        let (label, selected) = (self.label, self.selected);
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, label)
        });
        response
    }
}

// ---------------------------------------------------------------------------
// Sub-navigation
// ---------------------------------------------------------------------------

/// One item of a [`Subnav`].
#[derive(Debug, Clone)]
pub struct SubnavItem<'a> {
    title: &'a str,
    icon: Option<Icon>,
    value: Option<&'a str>,
    dirty: bool,
    count: Option<&'a str>,
}

impl<'a> SubnavItem<'a> {
    pub fn new(title: &'a str) -> Self {
        SubnavItem { title, icon: None, value: None, dirty: false, count: None }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The item's current value, on a second line under its title (S16).
    pub fn value(mut self, value: &'a str) -> Self {
        self.value = Some(value);
        self
    }

    /// A 6px accent dot after the title: this part has unsaved changes.
    pub fn dirty(mut self, dirty: bool) -> Self {
        self.dirty = dirty;
        self
    }

    /// A count at the right-hand end.
    pub fn count(mut self, count: &'a str) -> Self {
        self.count = Some(count);
        self
    }
}

enum SubnavEntry<'a> {
    Group(&'a str),
    Item(SubnavItem<'a>),
}

/// A column of items, optionally under group headers, beside a content area.
/// See the module documentation for how to use it.
pub struct Subnav<'a> {
    salt: Id,
    width: f32,
    entries: Vec<SubnavEntry<'a>>,
}

impl<'a> Subnav<'a> {
    /// `id` names this list: two sub-navigations on one screen need two.
    pub fn new(id: impl std::hash::Hash) -> Self {
        Subnav { salt: Id::new(("subnav", id)), width: SUBNAV_W, entries: Vec::new() }
    }

    /// 196 unless said otherwise.
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// A header over the items that follow it. Not a button: sub-navigation
    /// groups do not fold.
    pub fn group(mut self, label: &'a str) -> Self {
        self.entries.push(SubnavEntry::Group(label));
        self
    }

    pub fn item(mut self, item: SubnavItem<'a>) -> Self {
        self.entries.push(SubnavEntry::Item(item));
        self
    }

    /// The id of the `index`-th item's row, for moving keyboard focus to it.
    pub fn item_id(id: impl std::hash::Hash, index: usize) -> Id {
        Id::new(("subnav", id)).with(index)
    }

    /// Draw the column and report the item that was picked this frame, if
    /// one was. `selected` is the item shown as current.
    pub fn show(self, ui: &mut Ui, selected: usize) -> Option<usize> {
        let t = theme::tokens(ui.ctx());
        let count = self.entries.iter().filter(|e| matches!(e, SubnavEntry::Item(_))).count();
        let two_line =
            self.entries.iter().any(|e| matches!(e, SubnavEntry::Item(i) if i.value.is_some()));
        let row_h = if two_line { 46.0 } else { size::RAIL_ITEM_H };
        let salt = self.salt;

        // The keyboard, when one of this list's rows has the focus: Up and
        // Down move it, Home and End go to the ends.
        let focused = (0..count).find(|i| ui.memory(|m| m.has_focus(salt.with(*i))));
        if let Some(at) = focused {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    salt.with(at),
                    egui::EventFilter { vertical_arrows: true, ..Default::default() },
                )
            });
            let target = ui.input_mut(|i| {
                use egui::{Key, Modifiers};
                if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    Some((at + 1).min(count.saturating_sub(1)))
                } else if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    Some(at.saturating_sub(1))
                } else if i.consume_key(Modifiers::NONE, Key::Home) {
                    Some(0)
                } else if i.consume_key(Modifiers::NONE, Key::End) {
                    Some(count.saturating_sub(1))
                } else {
                    None
                }
            });
            if let Some(target) = target {
                ui.memory_mut(|m| m.request_focus(salt.with(target)));
            }
        }

        let mut picked = None;
        ui.allocate_ui_with_layout(
            Vec2::new(self.width, ui.available_height()),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_width(self.width);
                egui::ScrollArea::vertical()
                    .id_salt(salt.with("scroll"))
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                    )
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let mut index = 0;
                        for entry in self.entries {
                            match entry {
                                SubnavEntry::Group(label) => {
                                    GroupHeader::new(label).on(t.bg_canvas).show(ui);
                                    ui.add_space(ROW_GAP);
                                }
                                SubnavEntry::Item(item) => {
                                    let row = NavRow {
                                        icon: item.icon,
                                        label: item.title,
                                        value: item.value,
                                        selected: index == selected,
                                        end: match item.count {
                                            Some(count) => RowEnd::Count(count),
                                            None => RowEnd::Nothing,
                                        },
                                        dirty: item.dirty,
                                        icon_only: false,
                                        on: t.bg_canvas,
                                        // This column sits on the panel, not on
                                        // the shell, so the selected row takes
                                        // the card colour.
                                        selected_fill: t.bg_surface,
                                        height: row_h,
                                    };
                                    let response = row.show_with_id(ui, salt.with(index));
                                    if response.clicked() && index != selected {
                                        picked = Some(index);
                                    }
                                    ui.add_space(ROW_GAP);
                                    index += 1;
                                }
                            }
                        }
                    });
            },
        );
        picked
    }
}

// ---------------------------------------------------------------------------
// Settings card and row
// ---------------------------------------------------------------------------

/// A settings card: one topic. An 18px icon, a title, optionally a line of
/// explanation and something at the right of the header, then rows.
///
/// `bg_surface`, 1px `border_subtle`, radius 10, padding 12 × 16.
pub struct SettingsCard<'a> {
    icon: Icon,
    title: &'a str,
    description: Option<&'a str>,
    title_colour: Option<Color32>,
    icon_colour: Option<Color32>,
    marked: bool,
}

impl<'a> SettingsCard<'a> {
    pub fn new(icon: Icon, title: &'a str) -> Self {
        SettingsCard {
            icon,
            title,
            description: None,
            title_colour: None,
            icon_colour: None,
            marked: false,
        }
    }

    pub fn description(mut self, description: &'a str) -> Self {
        self.description = Some(description);
        self
    }

    pub fn title_colour(mut self, colour: Color32) -> Self {
        self.title_colour = Some(colour);
        self
    }

    pub fn icon_colour(mut self, colour: Color32) -> Self {
        self.icon_colour = Some(colour);
        self
    }

    /// Draw the border in the accent: this is the card a link came for.
    pub fn marked(mut self, marked: bool) -> Self {
        self.marked = marked;
        self
    }

    /// The card with nothing at the right of its header.
    pub fn show<R>(self, ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
        self.show_with(ui, |_| {}, body)
    }

    /// The card, with `trailing` laid out from the right-hand end of its
    /// header: a state, a button.
    pub fn show_with<R>(
        self,
        ui: &mut Ui,
        trailing: impl FnOnce(&mut Ui),
        body: impl FnOnce(&mut Ui) -> R,
    ) -> egui::InnerResponse<R> {
        let t = theme::tokens(ui.ctx());
        let border = if self.marked { t.accent } else { t.border_subtle };
        egui::Frame::new()
            .fill(t.bg_surface)
            .stroke(Stroke::new(1.0_f32, border))
            .corner_radius(radius::CARD)
            .inner_margin(egui::Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;
                self.header(ui, &t, trailing);
                body(ui)
            })
    }

    fn header(&self, ui: &mut Ui, t: &Tokens, trailing: impl FnOnce(&mut Ui)) {
        let id = ui.id().with(("settings-card", self.title));
        let trailing_w = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
        let full = ui.available_width();
        let text_w = (full - 18.0 - 10.0 - trailing_w - 12.0).max(80.0);
        let title_colour = self.title_colour.unwrap_or(t.text_primary);
        let title = widgets::galley(ui, self.title, Type::BodyStrong, title_colour);
        let description = self
            .description
            .map(|d| widgets::galley_wrapped(ui, d, Type::Small, t.text_secondary, text_w));
        let text_h = title.size().y + description.as_ref().map_or(0.0, |g| g.size().y + 1.0);
        let height = text_h.max(size::CONTROL_H_COMPACT);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(full, height), Sense::hover());
        if ui.is_rect_visible(rect) {
            let top = rect.center().y - text_h / 2.0;
            self.icon.paint(
                ui.painter(),
                Rect::from_min_size(
                    Pos2::new(rect.left(), top + title.size().y / 2.0 - 9.0),
                    Vec2::splat(18.0),
                ),
                self.icon_colour.unwrap_or(t.text_secondary),
            );
            let x = rect.left() + 18.0 + 10.0;
            let title_h = title.size().y;
            ui.painter().galley(Pos2::new(x, top), title, title_colour);
            if let Some(g) = description {
                ui.painter().galley(Pos2::new(x, top + title_h + 1.0), g, t.text_secondary);
            }
        }
        let mut child = ui.new_child(
            egui::UiBuilder::new().max_rect(rect).layout(Layout::right_to_left(Align::Center)),
        );
        child.spacing_mut().item_spacing.x = 8.0;
        trailing(&mut child);
        remember_width(ui, id, trailing_w, child.min_rect().width());
    }
}

/// Keep a measured width for the next frame, and ask for that frame when the
/// measurement moved. It converges in one: an idle window is not kept awake.
fn remember_width(ui: &Ui, id: Id, before: f32, now: f32) {
    let now = if now.is_finite() { now.max(0.0) } else { 0.0 };
    if (before - now).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(id, now));
        ui.ctx().request_repaint();
    }
}

/// The 1px rule between the parts of a settings card, with 9px either side.
pub fn settings_rule(ui: &mut Ui) {
    let t = theme::tokens(ui.ctx());
    ui.add_space(9.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0, t.border_subtle);
    ui.add_space(9.0);
}

/// One setting inside a [`SettingsCard`]: a label, one line of explanation
/// under it, and its control at the right-hand edge. A rule separates it from
/// whatever is above.
///
/// The control is whatever `control` adds — a switch, a combo, a segmented
/// control, a number and its unit, two buttons — laid out left to right as
/// anywhere else, and the whole of it is pushed against the right-hand edge.
/// Its width is measured, so the first frame a row is ever drawn its control
/// is laid out unseen and appears on the next. The text wraps in what the
/// control leaves.
pub fn settings_row<R>(
    ui: &mut Ui,
    label: &str,
    description: Option<&str>,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    settings_row_enabled(ui, label, description, true, control)
}

/// The same, with the label dimmed when the setting cannot be changed here.
pub fn settings_row_enabled<R>(
    ui: &mut Ui,
    label: &str,
    description: Option<&str>,
    enabled: bool,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    let t = theme::tokens(ui.ctx());
    settings_rule(ui);
    let id = ui.id().with(("settings-row", label));
    let measured = ui.data(|d| d.get_temp::<Vec2>(id));
    let control_size = measured.unwrap_or(Vec2::new(160.0, size::CONTROL_H));
    let full = ui.available_width();
    // Beside the words while that leaves the words room; under them when it
    // does not — a wide combo in a narrow column, a long button.
    let beside = full - control_size.x - 16.0;
    let stacked = beside < (full * 0.42).max(150.0);
    let text_w = if stacked { full } else { beside }.min(680.0);
    let label_colour = if enabled { t.text_primary } else { t.text_disabled };
    let label_g = widgets::galley_wrapped(ui, label, Type::Body, label_colour, text_w);
    let description_g = description
        .filter(|d| !d.is_empty())
        .map(|d| widgets::galley_wrapped(ui, d, Type::Small, t.text_secondary, text_w));
    let text_h = label_g.size().y + description_g.as_ref().map_or(0.0, |g| g.size().y + 1.0);
    let height = if stacked {
        text_h + 6.0 + control_size.y
    } else {
        text_h.max(size::CONTROL_H).max(control_size.y)
    };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(full, height), Sense::hover());
    if ui.is_rect_visible(rect) {
        let top = if stacked { rect.top() } else { rect.center().y - text_h / 2.0 };
        let label_h = label_g.size().y;
        ui.painter().galley(Pos2::new(rect.left(), top), label_g, label_colour);
        if let Some(g) = description_g {
            ui.painter().galley(Pos2::new(rect.left(), top + label_h + 1.0), g, t.text_secondary);
        }
    }
    let slot = if stacked {
        Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - control_size.y), rect.max)
    } else {
        Rect::from_min_max(
            Pos2::new((rect.right() - control_size.x).max(rect.left()), rect.top()),
            rect.max,
        )
    };
    let mut builder = egui::UiBuilder::new()
        .id_salt(id)
        .max_rect(slot)
        .layout(Layout::left_to_right(Align::Center));
    if measured.is_none() {
        // Not measured yet: lay it out to find its size, and draw it where
        // it belongs on the frame asked for below.
        builder = builder.invisible();
    }
    let mut child = ui.new_child(builder);
    child.spacing_mut().item_spacing.x = 8.0;
    if !enabled {
        child.disable();
    }
    let out = control(&mut child);
    let now = child.min_rect().size();
    let now = Vec2::new(
        if now.x.is_finite() { now.x.max(0.0) } else { 0.0 },
        if now.y.is_finite() { now.y.max(0.0) } else { 0.0 },
    );
    // Kept for the next frame, and that frame asked for when the measurement
    // moved. It converges in one: an idle window is not kept awake.
    if measured.is_none_or(|before| (before - now).length() > 0.5) {
        ui.data_mut(|d| d.insert_temp(id, now));
        ui.ctx().request_repaint();
    }
    out
}

/// A part of a settings card that is not a label-and-control row: a table, a
/// list, a paragraph. Preceded by the same rule a row is.
pub fn settings_block<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    settings_rule(ui);
    let previous = ui.spacing().item_spacing.y;
    let out = ui
        .vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            add(ui)
        })
        .inner;
    ui.spacing_mut().item_spacing.y = previous;
    out
}

/// A bare 36 × 20 switch, for the right-hand end of a settings row. `name` is
/// what a screen reader calls it: the row's label.
pub fn switch(ui: &mut Ui, on: &mut bool, enabled: bool, name: &str) -> Response {
    let t = theme::tokens(ui.ctx());
    let (rect, mut response) = ui.allocate_exact_size(
        Vec2::new(36.0, 20.0),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    if response.clicked() && enabled {
        *on = !*on;
        response.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let cr = CornerRadius::same(10);
        if *on && enabled {
            ui.painter().rect_filled(rect, cr, t.accent_fill);
            ui.painter().circle_filled(
                Pos2::new(rect.right() - 10.0, rect.center().y),
                8.0,
                t.text_oncolor,
            );
        } else {
            let fill = if enabled { t.bg_raised } else { theme::alpha(t.bg_raised, 0.5) };
            ui.painter().rect(
                rect,
                cr,
                fill,
                Stroke::new(1.0_f32, if enabled { t.border_control } else { t.border_subtle }),
                StrokeKind::Inside,
            );
            let knob_x = if *on { rect.right() - 10.0 } else { rect.left() + 10.0 };
            ui.painter().circle_filled(
                Pos2::new(knob_x, rect.center().y),
                8.0,
                if enabled { t.text_secondary } else { t.text_disabled },
            );
        }
        if response.has_focus() {
            widgets::focus_ring(ui, rect, cr);
        }
    }
    let is_on = *on;
    response.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, enabled, is_on, name));
    response
}

// ---------------------------------------------------------------------------
// Underline tabs
// ---------------------------------------------------------------------------

/// Tabs with an underline: height 34, the selected one in `text_primary` over
/// a 2px accent line, a 1px rule under the row. Each tab may carry a count.
/// Returns the tab that was clicked this frame, if it was not already current.
/// `Tab` reaches each tab and Enter or Space chooses it; [`tab_id`] is the id
/// a tab takes the focus under.
pub fn tabs(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    items: &[(&str, Option<usize>)],
    selected: usize,
) -> Option<usize> {
    let t = theme::tokens(ui.ctx());
    let salt = tabs_salt(id);
    let mut picked = None;
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
    let mut x = row.left();
    for (index, (label, count)) in items.iter().enumerate() {
        let current = index == selected;
        let colour = if current { t.text_primary } else { t.text_secondary };
        let label_g = widgets::galley(ui, *label, Type::BodyStrong, colour);
        let count_g = count.map(|n| {
            ui.fonts(|f| f.layout_no_wrap(n.to_string(), FontId::monospace(11.5), t.text_muted))
        });
        let width =
            12.0 + label_g.size().x + count_g.as_ref().map_or(0.0, |g| 7.0 + g.size().x) + 12.0;
        let rect = Rect::from_min_size(Pos2::new(x, row.top()), Vec2::new(width, 34.0));
        let response = ui.interact(rect, salt.with(index), Sense::click());
        if ui.is_rect_visible(rect) {
            let colour = if response.hovered() { t.text_primary } else { colour };
            let label_w = label_g.size().x;
            let h = label_g.size().y;
            ui.painter().galley(
                Pos2::new(rect.left() + 12.0, rect.center().y - h / 2.0),
                label_g,
                colour,
            );
            if let Some(g) = count_g {
                let h = g.size().y;
                ui.painter().galley(
                    Pos2::new(rect.left() + 12.0 + label_w + 7.0, rect.center().y - h / 2.0),
                    g,
                    t.text_muted,
                );
            }
            if current {
                ui.painter().rect_filled(
                    Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - 2.0), rect.max),
                    0,
                    t.accent,
                );
            }
            if response.has_focus() {
                widgets::focus_ring(ui, rect.shrink(3.0), radius::CONTROL);
            }
        }
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, true, current, *label)
        });
        if response.clicked() && !current {
            picked = Some(index);
        }
        x += width + 2.0;
    }
    ui.painter().rect_filled(
        Rect::from_min_max(Pos2::new(row.left(), row.bottom() - 1.0), row.max),
        0,
        t.border_subtle,
    );
    picked
}

fn tabs_salt(id: impl std::hash::Hash) -> Id {
    Id::new(("tabs", id))
}

/// The id of one tab of the [`tabs`] drawn under `id`.
pub fn tab_id(id: impl std::hash::Hash, index: usize) -> Id {
    tabs_salt(id).with(index)
}

// ---------------------------------------------------------------------------
// State mark
// ---------------------------------------------------------------------------

/// How a thing is, for [`state_mark`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    /// A filled dot in the success colour.
    Running,
    /// A 1.5px ring in the muted colour: stopped, exited, not there.
    Stopped,
    Paused,
    Failed,
}

/// Paint the 8px dot of a state mark, centred on `centre`.
pub fn paint_mark(ui: &Ui, centre: Pos2, kind: MarkKind) {
    let t = theme::tokens(ui.ctx());
    match kind {
        MarkKind::Running => ui.painter().circle_filled(centre, 4.0, t.success.mark),
        MarkKind::Paused => ui.painter().circle_filled(centre, 4.0, t.warning.mark),
        MarkKind::Failed => ui.painter().circle_filled(centre, 4.0, t.danger.mark),
        MarkKind::Stopped => {
            ui.painter().circle_stroke(centre, 3.25, Stroke::new(1.5_f32, t.text_muted))
        }
    };
}

/// An 8px dot and a word: `● Running · 6 containers`.
pub fn state_mark(ui: &mut Ui, kind: MarkKind, label: &str, ty: Type) -> Response {
    let t = theme::tokens(ui.ctx());
    let g = widgets::galley(ui, label, ty, t.text_secondary);
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(8.0 + 7.0 + g.size().x, g.size().y.max(8.0)),
        Sense::hover(),
    );
    if ui.is_rect_visible(rect) {
        paint_mark(ui, Pos2::new(rect.left() + 4.0, rect.center().y), kind);
        let h = g.size().y;
        ui.painter().galley(
            Pos2::new(rect.left() + 15.0, rect.center().y - h / 2.0),
            g,
            t.text_secondary,
        );
    }
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, label));
    response
}

// ---------------------------------------------------------------------------
// Choosers: paragraphs with links, choice cards, choice rows, chips, steps
// ---------------------------------------------------------------------------

/// The fill of a selected card, and of a bar that speaks in the accent: the
/// card surface mixed 14% toward the accent, which is what the mockups call
/// `accent-soft`. Lighter than `bg_selected` (20%), so every text colour that
/// passes there passes here.
pub fn accent_soft(t: &Tokens) -> Color32 {
    theme::lerp(t.bg_surface, t.accent, 0.14)
}

/// A rounded rectangle drawn in dashes. egui strokes are solid, so the
/// outline is walked as a polyline and dashed along its length.
pub fn dashed_rect(painter: &egui::Painter, rect: Rect, r: f32, stroke: Stroke) {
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

/// One piece of a paragraph: plain words, a name in mono, or a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Span<'a> {
    Text(&'a str),
    Mono(&'a str),
    Link(&'a str),
}

/// A sentence as spans: what is between a pair of backticks is mono, the rest
/// is plain. There are no links in it; a paragraph with links is written out
/// as spans by whoever knows where they lead.
pub fn spans(text: &str) -> Vec<Span<'_>> {
    text.split('`')
        .enumerate()
        .filter(|(_, part)| !part.is_empty())
        .map(|(index, part)| if index % 2 == 1 { Span::Mono(part) } else { Span::Text(part) })
        .collect()
}

/// The words of a run of spans, for a screen reader.
fn spans_text(spans: &[Span]) -> String {
    spans
        .iter()
        .map(|span| match span {
            Span::Text(text) | Span::Mono(text) | Span::Link(text) => *text,
        })
        .collect()
}

fn spans_galley(ui: &Ui, spans: &[Span], ty: Type, colour: Color32, width: f32) -> Arc<Galley> {
    let t = theme::tokens(ui.ctx());
    let font = ty.font();
    let mut job = LayoutJob::default();
    job.wrap.max_width = width.max(1.0);
    for span in spans {
        let (text, font_id, color) = match span {
            Span::Text(text) => (*text, font.clone(), colour),
            // A hair smaller: the mono face is wider and taller than the
            // text it sits in.
            Span::Mono(text) => (*text, FontId::monospace(font.size - 0.5), colour),
            Span::Link(text) => (*text, font.clone(), t.text_link),
        };
        job.append(text, 0.0, TextFormat { font_id, color, ..Default::default() });
    }
    ui.fonts(|f| f.layout_job(job))
}

/// Paint a paragraph laid out by [`spans_galley`] and make its links answer.
/// Returns the link that was clicked, counted among the links only.
fn paint_spans(
    ui: &mut Ui,
    at: Pos2,
    galley: Arc<Galley>,
    spans: &[Span],
    id: Id,
) -> Option<usize> {
    let t = theme::tokens(ui.ctx());
    // Where each link landed: one rectangle per row it runs across.
    let mut pieces: Vec<(usize, usize, Rect)> = Vec::new();
    let mut link = 0;
    for (section, span) in spans.iter().enumerate() {
        let Span::Link(_) = span else { continue };
        for (row_index, row) in galley.rows.iter().enumerate() {
            let mut span_rect: Option<Rect> = None;
            for glyph in row.glyphs.iter().filter(|g| g.section_index as usize == section) {
                let rect = Rect::from_min_size(
                    Pos2::new(at.x + glyph.pos.x, at.y + row.rect.top()),
                    Vec2::new(glyph.advance_width, row.rect.height()),
                );
                span_rect = Some(span_rect.map_or(rect, |so_far| so_far.union(rect)));
            }
            if let Some(rect) = span_rect {
                pieces.push((link, row_index, rect));
            }
        }
        link += 1;
    }
    ui.painter().galley(at, galley, t.text_primary);
    let labels: Vec<&str> = spans
        .iter()
        .filter_map(|span| match span {
            Span::Link(text) => Some(*text),
            _ => None,
        })
        .collect();
    let mut clicked = None;
    for (link, row, rect) in pieces {
        let response = ui.interact(rect, id.with(("link", link, row)), Sense::click());
        if response.hovered() {
            ui.painter().line_segment(
                [
                    Pos2::new(rect.left(), rect.bottom() - 1.0),
                    Pos2::new(rect.right(), rect.bottom() - 1.0),
                ],
                Stroke::new(1.0_f32, t.text_link),
            );
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.has_focus() {
            widgets::focus_ring(ui, rect, CornerRadius::same(2));
        }
        let label = labels.get(link).copied().unwrap_or_default();
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Link, true, label));
        if response.clicked() {
            clicked = Some(link);
        }
    }
    clicked
}

/// How a found line reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoundTone {
    /// Something to know: muted.
    Info,
    /// It is there and ready: the success colour, with a tick.
    Ready,
    /// Something is missing: the warning colour.
    Missing,
}

impl FoundTone {
    fn colour(self, t: &Tokens) -> Color32 {
        match self {
            FoundTone::Info => t.text_muted,
            FoundTone::Ready => t.success.tint_text,
            FoundTone::Missing => t.warning.tint_text,
        }
    }

    fn icon(self) -> Icon {
        match self {
            FoundTone::Info => Icon::Info,
            FoundTone::Ready => Icon::Check,
            FoundTone::Missing => Icon::AlertTriangle,
        }
    }
}

/// The 34px tile an icon sits in on a choice card or row.
fn icon_tile(ui: &Ui, rect: Rect, icon: Icon, selected: bool, quiet: bool) {
    let t = theme::tokens(ui.ctx());
    if quiet {
        dashed_rect(ui.painter(), rect.shrink(0.5), 8.0, Stroke::new(1.0_f32, t.border_strong));
    } else {
        let border = if selected { t.accent } else { t.border_subtle };
        ui.painter().rect(
            rect,
            CornerRadius::same(8),
            t.bg_raised,
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
    }
    icon.paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(18.0)),
        if selected { t.accent } else { t.text_secondary },
    );
}

/// The surface of a choice card or row: a card, a selected card (the accent
/// as one 2px stroke inside the edge, on the soft accent fill), or an outline
/// in dashes with nothing behind it.
fn choice_surface(ui: &Ui, rect: Rect, selected: bool, dashed: bool, hovered: bool) {
    let t = theme::tokens(ui.ctx());
    if dashed {
        dashed_rect(ui.painter(), rect.shrink(0.5), 10.0, Stroke::new(1.0_f32, t.border_strong));
    } else if selected {
        ui.painter().rect(
            rect,
            radius::CARD,
            accent_soft(&t),
            Stroke::new(2.0_f32, t.accent),
            StrokeKind::Inside,
        );
    } else {
        ui.painter().rect(
            rect,
            radius::CARD,
            if hovered { t.bg_surface_hover } else { t.bg_surface },
            Stroke::new(1.0_f32, t.border_subtle),
            StrokeKind::Inside,
        );
    }
}

/// What a [`ChoiceCard`] reported.
pub struct ChoiceResponse {
    pub response: Response,
    /// A link inside the card's sentence was clicked: its index among the
    /// links.
    pub link: Option<usize>,
}

/// One kind of thing to choose, as a card (`SECTIONS_SPEC.md` §11.1, S15): a
/// 34px icon tile, a title, a sentence, and under a rule a **found line** —
/// what is on this machine of that kind.
///
/// The card does not decide its own size. Cards in a row are the height of
/// the tallest, so the caller asks each for [`ChoiceCard::height`] at the
/// width it will have and then draws them all at one size.
pub struct ChoiceCard<'a> {
    icon: Icon,
    title: &'a str,
    spans: Vec<Span<'a>>,
    found: Option<&'a str>,
    selected: bool,
    dashed: bool,
    quiet: bool,
}

/// The least a choice card is tall, so that a row of short ones still reads
/// as cards.
pub const CHOICE_CARD_MIN_H: f32 = 138.0;

impl<'a> ChoiceCard<'a> {
    /// `body` may name things in backticks; they are set in mono.
    pub fn new(icon: Icon, title: &'a str, body: &'a str) -> Self {
        ChoiceCard {
            icon,
            title,
            spans: spans(body),
            found: None,
            selected: false,
            dashed: false,
            quiet: false,
        }
    }

    /// The sentence written out, for one that has links in it.
    pub fn spans(mut self, spans: Vec<Span<'a>>) -> Self {
        self.spans = spans;
        self
    }

    /// The line under the rule, behind a `scan-search` mark.
    pub fn found(mut self, line: &'a str) -> Self {
        self.found = Some(line);
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// An outline in dashes with no fill: the kind exists but cannot be used
    /// as things are.
    pub fn dashed(mut self, dashed: bool) -> Self {
        self.dashed = dashed;
        self
    }

    /// Not a choice at all: a dashed tile that explains, and whose sentence
    /// may hold links. It cannot be selected and takes no click of its own.
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self.dashed = true;
        self
    }

    fn text_width(width: f32) -> f32 {
        // Padding, the icon tile and its gap, and room for the tick a
        // selected card shows — reserved always, so selecting a card never
        // re-wraps its sentence.
        (width - 28.0 - 34.0 - 12.0 - 22.0).max(60.0)
    }

    fn top_height(&self, ui: &Ui, width: f32) -> f32 {
        let t = theme::tokens(ui.ctx());
        let title = widgets::galley(ui, self.title, Type::H3, t.text_primary).size().y;
        let body =
            spans_galley(ui, &self.spans, Type::Small, t.text_secondary, Self::text_width(width))
                .size()
                .y;
        (title + 3.0 + body).max(34.0)
    }

    fn found_height(&self, ui: &Ui, width: f32) -> f32 {
        let t = theme::tokens(ui.ctx());
        match self.found {
            Some(line) => {
                let text = widgets::galley_wrapped(
                    ui,
                    line,
                    Type::Small,
                    t.text_muted,
                    (width - 28.0 - 20.0).max(60.0),
                );
                // The gap, the rule, the space under it, the line.
                6.0 + 1.0 + 8.0 + text.size().y
            }
            None => 0.0,
        }
    }

    /// How tall the card needs to be at `width`.
    pub fn height(&self, ui: &Ui, width: f32) -> f32 {
        let content = 14.0 + self.top_height(ui, width) + self.found_height(ui, width) + 12.0;
        if self.quiet {
            content
        } else {
            content.max(CHOICE_CARD_MIN_H)
        }
    }

    /// Draw it at exactly `size`, under the id the caller chose so that the
    /// keyboard focus can be sent to it.
    pub fn show(self, ui: &mut Ui, id: Id, size: Vec2) -> ChoiceResponse {
        let t = theme::tokens(ui.ctx());
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let sense = if self.quiet { Sense::hover() } else { Sense::click() };
        let response = ui.interact(rect, id, sense);
        let mut link = None;
        if ui.is_rect_visible(rect) {
            let hovered = !self.quiet && response.hovered();
            choice_surface(ui, rect, self.selected, self.dashed, hovered);
            if response.has_focus() {
                widgets::focus_ring(ui, rect, radius::CARD);
            }
            // A quiet tile is as tall as its row, and its words sit in the
            // middle of it.
            let top = if self.quiet {
                rect.center().y - self.top_height(ui, size.x) / 2.0
            } else {
                rect.top() + 14.0
            };
            let tile = Rect::from_min_size(Pos2::new(rect.left() + 14.0, top), Vec2::splat(34.0));
            icon_tile(ui, tile, self.icon, self.selected, self.quiet);

            let x = tile.right() + 12.0;
            let title_ty = if self.quiet { Type::BodyStrong } else { Type::H3 };
            let title = widgets::galley(ui, self.title, title_ty, t.text_primary);
            let title_h = title.size().y;
            ui.painter().galley(Pos2::new(x, tile.top()), title, t.text_primary);
            if self.selected {
                Icon::CheckCircle.paint(
                    ui.painter(),
                    Rect::from_min_size(
                        Pos2::new(rect.right() - 14.0 - 16.0, tile.top() + title_h / 2.0 - 8.0),
                        Vec2::splat(16.0),
                    ),
                    t.accent,
                );
            }
            let body = spans_galley(
                ui,
                &self.spans,
                Type::Small,
                t.text_secondary,
                Self::text_width(size.x),
            );
            link = paint_spans(ui, Pos2::new(x, tile.top() + title_h + 3.0), body, &self.spans, id);

            if let Some(line) = self.found {
                let colour = if self.selected { t.text_secondary } else { t.text_muted };
                let text = widgets::galley_wrapped(
                    ui,
                    line,
                    Type::Small,
                    colour,
                    (size.x - 28.0 - 20.0).max(60.0),
                );
                // Against the bottom edge, whatever the card's height.
                let found_top = rect.bottom() - 12.0 - text.size().y;
                ui.painter().rect_filled(
                    Rect::from_min_max(
                        Pos2::new(rect.left() + 14.0, found_top - 9.0),
                        Pos2::new(rect.right() - 14.0, found_top - 8.0),
                    ),
                    0,
                    if self.selected { t.border_strong } else { t.border_subtle },
                );
                Icon::ScanSearch.paint(
                    ui.painter(),
                    Rect::from_min_size(
                        Pos2::new(rect.left() + 14.0, found_top + 1.5),
                        Vec2::splat(13.0),
                    ),
                    colour,
                );
                ui.painter().galley(Pos2::new(rect.left() + 14.0 + 20.0, found_top), text, colour);
            }
        }
        let name = match self.found {
            Some(found) => format!("{}. {} {}", self.title, spans_text(&self.spans), found),
            None => format!("{}. {}", self.title, spans_text(&self.spans)),
        };
        let (quiet, selected) = (self.quiet, self.selected);
        response.widget_info(|| {
            if quiet {
                WidgetInfo::labeled(WidgetType::Label, true, &name)
            } else {
                WidgetInfo::selected(WidgetType::RadioButton, true, selected, &name)
            }
        });
        ChoiceResponse { response, link }
    }
}

/// A chip inside a [`ChoiceRow`]: a preset, or one of several ways.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChoiceChip<'a> {
    pub label: &'a str,
    /// Drawn with an accent edge and a tick before the label.
    pub selected: bool,
}

/// What a [`ChoiceRow`] reported.
pub struct ChoiceRowResponse {
    pub response: Response,
    /// A chip was clicked: its index.
    pub chip: Option<usize>,
}

/// One kind of thing to choose, as a row (`SECTIONS_SPEC.md` §12, S17): a
/// radio, a 34px icon tile, a title and a sentence with optional chips under
/// it, and beside them — past a hairline — what is needed before starting and
/// a found line.
///
/// Rows rather than cards because each carries a sentence about
/// prerequisites, and rows keep those sentences aligned and comparable. When
/// the row is too narrow for two columns the second goes under the first.
pub struct ChoiceRow<'a> {
    icon: Icon,
    title: &'a str,
    body: &'a str,
    chips: &'a [ChoiceChip<'a>],
    before_label: &'a str,
    before: &'a str,
    found: Option<(&'a str, FoundTone)>,
    selected: bool,
    dashed: bool,
}

const CHIP_H: f32 = 24.0;
const CHIP_GAP: f32 = 6.0;

impl<'a> ChoiceRow<'a> {
    pub fn new(icon: Icon, title: &'a str, body: &'a str) -> Self {
        ChoiceRow {
            icon,
            title,
            body,
            chips: &[],
            before_label: "",
            before: "",
            found: None,
            selected: false,
            dashed: false,
        }
    }

    pub fn chips(mut self, chips: &'a [ChoiceChip<'a>]) -> Self {
        self.chips = chips;
        self
    }

    /// The second column: a small label and what has to be in hand first.
    pub fn before(mut self, label: &'a str, text: &'a str) -> Self {
        self.before_label = label;
        self.before = text;
        self
    }

    pub fn found(mut self, line: &'a str, tone: FoundTone) -> Self {
        self.found = Some((line, tone));
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// An outline in dashes: the kind cannot be chosen as things are, and the
    /// found line says why. It takes no click.
    pub fn dashed(mut self, dashed: bool) -> Self {
        self.dashed = dashed;
        self
    }

    fn chip_width(ui: &Ui, chip: &ChoiceChip) -> f32 {
        let t = theme::tokens(ui.ctx());
        let text = widgets::galley(ui, chip.label, Type::Small, t.text_secondary).size().x;
        8.0 + if chip.selected { 12.0 + 6.0 } else { 0.0 } + text + 8.0
    }

    /// Where each chip goes, flowing into `width`, and the height of the
    /// flow.
    fn chip_flow(&self, ui: &Ui, width: f32) -> (Vec<Rect>, f32) {
        let mut rects = Vec::with_capacity(self.chips.len());
        let (mut x, mut y) = (0.0_f32, 0.0_f32);
        for chip in self.chips {
            let w = Self::chip_width(ui, chip);
            if x > 0.0 && x + w > width {
                x = 0.0;
                y += CHIP_H + CHIP_GAP;
            }
            rects.push(Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, CHIP_H)));
            x += w + CHIP_GAP;
        }
        let height = if self.chips.is_empty() { 0.0 } else { y + CHIP_H };
        (rects, height)
    }

    /// The id of the `index`-th chip of the row drawn under `id`.
    pub fn chip_id(id: Id, index: usize) -> Id {
        id.with(("chip", index))
    }

    pub fn show(self, ui: &mut Ui, id: Id) -> ChoiceRowResponse {
        let t = theme::tokens(ui.ctx());
        let full = ui.available_width();
        // Radio, gap, tile, gap.
        let lead = 16.0 + 14.0 + 34.0 + 14.0;
        let inner = (full - 28.0 - lead).max(120.0);
        let side_by_side = inner >= 420.0 && !self.before.is_empty();
        let (text_w, before_w) = if side_by_side {
            let shared = inner - 14.0;
            (shared * 1.1 / 2.1, shared / 2.1 - 14.0)
        } else {
            (inner, inner)
        };

        let muted = if self.dashed { t.text_muted } else { t.text_secondary };
        let title_colour = if self.dashed { t.text_secondary } else { t.text_primary };
        let title = widgets::galley(ui, self.title, Type::H3, title_colour);
        let body = widgets::galley_wrapped(ui, self.body, Type::Small, muted, text_w);
        let (chip_rects, chips_h) = self.chip_flow(ui, text_w);
        let text_h =
            title.size().y + 2.0 + body.size().y + if chips_h > 0.0 { 8.0 + chips_h } else { 0.0 };

        let label = widgets::galley(ui, self.before_label, Type::Micro, t.text_muted);
        let before = widgets::galley_wrapped(ui, self.before, Type::Small, muted, before_w);
        let found = self.found.map(|(line, tone)| {
            let colour = tone.colour(&t);
            (
                widgets::galley_wrapped(ui, line, Type::Small, colour, (before_w - 19.0).max(60.0)),
                tone,
                colour,
            )
        });
        let before_h = if self.before.is_empty() {
            0.0
        } else {
            label.size().y
                + 3.0
                + before.size().y
                + found.as_ref().map_or(0.0, |(g, _, _)| 4.0 + g.size().y)
        };

        let content_h = if side_by_side {
            text_h.max(before_h).max(34.0)
        } else {
            (text_h + if before_h > 0.0 { 10.0 + before_h } else { 0.0 }).max(34.0)
        };
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(full, 12.0 + content_h + 12.0), Sense::hover());
        let sense = if self.dashed { Sense::hover() } else { Sense::click() };
        let response = ui.interact(rect, id, sense);
        let mut chip_clicked = None;

        if ui.is_rect_visible(rect) {
            let hovered = !self.dashed && response.hovered();
            choice_surface(ui, rect, self.selected, self.dashed, hovered);
            if response.has_focus() {
                widgets::focus_ring(ui, rect, radius::CARD);
            }
            let top = rect.top() + 12.0;

            // The radio, level with the middle of the icon tile.
            let centre = Pos2::new(rect.left() + 14.0 + 8.0, top + 17.0);
            let ring = if self.selected {
                t.accent
            } else if self.dashed {
                t.border_subtle
            } else {
                t.border_control
            };
            ui.painter().circle(
                centre,
                8.0,
                if self.dashed { t.bg_raised } else { t.bg_input },
                Stroke::new(1.0_f32, ring),
            );
            if self.selected {
                ui.painter().circle_filled(centre, 4.0, t.accent);
            }

            let tile = Rect::from_min_size(
                Pos2::new(rect.left() + 14.0 + 16.0 + 14.0, top),
                Vec2::splat(34.0),
            );
            icon_tile(ui, tile, self.icon, self.selected, false);

            let x = tile.right() + 14.0;
            let title_h = title.size().y;
            ui.painter().galley(Pos2::new(x, top), title, title_colour);
            let body_h = body.size().y;
            ui.painter().galley(Pos2::new(x, top + title_h + 2.0), body, muted);

            let chips_top = top + title_h + 2.0 + body_h + 8.0;
            for (index, (chip, at)) in self.chips.iter().zip(&chip_rects).enumerate() {
                let chip_rect = at.translate(Vec2::new(x, chips_top));
                let chip_response =
                    ui.interact(chip_rect, Self::chip_id(id, index), Sense::click());
                let edge = if chip.selected {
                    t.accent
                } else if chip_response.hovered() {
                    t.border_strong
                } else {
                    t.border_subtle
                };
                ui.painter().rect(
                    chip_rect,
                    radius::BADGE,
                    t.bg_raised,
                    Stroke::new(1.0_f32, edge),
                    StrokeKind::Inside,
                );
                let mut text_x = chip_rect.left() + 8.0;
                if chip.selected {
                    Icon::Check.paint(
                        ui.painter(),
                        Rect::from_min_size(
                            Pos2::new(text_x, chip_rect.center().y - 6.0),
                            Vec2::splat(12.0),
                        ),
                        t.accent,
                    );
                    text_x += 12.0 + 6.0;
                }
                let colour = if chip.selected || chip_response.hovered() {
                    t.text_primary
                } else {
                    t.text_secondary
                };
                let g = widgets::galley(ui, chip.label, Type::Small, colour);
                let h = g.size().y;
                ui.painter().galley(Pos2::new(text_x, chip_rect.center().y - h / 2.0), g, colour);
                if chip_response.has_focus() {
                    widgets::focus_ring(ui, chip_rect, radius::BADGE);
                }
                let (chip_label, on) = (chip.label, chip.selected);
                chip_response
                    .widget_info(|| WidgetInfo::selected(WidgetType::Button, true, on, chip_label));
                if chip_response.clicked() {
                    chip_clicked = Some(index);
                }
            }

            if !self.before.is_empty() {
                let (bx, by) = if side_by_side {
                    let column = x + text_w + 14.0;
                    ui.painter().rect_filled(
                        Rect::from_min_max(
                            Pos2::new(column, top),
                            Pos2::new(column + 1.0, rect.bottom() - 12.0),
                        ),
                        0,
                        t.border_subtle,
                    );
                    (column + 14.0, top)
                } else {
                    (x, top + text_h + 10.0)
                };
                let label_h = label.size().y;
                ui.painter().galley(Pos2::new(bx, by), label, t.text_muted);
                let before_text_h = before.size().y;
                ui.painter().galley(Pos2::new(bx, by + label_h + 3.0), before, muted);
                if let Some((g, tone, colour)) = found {
                    let y = by + label_h + 3.0 + before_text_h + 4.0;
                    tone.icon().paint(
                        ui.painter(),
                        Rect::from_min_size(Pos2::new(bx, y + 1.5), Vec2::splat(13.0)),
                        colour,
                    );
                    ui.painter().galley(Pos2::new(bx + 19.0, y), g, colour);
                }
            }
        }

        let name = match self.found {
            Some((found, _)) => format!("{}. {} {} {}", self.title, self.body, self.before, found),
            None => format!("{}. {} {}", self.title, self.body, self.before),
        };
        let (enabled, selected) = (!self.dashed, self.selected);
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::RadioButton, enabled, selected, &name)
        });
        ChoiceRowResponse { response, chip: chip_clicked }
    }
}

/// A chip: a 13px icon and a short label on the raised fill, 24px high. What
/// a job is of, beside its name.
pub fn chip(ui: &mut Ui, icon: Option<Icon>, label: &str) -> Response {
    let t = theme::tokens(ui.ctx());
    let g = widgets::galley(ui, label, Type::Small, t.text_secondary);
    let icon_w = if icon.is_some() { 13.0 + 6.0 } else { 0.0 };
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(8.0 + icon_w + g.size().x + 8.0, CHIP_H), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect(
            rect,
            radius::BADGE,
            t.bg_raised,
            Stroke::new(1.0_f32, t.border_subtle),
            StrokeKind::Inside,
        );
        if let Some(icon) = icon {
            icon.paint(
                ui.painter(),
                Rect::from_min_size(
                    Pos2::new(rect.left() + 8.0, rect.center().y - 6.5),
                    Vec2::splat(13.0),
                ),
                t.text_secondary,
            );
        }
        let h = g.size().y;
        ui.painter().galley(
            Pos2::new(rect.left() + 8.0 + icon_w, rect.center().y - h / 2.0),
            g,
            t.text_secondary,
        );
    }
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, label));
    response
}

/// The 18px numbered disc of a step: filled with the accent when it is the
/// current one.
pub fn step_disc(ui: &Ui, centre: Pos2, number: usize, current: bool) {
    let t = theme::tokens(ui.ctx());
    let (fill, edge, ink) = if current {
        (t.accent_fill, t.accent_fill_border, t.text_oncolor)
    } else {
        (t.bg_raised, t.border_subtle, t.text_secondary)
    };
    ui.painter().circle(centre, 9.0, fill, Stroke::new(1.0_f32, edge));
    let g = ui.fonts(|f| {
        f.layout_no_wrap(
            number.to_string(),
            FontId::new(11.0, FontFamily::Name("bold".into())),
            ink,
        )
    });
    let size = g.size();
    ui.painter().galley(Pos2::new(centre.x - size.x / 2.0, centre.y - size.y / 2.0), g, ink);
}

/// The width one step's label is given: the wider of its two faces, so that
/// which step is current does not move the ones after it.
fn step_label_width(ui: &Ui, label: &str) -> f32 {
    let t = theme::tokens(ui.ctx());
    widgets::galley(ui, label, Type::Small, t.text_muted)
        .size()
        .x
        .max(widgets::galley(ui, label, Type::SmallStrong, t.text_muted).size().x)
}

/// How wide [`steps`] is for these labels.
pub fn steps_width(ui: &Ui, labels: &[&str]) -> f32 {
    let words: f32 = labels.iter().map(|label| 18.0 + 7.0 + step_label_width(ui, label)).sum();
    words + labels.len().saturating_sub(1) as f32 * (8.0 + 13.0 + 8.0)
}

/// The steps of a page, in a line: `① What › ② Choose and include › ③ Where
/// and when`, the current one in the text colour with its disc filled. Not a
/// control — where a step leads is the page's business — so it is painted
/// into the rectangle it is given, starting at the left edge.
pub fn steps(ui: &mut Ui, rect: Rect, labels: &[&str], current: usize) -> Response {
    let t = theme::tokens(ui.ctx());
    let response = ui.interact(rect, ui.id().with(("steps", labels.len())), Sense::hover());
    if ui.is_rect_visible(rect) {
        let mut x = rect.left();
        let y = rect.center().y;
        for (index, label) in labels.iter().enumerate() {
            if index > 0 {
                x += 8.0;
                Icon::ChevronRight.paint(
                    ui.painter(),
                    Rect::from_min_size(Pos2::new(x, y - 6.5), Vec2::splat(13.0)),
                    t.text_muted,
                );
                x += 13.0 + 8.0;
            }
            let is_current = index == current;
            step_disc(ui, Pos2::new(x + 9.0, y), index + 1, is_current);
            x += 18.0 + 7.0;
            let (ty, colour) = if is_current {
                (Type::SmallStrong, t.text_primary)
            } else {
                (Type::Small, t.text_muted)
            };
            let g = widgets::galley(ui, *label, ty, colour);
            let h = g.size().y;
            ui.painter().galley(Pos2::new(x, y - h / 2.0), g, colour);
            x += step_label_width(ui, label);
        }
    }
    let name = labels
        .get(current)
        .map(|label| format!("Step {} of {}: {label}", current + 1, labels.len()))
        .unwrap_or_default();
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, &name));
    response
}
