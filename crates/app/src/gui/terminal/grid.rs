//! Drawing a terminal's cells.
//!
//! egui has no terminal widget, so this is a painter: background rectangles,
//! then text, then the cursor. The one decision in it worth explaining is how
//! the text is batched.
//!
//! A cell at a time would be two thousand tiny text layouts a frame. A row at
//! a time is the natural unit, but a row laid out as one string is only a
//! grid if every glyph in it is exactly one cell wide — true of the monospace
//! font, and false the moment a character comes from a fallback font (a CJK
//! ideograph, an emoji, a box-drawing character the font lacks) whose advance
//! is whatever that font says. One such glyph and everything after it on the
//! row drifts out of its column.
//!
//! So a row is cut into **runs**: stretches of cells with the same colour and
//! style whose glyphs are all exactly one cell wide. A run is one layout, and
//! a typical row is one to five of them. Anything that does not fit the grid
//! — a wide character, a fallback glyph, a cell with combining marks — is a
//! run of its own, placed at its cell, so it cannot push its neighbours.
//! Layouts are cached by the toolkit, so a row that has not changed costs a
//! hash lookup.
//!
//! Bold is drawn by painting a run twice, one physical pixel apart. The
//! bundled monospace font has one weight, and a synthetic bold that keeps
//! every glyph in its cell is better than a real one that does not.

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontFamily, FontId, Painter, Pos2, Rect, Stroke, Vec2};

use superbackup_core::terminal::{Attrs, Cell, CursorShape, Match, Point, Size, Snapshot};

use super::palette::Palette;

/// The size of a cell, for a font size.
#[derive(Debug, Clone, PartialEq)]
pub struct Metrics {
    pub font: FontId,
    pub cell: Vec2,
    /// How far below the top of its cell a row of text starts.
    text_offset: f32,
}

impl Metrics {
    pub fn measure(ctx: &egui::Context, font_size: f32) -> Metrics {
        let font = FontId::new(font_size, FontFamily::Monospace);
        let (advance, row_height) =
            ctx.fonts(|fonts| (fonts.glyph_width(&font, 'M'), fonts.row_height(&font)));
        // A line is 1.38 times the font size, on whole pixels so that the
        // background rectangles of adjacent rows meet without a seam.
        let pixels = ctx.pixels_per_point().max(0.1);
        let height = ((font_size * 1.38 * pixels).round() / pixels).max(row_height.ceil()).max(1.0);
        Metrics {
            font,
            cell: Vec2::new(advance.max(1.0), height),
            text_offset: ((height - row_height) / 2.0).max(0.0),
        }
    }

    /// The grid that fits in `area`.
    pub fn grid_for(&self, area: Vec2) -> Size {
        let cols = (area.x / self.cell.x).floor().clamp(2.0, 500.0) as u16;
        let rows = (area.y / self.cell.y).floor().clamp(1.0, 300.0) as u16;
        Size { cols, rows }.clamped()
    }

    /// The cell under `pos`, clamped into the grid: `(col, row)`.
    pub fn cell_at(&self, origin: Pos2, pos: Pos2, size: Size) -> (u16, u16) {
        let col = ((pos.x - origin.x) / self.cell.x).floor();
        let row = ((pos.y - origin.y) / self.cell.y).floor();
        (
            col.clamp(0.0, f32::from(size.cols.saturating_sub(1))) as u16,
            row.clamp(0.0, f32::from(size.rows.saturating_sub(1))) as u16,
        )
    }

    pub fn rect(&self, origin: Pos2, col: u16, row: u16, cols: u16) -> Rect {
        Rect::from_min_size(
            Pos2::new(
                origin.x + f32::from(col) * self.cell.x,
                origin.y + f32::from(row) * self.cell.y,
            ),
            Vec2::new(f32::from(cols) * self.cell.x, self.cell.y),
        )
    }
}

/// A stretch of one row's background.
#[derive(Debug, Clone, PartialEq)]
pub struct Fill {
    pub col: u16,
    pub cols: u16,
    pub color: Color32,
}

/// A stretch of one row's text, laid out as one piece.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub col: u16,
    pub cols: u16,
    pub text: String,
    pub fg: Color32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

/// The backgrounds of a row that differ from the terminal's own, merged.
pub fn fills(cells: &[Cell], palette: &Palette) -> Vec<Fill> {
    let mut out: Vec<Fill> = Vec::new();
    for (col, cell) in cells.iter().enumerate() {
        let Some(color) = palette.cell(cell).1 else {
            continue;
        };
        let col = col as u16;
        match out.last_mut() {
            Some(last) if last.color == color && last.col + last.cols == col => last.cols += 1,
            _ => out.push(Fill { col, cols: 1, color }),
        }
    }
    out
}

fn is_blank(cell: &Cell) -> bool {
    cell.ch == ' ' && cell.extra.is_none() && !cell.attrs.contains(Attrs::UNDERLINE)
}

/// The text of a row, cut into runs. `fits` says whether a character's glyph
/// is exactly one cell wide.
pub fn runs(cells: &[Cell], palette: &Palette, fits: &dyn Fn(char) -> bool) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    // The run being built, and the blanks seen since its last character.
    // Blanks are held back so that they join a run only when more text of
    // the same style follows — a run never ends in spaces, and the empty
    // right-hand side of every row costs nothing.
    let mut open: Option<Run> = None;
    let mut blanks: u16 = 0;

    for (col, cell) in cells.iter().enumerate() {
        let col = col as u16;
        if cell.is_continuation() {
            continue;
        }
        if is_blank(cell) {
            if open.is_some() {
                blanks += 1;
            }
            continue;
        }
        let fg = palette.cell(cell).0;
        let bold = cell.attrs.contains(Attrs::BOLD);
        let italic = cell.attrs.contains(Attrs::ITALIC);
        let underline = cell.attrs.contains(Attrs::UNDERLINE);
        let wide = cell.attrs.contains(Attrs::WIDE);
        let on_grid = !wide && cell.extra.is_none() && (cell.ch.is_ascii() || fits(cell.ch));

        let joins = on_grid
            && open.as_ref().is_some_and(|run| {
                run.fg == fg
                    && run.bold == bold
                    && run.italic == italic
                    && run.underline == underline
                    // An underlined run must not be stretched across a gap.
                    && (blanks == 0 || !underline)
                    && run.col + run.cols + blanks == col
            });
        if joins {
            if let Some(run) = open.as_mut() {
                run.text.extend(std::iter::repeat_n(' ', usize::from(blanks)));
                run.text.push(cell.ch);
                run.cols += blanks + 1;
            }
            blanks = 0;
            continue;
        }

        out.extend(open.take());
        blanks = 0;
        let mut text = String::new();
        cell.push_text(&mut text);
        let run = Run { col, cols: if wide { 2 } else { 1 }, text, fg, bold, italic, underline };
        if on_grid {
            open = Some(run);
        } else {
            out.push(run);
        }
    }
    out.extend(open);
    out
}

/// The columns of `line` that a selection from `a` to `b` covers, inclusive.
pub fn selected_columns(line: u64, a: Point, b: Point, cols: u16) -> Option<(u16, u16)> {
    let (start, end) = if a <= b { (a, b) } else { (b, a) };
    if line < start.line || line > end.line || cols == 0 {
        return None;
    }
    let last = cols - 1;
    let from = if line == start.line { start.col.min(last) } else { 0 };
    let to = if line == end.line { end.col.min(last) } else { last };
    (from <= to).then_some((from, to))
}

/// Everything [`paint`] draws.
pub struct View<'a> {
    pub snapshot: &'a Snapshot,
    pub palette: &'a Palette,
    pub metrics: &'a Metrics,
    /// The top-left corner of the first cell.
    pub origin: Pos2,
    /// Whether this terminal has the keyboard: a solid cursor or a hollow one.
    pub focused: bool,
    pub selection: Option<(Point, Point)>,
    pub matches: &'a [Match],
    pub current: Option<Match>,
    pub scrollbar: Color32,
}

fn job(text: &str, font: &FontId, color: Color32, italic: bool, underline: bool) -> LayoutJob {
    LayoutJob::single_section(
        text.to_owned(),
        TextFormat {
            font_id: font.clone(),
            color,
            italics: italic,
            underline: if underline { Stroke::new(1.0_f32, color) } else { Stroke::NONE },
            ..TextFormat::default()
        },
    )
}

fn paint_run(painter: &Painter, view: &View<'_>, row: u16, run: &Run, color: Color32) {
    let metrics = view.metrics;
    let mut pos = metrics.rect(view.origin, run.col, row, run.cols).min;
    pos.y += metrics.text_offset;
    let galley =
        painter.layout_job(job(&run.text, &metrics.font, color, run.italic, run.underline));
    if run.bold {
        let pixel = 1.0 / painter.ctx().pixels_per_point().max(0.1);
        painter.galley(pos + Vec2::new(pixel, 0.0), galley.clone(), color);
    }
    painter.galley(pos, galley, color);
}

/// Repaint `cols` cells of a row on a new background and in one colour: how
/// the block cursor and the current search hit are drawn.
fn overpaint(
    painter: &Painter,
    view: &View<'_>,
    row: u16,
    col: u16,
    cols: u16,
    bg: Color32,
    fg: Color32,
) {
    let size = view.snapshot.size;
    if row >= size.rows || col >= size.cols {
        return;
    }
    let cols = cols.min(size.cols - col).max(1);
    painter.rect_filled(view.metrics.rect(view.origin, col, row, cols), 0, bg);
    let cells = &view.snapshot.row(row)[usize::from(col)..usize::from(col + cols)];
    for (at, cell) in (col..).zip(cells.iter()) {
        if !cell.is_continuation() && !(cell.ch == ' ' && cell.extra.is_none()) {
            let mut text = String::new();
            cell.push_text(&mut text);
            let run = Run {
                col: at,
                cols: 1,
                text,
                fg,
                bold: cell.attrs.contains(Attrs::BOLD),
                italic: cell.attrs.contains(Attrs::ITALIC),
                underline: false,
            };
            paint_run(painter, view, row, &run, fg);
        }
    }
}

/// Draw the terminal. The painter's clip rectangle is the caller's business.
pub fn paint(painter: &Painter, view: &View<'_>) {
    let snapshot = view.snapshot;
    let metrics = view.metrics;
    let size = snapshot.size;
    let cell_width = metrics.cell.x;

    // Backgrounds, then highlights, so text is always on top of both.
    for row in 0..size.rows {
        for fill in fills(snapshot.row(row), view.palette) {
            painter.rect_filled(metrics.rect(view.origin, fill.col, row, fill.cols), 0, fill.color);
        }
    }
    for hit in view.matches {
        if let Some(row) = snapshot.row_of(hit.start.line) {
            let cols = hit.cols.min(size.cols.saturating_sub(hit.start.col));
            if cols > 0 && Some(*hit) != view.current {
                painter.rect_filled(
                    metrics.rect(view.origin, hit.start.col, row, cols),
                    0,
                    view.palette.match_bg,
                );
            }
        }
    }
    if let Some((a, b)) = view.selection {
        for row in 0..size.rows {
            if let Some((from, to)) = selected_columns(snapshot.line_of(row), a, b, size.cols) {
                painter.rect_filled(
                    metrics.rect(view.origin, from, row, to - from + 1),
                    0,
                    view.palette.selection,
                );
            }
        }
    }

    // Measure under one hold of the font lock, paint after it is released:
    // laying a run out takes the same lock.
    let font = &metrics.font;
    let rows: Vec<Vec<Run>> = painter.fonts(|fonts| {
        let fits = |c: char| (fonts.glyph_width(font, c) - cell_width).abs() < 0.05;
        (0..size.rows).map(|row| runs(snapshot.row(row), view.palette, &fits)).collect()
    });
    for (row, runs) in rows.iter().enumerate() {
        for run in runs {
            paint_run(painter, view, row as u16, run, run.fg);
        }
    }

    if let Some(hit) = view.current {
        if let Some(row) = snapshot.row_of(hit.start.line) {
            overpaint(
                painter,
                view,
                row,
                hit.start.col,
                hit.cols,
                view.palette.match_current_bg,
                view.palette.match_current_fg,
            );
        }
    }

    if let Some(cursor) = snapshot.cursor.filter(|c| c.row < size.rows && c.col < size.cols) {
        let wide = snapshot
            .row(cursor.row)
            .get(usize::from(cursor.col))
            .is_some_and(|cell| cell.attrs.contains(Attrs::WIDE));
        let rect = metrics.rect(view.origin, cursor.col, cursor.row, if wide { 2 } else { 1 });
        let color = view.palette.cursor;
        if !view.focused {
            painter.rect_stroke(
                rect.shrink(0.5),
                0,
                Stroke::new(1.0_f32, color),
                egui::StrokeKind::Inside,
            );
        } else {
            match cursor.shape {
                CursorShape::Block => {
                    overpaint(painter, view, cursor.row, cursor.col, 1, color, view.palette.bg);
                }
                CursorShape::Underline => {
                    let bar =
                        Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - 2.0), rect.max);
                    painter.rect_filled(bar, 0, color);
                }
                CursorShape::Bar => {
                    let bar =
                        Rect::from_min_max(rect.min, Pos2::new(rect.left() + 2.0, rect.bottom()));
                    painter.rect_filled(bar, 0, color);
                }
            }
        }
    }

    // Where the view is in the history, when it is not at the end of it.
    let scroll = snapshot.scroll;
    if scroll.len > 0 && scroll.offset > 0 {
        let rows = usize::from(size.rows);
        let total = (scroll.len + rows) as f32;
        let track = Rect::from_min_size(
            Pos2::new(view.origin.x + f32::from(size.cols) * cell_width + 2.0, view.origin.y),
            Vec2::new(4.0, f32::from(size.rows) * metrics.cell.y),
        );
        let height = (track.height() * rows as f32 / total).max(16.0).min(track.height());
        let top_line = (scroll.len - scroll.offset.min(scroll.len)) as f32;
        let y = track.top() + (track.height() - height) * top_line / (scroll.len as f32);
        painter.rect_filled(
            Rect::from_min_size(Pos2::new(track.left(), y), Vec2::new(4.0, height)),
            2,
            view.scrollbar,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::theme::Tokens;
    use superbackup_core::terminal::{Emulator, Size};

    fn palette() -> Palette {
        Palette::from_tokens(&Tokens::dark())
    }

    fn row(bytes: &[u8]) -> Vec<Cell> {
        let mut emulator = Emulator::new(Size { cols: 40, rows: 2 });
        emulator.process(bytes);
        emulator.snapshot().row(0).to_vec()
    }

    fn every_glyph_fits(_: char) -> bool {
        true
    }

    fn no_fallback_glyph_fits(_: char) -> bool {
        false
    }

    #[test]
    fn a_plain_line_is_one_run_and_ends_at_its_last_character() {
        let runs = runs(&row(b"  git status  "), &palette(), &every_glyph_fits);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].col, 2);
        assert_eq!(runs[0].text, "git status");
        assert_eq!(runs[0].cols, 10);
    }

    #[test]
    fn an_empty_row_is_no_runs_at_all() {
        assert!(runs(&row(b""), &palette(), &every_glyph_fits).is_empty());
        assert!(fills(&row(b""), &palette()).is_empty());
    }

    #[test]
    fn a_change_of_colour_or_weight_starts_a_new_run_where_it_happens() {
        let cells = row(b"PS> \x1b[32mgit\x1b[0m \x1b[1mstatus\x1b[0m");
        let palette = palette();
        let runs = runs(&cells, &palette, &every_glyph_fits);
        let summary: Vec<(u16, &str, bool)> =
            runs.iter().map(|r| (r.col, r.text.as_str(), r.bold)).collect();
        assert_eq!(summary, vec![(0, "PS>", false), (4, "git", false), (8, "status", true)]);
        assert_eq!(runs[1].fg, palette.ansi[2]);
        assert_eq!(runs[0].fg, palette.fg);
    }

    /// The reason runs exist: a glyph from a fallback font must not shift the
    /// text after it out of its columns.
    #[test]
    fn a_glyph_that_is_not_one_cell_wide_is_placed_on_its_own() {
        let cells = row("ab→cd".as_bytes());
        let runs = runs(&cells, &palette(), &no_fallback_glyph_fits);
        let summary: Vec<(u16, &str)> = runs.iter().map(|r| (r.col, r.text.as_str())).collect();
        assert_eq!(summary, vec![(0, "ab"), (2, "→"), (3, "cd")]);
    }

    #[test]
    fn a_wide_character_takes_two_cells_and_the_text_after_it_starts_two_along() {
        let cells = row("a漢b".as_bytes());
        let runs = runs(&cells, &palette(), &every_glyph_fits);
        let summary: Vec<(u16, u16, &str)> =
            runs.iter().map(|r| (r.col, r.cols, r.text.as_str())).collect();
        assert_eq!(summary, vec![(0, 1, "a"), (1, 2, "漢"), (3, 1, "b")]);
    }

    #[test]
    fn backgrounds_are_merged_along_a_row_and_the_terminals_own_is_not_painted() {
        let cells = row(b"ab\x1b[41mcd  ef\x1b[0mgh\x1b[44mi");
        let palette = palette();
        assert_eq!(
            fills(&cells, &palette),
            vec![
                Fill { col: 2, cols: 6, color: palette.ansi[1] },
                Fill { col: 10, cols: 1, color: palette.ansi[4] },
            ]
        );
    }

    #[test]
    fn an_underline_is_not_stretched_across_a_gap() {
        let cells = row(b"\x1b[4mab\x1b[0m   \x1b[4mcd\x1b[0m");
        let runs = runs(&cells, &palette(), &every_glyph_fits);
        assert_eq!(runs.len(), 2);
        assert!(runs.iter().all(|run| run.underline && run.cols == 2));
    }

    #[test]
    fn a_selection_covers_the_tail_of_its_first_line_and_the_head_of_its_last() {
        let a = Point { line: 10, col: 5 };
        let b = Point { line: 12, col: 3 };
        assert_eq!(selected_columns(9, a, b, 80), None);
        assert_eq!(selected_columns(10, a, b, 80), Some((5, 79)));
        assert_eq!(selected_columns(11, a, b, 80), Some((0, 79)));
        assert_eq!(selected_columns(12, a, b, 80), Some((0, 3)));
        assert_eq!(selected_columns(13, a, b, 80), None);
        // Dragged upwards, it is the same selection.
        assert_eq!(selected_columns(10, b, a, 80), Some((5, 79)));
        // And on one line it is the cells between, inclusive.
        let c = Point { line: 10, col: 9 };
        assert_eq!(selected_columns(10, c, a, 80), Some((5, 9)));
    }

    #[test]
    fn a_selection_made_when_the_terminal_was_wider_is_clipped_to_it() {
        let a = Point { line: 1, col: 100 };
        let b = Point { line: 1, col: 120 };
        assert_eq!(selected_columns(1, a, b, 80), Some((79, 79)));
    }

    fn metrics() -> Metrics {
        Metrics {
            font: FontId::new(13.0, FontFamily::Monospace),
            cell: Vec2::new(8.0, 18.0),
            text_offset: 1.0,
        }
    }

    #[test]
    fn the_grid_is_as_many_whole_cells_as_fit() {
        let m = metrics();
        assert_eq!(m.grid_for(Vec2::new(805.0, 370.0)), Size { cols: 100, rows: 20 });
        // Never nothing: a shell cannot be told its terminal has no size.
        assert_eq!(m.grid_for(Vec2::new(0.0, 0.0)), Size { cols: 2, rows: 1 });
        assert_eq!(m.grid_for(Vec2::new(-50.0, f32::NAN)), Size { cols: 2, rows: 1 });
    }

    #[test]
    fn a_pointer_outside_the_grid_is_the_nearest_cell_inside_it() {
        let m = metrics();
        let size = Size { cols: 80, rows: 24 };
        let origin = Pos2::new(100.0, 50.0);
        assert_eq!(m.cell_at(origin, Pos2::new(100.0, 50.0), size), (0, 0));
        assert_eq!(m.cell_at(origin, Pos2::new(123.9, 67.9), size), (2, 0));
        assert_eq!(m.cell_at(origin, Pos2::new(124.0, 68.0), size), (3, 1));
        assert_eq!(m.cell_at(origin, Pos2::new(-500.0, -500.0), size), (0, 0));
        assert_eq!(m.cell_at(origin, Pos2::new(9_000.0, 9_000.0), size), (79, 23));
    }
}
