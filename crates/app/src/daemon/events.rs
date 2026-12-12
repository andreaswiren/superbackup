//! The engine event pump, and the event log writer.
//!
//! ```text
//!   engine ──broadcast<EngineEvent>──▶ pump ──┬──▶ Runtime live-run tracking
//!                                             ├──▶ broadcast<StreamItem>  (IPC, tray)
//!                                             ├──▶ events.ndjson          (history)
//!                                             └──▶ platform::notify       (toasts)
//! ```
//!
//! One subscriber, four consequences. The alternative — every consumer
//! subscribing to the engine directly — means four places that each have to
//! remember to update the live-run map, and four subscribers that can lag
//! independently and disagree about what is running.
//!
//! ## Lag is expected and handled
//!
//! The engine's channel is lossy by design: a slow consumer misses frames
//! rather than throttling a backup. When this pump lags it says so on the IPC
//! stream ([`StreamItem::Lagged`]) and then *resynchronises* by publishing a
//! full status snapshot, because the correct reaction to "you missed some
//! progress" is to redraw from the truth, not to try to recover the lost
//! frames.
//!
//! The truth has to be put right first, though. The live-run map is built from
//! these same events, so a dropped `RunFinished` leaves its run in the map for
//! good, and a snapshot of that map is the mistake repeated rather than
//! corrected. [`resynchronise`] checks the map against what the engine has
//! actually recorded before anything is published.
//!
//! ## `job.finished` is the last thing said about a run
//!
//! A client that is told a run has finished goes and asks: the window refetches
//! the history and the destinations, a script calls `status`. So the line is
//! published only once everything it implies is already true — the run is out
//! of the live map, the history is on disk, the destinations it wrote to are
//! marked verified — and it is published once. See [`finish`], and the `Log`
//! arm of [`handle`] for the second copy that used to arrive early.

use std::sync::Arc;

use superbackup_core::engine::{EngineEvent, SkipReason};
use superbackup_core::ipc::StreamItem;
use superbackup_core::platform::{Notification, NotificationKind, NotifyOutcome};
use superbackup_core::state::{Event, JobRun, RunStatus, Severity};
use tokio::sync::broadcast::error::RecvError;

use super::runtime::Runtime;

/// Notifications are suppressed for this long after start-up.
///
/// A cold start with three stale jobs must not carpet-bomb the user with
/// toasts before the window has even drawn. Specified in `UX_SPEC.md` §15.3.
const NOTIFICATION_GRACE_SECONDS: u64 = 30;

/// The activity line that says a run is over, and the signal clients act on.
const JOB_FINISHED: &str = "job.finished";

/// Subscribe to an engine event channel and fan it out. Returns the task
/// handle so the daemon can wait for it during shutdown.
pub fn pump_engine_events(
    runtime: Arc<Runtime>,
    mut events: tokio::sync::broadcast::Receiver<EngineEvent>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => handle(&runtime, event).await,
                Err(RecvError::Lagged(missed)) => {
                    tracing::warn!(missed, "the engine event pump fell behind");
                    runtime.publish(StreamItem::Lagged { missed });
                    // Resynchronise rather than pretend: a client that missed
                    // a RunFinished would otherwise show a run as live for ever.
                    // So would this daemon, which is why its own picture is
                    // corrected before it is sent to anybody.
                    resynchronise(&runtime).await;
                    runtime.publish_status().await;
                }
                // The engine has gone; so should we.
                Err(RecvError::Closed) => return,
            }
        }
    })
}

/// Put the live-run map right after events were dropped.
///
/// The map is maintained from the engine's events and from nothing else:
/// `RunQueued` and `RunStarted` put a run in, `RunFinished` and `RunSkipped`
/// take it out. The channel that carries them is lossy on purpose, so any of
/// those can be among the events a lagging pump never sees — and the ones that
/// take a run out are the ones that matter. A run left in the map is not a
/// cosmetic problem. It is a card under "Running now" that never goes away,
/// and it is everything else that asks this map whether a backup is in flight:
/// the vault no longer auto-locks, the integrity check no longer runs, a
/// rehearsal of that job is refused as already running, and shutdown waits out
/// its whole grace period for a run that ended hours ago.
///
/// The lag arm used to answer this by publishing a status snapshot, with a
/// comment saying that a client must not be left showing a finished run as
/// live. The snapshot was built from this map. It resynchronised every client
/// to the daemon's mistake.
///
/// So the map is checked against what is actually known, which is two things:
///
/// * **The history.** The runner records a run before it announces it, so a
///   live entry whose run is already in the history has finished, whatever
///   became of the event. It is retired exactly as `RunFinished` would have
///   retired it — activity line, notification and all — because the run that
///   went unannounced may well be the one that failed.
/// * **The scheduler.** A queued run is in no history. If the scheduler has it
///   neither running nor waiting, it was skipped and the skip was lost, and
///   nothing will ever start or finish it.
///
/// A run that is still executing is in neither place and is left alone.
///
/// The ending retired here may also still be on its way: lag drops the oldest
/// events, not the newest. [`Runtime::claim_finish`] is what stops it being
/// announced a second time when it arrives.
async fn resynchronise(runtime: &Arc<Runtime>) {
    let live = runtime.active_runs();
    if live.is_empty() {
        return;
    }

    let recorded: Vec<JobRun> = {
        let persisted = runtime.persisted.lock().await;
        live.iter()
            .filter_map(|l| persisted.history.iter().find(|r| r.run_id == l.run_id).cloned())
            .collect()
    };
    for run in &recorded {
        tracing::warn!(
            job = %run.job_name,
            run = %run.run_id,
            "retiring a run whose ending was missed"
        );
        retire(runtime, run).await;
    }

    let queued: Vec<JobRun> =
        runtime.active_runs().into_iter().filter(|r| r.status == RunStatus::Queued).collect();
    if queued.is_empty() {
        return;
    }
    // Without the scheduler's word for it nothing is removed: a card that
    // lingers is a smaller lie than a backup that vanishes from the screen
    // while it is still waiting for its turn.
    let Some(scheduler) = runtime.scheduler() else { return };
    let Ok(status) = scheduler.status().await else { return };
    for run in queued {
        let known = status.running.get(&run.job_id) == Some(&run.run_id)
            || status.queued.contains(&run.job_id);
        if !known {
            tracing::warn!(
                job = %run.job_name,
                run = %run.run_id,
                "retiring a queued run the scheduler no longer has"
            );
            runtime.clear_active(&run.run_id);
        }
    }
}

/// Take a finished run out of the live map and say that it finished — once.
///
/// Out of the map first. Everything [`finish`] does takes time, some of it on a
/// disk, and a `status` call that lands in the middle must already be told the
/// truth.
async fn retire(runtime: &Arc<Runtime>, run: &JobRun) {
    runtime.clear_active(&run.run_id);
    if runtime.claim_finish(&run.run_id) {
        finish(runtime, run).await;
    }
}

/// Refresh this machine's record at a destination, off the pump's thread.
///
/// Hooked to `DestinationStarted` rather than to the executor because that is
/// the one signal every destination kind produces: the runner drives folder
/// mirrors and replicas itself and never calls `BackupExecutor::prepare` for
/// them, so an executor-side hook would quietly cover only kopia repositories
/// — which is exactly the drive a user is most likely to be looking at with a
/// torch during a recovery.
///
/// Fire-and-forget on purpose. This pump also delivers progress and terminal
/// events for live backups, and a slow or stalled network share must not be
/// able to hold it up. The manifest is a convenience for a future human, never
/// part of the data path, so a failure becomes one activity-log line and
/// nothing else. See [`super::manifest`].
///
/// Whether the run is a rehearsal is decided here, on the pump, before the
/// task is spawned, and a run the pump does not know is left alone. It used
/// to be looked up inside the task and taken to be a real backup when the
/// run was not found — and a short dry run is over, and gone from the live
/// runs, before the task gets a turn. That dry run then wrote
/// `_superbackup/` into its destination: the one thing a rehearsal promises
/// not to do. A run still only *queued* is unknown in the same way: its
/// entry carries a placeholder trigger until `RunStarted` replaces it.
/// Missing a refresh costs a `last_seen` that is one run old; writing during
/// a rehearsal costs the promise.
fn leave_machine_manifest(runtime: &Arc<Runtime>, run_id: uuid::Uuid, destination_id: uuid::Uuid) {
    let known = runtime
        .active_runs()
        .iter()
        .find(|r| r.run_id == run_id && r.status != RunStatus::Queued)
        .map(|r| r.trigger.is_rehearsal());
    let Some(rehearsal) = known else {
        return;
    };
    if rehearsal {
        // A rehearsal writes nothing anywhere, including this.
        return;
    }
    let runtime = Arc::clone(runtime);
    tokio::spawn(async move {
        let (destination, identity, settings) = {
            let store = runtime.store.lock().await;
            let config = store.config();
            let Some(destination) = config.destination(&destination_id).cloned() else {
                return;
            };
            (destination, config.machine.clone(), config.settings.clone())
        };

        let outcome =
            super::manifest::write_for_destination(&destination, &identity, &settings, rehearsal)
                .await;
        if let Some(warning) = outcome.warning() {
            runtime.record_event(
                Event::new(Severity::Warning, "dest.manifest_failed", warning)
                    .with_destination(destination_id),
            );
        }
    });
}

async fn handle(runtime: &Arc<Runtime>, event: EngineEvent) {
    match event {
        EngineEvent::RunQueued { run_id, job_id, job_name } => {
            // Tracked from the moment it is queued, so `job.stop` on a run
            // that has not started yet still finds its job.
            runtime.set_active(JobRun {
                skipped_because: None,
                run_id,
                job_id,
                job_name,
                trigger: superbackup_core::state::Trigger::Schedule,
                status: RunStatus::Queued,
                started_at: chrono::Utc::now(),
                finished_at: None,
                destinations: Vec::new(),
            });
            runtime.publish_status().await;
        }

        EngineEvent::RunStarted { run } => {
            runtime.set_active(run.clone());
            runtime.publish_status().await;
        }

        EngineEvent::DestinationStarted { run_id, job_id, destination_id } => {
            runtime.publish(StreamItem::Progress {
                run_id,
                job_id,
                destination_id,
                status: RunStatus::Preparing,
                progress: Box::default(),
            });
            leave_machine_manifest(runtime, run_id, destination_id);
        }

        EngineEvent::DestinationRetrying {
            job_id,
            destination_id,
            attempt,
            retry_in_seconds,
            ..
        } => {
            runtime.record_event(
                Event::new(
                    Severity::Warning,
                    "destination.retrying",
                    format!(
                        "A destination failed and will be retried in {retry_in_seconds} seconds \
                         (attempt {attempt})."
                    ),
                )
                .with_job(job_id)
                .with_destination(destination_id),
            );
        }

        EngineEvent::DestinationFinished { run_id, job_id, destination } => {
            runtime.publish(StreamItem::Progress {
                run_id,
                job_id,
                destination_id: destination.destination_id,
                status: destination.status,
                progress: Box::new(destination.progress.clone()),
            });
            runtime.apply_destination_finished(&run_id, *destination);
        }

        EngineEvent::Progress(update) => {
            runtime.apply_progress(
                &update.run_id,
                &update.destination_id,
                &update.progress,
                update.final_update,
            );
            runtime.publish(StreamItem::Progress {
                run_id: update.run_id,
                job_id: update.job_id,
                destination_id: update.destination_id,
                status: if update.final_update {
                    RunStatus::Finalising
                } else {
                    RunStatus::Running
                },
                progress: Box::new(update.progress),
            });
        }

        EngineEvent::HookFinished { job_id, outcome, .. } => {
            if !outcome.succeeded() {
                runtime.record_event(
                    Event::new(
                        Severity::Warning,
                        "hook.failed",
                        format!("A job hook did not succeed: {}", outcome.summary()),
                    )
                    .with_job(job_id),
                );
            }
        }

        EngineEvent::RunFinished { run } => {
            retire(runtime, &run).await;
            runtime.publish_status().await;
        }

        EngineEvent::RunSkipped { run_id, job_id, job_name, reason } => {
            // Retire the run `RunQueued` announced. Without this the queued
            // entry stayed in "Running now" for ever: the dashboard showed
            // seven "Development · Queued" cards started hours apart, one per
            // scheduler tick since the vault was locked, none of which could
            // ever finish because none had started.
            // A locked machine is not a failing one.
            //
            // Every tick that finds a job due while the vault is locked emits
            // one of these, so a laptop closed overnight produced a row an
            // hour — eight identical "Missed scheduled run" entries crowding
            // the real backups out of the recent list, and a notification for
            // each. Nothing changed on that machine while it was off, and the
            // run is re-queued the moment it unlocks, so the honest record is
            // *one* line saying backups are not running, not one per tick.
            let first_time =
                reason != SkipReason::VaultLocked || runtime.note_blocked_by_lock(job_id);
            if let Some(run_id) = run_id {
                if let Some(mut run) = runtime.clear_active(&run_id) {
                    // Still recorded, because "it did not run and I do not
                    // know why" is the failure that makes people stop trusting
                    // a backup tool — but once.
                    if first_time {
                        run.status = RunStatus::Skipped;
                        run.finished_at = Some(chrono::Utc::now());
                        // Carried on the run, so a list can say why without
                        // the reader going to the event log. A skipped run has
                        // no destinations, so every list showed "0 of 0
                        // succeeded" — true, useless, and easy to read as a
                        // run that reached nothing.
                        run.skipped_because = Some(reason.describe().to_string());
                        runtime.persisted.lock().await.record(run);
                        super::save_state(runtime).await;
                    }
                }
            }
            // The scheduler drains blocked runs rather than queueing them, so
            // the daemon has to remember this one itself if the vault is the
            // reason. See `Runtime::blocked_by_lock`.
            if reason == SkipReason::VaultLocked && first_time {
                // Once per locked stretch, not once per tick. The tray icon
                // and the locked screen already say the vault is shut; a
                // notification repeating it hourly is how people learn to
                // dismiss this program's notifications without reading them.
                notify(
                    runtime,
                    Notification::new(
                        NotificationKind::ServiceError,
                        "Backups are not running",
                        format!(
                            "\"{job_name}\" was due and superbackup is locked. Unlock it and                              anything missed runs straight away."
                        ),
                    )
                    .with_job(job_id),
                )
                .await;
            }
            // Everything else is activity-log material; the scheduler already
            // emits an `EngineEvent::Log` for it, so nothing is added here.
            runtime.publish_status().await;
        }

        EngineEvent::NextRunChanged { .. } => {
            runtime.publish_status().await;
        }

        EngineEvent::Log(event) => {
            // The engine's own "finished" line stops here.
            //
            // The runner logs `job.finished` and *then* sends `RunFinished`,
            // and this pump used to pass the first straight to every client
            // before it had so much as looked at the second. For that moment —
            // two adjacent sends apart, which is nothing at all until the
            // thread doing the sending is descheduled between them — the
            // daemon had announced that a run was over while its own `status`
            // still listed it under `active_runs`. A client that reacted to
            // the announcement by asking was told the backup was still
            // running. The end-to-end test does exactly that, and it is the
            // assertion 0.11.1's release run failed on: hold the two sends
            // 50 ms apart and it fails every time, the same way.
            //
            // It was also the same fact twice: every run put two
            // `job.finished` lines in the activity log, this terse one and the
            // fuller one `finish` writes, and the window refetched its history
            // for each.
            //
            // Nothing is lost by dropping it. `finish` says everything it said
            // and more, and says it when it has become true.
            if event.kind == JOB_FINISHED {
                return;
            }
            runtime.record_event(*event);
        }
    }
}

/// The activity line and the notification a finished run deserves.
///
/// Called through [`retire`], never directly: a run's ending can reach the
/// daemon twice after a lag, and it is announced once.
async fn finish(runtime: &Arc<Runtime>, run: &JobRun) {
    let failed: Vec<&superbackup_core::state::DestinationRun> =
        run.destinations.iter().filter(|d| d.status == RunStatus::Failed).collect();
    let succeeded = run.destinations.len() - failed.len();

    let severity = match run.status {
        RunStatus::Failed => Severity::Error,
        RunStatus::SucceededWithWarnings | RunStatus::Cancelled => Severity::Warning,
        _ => Severity::Info,
    };
    let uploaded: u64 = run.destinations.iter().map(|d| d.progress.bytes_uploaded).sum();
    let files: u64 = run.destinations.iter().map(|d| d.progress.files_processed).max().unwrap_or(0);
    let message = match run.status {
        RunStatus::Succeeded => format!(
            "\"{}\" finished: {files} files, {} uploaded{}.",
            run.job_name,
            bytes(uploaded),
            duration_suffix(run)
        ),
        RunStatus::SucceededWithWarnings => format!(
            "\"{}\" finished with warnings: {files} files, {} uploaded.",
            run.job_name,
            bytes(uploaded)
        ),
        RunStatus::Cancelled => format!("\"{}\" was stopped.", run.job_name),
        RunStatus::Failed => match failed.first().and_then(|d| d.error.as_ref()) {
            Some(error) => format!("\"{}\" failed: {}", run.job_name, error.message),
            None => format!("\"{}\" failed.", run.job_name),
        },
        _ => format!("\"{}\" ended as {}.", run.job_name, run.status.title()),
    };

    // Settled first, announced second.
    //
    // The run itself is already in `PersistedState` — the engine records it as
    // it finishes (`engine::runner`), against the same shared state this
    // daemon holds. What was missing is getting it to disk: `save_state` ran
    // only at shutdown, so a crash, a power cut or a kill lost every run since
    // the daemon started, and `state.json` sat with an empty history while the
    // daemon had a full one in memory.
    //
    // Both of these used to come *after* the line below was published, and the
    // window answers that line by refetching its destinations. Its request and
    // this function's disk write then raced — one round trip against a file
    // being written — and a request that won was answered with a destination
    // that had just taken a backup and did not yet say so: no
    // `last_verified_at`, and so still "has not been verified" on screen until
    // something else refetched it. The line now means what a reader takes it
    // to mean.
    super::save_state(runtime).await;
    mark_destinations_verified(runtime, run).await;

    runtime.record_event(
        Event::new(severity, JOB_FINISHED, message)
            .with_job(run.job_id)
            .with_run(run.run_id)
            .with_field("status", run.status.title())
            .with_field("seconds", run.duration_seconds().unwrap_or_default()),
    );

    // Recovery is news even when success notifications are off, so the dedupe
    // history for this job is cleared on any success — see `UX_SPEC.md` §15.3.
    if matches!(run.status, RunStatus::Succeeded | RunStatus::SucceededWithWarnings) {
        runtime.notifier.subject_recovered(&run.job_id);
    }

    let notification = match run.status {
        RunStatus::Failed => {
            let error = failed.first().and_then(|d| d.error.as_ref());
            let mut n = Notification::new(
                NotificationKind::Failure,
                format!("Backup failed: {}", run.job_name),
                error
                    .map(|e| truncate(&e.message, 120))
                    .unwrap_or_else(|| "The backup did not complete.".into()),
            )
            .with_job(run.job_id);
            if let Some(code) = error.map(|e| e.code) {
                n = n.with_error_code(code);
            }
            Some(n)
        }
        // "Succeeded to 2 of 3 destinations" is a failure the user must see
        // even though the run as a whole is recorded as a success.
        RunStatus::SucceededWithWarnings if !failed.is_empty() => Some(
            Notification::new(
                NotificationKind::Failure,
                format!("Backup finished with problems: {}", run.job_name),
                format!(
                    "Succeeded to {succeeded} of {} destinations. {} failed.",
                    run.destinations.len(),
                    failed
                        .iter()
                        .map(|d| d.destination_name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )
            .with_job(run.job_id),
        ),
        RunStatus::Succeeded | RunStatus::SucceededWithWarnings => Some(
            Notification::new(
                NotificationKind::Success,
                format!("Backup finished: {}", run.job_name),
                format!("{files} files · {} uploaded{}", bytes(uploaded), duration_suffix(run)),
            )
            .with_job(run.job_id),
        ),
        // Stopped, skipped and queued are deliberately silent: the user asked
        // for it, or policy did, and both belong in Activity.
        _ => None,
    };
    if let Some(notification) = notification {
        notify(runtime, notification).await;
    }
}

/// A destination that a backup just wrote to is reachable, and saying so is the
/// point of `last_verified_at`.
///
/// It was only ever set by an explicit `dest.test`, so a destination could take
/// a successful 14 GB backup and still report "This destination has not been
/// verified" — advising the user to go and check something the run had just
/// proved. A completed write is strictly stronger evidence than a probe.
async fn mark_destinations_verified(runtime: &Arc<Runtime>, run: &JobRun) {
    let verified: Vec<uuid::Uuid> = run
        .destinations
        .iter()
        .filter(|d| matches!(d.status, RunStatus::Succeeded | RunStatus::SucceededWithWarnings))
        .map(|d| d.destination_id)
        .collect();
    if verified.is_empty() {
        return;
    }
    let now = chrono::Utc::now();
    let mut store = runtime.store.lock().await;
    let mut config = store.config().clone();
    let mut touched = false;
    for destination in &mut config.destinations {
        if verified.contains(&destination.id) {
            destination.last_verified_at = Some(now);
            touched = true;
        }
    }
    if !touched {
        return;
    }
    if let Err(e) = store.set_config(config) {
        // Not worth failing the run over: the backup succeeded either way and
        // the only cost is a stale "never verified" badge.
        tracing::warn!(error = %e, "could not record that these destinations were written to");
    }
}

/// Show a notification, honouring the start-up grace period.
pub(crate) async fn notify(runtime: &Arc<Runtime>, notification: Notification) {
    if runtime.uptime_seconds() < NOTIFICATION_GRACE_SECONDS {
        tracing::debug!(
            title = %notification.title,
            "notification suppressed during the start-up grace period"
        );
        return;
    }
    let outcome = runtime.notifier.notify(&notification);
    if let NotifyOutcome::Deduped { seconds_remaining } = outcome {
        tracing::debug!(seconds_remaining, "notification deduplicated");
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    // By characters, not bytes: slicing a multi-byte codepoint would panic,
    // and this text comes from kopia.
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn bytes(n: u64) -> String {
    bytesize_like(n)
}

/// Human byte sizes without pulling a formatting crate into this crate.
fn bytesize_like(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn duration_suffix(run: &JobRun) -> String {
    match run.duration_seconds() {
        Some(secs) if secs >= 60 => format!(" in {}m {}s", secs / 60, secs % 60),
        Some(secs) => format!(" in {secs}s"),
        None => String::new(),
    }
}

// ---------------------------------------------------------------------------
// The event log
// ---------------------------------------------------------------------------

/// Rotate `events.ndjson` once it passes this size.
const EVENT_LOG_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Spawn the writer for `events.ndjson` and register its sender.
///
/// Behind a channel rather than written inline because [`Runtime::record_event`]
/// is called from the engine's hot path and from IPC handlers, and neither may
/// be made to wait on a disk write. A dropped line under extreme pressure is
/// acceptable; a stalled backup is not.
/// Raise notifications that were held while somebody was busy.
///
/// A failure at the start of a three-hour game is a failure nobody would ever
/// be told about if it were simply dropped, and "your backups stopped a week
/// ago" is the one sentence this application exists to say. So it is kept and
/// raised when the game ends.
///
/// Every thirty seconds. The check is one cheap platform query that returns
/// immediately when the queue is empty, which it is essentially always, and
/// half a minute is well under the threshold at which somebody finishing a
/// game would notice a delay.
pub fn spawn_held_notifications(runtime: Arc<Runtime>) -> tokio::task::JoinHandle<()> {
    const EVERY: std::time::Duration = std::time::Duration::from_secs(30);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(EVERY);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            runtime.notifier.release_held();
        }
    })
}

pub fn spawn_event_log(runtime: Arc<Runtime>) -> tokio::task::JoinHandle<()> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Event>();
    runtime.set_event_log(tx);
    let path = runtime.paths.event_log();
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            let path = path.clone();
            let written = tokio::task::spawn_blocking(move || append(&path, &event)).await;
            if let Ok(Err(e)) = written {
                tracing::debug!(error = %e, "could not append to the event log");
            }
        }
    })
}

fn append(path: &std::path::Path, event: &Event) -> std::io::Result<()> {
    use std::io::Write;
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() > EVENT_LOG_MAX_BYTES {
            // One generation only. The activity log is a convenience; the
            // durable record is `state.json`, which is bounded by its own
            // history cap.
            let _ = std::fs::rename(path, path.with_extension("ndjson.1"));
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut line = serde_json::to_vec(event)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    line.push(b'\n');
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(&line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_sizes_read_like_a_file_manager() {
        assert_eq!(bytesize_like(512), "512 B");
        assert_eq!(bytesize_like(1024), "1.0 KB");
        assert_eq!(bytesize_like(1024 * 1024 * 3 / 2), "1.5 MB");
    }

    #[test]
    fn truncation_never_splits_a_codepoint() {
        let text = "é".repeat(200);
        let out = truncate(&text, 10);
        assert_eq!(out.chars().count(), 10);
        assert!(out.ends_with('…'));
        assert_eq!(truncate("short", 10), "short");
    }

    #[test]
    fn the_event_log_rotates_once_it_is_too_big() {
        let dir = std::env::temp_dir().join(format!("sb-eventlog-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("events.ndjson");
        std::fs::write(&path, vec![b'x'; (EVENT_LOG_MAX_BYTES + 1) as usize]).expect("seed");
        append(&path, &Event::info("test", "hello")).expect("append");
        assert!(path.with_extension("ndjson.1").exists(), "the old log must be kept");
        let fresh = std::fs::read_to_string(&path).expect("read");
        assert!(fresh.contains("hello"));
        assert!(fresh.len() < 1024, "the new log starts empty");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
