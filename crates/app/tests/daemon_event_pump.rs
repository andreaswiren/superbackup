//! The event pump, fed by a scripted engine.
//!
//! Everything a client believes about a run — that it is queued, running,
//! finished — it believes because `daemon::events` turned an engine event into
//! a line on the IPC stream or an entry in the live-run map. Which order those
//! happen in, and what happens when the engine's lossy channel drops one, is
//! the whole subject of that module and cannot be tested by running a backup:
//! a real run goes through the interesting moments in microseconds, and gets
//! them in the wrong order only when a thread is descheduled at exactly the
//! wrong instruction.
//!
//! That is how these were found. Version 0.11.1's release run failed on
//! `a_job_runs_end_to_end_against_a_real_repository` with a run still listed
//! as active after the test had seen `job.finished` — on a loaded Linux runner,
//! once, on a commit whose ordinary CI run was green on all three platforms.
//! More than a thousand further runs on a developer's Windows machine, loaded
//! and pinned to one and two cores, did not reproduce it. Fifty milliseconds of
//! delay between two adjacent lines of the runner reproduced it every time.
//!
//! So here the engine is a `broadcast::Sender` the test holds, and each moment
//! lasts for as long as the test wants it to. The daemon around the pump is
//! the real one, started the way `daemon_end_to_end.rs` starts it, because what
//! is asserted is what its `Runtime`, its store and its state file say.

#![allow(dead_code)]

mod cli {
    pub mod exit {
        pub const OK: i32 = 0;
        pub const FAILED: i32 = 1;
        pub const USAGE: i32 = 2;
        pub const DAEMON_UNREACHABLE: i32 = 3;
        pub const LOCKED: i32 = 4;
        pub const CANCELLED: i32 = 5;
    }

    #[derive(Debug, Clone, Default)]
    pub struct GlobalArgs {
        pub json: bool,
        pub quiet: bool,
        pub verbose: u8,
        pub no_input: bool,
        pub home: Option<std::path::PathBuf>,
        pub service: bool,
        pub timeout: u64,
    }
}

// `daemon::handler` reports which build it is, so the module that
// answers that has to exist in this synthetic crate too.
#[path = "../src/build.rs"]
mod build;
#[path = "../src/daemon/mod.rs"]
mod daemon;
#[path = "../src/tray/mod.rs"]
mod tray;

#[path = "../../core/tests/kopia_support/mod.rs"]
mod kopia_support;

mod daemon_support;

use std::sync::Arc;
use std::time::Duration;

use daemon_support::*;
use superbackup_core::engine::{EngineEvent, SkipReason};
use superbackup_core::ipc::StreamItem;
use superbackup_core::state::{DestinationRun, Event, JobRun, Progress, RunStatus, Trigger};
use tokio::sync::broadcast;
use uuid::Uuid;

/// The kind `finish` writes and every client acts on.
const JOB_FINISHED: &str = "job.finished";

/// A daemon with one job and one folder-mirror destination, and its ids.
///
/// A mirror, because nothing here runs a backup and a repository would only
/// bring a passphrase along. Notifications are switched off outright: these
/// tests finish runs, a finished run is what a notification is for, and the
/// developer's own desktop is not this suite's to write on. (The daemon also
/// holds them back for its first thirty seconds, but a rule about real machine
/// state should not rest on a test being quick.)
async fn daemon_with_one_job(name: &str) -> (Harness, Uuid, Uuid) {
    let mut ids = None;
    let harness = Harness::start(name, |config, home| {
        let sources = seed_tree(home, 1);
        let destination = mirror("plain copy", home.join("mirror"));
        let backup = job("dev code", sources, vec![destination.id]);
        ids = Some((backup.id, destination.id));
        config.destinations.push(destination);
        config.jobs.push(backup);
        config.settings.notifications.enabled = false;
    })
    .await;
    let (job_id, destination_id) = ids.expect("the fixture recorded its ids");
    (harness, job_id, destination_id)
}

/// A second engine for the daemon's pump to listen to: the sender is the
/// scripted engine, and the pump on the other end is the production one.
///
/// This is the arrangement `daemon::dryrun` uses for a rehearsal — its own
/// channel, pumped into the same `Runtime` — so nothing about it is special to
/// the tests.
fn scripted_engine(harness: &Harness, capacity: usize) -> broadcast::Sender<EngineEvent> {
    let (engine, receiver) = broadcast::channel(capacity);
    daemon::events::pump_engine_events(Arc::clone(&harness.runtime), receiver);
    engine
}

/// The run as the runner announces it when it starts.
fn started(job_id: Uuid, destination_id: Uuid) -> JobRun {
    JobRun {
        skipped_because: None,
        run_id: Uuid::new_v4(),
        job_id,
        job_name: "dev code".into(),
        trigger: Trigger::Manual,
        status: RunStatus::Running,
        started_at: chrono::Utc::now(),
        finished_at: None,
        destinations: vec![DestinationRun {
            destination_id,
            destination_name: "plain copy".into(),
            status: RunStatus::Running,
            started_at: Some(chrono::Utc::now()),
            finished_at: None,
            progress: Progress::default(),
            snapshot_id: None,
            error: None,
            warnings: Vec::new(),
            notes: Vec::new(),
            replicated_from: None,
            skipped_reason: None,
        }],
    }
}

/// The same run as the runner hands it over when it ends.
fn succeeded(run: &JobRun) -> JobRun {
    let mut run = run.clone();
    run.status = RunStatus::Succeeded;
    run.finished_at = Some(chrono::Utc::now());
    for destination in &mut run.destinations {
        destination.status = RunStatus::Succeeded;
        destination.finished_at = run.finished_at;
    }
    run
}

/// What `engine::Runner::execute` does as a run ends, up to and including its
/// own activity line — and not the `RunFinished` that follows it.
///
/// The order is the runner's: the run goes into the shared history first, then
/// the line is logged. Stopping here is the moment between the runner's two
/// adjacent `send` calls, held open.
async fn engine_records_and_logs(
    harness: &Harness,
    engine: &broadcast::Sender<EngineEvent>,
    run: &JobRun,
) {
    harness.runtime.persisted.lock().await.record(run.clone());
    let line = Event::info(JOB_FINISHED, format!("{} succeeded", run.job_name))
        .with_job(run.job_id)
        .with_run(run.run_id);
    engine.send(EngineEvent::Log(Box::new(line))).expect("the pump is listening");
}

/// Send a line only this test would send, and return its kind.
///
/// The pump handles events in order, so by the time this line comes out of the
/// IPC stream everything sent before it has been dealt with. That turns "the
/// pump has had long enough" from a sleep into a fact.
fn mark(engine: &broadcast::Sender<EngineEvent>) -> String {
    let kind = format!("test.marker.{}", Uuid::new_v4().simple());
    engine
        .send(EngineEvent::Log(Box::new(Event::info(kind.clone(), "a marker"))))
        .expect("the pump is listening");
    kind
}

/// The daemon's IPC stream, as a client would read it.
struct Watching {
    stream: broadcast::Receiver<StreamItem>,
    /// How many times the daemon has said its pump fell behind.
    ///
    /// Counted so that the lag tests can prove they lagged. A test that sends a
    /// burst and then finds everything in order has shown nothing if the burst
    /// happened to be delivered one event at a time.
    lags: usize,
}

impl Watching {
    fn the(harness: &Harness) -> Watching {
        Watching { stream: harness.runtime.subscribe_stream(&[]), lags: 0 }
    }
}

/// The next activity line on the IPC stream that is about this test: the
/// `marker`, or a `job.finished` for `run_id`.
///
/// The daemon under test is a whole daemon and says other things on the same
/// stream — status snapshots, its own start-up lines — which are skipped.
async fn next_line(watching: &mut Watching, run_id: Uuid, marker: &str) -> Event {
    let wait = async {
        loop {
            match watching.stream.recv().await {
                Ok(StreamItem::Event { event })
                    if event.kind == marker
                        || (event.kind == JOB_FINISHED && event.run_id == Some(run_id)) =>
                {
                    return *event;
                }
                Ok(StreamItem::Lagged { .. }) => watching.lags += 1,
                Ok(_) => {}
                Err(e) => panic!("the daemon's IPC stream ended: {e}"),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(20), wait)
        .await
        .unwrap_or_else(|_| panic!("neither `{marker}` nor a `job.finished` arrived in 20 seconds"))
}

/// How many times the daemon has said that `run_id` finished.
fn times_announced(harness: &Harness, run_id: Uuid) -> usize {
    harness
        .runtime
        .recent_events()
        .iter()
        .filter(|e| e.kind == JOB_FINISHED && e.run_id == Some(run_id))
        .count()
}

fn is_live(harness: &Harness, run_id: Uuid) -> bool {
    harness.runtime.active_runs().iter().any(|r| r.run_id == run_id)
}

/// Enough events, sent without a pause, to push everything before them out of
/// a channel of `LAG_CAPACITY`.
///
/// `NextRunChanged`, because the pump answers it by publishing a status
/// snapshot and touching nothing else: it fills the channel without adding
/// lines to the activity ring these tests count in.
fn flood(engine: &broadcast::Sender<EngineEvent>) {
    for _ in 0..LAG_CAPACITY * 2 {
        engine
            .send(EngineEvent::NextRunChanged { job_id: Uuid::new_v4(), next_run: None })
            .expect("the pump is listening");
    }
}

/// Small enough that a test can overflow it by hand.
const LAG_CAPACITY: usize = 4;

/// `job.finished` is published once, and only when it has become true.
///
/// The runner logs its own `job.finished` line and then sends `RunFinished`.
/// The pump used to forward the first to every client before it had looked at
/// the second, so between the two the daemon had told its clients the run was
/// over while `status` still listed it as active. That is the release failure:
/// the end-to-end test saw `job.finished`, asked for `status`, and was told a
/// backup was running.
///
/// It then published a second `job.finished` of its own, before saving the
/// history and before marking the destinations verified — and the window
/// answers that line by refetching exactly those.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_run_is_announced_as_finished_once_and_only_when_it_is_true() {
    let (mut harness, job_id, destination_id) = daemon_with_one_job("pump-order").await;
    let engine = scripted_engine(&harness, 64);
    let mut stream = Watching::the(&harness);

    let run = started(job_id, destination_id);
    engine.send(EngineEvent::RunStarted { run: run.clone() }).expect("the pump is listening");
    assert!(
        wait_for(Duration::from_secs(10), || is_live(&harness, run.run_id)).await,
        "a started run must be listed as running"
    );

    // ---- the gap: the engine has logged the line and not yet sent the event
    let done = succeeded(&run);
    engine_records_and_logs(&harness, &engine, &done).await;
    let marker = mark(&engine);
    let line = next_line(&mut stream, run.run_id, &marker).await;
    assert_eq!(
        line.kind, marker,
        "the daemon announced `job.finished` ({:?}) while the run was still in its own list of \
         active runs; a client that asks `status` on hearing it is told the backup is running",
        line.message
    );
    assert!(is_live(&harness, run.run_id), "nothing has retired the run yet");

    // ---- the event arrives -------------------------------------------
    engine.send(EngineEvent::RunFinished { run: done.clone() }).expect("the pump is listening");
    let marker = mark(&engine);
    let line = next_line(&mut stream, run.run_id, &marker).await;
    assert_eq!(line.kind, JOB_FINISHED, "a finished run must be announced");

    // Everything below is read at the instant the line arrives, with no
    // waiting, because a client acts on it at that instant.
    assert!(
        harness.runtime.active_runs().is_empty(),
        "`job.finished` was published before the run left the live list"
    );
    let on_disk = std::fs::read_to_string(harness.paths.state_file()).unwrap_or_default();
    assert!(
        on_disk.contains(&run.run_id.to_string()),
        "`job.finished` was published before the run history reached the disk"
    );
    let verified = {
        let store = harness.runtime.store.lock().await;
        store.config().destination(&destination_id).and_then(|d| d.last_verified_at)
    };
    assert!(
        verified.is_some(),
        "`job.finished` was published before the destination was marked verified, so a window \
         that refetches its destinations on hearing it goes on saying \"not verified\""
    );

    // ---- and it is said once -----------------------------------------
    let line = next_line(&mut stream, run.run_id, &marker).await;
    assert_eq!(line.kind, marker, "the same run was announced as finished a second time");
    assert_eq!(times_announced(&harness, run.run_id), 1);
    assert_eq!(stream.lags, 0, "none of this needed the pump to fall behind");

    drop(engine);
    harness.shutdown().await.expect("clean shutdown");
}

/// A run whose ending the pump never saw is still retired, and still announced.
///
/// The engine's channel drops the oldest events when a subscriber falls behind,
/// and `RunFinished` is the only thing that takes a run out of the daemon's
/// live list. Lose one and the run stays there until the daemon restarts: a
/// card under "Running now" for a backup that ended hours ago, a vault that
/// will not auto-lock and a shutdown that waits for nothing, since both ask the
/// same list.
///
/// The single-threaded runtime is what makes the lag exact rather than likely.
/// The pump is a task on this runtime, so it cannot receive anything between
/// two sends that have no `await` between them.
#[tokio::test]
async fn a_lagging_pump_does_not_leave_finished_runs_running() {
    let (mut harness, job_id, destination_id) = daemon_with_one_job("pump-lag").await;
    let engine = scripted_engine(&harness, LAG_CAPACITY);
    let mut stream = Watching::the(&harness);

    // ---- the ending is among the events that were dropped ------------
    let lost = started(job_id, destination_id);
    engine.send(EngineEvent::RunStarted { run: lost.clone() }).expect("the pump is listening");
    assert!(wait_for(Duration::from_secs(10), || is_live(&harness, lost.run_id)).await);

    let done = succeeded(&lost);
    harness.runtime.persisted.lock().await.record(done.clone());
    engine.send(EngineEvent::RunFinished { run: done }).expect("the pump is listening");
    flood(&engine);
    let marker = mark(&engine);

    let line = next_line(&mut stream, lost.run_id, &marker).await;
    assert_eq!(
        line.kind, JOB_FINISHED,
        "a run that ended while the pump was behind must still get its activity line: the one \
         that went unannounced may be the one that failed"
    );
    assert!(
        !is_live(&harness, lost.run_id),
        "the run's ending was dropped by a lagging pump and it is still listed as running"
    );
    assert_eq!(next_line(&mut stream, lost.run_id, &marker).await.kind, marker);
    assert_eq!(stream.lags, 1, "the burst was meant to outrun the pump, and did not");

    // ---- the ending survives the lag and arrives after it ------------
    //
    // Lag drops the oldest events, so the `RunFinished` may equally be one of
    // those still in the channel. The run is then retired twice over — once
    // from the history, once by its own event — and must be announced once.
    let late = started(job_id, destination_id);
    engine.send(EngineEvent::RunStarted { run: late.clone() }).expect("the pump is listening");
    assert!(wait_for(Duration::from_secs(10), || is_live(&harness, late.run_id)).await);

    let done = succeeded(&late);
    harness.runtime.persisted.lock().await.record(done.clone());
    flood(&engine);
    engine.send(EngineEvent::RunFinished { run: done }).expect("the pump is listening");
    let marker = mark(&engine);

    assert_eq!(next_line(&mut stream, late.run_id, &marker).await.kind, JOB_FINISHED);
    assert_eq!(
        next_line(&mut stream, late.run_id, &marker).await.kind,
        marker,
        "a run retired after a lag was announced again when its own event arrived"
    );
    assert_eq!(times_announced(&harness, late.run_id), 1);
    assert!(!is_live(&harness, late.run_id));
    assert_eq!(stream.lags, 2, "the burst was meant to outrun the pump, and did not");

    // ---- a queued run whose skip was dropped --------------------------
    //
    // Not in any history, because it never ran. The scheduler is the only
    // thing that knows it is gone, and this one has never heard of it.
    let queued = Uuid::new_v4();
    engine
        .send(EngineEvent::RunQueued { run_id: queued, job_id, job_name: "dev code".into() })
        .expect("the pump is listening");
    assert!(wait_for(Duration::from_secs(10), || is_live(&harness, queued)).await);

    engine
        .send(EngineEvent::RunSkipped {
            run_id: Some(queued),
            job_id,
            job_name: "dev code".into(),
            reason: SkipReason::GloballyPaused,
        })
        .expect("the pump is listening");
    flood(&engine);
    let marker = mark(&engine);
    assert_eq!(next_line(&mut stream, queued, &marker).await.kind, marker);
    assert_eq!(stream.lags, 3, "the burst was meant to outrun the pump, and did not");
    assert!(
        !is_live(&harness, queued),
        "a queued run whose skip was dropped is still listed, and nothing will ever start it"
    );

    // ---- and a run that is simply still going is left alone ----------
    let running = started(job_id, destination_id);
    engine.send(EngineEvent::RunStarted { run: running.clone() }).expect("the pump is listening");
    assert!(wait_for(Duration::from_secs(10), || is_live(&harness, running.run_id)).await);
    flood(&engine);
    let marker = mark(&engine);
    assert_eq!(next_line(&mut stream, running.run_id, &marker).await.kind, marker);
    assert_eq!(stream.lags, 4, "the burst was meant to outrun the pump, and did not");
    assert!(
        is_live(&harness, running.run_id),
        "resynchronising after a lag retired a backup that is still running"
    );

    // Let it end. A run left in the live list is exactly what shutdown waits
    // for, and it would wait out its whole grace period for this one.
    let done = succeeded(&running);
    harness.runtime.persisted.lock().await.record(done.clone());
    engine.send(EngineEvent::RunFinished { run: done }).expect("the pump is listening");
    assert!(wait_for(Duration::from_secs(10), || !is_live(&harness, running.run_id)).await);

    drop(engine);
    harness.shutdown().await.expect("clean shutdown");
}

/// The machine manifest (`_superbackup/` at a destination) is left when a
/// destination starts, by a task of its own. Whether the run is a rehearsal
/// must be settled before that task exists.
///
/// `a_dry_run_reports_without_writing` failed on a Linux runner with "a dry
/// run created the mirror folder: [\"_superbackup\"]", once, on a commit that
/// had not touched the daemon. The task used to ask whether the run was a
/// rehearsal when it got its turn, and took "no such run" to mean a real
/// backup; a short dry run had ended by then. Here the moments are held apart:
/// a destination starts for a run the pump has never been told of, which is
/// exactly what the task used to find.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_run_the_pump_does_not_know_leaves_nothing_at_its_destination() {
    let (harness, job_id, destination_id) = daemon_with_one_job("pump-manifest").await;
    let engine = scripted_engine(&harness, 64);
    let manifest = harness.root.join("mirror").join("_superbackup");
    let written = |within: Duration| {
        let manifest = manifest.clone();
        async move {
            let until = tokio::time::Instant::now() + within;
            while tokio::time::Instant::now() < until {
                if manifest.exists() {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            manifest.exists()
        }
    };

    // Never announced: no `RunStarted`, so nothing says what kind of run.
    let unknown = Uuid::new_v4();
    engine
        .send(EngineEvent::DestinationStarted { run_id: unknown, job_id, destination_id })
        .expect("the pump is listening");
    assert!(!written(Duration::from_millis(700)).await, "an unknown run wrote the manifest");

    // A rehearsal, announced as one.
    let mut rehearsal = started(job_id, destination_id);
    rehearsal.trigger = Trigger::Preview;
    engine.send(EngineEvent::RunStarted { run: rehearsal.clone() }).expect("sent");
    engine
        .send(EngineEvent::DestinationStarted { run_id: rehearsal.run_id, job_id, destination_id })
        .expect("sent");
    assert!(!written(Duration::from_millis(700)).await, "a rehearsal wrote the manifest");

    // And a real run does leave it: the two above were not quiet for some
    // other reason.
    let real = started(job_id, destination_id);
    engine.send(EngineEvent::RunStarted { run: real.clone() }).expect("sent");
    engine
        .send(EngineEvent::DestinationStarted { run_id: real.run_id, job_id, destination_id })
        .expect("sent");
    assert!(written(Duration::from_secs(10)).await, "a real run left no manifest");
}
