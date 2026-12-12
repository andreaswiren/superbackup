//! The Containers and WSL sections' connection to the daemon, and what they
//! say when there is no list to show (`SECTIONS_SPEC.md` §13, mockup S18).
//!
//! Two things are here.
//!
//! **The wiring.** [`engines::Engines`](crate::gui::engines::Engines) decides
//! what should be asked and keeps what was answered, and knows nothing of
//! the window. This file is where it meets one: which screens are in front
//! ([`App::engines_visible`]), sending what it wants sent and holding the
//! `containers` subscription open for exactly as long as one of those
//! screens is ([`App::engines_tick`]), and the three things a person does to
//! an engine from here — start, stop or restart a container, read its log,
//! and open a terminal in it or in a distribution.
//!
//! **The states.** Every case in which there is no list: nothing has
//! answered yet, no engine on this PC, an engine that is installed and not
//! running, one that refuses this account, a daemon that runs as a service
//! account and so cannot see the person's engines at all, WSL not installed,
//! and a computer that is not Windows. Each says what is the matter in the
//! person's terms and offers only things that work.
//!
//! Nothing here starts an engine, and no button suggests it could: the
//! daemon offers no such thing.

use std::path::Path;
use std::time::Instant;

use egui::{Align, Layout, Sense, Ui, Vec2};
use superbackup_core::error::ErrorCode;
use superbackup_core::ipc::protocol::{ContainerVerb, ErrorPayload, Reply, Request};

use crate::gui::app::App;
use crate::gui::copy_sections as words;
use crate::gui::daemon::{EngineListKind, Intent};
use crate::gui::engines::{self, Docker, Engines, Visible, Wsl};
use crate::gui::icons::Icon;
use crate::gui::nav::{ContainersPage, Route, SettingsAnchor, SettingsSection, WslPage};
use crate::gui::sections::Visibility;
use crate::gui::theme::{self, space, Type};
use crate::gui::widgets::{self, Button};

/// One state: an icon, what is the matter, what it means, and what to do.
pub(crate) struct Notice {
    pub icon: Icon,
    pub title: String,
    pub body: String,
    /// Consequences, one a line, each with a small mark before it.
    pub points: Vec<String>,
    /// The first is the primary button.
    pub actions: Vec<String>,
    pub foot: Option<String>,
}

impl Notice {
    pub(crate) fn new(icon: Icon, title: impl Into<String>, body: impl Into<String>) -> Notice {
        Notice {
            icon,
            title: title.into(),
            body: body.into(),
            points: Vec::new(),
            actions: Vec::new(),
            foot: None,
        }
    }

    pub(crate) fn actions(mut self, actions: &[&str]) -> Notice {
        self.actions = actions.iter().map(|a| a.to_string()).collect();
        self
    }

    pub(crate) fn foot(mut self, foot: &str) -> Notice {
        self.foot = Some(foot.to_string());
        self
    }
}

/// Draw a notice in the middle of what is left of the screen. Returns the
/// index of the action that was pressed.
pub(crate) fn notice(ui: &mut Ui, notice: &Notice) -> Option<usize> {
    const WIDTH: f32 = 460.0;
    let t = theme::tokens(ui.ctx());
    let mut pressed = None;
    let available = ui.available_size();
    let width = WIDTH.min(available.x);

    // Measured first, so the block sits in the true middle.
    let body_h =
        widgets::galley_wrapped(ui, &notice.body, Type::Body, t.text_secondary, width).size().y;
    let mut height = 32.0 + space::XL + 24.0 + space::M + body_h;
    height += notice.points.len() as f32 * 22.0;
    if !notice.actions.is_empty() {
        height += space::XXL + 30.0;
    }
    if notice.foot.is_some() {
        height += space::XL + 18.0;
    }
    let top = ((available.y - height) / 2.0).max(0.0);

    ui.allocate_ui_with_layout(available, Layout::top_down(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(top);
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
        notice.icon.paint(ui.painter(), rect, t.text_muted);
        ui.add_space(space::XL);
        let title = widgets::galley_wrapped(ui, &notice.title, Type::H2, t.text_primary, width);
        let (rect, _) = ui.allocate_exact_size(title.size(), Sense::hover());
        ui.painter().galley(rect.min, title, t.text_primary);
        ui.add_space(space::M);
        ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Center), |ui| {
            let g = widgets::galley_wrapped(ui, &notice.body, Type::Body, t.text_secondary, width);
            let (rect, _) = ui.allocate_exact_size(g.size(), Sense::hover());
            ui.painter().galley(rect.min, g, t.text_secondary);
        });
        if !notice.points.is_empty() {
            // One block, centred as a whole, with its lines starting on one
            // edge: points centred one by one read as a ragged poem.
            let points: Vec<_> = notice
                .points
                .iter()
                .map(|p| {
                    widgets::galley_wrapped(ui, p, Type::Small, t.text_secondary, width - 20.0)
                })
                .collect();
            let block = points.iter().map(|g| g.size().x).fold(0.0_f32, f32::max) + 20.0;
            ui.allocate_ui_with_layout(Vec2::new(block, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for g in points {
                    ui.add_space(space::S);
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(block, g.size().y), Sense::hover());
                    ui.painter().circle_filled(
                        egui::Pos2::new(rect.left() + 6.0, rect.top() + 8.0),
                        2.0,
                        t.text_muted,
                    );
                    ui.painter().galley(
                        egui::Pos2::new(rect.left() + 20.0, rect.top()),
                        g,
                        t.text_secondary,
                    );
                }
            });
        }
        if !notice.actions.is_empty() {
            ui.add_space(space::XXL);
            // Centre the row: measure it, then indent by half of what is left.
            let widths: f32 = notice
                .actions
                .iter()
                .map(|a| widgets::galley(ui, a, Type::BodyStrong, t.text_primary).size().x + 26.0)
                .sum::<f32>()
                + space::M * (notice.actions.len().saturating_sub(1)) as f32;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::M;
                ui.add_space(((ui.available_width() - widths) / 2.0).max(0.0));
                for (index, label) in notice.actions.iter().enumerate() {
                    let button =
                        if index == 0 { Button::primary(label) } else { Button::secondary(label) };
                    if button.show(ui).clicked() {
                        pressed = Some(index);
                    }
                }
            });
        }
        if let Some(foot) = &notice.foot {
            ui.add_space(space::XL);
            let g = widgets::galley_wrapped(ui, foot, Type::Small, t.text_muted, width);
            let (rect, _) = ui.allocate_exact_size(g.size(), Sense::hover());
            ui.painter().galley(rect.min, g, t.text_muted);
        }
    });
    pressed
}

/// A spinner and a line, in the middle: something was asked and has not
/// answered.
pub(crate) fn waiting(ui: &mut Ui, line: &str) {
    let t = theme::tokens(ui.ctx());
    let available = ui.available_size();
    ui.allocate_ui_with_layout(available, Layout::top_down(Align::Center), |ui| {
        ui.add_space((available.y / 2.0 - 30.0).max(0.0));
        widgets::spinner(ui, 20.0, t.text_muted);
        ui.add_space(space::L);
        widgets::text(ui, line, Type::Body, t.text_secondary);
    });
}

fn verb_word(verb: ContainerVerb) -> &'static str {
    match verb {
        ContainerVerb::Start => words::docker::VERB_START,
        ContainerVerb::Stop => words::docker::VERB_STOP,
        ContainerVerb::Restart => words::docker::VERB_RESTART,
    }
}

/// The first twelve digits of an id: what people read.
pub(crate) fn short_id(id: &str) -> &str {
    id.get(..12).unwrap_or(id)
}

impl App {
    // -- the wiring ----------------------------------------------------------

    /// Put a machine in front of the window: for fixtures. The store is
    /// frozen, so nothing the daemon says replaces it.
    pub fn show_machine(&mut self, mut machine: Engines) {
        machine.freeze();
        self.engines = machine;
        self.found = self.engines.found(&self.sections.prefs.containers);
    }

    /// Which of the screens that show an engine are in front.
    pub(crate) fn engines_visible(&self) -> Visible {
        let mut visible = self.engines_route_visible();
        // A sheet that chooses containers, volumes or a distribution shows
        // an engine whatever page it was opened over; and so does the job
        // editor, for a job that covers them.
        use super::backup::Kind;
        let sheet = self.screens.backup.sheet.as_ref().map(|sheet| sheet.kind);
        let editing = match self.nav.current() {
            Route::JobEditor(_) => {
                self.screens.job_editor.draft.as_ref().map(|draft| draft.content)
            }
            _ => None,
        };
        use superbackup_core::model::JobContent;
        if matches!(sheet, Some(Kind::Containers | Kind::Volumes))
            || editing == Some(JobContent::Containers)
        {
            visible.docker = true;
            visible.list.get_or_insert(if sheet == Some(Kind::Volumes) {
                EngineListKind::Volumes
            } else {
                EngineListKind::Containers
            });
        }
        if sheet == Some(Kind::Wsl) || editing == Some(JobContent::Wsl) {
            visible.wsl = true;
        }
        visible
    }

    /// What the page in front shows of an engine.
    fn engines_route_visible(&self) -> Visible {
        match self.nav.current() {
            Route::Containers(page) => {
                let list = match page {
                    ContainersPage::Containers | ContainersPage::Compose => {
                        Some(EngineListKind::Containers)
                    }
                    ContainersPage::Images => Some(EngineListKind::Images),
                    ContainersPage::Volumes => Some(EngineListKind::Volumes),
                    ContainersPage::Networks => Some(EngineListKind::Networks),
                    // Snapshots are read from the destinations, not the engine.
                    ContainersPage::Snapshots => None,
                };
                Visible { docker: list.is_some(), list, ..Visible::default() }
            }
            Route::Container(id) => Visible {
                docker: true,
                list: Some(EngineListKind::Containers),
                container: Some(id.clone()),
                ..Visible::default()
            },
            Route::Wsl(WslPage::Distributions) | Route::Distribution(_) => {
                Visible { wsl: true, ..Visible::default() }
            }
            // The page lists the engines and says which of them answer.
            Route::Settings(SettingsSection::Containers) => {
                Visible { docker: true, wsl: true, ..Visible::default() }
            }
            _ => Visible::default(),
        }
    }

    /// Once a frame: ask what the store wants asked, hold the `containers`
    /// subscription for as long as a screen that needs it is in front, and
    /// redraw the smaller picture the sidebar uses.
    pub(crate) fn engines_tick(&mut self) {
        let visible = self.engines_visible();
        self.bridge.watch_engines(self.engines.live && visible.docker);
        let prefs = self.sections.prefs.containers.clone();
        for (intent, request) in self.engines.tick(&visible, &prefs, Instant::now()) {
            self.ask(intent, request);
        }
        self.found = self.engines.found(&prefs);
    }

    /// The daemon announced a change on an engine.
    pub(crate) fn engines_changed(&mut self, engine: Option<&str>) {
        let prefs = self.sections.prefs.containers.clone();
        self.engines.changed(engine, &prefs, Instant::now());
    }

    /// An answer. Returns whether it was one of this section's.
    pub(crate) fn engines_reply(&mut self, intent: &Intent, reply: &Reply) -> bool {
        match (intent, reply) {
            (Intent::ContainerAction(id, _), Reply::ContainerAction(done)) => {
                self.engines.busy.remove(id);
                self.engines.failed.remove(id);
                let name = done.name.as_str();
                let gone = done.state == "removed";
                match (done.action, done.changed) {
                    (ContainerVerb::Stop, _) if gone => {
                        self.toasts.info(words::docker::stopped_and_gone(name))
                    }
                    (ContainerVerb::Start, true) => {
                        self.toasts.success(words::docker::started(name))
                    }
                    (ContainerVerb::Start, false) => {
                        self.toasts.info(words::docker::already_running(name))
                    }
                    (ContainerVerb::Stop, true) => {
                        self.toasts.success(words::docker::stopped(name))
                    }
                    (ContainerVerb::Stop, false) => {
                        self.toasts.info(words::docker::already_stopped(name))
                    }
                    (ContainerVerb::Restart, _) => {
                        self.toasts.success(words::docker::restarted(name))
                    }
                }
                if gone && matches!(self.nav.current(), Route::Container(open) if open == id) {
                    self.go(Route::Containers(ContainersPage::Containers));
                }
                if done.state == "running" {
                    // The daemon's own event for this carries no name, so
                    // the banner about a container a backup left stopped
                    // is answered here, by the answer to the start.
                    self.backup_started_by_hand(name);
                }
                self.engines.acted();
                true
            }
            (Intent::ContainerTerminal(key) | Intent::WslTerminal(key), Reply::Terminal(shell)) => {
                self.engines.terminal_pending.remove(key);
                // Handed over exactly as it came: the daemon chose every
                // argument, and nothing here joins, quotes or adds to them.
                let folder = shell.cwd.as_deref().map(Path::new);
                match self.terminal.open_with_argv(&shell.title, &shell.argv, folder) {
                    Ok(()) => self.engines.handed_off.push(shell.clone()),
                    Err(reason) => {
                        self.toasts.danger(words::docker::terminal_failed(&shell.title), reason)
                    }
                }
                true
            }
            _ => self.engines.apply(intent, reply, chrono::Utc::now()),
        }
    }

    /// A refusal. Returns whether this section has said what there is to say
    /// about it, so that nothing else does.
    pub(crate) fn engines_failed(&mut self, intent: &Intent, payload: &ErrorPayload) -> bool {
        // "Type the passphrase first" is not a failure: the window asks, and
        // sends the request again. Only the row's spinner has to stop.
        let confirm = payload.code == ErrorCode::NeedsConfirmation;
        match intent {
            Intent::ContainerAction(id, verb) => {
                self.engines.busy.remove(id);
                if confirm {
                    return false;
                }
                let name = self
                    .engines
                    .container(id)
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| short_id(id).to_string());
                self.engines.failed.insert(id.clone(), (*verb, payload.message.clone()));
                self.toasts
                    .danger(words::docker::could_not(verb_word(*verb), &name), &payload.message);
                // It may be gone, or in another state than the row says.
                self.engines.acted();
                true
            }
            Intent::ContainerTerminal(id) => {
                self.engines.terminal_pending.remove(id);
                let name = self
                    .engines
                    .container(id)
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| short_id(id).to_string());
                self.toasts.danger(words::docker::terminal_failed(&name), &payload.message);
                true
            }
            Intent::WslTerminal(name) => {
                self.engines.terminal_pending.remove(name);
                self.toasts.danger(words::wsl::terminal_failed(name), &payload.message);
                true
            }
            other => self.engines.fail(other, &payload.message),
        }
    }

    /// The engine the requests are about, as the daemon named it.
    fn engine_in_use(&self) -> Option<String> {
        self.engines
            .chosen(&self.sections.prefs.containers)
            .filter(|e| e.ok())
            .map(|e| e.endpoint().to_string())
    }

    /// Start, stop or restart one container. By id, and only by id: a name
    /// can belong to another container by the time the request arrives.
    pub(crate) fn container_act(&mut self, id: &str, verb: ContainerVerb) {
        if self.engines.busy.contains_key(id) {
            return;
        }
        let Some(engine) = self.engine_in_use() else { return };
        let engine = Some(engine);
        let id = id.to_string();
        self.engines.busy.insert(id.clone(), verb);
        self.engines.failed.remove(&id);
        let request = match verb {
            ContainerVerb::Start => Request::ContainersStart { engine, id: id.clone() },
            // No timeout of the window's own: the container's, or the
            // engine's ten seconds.
            ContainerVerb::Stop => {
                Request::ContainersStop { engine, id: id.clone(), timeout_secs: None }
            }
            ContainerVerb::Restart => {
                Request::ContainersRestart { engine, id: id.clone(), timeout_secs: None }
            }
        };
        self.ask(Intent::ContainerAction(id, verb), request);
    }

    /// Ask for the command that is a shell in a container; the dock opens it
    /// when it arrives.
    pub(crate) fn container_terminal(&mut self, id: &str) {
        let Some(engine) = self.engine_in_use() else { return };
        if !self.engines.terminal_pending.insert(id.to_string()) {
            return;
        }
        self.ask(
            Intent::ContainerTerminal(id.to_string()),
            Request::ContainersTerminal { engine: Some(engine), id: id.to_string() },
        );
    }

    pub(crate) fn distro_terminal(&mut self, name: &str) {
        if !self.engines.terminal_pending.insert(name.to_string()) {
            return;
        }
        self.ask(
            Intent::WslTerminal(name.to_string()),
            Request::WslTerminal { name: name.to_string(), user: None },
        );
    }

    /// Read the end of a container's log. Once, now: nothing follows it.
    pub(crate) fn container_logs(&mut self, id: &str, timestamps: bool) {
        let Some(engine) = self.engine_in_use() else { return };
        let logs = self.engines.logs.entry(id.to_string()).or_default();
        if logs.loading {
            return;
        }
        logs.loading = true;
        logs.error = None;
        logs.timestamps = timestamps;
        self.ask(
            Intent::ContainerLogs(id.to_string()),
            Request::ContainersLogs {
                engine: Some(engine),
                id: id.to_string(),
                tail: Some(engines::LOG_TAIL),
                timestamps: Some(timestamps),
            },
        );
    }

    pub(crate) fn measure_sizes(&mut self) {
        let prefs = self.sections.prefs.containers.clone();
        if let Some((intent, request)) = self.engines.measure(&prefs) {
            self.ask(intent, request);
        }
    }

    /// Look at another engine from now on.
    pub(crate) fn use_engine(&mut self, name: &str) {
        self.sections.prefs.containers.follow_context = false;
        self.sections.prefs.containers.context = Some(name.to_string());
    }

    // -- the states ----------------------------------------------------------

    /// Draw what there is to say when the engine has no list to give.
    /// Returns `true` when it has said it, and the screen is taken.
    pub(crate) fn docker_notice(&mut self, ui: &mut Ui) -> bool {
        let prefs = self.sections.prefs.containers.clone();
        // The engines that do answer, for the states in which the one in use
        // does not: one press and the list is theirs.
        let others: Vec<String> = match self.engines.chosen(&prefs) {
            Some(chosen) => self
                .engines
                .engines
                .iter()
                .filter(|e| e.ok() && e.endpoint() != chosen.endpoint())
                .map(|e| e.name().to_string())
                .take(2)
                .collect(),
            None => Vec::new(),
        };
        let with_others = |mut n: Notice| {
            n.actions.extend(others.iter().map(|name| words::docker::use_engine(name)));
            n
        };

        let (n, kind) = match self.engines.docker(&prefs) {
            Docker::Ready(_) => return false,
            Docker::Looking => {
                waiting(ui, words::docker::LOOKING);
                return true;
            }
            Docker::Unknown(reason) => (
                Notice::new(Icon::Unplug, words::docker::UNKNOWN_TITLE, reason)
                    .actions(&[words::docker::LOOK_AGAIN]),
                0,
            ),
            Docker::None { service_account: true } => (
                Notice::new(
                    Icon::ServerCog,
                    words::docker::SERVICE_TITLE,
                    words::docker::SERVICE_BODY,
                )
                .actions(&[words::docker::LOOK_AGAIN, words::docker::SERVICE_SETTINGS])
                .foot(words::docker::SERVICE_FOOT),
                1,
            ),
            Docker::None { service_account: false } => (
                Notice::new(
                    Icon::Container,
                    words::state::NO_ENGINE_TITLE,
                    words::state::NO_ENGINE_BODY,
                )
                .actions(&[
                    words::docker::LOOK_AGAIN,
                    words::state::SECTION_SETTINGS,
                    words::state::HIDE_CONTAINERS,
                ])
                .foot(words::state::NO_ENGINE_FOOT),
                2,
            ),
            Docker::Off(engine) => {
                let product = &engine.summary.product_label;
                let mut n = Notice::new(
                    Icon::Unplug,
                    words::state::off_title(product),
                    words::state::off_body(engine.name(), engine.endpoint(), product),
                )
                .actions(&[words::state::TRY_AGAIN, words::state::OPEN_TERMINAL])
                .foot(words::state::OFF_RETRY);
                n.points.push(words::docker::OFF_NO_START.to_string());
                (with_others(n), 3)
            }
            Docker::Denied(engine) => {
                let title = if cfg!(windows) {
                    words::state::DENIED_TITLE_WINDOWS
                } else {
                    words::state::DENIED_TITLE
                };
                let mut n =
                    Notice::new(Icon::Unplug, title, words::state::denied_body(engine.endpoint()))
                        .actions(&[words::state::TRY_AGAIN])
                        .foot(words::state::DENIED_FOOT);
                n.points.push(words::state::denied_fix().to_string());
                (with_others(n), 4)
            }
            Docker::Unusable(engine) => (
                with_others(
                    Notice::new(
                        Icon::Unplug,
                        words::docker::unusable_title(engine.name()),
                        words::docker::unusable_body(
                            engine.endpoint(),
                            engine.summary.reason.as_deref().unwrap_or(""),
                        ),
                    )
                    .actions(&[words::state::TRY_AGAIN]),
                ),
                4,
            ),
        };

        let Some(pressed) = notice(ui, &n) else { return true };
        let label = n.actions[pressed].clone();
        // The engines to switch to come last, whatever the state.
        if let Some(name) = others.iter().find(|name| words::docker::use_engine(name) == label) {
            let name = name.clone();
            self.use_engine(&name);
            return true;
        }
        match (kind, pressed) {
            (_, 0) => self.refresh(),
            (1, _) => self.go(Route::Settings(SettingsSection::Service)),
            (2, 1) => self.go_setting(SettingsAnchor::ShowContainers),
            (2, _) => {
                self.sections.prefs.show_containers = Visibility::Never;
                self.go(Route::Dashboard);
            }
            (3, _) => self.terminal.set_open(true),
            _ => {}
        }
        true
    }

    /// The same, for WSL.
    pub(crate) fn wsl_notice(&mut self, ui: &mut Ui) -> bool {
        let icon = Icon::SquareTerminal;
        let (n, kind) = match self.engines.wsl_state() {
            Wsl::Ready(_) => return false,
            Wsl::Looking => {
                waiting(ui, words::wsl::LOOKING);
                return true;
            }
            Wsl::NotWindows => {
                (Notice::new(icon, words::wsl::NOT_WINDOWS_TITLE, words::wsl::NOT_WINDOWS_BODY), 0)
            }
            Wsl::NotInstalled => (
                Notice::new(icon, words::state::NO_WSL_TITLE, words::state::NO_WSL_BODY).actions(
                    &[
                        words::docker::LOOK_AGAIN,
                        words::state::SECTION_SETTINGS,
                        words::state::HIDE_WSL,
                    ],
                ),
                1,
            ),
            Wsl::ServiceAccount => (
                Notice::new(Icon::ServerCog, words::wsl::SERVICE_TITLE, words::wsl::SERVICE_BODY)
                    .actions(&[words::docker::LOOK_AGAIN, words::docker::SERVICE_SETTINGS])
                    .foot(words::docker::SERVICE_FOOT),
                2,
            ),
            Wsl::Failed(reason) => (
                Notice::new(icon, words::wsl::FAILED_TITLE, reason)
                    .actions(&[words::state::TRY_AGAIN]),
                3,
            ),
            Wsl::Unknown(reason) => (
                Notice::new(icon, words::wsl::UNKNOWN_TITLE, reason)
                    .actions(&[words::state::TRY_AGAIN]),
                3,
            ),
        };
        match (kind, notice(ui, &n)) {
            (_, None) => {}
            (_, Some(0)) => self.refresh(),
            (1, Some(1)) => self.go_setting(SettingsAnchor::ShowWsl),
            (1, Some(_)) => {
                self.sections.prefs.show_wsl = Visibility::Never;
                self.go(Route::Dashboard);
            }
            (2, Some(_)) => self.go(Route::Settings(SettingsSection::Service)),
            _ => {}
        }
        true
    }

    // -- the screens ---------------------------------------------------------

    pub(crate) fn show_containers(&mut self, ui: &mut Ui, page: ContainersPage) {
        if page == ContainersPage::Snapshots {
            // What the jobs have made is in the destinations, not on the
            // engine: the page is the same whether Docker answers or not.
            self.show_backup_snapshots(ui, false);
            return;
        }
        if self.docker_notice(ui) {
            return;
        }
        match page {
            ContainersPage::Containers => self.containers_list(ui),
            ContainersPage::Compose => self.compose_list(ui),
            ContainersPage::Images => self.images_list(ui),
            ContainersPage::Volumes => self.volumes_list(ui),
            ContainersPage::Networks => self.networks_list(ui),
            ContainersPage::Snapshots => {}
        }
    }

    pub(crate) fn show_wsl(&mut self, ui: &mut Ui, page: WslPage) {
        if page == WslPage::Snapshots {
            self.show_backup_snapshots(ui, true);
            return;
        }
        if self.wsl_notice(ui) {
            return;
        }
        self.distributions_list(ui);
    }
}
