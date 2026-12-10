//! The terminal dock: real shells in a panel under the content.
//!
//! ```text
//!  mod       the dock: its height, its tabs, its bar of tools, what is open
//!  pane      one shell and its view: keyboard, mouse, selection, find, paste
//!  layout    how a tab's panes share its space (pure arithmetic)
//!  grid      painting cells (and the pure half of it: runs)
//!  input     what a key means while a terminal has the focus (pure)
//!  palette   the theme's tokens as terminal colours
//!  prefs     what is remembered, in gui-state.json
//!  copy      every string
//!  demo      what a scripted terminal shows, for tests and screenshots
//! ```
//!
//! The shells themselves, the pseudo-terminals and the interpreter are in
//! `superbackup_core::terminal`; nothing here knows what a pseudo-terminal
//! is.
//!
//! # What the rest of the window sees
//!
//! [`Panel`], and five hooks in `app.rs`: one to restore its preferences,
//! one to let it have the keyboard, one to draw it, one for its button in the
//! status strip, and one to tell it the vault has locked. Everything else is
//! reached through methods on `Panel`:
//!
//! * [`Panel::open_terminal_at`] — a new tab of the default shell in a folder.
//! * [`Panel::open_with_argv`] — a new tab running a command the caller has
//!   already vetted (`docker exec -it …`, `wsl.exe -d …`).
//! * [`Panel::insert_into_focused`] — put text on the focused shell's command
//!   line without running it; what a cheatsheet's "insert" button calls.
//!
//! # A test window never starts a shell
//!
//! Until [`Panel::attach`] is called — which only the application's own
//! entry point does, when it knows where its data directory is — every
//! terminal the dock opens is a scripted one ([`demo`]). The interface's
//! tests and the screenshot gallery get a dock that behaves like the real
//! one and cannot run the developer's profile script, touch their history or
//! depend on which shells their machine has.
//!
//! # Hidden is not closed
//!
//! Collapsing the dock, or the vault locking, hides it; the shells go on
//! running, because a long build should not die with the lock screen's
//! timer. The exception is administrator shells, which are ended when the
//! vault locks unless the user has said otherwise: a locked window is one
//! its owner has walked away from.
//!
//! # Administrator terminals
//!
//! On Windows the `+` menu has a second section, under a rule and a heading
//! of its own, that opens a shell with administrator rights. The window does
//! not become an administrator's: Windows is asked to start a second,
//! elevated process, and that process runs the shell and relays it here.
//! How that works, what each side checks about the other, and — most of all
//! — what it does *not* protect against, is in
//! `superbackup_core::terminal::elevation`. Read that before changing
//! anything below.
//!
//! What this file owes that design:
//!
//! * The dock asks for a shell by an id from a list that module made
//!   ([`Panel::elevatable`]), never by a command line, and the answer comes
//!   back later ([`Panel::poll_elevations`]) — a declined prompt is an
//!   answer, and is reported as quietly as it was given.
//! * A pane is an administrator's because of how it was started and for no
//!   other reason, and it is one for its whole life. Splitting it opens an
//!   ordinary shell. Nothing restores one. Nothing but the keyboard and a
//!   confirmed paste reaches one ([`Panel::insert_into_focused`] refuses).
//! * When the vault locks they are closed, and a request Windows has not
//!   answered yet is abandoned.
//! * A window that is *itself* running as an administrator (`gui
//!   --service` is) offers no such section, because every shell it starts
//!   is already one — and marks every pane accordingly.

// The dock's API is called by parts of the window that are not written yet
// (the Git rows' "open a terminal here", the cheatsheet's "insert") and by
// `crates/app/tests/gui_app.rs`, which compiles this tree as a separate
// crate. From the binary's side those items look unused.
#![allow(dead_code)]

pub mod copy;
pub mod demo;
pub mod grid;
pub mod input;
pub mod layout;
pub mod palette;
pub mod pane;
pub mod prefs;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::Arc;

use egui::{Align2, Color32, Context, CursorIcon, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2};

use superbackup_core::terminal::elevation::{self, Elevation};
use superbackup_core::terminal::profile::{self, Discovered};
use superbackup_core::terminal::session::Script;
use superbackup_core::terminal::{Group, Profile, ProfileKind, Session, Size, Wake};

use crate::gui::icons::Icon;
use crate::gui::theme::{self, radius, Tokens, Type};
use crate::gui::widgets;

use self::input::Action;
use self::layout::{Axis, Node, PaneId, Refusal};
use self::palette::Palette;
use self::pane::Pane;
use self::prefs::Prefs;

/// The bar of tabs and tools along the top of the dock.
pub const BAR_H: f32 = 34.0;
/// The strip above the bar that is dragged to resize the dock.
const GRIP_H: f32 = 6.0;
const TAB_H: f32 = 26.0;
const TAB_MIN: f32 = 96.0;
const TAB_MAX: f32 = 200.0;
const TOOL: f32 = 24.0;
const MENU_W: f32 = 292.0;

/// Why text was not inserted into the focused terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertRefused {
    /// There is no terminal open, or its shell has exited.
    NoTerminal,
    /// The focused pane is an administrator's. Only the keyboard and an
    /// explicit paste reach one of those.
    Elevated,
    /// The text has a line break in it and would run rather than be inserted.
    WouldRun,
}

/// One tab: up to four panes and how they are arranged.
#[derive(Debug)]
pub struct Tab {
    id: u64,
    layout: Node,
    panes: Vec<Pane>,
    focused: PaneId,
    /// The bells already acknowledged by looking at the tab.
    bells_seen: u64,
}

impl Tab {
    fn pane(&self, id: PaneId) -> Option<&Pane> {
        self.panes.iter().find(|pane| pane.id == id)
    }

    fn pane_mut(&mut self, id: PaneId) -> Option<&mut Pane> {
        self.panes.iter_mut().find(|pane| pane.id == id)
    }

    fn focused_pane(&self) -> Option<&Pane> {
        self.pane(self.focused)
    }

    pub fn is_elevated(&self) -> bool {
        self.panes.iter().any(|pane| pane.elevated)
    }

    fn bells(&self) -> u64 {
        self.panes.iter().map(|pane| pane.session.bells()).sum()
    }

    pub fn label(&self) -> String {
        let Some(pane) = self.focused_pane() else {
            return String::new();
        };
        let mut name = pane.profile.name.clone();
        if pane.elevated {
            name.push_str(copy::ELEVATED_SUFFIX);
        }
        copy::tab_with_count(&name, self.panes.len())
    }
}

/// Something the dock has been asked to open. Requests are queued and served
/// at the start of the next frame, which is the one place that has both the
/// dock and the window's context to wake.
#[derive(Debug)]
enum Open {
    Default { cwd: Option<PathBuf> },
    Profile { profile: Profile, cwd: Option<PathBuf>, elevated: bool },
    Split { axis: Axis },
    Restart { pane: PaneId },
}

/// An administrator terminal Windows has been asked for.
#[derive(Debug)]
struct Elevating {
    profile: Profile,
    answer: Receiver<Elevation>,
    /// Keeps a request that will never be answered waiting, for a
    /// screenshot of the wait.
    hold: Option<Sender<Elevation>>,
}

/// Whether terminals are real. See the module documentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shells {
    Scripted,
    Real,
}

/// What a tool button shows.
#[derive(Clone, Copy)]
enum Glyph {
    Icon(Icon),
    Text(&'static str),
    Columns,
    Rows,
    Maximise,
    Restore,
}

pub struct Panel {
    prefs: Prefs,
    saved: Prefs,
    state_dir: Option<PathBuf>,
    shells: Shells,
    maximised: bool,
    tabs: Vec<Tab>,
    active: usize,
    profiles: Vec<Profile>,
    discovery: Option<Receiver<Discovered>>,
    discovered: bool,
    /// The whole list has arrived, WSL included.
    discovery_complete: bool,
    queue: Vec<Open>,
    next_id: u64,
    /// Give the active tab's focused pane the keyboard on the next frame.
    take_focus: bool,
    /// A pane (or its find bar) had the keyboard on the last frame.
    keyboard: bool,
    /// Where the panes were drawn last frame: what "is there room to split"
    /// and "the pane to the left" are measured against.
    area: Rect,
    /// Things to tell the user, which the window shows as toasts.
    notices: Vec<String>,
    /// Offer administrator shells in a scripted dock, for screenshots.
    demo_elevation: bool,
    /// The shells that can be opened as administrator. Not the ordinary
    /// list filtered: a list of its own, found in its own way.
    elevatable: Vec<Profile>,
    /// Administrator terminals Windows has not answered about yet.
    elevating: Vec<Elevating>,
    /// This whole window is an administrator's, so every shell it starts is.
    process_elevated: bool,
    /// Draw the `+` menu as if it had been clicked, here, for a screenshot.
    demo_menu: Option<Pos2>,
}

impl Default for Panel {
    fn default() -> Panel {
        Panel {
            prefs: Prefs::default(),
            saved: Prefs::default(),
            state_dir: None,
            shells: Shells::Scripted,
            maximised: false,
            tabs: Vec::new(),
            active: 0,
            profiles: Vec::new(),
            discovery: None,
            discovered: false,
            discovery_complete: false,
            queue: Vec::new(),
            next_id: 1,
            take_focus: false,
            keyboard: false,
            area: Rect::NOTHING,
            notices: Vec::new(),
            demo_elevation: false,
            elevatable: Vec::new(),
            elevating: Vec::new(),
            process_elevated: false,
            demo_menu: None,
        }
    }
}

impl std::fmt::Debug for Panel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Panel")
            .field("open", &self.prefs.open)
            .field("tabs", &self.tabs.len())
            .finish_non_exhaustive()
    }
}

impl Panel {
    // -- what the rest of the window calls -------------------------------

    /// Make this the application's own dock: remember things in `data_dir`,
    /// and start real shells.
    ///
    /// Nothing is reopened. A dock that was open comes back open and empty;
    /// shells are never started without being asked for, and an
    /// administrator shell in particular is never something a restart
    /// brings back.
    pub fn attach(&mut self, data_dir: &Path) {
        self.prefs = prefs::load(data_dir);
        self.saved = self.prefs.clone();
        self.state_dir = Some(data_dir.to_path_buf());
        self.shells = Shells::Real;
        // Windows only. Elsewhere nothing is ever marked: a shell becomes
        // root with `sudo`, inside itself, where the dock cannot see it,
        // and marking some of them would be a promise about the others.
        self.process_elevated = cfg!(windows) && superbackup_core::platform::service::is_elevated();
    }

    pub fn is_open(&self) -> bool {
        self.prefs.open
    }

    pub fn set_open(&mut self, open: bool) {
        self.prefs.open = open;
        if open {
            self.take_focus = true;
        } else {
            self.maximised = false;
            self.keyboard = false;
        }
    }

    pub fn toggle(&mut self) {
        self.set_open(!self.prefs.open);
    }

    /// Whether the keyboard is a terminal's. While it is, the window's own
    /// shortcuts must stand down: `Ctrl+R` is the shell's history search,
    /// not "run every job".
    pub fn captures_keyboard(&self) -> bool {
        self.prefs.open && self.keyboard
    }

    /// Open the dock with a new tab of the default shell in `folder`.
    pub fn open_terminal_at(&mut self, folder: &Path) {
        self.queue.push(Open::Default { cwd: Some(folder.to_path_buf()) });
        self.set_open(true);
    }

    /// Open the dock with a new tab running `argv`, titled `title`.
    ///
    /// For callers that already hold a command line they trust — a container
    /// to `docker exec` into, a distribution to start. Nothing about `argv`
    /// is checked here beyond there being a program to run; the caller
    /// vetted it. It is never run elevated.
    pub fn open_with_argv(
        &mut self,
        title: &str,
        argv: &[String],
        cwd: Option<&Path>,
    ) -> Result<(), &'static str> {
        let Some((program, args)) = argv.split_first().filter(|(program, _)| !program.is_empty())
        else {
            return Err("there is no command to run");
        };
        let profile = Profile {
            id: pane::ARGV_ID.to_string(),
            name: title.to_string(),
            kind: ProfileKind::Unix,
            program: PathBuf::from(program),
            args: args.to_vec(),
            group: Group::Shells,
        };
        self.queue.push(Open::Profile {
            profile,
            cwd: cwd.map(Path::to_path_buf),
            elevated: false,
        });
        self.set_open(true);
        Ok(())
    }

    /// Whether the pane that would receive input is an administrator's.
    pub fn focused_is_elevated(&self) -> bool {
        self.focused_pane().is_some_and(|pane| pane.elevated)
    }

    /// Put `text` on the focused shell's command line without running it.
    pub fn insert_into_focused(&mut self, text: &str) -> Result<(), InsertRefused> {
        if text.contains(['\r', '\n', '\x1b']) {
            return Err(InsertRefused::WouldRun);
        }
        let Some(pane) = self.focused_pane_mut() else {
            return Err(InsertRefused::NoTerminal);
        };
        if pane.elevated {
            return Err(InsertRefused::Elevated);
        }
        if !pane.insert(text) {
            return Err(InsertRefused::NoTerminal);
        }
        self.set_open(true);
        Ok(())
    }

    /// The vault has locked.
    ///
    /// The dock is not drawn while it is. Ordinary shells keep running;
    /// administrator shells are ended, unless the user turned that off.
    pub fn vault_locked(&mut self) {
        self.keyboard = false;
        if self.prefs.close_elevated_on_lock {
            // A request Windows has not answered yet is abandoned. If it is
            // granted after all, there is nobody left to hand the terminal
            // to, and its host goes away with the connection.
            self.elevating.clear();
        }
        if !self.prefs.close_elevated_on_lock || !self.any_elevated() {
            return;
        }
        let doomed: Vec<PaneId> = self
            .tabs
            .iter()
            .flat_map(|tab| tab.panes.iter())
            .filter(|pane| pane.elevated)
            .map(|pane| pane.id)
            .collect();
        for id in doomed {
            self.close_pane(id);
        }
        self.notices.push(copy::ELEVATED_CLOSED_ON_LOCK.to_string());
    }

    /// What the dock has to tell the user since this was last called.
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    pub fn any_elevated(&self) -> bool {
        self.tabs.iter().any(Tab::is_elevated)
    }

    /// How many panes, in every tab, are an administrator's.
    pub fn elevated_panes(&self) -> usize {
        self.tabs.iter().flat_map(|tab| tab.panes.iter()).filter(|pane| pane.elevated).count()
    }

    /// How many shells are running.
    pub fn sessions_alive(&self) -> usize {
        self.tabs
            .iter()
            .flat_map(|tab| tab.panes.iter())
            .filter(|pane| pane.exit_status().is_none())
            .count()
    }

    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    pub fn pane_count(&self) -> usize {
        self.tabs.get(self.active).map_or(0, |tab| tab.panes.len())
    }

    pub fn font_size(&self) -> f32 {
        self.prefs.font_size
    }

    pub fn height(&self) -> f32 {
        self.prefs.height
    }

    pub fn is_maximised(&self) -> bool {
        self.maximised
    }

    fn focused_pane(&self) -> Option<&Pane> {
        self.tabs.get(self.active).and_then(Tab::focused_pane)
    }

    fn focused_pane_mut(&mut self) -> Option<&mut Pane> {
        let tab = self.tabs.get_mut(self.active)?;
        let id = tab.focused;
        tab.pane_mut(id)
    }

    /// The recording behind the focused pane, when it is a scripted one.
    pub fn focused_script(&self) -> Option<Script> {
        self.focused_pane().and_then(|pane| pane.script.clone())
    }

    /// Whether the focused pane is waiting for a paste to be confirmed.
    pub fn paste_is_pending(&self) -> bool {
        self.focused_pane().is_some_and(|pane| pane.pending_paste().is_some())
    }

    /// Answer the focused pane's paste question, as its buttons would.
    pub fn answer_paste(&mut self, paste: bool) {
        if let Some(pane) = self.focused_pane_mut() {
            pane.answer_paste(paste);
        }
    }

    // -- for screenshots and tests ----------------------------------------

    /// Ask for a new tab of the default shell.
    pub fn new_tab(&mut self) {
        self.queue.push(Open::Default { cwd: None });
        self.set_open(true);
    }

    /// Ask for the focused pane to be split.
    pub fn split(&mut self, axis: Axis) {
        self.queue.push(Open::Split { axis });
    }

    /// Ask for a tab of the shell with this id, as the `+` menu would.
    pub fn open_profile(&mut self, id: &str, elevated: bool) {
        self.discover(None);
        let offered = if elevated { &self.elevatable } else { &self.profiles };
        if let Some(profile) = offered.iter().find(|profile| profile.id == id).cloned() {
            self.queue.push(Open::Profile { profile, cwd: None, elevated });
            self.set_open(true);
        }
    }

    /// Offer administrator shells in a scripted dock.
    pub fn demo_elevation(&mut self) {
        self.demo_elevation = true;
    }

    /// Show the dock waiting for an answer that will not come, in a
    /// scripted dock.
    pub fn demo_elevation_pending(&mut self) {
        self.discover(None);
        if let Some(profile) = self.elevatable.first().cloned() {
            let (hold, answer) = std::sync::mpsc::channel();
            self.elevating.push(Elevating { profile, answer, hold: Some(hold) });
        }
    }

    /// Show the `+` menu as if it had been clicked. A screenshot cannot
    /// click, and the menu is where an administrator shell is chosen.
    pub fn demo_menu(&mut self) {
        self.demo_menu = Some(Pos2::ZERO);
    }

    /// Answer the oldest request made by [`Panel::demo_elevation_pending`]
    /// as Windows would have, or with `None`, lose it.
    pub fn demo_elevation_answer(&mut self, answer: Option<Elevation>) {
        let Some(hold) = self.elevating.iter_mut().find_map(|pending| pending.hold.take()) else {
            return;
        };
        if let Some(answer) = answer {
            let _ = hold.send(answer);
        }
    }

    /// Whether a paste of several lines into an ordinary pane asks first.
    /// Into an administrator's it always does.
    pub fn set_confirm_multiline_paste(&mut self, confirm: bool) {
        self.prefs.confirm_multiline_paste = confirm;
    }

    /// Whether administrator terminals are closed when the vault locks.
    pub fn set_close_elevated_on_lock(&mut self, close: bool) {
        self.prefs.close_elevated_on_lock = close;
    }

    // -- for Settings › Terminal ------------------------------------------

    pub fn confirm_multiline_paste(&self) -> bool {
        self.prefs.confirm_multiline_paste
    }

    pub fn close_elevated_on_lock(&self) -> bool {
        self.prefs.close_elevated_on_lock
    }

    pub fn copy_on_select(&self) -> bool {
        self.prefs.copy_on_select
    }

    pub fn set_copy_on_select(&mut self, copy: bool) {
        self.prefs.copy_on_select = copy;
    }

    /// The text size, clamped to what the terminal accepts.
    pub fn set_font_size(&mut self, size: f32) {
        self.set_font(size);
    }

    /// The id of the shell a new terminal opens: the one opened last, or
    /// the platform's first choice when none has been.
    pub fn default_shell(&self) -> Option<String> {
        self.default_profile().map(|profile| profile.id)
    }

    pub fn set_default_shell(&mut self, id: Option<String>) {
        self.prefs.last_profile = id;
    }

    /// The shells that have been found, as `(id, name)`. Empty until the
    /// terminal has been opened once in this sitting: finding them means
    /// looking at the machine, and a settings page does not start that.
    pub fn shell_choices(&self) -> Vec<(String, String)> {
        self.profiles.iter().map(|p| (p.id.clone(), p.name.clone())).collect()
    }

    /// The top bar's toggle: an icon, raised while the dock is open. It
    /// mirrors the one in the status bar.
    pub fn top_toggle(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        let open = self.prefs.open;
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
        if ui.is_rect_visible(rect) {
            if open || response.hovered() {
                ui.painter().rect_filled(rect, radius::CONTROL, t.bg_raised);
            }
            if response.has_focus() {
                widgets::focus_ring(ui, rect, radius::CONTROL);
            }
            Icon::SquareTerminal.paint(
                ui.painter(),
                Rect::from_center_size(rect.center(), Vec2::splat(16.0)),
                if open { t.text_primary } else { t.text_secondary },
            );
        }
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Button, true, open, copy::PANEL)
        });
        if response.on_hover_text(copy::TOGGLE_TOOLTIP).clicked() {
            self.toggle();
        }
    }

    /// How many administrator terminals Windows has yet to answer about.
    pub fn elevations_pending(&self) -> usize {
        self.elevating.len()
    }

    pub fn set_height(&mut self, height: f32) {
        self.prefs.height = height;
    }

    pub fn maximise(&mut self, maximised: bool) {
        self.maximised = maximised && self.prefs.open;
    }

    /// What the focused pane shows, as text.
    pub fn focused_text(&self) -> Option<String> {
        self.focused_pane().map(|pane| pane.session.snapshot().text())
    }

    // -- shells ------------------------------------------------------------

    fn offers_elevation(&self) -> bool {
        match self.shells {
            Shells::Scripted => self.demo_elevation,
            // A window that is itself an administrator's has nothing to ask
            // Windows for: every shell it starts already is one.
            Shells::Real => !self.elevatable.is_empty() && !self.process_elevated,
        }
    }

    /// Find out which shells there are. Cheap to call every frame.
    fn discover(&mut self, ctx: Option<&Context>) {
        if let Some(receiver) = &self.discovery {
            while let Ok(found) = receiver.try_recv() {
                self.discovery_complete = found.complete;
                self.profiles = found.profiles;
            }
            if self.discovery_complete {
                self.discovery = None;
            }
        }
        if self.discovered {
            return;
        }
        match self.shells {
            Shells::Scripted => {
                self.profiles = demo::profiles();
                self.elevatable = demo::profiles()
                    .into_iter()
                    .filter(|profile| profile.group == Group::Shells)
                    .collect();
                self.discovery_complete = true;
                self.discovered = true;
            }
            Shells::Real => {
                // The local shells are a handful of file-exists checks and
                // are wanted now; WSL means running a program, which is
                // done on a thread and may take seconds.
                let Some(ctx) = ctx else {
                    return;
                };
                self.profiles = profile::local_profiles();
                self.elevatable = elevation::profiles();
                let ctx = ctx.clone();
                self.discovery =
                    Some(profile::discover_in_background(move || ctx.request_repaint()));
                self.discovered = true;
            }
        }
    }

    fn default_profile(&self) -> Option<Profile> {
        profile::default_profile(&self.profiles, self.prefs.last_profile.as_deref()).cloned()
    }

    fn fresh_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn start(
        &mut self,
        ctx: &Context,
        profile: &Profile,
        cwd: Option<&Path>,
        elevated: bool,
    ) -> Option<(Session, Option<Script>)> {
        let wake: Wake = {
            let ctx = ctx.clone();
            Arc::new(move || ctx.request_repaint())
        };
        match self.shells {
            Shells::Scripted => {
                let (session, script) = Session::scripted(Size::DEFAULT, wake);
                if elevated {
                    session.feed(&pane::banner());
                }
                session.feed(&demo::transcript(profile, elevated));
                Some((session, Some(script)))
            }
            // An administrator's shell in a window that is not one never
            // comes this way: see `request_elevation`.
            Shells::Real => match Session::spawn(profile, Size::DEFAULT, cwd, &[], wake) {
                Ok(session) => {
                    if elevated {
                        // Only in a window that is itself an administrator's.
                        // The shell is already starting, so this is a race
                        // — one the shell loses by tens of milliseconds, but
                        // a race. The header and the frame are the marking;
                        // this line is the courtesy.
                        session.feed(&pane::banner());
                    }
                    Some((session, None))
                }
                Err(error) => {
                    tracing::warn!(%error, shell = %profile.id, "a terminal could not be started");
                    self.notices.push(copy::could_not_start(&profile.name, &error.to_string()));
                    None
                }
            },
        }
    }

    /// Whether a pane started now is an administrator's.
    fn marked(&self, asked: bool) -> bool {
        asked || (self.shells == Shells::Real && self.process_elevated)
    }

    /// Ask Windows for an administrator terminal. Nothing is shown for it
    /// until Windows answers, which is after the person has.
    fn request_elevation(&mut self, ctx: &Context, profile: Profile) {
        // Only what this dock offered. The far side checks again, against
        // a list it makes for itself.
        if !self.elevatable.iter().any(|offered| offered.id == profile.id) {
            return;
        }
        let wake: Wake = {
            let ctx = ctx.clone();
            Arc::new(move || ctx.request_repaint())
        };
        let answer = elevation::open(&profile.id, Size::DEFAULT, &pane::banner(), wake);
        self.elevating.push(Elevating { profile, answer, hold: None });
    }

    /// Collect whatever Windows has answered since the last frame.
    fn poll_elevations(&mut self) {
        if self.elevating.is_empty() {
            return;
        }
        let mut waiting = Vec::new();
        for pending in std::mem::take(&mut self.elevating) {
            match pending.answer.try_recv() {
                Ok(Elevation::Opened(session)) => self.adopt(session, pending.profile),
                // Somebody clicking No has given an answer, and gets a quiet
                // one back.
                Ok(Elevation::Declined) => {
                    self.notices.push(copy::ELEVATION_DECLINED.to_string());
                }
                Ok(Elevation::Failed(why)) => {
                    self.notices.push(copy::could_not_start(&pending.profile.name, &why));
                }
                Err(TryRecvError::Empty) => waiting.push(pending),
                Err(TryRecvError::Disconnected) => self
                    .notices
                    .push(copy::could_not_start(&pending.profile.name, copy::ELEVATION_LOST)),
            }
        }
        self.elevating = waiting;
    }

    /// Give an administrator terminal that has just opened a tab of its own.
    fn adopt(&mut self, session: Session, profile: Profile) {
        let pane_id = self.fresh_id();
        let tab_id = self.fresh_id();
        let pane = Pane::new(pane_id, session, None, profile, None, true);
        self.tabs.push(Tab {
            id: tab_id,
            layout: Node::Leaf(pane_id),
            panes: vec![pane],
            focused: pane_id,
            bells_seen: 0,
        });
        self.active = self.tabs.len() - 1;
        self.set_open(true);
    }

    fn open_tab(&mut self, ctx: &Context, profile: Profile, cwd: Option<PathBuf>, elevated: bool) {
        if elevated && self.shells == Shells::Real && !self.process_elevated {
            self.request_elevation(ctx, profile);
            return;
        }
        let elevated = self.marked(elevated);
        let Some((session, script)) = self.start(ctx, &profile, cwd.as_deref(), elevated) else {
            return;
        };
        if !elevated && profile.id != pane::ARGV_ID {
            self.prefs.last_profile = Some(profile.id.clone());
        }
        let pane_id = self.fresh_id();
        let tab_id = self.fresh_id();
        let pane = Pane::new(pane_id, session, script, profile, cwd, elevated);
        self.tabs.push(Tab {
            id: tab_id,
            layout: Node::Leaf(pane_id),
            panes: vec![pane],
            focused: pane_id,
            bells_seen: 0,
        });
        self.active = self.tabs.len() - 1;
        self.take_focus = true;
    }

    fn split_focused(&mut self, ctx: &Context, axis: Axis) {
        let area = self.area;
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let target = tab.focused;
        if tab.layout.can_split(target, axis, area).is_err() {
            return;
        }
        let Some((profile, cwd)) =
            tab.pane(target).map(|pane| (pane.profile.clone(), pane.cwd.clone()))
        else {
            return;
        };
        // Never elevated, whatever the pane it was split from is. An
        // administrator shell is opened from its own section of the menu,
        // through Windows' own question, and by no other route.
        let Some((session, script)) = self.start(ctx, &profile, cwd.as_deref(), false) else {
            return;
        };
        let id = self.fresh_id();
        let pane = Pane::new(id, session, script, profile, cwd, self.marked(false));
        if let Some(tab) = self.tabs.get_mut(self.active) {
            if tab.layout.split(target, axis, id) {
                tab.panes.push(pane);
                tab.focused = id;
                self.take_focus = true;
            }
        }
    }

    fn restart(&mut self, ctx: &Context, id: PaneId) {
        let found = self
            .tabs
            .iter()
            .flat_map(|tab| tab.panes.iter())
            .find(|pane| pane.id == id && !pane.elevated && pane.exit_status().is_some())
            .map(|pane| (pane.profile.clone(), pane.cwd.clone()));
        let Some((profile, cwd)) = found else {
            return;
        };
        let Some((session, script)) = self.start(ctx, &profile, cwd.as_deref(), false) else {
            return;
        };
        for tab in &mut self.tabs {
            if let Some(pane) = tab.pane_mut(id) {
                *pane = Pane::new(id, session, script, profile, cwd, false);
                self.take_focus = true;
                return;
            }
        }
    }

    /// Close a pane. The last pane takes its tab with it; the last tab
    /// leaves the dock open and empty.
    fn close_pane(&mut self, id: PaneId) {
        let Some(at) = self.tabs.iter().position(|tab| tab.layout.contains(id)) else {
            return;
        };
        let tab = &mut self.tabs[at];
        let heir = tab.layout.neighbour_of(id);
        let layout = std::mem::replace(&mut tab.layout, Node::Leaf(0));
        // Dropping the pane ends its shell.
        tab.panes.retain(|pane| pane.id != id);
        match (layout.without(id), heir) {
            (Some(layout), heir) => {
                tab.layout = layout;
                if tab.focused == id {
                    tab.focused = heir.unwrap_or_else(|| tab.layout.leaves()[0]);
                }
            }
            (None, _) => self.close_tab(at),
        }
        self.take_focus = true;
    }

    fn close_tab(&mut self, at: usize) {
        if at >= self.tabs.len() {
            return;
        }
        self.tabs.remove(at);
        if self.active > at || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.take_focus = true;
    }

    fn serve_queue(&mut self, ctx: &Context) {
        if self.queue.is_empty() {
            return;
        }
        self.discover(Some(ctx));
        for request in std::mem::take(&mut self.queue) {
            match request {
                Open::Default { cwd } => match self.default_profile() {
                    Some(profile) => self.open_tab(ctx, profile, cwd, false),
                    None => self.notices.push(copy::NO_SHELLS.to_string()),
                },
                Open::Profile { profile, cwd, elevated } => {
                    self.open_tab(ctx, profile, cwd, elevated);
                }
                Open::Split { axis } => self.split_focused(ctx, axis),
                Open::Restart { pane } => self.restart(ctx, pane),
            }
        }
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::FontLarger => self.set_font(self.prefs.font_size + 1.0),
            Action::FontSmaller => self.set_font(self.prefs.font_size - 1.0),
            Action::FontReset => self.set_font(prefs::FONT_DEFAULT),
            Action::NewTab => self.new_tab(),
            Action::SplitSideBySide => self.split(Axis::SideBySide),
            Action::SplitStacked => self.split(Axis::Stacked),
            Action::ToggleMaximise => {
                if self.prefs.open {
                    self.maximised = !self.maximised;
                }
            }
            Action::TogglePanel => self.toggle(),
            Action::FocusPane(dx, dy) => {
                let area = self.area;
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    let direction = Vec2::new(f32::from(dx), f32::from(dy));
                    if let Some(to) = tab.layout.towards(tab.focused, direction, area) {
                        tab.focused = to;
                        self.take_focus = true;
                    }
                }
            }
            Action::Search => {
                if let Some(pane) = self.focused_pane_mut() {
                    pane.open_search();
                }
            }
            Action::ClosePane => {
                if let Some(id) = self.focused_pane().map(|pane| pane.id) {
                    self.close_pane(id);
                }
            }
            // A pane's own business, handled there.
            Action::Send(_) | Action::Copy | Action::Paste(_) | Action::ScrollPages(_) => {}
        }
    }

    fn set_font(&mut self, size: f32) {
        self.prefs.font_size = size.clamp(prefs::FONT_MIN, prefs::FONT_MAX).round();
    }

    /// Write the preferences if they have changed and nothing is mid-drag.
    fn persist(&mut self, ctx: &Context) {
        if self.prefs == self.saved || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        self.saved = self.prefs.clone();
        if let Some(dir) = &self.state_dir {
            if let Err(error) = prefs::save(dir, &self.prefs) {
                tracing::warn!(%error, "the terminal's preferences could not be saved");
            }
        }
    }

    // -- the window's hooks ------------------------------------------------

    /// The keys that open and close the dock, for when no terminal has the
    /// keyboard. (When one has, they arrive through it.)
    pub fn shortcuts(&mut self, ctx: &Context) {
        if self.captures_keyboard() {
            return;
        }
        let actions: Vec<Action> =
            ctx.input(|i| i.events.iter().filter_map(input::dock_shortcut).collect());
        if actions.is_empty() {
            return;
        }
        ctx.input_mut(|i| i.events.retain(|event| input::dock_shortcut(event).is_none()));
        for action in actions {
            self.act(action);
        }
    }

    /// The toggle in the status strip.
    pub fn status_toggle(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        let open = self.prefs.open;
        let alive = self.sessions_alive();
        let elevated = self.any_elevated();
        let label = if !open && alive > 0 {
            copy::toggle_with_count(alive)
        } else {
            copy::PANEL.to_string()
        };
        let text = widgets::galley(ui, label.clone(), Type::Small, t.text_muted);
        let size = Vec2::new(text.size().x + 14.0 + 6.0 + 16.0, 20.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        if ui.is_rect_visible(rect) {
            let fill = if open {
                t.rail_selected_bg
            } else if response.hovered() {
                t.bg_surface_hover
            } else {
                Color32::TRANSPARENT
            };
            ui.painter().rect_filled(rect, radius::BADGE, fill);
            let icon_rect = Rect::from_center_size(
                Pos2::new(rect.left() + 8.0 + 7.0, rect.center().y),
                Vec2::splat(14.0),
            );
            // TODO(icons): SquareTerminal, ShieldAlert
            if elevated && !open {
                Icon::Shield.paint(ui.painter(), icon_rect, t.danger.mark);
            } else {
                Icon::Terminal.paint(
                    ui.painter(),
                    icon_rect,
                    if open { t.accent } else { t.text_muted },
                );
            }
            ui.painter().galley(
                Pos2::new(icon_rect.right() + 6.0, rect.center().y - text.size().y / 2.0),
                text,
                if open { t.text_primary } else { t.text_muted },
            );
        }
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &label));
        let tip = if elevated { copy::TOGGLE_TOOLTIP_ELEVATED } else { copy::TOGGLE_TOOLTIP };
        if response.on_hover_text(tip).clicked() {
            self.toggle();
        }
    }

    /// Draw the dock. Returns whether it has taken the whole column, in
    /// which case the content above it has no room and is not to be drawn.
    ///
    /// `interactive` is false while a modal is open: the dock is drawn and
    /// its shells keep running, but it takes no input.
    pub fn show(&mut self, ctx: &Context, interactive: bool) -> bool {
        self.poll_elevations();
        self.serve_queue(ctx);
        if !self.prefs.open {
            self.keyboard = false;
            self.persist(ctx);
            return false;
        }
        self.discover(Some(ctx));

        let t = theme::tokens(ctx);
        let available = ctx.available_rect().height();
        let limit = (available - prefs::HEIGHT_RESERVE).max(prefs::HEIGHT_MIN).min(available);
        let height = if self.maximised {
            available
        } else {
            self.prefs.height.clamp(prefs::HEIGHT_MIN.min(limit), limit)
        };
        let mut actions = Vec::new();
        egui::TopBottomPanel::bottom("sb-terminal")
            .exact_height(height)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(t.bg_canvas).inner_margin(egui::Margin::ZERO))
            .show(ctx, |ui| {
                actions = self.dock(ui, &t, interactive, limit);
            });
        for action in actions {
            self.act(action);
        }
        // See `demo_menu`: the same contents, from the same function, in
        // the same frame a real menu is given.
        if let Some(at) = self.demo_menu.filter(|at| *at != Pos2::ZERO) {
            egui::Area::new(Id::new("sb-terminal-demo-menu"))
                .order(egui::Order::Foreground)
                .fixed_pos(at + Vec2::new(0.0, 4.0))
                // A picture is one frame, and a menu that is still fading
                // in on that frame is a picture of a translucent menu.
                .fade_in(false)
                .show(ctx, |ui| {
                    egui::Frame::menu(ui.style()).show(ui, |ui| self.profile_menu(ui, &t));
                });
        }
        // Anything the frame asked for is served now rather than a frame
        // late, so a click on `+` shows its terminal on the next paint.
        self.serve_queue(ctx);
        self.persist(ctx);
        self.prefs.open && self.maximised
    }

    fn dock(&mut self, ui: &mut Ui, t: &Tokens, interactive: bool, limit: f32) -> Vec<Action> {
        let full = ui.max_rect();
        let mut actions = Vec::new();
        ui.painter().rect_filled(
            Rect::from_min_size(full.min, Vec2::new(full.width(), 1.0)),
            0,
            t.border_subtle,
        );

        // -- the edge that is dragged ------------------------------------
        let grip = Rect::from_min_size(full.min, Vec2::new(full.width(), GRIP_H));
        if !self.maximised {
            let response = ui.interact(grip, Id::new("sb-terminal-grip"), Sense::click_and_drag());
            if response.hovered() || response.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
                ui.painter().rect_filled(
                    Rect::from_center_size(grip.center(), Vec2::new(36.0, 2.0)),
                    1,
                    t.border_strong,
                );
            }
            if response.double_clicked() {
                self.prefs.height = prefs::HEIGHT_DEFAULT;
            } else if response.dragged() {
                if let Some(pointer) = response.interact_pointer_pos() {
                    self.prefs.height = (full.bottom() - pointer.y)
                        .round()
                        .clamp(prefs::HEIGHT_MIN.min(limit), limit);
                }
            }
        }

        let bar = Rect::from_min_size(
            Pos2::new(full.left(), full.top() + GRIP_H),
            Vec2::new(full.width(), BAR_H),
        );
        let rule = Rect::from_min_size(bar.left_bottom(), Vec2::new(full.width(), 1.0));
        let body = Rect::from_min_max(rule.left_bottom(), full.max);
        self.bar(ui, t, bar, &mut actions);
        ui.painter().rect_filled(rule, 0, t.border_subtle);
        ui.painter().rect_filled(body, 0, t.bg_code);
        self.area = body;

        if self.tabs.is_empty() {
            self.keyboard = false;
            self.empty_state(ui, t, body);
        } else {
            self.panes(ui, t, body, interactive, &mut actions);
        }
        actions
    }

    fn panes(
        &mut self,
        ui: &mut Ui,
        t: &Tokens,
        body: Rect,
        interactive: bool,
        actions: &mut Vec<Action>,
    ) {
        let palette = Palette::from_tokens(t);
        let metrics = grid::Metrics::measure(ui.ctx(), self.prefs.font_size);
        let take_focus = std::mem::take(&mut self.take_focus);
        let prefs = &self.prefs;
        let active = self.active.min(self.tabs.len() - 1);
        self.active = active;
        let tab = &mut self.tabs[active];
        tab.bells_seen = tab.bells();

        let mut keyboard = false;
        let mut close: Vec<PaneId> = Vec::new();
        let mut restart: Vec<PaneId> = Vec::new();
        for (id, rect) in tab.layout.rects(body) {
            let selected = tab.focused == id;
            let Some(pane) = tab.panes.iter_mut().find(|pane| pane.id == id) else {
                continue;
            };
            let frame = pane::Frame {
                tokens: t,
                palette: &palette,
                metrics: &metrics,
                prefs,
                selected,
                interactive,
                take_focus: take_focus && selected,
            };
            let outcome = pane.show(ui, rect, &frame);
            if outcome.pressed {
                tab.focused = id;
            }
            keyboard |= outcome.has_keyboard;
            if outcome.close {
                close.push(id);
            }
            if outcome.restart {
                restart.push(id);
            }
            actions.extend(outcome.actions);
        }

        // -- the lines between panes --------------------------------------
        for divider in tab.layout.dividers(body) {
            ui.painter().rect_filled(divider.rect, 0, t.border_subtle);
            let id = Id::new(("sb-terminal-divider", tab.id, divider.path.clone()));
            let response = ui.interact(divider.hit_rect(), id, Sense::click_and_drag());
            if response.hovered() || response.dragged() {
                ui.ctx().set_cursor_icon(match divider.axis {
                    Axis::SideBySide => CursorIcon::ResizeHorizontal,
                    Axis::Stacked => CursorIcon::ResizeVertical,
                });
                ui.painter().rect_filled(divider.rect, 0, t.border_strong);
            }
            if response.double_clicked() {
                tab.layout.set_ratio(&divider.path, 0.5);
            } else if response.dragged() {
                if let Some(pointer) = response.interact_pointer_pos() {
                    tab.layout.set_ratio(&divider.path, divider.ratio_at(pointer));
                }
            }
        }

        self.keyboard = keyboard;
        for id in restart {
            self.queue.push(Open::Restart { pane: id });
        }
        for id in close {
            self.close_pane(id);
        }
    }

    fn empty_state(&mut self, ui: &mut Ui, t: &Tokens, body: Rect) {
        let centre = body.center();
        // TODO(icons): SquareTerminal
        Icon::Terminal.paint(
            ui.painter(),
            Rect::from_center_size(Pos2::new(centre.x, centre.y - 58.0), Vec2::splat(32.0)),
            t.text_muted,
        );
        ui.painter().text(
            Pos2::new(centre.x, centre.y - 26.0),
            Align2::CENTER_CENTER,
            copy::EMPTY_TITLE,
            Type::H2.font(),
            t.text_primary,
        );
        let home = match self.shells {
            Shells::Real => directories_home(),
            Shells::Scripted => Some(r"C:\Users\dev".to_string()),
        };
        ui.painter().text(
            Pos2::new(centre.x, centre.y - 2.0),
            Align2::CENTER_CENTER,
            copy::empty_body(home.as_deref()),
            Type::Body.font(),
            t.text_secondary,
        );

        let default = self.default_profile();
        let buttons =
            Rect::from_center_size(Pos2::new(centre.x, centre.y + 36.0), Vec2::new(360.0, 32.0));
        let mut child = ui.new_child(
            egui::UiBuilder::new().max_rect(buttons).layout(
                egui::Layout::left_to_right(egui::Align::Center)
                    .with_main_align(egui::Align::Center)
                    .with_main_justify(false),
            ),
        );
        let ui = &mut child;
        ui.spacing_mut().item_spacing.x = 8.0;
        // Centre the pair by hand: a left-to-right layout starts at the left.
        let label = default.as_ref().map(|profile| copy::empty_action(&profile.name));
        let first = label
            .as_ref()
            .map(|label| {
                widgets::galley(ui, label.clone(), Type::BodyStrong, t.text_primary).size().x + 28.0
            })
            .unwrap_or(0.0);
        let second =
            widgets::galley(ui, copy::EMPTY_CHOOSE, Type::BodyStrong, t.text_primary).size().x
                + 28.0;
        ui.add_space(((buttons.width() - first - second - 8.0) / 2.0).max(0.0));
        match (&label, default) {
            (Some(label), Some(_)) => {
                if widgets::Button::primary(label).show(ui).clicked() {
                    self.new_tab();
                }
            }
            _ => {
                widgets::text(ui, copy::NO_SHELLS, Type::Small, t.text_muted);
            }
        }
        let choose = egui::menu::menu_custom_button(
            ui,
            egui::Button::new(
                egui::RichText::new(copy::EMPTY_CHOOSE)
                    .font(Type::BodyStrong.font())
                    .color(t.text_secondary),
            )
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0_f32, t.border_control))
            .corner_radius(radius::CONTROL)
            .min_size(Vec2::new(0.0, 30.0)),
            |ui| self.profile_menu(ui, t),
        );
        choose.response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, copy::EMPTY_CHOOSE)
        });
    }

    // -- the bar -----------------------------------------------------------

    fn bar(&mut self, ui: &mut Ui, t: &Tokens, bar: Rect, actions: &mut Vec<Action>) {
        let mid = bar.center().y;
        let has_pane = self.focused_pane().is_some();

        // Tools, from the right edge inwards.
        let mut x = bar.right() - 8.0;
        let mut slot = |width: f32| {
            x -= width;
            let rect =
                Rect::from_center_size(Pos2::new(x + width / 2.0, mid), Vec2::new(width, TOOL));
            x -= 2.0;
            rect
        };
        let collapse = slot(TOOL);
        let maximise = slot(TOOL);
        let rule_a = slot(9.0);
        // The cheatsheet's toggle goes here, between the two rules, when the
        // cheatsheet exists.  TODO(icons): BookOpen
        let font = slot(TOOL);
        let search = slot(TOOL);
        let rule_b = slot(9.0);
        let rows = slot(TOOL);
        let columns = slot(TOOL);
        let tools_left = x;
        for rule in [rule_a, rule_b] {
            ui.painter().rect_filled(
                Rect::from_center_size(rule.center(), Vec2::new(1.0, 16.0)),
                0,
                t.border_strong,
            );
        }

        if tool(
            ui,
            t,
            collapse,
            "collapse",
            Glyph::Icon(Icon::ChevronDown),
            true,
            false,
            copy::HIDE,
        )
        .clicked()
        {
            actions.push(Action::TogglePanel);
        }
        // TODO(icons): Maximize2, Minimize2
        let (glyph, tip) = if self.maximised {
            (Glyph::Restore, copy::RESTORE)
        } else {
            (Glyph::Maximise, copy::MAXIMISE)
        };
        if tool(ui, t, maximise, "maximise", glyph, true, false, tip).clicked() {
            actions.push(Action::ToggleMaximise);
        }

        // TODO(icons): ALargeSmall
        let font_response =
            tool(ui, t, font, "font", Glyph::Text("Aa"), has_pane, false, copy::FONT_SIZE);
        let popup = Id::new("sb-terminal-font");
        if font_response.clicked() {
            ui.memory_mut(|memory| memory.toggle_popup(popup));
        }
        egui::popup_below_widget(
            ui,
            popup,
            &font_response,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_min_width(150.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let size = self.prefs.font_size;
                    if pane::mini_button(ui, t, pane::Mini::Text("−"), false, copy::FONT_SMALLER)
                        .clicked()
                    {
                        actions.push(Action::FontSmaller);
                    }
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(30.0, 20.0), Sense::hover());
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        format!("{size:.0}"),
                        Type::SmallStrong.font(),
                        t.text_primary,
                    );
                    if pane::mini_button(ui, t, pane::Mini::Text("+"), false, copy::FONT_LARGER)
                        .clicked()
                    {
                        actions.push(Action::FontLarger);
                    }
                    ui.add_space(6.0);
                    if widgets::link(ui, copy::FONT_RESET).clicked() {
                        actions.push(Action::FontReset);
                    }
                });
            },
        );

        if tool(ui, t, search, "search", Glyph::Icon(Icon::Search), has_pane, false, copy::SEARCH)
            .clicked()
        {
            actions.push(Action::Search);
        }

        // TODO(icons): Columns2, Rows2
        for (rect, salt, glyph, axis, tip, action) in [
            (
                columns,
                "columns",
                Glyph::Columns,
                Axis::SideBySide,
                copy::SPLIT_RIGHT,
                Action::SplitSideBySide,
            ),
            (rows, "rows", Glyph::Rows, Axis::Stacked, copy::SPLIT_DOWN, Action::SplitStacked),
        ] {
            let verdict = match self.tabs.get(self.active) {
                Some(tab) => tab.layout.can_split(tab.focused, axis, self.area),
                None => Err(Refusal::Missing),
            };
            let tip = match verdict {
                Ok(()) | Err(Refusal::Missing) => tip,
                Err(Refusal::Full) => copy::SPLIT_FULL,
                Err(Refusal::NoRoom) => copy::SPLIT_NO_ROOM,
                Err(Refusal::Shape) => copy::SPLIT_SHAPE,
            };
            if tool(ui, t, rect, salt, glyph, verdict.is_ok(), false, tip).clicked() {
                actions.push(action);
            }
        }

        // Windows has been asked for an administrator terminal and the
        // person has not answered yet. Said here, because until they do
        // there is no tab to say it in.
        let mut strip_right = tools_left - 6.0;
        if !self.elevating.is_empty() {
            let text = widgets::galley(ui, copy::ELEVATION_WAITING, Type::Small, t.text_muted);
            let needed = text.size().x + 14.0 + 6.0 + 12.0;
            if strip_right - needed > bar.left() + TAB_MIN + TOOL + 24.0 {
                strip_right -= text.size().x;
                ui.painter().galley(
                    Pos2::new(strip_right, mid - text.size().y / 2.0),
                    text,
                    t.text_muted,
                );
                strip_right -= 6.0 + 14.0;
                // TODO(icons): ShieldAlert
                Icon::Shield.paint(
                    ui.painter(),
                    Rect::from_center_size(Pos2::new(strip_right + 7.0, mid), Vec2::splat(14.0)),
                    t.danger.mark,
                );
                strip_right -= 12.0;
            }
        }
        self.tab_strip(ui, t, Rect::from_min_max(bar.min, Pos2::new(strip_right, bar.bottom())));
    }

    fn tab_strip(&mut self, ui: &mut Ui, t: &Tokens, strip: Rect) {
        let mid = strip.center().y;
        let count = self.tabs.len();
        let left = strip.left() + 8.0;
        // Room for the tabs: the strip, less `+` and, if needed, the list of
        // the tabs that do not fit.
        let room = (strip.width() - 8.0 - TOOL - 6.0).max(0.0);
        let (width, visible) = if count == 0 {
            (0.0, 0)
        } else if count as f32 * (TAB_MIN + 2.0) <= room {
            (((room / count as f32) - 2.0).min(TAB_MAX), count)
        } else {
            let room = (room - TOOL - 2.0).max(0.0);
            (TAB_MIN, ((room / (TAB_MIN + 2.0)).floor() as usize).clamp(1, count))
        };
        // Keep the selected tab among the visible ones.
        let first = if visible == 0 { 0 } else { self.active.saturating_sub(visible - 1) };

        let mut select: Option<usize> = None;
        let mut close: Option<usize> = None;
        let mut swap: Option<(usize, usize)> = None;
        let mut x = left;
        for index in first..(first + visible).min(count) {
            let tab = &self.tabs[index];
            let rect =
                Rect::from_min_size(Pos2::new(x, mid - TAB_H / 2.0), Vec2::new(width, TAB_H));
            x += width + 2.0;
            let selected = index == self.active;
            let elevated = tab.is_elevated();
            let rang = !selected && tab.bells() > tab.bells_seen;
            let id = Id::new(("sb-terminal-tab", tab.id));
            let response = ui.interact(rect, id, Sense::click_and_drag());
            let hovered = response.hovered();

            let fill = match (selected, elevated) {
                (true, true) => t.danger.tint_bg,
                (true, false) => t.bg_raised,
                (false, _) if hovered => t.bg_surface_hover,
                _ => Color32::TRANSPARENT,
            };
            ui.painter().rect_filled(rect, radius::CONTROL, fill);
            let text_colour = match (elevated, selected) {
                (true, _) => t.danger.tint_text,
                (false, true) => t.text_primary,
                (false, false) => t.text_secondary,
            };
            let icon_rect =
                Rect::from_center_size(Pos2::new(rect.left() + 10.0 + 7.0, mid), Vec2::splat(14.0));
            // TODO(icons): ShieldAlert, SquareChevronRight, Server
            if elevated {
                Icon::Shield.paint(ui.painter(), icon_rect, t.danger.mark);
            } else {
                Icon::Terminal.paint(
                    ui.painter(),
                    icon_rect,
                    if rang { t.warning.mark } else { text_colour },
                );
            }
            let show_close = selected || hovered;
            let label_room =
                rect.right() - icon_rect.right() - 6.0 - if show_close { 22.0 } else { 6.0 };
            let full_label = tab.label();
            let label = widgets::elide_to_width(
                ui,
                &full_label,
                Type::SmallStrong,
                label_room.max(0.0),
                false,
            );
            ui.painter().text(
                Pos2::new(icon_rect.right() + 6.0, mid),
                Align2::LEFT_CENTER,
                label,
                Type::SmallStrong.font(),
                text_colour,
            );

            let mut closing = false;
            if show_close {
                let x_rect =
                    Rect::from_center_size(Pos2::new(rect.right() - 12.0, mid), Vec2::splat(18.0));
                let x_response = ui
                    .interact(x_rect, id.with("close"), Sense::click())
                    .on_hover_text(copy::CLOSE_TAB);
                if x_response.hovered() {
                    ui.painter().rect_filled(x_rect, radius::BADGE, t.bg_surface_hover);
                }
                Icon::X.paint(
                    ui.painter(),
                    Rect::from_center_size(x_rect.center(), Vec2::splat(12.0)),
                    if elevated { t.danger.mark } else { t.text_muted },
                );
                closing = x_response.clicked();
            }
            if closing || response.middle_clicked() {
                close = Some(index);
            } else if response.clicked() || response.drag_started() {
                select = Some(index);
            }
            // Dragged past the middle of a neighbour, the two change places.
            if response.dragged() {
                if let Some(pointer) = response.interact_pointer_pos() {
                    if pointer.x < rect.left() - width / 2.0 && index > first {
                        swap = Some((index, index - 1));
                    } else if pointer.x > rect.right() + width / 2.0 && index + 1 < first + visible
                    {
                        swap = Some((index, index + 1));
                    }
                }
            }
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::Button, true, selected, &full_label)
            });
        }

        // The tabs that did not fit.
        if visible < count {
            let rect = Rect::from_center_size(Pos2::new(x + TOOL / 2.0, mid), Vec2::splat(TOOL));
            x += TOOL + 2.0;
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            let menu = egui::menu::menu_custom_button(&mut child, blank_button(), |ui| {
                ui.set_min_width(200.0);
                for index in (0..count).filter(|i| *i < first || *i >= first + visible) {
                    let tab = &self.tabs[index];
                    let (icon, colour) = if tab.is_elevated() {
                        (Icon::Shield, t.danger.mark)
                    } else {
                        (Icon::Terminal, t.text_secondary)
                    };
                    if menu_row(ui, t, icon, colour, &tab.label(), None) {
                        select = Some(index);
                        ui.close_menu();
                    }
                }
            });
            paint_tool(
                ui,
                t,
                menu.response.rect,
                Glyph::Icon(Icon::ChevronDown),
                true,
                menu.response.hovered(),
            );
            menu.response.on_hover_text(copy::MORE_TABS);
        }

        // `+`, directly after the last tab.
        let plus = Rect::from_center_size(Pos2::new(x + TOOL / 2.0, mid), Vec2::splat(TOOL));
        if self.demo_menu.is_some() {
            self.demo_menu = Some(plus.left_bottom());
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(plus));
        let menu = egui::menu::menu_custom_button(&mut child, blank_button(), |ui| {
            self.profile_menu(ui, t);
        });
        paint_tool(
            ui,
            t,
            menu.response.rect,
            Glyph::Icon(Icon::Plus),
            true,
            menu.response.hovered(),
        );
        menu.response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, copy::NEW_TERMINAL)
        });

        if let Some((a, b)) = swap {
            self.tabs.swap(a, b);
            if self.active == a {
                self.active = b;
            } else if self.active == b {
                self.active = a;
            }
        }
        if let Some(index) = select {
            if self.active != index {
                self.active = index;
                self.take_focus = true;
            }
        }
        if let Some(index) = close {
            self.close_tab(index);
        }
    }

    /// The new-terminal menu: the shells, WSL under its own heading, and —
    /// apart, under a rule and a heading that says what it is — the same
    /// shells as administrator.
    fn profile_menu(&mut self, ui: &mut Ui, t: &Tokens) {
        ui.set_width(MENU_W);
        ui.spacing_mut().item_spacing.y = 0.0;
        let default = self.default_profile().map(|profile| profile.id);
        let profiles = self.profiles.clone();
        let mut chosen: Option<(Profile, bool)> = None;

        if profiles.is_empty() {
            menu_note(ui, t, copy::NO_SHELLS, t.text_muted);
        }
        for group in [Group::Shells, Group::Wsl, Group::WslOther] {
            let members: Vec<&Profile> = profiles.iter().filter(|p| p.group == group).collect();
            if members.is_empty() {
                continue;
            }
            match group {
                Group::Shells => {}
                Group::Wsl => menu_header(ui, t, copy::GROUP_WSL, t.text_muted),
                Group::WslOther => menu_header(ui, t, copy::GROUP_WSL_OTHER, t.text_muted),
            }
            for profile in members {
                let label = match &profile.kind {
                    ProfileKind::Wsl { distro } => copy::wsl_item(distro),
                    _ => profile.name.clone(),
                };
                let hint = (default.as_deref() == Some(profile.id.as_str()))
                    .then_some(copy::DEFAULT_SHORTCUT);
                // TODO(icons): SquareChevronRight for cmd, Server for WSL
                if menu_row(ui, t, Icon::Terminal, t.text_secondary, &label, hint) {
                    chosen = Some((profile.clone(), false));
                }
            }
        }
        if self.shells == Shells::Real && cfg!(windows) && !self.discovery_complete {
            menu_note(ui, t, copy::LOOKING_FOR_WSL, t.text_muted);
        }

        if self.offers_elevation() {
            menu_rule(ui, t);
            menu_header(ui, t, copy::GROUP_ELEVATED, t.danger.tint_text);
            // WSL has no administrator variant: `sudo` is inside it.
            for profile in &self.elevatable.clone() {
                let label = format!("{}{}", profile.name, copy::ELEVATED_SUFFIX);
                // TODO(icons): ShieldAlert
                if menu_row(ui, t, Icon::Shield, t.danger.mark, &label, None) {
                    chosen = Some((profile.clone(), true));
                }
            }
        } else if self.shells == Shells::Real && !cfg!(windows) {
            menu_rule(ui, t);
            menu_note(ui, t, copy::NEED_ROOT, t.text_muted);
        }

        if let Some((profile, elevated)) = chosen {
            self.queue.push(Open::Profile { profile, cwd: None, elevated });
            ui.close_menu();
        }
    }
}

fn directories_home() -> Option<String> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(|home| home.to_string_lossy().into_owned())
        .filter(|home| !home.is_empty())
}

/// An invisible button for a menu to hang from; the caller paints over it.
fn blank_button() -> egui::Button<'static> {
    egui::Button::new("")
        .min_size(Vec2::splat(TOOL))
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
}

fn menu_header(ui: &mut Ui, t: &Tokens, label: &str, colour: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
    ui.painter().text(
        Pos2::new(rect.left() + 10.0, rect.center().y + 2.0),
        Align2::LEFT_CENTER,
        label,
        Type::Micro.font(),
        colour,
    );
    let _ = t;
}

fn menu_note(ui: &mut Ui, _t: &Tokens, label: &str, colour: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::hover());
    ui.painter().text(
        Pos2::new(rect.left() + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        Type::Small.font(),
        colour,
    );
}

fn menu_rule(ui: &mut Ui, t: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 9.0), Sense::hover());
    ui.painter().rect_filled(
        Rect::from_center_size(rect.center(), Vec2::new(rect.width(), 1.0)),
        0,
        t.border_subtle,
    );
}

/// One 28-pixel menu entry: icon, label, and a shortcut at the right.
fn menu_row(
    ui: &mut Ui,
    t: &Tokens,
    icon: Icon,
    icon_colour: Color32,
    label: &str,
    hint: Option<&str>,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if response.hovered() {
            ui.painter().rect_filled(rect, radius::BADGE, t.bg_surface_hover);
        }
        icon.paint(
            ui.painter(),
            Rect::from_center_size(
                Pos2::new(rect.left() + 17.0, rect.center().y),
                Vec2::splat(14.0),
            ),
            icon_colour,
        );
        ui.painter().text(
            Pos2::new(rect.left() + 34.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            Type::Small.font(),
            t.text_primary,
        );
        if let Some(hint) = hint {
            ui.painter().text(
                Pos2::new(rect.right() - 10.0, rect.center().y),
                Align2::RIGHT_CENTER,
                hint,
                Type::Small.font(),
                t.text_muted,
            );
        }
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    response.clicked()
}

/// A 24-pixel tool button at a fixed place in the bar.
#[allow(clippy::too_many_arguments)]
fn tool(
    ui: &mut Ui,
    t: &Tokens,
    rect: Rect,
    salt: &str,
    glyph: Glyph,
    enabled: bool,
    on: bool,
    label: &str,
) -> egui::Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, Id::new(("sb-terminal-tool", salt)), sense);
    if on {
        ui.painter().rect_filled(rect, radius::BADGE, t.rail_selected_bg);
    }
    paint_tool(ui, t, rect, glyph, enabled, response.hovered() && enabled);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    response.on_hover_text(label)
}

fn paint_tool(ui: &Ui, t: &Tokens, rect: Rect, glyph: Glyph, enabled: bool, hovered: bool) {
    if hovered {
        ui.painter().rect_filled(rect, radius::BADGE, t.bg_surface_hover);
    }
    let colour = if !enabled {
        t.text_disabled
    } else if hovered {
        t.text_primary
    } else {
        t.text_secondary
    };
    let painter = ui.painter();
    let centre = rect.center();
    let stroke = Stroke::new(1.5_f32, colour);
    let frame = Rect::from_center_size(centre, Vec2::new(14.0, 12.0));
    match glyph {
        Glyph::Icon(icon) => {
            icon.paint(painter, Rect::from_center_size(centre, Vec2::splat(16.0)), colour)
        }
        Glyph::Text(text) => {
            painter.text(centre, Align2::CENTER_CENTER, text, Type::SmallStrong.font(), colour);
        }
        // Drawn here because the icon set has no pictures for these yet.
        Glyph::Columns => {
            painter.rect_stroke(frame, 2, stroke, egui::StrokeKind::Middle);
            painter.line_segment([frame.center_top(), frame.center_bottom()], stroke);
        }
        Glyph::Rows => {
            painter.rect_stroke(frame, 2, stroke, egui::StrokeKind::Middle);
            painter.line_segment([frame.left_center(), frame.right_center()], stroke);
        }
        Glyph::Maximise | Glyph::Restore => {
            // Two arrows on a diagonal: pointing out to grow, in to shrink.
            let reach = 5.5;
            let head = 4.0;
            for sign in [-1.0_f32, 1.0] {
                let tip = centre + Vec2::new(sign * reach, -sign * reach);
                let tail = centre + Vec2::new(sign * 1.5, -sign * 1.5);
                painter.line_segment([tail, tip], stroke);
                let corner = if matches!(glyph, Glyph::Maximise) { tip } else { tail };
                let inward = if matches!(glyph, Glyph::Maximise) { -sign } else { sign };
                painter.line_segment([corner, corner + Vec2::new(inward * head, 0.0)], stroke);
                painter.line_segment([corner, corner + Vec2::new(0.0, -inward * head)], stroke);
            }
        }
    }
}
