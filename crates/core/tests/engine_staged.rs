//! What the runner does around a payload whose preparation interrupts things:
//! a containers or WSL job.
//!
//! The provider here is a stand-in that only records and obeys; the real one
//! is tested against a pretend engine in `containers_backup.rs`. What is
//! pinned here is the runner's half of the contract:
//!
//! * the `before` hook runs ahead of the preparation, and a hook that fails
//!   with "abort" set means the provider is never asked to stop anything;
//! * "there is nothing to back up this time" is a skipped run with a reason,
//!   not a failure and not a success;
//! * a run stopped while it was preparing is cancelled — or failed, when what
//!   stopped it was the job's own time limit;
//! * a rehearsal is refused before the provider is asked for anything;
//! * what the provider says about the snapshot — how to chunk it, what to
//!   call it — reaches the executor, and what went wrong while preparing is a
//!   warning on the run;
//! * and a folder mirror is never handed such a payload, whatever the
//!   configuration was made to say.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use superbackup_core::engine::clock::BoxFuture;
use superbackup_core::engine::testing::{test_job, test_mirror, test_repository, MockExecutor};
use superbackup_core::engine::{
    CancelReason, CancelToken, ContentProvider, EngineEvent, RetryPolicy, RunRequest, Runner,
    SnapshotLabel, SourceProfile, StageRequest, Staged, StagedContent, StagedJob, Staging,
    TestClock,
};
use superbackup_core::error::{Error, Result};
use superbackup_core::model::{Destination, Job, JobContent, Settings, Source};
use superbackup_core::state::{Event, PersistedState, Progress, RunStatus, Trigger};
use uuid::Uuid;

/// What the stand-in provider is told to do when asked.
#[derive(Debug, Clone)]
enum Script {
    Ready {
        warnings: Vec<String>,
    },
    Skip(&'static str),
    Fail(&'static str),
    /// Wait for the run's cancel token, then fail the way a real provider
    /// does once it has put everything back.
    WaitForCancel,
}

#[derive(Debug)]
struct Provider {
    home: PathBuf,
    script: Mutex<Script>,
    asked: AtomicUsize,
    last_trigger: Mutex<Option<Trigger>>,
}

impl ContentProvider for Provider {
    fn stage<'a>(&'a self, _: JobContent, _: Uuid) -> BoxFuture<'a, Result<StagedContent>> {
        Box::pin(async { Err(Error::Internal("the runner must call stage_job".into())) })
    }

    fn stage_job<'a>(&'a self, request: StageRequest) -> BoxFuture<'a, Result<Staged>> {
        Box::pin(async move {
            self.asked.fetch_add(1, Ordering::SeqCst);
            *self.last_trigger.lock().expect("lock") = Some(request.trigger);
            let script = self.script.lock().expect("lock").clone();
            match script {
                Script::Skip(reason) => Ok(Staged::Skip(reason.to_string())),
                Script::Fail(reason) => Err(Error::Config(reason.to_string())),
                Script::WaitForCancel => {
                    request.report.log(
                        Event::info("job.phase", "Stopping shop-db-1")
                            .with_job(request.job.id)
                            .with_run(request.run_id),
                    );
                    request.cancel.cancelled().await;
                    Err(Error::JobCancelled("the backup was stopped".into()))
                }
                Script::Ready { warnings } => {
                    request.report.progress(Progress {
                        bytes_processed: 4096,
                        current_path: Some("Copying volume shop_db".into()),
                        ..Progress::default()
                    });
                    // A stable folder for the job, as the real provider uses:
                    // the same path every run is what gives the repository a
                    // history to deduplicate against.
                    let dir = self.home.join(format!("containers-{}", request.job.id.simple()));
                    let staging = Staging::create(dir)?;
                    std::fs::write(staging.dir().join("manifest.json"), b"{}").expect("write");
                    Ok(Staged::Ready(Box::new(StagedJob {
                        content: StagedContent {
                            sources: vec![Source::new(staging.dir().to_path_buf())],
                            notes: vec!["manifest.json".into()],
                            staging,
                        },
                        warnings,
                        label: SnapshotLabel {
                            profile: SourceProfile::Archives,
                            description: Some("2 containers, 1 volume".into()),
                            tags: vec![("superbackup-kind".into(), "containers".into())],
                        },
                    })))
                }
            }
        })
    }
}

struct Harness {
    runner: Runner,
    executor: Arc<MockExecutor>,
    provider: Arc<Provider>,
    events: tokio::sync::broadcast::Receiver<EngineEvent>,
    home: PathBuf,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn harness(script: Script) -> Harness {
    let home = std::env::temp_dir().join(format!("sb-staged-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&home).expect("create");
    let provider = Arc::new(Provider {
        home: home.clone(),
        script: Mutex::new(script),
        asked: AtomicUsize::new(0),
        last_trigger: Mutex::new(None),
    });
    let executor = Arc::new(MockExecutor::new());
    let (events, receiver) = tokio::sync::broadcast::channel::<EngineEvent>(
        superbackup_core::engine::EVENT_CHANNEL_CAPACITY,
    );
    let runner = Runner::new(
        executor.clone(),
        Arc::new(TestClock::at("2025-01-08T12:00:00Z")),
        Arc::new(chrono::Utc),
        events,
        Arc::new(tokio::sync::Mutex::new(PersistedState::default())),
    )
    .with_retry_policy(RetryPolicy::none())
    .with_content_provider(provider.clone());
    Harness { runner, executor, provider, events: receiver, home }
}

fn containers_job(destinations: &[Destination]) -> Job {
    let mut job = test_job("shop-containers");
    job.content = JobContent::Containers;
    job.sources = Vec::new();
    job.destination_ids = destinations.iter().map(|d| d.id).collect();
    job
}

fn request(job: Job, destinations: Vec<Destination>) -> RunRequest {
    RunRequest {
        dry_run: false,
        run_id: Uuid::new_v4(),
        job: Arc::new(job),
        destinations: destinations.into_iter().map(Arc::new).collect(),
        settings: Arc::new(Settings::default()),
        trigger: Trigger::Schedule,
        cancel: CancelToken::new(),
    }
}

/// Every activity line the run produced, by kind.
fn log_kinds(events: &mut tokio::sync::broadcast::Receiver<EngineEvent>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let EngineEvent::Log(event) = event {
            out.push((event.kind.clone(), event.message.clone()));
        }
    }
    out
}

#[tokio::test]
async fn the_payload_reaches_the_executor_with_its_label_and_from_a_stable_folder() {
    let mut h = harness(Script::Ready { warnings: Vec::new() });
    let destinations = vec![test_repository("offsite", "/repos/offsite")];
    let job = containers_job(&destinations);
    let job_id = job.id;

    let first = h.runner.execute(request(job.clone(), destinations.clone())).await;
    assert_eq!(first.status, RunStatus::Succeeded, "{first:?}");
    let second = h.runner.execute(request(job, destinations)).await;
    assert_eq!(second.status, RunStatus::Succeeded, "{second:?}");

    let calls = h.executor.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[0].sources, calls[1].sources,
        "two runs of one job must be one source to the repository, or it keeps no history"
    );
    assert!(calls[0].sources[0].ends_with(format!("containers-{}", job_id.simple())));
    assert_eq!(calls[0].label.profile, SourceProfile::Archives);
    assert_eq!(calls[0].label.description.as_deref(), Some("2 containers, 1 volume"));
    assert_eq!(calls[0].label.tags, vec![("superbackup-kind".to_string(), "containers".into())]);
    assert_eq!(*h.provider.last_trigger.lock().expect("lock"), Some(Trigger::Schedule));

    assert!(!calls[0].sources[0].exists(), "the staging folder outlived the run");
    let kinds = log_kinds(&mut h.events);
    assert!(kinds.iter().any(|(kind, _)| kind == "job.staged"), "{kinds:?}");
}

#[tokio::test]
async fn what_went_wrong_while_preparing_is_a_warning_on_the_run() {
    let h = harness(Script::Ready {
        warnings: vec!["The volume shop_cache no longer exists and was not backed up.".into()],
    });
    let destinations = vec![test_repository("offsite", "/repos/offsite")];
    let run = h.runner.execute(request(containers_job(&destinations), destinations)).await;
    assert_eq!(run.status, RunStatus::SucceededWithWarnings, "{run:?}");
}

/// Nothing to back up this time is not a fault. The history says why.
#[tokio::test]
async fn nothing_to_back_up_is_a_skipped_run_with_its_reason() {
    let mut h = harness(Script::Skip("The engine Docker Desktop is not running."));
    let destinations = vec![test_repository("offsite", "/repos/offsite")];
    let mut job = containers_job(&destinations);
    // A hook that cannot succeed anywhere. If "it broke" were what the run
    // concluded, this would run and be recorded.
    job.hooks.after_failure = Some("sb-no-such-command-for-tests".into());
    let run = h.runner.execute(request(job, destinations)).await;

    assert_eq!(run.status, RunStatus::Skipped, "{run:?}");
    assert_eq!(run.skipped_because.as_deref(), Some("The engine Docker Desktop is not running."));
    assert!(run.destinations.iter().all(|d| d.status == RunStatus::Skipped && d.error.is_none()));
    assert!(h.executor.calls().is_empty(), "a skipped run wrote something");

    let kinds = log_kinds(&mut h.events);
    assert!(kinds.iter().any(|(kind, _)| kind == "job.skipped"), "{kinds:?}");
    assert!(!kinds.iter().any(|(kind, _)| kind == "job.hook"), "a skip ran a hook: {kinds:?}");
}

/// The refusal is the message, not a detail behind "could not be prepared".
#[tokio::test]
async fn a_refusal_is_reported_in_its_own_words() {
    let reason = "shop_uploads is also used by cdn-1, which this backup does not include";
    let h = harness(Script::Fail(reason));
    let destinations = vec![test_repository("offsite", "/repos/offsite")];
    let run = h.runner.execute(request(containers_job(&destinations), destinations)).await;

    assert_eq!(run.status, RunStatus::Failed);
    let error = run.destinations[0].error.as_ref().expect("an error");
    assert!(error.message.contains(reason), "{error:?}");
    assert!(h.executor.calls().is_empty());
}

/// A hook that fails with "abort" set must mean nothing was stopped: the
/// provider is not asked at all.
#[tokio::test]
async fn a_failed_before_hook_leaves_everything_alone() {
    let h = harness(Script::Ready { warnings: Vec::new() });
    let destinations = vec![test_repository("offsite", "/repos/offsite")];
    let mut job = containers_job(&destinations);
    job.hooks.before = Some("sb-no-such-command-for-tests".into());
    job.hooks.abort_on_before_failure = true;
    let run = h.runner.execute(request(job, destinations)).await;

    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    assert_eq!(h.provider.asked.load(Ordering::SeqCst), 0, "the provider was asked to prepare");
    assert!(h.executor.calls().is_empty());
}

#[tokio::test]
async fn a_run_stopped_while_preparing_is_cancelled_and_writes_nothing() {
    let h = harness(Script::WaitForCancel);
    let destinations = vec![test_repository("offsite", "/repos/offsite")];
    let request = request(containers_job(&destinations), destinations);
    let cancel = request.cancel.clone();
    let stopper = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        cancel.cancel(CancelReason::Requested);
    });
    let run = h.runner.execute(request).await;
    stopper.await.expect("join");

    assert_eq!(run.status, RunStatus::Cancelled, "{run:?}");
    assert!(run.destinations.iter().all(|d| d.status == RunStatus::Cancelled));
    assert!(h.executor.calls().is_empty());
}

/// The job's time limit is a cancellation underneath, and a failure to the
/// person reading the history.
#[tokio::test]
async fn a_time_limit_reached_while_preparing_is_a_failure_that_says_so() {
    let h = harness(Script::WaitForCancel);
    let destinations = vec![test_repository("offsite", "/repos/offsite")];
    let mut job = containers_job(&destinations);
    job.timeout_minutes = Some(5);
    let request = request(job, destinations);
    let cancel = request.cancel.clone();
    let stopper = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        cancel.cancel(CancelReason::Timeout);
    });
    let run = h.runner.execute(request).await;
    stopper.await.expect("join");

    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    let error = run.destinations[0].error.as_ref().expect("an error");
    assert!(error.message.contains("time limit"), "{error:?}");
}

/// There is no rehearsing a stop.
#[tokio::test]
async fn a_rehearsal_is_refused_before_anything_is_asked_of_the_provider() {
    for content in [JobContent::Containers, JobContent::Wsl] {
        let h = harness(Script::Ready { warnings: Vec::new() });
        let destinations = vec![test_repository("offsite", "/repos/offsite")];
        let mut job = containers_job(&destinations);
        job.content = content;
        let mut request = request(job, destinations);
        request.dry_run = true;
        request.trigger = Trigger::Preview;
        let run = h.runner.execute(request).await;

        assert_eq!(run.status, RunStatus::Failed);
        assert_eq!(h.provider.asked.load(Ordering::SeqCst), 0);
        let error = run.destinations[0].error.as_ref().expect("an error");
        assert!(error.message.contains("cannot be rehearsed"), "{error:?}");
        assert!(error.message.contains("plan"), "{error:?}");
    }
}

/// The configuration refuses this pairing. The runner refuses it again, so a
/// configuration that was made to say otherwise still cannot put a container's
/// environment into a plain folder.
#[tokio::test]
async fn a_folder_mirror_is_never_handed_the_payload() {
    let h = harness(Script::Ready { warnings: Vec::new() });
    let mirror = test_mirror("plain", h.home.join("mirror"));
    let mirror_dir = h.home.join("mirror");
    let destinations = vec![mirror];
    let run = h.runner.execute(request(containers_job(&destinations), destinations)).await;

    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    let error = run.destinations[0].error.as_ref().expect("an error");
    assert!(error.message.contains("never written unencrypted"), "{error:?}");
    let copied = std::fs::read_dir(&mirror_dir).map(|d| d.count()).unwrap_or(0);
    assert_eq!(copied, 0, "something was copied to the mirror");
}
