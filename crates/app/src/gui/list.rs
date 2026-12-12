//! The list pattern (`SECTIONS_SPEC.md` §4): one screen with different
//! columns.
//!
//! Containers, Compose, Images, Volumes, Networks and Distributions are all
//! this: a 34px toolbar that holds either the filter pills or the selection
//! bar and never both, a table whose header sorts, rows of a fixed height so
//! that only the ones on screen are laid out, and a footer.
//!
//! What a screen supplies is its columns, its lines — group rows and data
//! rows, already filtered and in order — and a closure that draws one cell.
//! What it gets back is what the person did: opened a row, or pressed one of
//! the keys of §15.3. Everything that is the same on every list is here:
//! which columns a narrow window drops, ticking and ranges, the focused row
//! and the keys that move it, and keeping it on screen.
//!
//! # Two hundred rows
//!
//! The rows are drawn with `ScrollArea::show_rows`, which lays out the ones
//! in view and nothing else, so a frame costs the same with two hundred
//! containers as with twenty. That is why the row height is a constant and a
//! group row is as tall as a data row.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]

use std::collections::BTreeSet;

use egui::{Align, Color32, Layout, Modifiers, Pos2, Rect, Sense, Stroke, Ui, Vec2};

use super::copy_sections as words;
use super::icons::Icon;
use super::theme::{self, radius, space, Type};
use super::widgets;

/// Every row, data or group. Fixed, so the table can be virtualised.
pub const ROW: f32 = 36.0;
/// The header row.
pub const HEAD: f32 = 30.0;
/// The slot the filter pills and the selection bar share.
pub const TOOLBAR: f32 = 34.0;
/// The footer line.
pub const FOOT: f32 = 26.0;
/// Between columns.
pub const GAP: f32 = 12.0;
/// The tick column.
pub const TICK: f32 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Width {
    Fixed(f32),
    /// A share of what the fixed columns leave, never less than `min`.
    Flex {
        fr: f32,
        min: f32,
    },
}

impl Width {
    fn least(self) -> f32 {
        match self {
            Width::Fixed(w) => w,
            Width::Flex { min, .. } => min,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Column {
    /// The screen's own number for the column; what its cell closure and
    /// its sort are told.
    pub id: usize,
    pub title: &'static str,
    pub width: Width,
    /// 1 is always shown. 3 is the first to go in a narrow window, then 2.
    pub priority: u8,
    pub sortable: bool,
    /// Numbers: right-aligned, header and cells.
    pub right: bool,
}

impl Column {
    pub const fn fixed(id: usize, title: &'static str, width: f32, priority: u8) -> Column {
        Column { id, title, width: Width::Fixed(width), priority, sortable: false, right: false }
    }

    pub const fn flex(id: usize, title: &'static str, fr: f32, min: f32, priority: u8) -> Column {
        Column {
            id,
            title,
            width: Width::Flex { fr, min },
            priority,
            sortable: false,
            right: false,
        }
    }

    pub const fn sortable(mut self) -> Column {
        self.sortable = true;
        self
    }

    pub const fn right(mut self) -> Column {
        self.right = true;
        self
    }
}

/// The columns that fit in `width`, each with the width it gets.
///
/// While the columns' least widths do not fit, the least important are
/// dropped: every priority-3 column, then every priority-2 one. Priority 1
/// is never dropped; in a window too narrow even for those the flexible
/// ones are held at their minimum and the table is clipped at its edge.
pub fn fit(columns: &[Column], width: f32) -> Vec<(Column, f32)> {
    let mut kept: Vec<Column> = columns.to_vec();
    let needs = |kept: &[Column]| {
        kept.iter().map(|c| c.width.least()).sum::<f32>()
            + GAP * kept.len().saturating_sub(1) as f32
    };
    for priority in [3u8, 2] {
        if needs(&kept) <= width {
            break;
        }
        kept.retain(|c| c.priority < priority);
    }
    let spare = (width - needs(&kept)).max(0.0);
    let shares: f32 = kept
        .iter()
        .map(|c| match c.width {
            Width::Flex { fr, .. } => fr,
            Width::Fixed(_) => 0.0,
        })
        .sum();
    kept.into_iter()
        .map(|c| {
            let w = match c.width {
                Width::Fixed(w) => w,
                Width::Flex { fr, min } if shares > 0.0 => min + spare * fr / shares,
                Width::Flex { min, .. } => min,
            };
            (c, w.floor())
        })
        .collect()
}

/// One line of a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// A group row: `proxyman  4`, and on the right what the group is.
    Group { key: String, title: String, count: usize, note: String },
    /// A data row, by the key the screen knows it under.
    Row { key: String, tickable: bool },
}

impl Line {
    pub fn row(key: impl Into<String>) -> Line {
        Line::Row { key: key.into(), tickable: true }
    }

    fn key(&self) -> Option<&str> {
        match self {
            Line::Row { key, .. } => Some(key),
            Line::Group { .. } => None,
        }
    }

    fn tickable(&self) -> Option<&str> {
        match self {
            Line::Row { key, tickable: true } => Some(key),
            _ => None,
        }
    }
}

/// What a list remembers between frames.
#[derive(Debug, Clone, Default)]
pub struct ListState {
    /// Which filter pill is chosen.
    pub filter: usize,
    /// What is typed in the filter field.
    pub query: String,
    /// The sorted column and whether it is descending. `None` is the
    /// screen's own default order.
    pub sort: Option<(usize, bool)>,
    pub ticked: BTreeSet<String>,
    /// The row the keyboard is on.
    pub focus: Option<String>,
    /// Where a Shift-range started.
    anchor: Option<String>,
    /// The keys of the folded groups.
    pub folded: BTreeSet<String>,
    /// The focused row moved by keyboard and must be brought into view.
    reveal: bool,
    offset: f32,
    view: f32,
}

impl ListState {
    pub fn is_ticked(&self, key: &str) -> bool {
        self.ticked.contains(key)
    }

    pub fn clear_ticks(&mut self) {
        self.ticked.clear();
        self.anchor = None;
    }

    /// Forget ticks and focus that name rows which are gone.
    pub fn retain(&mut self, mut exists: impl FnMut(&str) -> bool) {
        self.ticked.retain(|k| exists(k));
        if self.focus.as_deref().is_some_and(|k| !exists(k)) {
            self.focus = None;
        }
        if self.anchor.as_deref().is_some_and(|k| !exists(k)) {
            self.anchor = None;
        }
    }

    /// Whether the header of column `id` shows an arrow, and which.
    pub fn sorted(&self, id: usize) -> Option<bool> {
        match self.sort {
            Some((column, descending)) if column == id => Some(descending),
            _ => None,
        }
    }

    /// Click a header: sort by it, the other way round on a second click.
    pub fn sort_by(&mut self, id: usize, descending_first: bool) {
        self.sort = match self.sort {
            Some((column, descending)) if column == id => Some((id, !descending)),
            _ => Some((id, descending_first)),
        };
    }

    fn tick_range(&mut self, lines: &[Line], from: &str, to: &str) {
        let at = |key: &str| lines.iter().position(|l| l.key() == Some(key));
        let (Some(a), Some(b)) = (at(from), at(to)) else { return };
        for line in &lines[a.min(b)..=a.max(b)] {
            if let Some(key) = line.tickable() {
                self.ticked.insert(key.to_string());
            }
        }
    }

    /// The tri-state of the header checkbox: all, none, or some.
    pub fn all_ticked(&self, lines: &[Line]) -> Option<bool> {
        let total = lines.iter().filter(|l| l.tickable().is_some()).count();
        let ticked =
            lines.iter().filter_map(Line::tickable).filter(|k| self.ticked.contains(*k)).count();
        match ticked {
            0 => Some(false),
            n if n == total => Some(true),
            _ => None,
        }
    }

    pub fn tick_all(&mut self, lines: &[Line]) {
        for key in lines.iter().filter_map(Line::tickable) {
            self.ticked.insert(key.to_string());
        }
    }
}

/// A key of `SECTIONS_SPEC.md` §15.3 that acts on the focused row. What it
/// does is the screen's to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKey {
    /// `S`
    StartStop,
    /// `Shift+R`
    Restart,
    /// `L`
    Logs,
    /// `Ctrl+T`
    Terminal,
}

/// What the person did to the table this frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// A row was opened: `Enter`, or a double click.
    pub open: Option<String>,
    /// A row key was pressed on the focused row.
    pub key: Option<(String, RowKey)>,
    /// A header was clicked: the column's id.
    pub sort: Option<usize>,
}

pub struct Table<'a> {
    pub id: &'a str,
    pub columns: &'a [Column],
    pub lines: &'a [Line],
    /// A tick column, and everything that goes with one.
    pub ticks: bool,
    /// The keyboard is this table's to read: nothing is open over it and no
    /// shell has it.
    pub keys: bool,
    /// The engine is slow to answer: the rows are what they were, at 62%.
    pub dim: bool,
}

impl Table<'_> {
    /// Draw the header and the rows in what is left of `ui`, less `below`
    /// pixels kept for whatever the screen draws under the table.
    ///
    /// `cell` draws one cell: the line's index, the column's id, and a `Ui`
    /// that is exactly the cell.
    pub fn show(
        self,
        ui: &mut Ui,
        state: &mut ListState,
        below: f32,
        mut cell: impl FnMut(&mut Ui, usize, usize),
    ) -> Outcome {
        let t = theme::tokens(ui.ctx());
        let mut outcome = Outcome::default();
        let lines = self.lines;

        if self.keys && ui.memory(|m| m.focused().is_none()) {
            self.read_keys(ui, state, &mut outcome);
        }

        let height = (ui.available_height() - below).max(HEAD + ROW);
        let outer = ui.available_width();
        ui.allocate_ui_with_layout(Vec2::new(outer, height), Layout::top_down(Align::Min), |ui| {
            ui.set_min_height(height);
            widgets::table_frame(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let width = (ui.available_width() - widgets::SCROLL_RESERVE).max(120.0);
                let tick = if self.ticks { TICK + GAP } else { 0.0 };
                let columns = fit(self.columns, width - tick);

                // -- header
                let (head, _) = ui.allocate_exact_size(Vec2::new(width, HEAD), Sense::hover());
                let mut x = head.left();
                if self.ticks {
                    let rect = Rect::from_min_size(Pos2::new(x, head.top()), Vec2::new(TICK, HEAD));
                    let mut child = cell_ui(ui, rect, false);
                    let all = state.all_ticked(lines);
                    let any = lines.iter().any(|l| l.tickable().is_some());
                    if widgets::tri_checkbox(&mut child, all, words::list::SELECT_ALL, any)
                        .clicked()
                    {
                        if all == Some(true) {
                            state.clear_ticks();
                        } else {
                            state.tick_all(lines);
                        }
                    }
                    x += tick;
                }
                for (column, w) in &columns {
                    let rect = Rect::from_min_size(Pos2::new(x, head.top()), Vec2::new(*w, HEAD));
                    let mut child = cell_ui(ui, rect, column.right);
                    if column.sortable {
                        if widgets::sortable_header(
                            &mut child,
                            column.title,
                            state.sorted(column.id),
                        )
                        .clicked()
                        {
                            outcome.sort = Some(column.id);
                        }
                    } else {
                        widgets::table_header(&mut child, column.title, None);
                    }
                    x += w + GAP;
                }
                ui.painter().hline(
                    head.x_range(),
                    head.bottom() - 0.5,
                    Stroke::new(1.0_f32, t.border_subtle),
                );

                // -- rows
                let view = ui.available_height();
                let mut area = egui::ScrollArea::vertical()
                    .id_salt(("list", self.id))
                    .auto_shrink([false, false]);
                if state.reveal {
                    state.reveal = false;
                    let at = state
                        .focus
                        .as_deref()
                        .and_then(|key| lines.iter().position(|l| l.key() == Some(key)));
                    if let Some(index) = at {
                        let top = index as f32 * ROW;
                        let view = if state.view > 0.0 { state.view } else { view };
                        if top < state.offset {
                            area = area.vertical_scroll_offset(top);
                        } else if top + ROW > state.offset + view {
                            area = area.vertical_scroll_offset(top + ROW - view);
                        }
                    }
                }
                let keys_live = self.keys;
                let output = area.show_rows(ui, ROW, lines.len(), |ui, range| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    if self.dim {
                        ui.set_opacity(0.62);
                    }
                    for index in range {
                        let (rect, response) =
                            ui.allocate_exact_size(Vec2::new(width, ROW), Sense::click());
                        match &lines[index] {
                            Line::Group { key, title, count, note } => {
                                if response.clicked() && !state.folded.remove(key) {
                                    state.folded.insert(key.clone());
                                }
                                group_row(
                                    ui,
                                    rect,
                                    &response,
                                    title,
                                    *count,
                                    note,
                                    state.folded.contains(key),
                                );
                            }
                            Line::Row { key, tickable } => {
                                let ticked = state.ticked.contains(key);
                                let focused = state.focus.as_deref() == Some(key.as_str());
                                widgets::row_background(
                                    ui,
                                    rect,
                                    response.hovered(),
                                    ticked,
                                    focused && keys_live,
                                );
                                widgets::row_divider(ui, rect);
                                let mut x = rect.left();
                                if self.ticks {
                                    let at = Rect::from_min_size(
                                        Pos2::new(x, rect.top()),
                                        Vec2::new(TICK, ROW),
                                    );
                                    let mut child = cell_ui(ui, at, false);
                                    if *tickable {
                                        if widgets::tri_checkbox(
                                            &mut child,
                                            Some(ticked),
                                            words::list::SELECT_ROW,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            toggle(state, lines, key, ui.input(|i| i.modifiers));
                                        }
                                    } else {
                                        let (lock, _) = child
                                            .allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                                        Icon::Lock.paint(child.painter(), lock, t.text_disabled);
                                    }
                                    x += tick;
                                }
                                for (column, w) in &columns {
                                    let at = Rect::from_min_size(
                                        Pos2::new(x, rect.top()),
                                        Vec2::new(*w, ROW),
                                    );
                                    let mut child = cell_ui(ui, at, column.right);
                                    cell(&mut child, index, column.id);
                                    x += w + GAP;
                                }
                                if response.double_clicked() {
                                    outcome.open = Some(key.clone());
                                } else if response.clicked() {
                                    let modifiers = ui.input(|i| i.modifiers);
                                    if *tickable
                                        && self.ticks
                                        && (modifiers.shift || modifiers.command)
                                    {
                                        toggle(state, lines, key, modifiers);
                                    } else {
                                        state.anchor = Some(key.clone());
                                    }
                                    state.focus = Some(key.clone());
                                }
                            }
                        }
                    }
                });
                state.offset = output.state.offset.y;
                state.view = output.inner_rect.height();
            });
        });
        outcome
    }

    fn read_keys(&self, ui: &mut Ui, state: &mut ListState, outcome: &mut Outcome) {
        use egui::Key;
        let lines = self.lines;
        let rows: Vec<&str> = lines.iter().filter_map(Line::key).collect();
        if rows.is_empty() {
            return;
        }
        let at = state.focus.as_deref().and_then(|key| rows.iter().position(|k| *k == key));
        let page = ((state.view / ROW).floor() as usize).max(1);
        let pressed = |ui: &mut Ui, modifiers: Modifiers, key: Key| {
            ui.input_mut(|i| i.consume_key(modifiers, key))
        };

        // Movement, with and without Shift.
        let mut target: Option<usize> = None;
        let mut extend = false;
        // With Shift first: a pattern that does not ask for Shift does not
        // mind it either, so the plain arrow would take Shift+arrow.
        for shift in [true, false] {
            let m = if shift { Modifiers::SHIFT } else { Modifiers::NONE };
            let moves: [(Key, Option<usize>); 6] = [
                (Key::ArrowDown, Some(at.map_or(0, |i| (i + 1).min(rows.len() - 1)))),
                (Key::ArrowUp, Some(at.map_or(0, |i| i.saturating_sub(1)))),
                (Key::Home, Some(0)),
                (Key::End, Some(rows.len() - 1)),
                (Key::PageDown, Some(at.map_or(0, |i| (i + page).min(rows.len() - 1)))),
                (Key::PageUp, Some(at.map_or(0, |i| i.saturating_sub(page)))),
            ];
            for (key, to) in moves {
                // Shift+Home and its like are not in the table of keys; only
                // the arrows extend a range.
                if shift && !matches!(key, Key::ArrowDown | Key::ArrowUp) {
                    continue;
                }
                if pressed(ui, m, key) {
                    target = to;
                    extend = shift;
                }
            }
        }
        if let Some(index) = target {
            let key = rows[index].to_string();
            if extend && self.ticks {
                let from =
                    state.anchor.clone().or_else(|| state.focus.clone()).unwrap_or(key.clone());
                state.tick_range(lines, &from, &key);
                state.anchor = Some(from);
            } else {
                state.anchor = Some(key.clone());
            }
            state.focus = Some(key);
            state.reveal = true;
        }

        if self.ticks && pressed(ui, Modifiers::COMMAND, Key::A) {
            state.tick_all(lines);
        }
        if pressed(ui, Modifiers::NONE, Key::Escape) {
            // The ticks first; then what was typed in the filter.
            if !state.ticked.is_empty() {
                state.clear_ticks();
            } else {
                state.query.clear();
            }
        }
        let Some(focus) = state.focus.clone() else { return };
        if !rows.contains(&focus.as_str()) {
            return;
        }
        if self.ticks && pressed(ui, Modifiers::NONE, Key::Space) {
            let tickable = lines.iter().any(|l| l.tickable() == Some(focus.as_str()));
            if tickable && !state.ticked.remove(&focus) {
                state.ticked.insert(focus.clone());
            }
            state.anchor = Some(focus.clone());
        }
        if pressed(ui, Modifiers::NONE, Key::Enter) {
            outcome.open = Some(focus.clone());
        }
        let row_keys = [
            (Modifiers::NONE, Key::S, RowKey::StartStop),
            (Modifiers::SHIFT, Key::R, RowKey::Restart),
            (Modifiers::NONE, Key::L, RowKey::Logs),
            (Modifiers::COMMAND, Key::T, RowKey::Terminal),
        ];
        for (modifiers, key, what) in row_keys {
            if pressed(ui, modifiers, key) {
                outcome.key = Some((focus.clone(), what));
            }
        }
    }
}

/// A click on a row's tick: with Shift, the range from where the last one
/// was; otherwise this row alone.
fn toggle(state: &mut ListState, lines: &[Line], key: &str, modifiers: Modifiers) {
    match (&state.anchor, modifiers.shift) {
        (Some(anchor), true) => {
            let anchor = anchor.clone();
            state.tick_range(lines, &anchor, key);
        }
        _ => {
            if !state.ticked.remove(key) {
                state.ticked.insert(key.to_string());
            }
            state.anchor = Some(key.to_string());
        }
    }
}

/// A `Ui` that is exactly one cell: nothing drawn in it can reach the next.
fn cell_ui(ui: &mut Ui, rect: Rect, right: bool) -> Ui {
    let layout = if right {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing = Vec2::new(space::S, 0.0);
    child
}

fn group_row(
    ui: &Ui,
    rect: Rect,
    response: &egui::Response,
    title: &str,
    count: usize,
    note: &str,
    folded: bool,
) {
    let t = theme::tokens(ui.ctx());
    ui.painter().rect_filled(
        rect,
        0,
        if response.hovered() { t.bg_surface_hover } else { t.bg_raised },
    );
    widgets::row_divider(ui, rect);
    let chevron =
        Rect::from_center_size(Pos2::new(rect.left() + 8.0, rect.center().y), Vec2::splat(12.0));
    let icon = if folded { Icon::ChevronRight } else { Icon::ChevronDown };
    icon.paint(ui.painter(), chevron, t.text_muted);
    let name = widgets::galley(ui, title, Type::SmallStrong, t.text_primary);
    let mut x = rect.left() + 22.0;
    let y = |h: f32| rect.center().y - h / 2.0;
    let name_w = name.size().x;
    ui.painter().galley(Pos2::new(x, y(name.size().y)), name, t.text_primary);
    x += name_w + space::M;
    let n = widgets::galley(ui, count.to_string(), Type::Small, t.text_muted);
    let n_w = n.size().x;
    ui.painter().galley(Pos2::new(x, y(n.size().y)), n, t.text_muted);
    x += n_w + space::XL;
    let room = rect.right() - 12.0 - x;
    if !note.is_empty() && room > 80.0 {
        let shown = widgets::elide_to_width(ui, note, Type::Small, room, false);
        let g = widgets::galley(ui, shown, Type::Small, t.text_muted);
        ui.painter().galley(
            Pos2::new(rect.right() - 12.0 - g.size().x, y(g.size().y)),
            g,
            t.text_muted,
        );
    }
}

// ---------------------------------------------------------------------------
// Toolbar: filter pills, or the selection bar
// ---------------------------------------------------------------------------

/// One filter pill: `Running 5`, with a dot before it when the filter is
/// about a state.
pub struct Pill<'a> {
    pub label: &'a str,
    pub count: usize,
    pub dot: Option<Color32>,
}

/// The id of pill `index` of list `id`, so a test can find it.
pub fn pill_id(id: &str, index: usize) -> egui::Id {
    egui::Id::new(("list-pill", id, index))
}

/// The filter pills, and at the right the field that filters by text.
/// Exactly [`TOOLBAR`] tall.
pub fn pills(ui: &mut Ui, id: &str, state: &mut ListState, pills: &[Pill], hint: &str) {
    let t = theme::tokens(ui.ctx());
    const H: f32 = 26.0;
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), TOOLBAR),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_height(TOOLBAR);
            ui.spacing_mut().item_spacing.x = space::S;
            for (index, pill) in pills.iter().enumerate() {
                let chosen = state.filter == index;
                let colour = if chosen { t.text_primary } else { t.text_secondary };
                let label = widgets::galley(ui, pill.label, Type::SmallStrong, colour);
                let count = widgets::galley(ui, pill.count.to_string(), Type::Small, t.text_muted);
                let dot = if pill.dot.is_some() { 8.0 + 6.0 } else { 0.0 };
                let width = 11.0 + dot + label.size().x + 6.0 + count.size().x + 11.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::new(width, H), Sense::hover());
                let response = ui.interact(rect, pill_id(id, index), Sense::click());
                if ui.is_rect_visible(rect) {
                    let fill = if chosen {
                        t.bg_selected
                    } else if response.hovered() {
                        t.bg_surface_hover
                    } else {
                        Color32::TRANSPARENT
                    };
                    ui.painter().rect(
                        rect,
                        egui::CornerRadius::same(13),
                        fill,
                        Stroke::new(
                            1.0_f32,
                            if chosen { t.border_strong } else { t.border_subtle },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    if response.has_focus() {
                        widgets::focus_ring(ui, rect, egui::CornerRadius::same(13));
                    }
                    let mut x = rect.left() + 11.0;
                    if let Some(colour) = pill.dot {
                        ui.painter().circle_filled(
                            Pos2::new(x + 4.0, rect.center().y),
                            4.0,
                            colour,
                        );
                        x += dot;
                    }
                    let h = label.size().y;
                    let w = label.size().x;
                    ui.painter().galley(Pos2::new(x, rect.center().y - h / 2.0), label, colour);
                    x += w + 6.0;
                    let h = count.size().y;
                    ui.painter().galley(
                        Pos2::new(x, rect.center().y - h / 2.0),
                        count,
                        t.text_muted,
                    );
                }
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::RadioButton,
                        true,
                        chosen,
                        format!("{} {}", pill.label, pill.count),
                    )
                });
                if response.clicked() {
                    state.filter = index;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let width = 200.0_f32.min((ui.available_width() - space::M).max(0.0));
                if width >= 110.0 {
                    widgets::Field::new()
                        .width(width)
                        .placeholder(hint)
                        .announce(hint)
                        .show_with_id(ui, egui::Id::new(("list-filter", id)), &mut state.query);
                }
            });
        },
    );
}

/// The selection bar, in the pills' place: the tri-state box, how many are
/// ticked, a summary, whatever actions the screen has for them, and `Clear`.
/// Exactly [`TOOLBAR`] tall.
pub fn selection_bar(
    ui: &mut Ui,
    state: &mut ListState,
    lines: &[Line],
    summary: &str,
    actions: impl FnOnce(&mut Ui),
) {
    let t = theme::tokens(ui.ctx());
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), TOOLBAR), Sense::hover());
    ui.painter().rect(
        rect,
        radius::CONTROL,
        t.bg_selected,
        Stroke::new(1.0_f32, t.border_subtle),
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink2(Vec2::new(10.0, 0.0));
    let mut ui = ui.new_child(
        egui::UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)),
    );
    ui.set_clip_rect(inner);
    ui.spacing_mut().item_spacing.x = space::M;
    let all = state.all_ticked(lines);
    if widgets::tri_checkbox(&mut ui, all, words::list::SELECT_ALL, true).clicked() {
        if all == Some(true) {
            state.clear_ticks();
        } else {
            state.tick_all(lines);
        }
    }
    widgets::text(
        &mut ui,
        words::list::selected(state.ticked.len()),
        Type::BodyStrong,
        t.text_primary,
    );
    widgets::text(&mut ui, summary, Type::Small, t.text_secondary);
    widgets::vertical_rule(&mut ui, 16.0);
    actions(&mut ui);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if widgets::Button::ghost(words::list::CLEAR).compact().show(ui).clicked() {
            state.clear_ticks();
        }
    });
}

/// The line under a table: what is listed and how fresh it is on the left,
/// the keys on the right when there is room for both.
pub fn footer(ui: &mut Ui, left: &str, warn: bool, hint: &str) {
    let t = theme::tokens(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), FOOT), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let colour = if warn { t.warning.mark } else { t.text_muted };
    let hint_g = widgets::galley(ui, hint, Type::Small, t.text_muted);
    let hint_w = hint_g.size().x;
    let room = rect.width() - 8.0;
    let show_hint = !hint.is_empty() && room > hint_w + 220.0;
    let left_room = if show_hint { room - hint_w - space::XL } else { room };
    let shown = widgets::elide_to_width(ui, left, Type::Small, left_room, false);
    let left_g = widgets::galley(ui, shown, Type::Small, colour);
    let y = |h: f32| rect.center().y - h / 2.0;
    ui.painter().galley(Pos2::new(rect.left() + 4.0, y(left_g.size().y)), left_g, colour);
    if show_hint {
        ui.painter().galley(
            Pos2::new(rect.right() - 4.0 - hint_w, y(hint_g.size().y)),
            hint_g,
            t.text_muted,
        );
    }
}

/// A 26px row action: an icon that says what it does when pointed at, dimmed
/// with the reason when it cannot be done, and a spinner while it is being.
pub fn row_button(ui: &mut Ui, icon: Icon, label: &str, state: ButtonState) -> egui::Response {
    let t = theme::tokens(ui.ctx());
    const SIDE: f32 = 26.0;
    let enabled = matches!(state, ButtonState::Ready | ButtonState::Tinted(_));
    let (rect, response) = ui.allocate_exact_size(
        Vec2::splat(SIDE),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    if ui.is_rect_visible(rect) {
        if enabled && response.hovered() {
            ui.painter().rect_filled(rect, radius::CONTROL, t.bg_surface_hover);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.has_focus() {
            widgets::focus_ring(ui, rect, radius::CONTROL);
        }
        let at = Rect::from_center_size(rect.center(), Vec2::splat(15.0));
        match state {
            ButtonState::Busy => {
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(at));
                widgets::spinner(&mut child, 14.0, t.text_secondary);
            }
            ButtonState::Ready => icon.paint(ui.painter(), at, t.text_secondary),
            ButtonState::Tinted(colour) => icon.paint(ui.painter(), at, colour),
            ButtonState::Dimmed(_) => icon.paint(ui.painter(), at, t.text_disabled),
        }
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    match state {
        ButtonState::Dimmed(reason) => response.on_hover_text(reason),
        _ => response.on_hover_text(label),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ButtonState<'a> {
    Ready,
    /// Ready, and drawn in a colour that says something: the green of Start.
    Tinted(Color32),
    /// Cannot be done now, and why.
    Dimmed(&'a str),
    /// Being done.
    Busy,
}

/// Whether `haystack` contains every word of `query`, whatever the case.
pub fn matches(query: &str, haystack: &[&str]) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let all = haystack.join("\n").to_lowercase();
    query.split_whitespace().all(|word| all.contains(word))
}

/// Where a value that does not fit loses its letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elide {
    /// A name: `proxyman-challtest…`.
    End,
    /// An image or a path, whose start and end both matter:
    /// `ghcr.io/…/pebble-challtestsrv`.
    Middle,
}

/// `value` cut to fit `width`, the way `how` says.
pub fn elide(ui: &Ui, value: &str, ty: Type, width: f32, how: Elide) -> String {
    if how == Elide::Middle {
        return widgets::elide_to_width(ui, value, ty, width, false);
    }
    let font = ty.font();
    let measure = |s: &str| {
        ui.fonts(|f| f.layout_no_wrap(s.to_owned(), font.clone(), Color32::PLACEHOLDER).size().x)
    };
    if measure(value) <= width {
        return value.to_string();
    }
    let chars: Vec<char> = value.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate: String = chars[..mid].iter().collect::<String>() + "…";
        if measure(&candidate) <= width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>() + "…"
}

/// One line of text in a cell: never wraps, never leaves the cell, and says
/// the whole of itself when pointed at if any of it was cut.
pub fn text(ui: &mut Ui, value: &str, ty: Type, colour: Color32, how: Elide) -> egui::Response {
    let width = ui.available_width().max(8.0);
    let shown = elide(ui, value, ty, width, how);
    let g = widgets::galley(ui, shown.clone(), ty, colour);
    let (rect, response) = ui.allocate_exact_size(g.size(), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().galley(rect.min, g, colour);
    }
    if shown != value {
        response.on_hover_text(value)
    } else {
        response
    }
}

/// The same, as something to press: the name that opens a row's page.
pub fn link(ui: &mut Ui, value: &str, tooltip: &str, how: Elide) -> egui::Response {
    let t = theme::tokens(ui.ctx());
    let width = ui.available_width().max(8.0);
    let shown = elide(ui, value, Type::BodyStrong, width, how);
    let size = widgets::galley(ui, shown.clone(), Type::BodyStrong, t.text_primary).size();
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let colour = if response.hovered() { t.text_link } else { t.text_primary };
        let g = widgets::galley(ui, shown, Type::BodyStrong, colour);
        ui.painter().galley(rect.min, g, colour);
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            ui.painter().hline(rect.x_range(), rect.bottom() - 1.0, Stroke::new(1.0_f32, colour));
        }
        if response.has_focus() {
            widgets::focus_ring(ui, rect.expand(2.0), radius::CONTROL);
        }
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, value));
    response.on_hover_text(tooltip)
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLUMNS: [Column; 5] = [
        Column::flex(0, "Name", 1.2, 150.0, 1),
        Column::flex(1, "Image", 1.6, 140.0, 2),
        Column::fixed(2, "State", 128.0, 1),
        Column::fixed(3, "Ports", 112.0, 3),
        Column::fixed(4, "Actions", 120.0, 1),
    ];

    fn ids(columns: &[(Column, f32)]) -> Vec<usize> {
        columns.iter().map(|(c, _)| c.id).collect()
    }

    #[test]
    fn a_wide_table_keeps_every_column_and_shares_out_what_is_left() {
        let columns = fit(&COLUMNS, 1000.0);
        assert_eq!(ids(&columns), [0, 1, 2, 3, 4]);
        let total: f32 = columns.iter().map(|(_, w)| w).sum::<f32>() + GAP * 4.0;
        assert!(total <= 1000.0 && total > 996.0, "{total}");
        assert!(columns[1].1 > columns[0].1, "the larger share is the wider column");
        assert_eq!(columns[2].1, 128.0, "a fixed column is its width");
    }

    #[test]
    fn a_narrow_table_drops_priority_three_and_then_two() {
        assert_eq!(ids(&fit(&COLUMNS, 690.0)), [0, 1, 2, 4]);
        assert_eq!(ids(&fit(&COLUMNS, 500.0)), [0, 2, 4]);
        // Narrower than the columns that are never dropped: they stay, at
        // their least, and the table is clipped rather than emptied.
        let least = fit(&COLUMNS, 200.0);
        assert_eq!(ids(&least), [0, 2, 4]);
        assert_eq!(least[0].1, 150.0);
    }

    fn lines() -> Vec<Line> {
        vec![
            Line::Group { key: "g".into(), title: "shop".into(), count: 2, note: String::new() },
            Line::row("a"),
            Line::row("b"),
            Line::Row { key: "locked".into(), tickable: false },
            Line::row("c"),
        ]
    }

    #[test]
    fn a_range_ticks_what_can_be_ticked_between_its_ends() {
        let mut state = ListState::default();
        state.tick_range(&lines(), "c", "a");
        assert_eq!(state.ticked.iter().map(String::as_str).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert_eq!(state.all_ticked(&lines()), Some(true));
        state.ticked.remove("b");
        assert_eq!(state.all_ticked(&lines()), None);
        state.clear_ticks();
        assert_eq!(state.all_ticked(&lines()), Some(false));
    }

    #[test]
    fn a_row_that_is_gone_takes_its_tick_and_the_focus_with_it() {
        let mut state = ListState::default();
        state.tick_all(&lines());
        state.focus = Some("b".into());
        state.retain(|key| key != "b");
        assert!(!state.is_ticked("b") && state.is_ticked("a"));
        assert_eq!(state.focus, None);
    }

    #[test]
    fn a_second_click_on_a_header_turns_the_order_round() {
        let mut state = ListState::default();
        state.sort_by(3, true);
        assert_eq!(state.sorted(3), Some(true));
        state.sort_by(3, true);
        assert_eq!(state.sorted(3), Some(false));
        state.sort_by(1, false);
        assert_eq!((state.sorted(1), state.sorted(3)), (Some(false), None));
    }

    #[test]
    fn a_filter_matches_every_word_in_any_field_whatever_the_case() {
        assert!(matches("", &["anything"]));
        assert!(matches("PG scratch", &["pg-scratch", "postgres:17"]));
        assert!(matches("5432", &["pg-scratch", "5432"]));
        assert!(!matches("pg redis", &["pg-scratch", "postgres:17"]));
    }
}
