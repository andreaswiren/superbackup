//! Backing up containers: carrying out a [`BackupPlan`].
//!
//! The planner ([`super::plan`]) decides; this does. It walks the plan's
//! steps in order and writes one folder, laid out as
//! `docs/design/CONTAINERS.md` §4.3 says, which the caller then snapshots.
//!
//! # The promise
//!
//! **Whatever this stops, it starts again** — when the copy fails, when the
//! run is cancelled, when its time limit passes. And when the process dies
//! instead, [`recover`] does it at the next start, from the journal:
//!
//! - an entry is written to the [`Journal`], and synced, *before* each stop
//!   or pause is asked for;
//! - it is cleared only after the engine has confirmed the container is
//!   running again;
//! - a container that could not be started is left in the journal, named in
//!   a warning, and tried again at the next start.
//!
//! # What may be interrupted, and what may not
//!
//! Reading — listing, inspecting, exporting an image, copying a volume — is
//! abandoned the moment the run is cancelled. A stop that has been asked for
//! is waited out, because a container half stopped is in no state to be
//! started again; and the resume phase does not look at the cancel token at
//! all. Every request has a deadline, so "waited out" has an end.
//!
//! # What never leaves this module
//!
//! A container's inspect document is written to the staging folder as the
//! engine gave it — environment variables, labels, command line and all —
//! because that is what restores it. It goes nowhere else. No [`Notice`],
//! warning, note or error carries a value from it: they name containers,
//! volumes and images, and say what happened.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::io::AsyncWriteExt;

use super::docker::client::{helper_body, HelperSpec, LABEL_ROLE, LABEL_RUN, ROLE_HELPER};
use super::docker::stream::ByteStream;
use super::docker::types::ContainerInspect;
use super::docker::{Client, EngineError, EngineProduct, Outcome, TargetOs};
use super::host::{Host, Pending};
use super::journal::{Entry, EntryKind, Journal};
use super::manifest::{self, Manifest};
use super::plan::{
    plan_backup, BackupOptions, BackupPlan, BackupStep, EngineFacts, EngineState, Quiesce,
    QuiesceAction, Warning,
};
use crate::engine::CancelToken;

/// The plain-text instructions written beside the manifest.
pub const RESTORE_FILE: &str = "RESTORE.txt";

/// An engine a backup talks to: a connection, and what to call it.
#[derive(Debug, Clone)]
pub struct Engine {
    pub client: Client,
    /// The engine's address as the journal and the manifest record it.
    pub url: String,
    pub context: Option<String>,
    /// What discovery took it for. The engine's own answer wins when it has
    /// one.
    pub product: EngineProduct,
    /// What to call it to a person.
    pub label: String,
}

/// How long each kind of request is given. `docs/design/CONTAINERS.md` §3.5.
#[derive(Debug, Clone)]
pub struct Limits {
    /// On top of a container's stop timeout, before the run gives up waiting
    /// for the engine to say it has stopped.
    pub stop_grace: Duration,
    /// Pause, unpause, start, and creating or removing a helper.
    pub lifecycle: Duration,
    /// Listing and inspecting.
    pub listing: Duration,
    /// `/system/df`, which walks every layer and is slow on a busy engine.
    pub usage: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            stop_grace: Duration::from_secs(30),
            lifecycle: Duration::from_secs(30),
            listing: Duration::from_secs(60),
            usage: Duration::from_secs(150),
        }
    }
}

/// How the helper containers that read volumes are made.
///
/// A helper is created and never started: the engine is asked for an archive
/// of the volume it has mounted read-only. The defaults are what a backup
/// uses. A test against a real engine names its helpers so they can be told
/// from anything else, and uses an image that is already there.
#[derive(Debug, Clone)]
pub struct HelperOptions {
    /// `None` builds [`super::docker::client::HELPER_IMAGE`] from nothing —
    /// one empty folder, imported locally, no registry involved.
    pub image: Option<String>,
    pub name_prefix: String,
    /// Beside the role and run labels, which are always set.
    pub labels: BTreeMap<String, String>,
}

impl Default for HelperOptions {
    fn default() -> Self {
        HelperOptions {
            image: None,
            name_prefix: "superbackup-helper".to_string(),
            labels: BTreeMap::new(),
        }
    }
}

/// Where a run is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Phase {
    Preflight,
    Record,
    Images,
    Quiesce,
    Volumes,
    Resume,
    Manifest,
    /// WSL only: the export, which is also what stops the distribution.
    Export,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Preflight => "preflight",
            Phase::Record => "record",
            Phase::Images => "images",
            Phase::Quiesce => "quiesce",
            Phase::Volumes => "volumes",
            Phase::Resume => "resume",
            Phase::Manifest => "manifest",
            Phase::Export => "export",
        }
    }
}

/// Why something a backup stopped is being started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResumeReason {
    AfterBackup,
    AfterFailure,
    RecoveredOnStart,
}

impl ResumeReason {
    pub fn as_str(self) -> &'static str {
        match self {
            ResumeReason::AfterBackup => "after_backup",
            ResumeReason::AfterFailure => "after_failure",
            ResumeReason::RecoveredOnStart => "recovered_on_start",
        }
    }
}

/// What a run says while it works. Names and numbers; never a value from a
/// container's configuration.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    Phase {
        phase: Phase,
        detail: String,
    },
    /// Bytes written to the staging folder so far, and what is being read.
    Copying {
        what: String,
        bytes: u64,
        total: Option<u64>,
    },
    /// The backup stopped or paused this. Not the user: the difference is the
    /// whole point of saying it.
    Interrupted {
        name: String,
        id: String,
        paused: bool,
    },
    Resumed {
        name: String,
        id: String,
        paused: bool,
        reason: ResumeReason,
    },
    /// It could not be started again. The journal still holds it.
    LeftStopped {
        name: String,
        id: String,
        error: String,
    },
}

pub type Notify = Arc<dyn Fn(Notice) + Send + Sync>;

/// A `Notify` nobody listens to.
pub fn quiet() -> Notify {
    Arc::new(|_| {})
}

/// Everything one containers backup needs.
pub struct BackupRequest<'a> {
    pub engine: &'a Engine,
    pub options: &'a BackupOptions,
    pub host: TargetOs,
    /// An existing, empty, private folder. Everything is written here.
    pub staging: &'a Path,
    pub journal: &'a Journal,
    pub run_id: String,
    /// Added to every journal entry: which job this was, so a run that never
    /// finished can still be named.
    pub journal_tags: BTreeMap<String, Value>,
    pub cancel: CancelToken,
    pub notify: Notify,
    pub limits: Limits,
    pub helper: HelperOptions,
    /// Free bytes where the staging folder is. `None` asks the platform.
    pub free_bytes: Option<u64>,
}

impl std::fmt::Debug for BackupRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackupRequest")
            .field("engine", &self.engine.url)
            .field("run_id", &self.run_id)
            .finish_non_exhaustive()
    }
}

/// A finished staging folder.
#[derive(Debug, Clone)]
pub struct Backup {
    pub manifest: Manifest,
    /// What went wrong without stopping the backup. Each one makes the run
    /// finish "with warnings".
    pub warnings: Vec<String>,
    /// What a person should know and need not worry about.
    pub notes: Vec<String>,
    /// Bytes written to the staging folder.
    pub bytes: u64,
}

/// Why there is no staging folder to snapshot.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BackupError {
    /// Nothing is wrong; there is nothing to do this time.
    #[error("{0}")]
    Skip(String),
    /// The backup will not be made as asked. Nothing was touched.
    #[error("{0}")]
    Refused(String),
    #[error(
        "The backup was stopped before it finished. Everything it had stopped is running again."
    )]
    Cancelled,
    #[error("{0}")]
    Failed(String),
}

/// What an engine holds, read without changing anything.
#[derive(Debug, Clone)]
pub struct Survey {
    pub state: EngineState,
    /// Each container's own description, as the engine gave it.
    pub inspects: Vec<ContainerInspect>,
}

/// One request, with a deadline of its own.
pub(crate) async fn within<T>(
    limit: Duration,
    what: &str,
    request: impl std::future::Future<Output = Result<T, EngineError>>,
) -> Result<T, EngineError> {
    match tokio::time::timeout(limit, request).await {
        Ok(result) => result,
        Err(_) => Err(EngineError::Timeout { what: what.to_string(), after: limit }),
    }
}

/// Read everything planning needs. Changes nothing on the engine.
pub async fn survey(engine: &Engine, limits: &Limits) -> Result<Survey, BackupError> {
    let failed = |what: &str, e: EngineError| match e {
        EngineError::NotRunning { .. } => {
            BackupError::Skip(format!("{} is not running.", engine.label))
        }
        e => BackupError::Failed(format!("{} could not be read while {what}: {e}", engine.label)),
    };
    let client = &engine.client;
    let version = within(limits.listing, "asking its version", client.version())
        .await
        .map_err(|e| failed("asking its version", e))?;
    let info = within(limits.listing, "asking what it can do", client.info())
        .await
        .map_err(|e| failed("asking what it can do", e))?;
    let listed = within(limits.listing, "listing containers", client.containers(true))
        .await
        .map_err(|e| failed("listing containers", e))?;
    let mut inspects = Vec::with_capacity(listed.len());
    for summary in &listed {
        match within(
            limits.listing,
            "inspecting a container",
            client.inspect_container(&summary.id),
        )
        .await
        {
            Ok(inspect) => inspects.push(inspect),
            // Removed between the listing and now. It is not there to back up.
            Err(EngineError::NotFound { .. }) => {}
            Err(e) => return Err(failed("inspecting a container", e)),
        }
    }
    let images = within(limits.listing, "listing images", client.images())
        .await
        .map_err(|e| failed("listing images", e))?;
    let volumes = within(limits.listing, "listing volumes", client.volumes())
        .await
        .map_err(|e| failed("listing volumes", e))?;
    let networks = within(limits.listing, "listing networks", client.networks())
        .await
        .map_err(|e| failed("listing networks", e))?;
    // Sizes are worth having and not worth failing for.
    let usage = within(limits.usage, "measuring disk use", client.disk_usage()).await.ok();

    let said = EngineProduct::from_platform_name(&version.platform.name);
    let facts = EngineFacts {
        endpoint: engine.url.clone(),
        context: engine.context.clone(),
        product: if said != EngineProduct::Unknown { said } else { engine.product },
        version: version.version.clone(),
        api_version: version.api_version.clone(),
        os: if info.os_type.is_empty() { version.os.clone() } else { info.os_type.clone() },
        arch: version.arch.clone(),
        can_pause: info.can_pause(),
    };
    let state =
        EngineState::assemble(facts, &inspects, &images, &volumes, &networks, usage.as_ref());
    Ok(Survey { state, inspects })
}

/// What the staging folder has to hold, against what it can.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Space {
    pub needed: u64,
    /// `None` when the platform would not say; nothing is refused then.
    pub free: Option<u64>,
}

impl Space {
    pub fn is_enough(&self) -> bool {
        self.free.is_none_or(|free| free >= self.needed)
    }
}

/// Volumes, full images, and room for tar framing and the small files.
pub fn space_for(plan: &BackupPlan, staging: &Path, free_bytes: Option<u64>) -> Space {
    let payload = plan.estimate.staging_bytes;
    Space {
        needed: payload + payload / 100 + 64 * 1024 * 1024,
        free: free_bytes.or_else(|| crate::platform::disk_space(staging).map(|(free, _)| free)),
    }
}

/// Bytes, as a person reads them.
pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} bytes")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// The reasons a plan is not carried out, before anything is touched.
pub fn refusal(plan: &BackupPlan, space: &Space, staging: &Path) -> Option<BackupError> {
    if plan.containers.is_empty() && plan.volumes.is_empty() {
        let named: Vec<String> = plan
            .warnings
            .iter()
            .filter_map(|w| match w {
                Warning::SelectorMatchedNothing { selector } => Some(selector.clone()),
                Warning::VolumeNotFound { volume } => Some(format!("volume {volume}")),
                _ => None,
            })
            .collect();
        let what =
            if named.is_empty() { String::new() } else { format!(" ({})", named.join(", ")) };
        return Some(BackupError::Failed(format!(
            "None of the containers this job backs up exist any more{what}. Nothing was backed \
             up. Edit the job to choose what is there now, or remove it."
        )));
    }
    if !space.is_enough() {
        return Some(BackupError::Refused(format!(
            "This backup needs {} free in the staging folder {} and {} is available. Nothing \
             was stopped. Free some space, or choose another staging folder in Settings.",
            human(space.needed),
            staging.display(),
            human(space.free.unwrap_or_default()),
        )));
    }
    None
}

/// Whether a planning warning is something wrong with *this run's* backup,
/// or something true about the job every night.
///
/// The first kind makes the run finish with warnings. The second is said once
/// in the run's log and in the plan, and does not turn every night amber: a
/// job told to copy while running is not surprised that it did.
pub fn is_run_warning(warning: &Warning) -> bool {
    matches!(
        warning,
        Warning::SelectorMatchedNothing { .. }
            | Warning::VolumeNotFound { .. }
            | Warning::VolumeSharedWithUnselected { .. }
            | Warning::WindowsContainerSkipped { .. }
            | Warning::ExternalVolumeDriver { .. }
            | Warning::ImageCannotBePulled { kept: false, .. }
    )
}

/// Carry out a containers backup into `request.staging`.
pub async fn back_up(request: BackupRequest<'_>) -> Result<Backup, BackupError> {
    let notify = Arc::clone(&request.notify);
    notify(Notice::Phase {
        phase: Phase::Preflight,
        detail: format!("Looking at {}", request.engine.label),
    });
    let survey = cancellable(&request.cancel, survey(request.engine, &request.limits)).await??;
    let plan = plan_backup(&survey.state, request.options, request.host);
    let space = space_for(&plan, request.staging, request.free_bytes);
    if let Some(refused) = refusal(&plan, &space, request.staging) {
        return Err(refused);
    }

    // The helper image, before anything is stopped: an engine that cannot
    // make one is found out while everything is still running.
    let helper_image = if plan.volumes.is_empty() {
        String::new()
    } else {
        match &request.helper.image {
            Some(image) => image.clone(),
            None => within(
                request.limits.listing,
                "preparing the helper image",
                request.engine.client.ensure_helper_image(),
            )
            .await
            .map_err(|e| {
                BackupError::Failed(format!(
                    "The engine could not prepare what is needed to read volumes: {e}. Nothing \
                     was stopped."
                ))
            })?,
        }
    };

    let created_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let manifest = plan.manifest(
        &survey.state,
        request.options,
        request.host,
        created_at,
        request.run_id.clone(),
    );

    let mut run = Run {
        request: &request,
        survey: &survey,
        manifest,
        helper_image,
        interrupted: Vec::new(),
        warnings: plan
            .warnings
            .iter()
            .filter(|w| is_run_warning(w))
            .map(Warning::message)
            .collect(),
        failure: None,
        bytes: 0,
        last_progress: None,
        phase: Phase::Preflight,
    };
    for step in &plan.steps {
        run.step(step).await;
    }
    // A plan always ends every group with its resume. This is for the plan
    // that did not: nothing this run interrupted is left without an attempt.
    let stragglers: Vec<QuiesceAction> = run.interrupted.iter().rev().cloned().collect();
    if !stragglers.is_empty() {
        run.resume(&stragglers).await;
    }

    if let Some(failure) = run.failure {
        return Err(failure);
    }
    let notes = plan.warnings.iter().filter(|w| !is_run_warning(w)).map(Warning::message).collect();
    Ok(Backup { manifest: run.manifest, warnings: run.warnings, notes, bytes: run.bytes })
}

/// Race a read against the run being stopped.
pub(crate) async fn cancellable<T>(
    cancel: &CancelToken,
    work: impl std::future::Future<Output = T>,
) -> Result<T, BackupError> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(BackupError::Cancelled),
        done = work => Ok(done),
    }
}

/// Why a copy into the staging folder ended early.
enum CopyError {
    Cancelled,
    Failed(String),
}

struct Run<'a> {
    request: &'a BackupRequest<'a>,
    survey: &'a Survey,
    manifest: Manifest,
    helper_image: String,
    /// What this run stopped or paused and has not yet put back, in the
    /// order it was taken down.
    interrupted: Vec<QuiesceAction>,
    warnings: Vec<String>,
    failure: Option<BackupError>,
    bytes: u64,
    last_progress: Option<Instant>,
    phase: Phase,
}

impl Run<'_> {
    fn client(&self) -> &Client {
        &self.request.engine.client
    }

    fn say(&self, notice: Notice) {
        (self.request.notify)(notice)
    }

    fn enter(&mut self, phase: Phase, detail: String) {
        self.phase = phase;
        self.say(Notice::Phase { phase, detail });
    }

    fn fail(&mut self, error: BackupError) {
        // The first failure is the one that is reported: what follows it is
        // usually its consequence.
        if self.failure.is_none() {
            self.failure = Some(error);
        }
    }

    /// True when the run should do no more than put things back.
    fn stopping(&mut self) -> bool {
        if self.failure.is_none() && self.request.cancel.is_cancelled() {
            self.failure = Some(BackupError::Cancelled);
        }
        self.failure.is_some()
    }

    fn path(&self, relative: &str) -> PathBuf {
        let mut path = self.request.staging.to_path_buf();
        path.extend(relative.split('/'));
        path
    }

    async fn write(&mut self, relative: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.path(relative);
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("creating {}: {e}", parent.display()))?;
        }
        tokio::fs::write(&path, bytes)
            .await
            .map_err(|e| format!("writing {}: {e}", path.display()))?;
        self.bytes += bytes.len() as u64;
        Ok(())
    }

    async fn step(&mut self, step: &BackupStep) {
        match step {
            // Putting things back is never skipped.
            BackupStep::Resume { actions, .. } => self.resume(actions).await,
            _ if self.stopping() => {}
            BackupStep::RecordContainer { container_id, name, key } => {
                if self.phase != Phase::Record {
                    self.enter(Phase::Record, "Recording how each container is made".into());
                }
                self.record_container(container_id, name, key).await;
            }
            BackupStep::RecordNetwork { name, key } => self.record_network(name, key).await,
            BackupStep::CopyComposeFiles { project, key } => self.copy_compose(project, key).await,
            BackupStep::ExportImage { reference, key } => {
                self.enter(Phase::Images, format!("Saving the image {reference}"));
                self.export_image(reference, key).await;
            }
            BackupStep::Quiesce { actions, .. } => self.quiesce(actions).await,
            BackupStep::CopyVolume { volume, key } => {
                self.enter(Phase::Volumes, format!("Copying the volume {volume}"));
                self.copy_volume(volume, key).await;
            }
            BackupStep::WriteManifest => {
                self.enter(Phase::Manifest, "Writing the manifest".into());
                self.write_manifest().await;
            }
        }
    }

    // -- record ---------------------------------------------------------------

    async fn record_container(&mut self, id: &str, name: &str, key: &str) {
        let Some(inspect) = self.survey.inspects.iter().find(|i| i.details.id == id) else {
            self.warnings.push(format!("{name} is no longer there and was not recorded."));
            self.manifest.containers.retain(|c| c.key != key);
            return;
        };
        // As the engine gave it. This is the one place a container's
        // environment is written, and it is written nowhere else.
        let bytes = match serde_json::to_vec_pretty(&inspect.raw) {
            Ok(bytes) => bytes,
            Err(e) => {
                return self.fail(BackupError::Failed(format!(
                    "{name} could not be recorded: {e}. Nothing was stopped."
                )))
            }
        };
        if let Err(e) = self.write(&manifest::paths::container_inspect(key), &bytes).await {
            self.fail(BackupError::Failed(format!(
                "{name} could not be recorded ({e}). Nothing was stopped."
            )));
        }
    }

    async fn record_network(&mut self, name: &str, key: &str) {
        let asked = within(
            self.request.limits.listing,
            "inspecting a network",
            self.client().inspect_network(name),
        )
        .await;
        let outcome = match asked {
            Ok(document) => match serde_json::to_vec_pretty(&document) {
                Ok(bytes) => self.write(&manifest::paths::network(key), &bytes).await,
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(e.to_string()),
        };
        if let Err(e) = outcome {
            self.manifest.networks.retain(|n| n.key != key);
            self.warnings.push(format!(
                "The network {name} could not be recorded ({e}). A restore will have to make it \
                 again by hand."
            ));
        }
    }

    /// The compose files, from where the project says they are — when that
    /// is somewhere this machine can read. A project brought up from inside
    /// a VM or another machine names files that are not here, and the
    /// manifest then says so instead of holding a path to nothing.
    async fn copy_compose(&mut self, project: &str, key: &str) {
        const LARGEST: u64 = 8 * 1024 * 1024;
        let Some(index) = self.manifest.compose.iter().position(|c| c.key == key) else {
            return;
        };
        let files = self.manifest.compose[index].files.clone();
        let mut missing = 0usize;
        for (n, file) in files.iter().enumerate() {
            let Some(stored) = &file.stored else { continue };
            let source = Path::new(&file.original);
            let readable = source.is_absolute()
                && tokio::fs::metadata(source)
                    .await
                    .map(|m| m.is_file() && m.len() <= LARGEST)
                    .unwrap_or(false);
            let copied = if readable {
                match tokio::fs::read(source).await {
                    Ok(bytes) => self.write(stored, &bytes).await.is_ok(),
                    Err(_) => false,
                }
            } else {
                false
            };
            if !copied {
                self.manifest.compose[index].files[n].stored = None;
                missing += 1;
            }
        }
        let record = self.manifest.compose[index].clone();
        if let Ok(bytes) = serde_json::to_vec_pretty(&record) {
            let _ = self.write(&manifest::paths::compose_project(key), &bytes).await;
        }
        if missing > 0 && missing == files.len() {
            // Not amber: for an engine in a VM this is true every night, and
            // each container's own description is in the backup regardless.
            self.say(Notice::Phase {
                phase: Phase::Record,
                detail: format!(
                    "The compose files of {project} are not on this computer, so the backup \
                     records where they were and not what they said"
                ),
            });
        }
    }

    // -- images ---------------------------------------------------------------

    async fn export_image(&mut self, reference: &str, key: &str) {
        let asked = cancellable(
            &self.request.cancel,
            self.client().export_images(std::slice::from_ref(&reference.to_string())),
        )
        .await;
        let stream = match asked {
            Err(cancelled) => return self.fail(cancelled),
            Ok(Err(e)) => {
                return self.fail(BackupError::Failed(format!(
                    "The image {reference} could not be saved: {e}. Nothing was stopped."
                )))
            }
            Ok(Ok(stream)) => stream,
        };
        let total = self.manifest.images.iter().find(|i| i.key == key).and_then(|i| i.size);
        let what = format!("image {reference}");
        match self.copy(stream, &manifest::paths::image(key), &what, total).await {
            Ok(_) => {}
            Err(CopyError::Cancelled) => self.fail(BackupError::Cancelled),
            Err(CopyError::Failed(e)) => self.fail(BackupError::Failed(format!(
                "The image {reference} could not be saved: {e}. Nothing was stopped."
            ))),
        }
    }

    // -- quiesce --------------------------------------------------------------

    fn journal_entry(&self, kind: EntryKind, id: &str, name: &str) -> Entry {
        let mut entry = Entry::new(
            kind,
            self.request.run_id.clone(),
            self.request.engine.url.clone(),
            id,
            name,
        );
        entry.extra.extend(self.request.journal_tags.clone());
        entry
    }

    fn forget(&mut self, id: &str) {
        if let Err(e) = self.request.journal.clear(&self.request.engine.url, id) {
            // Harmless to the containers: the worst a stale entry does is
            // have the next start look at one that is already running.
            tracing::warn!(error = %e, "could not clear a container journal entry");
        }
    }

    async fn quiesce(&mut self, actions: &[QuiesceAction]) {
        self.enter(
            Phase::Quiesce,
            format!(
                "Interrupting {}",
                actions.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
            ),
        );
        for action in actions {
            // Checked before each one, not inside one: a stop that has been
            // asked for is waited out.
            if self.stopping() {
                return;
            }
            let paused = matches!(action.how, Quiesce::Pause);
            let kind = if paused { EntryKind::Paused } else { EntryKind::Stopped };
            // The journal first. A stop with no record of it is the one thing
            // a crash could never put right.
            let entry = self.journal_entry(kind, &action.container_id, &action.name);
            if let Err(e) = self.request.journal.record(entry) {
                return self.fail(BackupError::Failed(format!(
                    "{} was not stopped, because the record that would let it be started again \
                     after a crash could not be written: {e}",
                    action.name
                )));
            }
            let limits = &self.request.limits;
            let outcome = match action.how {
                Quiesce::Stop { timeout_secs } => {
                    within(
                        Duration::from_secs(u64::from(timeout_secs)) + limits.stop_grace,
                        "stopping a container",
                        self.client().stop(&action.container_id, timeout_secs),
                    )
                    .await
                }
                Quiesce::Pause => within(
                    limits.lifecycle,
                    "pausing a container",
                    self.client().pause(&action.container_id),
                )
                .await
                .map(|()| Outcome::Changed),
            };
            match outcome {
                Ok(Outcome::Changed) => {
                    self.interrupted.push(action.clone());
                    self.say(Notice::Interrupted {
                        name: action.name.clone(),
                        id: action.container_id.clone(),
                        paused,
                    });
                }
                // It was not running when it came to it: somebody stopped it
                // first. Not ours to start.
                Ok(Outcome::AlreadySo) | Err(EngineError::Conflict { .. }) => {
                    self.forget(&action.container_id);
                }
                Err(EngineError::NotFound { .. }) => {
                    self.forget(&action.container_id);
                    self.warnings.push(format!(
                        "{} was removed while the backup was running; what it stored is copied \
                         as it was found.",
                        action.name
                    ));
                }
                Err(e) => {
                    // The request may have landed all the same, so this one
                    // is treated as interrupted: the resume asks the engine
                    // to start it, which does nothing to one still running.
                    self.interrupted.push(action.clone());
                    let how = if paused { "paused" } else { "stopped" };
                    self.fail(BackupError::Failed(format!(
                        "{} could not be {how}: {e}. The backup was abandoned and everything it \
                         had stopped was started again.",
                        action.name
                    )));
                    return;
                }
            }
        }
    }

    /// Start or unpause, in the order given. Does not look at the cancel
    /// token: this is the part that must happen.
    async fn resume(&mut self, actions: &[QuiesceAction]) {
        let ours: Vec<QuiesceAction> = actions
            .iter()
            .filter(|a| self.interrupted.iter().any(|i| i.container_id == a.container_id))
            .cloned()
            .collect();
        if ours.is_empty() {
            return;
        }
        let reason = if self.failure.is_some() || self.request.cancel.is_cancelled() {
            ResumeReason::AfterFailure
        } else {
            ResumeReason::AfterBackup
        };
        self.enter(
            Phase::Resume,
            format!(
                "Starting {} again",
                ours.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
            ),
        );
        for action in &ours {
            let paused = matches!(action.how, Quiesce::Pause);
            let result =
                put_back(self.client(), &action.container_id, paused, &self.request.limits).await;
            self.interrupted.retain(|i| i.container_id != action.container_id);
            match result {
                Ok(()) => {
                    self.forget(&action.container_id);
                    self.say(Notice::Resumed {
                        name: action.name.clone(),
                        id: action.container_id.clone(),
                        paused,
                        reason,
                    });
                }
                Err(error) => {
                    // Left in the journal on purpose: the next start tries
                    // again.
                    self.warnings.push(format!(
                        "{} could not be started again after the backup: {error}. Start it by \
                         hand; superbackup will also try again when it next starts.",
                        action.name
                    ));
                    self.say(Notice::LeftStopped {
                        name: action.name.clone(),
                        id: action.container_id.clone(),
                        error,
                    });
                }
            }
        }
    }

    // -- volumes --------------------------------------------------------------

    async fn copy_volume(&mut self, volume: &str, key: &str) {
        let total = self.manifest.volumes.iter().find(|v| v.key == key).and_then(|v| v.size);
        let name = format!(
            "{}-{}-{}",
            self.request.helper.name_prefix,
            self.request
                .run_id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .take(12)
                .collect::<String>(),
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );
        let spec = HelperSpec {
            run_id: self.request.run_id.clone(),
            image: self.helper_image.clone(),
            volume: volume.to_string(),
            read_only: true,
            labels: self.request.helper.labels.clone(),
        };
        let result = self.copy_through_helper(&spec, &name, volume, key, total).await;
        // Whatever happened, the helper goes. It was never started, it holds
        // nothing, and it is removed only after the engine says it carries
        // our label.
        let removal = within(
            self.request.limits.lifecycle,
            "removing a helper",
            self.client().remove_helper(&name),
        )
        .await;
        match removal {
            Ok(()) | Err(EngineError::NotFound { .. }) => self.forget(&name),
            // Left in the journal, so the next start removes it.
            Err(e) => tracing::warn!(error = %e, helper = %name, "a helper could not be removed"),
        }

        match result {
            Ok(()) => {}
            Err(CopyError::Cancelled) => self.fail(BackupError::Cancelled),
            Err(CopyError::Failed(e)) => {
                // The other volumes are still worth having. This one is
                // taken out of the manifest, so a restore is never offered
                // half of it, and the run says so.
                let _ = tokio::fs::remove_file(self.path(&manifest::paths::volume(key))).await;
                self.manifest.volumes.retain(|v| v.key != key);
                self.warnings.push(format!(
                    "The volume {volume} was not backed up: {e}. Everything else in this backup \
                     is complete."
                ));
            }
        }
    }

    async fn copy_through_helper(
        &mut self,
        spec: &HelperSpec,
        name: &str,
        volume: &str,
        key: &str,
        total: Option<u64>,
    ) -> Result<(), CopyError> {
        let failed = |e: EngineError| CopyError::Failed(e.to_string());
        let body = helper_body(spec).map_err(failed)?;
        // Recorded under its name, which is ours to choose, before it
        // exists: a crash between making it and writing down its id would
        // otherwise leave one nothing knows about.
        let entry = self.journal_entry(EntryKind::Helper, name, name);
        self.request.journal.record(entry).map_err(|e| CopyError::Failed(e.to_string()))?;
        let limits = self.request.limits.clone();
        // The volume must exist already. Asked to mount a name it does not
        // know, an engine makes an empty volume of that name — a mistyped
        // job would back up nothing and leave a volume behind.
        within(limits.lifecycle, "looking at a volume", self.client().inspect_volume(volume))
            .await
            .map_err(failed)?;
        within(
            limits.lifecycle,
            "making a helper",
            self.client().create_container(Some(name), &body),
        )
        .await
        .map_err(failed)?;
        let stream =
            match cancellable(&self.request.cancel, self.client().helper_archive(name)).await {
                Err(_) => return Err(CopyError::Cancelled),
                Ok(stream) => stream.map_err(failed)?,
            };
        self.copy(stream, &manifest::paths::volume(key), &format!("volume {volume}"), total)
            .await
            .map(|_| ())
    }

    /// Stream an archive from the engine into the staging folder.
    async fn copy(
        &mut self,
        mut stream: ByteStream,
        relative: &str,
        what: &str,
        total: Option<u64>,
    ) -> Result<u64, CopyError> {
        let path = self.path(relative);
        let io = |e: std::io::Error| CopyError::Failed(format!("writing {}: {e}", path.display()));
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(io)?;
        }
        let mut file = tokio::fs::File::create(&path).await.map_err(io)?;
        let before = self.bytes;
        loop {
            let chunk = tokio::select! {
                biased;
                _ = self.request.cancel.cancelled() => return Err(CopyError::Cancelled),
                chunk = stream.next() => chunk.map_err(|e| CopyError::Failed(e.to_string()))?,
            };
            let Some(chunk) = chunk else { break };
            file.write_all(&chunk).await.map_err(io)?;
            self.bytes += chunk.len() as u64;
            let due =
                self.last_progress.is_none_or(|at| at.elapsed() >= Duration::from_millis(250));
            if due {
                self.last_progress = Some(Instant::now());
                self.say(Notice::Copying { what: what.to_string(), bytes: self.bytes, total });
            }
        }
        file.flush().await.map_err(io)?;
        self.say(Notice::Copying { what: what.to_string(), bytes: self.bytes, total });
        Ok(self.bytes - before)
    }

    // -- manifest -------------------------------------------------------------

    async fn write_manifest(&mut self) {
        // Images that were not archived, volumes that were not copied and
        // compose files that were not found have already been taken out or
        // marked. The manifest is written last, so a snapshot that has one is
        // a snapshot whose parts are all there.
        let restore = restore_text(&self.manifest);
        let bytes = self.manifest.to_bytes();
        let written = match self.write(RESTORE_FILE, restore.as_bytes()).await {
            Ok(()) => self.write(manifest::FILE_NAME, &bytes).await,
            Err(e) => Err(e),
        };
        if let Err(e) = written {
            self.fail(BackupError::Failed(format!(
                "The backup's manifest could not be written: {e}"
            )));
        }
    }
}

/// Start or unpause one container, with a deadline.
async fn put_back(client: &Client, id: &str, paused: bool, limits: &Limits) -> Result<(), String> {
    let outcome = if paused {
        within(limits.lifecycle, "resuming a container", client.unpause(id)).await
    } else {
        within(limits.lifecycle, "starting a container", client.start(id)).await
    };
    outcome.map(|_| ()).map_err(|e| e.to_string())
}

/// What a person with this snapshot and no superbackup needs to know.
fn restore_text(manifest: &Manifest) -> String {
    let mut text = String::new();
    text.push_str("This is a superbackup backup of Docker containers.\n\n");
    text.push_str(&format!("Made {} by {}.\n", manifest.created_at, manifest.created_by));
    text.push_str(&format!("It holds: {}.\n\n", manifest.summary()));
    text.push_str(
        "superbackup restores it for you. Without superbackup, everything here is in formats \
         docker and tar already read:\n\n\
         manifest.json                      what is in this backup, and how each part was made\n\
         containers/<name>/inspect.json     each container exactly as `docker inspect` gave it\n\
         volumes/<name>.tar                 the contents of a named volume\n\
         images/<name>.tar                  an image, for `docker load`\n\
         networks/<name>.json               each network as `docker network inspect` gave it\n\
         compose/<project>/                 the project's compose files, where they could be read\n\n\
         To put a volume back:\n\n\
         \x20   docker volume create NAME\n\
         \x20   docker container create --name sb-restore -v NAME:/v IMAGE\n\
         \x20   docker cp - sb-restore:/v < volumes/NAME.tar\n\
         \x20   docker rm sb-restore\n\n\
         IMAGE is any image you have; the container is never started. To load an image:\n\n\
         \x20   docker load -i images/NAME.tar\n\n\
         Then create each container again from its inspect.json, or from the compose files.\n\n\
         inspect.json holds each container's environment variables, which is where its \
         passwords are. Keep this backup as carefully as you keep those.\n",
    );
    text
}

// ---------------------------------------------------------------------------
// Recovery
// ---------------------------------------------------------------------------

/// How recovery reaches an engine named in the journal.
///
/// The journal holds addresses. Whoever implements this decides which of
/// them it is willing to talk to — the daemon answers only for engines it
/// found on this machine itself, so a journal that was tampered with cannot
/// make it open a connection of somebody else's choosing.
pub trait Engines: Send + Sync {
    fn client<'a>(&'a self, endpoint: &'a str) -> Pending<'a, Option<Client>>;
}

/// One thing recovery put right, or could not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovered {
    pub entry_kind: EntryKind,
    pub name: String,
    pub id: String,
    pub endpoint: String,
    pub run_id: String,
    /// The journal's `job_id` and `job` tags, when the run wrote them.
    pub job_id: Option<String>,
    pub job_name: Option<String>,
    /// What started the run, from its `trigger` tag.
    pub trigger: Option<crate::state::Trigger>,
    /// When the entry was written: when this was stopped.
    pub at: Option<chrono::DateTime<chrono::Utc>>,
    /// `None` when it is running again (or was already, or is gone).
    pub error: Option<String>,
    /// False when there was nothing to do: it was already running, or no
    /// longer exists.
    pub acted: bool,
}

/// What [`recover`] found and did.
#[derive(Debug, Clone, Default)]
pub struct RecoveryReport {
    /// Containers and distributions, in the order they were handled.
    pub resumed: Vec<Recovered>,
    pub helpers_removed: usize,
    /// Entries a newer version wrote. Left alone.
    pub unknown: usize,
    pub damage: Option<super::journal::Damage>,
}

impl RecoveryReport {
    pub fn is_empty(&self) -> bool {
        self.resumed.is_empty() && self.helpers_removed == 0 && self.damage.is_none()
    }

    /// The runs that never finished: `(run id, job id, job name)`.
    pub fn interrupted_runs(&self) -> Vec<(String, Option<String>, Option<String>)> {
        let mut seen = BTreeSet::new();
        self.resumed
            .iter()
            .filter(|r| seen.insert(r.run_id.clone()))
            .map(|r| (r.run_id.clone(), r.job_id.clone(), r.job_name.clone()))
            .collect()
    }

    /// What is still not running, for a warning.
    pub fn left_stopped(&self) -> Vec<&Recovered> {
        self.resumed.iter().filter(|r| r.error.is_some()).collect()
    }
}

fn recovered(entry: &Entry, error: Option<String>, acted: bool) -> Recovered {
    let tag = |name: &str| entry.extra.get(name).and_then(Value::as_str).map(str::to_string);
    Recovered {
        entry_kind: entry.kind,
        name: if entry.name.is_empty() { entry.container_id.clone() } else { entry.name.clone() },
        id: entry.container_id.clone(),
        endpoint: entry.endpoint.clone(),
        run_id: entry.run_id.clone(),
        job_id: tag("job_id"),
        job_name: tag("job"),
        trigger: entry
            .extra
            .get("trigger")
            .and_then(|value| serde_json::from_value(value.clone()).ok()),
        at: chrono::DateTime::parse_from_rfc3339(&entry.at)
            .ok()
            .map(|at| at.with_timezone(&chrono::Utc)),
        error,
        acted,
    }
}

/// Put right whatever a run that never finished left behind.
///
/// Called once when the daemon starts, before anything is scheduled. For
/// each container the journal says a backup stopped or paused, the engine is
/// asked what state it is in *now*, and only one that is still stopped (or
/// still paused) is started: one a person has since started, or removed, is
/// left exactly as they have it. Helper containers are removed, after the
/// engine confirms they carry our label. A distribution an export stopped is
/// started.
///
/// An entry is cleared when the engine confirms, and otherwise stays for the
/// next start.
pub async fn recover(
    journal: &Journal,
    engines: &dyn Engines,
    host: &dyn Host,
    limits: &Limits,
) -> crate::error::Result<RecoveryReport> {
    recover_except(journal, engines, host, limits, &|_| false).await
}

/// [`recover`], leaving alone every entry whose run `is_live` says is still
/// going.
///
/// At start nothing is going and every entry is a leftover. Later — when an
/// engine that was not there at start has appeared, or before another backup
/// begins — the journal also holds the entries of runs that are working
/// *now*, and starting their containers would be recovery breaking the very
/// backup that stopped them.
pub async fn recover_except(
    journal: &Journal,
    engines: &dyn Engines,
    host: &dyn Host,
    limits: &Limits,
    is_live: &(dyn Fn(&str) -> bool + Sync),
) -> crate::error::Result<RecoveryReport> {
    let mut found = journal.recover()?;
    found.resume.retain(|entry| !is_live(&entry.run_id));
    found.helpers.retain(|entry| !is_live(&entry.run_id));
    found.distros.retain(|entry| !is_live(&entry.run_id));
    let mut report = RecoveryReport {
        unknown: found.unknown,
        damage: found.damage.clone(),
        ..Default::default()
    };

    for entry in &found.resume {
        let Some(client) = engines.client(&entry.endpoint).await else {
            report.resumed.push(recovered(
                entry,
                Some("its engine is not running, or is not one this computer has any more".into()),
                false,
            ));
            continue;
        };
        let paused = entry.kind == EntryKind::Paused;
        let state = within(
            limits.listing,
            "inspecting a container",
            client.inspect_container(&entry.container_id),
        )
        .await;
        let outcome = match state {
            // Gone. Nothing to start, and nothing to remember.
            Err(EngineError::NotFound { .. }) => Ok(false),
            Err(e) => Err(e.to_string()),
            Ok(inspect) => {
                let state = &inspect.details.state;
                let needs = if paused { state.paused } else { !state.running };
                if needs {
                    put_back(&client, &entry.container_id, paused, limits).await.map(|()| true)
                } else {
                    Ok(false)
                }
            }
        };
        match outcome {
            Ok(acted) => {
                journal.clear(&entry.endpoint, &entry.container_id)?;
                report.resumed.push(recovered(entry, None, acted));
            }
            Err(error) => report.resumed.push(recovered(entry, Some(error), false)),
        }
    }

    for entry in &found.helpers {
        let Some(client) = engines.client(&entry.endpoint).await else { continue };
        let removed = within(
            limits.lifecycle,
            "removing a helper",
            client.remove_helper(&entry.container_id),
        )
        .await;
        match removed {
            Ok(()) => {
                journal.clear(&entry.endpoint, &entry.container_id)?;
                report.helpers_removed += 1;
            }
            // Never made, or already gone.
            Err(EngineError::NotFound { .. }) => {
                journal.clear(&entry.endpoint, &entry.container_id)?
            }
            // Something by that name exists and is not ours. It is not
            // touched, and the entry has nothing more to say.
            Err(EngineError::Declined(_)) => journal.clear(&entry.endpoint, &entry.container_id)?,
            Err(e) => tracing::warn!(error = %e, "a helper container could not be removed"),
        }
    }

    for entry in &found.distros {
        let outcome = super::wsl_backup::start_again(host, &entry.container_id).await;
        match outcome {
            Ok(acted) => {
                journal.clear(&entry.endpoint, &entry.container_id)?;
                report.resumed.push(recovered(entry, None, acted));
            }
            Err(error) => report.resumed.push(recovered(entry, Some(error), false)),
        }
    }
    Ok(report)
}

/// The labels every helper carries, for finding them.
pub fn helper_labels(run_id: &str) -> BTreeMap<String, String> {
    BTreeMap::from([
        (LABEL_ROLE.to_string(), ROLE_HELPER.to_string()),
        (LABEL_RUN.to_string(), run_id.to_string()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_the_way_a_person_says_them() {
        assert_eq!(human(0), "0 bytes");
        assert_eq!(human(1023), "1023 bytes");
        assert_eq!(human(1536), "1.5 KB");
        assert_eq!(human(7 * 1024 * 1024 * 1024 + 429_496_730), "7.4 GB");
    }

    #[test]
    fn an_unknown_amount_of_free_space_refuses_nothing() {
        let space = Space { needed: u64::MAX, free: None };
        assert!(space.is_enough());
        assert!(!Space { needed: 10, free: Some(9) }.is_enough());
        assert!(Space { needed: 10, free: Some(10) }.is_enough());
    }

    #[test]
    fn the_restore_notes_name_no_container_and_say_where_the_passwords_are() {
        let manifest = Manifest::new("2026-01-01T00:00:00Z".into(), "run".into());
        let text = restore_text(&manifest);
        assert!(text.contains("docker load -i"));
        assert!(text.contains("environment variables"));
        assert!(text.is_ascii(), "plain text, readable anywhere");
    }
}
