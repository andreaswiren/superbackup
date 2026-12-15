//! Restoring a containers or a WSL backup, as the daemon does it.
//!
//! [`superbackup_core::containers::restore`] and
//! [`superbackup_core::containers::wsl_restore`] do the work: they are handed
//! a manifest, an engine or a machine, a folder holding the parts of the
//! snapshot they need, and the journal. This is what they are handed, and
//! what is done with what they say:
//!
//! * **which snapshot.** A request names a job, a snapshot, or both. The
//!   snapshot must carry the tag a containers or a WSL backup writes; a
//!   snapshot of files is refused before anything is fetched.
//! * **a plan first.** Both the plan and the restore fetch `manifest.json`
//!   and, when containers would be created, each container's recorded
//!   description; read the engine; and work out what would happen. The
//!   descriptions are what say whether a container would be made privileged,
//!   handed the engine's socket, and so on: the plan says each such thing,
//!   and the restore is held to what its own plan said. A restore is refused
//!   *here*, before a run exists, when its plan has a refusal or when it
//!   would remove something the request did not name. The executor checks
//!   again when it runs: the engine may have changed while the backup was
//!   being fetched.
//! * **where.** A private folder under the staging folder, one per run,
//!   hardened like a backup's and removed when the run ends however it ends.
//!   Room is checked before anything is fetched.
//! * **what is said.** Names, ids, sizes and phases, under the run's id. The
//!   manifest holds label values and `inspect.json` holds environment
//!   values; neither is ever put in an event, a reply or a log line, and
//!   what an engine says back is struck of them before it gets here.
//! * **what a crash left.** A restore writes what it makes into the journal
//!   a backup writes what it stops into. Anything it stopped is started
//!   again by the same recovery. What it *made* is reported when the daemon
//!   starts and removed only by `doctor --fix`, and only what the engine
//!   confirms carries the label of the run the journal names.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use superbackup_core::containers::backup::{self, human, Engine, HelperOptions, Limits};
use superbackup_core::containers::journal::{MadeKind, WSL_ENDPOINT};
use superbackup_core::containers::manifest::{Manifest, ManifestError, WslManifest};
use superbackup_core::containers::powers::{self, Descriptions, Shown};
use superbackup_core::containers::restore::{
    self, ContainerRestoreOptions, ExtractContext, ExtractedReply, FolderState, Left, LeftThing,
    OutlineContext, Part, Presence, RestoreChoice, RestoreError, RestoreNotice, RestoreNotify,
    RestorePlanReply, RestoreRequest, Restored, SafetyPlace,
};
use superbackup_core::containers::wsl_restore::{
    self, WslRestoreChoice, WslRestoreContext, WslRestoreOptions, WslRestorePlanReply,
    WslRestoreRequest, WslRestored,
};
use superbackup_core::engine::protected::Staging;
use superbackup_core::engine::{CancelReason, CancelToken};
use superbackup_core::error::{Error, Result};
use superbackup_core::ipc::protocol::{CheckStatus, DoctorCheck, StartedReply};
use superbackup_core::ipc::StreamItem;
use superbackup_core::kopia::{
    cancellation, EventSink, KopiaDriver, KopiaEvent, RestoreOptions, RunContext,
};
use superbackup_core::model::{Destination, Job};
use superbackup_core::platform;
use superbackup_core::state::{Event, Progress, RunStatus};
use uuid::Uuid;

use super::container_backup::{journal_of, plain, short, staging_root, Found};
use super::containers::Sought;
use super::runtime::Runtime;

/// A restore was accepted and is working.
pub const RESTORE_STARTED: &str = "restore.started";
/// It ended well. The last event of a restore that did.
pub const RESTORE_FINISHED: &str = "restore.finished";
/// It did not. The last event of a restore that did not.
pub const RESTORE_FAILED: &str = "restore.failed";
/// What a containers restore made: `fields.result` is a `Restored`.
pub const CONTAINERS_RESTORED: &str = "containers.restored";
/// Something a container this restore creates is allowed that an ordinary
/// container is not: one `privilege` check of the plan the run is held to,
/// said as the run begins. `fields.name` is the container.
pub const RESTORE_ALLOWS: &str = "containers.restore_allows";
/// What a WSL restore did: `fields.result` is a `WslRestored`.
pub const WSL_RESTORED: &str = "wsl.restored";
/// What a restore that did not finish left on the engine, by name and id:
/// `fields.left` is a `Left`.
pub const RESTORE_LEFT: &str = "containers.restore_left";
/// The same, for a distribution.
pub const WSL_RESTORE_LEFT: &str = "wsl.restore_left";

/// The most that is read of a snapshot's `manifest.json`.
const MAX_MANIFEST: u64 = 64 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Which snapshot
// ---------------------------------------------------------------------------

/// The snapshot a request resolved to, and how to read it.
pub(super) struct Chosen {
    pub job: Option<Job>,
    pub destination: Destination,
    pub driver: KopiaDriver,
    /// The snapshot's id, as `snapshot.list` gives it.
    pub snapshot: String,
    /// The object id of its root directory, which is what kopia reads from.
    pub root: String,
}

impl Chosen {
    /// What this backup is called in a sentence.
    fn label(&self) -> String {
        match &self.job {
            Some(job) => plain(&job.name),
            None => format!("snapshot {}", short_snapshot(&self.snapshot)),
        }
    }

    fn tags(&self) -> BTreeMap<String, serde_json::Value> {
        let mut tags = BTreeMap::from([("restore".to_string(), serde_json::json!(true))]);
        if let Some(job) = &self.job {
            tags.insert("job_id".to_string(), serde_json::json!(job.id.to_string()));
            tags.insert("job".to_string(), serde_json::json!(job.name.clone()));
        }
        tags
    }
}

fn short_snapshot(id: &str) -> String {
    id.chars().take(12).collect()
}

fn fetch_options() -> RestoreOptions {
    RestoreOptions {
        overwrite_files: true,
        write_files_atomically: true,
        // What is fetched is this application's own staging copy: its
        // owners and modes are nobody's.
        skip_permissions: true,
        skip_owners: true,
        ..RestoreOptions::default()
    }
}

async fn private_folder(dir: PathBuf) -> Result<Staging> {
    tokio::task::spawn_blocking(move || Staging::create(dir))
        .await
        .map_err(|e| Error::Internal(format!("preparing the staging folder did not finish: {e}")))?
        .map_err(|e| {
            Error::Validation(format!(
                "The staging folder could not be prepared: {e}. Nothing was changed. Choose \
                 another staging folder in Settings, or make this one writable."
            ))
        })
}

async fn restore_root(runtime: &Runtime) -> PathBuf {
    let settings = { runtime.store.lock().await.config().settings.containers.clone() };
    staging_root(runtime, &settings)
}

/// Fetch the snapshot's `manifest.json` and nothing else.
///
/// Through the same `kopia restore` every restore uses, into a private
/// folder that is removed before this returns: the manifest holds every
/// label's value.
async fn fetch_manifest(runtime: &Runtime, chosen: &Chosen) -> Result<Vec<u8>> {
    let dir =
        restore_root(runtime).await.join(format!("restore-index-{}", Uuid::new_v4().simple()));
    let staging = private_folder(dir).await?;
    let target = staging.dir().join("manifest.json");
    chosen
        .driver
        .restore(
            &format!("{}/manifest.json", chosen.root),
            &target,
            &fetch_options(),
            &RunContext::new(),
        )
        .await
        .map_err(|e| {
            tracing::warn!(command = %e.command, failure = ?e.failure, "fetching a manifest failed");
            Error::Validation(format!(
                "The index of this backup (manifest.json) could not be fetched from {}: {} \
                 Nothing was changed.",
                chosen.destination.name, e.message
            ))
        })?;
    let size = tokio::fs::metadata(&target).await.map(|m| m.len()).unwrap_or(0);
    if size > MAX_MANIFEST {
        return Err(Error::Validation(format!(
            "The index of this backup is {}, which is more than any backup's index is. It was \
             not read.",
            human(size)
        )));
    }
    tokio::fs::read(&target).await.map_err(|e| {
        Error::Validation(format!(
            "The index of this backup was fetched and could not be read: {e}. Nothing was changed."
        ))
    })
}

/// Fetch the recorded description of every container in the snapshot, read
/// them, and judge each: what it would let its container do, and whether it
/// is the container the index says it is.
///
/// One more `kopia restore`, of the snapshot's `containers` folder — a few
/// small files — into a private folder that is removed before this returns.
/// The descriptions hold every environment value; what comes back holds them
/// too, and prints none.
async fn fetch_descriptions(
    runtime: &Runtime,
    chosen: &Chosen,
    manifest: &Manifest,
    only: Option<&[String]>,
) -> Result<Descriptions> {
    let dir =
        restore_root(runtime).await.join(format!("restore-index-{}", Uuid::new_v4().simple()));
    let staging = private_folder(dir).await?;
    let target = staging.dir().join("containers");
    chosen
        .driver
        .restore(&format!("{}/containers", chosen.root), &target, &fetch_options(), &RunContext::new())
        .await
        .map_err(|e| {
            tracing::warn!(command = %e.command, failure = ?e.failure, "fetching descriptions failed");
            Error::Validation(format!(
                "The descriptions of this backup's containers could not be fetched from {}: {} \
                 Nothing was changed.",
                chosen.destination.name, e.message
            ))
        })?;
    let folder = staging.dir().to_path_buf();
    let manifest = manifest.clone();
    let only = only.map(<[String]>::to_vec);
    let read = tokio::task::spawn_blocking(move || {
        Descriptions::read(&folder, &manifest, only.as_deref())
    })
    .await
    .map_err(|e| Error::Internal(format!("reading the descriptions did not finish: {e}")));
    // Gone before anything is said of them, whether or not they were read.
    drop(staging);
    read
}

/// Why a manifest was not usable, without a word of what was in it.
///
/// `NotAManifest` carries the parser's message, and a parser's message can
/// quote the text it choked on — which, in this file, can be a label's
/// value. So that one is replaced; the others name versions and keys.
fn manifest_refusal(error: ManifestError, what: &str) -> Error {
    let why = match error {
        ManifestError::NotAManifest(_) => {
            format!("its index is not one a {what} backup writes")
        }
        other => other.to_string(),
    };
    Error::Validation(format!("This snapshot cannot be restored: {why}. Nothing was changed."))
}

async fn containers_manifest(runtime: &Runtime, chosen: &Chosen) -> Result<Manifest> {
    let bytes = fetch_manifest(runtime, chosen).await?;
    Manifest::parse(&bytes).map_err(|e| manifest_refusal(e, "containers"))
}

async fn wsl_manifest(runtime: &Runtime, chosen: &Chosen) -> Result<WslManifest> {
    let bytes = fetch_manifest(runtime, chosen).await?;
    WslManifest::parse(&bytes).map_err(|e| manifest_refusal(e, "WSL"))
}

// ---------------------------------------------------------------------------
// Which engine
// ---------------------------------------------------------------------------

/// The engine a restore goes onto: the one the request names, else the one
/// the job backs up, else the one the `docker` command would use. Matched
/// against the engines found here; nothing a request says is ever dialled.
async fn engine_of(runtime: &Runtime, job: Option<&Job>, asked: Option<&str>) -> Result<Engine> {
    if let Some(name) = asked.map(str::trim).filter(|n| !n.is_empty()) {
        return runtime.containers.engine_asked(Some(name)).await;
    }
    let Some(source) = job.and_then(|job| job.containers.as_ref()) else {
        return runtime.containers.engine_asked(None).await;
    };
    match runtime.containers.engine_for(&source.engine).await? {
        Sought::Engine(engine) => Ok(*engine),
        Sought::NotRunning => Err(Error::Platform(format!(
            "{} is not running, so there is nothing to restore onto. Start it, or name another \
             engine.",
            source.engine.display()
        ))),
        Sought::Missing => Err(Error::Validation(format!(
            "The engine this job backs up ({}) is not among the ones this computer has now. \
             Name the engine to restore onto: `containers.engines` lists those that are here.",
            source.engine.display()
        ))),
    }
}

/// Whether a folder a bind mount names is on this computer. Only a path
/// that is one here can be looked at; an engine in a virtual machine names
/// folders this process cannot see.
fn folder_here(path: &str) -> Option<bool> {
    let path = Path::new(path);
    path.is_absolute().then(|| path.exists())
}

fn free_at(path: &Path) -> Option<u64> {
    platform::disk_space(path).map(|(free, _)| free)
}

// ---------------------------------------------------------------------------
// Plans
// ---------------------------------------------------------------------------

/// A containers restore, worked out: everything [`start_containers`] needs
/// to begin, and the plan a person is shown.
struct ContainersLook {
    manifest: Manifest,
    only: Option<Vec<String>>,
    engine: Option<Engine>,
    plan: RestorePlanReply,
    /// What the plan said each container would be allowed. The restore
    /// creates no container that asks for more.
    shown: Shown,
    /// Where a volume this deletes is copied first, and under which name.
    safety: SafetyPlace,
}

/// Where volumes are copied before a restore deletes them.
fn safety_place(runtime: &Runtime) -> SafetyPlace {
    let dir = runtime.paths.data_dir.join("volumes-replaced");
    let free = free_at(&dir);
    SafetyPlace::now(dir, free)
}

async fn look_at_containers(
    runtime: &Runtime,
    chosen: &Chosen,
    engine: Option<&str>,
    only: &[String],
    options: &ContainerRestoreOptions,
) -> Result<ContainersLook> {
    options.validate().map_err(Error::Validation)?;
    let manifest = containers_manifest(runtime, chosen).await?;
    let only = restore::resolve_only(&manifest, only).map_err(Error::Validation)?;
    let root = restore_root(runtime).await;
    let staging_dir = root.join("restore-(this run)");
    let staging_free = free_at(&root);
    let safety = safety_place(runtime);

    if options.choice == RestoreChoice::Extract {
        let target = options.target.clone().unwrap_or_default();
        let plan = restore::outline_extract(
            &manifest,
            options,
            only.clone(),
            &ExtractContext {
                snapshot: &chosen.snapshot,
                staging_dir: &staging_dir,
                staging_free,
                folder: FolderState::of(&target),
                folder_free: free_at(&target),
            },
        );
        return Ok(ContainersLook {
            manifest,
            only,
            engine: None,
            plan,
            shown: Shown::new(),
            safety,
        });
    }

    let engine = engine_of(runtime, chosen.job.as_ref(), engine).await?;
    let survey = backup::survey(&engine, &Limits::default())
        .await
        .map_err(|e| Error::Platform(e.to_string()))?;
    // Only a restore that creates containers reads how they were made.
    let creates = matches!(options.choice, RestoreChoice::AsNew | RestoreChoice::Replace)
        && manifest
            .containers
            .iter()
            .any(|c| only.as_ref().is_none_or(|only| only.contains(&c.identity)));
    let descriptions = if creates {
        fetch_descriptions(runtime, chosen, &manifest, only.as_deref()).await?
    } else {
        Descriptions::default()
    };
    let plan = restore::outline(
        &manifest,
        &survey.state,
        options,
        only.clone(),
        &OutlineContext {
            snapshot: &chosen.snapshot,
            engine: &engine,
            same_engine: None,
            staging_dir: &staging_dir,
            staging_free,
            folder_exists: &folder_here,
            descriptions: Some(&descriptions),
            safety: Some(&safety),
        },
    );
    let shown = descriptions.shown();
    Ok(ContainersLook { manifest, only, engine: Some(engine), plan, shown, safety })
}

pub(super) async fn container_plan(
    runtime: &Arc<Runtime>,
    chosen: Chosen,
    engine: Option<String>,
    only: Vec<String>,
    options: ContainerRestoreOptions,
) -> Result<RestorePlanReply> {
    Ok(look_at_containers(runtime, &chosen, engine.as_deref(), &only, &options).await?.plan)
}

/// Where a WSL restore's folders are.
struct WslPlaces {
    default_root: PathBuf,
    safety_dir: PathBuf,
    staging_dir: PathBuf,
}

async fn wsl_places(runtime: &Runtime, staging_dir: Option<PathBuf>) -> WslPlaces {
    let root = restore_root(runtime).await;
    WslPlaces {
        default_root: runtime.paths.data_dir.join("wsl"),
        safety_dir: runtime.paths.data_dir.join("wsl-replaced"),
        staging_dir: staging_dir.unwrap_or(root),
    }
}

pub(super) async fn wsl_plan(
    runtime: &Arc<Runtime>,
    chosen: Chosen,
    distro: Option<String>,
    options: WslRestoreOptions,
) -> Result<WslRestorePlanReply> {
    let manifest = wsl_manifest(runtime, &chosen).await?;
    let places = wsl_places(runtime, None).await;
    let host = runtime.containers.machine();
    Ok(wsl_restore::outline(
        host.as_ref(),
        &manifest,
        distro.as_deref(),
        &options,
        &WslRestoreContext {
            snapshot: &chosen.snapshot,
            engine_hosts: &[],
            default_root: &places.default_root,
            safety_dir: &places.safety_dir,
            staging_dir: &places.staging_dir,
            free_at: &free_at,
        },
    )
    .await)
}

// ---------------------------------------------------------------------------
// What a running restore says
// ---------------------------------------------------------------------------

/// Turns what a restore says into activity lines and progress.
struct Teller {
    runtime: Arc<Runtime>,
    run_id: Uuid,
    job_id: Option<Uuid>,
    destination_id: Uuid,
    /// The backup, as a sentence names it.
    label: String,
    wsl: bool,
}

impl Teller {
    fn log(&self, event: Event) {
        let event = event.with_run(self.run_id).with_destination(self.destination_id);
        self.runtime.record_event(match self.job_id {
            Some(job) => event.with_job(job),
            None => event,
        });
    }

    fn progress(&self, status: RunStatus, progress: Progress) {
        self.runtime.publish(StreamItem::Progress {
            run_id: self.run_id,
            // A restore is not a run of the job; a client that keys progress
            // by job sees it under the run's own id, as a files restore's is.
            job_id: self.run_id,
            destination_id: self.destination_id,
            status,
            progress: Box::new(progress),
        });
    }

    fn phase(&self, phase: &str, detail: &str) {
        self.progress(
            RunStatus::Running,
            Progress { current_path: Some(detail.to_string()), ..Progress::default() },
        );
        self.log(
            Event::info("restore.phase", format!("Restoring {}: {detail}.", self.label))
                .with_field("phase", phase),
        );
    }

    fn notify(self: &Arc<Self>) -> RestoreNotify {
        let teller = Arc::clone(self);
        Arc::new(move |notice| teller.say(notice))
    }

    fn say(&self, notice: RestoreNotice) {
        let family = if self.wsl { "wsl" } else { "containers" };
        match notice {
            RestoreNotice::Phase { phase, detail } => self.phase(phase.as_str(), &detail),
            RestoreNotice::Copying { what, bytes, total } => self.progress(
                RunStatus::Running,
                Progress {
                    bytes_processed: bytes,
                    bytes_total: total,
                    current_path: Some(format!("Copying {what}")),
                    ..Progress::default()
                },
            ),
            RestoreNotice::Stopped { name, id } => {
                let name = plain(&name);
                self.log(
                    Event::info(
                        format!("{family}.stopped_for_restore"),
                        format!(
                            "Container {name}{} was stopped by the restore of {}, which is \
                             replacing it.",
                            short(&id, self.wsl),
                            self.label
                        ),
                    )
                    .with_field("name", name)
                    .with_field("by", "restore"),
                );
            }
            RestoreNotice::Removed { kind, name } => {
                let name = plain(&name);
                let (what, did) = match kind {
                    MadeKind::Distro => ("distribution", "unregistered"),
                    MadeKind::Container => ("container", "removed"),
                    MadeKind::Volume => ("volume", "deleted"),
                    MadeKind::Network => ("network", "removed"),
                };
                self.log(
                    Event::warn(
                        format!("{family}.removed_for_restore"),
                        format!(
                            "The {what} {name} was {did} by the restore of {}, as the request \
                             said to.",
                            self.label
                        ),
                    )
                    .with_field("kind", kind.as_str())
                    .with_field("name", name),
                );
            }
            RestoreNotice::Made { kind, name } => {
                let name = plain(&name);
                let what = if kind == MadeKind::Distro { "distribution" } else { kind.as_str() };
                self.log(
                    Event::info(
                        format!("{family}.restore_made"),
                        format!("The {what} {name} was made by the restore of {}.", self.label),
                    )
                    .with_field("kind", kind.as_str())
                    .with_field("name", name),
                );
            }
            RestoreNotice::Started { name, id } => {
                let name = plain(&name);
                self.log(
                    Event::info(
                        format!("{family}.started_by_restore"),
                        format!(
                            "{}{name}{} was started by the restore of {}.",
                            if self.wsl { "" } else { "Container " },
                            short(&id, self.wsl),
                            self.label
                        ),
                    )
                    .with_field("name", name),
                );
            }
        }
    }

    /// The last two lines of a restore that did not finish, and the end of
    /// its progress.
    fn failed(&self, error: &RestoreError) {
        let cancelled = matches!(error, RestoreError::Cancelled(_));
        if let Some(left) = error.left().filter(|left| !left.is_empty()) {
            self.log(
                Event::warn(
                    if self.wsl { WSL_RESTORE_LEFT } else { RESTORE_LEFT },
                    format!(
                        "The restore of {} did not finish. {}",
                        self.label,
                        restore::left_sentence(left)
                    ),
                )
                .with_field("left", serde_json::to_value(left).unwrap_or_default()),
            );
        }
        let text = superbackup_core::redact::scrub(&error.to_string()).into_owned();
        let mut event = Event::error(RESTORE_FAILED, text).with_field("cancelled", cancelled);
        if let Some(left) = error.left() {
            event = event.with_field("left", serde_json::to_value(left).unwrap_or_default());
        }
        self.log(event);
        self.progress(
            if cancelled { RunStatus::Cancelled } else { RunStatus::Failed },
            Progress::default(),
        );
    }

    fn finished(&self, text: String) {
        self.log(Event::info(RESTORE_FINISHED, text));
        self.progress(RunStatus::Succeeded, Progress::default());
    }
}

// ---------------------------------------------------------------------------
// Fetching
// ---------------------------------------------------------------------------

/// A path inside a snapshot, as a path under `staging`. `None` for anything
/// that is not a plain relative path: the manifest's keys are checked when
/// it is parsed, and this does not rely on that.
fn staged_path(staging: &Path, relative: &str) -> Option<PathBuf> {
    let mut path = staging.to_path_buf();
    for piece in relative.split('/') {
        if piece.is_empty()
            || piece == "."
            || piece == ".."
            || piece.contains(['\\', ':'])
            || piece.chars().any(char::is_control)
        {
            return None;
        }
        path.push(piece);
    }
    Some(path)
}

/// Fetch these parts of the snapshot into the staging folder, laid out as
/// the snapshot is. `Err` is a restore that did not begin: nothing on any
/// engine has been touched.
async fn fetch_parts(
    teller: &Arc<Teller>,
    chosen: &Chosen,
    parts: &[Part],
    staging: &Path,
    cancel: &CancelToken,
) -> std::result::Result<(), RestoreError> {
    let nothing_left = || Left { undone: true, ..Left::default() };
    let total: u64 = parts.iter().filter_map(|p| p.bytes).sum();
    teller.phase(
        "stage",
        &format!(
            "Fetching {} of the backup from {}",
            human(total),
            plain(&chosen.destination.name)
        ),
    );
    // kopia has a cancel of its own; this run's is carried over to it.
    let (handle, token) = cancellation();
    let watching = cancel.clone();
    let carry = tokio::spawn(async move {
        watching.cancelled().await;
        handle.cancel();
    });
    let mut outcome = Ok(());
    for part in parts {
        if cancel.is_cancelled() {
            outcome = Err(RestoreError::Cancelled(nothing_left()));
            break;
        }
        let Some(target) = staged_path(staging, &part.path) else {
            outcome = Err(RestoreError::Failed {
                message: "Nothing was changed. The backup's index names a part that is not a \
                          path inside a backup, and the restore did not begin."
                    .to_string(),
                left: nothing_left(),
            });
            break;
        };
        if let Some(parent) = target.parent() {
            if let Err(e) = tokio::fs::create_dir_all(parent).await {
                outcome = Err(RestoreError::Failed {
                    message: format!(
                        "Nothing was changed. The staging folder could not be written to: {e}."
                    ),
                    left: nothing_left(),
                });
                break;
            }
        }
        let (events, mut rx) = EventSink::channel(64);
        let pump_teller = Arc::clone(teller);
        let what = part.path.clone();
        let pump = tokio::spawn(async move {
            while let Some(event) = rx.recv().await {
                if let KopiaEvent::Progress(mut progress) = event {
                    progress.current_path = Some(format!("Fetching {what}"));
                    pump_teller.progress(RunStatus::Running, progress);
                }
            }
        });
        let ctx = RunContext::new().with_cancel(token.clone()).with_events(events);
        let fetched = chosen
            .driver
            .restore(&format!("{}/{}", chosen.root, part.path), &target, &fetch_options(), &ctx)
            .await;
        // `ctx` owns the sink; the pump ends when the last one is dropped.
        drop(ctx);
        let _ = pump.await;
        if let Err(e) = fetched {
            outcome = Err(if cancel.is_cancelled() {
                RestoreError::Cancelled(nothing_left())
            } else {
                tracing::warn!(command = %e.command, failure = ?e.failure, "fetching a part failed");
                RestoreError::Failed {
                    message: format!(
                        "Nothing was changed. The backup's {} could not be fetched from {}: {}",
                        part.path,
                        plain(&chosen.destination.name),
                        e.message
                    ),
                    left: nothing_left(),
                }
            });
            break;
        }
    }
    carry.abort();
    outcome
}

/// A restore's private folder: under the staging folder, named for the run.
async fn run_folder(runtime: &Runtime, run_id: Uuid) -> Result<Staging> {
    let dir = restore_root(runtime).await.join(format!("restore-{}", run_id.simple()));
    private_folder(dir).await
}

/// Stop the restore when the daemon stops. Returns the task to end with it.
fn stop_with_the_daemon(runtime: &Runtime, cancel: &CancelToken) -> tokio::task::JoinHandle<()> {
    let mut shutdown = runtime.subscribe_shutdown();
    let cancel = cancel.clone();
    tokio::spawn(async move {
        if shutdown.recv().await.is_ok() {
            cancel.cancel(CancelReason::Shutdown);
        }
    })
}

fn room_refusal(needed: u64, free: Option<u64>, dir: &Path) -> Option<String> {
    let free = free?;
    (free < needed).then(|| {
        format!(
            "Nothing was changed. Fetching the backup needs about {} free in {} and {} is \
             available.",
            human(needed),
            dir.display(),
            human(free)
        )
    })
}

// ---------------------------------------------------------------------------
// Containers
// ---------------------------------------------------------------------------

fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// One sentence for what a containers restore did. Names; nothing else.
fn restored_sentence(done: &Restored, label: &str, onto: &str) -> String {
    let count = |kind: &str| done.made.iter().filter(|row| row.kind == kind).count();
    let mut parts = Vec::new();
    for (kind, one, many) in [
        ("container", "container", "containers"),
        ("volume", "volume", "volumes"),
        ("network", "network", "networks"),
    ] {
        if count(kind) > 0 {
            parts.push(counted(count(kind), one, many));
        }
    }
    if !done.images.is_empty() {
        parts.push(counted(done.images.len(), "image", "images"));
    }
    let made = if parts.is_empty() { "nothing new".to_string() } else { parts.join(", ") };
    let names: Vec<String> = done.made.iter().map(|row| plain(&row.name)).collect();
    let mut text = format!("The restore of {label} onto {onto} made {made}");
    if !names.is_empty() {
        text.push_str(&format!(": {}", names.join(", ")));
    }
    text.push('.');
    if !done.removed.is_empty() {
        text.push_str(&format!(
            " It removed {} first, as the request said to.",
            done.removed
                .iter()
                .map(|row| format!("the {} {}", row.kind, plain(&row.name)))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if done.started.is_empty() {
        text.push_str(" Nothing was started.");
    } else {
        text.push_str(&format!(" Started: {}.", done.started.join(", ")));
    }
    for row in &done.not_started {
        text.push_str(&format!(" {} was not started: {}", plain(&row.name), row.reason));
    }
    let kept = restore::safety_sentence(&done.safety_copies);
    if !kept.is_empty() {
        text.push(' ');
        text.push_str(&kept);
    }
    text
}

pub(super) async fn start_containers(
    runtime: &Arc<Runtime>,
    chosen: Chosen,
    engine: Option<String>,
    only: Vec<String>,
    options: ContainerRestoreOptions,
    replaces: Vec<String>,
) -> Result<StartedReply> {
    // Everything that can be refused is refused here, before a run exists
    // and before anything large is fetched.
    let look = look_at_containers(runtime, &chosen, engine.as_deref(), &only, &options).await?;
    if let Some(refusal) = look.plan.refusal.clone() {
        return Err(Error::Validation(refusal));
    }
    if let Some(refusal) = restore::unnamed_refusal(&look.plan.replaces, &replaces) {
        return Err(Error::Validation(refusal));
    }
    if !options.replaces_existing() && !replaces.is_empty() {
        return Err(Error::Validation(
            "Nothing was changed. The request names things to remove, and did not choose to \
             replace anything. Choose `replace`, or leave `replaces` out."
                .to_string(),
        ));
    }

    let run_id = Uuid::new_v4();
    let extract = options.choice == RestoreChoice::Extract;
    let onto = match (&look.engine, &options.target) {
        (Some(engine), _) => plain(&engine.label),
        (None, Some(target)) => target.display().to_string(),
        (None, None) => String::new(),
    };
    let teller = Arc::new(Teller {
        runtime: Arc::clone(runtime),
        run_id,
        job_id: chosen.job.as_ref().map(|job| job.id),
        destination_id: chosen.destination.id,
        label: chosen.label(),
        wsl: false,
    });
    let what = match options.choice {
        RestoreChoice::AsNew => "as new containers and volumes, beside what is there",
        RestoreChoice::Replace => "replacing what is there",
        RestoreChoice::VolumesOnly if options.replace_volumes => {
            "its volumes only, replacing those that are there"
        }
        RestoreChoice::VolumesOnly => "its volumes only, as new volumes",
        RestoreChoice::ImagesOnly => "its images only",
        RestoreChoice::Extract => "as files",
    };
    teller.log(
        Event::info(
            RESTORE_STARTED,
            format!(
                "Restoring {} (snapshot {}) {} {onto}: {what}.",
                teller.label,
                short_snapshot(&chosen.snapshot),
                if extract { "into" } else { "onto" }
            ),
        )
        .with_field("kind", "containers")
        .with_field("choice", options.choice.as_str())
        .with_field("snapshot", chosen.snapshot.clone()),
    );
    // What the containers this run creates are allowed, as the plan it is
    // held to said it. The request carries no word that anybody read these,
    // so the record of the run says them itself, before anything is made.
    for check in look.plan.checks.iter().filter(|c| c.code == powers::CHECK_CODE) {
        // The whole sentence: it is the plan's own, built from fixed words
        // and from names already cut to length.
        let said: String = check.text.chars().filter(|c| !c.is_control()).collect();
        teller.log(
            Event::warn(RESTORE_ALLOWS, superbackup_core::redact::scrub(&said))
                .with_field("name", plain(&check.target)),
        );
    }

    let cancel = CancelToken::new();
    let live = runtime.containers.begin_restore(run_id, cancel.clone());
    let note =
        format!("Restoring {} {} {onto}.", teller.label, if extract { "into" } else { "onto" });
    let runtime = Arc::clone(runtime);
    tokio::spawn(async move {
        let _live = live;
        let stopper = stop_with_the_daemon(&runtime, &cancel);
        if extract {
            match extract_run(&runtime, &teller, &chosen, &look, &options, &cancel).await {
                Ok(done) => {
                    for warning in &done.warnings {
                        teller.log(Event::warn("restore.warning", warning.clone()));
                    }
                    let text = format!(
                        "The backup {} was written to {} as files: {} and {}.",
                        teller.label,
                        done.folder,
                        counted(done.volumes.len(), "volume", "volumes"),
                        counted(done.files.len(), "other file", "other files")
                    );
                    teller.log(
                        Event::info(CONTAINERS_RESTORED, text.clone()).with_field(
                            "extracted",
                            serde_json::to_value(&done).unwrap_or_default(),
                        ),
                    );
                    teller.finished(text);
                }
                Err(error) => teller.failed(&error),
            }
        } else {
            match engine_run(&runtime, &teller, &chosen, look, &options, &replaces, &cancel).await {
                Ok((done, onto)) => {
                    for warning in &done.warnings {
                        teller.log(Event::warn(
                            "restore.warning",
                            superbackup_core::redact::scrub(warning),
                        ));
                    }
                    let text = restored_sentence(&done, &teller.label, &onto);
                    teller.log(
                        Event::info(CONTAINERS_RESTORED, text.clone())
                            .with_field("result", serde_json::to_value(&done).unwrap_or_default()),
                    );
                    teller.finished(text);
                }
                Err(error) => teller.failed(&error),
            }
        }
        stopper.abort();
    });

    Ok(StartedReply { run_id, started: true, note: Some(note) })
}

async fn extract_run(
    runtime: &Arc<Runtime>,
    teller: &Arc<Teller>,
    chosen: &Chosen,
    look: &ContainersLook,
    options: &ContainerRestoreOptions,
    cancel: &CancelToken,
) -> std::result::Result<ExtractedReply, RestoreError> {
    let fail = |message: String| RestoreError::Failed { message, left: Left::default() };
    let staging = run_folder(runtime, teller.run_id).await.map_err(|e| fail(e.to_string()))?;
    let parts = restore::extract_parts(&look.manifest, look.only.as_deref());
    fetch_parts(teller, chosen, &parts, staging.dir(), cancel).await?;
    let target = options.target.clone().unwrap_or_default();
    teller.phase("volumes", &format!("Writing files into {}", target.display()));
    let manifest = look.manifest.clone();
    let only = look.only.clone();
    let from = staging.dir().to_path_buf();
    let token = cancel.clone();
    let written = tokio::task::spawn_blocking(move || {
        restore::extract_to_folder(&manifest, &from, &target, only.as_deref(), &token)
    })
    .await
    .map_err(|e| fail(format!("Writing the files did not finish: {e}.")))?;
    // `staging` is dropped, and with it the fetched copy, on every path out.
    written.map_err(fail)
}

async fn engine_run(
    runtime: &Arc<Runtime>,
    teller: &Arc<Teller>,
    chosen: &Chosen,
    look: ContainersLook,
    options: &ContainerRestoreOptions,
    replaces: &[String],
    cancel: &CancelToken,
) -> std::result::Result<(Restored, String), RestoreError> {
    let fail = |message: String| RestoreError::Failed { message, left: Left::default() };
    let Some(engine) = look.engine else {
        return Err(fail("Nothing was changed. No engine was found to restore onto.".to_string()));
    };
    let onto = plain(&engine.label);
    let staging = run_folder(runtime, teller.run_id).await.map_err(|e| fail(e.to_string()))?;

    // What to fetch is what the plan's steps read; the plan the executor
    // makes again in a moment is checked against what was fetched.
    let survey = backup::survey(&engine, &Limits::default())
        .await
        .map_err(|e| fail(format!("Nothing was changed. {e}")))?;
    let plan = superbackup_core::containers::plan::plan_restore(
        &look.manifest,
        &survey.state,
        &options.plan_options(look.only.clone()),
    );
    let parts = restore::needed_parts(&look.manifest, &plan);
    let (needed, _) = restore::staging_need(&parts);
    if let Some(refusal) = room_refusal(needed, free_at(staging.dir()), staging.dir()) {
        return Err(RestoreError::Refused(refusal));
    }
    fetch_parts(teller, chosen, &parts, staging.dir(), cancel).await?;

    // One at a time with backups: both stop and start containers, and
    // neither should find the other's in the middle.
    let turn = runtime.containers.interrupting();
    let _turn = tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            return Err(RestoreError::Cancelled(Left { undone: true, ..Left::default() }));
        }
        guard = turn.lock_owned() => guard,
    };
    let journal = journal_of(runtime);
    let done = restore::restore(RestoreRequest {
        engine: &engine,
        manifest: &look.manifest,
        staging: staging.dir(),
        options,
        only: look.only.clone(),
        consented: replaces,
        journal: &journal,
        run_id: teller.run_id.to_string(),
        journal_tags: chosen.tags(),
        cancel: cancel.clone(),
        notify: teller.notify(),
        limits: Limits::default(),
        helper: HelperOptions::default(),
        shown: &look.shown,
        safety: Some(&look.safety),
    })
    .await?;
    Ok((done, onto))
}

// ---------------------------------------------------------------------------
// WSL
// ---------------------------------------------------------------------------

fn wsl_sentence(done: &WslRestored, label: &str) -> String {
    if done.name.is_empty() {
        return format!(
            "The export of {} from {label} was written to {}.",
            done.distro, done.location
        );
    }
    let mut text = format!(
        "The distribution {} from {label} was imported as {} into {}.",
        plain(&done.distro),
        plain(&done.name),
        done.location
    );
    if done.replaced {
        text.push_str(match &done.safety_copy {
            Some(_) => {
                " The distribution that had that name was unregistered first; its export was kept."
            }
            None => {
                " The distribution that had that name was unregistered first, and was not exported."
            }
        });
    }
    match &done.opens_as {
        Some(user) => text.push_str(&format!(" It opens as {}.", plain(user))),
        None => text.push_str(" It opens as root."),
    }
    if done.started {
        text.push_str(" It was started once.");
    }
    text
}

pub(super) async fn start_wsl(
    runtime: &Arc<Runtime>,
    chosen: Chosen,
    distro: Option<String>,
    options: WslRestoreOptions,
    replaces: Vec<String>,
) -> Result<StartedReply> {
    let manifest = wsl_manifest(runtime, &chosen).await?;
    let places = wsl_places(runtime, None).await;
    let host = runtime.containers.machine();
    let plan = wsl_restore::outline(
        host.as_ref(),
        &manifest,
        distro.as_deref(),
        &options,
        &WslRestoreContext {
            snapshot: &chosen.snapshot,
            engine_hosts: &[],
            default_root: &places.default_root,
            safety_dir: &places.safety_dir,
            staging_dir: &places.staging_dir,
            free_at: &free_at,
        },
    )
    .await;
    if let Some(refusal) = plan.refusal.clone() {
        return Err(Error::Validation(refusal));
    }
    if let Some(row) = plan.replaces.iter().find(|row| !replaces.contains(&row.key)) {
        let name = row.key.strip_prefix("distro:").unwrap_or(&row.key);
        return Err(Error::Validation(format!(
            "Nothing was changed. This restore would unregister the distribution {name}, and \
             the request did not name it. Ask for the plan again and confirm what it shows."
        )));
    }
    if options.choice != WslRestoreChoice::Replace && !replaces.is_empty() {
        return Err(Error::Validation(
            "Nothing was changed. The request names a distribution to unregister, and did not \
             choose to replace one. Choose `replace`, or leave `replaces` out."
                .to_string(),
        ));
    }
    let (part, size) =
        wsl_restore::needed_part(&manifest, distro.as_deref()).map_err(Error::Validation)?;

    let run_id = Uuid::new_v4();
    let teller = Arc::new(Teller {
        runtime: Arc::clone(runtime),
        run_id,
        job_id: chosen.job.as_ref().map(|job| job.id),
        destination_id: chosen.destination.id,
        label: chosen.label(),
        wsl: true,
    });
    let what = match options.choice {
        WslRestoreChoice::AsNew => format!("as a new distribution called {}", plain(&plan.name)),
        WslRestoreChoice::Replace => {
            format!("in place of the distribution {}", plain(&plan.name))
        }
        WslRestoreChoice::SaveExport => format!("as an export file at {}", plan.location),
    };
    teller.log(
        Event::info(
            RESTORE_STARTED,
            format!(
                "Restoring the distribution {} from {} (snapshot {}) {what}.",
                plain(&plan.distro),
                teller.label,
                short_snapshot(&chosen.snapshot)
            ),
        )
        .with_field("kind", "wsl")
        .with_field("choice", options.choice.as_str())
        .with_field("snapshot", chosen.snapshot.clone()),
    );

    let cancel = CancelToken::new();
    let live = runtime.containers.begin_restore(run_id, cancel.clone());
    let note = format!("Restoring the distribution {} {what}.", plain(&plan.distro));
    let runtime = Arc::clone(runtime);
    tokio::spawn(async move {
        let _live = live;
        let stopper = stop_with_the_daemon(&runtime, &cancel);
        let done = wsl_run(
            &runtime,
            &teller,
            &chosen,
            &manifest,
            distro.as_deref(),
            &options,
            &replaces,
            Part { path: part, bytes: size, directory: false },
            &cancel,
        )
        .await;
        match done {
            Ok(done) => {
                for warning in &done.warnings {
                    teller.log(Event::warn(
                        "restore.warning",
                        superbackup_core::redact::scrub(warning),
                    ));
                }
                let text = wsl_sentence(&done, &teller.label);
                teller.log(
                    Event::info(WSL_RESTORED, text.clone())
                        .with_field("result", serde_json::to_value(&done).unwrap_or_default()),
                );
                teller.finished(text);
            }
            Err(error) => teller.failed(&error),
        }
        stopper.abort();
    });
    Ok(StartedReply { run_id, started: true, note: Some(note) })
}

#[allow(clippy::too_many_arguments)]
async fn wsl_run(
    runtime: &Arc<Runtime>,
    teller: &Arc<Teller>,
    chosen: &Chosen,
    manifest: &WslManifest,
    distro: Option<&str>,
    options: &WslRestoreOptions,
    replaces: &[String],
    part: Part,
    cancel: &CancelToken,
) -> std::result::Result<WslRestored, RestoreError> {
    let fail = |message: String| RestoreError::Failed { message, left: Left::default() };
    let staging = run_folder(runtime, teller.run_id).await.map_err(|e| fail(e.to_string()))?;
    let needed = part.bytes.map(|bytes| bytes + bytes / 100 + 64 * 1024 * 1024);
    if let Some(refusal) =
        needed.and_then(|needed| room_refusal(needed, free_at(staging.dir()), staging.dir()))
    {
        return Err(RestoreError::Refused(refusal));
    }
    fetch_parts(teller, chosen, std::slice::from_ref(&part), staging.dir(), cancel).await?;

    let places = wsl_places(runtime, Some(staging.dir().to_path_buf())).await;
    let host = runtime.containers.machine();
    let journal = journal_of(runtime);
    // The export is fetched: the staging folder needs no more room, and
    // asking how much it has would refuse a restore for the space its own
    // download took.
    let fetched_into = staging.dir().to_path_buf();
    let free_now = move |path: &Path| if path == fetched_into { None } else { free_at(path) };
    wsl_restore::restore(WslRestoreRequest {
        host: host.as_ref(),
        manifest,
        distro,
        staging: staging.dir(),
        options,
        consented: replaces,
        ctx: WslRestoreContext {
            snapshot: &chosen.snapshot,
            engine_hosts: &[],
            default_root: &places.default_root,
            safety_dir: &places.safety_dir,
            staging_dir: &places.staging_dir,
            free_at: &free_now,
        },
        journal: &journal,
        run_id: teller.run_id.to_string(),
        journal_tags: chosen.tags(),
        cancel: cancel.clone(),
        notify: teller.notify(),
    })
    .await
}

// ---------------------------------------------------------------------------
// What a restore that never finished left
// ---------------------------------------------------------------------------

fn live_runs(runtime: &Arc<Runtime>) -> impl Fn(&str) -> bool + Sync {
    let containers = Arc::clone(&runtime.containers);
    move |run_id: &str| containers.is_live(run_id)
}

fn left_names(things: &[&LeftThing]) -> String {
    things
        .iter()
        .map(|thing| {
            let id = thing.id.as_deref().map(|id| short(id, false)).unwrap_or_default();
            format!("the {} {}{id}", thing.kind.as_str(), plain(&thing.name))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Whether `name` is a folder this file makes for a restore or for a
/// restore's index: `restore-` or `restore-index-` and a run's 32 hex
/// digits, and nothing else.
fn is_restore_folder(name: &str) -> bool {
    let id = name.strip_prefix("restore-index-").or_else(|| name.strip_prefix("restore-"));
    id.is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Remove what restores that were killed had fetched and never got to
/// delete. Returns how many folders went.
///
/// A restore's folder is removed when the restore ends. A daemon that is
/// killed removes nothing, and what the folder holds is a backup,
/// unencrypted: container descriptions with their environment, volumes, a
/// distribution's whole filesystem. At start no restore of this daemon's is
/// running, so every such folder is a dead one.
///
/// Only folders named exactly as this file names them are touched — the
/// staging folder can be one a person chose, with other things in it — and
/// something of that name that is a link is left alone, not followed.
async fn clear_dead_staging(runtime: &Runtime) -> usize {
    let root = restore_root(runtime).await;
    let cleared = tokio::task::spawn_blocking(move || {
        let Ok(entries) = std::fs::read_dir(&root) else { return 0 };
        let mut removed = 0;
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name.to_str().is_some_and(is_restore_folder) {
                continue;
            }
            // Of the entry itself: a link or a junction says so here.
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_symlink() || !kind.is_dir() {
                continue;
            }
            match std::fs::remove_dir_all(entry.path()) {
                Ok(()) => removed += 1,
                Err(e) => tracing::warn!(
                    error = %e,
                    folder = %entry.path().display(),
                    "a dead restore's staging folder could not be removed"
                ),
            }
        }
        removed
    })
    .await;
    cleared.unwrap_or(0)
}

/// Say, once, what restores that were killed left behind. Called when the
/// daemon starts. Removes nothing from any engine: that is `doctor --fix`,
/// which a person runs.
///
/// A distribution is different. Nothing can be told about one a killed
/// import left, and nothing is ever unregistered by this application on its
/// own; so it is said, with how to remove it, and forgotten.
pub async fn report_left(runtime: &Arc<Runtime>) {
    let cleared = clear_dead_staging(runtime).await;
    if cleared > 0 {
        runtime.record_event(Event::info(
            "restore.staging_cleared",
            format!(
                "Removed what {} had fetched into the staging folder: {} unencrypted, left \
                 there when superbackup stopped without finishing.",
                if cleared == 1 { "a restore" } else { "restores" },
                if cleared == 1 { "a backup's files" } else { "backups' files" },
            ),
        ));
    }
    let journal = journal_of(runtime);
    if !journal.path().exists() {
        return;
    }
    let is_live = live_runs(runtime);
    let host = runtime.containers.machine();
    match wsl_restore::settle_left(&journal, host.as_ref(), &is_live) {
        Ok(said) => {
            for sentence in said {
                runtime.record_event(Event::warn(WSL_RESTORE_LEFT, sentence));
            }
        }
        // The backup's recovery has said the journal cannot be read.
        Err(_) => return,
    }
    let Ok(things) = restore::left_things(&journal, &is_live) else {
        return;
    };
    let mut runs: BTreeMap<&str, Vec<&LeftThing>> = BTreeMap::new();
    for thing in things.iter().filter(|thing| thing.kind != MadeKind::Distro) {
        runs.entry(thing.run_id.as_str()).or_default().push(thing);
    }
    for (run_id, things) in runs {
        let job = things
            .iter()
            .find_map(|thing| thing.job_name.as_deref())
            .map(plain)
            .unwrap_or_else(|| "a backup".to_string());
        let replacing = things.iter().any(|thing| thing.replacing);
        let advice = if replacing {
            "It was replacing what was there, so what it made is all there is under those \
             names, and nothing of it is removed for you. Run the same restore again to finish \
             it."
        } else {
            "`superbackup doctor --fix` removes what it made and nothing else."
        };
        let rows: Vec<_> = things.iter().map(|thing| thing.row()).collect();
        let mut event = Event::warn(
            RESTORE_LEFT,
            format!(
                "A restore of {job} did not finish: superbackup stopped while it was working. \
                 It had recorded making {}. {advice}",
                left_names(&things)
            ),
        )
        .with_field("left", serde_json::to_value(&rows).unwrap_or_default());
        if let Ok(run) = Uuid::parse_str(run_id) {
            event = event.with_run(run);
        }
        runtime.record_event(event);
    }
}

/// Doctor's line about what restores left.
pub(super) async fn doctor_check(runtime: &Arc<Runtime>, fix: bool) -> (DoctorCheck, bool) {
    let mut check = DoctorCheck {
        id: "containers.restore_left".to_string(),
        title: "Nothing is left half-made by a restore that did not finish".to_string(),
        status: CheckStatus::Pass,
        detail: None,
        hint: None,
        fixable: false,
    };
    let journal = journal_of(runtime);
    if !journal.path().exists() {
        return (check, false);
    }
    let is_live = live_runs(runtime);
    let engines = Found(runtime);
    let limits = Limits::default();
    let mut fixed = false;
    let mut said: Vec<String> = Vec::new();

    if fix {
        let _one_at_a_time = runtime.containers.recovering().await;
        let host = runtime.containers.machine();
        if let Ok(sentences) = wsl_restore::settle_left(&journal, host.as_ref(), &is_live) {
            for sentence in sentences {
                runtime.record_event(Event::warn(WSL_RESTORE_LEFT, sentence));
                fixed = true;
            }
        }
        match restore::remove_left(&journal, &engines, &limits, &is_live).await {
            Ok(cleanup) => {
                for thing in &cleanup.removed {
                    fixed = true;
                    runtime.record_event(
                        Event::info(
                            "containers.restore_cleaned",
                            format!(
                                "The {} {} was removed: a restore that did not finish had \
                                 made it, and the engine confirmed it carries that restore's \
                                 label.",
                                thing.kind.as_str(),
                                plain(&thing.name)
                            ),
                        )
                        .with_field("kind", thing.kind.as_str())
                        .with_field("name", plain(&thing.name)),
                    );
                }
                fixed |= !cleanup.gone.is_empty();
                for (thing, why) in &cleanup.left_alone {
                    fixed = true;
                    let sentence = format!(
                        "The {} {} was left where it is: {why}",
                        thing.kind.as_str(),
                        plain(&thing.name)
                    );
                    runtime.record_event(Event::warn(RESTORE_LEFT, sentence.clone()));
                    said.push(sentence);
                }
            }
            Err(e) => {
                check.status = CheckStatus::Warn;
                check.detail =
                    Some(format!("The record of what restores made could not be read: {e}"));
                return (check, false);
            }
        }
    }

    let things = match restore::look_at_left(&journal, &engines, &limits, &is_live).await {
        Ok(things) => things,
        Err(e) => {
            check.status = CheckStatus::Warn;
            check.detail = Some(format!("The record of what restores made could not be read: {e}"));
            return (check, fixed);
        }
    };
    let distros: Vec<LeftThing> = restore::left_things(&journal, &is_live)
        .unwrap_or_default()
        .into_iter()
        .filter(|thing| thing.kind == MadeKind::Distro && thing.endpoint == WSL_ENDPOINT)
        .collect();
    if things.is_empty() && distros.is_empty() {
        if !said.is_empty() {
            check.detail = Some(said.join(" "));
        }
        return (check, fixed);
    }
    check.status = CheckStatus::Warn;
    check.fixable = true;
    let mut lines: Vec<String> = things
        .iter()
        .map(|(thing, presence)| {
            let state = match presence {
                Presence::Ours if thing.replacing => {
                    "there; it took the place of something the restore removed, and is kept"
                        .to_string()
                }
                Presence::Ours => "there, carrying that restore's label".to_string(),
                Presence::NotOurs => {
                    "something of that name is there that the restore did not make; it is \
                     left alone"
                        .to_string()
                }
                Presence::Gone => "no longer there".to_string(),
                Presence::Unknown(why) => format!("could not be looked at ({why})"),
            };
            format!("the {} {}: {state}", thing.kind.as_str(), plain(&thing.name))
        })
        .collect();
    lines.extend(distros.iter().map(|thing| {
        format!("the distribution {}: an import of it did not finish", plain(&thing.name))
    }));
    check.detail = Some(format!(
        "A restore that did not finish recorded making: {}.{}",
        lines.join("; "),
        if said.is_empty() { String::new() } else { format!(" {}", said.join(" ")) }
    ));
    check.hint = Some(
        "`superbackup doctor --fix` removes what such a restore made, after the engine confirms \
         each thing carries that restore's label. It never removes what a replace put in place \
         of something, and never unregisters a WSL distribution."
            .to_string(),
    );
    (check, fixed)
}
