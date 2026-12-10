//! The container engines and WSL, as the window knows them.
//!
//! Everything the Containers and WSL sections draw comes from here, and
//! everything here came from the daemon: the window opens no pipe, runs no
//! `docker` and no `wsl` of its own. [`Engines`] keeps the daemon's answers,
//! says what should be asked next ([`Engines::tick`]), and is turned into the
//! smaller picture the sidebar, the engine card and the status bar are drawn
//! from ([`Engines::found`]).
//!
//! Nothing in this file draws, and nothing in it talks to anybody: `tick`
//! returns the requests it wants sent, so the rules about *when* the daemon
//! is asked — which are the rules that decide whether an idle window costs
//! anything — can be tested without a window.
//!
//! # When the daemon is asked
//!
//! * **Once, when the window opens:** which engines there are, the four
//!   listings of the one in use, and the WSL distributions. That is what
//!   makes the sidebar's counts true.
//! * **While a screen that shows containers is in front:** again whenever the
//!   daemon announces a change (see [`Engines::changed`]), and by the clock
//!   every [`SAFETY`] in case an announcement was lost. While the engine in
//!   use does not answer, every [`RETRY`], so that starting it brings the
//!   list back without a key being pressed.
//! * **On `F5`.**
//! * **Otherwise never.** A window showing the dashboard asks nothing about
//!   containers, however long it stays open; its counts are as old as the
//!   last time one of the above happened.
//!
//! # One engine, two addresses
//!
//! An engine that serves both its own pipe and the well-known one is found
//! twice, and the daemon says so by setting `same_as` on the second entry.
//! [`fold`] shows such an engine once. It also announces its changes twice,
//! once under each address; [`Engines::changed`] waits [`SETTLE`] before
//! asking again, so the pair costs one listing and not two.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use superbackup_core::containers::view::{
    ContainerDetail, ContainerRow, DistroKind, DistroRow, DistroRunState, EngineStatus,
    EngineSummary, ImageRow, LogLine, NetworkRow, ProjectRow, VolumeRow, WslAvailability,
};
use superbackup_core::ipc::protocol::{
    ContainerVerb, Reply, Request, TerminalReply, WslDistrosReply,
};

use super::daemon::{EngineListKind, Intent};
use super::sections::{ContainerPrefs, DockerContext, DockerView, EngineState, Found, WslView};

/// How long after an announced change the listing is asked for again. Long
/// enough for the second announcement of a doubled engine to have arrived.
pub const SETTLE: Duration = Duration::from_millis(150);

/// How often a visible list is asked for again whether or not anything was
/// announced.
pub const SAFETY: Duration = Duration::from_secs(30);

/// How often an engine that does not answer is tried again while its screen
/// is in front (`SECTIONS_SPEC.md` §13).
pub const RETRY: Duration = Duration::from_secs(5);

/// A list that has not been refreshed for this long says so in its footer.
pub const STALE_AFTER: Duration = Duration::from_secs(40);

/// How many lines of a container's log are asked for.
pub const LOG_TAIL: u32 = 500;

/// A listing that has not answered after this long is said to be slow: the
/// rows dim and the footer says what is being waited for.
pub const SLOW_AFTER: Duration = Duration::from_secs(3);

// ---------------------------------------------------------------------------
// Engines
// ---------------------------------------------------------------------------

/// One engine, however many addresses it answers at.
#[derive(Debug, Clone)]
pub struct Engine {
    pub summary: EngineSummary,
    /// The other addresses this same engine was found at.
    pub also: Vec<String>,
}

impl Engine {
    /// What it is called in a list: its context, or its label when no
    /// context names it.
    pub fn name(&self) -> &str {
        self.summary.context.as_deref().unwrap_or(&self.summary.label)
    }

    pub fn endpoint(&self) -> &str {
        &self.summary.endpoint
    }

    /// Whether `endpoint` is one of this engine's addresses.
    pub fn answers_at(&self, endpoint: &str) -> bool {
        self.summary.endpoint == endpoint || self.also.iter().any(|a| a == endpoint)
    }

    pub fn ok(&self) -> bool {
        self.summary.status == EngineStatus::Ok
    }

    pub fn state(&self) -> EngineState {
        match self.summary.status {
            EngineStatus::Ok => EngineState::Running,
            EngineStatus::PermissionDenied => EngineState::PermissionDenied,
            EngineStatus::NotRunning | EngineStatus::Unsupported | EngineStatus::Error => {
                EngineState::NotRunning
            }
        }
    }
}

/// The engines as a person should see them: one entry an engine.
///
/// An entry with `same_as` set is the same engine as the entry at that
/// address, and is folded into it. One that points at nothing in the list is
/// kept: showing an engine twice is a blemish, losing one is a fault.
pub fn fold(engines: &[EngineSummary]) -> Vec<Engine> {
    let mut out: Vec<Engine> = engines
        .iter()
        .filter(|e| e.same_as.is_none())
        .map(|e| Engine { summary: e.clone(), also: Vec::new() })
        .collect();
    for double in engines {
        let Some(target) = double.same_as.as_deref() else { continue };
        match out.iter_mut().find(|e| e.summary.endpoint == target) {
            Some(kept) => {
                kept.also.push(double.endpoint.clone());
                // Whichever address `docker` would use, it is this engine.
                kept.summary.current |= double.current;
            }
            None => out.push(Engine { summary: double.clone(), also: Vec::new() }),
        }
    }
    out
}

/// The engine the window looks at.
///
/// The one the `docker` command would use, unless the person chose another in
/// Settings or from the engine card and it still exists.
pub fn chosen<'a>(engines: &'a [Engine], prefs: &ContainerPrefs) -> Option<&'a Engine> {
    if !prefs.follow_context {
        if let Some(name) = prefs.context.as_deref() {
            if let Some(engine) = engines.iter().find(|e| e.name() == name) {
                return Some(engine);
            }
        }
    }
    engines
        .iter()
        .find(|e| e.summary.current)
        .or_else(|| engines.iter().find(|e| e.ok()))
        .or_else(|| engines.first())
}

/// What the Containers screens have to say before any list.
#[derive(Debug, Clone, Copy)]
pub enum Docker<'a> {
    /// Nothing has answered yet.
    Looking,
    /// The daemon could not say. The text is its own.
    Unknown(&'a str),
    /// No engine was found. `service_account`: the daemon runs as a service
    /// account, which cannot see the person's Docker contexts — so this is
    /// not evidence that there is no engine.
    None {
        service_account: bool,
    },
    /// Found, and nothing answers at its address.
    Off(&'a Engine),
    /// Something answers and refuses this account.
    Denied(&'a Engine),
    /// Found, and not something the daemon can talk to. The reason is its own.
    Unusable(&'a Engine),
    Ready(&'a Engine),
}

/// What the WSL screens have to say before any list.
#[derive(Debug, Clone, Copy)]
pub enum Wsl<'a> {
    Looking,
    Unknown(&'a str),
    NotWindows,
    NotInstalled,
    /// The daemon runs as a service account and cannot see the person's
    /// distributions.
    ServiceAccount,
    Failed(&'a str),
    Ready(&'a WslDistrosReply),
}

// ---------------------------------------------------------------------------
// One container's log, and the sizes
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct Logs {
    pub lines: Vec<LogLine>,
    /// There was more than the daemon would send.
    pub truncated: bool,
    pub loading: bool,
    pub loaded: bool,
    pub error: Option<String>,
    pub at: Option<DateTime<Utc>>,
    /// Whether the lines were asked for with the engine's timestamps.
    pub timestamps: bool,
}

/// What is known about a measurement of the engine's disk use.
#[derive(Debug, Clone, Default)]
pub struct Sizes {
    pub measuring: bool,
    pub error: Option<String>,
    pub measured_at: Option<DateTime<Utc>>,
    /// The image layers, counted once.
    pub layers: Option<u64>,
    /// Bytes a container has written outside its volumes, by id.
    pub containers: BTreeMap<String, u64>,
}

/// Which of the window's screens are in front.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Visible {
    /// A screen that shows containers, or the settings page about them.
    pub docker: bool,
    pub wsl: bool,
    /// The listing on screen, when one is.
    pub list: Option<EngineListKind>,
    /// The container whose page is open, by id.
    pub container: Option<String>,
}

// ---------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Engines {
    /// `false` freezes it: nothing is asked and nothing that arrives is kept.
    /// The gallery and the render tests draw a fixture machine this way.
    pub live: bool,
    /// Whether this build has WSL at all. A field so that the WSL screens can
    /// be tested on any platform.
    pub wsl_platform: bool,

    /// The engines question has been answered, or has failed, at least once.
    pub asked: bool,
    pub engines: Vec<Engine>,
    pub notes: Vec<String>,
    /// The `docker` command is where the daemon can see it. Opening a
    /// terminal in a container needs it; nothing else does.
    pub docker_cli: bool,
    pub service_account: bool,
    pub engines_error: Option<String>,
    engines_pending: bool,
    engines_stale: bool,

    /// The address the listings below were asked of.
    pub listed: Option<String>,
    pub containers: Vec<ContainerRow>,
    pub projects: Vec<ProjectRow>,
    pub volumes: Vec<VolumeRow>,
    pub images: Vec<ImageRow>,
    pub networks: Vec<NetworkRow>,
    pub loaded: [bool; 4],
    pub truncated: [bool; 4],
    pending: [bool; 4],
    stale: [bool; 4],
    /// Ask for every stale listing, not only the one on screen.
    sweep: bool,
    /// Why the last listing failed, when it did.
    pub list_error: Option<String>,
    pub refreshed_at: Option<DateTime<Utc>>,
    refreshed: Option<Instant>,
    pub sizes: Sizes,
    sizes_pending: bool,
    sizes_stale: bool,

    pub wsl: Option<WslDistrosReply>,
    pub wsl_error: Option<String>,
    pub wsl_refreshed_at: Option<DateTime<Utc>>,
    wsl_pending: bool,
    wsl_stale: bool,

    pub details: BTreeMap<String, ContainerDetail>,
    pub detail_errors: BTreeMap<String, String>,
    detail_pending: BTreeSet<String>,
    detail_stale: bool,
    pub logs: BTreeMap<String, Logs>,
    /// What is being done to a container right now, by id.
    pub busy: BTreeMap<String, ContainerVerb>,
    /// The last thing that could not be done to a container, and why.
    pub failed: BTreeMap<String, (ContainerVerb, String)>,
    /// A terminal has been asked for and its command has not come back yet:
    /// container ids and distribution names.
    pub terminal_pending: BTreeSet<String>,
    /// Every command handed to the terminal dock, exactly as the daemon gave
    /// it. Kept so that a test can see nothing was done to it on the way.
    pub handed_off: Vec<TerminalReply>,

    relist_at: Option<Instant>,
    safety_at: Option<Instant>,
    waiting_since: Option<Instant>,
    was: (bool, bool),
}

impl Default for Engines {
    fn default() -> Engines {
        Engines::new()
    }
}

impl Engines {
    /// A store that has asked nothing yet and will, on its first tick.
    pub fn new() -> Engines {
        Engines {
            live: true,
            wsl_platform: cfg!(windows),
            asked: false,
            engines: Vec::new(),
            notes: Vec::new(),
            docker_cli: false,
            service_account: false,
            engines_error: None,
            engines_pending: false,
            engines_stale: true,
            listed: None,
            containers: Vec::new(),
            projects: Vec::new(),
            volumes: Vec::new(),
            images: Vec::new(),
            networks: Vec::new(),
            loaded: [false; 4],
            truncated: [false; 4],
            pending: [false; 4],
            stale: [false; 4],
            sweep: false,
            list_error: None,
            refreshed_at: None,
            refreshed: None,
            sizes: Sizes::default(),
            sizes_pending: false,
            sizes_stale: false,
            wsl: None,
            wsl_error: None,
            wsl_refreshed_at: None,
            wsl_pending: false,
            wsl_stale: cfg!(windows),
            details: BTreeMap::new(),
            detail_errors: BTreeMap::new(),
            detail_pending: BTreeSet::new(),
            detail_stale: false,
            logs: BTreeMap::new(),
            busy: BTreeMap::new(),
            failed: BTreeMap::new(),
            terminal_pending: BTreeSet::new(),
            handed_off: Vec::new(),
            relist_at: None,
            safety_at: None,
            waiting_since: None,
            was: (false, false),
        }
    }

    /// A store that asks nothing and keeps what it is given: for fixtures.
    pub fn frozen() -> Engines {
        Engines { live: false, asked: true, ..Engines::new() }
    }

    /// Stop asking, and keep what is here. What a screenshot and a render
    /// test want: the fixture machine, not the mock daemon's.
    pub fn freeze(&mut self) {
        self.live = false;
        self.asked = true;
    }

    /// Say whether this build has WSL. For tests, which must come out the
    /// same on every platform.
    pub fn set_wsl_platform(&mut self, has: bool) {
        self.wsl_platform = has;
        self.wsl_stale = has && self.wsl.is_none();
    }

    // -- what the screens read ---------------------------------------------

    pub fn chosen(&self, prefs: &ContainerPrefs) -> Option<&Engine> {
        chosen(&self.engines, prefs)
    }

    pub fn docker(&self, prefs: &ContainerPrefs) -> Docker<'_> {
        match self.chosen(prefs) {
            Some(engine) => match engine.summary.status {
                EngineStatus::Ok => Docker::Ready(engine),
                EngineStatus::NotRunning => Docker::Off(engine),
                EngineStatus::PermissionDenied => Docker::Denied(engine),
                EngineStatus::Unsupported | EngineStatus::Error => Docker::Unusable(engine),
            },
            None => match &self.engines_error {
                Some(error) => Docker::Unknown(error),
                None if !self.asked => Docker::Looking,
                None => Docker::None { service_account: self.service_account },
            },
        }
    }

    pub fn wsl_state(&self) -> Wsl<'_> {
        if !self.wsl_platform {
            return Wsl::NotWindows;
        }
        match &self.wsl {
            Some(reply) => match reply.availability {
                WslAvailability::Ok => Wsl::Ready(reply),
                WslAvailability::NotInstalled => Wsl::NotInstalled,
                WslAvailability::ServiceAccount => Wsl::ServiceAccount,
                WslAvailability::NotWindows => Wsl::NotWindows,
                WslAvailability::Failed => Wsl::Failed(reply.reason.as_deref().unwrap_or("")),
            },
            None => match &self.wsl_error {
                Some(error) => Wsl::Unknown(error),
                // A fixture that has no WSL has none; it is not waiting.
                None if !self.live => Wsl::NotInstalled,
                None => Wsl::Looking,
            },
        }
    }

    pub fn container(&self, id: &str) -> Option<&ContainerRow> {
        self.containers.iter().find(|c| c.id == id)
    }

    pub fn container_named(&self, name: &str) -> Option<&ContainerRow> {
        self.containers.iter().find(|c| c.name == name)
    }

    pub fn running(&self) -> usize {
        self.containers.iter().filter(|c| is_running(&c.state)).count()
    }

    pub fn distro(&self, name: &str) -> Option<&DistroRow> {
        self.wsl.as_ref().and_then(|w| w.distros.iter().find(|d| d.name == name))
    }

    /// The distributions, as two lists: the person's own, and the ones a
    /// container engine made for itself. With `separate` off they are all in
    /// the first.
    pub fn distros(&self, separate: bool) -> (Vec<&DistroRow>, Vec<&DistroRow>) {
        let Some(reply) = &self.wsl else { return (Vec::new(), Vec::new()) };
        if !separate {
            return (reply.distros.iter().collect(), Vec::new());
        }
        reply.distros.iter().partition(|d| d.kind == DistroKind::User)
    }

    /// Whether the list on screen is older than it should be: the engine is
    /// being watched and has not been listed for [`STALE_AFTER`].
    pub fn is_stale(&self, now: Instant) -> bool {
        self.live && self.refreshed.is_some_and(|at| now.duration_since(at) >= STALE_AFTER)
    }

    /// Something has been asked and has not been answered.
    pub fn waiting(&self) -> bool {
        self.engines_pending || self.pending.iter().any(|p| *p) || self.wsl_pending
    }

    /// A listing was asked for [`SLOW_AFTER`] ago and has not arrived.
    pub fn slow(&self, now: Instant) -> bool {
        self.live && self.waiting_since.is_some_and(|since| now.duration_since(since) >= SLOW_AFTER)
    }

    pub fn is_pending(&self, kind: EngineListKind) -> bool {
        self.pending[kind.index()]
    }

    /// The smaller picture: what the sidebar, the engine card, the status bar
    /// and Settings are drawn from.
    pub fn found(&self, prefs: &ContainerPrefs) -> Found {
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let docker = self.chosen(prefs).map(|engine| {
            let ready =
                engine.ok() && (!self.live || self.listed.as_deref() == Some(engine.endpoint()));
            let counted = ready && (!self.live || self.loaded[EngineListKind::Containers.index()]);
            DockerView {
                engine: engine.summary.product_label.clone(),
                context: engine.name().to_string(),
                endpoint: engine.endpoint().to_string(),
                state: engine.state(),
                counted,
                running: count(self.running()),
                containers: count(self.containers.len()),
                compose: count(self.projects.len()),
                images: count(self.images.len()),
                volumes: count(self.volumes.len()),
                networks: count(self.networks.len()),
                snapshots: 0,
                // Starting an engine is not something the daemon offers, so
                // the window does not offer it either.
                can_start: false,
                contexts: self
                    .engines
                    .iter()
                    .map(|e| DockerContext {
                        name: e.name().to_string(),
                        endpoint: e.endpoint().to_string(),
                        state: e.state(),
                        containers: if counted && e.endpoint() == engine.endpoint() {
                            count(self.containers.len())
                        } else {
                            0
                        },
                    })
                    .collect(),
            }
        });
        let wsl = match self.wsl_state() {
            Wsl::Ready(reply) => {
                let (own, managed) = self.distros(prefs.wsl_skip_managed);
                Some(WslView {
                    version: wsl_major(reply),
                    running: count(
                        own.iter().filter(|d| d.state == DistroRunState::Running).count(),
                    ),
                    distributions: count(own.len()),
                    snapshots: 0,
                    managed: managed.iter().map(|d| d.name.clone()).collect(),
                })
            }
            _ => None,
        };
        Found { docker, wsl, staging: None }
    }

    // -- what changes it ----------------------------------------------------

    /// Ask for everything again: `F5`, and a link that has come back.
    pub fn refresh_all(&mut self) {
        self.engines_stale = true;
        self.stale = [true; 4];
        self.sweep = true;
        self.detail_stale = true;
        self.wsl_stale = self.wsl_platform;
    }

    /// The daemon announced that `engine`'s listing changed; `None` means
    /// announcements were lost, so any may have.
    ///
    /// Nothing is asked here. The listing is asked for [`SETTLE`] later, by
    /// [`Engines::tick`], and a second announcement inside that time — the
    /// other address of the same engine — changes nothing.
    pub fn changed(&mut self, engine: Option<&str>, prefs: &ContainerPrefs, now: Instant) {
        if !self.live {
            return;
        }
        let ours = match (engine, self.chosen(prefs)) {
            (None, _) => true,
            (Some(address), Some(chosen)) => chosen.answers_at(address),
            // An engine appearing where there was none is news too.
            (Some(_), None) => true,
        };
        if !ours {
            // Another engine. Its line in the engine list may have changed.
            self.engines_stale = true;
            return;
        }
        if self.relist_at.is_none() {
            self.relist_at = Some(now + SETTLE);
        }
    }

    /// A container was started, stopped or restarted from here: the list is
    /// out of date now, not in a moment.
    pub fn acted(&mut self) {
        self.stale = [true; 4];
        self.detail_stale = true;
    }

    /// Start a measurement of the engine's disk use.
    pub fn measure(&mut self, prefs: &ContainerPrefs) -> Option<(Intent, Request)> {
        let engine = self.chosen(prefs).filter(|e| e.ok())?.endpoint().to_string();
        self.sizes.measuring = true;
        self.sizes.error = None;
        self.sizes_pending = true;
        Some((
            Intent::EngineSizes,
            Request::ContainersSizes { engine: Some(engine), refresh: Some(true) },
        ))
    }

    /// The requests that should go out now.
    pub fn tick(
        &mut self,
        visible: &Visible,
        prefs: &ContainerPrefs,
        now: Instant,
    ) -> Vec<(Intent, Request)> {
        let mut out = Vec::new();
        if !self.live {
            return out;
        }

        // A screen that has just come to the front shows what is true now.
        if visible.docker && !self.was.0 {
            self.engines_stale = true;
            self.stale = [true; 4];
            self.sweep = true;
            self.detail_stale = true;
        }
        if visible.wsl && !self.was.1 {
            self.wsl_stale = self.wsl_platform;
        }
        self.was = (visible.docker, visible.wsl);

        if !visible.docker {
            // Nobody is looking: an announcement that was waiting is dropped
            // with the subscription that brought it.
            self.relist_at = None;
        }
        if self.relist_at.is_some_and(|at| now >= at) {
            self.relist_at = None;
            self.stale = [true; 4];
            self.detail_stale = true;
            // A measurement announces itself the same way when it lands.
            self.sizes_stale = self.sizes.measuring;
        }

        if visible.docker || visible.wsl {
            match self.safety_at {
                Some(at) if now < at => {}
                Some(_) => {
                    if visible.docker {
                        self.engines_stale = true;
                        self.stale = [true; 4];
                        self.sweep = true;
                        self.detail_stale = true;
                    }
                    if visible.wsl {
                        self.wsl_stale = self.wsl_platform;
                    }
                    self.safety_at = Some(now + self.interval(visible, prefs));
                }
                None => self.safety_at = Some(now + self.interval(visible, prefs)),
            }
        } else {
            self.safety_at = None;
        }

        if self.engines_stale && !self.engines_pending {
            self.engines_stale = false;
            self.engines_pending = true;
            out.push((Intent::Engines, Request::ContainersEngines {}));
        }

        let engine = self.chosen(prefs).filter(|e| e.ok()).map(|e| e.endpoint().to_string());
        if engine != self.listed {
            // Another engine, or none: what was listed is about something
            // else now, and is not shown for a moment under the new name.
            self.listed = engine.clone();
            self.containers.clear();
            self.projects.clear();
            self.volumes.clear();
            self.images.clear();
            self.networks.clear();
            self.loaded = [false; 4];
            self.truncated = [false; 4];
            self.list_error = None;
            self.refreshed = None;
            self.refreshed_at = None;
            self.sizes = Sizes::default();
            self.details.clear();
            self.detail_errors.clear();
            self.logs.clear();
            self.failed.clear();
            self.stale = [engine.is_some(); 4];
            self.sweep = true;
        }
        if let Some(engine) = engine {
            for kind in EngineListKind::ALL {
                let k = kind.index();
                let wanted =
                    self.sweep || kind == EngineListKind::Containers || visible.list == Some(kind);
                if self.stale[k] && !self.pending[k] && wanted {
                    self.stale[k] = false;
                    self.pending[k] = true;
                    let engine = Some(engine.clone());
                    out.push((
                        Intent::EngineList(kind),
                        match kind {
                            EngineListKind::Containers => Request::ContainersList { engine },
                            EngineListKind::Volumes => Request::ContainersVolumes { engine },
                            EngineListKind::Images => Request::ContainersImages { engine },
                            EngineListKind::Networks => Request::ContainersNetworks { engine },
                        },
                    ));
                }
            }
            if let Some(id) = &visible.container {
                let unknown =
                    !self.details.contains_key(id) && !self.detail_errors.contains_key(id);
                if (self.detail_stale || unknown) && !self.detail_pending.contains(id) {
                    self.detail_pending.insert(id.clone());
                    out.push((
                        Intent::ContainerInspect(id.clone()),
                        Request::ContainersInspect { engine: Some(engine.clone()), id: id.clone() },
                    ));
                }
            }
            if self.sizes_stale && !self.sizes_pending {
                self.sizes_pending = true;
                out.push((
                    Intent::EngineSizes,
                    Request::ContainersSizes { engine: Some(engine), refresh: None },
                ));
            }
        }
        self.sweep = false;
        self.detail_stale = false;
        self.sizes_stale = false;

        if self.wsl_stale && !self.wsl_pending {
            self.wsl_stale = false;
            self.wsl_pending = true;
            out.push((Intent::Wsl, Request::WslList {}));
        }
        if !self.pending.iter().any(|p| *p) {
            self.waiting_since = None;
        } else if self.waiting_since.is_none() {
            self.waiting_since = Some(now);
        }
        out
    }

    fn interval(&self, visible: &Visible, prefs: &ContainerPrefs) -> Duration {
        let off = self.chosen(prefs).is_some_and(|e| !e.ok());
        if visible.docker && off {
            RETRY
        } else {
            SAFETY
        }
    }

    /// When [`Engines::tick`] next has something to do by the clock, if it
    /// does. The window sleeps until then.
    pub fn wake_in(&self, now: Instant) -> Option<Duration> {
        if !self.live {
            return None;
        }
        // The moment a listing becomes slow is a moment to redraw, once.
        let slow = self
            .waiting_since
            .filter(|_| self.pending.iter().any(|p| *p))
            .map(|since| since + SLOW_AFTER)
            .filter(|at| *at > now);
        [self.relist_at, self.safety_at, slow]
            .into_iter()
            .flatten()
            .map(|at| at.saturating_duration_since(now))
            .min()
    }

    /// Keep an answer. Returns whether it was one of this store's.
    pub fn apply(&mut self, intent: &Intent, reply: &Reply, at: DateTime<Utc>) -> bool {
        if !self.live {
            return matches!(
                intent,
                Intent::Engines
                    | Intent::EngineList(_)
                    | Intent::EngineSizes
                    | Intent::Wsl
                    | Intent::ContainerInspect(_)
                    | Intent::ContainerLogs(_)
            );
        }
        match (intent, reply) {
            (Intent::Engines, Reply::ContainerEngines(r)) => {
                self.engines = fold(&r.engines);
                self.notes = r.notes.clone();
                self.docker_cli = r.docker_cli;
                self.service_account = r.service_account;
                self.engines_error = None;
                self.engines_pending = false;
                self.asked = true;
            }
            (Intent::EngineList(kind), reply) => {
                let k = kind.index();
                self.pending[k] = false;
                let kept = match reply {
                    Reply::Containers(r) => self.ours(&r.engine),
                    Reply::ContainerVolumes(r) => self.ours(&r.engine),
                    Reply::ContainerImages(r) => self.ours(&r.engine),
                    Reply::ContainerNetworks(r) => self.ours(&r.engine),
                    _ => return true,
                };
                if !kept {
                    // An answer about the engine that was in use a moment
                    // ago. It is not shown under the new one's name.
                    return true;
                }
                match reply {
                    Reply::Containers(r) => {
                        self.containers = r.containers.clone();
                        self.projects = r.projects.clone();
                        self.truncated[k] = r.truncated;
                        // What was being said about a container that is gone
                        // goes with it.
                        let ids: BTreeSet<&str> =
                            self.containers.iter().map(|c| c.id.as_str()).collect();
                        self.failed.retain(|id, _| ids.contains(id.as_str()));
                    }
                    Reply::ContainerVolumes(r) => {
                        if r.sizes_measured_at.is_some()
                            && r.sizes_measured_at != self.sizes.measured_at
                        {
                            self.sizes.measured_at = r.sizes_measured_at;
                            self.sizes.measuring = false;
                        }
                        self.volumes = r.volumes.clone();
                        self.truncated[k] = r.truncated;
                    }
                    Reply::ContainerImages(r) => {
                        self.images = r.images.clone();
                        self.truncated[k] = r.truncated;
                    }
                    Reply::ContainerNetworks(r) => {
                        self.networks = r.networks.clone();
                        self.truncated[k] = r.truncated;
                    }
                    _ => {}
                }
                self.loaded[k] = true;
                if *kind == EngineListKind::Containers {
                    self.list_error = None;
                    self.refreshed_at = Some(at);
                    self.refreshed = Some(Instant::now());
                }
            }
            (Intent::EngineSizes, Reply::ContainerSizes(r)) => {
                self.sizes_pending = false;
                if !self.ours(&r.engine) {
                    return true;
                }
                // A failure ends the wait even though the daemon may be
                // trying again: the screen says why, and stops asking.
                self.sizes.measuring = r.measuring && r.error.is_none();
                self.sizes.error = r.error.clone();
                if let Some(sizes) = &r.sizes {
                    self.sizes.measured_at = r.measured_at;
                    self.sizes.layers = sizes.layers_size;
                    self.sizes.containers = sizes
                        .containers
                        .iter()
                        .filter_map(|c| c.size_rw.map(|bytes| (c.id.clone(), bytes)))
                        .collect();
                    for volume in &mut self.volumes {
                        if let Some(measured) = sizes.volumes.iter().find(|v| v.name == volume.name)
                        {
                            volume.size = measured.size;
                        }
                    }
                }
            }
            (Intent::Wsl, Reply::WslDistros(r)) => {
                self.wsl = Some(r.clone());
                self.wsl_error = None;
                self.wsl_pending = false;
                self.wsl_refreshed_at = Some(at);
            }
            (Intent::ContainerInspect(id), Reply::Container(r)) => {
                self.detail_pending.remove(id);
                self.detail_errors.remove(id);
                self.details.insert(id.clone(), r.container.clone());
            }
            (Intent::ContainerLogs(id), Reply::ContainerLogs(r)) => {
                let logs = self.logs.entry(id.clone()).or_default();
                logs.lines = r.lines.clone();
                logs.truncated = r.truncated;
                logs.loading = false;
                logs.loaded = true;
                logs.error = None;
                logs.at = Some(at);
            }
            _ => return false,
        }
        true
    }

    /// Keep a refusal. Returns whether it was an answer to one of this
    /// store's questions — in which case the screen it belongs to says so,
    /// and nothing else needs to.
    pub fn fail(&mut self, intent: &Intent, message: &str) -> bool {
        match intent {
            Intent::Engines => {
                self.engines_pending = false;
                self.asked = true;
                if self.live {
                    self.engines_error = Some(message.to_string());
                }
            }
            Intent::EngineList(kind) => {
                self.pending[kind.index()] = false;
                if self.live {
                    self.list_error = Some(message.to_string());
                    // Whether the engine is still there is the next thing to
                    // find out, and the engines question is what answers it.
                    self.engines_stale = true;
                }
            }
            Intent::EngineSizes => {
                self.sizes_pending = false;
                self.sizes.measuring = false;
                self.sizes.error = Some(message.to_string());
            }
            Intent::Wsl => {
                self.wsl_pending = false;
                if self.live {
                    self.wsl_error = Some(message.to_string());
                }
            }
            Intent::ContainerInspect(id) => {
                self.detail_pending.remove(id);
                self.detail_errors.insert(id.clone(), message.to_string());
            }
            Intent::ContainerLogs(id) => {
                let logs = self.logs.entry(id.clone()).or_default();
                logs.loading = false;
                logs.error = Some(message.to_string());
            }
            _ => return false,
        }
        true
    }

    fn ours(&self, engine: &str) -> bool {
        match &self.listed {
            Some(listed) => {
                listed == engine
                    || self.engines.iter().any(|e| e.answers_at(listed) && e.answers_at(engine))
            }
            None => false,
        }
    }
}

/// Whether a container's state, as the engine words it, means it is running.
/// A paused container is still running: its processes exist.
pub fn is_running(state: &str) -> bool {
    matches!(state, "running" | "paused" | "restarting")
}

/// `2` from "2.6.1"; from the distributions when WSL does not say; 2
/// otherwise, which is what every installation of the last years is.
fn wsl_major(reply: &WslDistrosReply) -> u32 {
    reply
        .version
        .as_deref()
        .and_then(|v| v.split('.').next())
        .and_then(|major| major.trim().parse::<u32>().ok())
        .or_else(|| reply.distros.iter().filter_map(|d| d.version).max().map(u32::from))
        .unwrap_or(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use superbackup_core::containers::docker::endpoint::{EngineProduct, Source};
    use superbackup_core::ipc::protocol::{ContainerEnginesReply, ContainersReply};

    fn summary(context: &str, endpoint: &str, status: EngineStatus) -> EngineSummary {
        EngineSummary {
            endpoint: endpoint.to_string(),
            context: Some(context.to_string()),
            label: context.to_string(),
            description: None,
            product: EngineProduct::Unknown,
            product_label: EngineProduct::Unknown.label().to_string(),
            source: Source::OtherContext,
            current: false,
            status,
            reason: None,
            version: None,
            api_version: None,
            os: None,
            arch: None,
            same_as: None,
        }
    }

    fn doubled() -> Vec<EngineSummary> {
        let mut own = summary("kiri", "npipe:////./pipe/kiri", EngineStatus::Ok);
        own.current = true;
        let mut well_known = summary("default", "npipe:////./pipe/docker_engine", EngineStatus::Ok);
        well_known.same_as = Some(own.endpoint.clone());
        vec![
            own,
            well_known,
            summary("podman", "npipe:////./pipe/podman", EngineStatus::NotRunning),
        ]
    }

    fn answered(engines: Vec<EngineSummary>) -> Engines {
        let mut store = Engines::new();
        store.set_wsl_platform(false);
        store.apply(
            &Intent::Engines,
            &Reply::ContainerEngines(ContainerEnginesReply {
                engines,
                notes: Vec::new(),
                docker_cli: true,
                service_account: false,
            }),
            Utc::now(),
        );
        store.engines_stale = false;
        store
    }

    fn names(requests: &[(Intent, Request)]) -> Vec<&'static str> {
        requests.iter().map(|(_, r)| r.command()).collect()
    }

    #[test]
    fn an_engine_at_two_addresses_is_one_engine() {
        let engines = fold(&doubled());
        assert_eq!(engines.len(), 2, "{engines:?}");
        assert_eq!(engines[0].name(), "kiri");
        assert_eq!(engines[0].also, vec!["npipe:////./pipe/docker_engine".to_string()]);
        assert!(engines[0].answers_at("npipe:////./pipe/docker_engine"));
        assert!(engines[0].answers_at("npipe:////./pipe/kiri"));
        assert!(!engines[1].answers_at("npipe:////./pipe/kiri"));
    }

    #[test]
    fn the_double_being_the_current_one_makes_the_engine_current() {
        let mut both = doubled();
        both[0].current = false;
        both[1].current = true;
        let engines = fold(&both);
        assert!(engines[0].summary.current);
    }

    #[test]
    fn a_double_of_nothing_is_kept_rather_than_lost() {
        let mut lone = summary("default", "npipe:////./pipe/docker_engine", EngineStatus::Ok);
        lone.same_as = Some("npipe:////./pipe/gone".to_string());
        assert_eq!(fold(&[lone]).len(), 1);
    }

    #[test]
    fn the_engine_in_use_is_dockers_unless_another_was_chosen() {
        let engines = fold(&doubled());
        let mut prefs = ContainerPrefs::default();
        assert_eq!(chosen(&engines, &prefs).map(Engine::name), Some("kiri"));
        prefs.follow_context = false;
        prefs.context = Some("podman".to_string());
        assert_eq!(chosen(&engines, &prefs).map(Engine::name), Some("podman"));
        // A choice that no longer exists falls back to docker's own.
        prefs.context = Some("gone".to_string());
        assert_eq!(chosen(&engines, &prefs).map(Engine::name), Some("kiri"));
    }

    #[test]
    fn the_first_tick_asks_which_engines_there_are_and_then_lists_the_one_in_use() {
        let prefs = ContainerPrefs::default();
        let now = Instant::now();
        let mut store = Engines::new();
        store.set_wsl_platform(true);
        let first = store.tick(&Visible::default(), &prefs, now);
        assert_eq!(names(&first), ["containers.engines", "wsl.list"]);
        // Nothing more until that is answered.
        assert!(store.tick(&Visible::default(), &prefs, now).is_empty());

        let mut store = answered(doubled());
        let lists = store.tick(&Visible::default(), &prefs, now);
        assert_eq!(
            names(&lists),
            ["containers.list", "containers.volumes", "containers.images", "containers.networks"]
        );
        for (_, request) in &lists {
            let json = serde_json::to_value(request).expect("a request is JSON");
            assert!(
                json.to_string().contains("npipe:////./pipe/kiri"),
                "every listing names the engine it is about: {json}"
            );
        }
        assert!(store.tick(&Visible::default(), &prefs, now).is_empty());
    }

    #[test]
    fn a_window_showing_something_else_asks_nothing_however_long_it_waits() {
        let prefs = ContainerPrefs::default();
        let now = Instant::now();
        let mut store = answered(doubled());
        let _ = store.tick(&Visible::default(), &prefs, now);
        store.pending = [false; 4];
        let later = now + Duration::from_secs(3600);
        assert!(store.tick(&Visible::default(), &prefs, later).is_empty());
        assert_eq!(store.wake_in(later), None);
        // An announcement cannot arrive without a subscription; if one did,
        // it is dropped rather than acted on.
        store.changed(Some("npipe:////./pipe/kiri"), &prefs, later);
        assert!(store.tick(&Visible::default(), &prefs, later + SETTLE).is_empty());
    }

    #[test]
    fn two_announcements_for_a_doubled_engine_are_one_listing() {
        let prefs = ContainerPrefs::default();
        let now = Instant::now();
        let visible =
            Visible { docker: true, list: Some(EngineListKind::Containers), ..Visible::default() };
        let mut store = answered(doubled());
        let _ = store.tick(&visible, &prefs, now);
        store.pending = [false; 4];
        store.engines_pending = false;

        store.changed(Some("npipe:////./pipe/kiri"), &prefs, now);
        store.changed(Some("npipe:////./pipe/docker_engine"), &prefs, now);
        assert!(store.tick(&visible, &prefs, now).is_empty(), "not before it has settled");
        assert_eq!(store.wake_in(now), Some(SETTLE));
        let after = store.tick(&visible, &prefs, now + SETTLE);
        assert_eq!(names(&after), ["containers.list"], "one listing, of what is on screen");
        store.pending = [false; 4];
        assert!(store.tick(&visible, &prefs, now + SETTLE).is_empty());
    }

    #[test]
    fn a_visible_list_is_asked_for_again_by_the_clock() {
        let prefs = ContainerPrefs::default();
        let now = Instant::now();
        let visible =
            Visible { docker: true, list: Some(EngineListKind::Volumes), ..Visible::default() };
        let mut store = answered(doubled());
        let _ = store.tick(&visible, &prefs, now);
        store.pending = [false; 4];
        store.engines_pending = false;
        assert_eq!(store.wake_in(now), Some(SAFETY));
        assert!(store.tick(&visible, &prefs, now + SAFETY / 2).is_empty());
        let again = store.tick(&visible, &prefs, now + SAFETY);
        assert_eq!(
            names(&again),
            [
                "containers.engines",
                "containers.list",
                "containers.volumes",
                "containers.images",
                "containers.networks"
            ]
        );
    }

    #[test]
    fn an_engine_that_is_off_is_tried_again_sooner() {
        let prefs = ContainerPrefs::default();
        let now = Instant::now();
        let visible = Visible { docker: true, ..Visible::default() };
        let mut off = summary("desktop-linux", "npipe:////./pipe/dd", EngineStatus::NotRunning);
        off.current = true;
        let mut store = answered(vec![off]);
        let _ = store.tick(&visible, &prefs, now);
        store.engines_pending = false;
        assert_eq!(store.wake_in(now), Some(RETRY));
        assert_eq!(names(&store.tick(&visible, &prefs, now + RETRY)), ["containers.engines"]);
        assert!(matches!(store.docker(&prefs), Docker::Off(_)));
    }

    #[test]
    fn an_answer_about_another_engine_is_not_shown_under_this_ones_name() {
        let prefs = ContainerPrefs::default();
        let mut store = answered(doubled());
        let _ = store.tick(&Visible::default(), &prefs, Instant::now());
        let reply = |engine: &str| {
            Reply::Containers(ContainersReply {
                engine: engine.to_string(),
                containers: Vec::new(),
                projects: Vec::new(),
                truncated: false,
            })
        };
        let intent = Intent::EngineList(EngineListKind::Containers);
        store.apply(&intent, &reply("npipe:////./pipe/podman"), Utc::now());
        assert!(!store.loaded[0]);
        // Either of its own addresses is itself.
        store.apply(&intent, &reply("npipe:////./pipe/docker_engine"), Utc::now());
        assert!(store.loaded[0]);
        assert!(store.found(&prefs).docker.is_some_and(|d| d.counted));
    }

    #[test]
    fn a_frozen_store_asks_nothing_and_keeps_what_it_was_given() {
        let prefs = ContainerPrefs::default();
        let mut store = Engines::frozen();
        store.engines = fold(&doubled());
        let visible = Visible { docker: true, wsl: true, ..Visible::default() };
        assert!(store.tick(&visible, &prefs, Instant::now()).is_empty());
        assert_eq!(store.wake_in(Instant::now()), None);
        store.apply(
            &Intent::Engines,
            &Reply::ContainerEngines(ContainerEnginesReply {
                engines: Vec::new(),
                notes: Vec::new(),
                docker_cli: false,
                service_account: false,
            }),
            Utc::now(),
        );
        assert_eq!(store.engines.len(), 2);
    }

    #[test]
    fn no_engine_under_a_service_account_is_not_no_engine() {
        let prefs = ContainerPrefs::default();
        let mut store = Engines::new();
        store.apply(
            &Intent::Engines,
            &Reply::ContainerEngines(ContainerEnginesReply {
                engines: Vec::new(),
                notes: Vec::new(),
                docker_cli: false,
                service_account: true,
            }),
            Utc::now(),
        );
        assert!(matches!(store.docker(&prefs), Docker::None { service_account: true }));
        assert!(store.found(&prefs).docker.is_none());
    }
}
