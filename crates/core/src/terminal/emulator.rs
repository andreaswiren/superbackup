//! The screen a shell thinks it is drawing on.
//!
//! A shell does not send text; it sends a program for a 1978 video terminal —
//! "move to row 4, switch to green, erase to the end of the line" — and
//! something has to run that program to find out what the screen says. That
//! is [`Emulator`]: bytes in, a grid of styled cells out.
//!
//! The interpreting is `vt100`'s (see [`crate::terminal`] for why that crate).
//! What this file adds is what a terminal *panel* needs around it:
//!
//! * **Answers.** Some of what arrives is a question — "where is the cursor?",
//!   "what are you?" — and the asker waits for the reply. The Windows
//!   pseudoconsole asks both the moment it starts and, on current builds,
//!   stalls for seconds if nobody answers. [`Emulator::process`] returns the
//!   bytes to send back.
//! * **A copy that can be drawn without holding a lock.** [`Snapshot`] is the
//!   visible grid, the cursor and the modes, owned outright, so the window
//!   takes it in one short critical section and paints at its leisure while
//!   the shell carries on writing.
//! * **Lines with identities.** A selection or a search result has to keep
//!   pointing at the same line while output scrolls past and old lines fall
//!   off the top of the scrollback. Rows are therefore addressed by a
//!   [`LineId`] that never changes for the life of the line, rather than by
//!   "the fifth row from the top", which means something else a moment later.

use std::num::NonZeroU16;

/// How many lines of history a terminal keeps.
///
/// The same order as other terminals' defaults. Each kept line costs memory
/// in proportion to how much of it was written — rows are trimmed as they
/// leave the screen — so a history full of short prompts is cheap and a
/// history of 200-column log lines is a few tens of megabytes per pane.
pub const SCROLLBACK_LINES: usize = 10_000;

/// The longest window title a program can set.
///
/// A title is drawn in a tab. One megabyte of it, from a program having a bad
/// day or a file being `cat`ed that happens to contain `ESC ] 0 ;`, is not.
const MAX_TITLE_CHARS: usize = 200;

/// The most search hits reported. A search for `e` in ten thousand lines is a
/// mistake, not a request for a hundred thousand highlights.
pub const MAX_MATCHES: usize = 5_000;

/// A terminal's dimensions in character cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

impl Size {
    pub const DEFAULT: Size = Size { cols: 80, rows: 24 };

    /// A size every layer below will accept.
    ///
    /// At least 2 × 1, because a zero dimension is a division by zero in half
    /// the programs that might be running; at most 500 × 300, because the
    /// grid is allocated eagerly and a pane is never that large.
    pub fn clamped(self) -> Size {
        Size { cols: self.cols.clamp(2, 500), rows: self.rows.clamp(1, 300) }
    }

    fn non_zero(self) -> (NonZeroU16, NonZeroU16) {
        let size = self.clamped();
        (
            NonZeroU16::new(size.rows).unwrap_or(NonZeroU16::MIN),
            NonZeroU16::new(size.cols).unwrap_or(NonZeroU16::MIN),
        )
    }
}

/// A cell's colour, as the program asked for it.
///
/// Deliberately not resolved to red, green and blue here. What "the default
/// foreground" and "colour 4" look like is the window's decision — it has a
/// theme, and this crate does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Color {
    /// The terminal's own foreground or background.
    #[default]
    Default,
    /// One of the 256 palette entries; 0–15 are the ANSI colours.
    Indexed(u8),
    /// 24-bit colour.
    Rgb(u8, u8, u8),
}

impl From<vt100::Color> for Color {
    fn from(color: vt100::Color) -> Color {
        match color {
            vt100::Color::Default => Color::Default,
            vt100::Color::Idx(index) => Color::Indexed(index),
            vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
        }
    }
}

/// How a cell's text is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Attrs(u8);

impl Attrs {
    pub const BOLD: Attrs = Attrs(1);
    pub const DIM: Attrs = Attrs(1 << 1);
    pub const ITALIC: Attrs = Attrs(1 << 2);
    pub const UNDERLINE: Attrs = Attrs(1 << 3);
    /// Foreground and background swapped.
    pub const INVERSE: Attrs = Attrs(1 << 4);
    /// The left half of a character two cells wide.
    pub const WIDE: Attrs = Attrs(1 << 5);
    /// The right half of one. Nothing is drawn here; the cell to the left
    /// covers it.
    pub const WIDE_CONTINUATION: Attrs = Attrs(1 << 6);

    pub fn contains(self, other: Attrs) -> bool {
        self.0 & other.0 == other.0
    }

    fn with(self, other: Attrs, on: bool) -> Attrs {
        if on {
            Attrs(self.0 | other.0)
        } else {
            self
        }
    }
}

/// One character cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// The character, or a space for an empty cell.
    pub ch: char,
    /// Combining marks that follow `ch`, in the rare cell that has any. Kept
    /// out of line so that the common cell is a `char` and not an allocation.
    pub extra: Option<Box<str>>,
    pub fg: Color,
    pub bg: Color,
    pub attrs: Attrs,
}

impl Cell {
    pub const BLANK: Cell =
        Cell { ch: ' ', extra: None, fg: Color::Default, bg: Color::Default, attrs: Attrs(0) };

    /// Whether this cell is the right half of a wide character.
    pub fn is_continuation(&self) -> bool {
        self.attrs.contains(Attrs::WIDE_CONTINUATION)
    }

    /// Append the cell's text to `out`.
    pub fn push_text(&self, out: &mut String) {
        if self.is_continuation() {
            return;
        }
        out.push(self.ch);
        if let Some(extra) = &self.extra {
            out.push_str(extra);
        }
    }

    fn from_vt(cell: &vt100::Cell) -> Cell {
        let mut chars = cell.contents().chars();
        let ch = chars.next().unwrap_or(' ');
        let rest = chars.as_str();
        let attrs = Attrs::default()
            .with(Attrs::BOLD, cell.bold())
            .with(Attrs::DIM, cell.dim())
            .with(Attrs::ITALIC, cell.italic())
            .with(Attrs::UNDERLINE, cell.underline())
            .with(Attrs::INVERSE, cell.inverse())
            .with(Attrs::WIDE, cell.is_wide())
            .with(Attrs::WIDE_CONTINUATION, cell.is_wide_continuation());
        Cell {
            ch,
            extra: (!rest.is_empty()).then(|| rest.into()),
            fg: cell.fgcolor().into(),
            bg: cell.bgcolor().into(),
            attrs,
        }
    }
}

/// The shape a program asked the cursor to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorShape {
    #[default]
    Block,
    Underline,
    Bar,
}

/// Where the cursor is, in the visible grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub row: u16,
    pub col: u16,
    pub shape: CursorShape,
}

/// Which mouse events a program asked to be told about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MouseMode {
    /// None. The mouse belongs to the terminal: it selects and scrolls.
    #[default]
    None,
    /// Button presses only (X10).
    Press,
    /// Presses and releases.
    PressRelease,
    /// Those, and movement while a button is held.
    ButtonMotion,
    /// Those, and all movement.
    AnyMotion,
}

/// How mouse events are to be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MouseEncoding {
    /// Three bytes; cannot express a column past 223.
    #[default]
    Default,
    /// The same, with coordinates as UTF-8.
    Utf8,
    /// `ESC [ < b ; x ; y M`. What everything modern asks for.
    Sgr,
}

/// The switches a program can flip that change how input is sent to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modes {
    pub application_cursor: bool,
    pub application_keypad: bool,
    pub bracketed_paste: bool,
    /// A full-screen program has the display. There is no scrollback to
    /// scroll, so the wheel is the program's.
    pub alternate_screen: bool,
    pub mouse: MouseMode,
    pub mouse_encoding: MouseEncoding,
    /// The program wants to be told when the terminal gains and loses focus.
    pub focus_events: bool,
}

/// A line's permanent address.
///
/// Counted from the first line this terminal ever showed, including the ones
/// that have since fallen off the top of the scrollback. It never changes for
/// a given line, so it can be held across output.
pub type LineId = u64;

/// One cell's address: a line and a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    pub line: LineId,
    pub col: u16,
}

/// Where the view is in the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Scroll {
    /// Lines scrolled back from the live screen; 0 is "at the bottom".
    pub offset: usize,
    /// Lines of history there are to scroll through.
    pub len: usize,
}

/// One search hit: `cols` cells starting at `start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub start: Point,
    pub cols: u16,
}

/// Everything needed to draw the terminal, owned by whoever asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub size: Size,
    /// `size.rows × size.cols` cells, row by row.
    pub cells: Vec<Cell>,
    /// For each row, whether it continues onto the next without a line break.
    pub wrapped: Vec<bool>,
    /// `None` when the program hid it, or it is scrolled out of view.
    pub cursor: Option<Cursor>,
    pub title: String,
    pub scroll: Scroll,
    /// The [`LineId`] of the first visible row.
    pub top_line: LineId,
    pub modes: Modes,
    /// Changes whenever anything above might have.
    pub generation: u64,
}

impl Snapshot {
    /// One row's cells. Empty for a row that does not exist.
    pub fn row(&self, row: u16) -> &[Cell] {
        let cols = usize::from(self.size.cols);
        let start = usize::from(row) * cols;
        self.cells.get(start..start + cols).unwrap_or(&[])
    }

    /// One row as text, without the trailing blanks.
    pub fn row_text(&self, row: u16) -> String {
        let mut text = String::new();
        for cell in self.row(row) {
            cell.push_text(&mut text);
        }
        text.truncate(text.trim_end().len());
        text
    }

    /// The whole visible screen as text, one line per row.
    pub fn text(&self) -> String {
        let rows: Vec<String> = (0..self.size.rows).map(|row| self.row_text(row)).collect();
        rows.join("\n").trim_end().to_string()
    }

    /// The [`LineId`] of a visible row.
    pub fn line_of(&self, row: u16) -> LineId {
        self.top_line + u64::from(row)
    }

    /// The visible row a line is on, if it is on screen.
    pub fn row_of(&self, line: LineId) -> Option<u16> {
        let row = line.checked_sub(self.top_line)?;
        u16::try_from(row).ok().filter(|row| *row < self.size.rows)
    }
}

/// The word under a column, as an inclusive range of columns.
///
/// "Word" as a terminal means it: a path, a URL, an option or an identifier
/// is one thing to double-click, so the characters that hold those together
/// count as part of the word. A blank selects only itself.
pub fn word_bounds(cells: &[Cell], col: u16) -> (u16, u16) {
    fn is_word(cell: &Cell) -> bool {
        cell.is_continuation() || cell.ch.is_alphanumeric() || "_-./\\~:@%+#=?&".contains(cell.ch)
    }
    let at = usize::from(col);
    let Some(cell) = cells.get(at) else {
        return (col, col);
    };
    if !is_word(cell) {
        return (col, col);
    }
    let mut start = at;
    while start > 0 && is_word(&cells[start - 1]) {
        start -= 1;
    }
    let mut end = at;
    while end + 1 < cells.len() && is_word(&cells[end + 1]) {
        end += 1;
    }
    (start as u16, end as u16)
}

/// What the interpreter tells us about that is not on the screen.
#[derive(Debug, Default)]
struct Events {
    title: String,
    /// Bytes to send back to the program, in answer to what it asked.
    replies: Vec<u8>,
    /// Lines that have left the top of the scrollback for good.
    dropped: u64,
    focus_events: bool,
    /// How many times the program has rung the bell.
    bells: u64,
}

impl vt100::Callbacks for Events {
    fn audible_bell(&mut self, _: &mut vt100::Screen) {
        self.bells += 1;
    }

    fn visual_bell(&mut self, _: &mut vt100::Screen) {
        self.bells += 1;
    }

    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        self.title = String::from_utf8_lossy(title)
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_TITLE_CHARS)
            .collect();
    }

    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        i1: Option<u8>,
        _i2: Option<u8>,
        params: &[&[u16]],
        c: char,
    ) {
        let first = params.first().and_then(|p| p.first()).copied().unwrap_or(0);
        match (i1, c) {
            // Device status: "are you there?"
            (None, 'n') if first == 5 => self.replies.extend_from_slice(b"\x1b[0n"),
            // Cursor position report. The Windows pseudoconsole asks this
            // before it does anything else and waits for the answer.
            (None, 'n') if first == 6 => {
                let (row, col) = screen.cursor_position();
                self.replies.extend_from_slice(
                    format!("\x1b[{};{}R", u32::from(row) + 1, u32::from(col) + 1).as_bytes(),
                );
            }
            // Primary device attributes: "what are you?" A VT100 with the
            // advanced video option, which is the modest and true answer for
            // an emulator of this size. Current Windows builds ask this at
            // startup and again at exit, and wait on it both times.
            (None, 'c') if first == 0 => self.replies.extend_from_slice(b"\x1b[?1;2c"),
            // Secondary device attributes: terminal type and version.
            (Some(b'>'), 'c') if first == 0 => self.replies.extend_from_slice(b"\x1b[>0;0;0c"),
            // Focus reporting, on and off.
            (Some(b'?'), 'h' | 'l') if params.iter().any(|p| p.first() == Some(&1004)) => {
                self.focus_events = c == 'h';
            }
            _ => {}
        }
    }

    fn on_scroll(&mut self, _: vt100::capture::RowContents<'_>, alternate_screen: bool) {
        // The alternate screen has no history; a row scrolling off it is not
        // a line of ours going away.
        if !alternate_screen {
            self.dropped += 1;
        }
    }
}

/// A terminal's state: the grid, the history, the modes.
pub struct Emulator {
    parser: vt100::Parser<Events>,
    generation: u64,
}

impl std::fmt::Debug for Emulator {
    /// The size and nothing else. The grid is somebody's terminal contents,
    /// which have no business in a log line.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Emulator").field("size", &self.size()).finish_non_exhaustive()
    }
}

impl Emulator {
    pub fn new(size: Size) -> Emulator {
        let (rows, cols) = size.non_zero();
        Emulator {
            parser: vt100::Parser::new_with_callbacks(
                rows,
                cols,
                SCROLLBACK_LINES,
                Events::default(),
            ),
            generation: 0,
        }
    }

    /// Interpret output from the program, and return what to say back.
    ///
    /// The reply is usually empty. When it is not, it has to be written to
    /// the program's input promptly: the asker is waiting.
    pub fn process(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.parser.process(bytes);
        self.generation += 1;
        std::mem::take(&mut self.parser.callbacks_mut().replies)
    }

    pub fn size(&self) -> Size {
        let (rows, cols) = self.parser.screen().size();
        Size { cols: cols.get(), rows: rows.get() }
    }

    /// Change the grid's dimensions.
    ///
    /// Rows are truncated or padded, not re-wrapped: a line that was broken
    /// at 80 columns stays broken there when the pane grows to 120. Shells
    /// redraw their prompt after a resize and full-screen programs redraw
    /// everything, so in practice it is old output that keeps its old shape.
    pub fn resize(&mut self, size: Size) {
        let (rows, cols) = size.non_zero();
        self.parser.set_size(rows, cols);
        self.generation += 1;
    }

    pub fn title(&self) -> &str {
        &self.parser.callbacks().title
    }

    /// How many times the program has rung the bell, ever.
    ///
    /// A count and not a flag, so that whoever shows it decides what
    /// "since I last looked" means: there is no sound to make here, only a
    /// tab to mark.
    pub fn bells(&self) -> u64 {
        self.parser.callbacks().bells
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn modes(&self) -> Modes {
        let screen = self.parser.screen();
        Modes {
            application_cursor: screen.application_cursor(),
            application_keypad: screen.application_keypad(),
            bracketed_paste: screen.bracketed_paste(),
            alternate_screen: screen.alternate_screen(),
            mouse: match screen.mouse_protocol_mode() {
                vt100::MouseProtocolMode::None => MouseMode::None,
                vt100::MouseProtocolMode::Press => MouseMode::Press,
                vt100::MouseProtocolMode::PressRelease => MouseMode::PressRelease,
                vt100::MouseProtocolMode::ButtonMotion => MouseMode::ButtonMotion,
                vt100::MouseProtocolMode::AnyMotion => MouseMode::AnyMotion,
            },
            mouse_encoding: match screen.mouse_protocol_encoding() {
                vt100::MouseProtocolEncoding::Default => MouseEncoding::Default,
                vt100::MouseProtocolEncoding::Utf8 => MouseEncoding::Utf8,
                vt100::MouseProtocolEncoding::Sgr => MouseEncoding::Sgr,
            },
            focus_events: self.parser.callbacks().focus_events,
        }
    }

    /// Where the view is in the history.
    pub fn scroll(&self) -> Scroll {
        let screen = self.parser.screen();
        Scroll { offset: screen.scrollback(), len: screen.scrollback_len() }
    }

    /// Scroll to `offset` lines back from the live screen. Clamped.
    pub fn scroll_to(&mut self, offset: usize) {
        self.parser.screen_mut().set_scrollback(offset);
        self.generation += 1;
    }

    /// Scroll by `lines`: positive is back into history, negative is forward.
    pub fn scroll_by(&mut self, lines: isize) {
        let current = self.parser.screen().scrollback();
        self.scroll_to(current.saturating_add_signed(lines));
    }

    /// Scroll so that `line` is on screen, a third of the way down.
    ///
    /// A third rather than the top: a search hit is read with the lines
    /// around it, and mostly with the ones after.
    pub fn scroll_to_line(&mut self, line: LineId) {
        let scroll = self.scroll();
        let rows = usize::from(self.size().rows);
        let index = line.saturating_sub(self.parser.callbacks().dropped) as usize;
        let top = index.saturating_sub(rows / 3);
        self.scroll_to(scroll.len.saturating_sub(top));
    }

    /// The [`LineId`] of the first line still in the history.
    pub fn first_line(&self) -> LineId {
        self.parser.callbacks().dropped
    }

    /// The [`LineId`] of the last row of the live screen.
    pub fn last_line(&self) -> LineId {
        let rows = u64::from(self.size().rows);
        self.first_line() + self.scroll().len as u64 + rows - 1
    }

    /// Copy out everything needed to draw the view as it is now.
    pub fn snapshot(&self) -> Snapshot {
        let screen = self.parser.screen();
        let size = self.size();
        let scroll = self.scroll();

        let mut cells = Vec::with_capacity(usize::from(size.rows) * usize::from(size.cols));
        let mut wrapped = Vec::with_capacity(usize::from(size.rows));
        for row in 0..size.rows {
            for col in 0..size.cols {
                cells.push(screen.cell(row, col).map(Cell::from_vt).unwrap_or(Cell::BLANK));
            }
            wrapped.push(screen.row_wrapped(row));
        }

        // The cursor lives on the live screen. Scrolled back by `offset`, it
        // is that many rows further down, and usually off the bottom.
        let (cursor_row, cursor_col) = screen.cursor_position();
        let shifted = usize::from(cursor_row) + scroll.offset;
        let cursor = (!screen.hide_cursor() && shifted < usize::from(size.rows)).then(|| Cursor {
            row: shifted as u16,
            col: cursor_col.min(size.cols.saturating_sub(1)),
            shape: match screen.cursor_style() {
                vt100::CursorStyle::BlinkUnderline | vt100::CursorStyle::SteadyUnderline => {
                    CursorShape::Underline
                }
                vt100::CursorStyle::BlinkVerticalBar | vt100::CursorStyle::SteadyVerticalBar => {
                    CursorShape::Bar
                }
                _ => CursorShape::Block,
            },
        });

        Snapshot {
            size,
            cells,
            wrapped,
            cursor,
            title: self.title().to_string(),
            scroll,
            top_line: self.first_line() + (scroll.len - scroll.offset) as u64,
            modes: self.modes(),
            generation: self.generation,
        }
    }

    /// Call `visit` for every line from `first` to `last`, history included.
    ///
    /// The interpreter only exposes the rows currently in view, so this moves
    /// the view through the history a screenful at a time and puts it back.
    /// That needs `&mut self`, and it is why the caller sees a line at a time
    /// rather than an iterator.
    fn visit_lines(
        &mut self,
        first: LineId,
        last: LineId,
        mut visit: impl FnMut(LineId, &vt100::Screen, u16),
    ) {
        let base = self.first_line();
        let size = self.size();
        let rows = usize::from(size.rows);
        let screen = self.parser.screen_mut();
        let saved = screen.scrollback();
        let history = screen.scrollback_len();
        let total = history + rows;

        let mut index = first.saturating_sub(base) as usize;
        let end = (last.saturating_sub(base) as usize).min(total - 1);
        if last < base {
            return;
        }
        while index <= end {
            screen.set_scrollback(history.saturating_sub(index));
            let top = history - screen.scrollback();
            for row in (index - top)..rows {
                if top + row > end {
                    break;
                }
                visit(base + (top + row) as u64, screen, row as u16);
            }
            index = top + rows;
        }
        screen.set_scrollback(saved);
    }

    /// The text between two points, inclusive, as it should reach a clipboard.
    ///
    /// Trailing blanks on each line are dropped — the grid is padded with
    /// them and nobody copied them on purpose — and a line that merely
    /// wrapped at the edge of the terminal is joined to the next without a
    /// break, so a long command copies as one line.
    pub fn text_between(&mut self, a: Point, b: Point) -> String {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let cols = self.size().cols;
        let mut out = String::new();
        self.visit_lines(start.line, end.line, |line, screen, row| {
            let from = if line == start.line { start.col } else { 0 };
            let to = if line == end.line { end.col.min(cols - 1) } else { cols - 1 };
            let mut text = String::new();
            for col in from..=to {
                if let Some(cell) = screen.cell(row, col) {
                    if cell.is_wide_continuation() {
                        continue;
                    }
                    let contents = cell.contents();
                    text.push_str(if contents.is_empty() { " " } else { contents });
                }
            }
            let reaches_edge = to == cols - 1;
            let continues = reaches_edge && screen.row_wrapped(row) && line != end.line;
            if reaches_edge && !continues {
                text.truncate(text.trim_end().len());
            }
            out.push_str(&text);
            if line != end.line && !continues {
                out.push('\n');
            }
        });
        out
    }

    /// Every place `needle` appears, oldest first.
    ///
    /// Line by line: a hit that straddles a wrapped line is not found. That
    /// is the price of "simple", and it is rarely paid — what people search a
    /// terminal for is an error message or a file name, not a paragraph.
    pub fn search(&mut self, needle: &str, case_sensitive: bool) -> Vec<Match> {
        let fold = |c: char| {
            if case_sensitive {
                c
            } else {
                c.to_lowercase().next().unwrap_or(c)
            }
        };
        let needle: Vec<char> = needle.chars().map(fold).collect();
        if needle.is_empty() {
            return Vec::new();
        }
        let cols = self.size().cols;
        let mut matches = Vec::new();
        // Each character with the column it starts in and how many it covers,
        // so that a hit among wide characters highlights the right cells.
        let mut line_chars: Vec<(char, u16, u16)> = Vec::with_capacity(usize::from(cols));
        self.visit_lines(self.first_line(), self.last_line(), |line, screen, row| {
            if matches.len() >= MAX_MATCHES {
                return;
            }
            line_chars.clear();
            for col in 0..cols {
                let Some(cell) = screen.cell(row, col) else { break };
                if cell.is_wide_continuation() {
                    continue;
                }
                let width = if cell.is_wide() { 2 } else { 1 };
                if cell.contents().is_empty() {
                    line_chars.push((' ', col, width));
                } else {
                    line_chars.extend(cell.contents().chars().map(|c| (fold(c), col, width)));
                }
            }
            let mut at = 0;
            while at + needle.len() <= line_chars.len() && matches.len() < MAX_MATCHES {
                let hit = line_chars[at..at + needle.len()]
                    .iter()
                    .zip(&needle)
                    .all(|((c, _, _), wanted)| c == wanted);
                if hit {
                    let (_, first_col, _) = line_chars[at];
                    let (_, last_col, last_width) = line_chars[at + needle.len() - 1];
                    matches.push(Match {
                        start: Point { line, col: first_col },
                        cols: last_col + last_width - first_col,
                    });
                    at += needle.len();
                } else {
                    at += 1;
                }
            }
        });
        matches
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emulator(cols: u16, rows: u16) -> Emulator {
        Emulator::new(Size { cols, rows })
    }

    #[test]
    fn plain_text_lands_in_the_grid_where_it_was_written() {
        let mut term = emulator(20, 4);
        term.process(b"hello\r\nworld");
        let snap = term.snapshot();
        assert_eq!(snap.row_text(0), "hello");
        assert_eq!(snap.row_text(1), "world");
        assert_eq!(snap.text(), "hello\nworld");
        assert_eq!(snap.cursor, Some(Cursor { row: 1, col: 5, shape: CursorShape::Block }));
        assert_eq!(snap.cells.len(), 80);
    }

    #[test]
    fn colours_and_attributes_are_reported_as_the_program_asked_for_them() {
        let mut term = emulator(40, 3);
        term.process(
            b"\x1b[1;31mR\x1b[0m\x1b[38;5;208mO\x1b[0m\x1b[38;2;1;2;3;48;2;4;5;6mT\x1b[0m\
              \x1b[4;3;7mU\x1b[0m\x1b[2;94mD\x1b[0mn",
        );
        let snap = term.snapshot();
        let row = snap.row(0);

        assert_eq!(row[0].ch, 'R');
        assert_eq!(row[0].fg, Color::Indexed(1));
        assert!(row[0].attrs.contains(Attrs::BOLD));

        assert_eq!(row[1].fg, Color::Indexed(208));
        assert_eq!(row[2].fg, Color::Rgb(1, 2, 3));
        assert_eq!(row[2].bg, Color::Rgb(4, 5, 6));

        assert!(row[3].attrs.contains(Attrs::UNDERLINE));
        assert!(row[3].attrs.contains(Attrs::ITALIC));
        assert!(row[3].attrs.contains(Attrs::INVERSE));

        // The bright colours are palette entries 8–15.
        assert_eq!(row[4].fg, Color::Indexed(12));
        assert!(row[4].attrs.contains(Attrs::DIM));

        // And a reset really resets.
        assert_eq!(row[5], Cell { ch: 'n', ..Cell::BLANK });
    }

    #[test]
    fn a_wide_character_takes_two_cells_and_is_text_once() {
        let mut term = emulator(10, 2);
        term.process("a語b".as_bytes());
        let snap = term.snapshot();
        let row = snap.row(0);
        assert_eq!(row[1].ch, '語');
        assert!(row[1].attrs.contains(Attrs::WIDE));
        assert!(row[2].is_continuation());
        assert_eq!(row[3].ch, 'b');
        assert_eq!(snap.row_text(0), "a語b");
    }

    #[test]
    fn a_combining_mark_stays_with_its_letter() {
        let mut term = emulator(10, 2);
        term.process("e\u{301}x".as_bytes());
        let snap = term.snapshot();
        assert_eq!(snap.row(0)[0].ch, 'e');
        assert_eq!(snap.row(0)[0].extra.as_deref(), Some("\u{301}"));
        assert_eq!(snap.row(0)[1].ch, 'x');
        assert_eq!(snap.row_text(0), "e\u{301}x");
    }

    #[test]
    fn the_title_is_the_last_one_set_and_cannot_carry_control_characters() {
        let mut term = emulator(20, 2);
        term.process(b"\x1b]0;first\x07\x1b]2;C:\\Users\\ada\x1b\\");
        assert_eq!(term.title(), "C:\\Users\\ada");
        let long = format!("\x1b]0;{}\x07", "x".repeat(5_000));
        term.process(long.as_bytes());
        assert_eq!(term.title().chars().count(), MAX_TITLE_CHARS);
    }

    /// The Windows pseudoconsole asks where the cursor is before it will do
    /// anything, and what the terminal is before it will exit promptly.
    #[test]
    fn the_bell_is_counted_and_draws_nothing() {
        let mut emulator = Emulator::new(Size { cols: 20, rows: 2 });
        assert_eq!(emulator.bells(), 0);
        emulator.process(b"done\x07\x07");
        assert_eq!(emulator.bells(), 2);
        assert_eq!(emulator.snapshot().row_text(0), "done");
    }

    #[test]
    fn questions_from_the_program_are_answered() {
        let mut term = emulator(20, 5);
        assert_eq!(term.process(b"\x1b[6n"), b"\x1b[1;1R");
        assert_eq!(term.process(b"ab\r\ncd\x1b[6n"), b"\x1b[2;3R");
        assert_eq!(term.process(b"\x1b[5n"), b"\x1b[0n");
        assert_eq!(term.process(b"\x1b[c"), b"\x1b[?1;2c");
        assert_eq!(term.process(b"\x1b[0c"), b"\x1b[?1;2c");
        assert_eq!(term.process(b"\x1b[>c"), b"\x1b[>0;0;0c");
        // And saying nothing when nothing was asked.
        assert_eq!(term.process(b"plain \x1b[31mtext\x1b[0m"), b"");
        // A reply is given once.
        assert_eq!(term.process(b""), b"");
    }

    #[test]
    fn the_modes_a_program_switches_on_are_visible() {
        let mut term = emulator(20, 5);
        assert_eq!(term.modes(), Modes::default());
        term.process(b"\x1b[?1h\x1b[?2004h\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[?1004h\x1b=");
        let modes = term.modes();
        assert!(modes.application_cursor);
        assert!(modes.bracketed_paste);
        assert!(modes.alternate_screen);
        assert!(modes.application_keypad);
        assert!(modes.focus_events);
        assert_eq!(modes.mouse, MouseMode::ButtonMotion);
        assert_eq!(modes.mouse_encoding, MouseEncoding::Sgr);
        term.process(b"\x1b[?1l\x1b[?2004l\x1b[?1049l\x1b[?1002l\x1b[?1006l\x1b[?1004l\x1b>");
        assert_eq!(term.modes(), Modes::default());
    }

    #[test]
    fn a_hidden_cursor_is_not_drawn() {
        let mut term = emulator(20, 5);
        term.process(b"\x1b[?25l");
        assert_eq!(term.snapshot().cursor, None);
        term.process(b"\x1b[?25h\x1b[5 q");
        assert_eq!(term.snapshot().cursor.map(|c| c.shape), Some(CursorShape::Bar));
        term.process(b"\x1b[4 q");
        assert_eq!(term.snapshot().cursor.map(|c| c.shape), Some(CursorShape::Underline));
    }

    fn numbered(term: &mut Emulator, lines: std::ops::Range<usize>) {
        for n in lines {
            term.process(format!("line {n}\r\n").as_bytes());
        }
    }

    #[test]
    fn output_that_scrolls_off_the_top_is_kept_and_can_be_scrolled_back_to() {
        let mut term = emulator(20, 4);
        numbered(&mut term, 0..10);
        let live = term.snapshot();
        assert_eq!(live.row_text(0), "line 7");
        assert_eq!(live.scroll, Scroll { offset: 0, len: 7 });

        term.scroll_by(3);
        let back = term.snapshot();
        assert_eq!(back.row_text(0), "line 4");
        assert_eq!(back.scroll.offset, 3);
        // The cursor is on the live screen, three rows below this view.
        assert_eq!(back.cursor, None);

        term.scroll_by(1_000);
        assert_eq!(term.snapshot().row_text(0), "line 0");
        term.scroll_by(-1_000);
        assert_eq!(term.snapshot().row_text(0), "line 7");
    }

    /// A line keeps its id while output scrolls it up the screen, into the
    /// history, and (here, with a tiny history) off the end of it.
    #[test]
    fn a_line_keeps_its_identity_while_output_scrolls_past_it() {
        let mut term = emulator(20, 4);
        numbered(&mut term, 0..3);
        let before = term.snapshot();
        let id = before.line_of(1);
        assert_eq!(before.row_text(1), "line 1");

        numbered(&mut term, 3..9);
        let after = term.snapshot();
        assert_eq!(after.row_of(id), None, "it has scrolled out of view");
        term.scroll_to_line(id);
        let found = term.snapshot();
        let row = found.row_of(id).expect("scrolled back into view");
        assert_eq!(found.row_text(row), "line 1");
    }

    #[test]
    fn the_first_line_moves_on_when_the_history_is_full() {
        let mut term = emulator(10, 2);
        assert_eq!(term.first_line(), 0);
        let lines = SCROLLBACK_LINES + 50;
        let mut bytes = Vec::new();
        for n in 0..lines {
            bytes.extend_from_slice(format!("{n}\r\n").as_bytes());
        }
        term.process(&bytes);
        assert_eq!(term.scroll().len, SCROLLBACK_LINES);
        // `lines` line breaks scrolled `lines - 1` rows off a two-row screen.
        assert_eq!(term.first_line(), (lines - 1 - SCROLLBACK_LINES) as u64);
        assert_eq!(term.last_line(), lines as u64);
        // The newest text is where the ids say it is.
        let matches = term.search(&format!("{}", lines - 1), true);
        assert_eq!(matches.last().map(|m| m.start.line), Some(lines as u64 - 1));
    }

    #[test]
    fn search_finds_every_hit_in_the_history_oldest_first() {
        let mut term = emulator(30, 3);
        term.process(b"error: one\r\nfine\r\nERROR: two\r\nfine\r\nfine\r\nan error here\r\n");
        let hits = term.search("error", false);
        let found: Vec<(u64, u16, u16)> =
            hits.iter().map(|m| (m.start.line, m.start.col, m.cols)).collect();
        assert_eq!(found, [(0, 0, 5), (2, 0, 5), (5, 3, 5)]);

        let exact = term.search("ERROR", true);
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].start.line, 2);

        assert_eq!(term.search("", false), Vec::new());
        assert_eq!(term.search("absent", false), Vec::new());
    }

    /// Searching moves the view through the history to read it.
    #[test]
    fn searching_leaves_the_view_where_it_was() {
        let mut term = emulator(20, 3);
        numbered(&mut term, 0..20);
        term.scroll_by(5);
        let before = term.snapshot();
        let hits = term.search("line", false);
        assert_eq!(hits.len(), 20);
        let after = term.snapshot();
        assert_eq!(before.cells, after.cells);
        assert_eq!(before.scroll, after.scroll);
    }

    #[test]
    fn a_hit_among_wide_characters_covers_the_cells_it_occupies() {
        let mut term = emulator(20, 2);
        term.process("x語語y".as_bytes());
        let hits = term.search("語y", true);
        assert_eq!(hits, [Match { start: Point { line: 0, col: 3 }, cols: 3 }]);
    }

    #[test]
    fn a_runaway_search_is_capped() {
        let mut term = emulator(100, 5);
        let mut bytes = Vec::new();
        for _ in 0..200 {
            bytes.extend_from_slice("e".repeat(99).as_bytes());
            bytes.extend_from_slice(b"\r\n");
        }
        term.process(&bytes);
        assert_eq!(term.search("e", true).len(), MAX_MATCHES);
    }

    #[test]
    fn copied_text_has_line_breaks_where_the_program_put_them_and_nowhere_else() {
        let mut term = emulator(10, 4);
        // 14 characters on a 10-column terminal: wraps after "abcdefghij".
        term.process(b"abcdefghijklmn\r\nsecond   \r\nthird");
        let all = term.text_between(Point { line: 0, col: 0 }, Point { line: 3, col: 9 });
        assert_eq!(all, "abcdefghijklmn\nsecond\nthird");

        // Part of one line, and the selection made backwards.
        let part = term.text_between(Point { line: 2, col: 3 }, Point { line: 2, col: 1 });
        assert_eq!(part, "eco");

        // From the middle of one line to the middle of the next.
        let across = term.text_between(Point { line: 2, col: 3 }, Point { line: 3, col: 1 });
        assert_eq!(across, "ond\nth");
    }

    #[test]
    fn copying_reaches_into_the_history() {
        let mut term = emulator(20, 3);
        numbered(&mut term, 0..12);
        let text = term.text_between(Point { line: 1, col: 0 }, Point { line: 9, col: 19 });
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 9);
        assert_eq!(lines[0], "line 1");
        assert_eq!(lines[8], "line 9");
        // And the view did not move.
        assert_eq!(term.scroll().offset, 0);
    }

    #[test]
    fn resizing_keeps_what_fits_and_the_new_size_is_reported() {
        let mut term = emulator(20, 4);
        term.process(b"keep me");
        term.resize(Size { cols: 40, rows: 10 });
        let snap = term.snapshot();
        assert_eq!(snap.size, Size { cols: 40, rows: 10 });
        assert_eq!(snap.cells.len(), 400);
        assert_eq!(snap.row_text(0), "keep me");
    }

    #[test]
    fn a_size_nothing_could_use_is_clamped_rather_than_passed_on() {
        assert_eq!(Size { cols: 0, rows: 0 }.clamped(), Size { cols: 2, rows: 1 });
        assert_eq!(Size { cols: 9_000, rows: 9_000 }.clamped(), Size { cols: 500, rows: 300 });
        let term = emulator(0, 0);
        assert_eq!(term.size(), Size { cols: 2, rows: 1 });
    }

    #[test]
    fn the_generation_moves_whenever_the_picture_might_have() {
        let mut term = emulator(20, 4);
        let start = term.generation();
        term.process(b"x");
        let written = term.generation();
        assert!(written > start);
        term.scroll_by(1);
        assert!(term.generation() > written);
        assert_eq!(term.snapshot().generation, term.generation());
    }

    #[test]
    fn a_double_click_takes_a_path_or_an_option_whole() {
        let mut term = emulator(60, 2);
        term.process(b"git -C C:\\src\\api status --short ./a_b.rs  x");
        let snap = term.snapshot();
        let row = snap.row(0);
        let word = |col: u16| {
            let (a, b) = word_bounds(row, col);
            let mut text = String::new();
            for cell in &row[usize::from(a)..=usize::from(b)] {
                cell.push_text(&mut text);
            }
            text
        };
        assert_eq!(word(0), "git");
        assert_eq!(word(5), "-C");
        assert_eq!(word(9), "C:\\src\\api");
        assert_eq!(word(27), "--short");
        assert_eq!(word(34), "./a_b.rs");
        // A blank is only itself, and past the end is not a panic.
        assert_eq!(word_bounds(row, 3), (3, 3));
        assert_eq!(word_bounds(row, 500), (500, 500));
    }

    /// The fuzz that matters: arbitrary bytes must never panic the window.
    #[test]
    fn hostile_output_is_interpreted_without_panicking() {
        let mut term = emulator(13, 5);
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut bytes = Vec::with_capacity(64 * 1024);
        for _ in 0..64 * 1024 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            // Biased towards escape sequences, which is where the state is.
            bytes.push(match seed % 7 {
                0 => 0x1b,
                1 => b'[',
                2 => b';',
                3 => b'0' + (seed >> 8) as u8 % 10,
                _ => (seed >> 16) as u8,
            });
        }
        for chunk in bytes.chunks(997) {
            let _ = term.process(chunk);
            let _ = term.snapshot();
        }
        term.resize(Size { cols: 3, rows: 2 });
        let _ = term.search("a", false);
        let _ = term.text_between(Point { line: 0, col: 0 }, Point { line: u64::MAX, col: 99 });
    }
}
