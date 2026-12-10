//! One pane: a shell, the view of it, and everything the mouse and keyboard
//! do to either.
//!
//! The pane owns its [`Session`]. Dropping a pane ends its shell — that is
//! the session's contract, and it is why closing a tab needs no clean-up code
//! here.
//!
//! # Administrator panes
//!
//! `elevated` is set when the pane is created and never changes. Everything
//! that treats such a pane differently reads that one flag: the marking
//! (header, frame), the paste question that cannot be switched off
//! ([`needs_confirmation`]), and the refusal of text that did not come from
//! the keyboard or an explicit paste ([`Pane::insert`]). The security
//! reasoning for having such panes at all is with the code that starts them.

// See `super`: part of this is called only by the test harness's copy of the
// tree, and by features that are not written yet.
#![allow(dead_code)]

use std::path::PathBuf;

use egui::{Align2, CursorIcon, Event, Id, Key, Pos2, Rect, Sense, Stroke, Ui, Vec2};

use superbackup_core::terminal::keys::{
    self, KeyModes, Mods, MouseAction, MouseButton, MouseReport,
};
use superbackup_core::terminal::session::Script;
use superbackup_core::terminal::{
    emulator, ExitStatus, Match, MouseMode, Point, Profile, ProfileKind, Session, Snapshot,
};

use crate::gui::icons::Icon;
use crate::gui::theme::{radius, Tokens, Type};

use super::copy;
use super::grid::{self, Metrics};
use super::input::{self, Action};
use super::layout::PaneId;
use super::palette::Palette;
use super::prefs::Prefs;

pub const HEADER_H: f32 = 24.0;
/// Space between the pane's edge and its text: sides, then top and bottom.
const PAD: Vec2 = Vec2::new(10.0, 4.0);
const SEARCH_W: f32 = 280.0;
/// Lines scrolled for one notch of a wheel that reports notches.
const WHEEL_LINES: f32 = 3.0;

/// The first line of an administrator's terminal: superbackup's own words,
/// before the shell's first.
///
/// Whoever starts the shell puts this on the screen *before* the shell can
/// print — not this module, afterwards. On Windows the pseudoconsole asks
/// where the cursor is as it starts and draws from there; a line that is
/// already on the screen stays, and one added a moment later is drawn over.
pub fn banner() -> Vec<u8> {
    format!("\x1b[91m{}\x1b[0m\r\n", copy::ELEVATED_BANNER).into_bytes()
}

/// How many lines a paste is, if it is more than one and so must be asked
/// about. `None` means paste it.
///
/// A paste containing a line break runs a command the moment it lands, and
/// what is on a clipboard is not always what its owner believes. Into an
/// administrator shell the question is not optional.
pub fn needs_confirmation(text: &str, elevated: bool, confirm: bool) -> Option<usize> {
    let body = text.trim_end_matches(['\r', '\n']);
    // `\r\n`, `\n` and a bare `\r` each end a line.
    let lines = body.replace("\r\n", "\n").split(['\n', '\r']).count();
    // One line with a line break after it is still a command that runs the
    // moment it lands.
    let runs_itself = body.len() != text.len();
    let ask = if elevated { lines > 1 || runs_itself } else { confirm && lines > 1 };
    ask.then_some(lines)
}

/// Shorten `text` to `max` characters by removing its middle.
///
/// The two ends of a path are the parts that identify it: the drive and the
/// file. Cutting either end off `C:\Program Files\PowerShell\7\pwsh.exe`
/// leaves something that could be anything.
pub fn middle_elided(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    if max <= 1 {
        return "…".chars().take(max).collect();
    }
    let keep = max - 1;
    let tail = keep.div_ceil(2);
    let head = keep - tail;
    let mut out: String = text.chars().take(head).collect();
    out.push('…');
    out.extend(text.chars().skip(count - tail));
    out
}

/// What the header says is running: the program, with its arguments when
/// they are what identifies it.
pub fn command_line(profile: &Profile) -> String {
    let program = profile.program.display().to_string();
    match &profile.kind {
        ProfileKind::Wsl { .. } => {
            let name = profile
                .program
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or(program);
            format!("{name} {}", profile.args.join(" "))
        }
        _ if profile.id == ARGV_ID && !profile.args.is_empty() => {
            format!("{program} {}", profile.args.join(" "))
        }
        _ => program,
    }
}

/// The id of a profile that was built from a caller's argument list rather
/// than discovered.
pub const ARGV_ID: &str = "argv";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Selection {
    anchor: Point,
    head: Point,
}

/// The find bar's state.
#[derive(Debug, Default)]
pub struct Search {
    pub query: String,
    pub case_sensitive: bool,
    matches: Vec<Match>,
    /// Index into `matches`, which is oldest first.
    current: Option<usize>,
    ran_for: Option<(String, bool)>,
    wants_focus: bool,
}

impl Search {
    fn current(&self) -> Option<Match> {
        self.current.and_then(|at| self.matches.get(at)).copied()
    }
}

/// What a frame of a pane asks of the dock.
#[derive(Debug, Default)]
pub struct Outcome {
    /// The pointer was pressed in this pane: it is now the focused one.
    pub pressed: bool,
    /// The keyboard is this pane's, or its find bar's.
    pub has_keyboard: bool,
    pub close: bool,
    pub restart: bool,
    /// Keys that are the dock's to act on.
    pub actions: Vec<Action>,
}

/// What a pane is drawn with.
pub struct Frame<'a> {
    pub tokens: &'a Tokens,
    pub palette: &'a Palette,
    pub metrics: &'a Metrics,
    pub prefs: &'a Prefs,
    /// This is the pane its tab last gave the focus to.
    pub selected: bool,
    /// No modal is in the way.
    pub interactive: bool,
    /// Give this pane the keyboard this frame.
    pub take_focus: bool,
}

pub struct Pane {
    pub id: PaneId,
    pub session: Session,
    /// The recording behind a scripted session, in a test or a screenshot.
    pub script: Option<Script>,
    pub profile: Profile,
    pub cwd: Option<PathBuf>,
    pub elevated: bool,
    snapshot: Snapshot,
    selection: Option<Selection>,
    pub search: Option<Search>,
    /// A multi-line paste waiting for an answer.
    pending_paste: Option<String>,
    wheel: f32,
    mouse_cell: Option<(u16, u16)>,
    mouse_held: Option<MouseButton>,
    told_focus: bool,
    exit_noted: bool,
    refocus: bool,
}

impl std::fmt::Debug for Pane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pane")
            .field("id", &self.id)
            .field("profile", &self.profile.id)
            .field("elevated", &self.elevated)
            .finish_non_exhaustive()
    }
}

impl Pane {
    pub fn new(
        id: PaneId,
        session: Session,
        script: Option<Script>,
        profile: Profile,
        cwd: Option<PathBuf>,
        elevated: bool,
    ) -> Pane {
        let snapshot = session.snapshot();
        Pane {
            id,
            session,
            script,
            profile,
            cwd,
            elevated,
            snapshot,
            selection: None,
            search: None,
            pending_paste: None,
            wheel: 0.0,
            mouse_cell: None,
            mouse_held: None,
            told_focus: false,
            exit_noted: false,
            refocus: false,
        }
    }

    pub fn egui_id(&self) -> Id {
        Id::new(("sb-terminal-pane", self.id))
    }

    /// The window title the shell set, if it set one.
    pub fn title(&self) -> &str {
        &self.snapshot.title
    }

    pub fn exit_status(&self) -> Option<ExitStatus> {
        self.session.exit_status()
    }

    pub fn has_selection(&self) -> bool {
        self.selection.is_some()
    }

    pub fn pending_paste(&self) -> Option<&str> {
        self.pending_paste.as_deref()
    }

    pub fn open_search(&mut self) {
        match &mut self.search {
            Some(search) => search.wants_focus = true,
            None => self.search = Some(Search { wants_focus: true, ..Search::default() }),
        }
    }

    /// Put text on the shell's command line as if it had been typed, without
    /// running it: the caller is a button, not a keyboard.
    ///
    /// Refused for an administrator pane. Only the keyboard and an explicit
    /// paste reach one of those, so that no click elsewhere in the window —
    /// and nothing that can synthesise one — becomes input to a shell with
    /// administrator rights. Refused too for a shell that has exited, and for
    /// text with a line break in it, which would not be "without running it".
    pub fn insert(&mut self, text: &str) -> bool {
        if self.elevated || self.exit_status().is_some() || text.contains(['\r', '\n', '\x1b']) {
            return false;
        }
        self.send(&keys::encode_paste(text, self.snapshot.modes.bracketed_paste));
        true
    }

    /// Paste, asking first when the paste is more than one line.
    pub fn paste(&mut self, text: String, prefs: &Prefs) {
        if text.is_empty() {
            return;
        }
        match needs_confirmation(&text, self.elevated, prefs.confirm_multiline_paste) {
            Some(_) => self.pending_paste = Some(text),
            None => self.paste_now(&text),
        }
    }

    fn paste_now(&mut self, text: &str) {
        self.send(&keys::encode_paste(text, self.snapshot.modes.bracketed_paste));
    }

    /// Answer the paste question.
    pub fn answer_paste(&mut self, paste: bool) {
        if let Some(text) = self.pending_paste.take() {
            if paste {
                self.paste_now(&text);
            }
            self.refocus = true;
        }
    }

    /// Input for the shell: the view returns to the live screen first, the
    /// way every terminal does, so what is typed can be seen.
    fn send(&mut self, bytes: &[u8]) {
        if self.snapshot.scroll.offset > 0 {
            self.session.with_emulator(|emulator| emulator.scroll_to(0));
        }
        self.session.write(bytes);
    }

    fn selection_points(&self) -> Option<(Point, Point)> {
        self.selection
            .map(|s| if s.anchor <= s.head { (s.anchor, s.head) } else { (s.head, s.anchor) })
    }

    /// The selected text, as it should reach a clipboard.
    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection_points()?;
        let text = self.session.with_emulator(|emulator| emulator.text_between(a, b));
        (!text.is_empty()).then_some(text)
    }

    fn copy_selection(&mut self, ctx: &egui::Context) {
        if let Some(text) = self.selected_text() {
            ctx.copy_text(text);
        }
        self.selection = None;
    }

    fn point_at(&self, metrics: &Metrics, origin: Pos2, pos: Pos2) -> Point {
        let (col, row) = metrics.cell_at(origin, pos, self.snapshot.size);
        Point { line: self.snapshot.line_of(row), col }
    }

    fn run_search(&mut self, force: bool) {
        let Some(search) = &mut self.search else {
            return;
        };
        let key = (search.query.clone(), search.case_sensitive);
        if !force && search.ran_for.as_ref() == Some(&key) {
            return;
        }
        search.matches = if search.query.is_empty() {
            Vec::new()
        } else {
            let (query, case) = (search.query.clone(), search.case_sensitive);
            self.session.with_emulator(|emulator| emulator.search(&query, case))
        };
        search.ran_for = Some(key);
        // Start from the newest: what was just printed is what is looked for.
        search.current = search.matches.len().checked_sub(1);
        self.show_current_match();
    }

    /// Move through the matches: `older` is the direction `Enter` goes.
    fn step_search(&mut self, older: bool) {
        // Output may have arrived since the search ran.
        self.run_search(true);
        let Some(search) = &mut self.search else {
            return;
        };
        let count = search.matches.len();
        if count == 0 {
            return;
        }
        let at = search.current.unwrap_or(count - 1);
        search.current = Some(if older { (at + count - 1) % count } else { (at + 1) % count });
        self.show_current_match();
    }

    fn show_current_match(&mut self) {
        if let Some(hit) = self.search.as_ref().and_then(Search::current) {
            if self.snapshot.row_of(hit.start.line).is_none() {
                self.session.with_emulator(|emulator| emulator.scroll_to_line(hit.start.line));
            }
        }
    }

    /// Draw the pane in `rect` and act on this frame's input.
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, frame: &Frame<'_>) -> Outcome {
        let t = frame.tokens;
        let mut outcome = Outcome::default();
        let id = self.egui_id();
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0, frame.palette.bg);

        let header =
            Rect::from_min_size(rect.min, Vec2::new(rect.width(), HEADER_H.min(rect.height())));
        let body = Rect::from_min_max(Pos2::new(rect.left(), header.bottom()), rect.max);
        let text_area = body.shrink2(PAD);
        let origin = text_area.min;

        let size = frame.metrics.grid_for(text_area.size());
        self.session.resize(size);

        // -- the shell has gone ------------------------------------------
        let exit = self.exit_status();
        if let (Some(status), false) = (&exit, self.exit_noted) {
            self.exit_noted = true;
            let line = match &status.signal {
                Some(signal) => copy::killed(signal),
                None => copy::exited(status.code),
            };
            let hint = if self.elevated { copy::ELEVATED_RESTART_HINT } else { copy::RESTART_HINT };
            self.session.feed(format!("\r\n\x1b[0;90m{line} {hint}\x1b[0m").as_bytes());
        }

        // -- focus and the pointer ---------------------------------------
        let header_response = ui.interact(header, id.with("header"), Sense::click());
        let response = ui.interact(body, id, Sense::click_and_drag());
        let pressed = ui.input(|i| i.pointer.any_pressed())
            && (response.contains_pointer() || header_response.contains_pointer());
        if frame.interactive && (pressed || frame.take_focus || self.refocus) {
            response.request_focus();
            self.refocus = false;
            outcome.pressed = pressed;
        }
        let focused = frame.interactive && response.has_focus();

        if focused {
            self.keyboard(ui, id, frame, exit.is_some(), &mut outcome);
        }
        if frame.interactive {
            self.pointer(ui, &response, origin, frame, exit.is_some(), &mut outcome);
        }
        let modes = self.snapshot.modes;
        if modes.focus_events && focused != self.told_focus && exit.is_none() {
            self.session.write(keys::encode_focus(focused));
        }
        self.told_focus = focused;

        // -- draw ---------------------------------------------------------
        self.run_search(false);
        if let Some(snapshot) = self.session.snapshot_if_changed(self.snapshot.generation) {
            self.snapshot = snapshot;
        }
        let search_matches = self.search.as_ref().map(|s| s.matches.as_slice()).unwrap_or(&[]);
        grid::paint(
            &ui.painter_at(body),
            &grid::View {
                snapshot: &self.snapshot,
                palette: frame.palette,
                metrics: frame.metrics,
                origin,
                focused,
                selection: self.selection_points(),
                matches: search_matches,
                current: self.search.as_ref().and_then(Search::current),
                scrollbar: t.text_muted,
            },
        );
        if focused {
            if let Some(cursor) = self.snapshot.cursor {
                let cell = frame.metrics.rect(origin, cursor.col, cursor.row, 1);
                ui.ctx().output_mut(|o| {
                    o.ime = Some(egui::output::IMEOutput { rect: body, cursor_rect: cell });
                });
            }
        }

        self.header(ui, header, frame, &mut outcome);

        // The frame: danger for the pane's whole life if it is an
        // administrator's, and the focus inside that so both can be seen.
        let mut inner = rect;
        if self.elevated {
            painter.rect_stroke(
                inner,
                0,
                Stroke::new(1.0_f32, t.danger.mark),
                egui::StrokeKind::Inside,
            );
            inner = inner.shrink(1.0);
        }
        if focused {
            painter.rect_stroke(inner, 0, Stroke::new(1.0_f32, t.accent), egui::StrokeKind::Inside);
        } else if frame.selected {
            painter.rect_stroke(
                inner,
                0,
                Stroke::new(1.0_f32, t.border_strong),
                egui::StrokeKind::Inside,
            );
        }

        let mut search_has_keyboard = false;
        if self.search.is_some() {
            search_has_keyboard = self.search_bar(ui, body, frame);
        }
        if self.pending_paste.is_some() {
            self.paste_question(ui, body, frame);
        }
        outcome.has_keyboard = focused || search_has_keyboard;
        outcome
    }

    fn keyboard(
        &mut self,
        ui: &mut Ui,
        id: Id,
        frame: &Frame<'_>,
        exited: bool,
        outcome: &mut Outcome,
    ) {
        // Tab, the arrows and Escape are the shell's, not the window's way
        // of moving the focus.
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });
        let (events, held) = ui.input(|i| (i.events.clone(), i.modifiers));
        // Whatever happens below, the keyboard was this pane's and nothing
        // else in the window gets to act on the same keys.
        ui.input_mut(|i| i.events.retain(|event| !input::is_keyboard(event)));

        if self.pending_paste.is_some() {
            // The question is on screen. Nothing typed reaches the shell
            // until it is answered, and only Escape answers it from here:
            // "yes" takes a deliberate click.
            let escape = events
                .iter()
                .any(|e| matches!(e, Event::Key { key: Key::Escape, pressed: true, .. }));
            if escape {
                self.answer_paste(false);
            }
            return;
        }

        let state = input::State {
            modes: self.snapshot.modes,
            has_selection: self.has_selection(),
            exited,
        };
        for action in input::translate(&events, held, state) {
            match action {
                // An administrator shell is not started again with a key:
                // it is opened from the menu, through Windows' own question.
                Action::Send(_) if exited => outcome.restart = !self.elevated,
                Action::Send(bytes) => {
                    self.selection = None;
                    self.send(&bytes);
                }
                Action::Copy => self.copy_selection(ui.ctx()),
                Action::Paste(text) => self.paste(text, frame.prefs),
                Action::ScrollPages(pages) => {
                    let rows = self.snapshot.size.rows.max(2) as isize - 1;
                    self.session.with_emulator(|e| e.scroll_by(pages as isize * rows));
                }
                Action::Search => self.open_search(),
                Action::ClosePane => outcome.close = true,
                other => outcome.actions.push(other),
            }
        }
    }

    fn pointer(
        &mut self,
        ui: &mut Ui,
        response: &egui::Response,
        origin: Pos2,
        frame: &Frame<'_>,
        exited: bool,
        outcome: &mut Outcome,
    ) {
        let metrics = frame.metrics;
        let modes = self.snapshot.modes;
        let size = self.snapshot.size;
        let (events, held, pointer) =
            ui.input(|i| (i.events.clone(), i.modifiers, i.pointer.latest_pos()));
        let hovered = response.contains_pointer();
        // Shift takes the mouse back from a program that asked for it, which
        // is how text is selected inside `vim` or `htop`.
        let to_program = modes.mouse != MouseMode::None && !held.shift && !exited;
        let mods = Mods { shift: held.shift, alt: held.alt, ctrl: held.ctrl };
        let report = |pane: &Pane, action, button, col, row| {
            let report = MouseReport { action, button, col, row, mods };
            if let Some(bytes) = keys::encode_mouse(report, modes.mouse, modes.mouse_encoding) {
                pane.session.write(&bytes);
            }
        };

        // -- the wheel ----------------------------------------------------
        if hovered {
            for event in &events {
                let Event::MouseWheel { unit, delta, modifiers } = event else {
                    continue;
                };
                if modifiers.command {
                    // One step a notch, not one a pixel.
                    if delta.y > 0.0 {
                        outcome.actions.push(Action::FontLarger);
                    } else if delta.y < 0.0 {
                        outcome.actions.push(Action::FontSmaller);
                    }
                    continue;
                }
                self.wheel += match unit {
                    egui::MouseWheelUnit::Line => delta.y * WHEEL_LINES,
                    egui::MouseWheelUnit::Page => delta.y * f32::from(size.rows),
                    egui::MouseWheelUnit::Point => delta.y / metrics.cell.y,
                };
            }
            let lines = self.wheel.trunc();
            if lines != 0.0 {
                self.wheel -= lines;
                let count = lines.abs().min(500.0) as usize;
                let up = lines > 0.0;
                let (col, row) =
                    pointer.map(|p| metrics.cell_at(origin, p, size)).unwrap_or((0, 0));
                if to_program {
                    let button = if up { MouseButton::WheelUp } else { MouseButton::WheelDown };
                    for _ in 0..count {
                        report(self, MouseAction::Press, Some(button), col, row);
                    }
                } else if modes.alternate_screen && !exited {
                    // No history to scroll; the pager's own keys are the
                    // nearest thing to what the wheel means.
                    let key = if up { keys::Key::Up } else { keys::Key::Down };
                    let key_modes = KeyModes { application_cursor: modes.application_cursor };
                    if let Some(bytes) = keys::encode_key(key, Mods::NONE, key_modes) {
                        for _ in 0..count {
                            self.session.write(&bytes);
                        }
                    }
                } else {
                    let by = if up { count as isize } else { -(count as isize) };
                    self.session.with_emulator(|e| e.scroll_by(by));
                }
            }
        } else {
            self.wheel = 0.0;
        }

        // -- a program that asked for the mouse ----------------------------
        if to_program {
            for event in &events {
                match event {
                    Event::PointerButton { pos, button, pressed, .. } => {
                        let button = match button {
                            egui::PointerButton::Primary => MouseButton::Left,
                            egui::PointerButton::Middle => MouseButton::Middle,
                            egui::PointerButton::Secondary => MouseButton::Right,
                            _ => continue,
                        };
                        let (col, row) = metrics.cell_at(origin, *pos, size);
                        if *pressed && hovered {
                            self.mouse_held = Some(button);
                            self.mouse_cell = Some((col, row));
                            report(self, MouseAction::Press, Some(button), col, row);
                        } else if !*pressed && self.mouse_held.take().is_some() {
                            report(self, MouseAction::Release, Some(button), col, row);
                        }
                    }
                    Event::PointerMoved(pos) if hovered || self.mouse_held.is_some() => {
                        let cell = metrics.cell_at(origin, *pos, size);
                        if self.mouse_cell != Some(cell) {
                            self.mouse_cell = Some(cell);
                            report(self, MouseAction::Motion, self.mouse_held, cell.0, cell.1);
                        }
                    }
                    _ => {}
                }
            }
            return;
        }
        self.mouse_held = None;

        // -- otherwise the mouse selects ------------------------------------
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }
        let at = response.interact_pointer_pos().or(pointer);
        let primary = egui::PointerButton::Primary;
        if response.triple_clicked_by(primary) {
            if let Some(pos) = at {
                let line = self.point_at(metrics, origin, pos).line;
                self.selection = Some(Selection {
                    anchor: Point { line, col: 0 },
                    head: Point { line, col: size.cols.saturating_sub(1) },
                });
            }
        } else if response.double_clicked_by(primary) {
            if let Some(pos) = at {
                let (col, row) = metrics.cell_at(origin, pos, size);
                let (from, to) = emulator::word_bounds(self.snapshot.row(row), col);
                let line = self.snapshot.line_of(row);
                self.selection = Some(Selection {
                    anchor: Point { line, col: from },
                    head: Point { line, col: to },
                });
            }
        } else if response.drag_started_by(primary) {
            let start = ui.input(|i| i.pointer.press_origin()).or(at);
            if let Some(pos) = start {
                let point = self.point_at(metrics, origin, pos);
                self.selection = match (held.shift, self.selection) {
                    (true, Some(existing)) => Some(Selection { head: point, ..existing }),
                    _ => Some(Selection { anchor: point, head: point }),
                };
            }
        } else if response.clicked_by(primary) {
            match (held.shift, self.selection, at) {
                (true, Some(existing), Some(pos)) => {
                    let head = self.point_at(metrics, origin, pos);
                    self.selection = Some(Selection { head, ..existing });
                }
                _ => self.selection = None,
            }
        }
        if response.dragged_by(primary) {
            if let (Some(pos), Some(selection)) = (at, self.selection.as_mut()) {
                let (col, row) = metrics.cell_at(origin, pos, size);
                selection.head = Point { line: self.snapshot.line_of(row), col };
            }
        }
        if response.drag_stopped_by(primary) && frame.prefs.copy_on_select {
            if let Some(text) = self.selected_text() {
                ui.ctx().copy_text(text);
            }
        }
        if response.secondary_clicked() {
            if self.has_selection() {
                self.copy_selection(ui.ctx());
            } else if !exited {
                // The toolkit answers with a paste event, which arrives like
                // any other paste — through the question, if it is long.
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            }
        }
    }

    fn header(&mut self, ui: &mut Ui, header: Rect, frame: &Frame<'_>, outcome: &mut Outcome) {
        let t = frame.tokens;
        let painter = ui.painter_at(header);
        let (fill, quiet, loud) = if self.elevated {
            (t.danger.tint_bg, t.danger.tint_text, t.danger.tint_text)
        } else {
            (t.bg_surface, t.text_muted, t.text_secondary)
        };
        painter.rect_filled(header, 0, fill);
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(header.left(), header.bottom() - 1.0), header.max),
            0,
            t.border_subtle,
        );
        if self.elevated {
            // A stripe along the top: the marking is shape as well as colour.
            painter.rect_filled(
                Rect::from_min_size(header.min, Vec2::new(header.width(), 2.0)),
                0,
                t.danger.mark,
            );
        }

        // The close button, at the right.
        let close = Rect::from_center_size(
            Pos2::new(header.right() - 14.0, header.center().y),
            Vec2::splat(18.0),
        );
        let close_response = ui
            .interact(close, self.egui_id().with("close"), Sense::click())
            .on_hover_text(copy::CLOSE_PANE);
        if close_response.hovered() {
            painter.rect_filled(close, radius::BADGE, t.bg_raised);
        }
        let x = if self.elevated {
            t.danger.mark
        } else if close_response.hovered() {
            t.text_primary
        } else {
            t.text_muted
        };
        Icon::X.paint(&painter, Rect::from_center_size(close.center(), Vec2::splat(12.0)), x);
        if close_response.clicked() {
            outcome.close = true;
        }

        let mut left = header.left() + PAD.x;
        let mid = header.center().y;
        if self.elevated {
            // TODO(icons): ShieldAlert
            Icon::Shield.paint(
                &painter,
                Rect::from_center_size(Pos2::new(left + 7.0, mid), Vec2::splat(14.0)),
                t.danger.mark,
            );
            left += 20.0;
            let word = painter.text(
                Pos2::new(left, mid),
                Align2::LEFT_CENTER,
                copy::ELEVATED_WORD,
                Type::SmallStrong.font(),
                loud,
            );
            left = word.right();
            let dot = painter.text(
                Pos2::new(left, mid),
                Align2::LEFT_CENTER,
                " · ",
                Type::Small.font(),
                quiet,
            );
            left = dot.right();
        }

        let font = Type::MonoSmall.font();
        let glyph = ui.fonts(|fonts| fonts.glyph_width(&font, 'M')).max(1.0);
        let room = ((close.left() - 8.0 - left) / glyph).floor().max(0.0) as usize;
        let command = command_line(&self.profile);
        let title = self.title().trim();
        // The path gets the room first; the title, which changes, gets what
        // is left.
        let path = middle_elided(&command, room.min(command.chars().count().max(12)));
        let path_rect =
            painter.text(Pos2::new(left, mid), Align2::LEFT_CENTER, &path, font.clone(), quiet);
        let used = path.chars().count();
        if !title.is_empty() && room > used + 6 {
            let rest: String = middle_elided(title, room - used - 3);
            painter.text(
                Pos2::new(path_rect.right(), mid),
                Align2::LEFT_CENTER,
                format!(" — {rest}"),
                font,
                loud,
            );
        }
        if self.elevated {
            ui.interact(
                Rect::from_min_max(header.min, Pos2::new(close.left() - 4.0, header.bottom())),
                self.egui_id().with("elevated-note"),
                Sense::hover(),
            )
            .on_hover_text(copy::ELEVATED_TOOLTIP);
        }
    }

    /// The find bar. Returns whether its field has the keyboard.
    fn search_bar(&mut self, ui: &mut Ui, body: Rect, frame: &Frame<'_>) -> bool {
        let t = frame.tokens;
        let id = self.egui_id().with("find");
        let width = SEARCH_W.min(body.width() - 16.0);
        if width < 120.0 || body.height() < 40.0 {
            return false;
        }
        let bar = Rect::from_min_size(
            Pos2::new(body.right() - width - 12.0, body.top() + 6.0),
            Vec2::new(width, 28.0),
        );
        ui.painter().rect(
            bar,
            radius::CONTROL,
            t.bg_raised,
            Stroke::new(1.0_f32, t.border_strong),
            egui::StrokeKind::Inside,
        );
        // Swallow clicks on the bar itself, so they do not start a selection
        // in the text underneath it.
        ui.interact(bar, id.with("bar"), Sense::click());

        let mut close = false;
        let mut step: Option<bool> = None;
        let mut has_keyboard = false;
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bar.shrink2(Vec2::new(6.0, 2.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let ui = &mut child;
        ui.spacing_mut().item_spacing.x = 2.0;
        let Some(search) = &mut self.search else {
            return false;
        };

        let field_width = (width - 12.0 - 4.0 * 22.0 - 64.0).max(40.0);
        let field = ui.add(
            egui::TextEdit::singleline(&mut search.query)
                .id(id)
                .desired_width(field_width)
                .frame(false)
                .font(Type::Small.font())
                .text_color(t.text_primary)
                .hint_text(copy::SEARCH_PLACEHOLDER),
        );
        if search.wants_focus {
            field.request_focus();
            search.wants_focus = false;
        }
        has_keyboard |= field.has_focus();
        if field.lost_focus() {
            let (enter, escape, shift) = ui.input(|i| {
                (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape), i.modifiers.shift)
            });
            if enter {
                step = Some(!shift);
                field.request_focus();
                has_keyboard = true;
            } else if escape {
                close = true;
            }
        }

        let total = search.matches.len();
        let label = if search.query.is_empty() {
            String::new()
        } else if total == 0 {
            copy::SEARCH_NONE.to_string()
        } else {
            // Counted from the newest, which is where the search starts.
            let position = total - search.current.unwrap_or(total - 1);
            copy::search_count(position, total, total >= emulator::MAX_MATCHES)
        };
        let (count_rect, _) = ui.allocate_exact_size(Vec2::new(62.0, 20.0), Sense::hover());
        ui.painter().text(
            count_rect.right_center(),
            Align2::RIGHT_CENTER,
            label,
            Type::Small.font(),
            if total == 0 { t.text_muted } else { t.text_secondary },
        );

        if mini_button(ui, t, Mini::Icon(Icon::ChevronUp), false, copy::SEARCH_NEXT).clicked() {
            step = Some(true);
        }
        if mini_button(ui, t, Mini::Icon(Icon::ChevronDown), false, copy::SEARCH_PREVIOUS).clicked()
        {
            step = Some(false);
        }
        if mini_button(ui, t, Mini::Text("Aa"), search.case_sensitive, copy::SEARCH_CASE).clicked()
        {
            search.case_sensitive = !search.case_sensitive;
        }
        if mini_button(ui, t, Mini::Icon(Icon::X), false, copy::SEARCH_CLOSE).clicked() {
            close = true;
        }

        if close {
            self.search = None;
            self.refocus = true;
            return false;
        }
        if let Some(older) = step {
            self.step_search(older);
        }
        has_keyboard
    }

    /// "Paste 4 lines?" — over the pane the paste would go into.
    fn paste_question(&mut self, ui: &mut Ui, body: Rect, frame: &Frame<'_>) {
        let t = frame.tokens;
        let Some(text) = self.pending_paste.clone() else {
            return;
        };
        let lines = needs_confirmation(&text, true, true).unwrap_or(1);
        let preview: Vec<String> =
            text.lines().take(4).map(|line| middle_elided(line.trim_end(), 56)).collect();
        let extra = if self.elevated { 18.0 } else { 0.0 };
        let size = Vec2::new(
            400.0_f32.min(body.width() - 16.0),
            (74.0 + extra + preview.len() as f32 * 16.0).min(body.height() - 8.0),
        );
        if size.x < 160.0 || size.y < 60.0 {
            // No room to ask is not permission.
            self.answer_paste(false);
            return;
        }
        let card = Rect::from_center_size(body.center(), size);
        let id = self.egui_id().with("paste");
        // Nothing underneath is clickable while the question is up.
        ui.interact(body, id.with("scrim"), Sense::click_and_drag());
        let painter = ui.painter_at(body);
        painter.rect_filled(body, 0, crate::gui::theme::alpha(frame.palette.bg, 0.6));
        painter.rect(
            card,
            radius::CARD,
            t.bg_raised,
            Stroke::new(1.0_f32, if self.elevated { t.danger.mark } else { t.border_strong }),
            egui::StrokeKind::Inside,
        );

        let mut y = card.top() + 12.0;
        let left = card.left() + 14.0;
        painter.text(
            Pos2::new(left, y),
            Align2::LEFT_TOP,
            copy::paste_question(lines),
            Type::BodyStrong.font(),
            t.text_primary,
        );
        y += 22.0;
        if self.elevated {
            painter.text(
                Pos2::new(left, y),
                Align2::LEFT_TOP,
                copy::PASTE_ELEVATED_NOTE,
                Type::Small.font(),
                t.danger.tint_text,
            );
            y += extra;
        }
        let clip = painter.with_clip_rect(card.shrink(8.0));
        for line in &preview {
            clip.text(
                Pos2::new(left, y),
                Align2::LEFT_TOP,
                line,
                Type::MonoSmall.font(),
                t.text_secondary,
            );
            y += 16.0;
        }

        let buttons = Rect::from_min_max(
            Pos2::new(card.left() + 10.0, card.bottom() - 36.0),
            Pos2::new(card.right() - 10.0, card.bottom() - 8.0),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(buttons)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        let paste = crate::gui::widgets::Button::primary(copy::PASTE).compact().show(&mut child);
        let cancel = crate::gui::widgets::Button::ghost(copy::CANCEL).compact().show(&mut child);
        if paste.clicked() {
            self.answer_paste(true);
        } else if cancel.clicked() {
            self.answer_paste(false);
        }
    }
}

/// What a 20-pixel button shows.
pub enum Mini<'a> {
    Icon(Icon),
    Text(&'a str),
}

/// A 20-pixel button for bars that are themselves only 28 pixels tall.
pub fn mini_button(
    ui: &mut Ui,
    t: &Tokens,
    what: Mini<'_>,
    on: bool,
    label: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if on {
            t.rail_selected_bg
        } else if response.hovered() {
            t.bg_surface_hover
        } else {
            egui::Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, radius::BADGE, fill);
        let fg = if on || response.hovered() { t.text_primary } else { t.text_secondary };
        match what {
            Mini::Icon(icon) => {
                icon.paint(
                    ui.painter(),
                    Rect::from_center_size(rect.center(), Vec2::splat(14.0)),
                    fg,
                );
            }
            Mini::Text(text) => {
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    text,
                    Type::SmallStrong.font(),
                    fg,
                );
            }
        }
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    response.on_hover_text(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_is_pasted_without_a_question() {
        assert_eq!(needs_confirmation("git status", false, true), None);
        assert_eq!(needs_confirmation("git status", true, true), None);
        assert_eq!(needs_confirmation("", true, true), None);
    }

    #[test]
    fn more_than_one_line_is_asked_about() {
        assert_eq!(needs_confirmation("cd /tmp\nrm -rf *", false, true), Some(2));
        assert_eq!(needs_confirmation("a\r\nb\r\nc\r\n", false, true), Some(3));
        // An old Mac line ending is a line ending.
        assert_eq!(needs_confirmation("a\rb", false, true), Some(2));
    }

    #[test]
    fn the_question_can_be_turned_off_for_an_ordinary_pane() {
        assert_eq!(needs_confirmation("a\nb", false, false), None);
    }

    /// The guard rail: in an administrator pane the setting is not consulted.
    #[test]
    fn the_question_cannot_be_turned_off_for_an_administrator_pane() {
        assert_eq!(needs_confirmation("a\nb", true, false), Some(2));
        assert_eq!(needs_confirmation("a\nb\nc", true, true), Some(3));
    }

    /// One line with a line break after it is still one command that runs on
    /// landing. In an ordinary pane that is what pasting a command is; in an
    /// administrator pane it is asked about.
    #[test]
    fn a_single_line_that_would_run_itself_is_asked_about_only_for_an_administrator() {
        assert_eq!(needs_confirmation("format c:\n", false, true), None);
        assert_eq!(needs_confirmation("format c:\n", true, false), Some(1));
    }

    #[test]
    fn a_long_path_loses_its_middle_and_keeps_both_ends() {
        let path = r"C:\Program Files\PowerShell\7\pwsh.exe";
        assert_eq!(middle_elided(path, 100), path);
        let short = middle_elided(path, 21);
        assert_eq!(short.chars().count(), 21);
        assert!(short.starts_with(r"C:\Program"), "{short}");
        assert!(short.ends_with("pwsh.exe"), "{short}");
        assert!(short.contains('…'));
    }

    #[test]
    fn eliding_to_nothing_or_nearly_nothing_does_not_panic() {
        assert_eq!(middle_elided("abcdef", 0), "");
        assert_eq!(middle_elided("abcdef", 1), "…");
        assert_eq!(middle_elided("abcdef", 2), "…f");
        assert_eq!(middle_elided("åäöåäö", 3), "å…ö");
    }

    fn profile(kind: ProfileKind, program: &str, args: &[&str], id: &str) -> Profile {
        Profile {
            id: id.to_string(),
            name: "x".into(),
            kind,
            program: PathBuf::from(program),
            args: args.iter().map(|s| s.to_string()).collect(),
            group: superbackup_core::terminal::Group::Shells,
        }
    }

    #[test]
    fn the_header_names_the_program_and_for_wsl_the_distribution() {
        let pwsh = profile(ProfileKind::PowerShell7, "pwsh-path", &["-NoLogo"], "pwsh");
        assert_eq!(command_line(&pwsh), "pwsh-path");
        let wsl = profile(
            ProfileKind::Wsl { distro: "Ubuntu".into() },
            "wsl.exe",
            &["-d", "Ubuntu"],
            "wsl:Ubuntu",
        );
        assert_eq!(command_line(&wsl), "wsl.exe -d Ubuntu");
        let docker = profile(ProfileKind::Unix, "docker", &["exec", "-it", "abc", "sh"], ARGV_ID);
        assert_eq!(command_line(&docker), "docker exec -it abc sh");
    }
}
