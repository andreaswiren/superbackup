//! Putting a containers or WSL backup back, from the window: the page a
//! `Restore…` on a row of Containers › Snapshots or WSL › Snapshots opens
//! (`SECTIONS_SPEC.md` §8 and §9.4, frames S9 and S12), and what follows a
//! press of its button.
//!
//! # What a restore would do is the daemon's answer
//!
//! The page holds choices and nothing else: which snapshot, which of the
//! ways to put it back, and the few values that go with that way. What
//! would be created, removed, started, checked and refused is asked of the
//! background service (`containers.restore_plan`, `wsl.restore_plan`) and
//! drawn as it answered — its rows, its sentences, its order. The window
//! works none of it out, and a check or a step whose code it has never
//! heard of is drawn like any other.
//!
//! The question is asked when the page opens and 400 ms after a choice that
//! changes it, and at no other time: a page left alone sends nothing. An
//! answer is kept with the choices it is about ([`Planner`]), so a plan is
//! never drawn — and never acted on — beside choices it was not made for.
//!
//! # Consent is for exactly what is on screen
//!
//! A plan that removes something lists it (`replaces`), and the button
//! stays shut until a name has been typed under that list. The request
//! then carries the keys of the rows that were on screen when it was
//! pressed. Whatever is typed is thrown away the moment the list on screen
//! is another one — a new plan, or none while one is being asked for — so
//! what was confirmed is never an older list.
//!
//! # A run is its events
//!
//! `containers.restore` and `wsl.restore` answer with a run id and nothing
//! more. The steps, the bytes, the warnings, the result and what a failure
//! left behind all arrive as events and progress carrying that id. A
//! restore is not one of the service's active runs and has no row in the
//! run history.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::{Align, Align2, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use superbackup_core::containers::restore::{
    ExtractedReply, KeptCopy, Left, PlanCheck, PlanItem, ReplaceRow, RestoreChoice, RestoreStepRow,
    Restored, ThingRow,
};
use superbackup_core::containers::wsl_restore::{WslRestoreChoice, WslRestored};
use superbackup_core::ipc::protocol::{
    ContainerRestoreOptions, ContainerRestorePlanReply, ErrorPayload, Reply, Request, SnapshotInfo,
    StartedReply, WslRestoreOptions, WslRestorePlanReply,
};
use superbackup_core::model::JobContent;
use superbackup_core::state::{Event, Progress, Severity};
use uuid::Uuid;

use super::backup::{plan_line, tag, DEBOUNCE};
use super::engines::{notice, Notice};
use crate::gui::app::App;
use crate::gui::copy_sections as words;
use crate::gui::daemon::Intent;
use crate::gui::data::{Action, Gate};
use crate::gui::format;
use crate::gui::icons::Icon;
use crate::gui::modals::{Modal, UnlockState};
use crate::gui::nav::{ContainersPage, Route, WslPage};
use crate::gui::theme::{self, radius, space, Tokens, Type};
use crate::gui::widgets::{self, Button};

use words::restore as say;

// ---------------------------------------------------------------------------
// The plan: asked for what is shown, and only then
// ---------------------------------------------------------------------------

/// What a plan is asked about: everything a restore request carries but
/// the consent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    Containers {
        job: Option<String>,
        destination: Option<String>,
        snapshot: Option<String>,
        engine: Option<String>,
        only: Option<Vec<String>>,
        options: ContainerRestoreOptions,
    },
    Wsl {
        job: Option<String>,
        destination: Option<String>,
        snapshot: Option<String>,
        distro: Option<String>,
        options: WslRestoreOptions,
    },
}

impl Subject {
    /// Why there is nothing to ask about yet, when there is not: a choice
    /// that needs a value the page does not have. The daemon would refuse
    /// each of these as a mistake, and none is one.
    pub fn missing(&self) -> Option<Missing> {
        match self {
            Subject::Containers { only, options, .. } => {
                if only.as_ref().is_some_and(Vec::is_empty) {
                    Some(Missing::Container)
                } else if options.choice == RestoreChoice::Extract && options.target.is_none() {
                    Some(Missing::Folder)
                } else {
                    None
                }
            }
            Subject::Wsl { options, .. } => (options.choice == WslRestoreChoice::SaveExport
                && options.target.is_none())
            .then_some(Missing::File),
        }
    }

    pub fn askable(&self) -> bool {
        self.missing().is_none()
    }

    fn plan_request(&self) -> Request {
        match self.clone() {
            Subject::Containers { job, destination, snapshot, engine, only, options } => {
                Request::ContainersRestorePlan {
                    job,
                    destination,
                    snapshot,
                    engine,
                    only,
                    options: Some(Box::new(options)),
                }
            }
            Subject::Wsl { job, destination, snapshot, distro, options } => {
                Request::WslRestorePlan {
                    job,
                    destination,
                    snapshot,
                    distro,
                    options: Some(Box::new(options)),
                }
            }
        }
    }

    /// The restore itself: the same choices the plan was asked about, and
    /// the keys of what the person agreed to have removed.
    fn restore_request(&self, replaces: Vec<String>) -> Request {
        let replaces = (!replaces.is_empty()).then_some(replaces);
        match self.clone() {
            Subject::Containers { job, destination, snapshot, engine, only, options } => {
                Request::ContainersRestore {
                    job,
                    destination,
                    snapshot,
                    engine,
                    only,
                    options: Some(Box::new(options)),
                    replaces,
                }
            }
            Subject::Wsl { job, destination, snapshot, distro, options } => Request::WslRestore {
                job,
                destination,
                snapshot,
                distro,
                options: Some(Box::new(options)),
                replaces,
            },
        }
    }
}

/// The value a choice needs before there is anything to ask about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    /// Every container of the snapshot is unticked.
    Container,
    /// Extracting, and no folder is given.
    Folder,
    /// Saving the export, and no file is given.
    File,
}

/// What the daemon said a restore would do.
#[derive(Debug, Clone)]
pub enum Answer {
    Containers(Box<ContainerRestorePlanReply>),
    Wsl(Box<WslRestorePlanReply>),
}

impl Answer {
    pub fn refusal(&self) -> Option<&str> {
        match self {
            Answer::Containers(plan) => plan.refusal.as_deref(),
            Answer::Wsl(plan) => plan.refusal.as_deref(),
        }
    }

    /// What the restore would remove, as the daemon listed it.
    pub fn replaces(&self) -> &[ReplaceRow] {
        match self {
            Answer::Containers(plan) => &plan.replaces,
            Answer::Wsl(plan) => &plan.replaces,
        }
    }

    /// Where the daemon would put a copy of what a restore removes, as the
    /// sentence the red card says it in. `None` when it keeps none.
    ///
    /// For volumes it is the folder and not the files: a plan names each
    /// file with the time the plan was made, and the run writes its own.
    pub fn safety_copy(&self) -> Option<String> {
        match self {
            Answer::Containers(plan) => {
                let first = plan.safety_copies.first()?;
                let folder = std::path::Path::new(&first.file).parent()?;
                Some(say::volume_copies(&shown(&folder.display().to_string())))
            }
            Answer::Wsl(plan) => {
                plan.safety_copy.as_deref().map(|path| say::safety_copy(&shown(path)))
            }
        }
    }

    fn keys(&self) -> Vec<String> {
        self.replaces().iter().map(|row| row.key.clone()).collect()
    }

    /// What has to be typed before a restore that removes something is
    /// sent: the name of the one container, or the one thing, it removes,
    /// or the distribution's — and a fixed word when no one name stands
    /// for the list. `None` when nothing is removed.
    pub fn confirm_word(&self) -> Option<String> {
        if self.replaces().is_empty() {
            return None;
        }
        let name = match self {
            Answer::Wsl(plan) => plan.name.clone(),
            Answer::Containers(plan) => {
                let gone: Vec<&PlanItem> = plan.items.iter().filter(|i| i.sign == "-").collect();
                let containers: Vec<&&PlanItem> =
                    gone.iter().filter(|i| i.kind == "container").collect();
                match (containers.as_slice(), gone.as_slice()) {
                    ([one], _) => one.name.clone(),
                    (_, [one]) => one.name.clone(),
                    _ => String::new(),
                }
            }
        };
        // A name nobody could type is not asked for.
        let typable = !name.is_empty()
            && name.chars().count() <= 64
            && name.chars().all(|c| !c.is_control() && !c.is_whitespace());
        Some(if typable { name } else { say::CONFIRM_WORD.to_string() })
    }
}

/// What there is to draw of a plan.
#[derive(Debug, Clone, Copy)]
pub enum PlanView<'a> {
    /// A value is missing, so there is nothing to ask about.
    Nothing,
    /// The answer on hand is about something else, or there is none yet.
    Asking,
    Is(&'a Answer),
    /// The daemon could not say. The words are its own.
    Failed(&'a str),
}

/// One plan, kept true to what is on screen. The same shape as the backup
/// sheet's planner: the answer is held with the choices it is about.
#[derive(Debug, Default)]
pub struct Planner {
    shown: Option<(Subject, Result<Answer, String>)>,
    asked: Option<(u64, Subject)>,
    seen: Option<Subject>,
    due: Option<Instant>,
}

impl Planner {
    /// Once a frame, with what is on screen: the question to send now, if
    /// one is owed.
    pub fn tick(
        &mut self,
        current: Option<&Subject>,
        now: Instant,
        sequence: &mut u64,
    ) -> Option<(u64, Request)> {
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
        Some((*sequence, current.plan_request()))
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
// The choices
// ---------------------------------------------------------------------------

/// The choices of a containers restore (S9), as they are on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainersForm {
    pub choice: RestoreChoice,
    /// The containers the snapshot says it holds, and whether each is part
    /// of this restore. Empty when the snapshot does not say, or names
    /// only one: then there is nothing to pick.
    pub held: Vec<(String, bool)>,
    pub container_suffix: String,
    pub volume_suffix: String,
    pub start: bool,
    pub pull: bool,
    pub replace_volumes: bool,
    /// Whether each volume that is deleted is copied to a file first.
    pub safety_copy: bool,
    /// The ports to publish elsewhere, as typed: the snapshot's, and the
    /// one to use instead.
    pub ports: Vec<(String, String)>,
    pub target: String,
    /// The address of the engine to restore onto. `None` is the one the
    /// backup was taken on.
    pub engine: Option<String>,
}

impl Default for ContainersForm {
    fn default() -> Self {
        let options = ContainerRestoreOptions::default();
        ContainersForm {
            choice: options.choice,
            held: Vec::new(),
            container_suffix: options.container_suffix,
            volume_suffix: options.volume_suffix,
            start: options.start,
            pull: options.pull,
            replace_volumes: options.replace_volumes,
            safety_copy: options.safety_copy,
            ports: Vec::new(),
            target: String::new(),
            engine: None,
        }
    }
}

fn port(text: &str) -> Option<u16> {
    text.trim().parse().ok()
}

impl ContainersForm {
    /// Whether this choice makes containers, and so has a use for the
    /// things that are about containers: starting them, and their ports.
    fn makes_containers(&self) -> bool {
        matches!(self.choice, RestoreChoice::AsNew | RestoreChoice::Replace)
    }

    fn shows_volume_suffix(&self) -> bool {
        self.choice == RestoreChoice::AsNew
            || (self.choice == RestoreChoice::VolumesOnly && !self.replace_volumes)
    }

    /// Whether this choice deletes volumes that exist, and so has a use
    /// for keeping a copy of them.
    fn deletes_volumes(&self) -> bool {
        self.choice == RestoreChoice::Replace
            || (self.choice == RestoreChoice::VolumesOnly && self.replace_volumes)
    }

    fn shows_pull(&self) -> bool {
        matches!(
            self.choice,
            RestoreChoice::AsNew | RestoreChoice::Replace | RestoreChoice::ImagesOnly
        )
    }

    /// The rows of the port editor that are two ports.
    fn port_moves(&self) -> BTreeMap<u16, u16> {
        self.ports.iter().filter_map(|(from, to)| Some((port(from)?, port(to)?))).collect()
    }

    /// Whether a row has something typed in it that is not a port.
    fn ports_unreadable(&self) -> bool {
        self.ports.iter().any(|(from, to)| {
            let blank = from.trim().is_empty() && to.trim().is_empty();
            !blank && (port(from).is_none() || port(to).is_none())
        })
    }

    /// The options a request carries. A value whose control is not on
    /// screen for this choice is sent as its default, so nothing hidden
    /// is ever what a restore is refused for.
    pub fn options(&self) -> ContainerRestoreOptions {
        let default = ContainerRestoreOptions::default();
        ContainerRestoreOptions {
            choice: self.choice,
            container_suffix: if self.choice == RestoreChoice::AsNew {
                self.container_suffix.trim().to_string()
            } else {
                default.container_suffix.clone()
            },
            volume_suffix: if self.shows_volume_suffix() {
                self.volume_suffix.trim().to_string()
            } else {
                default.volume_suffix.clone()
            },
            start: self.makes_containers() && self.start,
            ports: if self.makes_containers() { self.port_moves() } else { BTreeMap::new() },
            replace_volumes: self.choice == RestoreChoice::VolumesOnly && self.replace_volumes,
            pull: self.shows_pull() && self.pull,
            safety_copy: if self.deletes_volumes() {
                self.safety_copy
            } else {
                default.safety_copy
            },
            target: (self.choice == RestoreChoice::Extract)
                .then(|| self.target.trim())
                .filter(|target| !target.is_empty())
                .map(PathBuf::from),
        }
    }

    /// The containers to restore, when not all of them.
    pub fn only(&self) -> Option<Vec<String>> {
        if self.held.iter().all(|(_, on)| *on) {
            return None;
        }
        Some(self.held.iter().filter(|(_, on)| *on).map(|(name, _)| name.clone()).collect())
    }

    /// Read which containers a snapshot holds from the tag its run wrote.
    /// A list that was cut short to fit the tag is not offered: unticking
    /// one of the names it shows would leave out the ones it does not.
    fn hold(&mut self, snapshot: Option<&SnapshotInfo>) {
        let names: Vec<String> = snapshot
            .and_then(|snapshot| tag(snapshot, "superbackup-containers"))
            .filter(|names| !names.ends_with(')'))
            .map(|names| names.split(',').map(str::to_string).collect())
            .unwrap_or_default();
        if names.len() < 2 {
            self.held.clear();
            return;
        }
        let before = std::mem::take(&mut self.held);
        self.held = names
            .into_iter()
            .map(|name| {
                let on = before.iter().find(|(n, _)| *n == name).is_none_or(|(_, on)| *on);
                (name, on)
            })
            .collect();
    }
}

/// The choices of a distribution's restore (S12), as they are on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DistroForm {
    pub choice: WslRestoreChoice,
    pub name: String,
    pub location: String,
    pub default_user: bool,
    pub start: bool,
    pub safety_copy: bool,
    pub target: String,
}

impl Default for DistroForm {
    fn default() -> Self {
        let options = WslRestoreOptions::default();
        DistroForm {
            choice: options.choice,
            name: String::new(),
            location: String::new(),
            default_user: options.default_user,
            start: options.start,
            safety_copy: options.safety_copy,
            target: String::new(),
        }
    }
}

impl DistroForm {
    fn imports(&self) -> bool {
        self.choice != WslRestoreChoice::SaveExport
    }

    /// The options a request carries. The name is sent as it was typed:
    /// whether it is one a distribution can have, and whether it is
    /// taken, is the plan's to say.
    #[allow(clippy::needless_update)]
    pub fn options(&self) -> WslRestoreOptions {
        let default = WslRestoreOptions::default();
        let typed = |text: &str| Some(text.trim()).filter(|t| !t.is_empty()).map(str::to_string);
        WslRestoreOptions {
            choice: self.choice,
            name: typed(&self.name).filter(|_| self.imports()),
            location: typed(&self.location).filter(|_| self.imports()).map(PathBuf::from),
            default_user: if self.imports() { self.default_user } else { default.default_user },
            start: self.imports() && self.start,
            safety_copy: if self.choice == WslRestoreChoice::Replace {
                self.safety_copy
            } else {
                default.safety_copy
            },
            target: typed(&self.target).filter(|_| !self.imports()).map(PathBuf::from),
            ..default
        }
    }
}

/// What a check's way out does on this page: the control it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Apply {
    Choice(RestoreChoice),
    WslChoice(WslRestoreChoice),
    Start(bool),
    Pull(bool),
    ReplaceVolumes(bool),
    DefaultUser(bool),
    SafetyCopy(bool),
    /// Open a row of the port editor and put the cursor in it.
    Ports,
    /// Put the cursor in the name field.
    Name,
}

/// A field the next frame should give the keyboard to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Name,
    Port(usize),
}

// ---------------------------------------------------------------------------
// A run
// ---------------------------------------------------------------------------

/// One restore that was started: everything the daemon has said under its
/// run id, in the order it said it.
#[derive(Debug, Clone)]
pub struct Run {
    pub run_id: Uuid,
    pub events: Vec<Event>,
    /// The last byte count, and what it was a count of.
    pub progress: Option<Progress>,
    pub stop_asked: bool,
    /// Its end has been said: on its page, or in a toast when the page
    /// was not in front.
    told: bool,
}

/// How a run ended. The event is the daemon's last word on it.
#[derive(Debug, Clone, Copy)]
pub enum Ended<'a> {
    Finished(&'a Event),
    Failed(&'a Event),
}

impl Run {
    pub fn new(run_id: Uuid) -> Run {
        Run { run_id, events: Vec::new(), progress: None, stop_asked: false, told: false }
    }

    /// Keep an event if it is this run's and is not already kept.
    pub fn take(&mut self, event: &Event) -> bool {
        if event.run_id != Some(self.run_id) || self.events.iter().any(|e| e.id == event.id) {
            return false;
        }
        self.events.push(event.clone());
        true
    }

    fn last(&self, kind: &str) -> Option<&Event> {
        self.events.iter().rev().find(|event| event.kind == kind)
    }

    pub fn ended(&self) -> Option<Ended<'_>> {
        if let Some(event) = self.last("restore.failed") {
            return Some(Ended::Failed(event));
        }
        self.last("restore.finished").map(Ended::Finished)
    }

    pub fn live(&self) -> bool {
        self.ended().is_none()
    }

    /// The step it is at: the phase's name, and the daemon's line about it.
    pub fn phase(&self) -> Option<(&str, &str)> {
        let event = self.last("restore.phase")?;
        Some((event.fields.get("phase")?.as_str()?, event.message.as_str()))
    }

    fn field<T: serde::de::DeserializeOwned>(&self, kind: &str, field: &str) -> Option<T> {
        let value = self.last(kind)?.fields.get(field)?;
        serde_json::from_value(value.clone()).ok()
    }

    /// What a containers restore onto an engine did.
    pub fn restored(&self) -> Option<Restored> {
        self.field("containers.restored", "result")
    }

    /// What a containers restore into a folder wrote.
    pub fn extracted(&self) -> Option<ExtractedReply> {
        self.field("containers.restored", "extracted")
    }

    pub fn wsl_restored(&self) -> Option<WslRestored> {
        self.field("wsl.restored", "result")
    }

    /// What a restore that did not finish left behind.
    pub fn left(&self) -> Option<Left> {
        self.field("restore.failed", "left")
    }

    /// Whether it ended because it was told to stop.
    pub fn cancelled(&self) -> bool {
        self.last("restore.failed")
            .and_then(|event| event.fields.get("cancelled"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    /// The sentence the daemon wrote when the restore was done.
    fn sentence(&self) -> Option<&str> {
        self.last("containers.restored")
            .or_else(|| self.last("wsl.restored"))
            .map(|event| event.message.as_str())
    }

    fn warnings(&self) -> Vec<&str> {
        self.events
            .iter()
            .filter(|event| event.kind == "restore.warning")
            .map(|event| event.message.as_str())
            .collect()
    }
}

/// A phase of a restore, in plain words. `None` for one this window has
/// not heard of: the daemon's own line is shown for it.
pub fn phase_words(phase: &str) -> Option<&'static str> {
    Some(match phase {
        "stage" => say::PHASE_STAGE,
        "images" => say::PHASE_IMAGES,
        "networks" => say::PHASE_NETWORKS,
        "volumes" => say::PHASE_VOLUMES,
        "containers" => say::PHASE_CONTAINERS,
        "start" => say::PHASE_START,
        "import" => say::PHASE_IMPORT,
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// The page's state
// ---------------------------------------------------------------------------

/// One restore being set up, running, or over.
#[derive(Debug)]
pub struct Open {
    pub wsl: bool,
    pub job: Uuid,
    /// The job's snapshots, newest first: what there is to choose from.
    /// Empty when the page was opened for a job and not for a snapshot.
    pub timeline: Vec<SnapshotInfo>,
    /// Which of them is restored. `None` is the job's newest, wherever
    /// the daemon finds it.
    pub picked: Option<usize>,
    pub containers: ContainersForm,
    pub distro: DistroForm,
    pub plan: Planner,
    /// What has been typed to confirm what is removed.
    pub typed: String,
    /// The keys of the list `typed` was typed under.
    typed_for: Vec<String>,
    /// The restore was sent and has not been answered.
    pub sending: bool,
    /// The restore was sent and the passphrase is being asked for.
    pub confirming: bool,
    /// Why the daemon would not start it, in its words.
    pub error: Option<String>,
    pub run: Option<Run>,
    focus: Option<Focus>,
}

impl Open {
    /// A page for one of a job's snapshots.
    pub fn new(wsl: bool, job: Uuid, timeline: Vec<SnapshotInfo>, picked: Option<usize>) -> Open {
        let mut open = Open {
            wsl,
            job,
            timeline,
            picked,
            containers: ContainersForm::default(),
            distro: DistroForm::default(),
            plan: Planner::default(),
            typed: String::new(),
            typed_for: Vec::new(),
            sending: false,
            confirming: false,
            error: None,
            run: None,
            focus: None,
        };
        open.pick(picked);
        open
    }

    fn snapshot(&self) -> Option<&SnapshotInfo> {
        self.picked.and_then(|index| self.timeline.get(index))
    }

    /// Choose another of the job's snapshots.
    pub fn pick(&mut self, index: Option<usize>) {
        self.picked = index.filter(|index| *index < self.timeline.len());
        if !self.wsl {
            let snapshot = self.snapshot().cloned();
            self.containers.hold(snapshot.as_ref());
        }
    }

    /// Everything a request carries, as it stands on screen.
    pub fn subject(&self) -> Subject {
        let job = Some(self.job.to_string());
        let (destination, snapshot) = match self.snapshot() {
            Some(row) => (Some(row.destination_id.to_string()), Some(row.id.clone())),
            None => (None, None),
        };
        if self.wsl {
            Subject::Wsl {
                job,
                destination,
                snapshot,
                distro: None,
                options: self.distro.options(),
            }
        } else {
            let options = self.containers.options();
            // Extracting needs no engine, and names none.
            let engine =
                self.containers.engine.clone().filter(|_| options.choice != RestoreChoice::Extract);
            Subject::Containers {
                job,
                destination,
                snapshot,
                engine,
                only: self.containers.only(),
                options,
            }
        }
    }

    /// The plan for exactly what is on screen, when there is one.
    pub fn planned(&self) -> Option<&Answer> {
        match self.plan.view(Some(&self.subject())) {
            PlanView::Is(answer) => Some(answer),
            _ => None,
        }
    }

    /// The control a check's way out names, when this page has it and
    /// using it would change something. `None` leaves the way out as
    /// words: a button that did nothing would be a lie.
    pub fn control_for(&self, option: &str) -> Option<Apply> {
        let (name, value) = option.split_once('=').unwrap_or((option, ""));
        let flag = || match value {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        };
        if self.wsl {
            let form = &self.distro;
            match name {
                "choice" => [
                    WslRestoreChoice::AsNew,
                    WslRestoreChoice::Replace,
                    WslRestoreChoice::SaveExport,
                ]
                .into_iter()
                .find(|choice| choice.as_str() == value && *choice != form.choice)
                .map(Apply::WslChoice),
                "name" if form.imports() && value.is_empty() => Some(Apply::Name),
                "start" if form.imports() => {
                    flag().filter(|on| *on != form.start).map(Apply::Start)
                }
                "default_user" if form.imports() => {
                    flag().filter(|on| *on != form.default_user).map(Apply::DefaultUser)
                }
                "safety_copy" if form.choice == WslRestoreChoice::Replace => {
                    flag().filter(|on| *on != form.safety_copy).map(Apply::SafetyCopy)
                }
                _ => None,
            }
        } else {
            let form = &self.containers;
            match name {
                "choice" => [
                    RestoreChoice::AsNew,
                    RestoreChoice::Replace,
                    RestoreChoice::VolumesOnly,
                    RestoreChoice::ImagesOnly,
                    RestoreChoice::Extract,
                ]
                .into_iter()
                .find(|choice| choice.as_str() == value && *choice != form.choice)
                .map(Apply::Choice),
                "start" if form.makes_containers() => {
                    flag().filter(|on| *on != form.start).map(Apply::Start)
                }
                "pull" if form.shows_pull() => {
                    flag().filter(|on| *on != form.pull).map(Apply::Pull)
                }
                "replace_volumes" if form.choice == RestoreChoice::VolumesOnly => {
                    flag().filter(|on| *on != form.replace_volumes).map(Apply::ReplaceVolumes)
                }
                "ports" if form.makes_containers() && value.is_empty() => Some(Apply::Ports),
                "safety_copy" if form.deletes_volumes() => {
                    flag().filter(|on| *on != form.safety_copy).map(Apply::SafetyCopy)
                }
                _ => None,
            }
        }
    }

    pub fn apply(&mut self, apply: Apply) {
        match apply {
            Apply::Choice(choice) => self.containers.choice = choice,
            Apply::WslChoice(choice) => self.distro.choice = choice,
            Apply::Start(on) if self.wsl => self.distro.start = on,
            Apply::Start(on) => self.containers.start = on,
            Apply::Pull(on) => self.containers.pull = on,
            Apply::ReplaceVolumes(on) => self.containers.replace_volumes = on,
            Apply::DefaultUser(on) => self.distro.default_user = on,
            Apply::SafetyCopy(on) if self.wsl => self.distro.safety_copy = on,
            Apply::SafetyCopy(on) => self.containers.safety_copy = on,
            Apply::Ports => {
                let ports = &mut self.containers.ports;
                let blank = ports.iter().position(|(from, to)| from.is_empty() && to.is_empty());
                let index = blank.unwrap_or_else(|| {
                    ports.push((String::new(), String::new()));
                    ports.len() - 1
                });
                self.focus = Some(Focus::Port(index));
            }
            Apply::Name => self.focus = Some(Focus::Name),
        }
    }

    /// Whether this restore, as chosen, is one that removes things.
    fn destructive(&self) -> bool {
        if self.wsl {
            self.distro.choice == WslRestoreChoice::Replace
        } else {
            self.containers.options().replaces_existing()
        }
    }

    fn effect(&self) -> &'static str {
        if self.wsl {
            return match self.distro.choice {
                WslRestoreChoice::AsNew => say::EFFECT_WSL_AS_NEW,
                WslRestoreChoice::Replace => say::EFFECT_WSL_REPLACE,
                WslRestoreChoice::SaveExport => say::EFFECT_WSL_SAVE,
            };
        }
        match self.containers.choice {
            RestoreChoice::AsNew => say::EFFECT_AS_NEW,
            RestoreChoice::Replace => say::EFFECT_REPLACE,
            RestoreChoice::VolumesOnly if self.containers.replace_volumes => {
                say::EFFECT_VOLUMES_OVER
            }
            RestoreChoice::VolumesOnly => say::EFFECT_VOLUMES,
            RestoreChoice::ImagesOnly => say::EFFECT_IMAGES,
            RestoreChoice::Extract => say::EFFECT_EXTRACT,
        }
    }

    /// The primary button, named after what is chosen.
    pub fn verb(&self) -> &'static str {
        if self.wsl {
            return match self.distro.choice {
                WslRestoreChoice::AsNew => say::GO_WSL_AS_NEW,
                WslRestoreChoice::Replace => say::GO_WSL_REPLACE,
                WslRestoreChoice::SaveExport => say::GO_WSL_SAVE,
            };
        }
        match self.containers.choice {
            RestoreChoice::AsNew => say::GO_AS_NEW,
            RestoreChoice::Replace => say::GO_REPLACE,
            RestoreChoice::VolumesOnly if self.containers.replace_volumes => say::GO_VOLUMES_OVER,
            RestoreChoice::VolumesOnly => say::GO_VOLUMES,
            RestoreChoice::ImagesOnly => say::GO_IMAGES,
            RestoreChoice::Extract => say::GO_EXTRACT,
        }
    }
}

/// What this module remembers between frames.
#[derive(Debug, Default)]
pub struct State {
    pub open: Option<Open>,
    /// Counts the plans asked for, so an answer can be told from a stale one.
    pub sequence: u64,
}

impl State {
    /// A spinner is turning: a restore is being sent, or is running.
    pub fn busy(&self) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| open.sending || open.run.as_ref().is_some_and(Run::live))
    }
}

/// The id of the field the name of what is removed is typed into, so the
/// keyboard — and a test — can find it.
pub fn consent_id() -> egui::Id {
    egui::Id::new("engine-restore-consent")
}

/// The id of a distribution's name field.
pub fn name_id() -> egui::Id {
    egui::Id::new("engine-restore-name")
}

fn port_id(index: usize, to: bool) -> egui::Id {
    egui::Id::new(("engine-restore-port", index, to))
}

// ---------------------------------------------------------------------------
// Opening, asking, sending
// ---------------------------------------------------------------------------

/// What was pressed on the page this frame.
#[derive(Default)]
struct Pressed {
    cancel: bool,
    start: bool,
    unlock: bool,
    again: bool,
    apply: Option<Apply>,
    stop: bool,
    close: bool,
    rerun: bool,
    to_snapshots: bool,
}

impl App {
    fn restore_route(wsl: bool) -> Route {
        if wsl {
            Route::WslRestore
        } else {
            Route::ContainerRestore
        }
    }

    fn snapshots_route(wsl: bool) -> Route {
        if wsl {
            Route::Wsl(WslPage::Snapshots)
        } else {
            Route::Containers(ContainersPage::Snapshots)
        }
    }

    /// `Restore…` on a row of a Snapshots page: open the page for that
    /// snapshot, with the job's other snapshots beside it to choose from.
    pub fn open_engine_restore(&mut self, snapshot: &SnapshotInfo) {
        // A restore that is running is the one to look at. A second page
        // would lose the first one's run.
        if let Some(open) = &self.screens.engine_restore.open {
            if open.sending || open.confirming || open.run.as_ref().is_some_and(Run::live) {
                let route = App::restore_route(open.wsl);
                self.go(route);
                return;
            }
        }
        let job = snapshot.job_id.and_then(|id| self.data.job(&id));
        let Some(job) = job else {
            self.toasts.warning(say::NO_JOB);
            return;
        };
        let wsl = job.content == JobContent::Wsl;
        let job = job.id;
        let timeline: Vec<SnapshotInfo> = self
            .screens
            .backup
            .snapshots
            .rows
            .iter()
            .filter(|row| row.job_id == Some(job))
            .cloned()
            .collect();
        let picked = timeline
            .iter()
            .position(|row| row.id == snapshot.id && row.destination_id == snapshot.destination_id);
        let (timeline, picked) = match picked {
            Some(picked) => (timeline, Some(picked)),
            // Not in the list that is on hand: the page is about this one.
            None => (vec![snapshot.clone()], Some(0)),
        };
        self.screens.engine_restore.open = Some(Open::new(wsl, job, timeline, picked));
        self.go(App::restore_route(wsl));
    }

    /// The page's title in the header: the job, and which snapshot.
    pub(crate) fn engine_restore_title(&self, wsl: bool) -> String {
        let fallback = if wsl { say::TITLE_WSL } else { say::TITLE_CONTAINERS };
        let Some(open) = self.screens.engine_restore.open.as_ref().filter(|o| o.wsl == wsl) else {
            return fallback.to_string();
        };
        let job = self.data.job_name(&open.job);
        match open.snapshot() {
            Some(snapshot) => say::title(&job, &format::absolute(snapshot.created_at)),
            None => say::title_newest(&job),
        }
    }

    fn restore_page(&self) -> Option<bool> {
        match self.nav.current() {
            Route::ContainerRestore => Some(false),
            Route::WslRestore => Some(true),
            _ => None,
        }
    }

    /// Once a frame: ask for the plan that is owed, forget a confirmation
    /// that is about another list, and gather what a run has said.
    pub(crate) fn restore_tick(&mut self) {
        let now = Instant::now();
        let page = self.restore_page();
        let allowed = self.data.gate(Action::Restore).allowed();
        let prompted = matches!(
            self.blocked_request(),
            Some(Request::ContainersRestore { .. } | Request::WslRestore { .. })
        );
        let state = &mut self.screens.engine_restore;
        let Some(open) = &mut state.open else { return };

        // The passphrase prompt was closed without the restore being sent.
        if open.confirming && !prompted {
            open.confirming = false;
        }

        // A plan is asked for the page that is in front, with the vault
        // open and the service there, and for nothing that is running.
        let in_front = page == Some(open.wsl) && allowed && open.run.is_none();
        let subject = in_front.then(|| open.subject());
        let ask = open.plan.tick(subject.as_ref(), now, &mut state.sequence);

        // What was typed was typed under one list of things to remove.
        let keys = open.planned().map(Answer::keys).unwrap_or_default();
        if keys != open.typed_for {
            open.typed.clear();
            open.typed_for = keys;
        }

        let mut ended = None;
        if let Some(run) = &mut open.run {
            if run.live() {
                // Oldest first. The list is also what a reconnect brings
                // back, so a line that was missed on the stream is found.
                for event in self.data.events.iter().rev() {
                    run.take(event);
                }
                run.events.sort_by_key(|event| event.at);
            }
            if !run.live() && !run.told {
                run.told = true;
                if page != Some(open.wsl) {
                    ended = Some((open.job, matches!(run.ended(), Some(Ended::Failed(_)))));
                }
            }
        }

        if let Some((sequence, request)) = ask {
            self.ask(Intent::RestorePlan(sequence), request);
        }
        if let Some((job, failed)) = ended {
            let job = self.data.job_name(&job);
            if failed {
                let reason = self
                    .screens
                    .engine_restore
                    .open
                    .as_ref()
                    .and_then(|open| open.run.as_ref())
                    .and_then(|run| run.last("restore.failed"))
                    .map(|event| event.message.clone())
                    .unwrap_or_default();
                self.toasts.danger(say::failed_toast(&job), reason);
            } else {
                self.toasts.success(say::finished_toast(&job));
            }
        }
    }

    /// When the page next needs a frame: a change is waiting out its
    /// pause, a question is out, or a restore is being sent or running.
    pub(crate) fn restore_wake(&self) -> Option<Duration> {
        let open = self.screens.engine_restore.open.as_ref()?;
        if open.sending || open.run.as_ref().is_some_and(Run::live) {
            return Some(Duration::from_millis(100));
        }
        open.plan.wake_in(Instant::now())
    }

    fn restore_planned(&mut self, sequence: u64, result: Result<Answer, String>) {
        if let Some(open) = &mut self.screens.engine_restore.open {
            open.plan.answer(sequence, result);
        }
    }

    /// A reply that is this module's. True when it was.
    pub(crate) fn restore_reply(&mut self, intent: &Intent, reply: &Reply) -> bool {
        match (intent, reply) {
            (Intent::RestorePlan(sequence), Reply::ContainerRestorePlan(plan)) => {
                self.restore_planned(*sequence, Ok(Answer::Containers(Box::new(plan.clone()))));
                true
            }
            (Intent::RestorePlan(sequence), Reply::WslRestorePlan(plan)) => {
                self.restore_planned(*sequence, Ok(Answer::Wsl(Box::new(plan.clone()))));
                true
            }
            (Intent::RestorePlan(_), _) => true,
            (Intent::StartRestore, Reply::Started(started)) => {
                self.restore_started(started);
                true
            }
            (Intent::StartRestore, _) => true,
            _ => false,
        }
    }

    fn restore_started(&mut self, started: &StartedReply) {
        match &mut self.screens.engine_restore.open {
            Some(open) => {
                open.sending = false;
                open.confirming = false;
                open.error = None;
                open.run = Some(Run::new(started.run_id));
            }
            // The page was closed while the request was out. The restore
            // runs all the same; say so.
            None => {
                if let Some(note) = &started.note {
                    self.toasts.info(note.clone());
                }
            }
        }
    }

    /// A refusal that is this module's. True when nothing more is to be
    /// said about it.
    pub(crate) fn restore_failed(&mut self, intent: &Intent, payload: &ErrorPayload) -> bool {
        use superbackup_core::error::ErrorCode as E;
        match intent {
            Intent::RestorePlan(sequence) => {
                self.restore_planned(*sequence, Err(payload.message.clone()));
                true
            }
            Intent::StartRestore => {
                let Some(open) = &mut self.screens.engine_restore.open else { return false };
                open.sending = false;
                if payload.code == E::NeedsConfirmation {
                    // The passphrase is asked for over the page, and the
                    // restore goes on from there.
                    open.confirming = true;
                    return false;
                }
                open.error = Some(payload.message.clone());
                // What the daemon found is not what the plan on screen
                // says, or it would have started: ask again, and have
                // whatever the new plan removes confirmed again.
                open.plan.again();
                true
            }
            // A stop the daemon did not take can be asked for again. What
            // it said is told the way any failed stop is.
            Intent::StopRun => {
                let run =
                    self.screens.engine_restore.open.as_mut().and_then(|open| open.run.as_mut());
                if let Some(run) = run {
                    run.stop_asked = false;
                }
                false
            }
            _ => false,
        }
    }

    /// The restore that was waiting on the passphrase has been sent again.
    pub(crate) fn restore_resent(&mut self) {
        if let Some(open) = &mut self.screens.engine_restore.open {
            open.confirming = false;
            open.sending = true;
        }
    }

    /// Byte counts for a run, off the progress stream.
    pub(crate) fn restore_progress(&mut self, run_id: Uuid, progress: &Progress) {
        let run = self.screens.engine_restore.open.as_mut().and_then(|open| open.run.as_mut());
        if let Some(run) = run.filter(|run| run.run_id == run_id && run.live()) {
            run.progress = Some(progress.clone());
        }
    }

    /// Why the restore on the page cannot be started, if it cannot.
    pub fn engine_restore_blocked(&self) -> Option<String> {
        self.restore_blocked_for(self.screens.engine_restore.open.as_ref()?)
    }

    fn restore_blocked_for(&self, open: &Open) -> Option<String> {
        match self.data.gate(Action::Restore) {
            Gate::Allowed => {}
            Gate::NeedsDaemon => return Some(say::SERVICE_GONE.to_string()),
            Gate::NeedsUnlock => return Some(say::LOCKED_SHORT.to_string()),
        }
        if open.sending {
            return Some(say::STARTING.to_string());
        }
        if open.confirming {
            return Some(say::CONFIRMING.to_string());
        }
        let subject = open.subject();
        match subject.missing() {
            Some(Missing::Container) => return Some(say::NEEDS_CONTAINER.to_string()),
            Some(Missing::Folder) => return Some(say::NEEDS_FOLDER.to_string()),
            Some(Missing::File) => return Some(say::NEEDS_FILE.to_string()),
            None => {}
        }
        let answer = match open.plan.view(Some(&subject)) {
            PlanView::Is(answer) => answer,
            PlanView::Failed(_) => return Some(say::NO_PLAN.to_string()),
            PlanView::Asking | PlanView::Nothing => return Some(say::WAITING_FOR_PLAN.to_string()),
        };
        if answer.refusal().is_some() {
            return Some(say::REFUSED_SHORT.to_string());
        }
        match answer.confirm_word() {
            Some(word) if open.typed.trim() != word => Some(say::unconfirmed(&word)),
            _ => None,
        }
    }

    /// The page's primary button: send the restore that is on screen,
    /// with the keys of what its plan removes.
    pub fn engine_restore_start(&mut self) {
        if self.engine_restore_blocked().is_some() {
            return;
        }
        let Some(open) = &mut self.screens.engine_restore.open else { return };
        let subject = open.subject();
        // Only ever the plan that is on screen for these very choices.
        let PlanView::Is(answer) = open.plan.view(Some(&subject)) else { return };
        let request = subject.restore_request(answer.keys());
        open.sending = true;
        open.error = None;
        self.ask(Intent::StartRestore, request);
    }

    /// `Stop` on a running restore.
    pub fn engine_restore_stop(&mut self) {
        let run = self.screens.engine_restore.open.as_mut().and_then(|open| open.run.as_mut());
        // Asked once. Asked again, the daemon would be told twice to stop a
        // run it is already stopping.
        let Some(run) = run.filter(|run| run.live() && !run.stop_asked) else { return };
        run.stop_asked = true;
        let run_id = run.run_id;
        self.request_stop(run_id);
    }

    // -- drawing -------------------------------------------------------------

    /// The engines a containers restore can be sent onto, as a person
    /// would name them, with the address each is asked for by.
    fn restore_engines(&self) -> Vec<(String, String)> {
        self.engines
            .engines
            .iter()
            .map(|engine| (engine.name().to_string(), engine.endpoint().to_string()))
            .collect()
    }

    pub(crate) fn show_engine_restore(&mut self, ui: &mut Ui, wsl: bool) {
        let ours = self.screens.engine_restore.open.as_ref().is_some_and(|open| open.wsl == wsl);
        if !ours {
            let icon = if wsl { Icon::SquareTerminal } else { Icon::Container };
            let n = Notice::new(icon, say::NOTHING_OPEN, say::NOTHING_OPEN_BODY)
                .actions(&[say::TO_SNAPSHOTS]);
            if notice(ui, &n).is_some() {
                self.go(App::snapshots_route(wsl));
            }
            return;
        }
        let Some(mut open) = self.screens.engine_restore.open.take() else { return };
        let mut pressed = Pressed::default();
        if open.run.is_some() {
            self.restore_run(ui, &open, &mut pressed);
        } else {
            self.restore_form(ui, &mut open, &mut pressed);
        }
        if let Some(apply) = pressed.apply {
            open.apply(apply);
        }
        if pressed.again {
            open.plan.again();
        }
        if pressed.rerun {
            // Back to the choices, with a plan made for how things are now.
            open.run = None;
            open.error = None;
            open.plan = Planner::default();
        }
        let closing = pressed.cancel || pressed.close;
        self.screens.engine_restore.open = (!closing).then_some(open);
        if pressed.unlock {
            self.modal = Some(Modal::Unlock(UnlockState::voluntary()));
        }
        if pressed.start {
            self.engine_restore_start();
        }
        if pressed.stop {
            self.engine_restore_stop();
        }
        if closing || pressed.to_snapshots {
            self.go(App::snapshots_route(wsl));
        }
    }

    /// The choices, the plan beside them, and the bar under both.
    fn restore_form(&mut self, ui: &mut Ui, open: &mut Open, pressed: &mut Pressed) {
        let t = theme::tokens(ui.ctx());
        let full = ui.available_rect_before_wrap();
        let page =
            Rect::from_min_max(full.min, Pos2::new(full.right(), full.bottom() - BAR_H - space::L));
        let gate = self.data.gate(Action::Restore);
        let job = self.data.job_name(&open.job);
        let places: Vec<String> = open
            .timeline
            .iter()
            .map(|row| self.data.destination_name(&row.destination_id))
            .collect();
        let engines = self.restore_engines();

        let mut page_ui = ui
            .new_child(egui::UiBuilder::new().max_rect(page).layout(Layout::top_down(Align::Min)));
        widgets::scroll_area(&mut page_ui, ("engine-restore", open.wsl), |ui| {
            ui.add_space(space::XS);
            let total = ui.available_width();
            if total < 700.0 {
                timeline(ui, open, &job, &places, Some(150.0));
                ui.add_space(space::XXL);
                options(ui, open, &engines);
                ui.add_space(space::XXL);
                plan_panel(ui, open, &gate, pressed);
            } else {
                let wide = total >= 1120.0;
                let plan_w = if wide { PLAN_W } else { PLAN_W_NARROW };
                let lead_w = if wide { TIMELINE_W + COLUMN_GAP } else { 0.0 };
                let middle_w = (total - plan_w - COLUMN_GAP - lead_w).floor();
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = COLUMN_GAP;
                    if wide {
                        column(ui, TIMELINE_W, |ui| timeline(ui, open, &job, &places, None));
                    }
                    column(ui, middle_w, |ui| {
                        if !wide {
                            timeline(ui, open, &job, &places, Some(150.0));
                            ui.add_space(space::XXL);
                        }
                        options(ui, open, &engines);
                    });
                    column(ui, plan_w, |ui| plan_panel(ui, open, &gate, pressed));
                });
            }
            ui.add_space(space::H2);
        });

        // The bar: what this does in one sentence, why it cannot be done
        // yet, and the two buttons.
        let rect = Rect::from_min_max(
            Pos2::new(full.left(), full.bottom() - BAR_H),
            Pos2::new(full.right() - widgets::SCROLL_RESERVE, full.bottom()),
        );
        let destructive = open.destructive();
        ui.painter().rect(
            rect,
            radius::PANE,
            t.bg_raised,
            Stroke::new(1.0_f32, if destructive { t.danger.mark } else { t.border_subtle }),
            StrokeKind::Inside,
        );
        let inner = rect.shrink2(Vec2::new(14.0, 0.0));
        let mut bar = ui.new_child(
            egui::UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)),
        );
        bar.spacing_mut().item_spacing.x = space::M;
        let blocked = self.restore_blocked_for(open);
        let reason = blocked.as_deref().unwrap_or("");
        let busy = open.sending || open.confirming;
        bar.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let verb = open.verb();
            let button = if destructive { Button::danger(verb) } else { Button::primary(verb) };
            if button.busy(open.sending).blocked_when(blocked.is_some(), reason).show(ui).clicked()
            {
                pressed.start = true;
            }
            if Button::ghost(say::CANCEL).enabled(!busy).show(ui).clicked() {
                pressed.cancel = true;
            }
            let width = (ui.available_width() - space::M).max(0.0);
            ui.allocate_ui_with_layout(
                Vec2::new(width, BAR_H),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let lines = if blocked.is_some() { 2.0 } else { 1.0 };
                    let height = lines * 18.0;
                    ui.add_space(((BAR_H - height) / 2.0).max(0.0));
                    widgets::elided(ui, open.effect(), Type::Small, t.text_primary, width, false);
                    if let Some(reason) = &blocked {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = space::M;
                            let locked = gate == Gate::NeedsUnlock;
                            let room = if locked { (width - 80.0).max(40.0) } else { width };
                            widgets::text_capped(ui, reason, Type::Small, t.text_muted, room);
                            if locked && widgets::link(ui, say::UNLOCK).clicked() {
                                pressed.unlock = true;
                            }
                        });
                    }
                },
            );
        });
        ui.allocate_rect(full, Sense::hover());
    }

    /// A restore that was started: where it is, or how it ended.
    fn restore_run(&mut self, ui: &mut Ui, open: &Open, pressed: &mut Pressed) {
        let t = theme::tokens(ui.ctx());
        let Some(run) = &open.run else { return };
        let job = self.data.job_name(&open.job);
        widgets::scroll_area(ui, ("engine-restore-run", open.wsl), |ui| {
            let width = (ui.available_width() - widgets::SCROLL_RESERVE).min(760.0);
            ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(width);
                ui.add_space(space::XS);
                match run.ended() {
                    None => running(ui, run, &job, pressed),
                    Some(Ended::Finished(event)) => {
                        headline(ui, &t, true, say::DONE, run.sentence().unwrap_or(&event.message));
                        ui.add_space(space::XL);
                        finished(ui, run);
                        ui.add_space(space::XL);
                        if Button::primary(say::CLOSE).show(ui).clicked() {
                            pressed.close = true;
                        }
                    }
                    Some(Ended::Failed(event)) => {
                        let title = if run.cancelled() { say::STOPPED } else { say::FAILED };
                        headline(ui, &t, false, title, &event.message);
                        ui.add_space(space::XL);
                        if let Some(left) = run.left() {
                            left_behind(ui, &left);
                        }
                        let warnings = run.warnings();
                        if !warnings.is_empty() {
                            heading(ui, say::WARNINGS);
                            for warning in warnings {
                                plan_line(
                                    ui,
                                    Icon::AlertTriangle,
                                    t.warning.mark,
                                    warning,
                                    Type::Small,
                                );
                                ui.add_space(space::S);
                            }
                            ui.add_space(space::L);
                        }
                        // Where it had already removed something, running it
                        // again is what finishes the job (`CONTAINERS.md`
                        // §8.13). Otherwise nothing is missing, and closing
                        // is as good a way on.
                        let unfinished = run.left().is_some_and(|left| !left.removed.is_empty());
                        ui.horizontal(|ui| {
                            if unfinished && Button::primary(say::AGAIN).show(ui).clicked() {
                                pressed.rerun = true;
                            }
                            let close = if unfinished {
                                Button::ghost(say::CLOSE)
                            } else {
                                Button::primary(say::CLOSE)
                            };
                            if close.show(ui).clicked() {
                                pressed.close = true;
                            }
                            if !unfinished && Button::secondary(say::AGAIN).show(ui).clicked() {
                                pressed.rerun = true;
                            }
                        });
                    }
                }
                ui.add_space(space::XXL);
                said(ui, run);
                ui.add_space(space::H2);
            });
        });
    }
}

// ---------------------------------------------------------------------------
// Drawing: the pieces
// ---------------------------------------------------------------------------

/// The bar at the foot of the page.
const BAR_H: f32 = 52.0;
const TIMELINE_W: f32 = 272.0;
const PLAN_W: f32 = 356.0;
const PLAN_W_NARROW: f32 = 340.0;
const COLUMN_GAP: f32 = 24.0;
/// Under a radio's or a tick box's label: where what belongs to it starts.
const INSET: f32 = 24.0;

fn column(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        // The row was given no height to promise; a column takes what it
        // needs.
        ui.set_max_height(f32::INFINITY);
        add(ui);
    });
}

fn heading(ui: &mut Ui, title: &str) {
    let t = theme::tokens(ui.ctx());
    widgets::text(ui, title, Type::BodyStrong, t.text_primary);
    ui.add_space(space::M);
}

/// Text that came out of a backup or off an engine, as text and nothing
/// else: a name with a line break in it is one line.
fn shown(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// Which of the job's snapshots is restored.
fn timeline(ui: &mut Ui, open: &mut Open, job: &str, places: &[String], max_height: Option<f32>) {
    let t = theme::tokens(ui.ctx());
    heading(ui, say::SNAPSHOT);
    if open.timeline.is_empty() {
        widgets::text(ui, say::NEWEST, Type::Body, t.text_primary);
        ui.add_space(space::XS);
        widgets::paragraph(ui, say::newest_body(job), Type::Small, t.text_muted);
        return;
    }
    widgets::paragraph(ui, say::snapshot_note(job), Type::Small, t.text_muted);
    ui.add_space(space::M);
    let now = chrono::Utc::now();
    let mut pick = None;
    let mut rows = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = space::S;
        for (index, row) in open.timeline.iter().enumerate() {
            let size = row.total_bytes.map(format::bytes);
            let place = places.get(index).map(String::as_str).unwrap_or_default();
            let line = match &size {
                Some(size) => say::snapshot_line(size, place),
                None => place.to_string(),
            };
            let when = format::relative_past(row.created_at, now);
            let response = widgets::radio(ui, open.picked == Some(index), &when, Some(&line), true)
                .on_hover_text(format::absolute_zoned(row.created_at));
            if response.clicked() {
                pick = Some(index);
            }
        }
    };
    match max_height {
        Some(max) => {
            egui::ScrollArea::vertical()
                .id_salt("engine-restore-timeline")
                .max_height(max)
                .auto_shrink([false, true])
                .show(ui, &mut rows);
        }
        None => rows(ui),
    }
    if let Some(index) = pick {
        open.pick(Some(index));
    }
}

/// One way of restoring: a radio, what it does, and — when it is the one
/// chosen — the values that go with it.
fn option_card(
    ui: &mut Ui,
    selected: bool,
    danger: bool,
    title: &str,
    body: &str,
    inner: impl FnOnce(&mut Ui),
) -> bool {
    let t = theme::tokens(ui.ctx());
    let border = match (selected, danger) {
        (true, true) => t.danger.mark,
        (true, false) => t.accent,
        (false, _) => t.border_subtle,
    };
    let mut clicked = false;
    egui::Frame::new()
        .fill(t.bg_raised)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(radius::CARD)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::XS;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::M;
                clicked = widgets::radio(ui, selected, title, None, true).clicked();
                if danger {
                    widgets::badge(ui, t.danger, None, say::DESTRUCTIVE);
                }
            });
            ui.horizontal(|ui| {
                ui.add_space(INSET);
                let width = (ui.available_width() - space::M).max(120.0);
                widgets::paragraph_at(ui, body, Type::Small, t.text_secondary, width);
            });
            if selected {
                // What belongs to the choice, a step below what it is.
                ui.add_space(space::M);
                ui.horizontal(|ui| {
                    ui.add_space(INSET);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = space::M;
                        inner(ui);
                    });
                });
            }
        });
    ui.add_space(space::M);
    clicked
}

fn options(ui: &mut Ui, open: &mut Open, engines: &[(String, String)]) {
    heading(ui, say::WHAT);
    if open.wsl {
        distro_options(ui, open);
    } else {
        container_options(ui, open, engines);
    }
}

/// A folder or a file, typed or chosen.
fn path_field(
    ui: &mut Ui,
    label: &str,
    note: &str,
    value: &mut String,
    choose: fn() -> Option<PathBuf>,
) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = space::M;
        let room = (ui.available_width() - 110.0).clamp(140.0, 420.0);
        let mut field = widgets::Field::new().label(label).width(room).mono();
        if !note.is_empty() {
            field = field.helper(note);
        }
        field.show(ui, value);
        ui.vertical(|ui| {
            // Beside the input, not beside its label.
            ui.add_space(22.0);
            if Button::secondary(say::BROWSE).show(ui).clicked() {
                if let Some(path) = choose() {
                    *value = path.to_string_lossy().into_owned();
                }
            }
        });
    });
}

fn choose_folder() -> Option<PathBuf> {
    rfd::FileDialog::new().pick_folder()
}

fn choose_tar() -> Option<PathBuf> {
    rfd::FileDialog::new().add_filter("tar", &["tar"]).save_file()
}

fn container_options(ui: &mut Ui, open: &mut Open, engines: &[(String, String)]) {
    let t = theme::tokens(ui.ctx());
    let focus = open.focus.take();
    let form = &mut open.containers;

    if !form.held.is_empty() {
        widgets::text(ui, say::ONLY, Type::Small, t.text_secondary);
        ui.add_space(space::XS);
        for (name, on) in &mut form.held {
            widgets::checkbox(ui, on, &shown(name), None, true);
        }
        let note =
            if form.held.iter().any(|(_, on)| *on) { say::ONLY_NOTE } else { say::ONLY_NONE };
        ui.add_space(space::XS);
        widgets::paragraph(ui, note, Type::Small, t.text_muted);
        ui.add_space(space::L);
    }

    // Where it goes, for every way but the one that needs no engine.
    if engines.len() > 1 && form.choice != RestoreChoice::Extract {
        let mut labels = vec![say::ENGINE_SAME.to_string()];
        labels.extend(engines.iter().map(|(name, _)| name.clone()));
        let mut selected = form
            .engine
            .as_ref()
            .and_then(|endpoint| engines.iter().position(|(_, e)| e == endpoint))
            .map_or(0, |index| index + 1);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::M;
            widgets::text(ui, say::ENGINE, Type::Small, t.text_secondary);
            if widgets::combo(ui, "engine-restore-engine", &mut selected, &labels, 240.0, true) {
                form.engine =
                    selected.checked_sub(1).and_then(|i| engines.get(i)).map(|e| e.1.clone());
            }
        });
        ui.add_space(space::L);
    }

    let choice = form.choice;
    let mut pick = None;
    let mut card = |ui: &mut Ui,
                    form: &mut ContainersForm,
                    this: RestoreChoice,
                    danger: bool,
                    title: &str,
                    body: &str| {
        let clicked = option_card(ui, choice == this, danger, title, body, |ui| {
            container_values(ui, form, focus);
        });
        if clicked {
            pick = Some(this);
        }
    };
    card(ui, form, RestoreChoice::AsNew, false, say::AS_NEW, say::AS_NEW_BODY);
    card(ui, form, RestoreChoice::Replace, true, say::REPLACE, say::REPLACE_BODY);
    let over = form.replace_volumes;
    card(ui, form, RestoreChoice::VolumesOnly, over, say::VOLUMES_ONLY, say::VOLUMES_ONLY_BODY);
    card(ui, form, RestoreChoice::ImagesOnly, false, say::IMAGES_ONLY, say::IMAGES_ONLY_BODY);
    card(ui, form, RestoreChoice::Extract, false, say::EXTRACT, say::EXTRACT_BODY);
    if let Some(choice) = pick {
        form.choice = choice;
    }
}

/// The values that go with the chosen way of restoring containers.
fn container_values(ui: &mut Ui, form: &mut ContainersForm, focus: Option<Focus>) {
    let t = theme::tokens(ui.ctx());
    match form.choice {
        RestoreChoice::VolumesOnly => {
            if widgets::radio(ui, !form.replace_volumes, say::VOLUMES_NEW, None, true).clicked() {
                form.replace_volumes = false;
            }
            if widgets::radio(
                ui,
                form.replace_volumes,
                say::VOLUMES_OVER,
                Some(say::VOLUMES_OVER_BODY),
                true,
            )
            .clicked()
            {
                form.replace_volumes = true;
            }
        }
        RestoreChoice::Extract => {
            path_field(ui, say::FOLDER, say::FOLDER_NOTE, &mut form.target, choose_folder);
        }
        _ => {}
    }
    if form.deletes_volumes() {
        let note = if form.safety_copy { say::VOLUME_COPY_NOTE } else { say::VOLUME_COPY_OFF };
        widgets::checkbox(ui, &mut form.safety_copy, say::VOLUME_COPY, Some(note), true);
    }
    if form.choice == RestoreChoice::AsNew {
        widgets::Field::new()
            .label(say::CONTAINER_SUFFIX)
            .width(160.0)
            .mono()
            .show(ui, &mut form.container_suffix);
    }
    if form.shows_volume_suffix() {
        widgets::Field::new()
            .label(say::VOLUME_SUFFIX)
            .width(160.0)
            .mono()
            .show(ui, &mut form.volume_suffix);
    }
    if form.makes_containers() {
        widgets::checkbox(ui, &mut form.start, say::START, Some(say::START_NOTE), true);
    }
    if form.shows_pull() {
        widgets::checkbox(ui, &mut form.pull, say::PULL, None, true);
    }
    if form.makes_containers() {
        widgets::text(ui, say::PORTS, Type::H3, t.text_primary);
        widgets::paragraph(ui, say::PORTS_NOTE, Type::Small, t.text_muted);
        let mut remove = None;
        for (index, (from, to)) in form.ports.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::M;
                let first = widgets::Field::new()
                    .width(84.0)
                    .mono()
                    .placeholder("5432")
                    .announce(say::PORT_FROM)
                    .show_with_id(ui, port_id(index, false), from);
                if focus == Some(Focus::Port(index)) {
                    first.request_focus();
                }
                let (arrow, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                Icon::ArrowRight.paint(ui.painter(), arrow, t.text_muted);
                widgets::Field::new()
                    .width(84.0)
                    .mono()
                    .placeholder("5433")
                    .announce(say::PORT_TO)
                    .show_with_id(ui, port_id(index, true), to);
                if widgets::icon_button_compact(ui, Icon::X, say::PORT_REMOVE, true).clicked() {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            form.ports.remove(index);
        }
        if form.ports_unreadable() {
            widgets::paragraph(ui, say::PORT_NOT_NUMBER, Type::Small, t.warning.tint_text);
        }
        if Button::secondary(say::PORT_ADD).compact().icon(Icon::Plus).show(ui).clicked() {
            form.ports.push((String::new(), String::new()));
        }
    }
}

fn distro_options(ui: &mut Ui, open: &mut Open) {
    let focus = open.focus.take();
    // What the plan on screen says the empty fields come out as.
    let (name, location) = match open.planned() {
        Some(Answer::Wsl(plan)) => (
            Some(plan.name.clone()).filter(|n| !n.is_empty()),
            Some(plan.location.clone()).filter(|l| !l.is_empty()),
        ),
        _ => (None, None),
    };
    let form = &mut open.distro;
    let choice = form.choice;
    let mut pick = None;
    let mut card =
        |ui: &mut Ui, form: &mut DistroForm, this: WslRestoreChoice, title: &str, body: &str| {
            let danger = this == WslRestoreChoice::Replace;
            let clicked = option_card(ui, choice == this, danger, title, body, |ui| {
                distro_values(ui, form, focus, name.as_deref(), location.as_deref());
            });
            if clicked {
                pick = Some(this);
            }
        };
    card(ui, form, WslRestoreChoice::AsNew, say::WSL_AS_NEW, say::WSL_AS_NEW_BODY);
    card(ui, form, WslRestoreChoice::Replace, say::WSL_REPLACE, say::WSL_REPLACE_BODY);
    card(ui, form, WslRestoreChoice::SaveExport, say::WSL_SAVE, say::WSL_SAVE_BODY);
    if let Some(choice) = pick {
        form.choice = choice;
    }
}

/// The values that go with the chosen way of restoring a distribution.
fn distro_values(
    ui: &mut Ui,
    form: &mut DistroForm,
    focus: Option<Focus>,
    name: Option<&str>,
    location: Option<&str>,
) {
    if !form.imports() {
        path_field(ui, say::FILE, say::FILE_NOTE, &mut form.target, choose_tar);
        return;
    }
    // An empty field is the service's choice, and the plan says what that is.
    let name_note = match name.filter(|_| form.name.trim().is_empty()) {
        Some(name) => say::name_default(&shown(name)),
        None => say::NAME_NOTE.to_string(),
    };
    let mut field = widgets::Field::new().label(say::NAME).width(260.0);
    if form.name.trim().is_empty() {
        field = field.helper(&name_note);
    }
    let field = field.show_with_id(ui, name_id(), &mut form.name);
    if focus == Some(Focus::Name) {
        field.request_focus();
    }
    let location_note = match location.filter(|_| form.location.trim().is_empty()) {
        Some(location) => say::location_default(&shown(location)),
        None => say::LOCATION_NOTE.to_string(),
    };
    let note = if form.location.trim().is_empty() { location_note.as_str() } else { "" };
    path_field(ui, say::LOCATION, note, &mut form.location, choose_folder);
    widgets::checkbox(
        ui,
        &mut form.default_user,
        say::DEFAULT_USER,
        Some(say::DEFAULT_USER_NOTE),
        true,
    );
    widgets::checkbox(ui, &mut form.start, say::WSL_START, Some(say::WSL_START_NOTE), true);
    if form.choice == WslRestoreChoice::Replace {
        let note = if form.safety_copy { say::SAFETY_COPY_NOTE } else { say::SAFETY_COPY_OFF };
        widgets::checkbox(ui, &mut form.safety_copy, say::SAFETY_COPY, Some(note), true);
    }
}

/// A notice in the daemon's words, in a box of its own.
fn boxed_notice(ui: &mut Ui, t: &Tokens, title: &str, body: &str) {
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
                    Rect::from_center_size(rect.center(), Vec2::splat(16.0)),
                    t.danger.mark,
                );
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = space::XS;
                    widgets::paragraph(ui, title, Type::BodyStrong, t.text_primary);
                    widgets::paragraph(ui, body, Type::Small, t.text_secondary);
                });
            });
        });
    response.response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, format!("{title}. {body}"))
    });
}

/// What the background service says this restore would do, or why it has
/// not said.
fn plan_panel(ui: &mut Ui, open: &mut Open, gate: &Gate, pressed: &mut Pressed) {
    let t = theme::tokens(ui.ctx());
    if let Some(error) = &open.error {
        boxed_notice(ui, &t, say::REFUSED, &say::not_started(error));
        ui.add_space(space::L);
    }
    match gate {
        Gate::Allowed => {}
        Gate::NeedsUnlock => {
            plan_line(ui, Icon::Lock, t.warning.mark, say::LOCKED, Type::BodyStrong);
            ui.add_space(space::XS);
            widgets::paragraph(ui, say::LOCKED_BODY, Type::Small, t.text_secondary);
            ui.add_space(space::M);
            if Button::secondary(say::UNLOCK).compact().show(ui).clicked() {
                pressed.unlock = true;
            }
            return;
        }
        Gate::NeedsDaemon => {
            plan_line(ui, Icon::ServerCog, t.danger.mark, say::NO_SERVICE, Type::BodyStrong);
            ui.add_space(space::XS);
            widgets::paragraph(ui, say::NO_SERVICE_BODY, Type::Small, t.text_secondary);
            return;
        }
    }
    let subject = open.subject();
    // The field under the list of what is removed is the one thing in
    // this panel that is the page's own.
    let mut typed = std::mem::take(&mut open.typed);
    match open.plan.view(Some(&subject)) {
        PlanView::Nothing => {
            let hint = match subject.missing() {
                Some(Missing::Folder) => say::PLAN_NEEDS_FOLDER,
                Some(Missing::File) => say::PLAN_NEEDS_FILE,
                _ => say::ONLY_NONE,
            };
            widgets::paragraph(ui, hint, Type::Small, t.text_muted);
        }
        PlanView::Asking => {
            ui.horizontal(|ui| {
                widgets::spinner(ui, 14.0, t.text_secondary);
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
            ui.add_space(space::M);
            if Button::secondary(say::PLAN_AGAIN).compact().icon(Icon::RefreshCw).show(ui).clicked()
            {
                pressed.again = true;
            }
        }
        PlanView::Is(answer) => {
            if let Some(refusal) = answer.refusal() {
                boxed_notice(ui, &t, say::REFUSED, refusal);
                ui.add_space(space::L);
            }
            if let Some(word) = answer.confirm_word() {
                let kept = answer.safety_copy();
                consent(ui, &t, answer.replaces(), kept.as_deref(), &word, &mut typed);
                ui.add_space(space::L);
            }
            match answer {
                Answer::Containers(plan) => containers_plan(ui, plan, open, pressed),
                Answer::Wsl(plan) => wsl_plan(ui, plan, open, pressed),
            }
        }
    }
    open.typed = typed;
}

/// Exactly what the plan on screen removes, and the field that confirms it.
fn consent(
    ui: &mut Ui,
    t: &Tokens,
    rows: &[ReplaceRow],
    safety_copy: Option<&str>,
    word: &str,
    typed: &mut String,
) {
    egui::Frame::new()
        .fill(t.danger.tint_bg)
        .stroke(Stroke::new(1.0_f32, t.danger.mark))
        .corner_radius(radius::CARD)
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::XS;
            plan_line(ui, Icon::ShieldAlert, t.danger.mark, say::REMOVES, Type::BodyStrong);
            widgets::paragraph(ui, say::REMOVES_NOTE, Type::Small, t.text_secondary);
            ui.add_space(space::XS);
            for row in rows {
                plan_line(ui, Icon::MinusCircle, t.danger.mark, &shown(&row.text), Type::Small);
            }
            // Where what is there now is kept, when the daemon keeps it.
            if let Some(kept) = safety_copy {
                ui.add_space(space::XS);
                plan_line(ui, Icon::Archive, t.text_secondary, kept, Type::Small);
            }
            ui.add_space(space::M);
            let label = say::type_to_confirm(word);
            let width = (ui.available_width() - 24.0).clamp(120.0, 260.0);
            widgets::Field::new().label(&label).width(width).mono().show_with_id(
                ui,
                consent_id(),
                typed,
            );
        });
}

/// The mark a check's level is drawn with. A level this window has not
/// heard of is drawn, quietly, like a note.
fn level_mark(level: &str, t: &Tokens) -> (Icon, egui::Color32) {
    match level {
        "ok" => (Icon::Check, t.success.mark),
        "info" => (Icon::Info, t.info.mark),
        "warning" => (Icon::AlertTriangle, t.warning.mark),
        "destructive" => (Icon::ShieldAlert, t.danger.mark),
        "blocked" => (Icon::OctagonX, t.danger.mark),
        _ => (Icon::Info, t.text_muted),
    }
}

fn checks(ui: &mut Ui, rows: &[PlanCheck], open: &Open, pressed: &mut Pressed) {
    if rows.is_empty() {
        return;
    }
    let t = theme::tokens(ui.ctx());
    ui.add_space(space::L);
    heading(ui, say::CHECKS);
    for check in rows {
        let (icon, colour) = level_mark(&check.level, &t);
        plan_line(ui, icon, colour, &shown(&check.text), Type::Small);
        // The ways past it: a button where this page has the control the
        // daemon names, and its words where it has not.
        for choice in &check.choices {
            ui.horizontal(|ui| {
                ui.add_space(INSET);
                match open.control_for(&choice.option) {
                    Some(apply) => {
                        if Button::secondary(&choice.text).compact().show(ui).clicked() {
                            pressed.apply = Some(apply);
                        }
                    }
                    None => {
                        let width = (ui.available_width() - space::M).max(80.0);
                        widgets::paragraph_at(ui, &choice.text, Type::Small, t.text_muted, width);
                    }
                }
            });
        }
        ui.add_space(space::S);
    }
}

fn steps(ui: &mut Ui, rows: &[RestoreStepRow]) {
    if rows.is_empty() {
        return;
    }
    let t = theme::tokens(ui.ctx());
    ui.add_space(space::L);
    heading(ui, say::STEPS);
    for (index, step) in rows.iter().enumerate() {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(18.0, 18.0), Sense::hover());
            ui.painter().text(
                rect.right_center(),
                Align2::RIGHT_CENTER,
                (index + 1).to_string(),
                Type::MonoSmall.font(),
                t.text_muted,
            );
            ui.add_space(10.0);
            widgets::paragraph(ui, shown(&step.text), Type::Small, t.text_secondary);
        });
        ui.add_space(space::XS);
    }
}

/// A kind as the daemon names it, with a capital: `container` → `Container`.
/// Nothing is looked up, so a kind this window has not heard of reads as
/// well as one it has.
fn kind_word(kind: &str) -> String {
    let kind = shown(kind);
    let mut chars = kind.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => kind,
    }
}

fn items(ui: &mut Ui, rows: &[PlanItem]) {
    let t = theme::tokens(ui.ctx());
    for item in rows {
        let colour = match item.sign.as_str() {
            "+" => t.success.mark,
            "-" => t.danger.mark,
            _ => t.text_muted,
        };
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let line = ui.spacing().interact_size.y;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(14.0, line), Sense::hover());
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                shown(&item.sign),
                Type::MonoStrong.font(),
                colour,
            );
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::S;
                    widgets::text(ui, kind_word(&item.kind), Type::Small, t.text_secondary);
                    let size = item.bytes.map(format::bytes);
                    let size_w = size.as_ref().map_or(0.0, |size| {
                        widgets::galley(ui, size.as_str(), Type::MonoSmall, t.text_secondary)
                            .size()
                            .x
                            + space::M
                    });
                    let cap = (ui.available_width() - size_w).max(60.0);
                    widgets::text_capped(ui, &shown(&item.name), Type::Mono, t.text_primary, cap);
                    if let Some(size) = size {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            widgets::text(ui, size, Type::MonoSmall, t.text_secondary);
                        });
                    }
                });
                let from = item.from.as_deref().filter(|from| *from != item.name);
                let detail = match from {
                    Some(from) => format!("{} · {}", say::from(&shown(from)), shown(&item.detail)),
                    None => shown(&item.detail),
                };
                if !detail.is_empty() {
                    widgets::paragraph(ui, detail, Type::Small, t.text_muted);
                }
            });
        });
        ui.add_space(space::S);
    }
}

/// How much room a step needs somewhere, and how much is there — unless
/// one of the daemon's checks is about that very place, which says it
/// better and is drawn with the others.
fn room(ui: &mut Ui, checks: &[PlanCheck], need: u64, free: Option<u64>, dir: &str) {
    if checks.iter().any(|check| check.target == dir) {
        return;
    }
    let t = theme::tokens(ui.ctx());
    let mut line = say::room(&format::bytes(need), &shown(dir));
    if let Some(free) = free {
        line.push_str(". ");
        line.push_str(&say::room_free(&format::bytes(free)));
    }
    line.push('.');
    let short = free.is_some_and(|free| free < need);
    let (icon, colour) =
        if short { (Icon::AlertTriangle, t.warning.mark) } else { (Icon::HardDrive, t.text_muted) };
    plan_line(ui, icon, colour, &line, Type::Small);
    ui.add_space(space::XS);
}

fn sentences(ui: &mut Ui, warnings: &[String], notes: &[String]) {
    let t = theme::tokens(ui.ctx());
    for warning in warnings {
        ui.add_space(space::S);
        plan_line(ui, Icon::AlertTriangle, t.warning.mark, &shown(warning), Type::Small);
    }
    for note in notes {
        ui.add_space(space::S);
        plan_line(ui, Icon::Info, t.text_muted, &shown(note), Type::Small);
    }
}

/// When a snapshot was taken, as the plan gives it: a time, shown on this
/// PC's clock when it reads as one and as it came when it does not.
fn taken_at(taken_at: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(taken_at) {
        Ok(at) => format::absolute_zoned(at.with_timezone(&chrono::Utc)),
        Err(_) => shown(taken_at),
    }
}

fn fact(ui: &mut Ui, line: &str) {
    let t = theme::tokens(ui.ctx());
    widgets::paragraph(ui, line, Type::Small, t.text_secondary);
    ui.add_space(space::XS);
}

fn containers_plan(
    ui: &mut Ui,
    plan: &ContainerRestorePlanReply,
    open: &Open,
    pressed: &mut Pressed,
) {
    let removes = plan.items.iter().any(|item| item.sign == "-");
    heading(ui, if removes { say::CHANGED } else { say::CREATED });
    items(ui, &plan.items);
    ui.add_space(space::S);
    if !plan.summary.is_empty() {
        fact(ui, &say::holds(&shown(&plan.summary)));
    }
    fact(ui, &say::taken(&taken_at(&plan.taken_at), &format::short_snapshot(&plan.snapshot)));
    if !plan.backed_up_on.label.is_empty() {
        fact(ui, &say::backed_up_on(&shown(&plan.backed_up_on.label)));
    }
    if let Some(engine) = &plan.restoring_to {
        fact(ui, &say::restoring_to(&shown(&engine.label), plan.same_engine));
    }
    if !plan.starts.is_empty() {
        fact(ui, &say::starts(&shown(&plan.starts.join(", "))));
    }
    if !plan.left_stopped.is_empty() {
        fact(ui, &say::left_stopped(&shown(&plan.left_stopped.join(", "))));
    }
    if plan.staging_bytes > 0 && !plan.staging_dir.is_empty() {
        room(ui, &plan.checks, plan.staging_bytes, plan.staging_free_bytes, &plan.staging_dir);
    }
    if plan.unknown_sizes > 0 {
        fact(ui, &words::backup::at_least(plan.unknown_sizes));
    }
    sentences(ui, &plan.warnings, &plan.notes);
    steps(ui, &plan.steps);
    checks(ui, &plan.checks, open, pressed);
}

fn wsl_plan(ui: &mut Ui, plan: &WslRestorePlanReply, open: &Open, pressed: &mut Pressed) {
    heading(ui, say::WHAT_IS_RESTORED);
    if !plan.distro.is_empty() {
        fact(ui, &say::wsl_holds(&shown(&plan.distro)));
    }
    fact(ui, &say::taken(&taken_at(&plan.taken_at), &format::short_snapshot(&plan.snapshot)));
    if plan.choice == WslRestoreChoice::SaveExport {
        if !plan.location.is_empty() {
            fact(ui, &say::wsl_file(&shown(&plan.location)));
        }
    } else {
        if !plan.name.is_empty() {
            fact(ui, &say::wsl_as(&shown(&plan.name)));
        }
        if !plan.location.is_empty() {
            fact(ui, &say::wsl_disk(&shown(&plan.location)));
        }
        if let Some(user) = &plan.opens_as {
            fact(ui, &say::wsl_opens_as(&shown(user)));
        }
    }
    if let (Some(then), Some(now)) = (&plan.wsl_then, &plan.wsl_now) {
        fact(ui, &say::wsl_versions(&shown(then), &shown(now)));
    }
    match (plan.archive_bytes, plan.disk_bytes) {
        (Some(archive), Some(disk)) => {
            fact(ui, &say::wsl_sizes(&format::bytes(archive), &format::bytes(disk)))
        }
        (Some(archive), None) => fact(ui, &say::wsl_archive(&format::bytes(archive))),
        _ => {}
    }
    if let Some(need) = plan.staging_bytes.filter(|_| !plan.staging_dir.is_empty()) {
        room(ui, &plan.checks, need, plan.staging_free_bytes, &plan.staging_dir);
    }
    if let Some(need) = plan.location_bytes.filter(|_| !plan.location.is_empty()) {
        room(ui, &plan.checks, need, plan.location_free_bytes, &plan.location);
    }
    sentences(ui, &plan.warnings, &plan.notes);
    steps(ui, &plan.steps);
    checks(ui, &plan.checks, open, pressed);
}

// -- a run ----------------------------------------------------------------------

/// A restore that is going: the step, the bytes, and the way to stop it.
fn running(ui: &mut Ui, run: &Run, job: &str, pressed: &mut Pressed) {
    let t = theme::tokens(ui.ctx());
    widgets::text(ui, say::running(job), Type::H2, t.text_primary);
    ui.add_space(space::M);
    let (step, line) = match run.phase() {
        Some((phase, line)) => (phase_words(phase), Some(line)),
        None => (Some(say::PHASE_STARTING), None),
    };
    if let Some(step) = step {
        widgets::text(ui, say::step(step), Type::BodyStrong, t.text_primary);
        ui.add_space(space::XS);
    }
    // What is being copied right now, when the daemon is counting it;
    // otherwise its line about the step.
    let counting = run.progress.as_ref().and_then(|p| p.current_path.as_deref());
    if let Some(line) = counting.or(line) {
        widgets::paragraph(ui, shown(line), Type::Small, t.text_secondary);
    }
    ui.add_space(space::M);
    // Counted bytes move a bar; a step that is not counted sweeps one.
    let fraction = run.progress.as_ref().and_then(|p| p.bytes_total.and_then(|_| p.fraction()));
    let width = ui.available_width().min(520.0);
    widgets::progress_bar(ui, width, 6.0, fraction, t.accent, say::PROGRESS_A11Y);
    if let Some(progress) = &run.progress {
        if let Some(total) = progress.bytes_total.filter(|total| *total > 0) {
            ui.add_space(space::XS);
            widgets::text(
                ui,
                say::copied(&format::bytes(progress.bytes_processed), &format::bytes(total)),
                Type::MonoSmall,
                t.text_secondary,
            );
        }
    }
    ui.add_space(space::XL);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::L;
        let label = if run.stop_asked { say::STOPPING } else { say::STOP };
        if Button::secondary(label)
            .icon(Icon::Square)
            .busy(run.stop_asked)
            .enabled(!run.stop_asked)
            .show(ui)
            .clicked()
        {
            pressed.stop = true;
        }
        widgets::text(ui, say::RUNNING_NOTE, Type::Small, t.text_muted);
    });
}

/// How it ended, in a box: the window's word for it, and the daemon's
/// sentence.
fn headline(ui: &mut Ui, t: &Tokens, good: bool, title: &str, sentence: &str) {
    let (status, icon) =
        if good { (t.success, Icon::CheckCircle) } else { (t.danger, Icon::OctagonX) };
    let response = egui::Frame::new()
        .fill(status.tint_bg)
        .stroke(Stroke::new(1.0_f32, theme::alpha(status.mark, 0.4)))
        .corner_radius(radius::CARD)
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::new(20.0, 22.0), Sense::hover());
                icon.paint(
                    ui.painter(),
                    Rect::from_center_size(rect.center(), Vec2::splat(20.0)),
                    status.mark,
                );
                ui.add_space(space::L);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = space::XS;
                    widgets::paragraph(ui, title, Type::H3, t.text_primary);
                    widgets::paragraph(ui, shown(sentence), Type::Small, t.text_secondary);
                });
            });
        });
    response.response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, format!("{title}. {sentence}"))
    });
}

fn thing(row: &ThingRow) -> String {
    let (kind, name) = (kind_word(&row.kind), shown(&row.name));
    match row.from.as_deref().filter(|from| *from != row.name) {
        Some(from) => say::thing_from(&kind, &name, &shown(from)),
        None => say::thing(&kind, &name),
    }
}

/// A headed list, when there is something to list.
fn listed(ui: &mut Ui, title: &str, icon: Icon, colour: egui::Color32, rows: &[String]) {
    if rows.is_empty() {
        return;
    }
    heading(ui, title);
    for row in rows {
        plan_line(ui, icon, colour, row, Type::Small);
        ui.add_space(space::XS);
    }
    ui.add_space(space::L);
}

/// What a restore that finished did.
fn finished(ui: &mut Ui, run: &Run) {
    let t = theme::tokens(ui.ctx());
    if let Some(done) = run.restored() {
        let made: Vec<String> = done.made.iter().map(thing).collect();
        listed(ui, say::MADE, Icon::Plus, t.success.mark, &made);
        let images: Vec<String> = done.images.iter().map(|image| shown(image)).collect();
        listed(ui, say::IMAGES, Icon::Plus, t.success.mark, &images);
        let removed: Vec<String> = done.removed.iter().map(thing).collect();
        listed(ui, say::REMOVED, Icon::MinusCircle, t.danger.mark, &removed);
        kept_copies(ui, &done.safety_copies);
        let started: Vec<String> = done.started.iter().map(|name| shown(name)).collect();
        listed(ui, say::STARTED, Icon::Play, t.success.mark, &started);
        let waiting: Vec<String> = done
            .not_started
            .iter()
            .map(|row| say::not_started_row(&shown(&row.name), &shown(&row.reason)))
            .collect();
        listed(ui, say::NOT_STARTED, Icon::Square, t.warning.mark, &waiting);
        let warnings: Vec<String> = done.warnings.iter().map(|w| shown(w)).collect();
        listed(ui, say::WARNINGS, Icon::AlertTriangle, t.warning.mark, &warnings);
        let notes: Vec<String> = done.notes.iter().map(|n| shown(n)).collect();
        listed(ui, say::NOTES, Icon::Info, t.text_muted, &notes);
    } else if let Some(done) = run.extracted() {
        heading(ui, &say::written_to(&shown(&done.folder)));
        for volume in &done.volumes {
            let mut line = say::volume_written(
                &shown(&volume.name),
                &shown(&volume.path),
                &say::files(volume.files),
                &format::bytes(volume.bytes),
            );
            if volume.skipped > 0 {
                line.push(' ');
                line.push_str(&say::skipped(volume.skipped));
            }
            if volume.unusable_names > 0 {
                line.push(' ');
                line.push_str(&say::unusable(volume.unusable_names));
            }
            plan_line(ui, Icon::Database, t.text_muted, &line, Type::Small);
            ui.add_space(space::XS);
        }
        ui.add_space(space::L);
        let files: Vec<String> = done.files.iter().map(|file| shown(file)).collect();
        listed(ui, say::OTHER_FILES, Icon::File, t.text_muted, &files);
        let warnings: Vec<String> = done.warnings.iter().map(|w| shown(w)).collect();
        listed(ui, say::WARNINGS, Icon::AlertTriangle, t.warning.mark, &warnings);
    } else if let Some(done) = run.wsl_restored() {
        if done.name.is_empty() {
            if !done.location.is_empty() {
                fact(ui, &say::wsl_file(&shown(&done.location)));
            }
        } else {
            fact(ui, &say::wsl_as(&shown(&done.name)));
            if !done.location.is_empty() {
                fact(ui, &say::wsl_disk(&shown(&done.location)));
            }
        }
        if done.replaced {
            fact(ui, say::REPLACED);
        }
        if let Some(user) = &done.opens_as {
            fact(ui, &say::wsl_opens_as(&shown(user)));
        }
        if done.started {
            fact(ui, say::STARTED_ONCE);
        }
        if let Some(path) = &done.safety_copy {
            ui.add_space(space::XS);
            plan_line(
                ui,
                Icon::Archive,
                t.text_muted,
                &say::safety_kept(&shown(path)),
                Type::Small,
            );
        }
        ui.add_space(space::L);
        let warnings: Vec<String> = done.warnings.iter().map(|w| shown(w)).collect();
        listed(ui, say::WARNINGS, Icon::AlertTriangle, t.warning.mark, &warnings);
        let notes: Vec<String> = done.notes.iter().map(|n| shown(n)).collect();
        listed(ui, say::NOTES, Icon::Info, t.text_muted, &notes);
    } else {
        // A result this window cannot read: the warnings it was sent as
        // events are still its own.
        let warnings: Vec<String> = run.warnings().into_iter().map(shown).collect();
        listed(ui, say::WARNINGS, Icon::AlertTriangle, t.warning.mark, &warnings);
    }
}

/// The files that hold what deleted volumes held, whether or not the
/// restore went on to finish: they are there either way.
fn kept_copies(ui: &mut Ui, copies: &[KeptCopy]) {
    let t = theme::tokens(ui.ctx());
    let rows: Vec<String> =
        copies.iter().map(|c| say::volume_kept(&shown(&c.volume), &shown(&c.file))).collect();
    listed(ui, say::VOLUMES_KEPT, Icon::Archive, t.text_muted, &rows);
}

/// What a restore that did not finish left behind, as the daemon listed it.
fn left_behind(ui: &mut Ui, left: &Left) {
    let t = theme::tokens(ui.ctx());
    let made: Vec<String> = left.made.iter().map(thing).collect();
    listed(ui, say::LEFT_MADE, Icon::AlertTriangle, t.warning.mark, &made);
    let removed: Vec<String> = left.removed.iter().map(thing).collect();
    listed(ui, say::LEFT_REMOVED, Icon::MinusCircle, t.danger.mark, &removed);
    kept_copies(ui, &left.safety_copies);
    if left.undone {
        plan_line(ui, Icon::Undo2, t.text_muted, say::UNDONE, Type::Small);
        ui.add_space(space::L);
    } else if !left.made.is_empty() {
        plan_line(ui, Icon::Info, t.text_muted, say::NOT_UNDONE, Type::Small);
        ui.add_space(space::L);
    }
}

/// Every line the daemon has written about this run, oldest first.
fn said(ui: &mut Ui, run: &Run) {
    if run.events.is_empty() {
        return;
    }
    let t = theme::tokens(ui.ctx());
    heading(ui, say::SAID);
    let mut before: Option<&str> = None;
    for event in &run.events {
        // The daemon ends a restore with the sentence it has just said
        // about what was restored.
        if before.replace(event.message.as_str()) == Some(event.message.as_str()) {
            continue;
        }
        let (icon, colour) = match event.severity {
            Severity::Error => (Icon::OctagonX, t.danger.mark),
            Severity::Warning => (Icon::AlertTriangle, t.warning.mark),
            _ => (Icon::Check, t.text_muted),
        };
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = space::M;
            widgets::text(ui, format::clock(event.at), Type::MonoSmall, t.text_muted);
            ui.vertical(|ui| {
                plan_line(ui, icon, colour, &shown(&event.message), Type::Small);
            });
        });
        ui.add_space(space::XS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn containers(choice: RestoreChoice) -> Subject {
        Subject::Containers {
            job: Some("job".into()),
            destination: None,
            snapshot: None,
            engine: None,
            only: None,
            options: ContainerRestoreOptions { choice, ..ContainerRestoreOptions::default() },
        }
    }

    fn answer(replaces: &[&str]) -> Answer {
        Answer::Containers(Box::new(ContainerRestorePlanReply {
            replaces: replaces
                .iter()
                .map(|key| ReplaceRow { key: (*key).to_string(), text: format!("{key} goes.") })
                .collect(),
            ..ContainerRestorePlanReply::default()
        }))
    }

    #[test]
    fn the_first_subject_is_asked_at_once_and_a_change_waits() {
        let mut planner = Planner::default();
        let mut sequence = 0;
        let start = Instant::now();
        let first = containers(RestoreChoice::AsNew);
        let (asked, request) = planner.tick(Some(&first), start, &mut sequence).expect("asked");
        assert_eq!(asked, 1);
        assert_eq!(request.command(), "containers.restore_plan");
        // The same thing again is not a second question.
        assert!(planner.tick(Some(&first), start, &mut sequence).is_none());
        assert!(planner.answer(1, Ok(answer(&[]))));
        assert!(matches!(planner.view(Some(&first)), PlanView::Is(_)));
        assert!(planner.wake_in(start).is_none(), "an answered plan wants nothing");

        // A change: nothing until the pause has passed, and the old answer
        // is not shown for the new choice in the meantime.
        let second = containers(RestoreChoice::Replace);
        assert!(planner.tick(Some(&second), start, &mut sequence).is_none());
        assert!(matches!(planner.view(Some(&second)), PlanView::Asking));
        let early = start + DEBOUNCE - Duration::from_millis(1);
        assert!(planner.tick(Some(&second), early, &mut sequence).is_none());
        let (asked, _) = planner.tick(Some(&second), start + DEBOUNCE, &mut sequence).expect("due");
        assert_eq!(asked, 2);
    }

    #[test]
    fn an_answer_to_a_replaced_question_is_dropped() {
        let mut planner = Planner::default();
        let mut sequence = 0;
        let start = Instant::now();
        let first = containers(RestoreChoice::AsNew);
        planner.tick(Some(&first), start, &mut sequence);
        let second = containers(RestoreChoice::Replace);
        planner.tick(Some(&second), start, &mut sequence);
        let (asked, _) = planner.tick(Some(&second), start + DEBOUNCE, &mut sequence).expect("due");
        assert_eq!(asked, 2);
        // The first question's answer arrives late: it is about choices
        // that are not on screen.
        assert!(!planner.answer(1, Ok(answer(&["container:old"]))));
        assert!(matches!(planner.view(Some(&second)), PlanView::Asking));
        assert!(planner.answer(2, Ok(answer(&[]))));
        assert!(matches!(planner.view(Some(&second)), PlanView::Is(_)));
    }

    #[test]
    fn a_choice_that_lacks_its_value_is_not_asked_about() {
        let mut planner = Planner::default();
        let mut sequence = 0;
        let extract = containers(RestoreChoice::Extract);
        assert_eq!(extract.missing(), Some(Missing::Folder));
        assert!(planner.tick(Some(&extract), Instant::now(), &mut sequence).is_none());
        assert!(matches!(planner.view(Some(&extract)), PlanView::Nothing));
        assert_eq!(sequence, 0);

        let none = Subject::Containers {
            job: None,
            destination: None,
            snapshot: None,
            engine: None,
            only: Some(Vec::new()),
            options: ContainerRestoreOptions::default(),
        };
        assert_eq!(none.missing(), Some(Missing::Container), "no container is not every one");
    }

    #[test]
    fn options_carry_only_what_the_choice_shows() {
        let mut form = ContainersForm {
            container_suffix: String::new(),
            start: true,
            pull: true,
            replace_volumes: true,
            target: " D:\\out ".into(),
            ports: vec![("5432".into(), "5433".into()), ("x".into(), "1".into())],
            ..ContainersForm::default()
        };
        // Replace has no ending field: a cleared one is not what it is
        // refused for.
        form.choice = RestoreChoice::Replace;
        let options = form.options();
        assert_eq!(options.container_suffix, ContainerRestoreOptions::default().container_suffix);
        assert!(options.start && options.pull);
        assert!(!options.replace_volumes, "that goes with volumes only");
        assert_eq!(options.target, None, "a folder goes with extracting");
        assert_eq!(options.ports, BTreeMap::from([(5432, 5433)]));
        assert!(form.ports_unreadable());
        assert!(options.validate().is_ok(), "{:?}", options.validate());

        form.choice = RestoreChoice::VolumesOnly;
        let options = form.options();
        assert!(options.replace_volumes && !options.start && !options.pull);
        assert!(options.ports.is_empty());
        assert!(options.validate().is_ok());

        // Keeping a copy goes with deleting volumes, and with nothing else.
        form.safety_copy = false;
        assert!(!form.options().safety_copy, "volumes are written over, and no copy was asked for");
        form.replace_volumes = false;
        assert!(form.options().safety_copy, "nothing is deleted, so the default is sent");
        form.choice = RestoreChoice::Replace;
        assert!(!form.options().safety_copy);
        form.replace_volumes = true;

        form.choice = RestoreChoice::Extract;
        let options = form.options();
        assert!(options.safety_copy, "an extract deletes nothing");
        assert_eq!(options.target, Some(PathBuf::from("D:\\out")));
        assert!(!options.replace_volumes && !options.pull);

        let mut distro = DistroForm {
            name: " Ubuntu-2 ".into(),
            target: "D:\\ubuntu.tar".into(),
            safety_copy: false,
            ..DistroForm::default()
        };
        let options = distro.options();
        assert_eq!(options.name.as_deref(), Some("Ubuntu-2"));
        assert_eq!(options.target, None);
        assert!(options.safety_copy, "the safety copy goes with replacing");
        distro.choice = WslRestoreChoice::Replace;
        assert!(!distro.options().safety_copy);
        distro.choice = WslRestoreChoice::SaveExport;
        let options = distro.options();
        assert_eq!((options.name, options.location), (None, None));
        assert_eq!(options.target, Some(PathBuf::from("D:\\ubuntu.tar")));
    }

    #[test]
    fn the_word_to_type_is_a_name_when_one_name_stands_for_the_list() {
        let item = |sign: &str, kind: &str, name: &str| PlanItem {
            sign: sign.into(),
            kind: kind.into(),
            name: name.into(),
            from: None,
            detail: String::new(),
            bytes: None,
        };
        let plan = |items: Vec<PlanItem>, replaces: usize| {
            Answer::Containers(Box::new(ContainerRestorePlanReply {
                items,
                replaces: (0..replaces)
                    .map(|n| ReplaceRow { key: format!("k{n}"), text: String::new() })
                    .collect(),
                ..ContainerRestorePlanReply::default()
            }))
        };
        // Nothing is removed: nothing is typed.
        assert_eq!(plan(vec![item("+", "container", "a")], 0).confirm_word(), None);
        // One container and its volume: the container's name.
        let one = plan(vec![item("-", "container", "db"), item("-", "volume", "db_data")], 2);
        assert_eq!(one.confirm_word().as_deref(), Some("db"));
        // One volume on its own: its name.
        let volume = plan(vec![item("-", "volume", "db_data")], 1);
        assert_eq!(volume.confirm_word().as_deref(), Some("db_data"));
        // Two containers: no one name stands for both.
        let two = plan(vec![item("-", "container", "a"), item("-", "container", "b")], 2);
        assert_eq!(two.confirm_word().as_deref(), Some(say::CONFIRM_WORD));
        // A name nobody could type.
        let odd = plan(vec![item("-", "container", "a\nb")], 1);
        assert_eq!(odd.confirm_word().as_deref(), Some(say::CONFIRM_WORD));

        let distro = Answer::Wsl(Box::new(WslRestorePlanReply {
            name: "Ubuntu".into(),
            replaces: vec![ReplaceRow { key: "distro:Ubuntu".into(), text: String::new() }],
            ..WslRestorePlanReply::default()
        }));
        assert_eq!(distro.confirm_word().as_deref(), Some("Ubuntu"));
    }

    #[test]
    fn a_way_out_is_a_control_only_where_the_page_has_one_that_would_change_something() {
        let mut open = Open::new(false, Uuid::nil(), Vec::new(), None);
        assert_eq!(open.control_for("choice=replace"), Some(Apply::Choice(RestoreChoice::Replace)));
        assert_eq!(open.control_for("choice=as_new"), None, "it is already that");
        assert_eq!(open.control_for("start=false"), None, "it is already off");
        assert_eq!(open.control_for("start=true"), Some(Apply::Start(true)));
        assert_eq!(open.control_for("pull=true"), Some(Apply::Pull(true)));
        assert_eq!(open.control_for("ports"), Some(Apply::Ports));
        // Options this page has no control for stay words.
        for unknown in ["safety_copy=true", "name", "subnet", "choice=sideways", "start=maybe"] {
            assert_eq!(open.control_for(unknown), None, "{unknown}");
        }
        open.apply(Apply::Ports);
        assert_eq!(open.containers.ports.len(), 1);
        assert_eq!(open.focus, Some(Focus::Port(0)));
        // The way past too little room for the copies is a control only
        // where volumes are deleted.
        open.apply(Apply::Choice(RestoreChoice::AsNew));
        assert_eq!(open.control_for("safety_copy=false"), None, "nothing is deleted");
        open.apply(Apply::Choice(RestoreChoice::Replace));
        assert_eq!(open.control_for("safety_copy=true"), None, "it is on already");
        assert_eq!(open.control_for("safety_copy=false"), Some(Apply::SafetyCopy(false)));
        open.apply(Apply::SafetyCopy(false));
        assert!(!open.containers.safety_copy && open.distro.safety_copy, "the containers' one");
        assert_eq!(open.control_for("safety_copy=false"), None);

        open.apply(Apply::Choice(RestoreChoice::ImagesOnly));
        assert_eq!(open.control_for("ports"), None, "images have no ports");
        assert_eq!(open.control_for("start=true"), None);

        let mut distro = Open::new(true, Uuid::nil(), Vec::new(), None);
        assert_eq!(distro.control_for("name"), Some(Apply::Name));
        assert_eq!(
            distro.control_for("choice=replace"),
            Some(Apply::WslChoice(WslRestoreChoice::Replace))
        );
        assert_eq!(distro.control_for("safety_copy=false"), None, "that goes with replacing");
        distro.apply(Apply::WslChoice(WslRestoreChoice::Replace));
        assert_eq!(distro.control_for("safety_copy=false"), Some(Apply::SafetyCopy(false)));
        assert_eq!(distro.control_for("ports"), None);
    }

    #[test]
    fn a_run_keeps_its_own_events_once_and_reads_how_it_ended() {
        let id = Uuid::new_v4();
        let mut run = Run::new(id);
        let phase = Event::info("restore.phase", "Restoring shop: Creating the volume.")
            .with_run(id)
            .with_field("phase", "volumes");
        assert!(run.take(&phase));
        assert!(!run.take(&phase), "the same line twice is one line");
        assert!(!run.take(&Event::info("restore.phase", "another run's").with_run(Uuid::new_v4())));
        assert!(!run.take(&Event::info("restore.phase", "no run at all")));
        assert_eq!(run.phase(), Some(("volumes", "Restoring shop: Creating the volume.")));
        assert_eq!(phase_words("volumes"), Some(say::PHASE_VOLUMES));
        assert_eq!(phase_words("defragment"), None);
        assert!(run.live());

        let left = Left {
            safety_copies: Vec::new(),
            made: vec![ThingRow {
                kind: "volume".into(),
                name: "shop_db-restored".into(),
                id: None,
                from: None,
            }],
            removed: Vec::new(),
            undone: false,
        };
        let failed = Event::error("restore.failed", "The engine stopped answering.")
            .with_run(id)
            .with_field("cancelled", false)
            .with_field("left", serde_json::to_value(&left).expect("json"));
        assert!(run.take(&failed));
        assert!(matches!(run.ended(), Some(Ended::Failed(_))));
        assert!(!run.cancelled());
        assert_eq!(run.left(), Some(left));
    }

    #[test]
    fn the_containers_of_a_snapshot_are_offered_only_when_the_tag_names_them_all() {
        let snapshot = |names: &str| SnapshotInfo {
            id: "k1".into(),
            destination_id: Uuid::nil(),
            job_id: None,
            created_at: chrono::Utc::now(),
            source_path: "containers".into(),
            file_count: None,
            total_bytes: None,
            incomplete: false,
            tags: vec![format!("tag:superbackup-containers={names}")],
        };
        let mut form = ContainersForm::default();
        form.hold(Some(&snapshot("shop/db,shop/web")));
        assert_eq!(form.held.len(), 2);
        assert_eq!(form.only(), None, "all of them is not a list");
        form.held[1].1 = false;
        assert_eq!(form.only(), Some(vec!["shop/db".to_string()]));
        // Another snapshot of the same job: what was unticked stays so.
        form.hold(Some(&snapshot("shop/db,shop/web,shop/cache")));
        assert_eq!(form.only(), Some(vec!["shop/db".to_string(), "shop/cache".to_string()]));
        // One container: nothing to pick.
        form.hold(Some(&snapshot("shop/db")));
        assert!(form.held.is_empty() && form.only().is_none());
        // A list cut short to fit the tag.
        form.hold(Some(&snapshot("shop/db,shop/web (+41)")));
        assert!(form.held.is_empty());
    }
}
