//! Containers and WSL distributions, as the daemon serves them.
//!
//! The engine room is `superbackup_core::containers`: it finds engines,
//! speaks their API, parses what `wsl.exe` prints. This file is the part that
//! decides *when* any of that happens and what a client is told about it.
//!
//! ## What a client can cause
//!
//! Listing, inspecting and reading the end of a log; starting, stopping and
//! restarting **one container named by its id**. Nothing here removes,
//! creates, pulls, prunes or executes anything, and no request takes a name,
//! a pattern or a list — see [`container_id`], which every request that
//! touches a container goes through first.
//!
//! ## Which engine
//!
//! A request names its engine with a string, and that string is only ever
//! *matched* against what the daemon found for itself ([`pick`]). It is never
//! connected to. A daemon that opened whatever pipe or port a client named
//! would be a way of making it — as SYSTEM, when it is the service — talk to
//! something of the client's choosing.
//!
//! ## What is said about a container
//!
//! Only what `superbackup_core::containers::view` builds: no environment
//! value, no label value, a command line cut short. The log tail is the one
//! reply made of the container's own text, and it goes nowhere but into that
//! reply: nothing in this file writes a log line, an event or a trace that
//! contains anything a container printed. What *is* traced is the engine's
//! address and a container's id.
//!
//! ## Staying idle
//!
//! Nothing here runs on a timer of its own. Every engine call is made
//! because a request asked for it, with one exception, and that one is
//! opt-in: while at least one client holds a subscription that includes the
//! `containers` topic, [`spawn_watcher`] keeps one event stream open to each
//! engine and turns what arrives into `containers_changed`. When the last
//! such subscription goes, the streams are closed and the task goes back to
//! waiting on a notification — no timer, no socket. See [`COALESCE`],
//! [`RECONNECT`] and [`REDISCOVER`] for the three intervals that exist while
//! somebody *is* watching, and why each is what it is.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use uuid::Uuid;

use chrono::{DateTime, Utc};
use superbackup_core::containers::docker::types::{ContainerInspect, EngineVersion};
use superbackup_core::containers::docker::{
    ApiVersion, Candidate, Client, Discovery, Endpoint, EngineError, LogOptions, Outcome, Source,
};
use superbackup_core::containers::host::{Account, Host, NoHost};
use superbackup_core::containers::term::{self, EngineTarget, TerminalCommand};
use superbackup_core::containers::view::{
    fit, kernel_version, ContainerDetail, ContainerRow, DistroRow, EngineStatus, EngineSummary,
    ImageRow, LogTail, NetworkRow, SizesView, VolumeRow, WslAvailability, WslCapabilityView,
    LIST_BUDGET, LOG_BUDGET, MAX_LOG_TAIL,
};
use superbackup_core::containers::wsl::{self, WslVersion};
use superbackup_core::ipc::protocol::{
    CheckStatus, ContainerActionReply, ContainerEnginesReply, ContainerImagesReply,
    ContainerLogsReply, ContainerNetworksReply, ContainerReply, ContainerSizesReply, ContainerVerb,
    ContainerVolumesReply, ContainersReply, DoctorCheck, TerminalReply, WslDistrosReply,
};
use superbackup_core::ipc::StreamItem;
use superbackup_core::state::Event;
use superbackup_core::{Error, Result};
use tokio::sync::{broadcast, mpsc, Notify};

use super::handler::DaemonHandler;
use super::runtime::{recover, Runtime};

/// How long an engine is given to say that it is there.
///
/// A pipe that does not exist fails at once; this is for the engine whose
/// virtual machine is half asleep. Long enough for that to answer, short
/// enough that a list of engines is not held up by the one that will not.
const PROBE_TIMEOUT: Duration = Duration::from_secs(4);

/// How long a start, stop or restart is waited for before the request is
/// answered with "it may still be working".
///
/// Under the transport's own two-minute limit on a handler, so that the
/// caller gets a sentence about containers and not one about IPC. The engine
/// is not told to give up: a stop that takes longer finishes anyway.
const LIFECYCLE_WAIT: Duration = Duration::from_secs(100);

/// How long a log tail is read for before what has arrived is returned.
const LOG_WAIT: Duration = Duration::from_secs(45);

/// Seconds a container is given to stop when neither the request nor the
/// container says. Docker's own default.
const DEFAULT_STOP_TIMEOUT: u32 = 10;

/// The longest a request may ask a stop to wait before the kill.
///
/// Kept under [`LIFECYCLE_WAIT`] with room for the engine's own slack, so a
/// stop that uses all of it is still answered properly.
const MAX_STOP_TIMEOUT: u32 = 60;

const DEFAULT_LOG_TAIL: u32 = 200;

/// How long after the first change on an engine `containers_changed` is
/// sent.
///
/// Everything that happens in that window is the same notification:
/// `compose up` with thirty services produces ninety events and one of
/// these. Half a second is the figure from the design (and what the engine
/// this was measured against uses in its own window): short enough to feel
/// immediate, long enough to swallow a burst.
const COALESCE: Duration = Duration::from_millis(500);

/// How often an engine that did not answer is tried again **while somebody
/// is watching**.
///
/// Engines are started on demand, and a window showing "not running" should
/// notice when that stops being true without the user pressing anything. A
/// try is one attempt to open a local pipe or socket, which fails
/// immediately when nothing is there.
const RECONNECT: Duration = Duration::from_secs(5);

/// How often the list of engines is looked up again while somebody is
/// watching — a context added, `DOCKER_HOST` changed — and the cadence of
/// the fallback for an engine that has no event stream to offer.
const REDISCOVER: Duration = Duration::from_secs(30);

/// The stream a watching subscriber reads from holds this many items before
/// the slowest reader starts losing the oldest. The same figure as the
/// daemon's main stream, which it mirrors.
const WATCH_CAPACITY: usize = 1024;

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// The last measurement of one engine's sizes.
#[derive(Debug, Clone, Default)]
struct Measurement {
    measuring: bool,
    measured_at: Option<DateTime<Utc>>,
    sizes: Option<SizesView>,
    error: Option<String>,
}

/// What the daemon keeps about containers between requests: which machine
/// it is looking at, who is watching, and the last sizes.
pub struct Containers {
    host: RwLock<Arc<dyn Host>>,
    /// The fan-out for subscriptions that include the `containers` topic.
    ///
    /// It carries *everything* the main stream does, plus
    /// `containers_changed`, so such a subscriber reads one stream like any
    /// other. Being separate is what makes its receiver count mean "somebody
    /// is watching containers", which is the only thing that makes the
    /// daemon hold a connection to an engine open.
    watchers: broadcast::Sender<StreamItem>,
    /// Wakes the watcher when the first subscriber arrives.
    wake: Notify,
    /// Keyed by the engine's address.
    sizes: Mutex<BTreeMap<String, Measurement>>,
    /// The run ids of backups that are working now. What tells recovery a
    /// journal entry is a run's own, in use, and not something a crash left.
    live_backups: Mutex<BTreeSet<String>>,
    /// Held by a containers backup from before it stops anything until
    /// everything is started again, so that two of them never take turns
    /// stopping and starting the same container under each other.
    interrupting: Arc<tokio::sync::Mutex<()>>,
    /// Held while the journal is being acted on, so two recoveries do not
    /// both start the same container.
    recovering: tokio::sync::Mutex<()>,
    /// Restores that are working now, and the way to stop each. A restore
    /// is not a run of a job, so the scheduler does not know it.
    live_restores: Mutex<BTreeMap<Uuid, superbackup_core::engine::CancelToken>>,
}

/// What became of looking for the engine a job names.
pub(super) enum Sought {
    Engine(Box<superbackup_core::containers::backup::Engine>),
    /// It is where it was, and nothing answers there.
    NotRunning,
    /// Nothing this computer has now is at that address or has that context.
    Missing,
}

/// A backup that is working. Dropping it says the run is over.
pub(super) struct LiveBackup {
    containers: Arc<Containers>,
    run_id: String,
}

impl Drop for LiveBackup {
    fn drop(&mut self) {
        recover(&self.containers.live_backups).remove(&self.run_id);
    }
}

/// A restore that is working. Dropping it says the run is over.
pub(super) struct LiveRestore {
    containers: Arc<Containers>,
    run_id: Uuid,
    /// Its entries in the journal are its own while it works, exactly as a
    /// backup's are.
    _journal: LiveBackup,
}

impl Drop for LiveRestore {
    fn drop(&mut self) {
        recover(&self.containers.live_restores).remove(&self.run_id);
    }
}

impl std::fmt::Debug for Containers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Containers")
            .field("watchers", &self.watchers.receiver_count())
            .finish_non_exhaustive()
    }
}

/// An engine a request resolved to, connected.
struct Resolved {
    candidate: Candidate,
    endpoint: Endpoint,
    /// The address as `containers.engines` gives it; echoed in every reply.
    url: String,
    client: Client,
}

impl Containers {
    /// Starts out looking at [`NoHost`]: a daemon that has not been told
    /// which machine it is on sees no engine and runs nothing.
    pub fn new() -> Arc<Containers> {
        let (watchers, _) = broadcast::channel(WATCH_CAPACITY);
        Arc::new(Containers {
            host: RwLock::new(Arc::new(NoHost)),
            watchers,
            wake: Notify::new(),
            sizes: Mutex::new(BTreeMap::new()),
            live_backups: Mutex::new(BTreeSet::new()),
            interrupting: Arc::new(tokio::sync::Mutex::new(())),
            recovering: tokio::sync::Mutex::new(()),
            live_restores: Mutex::new(BTreeMap::new()),
        })
    }

    // ------------------------------------------------------------------
    // What a backup needs of this
    // ------------------------------------------------------------------

    /// The machine being looked at.
    pub(super) fn machine(&self) -> Arc<dyn Host> {
        self.host()
    }

    /// Whether this is a service account, which sees none of a person's
    /// engines or distributions.
    pub(super) fn is_service(&self) -> bool {
        self.host().account() == Account::Service
    }

    /// The engine a job names, connected.
    ///
    /// By address among the engines found here, then by the context it was
    /// chosen under — a context can be pointed somewhere new, and the job
    /// meant "my Docker", not a pipe's name. Like every other request, this
    /// only ever matches: the job's address is never dialled.
    pub(super) async fn engine_for(
        &self,
        wanted: &superbackup_core::model::EngineRef,
    ) -> Result<Sought> {
        let discovery = self.host().discover();
        let at_address = |c: &&Candidate| {
            c.address == wanted.endpoint
                || c.endpoint.as_ref().is_ok_and(|endpoint| endpoint.url() == wanted.endpoint)
        };
        let by_context = |c: &&Candidate| {
            wanted.context.as_deref().is_some_and(|name| c.context.as_deref() == Some(name))
        };
        let Some(candidate) = discovery
            .candidates
            .iter()
            .find(at_address)
            .or_else(|| discovery.candidates.iter().find(by_context))
        else {
            return Ok(Sought::Missing);
        };
        match connect(candidate).await {
            Ok(resolved) => {
                Ok(Sought::Engine(Box::new(superbackup_core::containers::backup::Engine {
                    client: resolved.client,
                    url: resolved.url,
                    context: candidate.context.clone(),
                    product: candidate.product,
                    label: if wanted.label.trim().is_empty() {
                        candidate.label.clone()
                    } else {
                        shown(&wanted.label)
                    },
                })))
            }
            Err(e) if e.is_not_running() => Ok(Sought::NotRunning),
            Err(e) => Err(e.into()),
        }
    }

    /// A connection to the engine at exactly this address, when one of the
    /// engines found here is there and answers. For recovery, whose
    /// addresses come out of a file: they are matched, never dialled.
    pub(super) async fn client_at(&self, url: &str) -> Option<Client> {
        let discovery = self.host().discover();
        let candidate = discovery
            .candidates
            .iter()
            .find(|c| c.endpoint.as_ref().is_ok_and(|endpoint| endpoint.url() == url))?;
        connect(candidate).await.ok().map(|resolved| resolved.client)
    }

    /// The engine a restore request means, connected: the one it names, or
    /// — when it names none — the one the `docker` command would use.
    /// Matched against the engines found here, like every other request.
    pub(super) async fn engine_asked(
        &self,
        asked: Option<&str>,
    ) -> Result<superbackup_core::containers::backup::Engine> {
        let resolved = self.engine(asked).await?;
        Ok(superbackup_core::containers::backup::Engine {
            client: resolved.client,
            url: resolved.url,
            context: resolved.candidate.context.clone(),
            product: resolved.candidate.product,
            label: resolved.candidate.label.clone(),
        })
    }

    /// Say a restore is working, until what this returns is dropped.
    pub(super) fn begin_restore(
        self: &Arc<Self>,
        run_id: Uuid,
        cancel: superbackup_core::engine::CancelToken,
    ) -> LiveRestore {
        recover(&self.live_restores).insert(run_id, cancel);
        LiveRestore {
            containers: Arc::clone(self),
            run_id,
            _journal: self.begin_backup(&run_id.to_string()),
        }
    }

    /// Ask a restore that is working to stop. `false` when none has that id.
    pub(super) fn stop_restore(&self, run_id: &Uuid) -> bool {
        match recover(&self.live_restores).get(run_id) {
            Some(cancel) => {
                cancel.cancel(superbackup_core::engine::CancelReason::Requested);
                true
            }
            None => false,
        }
    }

    /// Ask every restore that is working to stop, and say which they were.
    pub(super) fn stop_restores(&self) -> Vec<Uuid> {
        let live = recover(&self.live_restores);
        for cancel in live.values() {
            cancel.cancel(superbackup_core::engine::CancelReason::Requested);
        }
        live.keys().copied().collect()
    }

    /// Say a backup is working, until what this returns is dropped.
    pub(super) fn begin_backup(self: &Arc<Self>, run_id: &str) -> LiveBackup {
        recover(&self.live_backups).insert(run_id.to_string());
        LiveBackup { containers: Arc::clone(self), run_id: run_id.to_string() }
    }

    pub(super) fn is_live(&self, run_id: &str) -> bool {
        recover(&self.live_backups).contains(run_id)
    }

    /// The turn to stop things. See the field.
    pub(super) fn interrupting(&self) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(&self.interrupting)
    }

    pub(super) async fn recovering(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.recovering.lock().await
    }

    /// Point the daemon at a machine. Production gives it the real one once,
    /// at start; tests give it one made of canned answers.
    pub fn install_host(&self, host: Arc<dyn Host>) {
        *self.host.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = host;
        recover(&self.sizes).clear();
    }

    fn host(&self) -> Arc<dyn Host> {
        Arc::clone(&self.host.read().unwrap_or_else(|poisoned| poisoned.into_inner()))
    }

    // ------------------------------------------------------------------
    // The watching subscribers
    // ------------------------------------------------------------------

    /// A receiver for a subscription that asked for the `containers` topic.
    /// Holding it is what keeps the watcher running.
    pub fn watch(&self) -> broadcast::Receiver<StreamItem> {
        let receiver = self.watchers.subscribe();
        self.wake.notify_one();
        receiver
    }

    /// Whether anybody holds such a subscription now.
    pub fn watched(&self) -> bool {
        self.watchers.receiver_count() > 0
    }

    /// Mirror an item of the main stream to the watching subscribers, when
    /// there are any.
    pub fn forward(&self, item: &StreamItem) {
        if self.watched() {
            let _ = self.watchers.send(item.clone());
        }
    }

    /// Tell the watching subscribers an engine's listing changed.
    fn changed(&self, engine: &str) {
        if self.watched() {
            let _ = self.watchers.send(StreamItem::containers_changed(engine));
        }
    }

    // ------------------------------------------------------------------
    // Engines
    // ------------------------------------------------------------------

    pub async fn engines(&self) -> ContainerEnginesReply {
        let host = self.host();
        let discovery = host.discover();
        let engines = probe_all(&discovery).await;
        ContainerEnginesReply {
            engines,
            notes: discovery.notes,
            docker_cli: host.docker_cli(),
            service_account: host.account() == Account::Service,
        }
    }

    /// The engine a request means, connected.
    async fn engine(&self, asked: Option<&str>) -> Result<Resolved> {
        let host = self.host();
        let discovery = host.discover();
        let service = host.account() == Account::Service;

        if let Some(name) = asked.map(str::trim).filter(|n| !n.is_empty()) {
            let candidate = pick(&discovery, name).ok_or_else(|| {
                Error::Validation(format!(
                    "No Docker engine called {} was found. `containers.engines` lists the ones \
                     that were.",
                    shown(name)
                ))
            })?;
            return connect(candidate).await.map_err(Error::from);
        }

        let Some(first) = discovery.candidates.first() else {
            return Err(Error::Platform(no_engine_sentence(service)));
        };
        // Something named this engine — the environment or a context — so it
        // is the one the `docker` command would use, running or not, and the
        // answer is about *it*.
        if first.source != Source::WellKnown {
            return connect(first).await.map_err(Error::from);
        }
        // Nothing named one. Then the answer is whichever of the usual
        // places has an engine in it.
        let mut last: Option<EngineError> = None;
        for candidate in &discovery.candidates {
            match connect(candidate).await {
                Ok(resolved) => return Ok(resolved),
                Err(e) if e.is_not_running() => {}
                Err(e) => last = Some(e),
            }
        }
        match last {
            // One of them was there and refused: that is the useful thing to
            // say, not "none is running".
            Some(e) => Err(e.into()),
            None => Err(Error::Platform(format!(
                "No Docker engine is running. {}",
                if service { SERVICE_ENGINE_NOTE } else { "Start one and try again." }
            ))),
        }
    }

    // ------------------------------------------------------------------
    // Listings
    // ------------------------------------------------------------------

    pub async fn list(&self, engine: Option<String>) -> Result<ContainersReply> {
        let engine = self.engine(engine.as_deref()).await?;
        let containers = engine.client.containers(true).await?;
        let mut rows: Vec<ContainerRow> = containers.iter().map(ContainerRow::of).collect();
        let mut projects = superbackup_core::containers::view::project_rows(&containers);
        let cut_rows = fit(&mut rows, LIST_BUDGET);
        let cut_projects = fit(&mut projects, LIST_BUDGET / 2);
        Ok(ContainersReply {
            engine: engine.url,
            containers: rows,
            projects,
            truncated: cut_rows || cut_projects,
        })
    }

    pub async fn inspect(&self, engine: Option<String>, id: String) -> Result<ContainerReply> {
        let id = container_id(&id)?;
        let engine = self.engine(engine.as_deref()).await?;
        let inspect = engine.client.inspect_container(&id).await?;
        same_container(&inspect, &id)?;
        Ok(ContainerReply { engine: engine.url, container: ContainerDetail::of(&inspect) })
    }

    pub async fn volumes(&self, engine: Option<String>) -> Result<ContainerVolumesReply> {
        let engine = self.engine(engine.as_deref()).await?;
        let (volumes, containers) =
            tokio::join!(engine.client.volumes(), engine.client.containers(true));
        let (volumes, containers) = (volumes?, containers?);
        let measured = recover(&self.sizes).get(&engine.url).cloned().unwrap_or_default();
        let mut rows: Vec<VolumeRow> = volumes
            .iter()
            .map(|volume| VolumeRow::of(volume, &containers, measured.sizes.as_ref()))
            .collect();
        rows.sort_by(|a, b| a.name.cmp(&b.name));
        let truncated = fit(&mut rows, LIST_BUDGET);
        Ok(ContainerVolumesReply {
            engine: engine.url,
            volumes: rows,
            sizes_measured_at: measured.sizes.as_ref().and(measured.measured_at),
            truncated,
        })
    }

    pub async fn images(&self, engine: Option<String>) -> Result<ContainerImagesReply> {
        let engine = self.engine(engine.as_deref()).await?;
        let (images, containers) =
            tokio::join!(engine.client.images(), engine.client.containers(true));
        let (images, containers) = (images?, containers?);
        let mut rows: Vec<ImageRow> =
            images.iter().map(|image| ImageRow::of(image, &containers)).collect();
        let truncated = fit(&mut rows, LIST_BUDGET);
        Ok(ContainerImagesReply { engine: engine.url, images: rows, truncated })
    }

    pub async fn networks(&self, engine: Option<String>) -> Result<ContainerNetworksReply> {
        let engine = self.engine(engine.as_deref()).await?;
        let (networks, containers) =
            tokio::join!(engine.client.networks(), engine.client.containers(true));
        let (networks, containers) = (networks?, containers?);
        let mut rows: Vec<NetworkRow> =
            networks.iter().map(|network| NetworkRow::of(network, &containers)).collect();
        rows.sort_by(|a, b| a.name.cmp(&b.name));
        let truncated = fit(&mut rows, LIST_BUDGET);
        Ok(ContainerNetworksReply { engine: engine.url, networks: rows, truncated })
    }

    /// The last measurement, starting one when there is none or one was
    /// asked for. Never waits for it.
    pub async fn sizes(
        self: &Arc<Self>,
        engine: Option<String>,
        refresh: bool,
    ) -> Result<ContainerSizesReply> {
        let engine = self.engine(engine.as_deref()).await?;
        let start = {
            let mut cache = recover(&self.sizes);
            let entry = cache.entry(engine.url.clone()).or_default();
            let wanted = refresh || entry.sizes.is_none();
            // One at a time per engine: the call walks every volume, and a
            // second one while the first runs would only make both slower.
            let start = wanted && !entry.measuring;
            if start {
                entry.measuring = true;
            }
            start
        };
        if start {
            let this = Arc::clone(self);
            let client = engine.client.clone();
            let url = engine.url.clone();
            tokio::spawn(async move {
                let result = client.disk_usage().await;
                {
                    let mut cache = recover(&this.sizes);
                    let entry = cache.entry(url.clone()).or_default();
                    entry.measuring = false;
                    match result {
                        Ok(usage) => {
                            entry.sizes = Some(SizesView::of(&usage));
                            entry.measured_at = Some(Utc::now());
                            entry.error = None;
                        }
                        Err(e) => entry.error = Some(e.to_string()),
                    }
                }
                // Whoever is watching has volume sizes to fill in now.
                this.changed(&url);
            });
        }
        let measured = recover(&self.sizes).get(&engine.url).cloned().unwrap_or_default();
        let mut sizes = measured.sizes;
        let mut truncated = false;
        if let Some(sizes) = &mut sizes {
            truncated |= fit(&mut sizes.volumes, LIST_BUDGET / 2);
            truncated |= fit(&mut sizes.containers, LIST_BUDGET / 2);
        }
        Ok(ContainerSizesReply {
            engine: engine.url,
            measuring: measured.measuring,
            measured_at: sizes.as_ref().and(measured.measured_at),
            sizes,
            error: measured.error,
            truncated,
        })
    }

    // ------------------------------------------------------------------
    // One container
    // ------------------------------------------------------------------

    /// Start, stop or restart exactly one container.
    pub async fn act(
        &self,
        engine: Option<String>,
        id: String,
        verb: ContainerVerb,
        timeout_secs: Option<u32>,
    ) -> Result<ContainerActionReply> {
        let id = container_id(&id)?;
        let engine = self.engine(engine.as_deref()).await?;
        // Looked at first, for three things: that the id names one container
        // and it is the one the engine will act on; its full id, which is
        // what is acted on; and how long its author wants it given to stop.
        let before = engine.client.inspect_container(&id).await?;
        let full = same_container(&before, &id)?;
        let name = before.name().to_string();
        let timeout = stop_timeout(timeout_secs, before.details.config.stop_timeout);

        let client = &engine.client;
        let work = async {
            match verb {
                ContainerVerb::Start => client.start(&full).await.map(|o| o == Outcome::Changed),
                ContainerVerb::Stop => {
                    client.stop(&full, timeout).await.map(|o| o == Outcome::Changed)
                }
                ContainerVerb::Restart => client.restart(&full, timeout).await.map(|()| true),
            }
        };
        let changed = match tokio::time::timeout(LIFECYCLE_WAIT, work).await {
            Ok(outcome) => outcome?,
            Err(_) => {
                return Err(Error::Platform(format!(
                    "The engine had not finished {} {name} after {} seconds. It may still be \
                     working on it; list the containers again to see.",
                    verb_ing(verb),
                    LIFECYCLE_WAIT.as_secs()
                )));
            }
        };

        let state = match client.inspect_container(&full).await {
            Ok(after) => after.details.state.status.to_ascii_lowercase(),
            // Created with `--rm`: the engine deleted it when it stopped.
            Err(EngineError::NotFound { .. }) => "removed".to_string(),
            Err(_) => "unknown".to_string(),
        };
        tracing::info!(
            engine = %engine.url,
            container = %&full[..full.len().min(12)],
            action = ?verb,
            changed,
            state = %state,
            "container lifecycle request"
        );
        Ok(ContainerActionReply {
            engine: engine.url,
            id: full,
            name,
            action: verb,
            changed,
            state,
        })
    }

    /// The end of one container's log. The text goes into the reply and
    /// nowhere else.
    pub async fn logs(
        &self,
        engine: Option<String>,
        id: String,
        tail: Option<u32>,
        timestamps: Option<bool>,
    ) -> Result<ContainerLogsReply> {
        let id = container_id(&id)?;
        let tail = tail.unwrap_or(DEFAULT_LOG_TAIL).min(MAX_LOG_TAIL);
        let timestamps = timestamps.unwrap_or(false);
        let engine = self.engine(engine.as_deref()).await?;
        let inspect = engine.client.inspect_container(&id).await?;
        let full = same_container(&inspect, &id)?;

        let mut assembled = LogTail::new(LOG_BUDGET, timestamps);
        let mut ran_out_of_time = false;
        if tail > 0 {
            let options = LogOptions { tail: Some(tail), follow: false, timestamps };
            let deadline = tokio::time::Instant::now() + LOG_WAIT;
            let mut stream = engine.client.logs(&full, &options).await?;
            loop {
                match tokio::time::timeout_at(deadline, stream.next()).await {
                    Ok(Ok(Some(chunk))) => assembled.push(&chunk),
                    Ok(Ok(None)) => break,
                    Ok(Err(e)) => return Err(e.into()),
                    Err(_) => {
                        ran_out_of_time = true;
                        break;
                    }
                }
            }
        }
        let (mut lines, cut) = assembled.finish();
        // An engine that ignored `tail` is held to it here.
        let keep = usize::try_from(tail).unwrap_or(usize::MAX);
        if lines.len() > keep {
            lines.drain(..lines.len() - keep);
        }
        Ok(ContainerLogsReply {
            engine: engine.url,
            id: full,
            name: inspect.name().to_string(),
            lines,
            truncated: cut || ran_out_of_time,
        })
    }

    /// The argument list that is a shell inside one running container.
    pub async fn terminal(&self, engine: Option<String>, id: String) -> Result<TerminalReply> {
        let id = container_id(&id)?;
        let engine = self.engine(engine.as_deref()).await?;
        let inspect = engine.client.inspect_container(&id).await?;
        let full = same_container(&inspect, &id)?;
        let name = inspect.name().to_string();
        if !inspect.details.state.running {
            return Err(Error::Validation(format!(
                "{name} is not running, so there is nothing to open a terminal in. Start it first."
            )));
        }
        let windows = inspect.details.platform.eq_ignore_ascii_case("windows");
        let by_address = EngineTarget::Host(engine.endpoint.clone());
        // By context when the engine was found through one, because the
        // context is what the user's own `docker` knows it by. A context
        // name the builder will not put on a command line falls back to the
        // address, which is always safe to.
        let command = match &engine.candidate.context {
            Some(context) => term::container_shell(
                &EngineTarget::Context(context.clone()),
                &full,
                &name,
                windows,
            )
            .or_else(|_| term::container_shell(&by_address, &full, &name, windows)),
            None => term::container_shell(&by_address, &full, &name, windows),
        }
        .map_err(|e| Error::Validation(e.to_string()))?;
        Ok(terminal_reply(command))
    }

    // ------------------------------------------------------------------
    // WSL
    // ------------------------------------------------------------------

    pub async fn wsl(&self) -> WslDistrosReply {
        let host = self.host();
        wsl_report(host.as_ref()).await
    }

    /// The argument list that is a shell in one distribution.
    pub fn wsl_terminal(&self, name: &str, user: Option<&str>) -> Result<TerminalReply> {
        if !self.host().has_wsl() {
            return Err(Error::Platform(
                "WSL is part of Windows; there is no distribution to open a terminal in here."
                    .to_string(),
            ));
        }
        let command = term::wsl_shell(name, user).map_err(|e| Error::Validation(e.to_string()))?;
        Ok(terminal_reply(command))
    }

    // ------------------------------------------------------------------
    // Doctor
    // ------------------------------------------------------------------

    /// What `doctor` says about engines and WSL.
    ///
    /// Nothing here can fail a `doctor` run: not having Docker, or WSL, is
    /// not something wrong with a backup program's installation. An engine
    /// that is there and will not talk is a warning; one that is simply off
    /// is `skipped`, with the reason.
    pub async fn doctor_checks(&self) -> Vec<DoctorCheck> {
        let host = self.host();
        let service = host.account() == Account::Service;
        let discovery = host.discover();
        let engines = probe_all(&discovery).await;
        let mut checks = Vec::new();

        if service {
            let mut c = check(
                "containers.account",
                "superbackup can see this user's containers and WSL distributions",
                CheckStatus::Warn,
            );
            c.detail = Some(SERVICE_ACCOUNT_DETAIL.to_string());
            c.hint = Some(SERVICE_ACCOUNT_HINT.to_string());
            checks.push(c);
        }

        if engines.is_empty() {
            let mut c = check("containers.engine", "Docker engine", CheckStatus::Skipped);
            c.detail = Some(no_engine_sentence(service));
            checks.push(c);
        }
        for (index, engine) in engines.iter().enumerate() {
            let id = format!("containers.engine.{}", index + 1);
            let title = format!("Docker engine: {}", engine.label);
            let c = match engine.status {
                EngineStatus::Ok => {
                    let mut c = check(&id, &title, CheckStatus::Pass);
                    c.detail = Some(format!(
                        "{} {}, API {}, at {}{}.{}",
                        engine.product_label,
                        engine.version.as_deref().unwrap_or("of an unknown version"),
                        engine.api_version.as_deref().unwrap_or("?"),
                        engine.endpoint,
                        if engine.current { " (the one `docker` uses)" } else { "" },
                        match &engine.same_as {
                            Some(other) => format!(" The same engine as the one at {other}."),
                            None => String::new(),
                        }
                    ));
                    c
                }
                EngineStatus::NotRunning => {
                    let mut c = check(&id, &title, CheckStatus::Skipped);
                    c.detail = Some(format!(
                        "Not running ({}). That is ordinary for an engine that is started when \
                         it is wanted.",
                        engine.endpoint
                    ));
                    c
                }
                EngineStatus::PermissionDenied
                | EngineStatus::Unsupported
                | EngineStatus::Error => {
                    let mut c = check(&id, &title, CheckStatus::Warn);
                    c.detail = engine.reason.clone();
                    if engine.status == EngineStatus::PermissionDenied && service {
                        c.hint = Some(SERVICE_ACCOUNT_HINT.to_string());
                    }
                    c
                }
            };
            checks.push(c);
        }
        if !discovery.notes.is_empty() {
            let mut c = check(
                "containers.discovery",
                "Docker's configuration could be read",
                CheckStatus::Warn,
            );
            c.detail = Some(discovery.notes.join(" "));
            checks.push(c);
        }

        if !engines.is_empty() {
            let title = "The docker command is installed";
            let c = if host.docker_cli() {
                check("containers.docker_cli", title, CheckStatus::Pass)
            } else {
                let answering = engines.iter().any(|e| e.status == EngineStatus::Ok);
                let mut c = check(
                    "containers.docker_cli",
                    title,
                    if answering { CheckStatus::Warn } else { CheckStatus::Skipped },
                );
                c.detail = Some(
                    "It was not found on the PATH superbackup runs with. Listing containers \
                     does not need it; opening a terminal in one does."
                        .to_string(),
                );
                c
            };
            checks.push(c);
        }

        if host.has_wsl() {
            checks.extend(wsl_checks(&wsl_report(host.as_ref()).await));
        }
        checks
    }
}

// ---------------------------------------------------------------------------
// Pure pieces
// ---------------------------------------------------------------------------

const SERVICE_ENGINE_NOTE: &str =
    "superbackup is running as a system service, which cannot read a user's Docker contexts, so \
     only engines at the usual addresses were looked for.";

const SERVICE_ACCOUNT_DETAIL: &str =
    "superbackup is running as a system service. Docker contexts and WSL distributions belong \
     to a user's account, so from here only engines at the usual addresses can be found, and no \
     WSL distribution can be seen at all. Engines that run inside a user's session also only \
     exist while that user is logged in.";

const SERVICE_ACCOUNT_HINT: &str =
    "To work with containers and WSL, use the tray application, or install the service under \
     your own account.";

const WSL_SERVICE_ACCOUNT: &str =
    "superbackup is running as a system service, and WSL distributions belong to the user who \
     installed them, so none can be seen from here. This does not mean there are none. Use the \
     tray application, or install the service under your own account, to list them.";

fn no_engine_sentence(service: bool) -> String {
    if service {
        format!("No Docker engine was found. {SERVICE_ENGINE_NOTE}")
    } else {
        "No Docker engine was found on this machine.".to_string()
    }
}

fn check(id: &str, title: &str, status: CheckStatus) -> DoctorCheck {
    DoctorCheck {
        id: id.to_string(),
        title: title.to_string(),
        status,
        detail: None,
        hint: None,
        fixable: false,
    }
}

fn verb_ing(verb: ContainerVerb) -> &'static str {
    match verb {
        ContainerVerb::Start => "starting",
        ContainerVerb::Stop => "stopping",
        ContainerVerb::Restart => "restarting",
    }
}

fn verb_past(verb: ContainerVerb) -> &'static str {
    match verb {
        ContainerVerb::Start => "started",
        ContainerVerb::Stop => "stopped",
        ContainerVerb::Restart => "restarted",
    }
}

/// Something a client sent, cut down to what is fit to quote back.
fn shown(text: &str) -> String {
    let cleaned: String = text.chars().filter(|c| !c.is_control()).take(80).collect();
    format!("`{cleaned}`")
}

/// The one way a container is named: 12 to 64 hex digits.
///
/// Not a name — a name can be given to a different container between the
/// moment a list was drawn and the moment a button was pressed, and an id
/// cannot. Not a pattern, not a list, not `all`: there is no spelling of
/// "every container" that gets past this, which is the point.
pub fn container_id(id: &str) -> Result<String> {
    let id = id.trim();
    if (12..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(id.to_ascii_lowercase())
    } else {
        Err(Error::Validation(format!(
            "{} is not a container id. Give the id from `containers.list`: 12 to 64 hex digits, \
             not a name.",
            shown(id)
        )))
    }
}

/// The full id of the container the engine answered with, having checked
/// that it is the one that was asked for.
///
/// An engine resolves what it is given as an id, then as a *name*, then as
/// the beginning of an id. Twelve hex digits can be somebody's container
/// name. So the answer is checked against the question, and a container
/// whose id does not begin with what was asked is not acted on.
fn same_container(inspect: &ContainerInspect, asked: &str) -> Result<String> {
    let full = inspect.details.id.to_ascii_lowercase();
    if full.starts_with(asked) && full.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(full)
    } else {
        Err(Error::Validation(format!(
            "The engine answered {} with a different container, so nothing was done.",
            shown(asked)
        )))
    }
}

/// Seconds to give a container before the kill: what was asked, else what
/// its author set, else Docker's default — and never more than the cap.
fn stop_timeout(asked: Option<u32>, containers_own: Option<i64>) -> u32 {
    asked
        .or_else(|| containers_own.and_then(|seconds| u32::try_from(seconds).ok()))
        .unwrap_or(DEFAULT_STOP_TIMEOUT)
        .min(MAX_STOP_TIMEOUT)
}

/// The engine a client's string names, among the ones that were found.
///
/// By address first, then by context name, then by label, and the first
/// match in rank order wins. Matching is all this does: the string is never
/// parsed as an address and never connected to.
pub fn pick<'a>(discovery: &'a Discovery, name: &str) -> Option<&'a Candidate> {
    let candidates = &discovery.candidates;
    let by_address = candidates.iter().find(|c| {
        c.address == name || c.endpoint.as_ref().is_ok_and(|endpoint| endpoint.url() == name)
    });
    by_address
        .or_else(|| candidates.iter().find(|c| c.context.as_deref() == Some(name)))
        .or_else(|| candidates.iter().find(|c| c.label.eq_ignore_ascii_case(name)))
}

async fn connect(candidate: &Candidate) -> std::result::Result<Resolved, EngineError> {
    let endpoint = match &candidate.endpoint {
        Ok(endpoint) => endpoint.clone(),
        Err(refusal) => return Err(EngineError::Unsupported { reason: refusal.to_string() }),
    };
    let client = within(PROBE_TIMEOUT, Client::connect(endpoint.clone())).await?;
    Ok(Resolved { candidate: candidate.clone(), url: endpoint.url(), endpoint, client })
}

/// An engine call, given no longer than `limit`.
async fn within<T>(
    limit: Duration,
    call: impl std::future::Future<Output = std::result::Result<T, EngineError>>,
) -> std::result::Result<T, EngineError> {
    match tokio::time::timeout(limit, call).await {
        Ok(result) => result,
        Err(_) => Err(EngineError::Timeout {
            what: "asking the engine whether it is there".to_string(),
            after: limit,
        }),
    }
}

/// What an engine said about itself: its version, the API version it is
/// spoken to in, and its own identifier — empty when it gave none.
type Probed = (EngineVersion, ApiVersion, String);

async fn probe(endpoint: Endpoint) -> std::result::Result<Probed, EngineError> {
    within(PROBE_TIMEOUT, async {
        let client = Client::connect(endpoint).await?;
        let version = client.version().await?;
        // Only to recognise one engine at two addresses. An engine that will
        // not say is simply never recognised as another.
        let id = client.info().await.map(|info| info.id).unwrap_or_default();
        Ok((version, client.api_version(), id))
    })
    .await
}

/// Ask every engine that was found whether it is there, all at once.
async fn probe_all(discovery: &Discovery) -> Vec<EngineSummary> {
    let mut summaries: Vec<Option<EngineSummary>> = discovery
        .candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| Some(EngineSummary::unprobed(candidate, index == 0)))
        .collect();
    let mut probes = tokio::task::JoinSet::new();
    for (index, candidate) in discovery.candidates.iter().enumerate() {
        if let Ok(endpoint) = &candidate.endpoint {
            let endpoint = endpoint.clone();
            probes.spawn(async move { (index, probe(endpoint).await) });
        }
    }
    let mut ids: Vec<String> = vec![String::new(); summaries.len()];
    while let Some(joined) = probes.join_next().await {
        let Ok((index, result)) = joined else {
            continue;
        };
        if let Some(summary) = summaries.get_mut(index).and_then(Option::take) {
            summaries[index] = Some(match result {
                Ok((version, api, id)) => {
                    ids[index] = id;
                    summary.answered(&version, api)
                }
                Err(e) => summary.failed(&e),
            });
        }
    }
    // One engine, found at two addresses: the later entry points at the
    // earlier, which is the one with the better name.
    for index in 1..summaries.len() {
        if ids[index].is_empty() {
            continue;
        }
        let first = (0..index).find(|earlier| ids[*earlier] == ids[index]);
        let same_as =
            first.and_then(|earlier| summaries[earlier].as_ref()).map(|s| s.endpoint.clone());
        if let Some(summary) = summaries[index].as_mut() {
            summary.same_as = same_as;
        }
    }
    summaries.into_iter().flatten().collect()
}

fn terminal_reply(command: TerminalCommand) -> TerminalReply {
    let mut argv = vec![command.program.to_string_lossy().into_owned()];
    argv.extend(command.args_lossy());
    TerminalReply { title: command.title, argv, cwd: None }
}

/// Everything `wsl.list` says, from what the host can be asked.
async fn wsl_report(host: &dyn Host) -> WslDistrosReply {
    let nothing = |availability: WslAvailability, reason: String| WslDistrosReply {
        availability,
        reason: Some(reason),
        version: None,
        kernel: None,
        capabilities: None,
        distros: Vec::new(),
        truncated: false,
    };
    if !host.has_wsl() {
        return nothing(WslAvailability::NotWindows, "WSL is part of Windows.".to_string());
    }
    // Before anything is run: as a service account `wsl.exe` would answer
    // "no distributions", which is true of that account and false of the
    // machine. Saying which it is beats asking.
    if host.account() == Account::Service {
        return nothing(WslAvailability::ServiceAccount, WSL_SERVICE_ACCOUNT.to_string());
    }

    let list_command = wsl::list_verbose();
    let version_command = wsl::version();
    let (listed, versioned) =
        tokio::join!(host.run_wsl(&list_command), host.run_wsl(&version_command));
    let listed = match listed {
        Ok(output) => output,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return nothing(
                WslAvailability::NotInstalled,
                "WSL is not installed on this machine.".to_string(),
            );
        }
        Err(e) => {
            return nothing(
                WslAvailability::Failed,
                format!("WSL could not be asked for its distributions: {e}."),
            );
        }
    };
    let version_text =
        versioned.map(|output| wsl::decode_output(&output.stdout)).unwrap_or_default();
    let version = WslVersion::parse(&version_text);
    let rows = wsl::parse_list_verbose(&wsl::decode_output(&listed.stdout));
    let registered = host.registered_distros();
    // `wsl.exe` exists on every Windows, installed feature or not, and fails
    // the same way for "not installed" as for "installed, nothing in it" on
    // the versions too old to print a version. With no version, no rows and
    // no registrations there is nothing that says WSL is here.
    if version.is_none() && rows.is_empty() && registered.is_empty() && !listed.success {
        return nothing(
            WslAvailability::NotInstalled,
            "WSL did not report a version and lists no distributions: it is not installed, or \
             has never been set up. `wsl --install` sets it up."
                .to_string(),
        );
    }

    let distros = wsl::combine(&rows, &registered, &[]);
    let mut out: Vec<DistroRow> = distros
        .iter()
        .map(|distro| {
            let disk = distro.registered.as_ref().and_then(|r| host.disk_size(r));
            DistroRow::of(distro, disk)
        })
        .collect();
    let truncated = fit(&mut out, LIST_BUDGET);
    WslDistrosReply {
        availability: WslAvailability::Ok,
        reason: None,
        version: version.map(|v| v.to_string()),
        kernel: kernel_version(&version_text),
        capabilities: Some(WslCapabilityView::of(version)),
        distros: out,
        truncated,
    }
}

fn wsl_checks(report: &WslDistrosReply) -> Vec<DoctorCheck> {
    let title = "WSL is available";
    let mut checks = Vec::new();
    match report.availability {
        // `doctor_checks` only asks on Windows.
        WslAvailability::NotWindows => {}
        WslAvailability::NotInstalled => {
            let mut c = check("wsl.present", title, CheckStatus::Skipped);
            c.detail = report.reason.clone();
            checks.push(c);
        }
        WslAvailability::ServiceAccount | WslAvailability::Failed => {
            let mut c = check("wsl.present", title, CheckStatus::Warn);
            c.detail = report.reason.clone();
            if report.availability == WslAvailability::ServiceAccount {
                c.hint = Some(SERVICE_ACCOUNT_HINT.to_string());
            }
            checks.push(c);
        }
        WslAvailability::Ok => {
            let mut present = check("wsl.present", title, CheckStatus::Pass);
            let count = report.distros.len();
            present.detail = Some(format!(
                "{}{}; {count} distribution{}.",
                match &report.version {
                    Some(version) => format!("WSL {version}"),
                    None => "The WSL that came with Windows, which reports no version".to_string(),
                },
                report.kernel.as_ref().map(|k| format!(", kernel {k}")).unwrap_or_default(),
                if count == 1 { "" } else { "s" }
            ));
            checks.push(present);

            let features = report.capabilities.as_ref();
            let complete =
                features.is_some_and(|f| f.set_default_user && f.export_formats.len() > 1);
            let mut c = check(
                "wsl.version",
                "WSL is new enough for everything superbackup uses",
                if complete { CheckStatus::Pass } else { CheckStatus::Warn },
            );
            if let Some(features) = features {
                c.detail = Some(format!(
                    "Export formats: {}. Setting the default user after an import: {}.",
                    features.export_formats.join(", "),
                    if features.set_default_user { "yes" } else { "no" }
                ));
            }
            if !complete {
                c.hint = Some(
                    "`wsl --update` installs the current WSL, which can write compressed \
                     exports and put a distribution's default user back after a restore."
                        .to_string(),
                );
            }
            checks.push(c);
        }
    }
    checks
}

// ---------------------------------------------------------------------------
// Watching
// ---------------------------------------------------------------------------

async fn sleep_until_or_never(at: Option<tokio::time::Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Start the task that turns engine events into `containers_changed`.
///
/// It does nothing — holds no connection and no timer — until a subscriber
/// asks for the `containers` topic, and goes back to nothing when the last
/// one leaves.
pub fn spawn_watcher(runtime: &Arc<Runtime>) {
    let containers = Arc::clone(&runtime.containers);
    let mut shutdown = runtime.subscribe_shutdown();
    tokio::spawn(async move {
        loop {
            while !containers.watched() {
                tokio::select! {
                    _ = containers.wake.notified() => {}
                    _ = shutdown.recv() => return,
                }
            }
            tokio::select! {
                _ = watch_engines(&containers) => {}
                _ = shutdown.recv() => return,
            }
        }
    });
}

/// Hold one event stream per engine until nobody is watching.
async fn watch_engines(containers: &Arc<Containers>) {
    let (changed, mut changes) = mpsc::unbounded_channel::<String>();
    let mut listeners: BTreeMap<String, tokio::task::JoinHandle<()>> = BTreeMap::new();
    // Engines with a change waiting to be announced, and when.
    let mut due: BTreeMap<String, tokio::time::Instant> = BTreeMap::new();
    let mut rediscover = tokio::time::interval(REDISCOVER);
    rediscover.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut first_look = true;

    loop {
        let next = due.values().min().copied();
        tokio::select! {
            // The last subscriber left.
            _ = containers.watchers.closed() => break,
            _ = rediscover.tick() => {
                let wanted: BTreeMap<String, Endpoint> = containers
                    .host()
                    .discover()
                    .usable()
                    .map(|(_, endpoint)| (endpoint.url(), endpoint.clone()))
                    .collect();
                let gone: Vec<String> =
                    listeners.keys().filter(|url| !wanted.contains_key(*url)).cloned().collect();
                for url in gone {
                    if let Some(task) = listeners.remove(&url) {
                        task.abort();
                    }
                    let _ = changed.send(url);
                }
                for (url, endpoint) in wanted {
                    listeners.entry(url.clone()).or_insert_with(|| {
                        // An engine that turned up after the first look is
                        // news; the ones found at the start are what the
                        // subscriber is about to list anyway.
                        if !first_look {
                            let _ = changed.send(url.clone());
                        }
                        tokio::spawn(listen(endpoint, url, changed.clone()))
                    });
                }
                first_look = false;
            }
            Some(engine) = changes.recv() => {
                // The first change starts the clock; the rest of the burst
                // rides along with it.
                due.entry(engine).or_insert_with(|| tokio::time::Instant::now() + COALESCE);
            }
            _ = sleep_until_or_never(next) => {
                let now = tokio::time::Instant::now();
                let ready: Vec<String> =
                    due.iter().filter(|(_, at)| **at <= now).map(|(e, _)| e.clone()).collect();
                for engine in ready {
                    due.remove(&engine);
                    containers.changed(&engine);
                }
            }
        }
    }
    for task in listeners.into_values() {
        task.abort();
    }
}

/// Follow one engine's events for as long as somebody wants them.
///
/// Sends the engine's address down `changed` whenever a listing may be out
/// of date: something happened on it, it went away, or it came back.
async fn listen(endpoint: Endpoint, url: String, changed: mpsc::UnboundedSender<String>) {
    // Whether it answered the last time it was tried; `None` before the
    // first try, so that finding it as expected is not announced as news.
    let mut up: Option<bool> = None;
    loop {
        let wait = match within(PROBE_TIMEOUT, Client::connect(endpoint.clone())).await {
            Ok(client) => {
                if up == Some(false) && changed.send(url.clone()).is_err() {
                    return;
                }
                up = Some(true);
                match client.events().await {
                    Ok(mut events) => {
                        while let Ok(Some(event)) = events.next().await {
                            if event.changes_a_listing() && changed.send(url.clone()).is_err() {
                                return;
                            }
                        }
                        // The engine ended the subscription: it is stopping,
                        // or restarting. Either way the list is stale.
                        if changed.send(url.clone()).is_err() {
                            return;
                        }
                        up = Some(false);
                        RECONNECT
                    }
                    // It answers but has no event stream to offer. Fall back
                    // to saying "look again" at the slow cadence.
                    Err(_) => {
                        tokio::time::sleep(REDISCOVER).await;
                        if changed.send(url.clone()).is_err() {
                            return;
                        }
                        Duration::ZERO
                    }
                }
            }
            Err(_) => {
                if up == Some(true) && changed.send(url.clone()).is_err() {
                    return;
                }
                up = Some(false);
                RECONNECT
            }
        };
        tokio::time::sleep(wait).await;
        if changed.is_closed() {
            return;
        }
    }
}

// ---------------------------------------------------------------------------
// The handler's side
// ---------------------------------------------------------------------------

impl DaemonHandler {
    /// Start, stop or restart one container, and write down that it was
    /// asked for.
    ///
    /// The activity line is the audit trail for the one thing on this
    /// surface that can take something of the user's down. It names the
    /// container and nothing else about it.
    pub(super) async fn container_action(
        &self,
        engine: Option<String>,
        id: String,
        verb: ContainerVerb,
        timeout_secs: Option<u32>,
    ) -> Result<ContainerActionReply> {
        let reply = self.runtime.containers.act(engine, id, verb, timeout_secs).await?;
        if reply.changed {
            let short = &reply.id[..reply.id.len().min(12)];
            // A name is whatever the engine says it is, and this line is
            // kept: it goes in as text of a sane length and nothing else.
            let name: String = reply.name.chars().filter(|c| !c.is_control()).take(80).collect();
            let what = match reply.state.as_str() {
                "removed" => format!(
                    "Container {name} ({short}) was stopped, and its engine removed it, as it \
                     was created to be."
                ),
                _ => format!("Container {name} ({short}) was {}.", verb_past(verb)),
            };
            // The name is a field as well as part of the sentence, so that
            // whatever is showing "this container was left stopped" can see
            // that it has been started again.
            self.runtime.record_event(
                Event::info(
                    match verb {
                        ContainerVerb::Start => "containers.started",
                        ContainerVerb::Stop => "containers.stopped",
                        ContainerVerb::Restart => "containers.restarted",
                    },
                    what,
                )
                .with_field("name", name.as_str()),
            );
        }
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use superbackup_core::containers::docker::{discover, TargetOs};
    use superbackup_core::containers::host::{Pending, WslOutput};
    use superbackup_core::containers::wsl::{RegisteredDistro, WslCommand};

    fn discovery(env: &[(&str, &str)]) -> Discovery {
        let env: BTreeMap<String, String> =
            env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        // A home folder that does not exist: only what is passed in counts.
        let home = std::env::temp_dir().join(format!("sb-no-home-{}", uuid::Uuid::new_v4()));
        discover(&env, &home, TargetOs::Linux)
    }

    #[test]
    fn a_container_is_named_by_its_id_and_by_nothing_else() {
        let full = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert_eq!(container_id(full).expect("a full id"), full);
        assert_eq!(container_id("0123456789AB").expect("a short id"), "0123456789ab");
        assert_eq!(container_id("  0123456789ab ").expect("padded"), "0123456789ab");

        for refused in [
            "",
            "all",
            "*",
            "shop-db-1",
            // A name made of hex digits is still shorter than an id.
            "deadbeef",
            "0123456789a",
            // Two ids are not an id.
            "0123456789ab,0123456789ac",
            "0123456789ab 0123456789ac",
            "0123456789ab*",
            "../0123456789ab",
            "0123456789ab?all=1",
            // One too long.
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0",
        ] {
            let error = container_id(refused).expect_err(refused);
            assert!(matches!(error, Error::Validation(_)), "{refused}: {error}");
        }
        // What is quoted back is bounded and has no control characters in it.
        let hostile = format!("x\u{1b}[31m{}", "y".repeat(500));
        let message = container_id(&hostile).expect_err("hostile").to_string();
        assert!(message.len() < 300 && !message.contains('\u{1b}'), "{message}");
    }

    #[test]
    fn the_engine_must_answer_with_the_container_that_was_asked_for() {
        let inspect = |id: &str| {
            ContainerInspect::from_value(serde_json::json!({"Id": id, "Name": "/x"}))
                .expect("an inspect document")
        };
        let full = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert_eq!(same_container(&inspect(full), "0123456789ab").expect("same"), full);
        // Asked for twelve hex digits; the engine found a container *named*
        // that, whose id is something else.
        let other = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
        assert!(same_container(&inspect(other), "0123456789ab").is_err());
        assert!(same_container(&inspect(""), "0123456789ab").is_err());
    }

    #[test]
    fn a_stop_waits_as_long_as_asked_then_as_the_container_says_then_ten_seconds() {
        assert_eq!(stop_timeout(None, None), 10);
        assert_eq!(stop_timeout(None, Some(45)), 45);
        assert_eq!(stop_timeout(Some(3), Some(45)), 3);
        assert_eq!(stop_timeout(Some(0), None), 0, "kill at once, when that is what was asked");
        // Never past the cap, whoever asked.
        assert_eq!(stop_timeout(Some(3600), None), MAX_STOP_TIMEOUT);
        assert_eq!(stop_timeout(None, Some(3600)), MAX_STOP_TIMEOUT);
        // A nonsense setting on the container is not a reason to wait forever.
        assert_eq!(stop_timeout(None, Some(-1)), 10);
        assert!(Duration::from_secs(u64::from(MAX_STOP_TIMEOUT) + 30) < LIFECYCLE_WAIT);
    }

    #[test]
    fn an_engine_is_matched_among_those_found_and_never_taken_as_an_address() {
        let found = discovery(&[("DOCKER_HOST", "tcp://127.0.0.1:2375")]);
        let first = pick(&found, "tcp://127.0.0.1:2375").expect("by address");
        assert_eq!(first.source, Source::EnvHost);
        // By label, whatever the case.
        let label = found.candidates[0].label.clone();
        assert!(pick(&found, &label.to_uppercase()).is_some());

        // An address nobody found is not an engine, however well-formed.
        assert!(pick(&found, "tcp://127.0.0.1:9999").is_none());
        assert!(pick(&found, "npipe:////./pipe/attacker").is_none());
        assert!(pick(&found, "unix:///tmp/attacker.sock").is_none());
        assert!(pick(&found, "").is_none());
    }

    /// A host that answers `wsl.exe` from a script.
    #[derive(Debug)]
    struct ScriptedHost {
        windows: bool,
        account: Account,
        list: std::result::Result<(bool, &'static str), std::io::ErrorKind>,
        version: std::result::Result<(bool, &'static str), std::io::ErrorKind>,
        registered: Vec<RegisteredDistro>,
        ran: Mutex<Vec<Vec<String>>>,
    }

    impl ScriptedHost {
        fn windows(list: (bool, &'static str), version: (bool, &'static str)) -> ScriptedHost {
            ScriptedHost {
                windows: true,
                account: Account::User,
                list: Ok(list),
                version: Ok(version),
                registered: Vec::new(),
                ran: Mutex::new(Vec::new()),
            }
        }
    }

    impl Host for ScriptedHost {
        fn discover(&self) -> Discovery {
            Discovery::default()
        }
        fn docker_cli(&self) -> bool {
            false
        }
        fn account(&self) -> Account {
            self.account
        }
        fn has_wsl(&self) -> bool {
            self.windows
        }
        fn run_wsl<'a>(
            &'a self,
            command: &'a WslCommand,
        ) -> Pending<'a, std::io::Result<WslOutput>> {
            Box::pin(async move {
                let args = command.args_lossy();
                recover(&self.ran).push(args.clone());
                let script =
                    if args.iter().any(|a| a == "--version") { &self.version } else { &self.list };
                match script {
                    Ok((success, text)) => {
                        Ok(WslOutput { success: *success, stdout: text.as_bytes().to_vec() })
                    }
                    Err(kind) => Err(std::io::Error::new(*kind, "scripted")),
                }
            })
        }
        fn registered_distros(&self) -> Vec<RegisteredDistro> {
            self.registered.clone()
        }
        fn disk_size(&self, _distro: &RegisteredDistro) -> Option<u64> {
            Some(4096)
        }
    }

    const LISTING: &str = "  NAME              STATE           VERSION\n\
                           * Ubuntu            Running         2\n\
                           \x20 docker-desktop    Stopped         2\n";
    const VERSION: &str = "WSL version: 2.6.2.0\nKernel version: 6.6.87.2-1\n";

    #[tokio::test]
    async fn wsl_is_listed_with_its_version_and_what_it_can_do() {
        let mut host = ScriptedHost::windows((true, LISTING), (true, VERSION));
        host.registered = vec![RegisteredDistro {
            guid: "{1}".into(),
            name: "Ubuntu".into(),
            base_path: Some(r"C:\Users\me\AppData\Local\wsl\{1}".into()),
            vhd_file_name: None,
            generation: Some(2),
            default_uid: Some(1000),
            flavor: Some("ubuntu".into()),
            os_version: Some("24.04".into()),
            is_default: true,
        }];
        let report = wsl_report(&host).await;
        assert_eq!(report.availability, WslAvailability::Ok);
        assert_eq!(report.version.as_deref(), Some("2.6.2"));
        assert_eq!(report.kernel.as_deref(), Some("6.6.87.2-1"));
        let names: Vec<&str> = report.distros.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, vec!["Ubuntu", "docker-desktop"]);
        assert_eq!(report.distros[0].disk_bytes, Some(4096));
        assert_eq!(report.distros[0].os_version.as_deref(), Some("24.04"));
        assert_eq!(report.distros[1].managed_by.as_deref(), Some("Docker Desktop"));
        assert!(report.capabilities.as_ref().is_some_and(|c| c.set_default_user));

        // Exactly the two read-only questions were asked, and nothing else.
        let mut ran = recover(&host.ran).clone();
        ran.sort();
        assert_eq!(
            ran,
            vec![
                vec!["--list".to_string(), "--verbose".to_string()],
                vec!["--version".to_string()]
            ]
        );

        let checks = wsl_checks(&report);
        assert_eq!(checks.len(), 2);
        assert!(checks.iter().all(|c| c.status == CheckStatus::Pass), "{checks:?}");
        assert!(checks[0].detail.as_deref().is_some_and(|d| d.contains("WSL 2.6.2")));
    }

    #[tokio::test]
    async fn a_service_account_is_told_it_cannot_see_wsl_rather_than_that_there_is_none() {
        let mut host = ScriptedHost::windows((true, LISTING), (true, VERSION));
        host.account = Account::Service;
        let report = wsl_report(&host).await;
        assert_eq!(report.availability, WslAvailability::ServiceAccount);
        assert!(report.distros.is_empty());
        let reason = report.reason.clone().expect("a reason");
        assert!(reason.contains("system service") && reason.contains("does not mean"), "{reason}");
        // And `wsl.exe` was not run at all: as that account its answer would
        // have been a confident "none".
        assert!(recover(&host.ran).is_empty());

        let checks = wsl_checks(&report);
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].id, "wsl.present");
        assert_eq!(checks[0].status, CheckStatus::Warn);
        assert!(checks[0].hint.is_some());
    }

    #[tokio::test]
    async fn wsl_that_is_not_there_is_not_installed_and_wsl_that_is_broken_has_failed() {
        // No `wsl.exe` at all.
        let mut host = ScriptedHost::windows((true, ""), (true, ""));
        host.list = Err(std::io::ErrorKind::NotFound);
        let report = wsl_report(&host).await;
        assert_eq!(report.availability, WslAvailability::NotInstalled);
        assert_eq!(wsl_checks(&report)[0].status, CheckStatus::Skipped);

        // The stub every Windows has: it prints help and fails.
        let stub = "Usage: wsl.exe [Argument]\n";
        let host = ScriptedHost::windows((false, stub), (false, stub));
        assert_eq!(wsl_report(&host).await.availability, WslAvailability::NotInstalled);

        // Installed and wedged.
        let mut host = ScriptedHost::windows((true, ""), (true, VERSION));
        host.list = Err(std::io::ErrorKind::TimedOut);
        let report = wsl_report(&host).await;
        assert_eq!(report.availability, WslAvailability::Failed);
        assert_eq!(wsl_checks(&report)[0].status, CheckStatus::Warn);

        // Installed, current, and empty: that is `ok` with no rows.
        let none = "Windows Subsystem for Linux has no installed distributions.\n";
        let host = ScriptedHost::windows((false, none), (true, VERSION));
        let report = wsl_report(&host).await;
        assert_eq!(report.availability, WslAvailability::Ok);
        assert!(report.distros.is_empty());

        // Not Windows.
        let mut host = ScriptedHost::windows((true, LISTING), (true, VERSION));
        host.windows = false;
        let report = wsl_report(&host).await;
        assert_eq!(report.availability, WslAvailability::NotWindows);
        assert!(recover(&host.ran).is_empty());
        assert!(wsl_checks(&report).is_empty());
    }

    #[tokio::test]
    async fn the_wsl_that_came_with_windows_is_listed_and_flagged_as_old() {
        let usage = "Usage: wsl.exe [Argument]\n";
        let host = ScriptedHost::windows((true, LISTING), (false, usage));
        let report = wsl_report(&host).await;
        assert_eq!(report.availability, WslAvailability::Ok);
        assert_eq!(report.version, None);
        assert_eq!(report.distros.len(), 2);
        let checks = wsl_checks(&report);
        assert_eq!(checks[0].status, CheckStatus::Pass);
        assert_eq!(checks[1].id, "wsl.version");
        assert_eq!(checks[1].status, CheckStatus::Warn);
        assert!(checks[1].hint.as_deref().is_some_and(|h| h.contains("wsl --update")));
    }

    #[tokio::test]
    async fn a_daemon_that_was_told_nothing_sees_nothing_and_is_not_worried_by_it() {
        let containers = Containers::new();
        let reply = containers.engines().await;
        assert!(reply.engines.is_empty() && !reply.docker_cli && !reply.service_account);

        let error = containers.list(None).await.expect_err("no engine");
        assert!(error.to_string().contains("No Docker engine was found"), "{error}");
        assert_eq!(containers.wsl().await.availability, WslAvailability::NotWindows);
        assert!(containers.wsl_terminal("Ubuntu", None).is_err());

        let checks = containers.doctor_checks().await;
        assert_eq!(checks.len(), 1, "{checks:?}");
        assert_eq!(checks[0].id, "containers.engine");
        assert_eq!(checks[0].status, CheckStatus::Skipped);
        // Nothing about containers can make `doctor` fail.
        assert!(checks.iter().all(|c| c.status != CheckStatus::Fail));
    }

    #[tokio::test]
    async fn nobody_watching_means_nothing_is_forwarded_and_nothing_is_announced() {
        let containers = Containers::new();
        assert!(!containers.watched());
        containers.changed("unix:///nowhere");
        containers.forward(&StreamItem::Lagged { missed: 1 });

        let mut receiver = containers.watch();
        assert!(containers.watched());
        containers.changed("unix:///somewhere");
        match receiver.recv().await.expect("an item") {
            item if item.changed_engine().is_some() => {
                assert_eq!(item.changed_engine(), Some("unix:///somewhere"));
            }
            other => panic!("expected a change, got {other:?}"),
        }
        drop(receiver);
        assert!(!containers.watched());
    }
}
