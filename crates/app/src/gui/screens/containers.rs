//! The Containers section: its five lists and the container page
//! (`SECTIONS_SPEC.md` §5, mockups S2 to S6).
//!
//! Each list is the list pattern of [`crate::gui::list`] with its own
//! columns. What is drawn is what the daemon listed, kept in
//! [`crate::gui::engines::Engines`]; what can be done from here is what the
//! daemon offers and nothing more: start, stop and restart one container by
//! its id, read the end of its log, and open a terminal in it.
//!
//! # What the mockups draw that is not here
//!
//! `Back up…` is here, on a row, on the selection bar, on a Compose
//! project and on the container page: it opens the sheet of
//! [`super::backup`]. `Restore…` is not, because nothing restores a
//! container yet, and neither is the `Last backed up` column, because the
//! daemon does not say when a container was last in a snapshot. `Remove…`,
//! `Remove unused…`, `Pull again`, `Down…` and `Up` are things the daemon
//! does not do, and the window does not suggest it can. The Environment tab's `eye` is not drawn because there is nothing
//! behind it: the daemon sends the names of a container's variables and
//! never a value.

use std::time::Instant;

use chrono::{DateTime, Local, Utc};
use egui::{Align, Layout, Sense, Stroke, Ui, Vec2};
use superbackup_core::containers::view::{
    ContainerDetail, ContainerRow, ImageRow, LogStreamKind, MountRow, PortRow, VolumeRow,
};
use superbackup_core::ipc::protocol::ContainerVerb;

use super::engines::{notice, short_id, waiting, Notice};
use crate::gui::app::App;
use crate::gui::components::{self, MarkKind};
use crate::gui::copy_sections as words;
use crate::gui::daemon::EngineListKind;
use crate::gui::engines::{is_running, Engines};
use crate::gui::format;
use crate::gui::icons::Icon;
use crate::gui::list::{self, ButtonState, Column, Elide, Line, ListState, Pill, RowKey, Table};
use crate::gui::nav::{ContainersPage, Route};
use crate::gui::theme::{self, space, Type};
use crate::gui::widgets::{self, Button, ModalSize};

/// What the section remembers between frames.
#[derive(Default)]
pub struct State {
    pub containers: ListState,
    pub compose: ListState,
    pub images: ListState,
    pub volumes: ListState,
    pub networks: ListState,
    pub mounts: ListState,
    pub env: ListState,
    /// The containers are listed as one, not under their projects.
    pub ungrouped: bool,
    /// Several containers are about to be stopped or restarted, and the
    /// sheet that lists them is open: the ids.
    pub confirm: Option<(ContainerVerb, Vec<String>)>,
    /// The container page's tab, and the container it was chosen for.
    pub tab: usize,
    pub tab_for: Option<String>,
    /// The log was asked for with the engine's timestamps.
    pub timestamps: bool,
}

pub const TAB_OVERVIEW: usize = 0;
pub const TAB_MOUNTS: usize = 1;
pub const TAB_ENV: usize = 2;
pub const TAB_LOGS: usize = 3;

/// What a list asked for while it was being drawn.
enum Do {
    Open(String),
    Logs(String),
    Act(String, ContainerVerb),
    Many(ContainerVerb, Vec<String>),
    Terminal(String),
    Go(Route),
    ClearFilter,
    Dock,
    /// Show the containers of one project.
    Project(String),
    /// Open the sheet that backs up these containers, by name.
    BackUp(Vec<String>),
    /// Open the sheet that backs up one whole project.
    BackUpProject(String),
}

// ---------------------------------------------------------------------------
// Words made from what the engine says
// ---------------------------------------------------------------------------

/// `Running · 2 h`, `Exited (0) · 6 h`, `Paused`: the engine's own phrase,
/// shortened to fit a column.
pub fn state_text(state: &str, status: &str) -> String {
    let age = |text: &str| -> String {
        let text = text.trim().trim_end_matches(" ago").trim();
        let lower = text.to_lowercase();
        if lower.starts_with("less than") {
            return "now".to_string();
        }
        if lower.starts_with("about a minute") {
            return "1 min".to_string();
        }
        if lower.starts_with("about an hour") {
            return "1 h".to_string();
        }
        let mut words = text.split_whitespace();
        match (words.next(), words.next()) {
            (Some(n), Some(unit)) if n.chars().all(|c| c.is_ascii_digit()) => {
                let unit = match unit.trim_end_matches('s') {
                    "second" => "s",
                    "minute" => "min",
                    "hour" => "h",
                    "day" => "d",
                    "week" => "wk",
                    "month" => "mo",
                    "year" => "y",
                    other => other,
                };
                format!("{n} {unit}")
            }
            _ => text.to_string(),
        }
    };
    match state {
        "running" => match status.strip_prefix("Up ") {
            Some(rest) => {
                // "Up 2 hours (healthy)": the health goes with the age.
                let (time, health) = match rest.split_once(" (") {
                    Some((time, health)) => (time, Some(health.trim_end_matches(')'))),
                    None => (rest, None),
                };
                match health {
                    Some(health) => format!("Running · {} · {health}", age(time)),
                    None => format!("Running · {}", age(time)),
                }
            }
            None => "Running".to_string(),
        },
        "exited" => match status.strip_prefix("Exited ") {
            Some(rest) => match rest.split_once(") ") {
                Some((code, when)) => format!("Exited {code}) · {}", age(when)),
                None => format!("Exited {rest}"),
            },
            None => "Exited".to_string(),
        },
        "paused" => "Paused".to_string(),
        "restarting" => "Restarting".to_string(),
        "created" => "Created".to_string(),
        "dead" => "Dead".to_string(),
        "removing" => "Removing".to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            }
        }
    }
}

pub fn mark_for(state: &str) -> MarkKind {
    match state {
        "running" => MarkKind::Running,
        "paused" | "restarting" | "removing" => MarkKind::Paused,
        "dead" => MarkKind::Failed,
        _ => MarkKind::Stopped,
    }
}

/// The published host ports: `8080, 8443`, and `8080 +2` when there are more
/// than two.
pub fn ports_text(ports: &[PortRow]) -> String {
    let mut published: Vec<u16> = ports.iter().filter_map(|p| p.host_port).collect();
    published.sort_unstable();
    published.dedup();
    match published.as_slice() {
        [] => words::list::NEVER.to_string(),
        [one] => one.to_string(),
        [a, b] => format!("{a}, {b}"),
        [first, rest @ ..] => format!("{first} +{}", rest.len()),
    }
}

/// `host → container/protocol`, one a published port; the unpublished ones
/// as `container/protocol`.
fn ports_long(ports: &[PortRow]) -> String {
    let mut out: Vec<String> = ports
        .iter()
        .map(|p| match p.host_port {
            Some(host) => format!("{host} → {}/{}", p.container_port, p.protocol),
            None => format!("{}/{}", p.container_port, p.protocol),
        })
        .collect();
    out.dedup();
    if out.is_empty() {
        words::docker::NONE.to_string()
    } else {
        out.join(", ")
    }
}

/// An image reference as a repository and a tag. A reference by digest has
/// no tag.
pub fn split_reference(reference: &str) -> (String, String) {
    if let Some((repository, _digest)) = reference.split_once('@') {
        return (repository.to_string(), words::docker::NO_TAG.to_string());
    }
    let slash = reference.rfind('/').map_or(0, |i| i + 1);
    match reference[slash..].rfind(':') {
        Some(colon) => {
            let at = slash + colon;
            (reference[..at].to_string(), reference[at + 1..].to_string())
        }
        None => (reference.to_string(), words::docker::NO_TAG.to_string()),
    }
}

/// An anonymous volume's 64 hex digits as the first ten and the last eight.
pub fn anonymous_name(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= 20 {
        return name.to_string();
    }
    let head: String = chars[..10].iter().collect();
    let tail: String = chars[chars.len() - 8..].iter().collect();
    format!("{head}…{tail}")
}

fn named_volumes(mounts: &[MountRow]) -> Vec<&str> {
    mounts.iter().filter(|m| m.kind == "volume").filter_map(|m| m.name.as_deref()).collect()
}

/// `2 · 1.1 GB`: a container's named volumes and, when every one of them has
/// been measured, what they hold.
fn volumes_text(mounts: &[MountRow], volumes: &[VolumeRow]) -> String {
    let names = named_volumes(mounts);
    if names.is_empty() {
        return words::list::NEVER.to_string();
    }
    let sizes: Option<u64> = names
        .iter()
        .map(|name| volumes.iter().find(|v| v.name == *name).and_then(|v| v.size))
        .sum();
    match sizes {
        Some(bytes) => format!("{} · {}", names.len(), format::bytes(bytes)),
        None => names.len().to_string(),
    }
}

fn clock(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local).format("%H:%M:%S").to_string()
}

/// A timestamp the engine wrote, as the window writes them; as it came when
/// it is not one.
fn engine_time(raw: &str) -> String {
    match DateTime::parse_from_rfc3339(raw) {
        // The engine's "never": the year 1.
        Ok(at) if at.timestamp() <= 0 => words::docker::NEVER_STARTED.to_string(),
        Ok(at) => format::absolute_zoned(at.with_timezone(&Utc)),
        Err(_) => raw.to_string(),
    }
}

fn busy_word(verb: ContainerVerb) -> &'static str {
    match verb {
        ContainerVerb::Start => "Starting…",
        ContainerVerb::Stop => "Stopping…",
        ContainerVerb::Restart => "Restarting…",
    }
}

fn verb_word(verb: ContainerVerb) -> &'static str {
    match verb {
        ContainerVerb::Start => words::docker::VERB_START,
        ContainerVerb::Stop => words::docker::VERB_STOP,
        ContainerVerb::Restart => words::docker::VERB_RESTART,
    }
}

/// The footer every engine list has: what is listed, and how fresh it is.
fn engine_footer(ui: &mut Ui, engines: &Engines, what: &str, hint: &str, context: &str) {
    let now = Instant::now();
    let at = engines.refreshed_at.map(clock).unwrap_or_default();
    let (line, warn) = if let Some(reason) = &engines.list_error {
        (words::list::failed(what, reason), true)
    } else if engines.slow(now) {
        (words::list::waiting(what, context), false)
    } else if engines.is_stale(now) {
        (words::list::not_refreshed(what, &at), true)
    } else if at.is_empty() {
        (what.to_string(), false)
    } else {
        (words::list::refreshed(what, &at), false)
    };
    list::footer(ui, &line, warn, hint);
}

/// A state's mark and its words, in a cell.
fn state_cell(ui: &mut Ui, kind: MarkKind, label: &str) {
    let t = theme::tokens(ui.ctx());
    let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
    components::paint_mark(ui, dot.center(), kind);
    list::text(ui, label, Type::Small, t.text_secondary, Elide::End);
}

/// A leading 14px icon in a cell.
fn cell_icon(ui: &mut Ui, icon: Icon, colour: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
    icon.paint(ui.painter(), rect, colour);
}

impl App {
    /// The name of the engine in use, for the sentences that name it.
    fn context_name(&self) -> String {
        self.engines
            .chosen(&self.sections.prefs.containers)
            .map(|e| e.name().to_string())
            .unwrap_or_default()
    }

    /// Whether the keys of a list are the list's to read: no dialog is open
    /// over it and no shell has the keyboard.
    pub(crate) fn list_keys(&self) -> bool {
        self.modal.is_none()
            && !self.terminal.captures_keyboard()
            && self.screens.containers.confirm.is_none()
            && !self.backup_sheet_open()
    }

    pub(crate) fn open_container(&mut self, id: &str, tab: usize) {
        self.screens.containers.tab = tab;
        self.screens.containers.tab_for = Some(id.to_string());
        self.go(Route::Container(id.to_string()));
    }

    /// What a button of the selection bar does to the containers it is
    /// for. Starting is harmless and is done; stopping or restarting several
    /// interrupts several things, and says which first.
    pub fn act_on_many(&mut self, verb: ContainerVerb, ids: Vec<String>) {
        if verb == ContainerVerb::Start || ids.len() < 2 {
            for id in ids {
                self.container_act(&id, verb);
            }
        } else {
            self.screens.containers.confirm = Some((verb, ids));
        }
    }

    /// The answer to the sheet that names several containers: do it, or
    /// leave them as they are.
    pub fn answer_confirm(&mut self, yes: bool) {
        let Some((verb, ids)) = self.screens.containers.confirm.take() else { return };
        if yes {
            for id in &ids {
                self.container_act(id, verb);
            }
            self.screens.containers.containers.clear_ticks();
        }
    }

    fn perform(&mut self, todo: Vec<Do>, state: &mut ListState) {
        for action in todo {
            match action {
                Do::Open(id) => self.open_container(&id, TAB_OVERVIEW),
                Do::Logs(id) => self.open_container(&id, TAB_LOGS),
                Do::Act(id, verb) => self.container_act(&id, verb),
                Do::Many(verb, ids) => self.act_on_many(verb, ids),
                Do::Terminal(id) => self.container_terminal(&id),
                Do::Go(route) => self.go(route),
                Do::ClearFilter => {
                    state.filter = 0;
                    state.query.clear();
                }
                Do::Dock => self.terminal.set_open(true),
                Do::Project(name) => {
                    self.screens.containers.containers.filter = 0;
                    self.screens.containers.containers.query = name;
                    self.screens.containers.ungrouped = false;
                    self.go(Route::Containers(ContainersPage::Containers));
                }
                Do::BackUp(names) => self.back_up_containers(names),
                Do::BackUpProject(name) => self.back_up_project(&name),
            }
        }
    }

    /// What a list shows before its first listing has arrived, or when it
    /// could not be had. Returns `true` when that is all there is to show.
    fn list_not_ready(&mut self, ui: &mut Ui, kind: EngineListKind) -> bool {
        if self.engines.loaded[kind.index()] {
            return false;
        }
        match self.engines.list_error.clone() {
            Some(reason) => {
                let n = Notice::new(
                    Icon::Unplug,
                    words::docker::listing_failed(&self.context_name()),
                    reason,
                )
                .actions(&[words::state::TRY_AGAIN]);
                if notice(ui, &n).is_some() {
                    self.refresh();
                }
            }
            None => waiting(ui, words::docker::READING_ENGINE),
        }
        true
    }

    // -- Containers (S2) -----------------------------------------------------

    pub(crate) fn containers_list(&mut self, ui: &mut Ui) {
        const NAME: usize = 0;
        const IMAGE: usize = 1;
        const STATE: usize = 2;
        const PORTS: usize = 3;
        const VOLUMES: usize = 4;
        const ACTIONS: usize = 5;
        const COMPOSE: usize = 6;

        if self.list_not_ready(ui, EngineListKind::Containers) {
            return;
        }
        let t = theme::tokens(ui.ctx());
        let keys = self.list_keys();
        let context = self.context_name();
        let ungrouped = self.screens.containers.ungrouped;
        let mut state = std::mem::take(&mut self.screens.containers.containers);
        let mut todo: Vec<Do> = Vec::new();
        {
            let engines = &self.engines;
            let all = &engines.containers;
            state.retain(|key| all.iter().any(|c| c.id == key));
            let running = engines.running();
            let pills = [
                Pill { label: words::docker::ALL, count: all.len(), dot: None },
                Pill { label: words::docker::RUNNING, count: running, dot: Some(t.success.mark) },
                Pill { label: words::docker::STOPPED, count: all.len() - running, dot: None },
            ];

            let mut shown: Vec<&ContainerRow> = all
                .iter()
                .filter(|c| match state.filter {
                    1 => is_running(&c.state),
                    2 => !is_running(&c.state),
                    _ => true,
                })
                .filter(|c| {
                    if state.query.trim().is_empty() {
                        return true;
                    }
                    let ports = ports_text(&c.ports);
                    let mut fields: Vec<&str> =
                        vec![&c.name, &c.image, c.project.as_deref().unwrap_or(""), &ports];
                    fields.extend(named_volumes(&c.mounts));
                    list::matches(&state.query, &fields)
                })
                .collect();
            let (column, descending) = state.sort.unwrap_or((NAME, false));
            shown.sort_by(|a, b| {
                let order = match column {
                    IMAGE => a.image.cmp(&b.image),
                    STATE => a.state.cmp(&b.state),
                    _ => std::cmp::Ordering::Equal,
                };
                order.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            if descending {
                shown.reverse();
            }

            // The lines, and beside each the container it is.
            let mut lines: Vec<Line> = Vec::new();
            let mut at: Vec<Option<&ContainerRow>> = Vec::new();
            let mut projects: Vec<&str> =
                shown.iter().filter_map(|c| c.project.as_deref()).collect();
            projects.sort_unstable();
            projects.dedup();
            if ungrouped || projects.is_empty() {
                for c in &shown {
                    lines.push(Line::row(c.id.as_str()));
                    at.push(Some(*c));
                }
            } else {
                let mut groups: Vec<Option<&str>> = projects.iter().map(|p| Some(*p)).collect();
                if shown.iter().any(|c| c.project.is_none()) {
                    groups.push(None);
                }
                for group in groups {
                    let members: Vec<&ContainerRow> =
                        shown.iter().filter(|c| c.project.as_deref() == group).copied().collect();
                    let (key, title, note) = match group {
                        Some(name) => {
                            let project = engines.projects.iter().find(|p| p.name == name);
                            let path = project.and_then(|p| {
                                p.config_files.first().cloned().or_else(|| p.working_dir.clone())
                            });
                            (
                                format!("project:{name}"),
                                name.to_string(),
                                match path {
                                    Some(path) => words::docker::project_note(&path),
                                    None => words::docker::PROJECT_NOTE.to_string(),
                                },
                            )
                        }
                        None => (
                            "project:".to_string(),
                            words::docker::NOT_IN_PROJECT.to_string(),
                            String::new(),
                        ),
                    };
                    let folded = state.folded.contains(&key);
                    lines.push(Line::Group { key, title, count: members.len(), note });
                    at.push(None);
                    if !folded {
                        for c in members {
                            lines.push(Line::row(c.id.as_str()));
                            at.push(Some(c));
                        }
                    }
                }
            }

            // -- toolbar: the pills, or what is ticked
            if state.ticked.is_empty() {
                list::pills(ui, "containers", &mut state, &pills, words::list::FILTER);
            } else {
                let ticked: Vec<&ContainerRow> =
                    all.iter().filter(|c| state.is_ticked(&c.id)).collect();
                let up: Vec<String> =
                    ticked.iter().filter(|c| is_running(&c.state)).map(|c| c.id.clone()).collect();
                let down: Vec<String> =
                    ticked.iter().filter(|c| !is_running(&c.state)).map(|c| c.id.clone()).collect();
                let summary = words::docker::selection(up.len(), ticked.len());
                let names: Vec<String> = ticked.iter().map(|c| c.name.clone()).collect();
                let todo = &mut todo;
                list::selection_bar(ui, &mut state, &lines, &summary, |ui| {
                    if Button::secondary(&words::backup::back_up_count(names.len()))
                        .compact()
                        .icon(Icon::Archive)
                        .show(ui)
                        .clicked()
                    {
                        todo.push(Do::BackUp(names.clone()));
                    }
                    if Button::secondary(words::docker::START)
                        .compact()
                        .icon(Icon::Play)
                        .blocked_when(down.is_empty(), words::docker::NONE_TO_START)
                        .show(ui)
                        .clicked()
                    {
                        todo.push(Do::Many(ContainerVerb::Start, down.clone()));
                    }
                    if Button::secondary(words::docker::STOP)
                        .compact()
                        .icon(Icon::Square)
                        .blocked_when(up.is_empty(), words::docker::NONE_TO_STOP)
                        .show(ui)
                        .clicked()
                    {
                        todo.push(Do::Many(ContainerVerb::Stop, up.clone()));
                    }
                    if Button::secondary(words::docker::RESTART)
                        .compact()
                        .icon(Icon::RotateCw)
                        .blocked_when(up.is_empty(), words::docker::NONE_TO_STOP)
                        .show(ui)
                        .clicked()
                    {
                        todo.push(Do::Many(ContainerVerb::Restart, up.clone()));
                    }
                });
            }
            ui.add_space(10.0);

            if all.is_empty() {
                let n = Notice::new(
                    Icon::Container,
                    words::docker::empty_title(&context),
                    words::docker::empty_body(engines.images.len(), engines.volumes.len()),
                )
                .actions(&[words::state::OPEN_TERMINAL, words::docker::GO_VOLUMES]);
                match notice(ui, &n) {
                    Some(0) => todo.push(Do::Dock),
                    Some(_) => todo.push(Do::Go(Route::Containers(ContainersPage::Volumes))),
                    None => {}
                }
            } else if lines.is_empty() {
                let title = if state.query.trim().is_empty() {
                    words::list::none_in_filter(pills[state.filter.min(2)].label, "containers")
                } else {
                    words::list::nothing_matches(state.query.trim())
                };
                let n = Notice::new(Icon::SearchX, title, "").actions(&[words::list::CLEAR_FILTER]);
                if notice(ui, &n).is_some() {
                    todo.push(Do::ClearFilter);
                }
            } else {
                let mut columns = vec![
                    Column::flex(NAME, words::docker::NAME, 1.2, 150.0, 1).sortable(),
                    Column::flex(IMAGE, words::docker::IMAGE, 1.6, 140.0, 2).sortable(),
                    Column::fixed(STATE, words::docker::STATE, 136.0, 1).sortable(),
                    Column::fixed(PORTS, words::docker::PORTS, 104.0, 3),
                    Column::fixed(VOLUMES, words::docker::VOLUMES, 92.0, 3),
                ];
                if ungrouped {
                    columns.push(Column::fixed(COMPOSE, words::docker::COMPOSE, 110.0, 2));
                }
                columns.push(Column::fixed(ACTIONS, words::docker::ACTIONS, 152.0, 1));
                let dim = engines.slow(Instant::now());
                let table = Table {
                    id: "containers",
                    columns: &columns,
                    lines: &lines,
                    ticks: true,
                    keys,
                    dim,
                };
                let todo_cells = &mut todo;
                let outcome = table.show(ui, &mut state, list::FOOT, |ui, index, column| {
                    let Some(c) = at[index] else { return };
                    let up = is_running(&c.state);
                    let busy = engines.busy.get(&c.id).copied();
                    match column {
                        NAME => {
                            if let Some((verb, reason)) = engines.failed.get(&c.id) {
                                let (mark, response) =
                                    ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                                Icon::AlertTriangle.paint(ui.painter(), mark, t.danger.mark);
                                response.on_hover_text(words::docker::failed_tooltip(
                                    verb_word(*verb),
                                    reason,
                                ));
                            }
                            let tip = format!("{} · {}", c.name, short_id(&c.id));
                            if list::link(ui, &c.name, &tip, Elide::End).clicked() {
                                todo_cells.push(Do::Open(c.id.clone()));
                            }
                        }
                        IMAGE => {
                            list::text(
                                ui,
                                &c.image,
                                Type::MonoSmall,
                                t.text_secondary,
                                Elide::Middle,
                            );
                        }
                        STATE => match busy {
                            Some(verb) => {
                                widgets::spinner(ui, 12.0, t.text_secondary);
                                list::text(
                                    ui,
                                    busy_word(verb),
                                    Type::Small,
                                    t.text_secondary,
                                    Elide::End,
                                );
                            }
                            None => {
                                state_cell(ui, mark_for(&c.state), &state_text(&c.state, &c.status))
                            }
                        },
                        PORTS => {
                            list::text(
                                ui,
                                &ports_text(&c.ports),
                                Type::MonoSmall,
                                t.text_secondary,
                                Elide::End,
                            );
                        }
                        VOLUMES => {
                            let text = volumes_text(&c.mounts, &engines.volumes);
                            list::text(ui, &text, Type::Small, t.text_secondary, Elide::End);
                        }
                        COMPOSE => {
                            let project = c.project.as_deref().unwrap_or(words::list::NEVER);
                            list::text(ui, project, Type::Small, t.text_muted, Elide::End);
                        }
                        ACTIONS => {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let first = match (busy, up) {
                                (Some(_), _) => ButtonState::Busy,
                                (None, true) => ButtonState::Ready,
                                (None, false) => ButtonState::Tinted(t.success.mark),
                            };
                            let (icon, label, verb) = if up {
                                (Icon::Square, words::docker::STOP_KEY, ContainerVerb::Stop)
                            } else {
                                (Icon::Play, words::docker::START_KEY, ContainerVerb::Start)
                            };
                            if list::row_button(ui, icon, label, first).clicked() {
                                todo_cells.push(Do::Act(c.id.clone(), verb));
                            }
                            let restart = match (busy, up) {
                                (Some(_), _) => ButtonState::Dimmed(words::docker::WORKING),
                                (None, true) => ButtonState::Ready,
                                (None, false) => {
                                    ButtonState::Dimmed(words::docker::START_TO_RESTART)
                                }
                            };
                            if list::row_button(
                                ui,
                                Icon::RotateCw,
                                words::docker::RESTART_KEY,
                                restart,
                            )
                            .clicked()
                            {
                                todo_cells.push(Do::Act(c.id.clone(), ContainerVerb::Restart));
                            }
                            if list::row_button(
                                ui,
                                Icon::ScrollText,
                                words::docker::LOGS_KEY,
                                ButtonState::Ready,
                            )
                            .clicked()
                            {
                                todo_cells.push(Do::Logs(c.id.clone()));
                            }
                            let shell = if !up {
                                ButtonState::Dimmed(words::docker::START_FOR_TERMINAL)
                            } else if !engines.docker_cli {
                                ButtonState::Dimmed(words::docker::NO_DOCKER_CLI)
                            } else if engines.terminal_pending.contains(&c.id) {
                                ButtonState::Busy
                            } else {
                                ButtonState::Ready
                            };
                            if list::row_button(
                                ui,
                                Icon::SquareTerminal,
                                words::docker::TERMINAL_KEY,
                                shell,
                            )
                            .clicked()
                            {
                                todo_cells.push(Do::Terminal(c.id.clone()));
                            }
                            if list::row_button(
                                ui,
                                Icon::Archive,
                                words::backup::BACK_UP_KEY,
                                ButtonState::Ready,
                            )
                            .clicked()
                            {
                                todo_cells.push(Do::BackUp(vec![c.name.clone()]));
                            }
                        }
                        _ => {}
                    }
                });
                if let Some(column) = outcome.sort {
                    state.sort_by(column, false);
                }
                if let Some(id) = outcome.open {
                    todo.push(Do::Open(id));
                }
                if let Some((id, key)) = outcome.key {
                    if let Some(c) = engines.container(&id) {
                        let up = is_running(&c.state);
                        match key {
                            RowKey::StartStop if up => todo.push(Do::Act(id, ContainerVerb::Stop)),
                            RowKey::StartStop => todo.push(Do::Act(id, ContainerVerb::Start)),
                            RowKey::Restart if up => todo.push(Do::Act(id, ContainerVerb::Restart)),
                            RowKey::Logs => todo.push(Do::Logs(id)),
                            RowKey::Terminal if up && engines.docker_cli => {
                                todo.push(Do::Terminal(id))
                            }
                            // The ticked rows, or with none ticked the one
                            // the keyboard is on.
                            RowKey::Backup => {
                                let ticked: Vec<String> = all
                                    .iter()
                                    .filter(|c| state.is_ticked(&c.id))
                                    .map(|c| c.name.clone())
                                    .collect();
                                todo.push(Do::BackUp(if ticked.is_empty() {
                                    vec![c.name.clone()]
                                } else {
                                    ticked
                                }));
                            }
                            _ => {}
                        }
                    }
                }
                let mut what = words::docker::count(all.len(), "container", "containers");
                if engines.truncated[EngineListKind::Containers.index()] {
                    what = format!("{what} · {}", words::list::TRUNCATED);
                }
                engine_footer(ui, engines, &what, words::list::KEYS, &context);
            }
        }
        self.perform(todo, &mut state);
        self.screens.containers.containers = state;
        self.confirm_sheet(ui.ctx());
    }

    /// The one-line sheet before several containers are stopped or
    /// restarted: which, and one button that names what it does.
    fn confirm_sheet(&mut self, ctx: &egui::Context) {
        let Some((verb, ids)) = self.screens.containers.confirm.clone() else { return };
        let t = theme::tokens(ctx);
        let rows: Vec<(String, bool)> = ids
            .iter()
            .map(|id| {
                let name = self
                    .engines
                    .container(id)
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| short_id(id).to_string());
                let rm = self.engines.details.get(id).is_some_and(|d| d.auto_remove);
                (name, rm)
            })
            .collect();
        let (title, button) = match verb {
            ContainerVerb::Restart => {
                (words::docker::restart_title(ids.len()), words::docker::restart_count(ids.len()))
            }
            _ => (words::docker::stop_title(ids.len()), words::docker::stop_count(ids.len())),
        };
        let mut go = false;
        let mut cancel = false;
        let (close, ()) = widgets::modal(
            ctx,
            "containers-confirm",
            ModalSize::Small,
            &title,
            None,
            false,
            |shell| {
                shell.body(|ui| {
                    widgets::paragraph(ui, words::docker::STOP_BODY, Type::Body, t.text_secondary);
                    ui.add_space(space::L);
                    for (name, rm) in &rows {
                        ui.horizontal(|ui| {
                            cell_icon(ui, Icon::Container, t.text_muted);
                            widgets::text_capped(ui, name, Type::BodyStrong, t.text_primary, 260.0);
                            if *rm {
                                widgets::text(
                                    ui,
                                    words::docker::STOP_RM,
                                    Type::Small,
                                    t.warning.mark,
                                );
                            }
                        });
                    }
                });
                shell.footer(|ui| {
                    if Button::primary(&button).show(ui).clicked() {
                        go = true;
                    }
                    if Button::secondary(words::docker::CANCEL).show(ui).clicked() {
                        cancel = true;
                    }
                });
            },
        );
        if go || cancel || close {
            self.answer_confirm(go);
        }
    }

    // -- Compose (S4) --------------------------------------------------------

    pub(crate) fn compose_list(&mut self, ui: &mut Ui) {
        const NAME: usize = 0;
        const FOLDER: usize = 1;
        const SERVICES: usize = 2;
        const VOLUMES: usize = 3;
        const ACTIONS: usize = 4;

        if self.list_not_ready(ui, EngineListKind::Containers) {
            return;
        }
        let t = theme::tokens(ui.ctx());
        let keys = self.list_keys();
        let context = self.context_name();
        let mut state = std::mem::take(&mut self.screens.containers.compose);
        let mut todo: Vec<Do> = Vec::new();
        {
            let engines = &self.engines;
            let all = &engines.projects;
            state.retain(|key| all.iter().any(|p| p.name == key));
            let mut shown: Vec<_> = all
                .iter()
                .filter(|p| {
                    list::matches(&state.query, &[&p.name, p.working_dir.as_deref().unwrap_or("")])
                })
                .collect();
            shown.sort_by_key(|p| p.name.to_lowercase());
            if matches!(state.sort, Some((_, true))) {
                shown.reverse();
            }
            let lines: Vec<Line> = shown.iter().map(|p| Line::row(p.name.as_str())).collect();
            let pills = [Pill { label: words::docker::ALL, count: all.len(), dot: None }];
            list::pills(ui, "compose", &mut state, &pills, words::list::FILTER);
            ui.add_space(10.0);

            if all.is_empty() {
                let n = Notice::new(
                    Icon::Layers,
                    words::docker::empty_kind("Compose projects", &context),
                    words::docker::EMPTY_COMPOSE_BODY,
                );
                notice(ui, &n);
            } else if lines.is_empty() {
                let n = Notice::new(
                    Icon::SearchX,
                    words::list::nothing_matches(state.query.trim()),
                    "",
                )
                .actions(&[words::list::CLEAR_FILTER]);
                if notice(ui, &n).is_some() {
                    todo.push(Do::ClearFilter);
                }
            } else {
                let columns = [
                    Column::flex(NAME, words::docker::NAME, 1.0, 150.0, 1).sortable(),
                    Column::flex(FOLDER, words::docker::FOLDER, 1.8, 160.0, 2),
                    Column::fixed(SERVICES, words::docker::SERVICES, 136.0, 1),
                    Column::fixed(VOLUMES, words::docker::VOLUMES, 92.0, 3),
                    Column::fixed(ACTIONS, words::docker::ACTIONS, 64.0, 1),
                ];
                let table = Table {
                    id: "compose",
                    columns: &columns,
                    lines: &lines,
                    ticks: false,
                    keys,
                    dim: false,
                };
                let todo_cells = &mut todo;
                let outcome = table.show(ui, &mut state, list::FOOT, |ui, index, column| {
                    let p = shown[index];
                    match column {
                        NAME => {
                            cell_icon(ui, Icon::Layers, t.text_muted);
                            if list::link(ui, &p.name, words::docker::OPEN_PROJECT, Elide::End)
                                .clicked()
                            {
                                todo_cells.push(Do::Project(p.name.clone()));
                            }
                        }
                        FOLDER => {
                            let folder = p.working_dir.as_deref().unwrap_or(words::list::NEVER);
                            list::text(
                                ui,
                                folder,
                                Type::MonoSmall,
                                t.text_secondary,
                                Elide::Middle,
                            );
                        }
                        SERVICES => {
                            let total = p.container_ids.len();
                            let kind = if p.running == 0 {
                                MarkKind::Stopped
                            } else if p.running < total {
                                MarkKind::Paused
                            } else {
                                MarkKind::Running
                            };
                            state_cell(
                                ui,
                                kind,
                                &words::docker::services_running(p.running, total),
                            );
                        }
                        VOLUMES => {
                            let mut names: Vec<&str> = engines
                                .containers
                                .iter()
                                .filter(|c| c.project.as_deref() == Some(p.name.as_str()))
                                .flat_map(|c| named_volumes(&c.mounts))
                                .collect();
                            names.sort_unstable();
                            names.dedup();
                            let text = if names.is_empty() {
                                words::list::NEVER.to_string()
                            } else {
                                names.len().to_string()
                            };
                            list::text(ui, &text, Type::Small, t.text_secondary, Elide::End);
                        }
                        ACTIONS => {
                            let open = list::row_button(
                                ui,
                                Icon::List,
                                words::docker::OPEN_PROJECT,
                                ButtonState::Ready,
                            );
                            if open.clicked() {
                                todo_cells.push(Do::Project(p.name.clone()));
                            }
                            if list::row_button(
                                ui,
                                Icon::Archive,
                                words::backup::BACK_UP_PROJECT,
                                ButtonState::Ready,
                            )
                            .clicked()
                            {
                                todo_cells.push(Do::BackUpProject(p.name.clone()));
                            }
                        }
                        _ => {}
                    }
                });
                if let Some(column) = outcome.sort {
                    state.sort_by(column, false);
                }
                if let Some(name) = outcome.open {
                    todo.push(Do::Project(name));
                }
                let what = words::docker::count(all.len(), "project", "projects");
                engine_footer(ui, engines, &what, words::list::KEYS_PLAIN, &context);
            }
        }
        self.perform(todo, &mut state);
        self.screens.containers.compose = state;
    }

    // -- Images (S5) ---------------------------------------------------------

    pub(crate) fn images_list(&mut self, ui: &mut Ui) {
        const REPOSITORY: usize = 0;
        const TAG: usize = 1;
        const USED_BY: usize = 2;
        const ID: usize = 3;
        const SIZE: usize = 4;

        if self.list_not_ready(ui, EngineListKind::Images) {
            return;
        }
        let t = theme::tokens(ui.ctx());
        let keys = self.list_keys();
        let context = self.context_name();
        let mut state = std::mem::take(&mut self.screens.containers.images);
        let mut todo: Vec<Do> = Vec::new();
        let mut copied = false;
        {
            let engines = &self.engines;
            let all = &engines.images;
            state.retain(|key| all.iter().any(|i| i.id == key));
            let in_use = all.iter().filter(|i| !i.used_by.is_empty()).count();
            let pills = [
                Pill { label: words::docker::ALL, count: all.len(), dot: None },
                Pill { label: words::docker::IN_USE, count: in_use, dot: Some(t.success.mark) },
                Pill { label: words::docker::UNUSED, count: all.len() - in_use, dot: None },
            ];
            let name_of = |i: &ImageRow| -> (String, String) {
                match i.refs.first() {
                    Some(reference) => split_reference(reference),
                    None => (words::docker::NO_TAG.to_string(), words::docker::NO_TAG.to_string()),
                }
            };
            let mut shown: Vec<(&ImageRow, String, String)> = all
                .iter()
                .filter(|i| match state.filter {
                    1 => !i.used_by.is_empty(),
                    2 => i.used_by.is_empty(),
                    _ => true,
                })
                .map(|i| {
                    let (repository, tag) = name_of(i);
                    (i, repository, tag)
                })
                .filter(|(i, repository, tag)| {
                    let used = i.used_by.join(" ");
                    list::matches(&state.query, &[repository, tag, &i.id, &used])
                })
                .collect();
            // Largest first, unless a header says otherwise.
            let (column, descending) = state.sort.unwrap_or((SIZE, true));
            shown.sort_by(|a, b| match column {
                REPOSITORY => a.1.to_lowercase().cmp(&b.1.to_lowercase()).then(a.2.cmp(&b.2)),
                _ => a.0.size.cmp(&b.0.size).then_with(|| b.1.cmp(&a.1)),
            });
            if descending {
                shown.reverse();
            }
            let lines: Vec<Line> = shown.iter().map(|(i, _, _)| Line::row(i.id.as_str())).collect();
            list::pills(ui, "images", &mut state, &pills, words::list::FILTER);
            ui.add_space(10.0);

            if all.is_empty() {
                notice(
                    ui,
                    &Notice::new(Icon::Disc3, words::docker::empty_kind("images", &context), ""),
                );
            } else if lines.is_empty() {
                let title = if state.query.trim().is_empty() {
                    words::list::none_in_filter(pills[state.filter.min(2)].label, "images")
                } else {
                    words::list::nothing_matches(state.query.trim())
                };
                let n = Notice::new(Icon::SearchX, title, "").actions(&[words::list::CLEAR_FILTER]);
                if notice(ui, &n).is_some() {
                    todo.push(Do::ClearFilter);
                }
            } else {
                let columns = [
                    Column::flex(REPOSITORY, words::docker::REPOSITORY, 1.0, 200.0, 1).sortable(),
                    Column::fixed(TAG, words::docker::TAG, 132.0, 1),
                    Column::fixed(USED_BY, words::docker::USED_BY, 164.0, 2),
                    Column::fixed(ID, words::docker::ID, 104.0, 3),
                    Column::fixed(SIZE, words::docker::SIZE, 78.0, 1).sortable().right(),
                ];
                let dim = engines.slow(Instant::now());
                let table = Table {
                    id: "images",
                    columns: &columns,
                    lines: &lines,
                    ticks: false,
                    keys,
                    dim,
                };
                let copied = &mut copied;
                let outcome = table.show(ui, &mut state, list::FOOT, |ui, index, column| {
                    let (i, repository, tag) = &shown[index];
                    match column {
                        REPOSITORY => {
                            cell_icon(ui, Icon::Disc3, t.text_muted);
                            if !i.pullable {
                                // Measured first, so the name is cut and the
                                // badge is not.
                                let badge = widgets::galley(
                                    ui,
                                    words::docker::BUILT_HERE,
                                    Type::SmallStrong,
                                    t.text_primary,
                                )
                                .size()
                                .x + 30.0;
                                let room = (ui.available_width() - badge).max(40.0);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(room, list::ROW),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        list::text(
                                            ui,
                                            repository,
                                            Type::BodyStrong,
                                            t.text_primary,
                                            Elide::Middle,
                                        )
                                    },
                                );
                                widgets::neutral_badge(ui, words::docker::BUILT_HERE, None)
                                    .on_hover_text(words::docker::BUILT_HERE_TOOLTIP);
                            } else {
                                let more = i.refs.len().saturating_sub(1);
                                let response = list::text(
                                    ui,
                                    repository,
                                    Type::BodyStrong,
                                    t.text_primary,
                                    Elide::Middle,
                                );
                                if more > 0 {
                                    response.on_hover_text(i.refs.join("\n"));
                                }
                            }
                        }
                        TAG => {
                            list::text(ui, tag, Type::MonoSmall, t.text_secondary, Elide::End);
                        }
                        USED_BY => match i.used_by.as_slice() {
                            [] => {
                                list::text(
                                    ui,
                                    words::docker::NOT_IN_USE,
                                    Type::Small,
                                    t.text_muted,
                                    Elide::End,
                                );
                            }
                            [first, rest @ ..] => {
                                cell_icon(ui, Icon::Container, t.text_muted);
                                let text = if rest.is_empty() {
                                    first.clone()
                                } else {
                                    format!("{first} +{}", rest.len())
                                };
                                list::text(ui, &text, Type::Small, t.text_secondary, Elide::End)
                                    .on_hover_text(i.used_by.join("\n"));
                            }
                        },
                        ID => {
                            let short = short_id(i.id.trim_start_matches("sha256:"));
                            let response =
                                list::text(ui, short, Type::MonoSmall, t.text_muted, Elide::End)
                                    .interact(Sense::click())
                                    .on_hover_text(words::docker::COPY_ID);
                            if response.clicked() {
                                ui.ctx().copy_text(i.id.clone());
                                *copied = true;
                            }
                        }
                        SIZE => {
                            list::text(
                                ui,
                                &format::bytes(i.size),
                                Type::Small,
                                t.text_secondary,
                                Elide::End,
                            );
                        }
                        _ => {}
                    }
                });
                if let Some(column) = outcome.sort {
                    state.sort_by(column, column == SIZE);
                }
                let what = words::docker::count(all.len(), "image", "images");
                engine_footer(ui, engines, &what, words::list::KEYS_READ, &context);
            }
        }
        if copied {
            self.toasts.info(words::docker::COPIED);
        }
        self.perform(todo, &mut state);
        self.screens.containers.images = state;
    }

    // -- Volumes (S6) --------------------------------------------------------

    pub(crate) fn volumes_list(&mut self, ui: &mut Ui) {
        const NAME: usize = 0;
        const USED_BY: usize = 1;
        const DRIVER: usize = 2;
        const SIZE: usize = 3;

        if self.list_not_ready(ui, EngineListKind::Volumes) {
            return;
        }
        let t = theme::tokens(ui.ctx());
        let keys = self.list_keys();
        let context = self.context_name();
        let mut state = std::mem::take(&mut self.screens.containers.volumes);
        let mut todo: Vec<Do> = Vec::new();
        {
            let engines = &self.engines;
            let all = &engines.volumes;
            state.retain(|key| all.iter().any(|v| v.name == key));
            let in_use = all.iter().filter(|v| !v.used_by.is_empty()).count();
            let pills = [
                Pill { label: words::docker::ALL, count: all.len(), dot: None },
                Pill { label: words::docker::IN_USE, count: in_use, dot: Some(t.success.mark) },
                Pill { label: words::docker::UNUSED, count: all.len() - in_use, dot: None },
            ];
            let mut shown: Vec<&VolumeRow> = all
                .iter()
                .filter(|v| match state.filter {
                    1 => !v.used_by.is_empty(),
                    2 => v.used_by.is_empty(),
                    _ => true,
                })
                .filter(|v| {
                    let used = v.used_by.join(" ");
                    list::matches(
                        &state.query,
                        &[&v.name, &used, v.project.as_deref().unwrap_or("")],
                    )
                })
                .collect();
            // Largest first; what has not been measured after what has.
            let (column, descending) = state.sort.unwrap_or((SIZE, true));
            shown.sort_by(|a, b| match column {
                NAME => b.name.to_lowercase().cmp(&a.name.to_lowercase()),
                _ => a.size.cmp(&b.size).then_with(|| b.name.cmp(&a.name)),
            });
            if descending != (column == NAME) {
                shown.reverse();
            }
            let lines: Vec<Line> = shown.iter().map(|v| Line::row(v.name.as_str())).collect();
            list::pills(ui, "volumes", &mut state, &pills, words::list::FILTER);
            ui.add_space(10.0);

            if all.is_empty() {
                notice(
                    ui,
                    &Notice::new(
                        Icon::Database,
                        words::docker::empty_kind("volumes", &context),
                        "",
                    ),
                );
            } else if lines.is_empty() {
                let title = if state.query.trim().is_empty() {
                    words::list::none_in_filter(pills[state.filter.min(2)].label, "volumes")
                } else {
                    words::list::nothing_matches(state.query.trim())
                };
                let n = Notice::new(Icon::SearchX, title, "").actions(&[words::list::CLEAR_FILTER]);
                if notice(ui, &n).is_some() {
                    todo.push(Do::ClearFilter);
                }
            } else {
                let columns = [
                    Column::flex(NAME, words::docker::NAME, 1.0, 180.0, 1).sortable(),
                    Column::fixed(USED_BY, words::docker::USED_BY, 170.0, 2),
                    Column::fixed(DRIVER, words::docker::DRIVER, 80.0, 3),
                    Column::fixed(SIZE, words::docker::SIZE, 84.0, 1).sortable().right(),
                ];
                let dim = engines.slow(Instant::now());
                let table = Table {
                    id: "volumes",
                    columns: &columns,
                    lines: &lines,
                    ticks: false,
                    keys,
                    dim,
                };
                let outcome = table.show(ui, &mut state, list::FOOT, |ui, index, column| {
                    let v = shown[index];
                    match column {
                        NAME => {
                            cell_icon(ui, Icon::Database, t.text_muted);
                            if v.anonymous {
                                let word = widgets::galley(
                                    ui,
                                    words::docker::ANONYMOUS,
                                    Type::Small,
                                    t.text_muted,
                                )
                                .size()
                                .x + space::M;
                                let room = (ui.available_width() - word).max(40.0);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(room, list::ROW),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        list::text(
                                            ui,
                                            &anonymous_name(&v.name),
                                            Type::MonoSmall,
                                            t.text_primary,
                                            Elide::End,
                                        )
                                        .on_hover_text(&v.name)
                                    },
                                );
                                widgets::text(
                                    ui,
                                    words::docker::ANONYMOUS,
                                    Type::Small,
                                    t.text_muted,
                                );
                            } else {
                                list::text(
                                    ui,
                                    &v.name,
                                    Type::BodyStrong,
                                    t.text_primary,
                                    Elide::End,
                                );
                            }
                        }
                        USED_BY => match v.used_by.as_slice() {
                            [] => {
                                list::text(
                                    ui,
                                    words::docker::NOT_IN_USE,
                                    Type::Small,
                                    t.text_muted,
                                    Elide::End,
                                );
                            }
                            [first, rest @ ..] => {
                                let text = if rest.is_empty() {
                                    first.clone()
                                } else {
                                    format!("{first} +{}", rest.len())
                                };
                                list::text(ui, &text, Type::Small, t.text_secondary, Elide::End)
                                    .on_hover_text(v.used_by.join("\n"));
                            }
                        },
                        DRIVER => {
                            list::text(ui, &v.driver, Type::Small, t.text_muted, Elide::End);
                        }
                        SIZE => match v.size {
                            Some(bytes) => {
                                list::text(
                                    ui,
                                    &format::bytes(bytes),
                                    Type::Small,
                                    t.text_secondary,
                                    Elide::End,
                                );
                            }
                            None if engines.sizes.measuring => {
                                list::text(ui, "…", Type::Small, t.text_muted, Elide::End)
                                    .on_hover_text(words::docker::MEASURING);
                            }
                            None => {
                                list::text(
                                    ui,
                                    words::docker::UNMEASURED,
                                    Type::Small,
                                    t.text_muted,
                                    Elide::End,
                                )
                                .on_hover_text(words::docker::UNMEASURED_TOOLTIP);
                            }
                        },
                        _ => {}
                    }
                });
                if let Some(column) = outcome.sort {
                    state.sort_by(column, column == SIZE);
                }
                let mut what = words::docker::count(all.len(), "volume", "volumes");
                if let Some(reason) = &engines.sizes.error {
                    what = format!("{what} · {}", words::docker::measure_failed(reason));
                } else if let Some(at) = engines.sizes.measured_at {
                    what = format!("{what} · {}", words::docker::measured(&format::absolute(at)));
                }
                engine_footer(ui, engines, &what, words::list::KEYS_READ, &context);
            }
        }
        self.perform(todo, &mut state);
        self.screens.containers.volumes = state;
    }

    // -- Networks (§5.7) -----------------------------------------------------

    pub(crate) fn networks_list(&mut self, ui: &mut Ui) {
        const NAME: usize = 0;
        const DRIVER: usize = 1;
        const SCOPE: usize = 2;
        const SUBNET: usize = 3;
        const CONTAINERS: usize = 4;
        const COMPOSE: usize = 5;

        if self.list_not_ready(ui, EngineListKind::Networks) {
            return;
        }
        let t = theme::tokens(ui.ctx());
        let keys = self.list_keys();
        let context = self.context_name();
        let mut state = std::mem::take(&mut self.screens.containers.networks);
        let mut todo: Vec<Do> = Vec::new();
        {
            let engines = &self.engines;
            let all = &engines.networks;
            state.retain(|key| all.iter().any(|n| n.id == key));
            let mut shown: Vec<_> = all
                .iter()
                .filter(|n| {
                    let members = n.containers.join(" ");
                    list::matches(
                        &state.query,
                        &[&n.name, &n.driver, &members, n.project.as_deref().unwrap_or("")],
                    )
                })
                .collect();
            shown.sort_by_key(|n| n.name.to_lowercase());
            if matches!(state.sort, Some((_, true))) {
                shown.reverse();
            }
            let lines: Vec<Line> = shown.iter().map(|n| Line::row(n.id.as_str())).collect();
            let pills = [Pill { label: words::docker::ALL, count: all.len(), dot: None }];
            list::pills(ui, "networks", &mut state, &pills, words::list::FILTER);
            ui.add_space(10.0);

            if all.is_empty() {
                notice(
                    ui,
                    &Notice::new(
                        Icon::Network,
                        words::docker::empty_kind("networks", &context),
                        "",
                    ),
                );
            } else if lines.is_empty() {
                let n = Notice::new(
                    Icon::SearchX,
                    words::list::nothing_matches(state.query.trim()),
                    "",
                )
                .actions(&[words::list::CLEAR_FILTER]);
                if notice(ui, &n).is_some() {
                    todo.push(Do::ClearFilter);
                }
            } else {
                let columns = [
                    Column::flex(NAME, words::docker::NAME, 1.0, 150.0, 1).sortable(),
                    Column::fixed(DRIVER, words::docker::DRIVER, 90.0, 2),
                    Column::fixed(SCOPE, words::docker::SCOPE, 80.0, 3),
                    Column::fixed(SUBNET, words::docker::SUBNET, 150.0, 2),
                    Column::flex(CONTAINERS, words::docker::CONTAINERS, 1.2, 140.0, 1),
                    Column::fixed(COMPOSE, words::docker::COMPOSE, 110.0, 3),
                ];
                let table = Table {
                    id: "networks",
                    columns: &columns,
                    lines: &lines,
                    ticks: false,
                    keys,
                    dim: false,
                };
                let below = list::FOOT + 26.0 + ui.spacing().item_spacing.y;
                let outcome = table.show(ui, &mut state, below, |ui, index, column| {
                    let n = shown[index];
                    match column {
                        NAME => {
                            cell_icon(ui, Icon::Network, t.text_muted);
                            if n.builtin {
                                let badge = widgets::galley(
                                    ui,
                                    words::docker::BUILT_IN,
                                    Type::SmallStrong,
                                    t.text_primary,
                                )
                                .size()
                                .x + 30.0;
                                let room = (ui.available_width() - badge).max(40.0);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(room, list::ROW),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        list::text(
                                            ui,
                                            &n.name,
                                            Type::BodyStrong,
                                            t.text_primary,
                                            Elide::End,
                                        )
                                    },
                                );
                                widgets::neutral_badge(ui, words::docker::BUILT_IN, None);
                            } else {
                                list::text(
                                    ui,
                                    &n.name,
                                    Type::BodyStrong,
                                    t.text_primary,
                                    Elide::End,
                                );
                            }
                        }
                        DRIVER => {
                            list::text(ui, &n.driver, Type::Small, t.text_secondary, Elide::End);
                        }
                        SCOPE => {
                            let scope = n.scope.as_deref().unwrap_or(words::list::NEVER);
                            list::text(ui, scope, Type::Small, t.text_muted, Elide::End);
                        }
                        SUBNET => {
                            let subnet = if n.subnets.is_empty() {
                                words::list::NEVER.to_string()
                            } else {
                                n.subnets.join(", ")
                            };
                            list::text(ui, &subnet, Type::MonoSmall, t.text_secondary, Elide::End);
                        }
                        CONTAINERS => {
                            let members = if n.containers.is_empty() {
                                words::list::NEVER.to_string()
                            } else {
                                n.containers.join(", ")
                            };
                            list::text(ui, &members, Type::Small, t.text_secondary, Elide::End);
                        }
                        COMPOSE => {
                            let project = n.project.as_deref().unwrap_or(words::list::NEVER);
                            list::text(ui, project, Type::Small, t.text_muted, Elide::End);
                        }
                        _ => {}
                    }
                });
                if let Some(column) = outcome.sort {
                    state.sort_by(column, false);
                }
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 26.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add_space(4.0);
                        let width = ui.available_width();
                        widgets::elided(
                            ui,
                            words::docker::NETWORKS_NOTE,
                            Type::Small,
                            t.text_muted,
                            width,
                            false,
                        );
                    },
                );
                let what = words::docker::count(all.len(), "network", "networks");
                engine_footer(ui, engines, &what, words::list::KEYS_READ, &context);
            }
        }
        self.perform(todo, &mut state);
        self.screens.containers.networks = state;
    }

    // -- The header ----------------------------------------------------------

    /// Beside a list's title: how many, and on which engine.
    pub(crate) fn containers_header_note(&mut self, ui: &mut Ui, page: ContainersPage) {
        let t = theme::tokens(ui.ctx());
        let Some(docker) = self.found.docker.clone() else { return };
        let Some(count) = docker.count(page) else { return };
        if page == ContainersPage::Snapshots {
            return;
        }
        widgets::count_pill(ui, &count.to_string());
        let line = match page {
            ContainersPage::Containers => {
                words::docker::running_on(docker.running as usize, &docker.context)
            }
            ContainersPage::Images => {
                let total: u64 = match self.engines.sizes.layers {
                    Some(layers) => layers,
                    None => self.engines.images.iter().map(|i| i.size).sum(),
                };
                format!("{} · {}", format::bytes(total), words::docker::on_context(&docker.context))
            }
            ContainersPage::Volumes => {
                let measured: Option<u64> = self.engines.volumes.iter().map(|v| v.size).sum();
                match measured {
                    Some(total) if !self.engines.volumes.is_empty() => format!(
                        "{} · {}",
                        format::bytes(total),
                        words::docker::on_context(&docker.context)
                    ),
                    _ => words::docker::on_context(&docker.context),
                }
            }
            _ => words::docker::on_context(&docker.context),
        };
        let room = ui.available_width() - 260.0;
        if room > 120.0 {
            widgets::elided(ui, &line, Type::Small, t.text_muted, room.min(420.0), false);
        }
    }

    pub(crate) fn containers_actions(&mut self, ui: &mut Ui, page: ContainersPage) {
        if !self.found.docker.as_ref().is_some_and(|d| d.is_running()) {
            return;
        }
        match page {
            ContainersPage::Containers => {
                let options = [
                    words::docker::GROUP_PROJECT.to_string(),
                    words::docker::GROUP_NONE.to_string(),
                ];
                let mut index = usize::from(self.screens.containers.ungrouped);
                if widgets::combo_labelled(
                    ui,
                    "containers-group",
                    None,
                    &mut index,
                    &options,
                    200.0,
                    true,
                ) {
                    self.screens.containers.ungrouped = index == 1;
                }
            }
            ContainersPage::Volumes => {
                let measured = self.engines.sizes.measured_at.is_some();
                let label = if self.engines.sizes.measuring {
                    words::docker::MEASURING
                } else if measured {
                    words::docker::MEASURE_AGAIN
                } else {
                    words::docker::MEASURE
                };
                if Button::secondary(label)
                    .icon(Icon::Gauge)
                    .enabled(!self.engines.sizes.measuring)
                    .tooltip(words::docker::MEASURE_TOOLTIP)
                    .show(ui)
                    .clicked()
                {
                    self.measure_sizes();
                }
            }
            _ => {}
        }
    }

    // -- The container page (S3) ---------------------------------------------

    pub(crate) fn container_actions(&mut self, ui: &mut Ui, id: &str) {
        let t = theme::tokens(ui.ctx());
        let Some(row) = self.engines.container(id).cloned() else { return };
        let up = is_running(&row.state);
        let busy = self.engines.busy.get(id).copied();
        // Right to left: the first drawn is the rightmost.
        if Button::primary(words::backup::BACK_UP).icon(Icon::Archive).show(ui).clicked() {
            self.back_up_containers(vec![row.name.clone()]);
        }
        let shell_blocked = if !up {
            Some(words::docker::START_FOR_TERMINAL)
        } else if !self.engines.docker_cli {
            Some(words::docker::NO_DOCKER_CLI)
        } else {
            None
        };
        if Button::secondary(words::docker::OPEN_TERMINAL)
            .icon(Icon::SquareTerminal)
            .busy(self.engines.terminal_pending.contains(id))
            .blocked_when(shell_blocked.is_some(), shell_blocked.unwrap_or(""))
            .show(ui)
            .clicked()
        {
            self.container_terminal(id);
        }
        if Button::secondary(words::docker::RESTART)
            .icon(Icon::RotateCw)
            .busy(busy == Some(ContainerVerb::Restart))
            .enabled(busy.is_none())
            .blocked_when(!up, words::docker::START_TO_RESTART)
            .show(ui)
            .clicked()
        {
            self.container_act(id, ContainerVerb::Restart);
        }
        let (label, icon, verb) = if up {
            (words::docker::STOP, Icon::Square, ContainerVerb::Stop)
        } else {
            (words::docker::START, Icon::Play, ContainerVerb::Start)
        };
        if Button::secondary(label)
            .icon(icon)
            .busy(matches!(busy, Some(ContainerVerb::Start | ContainerVerb::Stop)))
            .enabled(busy.is_none())
            .show(ui)
            .clicked()
        {
            self.container_act(id, verb);
        }
        let status = match mark_for(&row.state) {
            MarkKind::Running => t.success,
            MarkKind::Paused => t.warning,
            MarkKind::Failed => t.danger,
            MarkKind::Stopped => t.neutral,
        };
        widgets::badge(ui, status, None, &state_text(&row.state, &row.status));
    }

    pub(crate) fn show_container(&mut self, ui: &mut Ui, id: &str) {
        if self.docker_notice(ui) {
            return;
        }
        if self.list_not_ready(ui, EngineListKind::Containers) {
            return;
        }
        let context = self.context_name();
        let Some(row) = self.engines.container(id).cloned() else {
            let n = Notice::new(
                Icon::Container,
                words::docker::PAGE_GONE_TITLE,
                words::docker::page_gone_body(&context),
            )
            .actions(&[words::docker::BACK_TO_LIST]);
            if notice(ui, &n).is_some() {
                self.go(Route::Containers(ContainersPage::Containers));
            }
            return;
        };
        if self.screens.containers.tab_for.as_deref() != Some(id) {
            self.screens.containers.tab_for = Some(id.to_string());
            self.screens.containers.tab = TAB_OVERVIEW;
        }
        let detail = self.engines.details.get(id).cloned();
        let mounts = detail.as_ref().map_or(row.mounts.len(), |d| d.mounts.len());
        let env = detail.as_ref().map(|d| d.env.len());
        let tab = self.screens.containers.tab.min(TAB_LOGS);
        let items = [
            (words::docker::TAB_OVERVIEW, None),
            (words::docker::TAB_MOUNTS, Some(mounts)),
            (words::docker::TAB_ENV, env),
            (words::docker::TAB_LOGS, None),
        ];
        if let Some(chosen) = components::tabs(ui, "container-tabs", &items, tab) {
            self.screens.containers.tab = chosen;
        }
        ui.add_space(space::L);
        let tab = self.screens.containers.tab.min(TAB_LOGS);
        if tab == TAB_LOGS {
            self.container_log_tab(ui, id);
            return;
        }
        let Some(detail) = detail else {
            match self.engines.detail_errors.get(id).cloned() {
                Some(reason) => {
                    let n = Notice::new(Icon::Unplug, words::docker::detail_failed(&reason), "")
                        .actions(&[words::state::TRY_AGAIN]);
                    if notice(ui, &n).is_some() {
                        self.refresh();
                    }
                }
                None => waiting(ui, words::docker::READING),
            }
            return;
        };
        match tab {
            TAB_MOUNTS => self.container_mounts_tab(ui, &detail),
            TAB_ENV => self.container_env_tab(ui, &detail),
            _ => self.container_overview_tab(ui, id, &detail),
        }
    }

    fn container_overview_tab(&mut self, ui: &mut Ui, id: &str, detail: &ContainerDetail) {
        let t = theme::tokens(ui.ctx());
        let wide = ui.available_width() >= 860.0;
        let mut copied = false;
        let mut see_env = false;
        let built_here = self
            .engines
            .images
            .iter()
            .find(|i| i.id == detail.image_id)
            .is_some_and(|i| !i.pullable);
        let written = detail.size_rw.or_else(|| self.engines.sizes.containers.get(id).copied());
        let details = |ui: &mut Ui, copied: &mut bool| {
            widgets::card(ui, |ui| {
                ui.set_width(ui.available_width());
                widgets::text(ui, words::docker::CARD_DETAILS, Type::H3, t.text_primary);
                ui.add_space(space::M);
                if detail.auto_remove {
                    ui.horizontal(|ui| {
                        cell_icon(ui, Icon::AlertTriangle, t.warning.mark);
                        widgets::text(ui, words::docker::AUTO_REMOVE, Type::Small, t.warning.mark);
                    });
                    ui.add_space(space::S);
                }
                widgets::kv_with(ui, words::docker::IMAGE, |ui| {
                    let badge = if built_here { 96.0 } else { 0.0 };
                    let width = (ui.available_width() - badge).max(60.0);
                    widgets::elided(
                        ui,
                        &detail.image,
                        Type::MonoSmall,
                        t.text_primary,
                        width,
                        false,
                    );
                    if built_here {
                        widgets::neutral_badge(ui, words::docker::BUILT_HERE, None)
                            .on_hover_text(words::docker::BUILT_HERE_TOOLTIP);
                    }
                });
                widgets::kv_with(ui, words::docker::ID, |ui| {
                    widgets::text(ui, short_id(&detail.id), Type::MonoSmall, t.text_primary);
                    if widgets::icon_button_compact(ui, Icon::Copy, words::docker::COPY_ID, true)
                        .clicked()
                    {
                        ui.ctx().copy_text(detail.id.clone());
                        *copied = true;
                    }
                });
                let created = detail.created.as_deref().map(engine_time).unwrap_or_default();
                widgets::kv(ui, words::docker::CREATED, &created, false);
                let started = match detail.started_at.as_deref() {
                    Some(at) => engine_time(at),
                    None => words::docker::NEVER_STARTED.to_string(),
                };
                widgets::kv(ui, words::docker::STARTED, &started, false);
                widgets::kv(ui, words::docker::COMMAND, &detail.command, true);
                widgets::kv(ui, words::docker::PORTS, &ports_long(&detail.ports), true);
                let network = if detail.networks.is_empty() {
                    detail.network_mode.clone().unwrap_or_else(|| words::docker::NONE.to_string())
                } else {
                    detail
                        .networks
                        .iter()
                        .map(|n| match &n.ip_address {
                            Some(ip) if !ip.is_empty() => format!("{} · {ip}", n.name),
                            _ => n.name.clone(),
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                widgets::kv(ui, words::docker::NETWORK, &network, false);
                let compose = match (&detail.project, &detail.service) {
                    (Some(project), Some(service)) => format!("{project} · {service}"),
                    (Some(project), None) => project.clone(),
                    _ => words::docker::NONE.to_string(),
                };
                widgets::kv(ui, words::docker::COMPOSE, &compose, false);
                widgets::kv(
                    ui,
                    words::docker::RESTART_POLICY,
                    detail.restart_policy.as_deref().unwrap_or(words::docker::NONE),
                    false,
                );
                if let Some(platform) = &detail.platform {
                    widgets::kv(ui, words::docker::PLATFORM, platform, false);
                }
                if let Some(database) = detail.database {
                    widgets::kv(ui, words::docker::DATABASE, database.label(), false);
                }
                let written = match written {
                    Some(bytes) => format::bytes(bytes),
                    None => words::docker::UNMEASURED.to_string(),
                };
                widgets::kv(ui, words::docker::WRITTEN, &written, false);
            });
        };
        let environment = |ui: &mut Ui, see_env: &mut bool| {
            widgets::card(ui, |ui| {
                ui.set_width(ui.available_width());
                widgets::text(ui, words::docker::CARD_ENV, Type::H3, t.text_primary);
                ui.add_space(space::M);
                if detail.env.is_empty() {
                    widgets::paragraph(ui, words::docker::NO_ENV, Type::Small, t.text_muted);
                    return;
                }
                for variable in detail.env.iter().take(4) {
                    ui.horizontal(|ui| {
                        ui.set_min_height(24.0);
                        let room =
                            ui.available_width() - if variable.secret_like { 150.0 } else { 0.0 };
                        widgets::elided(
                            ui,
                            &variable.name,
                            Type::MonoSmall,
                            t.text_primary,
                            room.max(60.0),
                            false,
                        );
                        if variable.secret_like {
                            cell_icon(ui, Icon::Lock, t.text_muted);
                            widgets::text(ui, words::docker::ENV_SECRET, Type::Small, t.text_muted);
                        }
                    });
                }
                if detail.env.len() > 4 {
                    ui.add_space(space::S);
                    if widgets::link(ui, &words::docker::env_more(detail.env.len() - 4)).clicked() {
                        *see_env = true;
                    }
                }
                ui.add_space(space::M);
                widgets::paragraph(ui, words::docker::ENV_NOTE, Type::Small, t.text_muted);
            });
        };
        widgets::scroll_area(ui, "container-overview", |ui| {
            if wide {
                let full = ui.available_width() - widgets::SCROLL_RESERVE;
                let right = (full * 0.36).clamp(280.0, 400.0);
                let left = full - right - space::XL;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = space::XL;
                    ui.allocate_ui_with_layout(
                        Vec2::new(left, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(left);
                            details(ui, &mut copied);
                        },
                    );
                    ui.allocate_ui_with_layout(
                        Vec2::new(right, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(right);
                            environment(ui, &mut see_env);
                        },
                    );
                });
            } else {
                ui.set_width(ui.available_width() - widgets::SCROLL_RESERVE);
                details(ui, &mut copied);
                ui.add_space(space::XL);
                environment(ui, &mut see_env);
            }
        });
        if copied {
            self.toasts.info(words::docker::COPIED);
        }
        if see_env {
            self.screens.containers.tab = TAB_ENV;
        }
    }

    fn container_mounts_tab(&mut self, ui: &mut Ui, detail: &ContainerDetail) {
        const KIND: usize = 0;
        const SOURCE: usize = 1;
        const AT: usize = 2;
        const ACCESS: usize = 3;
        const SIZE: usize = 4;
        let t = theme::tokens(ui.ctx());
        if detail.mounts.is_empty() {
            notice(ui, &Notice::new(Icon::Database, words::docker::NO_MOUNTS, ""));
            return;
        }
        let mut state = std::mem::take(&mut self.screens.containers.mounts);
        let lines: Vec<Line> = (0..detail.mounts.len()).map(|i| Line::row(i.to_string())).collect();
        let columns = [
            Column::fixed(KIND, words::docker::TYPE, 84.0, 1),
            Column::flex(SOURCE, words::docker::SOURCE, 1.4, 160.0, 1),
            Column::flex(AT, words::docker::MOUNTED_AT, 1.0, 140.0, 1),
            Column::fixed(ACCESS, words::docker::ACCESS, 110.0, 3),
            Column::fixed(SIZE, words::docker::SIZE, 84.0, 2).right(),
        ];
        let volumes = &self.engines.volumes;
        let table = Table {
            id: "mounts",
            columns: &columns,
            lines: &lines,
            ticks: false,
            keys: false,
            dim: false,
        };
        table.show(ui, &mut state, 0.0, |ui, index, column| {
            let m = &detail.mounts[index];
            match column {
                KIND => {
                    let kind = match m.kind.as_str() {
                        "volume" => words::docker::KIND_VOLUME,
                        "bind" => words::docker::KIND_FOLDER,
                        "tmpfs" => words::docker::KIND_TMPFS,
                        other => other,
                    };
                    widgets::neutral_badge(ui, kind, None);
                }
                SOURCE => {
                    let (source, mono) = match (&m.name, &m.source) {
                        (Some(name), _) if m.kind == "volume" => (name.clone(), false),
                        (_, Some(source)) => (source.clone(), true),
                        (Some(name), None) => (name.clone(), false),
                        (None, None) => (words::list::NEVER.to_string(), false),
                    };
                    let shown =
                        if source.len() == 64 && source.chars().all(|c| c.is_ascii_hexdigit()) {
                            anonymous_name(&source)
                        } else {
                            source.clone()
                        };
                    let ty = if mono { Type::MonoSmall } else { Type::BodyStrong };
                    list::text(ui, &shown, ty, t.text_primary, Elide::Middle).on_hover_text(source);
                }
                AT => {
                    list::text(
                        ui,
                        &m.destination,
                        Type::MonoSmall,
                        t.text_secondary,
                        Elide::Middle,
                    );
                }
                ACCESS => {
                    let access =
                        if m.rw { words::docker::READ_WRITE } else { words::docker::READ_ONLY };
                    list::text(ui, access, Type::Small, t.text_muted, Elide::End);
                }
                SIZE => {
                    let size = m
                        .name
                        .as_deref()
                        .and_then(|name| volumes.iter().find(|v| v.name == name))
                        .and_then(|v| v.size);
                    let text = match size {
                        Some(bytes) => format::bytes(bytes),
                        None => words::docker::UNMEASURED.to_string(),
                    };
                    list::text(ui, &text, Type::Small, t.text_secondary, Elide::End);
                }
                _ => {}
            }
        });
        self.screens.containers.mounts = state;
    }

    fn container_env_tab(&mut self, ui: &mut Ui, detail: &ContainerDetail) {
        const NAME: usize = 0;
        const MARK: usize = 1;
        let t = theme::tokens(ui.ctx());
        if detail.env.is_empty() {
            notice(ui, &Notice::new(Icon::List, words::docker::NO_ENV, ""));
            return;
        }
        widgets::paragraph(ui, words::docker::ENV_NOTE, Type::Small, t.text_muted);
        ui.add_space(space::L);
        let mut state = std::mem::take(&mut self.screens.containers.env);
        let lines: Vec<Line> = (0..detail.env.len()).map(|i| Line::row(i.to_string())).collect();
        let columns = [
            Column::flex(NAME, words::docker::NAME, 1.0, 180.0, 1),
            Column::fixed(MARK, "", 180.0, 1),
        ];
        let table = Table {
            id: "env",
            columns: &columns,
            lines: &lines,
            ticks: false,
            keys: false,
            dim: false,
        };
        table.show(ui, &mut state, list::FOOT, |ui, index, column| {
            let variable = &detail.env[index];
            match column {
                NAME => {
                    list::text(ui, &variable.name, Type::MonoSmall, t.text_primary, Elide::End);
                }
                MARK if variable.secret_like => {
                    cell_icon(ui, Icon::Lock, t.text_muted);
                    list::text(
                        ui,
                        words::docker::ENV_SECRET,
                        Type::Small,
                        t.text_muted,
                        Elide::End,
                    );
                }
                _ => {}
            }
        });
        let secret = detail.env.iter().filter(|v| v.secret_like).count();
        list::footer(ui, &words::docker::env_summary(detail.env.len(), secret), false, "");
        self.screens.containers.env = state;
    }

    fn container_log_tab(&mut self, ui: &mut Ui, id: &str) {
        let t = theme::tokens(ui.ctx());
        let logs = self.engines.logs.get(id).cloned().unwrap_or_default();
        // Read once when the tab is first opened; after that, only when
        // asked. Nothing follows the log.
        if !logs.loaded && !logs.loading && logs.error.is_none() {
            let timestamps = self.screens.containers.timestamps;
            self.container_logs(id, timestamps);
        }
        let mut refresh = false;
        let mut copy = false;
        let mut timestamps = self.screens.containers.timestamps;
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 30.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = space::M;
                if Button::secondary(words::docker::REFRESH)
                    .compact()
                    .icon(Icon::RefreshCw)
                    .busy(logs.loading)
                    .show(ui)
                    .clicked()
                {
                    refresh = true;
                }
                if widgets::checkbox(ui, &mut timestamps, words::docker::TIMESTAMPS, None, true)
                    .changed()
                {
                    refresh = true;
                }
                if Button::ghost(words::docker::COPY_ALL)
                    .compact()
                    .icon(Icon::Copy)
                    .enabled(!logs.lines.is_empty())
                    .show(ui)
                    .clicked()
                {
                    copy = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let line = if let Some(reason) = &logs.error {
                        words::docker::logs_failed(reason)
                    } else if let Some(at) = logs.at {
                        let mut line = words::docker::logs_read(logs.lines.len(), &clock(at));
                        if logs.truncated {
                            line = format!("{line} · {}", words::docker::LOGS_OLDER);
                        }
                        line
                    } else if logs.loading {
                        words::docker::LOGS_READING.to_string()
                    } else {
                        String::new()
                    };
                    let colour = if logs.error.is_some() { t.danger.mark } else { t.text_muted };
                    let width = ui.available_width();
                    widgets::elided(ui, &line, Type::Small, colour, width, true);
                });
            },
        );
        ui.add_space(space::M);
        let height = (ui.available_height() - list::FOOT).max(80.0);
        egui::Frame::new()
            .fill(t.bg_code)
            .stroke(Stroke::new(1.0_f32, t.border_subtle))
            .corner_radius(theme::radius::CARD)
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_height(height - 22.0);
                if logs.lines.is_empty() {
                    let line = if logs.loading {
                        words::docker::LOGS_READING
                    } else if logs.error.is_some() {
                        ""
                    } else {
                        words::docker::LOGS_EMPTY
                    };
                    widgets::text(ui, line, Type::Small, t.text_muted);
                    return;
                }
                let row = 17.0;
                egui::ScrollArea::both()
                    .id_salt("container-log")
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show_rows(ui, row, logs.lines.len(), |ui, range| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        for line in &logs.lines[range] {
                            let colour = match line.stream {
                                LogStreamKind::Stderr => t.text_secondary,
                                _ => t.text_primary,
                            };
                            let text = match &line.time {
                                Some(time) => format!("{time}  {}", line.text),
                                None => line.text.clone(),
                            };
                            let g = widgets::galley(ui, text, Type::MonoSmall, colour);
                            let (rect, _) = ui.allocate_exact_size(
                                Vec2::new(g.size().x.max(1.0), row),
                                Sense::hover(),
                            );
                            if ui.is_rect_visible(rect) {
                                ui.painter().galley(rect.min, g, colour);
                            }
                        }
                    });
            });
        list::footer(ui, words::docker::LOGS_NOTE, false, "");
        if copy {
            let all: Vec<&str> = logs.lines.iter().map(|l| l.text.as_str()).collect();
            ui.ctx().copy_text(all.join("\n"));
            self.toasts.info(words::docker::COPIED);
        }
        self.screens.containers.timestamps = timestamps;
        if refresh {
            self.container_logs(id, timestamps);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engines_phrase_is_shortened_to_fit_a_column() {
        assert_eq!(state_text("running", "Up 2 hours"), "Running · 2 h");
        assert_eq!(state_text("running", "Up 41 minutes"), "Running · 41 min");
        assert_eq!(state_text("running", "Up About an hour"), "Running · 1 h");
        assert_eq!(state_text("running", "Up 3 days (healthy)"), "Running · 3 d · healthy");
        assert_eq!(state_text("running", "Up Less than a second"), "Running · now");
        assert_eq!(state_text("exited", "Exited (0) 6 hours ago"), "Exited (0) · 6 h");
        assert_eq!(state_text("exited", "Exited (137) 2 weeks ago"), "Exited (137) · 2 wk");
        assert_eq!(state_text("paused", "Up 3 days (Paused)"), "Paused");
        assert_eq!(state_text("created", "Created"), "Created");
        assert_eq!(state_text("running", ""), "Running");
        assert_eq!(state_text("odd", "whatever"), "Odd");
    }

    fn port(host: Option<u16>, container: u16) -> PortRow {
        PortRow {
            ip: String::new(),
            container_port: container,
            host_port: host,
            protocol: "tcp".into(),
        }
    }

    #[test]
    fn only_published_ports_are_listed_and_more_than_two_are_counted() {
        assert_eq!(ports_text(&[]), "—");
        assert_eq!(ports_text(&[port(None, 5432)]), "—");
        assert_eq!(ports_text(&[port(Some(8443), 443), port(Some(8080), 80)]), "8080, 8443");
        assert_eq!(
            ports_text(&[port(Some(80), 80), port(Some(443), 443), port(Some(8080), 8080)]),
            "80 +2"
        );
        // The same port on IPv4 and IPv6 is one port.
        assert_eq!(ports_text(&[port(Some(80), 80), port(Some(80), 80)]), "80");
    }

    #[test]
    fn a_reference_is_a_repository_and_a_tag() {
        let split = |r: &str| {
            let (a, b) = split_reference(r);
            format!("{a} | {b}")
        };
        assert_eq!(split("postgres:17-alpine"), "postgres | 17-alpine");
        assert_eq!(
            split("ghcr.io/letsencrypt/pebble:latest"),
            "ghcr.io/letsencrypt/pebble | latest"
        );
        // A registry's port is not a tag.
        assert_eq!(split("localhost:5000/shop/web"), "localhost:5000/shop/web | <none>");
        assert_eq!(split("localhost:5000/shop/web:2"), "localhost:5000/shop/web | 2");
        assert_eq!(split("alpine@sha256:abcdef"), "alpine | <none>");
    }

    #[test]
    fn an_anonymous_volume_is_its_first_ten_and_last_eight() {
        let name = "8f3a1c07d2aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa5be9b0d2";
        assert_eq!(anonymous_name(name), "8f3a1c07d2…5be9b0d2");
        assert_eq!(anonymous_name("shop_db"), "shop_db");
    }
}
