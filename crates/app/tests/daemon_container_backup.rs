//! A containers backup and a WSL backup, through a real daemon over a real
//! socket — against a pretend engine, a pretend machine and a pretend kopia.
//!
//! Nothing in this file talks to a real Docker engine, runs `wsl.exe`, or
//! runs a real kopia. The engine is [`FakeDocker`], in this process; the
//! machine is [`FakeHost`], whose "export" writes a small file; and kopia is
//! the scripted stand-in every daemon test uses, which records the argument
//! lists it was started with.
//!
//! What is asserted is the path a person or a tool takes from a terminal:
//! create the job, ask what it would stop, run it, and read what happened —
//! and what an owner depends on underneath that:
//!
//! * asking for a plan changes nothing on the engine;
//! * a run stops exactly what the plan said, starts it again, and the
//!   activity log says a *backup* stopped it;
//! * the staged folder is at the same path every run and kopia is told to
//!   store it with the splitter that deduplicates archives;
//! * **nothing an engine keeps secret is in a reply, an event, the daemon's
//!   log, or — once the run is over — anywhere under the daemon's home**;
//! * a container a crashed run left stopped is found at start, started, and
//!   the run it belonged to is in the history as one that did not finish.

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

#[path = "../src/build.rs"]
mod build;
#[path = "../src/daemon/mod.rs"]
mod daemon;
#[path = "../src/tray/mod.rs"]
mod tray;

#[path = "../../core/tests/kopia_support/mod.rs"]
mod kopia_support;

#[path = "../../core/tests/containers_support/mod.rs"]
mod containers_support;

mod daemon_support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use containers_support::*;
use daemon_support::*;
use superbackup_core::containers::journal::{self, Entry, EntryKind, Journal};
use superbackup_core::containers::wsl::RegisteredDistro;
use superbackup_core::ipc::protocol::{CheckStatus, Reply, Request};
use superbackup_core::ipc::{Client, SecretString};
use superbackup_core::model::{
    ContainerSettings, ContainerSource, EngineRef, Job, JobContent, Selector, WhenRunning,
    WslSource,
};
use superbackup_core::paths::Paths;
use superbackup_core::state::{JobRun, RunStatus};
use superbackup_core::ErrorCode;
use uuid::Uuid;

macro_rules! expect {
    ($variant:path, $reply:expr) => {
        match $reply {
            $variant(inner) => inner,
            other => panic!("expected {}, got {other:?}", stringify!($variant)),
        }
    };
}

/// A containers job over the fake engine's compose project.
fn shop_job(engine: &FakeDocker, destinations: Vec<Uuid>) -> Job {
    let mut source = ContainerSource::with_defaults(
        EngineRef { endpoint: engine.url(), context: Some("fake".into()), label: "fake".into() },
        &ContainerSettings::default(),
    );
    source.select = vec![Selector::ComposeProject("shop".into())];
    let mut job = job("shop containers", PathBuf::new(), destinations);
    job.sources.clear();
    job.content = JobContent::Containers;
    job.containers = Some(source);
    job
}

fn ubuntu_job(destinations: Vec<Uuid>) -> Job {
    let mut job = job("ubuntu, whole", PathBuf::new(), destinations);
    job.sources.clear();
    job.content = JobContent::Wsl;
    job.wsl = Some(WslSource::with_defaults("Ubuntu", &ContainerSettings::default()));
    job
}

/// Unlock, make the repository, and have the pretend kopia answer like one
/// that took a snapshot.
async fn ready(harness: &Harness, client: &Client, destination: Uuid) {
    let manifest = harness.root.join("manifest.json");
    std::fs::write(&manifest, manifest_json(4, 50_000_000)).expect("write the manifest");
    harness.script(&[("mode", "snapshot"), ("stdout_file", &manifest.display().to_string())]);
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");
    harness
        .call(
            client,
            Request::DestinationRepoCreate {
                destination: destination.to_string(),
                encryption: None,
            },
        )
        .await;
}

/// Start a job and wait for its run to be in the history.
async fn run_to_the_end(harness: &Harness, client: &Client, job: &str) -> JobRun {
    let started = expect!(
        Reply::Started,
        harness.call(client, Request::JobRun { job: job.into(), dry_run: false }).await
    );
    let mut found = None;
    for _ in 0..300 {
        let history = expect!(
            Reply::Runs,
            harness.call(client, Request::JobHistory { job: Some(job.into()), limit: 10 }).await
        );
        if let Some(run) = history.runs.into_iter().find(|r| r.run_id == started.run_id) {
            if run.status.is_terminal() {
                found = Some(run);
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    found.unwrap_or_else(|| panic!("the run of {job} never reached the history"))
}

/// Everything readable under `folder`, appended to `into`.
fn read_folder(folder: &Path, into: &mut String) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            read_folder(&path, into);
        } else if let Ok(bytes) = std::fs::read(&path) {
            into.push_str(&String::from_utf8_lossy(&bytes));
            into.push('\n');
        }
    }
}

/// The run made its backup, and the only thing it had to say was what the
/// pretend kopia always says about a file it could not read.
fn assert_made(run: &JobRun) {
    assert!(
        matches!(run.status, RunStatus::Succeeded | RunStatus::SucceededWithWarnings),
        "{:#?}",
        run.destinations
    );
    for destination in &run.destinations {
        assert!(destination.snapshot_id.is_some(), "no snapshot was made: {destination:#?}");
        for warning in &destination.warnings {
            assert!(warning.contains("Ignored error when processing"), "{warning}");
        }
    }
}

fn no_secret(what: &str, text: &str) {
    assert!(!text.contains(ENGINE_SECRET), "{what} carries something the engine keeps secret");
}

// ---------------------------------------------------------------------------
// Create, plan, run, read
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_containers_job_is_created_planned_run_and_recorded() {
    if !kopia_available() {
        eprintln!("SKIPPED: rustc is unavailable, so the fake kopia could not be built");
        return;
    }
    let engine = FakeDocker::start().await;
    let host = FakeHost::with_engine(&engine);
    let mut destination_id = None;
    let mut harness = Harness::start("ct-backup", |config, home| {
        let destination = repository("local disk", home.join("repo"));
        destination_id = Some(destination.id);
        config.destinations.push(destination);
    })
    .await;
    harness.runtime.containers.install_host(host.clone());
    let client = harness.client().await;
    let destination_id = destination_id.expect("a destination");
    ready(&harness, &client, destination_id).await;

    // ---- create -------------------------------------------------------
    let created = expect!(
        Reply::Job,
        harness
            .call(
                &client,
                Request::JobCreate { job: Box::new(shop_job(&engine, vec![destination_id])) }
            )
            .await
    );
    let job_id = created.job.id;
    assert_eq!(created.job.content, JobContent::Containers);
    assert!(created.job.sources.is_empty());
    let read_back = expect!(
        Reply::Job,
        harness.call(&client, Request::JobGet { job: "shop containers".into() }).await
    );
    assert_eq!(read_back.job.containers, created.job.containers, "the selection was stored");

    // ---- plan: says what would stop, and stops nothing -------------------
    let reply = harness
        .call(
            &client,
            Request::ContainersBackupPlan { job: Some("shop containers".into()), source: None },
        )
        .await;
    no_secret("the plan", &format!("{reply:?}"));
    let plan = expect!(Reply::ContainerBackupPlan, reply);
    assert_eq!(plan.engine, engine.url());
    assert_eq!(plan.containers.len(), 1);
    assert_eq!(plan.containers[0].name, "shop-db-1");
    assert_eq!(plan.containers[0].action, "stop");
    assert_eq!(plan.containers[0].order, Some(1));
    assert_eq!(plan.containers[0].stop_timeout_secs, Some(45), "the container's own timeout");
    assert_eq!(plan.volumes.len(), 1);
    assert_eq!(plan.volumes[0].name, "shop_db");
    assert_eq!(plan.volumes[0].bytes, Some(50_331_648));
    assert!(plan.images.iter().all(|i| !i.archived), "a new job records the image's name only");
    let kinds: Vec<&str> = plan.steps.iter().map(|s| s.kind.as_str()).collect();
    let at = |kind: &str| kinds.iter().position(|k| *k == kind).unwrap_or_else(|| panic!("{kind}"));
    assert!(at("stop") < at("copy_volume") && at("copy_volume") < at("start"), "{kinds:?}");
    assert_eq!(kinds.last(), Some(&"manifest"));
    assert!(plan.downtime_low_secs > 0 && plan.downtime_high_secs >= 45, "{plan:?}");
    assert!(plan.downtime_low_secs <= plan.downtime_high_secs);
    assert!(plan.staging_bytes > 50_331_648);
    assert!(plan.refusal.is_none(), "{:?}", plan.refusal);
    assert!(
        plan.staging_dir.ends_with(&format!("containers-{}", job_id.simple())),
        "{}",
        plan.staging_dir
    );
    assert_eq!(engine.changes(), Vec::<String>::new(), "asking for a plan changed the engine");

    // A selection that is not stored plans the same way.
    let unsaved = expect!(
        Reply::ContainerBackupPlan,
        harness
            .call(
                &client,
                Request::ContainersBackupPlan {
                    job: None,
                    source: Some(Box::new(created.job.containers.clone().expect("a selection"))),
                },
            )
            .await
    );
    assert_eq!(unsaved.containers, plan.containers);
    assert_eq!(engine.changes(), Vec::<String>::new());

    // ---- a rehearsal is refused, and says where the plan is --------------
    let refused = client
        .request(Request::JobRun { job: "shop containers".into(), dry_run: true })
        .await
        .expect_err("a containers backup must not be rehearsed");
    assert_eq!(refused.code(), ErrorCode::Validation);
    assert!(refused.to_string().contains("containers plan"), "{refused}");
    assert_eq!(engine.changes(), Vec::<String>::new(), "a refused rehearsal changed the engine");

    // ---- run ---------------------------------------------------------------
    let run = run_to_the_end(&harness, &client, "shop containers").await;
    assert_made(&run);
    assert_eq!(run.job_id, job_id);
    no_secret("the run", &format!("{run:?}"));

    // What was done to the engine: the database, and a helper of our own.
    let changes = engine.changes();
    assert_eq!(changes.len(), 5, "{changes:#?}");
    assert!(changes[0].starts_with("POST /images/create?fromSrc=-"), "{changes:#?}");
    assert_eq!(changes[1], format!("POST /containers/{DB_ID}/stop?t=45"));
    assert!(changes[2].starts_with("POST /containers/create?name=superbackup-helper-"));
    assert!(changes[3].starts_with(&format!("DELETE /containers/{MADE_PREFIX}")), "{changes:#?}");
    assert_eq!(changes[4], format!("POST /containers/{DB_ID}/start"));
    assert!(engine.container("shop-db-1").expect("the database").running);
    assert!(
        !engine.asked().iter().any(|(_, target)| target.contains("fromImage")),
        "something was pulled from a registry"
    );

    // What kopia was asked: the splitter for archives, on a folder that is
    // the same every run.
    let staged =
        harness.paths.data_dir.join("staging").join(format!("containers-{}", job_id.simple()));
    let staged_text = staged.display().to_string();
    let invocations = harness.invocations();
    let policy = invocations
        .iter()
        .find(|args| args.iter().any(|a| a == "--splitter=DYNAMIC-128K-BUZHASH"))
        .unwrap_or_else(|| panic!("no splitter policy was set: {invocations:#?}"));
    assert!(policy.contains(&"policy".to_string()) && policy.contains(&"set".to_string()));
    assert!(policy.contains(&staged_text), "{policy:?}");
    assert!(policy.contains(&"--compression=none".to_string()), "{policy:?}");
    let snapshot = invocations
        .iter()
        .find(|args| args.contains(&"snapshot".to_string()) && args.contains(&"create".to_string()))
        .expect("a snapshot");
    assert!(snapshot.contains(&staged_text), "{snapshot:?}");
    let joined = snapshot.join(" ");
    assert!(joined.contains("1 container (shop), 1 volume"), "{joined}");
    assert!(joined.contains("superbackup-kind:containers"), "{joined}");
    no_secret("kopia's command lines", &format!("{invocations:?}"));
    let set = invocations.iter().position(|args| args == policy).expect("the policy");
    let made = invocations.iter().position(|args| args == snapshot).expect("the snapshot");
    assert!(set < made, "the policy was set after the snapshot it was for");

    // The staging folder is gone once the run is over.
    assert!(!staged.exists(), "the staged payload was left behind");

    // ---- a second run goes to the same folder ---------------------------
    let again = run_to_the_end(&harness, &client, "shop containers").await;
    assert_made(&again);
    let snapshots = snapshots_made(&harness);
    assert_eq!(snapshots.len(), 2);
    assert!(snapshots.iter().all(|args| args.contains(&staged_text)), "the source moved");

    // ---- what was written down -------------------------------------------
    harness.shutdown().await.expect("a clean shutdown");
    let mut written = String::new();
    for folder in [&harness.paths.data_dir, &harness.paths.log_dir, &harness.paths.config_dir] {
        read_folder(folder, &mut written);
    }
    no_secret("a file under the daemon's home", &written);
    assert!(written.contains("containers.stopped_for_backup"), "the stop was not recorded");
    assert!(written.contains("was stopped by the backup shop containers"));
    assert!(written.contains("containers.resumed"));
    assert!(written.contains("\"after_backup\""));
    assert!(
        !written.contains("\"containers.stopped\""),
        "a backup's stop was recorded as if a person had clicked Stop"
    );
    assert!(written.contains("job.phase"));
}

/// The pretend kopia's invocations that made a snapshot.
fn snapshots_made(harness: &Harness) -> Vec<Vec<String>> {
    harness
        .invocations()
        .into_iter()
        .filter(|args| {
            args.contains(&"snapshot".to_string()) && args.contains(&"create".to_string())
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Refusals and skips
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_mirror_is_refused_when_the_job_is_saved() {
    let engine = FakeDocker::start().await;
    let host = FakeHost::with_engine(&engine);
    let mut mirror_id = None;
    let harness = Harness::start("ct-mirror", |config, home| {
        let destination = mirror("usb stick", home.join("mirror"));
        mirror_id = Some(destination.id);
        config.destinations.push(destination);
    })
    .await;
    harness.runtime.containers.install_host(host.clone());
    let client = harness.client().await;
    let mirror_id = mirror_id.expect("a mirror");
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");

    for job in [shop_job(&engine, vec![mirror_id]), ubuntu_job(vec![mirror_id])] {
        let refused = client
            .request(Request::JobCreate { job: Box::new(job) })
            .await
            .expect_err("a plain folder copy must be refused");
        let message = refused.to_string();
        assert!(message.contains("usb stick"), "{message}");
        assert!(message.contains("is a plain folder copy"), "{message}");
        assert!(message.contains("repository destination"), "{message}");
    }
    let jobs = expect!(
        Reply::Jobs,
        harness.call(&client, Request::JobList { include_disabled: true }).await
    );
    assert!(jobs.jobs.is_empty(), "a refused job was stored");
    assert_eq!(engine.changes(), Vec::<String>::new());
}

/// Docker Desktop is closed. That is not a failure of the backup: the run is
/// skipped and says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_engine_that_is_not_running_skips_the_run_and_says_so() {
    if !kopia_available() {
        eprintln!("SKIPPED: rustc is unavailable, so the fake kopia could not be built");
        return;
    }
    let engine = FakeDocker::start().await;
    let host = FakeHost::with_engine(&engine);
    let mut destination_id = None;
    let job = shop_job(&engine, Vec::new());
    let harness = Harness::start("ct-skip", |config, home| {
        let destination = repository("local disk", home.join("repo"));
        destination_id = Some(destination.id);
        let mut job = job.clone();
        job.destination_ids = vec![destination.id];
        config.destinations.push(destination);
        config.jobs.push(job);
    })
    .await;
    harness.runtime.containers.install_host(host.clone());
    let client = harness.client().await;
    ready(&harness, &client, destination_id.expect("a destination")).await;

    engine.quit();
    let run = run_to_the_end(&harness, &client, "shop containers").await;
    assert_eq!(run.status, RunStatus::Skipped, "{run:#?}");
    let why = run.skipped_because.expect("a reason");
    assert!(why.contains("fake is not running"), "{why}");
    assert!(
        !harness
            .invocations()
            .iter()
            .any(|args| args.contains(&"create".to_string())
                && args.contains(&"snapshot".to_string())),
        "a skipped run made a snapshot"
    );

    // And a plan against it says the same, as an error, not as an empty plan.
    let refused = client
        .request(Request::ContainersBackupPlan {
            job: Some("shop containers".into()),
            source: None,
        })
        .await
        .expect_err("there is nothing to plan against");
    assert!(refused.to_string().contains("is not running"), "{refused}");
}

/// A plan names exactly one thing to plan, and only of its own kind.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_plan_is_asked_for_one_job_or_one_selection_of_the_right_kind() {
    let engine = FakeDocker::start().await;
    let host = FakeHost::with_engine(&engine).with_wsl();
    let harness = Harness::start("ct-plan-args", |config, home| {
        let destination = repository("local disk", home.join("repo"));
        config.jobs.push(job("docs", home.join("docs"), vec![destination.id]));
        config.destinations.push(destination);
    })
    .await;
    harness.runtime.containers.install_host(host.clone());
    let client = harness.client().await;

    let neither = client
        .request(Request::ContainersBackupPlan { job: None, source: None })
        .await
        .expect_err("nothing was named");
    assert_eq!(neither.code(), ErrorCode::Validation);
    let wrong_kind = client
        .request(Request::ContainersBackupPlan { job: Some("docs".into()), source: None })
        .await
        .expect_err("a files job has no containers plan");
    assert!(wrong_kind.to_string().contains("docs is a files backup"), "{wrong_kind}");
    let wrong_kind = client
        .request(Request::WslBackupPlan { job: Some("docs".into()), source: None })
        .await
        .expect_err("a files job has no WSL plan");
    assert!(wrong_kind.to_string().contains("not a WSL distribution backup"), "{wrong_kind}");

    // A selection that could not be saved is not planned either.
    let mut nothing = shop_job(&engine, Vec::new()).containers.expect("a selection");
    nothing.select.clear();
    let refused = client
        .request(Request::ContainersBackupPlan { job: None, source: Some(Box::new(nothing)) })
        .await
        .expect_err("nothing is selected");
    assert!(refused.to_string().contains("nothing is selected"), "{refused}");

    // The engine's own distribution is refused as a plan, with the reason.
    let engines_own = WslSource::with_defaults("docker-desktop", &ContainerSettings::default());
    let refused = client
        .request(Request::WslBackupPlan { job: None, source: Some(Box::new(engines_own)) })
        .await
        .expect_err("the engine's distribution is not exported");
    assert!(refused.to_string().contains("belongs to Docker Desktop"), "{refused}");
    assert_eq!(host.disruptive(), Vec::<Vec<String>>::new());
    assert_eq!(engine.changes(), Vec::<String>::new());
}

// ---------------------------------------------------------------------------
// What a crash left
// ---------------------------------------------------------------------------

/// The journal says a backup stopped the database and never said it started
/// it again: the process died in between. The daemon reads that when it
/// starts — before any client can ask it for anything — and, once it can
/// reach the engine, starts the container and writes the run into the
/// history as one that did not finish.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_a_crash_left_stopped_is_started_again_and_the_run_is_recorded() {
    let engine = FakeDocker::start().await;
    engine.state(|s| s.containers.iter_mut().find(|c| c.id == DB_ID).expect("db").running = false);
    let host = FakeHost::with_engine(&engine);
    let url = engine.url();
    let job = shop_job(&engine, Vec::new());
    let job_id = job.id;
    let run_id = Uuid::new_v4();

    let harness = Harness::start("ct-crash", |config, home| {
        let destination = repository("local disk", home.join("repo"));
        let mut job = job.clone();
        job.destination_ids = vec![destination.id];
        config.destinations.push(destination);
        config.jobs.push(job);

        // What the run that died had written.
        let paths = Paths::rooted_at(home, false);
        std::fs::create_dir_all(&paths.data_dir).expect("the data directory");
        let mut entry =
            Entry::new(EntryKind::Stopped, run_id.to_string(), url.clone(), DB_ID, "shop-db-1");
        entry.extra = BTreeMap::from([
            ("job_id".to_string(), serde_json::json!(job_id.to_string())),
            ("job".to_string(), serde_json::json!("shop containers")),
            ("trigger".to_string(), serde_json::json!("schedule")),
        ]);
        Journal::at(journal::default_path(&paths.data_dir)).record(entry).expect("the journal");
    })
    .await;

    // At start the test daemon is on a machine with no engine at all, so the
    // most it could do was say so. That it said so is the proof that it
    // looked before anything else ran.
    let at_start = harness.runtime.recent_events();
    let said = at_start
        .iter()
        .find(|e| e.kind == "containers.left_stopped")
        .unwrap_or_else(|| panic!("the daemon did not read the journal when it started"));
    assert!(said.message.contains("shop-db-1"), "{}", said.message);
    assert!(said.message.contains("shop containers"), "{}", said.message);
    assert_eq!(said.job_id, Some(job_id));
    assert!(!engine.container("shop-db-1").expect("db").running);

    // Now the engine is there.
    harness.runtime.containers.install_host(host.clone());
    let client = harness.client().await;
    let doctor =
        expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: false }).await);
    let check = doctor.checks.iter().find(|c| c.id == "containers.journal").expect("the check");
    assert_eq!(check.status, CheckStatus::Warn);
    assert!(check.fixable);
    assert!(check.detail.as_deref().unwrap_or_default().contains("shop-db-1"), "{check:?}");
    assert!(!engine.container("shop-db-1").expect("db").running, "doctor without --fix acted");

    let doctor = expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: true }).await);
    assert!(doctor.fixed.contains(&"containers.journal".to_string()), "{:?}", doctor.fixed);
    let check = doctor.checks.iter().find(|c| c.id == "containers.journal").expect("the check");
    assert_eq!(check.status, CheckStatus::Pass);
    assert!(engine.container("shop-db-1").expect("db").running, "the database is still down");
    assert_eq!(engine.changes(), vec![format!("POST /containers/{DB_ID}/start")]);

    // The run that died is in the history, failed, and says what happened.
    let history = expect!(
        Reply::Runs,
        harness
            .call(&client, Request::JobHistory { job: Some("shop containers".into()), limit: 10 })
            .await
    );
    assert_eq!(history.runs.len(), 1, "{:#?}", history.runs);
    let run = &history.runs[0];
    assert_eq!(run.run_id, run_id);
    assert_eq!(run.status, RunStatus::Failed);
    let error = run.destinations[0].error.as_ref().expect("an error");
    assert!(error.message.contains("while this backup was running"), "{}", error.message);
    assert!(error.message.contains("running again: shop-db-1"), "{}", error.message);

    let events = harness.runtime.recent_events();
    let resumed =
        events.iter().find(|e| e.kind == "containers.resumed").expect("the start was not recorded");
    assert_eq!(resumed.fields.get("reason"), Some(&serde_json::json!("recovered_on_start")));
    assert!(events.iter().any(|e| e.kind == "job.interrupted" && e.run_id == Some(run_id)));

    // Doing it again does nothing: nothing is owed.
    let before = engine.changes().len();
    assert_eq!(daemon::container_backup::recover_leftovers(&harness.runtime, false).await, 0);
    assert_eq!(engine.changes().len(), before);
    let history = expect!(
        Reply::Runs,
        harness
            .call(&client, Request::JobHistory { job: Some("shop containers".into()), limit: 10 })
            .await
    );
    assert_eq!(history.runs.len(), 1, "the run was recorded twice");
}

// ---------------------------------------------------------------------------
// WSL
// ---------------------------------------------------------------------------

/// The same path for a distribution. The machine is [`FakeHost`]: what is
/// shown is what the daemon asks `wsl.exe` for, never what `wsl.exe` does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wsl_job_is_planned_exported_through_the_seam_and_started_again() {
    if !kopia_available() {
        eprintln!("SKIPPED: rustc is unavailable, so the fake kopia could not be built");
        return;
    }
    let host = FakeHost::empty().with_wsl();
    host.set(|m| {
        m.registered = vec![RegisteredDistro {
            guid: "{00000000-0000-0000-0000-000000000001}".into(),
            name: "Ubuntu".into(),
            generation: Some(2),
            default_uid: Some(1000),
            is_default: true,
            ..RegisteredDistro::default()
        }];
        // Small enough to fit on whatever disk the tests run on.
        m.disk_size = Some(4 * 1024 * 1024);
    });
    let mut destination_id = None;
    let mut harness = Harness::start("wsl-backup", |config, home| {
        let destination = repository("local disk", home.join("repo"));
        destination_id = Some(destination.id);
        config.destinations.push(destination);
        // Keep the staged export, to see where it was put.
        config.settings.containers.delete_staging_after_run = false;
    })
    .await;
    harness.runtime.containers.install_host(host.clone());
    let client = harness.client().await;
    let destination_id = destination_id.expect("a destination");
    ready(&harness, &client, destination_id).await;

    let created = expect!(
        Reply::Job,
        harness
            .call(&client, Request::JobCreate { job: Box::new(ubuntu_job(vec![destination_id])) })
            .await
    );
    let job_id = created.job.id;

    // ---- plan ----------------------------------------------------------
    let plan = expect!(
        Reply::WslBackupPlan,
        harness
            .call(&client, Request::WslBackupPlan { job: Some("ubuntu".into()), source: None })
            .await
    );
    assert_eq!(plan.distro, "Ubuntu");
    assert_eq!(plan.state, "running");
    assert!(plan.would_stop && plan.starts_again);
    assert_eq!(plan.when_running, WhenRunning::WaitThenSkip);
    assert!(plan.scheduled.contains("waits up to 30 minutes"), "{}", plan.scheduled);
    assert!(plan.by_hand.contains("stops it and everything running in it"), "{}", plan.by_hand);
    assert_eq!(plan.disk_bytes, Some(4 * 1024 * 1024));
    assert!(plan.refusal.is_none(), "{:?}", plan.refusal);
    assert_eq!(host.disruptive(), Vec::<Vec<String>>::new(), "a plan exported something");

    // ---- run, by hand: it exports although the distribution is running ----
    let run = run_to_the_end(&harness, &client, "ubuntu").await;
    assert_made(&run);
    let asked = host.disruptive();
    assert_eq!(asked.len(), 2, "{asked:#?}");
    assert_eq!(asked[0][..2], ["--export".to_string(), "Ubuntu".to_string()]);
    assert_eq!(asked[1], ["--distribution", "Ubuntu", "--exec", "true"]);
    assert_eq!(host.state_of("Ubuntu").as_deref(), Some("Running"));

    let staged = harness.paths.data_dir.join("staging").join(format!("wsl-{}", job_id.simple()));
    assert!(
        PathBuf::from(&asked[0][2]).starts_with(&staged),
        "the export went to {} and not under {}",
        asked[0][2],
        staged.display()
    );
    assert!(staged.join("manifest.json").is_file(), "the setting to keep staged files was ignored");
    let invocations = harness.invocations();
    let staged_text = staged.display().to_string();
    assert!(invocations.iter().any(|args| args.contains(&staged_text)
        && args.iter().any(|a| a == "--splitter=DYNAMIC-128K-BUZHASH")));
    let snapshot = invocations
        .iter()
        .find(|args| args.contains(&"snapshot".to_string()) && args.contains(&"create".to_string()))
        .expect("a snapshot");
    let joined = snapshot.join(" ");
    assert!(joined.contains("WSL distribution Ubuntu"), "{joined}");
    assert!(joined.contains("superbackup-kind:wsl"), "{joined}");

    let events = harness.runtime.recent_events();
    let stopped = events.iter().find(|e| e.kind == "wsl.stopped_for_backup").expect("the stop");
    assert!(stopped.message.contains("Ubuntu was stopped by the backup ubuntu, whole"));
    assert_eq!(stopped.job_id, Some(job_id));
    assert!(events.iter().any(|e| e.kind == "wsl.resumed"));

    harness.shutdown().await.expect("a clean shutdown");
}

/// On a schedule, a job that skips leaves a running distribution alone. The
/// scheduler's trigger is what makes a run unattended; here it is given
/// directly, which is the one thing a client cannot do.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_scheduled_wsl_run_leaves_a_distribution_that_is_in_use_alone() {
    if !kopia_available() {
        eprintln!("SKIPPED: rustc is unavailable, so the fake kopia could not be built");
        return;
    }
    let host = FakeHost::empty().with_wsl();
    let mut ids = None;
    let harness = Harness::start("wsl-skip", |config, home| {
        let destination = repository("local disk", home.join("repo"));
        let mut job = ubuntu_job(vec![destination.id]);
        job.wsl.as_mut().expect("wsl").when_running = WhenRunning::Skip;
        ids = Some((destination.id, job.id));
        config.destinations.push(destination);
        config.jobs.push(job);
    })
    .await;
    harness.runtime.containers.install_host(host.clone());
    let client = harness.client().await;
    let (destination_id, job_id) = ids.expect("ids");
    ready(&harness, &client, destination_id).await;

    let scheduler = harness.runtime.require_scheduler().expect("a scheduler");
    let run_id = scheduler
        .run_now(job_id, superbackup_core::state::Trigger::Schedule)
        .await
        .expect("the run was accepted");
    let mut found = None;
    for _ in 0..200 {
        let history = expect!(
            Reply::Runs,
            harness
                .call(&client, Request::JobHistory { job: Some("ubuntu".into()), limit: 10 })
                .await
        );
        if let Some(run) = history.runs.into_iter().find(|r| r.run_id == run_id) {
            found = Some(run);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let run = found.expect("the run reached the history");
    assert_eq!(run.status, RunStatus::Skipped, "{run:#?}");
    assert!(run.skipped_because.unwrap_or_default().contains("Ubuntu is running"));
    assert_eq!(host.disruptive(), Vec::<Vec<String>>::new(), "a distribution in use was touched");
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

/// Settings › Containers & WSL live in the daemon's settings and travel with
/// `settings.get` and `settings.update`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_container_settings_are_read_and_written_with_the_rest() {
    let harness = Harness::start("ct-settings", |_config, _home| {}).await;
    let client = harness.client().await;
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");

    let mut settings =
        *expect!(Reply::Settings, harness.call(&client, Request::SettingsGet {}).await).settings;
    assert_eq!(settings.containers, ContainerSettings::default());

    settings.containers.stop_timeout_secs = 90;
    settings.containers.wsl_when_running = WhenRunning::Skip;
    settings.containers.staging_dir = Some(harness.root.join("elsewhere"));
    settings.containers.delete_staging_after_run = false;
    let stored = expect!(
        Reply::Settings,
        harness
            .call(&client, Request::SettingsUpdate { settings: Box::new(settings.clone()) })
            .await
    );
    assert_eq!(stored.settings.containers, settings.containers);
    let read =
        expect!(Reply::Settings, harness.call(&client, Request::SettingsGet {}).await).settings;
    assert_eq!(read.containers, settings.containers);

    // And refused when they make no sense, with the number in the message.
    settings.containers.stop_timeout_secs = 0;
    let refused = client
        .request(Request::SettingsUpdate { settings: Box::new(settings) })
        .await
        .expect_err("a container cannot be given no time to stop");
    assert!(refused.to_string().contains("between 1 and 3600 seconds"), "{refused}");
}
