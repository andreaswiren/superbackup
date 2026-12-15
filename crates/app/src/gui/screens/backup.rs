//! Making a container or WSL backup from the window
//! (`SECTIONS_SPEC.md` §6 and §9.3, mockups S7 and S11), and the pieces the
//! job editor shares with it (§11.2, S16).
//!
//! The result of either sheet is an ordinary job — `content: containers` or
//! `content: wsl` — made with `job.create`. Nothing runs until it is made.
//!
//! # What a run would do is the daemon's to say
//!
//! Before a job that stops somebody's database is created, the person is
//! owed what it would stop, in what order and for how long. The window does
//! not work that out. It sends the source it is showing to
//! `containers.backup_plan` or `wsl.backup_plan` and draws the answer: the
//! containers and what happens to each, the downtime range, the room the
//! staging folder needs and has, the warnings in the daemon's words, and a
//! refusal when a run started now would stop before touching anything. A
//! refusal blocks `Create`.
//!
//! The plan is asked for when the source on screen is not the one the last
//! answer was about, after [`DEBOUNCE`], and at no other time: a sheet left
//! open and untouched asks nothing and wakes nothing ([`Planner`]).
//!
//! # What the mockups draw that is not here
//!
//! * **One include block per container**, each with its own image mode and
//!   volumes. The model has one job-wide `images` and one job-wide
//!   `volumes`; `overrides` could carry the difference, but it is keyed by a
//!   container's compose identity, which no listing gives the window. So the
//!   choices here are the job's, and overrides a job already has (made from
//!   a terminal) are kept untouched and said to exist.
//! * **Host folders** as rows that open a prefilled folder job, or add the
//!   path to one. The folders are listed with the plain statement that a
//!   container backup never holds them; the daemon's own warning names each
//!   in the plan.
//! * **`Add these to an existing job instead`**, a **`Keep`** preset, sizes
//!   on every row, a downtime sentence from a measured copy rate, upload
//!   time per destination, the `Database` override sheet, and free space
//!   per destination. Nothing the daemon offers backs them.
//! * **`Only chosen Linux folders`** for a distribution: only the whole
//!   export exists.
//!
//! Nothing here restores. Each snapshot carries a `RESTORE.txt`
//! with the commands that put it back by hand, and that is what is said.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use egui::{Align, Layout, Sense, Stroke, Ui, Vec2};
use superbackup_core::containers::manifest::VolumeConsistency;
use superbackup_core::containers::plan::{Consistency, Grouping, ImageMode, Selector, VolumeMode};
use superbackup_core::containers::view::{ContainerRow, DistroKind, VolumeRow};
use superbackup_core::ipc::protocol::SnapshotInfo;
use superbackup_core::ipc::protocol::{
    ContainerBackupPlanReply, ErrorPayload, Reply, Request, WslBackupPlanReply,
};
use superbackup_core::model::{
    ContainerSource, Destination, EngineRef, Job, JobContent, Schedule, TimeOfDay, WhenRunning,
    WslSource, MAX_STOP_TIMEOUT_SECS, MAX_WSL_WAIT_MINUTES,
};
use superbackup_core::state::Event;
use uuid::Uuid;

use crate::gui::app::App;
use crate::gui::components;
use crate::gui::copy;
use crate::gui::copy_sections as words;
use crate::gui::daemon::Intent;
use crate::gui::data::{Action, Gate};
use crate::gui::format;
use crate::gui::icons::Icon;
use crate::gui::modals::{Modal, UnlockState};
use crate::gui::nav::{ContainersPage, Route, WslPage};
use crate::gui::theme::{self, radius, space, Type};
use crate::gui::validation::{self, Field};
use crate::gui::viewmodel;
use crate::gui::widgets::{self, BannerKind, Button, ModalSize};

use words::backup as say;

/// How long a change to what is on screen waits before the plan is asked
/// for again, so that ticking five boxes is one question and not five.
pub const DEBOUNCE: Duration = Duration::from_millis(400);

// ---------------------------------------------------------------------------
// The plan: asked for what is shown, and only then
// ---------------------------------------------------------------------------

/// What a plan is asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    Containers(ContainerSource),
    Wsl(WslSource),
}

impl Subject {
    /// Whether there is anything to ask about: a source that covers nothing
    /// is refused by the daemon as a mistake, and is not one.
    fn askable(&self) -> bool {
        match self {
            Subject::Containers(source) => {
                !source.engine.endpoint.is_empty()
                    && (!source.select.is_empty() || !source.extra_volumes.is_empty())
            }
            Subject::Wsl(source) => !source.distro.is_empty(),
        }
    }

    fn request(&self) -> Request {
        match self {
            Subject::Containers(source) => {
                Request::ContainersBackupPlan { job: None, source: Some(Box::new(source.clone())) }
            }
            Subject::Wsl(source) => {
                Request::WslBackupPlan { job: None, source: Some(Box::new(source.clone())) }
            }
        }
    }
}

/// What the daemon said a run would do.
#[derive(Debug, Clone)]
pub enum Answer {
    Containers(Box<ContainerBackupPlanReply>),
    Wsl(Box<WslBackupPlanReply>),
}

impl Answer {
    pub fn refusal(&self) -> Option<&str> {
        match self {
            Answer::Containers(plan) => plan.refusal.as_deref(),
            Answer::Wsl(plan) => plan.refusal.as_deref(),
        }
    }
}

/// What there is to draw of a plan.
#[derive(Debug, Clone, Copy)]
pub enum PlanView<'a> {
    /// Nothing is chosen, so there is nothing to ask about.
    Nothing,
    /// The answer on hand is about something else, or there is none yet.
    Asking,
    Is(&'a Answer),
    /// The daemon could not say. The words are its own.
    Failed(&'a str),
}

/// One plan, kept true to what is on screen.
///
/// It holds the answer together with the source the answer is about, so a
/// plan is never drawn beside choices it was not made for.
#[derive(Debug, Default)]
pub struct Planner {
    shown: Option<(Subject, Result<Answer, String>)>,
    asked: Option<(u64, Subject)>,
    seen: Option<Subject>,
    due: Option<Instant>,
}

impl Planner {
    /// Once a frame, with what is on screen: the request to send now, if
    /// there is one.
    pub fn tick(
        &mut self,
        current: Option<&Subject>,
        now: Instant,
        sequence: &mut u64,
    ) -> Option<(Intent, Request)> {
        let Some(current) = current.filter(|subject| subject.askable()) else {
            *self = Planner::default();
            return None;
        };
        if self.seen.as_ref() != Some(current) {
            // The first thing shown is asked about at once. A change waits,
            // because the next change is usually a moment behind it.
            let first = self.seen.is_none();
            self.seen = Some(current.clone());
            self.due = Some(if first { now } else { now + DEBOUNCE });
        }
        if self.fresh(current) || self.asked.as_ref().is_some_and(|(_, subject)| subject == current)
        {
            self.due = None;
            return None;
        }
        let at = *self.due.get_or_insert(now);
        if now < at {
            return None;
        }
        self.due = None;
        *sequence += 1;
        self.asked = Some((*sequence, current.clone()));
        Some((Intent::BackupPlan(*sequence), current.request()))
    }

    /// The answer on hand is about exactly this.
    pub fn fresh(&self, current: &Subject) -> bool {
        self.shown.as_ref().is_some_and(|(subject, _)| subject == current)
    }

    pub fn view(&self, current: Option<&Subject>) -> PlanView<'_> {
        let Some(current) = current.filter(|subject| subject.askable()) else {
            return PlanView::Nothing;
        };
        match &self.shown {
            Some((subject, Ok(answer))) if subject == current => PlanView::Is(answer),
            Some((subject, Err(reason))) if subject == current => PlanView::Failed(reason),
            _ => PlanView::Asking,
        }
    }

    /// An answer came back. True when it was this planner's question; an
    /// answer to a question that has since been replaced is dropped.
    pub fn answer(&mut self, sequence: u64, result: Result<Answer, String>) -> bool {
        match self.asked.take() {
            Some((asked, subject)) if asked == sequence => {
                self.shown = Some((subject, result));
                true
            }
            other => {
                self.asked = other;
                false
            }
        }
    }

    /// Forget the answer, so that the same question is asked again.
    pub fn again(&mut self) {
        self.shown = None;
    }

    /// When this planner next has something to do, or to draw.
    pub fn wake_in(&self, now: Instant) -> Option<Duration> {
        match (self.due, &self.asked) {
            (Some(at), _) => Some(at.saturating_duration_since(now)),
            // A spinner is turning.
            (None, Some(_)) => Some(Duration::from_millis(100)),
            (None, None) => None,
        }
    }

    /// A planner that already holds this answer: for fixtures.
    pub fn holding(subject: Subject, answer: Answer) -> Planner {
        Planner {
            seen: Some(subject.clone()),
            shown: Some((subject, Ok(answer))),
            ..Planner::default()
        }
    }
}

// ---------------------------------------------------------------------------
// The sheet's state
// ---------------------------------------------------------------------------

/// Which of the three sheets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Containers, chosen by name or by Compose project.
    Containers,
    /// Volumes on their own, with no container.
    Volumes,
    /// One WSL distribution, whole.
    Wsl,
}

/// The schedules a sheet offers. The job's editor has the rest.
pub fn schedules() -> [Schedule; 3] {
    let at = vec![TimeOfDay { hour: 2, minute: 0 }];
    [
        Schedule::Manual,
        Schedule::Daily { times: at.clone() },
        Schedule::Weekly { weekdays: vec![6], times: at },
    ]
}

/// A sheet that is open.
#[derive(Debug)]
pub struct Sheet {
    pub kind: Kind,
    /// 0 is what to include, 1 is where and when. A WSL sheet has one step.
    pub step: usize,
    pub containers: ContainerSource,
    pub wsl: WslSource,
    /// The distribution was not named by what opened the sheet, so the sheet
    /// asks which.
    pub choose_distro: bool,
    pub name: String,
    /// The name was typed, so it is no longer proposed from the selection.
    pub named: bool,
    pub destinations: Vec<Uuid>,
    /// Which of [`schedules`].
    pub schedule: usize,
    pub plan: Planner,
    /// `job.create` is out and has not come back; whether a run follows it.
    pub creating: Option<bool>,
    /// The daemon wanted the passphrase confirmed first, and the creation
    /// went on from there; whether a run follows it.
    pub confirming: Option<bool>,
    /// Why the last attempt did not make a job, in the daemon's words.
    pub error: Option<String>,
}

impl Sheet {
    pub fn subject(&self) -> Subject {
        match self.kind {
            Kind::Containers | Kind::Volumes => Subject::Containers(self.containers.clone()),
            Kind::Wsl => Subject::Wsl(self.wsl.clone()),
        }
    }

    /// The name proposed from what is chosen.
    fn proposed(&self) -> String {
        match self.kind {
            Kind::Wsl if self.wsl.distro.is_empty() => String::new(),
            Kind::Wsl => say::name_wsl(&self.wsl.distro),
            Kind::Volumes => match self.containers.extra_volumes.as_slice() {
                [] => String::new(),
                [one] => one.clone(),
                many => say::name_volumes(many.len()),
            },
            Kind::Containers => match self.containers.select.as_slice() {
                [] => String::new(),
                [Selector::All] => say::NAME_EVERY.to_string(),
                [Selector::Container(name)] => name.clone(),
                [Selector::ComposeProject(project)] => project.clone(),
                [Selector::ComposeService { project, service }] => {
                    say::name_service(project, service)
                }
                many => say::name_containers(many.len()),
            },
        }
    }

    /// The job this sheet would make.
    pub fn job(&self) -> Job {
        let mut job = super::new_job::blank_job();
        job.name = self.name.trim().to_string();
        job.destination_ids = self.destinations.clone();
        job.schedule = schedules()[self.schedule.min(2)].clone();
        match self.kind {
            Kind::Containers | Kind::Volumes => {
                job.content = JobContent::Containers;
                job.containers = Some(self.containers.clone());
            }
            Kind::Wsl => {
                job.content = JobContent::Wsl;
                job.wsl = Some(self.wsl.clone());
            }
        }
        job
    }
}

/// The snapshots that container or WSL jobs have made, for the two
/// Snapshots pages. Read when a page is opened and when `Read again` is
/// pressed, and at no other time.
#[derive(Debug, Default)]
pub struct Snapshots {
    /// Which page the list was read for: `false` containers, `true` WSL.
    read_for: Option<bool>,
    /// Counts the reads, so that an answer to an earlier one is dropped.
    generation: u64,
    /// Destinations that have not answered yet.
    waiting: usize,
    pub rows: Vec<SnapshotInfo>,
    /// The destinations that could not be read, and why, in the daemon's words.
    pub failed: Vec<(Uuid, String)>,
}

impl Snapshots {
    /// A list that has already been read: for fixtures.
    pub fn holding(wsl: bool, rows: Vec<SnapshotInfo>) -> Snapshots {
        Snapshots { read_for: Some(wsl), rows, ..Snapshots::default() }
    }

    pub fn reading(&self) -> bool {
        self.waiting > 0
    }
}

/// The value of one of a snapshot's tags. Kopia writes a tag's key with
/// `tag:` before it, and the daemon passes on what kopia wrote.
pub(super) fn tag<'a>(snapshot: &'a SnapshotInfo, key: &str) -> Option<&'a str> {
    snapshot.tags.iter().find_map(|tag| {
        let (k, v) = tag.split_once('=')?;
        (k.strip_prefix("tag:").unwrap_or(k) == key).then_some(v)
    })
}

/// What is in a snapshot, from the tags the run wrote on it: the containers
/// by the names their engine gave them, or the distribution. Nothing when
/// the tags are not there, because a guess is not what is in it.
pub fn holds(snapshot: &SnapshotInfo) -> Option<String> {
    if let Some(distros) = tag(snapshot, "superbackup-distros") {
        return Some(distros.replace(',', ", "));
    }
    let names = tag(snapshot, "superbackup-containers")?.replace(',', ", ");
    Some(match tag(snapshot, "superbackup-count") {
        Some(count) => say::holds_containers(count, &names),
        None => names,
    })
}

/// What this module remembers between frames.
#[derive(Debug, Default)]
pub struct State {
    pub snapshots: Snapshots,
    /// The `left_stopped` events the person has dismissed.
    pub dismissed: BTreeSet<Uuid>,
    pub sheet: Option<Sheet>,
    /// The plan beside the job editor's Sources, for a containers or WSL job.
    pub editor: Planner,
    /// Counts the plans asked for, so an answer can be told from a stale one.
    pub sequence: u64,
}

/// Whether a destination can hold a container or WSL backup, and if not,
/// why, in one line.
pub fn destination_refused(destination: &Destination) -> Option<&'static str> {
    if !destination.kind.is_repository() {
        Some(say::PLAIN_REFUSED)
    } else if !destination.enabled {
        Some(say::DESTINATION_OFF)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// What an engine has, for the pickers
// ---------------------------------------------------------------------------

/// What the engine a source is about has on it, as far as the window knows.
#[derive(Debug, Clone, Copy)]
pub struct Lists<'a> {
    pub containers: &'a [ContainerRow],
    pub volumes: &'a [VolumeRow],
    /// The listings are of the source's engine and have arrived. When this
    /// is false nothing is said about what is or is not on the engine.
    pub known: bool,
}

fn selects(selector: &Selector, row: &ContainerRow) -> bool {
    match selector {
        Selector::All => true,
        Selector::Container(name) => row.name == *name,
        Selector::ComposeProject(project) => row.project.as_deref() == Some(project.as_str()),
        Selector::ComposeService { project, service } => {
            row.project.as_deref() == Some(project.as_str())
                && row.service.as_deref() == Some(service.as_str())
        }
    }
}

/// The containers on the engine that the source's selection takes in, as
/// far as a listing can tell. For showing which volumes there are to choose
/// from; what a run would copy is the plan's to say.
fn chosen<'a>(source: &ContainerSource, lists: &Lists<'a>) -> Vec<&'a ContainerRow> {
    lists.containers.iter().filter(|row| source.select.iter().any(|s| selects(s, row))).collect()
}

fn toggle(select: &mut Vec<Selector>, selector: Selector, on: bool) {
    select.retain(|s| *s != selector);
    if on {
        select.push(selector);
    }
}

// ---------------------------------------------------------------------------
// The shared editors: a source, edited in place
// ---------------------------------------------------------------------------

fn heading(ui: &mut Ui, title: &str, note: Option<&str>) {
    let t = theme::tokens(ui.ctx());
    widgets::text(ui, title, Type::BodyStrong, t.text_primary);
    if let Some(note) = note {
        ui.add_space(space::XXS);
        widgets::paragraph(ui, note, Type::Small, t.text_muted);
    }
    ui.add_space(space::M);
}

/// One row of a picker: a box, a name, and a quieter note after it.
/// Returns the new state when it was clicked.
fn tick_row(
    ui: &mut Ui,
    indent: f32,
    checked: bool,
    enabled: bool,
    label: &str,
    note: &str,
) -> Option<bool> {
    let t = theme::tokens(ui.ctx());
    let mut on = checked;
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.set_min_height(26.0);
        ui.add_space(indent);
        clicked = widgets::checkbox(ui, &mut on, label, None, enabled).clicked();
        if !note.is_empty() {
            let width = (ui.available_width() - space::M).max(40.0);
            widgets::elided(ui, note, Type::Small, t.text_muted, width, false);
        }
    });
    (clicked && enabled).then_some(on)
}

fn boxed<R>(ui: &mut Ui, id: &str, max_height: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = theme::tokens(ui.ctx());
    egui::Frame::new()
        .fill(t.bg_raised)
        .stroke(Stroke::new(1.0_f32, t.border_subtle))
        .corner_radius(radius::CONTROL)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt(id)
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    add(ui)
                })
                .inner
        })
        .inner
}

fn container_note(row: &ContainerRow) -> String {
    let mut parts = vec![row.image.clone()];
    if row.database.is_some() {
        parts.push(say::DATABASE.to_string());
    }
    parts.push(row.state.clone());
    parts.join(" · ")
}

/// Which containers the job covers: every one, whole Compose projects, or
/// containers by name. Selections that name something the listing does not
/// have are kept and can be unticked; nothing is dropped by being drawn.
pub fn edit_which(ui: &mut Ui, source: &mut ContainerSource, lists: &Lists, id: &str) {
    heading(ui, say::WHICH, Some(say::WHICH_NOTE));
    let all = source.select.contains(&Selector::All);
    let has = |source: &ContainerSource, selector: &Selector| source.select.contains(selector);
    let mut change: Option<(Selector, bool)> = None;

    boxed(ui, &format!("{id}-which"), 236.0, |ui| {
        if lists.known || all {
            if let Some(on) = tick_row(ui, 0.0, all, true, say::EVERY, say::EVERY_NOTE) {
                change = Some((Selector::All, on));
            }
        }
        if lists.known && lists.containers.is_empty() {
            let t = theme::tokens(ui.ctx());
            ui.add_space(space::S);
            widgets::text(ui, say::NO_CONTAINERS, Type::Small, t.text_muted);
            ui.add_space(space::S);
        }
        let mut projects: Vec<&str> =
            lists.containers.iter().filter_map(|c| c.project.as_deref()).collect();
        projects.sort_unstable();
        projects.dedup();
        for project in &projects {
            let selector = Selector::ComposeProject(project.to_string());
            let whole = has(source, &selector);
            if let Some(on) = tick_row(ui, 0.0, whole || all, !all, project, say::PROJECT_NOTE) {
                change = Some((selector, on));
            }
            for row in lists.containers.iter().filter(|c| c.project.as_deref() == Some(*project)) {
                let selector = Selector::Container(row.name.clone());
                let service = source
                    .select
                    .iter()
                    .any(|s| matches!(s, Selector::ComposeService { .. }) && selects(s, row));
                let implied = all || whole || service;
                let note = if all {
                    say::IN_EVERY.to_string()
                } else if whole || service {
                    say::IN_PROJECT.to_string()
                } else {
                    container_note(row)
                };
                let ticked = implied || has(source, &selector);
                if let Some(on) = tick_row(ui, 24.0, ticked, !implied, &row.name, &note) {
                    change = Some((selector, on));
                }
            }
        }
        for row in lists.containers.iter().filter(|c| c.project.is_none()) {
            let selector = Selector::Container(row.name.clone());
            let note = if all { say::IN_EVERY.to_string() } else { container_note(row) };
            if let Some(on) =
                tick_row(ui, 0.0, all || has(source, &selector), !all, &row.name, &note)
            {
                change = Some((selector, on));
            }
        }
        // What the job names that the listing does not have: kept, shown,
        // and removable. A name with a slash in it is a compose identity,
        // which no listing gives the window, so nothing is said about
        // whether it is there.
        for selector in &source.select {
            let (label, note) = match selector {
                Selector::All => continue,
                Selector::Container(name) => {
                    if lists.containers.iter().any(|c| c.name == *name) {
                        continue;
                    }
                    let gone = lists.known && !name.contains('/');
                    (name.clone(), if gone { say::NOT_HERE } else { "" })
                }
                Selector::ComposeProject(project) => {
                    if projects.contains(&project.as_str()) {
                        continue;
                    }
                    (project.clone(), if lists.known { say::NOT_HERE } else { say::PROJECT_SHORT })
                }
                Selector::ComposeService { project, service } => {
                    (format!("{project} / {service}"), say::SERVICE_NOTE)
                }
            };
            if let Some(on) = tick_row(ui, 0.0, true, true, &label, note) {
                change = Some((selector.clone(), on));
            }
        }
    });

    if let Some((selector, on)) = change {
        if selector == Selector::All && on {
            // Every container takes in the rest; naming them as well would
            // only make the job's one-line summary longer.
            source.select.clear();
        }
        toggle(&mut source.select, selector, on);
    }
}

/// The volumes there are to choose from: those the chosen containers mount,
/// with where each is mounted, and any the job already names.
fn volumes_of(source: &ContainerSource, lists: &Lists) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for row in chosen(source, lists) {
        for mount in &row.mounts {
            if let Some(name) = mount.name.as_ref().filter(|_| mount.kind == "volume") {
                if !out.iter().any(|(n, _)| n == name) {
                    out.push((name.clone(), mount.destination.clone()));
                }
            }
        }
    }
    if let VolumeMode::Only(names) = &source.volumes {
        for name in names {
            if !out.iter().any(|(n, _)| n == name) {
                out.push((name.clone(), String::new()));
            }
        }
    }
    out
}

/// The folders of this computer the chosen containers mount.
fn folders_of(source: &ContainerSource, lists: &Lists) -> Vec<String> {
    let mut out: BTreeSet<String> = BTreeSet::new();
    for row in chosen(source, lists) {
        for mount in &row.mounts {
            if let Some(folder) = mount.source.as_ref().filter(|_| mount.kind == "bind") {
                out.insert(folder.clone());
            }
        }
    }
    out.into_iter().collect()
}

/// What is kept of each container: how it is made (always), its image, its
/// named volumes, and a project's compose files.
pub fn edit_kept(ui: &mut Ui, source: &mut ContainerSource, lists: &Lists, jobs: &[Job], id: &str) {
    let t = theme::tokens(ui.ctx());
    heading(ui, say::KEPT, None);

    let mut always = true;
    widgets::checkbox(ui, &mut always, say::CONFIG, Some(say::CONFIG_BODY), false);
    ui.add_space(space::L);

    ui.horizontal(|ui| {
        widgets::text(ui, say::IMAGES, Type::Body, t.text_primary);
        ui.add_space(space::M);
        let options = [
            words::containers::IMAGES_REFERENCE.to_string(),
            words::containers::IMAGES_FULL.to_string(),
            words::containers::IMAGES_NONE.to_string(),
        ];
        let mut at = match source.images {
            ImageMode::ReferenceOnly => 0,
            ImageMode::Full => 1,
            ImageMode::None => 2,
        };
        if widgets::combo(ui, format!("{id}-images"), &mut at, &options, 160.0, true) {
            source.images = [ImageMode::ReferenceOnly, ImageMode::Full, ImageMode::None][at];
        }
    });
    ui.add_space(space::XXS);
    widgets::paragraph(ui, words::containers::IMAGES_BODY, Type::Small, t.text_muted);
    ui.add_space(space::L);

    let mut with_volumes = source.volumes != VolumeMode::None;
    if widgets::checkbox(ui, &mut with_volumes, say::VOLUMES, Some(say::VOLUMES_BODY), true)
        .clicked()
    {
        source.volumes = if with_volumes { VolumeMode::All } else { VolumeMode::None };
    }
    if with_volumes {
        let volumes = volumes_of(source, lists);
        if volumes.is_empty() {
            if lists.known && !source.select.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    widgets::text(ui, say::NO_NAMED_VOLUMES, Type::Small, t.text_muted);
                });
            }
        } else {
            let known: Vec<String> = volumes.iter().map(|(name, _)| name.clone()).collect();
            let mut flipped: Option<(String, bool)> = None;
            for (name, path) in &volumes {
                let ticked = match &source.volumes {
                    VolumeMode::Only(names) => names.contains(name),
                    _ => true,
                };
                let mut note = Vec::new();
                if !path.is_empty() {
                    note.push(say::at(path));
                }
                if let Some(size) =
                    lists.volumes.iter().find(|v| v.name == *name).and_then(|v| v.size)
                {
                    note.push(format::bytes(size));
                }
                if let Some(on) = tick_row(ui, 24.0, ticked, true, name, &note.join(" · ")) {
                    flipped = Some((name.clone(), on));
                }
            }
            if let Some((name, on)) = flipped {
                let mut names: Vec<String> = match &source.volumes {
                    VolumeMode::Only(names) => names.clone(),
                    _ => known.clone(),
                };
                names.retain(|n| *n != name);
                if on {
                    names.push(name);
                }
                source.volumes = if names.is_empty() {
                    VolumeMode::None
                } else if known.iter().all(|k| names.contains(k)) && names.len() == known.len() {
                    // Everything there is, ticked again: back to "all of
                    // them", which also takes in a volume added later.
                    VolumeMode::All
                } else {
                    VolumeMode::Only(names)
                };
            }
        }
    }

    let in_project = source.select.iter().any(|s| {
        matches!(s, Selector::All | Selector::ComposeProject(_) | Selector::ComposeService { .. })
    }) || chosen(source, lists).iter().any(|row| row.project.is_some());
    if in_project || !lists.known {
        ui.add_space(space::L);
        widgets::checkbox(
            ui,
            &mut source.include_compose_files,
            say::COMPOSE_FILES,
            Some(say::COMPOSE_FILES_BODY),
            true,
        );
    }

    let folders = folders_of(source, lists);
    if !folders.is_empty() {
        ui.add_space(space::L);
        widgets::text(ui, say::HOST_FOLDERS, Type::Body, t.text_primary);
        ui.add_space(space::XXS);
        widgets::paragraph(ui, say::HOST_FOLDERS_BODY, Type::Small, t.text_muted);
        for folder in &folders {
            let covering = jobs
                .iter()
                .find(|job| job.sources.iter().any(|s| s.path == std::path::Path::new(folder)))
                .map(|job| say::in_job(&job.name))
                .unwrap_or_default();
            ui.horizontal(|ui| {
                ui.set_min_height(22.0);
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                Icon::Folder.paint(ui.painter(), rect, t.text_muted);
                let width = (ui.available_width() - 160.0).max(120.0);
                widgets::elided(ui, folder, Type::MonoSmall, t.text_secondary, width, true);
                if !covering.is_empty() {
                    widgets::text(ui, covering, Type::Small, t.text_muted);
                }
            });
        }
    }

    if !source.overrides.is_empty() {
        ui.add_space(space::L);
        widgets::paragraph(
            ui,
            say::overrides_kept(source.overrides.len()),
            Type::Small,
            t.text_muted,
        );
    }
}

/// Volumes backed up on their own, whatever uses them.
pub fn edit_own_volumes(ui: &mut Ui, source: &mut ContainerSource, lists: &Lists, id: &str) {
    heading(ui, say::OWN_VOLUMES, Some(say::OWN_VOLUMES_BODY));
    let mut flipped: Option<(String, bool)> = None;
    boxed(ui, &format!("{id}-own"), 236.0, |ui| {
        if lists.known && lists.volumes.is_empty() && source.extra_volumes.is_empty() {
            let t = theme::tokens(ui.ctx());
            ui.add_space(space::S);
            widgets::text(ui, say::NO_VOLUMES, Type::Small, t.text_muted);
            ui.add_space(space::S);
        }
        for volume in lists.volumes {
            let mut note = Vec::new();
            if let Some(size) = volume.size {
                note.push(format::bytes(size));
            }
            note.push(if volume.used_by.is_empty() {
                say::NOT_USED.to_string()
            } else {
                say::used_by(&volume.used_by.join(", "))
            });
            let ticked = source.extra_volumes.contains(&volume.name);
            if let Some(on) = tick_row(ui, 0.0, ticked, true, &volume.name, &note.join(" · ")) {
                flipped = Some((volume.name.clone(), on));
            }
        }
        for name in &source.extra_volumes {
            if lists.volumes.iter().any(|v| v.name == *name) {
                continue;
            }
            let note = if lists.known { say::NOT_HERE } else { "" };
            if let Some(on) = tick_row(ui, 0.0, true, true, name, note) {
                flipped = Some((name.clone(), on));
            }
        }
    });
    if let Some((name, on)) = flipped {
        source.extra_volumes.retain(|n| *n != name);
        if on {
            source.extra_volumes.push(name);
        }
    }
}

const CONSISTENCY: [Consistency; 3] = [Consistency::Stop, Consistency::Pause, Consistency::Live];

/// What happens to a container while its volumes are copied.
pub fn edit_while(ui: &mut Ui, source: &mut ContainerSource) {
    let t = theme::tokens(ui.ctx());
    heading(ui, say::WHILE, None);
    let options = [
        (words::containers::MODE_STOP, say::STOP_BODY),
        (words::containers::MODE_PAUSE, say::PAUSE_BODY),
        (words::containers::MODE_LIVE, say::LIVE_BODY),
    ];
    for (index, (label, body)) in options.iter().enumerate() {
        let chosen = source.consistency == CONSISTENCY[index];
        if widgets::radio(ui, chosen, label, Some(body), true).clicked() {
            source.consistency = CONSISTENCY[index];
        }
        ui.add_space(space::M);
    }
    widgets::paragraph(
        ui,
        match source.grouping {
            Grouping::SharedVolumes => say::LEFT_ALONE,
            Grouping::ComposeProject => say::WHOLE_PROJECT,
        },
        Type::Small,
        t.text_muted,
    );
}

/// The rest of what decides how a container is stopped: databases, and how
/// long one is given to exit.
pub fn edit_stopping(ui: &mut Ui, source: &mut ContainerSource) {
    let t = theme::tokens(ui.ctx());
    widgets::checkbox(
        ui,
        &mut source.always_stop_databases,
        words::containers::DATABASES,
        Some(words::containers::DATABASES_BODY),
        true,
    );
    ui.add_space(space::L);
    // The label over its field: side by side they do not fit the column
    // the job editor gives them.
    widgets::text(ui, words::containers::TIMEOUT, Type::Body, t.text_primary);
    ui.add_space(space::XS);
    ui.horizontal(|ui| {
        widgets::number(
            ui,
            &mut source.stop_timeout_secs,
            1..=MAX_STOP_TIMEOUT_SECS,
            say::TIMEOUT_UNIT,
            true,
            words::containers::TIMEOUT,
        );
    });
    ui.add_space(space::XXS);
    widgets::paragraph(ui, words::containers::TIMEOUT_BODY, Type::Small, t.text_muted);
    ui.add_space(space::M);
    widgets::paragraph(ui, say::STARTED_AGAIN, Type::Small, t.text_muted);
}

const WHEN_RUNNING: [WhenRunning; 3] =
    [WhenRunning::WaitThenSkip, WhenRunning::ExportAnyway, WhenRunning::Skip];

/// How one distribution is backed up: whole, and what a scheduled run does
/// when it finds it in use.
pub fn edit_wsl(ui: &mut Ui, source: &mut WslSource) {
    wsl_what(ui, source);
    ui.add_space(space::XL);
    edit_wsl_when(ui, source);
}

/// What a WSL job takes: the whole distribution, and what that costs.
pub fn wsl_what(ui: &mut Ui, source: &WslSource) {
    let t = theme::tokens(ui.ctx());
    heading(ui, say::WHAT_WSL, None);
    widgets::text(ui, say::WHOLE, Type::Body, t.text_primary);
    ui.add_space(space::XXS);
    widgets::paragraph(ui, say::WHOLE_BODY, Type::Small, t.text_muted);
    if !source.distro.is_empty() {
        ui.add_space(space::M);
        plan_line(
            ui,
            Icon::AlertTriangle,
            t.warning.mark,
            &format!("{} {}", say::must_stop(&source.distro), say::MUST_STOP_BODY),
            Type::Small,
        );
    }
}

/// What a scheduled run does when the distribution is in use, and whether
/// it is started again.
pub fn edit_wsl_when(ui: &mut Ui, source: &mut WslSource) {
    let t = theme::tokens(ui.ctx());
    heading(ui, say::IN_USE, None);
    let wait = words::containers::in_use_wait(source.wait_minutes);
    let options = [wait.as_str(), words::containers::IN_USE_STOP, words::containers::IN_USE_SKIP];
    for (index, label) in options.iter().enumerate() {
        let chosen = source.when_running == WHEN_RUNNING[index];
        if widgets::radio(ui, chosen, label, None, true).clicked() {
            source.when_running = WHEN_RUNNING[index];
        }
        ui.add_space(space::S);
    }
    if source.when_running == WhenRunning::WaitThenSkip {
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            widgets::text(ui, say::WAIT, Type::Small, t.text_secondary);
            ui.add_space(space::M);
            widgets::number(
                ui,
                &mut source.wait_minutes,
                1..=MAX_WSL_WAIT_MINUTES,
                say::WAIT_UNIT,
                true,
                say::WAIT,
            );
        });
        ui.add_space(space::S);
    }
    widgets::paragraph(ui, say::BY_HAND_NOTE, Type::Small, t.text_muted);
    ui.add_space(space::L);
    widgets::checkbox(
        ui,
        &mut source.start_again,
        words::containers::RESTART,
        Some(words::containers::RESTART_BODY),
        true,
    );
}

// ---------------------------------------------------------------------------
// The plan, drawn
// ---------------------------------------------------------------------------

/// From a tick box's left edge to its label: the box and the gap after it.
const CHECK_INDENT: f32 = 16.0 + space::M;

/// Between a plan line's icon and its words.
const PLAN_GAP: f32 = 10.0;

/// The daemon's reason a run would stop before touching anything, in its
/// own words, at the full width of the panel.
fn refused(ui: &mut Ui, refusal: &str) {
    let t = theme::tokens(ui.ctx());
    let response = egui::Frame::new()
        .fill(t.danger.tint_bg)
        .stroke(Stroke::new(1.0_f32, theme::alpha(t.danger.mark, 0.4)))
        .corner_radius(radius::CARD)
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::new(16.0, 20.0), Sense::hover());
                Icon::OctagonX.paint(
                    ui.painter(),
                    egui::Rect::from_center_size(rect.center(), Vec2::splat(16.0)),
                    t.danger.mark,
                );
                ui.add_space(PLAN_GAP);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = space::XS;
                    widgets::paragraph(ui, say::REFUSED, Type::BodyStrong, t.text_primary);
                    widgets::paragraph(ui, refusal, Type::Small, t.text_secondary);
                });
            });
        });
    response.response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Label,
            true,
            format!("{}. {refusal}", say::REFUSED),
        )
    });
}

pub(super) fn plan_line(ui: &mut Ui, icon: Icon, colour: egui::Color32, text: &str, ty: Type) {
    let t = theme::tokens(ui.ctx());
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(14.0, 18.0), Sense::hover());
        icon.paint(
            ui.painter(),
            egui::Rect::from_center_size(rect.center(), Vec2::splat(14.0)),
            colour,
        );
        ui.add_space(PLAN_GAP);
        let ink = if ty == Type::BodyStrong { t.text_primary } else { t.text_secondary };
        widgets::paragraph(ui, text, ty, ink);
    });
}

/// One thing a run touches and what it does to it: the name, cut to half
/// the panel when it is long, then the words about it, wrapped in what is
/// left so that the panel never grows wider than its column.
fn plan_row(ui: &mut Ui, lead: Option<&str>, name: &str, ty: Type, note: &str) {
    let t = theme::tokens(ui.ctx());
    ui.horizontal_top(|ui| {
        ui.set_min_height(22.0);
        ui.spacing_mut().item_spacing.x = space::S;
        if let Some(lead) = lead {
            widgets::text(ui, lead, Type::MonoSmall, t.text_muted);
        }
        let cap = (ui.available_width() * 0.5).clamp(80.0, 240.0);
        widgets::text_capped(ui, name, ty, t.text_primary, cap);
        let left = ui.available_width().max(80.0);
        widgets::paragraph_at(ui, note, Type::Small, t.text_secondary, left);
    });
}

fn sentences(ui: &mut Ui, icon: Icon, colour: egui::Color32, lines: &[String]) {
    for line in lines {
        ui.add_space(space::S);
        plan_line(ui, icon, colour, line, Type::Small);
    }
}

fn staging(ui: &mut Ui, need: u64, free: Option<u64>, dir: &str) {
    let t = theme::tokens(ui.ctx());
    let mut line = say::staging(&format::bytes(need), dir);
    if let Some(free) = free {
        line.push_str(". ");
        line.push_str(&say::staging_free(&format::bytes(free)));
    }
    line.push('.');
    let short = free.is_some_and(|free| free < need);
    let (icon, colour) =
        if short { (Icon::AlertTriangle, t.warning.mark) } else { (Icon::HardDrive, t.text_muted) };
    plan_line(ui, icon, colour, &line, Type::Small);
}

fn containers_plan(ui: &mut Ui, plan: &ContainerBackupPlanReply, brief: bool) {
    let t = theme::tokens(ui.ctx());
    if let Some(refusal) = &plan.refusal {
        refused(ui, refusal);
        ui.add_space(space::M);
    }
    let down = match (plan.downtime_low_secs, plan.downtime_high_secs) {
        (0, 0) => say::DOWN_NONE.to_string(),
        (low, high) if low == high => say::down_about(&format::duration(high as i64)),
        (low, high) => {
            say::down_between(&format::duration(low as i64), &format::duration(high as i64))
        }
    };
    let interrupts = plan.downtime_high_secs > 0;
    plan_line(
        ui,
        Icon::Timer,
        if interrupts { t.warning.mark } else { t.success.mark },
        &down,
        Type::BodyStrong,
    );
    if interrupts {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(14.0 + PLAN_GAP);
            widgets::paragraph(ui, say::DOWN_NOTE, Type::Small, t.text_muted);
        });
    }
    ui.add_space(space::S);
    staging(ui, plan.staging_bytes, plan.staging_free_bytes, &plan.staging_dir);
    ui.add_space(space::S);
    plan_line(
        ui,
        Icon::Archive,
        t.text_muted,
        &say::first_run(&format::bytes(plan.repository_bytes_estimate)),
        Type::Small,
    );
    if plan.unknown_sizes > 0 {
        ui.add_space(space::S);
        plan_line(ui, Icon::Info, t.text_muted, &say::at_least(plan.unknown_sizes), Type::Small);
    }
    sentences(ui, Icon::AlertTriangle, t.warning.mark, &plan.warnings);
    if brief {
        return;
    }
    sentences(ui, Icon::Info, t.text_muted, &plan.notes);

    let mut interrupted: Vec<_> = plan.containers.iter().filter(|c| c.action != "none").collect();
    interrupted.sort_by_key(|c| c.order.unwrap_or(u32::MAX));
    let untouched: Vec<_> = plan.containers.iter().filter(|c| c.action == "none").collect();
    if !plan.containers.is_empty() {
        ui.add_space(space::L);
        widgets::text(ui, say::PLAN_CONTAINERS, Type::SmallStrong, t.text_secondary);
        ui.add_space(space::XS);
        if interrupted.is_empty() {
            widgets::text(ui, say::NOTHING_INTERRUPTED, Type::Small, t.text_muted);
        }
        for row in &interrupted {
            let mut what = match row.action.as_str() {
                "pause" => say::ACTION_PAUSE.to_string(),
                _ => say::ACTION_STOP.to_string(),
            };
            if let Some(secs) = row.stop_timeout_secs.filter(|_| row.action == "stop") {
                what.push_str(", ");
                what.push_str(&say::up_to(&words::containers::timeout(secs)));
            }
            let order = row.order.map(|n| format!("{n}."));
            plan_row(ui, order.as_deref(), &row.name, Type::SmallStrong, &what);
        }
        if !untouched.is_empty() {
            let names: Vec<&str> = untouched.iter().map(|c| c.name.as_str()).collect();
            ui.add_space(space::XXS);
            widgets::paragraph(
                ui,
                format!("{}: {}", say::ACTION_NONE, names.join(", ")),
                Type::Small,
                t.text_muted,
            );
        }
    }
    if !plan.volumes.is_empty() {
        ui.add_space(space::L);
        widgets::text(ui, say::PLAN_VOLUMES, Type::SmallStrong, t.text_secondary);
        ui.add_space(space::XS);
        for volume in &plan.volumes {
            let how = match volume.consistency {
                VolumeConsistency::Stopped => say::COPIED_STOPPED,
                VolumeConsistency::Paused => say::COPIED_PAUSED,
                VolumeConsistency::Live => say::COPIED_LIVE,
                VolumeConsistency::Unknown => say::COPIED_UNKNOWN,
            };
            let size =
                volume.bytes.map(format::bytes).unwrap_or_else(|| say::SIZE_UNKNOWN.to_string());
            plan_row(ui, None, &volume.name, Type::SmallStrong, &format!("{size} · {how}"));
        }
    }
    if !plan.images.is_empty() {
        ui.add_space(space::L);
        widgets::text(ui, say::PLAN_IMAGES, Type::SmallStrong, t.text_secondary);
        ui.add_space(space::XS);
        for image in &plan.images {
            let how = if image.archived { say::IMAGE_FULL } else { say::IMAGE_REFERENCE };
            let mut note = how.to_string();
            if let Some(bytes) = image.bytes.filter(|_| image.archived) {
                note = format!("{} · {how}", format::bytes(bytes));
            }
            plan_row(ui, None, &image.reference, Type::MonoSmall, &note);
        }
    }
}

fn wsl_plan(ui: &mut Ui, plan: &WslBackupPlanReply) {
    let t = theme::tokens(ui.ctx());
    if let Some(refusal) = &plan.refusal {
        refused(ui, refusal);
        ui.add_space(space::M);
    }
    plan_line(
        ui,
        Icon::SquareTerminal,
        t.text_muted,
        &say::state_now(&plan.state),
        Type::BodyStrong,
    );
    ui.add_space(space::S);
    plan_line(ui, Icon::CalendarClock, t.text_muted, &plan.scheduled, Type::Small);
    ui.add_space(space::S);
    plan_line(ui, Icon::Play, t.text_muted, &plan.by_hand, Type::Small);
    ui.add_space(space::S);
    let down = match (plan.downtime_low_secs, plan.downtime_high_secs) {
        (Some(low), Some(high)) if low == high => {
            say::wsl_down_about(&format::duration(high as i64))
        }
        (Some(low), Some(high)) => {
            say::wsl_down_between(&format::duration(low as i64), &format::duration(high as i64))
        }
        (None, Some(high)) | (Some(high), None) => {
            say::wsl_down_about(&format::duration(high as i64))
        }
        (None, None) => say::WSL_DOWN_UNKNOWN.to_string(),
    };
    plan_line(ui, Icon::Timer, t.warning.mark, &down, Type::Small);
    if plan.downtime_high_secs.is_some() || plan.downtime_low_secs.is_some() {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(14.0 + PLAN_GAP);
            widgets::paragraph(ui, say::WSL_DOWN_NOTE, Type::Small, t.text_muted);
        });
    }
    if let Some(need) = plan.staging_bytes {
        ui.add_space(space::S);
        staging(ui, need, plan.staging_free_bytes, &plan.staging_dir);
    }
    sentences(ui, Icon::AlertTriangle, t.warning.mark, &plan.warnings);
}

/// The plan in its card. `brief` leaves out the lists of containers,
/// volumes and images: for the step that only repeats what a run costs.
/// Returns true when `Ask again` was pressed.
pub fn plan_panel(ui: &mut Ui, view: PlanView<'_>, brief: bool) -> bool {
    let t = theme::tokens(ui.ctx());
    let mut again = false;
    egui::Frame::new()
        .fill(t.bg_raised)
        .stroke(Stroke::new(1.0_f32, t.border_subtle))
        .corner_radius(radius::CARD)
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                widgets::text(ui, say::PLAN, Type::BodyStrong, t.text_primary);
                if matches!(view, PlanView::Is(_) | PlanView::Failed(_)) {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        again = widgets::link(ui, say::PLAN_AGAIN).clicked();
                    });
                }
            });
            ui.add_space(space::M);
            match view {
                PlanView::Nothing => {
                    widgets::paragraph(ui, say::PLAN_NOTHING, Type::Small, t.text_muted);
                }
                PlanView::Asking => {
                    ui.horizontal(|ui| {
                        widgets::spinner(ui, 14.0, t.text_secondary);
                        ui.add_space(space::S);
                        widgets::text(ui, say::PLAN_ASKING, Type::Small, t.text_secondary);
                    });
                }
                PlanView::Failed(reason) => {
                    plan_line(
                        ui,
                        Icon::AlertTriangle,
                        t.warning.mark,
                        &say::plan_failed(reason),
                        Type::Small,
                    );
                    ui.add_space(space::S);
                    widgets::paragraph(ui, say::PLAN_FAILED_NOTE, Type::Small, t.text_muted);
                }
                PlanView::Is(Answer::Containers(plan)) => containers_plan(ui, plan, brief),
                PlanView::Is(Answer::Wsl(plan)) => wsl_plan(ui, plan),
            }
        });
    again
}

// ---------------------------------------------------------------------------
// A run, as its events tell it
// ---------------------------------------------------------------------------

/// Which family of events a line belongs to: `containers.x` or `wsl.x`.
fn family(kind: &str) -> Option<(&str, &str)> {
    kind.split_once('.').filter(|(family, _)| matches!(*family, "containers" | "wsl"))
}

fn named(event: &Event) -> Option<&str> {
    event.fields.get("name").and_then(|name| name.as_str())
}

/// What a running containers or WSL job is doing, from what the daemon has
/// said about that run. `events` is newest first, as [`Data`] keeps it.
///
/// [`Data`]: crate::gui::data::Data
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Story {
    /// The step it is at, in plain words: the newest `job.phase`.
    pub phase: Option<&'static str>,
    /// What the run has stopped or paused and not yet started again.
    pub down: Vec<String>,
    /// The run is about a distribution.
    pub wsl: bool,
}

pub fn story(events: &[Event], run: Uuid) -> Story {
    let mut out = Story::default();
    let of_run = || events.iter().filter(move |e| e.run_id == Some(run));
    out.phase = of_run()
        .find(|e| e.kind == "job.phase")
        .and_then(|e| e.fields.get("phase"))
        .and_then(|phase| phase.as_str())
        .and_then(say::phase);
    // Oldest first: what was taken down, less what came back.
    for event in of_run().collect::<Vec<_>>().into_iter().rev() {
        let (Some((family, what)), Some(name)) = (family(&event.kind), named(event)) else {
            continue;
        };
        match what {
            "stopped_for_backup" | "paused_for_backup" => {
                out.wsl = family == "wsl";
                if !out.down.iter().any(|n| n == name) {
                    out.down.push(name.to_string());
                }
            }
            "resumed" => out.down.retain(|n| n != name),
            _ => {}
        }
    }
    out
}

/// Something a backup stopped and could not start again, and is not known
/// to have been started since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stranded {
    /// The event that said so: what `Dismiss` remembers.
    pub event: Uuid,
    pub name: String,
    pub wsl: bool,
    /// The daemon's own sentence.
    pub message: String,
}

/// Every `left_stopped` that no later `resumed` for the same thing has
/// answered. `events` is newest first.
pub fn stranded(events: &[Event]) -> Vec<Stranded> {
    let mut out: Vec<Stranded> = Vec::new();
    for event in events.iter().rev() {
        let (Some((family, what)), Some(name)) = (family(&event.kind), named(event)) else {
            continue;
        };
        let wsl = family == "wsl";
        match what {
            "left_stopped" => {
                out.retain(|s| !(s.wsl == wsl && s.name == name));
                out.push(Stranded {
                    event: event.id,
                    name: name.to_string(),
                    wsl,
                    message: event.message.clone(),
                });
            }
            "resumed" => out.retain(|s| !(s.wsl == wsl && s.name == name)),
            _ => {}
        }
    }
    out
}

// ---------------------------------------------------------------------------
// The Snapshots pages
// ---------------------------------------------------------------------------

const SNAP_WHEN_W: f32 = 150.0;
const SNAP_JOB_W: f32 = 180.0;
const SNAP_AT_W: f32 = 150.0;
const SNAP_SIZE_W: f32 = 84.0;
/// The column that holds a row's `Restore…`.
const SNAP_ACT_W: f32 = 96.0;

impl App {
    /// `Containers › Snapshots` and `WSL › Snapshots`: what these jobs have
    /// made, newest first, each with the way into restoring it.
    pub(crate) fn show_backup_snapshots(&mut self, ui: &mut Ui, wsl: bool) {
        use super::engines::{notice, Notice};
        let t = theme::tokens(ui.ctx());
        let back = if wsl { words::wsl::SNAPSHOTS_BACK } else { words::docker::SNAPSHOTS_BACK };

        // Reading a destination takes the background service and an open
        // vault. Without either, the page says which, and lists nothing:
        // what was read before is not shown as if it were what is there.
        match self.data.gate(Action::BrowseSnapshots) {
            Gate::Allowed => {}
            Gate::NeedsUnlock => {
                let n = Notice::new(Icon::Lock, say::SNAPSHOTS_LOCKED, say::SNAPSHOTS_LOCKED_BODY)
                    .actions(&[say::SNAPSHOTS_UNLOCK]);
                if notice(ui, &n).is_some() {
                    self.modal = Some(Modal::Unlock(UnlockState::voluntary()));
                }
                return;
            }
            Gate::NeedsDaemon => {
                let n = Notice::new(
                    Icon::ServerCog,
                    say::SNAPSHOTS_NO_SERVICE,
                    say::SNAPSHOTS_NO_SERVICE_BODY,
                );
                notice(ui, &n);
                return;
            }
        }
        let jobs = self.snapshot_jobs(wsl).len();
        if jobs == 0 {
            let title =
                if wsl { say::SNAPSHOTS_NO_JOB_WSL } else { say::SNAPSHOTS_NO_JOB_CONTAINERS };
            let n = Notice::new(Icon::GalleryVerticalEnd, title, say::SNAPSHOTS_NO_JOB_BODY)
                .actions(&[back]);
            if notice(ui, &n).is_some() {
                self.go(if wsl {
                    Route::Wsl(WslPage::Distributions)
                } else {
                    Route::Containers(ContainersPage::Containers)
                });
            }
            return;
        }

        let reading = self.screens.backup.snapshots.reading();
        let count = self.screens.backup.snapshots.rows.len();
        let mut again = false;
        let mut restore = None;
        ui.horizontal(|ui| {
            ui.set_min_height(crate::gui::list::TOOLBAR);
            if reading {
                widgets::spinner(ui, 14.0, t.text_secondary);
                widgets::text(ui, say::SNAPSHOTS_READING, Type::Small, t.text_secondary);
            } else {
                widgets::text(ui, say::snapshots_count(count), Type::Small, t.text_secondary);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                again = Button::secondary(say::SNAPSHOTS_AGAIN)
                    .compact()
                    .icon(Icon::RefreshCw)
                    .enabled(!reading)
                    .show(ui)
                    .clicked();
            });
        });
        ui.add_space(space::S);
        for (destination, reason) in &self.screens.backup.snapshots.failed {
            let name = self.data.destination_name(destination);
            plan_line(
                ui,
                Icon::AlertTriangle,
                t.warning.mark,
                &say::snapshots_failed(&name, reason),
                Type::Small,
            );
            ui.add_space(space::S);
        }

        if count == 0 {
            if !reading && self.screens.backup.snapshots.failed.is_empty() {
                let n = Notice::new(
                    Icon::GalleryVerticalEnd,
                    say::SNAPSHOTS_NONE,
                    say::snapshots_none_body(jobs),
                );
                notice(ui, &n);
            }
        } else {
            let now = chrono::Utc::now();
            widgets::scroll_area(ui, "backup-snapshots", |ui| {
                // Measured before the frame takes its share: a column that
                // is given "the rest" inside a scroll area is given more
                // than there is, and the card runs off the window.
                let fixed = SNAP_WHEN_W + SNAP_JOB_W + SNAP_AT_W + SNAP_SIZE_W + SNAP_ACT_W;
                let gaps = ui.spacing().item_spacing.x * 5.0;
                let holds_w =
                    (ui.available_width() - widgets::TABLE_GUTTER - fixed - gaps).max(120.0);
                widgets::table_frame(ui, |ui| {
                    egui_extras::TableBuilder::new(ui)
                        .id_salt(("backup-snapshots", wsl))
                        .striped(false)
                        .cell_layout(Layout::left_to_right(Align::Center))
                        .column(egui_extras::Column::exact(SNAP_WHEN_W))
                        .column(egui_extras::Column::exact(SNAP_JOB_W))
                        .column(egui_extras::Column::exact(SNAP_AT_W))
                        .column(egui_extras::Column::exact(SNAP_SIZE_W))
                        .column(egui_extras::Column::exact(holds_w))
                        .column(egui_extras::Column::exact(SNAP_ACT_W))
                        .header(theme::size::TABLE_HEADER_H, |mut header| {
                            for label in [
                                say::SNAP_WHEN,
                                say::SNAP_JOB,
                                say::SNAP_AT,
                                say::SNAP_SIZE,
                                say::SNAP_HOLDS,
                            ] {
                                header.col(|ui| {
                                    widgets::table_header(ui, label, None);
                                });
                            }
                            // The action column has no name: its button says
                            // what it does. The rule under the header still
                            // runs the table's width.
                            header.col(|ui| {
                                widgets::table_header(ui, "", None);
                            });
                        })
                        .body(|body| {
                            let rows = &self.screens.backup.snapshots.rows;
                            let restore = &mut restore;
                            body.rows(theme::size::TABLE_ROW_H, rows.len(), |mut row| {
                                let Some(snapshot) = rows.get(row.index()) else { return };
                                row.col(|ui| {
                                    widgets::text(
                                        ui,
                                        format::relative_past(snapshot.created_at, now),
                                        Type::Small,
                                        t.text_primary,
                                    )
                                    .on_hover_text(format::absolute_zoned(snapshot.created_at));
                                    if snapshot.incomplete {
                                        widgets::text(
                                            ui,
                                            say::SNAP_INTERRUPTED,
                                            Type::Small,
                                            t.warning.tint_text,
                                        )
                                        .on_hover_text(say::SNAP_INTERRUPTED_TOOLTIP);
                                    }
                                });
                                row.col(|ui| {
                                    let name = snapshot
                                        .job_id
                                        .map(|id| self.data.job_name(&id))
                                        .unwrap_or_default();
                                    widgets::elided(
                                        ui,
                                        &name,
                                        Type::BodyStrong,
                                        t.text_primary,
                                        SNAP_JOB_W - space::M,
                                        false,
                                    );
                                });
                                row.col(|ui| {
                                    widgets::elided(
                                        ui,
                                        &self.data.destination_name(&snapshot.destination_id),
                                        Type::Small,
                                        t.text_secondary,
                                        SNAP_AT_W - space::M,
                                        false,
                                    );
                                });
                                row.col(|ui| {
                                    widgets::text(
                                        ui,
                                        snapshot
                                            .total_bytes
                                            .map(format::bytes)
                                            .unwrap_or_else(|| say::SNAP_UNKNOWN.to_string()),
                                        Type::MonoSmall,
                                        t.text_secondary,
                                    );
                                });
                                row.col(|ui| {
                                    let what = holds(snapshot)
                                        .unwrap_or_else(|| say::SNAP_UNKNOWN.to_string());
                                    widgets::elided(
                                        ui,
                                        &what,
                                        Type::Small,
                                        t.text_secondary,
                                        holds_w - space::M,
                                        false,
                                    );
                                });
                                row.col(|ui| {
                                    if Button::secondary(words::restore::RESTORE)
                                        .compact()
                                        .show(ui)
                                        .clicked()
                                    {
                                        *restore = Some(snapshot.clone());
                                    }
                                });
                            });
                        });
                });
                ui.add_space(space::M);
                widgets::paragraph(ui, say::SNAPSHOTS_RESTORE_NOTE, Type::Small, t.text_muted);
            });
        }
        if again {
            self.read_backup_snapshots(wsl);
        }
        if let Some(snapshot) = restore {
            self.open_engine_restore(&snapshot);
        }
    }
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

/// Two columns side by side, or one under the other when there is no room
/// for two. `add` is called once for each, with 0 and then 1.
pub fn columns(ui: &mut Ui, mut add: impl FnMut(&mut Ui, usize)) {
    let total = ui.available_width();
    if total < 620.0 {
        add(ui, 0);
        ui.add_space(space::XXL);
        add(ui, 1);
        return;
    }
    let gap = 28.0;
    let width = ((total - gap) / 2.0).floor();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for column in 0..2 {
            ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(width);
                // The row was given no height to promise; what is in a
                // column takes the height it needs.
                ui.set_max_height(f32::INFINITY);
                add(ui, column);
            });
        }
    });
}

/// The id of the sheet's name field, so the keyboard — and a test — can
/// tell it from everything else that can hold the focus.
pub fn name_id() -> egui::Id {
    egui::Id::new("backup-sheet-name")
}

// ---------------------------------------------------------------------------
// The sheet
// ---------------------------------------------------------------------------

/// What the keyboard asked of the sheet this frame.
#[derive(Default)]
struct Keys {
    primary: bool,
    pick: Option<usize>,
}

/// What was pressed in the sheet this frame.
#[derive(Default)]
struct Pressed {
    cancel: bool,
    back: bool,
    forward: bool,
    create: Option<bool>,
    again: bool,
    unlock: bool,
}

impl App {
    // -- opening -------------------------------------------------------------

    fn engine_ref(&self) -> Option<EngineRef> {
        self.engines.chosen(&self.sections.prefs.containers).map(|engine| EngineRef {
            endpoint: engine.summary.endpoint.clone(),
            context: engine.summary.context.clone(),
            label: engine.summary.label.clone(),
        })
    }

    fn open_sheet(&mut self, mut sheet: Sheet) {
        // One repository there is to send it to is the one it goes to;
        // with more than one, the choice is the person's.
        let able: Vec<Uuid> = self
            .data
            .destinations
            .iter()
            .filter(|d| destination_refused(d).is_none() && d.replicate_from.is_none())
            .map(|d| d.id)
            .collect();
        if let [only] = able.as_slice() {
            sheet.destinations = vec![*only];
        }
        sheet.name = sheet.proposed();
        self.screens.backup.sheet = Some(sheet);
    }

    fn containers_sheet(&self, kind: Kind) -> Option<Sheet> {
        let engine = self.engine_ref()?;
        let defaults = &self.data.settings.containers;
        Some(Sheet {
            kind,
            step: 0,
            containers: ContainerSource::with_defaults(engine, defaults),
            wsl: WslSource::with_defaults("", defaults),
            choose_distro: false,
            name: String::new(),
            named: false,
            destinations: Vec::new(),
            schedule: 1,
            plan: Planner::default(),
            creating: None,
            confirming: None,
            error: None,
        })
    }

    /// `Back up…` for containers by name. With none named the sheet opens
    /// with nothing ticked, as it does from New job.
    pub fn back_up_containers(&mut self, names: Vec<String>) {
        let Some(mut sheet) = self.containers_sheet(Kind::Containers) else { return };
        sheet.containers.select = names.into_iter().map(Selector::Container).collect();
        self.open_sheet(sheet);
    }

    /// `Back up this project…`: every service of one Compose project.
    pub fn back_up_project(&mut self, project: &str) {
        let Some(mut sheet) = self.containers_sheet(Kind::Containers) else { return };
        sheet.containers.select = vec![Selector::ComposeProject(project.to_string())];
        self.open_sheet(sheet);
    }

    /// Volumes on their own, with no container.
    pub fn back_up_volumes(&mut self, names: Vec<String>) {
        let Some(mut sheet) = self.containers_sheet(Kind::Volumes) else { return };
        sheet.containers.extra_volumes = names;
        self.open_sheet(sheet);
    }

    /// `Back up…` for one distribution, or — with no name — for one the
    /// sheet asks for.
    pub fn back_up_distribution(&mut self, name: Option<&str>) {
        let defaults = &self.data.settings.containers;
        let (own, _) = self.engines.distros(true);
        let distro = match name {
            Some(name) => name.to_string(),
            // The one there is, when there is one.
            None => match own.as_slice() {
                [only] if only.name_usable => only.name.clone(),
                _ => String::new(),
            },
        };
        let sheet = Sheet {
            kind: Kind::Wsl,
            step: 0,
            containers: ContainerSource::with_defaults(EngineRef::default(), defaults),
            wsl: WslSource::with_defaults(distro, defaults),
            choose_distro: name.is_none(),
            name: String::new(),
            named: false,
            destinations: Vec::new(),
            schedule: 2,
            plan: Planner::default(),
            creating: None,
            confirming: None,
            error: None,
        };
        self.open_sheet(sheet);
    }

    pub fn backup_sheet_open(&self) -> bool {
        self.screens.backup.sheet.is_some()
    }

    // -- the plan ------------------------------------------------------------

    /// What the job editor is showing a plan for: the draft's source, when
    /// the draft is a containers or WSL job and its Sources are in front.
    fn editor_subject(&self) -> Option<Subject> {
        if !matches!(self.nav.current(), Route::JobEditor(_)) {
            return None;
        }
        let editor = &self.screens.job_editor;
        if editor.tab != super::job_editor::SOURCES {
            return None;
        }
        let draft = editor.draft.as_ref()?;
        match draft.content {
            JobContent::Containers => draft.containers.clone().map(Subject::Containers),
            JobContent::Wsl => draft.wsl.clone().map(Subject::Wsl),
            _ => None,
        }
    }

    /// Once a frame: ask for the plans that are owed.
    pub(crate) fn backup_tick(&mut self) {
        let now = Instant::now();
        let mut out = Vec::new();
        let state = &mut self.screens.backup;
        if let Some(sheet) = &mut state.sheet {
            let subject = sheet.subject();
            out.extend(sheet.plan.tick(Some(&subject), now, &mut state.sequence));
        }
        let subject = self.editor_subject();
        let state = &mut self.screens.backup;
        out.extend(state.editor.tick(subject.as_ref(), now, &mut state.sequence));
        for (intent, request) in out {
            self.ask(intent, request);
        }

        // A Snapshots page reads its destinations once, when it is opened
        // with the vault unlocked. Leaving forgets, so coming back reads
        // what is there then.
        match self.snapshots_page() {
            None => self.screens.backup.snapshots.read_for = None,
            Some(wsl) => {
                let unlocked = self.data.gate(Action::BrowseSnapshots).allowed();
                if !unlocked {
                    self.screens.backup.snapshots = Snapshots::default();
                } else if self.screens.backup.snapshots.read_for != Some(wsl) {
                    self.read_backup_snapshots(wsl);
                }
            }
        }
    }

    /// Which Snapshots page is on screen: `false` containers, `true` WSL.
    fn snapshots_page(&self) -> Option<bool> {
        match self.nav.current() {
            Route::Containers(ContainersPage::Snapshots) => Some(false),
            Route::Wsl(WslPage::Snapshots) => Some(true),
            _ => None,
        }
    }

    /// The jobs whose snapshots a page lists.
    fn snapshot_jobs(&self, wsl: bool) -> Vec<&Job> {
        let wanted = if wsl { JobContent::Wsl } else { JobContent::Containers };
        self.data.jobs.iter().filter(|job| job.content == wanted).collect()
    }

    /// Ask every destination these jobs write to for what the job has there.
    pub(crate) fn read_backup_snapshots(&mut self, wsl: bool) {
        let asks: Vec<(Uuid, Uuid)> = self
            .snapshot_jobs(wsl)
            .iter()
            .flat_map(|job| job.destination_ids.iter().map(|d| (job.id, *d)))
            .filter(|(_, destination)| {
                self.data
                    .destination(destination)
                    .is_some_and(|d| d.enabled && d.kind.is_repository())
            })
            .collect();
        let snapshots = &mut self.screens.backup.snapshots;
        snapshots.generation += 1;
        snapshots.read_for = Some(wsl);
        snapshots.waiting = asks.len();
        snapshots.rows.clear();
        snapshots.failed.clear();
        let generation = snapshots.generation;
        for (job, destination) in asks {
            self.ask(
                Intent::BackupSnapshots { generation, destination },
                Request::SnapshotList {
                    destination: destination.to_string(),
                    // The daemon filters: a repository holds every job's.
                    job: Some(job.to_string()),
                    limit: 0,
                },
            );
        }
    }

    /// When a plan next needs a frame: a change is waiting out its pause,
    /// or a question is out. `None` when nothing is owed.
    pub(crate) fn backup_wake(&self) -> Option<Duration> {
        let now = Instant::now();
        let state = &self.screens.backup;
        let sheet = state.sheet.as_ref().and_then(|sheet| {
            if sheet.creating.is_some() {
                Some(Duration::from_millis(100))
            } else {
                sheet.plan.wake_in(now)
            }
        });
        let reading = (self.snapshots_page().is_some() && state.snapshots.reading())
            .then_some(Duration::from_millis(100));
        [sheet, state.editor.wake_in(now), reading].into_iter().flatten().min()
    }

    fn plan_answered(&mut self, sequence: u64, result: Result<Answer, String>) {
        let state = &mut self.screens.backup;
        if let Some(sheet) = &mut state.sheet {
            if sheet.plan.answer(sequence, result.clone()) {
                return;
            }
        }
        state.editor.answer(sequence, result);
    }

    /// A reply that is this module's. True when it was.
    pub(crate) fn backup_reply(&mut self, intent: &Intent, reply: &Reply) -> bool {
        match (intent, reply) {
            (Intent::BackupPlan(sequence), Reply::ContainerBackupPlan(plan)) => {
                self.plan_answered(*sequence, Ok(Answer::Containers(Box::new(plan.clone()))));
                true
            }
            (Intent::BackupPlan(sequence), Reply::WslBackupPlan(plan)) => {
                self.plan_answered(*sequence, Ok(Answer::Wsl(Box::new(plan.clone()))));
                true
            }
            (Intent::BackupPlan(_), _) => true,
            (Intent::BackupSnapshots { generation, .. }, Reply::Snapshots(list)) => {
                let snapshots = &mut self.screens.backup.snapshots;
                if *generation == snapshots.generation {
                    snapshots.waiting = snapshots.waiting.saturating_sub(1);
                    snapshots.rows.extend(list.snapshots.iter().cloned());
                    snapshots.rows.sort_by_key(|row| std::cmp::Reverse(row.created_at));
                }
                true
            }
            (Intent::BackupSnapshots { .. }, _) => true,
            (Intent::CreateBackupJob { run, .. }, Reply::Job(reply)) => {
                self.backup_created(&reply.job, *run);
                true
            }
            // The creation needed the passphrase confirmed first, and was
            // sent again without its intent once it had been.
            (Intent::Fire, Reply::Job(reply)) => {
                let waiting = self.screens.backup.sheet.as_ref().and_then(|sheet| {
                    sheet.confirming.filter(|_| sheet.name.trim() == reply.job.name)
                });
                match waiting {
                    Some(run) => {
                        self.backup_created(&reply.job, run);
                        true
                    }
                    None => false,
                }
            }
            _ => false,
        }
    }

    /// A refusal that is this module's. True when nothing more is to be
    /// said about it.
    pub(crate) fn backup_failed(&mut self, intent: &Intent, payload: &ErrorPayload) -> bool {
        use superbackup_core::error::ErrorCode as E;
        match intent {
            Intent::BackupPlan(sequence) => {
                self.plan_answered(*sequence, Err(payload.message.clone()));
                true
            }
            Intent::BackupSnapshots { generation, destination } => {
                let snapshots = &mut self.screens.backup.snapshots;
                if *generation == snapshots.generation {
                    snapshots.waiting = snapshots.waiting.saturating_sub(1);
                    snapshots.failed.push((*destination, payload.message.clone()));
                }
                true
            }
            Intent::CreateBackupJob { run, .. } => {
                let Some(sheet) = &mut self.screens.backup.sheet else { return false };
                sheet.creating = None;
                if payload.code == E::NeedsConfirmation {
                    // The passphrase is asked for over the sheet, and the
                    // creation goes on from there.
                    sheet.confirming = Some(*run);
                    return false;
                }
                sheet.error = Some(payload.message.clone());
                true
            }
            _ => false,
        }
    }

    fn backup_created(&mut self, job: &Job, run: bool) {
        self.screens.backup.sheet = None;
        self.toasts.success(copy::toast_created(&job.name));
        self.ask(Intent::Jobs, Request::JobList { include_disabled: true });
        if run {
            self.ask(
                Intent::RunJob(job.name.clone()),
                Request::JobRun { job: job.id.to_string(), dry_run: false },
            );
        }
        self.go(Route::JobDetail(job.id));
    }

    /// A container was started from the window: whatever a backup left
    /// stopped under that name is not stopped any more, and the banner
    /// about it goes.
    pub(crate) fn backup_started_by_hand(&mut self, name: &str) {
        let answered: Vec<Uuid> = stranded(&self.data.events)
            .into_iter()
            .filter(|s| !s.wsl && s.name == name)
            .map(|s| s.event)
            .collect();
        self.screens.backup.dismissed.extend(answered);
    }

    // -- what the sheet may do -------------------------------------------------

    /// Why the sheet's job cannot be made yet, if it cannot.
    pub fn backup_blocked(&self) -> Option<String> {
        self.screens.backup.sheet.as_ref().and_then(|sheet| self.sheet_blocked(sheet))
    }

    /// Whether `Create and back up now` is offered: running needs the vault
    /// open and the service there, and making the job needs neither.
    pub fn backup_can_run(&self) -> bool {
        self.data.gate(Action::RunJob).allowed()
    }

    /// Make the job, and then run it if `run`.
    pub fn backup_create(&mut self, run: bool) {
        if self.backup_blocked().is_some() {
            return;
        }
        let run = run && self.backup_can_run();
        let Some(sheet) = &mut self.screens.backup.sheet else { return };
        if sheet.creating.is_some() {
            return;
        }
        sheet.creating = Some(run);
        sheet.confirming = None;
        sheet.error = None;
        let job = sheet.job();
        self.ask(
            Intent::CreateBackupJob { name: job.name.clone(), run },
            Request::JobCreate { job: Box::new(job) },
        );
    }

    /// The sheet's primary button: on to the second step, or make the job.
    pub fn backup_primary(&mut self) {
        let Some(sheet) = &mut self.screens.backup.sheet else { return };
        if sheet.kind != Kind::Wsl && sheet.step == 0 {
            if sheet.subject().askable() {
                sheet.step = 1;
            }
            return;
        }
        let run = self.backup_can_run();
        self.backup_create(run);
    }

    pub fn backup_cancel(&mut self) {
        if self.screens.backup.sheet.as_ref().is_some_and(|sheet| sheet.creating.is_none()) {
            self.screens.backup.sheet = None;
        }
    }

    // -- drawing ---------------------------------------------------------------

    /// What the engine in use has, when its listings are here.
    pub(crate) fn lists_for(&self, source: &ContainerSource) -> Lists<'_> {
        let chosen = self.engines.chosen(&self.sections.prefs.containers);
        let ours = chosen.is_some_and(|e| e.ok() && e.answers_at(&source.engine.endpoint));
        Lists {
            containers: &self.engines.containers,
            volumes: &self.engines.volumes,
            known: ours && self.engines.loaded[0],
        }
    }

    fn sheet_title(&self, sheet: &Sheet) -> String {
        match sheet.kind {
            Kind::Wsl if sheet.wsl.distro.is_empty() => say::TITLE_WSL.to_string(),
            Kind::Wsl => say::title_wsl(&sheet.wsl.distro),
            Kind::Volumes => match sheet.containers.extra_volumes.len() {
                0 => say::TITLE_VOLUMES.to_string(),
                n => say::title_volumes(n),
            },
            Kind::Containers => match sheet.containers.select.as_slice() {
                [] => say::TITLE_CONTAINERS.to_string(),
                [Selector::ComposeProject(project)] => say::title_project(project),
                all if all.iter().all(|s| matches!(s, Selector::Container(_))) => {
                    say::title_containers(all.len())
                }
                _ => say::TITLE_CONTAINERS.to_string(),
            },
        }
    }

    fn sheet_keys(&self, ctx: &egui::Context) -> Keys {
        let mut keys = Keys::default();
        if self.modal.is_some() {
            return keys;
        }
        let focused = ctx.memory(|m| m.focused());
        // Enter is the primary button — unless something that takes Enter
        // for itself has the focus. The name field does not: it is a line.
        let free = focused.is_none() || focused == Some(name_id());
        ctx.input(|i| {
            if i.key_pressed(egui::Key::Enter) && (i.modifiers.command || free) {
                keys.primary = true;
            }
            if i.modifiers.alt && !i.modifiers.command {
                for (index, key) in super::OPTION_KEYS.iter().enumerate() {
                    if i.key_pressed(*key) {
                        keys.pick = Some(index);
                    }
                }
            }
        });
        keys
    }

    /// Draw the sheet, if one is open. Under whatever dialog is asked for
    /// over it: the passphrase prompt is drawn after this.
    pub(crate) fn backup_sheet(&mut self, ctx: &egui::Context) {
        let Some(mut sheet) = self.screens.backup.sheet.take() else { return };
        let keys = self.sheet_keys(ctx);
        // `Esc` with a menu open closes the menu, and only the menu.
        let menu = ctx.memory(|m| m.any_popup_open());

        if let Some(index) = keys.pick {
            match (sheet.kind, sheet.step) {
                (Kind::Containers, 0) if index < 3 => {
                    sheet.containers.consistency = CONSISTENCY[index];
                }
                (Kind::Wsl, _) if index < 3 => sheet.wsl.when_running = WHEN_RUNNING[index],
                (Kind::Containers | Kind::Volumes, 1) if index < 3 => sheet.schedule = index,
                _ => {}
            }
        }

        let title = self.sheet_title(&sheet);
        let blocking = sheet.creating.is_some();
        let mut pressed = Pressed::default();
        let (close, ()) = widgets::modal(
            ctx,
            "backup-sheet",
            ModalSize::Wide,
            &title,
            Some((
                if sheet.kind == Kind::Wsl { Icon::SquareTerminal } else { Icon::Container },
                theme::tokens(ctx).text_secondary,
            )),
            blocking,
            |shell| {
                shell.body(|ui| self.sheet_body(ui, &mut sheet, &mut pressed));
                shell.footer(|ui| self.sheet_footer(ui, &sheet, &mut pressed));
            },
        );

        if !sheet.named {
            sheet.name = sheet.proposed();
        }
        if pressed.again {
            sheet.plan.again();
        }
        if pressed.back {
            sheet.step = 0;
        }
        self.screens.backup.sheet = Some(sheet);

        if pressed.unlock {
            self.open_modal(crate::gui::modals::Modal::Unlock(
                crate::gui::modals::UnlockState::voluntary(),
            ));
        }
        if self.modal.is_some() {
            // The dialog over the sheet has the keyboard.
            return;
        }
        if pressed.cancel || (close && !menu) {
            self.backup_cancel();
        } else if let Some(run) = pressed.create {
            self.backup_create(run);
        } else if pressed.forward || keys.primary {
            self.backup_primary();
        }
    }

    fn sheet_body(&self, ui: &mut Ui, sheet: &mut Sheet, pressed: &mut Pressed) {
        // The body scrolls, and its bar is drawn over the right edge.
        let width = ui.available_width() - 14.0;
        ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            ui.set_max_height(f32::INFINITY);
            self.sheet_content(ui, sheet, pressed);
        });
    }

    fn sheet_content(&self, ui: &mut Ui, sheet: &mut Sheet, pressed: &mut Pressed) {
        let t = theme::tokens(ui.ctx());
        // Under the title: which engine, and what this makes.
        ui.horizontal(|ui| {
            let line = match sheet.kind {
                Kind::Wsl => self.wsl_line(&sheet.wsl.distro),
                _ => say::on_engine(sheet.containers.engine.display()),
            };
            let steps = sheet.kind != Kind::Wsl;
            let reserve = if steps { components::steps_width(ui, &say::STEPS) + 24.0 } else { 0.0 };
            let width = (ui.available_width() - reserve).max(160.0);
            widgets::paragraph_at(ui, line, Type::Small, t.text_muted, width);
            if steps {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let width = components::steps_width(ui, &say::STEPS);
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::hover());
                    components::steps(ui, rect, &say::STEPS, sheet.step);
                });
            }
        });
        ui.add_space(space::XL);

        match (sheet.kind, sheet.step) {
            (Kind::Wsl, _) => columns(ui, |ui, column| match column {
                0 => {
                    if sheet.choose_distro {
                        self.distro_picker(ui, sheet);
                        ui.add_space(space::L);
                    }
                    wsl_what(ui, &sheet.wsl);
                    ui.add_space(space::L);
                    let subject = sheet.subject();
                    pressed.again |= plan_panel(ui, sheet.plan.view(Some(&subject)), false);
                    ui.add_space(space::XL);
                    edit_wsl_when(ui, &mut sheet.wsl);
                }
                _ => self.where_and_when(ui, sheet, pressed, 0),
            }),
            (_, 0) => {
                let lists = self.lists_for(&sheet.containers);
                if !lists.known {
                    widgets::banner(ui, BannerKind::Warning, say::ENGINE_OFF, None, |_| {});
                    ui.add_space(space::L);
                }
                columns(ui, |ui, column| match column {
                    0 => {
                        if sheet.kind == Kind::Volumes {
                            edit_own_volumes(ui, &mut sheet.containers, &lists, "sheet");
                        } else {
                            edit_which(ui, &mut sheet.containers, &lists, "sheet");
                            ui.add_space(space::XL);
                            edit_kept(ui, &mut sheet.containers, &lists, &self.data.jobs, "sheet");
                            if !sheet.containers.extra_volumes.is_empty() {
                                ui.add_space(space::XL);
                                edit_own_volumes(ui, &mut sheet.containers, &lists, "sheet");
                            }
                        }
                    }
                    _ => {
                        if sheet.kind == Kind::Containers {
                            edit_while(ui, &mut sheet.containers);
                            ui.add_space(space::XL);
                        }
                        let subject = sheet.subject();
                        pressed.again |= plan_panel(ui, sheet.plan.view(Some(&subject)), false);
                        if sheet.kind == Kind::Containers {
                            ui.add_space(space::XL);
                            edit_stopping(ui, &mut sheet.containers);
                        }
                    }
                });
            }
            _ => columns(ui, |ui, column| self.where_and_when(ui, sheet, pressed, column)),
        }
    }

    /// `WSL 2 distribution · 6.2 GB on disk · stopped`, from the listing.
    fn wsl_line(&self, name: &str) -> String {
        match self.engines.distro(name) {
            Some(row) => say::wsl_line(
                row.version,
                row.disk_bytes.map(format::bytes).as_deref(),
                super::wsl::state_word(row),
            ),
            None => say::WSL_RESULT.to_string(),
        }
    }

    fn distro_picker(&self, ui: &mut Ui, sheet: &mut Sheet) {
        let t = theme::tokens(ui.ctx());
        heading(ui, say::DISTRIBUTION, None);
        let (own, _) = self.engines.distros(true);
        let names: Vec<String> = own
            .iter()
            .filter(|d| d.name_usable && d.kind == DistroKind::User)
            .map(|d| d.name.clone())
            .collect();
        if names.is_empty() {
            widgets::text(ui, say::NO_DISTRIBUTIONS, Type::Small, t.text_muted);
            return;
        }
        for name in &names {
            let chosen = sheet.wsl.distro == *name;
            let note = self.wsl_line(name);
            if widgets::radio(ui, chosen, name, Some(&note), true).clicked() {
                sheet.wsl.distro = name.clone();
            }
            ui.add_space(space::S);
        }
    }

    /// The second half of either sheet: the name, where it goes, and when.
    /// `column` 0 is the name and the destinations, 1 the schedule and what
    /// a run costs; a WSL sheet draws both in its one right-hand column.
    fn where_and_when(&self, ui: &mut Ui, sheet: &mut Sheet, pressed: &mut Pressed, column: usize) {
        let t = theme::tokens(ui.ctx());
        let wsl = sheet.kind == Kind::Wsl;
        let report =
            validation::validate_job(&sheet.job(), &self.data.jobs, &self.data.destinations);
        if column == 0 {
            let problem = if sheet.name.trim().is_empty() && !sheet.named {
                None
            } else {
                report.for_field(Field::Name)
            };
            let before = sheet.name.clone();
            widgets::Field::new()
                .label(say::NAME)
                .error(problem)
                .width(ui.available_width().min(420.0))
                .show_with_id(ui, name_id(), &mut sheet.name);
            if sheet.name != before {
                sheet.named = true;
            }
            ui.add_space(space::XL);

            heading(ui, say::SEND_TO, None);
            if self.data.destinations.is_empty() {
                widgets::paragraph(ui, say::NO_DESTINATIONS, Type::Small, t.text_muted);
            } else if self.data.destinations.iter().all(|d| !d.kind.is_repository()) {
                widgets::paragraph(ui, say::NO_REPOSITORY, Type::Small, t.warning.tint_text);
                ui.add_space(space::M);
            }
            let mut flipped: Option<(Uuid, bool)> = None;
            for destination in &self.data.destinations {
                let refused = destination_refused(destination);
                let ticked = sheet.destinations.contains(&destination.id);
                let mut on = ticked;
                ui.horizontal(|ui| {
                    ui.set_min_height(30.0);
                    if widgets::checkbox(ui, &mut on, &destination.name, None, refused.is_none())
                        .clicked()
                        && refused.is_none()
                    {
                        flipped = Some((destination.id, on));
                    }
                    if refused.is_none() {
                        ui.add_space(space::M);
                        let width = (ui.available_width() - space::M).max(40.0);
                        widgets::elided(
                            ui,
                            &super::job_editor::destination_location(&self.data, destination),
                            Type::MonoSmall,
                            t.text_muted,
                            width,
                            false,
                        );
                    }
                });
                // Why it cannot be ticked, whole, under its name: a reason
                // cut short with an ellipsis is not a reason.
                if let Some(why) = refused {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_space(CHECK_INDENT);
                        widgets::paragraph(ui, why, Type::Small, t.warning.tint_text);
                    });
                    ui.add_space(space::S);
                }
            }
            if let Some((id, on)) = flipped {
                sheet.destinations.retain(|d| *d != id);
                if on {
                    sheet.destinations.push(id);
                    // A destination that is filled from another needs the
                    // other in the job too.
                    let mut from = self.data.destination(&id).and_then(|d| d.replicate_from);
                    while let Some(source) = from {
                        if sheet.destinations.contains(&source) {
                            break;
                        }
                        sheet.destinations.push(source);
                        from = self.data.destination(&source).and_then(|d| d.replicate_from);
                    }
                }
            }
            if let Some(problem) =
                report.for_field(Field::Destinations).filter(|_| !sheet.destinations.is_empty())
            {
                ui.add_space(space::S);
                widgets::paragraph(ui, problem, Type::Small, t.danger.tint_text);
            }
            if !wsl {
                return;
            }
            ui.add_space(space::XL);
        }

        heading(ui, say::SCHEDULE, None);
        for (index, schedule) in schedules().iter().enumerate() {
            let label = viewmodel::schedule_string(schedule);
            if widgets::radio(ui, sheet.schedule == index, &label, None, true).clicked() {
                sheet.schedule = index;
            }
            ui.add_space(space::S);
        }
        widgets::paragraph(ui, say::SCHEDULE_NOTE, Type::Small, t.text_muted);
        ui.add_space(space::XL);

        if !wsl {
            let subject = sheet.subject();
            pressed.again |= plan_panel(ui, sheet.plan.view(Some(&subject)), true);
            ui.add_space(space::XL);
        }
        for line in [say::KEEP, say::ENCRYPTED, say::RESTORE_TXT] {
            widgets::paragraph(ui, line, Type::Small, t.text_muted);
            ui.add_space(space::S);
        }
        if let Some(error) = &sheet.error {
            ui.add_space(space::M);
            widgets::banner(ui, BannerKind::Danger, &say::create_failed(error), None, |_| {});
        }
    }

    fn sheet_footer(&self, ui: &mut Ui, sheet: &Sheet, pressed: &mut Pressed) {
        let t = theme::tokens(ui.ctx());
        let busy = sheet.creating.is_some();
        let first = sheet.kind != Kind::Wsl && sheet.step == 0;
        if first {
            let chosen = sheet.subject().askable();
            if Button::primary(say::CONTINUE)
                .icon(Icon::ArrowRight)
                .blocked_when(!chosen, say::NOTHING_CHOSEN)
                .show(ui)
                .clicked()
            {
                pressed.forward = true;
            }
            if Button::secondary(say::CANCEL).show(ui).clicked() {
                pressed.cancel = true;
            }
            if !chosen {
                widgets::text(ui, say::NOTHING_CHOSEN, Type::Small, t.text_muted);
            }
            return;
        }
        let blocked = self.sheet_blocked(sheet);
        let reason = blocked.as_deref().unwrap_or("");
        let can_run = self.backup_can_run();
        if can_run {
            if Button::primary(say::CREATE_AND_RUN)
                .blocked_when(blocked.is_some(), reason)
                .busy(sheet.creating == Some(true))
                .show(ui)
                .clicked()
            {
                pressed.create = Some(true);
            }
            if Button::secondary(say::CREATE)
                .blocked_when(blocked.is_some(), reason)
                .busy(sheet.creating == Some(false))
                .show(ui)
                .clicked()
            {
                pressed.create = Some(false);
            }
        } else if Button::primary(say::CREATE)
            .blocked_when(blocked.is_some(), reason)
            .busy(busy)
            .show(ui)
            .clicked()
        {
            pressed.create = Some(false);
        }
        if sheet.kind != Kind::Wsl && Button::secondary(say::BACK).enabled(!busy).show(ui).clicked()
        {
            pressed.back = true;
        }
        if Button::ghost(say::CANCEL).enabled(!busy).show(ui).clicked() {
            pressed.cancel = true;
        }
        if busy {
            widgets::text(ui, say::CREATING, Type::Small, t.text_muted);
        } else if let Some(reason) = &blocked {
            widgets::text(ui, reason.as_str(), Type::Small, t.text_muted);
        } else if !can_run && widgets::link(ui, say::UNLOCK_TO_RUN).clicked() {
            // The service is there (or the sheet would be blocked), so what
            // is missing is the open vault.
            pressed.unlock = true;
        }
    }

    /// Why this sheet's job cannot be made yet, if it cannot.
    fn sheet_blocked(&self, sheet: &Sheet) -> Option<String> {
        // The service makes the job. Without it there is nobody to ask.
        if !self.data.link_up {
            return Some(say::SERVICE_GONE.to_string());
        }
        let subject = sheet.subject();
        if !subject.askable() {
            return Some(say::NOTHING_CHOSEN.to_string());
        }
        let report =
            validation::validate_job(&sheet.job(), &self.data.jobs, &self.data.destinations);
        if let Some(problem) = report.for_field(Field::Name) {
            return Some(problem.to_string());
        }
        if sheet.destinations.is_empty() {
            return Some(say::NO_DESTINATION_CHOSEN.to_string());
        }
        // Nothing on the sheet ticks a destination that cannot hold this
        // backup; one that became so since is not sent to be refused.
        let unfit = sheet.destinations.iter().find_map(|id| match self.data.destination(id) {
            Some(destination) => destination_refused(destination),
            None => Some(say::DESTINATION_GONE),
        });
        if let Some(why) = unfit {
            return Some(why.to_string());
        }
        match sheet.plan.view(Some(&subject)) {
            PlanView::Asking | PlanView::Nothing => return Some(say::WAITING_FOR_PLAN.to_string()),
            PlanView::Is(answer) if answer.refusal().is_some() => {
                return Some(say::REFUSED_SHORT.to_string())
            }
            PlanView::Is(_) | PlanView::Failed(_) => {}
        }
        report.summary()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use superbackup_core::model::ContainerSettings;

    fn source(names: &[&str]) -> Subject {
        let mut source = ContainerSource::with_defaults(
            EngineRef { endpoint: "npipe://x".into(), context: None, label: String::new() },
            &ContainerSettings::default(),
        );
        source.select = names.iter().map(|n| Selector::Container(n.to_string())).collect();
        Subject::Containers(source)
    }

    fn answer() -> Result<Answer, String> {
        Err("no".to_string())
    }

    #[test]
    fn the_first_thing_shown_is_asked_about_at_once_and_only_once() {
        let mut planner = Planner::default();
        let mut sequence = 0;
        let now = Instant::now();
        let a = source(&["a"]);
        assert!(planner.tick(Some(&a), now, &mut sequence).is_some());
        for step in 0..50 {
            let later = now + Duration::from_millis(step * 100);
            assert!(planner.tick(Some(&a), later, &mut sequence).is_none());
        }
        assert_eq!(sequence, 1);
    }

    #[test]
    fn a_change_waits_and_several_changes_are_one_question() {
        let mut planner = Planner::default();
        let mut sequence = 0;
        let now = Instant::now();
        assert!(planner.tick(Some(&source(&["a"])), now, &mut sequence).is_some());
        assert!(planner.answer(1, answer()));
        // Three changes inside the pause.
        for (step, names) in [&["a", "b"][..], &["a", "b", "c"], &["b", "c"]].iter().enumerate() {
            let at = now + Duration::from_millis(100 * (step as u64 + 1));
            assert!(planner.tick(Some(&source(names)), at, &mut sequence).is_none());
        }
        let last = source(&["b", "c"]);
        let early = now + Duration::from_millis(300) + DEBOUNCE - Duration::from_millis(1);
        assert!(planner.tick(Some(&last), early, &mut sequence).is_none());
        let due = now + Duration::from_millis(300) + DEBOUNCE;
        let (_, request) = planner.tick(Some(&last), due, &mut sequence).expect("asked once");
        match request {
            Request::ContainersBackupPlan { job: None, source: Some(sent) } => {
                assert_eq!(Subject::Containers(*sent), last);
            }
            other => panic!("asked {other:?}"),
        }
        assert_eq!(sequence, 2);
    }

    #[test]
    fn an_answer_to_a_question_that_was_replaced_is_not_shown() {
        let mut planner = Planner::default();
        let mut sequence = 0;
        let now = Instant::now();
        let a = source(&["a"]);
        let b = source(&["b"]);
        planner.tick(Some(&a), now, &mut sequence);
        planner.tick(Some(&b), now, &mut sequence);
        planner.tick(Some(&b), now + DEBOUNCE, &mut sequence);
        assert_eq!(sequence, 2);
        assert!(!planner.answer(1, answer()), "the first question's answer is stale");
        assert!(matches!(planner.view(Some(&b)), PlanView::Asking));
        assert!(planner.answer(2, answer()));
        assert!(matches!(planner.view(Some(&b)), PlanView::Failed(_)));
        assert!(matches!(planner.view(Some(&a)), PlanView::Asking));
    }

    #[test]
    fn nothing_chosen_is_nothing_to_ask_about() {
        let mut planner = Planner::default();
        let mut sequence = 0;
        let empty = source(&[]);
        assert!(planner.tick(Some(&empty), Instant::now(), &mut sequence).is_none());
        assert!(matches!(planner.view(Some(&empty)), PlanView::Nothing));
        assert!(planner.wake_in(Instant::now()).is_none());
    }

    #[test]
    fn a_planner_with_its_answer_wakes_nothing() {
        let mut planner = Planner::default();
        let mut sequence = 0;
        let now = Instant::now();
        let a = source(&["a"]);
        planner.tick(Some(&a), now, &mut sequence);
        assert!(planner.wake_in(now).is_some(), "a question is out");
        planner.answer(1, answer());
        planner.tick(Some(&a), now, &mut sequence);
        assert!(planner.wake_in(now).is_none());
    }

    fn event(kind: &str, name: &str, run: Uuid) -> Event {
        Event::info(kind, format!("{kind} {name}")).with_run(run).with_field("name", name)
    }

    /// Newest first, as the window keeps them.
    fn newest_first(mut events: Vec<Event>) -> Vec<Event> {
        events.reverse();
        events
    }

    #[test]
    fn a_run_is_down_by_what_it_stopped_less_what_it_started_again() {
        let run = Uuid::from_u128(7);
        let other = Uuid::from_u128(8);
        let events = newest_first(vec![
            Event::info("job.phase", "x: Looking.").with_run(run).with_field("phase", "preflight"),
            event("containers.stopped_for_backup", "db", run),
            event("containers.paused_for_backup", "web", run),
            event("containers.stopped_for_backup", "elsewhere", other),
            Event::info("job.phase", "x: Copying.").with_run(run).with_field("phase", "volumes"),
            event("containers.resumed", "db", run),
        ]);
        let story = story(&events, run);
        assert_eq!(story.phase, say::phase("volumes"));
        assert_eq!(story.down, vec!["web".to_string()]);
        assert!(!story.wsl);
    }

    #[test]
    fn a_phase_the_window_does_not_know_is_not_given_words() {
        let run = Uuid::from_u128(7);
        let events =
            vec![Event::info("job.phase", "x").with_run(run).with_field("phase", "teleport")];
        assert_eq!(story(&events, run).phase, None);
    }

    #[test]
    fn left_stopped_stands_until_the_same_thing_is_started_again() {
        let run = Uuid::from_u128(7);
        let left = event("containers.left_stopped", "db", run);
        let id = left.id;
        let mut events = vec![left, event("wsl.left_stopped", "Ubuntu", run)];
        let found = stranded(&newest_first(events.clone()));
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].event, id);
        assert!(found[1].wsl);
        // A distribution of the same name coming back is not the container.
        events.push(event("wsl.resumed", "db", run));
        assert_eq!(stranded(&newest_first(events.clone())).len(), 2);
        events.push(event("containers.resumed", "db", run));
        let found = stranded(&newest_first(events));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Ubuntu");
    }

    #[test]
    fn a_plain_folder_cannot_hold_these_backups() {
        let destinations = crate::gui::fixtures::destinations();
        let mirror = destinations
            .iter()
            .find(|d| d.id == crate::gui::fixtures::DEST_MIRROR)
            .expect("the fixture's plain copy");
        assert_eq!(destination_refused(mirror), Some(say::PLAIN_REFUSED));
        let local = destinations
            .iter()
            .find(|d| d.id == crate::gui::fixtures::DEST_LOCAL)
            .expect("the fixture's repository");
        assert_eq!(destination_refused(local), None);
    }
}
