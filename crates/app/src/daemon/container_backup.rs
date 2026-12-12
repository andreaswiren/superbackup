//! Containers and WSL jobs, as the daemon runs them.
//!
//! [`superbackup_core::containers::backup`] and
//! [`superbackup_core::containers::wsl_backup`] do the work: they are handed
//! an engine or a machine, a folder and a journal, and leave a staging folder
//! and everything running again. This is what they are handed, and what is
//! done with what they say:
//!
//! * **which engine.** A job names one by address and context. It is matched
//!   against the engines found here, never dialled; one that is found and
//!   not running skips the run, one that is not found fails it.
//! * **where.** One folder per job, at the same path on every run, because
//!   kopia identifies a source by its path and a new path each time would be
//!   a new source with no history to deduplicate against.
//! * **what is said.** Phases and stops go to the activity log under the
//!   job and the run. A container a *backup* stopped is logged as
//!   `containers.stopped_for_backup`, never as `containers.stopped`, which
//!   is what a person's own click writes: the two must be tellable apart a
//!   month later.
//! * **what a crash left.** [`recover_leftovers`] is called when the daemon
//!   starts, before anything is scheduled, and again before each backup and
//!   on a slow timer while anything is still owed a start.
//!
//! Nothing here, and nothing it calls, removes anything from an engine but a
//! helper container this application made and labelled, after the engine
//! confirms the label.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use superbackup_core::containers::backup::{
    self, human, BackupError, BackupRequest, Engines, HelperOptions, Limits, Notice,
    RecoveryReport, ResumeReason,
};
use superbackup_core::containers::docker::{Client, TargetOs};
use superbackup_core::containers::host::Pending;
use superbackup_core::containers::journal::{self, EntryKind, Journal};
use superbackup_core::containers::plan::{plan_backup, BackupPlan, BackupStep, Quiesce};
use superbackup_core::containers::wsl::DistroState;
use superbackup_core::containers::wsl_backup::{self, WslRequest};
use superbackup_core::engine::protected::{
    SnapshotLabel, SourceProfile, StageReport, StageRequest, Staged, StagedContent, StagedJob,
    Staging,
};
use superbackup_core::error::{Error, ErrorCode, Result};
use superbackup_core::ipc::protocol::{
    CheckStatus, ContainerBackupPlanReply, DoctorCheck, PlanContainerRow, PlanImageRow,
    PlanStepRow, PlanVolumeRow, WslBackupPlanReply,
};
use superbackup_core::model::{
    Config, ContainerSettings, ContainerSource, Destination, Job, JobContent, Source, WhenRunning,
    WslSource,
};
use superbackup_core::state::{
    DestinationRun, Event, JobRun, Progress, RunError, RunStatus, Trigger,
};
use uuid::Uuid;

use super::containers::Sought;
use super::runtime::{resolve_job, Runtime};

/// How often a daemon that still owes something a start looks again.
const RETRY_EVERY: Duration = Duration::from_secs(60);
/// And for how long. After this it waits for the next backup or the next
/// start, and Doctor says what is owed in the meantime.
const RETRY_FOR: Duration = Duration::from_secs(60 * 60);

// ---------------------------------------------------------------------------
// Where things are
// ---------------------------------------------------------------------------

pub(super) fn journal_of(runtime: &Runtime) -> Journal {
    Journal::at(journal::default_path(&runtime.paths.data_dir))
}

/// The folder staged payloads go under: the one Settings names, or one
/// inside the data directory.
pub(super) fn staging_root(runtime: &Runtime, settings: &ContainerSettings) -> PathBuf {
    settings.staging_dir.clone().unwrap_or_else(|| runtime.paths.data_dir.join("staging"))
}

/// One folder per job, the same on every run.
///
/// kopia knows a source as `user@host:path`. The keys and vault jobs stage
/// under the run's id, which is harmless for a few kilobytes; a containers
/// job under a new path every night would upload every volume in full every
/// night.
pub(super) fn staging_dir(root: &Path, content: JobContent, job_id: Uuid) -> PathBuf {
    let kind = if content == JobContent::Wsl { "wsl" } else { "containers" };
    root.join(format!("{kind}-{}", job_id.simple()))
}

/// The first destination that would store this readable, when there is one.
fn plain_destination(destinations: &[Arc<Destination>]) -> Option<&Destination> {
    destinations.iter().map(Arc::as_ref).find(|d| !d.kind.is_repository())
}

fn plain_refusal(destination: &Destination, content: JobContent) -> String {
    let why = match content {
        JobContent::Wsl => "a distribution's export holds every file in it",
        _ => "a container's environment variables are where its passwords are",
    };
    format!(
        "{} is a plain folder copy, and nothing written to it is encrypted; {why}. Nothing was \
         stopped. Send this backup to a repository destination instead.",
        destination.name
    )
}

fn service_note(runtime: &Runtime) -> &'static str {
    if runtime.containers.is_service() {
        " superbackup is running as a Windows service under the system account, which cannot \
         see your Docker contexts or your WSL distributions; run it as yourself (the tray \
         application) for these backups."
    } else {
        ""
    }
}

// ---------------------------------------------------------------------------
// Staging: what the runner calls
// ---------------------------------------------------------------------------

/// Build the payload of a containers or WSL job.
///
/// Returns with everything it stopped running again, on every path: the two
/// functions it calls see to that, and say so through the request's report.
pub(super) async fn stage(runtime: &Arc<Runtime>, request: StageRequest) -> Result<Staged> {
    let job = Arc::clone(&request.job);
    if let Some(plain) = plain_destination(&request.destinations) {
        // The runner refuses this too, at the destination — which is after
        // the containers would have been stopped for nothing.
        return Err(Error::Validation(plain_refusal(plain, job.content)));
    }
    let settings = { runtime.store.lock().await.config().settings.containers.clone() };
    let run_id = request.run_id.to_string();

    // A containers backup waits its turn: two of them stopping and starting
    // the same container under each other would each believe a copy was
    // consistent that was not.
    let turn = runtime.containers.interrupting();
    let _turn = if job.content == JobContent::Containers {
        tokio::select! {
            biased;
            _ = request.cancel.cancelled() => {
                return Err(Error::JobCancelled(BackupError::Cancelled.to_string()));
            }
            guard = turn.lock_owned() => Some(guard),
        }
    } else {
        None
    };
    let _live = runtime.containers.begin_backup(&run_id);

    // Whatever an earlier run left stopped is put right before this one
    // stops anything: otherwise this run would find a container down, take
    // that for how its owner wants it, and leave it down.
    recover_leftovers(runtime, false).await;

    let dir = staging_dir(&staging_root(runtime, &settings), job.content, job.id);
    let mut staging = tokio::task::spawn_blocking(move || Staging::create(dir))
        .await
        .map_err(|e| Error::Internal(format!("preparing the staging folder did not finish: {e}")))?
        .map_err(|e| {
            Error::Validation(format!(
                "The staging folder could not be prepared: {e}. Nothing was stopped. Choose \
                 another staging folder in Settings, or make this one writable."
            ))
        })?;
    if !settings.delete_staging_after_run {
        staging.keep();
    }

    let journal = journal_of(runtime);
    let reporter = Reporter::new(&request);
    let tags = BTreeMap::from([
        ("job_id".to_string(), serde_json::json!(job.id.to_string())),
        ("job".to_string(), serde_json::json!(job.name.clone())),
        ("trigger".to_string(), serde_json::json!(request.trigger)),
    ]);

    let (outcome, description, label_tags) = match job.content {
        JobContent::Containers => {
            let Some(source) = job.containers.as_ref() else {
                return Err(Error::Validation(format!(
                    "{} is a containers backup that names no engine and no containers. Edit it \
                     and choose what to back up.",
                    job.name
                )));
            };
            let engine = match runtime.containers.engine_for(&source.engine).await? {
                Sought::Engine(engine) => engine,
                Sought::NotRunning => {
                    return Ok(Staged::Skip(format!(
                        "{} is not running, so there was nothing to back up this time.",
                        source.engine.display()
                    )));
                }
                Sought::Missing => {
                    return Err(Error::Validation(format!(
                        "The engine this job backs up ({}) is not among the ones this computer \
                         has now. `superbackup containers engines` lists those that are; edit \
                         the job to name one of them.{}",
                        source.engine.display(),
                        service_note(runtime)
                    )));
                }
            };
            let options = source.options();
            let done = backup::back_up(BackupRequest {
                engine: &engine,
                options: &options,
                host: TargetOs::host(),
                staging: staging.dir(),
                journal: &journal,
                run_id,
                journal_tags: tags,
                cancel: request.cancel.clone(),
                notify: reporter.notify(),
                limits: Limits::default(),
                helper: HelperOptions::default(),
                free_bytes: None,
            })
            .await;
            match done {
                Ok(done) => {
                    let tags: Vec<(String, String)> = done.manifest.tags().into_iter().collect();
                    (Ok((done.warnings, done.notes)), done.manifest.summary(), tags)
                }
                Err(e) => (Err(e), String::new(), Vec::new()),
            }
        }
        JobContent::Wsl => {
            let Some(source) = job.wsl.as_ref() else {
                return Err(Error::Validation(format!(
                    "{} is a WSL backup that names no distribution. Edit it and choose one.",
                    job.name
                )));
            };
            let host = runtime.containers.machine();
            let done = wsl_backup::back_up(WslRequest {
                host: host.as_ref(),
                source,
                unattended: is_unattended(request.trigger),
                engine_hosts: &[],
                staging: staging.dir(),
                journal: &journal,
                run_id,
                journal_tags: tags,
                cancel: request.cancel.clone(),
                notify: reporter.notify(),
                wait: Duration::from_secs(u64::from(source.wait_minutes) * 60),
                poll: wsl_backup::DEFAULT_POLL,
                free_bytes: None,
            })
            .await;
            match done {
                Ok(done) => {
                    let tags: Vec<(String, String)> = done.manifest.tags().into_iter().collect();
                    (Ok((done.warnings, done.notes)), done.manifest.summary(), tags)
                }
                Err(e) => (Err(e), String::new(), Vec::new()),
            }
        }
        JobContent::Files | JobContent::Keys | JobContent::Vault => {
            return Err(Error::Internal("not a containers or WSL job".into()));
        }
    };

    match outcome {
        Ok((warnings, notes)) => Ok(Staged::Ready(Box::new(StagedJob {
            content: StagedContent {
                sources: vec![Source::new(staging.dir().to_path_buf())],
                notes,
                staging,
            },
            warnings,
            label: SnapshotLabel {
                profile: SourceProfile::Archives,
                description: Some(format!("superbackup: {} ({description})", job.name)),
                tags: label_tags,
            },
        }))),
        Err(BackupError::Skip(reason)) => Ok(Staged::Skip(reason)),
        Err(BackupError::Cancelled) => Err(Error::JobCancelled(BackupError::Cancelled.to_string())),
        // Already whole sentences that say what to do.
        Err(BackupError::Refused(message) | BackupError::Failed(message)) => {
            Err(Error::Validation(message))
        }
    }
}

/// Whether nobody asked for this run just now. Only then does a WSL job's
/// "if the distribution is in use" apply: a person who pressed Run was told
/// what it would stop and meant it.
fn is_unattended(trigger: Trigger) -> bool {
    !matches!(trigger, Trigger::Manual | Trigger::Cli)
}

/// Turns what a backup says into activity lines and progress.
struct Reporter {
    report: StageReport,
    job_id: Uuid,
    job_name: String,
    run_id: Uuid,
    wsl: bool,
}

impl Reporter {
    fn new(request: &StageRequest) -> Arc<Reporter> {
        Arc::new(Reporter {
            report: request.report.clone(),
            job_id: request.job.id,
            job_name: request.job.name.clone(),
            run_id: request.run_id,
            wsl: request.job.content == JobContent::Wsl,
        })
    }

    fn notify(self: &Arc<Self>) -> backup::Notify {
        let reporter = Arc::clone(self);
        Arc::new(move |notice| reporter.say(notice))
    }

    fn log(&self, event: Event) {
        self.report.log(event.with_job(self.job_id).with_run(self.run_id));
    }

    fn say(&self, notice: Notice) {
        let (noun, family) = if self.wsl { ("", "wsl") } else { ("Container ", "containers") };
        match notice {
            Notice::Phase { phase, detail } => {
                self.report.progress(Progress {
                    current_path: Some(detail.clone()),
                    ..Progress::default()
                });
                self.log(
                    Event::info("job.phase", format!("{}: {detail}.", self.job_name))
                        .with_field("phase", phase.as_str()),
                );
            }
            Notice::Copying { what, bytes, total } => self.report.progress(Progress {
                bytes_processed: bytes,
                bytes_total: total,
                current_path: Some(format!("Copying {what}")),
                ..Progress::default()
            }),
            Notice::Interrupted { name, id, paused } => {
                let name = plain(&name);
                let (kind, did) = if paused {
                    (format!("{family}.paused_for_backup"), "paused")
                } else {
                    (format!("{family}.stopped_for_backup"), "stopped")
                };
                let after = if self.wsl {
                    "Everything running in it ended."
                } else {
                    "It is started again as soon as its files are copied."
                };
                self.log(
                    Event::info(
                        kind,
                        format!(
                            "{noun}{name}{} was {did} by the backup {}. {after}",
                            short(&id, self.wsl),
                            self.job_name
                        ),
                    )
                    .with_field("name", name)
                    .with_field("by", "backup"),
                );
            }
            Notice::Resumed { name, id, paused, reason } => {
                let name = plain(&name);
                let did = if paused { "resumed" } else { "started again" };
                let when = match reason {
                    ResumeReason::AfterBackup => "now that its files are copied",
                    ResumeReason::AfterFailure => "although the backup did not finish",
                    ResumeReason::RecoveredOnStart => "after a backup that never finished",
                };
                self.log(
                    Event::info(
                        format!("{family}.resumed"),
                        format!("{noun}{name}{} was {did}, {when}.", short(&id, self.wsl)),
                    )
                    .with_field("name", name)
                    .with_field("reason", reason.as_str()),
                );
            }
            Notice::LeftStopped { name, id, error } => {
                let name = plain(&name);
                self.log(
                    Event::error(
                        format!("{family}.left_stopped"),
                        format!(
                            "{noun}{name}{} was stopped by the backup {} and could not be \
                             started again: {}. It is still stopped. Start it yourself; \
                             superbackup also tries again the next time it starts.",
                            short(&id, self.wsl),
                            self.job_name,
                            superbackup_core::redact::scrub(&error)
                        ),
                    )
                    .with_field("name", name),
                );
            }
        }
    }
}

/// A name out of an engine, as text of a sane length and nothing else.
pub(super) fn plain(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// ` (1a2b3c4d5e6f)` for a container; nothing for a distribution, whose name
/// is all there is.
pub(super) fn short(id: &str, wsl: bool) -> String {
    if wsl {
        String::new()
    } else {
        format!(" ({})", &id[..id.len().min(12)])
    }
}

// ---------------------------------------------------------------------------
// Recovery
// ---------------------------------------------------------------------------

/// Recovery's way to an engine: one of those found here, at exactly the
/// address the journal names.
pub(super) struct Found<'a>(pub(super) &'a Runtime);

impl Engines for Found<'_> {
    fn client<'a>(&'a self, endpoint: &'a str) -> Pending<'a, Option<Client>> {
        Box::pin(async move { self.0.containers.client_at(endpoint).await })
    }
}

/// Start again whatever a run that never finished left stopped, and write
/// down that it happened.
///
/// `at_start` is the call the daemon makes before the scheduler exists. The
/// others — before a backup, and on the timer — leave alone every entry of a
/// run that is working now. Returns how many things are still owed a start.
pub async fn recover_leftovers(runtime: &Arc<Runtime>, at_start: bool) -> usize {
    let journal = journal_of(runtime);
    if !journal.path().exists() {
        return 0;
    }
    let _one_at_a_time = runtime.containers.recovering().await;
    let host = runtime.containers.machine();
    let containers = Arc::clone(&runtime.containers);
    let report = backup::recover_except(
        &journal,
        &Found(runtime),
        host.as_ref(),
        &Limits::default(),
        &move |run_id: &str| containers.is_live(run_id),
    )
    .await;
    let report = match report {
        Ok(report) => report,
        Err(e) => {
            runtime.record_event(Event::error(
                "containers.journal_unreadable",
                format!(
                    "The record of what backups have stopped could not be read ({e}). If a \
                     container or a WSL distribution is stopped that should not be, start it \
                     yourself."
                ),
            ));
            return 0;
        }
    };
    if let Some(damage) = &report.damage {
        if at_start {
            runtime.record_event(Event::warn(
                "containers.journal_damaged",
                format!(
                    "Part of the record of what backups have stopped could not be read ({}). \
                     Everything that could be read was acted on. If a container is stopped \
                     that should not be, start it yourself.",
                    damage.message()
                ),
            ));
        }
    }
    record_recovery(runtime, &report, at_start).await;
    report.left_stopped().len()
}

/// The activity lines and the history entry for what recovery did.
///
/// What could not be started is said once, at start. The later passes look
/// again every minute, and a line a minute saying the same container is
/// still down would bury the one that matters; what they *do* start is
/// always said.
async fn record_recovery(runtime: &Arc<Runtime>, report: &RecoveryReport, at_start: bool) {
    for one in &report.resumed {
        if one.error.is_some() && !at_start {
            continue;
        }
        let wsl = one.entry_kind == EntryKind::Distro;
        let (noun, family) = if wsl { ("", "wsl") } else { ("Container ", "containers") };
        let name = plain(&one.name);
        let job = one.job_name.as_deref().map(plain).unwrap_or_else(|| "a backup".to_string());
        let job_id = one.job_id.as_deref().and_then(|id| Uuid::parse_str(id).ok());
        let run_id = Uuid::parse_str(&one.run_id).ok();
        let mut event = match (&one.error, one.acted) {
            (Some(error), _) => Event::error(
                format!("{family}.left_stopped"),
                format!(
                    "{noun}{name}{} was stopped by {job}, which never finished, and could not \
                     be started again: {}. It is still stopped. Start it yourself; superbackup \
                     keeps trying for a while, and again the next time it starts.",
                    short(&one.id, wsl),
                    superbackup_core::redact::scrub(error)
                ),
            ),
            (None, true) => Event::warn(
                format!("{family}.resumed"),
                format!(
                    "{noun}{name}{} was started again. It had been stopped by {job}, which \
                     never finished: superbackup stopped, or the computer did, in the middle \
                     of it.",
                    short(&one.id, wsl)
                ),
            )
            .with_field("reason", ResumeReason::RecoveredOnStart.as_str()),
            // Already running, or gone: its owner saw to it. Nothing to say
            // about the container; the run below still gets its line.
            (None, false) => continue,
        };
        event = event.with_field("name", name);
        if let Some(job_id) = job_id {
            event = event.with_job(job_id);
        }
        if let Some(run_id) = run_id {
            event = event.with_run(run_id);
        }
        runtime.record_event(event);
    }
    if report.helpers_removed > 0 {
        runtime.record_event(Event::info(
            "containers.helper_removed",
            format!(
                "{} helper container{} left by a backup that never finished {} removed.",
                report.helpers_removed,
                if report.helpers_removed == 1 { "" } else { "s" },
                if report.helpers_removed == 1 { "was" } else { "were" },
            ),
        ));
    }

    // The runs themselves. A run that died left no line in the history at
    // all — history is written when a run ends — so without this the job's
    // last run would read as the one before, which succeeded.
    let interrupted = report.interrupted_runs();
    if interrupted.is_empty() {
        return;
    }
    let config = { runtime.store.lock().await.config().clone() };
    let mut recorded = false;
    for (run, job_id, job_name) in interrupted {
        let (Some(run_id), Some(job_id)) =
            (Uuid::parse_str(&run).ok(), job_id.as_deref().and_then(|id| Uuid::parse_str(id).ok()))
        else {
            continue;
        };
        let stopped: Vec<&backup::Recovered> =
            report.resumed.iter().filter(|r| r.run_id == run).collect();
        let started_at = stopped.iter().filter_map(|r| r.at).min().unwrap_or_else(Utc::now);
        let trigger = stopped.iter().find_map(|r| r.trigger).unwrap_or(Trigger::Schedule);
        let job = config.job(&job_id);
        let name = job
            .map(|j| j.name.clone())
            .or(job_name)
            .unwrap_or_else(|| "A backup that no longer exists".to_string());
        let message = interrupted_message(&stopped);
        {
            let mut persisted = runtime.persisted.lock().await;
            if let Some(known) = persisted.history.iter_mut().find(|r| r.run_id == run_id) {
                // Written down at an earlier pass, when its containers could
                // not be reached. The run is the same run; what has changed
                // is what became of what it stopped.
                for destination in &mut known.destinations {
                    if let Some(error) = destination.error.as_mut() {
                        error.message = message.clone();
                    }
                }
                recorded = true;
                continue;
            }
            persisted.record(interrupted_run(
                run_id, job_id, &name, trigger, started_at, job, &config, &message,
            ));
        }
        recorded = true;
        runtime.record_event(
            Event::warn("job.interrupted", format!("{name} did not finish. {message}"))
                .with_job(job_id)
                .with_run(run_id),
        );
    }
    if recorded {
        super::save_state(runtime).await;
        runtime.publish_status().await;
    }
}

fn interrupted_message(stopped: &[&backup::Recovered]) -> String {
    let back: Vec<String> =
        stopped.iter().filter(|r| r.error.is_none()).map(|r| plain(&r.name)).collect();
    let down: Vec<String> =
        stopped.iter().filter(|r| r.error.is_some()).map(|r| plain(&r.name)).collect();
    let mut message = String::from(
        "superbackup stopped, or the computer did, while this backup was running, and nothing \
         was stored by it.",
    );
    if !back.is_empty() {
        message.push_str(&format!(" What it had stopped is running again: {}.", back.join(", ")));
    }
    if !down.is_empty() {
        message.push_str(&format!(" Still stopped: {}.", down.join(", ")));
    }
    message
}

#[allow(clippy::too_many_arguments)]
fn interrupted_run(
    run_id: Uuid,
    job_id: Uuid,
    job_name: &str,
    trigger: Trigger,
    started_at: DateTime<Utc>,
    job: Option<&Job>,
    config: &Config,
    message: &str,
) -> JobRun {
    let now = Utc::now();
    let destinations = job
        .map(|job| {
            job.destination_ids
                .iter()
                .filter_map(|id| config.destination(id))
                .map(|destination| DestinationRun {
                    destination_id: destination.id,
                    destination_name: destination.name.clone(),
                    status: RunStatus::Failed,
                    started_at: None,
                    finished_at: Some(now),
                    progress: Progress::default(),
                    snapshot_id: None,
                    error: Some(RunError {
                        code: ErrorCode::Internal,
                        message: message.to_string(),
                        hint: Some("Run the job again.".to_string()),
                        detail: None,
                        occurred_at: now,
                    }),
                    warnings: Vec::new(),
                    notes: Vec::new(),
                    replicated_from: None,
                    skipped_reason: None,
                })
                .collect()
        })
        .unwrap_or_default();
    JobRun {
        run_id,
        job_id,
        job_name: job_name.to_string(),
        trigger,
        status: RunStatus::Failed,
        started_at,
        finished_at: Some(now),
        destinations,
        skipped_because: None,
    }
}

/// Recover at start, and keep looking for a while when something is still
/// owed a start — which is the ordinary case after a reboot, where this
/// starts at login and the engine a minute later.
pub async fn recover_at_start(runtime: &Arc<Runtime>) {
    let owed = recover_leftovers(runtime, true).await;
    // And what a restore that was killed had made, which is said once and
    // removed by nobody but `doctor --fix`.
    super::container_restore::report_left(runtime).await;
    if owed == 0 {
        return;
    }
    let runtime = Arc::clone(runtime);
    tokio::spawn(async move {
        let until = tokio::time::Instant::now() + RETRY_FOR;
        let mut shutdown = runtime.subscribe_shutdown();
        while tokio::time::Instant::now() < until {
            tokio::select! {
                _ = shutdown.recv() => return,
                _ = tokio::time::sleep(RETRY_EVERY) => {}
            }
            if recover_leftovers(&runtime, false).await == 0 {
                return;
            }
        }
    });
}

/// Doctor's line about the journal.
pub(super) async fn doctor_check(runtime: &Arc<Runtime>, fix: bool) -> (DoctorCheck, bool) {
    let title = "Nothing is left stopped by a backup that did not finish";
    let mut check = DoctorCheck {
        id: "containers.journal".to_string(),
        title: title.to_string(),
        status: CheckStatus::Pass,
        detail: None,
        hint: None,
        fixable: false,
    };
    let owed = |runtime: &Runtime| -> std::result::Result<Vec<String>, String> {
        let journal = journal_of(runtime);
        if !journal.path().exists() {
            return Ok(Vec::new());
        }
        let found = journal.recover().map_err(|e| e.to_string())?;
        Ok(found
            .resume
            .iter()
            .chain(found.distros.iter())
            .filter(|entry| !runtime.containers.is_live(&entry.run_id))
            .map(|entry| plain(&entry.name))
            .collect())
    };
    let mut fixed = false;
    let mut names = match owed(runtime) {
        Ok(names) => names,
        Err(e) => {
            check.status = CheckStatus::Warn;
            check.detail =
                Some(format!("The record of what backups have stopped could not be read: {e}"));
            return (check, false);
        }
    };
    if !names.is_empty() && fix {
        recover_leftovers(runtime, false).await;
        let after = owed(runtime).unwrap_or_default();
        fixed = after.len() < names.len();
        names = after;
    }
    if !names.is_empty() {
        check.status = CheckStatus::Warn;
        check.fixable = true;
        check.detail = Some(format!(
            "{} stopped by a backup that did not finish, and {} not been started again: {}.",
            if names.len() == 1 { "One thing was" } else { "Some things were" },
            if names.len() == 1 { "has" } else { "have" },
            names.join(", ")
        ));
        check.hint = Some(
            "Start the engine (or WSL) and run `superbackup doctor --fix`, or start them \
             yourself."
                .to_string(),
        );
    }
    (check, fixed)
}

// ---------------------------------------------------------------------------
// Plans
// ---------------------------------------------------------------------------

/// The job a plan request names, when it names one, as `(source, job)`.
async fn job_named(
    runtime: &Runtime,
    needle: &str,
    wanted: JobContent,
) -> Result<(Job, Vec<Arc<Destination>>)> {
    let config = { runtime.store.lock().await.config().clone() };
    let job = resolve_job(&config, needle)?.clone();
    if job.content != wanted {
        return Err(Error::Validation(format!(
            "{} is a {} backup, not a {} backup.",
            job.name,
            job.content.noun(),
            wanted.noun()
        )));
    }
    let destinations = job
        .destination_ids
        .iter()
        .filter_map(|id| config.destination(id))
        .map(|d| Arc::new(d.clone()))
        .collect();
    Ok((job, destinations))
}

fn one_of<T>(job: &Option<String>, source: &Option<T>) -> Result<()> {
    if job.is_some() == source.is_some() {
        return Err(Error::Validation(
            "Give either `job`, to plan a job that is stored, or `source`, to plan one that is \
             not - one of them, and not both."
                .into(),
        ));
    }
    Ok(())
}

pub(super) async fn container_plan(
    runtime: &Arc<Runtime>,
    job: Option<String>,
    source: Option<Box<ContainerSource>>,
) -> Result<ContainerBackupPlanReply> {
    one_of(&job, &source)?;
    let settings = { runtime.store.lock().await.config().settings.containers.clone() };
    let root = staging_root(runtime, &settings);
    let (source, staging, plain) = match (job, source) {
        (Some(needle), _) => {
            let (job, destinations) = job_named(runtime, &needle, JobContent::Containers).await?;
            let source = job.containers.clone().ok_or_else(|| {
                Error::Validation(format!("{} names no engine and no containers.", job.name))
            })?;
            let plain =
                plain_destination(&destinations).map(|d| plain_refusal(d, JobContent::Containers));
            (source, staging_dir(&root, JobContent::Containers, job.id), plain)
        }
        (None, Some(source)) => {
            // The same checks a stored job passes, so a plan is never shown
            // for something that could not be saved.
            superbackup_core::config::check_container_source(&source).map_err(Error::Validation)?;
            (*source, root.join("containers-(a new job)"), None)
        }
        (None, None) => unreachable!("one_of"),
    };

    let engine = match runtime.containers.engine_for(&source.engine).await? {
        Sought::Engine(engine) => engine,
        Sought::NotRunning => {
            return Err(Error::Platform(format!(
                "{} is not running, so there is nothing to plan against. A scheduled run that \
                 found it like this would be skipped.",
                source.engine.display()
            )));
        }
        Sought::Missing => {
            return Err(Error::Validation(format!(
                "No engine at {} was found on this computer. `containers.engines` lists the \
                 ones that were.{}",
                source.engine.display(),
                service_note(runtime)
            )));
        }
    };
    let limits = Limits::default();
    let survey =
        backup::survey(&engine, &limits).await.map_err(|e| Error::Platform(e.to_string()))?;
    let options = source.options();
    let plan = plan_backup(&survey.state, &options, TargetOs::host());
    let space = backup::space_for(&plan, &root, None);
    let refusal = plain.or_else(|| backup::refusal(&plan, &space, &staging).map(|e| e.to_string()));

    let (mut warnings, mut notes) = (Vec::new(), Vec::new());
    for warning in &plan.warnings {
        if backup::is_run_warning(warning) {
            warnings.push(warning.message());
        } else {
            notes.push(warning.message());
        }
    }
    let (low, high) = downtime(&plan);
    Ok(ContainerBackupPlanReply {
        engine: engine.url.clone(),
        engine_label: engine.label.clone(),
        steps: steps(&plan),
        containers: container_rows(&plan),
        volumes: plan
            .volumes
            .iter()
            .map(|v| PlanVolumeRow {
                name: v.name.clone(),
                bytes: v.size,
                consistency: v.consistency,
                used_by: v.used_by.clone(),
            })
            .collect(),
        images: plan
            .images
            .iter()
            .map(|i| PlanImageRow {
                reference: i.reference.clone(),
                archived: i.archive,
                bytes: i.size,
            })
            .collect(),
        staging_bytes: space.needed,
        staging_free_bytes: space.free,
        staging_dir: staging.display().to_string(),
        unknown_sizes: plan.estimate.unknown_sizes,
        repository_bytes_estimate: plan.estimate.staging_bytes,
        downtime_low_secs: low,
        downtime_high_secs: high,
        warnings,
        notes,
        refusal,
    })
}

/// Seconds the interrupted containers are down, low and high. See the
/// reply's own description for what each end assumes.
fn downtime(plan: &BackupPlan) -> (u64, u64) {
    const MIB: u64 = 1024 * 1024;
    let interrupted = plan.estimate.interrupted.len() as u64;
    if interrupted == 0 {
        return (0, 0);
    }
    let bytes = plan.estimate.volume_bytes;
    let low = interrupted + bytes / (150 * MIB) + 3;
    let high = plan.estimate.worst_case_stop_secs + bytes.div_ceil(100 * MIB) + 5;
    (low, high.max(low))
}

fn container_rows(plan: &BackupPlan) -> Vec<PlanContainerRow> {
    let mut order: BTreeMap<&str, (u32, Quiesce)> = BTreeMap::new();
    let mut next = 0u32;
    for step in &plan.steps {
        if let BackupStep::Quiesce { actions, .. } = step {
            for action in actions {
                next += 1;
                order.insert(action.container_id.as_str(), (next, action.how));
            }
        }
    }
    plan.containers
        .iter()
        .map(|container| {
            let how = order.get(container.id.as_str());
            PlanContainerRow {
                name: container.name.clone(),
                id: container.id[..container.id.len().min(12)].to_string(),
                action: match how {
                    Some((_, Quiesce::Stop { .. })) => "stop",
                    Some((_, Quiesce::Pause)) => "pause",
                    None => "none",
                }
                .to_string(),
                order: how.map(|(order, _)| *order),
                stop_timeout_secs: match how {
                    Some((_, Quiesce::Stop { timeout_secs })) => Some(*timeout_secs),
                    _ => None,
                },
            }
        })
        .collect()
}

fn steps(plan: &BackupPlan) -> Vec<PlanStepRow> {
    let row = |kind: &str, target: &str, text: String| PlanStepRow {
        kind: kind.to_string(),
        target: target.to_string(),
        text,
    };
    let size_of = |volume: &str| {
        plan.volumes
            .iter()
            .find(|v| v.name == volume)
            .and_then(|v| v.size)
            .map(|bytes| format!(" ({})", human(bytes)))
            .unwrap_or_default()
    };
    let mut rows = Vec::new();
    for step in &plan.steps {
        match step {
            BackupStep::RecordContainer { name, .. } => {
                rows.push(row("record", name, format!("Save the description of {name}")));
            }
            BackupStep::RecordNetwork { name, .. } => {
                rows.push(row(
                    "record",
                    name,
                    format!("Save the description of the network {name}"),
                ));
            }
            BackupStep::CopyComposeFiles { project, .. } => rows.push(row(
                "compose_files",
                project,
                format!("Copy the compose files of {project}"),
            )),
            BackupStep::ExportImage { reference, .. } => {
                rows.push(row("export_image", reference, format!("Save the image {reference}")));
            }
            BackupStep::Quiesce { actions, .. } => {
                for action in actions {
                    rows.push(match action.how {
                        Quiesce::Stop { timeout_secs } => row(
                            "stop",
                            &action.name,
                            format!("Stop {}, giving it up to {timeout_secs} seconds", action.name),
                        ),
                        Quiesce::Pause => {
                            row("pause", &action.name, format!("Pause {}", action.name))
                        }
                    });
                }
            }
            BackupStep::CopyVolume { volume, .. } => rows.push(row(
                "copy_volume",
                volume,
                format!("Copy the volume {volume}{}", size_of(volume)),
            )),
            BackupStep::Resume { actions, .. } => {
                for action in actions {
                    rows.push(match action.how {
                        Quiesce::Stop { .. } => {
                            row("start", &action.name, format!("Start {} again", action.name))
                        }
                        Quiesce::Pause => {
                            row("unpause", &action.name, format!("Resume {}", action.name))
                        }
                    });
                }
            }
            BackupStep::WriteManifest => {
                rows.push(row("manifest", "", "Write the list of what the backup holds".into()));
            }
        }
    }
    rows
}

pub(super) async fn wsl_plan(
    runtime: &Arc<Runtime>,
    job: Option<String>,
    source: Option<Box<WslSource>>,
) -> Result<WslBackupPlanReply> {
    one_of(&job, &source)?;
    let settings = { runtime.store.lock().await.config().settings.containers.clone() };
    let root = staging_root(runtime, &settings);
    let (source, staging, plain) = match (job, source) {
        (Some(needle), _) => {
            let (job, destinations) = job_named(runtime, &needle, JobContent::Wsl).await?;
            let source = job
                .wsl
                .clone()
                .ok_or_else(|| Error::Validation(format!("{} names no distribution.", job.name)))?;
            let plain = plain_destination(&destinations).map(|d| plain_refusal(d, JobContent::Wsl));
            (source, staging_dir(&root, JobContent::Wsl, job.id), plain)
        }
        (None, Some(source)) => {
            superbackup_core::config::check_wsl_source(&source).map_err(Error::Validation)?;
            (*source, root.join("wsl-(a new job)"), None)
        }
        (None, None) => unreachable!("one_of"),
    };

    let host = runtime.containers.machine();
    let looked = match wsl_backup::look(host.as_ref(), &source.distro, &[]).await {
        Ok(looked) => looked,
        // A plan for something that would be refused is the refusal.
        Err(e) => return Err(Error::Validation(e.to_string())),
    };
    let name = looked.name.to_string();
    let running = looked.is_running();
    let state = match &looked.distro.state {
        Some(DistroState::Running) => "running".to_string(),
        Some(DistroState::Stopped) => "stopped".to_string(),
        Some(DistroState::Busy(word) | DistroState::Other(word)) => word.to_lowercase(),
        None => "unknown".to_string(),
    };

    let free = superbackup_core::platform::disk_space(&root).map(|(free, _)| free);
    let needed = looked.disk_size.map(|size| size + size / 100 + 64 * 1024 * 1024);
    let refusal = plain.or_else(|| match (needed, free) {
        (Some(needed), Some(free)) if free < needed => Some(format!(
            "Exporting {name} needs about {} free in the staging folder {} and {} is \
             available. Free some space, or choose another staging folder in Settings.",
            human(needed),
            root.display(),
            human(free)
        )),
        _ => None,
    });

    let again = if source.start_again {
        format!("{name} is started again afterwards.")
    } else {
        format!("{name} is left stopped afterwards.")
    };
    let stops = format!("exports it, which stops it and everything running in it. {again}");
    let scheduled = match source.when_running {
        WhenRunning::Skip => format!(
            "A scheduled run leaves {name} alone when it is running, and backs it up the next \
             time it finds it stopped."
        ),
        WhenRunning::WaitThenSkip => format!(
            "A scheduled run waits up to {} minutes for {name} to stop, and skips the backup \
             if it is still running.",
            source.wait_minutes
        ),
        WhenRunning::ExportAnyway => format!("A scheduled run {stops}"),
    };
    let by_hand = if running {
        format!("A run you start yourself {stops}")
    } else {
        format!("{name} is not running, so exporting it interrupts nothing.")
    };

    const MIB: u64 = 1024 * 1024;
    let mut warnings = Vec::new();
    if looked.disk_size.is_none() {
        warnings.push(format!(
            "The size of {name} could not be read, so whether the staging folder has room for \
             it is not known until the export runs."
        ));
    }
    if matches!(looked.distro.state, Some(DistroState::Busy(_))) {
        warnings.push(format!("{name} is busy with something else right now ({state})."));
    }
    Ok(WslBackupPlanReply {
        distro: name,
        state,
        would_stop: running,
        starts_again: source.start_again,
        when_running: source.when_running,
        wait_minutes: source.wait_minutes,
        scheduled,
        by_hand,
        disk_bytes: looked.disk_size,
        staging_bytes: needed,
        staging_free_bytes: free,
        staging_dir: staging.display().to_string(),
        downtime_low_secs: looked.disk_size.map(|size| size / (150 * MIB) + 5),
        downtime_high_secs: looked.disk_size.map(|size| size.div_ceil(60 * MIB) + 30),
        warnings,
        refusal,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use superbackup_core::containers::plan::{Estimate, QuiesceAction};

    #[test]
    fn a_job_stages_at_the_same_path_every_time_and_two_jobs_never_at_the_same_one() {
        let root = Path::new("/data/staging");
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        assert_eq!(
            staging_dir(root, JobContent::Containers, a),
            staging_dir(root, JobContent::Containers, a)
        );
        assert_ne!(
            staging_dir(root, JobContent::Containers, a),
            staging_dir(root, JobContent::Containers, b)
        );
        assert_ne!(
            staging_dir(root, JobContent::Containers, a),
            staging_dir(root, JobContent::Wsl, a)
        );
        assert!(staging_dir(root, JobContent::Wsl, a).starts_with(root));
    }

    #[test]
    fn only_a_run_somebody_asked_for_is_attended() {
        for trigger in [Trigger::Manual, Trigger::Cli] {
            assert!(!is_unattended(trigger), "{trigger:?}");
        }
        for trigger in [Trigger::Schedule, Trigger::CatchUp, Trigger::Retry, Trigger::FileChange] {
            assert!(is_unattended(trigger), "{trigger:?}");
        }
    }

    #[test]
    fn downtime_is_nothing_when_nothing_is_interrupted_and_a_range_when_something_is() {
        let mut plan = BackupPlan::default();
        assert_eq!(downtime(&plan), (0, 0));
        plan.estimate = Estimate {
            volume_bytes: 3 * 1024 * 1024 * 1024,
            interrupted: vec!["db".into()],
            worst_case_stop_secs: 30,
            ..Estimate::default()
        };
        let (low, high) = downtime(&plan);
        // 3 GB at 150 MB/s is 20 s, at 100 MB/s 31 s.
        assert_eq!(low, 1 + 20 + 3);
        assert_eq!(high, 30 + 31 + 5);
    }

    #[test]
    fn the_steps_say_what_is_stopped_before_what_is_copied_and_started_after() {
        let action = QuiesceAction {
            container_id: "a".repeat(64),
            name: "db".into(),
            how: Quiesce::Stop { timeout_secs: 45 },
        };
        let plan = BackupPlan {
            steps: vec![
                BackupStep::RecordContainer {
                    container_id: "a".repeat(64),
                    name: "db".into(),
                    key: "db-1".into(),
                },
                BackupStep::Quiesce { group: 0, actions: vec![action.clone()] },
                BackupStep::CopyVolume { volume: "data".into(), key: "data-1".into() },
                BackupStep::Resume { group: 0, actions: vec![action] },
                BackupStep::WriteManifest,
            ],
            ..BackupPlan::default()
        };
        let kinds: Vec<String> = steps(&plan).into_iter().map(|s| s.kind).collect();
        assert_eq!(kinds, ["record", "stop", "copy_volume", "start", "manifest"]);
        assert_eq!(steps(&plan)[1].text, "Stop db, giving it up to 45 seconds");
    }

    #[test]
    fn a_name_from_an_engine_is_cut_and_cleaned_before_it_is_kept() {
        assert_eq!(plain("db\u{1b}[31m\n"), "db[31m");
        assert_eq!(plain(&"x".repeat(500)).len(), 80);
        assert_eq!(short(&"1".repeat(64), false), " (111111111111)");
        assert_eq!(short("Ubuntu", true), "");
    }
}
