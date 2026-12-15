//! Restoring a containers backup and a WSL backup, through a real daemon
//! over a real socket — against a pretend engine, a pretend machine and a
//! pretend kopia.
//!
//! Nothing in this file talks to a real Docker engine, runs `wsl.exe`, or
//! runs a real kopia. The engine is [`FakeDocker`], in this process. The
//! machine is [`FakeHost`]: an "import" copies a file and remembers a name,
//! and what is shown is what the daemon asks `wsl.exe` for, never what
//! `wsl.exe` does. kopia is the scripted stand-in every daemon test uses,
//! taught to keep the one folder it was last told to back up and to hand
//! parts of it back, so that what is restored here is what the daemon's own
//! backup staged a moment before.
//!
//! What is asserted is what an owner depends on:
//!
//! * asking for a plan changes nothing, on the engine or the machine;
//! * a restore beside what is there stops nothing and removes nothing;
//! * something existing is removed only when the request chose to replace
//!   **and** repeated back what the plan said would go;
//! * **nothing an engine keeps secret is in a reply, an event, the daemon's
//!   log, or — once the restore is over — anywhere under the daemon's
//!   home**, although the snapshot it reads holds all of it;
//! * a restore that is stopped while it is still fetching has touched
//!   nothing;
//! * what a killed restore made is said when the daemon starts, and
//!   `doctor --fix` removes only what the engine confirms is that restore's.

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
use superbackup_core::containers::journal::{self, Entry, Journal, MadeKind};
use superbackup_core::containers::restore::{
    ContainerRestoreOptions, RestoreChoice, RestorePlanReply,
};
use superbackup_core::containers::wsl::RegisteredDistro;
use superbackup_core::containers::wsl_restore::{WslRestoreChoice, WslRestoreOptions};
use superbackup_core::ipc::protocol::{CheckStatus, Reply, Request};
use superbackup_core::ipc::{Client, SecretString};
use superbackup_core::model::{
    ContainerSettings, ContainerSource, EngineRef, Job, JobContent, Selector, WslSource,
};
use superbackup_core::paths::Paths;
use superbackup_core::state::{Event, JobRun, RunStatus};
use superbackup_core::ErrorCode;
use uuid::Uuid;

/// The label a restore puts on what it makes.
const LABEL: &str = "com.superbackup.restore";

macro_rules! expect {
    ($variant:path, $reply:expr) => {
        match $reply {
            $variant(inner) => inner,
            other => panic!("expected {}, got {other:?}", stringify!($variant)),
        }
    };
}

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

/// What the database's volume holds.
fn volume_files() -> Vec<u8> {
    tar_of(&[("PG_VERSION", b"16\n"), ("base/1/1259", b"rows of the shop database")])
}

fn no_secret(what: &str, text: &str) {
    assert!(!text.contains(ENGINE_SECRET), "{what} carries something the engine keeps secret");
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

/// A daemon, a job, and one backup of it that the pretend kopia kept.
struct Rig {
    harness: Harness,
    client: Client,
    job_id: Uuid,
    destination_id: Uuid,
    /// The folder the pretend kopia keeps its one snapshot in. Outside the
    /// daemon's own folders: it is the repository, not the daemon's.
    kept: PathBuf,
}

impl Rig {
    /// Start a daemon with `job` stored, run the job once, and have the
    /// pretend kopia answer from then on as a repository holding that run.
    async fn backed_up(
        name: &str,
        job: Job,
        kind: &str,
        install: impl FnOnce(&Harness),
        configure: impl FnOnce(&mut superbackup_core::model::Config, &Path),
    ) -> Rig {
        let mut destination_id = None;
        let job_id = job.id;
        let job_name = job.name.clone();
        let harness = Harness::start(name, |config, home| {
            let destination = repository("local disk", home.join("repo"));
            destination_id = Some(destination.id);
            let mut job = job;
            job.destination_ids = vec![destination.id];
            config.destinations.push(destination);
            config.jobs.push(job);
            configure(config, home);
        })
        .await;
        install(&harness);
        let client = harness.client().await;
        let destination_id = destination_id.expect("a destination");
        let kept = harness.root.join("what-kopia-kept");

        // The backup.
        let manifest = harness.root.join("manifest.json");
        std::fs::write(&manifest, manifest_json(4, 50_000_000)).expect("write the manifest");
        harness.script(&[
            ("mode", "snapshot"),
            ("stdout_file", &manifest.display().to_string()),
            ("store_to", &kept.display().to_string()),
        ]);
        client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");
        harness
            .call(
                &client,
                Request::DestinationRepoCreate {
                    destination: destination_id.to_string(),
                    encryption: None,
                },
            )
            .await;
        let run = run_to_the_end(&harness, &client, &job_name).await;
        assert!(
            matches!(run.status, RunStatus::Succeeded | RunStatus::SucceededWithWarnings),
            "the backup the restore is from did not finish: {:#?}",
            run.destinations
        );
        assert!(kept.join("manifest.json").is_file(), "the pretend kopia kept nothing");

        // From now on kopia is a repository that holds it.
        let rig = Rig { harness, client, job_id, destination_id, kept };
        rig.repository(kind, &[]);
        rig
    }

    /// Script the pretend kopia as a repository holding the kept snapshot.
    fn repository(&self, kind: &str, more: &[(&str, &str)]) {
        let listing = self.harness.root.join("snapshots.json");
        let tags = if kind.is_empty() {
            format!(r#"{{"tag:superbackup-job":"{}"}}"#, self.job_id)
        } else {
            format!(
                r#"{{"tag:superbackup-job":"{}","tag:superbackup-kind":"{kind}"}}"#,
                self.job_id
            )
        };
        std::fs::write(
            &listing,
            format!(
                r#"[{{"id":"{SNAPSHOT}","source":{{"host":"pc","userName":"me","path":"C:\\staging"}},
                   "description":"superbackup","startTime":"2026-12-01T02:00:00Z",
                   "endTime":"2026-12-01T02:01:00Z",
                   "stats":{{"totalSize":50000000,"fileCount":4,"errorCount":0,
                             "ignoredErrorCount":0,"dirCount":3,"cachedFiles":0,"nonCachedFiles":4}},
                   "rootEntry":{{"name":"staging","type":"d","obj":"kdeadbeef"}},
                   "tags":{tags}}}]"#
            ),
        )
        .expect("write the listing");
        let listing = listing.display().to_string();
        let kept = self.kept.display().to_string();
        let mut entries = vec![
            ("mode", "ok"),
            ("stdout_file", listing.as_str()),
            ("restore_from", kept.as_str()),
        ];
        entries.extend_from_slice(more);
        self.harness.script(&entries);
    }

    async fn call(&self, request: Request) -> Reply {
        self.harness.call(&self.client, request).await
    }

    fn plan_request(&self, job: &str, options: ContainerRestoreOptions) -> Request {
        Request::ContainersRestorePlan {
            job: Some(job.into()),
            destination: None,
            snapshot: None,
            engine: None,
            only: None,
            options: Some(Box::new(options)),
        }
    }

    fn restore_request(
        &self,
        job: &str,
        options: ContainerRestoreOptions,
        replaces: Vec<String>,
    ) -> Request {
        Request::ContainersRestore {
            job: Some(job.into()),
            destination: None,
            snapshot: None,
            engine: None,
            only: None,
            options: Some(Box::new(options)),
            replaces: Some(replaces),
        }
    }

    /// Wait for the last event of a restore, and give every event of it.
    async fn ended(&self, run_id: Uuid) -> Vec<Event> {
        for _ in 0..600 {
            let events: Vec<Event> = self
                .harness
                .runtime
                .recent_events()
                .into_iter()
                .filter(|e| e.run_id == Some(run_id))
                .collect();
            if events.iter().any(|e| e.kind == "restore.finished" || e.kind == "restore.failed") {
                return events;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the restore {run_id} never ended: {:#?}", self.harness.runtime.recent_events());
    }

    /// Folders of restores under the staging folder: there should be none
    /// once nothing is running.
    fn restore_folders(&self) -> Vec<String> {
        let staging = self.harness.paths.data_dir.join("staging");
        std::fs::read_dir(staging)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|name| name.starts_with("restore"))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The recorded description of the one container the pretend kopia
    /// kept: the file a restore recreates the container from.
    fn description(&self) -> PathBuf {
        let folder = self.kept.join("containers");
        let mut found: Vec<PathBuf> = std::fs::read_dir(&folder)
            .unwrap_or_else(|e| panic!("{}: {e}", folder.display()))
            .flatten()
            .map(|entry| entry.path().join("inspect.json"))
            .filter(|path| path.is_file())
            .collect();
        assert_eq!(found.len(), 1, "one container was backed up: {found:?}");
        found.remove(0)
    }

    /// Change what the backup says of that container, as somebody who could
    /// write to the repository might.
    fn rewrite_description(&self, change: impl FnOnce(&mut serde_json::Value)) {
        let path = self.description();
        let mut document: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).expect("read the description"))
                .expect("the description is JSON");
        change(&mut document);
        std::fs::write(&path, serde_json::to_vec(&document).expect("serialise"))
            .expect("write the description");
    }

    /// The folder a replaced volume is copied to, and the files in it.
    fn kept_copies(&self) -> (PathBuf, Vec<String>) {
        let folder = self.harness.paths.data_dir.join("volumes-replaced");
        let mut names: Vec<String> = std::fs::read_dir(&folder)
            .map(|entries| {
                entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
            })
            .unwrap_or_default();
        names.sort();
        (folder, names)
    }

    /// How often kopia was asked for the descriptions of a backup's
    /// containers, on their own.
    fn descriptions_fetched(&self) -> usize {
        self.harness
            .invocations()
            .iter()
            .filter(|args| args.contains(&"restore".to_string()))
            .filter(|args| args.iter().any(|a| a == "kdeadbeef/containers"))
            .count()
    }

    /// Stop the daemon and read everything it wrote under its home.
    async fn written(&mut self) -> String {
        self.harness.shutdown().await.expect("a clean shutdown");
        let mut written = String::new();
        let paths = &self.harness.paths;
        for folder in [&paths.data_dir, &paths.log_dir, &paths.config_dir, &paths.cache_dir] {
            read_folder(folder, &mut written);
        }
        written
    }
}

const SNAPSHOT: &str = "k5ce0a1b2c3d4e5f60718293a4b5c6d7e";

async fn run_to_the_end(harness: &Harness, client: &Client, job: &str) -> JobRun {
    let started = expect!(
        Reply::Started,
        harness.call(client, Request::JobRun { job: job.into(), dry_run: false }).await
    );
    for _ in 0..300 {
        let history = expect!(
            Reply::Runs,
            harness.call(client, Request::JobHistory { job: Some(job.into()), limit: 10 }).await
        );
        if let Some(run) = history.runs.into_iter().find(|r| r.run_id == started.run_id) {
            if run.status.is_terminal() {
                return run;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the run of {job} never reached the history")
}

/// A machine with the shop on its engine, and one backup of the shop.
async fn shop(name: &str) -> (Rig, FakeDocker, std::sync::Arc<FakeHost>) {
    let engine = FakeDocker::start().await;
    engine.state(|s| {
        s.volume_data.insert("shop_db".into(), volume_files());
    });
    let host = FakeHost::with_engine(&engine);
    let installed = host.clone();
    let rig = Rig::backed_up(
        name,
        shop_job(&engine, Vec::new()),
        "containers",
        |harness| harness.runtime.containers.install_host(installed),
        |_, _| {},
    )
    .await;
    // The volume's own entry in the listing is its data, not a second
    // volume of that name.
    engine.state(|s| s.volume_data.clear());
    (rig, engine, host)
}

fn skip_without_kopia() -> bool {
    if kopia_available() {
        return false;
    }
    eprintln!("SKIPPED: rustc is unavailable, so the fake kopia could not be built");
    true
}

fn item<'a>(plan: &'a RestorePlanReply, sign: &str, kind: &str) -> Vec<&'a str> {
    plan.items
        .iter()
        .filter(|i| i.sign == sign && i.kind == kind)
        .map(|i| i.name.as_str())
        .collect()
}

// ---------------------------------------------------------------------------
// Plan, then restore beside what is there
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_containers_backup_is_planned_and_then_restored_beside_what_is_there() {
    if skip_without_kopia() {
        return;
    }
    let (mut rig, engine, _host) = shop("ct-restore").await;
    let before = engine.changes();

    // ---- the plan: says everything, changes nothing ----------------------
    let reply =
        rig.call(rig.plan_request("shop containers", ContainerRestoreOptions::default())).await;
    no_secret("the plan", &format!("{reply:?}"));
    let plan = expect!(Reply::ContainerRestorePlan, reply);
    assert_eq!(plan.choice, RestoreChoice::AsNew);
    assert_eq!(plan.snapshot, SNAPSHOT);
    assert!(plan.same_engine, "the engine the backup was taken on was not recognised");
    assert_eq!(item(&plan, "+", "container"), ["shop-db-1-restored"]);
    assert_eq!(item(&plan, "+", "volume"), ["shop_db-restored"]);
    assert!(item(&plan, "-", "container").is_empty() && item(&plan, "-", "volume").is_empty());
    assert!(plan.replaces.is_empty(), "{:?}", plan.replaces);
    assert!(plan.starts.is_empty(), "nothing is started unless asked");
    assert!(plan.refusal.is_none(), "{:?}", plan.refusal);
    assert!(plan.staging_bytes > 0 && plan.staging_free_bytes.is_some());
    let kinds: Vec<&str> = plan.steps.iter().map(|s| s.kind.as_str()).collect();
    assert_eq!(kinds.first(), Some(&"stage"), "{kinds:?}");
    assert!(kinds.contains(&"fill_volume") && kinds.contains(&"create_container"), "{kinds:?}");
    assert!(
        plan.checks.iter().any(|c| c.code == "name"
            && c.target == "shop-db-1-restored"
            && c.choices.iter().any(|choice| choice.option == "choice=replace")),
        "the name that is taken is not offered its choices: {:#?}",
        plan.checks
    );
    assert_eq!(engine.changes(), before, "asking for a plan changed the engine");
    assert_eq!(rig.restore_folders(), Vec::<String>::new(), "the plan left its copy of the index");

    // ---- the restore ---------------------------------------------------------
    let reply = rig
        .call(rig.restore_request("shop containers", ContainerRestoreOptions::default(), vec![]))
        .await;
    let started = expect!(Reply::Started, reply);
    let events = rig.ended(started.run_id).await;
    no_secret("the restore's events", &format!("{events:?}"));
    let last = events.iter().find(|e| e.kind.starts_with("restore.f")).expect("an end");
    assert_eq!(last.kind, "restore.finished", "{}", last.message);
    assert_eq!(last.job_id, Some(rig.job_id));
    assert!(events.iter().any(|e| e.kind == "restore.started"));
    let phases: Vec<&str> = events
        .iter()
        .filter(|e| e.kind == "restore.phase")
        .filter_map(|e| e.fields.get("phase").and_then(|p| p.as_str()))
        .collect();
    assert_eq!(phases.first(), Some(&"stage"), "{phases:?}");
    assert!(phases.contains(&"volumes") && phases.contains(&"containers"), "{phases:?}");
    let restored = events.iter().find(|e| e.kind == "containers.restored").expect("what was made");
    let made: Vec<(String, String)> = restored.fields["result"]["made"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| {
            (
                row["kind"].as_str().unwrap_or("").to_string(),
                row["name"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    assert!(made.contains(&("volume".into(), "shop_db-restored".into())), "{made:?}");
    assert!(made.contains(&("container".into(), "shop-db-1-restored".into())), "{made:?}");
    assert!(restored.message.contains("Nothing was started"), "{}", restored.message);

    // On the engine: a volume that carries this run's label and holds what
    // the backup held, and a container made from the record.
    let run = started.run_id.to_string();
    let labels =
        engine.state(|s| s.made_volumes.get("shop_db-restored").cloned()).expect("the volume");
    assert_eq!(labels.get(LABEL), Some(&run));
    let received =
        engine.state(|s| s.received.get("shop_db-restored").cloned()).expect("its files");
    assert_eq!(tar_files(&received), tar_files(&volume_files()));
    let created = engine.state(|s| s.created.clone());
    let new = created
        .iter()
        .find(|c| {
            c.pointer("/Labels/com.superbackup.restore").and_then(|v| v.as_str()) == Some(&run)
        })
        .unwrap_or_else(|| panic!("no container was created by the restore: {created:#?}"));
    assert!(
        format!("{new}").contains(ENGINE_SECRET),
        "the container was recreated without its environment, which is the point of the backup"
    );

    // And nothing that was there was touched.
    let after: Vec<String> = engine.changes()[before.len()..].to_vec();
    assert!(!after.is_empty());
    for change in &after {
        assert!(!change.contains(DB_ID), "the existing container was touched: {change}");
        assert!(!change.starts_with("DELETE /volumes"), "a volume was deleted: {change}");
        assert!(!change.contains("/start"), "something was started: {change}");
        assert!(!change.contains("fromImage"), "something was pulled: {change}");
    }
    assert!(engine.container("shop-db-1").expect("the database").running);
    assert_eq!(rig.restore_folders(), Vec::<String>::new(), "the fetched backup was left behind");
    assert!(
        Journal::at(journal::default_path(&rig.harness.paths.data_dir))
            .recover()
            .expect("journal")
            .is_empty(),
        "a restore that finished left a journal"
    );

    // kopia was asked for exactly the parts the plan needed, never for all.
    let fetched: Vec<String> = rig
        .harness
        .invocations()
        .iter()
        .filter(|args| args.contains(&"restore".to_string()))
        .filter_map(|args| args.iter().find(|a| a.starts_with("kdeadbeef")).cloned())
        .collect();
    assert!(fetched.iter().all(|source| source.starts_with("kdeadbeef/")), "{fetched:?}");
    assert!(fetched.iter().any(|source| source.ends_with("/manifest.json")));
    assert!(fetched.iter().any(|source| source.starts_with("kdeadbeef/volumes/")));
    no_secret("kopia's command lines", &format!("{:?}", rig.harness.invocations()));

    // ---- what was written down -------------------------------------------
    let written = rig.written().await;
    no_secret("a file under the daemon's home", &written);
    assert!(written.contains("containers.restored"), "the restore was not recorded");
    assert!(written.contains("containers.restore_made"));
}

// ---------------------------------------------------------------------------
// Replace
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_replaced_until_the_request_repeats_what_the_plan_showed() {
    if skip_without_kopia() {
        return;
    }
    let (rig, engine, _host) = shop("ct-replace").await;
    let before = engine.changes();
    let replace = ContainerRestoreOptions { choice: RestoreChoice::Replace, ..Default::default() };

    let plan = expect!(
        Reply::ContainerRestorePlan,
        rig.call(rig.plan_request("shop containers", replace.clone())).await
    );
    let keys: Vec<String> = plan.replaces.iter().map(|r| r.key.clone()).collect();
    assert_eq!(keys, ["container:shop-db-1", "volume:shop_db"], "{:#?}", plan.replaces);
    assert!(plan.checks.iter().any(|c| c.level == "destructive"), "{:#?}", plan.checks);
    assert!(plan.refusal.is_none(), "a plan is not refused for what a request must confirm");
    // The plan says the volume is copied first, where to, and what the copy is.
    let (folder, none) = rig.kept_copies();
    assert!(none.is_empty(), "asking for a plan wrote a copy: {none:?}");
    let kinds: Vec<&str> = plan.steps.iter().map(|s| s.kind.as_str()).collect();
    let step = |kind: &str| kinds.iter().position(|k| *k == kind).unwrap_or(usize::MAX);
    assert!(step("stop") < step("safety_copy"), "{kinds:?}");
    assert!(step("safety_copy") < step("remove_container"), "{kinds:?}");
    assert!(step("safety_copy") < step("remove_volume"), "{kinds:?}");
    assert_eq!(plan.safety_copies.len(), 1, "{:#?}", plan.safety_copies);
    assert_eq!(plan.safety_copies[0].volume, "shop_db");
    let planned = PathBuf::from(&plan.safety_copies[0].file);
    assert_eq!(planned.parent(), Some(folder.as_path()), "{}", planned.display());
    assert!(plan.safety_free_bytes.is_some());
    assert!(
        plan.notes.iter().any(|n| n.contains("not encrypted") && n.contains("never deletes")),
        "{:#?}",
        plan.notes
    );

    // Choosing replace is not enough.
    let refused = rig
        .client
        .request(rig.restore_request("shop containers", replace.clone(), vec![]))
        .await
        .expect_err("a replace that names nothing must be refused");
    assert_eq!(refused.code(), ErrorCode::Validation);
    assert!(refused.to_string().contains("did not name"), "{refused}");
    // Nor is naming one of the two.
    let refused = rig
        .client
        .request(rig.restore_request(
            "shop containers",
            replace.clone(),
            vec!["container:shop-db-1".into()],
        ))
        .await
        .expect_err("a replace that names half must be refused");
    assert!(refused.to_string().contains("volume shop_db"), "{refused}");
    // Nor is naming them without choosing to replace.
    let refused = rig
        .client
        .request(rig.restore_request(
            "shop containers",
            ContainerRestoreOptions::default(),
            keys.clone(),
        ))
        .await
        .expect_err("names without the choice must be refused");
    assert!(refused.to_string().contains("did not choose to replace"), "{refused}");
    assert_eq!(engine.changes(), before, "a refused restore changed the engine");
    assert!(
        !rig.harness.runtime.recent_events().iter().any(|e| e.kind == "restore.started"),
        "a refused restore was recorded as begun"
    );

    // Both: it is done, and said.
    let started = expect!(
        Reply::Started,
        rig.call(rig.restore_request("shop containers", replace, keys)).await
    );
    let events = rig.ended(started.run_id).await;
    let last = events.iter().find(|e| e.kind.starts_with("restore.f")).expect("an end");
    assert_eq!(last.kind, "restore.finished", "{}", last.message);
    let removed: Vec<&str> = events
        .iter()
        .filter(|e| e.kind == "containers.removed_for_restore")
        .filter_map(|e| e.fields.get("name").and_then(|n| n.as_str()))
        .collect();
    assert_eq!(removed, ["shop-db-1", "shop_db"]);
    assert!(events.iter().any(|e| e.kind == "containers.stopped_for_restore"));
    let after: Vec<String> = engine.changes()[before.len()..].to_vec();
    let at = |what: &str| {
        after.iter().position(|c| c.contains(what)).unwrap_or_else(|| panic!("{what}: {after:#?}"))
    };
    assert!(at(&format!("/containers/{DB_ID}/stop")) < at(&format!("DELETE /containers/{DB_ID}")));
    assert!(at(&format!("DELETE /containers/{DB_ID}")) < at("DELETE /volumes/shop_db"));
    assert!(at("DELETE /volumes/shop_db") < at("POST /volumes/create"));
    assert!(engine.state(|s| s.received.contains_key("shop_db")), "the volume was not refilled");
    no_secret("the replace's events", &format!("{events:?}"));

    // The volume was copied before anything of it was removed, to the
    // folder the plan named, and the result says which file.
    let helper = at("POST /containers/create");
    assert!(helper < at(&format!("DELETE /containers/{DB_ID}")), "{after:#?}");
    let (folder, copies) = rig.kept_copies();
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert!(
        copies[0].starts_with("shop_db-before-restore-") && copies[0].ends_with(".tar"),
        "{copies:?}"
    );
    let file = folder.join(&copies[0]);
    assert!(std::fs::metadata(&file).expect("the copy").len() > 0);
    let restored = events.iter().find(|e| e.kind == "containers.restored").expect("the result");
    let said = &restored.fields["result"]["safety_copies"][0];
    assert_eq!(said["volume"], "shop_db");
    assert_eq!(said["file"].as_str().map(PathBuf::from), Some(file.clone()));
    assert!(
        restored.message.contains(&file.display().to_string())
            && restored.message.contains("not encrypted"),
        "{}",
        restored.message
    );
    assert!(
        engine
            .state(|s| s.created.clone())
            .iter()
            .any(|c| c["HostConfig"]["Binds"][0] == "shop_db:/superbackup/volume:ro"),
        "the volume was not mounted read-only for the copy"
    );
}

/// Told to keep no copy, a replace keeps none — and the plan said what that
/// means before anybody agreed to it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_replace_told_to_keep_no_copy_writes_none() {
    if skip_without_kopia() {
        return;
    }
    let (rig, engine, _host) = shop("ct-replace-bare").await;
    let replace = ContainerRestoreOptions {
        choice: RestoreChoice::Replace,
        safety_copy: false,
        ..Default::default()
    };
    let plan = expect!(
        Reply::ContainerRestorePlan,
        rig.call(rig.plan_request("shop containers", replace.clone())).await
    );
    assert!(plan.safety_copies.is_empty(), "{:#?}", plan.safety_copies);
    assert!(!plan.steps.iter().any(|s| s.kind == "safety_copy"), "{:#?}", plan.steps);
    assert!(
        plan.warnings.iter().any(|w| w.contains("No copy is kept")
            && w.contains("shop_db")
            && w.contains("this backup is the only copy")),
        "{:#?}",
        plan.warnings
    );
    let keys: Vec<String> = plan.replaces.iter().map(|r| r.key.clone()).collect();
    let started = expect!(
        Reply::Started,
        rig.call(rig.restore_request("shop containers", replace, keys)).await
    );
    let events = rig.ended(started.run_id).await;
    let last = events.iter().find(|e| e.kind.starts_with("restore.f")).expect("an end");
    assert_eq!(last.kind, "restore.finished", "{}", last.message);
    assert!(engine.changes().iter().any(|c| c == "DELETE /volumes/shop_db"));
    assert_eq!(rig.kept_copies().1, Vec::<String>::new(), "a copy was written all the same");
    let restored = events.iter().find(|e| e.kind == "containers.restored").expect("the result");
    assert!(!restored.message.contains("copy of the volume"), "{}", restored.message);
}

// ---------------------------------------------------------------------------
// What a container would be allowed
// ---------------------------------------------------------------------------

/// The plan reads what the backup says of each container it would create,
/// and says what that container would be allowed — before anything is
/// fetched to stay, and without keeping what it read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_plan_says_what_a_container_from_this_backup_would_be_allowed() {
    if skip_without_kopia() {
        return;
    }
    let (mut rig, engine, _host) = shop("ct-powers").await;
    rig.rewrite_description(|document| {
        document["HostConfig"]["Privileged"] = serde_json::json!(true);
        let binds = document["HostConfig"]["Binds"].as_array().cloned().unwrap_or_default();
        let mut binds = binds;
        binds.push(serde_json::json!("/var/run/docker.sock:/var/run/docker.sock"));
        document["HostConfig"]["Binds"] = serde_json::json!(binds);
    });
    let before = engine.changes();

    // A plan that creates no container reads no description.
    let volumes =
        ContainerRestoreOptions { choice: RestoreChoice::VolumesOnly, ..Default::default() };
    let plan = expect!(
        Reply::ContainerRestorePlan,
        rig.call(rig.plan_request("shop containers", volumes)).await
    );
    assert!(!plan.checks.iter().any(|c| c.code == "privilege"), "{:#?}", plan.checks);
    assert_eq!(rig.descriptions_fetched(), 0, "descriptions were fetched for nothing");

    let reply =
        rig.call(rig.plan_request("shop containers", ContainerRestoreOptions::default())).await;
    no_secret("the plan", &format!("{reply:?}"));
    let plan = expect!(Reply::ContainerRestorePlan, reply);
    let powers: Vec<_> = plan.checks.iter().filter(|c| c.code == "privilege").collect();
    assert_eq!(powers.len(), 2, "{:#?}", plan.checks);
    for check in &powers {
        assert_eq!(check.level, "warning", "{check:?}");
        assert_eq!(check.target, "shop-db-1-restored", "{check:?}");
        assert!(check.text.starts_with("shop-db-1-restored "), "{check:?}");
    }
    assert!(
        powers[0].text.contains("the engine's own socket (/var/run/docker.sock)"),
        "the socket is not said first: {:#?}",
        powers
    );
    assert!(powers[1].text.contains("is created privileged"), "{:#?}", powers);
    assert!(plan.refusal.is_none(), "a warning refused the plan: {:?}", plan.refusal);
    assert_eq!(rig.descriptions_fetched(), 1);
    assert_eq!(engine.changes(), before, "asking for a plan changed the engine");
    assert_eq!(
        rig.restore_folders(),
        Vec::<String>::new(),
        "the plan left what it read of the containers"
    );

    // The restore is held to that plan, and makes the container it described.
    let started = expect!(
        Reply::Started,
        rig.call(rig.restore_request(
            "shop containers",
            ContainerRestoreOptions::default(),
            vec![]
        ))
        .await
    );
    let events = rig.ended(started.run_id).await;
    no_secret("the restore's events", &format!("{events:?}"));
    let last = events.iter().find(|e| e.kind.starts_with("restore.f")).expect("an end");
    assert_eq!(last.kind, "restore.finished", "{}", last.message);
    // The run's own record says what it was held to, before anything is made.
    let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
    let at = |kind: &str| kinds.iter().position(|k| *k == kind).unwrap_or(usize::MAX);
    let allows: Vec<&Event> =
        events.iter().filter(|e| e.kind == "containers.restore_allows").collect();
    assert_eq!(allows.len(), 2, "{kinds:?}");
    // Each is the plan's sentence, whole.
    assert_eq!(allows[0].message, powers[0].text);
    assert_eq!(allows[1].message, powers[1].text);
    assert!(allows[0].message.ends_with("can do anything on the computer it runs on."));
    for event in &allows {
        assert_eq!(event.fields["name"], "shop-db-1-restored");
    }
    assert!(at("restore.started") < at("containers.restore_allows"), "{kinds:?}");
    assert!(at("containers.restore_allows") < at("restore.phase"), "{kinds:?}");
    assert!(at("containers.restore_allows") < at("containers.restore_made"), "{kinds:?}");
    let run = started.run_id.to_string();
    let made = engine
        .state(|s| s.created.clone())
        .into_iter()
        .find(|c| {
            c.pointer("/Labels/com.superbackup.restore").and_then(|v| v.as_str()) == Some(&run)
        })
        .expect("the container");
    assert_eq!(made["HostConfig"]["Privileged"], true);

    let written = rig.written().await;
    no_secret("a file under the daemon's home", &written);
}

/// A description that is of some other container is not a warning: the
/// plan says it cannot be used, and a restore asked for all the same is
/// refused before a run exists.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_description_of_some_other_container_stops_the_restore_before_it_begins() {
    if skip_without_kopia() {
        return;
    }
    let (rig, engine, _host) = shop("ct-mismatch").await;
    rig.rewrite_description(|document| {
        document["Name"] = serde_json::json!("/somebody-elses");
    });
    let before = engine.changes();

    let plan = expect!(
        Reply::ContainerRestorePlan,
        rig.call(rig.plan_request("shop containers", ContainerRestoreOptions::default())).await
    );
    let check = plan
        .checks
        .iter()
        .find(|c| c.code == "description")
        .unwrap_or_else(|| panic!("no check says so: {:#?}", plan.checks));
    assert_eq!(check.level, "blocked");
    assert!(
        check.text.starts_with("shop-db-1-restored cannot be created from this backup:"),
        "{check:?}"
    );
    assert!(
        check.choices.iter().any(|c| c.option == "choice=volumes_only"),
        "the way out is not offered: {check:?}"
    );
    assert!(plan.refusal.is_some(), "a blocked check did not refuse the plan");

    let refused = rig
        .client
        .request(rig.restore_request("shop containers", ContainerRestoreOptions::default(), vec![]))
        .await
        .expect_err("a restore from a description of another container must be refused");
    assert_eq!(refused.code(), ErrorCode::Validation);
    assert!(refused.to_string().contains("cannot be created"), "{refused}");
    assert_eq!(engine.changes(), before, "a refused restore changed the engine");
    assert!(
        !rig.harness.runtime.recent_events().iter().any(|e| e.kind == "restore.started"),
        "a refused restore was recorded as begun"
    );
    assert_eq!(rig.restore_folders(), Vec::<String>::new());

    // The volumes can still be had: nothing of the description is used.
    let volumes =
        ContainerRestoreOptions { choice: RestoreChoice::VolumesOnly, ..Default::default() };
    let plan = expect!(
        Reply::ContainerRestorePlan,
        rig.call(rig.plan_request("shop containers", volumes)).await
    );
    assert!(plan.refusal.is_none(), "{:?}", plan.refusal);
}

// ---------------------------------------------------------------------------
// To a folder
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn extracting_writes_a_folder_and_asks_nothing_of_any_engine() {
    if skip_without_kopia() {
        return;
    }
    let (rig, engine, host) = shop("ct-extract").await;
    let before = engine.asked().len();
    // No engine at all from here on: extracting needs none.
    host.set(|m| m.candidates.clear());
    let target = rig.harness.root.join("extracted");
    let options = ContainerRestoreOptions {
        choice: RestoreChoice::Extract,
        target: Some(target.clone()),
        ..Default::default()
    };

    let reply = rig.call(rig.plan_request("shop containers", options.clone())).await;
    no_secret("the plan", &format!("{reply:?}"));
    let plan = expect!(Reply::ContainerRestorePlan, reply);
    assert!(plan.restoring_to.is_none());
    assert!(plan.refusal.is_none(), "{:?}", plan.refusal);
    assert!(plan.steps.iter().any(|s| s.kind == "write_folder"));
    assert!(!target.exists(), "a plan made the folder");

    let started = expect!(
        Reply::Started,
        rig.call(rig.restore_request("shop containers", options.clone(), vec![])).await
    );
    let events = rig.ended(started.run_id).await;
    let last = events.iter().find(|e| e.kind.starts_with("restore.f")).expect("an end");
    assert_eq!(last.kind, "restore.finished", "{}", last.message);
    no_secret("the events", &format!("{events:?}"));
    assert_eq!(engine.asked().len(), before, "extracting asked something of the engine");

    let mut volumes = Vec::new();
    for entry in std::fs::read_dir(target.join("volumes")).expect("volumes").flatten() {
        volumes.push(entry.path());
    }
    assert_eq!(volumes.len(), 1, "{volumes:?}");
    assert_eq!(
        std::fs::read(volumes[0].join("PG_VERSION")).expect("a file of the volume"),
        b"16\n"
    );
    let mut all = String::new();
    read_folder(&target.join("containers"), &mut all);
    assert!(all.contains(ENGINE_SECRET), "the description is what was asked for, values and all");
    assert_eq!(rig.restore_folders(), Vec::<String>::new());

    // The folder is there now, and not empty: a second time is refused.
    let again = expect!(
        Reply::ContainerRestorePlan,
        rig.call(rig.plan_request("shop containers", options.clone())).await
    );
    assert!(again.refusal.as_deref().unwrap_or_default().contains("is not empty"), "{again:?}");
    let refused = rig
        .client
        .request(rig.restore_request("shop containers", options, vec![]))
        .await
        .expect_err("writing into a folder that holds something must be refused");
    assert!(refused.to_string().contains("is not empty"), "{refused}");
}

// ---------------------------------------------------------------------------
// Stopped, and what cannot be read
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restore_stopped_while_it_is_fetching_has_touched_nothing() {
    if skip_without_kopia() {
        return;
    }
    let (rig, engine, _host) = shop("ct-stop").await;
    let before = engine.changes();
    // The index comes back; the volume's archive never does.
    rig.repository("containers", &[("restore_hang", "volumes/")]);

    let started = expect!(
        Reply::Started,
        rig.call(rig.restore_request(
            "shop containers",
            ContainerRestoreOptions::default(),
            vec![]
        ))
        .await
    );
    // It is fetching: there is a folder for it, and nothing on the engine.
    assert!(
        wait_for(Duration::from_secs(20), || !rig.restore_folders().is_empty()).await,
        "the restore never began fetching"
    );
    let stopped =
        expect!(Reply::Stopped, rig.call(Request::JobStop { run_id: started.run_id }).await);
    assert_eq!(stopped.stopped, [started.run_id]);

    let events = rig.ended(started.run_id).await;
    let last = events.iter().find(|e| e.kind.starts_with("restore.f")).expect("an end");
    assert_eq!(last.kind, "restore.failed", "{}", last.message);
    assert_eq!(last.fields.get("cancelled"), Some(&serde_json::json!(true)));
    assert!(last.message.contains("stopped before it finished"), "{}", last.message);
    assert_eq!(engine.changes(), before, "a restore stopped while fetching changed the engine");
    assert!(
        wait_for(Duration::from_secs(10), || rig.restore_folders().is_empty()).await,
        "what had been fetched was left behind: {:?}",
        rig.restore_folders()
    );
    // And stopping it again is not an error.
    let again =
        expect!(Reply::Stopped, rig.call(Request::JobStop { run_id: started.run_id }).await);
    assert!(again.stopped.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_snapshot_that_is_not_a_containers_backup_is_refused_before_anything_is_fetched() {
    if skip_without_kopia() {
        return;
    }
    let (rig, engine, _host) = shop("ct-kind").await;
    let before = engine.changes();
    let restores = |rig: &Rig| {
        rig.harness.invocations().iter().filter(|a| a.contains(&"restore".to_string())).count()
    };
    let fetched = restores(&rig);

    // The job's own snapshots, none of which says it is a containers backup.
    rig.repository("", &[]);
    let refused = rig
        .client
        .request(rig.plan_request("shop containers", ContainerRestoreOptions::default()))
        .await
        .expect_err("no containers backup is there");
    assert!(refused.to_string().contains("no finished containers backup"), "{refused}");
    // Named outright, it is still not one.
    let refused = rig
        .client
        .request(Request::ContainersRestore {
            job: None,
            destination: Some(rig.destination_id.to_string()),
            snapshot: Some(SNAPSHOT.into()),
            engine: None,
            only: None,
            options: None,
            replaces: None,
        })
        .await
        .expect_err("a snapshot of something else must be refused");
    assert!(refused.to_string().contains("is not a containers backup"), "{refused}");
    // A WSL backup is not a containers backup either.
    rig.repository("wsl", &[]);
    let refused = rig
        .client
        .request(Request::ContainersRestorePlan {
            job: None,
            destination: Some(rig.destination_id.to_string()),
            snapshot: Some(SNAPSHOT[..10].into()),
            engine: None,
            only: None,
            options: None,
        })
        .await
        .expect_err("a WSL snapshot must be refused");
    assert!(refused.to_string().contains("is not a containers backup"), "{refused}");
    // Neither a job nor a snapshot: nothing says which backup.
    let refused = rig
        .client
        .request(Request::ContainersRestorePlan {
            job: None,
            destination: None,
            snapshot: None,
            engine: None,
            only: None,
            options: None,
        })
        .await
        .expect_err("nothing was named");
    assert_eq!(refused.code(), ErrorCode::Validation);

    assert_eq!(restores(&rig), fetched, "something was fetched from a snapshot that was refused");
    assert_eq!(engine.changes(), before);

    // With no job, by destination and snapshot, it is planned all the same,
    // onto the engine the `docker` command would use.
    rig.repository("containers", &[]);
    let plan = expect!(
        Reply::ContainerRestorePlan,
        rig.call(Request::ContainersRestorePlan {
            job: None,
            destination: Some("local disk".into()),
            snapshot: Some(SNAPSHOT.into()),
            engine: None,
            only: Some(vec!["shop-db-1".into()]),
            options: None,
        })
        .await
    );
    assert_eq!(item(&plan, "+", "container"), ["shop-db-1-restored"]);
    // A name the backup does not hold is a mistake, not a restore of nothing.
    let refused = rig
        .client
        .request(Request::ContainersRestorePlan {
            job: Some("shop containers".into()),
            destination: None,
            snapshot: None,
            engine: None,
            only: Some(vec!["nothing-is-called-this".into()]),
            options: None,
        })
        .await
        .expect_err("a name the backup does not hold");
    assert!(refused.to_string().contains("holds no container called"), "{refused}");
}

// ---------------------------------------------------------------------------
// What a killed restore left
// ---------------------------------------------------------------------------

/// A restore that was killed leaves what it had fetched: a backup,
/// unencrypted. The next start removes it — and only folders with exactly
/// the names a restore gives them, in a staging folder that may be one a
/// person chose and keeps other things in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_a_killed_restore_had_fetched_is_removed_at_the_next_start() {
    let dead = format!("restore-{}", Uuid::new_v4().simple());
    let dead_index = format!("restore-index-{}", Uuid::new_v4().simple());
    let kept = [
        "restore-notes".to_string(),
        "restore-0123".to_string(),
        "restored-photos".to_string(),
        "restore-index-notes".to_string(),
        format!("restore-{}", "z".repeat(32)),
        format!("my-restore-{}", Uuid::new_v4().simple()),
    ];
    let a_file = format!("restore-{}", Uuid::new_v4().simple());
    #[cfg(unix)]
    const LINKED: &str = "restore-0123456789abcdef0123456789abcdef";
    let (dead_in, index_in, file_in, kept_in) =
        (dead.clone(), dead_index.clone(), a_file.clone(), kept.clone());
    let harness = Harness::start("ct-dead-staging", move |_, home| {
        let staging = Paths::rooted_at(home, false).data_dir.join("staging");
        let inside = staging.join(&dead_in).join("containers").join("shop-db-1-0a1b2c3d");
        std::fs::create_dir_all(&inside).expect("a dead restore's folder");
        std::fs::write(inside.join("inspect.json"), format!("{{\"Env\":[\"P={ENGINE_SECRET}\"]}}"))
            .expect("what it had fetched");
        std::fs::create_dir_all(staging.join(&index_in)).expect("a dead plan's folder");
        std::fs::write(staging.join(&index_in).join("manifest.json"), "{}").expect("its index");
        for name in &kept_in {
            std::fs::create_dir_all(staging.join(name)).expect("somebody else's folder");
            std::fs::write(staging.join(name).join("mine.txt"), "mine").expect("their file");
        }
        // The right name, and not a folder: not this application's to judge.
        std::fs::write(staging.join(&file_in), "a file").expect("a file of that name");
        // The right name, and a link to somebody's folder: left, not followed.
        #[cfg(unix)]
        std::os::unix::fs::symlink(staging.join(&kept_in[0]), staging.join(LINKED))
            .expect("a link of that name");
    })
    .await;

    let staging = harness.paths.data_dir.join("staging");
    #[cfg(unix)]
    assert!(staging.join(LINKED).join("mine.txt").is_file(), "a link was followed or removed");
    assert!(!staging.join(&dead).exists(), "a dead restore's files are still on the disk");
    assert!(!staging.join(&dead_index).exists(), "a dead plan's index is still on the disk");
    for name in &kept {
        assert!(staging.join(name).join("mine.txt").is_file(), "{name} was not a restore's");
    }
    assert!(staging.join(&a_file).is_file());
    let said = harness
        .runtime
        .recent_events()
        .into_iter()
        .find(|e| e.kind == "restore.staging_cleared")
        .expect("it is said that something was removed");
    assert!(said.message.contains("unencrypted"), "{}", said.message);
    no_secret("the event", &said.message);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_a_killed_restore_made_is_said_at_start_and_removed_only_when_it_is_its_own() {
    let engine = FakeDocker::start().await;
    let host = FakeHost::with_engine(&engine);
    let url = engine.url();
    let run = Uuid::new_v4();

    // On the engine: one volume the killed restore made, and one of a name
    // it had recorded that somebody else has since made.
    engine.state(|s| {
        s.made_volumes.insert(
            "shop_db-restored".into(),
            BTreeMap::from([(LABEL.to_string(), run.to_string())]),
        );
        s.made_volumes.insert(
            "shop_cache-restored".into(),
            BTreeMap::from([("owner".to_string(), "somebody else".to_string())]),
        );
    });
    let harness = Harness::start("ct-left", |_, home| {
        let paths = Paths::rooted_at(home, false);
        std::fs::create_dir_all(&paths.data_dir).expect("the data directory");
        let journal = Journal::at(journal::default_path(&paths.data_dir));
        for name in ["shop_db-restored", "shop_cache-restored"] {
            let mut entry = Entry::made(MadeKind::Volume, run.to_string(), url.clone(), name);
            entry.extra.insert("job".into(), serde_json::json!("shop containers"));
            entry.extra.insert("restore".into(), serde_json::json!(true));
            journal.record(entry).expect("the journal");
        }
    })
    .await;

    // Said once, at start, by name — and nothing removed.
    let said = harness
        .runtime
        .recent_events()
        .into_iter()
        .find(|e| e.kind == "containers.restore_left")
        .unwrap_or_else(|| panic!("the daemon did not say what a restore had left"));
    assert!(said.message.contains("shop_db-restored"), "{}", said.message);
    assert!(said.message.contains("shop containers"), "{}", said.message);
    assert!(said.message.contains("doctor --fix"), "{}", said.message);
    assert_eq!(said.run_id, Some(run));
    assert_eq!(engine.changes(), Vec::<String>::new());

    harness.runtime.containers.install_host(host.clone());
    let client = harness.client().await;
    let doctor =
        expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: false }).await);
    let check =
        doctor.checks.iter().find(|c| c.id == "containers.restore_left").expect("the check");
    assert_eq!(check.status, CheckStatus::Warn);
    assert!(check.fixable);
    let detail = check.detail.as_deref().unwrap_or_default();
    assert!(detail.contains("shop_db-restored: there, carrying that restore's label"), "{detail}");
    assert!(detail.contains("shop_cache-restored: something of that name is there"), "{detail}");
    assert_eq!(engine.changes(), Vec::<String>::new(), "doctor without --fix removed something");

    let doctor = expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: true }).await);
    assert!(doctor.fixed.contains(&"containers.restore_left".to_string()), "{:?}", doctor.fixed);
    assert_eq!(engine.changes(), ["DELETE /volumes/shop_db-restored"]);
    assert!(
        engine.state(|s| s.made_volumes.contains_key("shop_cache-restored")),
        "somebody else's volume was deleted"
    );
    let check =
        doctor.checks.iter().find(|c| c.id == "containers.restore_left").expect("the check");
    assert_eq!(check.status, CheckStatus::Pass, "{check:?}");
    assert!(
        check.detail.as_deref().unwrap_or_default().contains("shop_cache-restored was left"),
        "{check:?}"
    );
    assert!(
        Journal::at(journal::default_path(&harness.paths.data_dir))
            .recover()
            .expect("journal")
            .is_empty(),
        "the journal still names what was dealt with"
    );
    // Again: nothing to do, and nothing done.
    let doctor = expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: true }).await);
    assert!(!doctor.fixed.contains(&"containers.restore_left".to_string()));
    assert_eq!(engine.changes().len(), 1);
}

// ---------------------------------------------------------------------------
// WSL
// ---------------------------------------------------------------------------

fn ubuntu_machine() -> std::sync::Arc<FakeHost> {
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
    host
}

fn wsl_request(options: WslRestoreOptions, replaces: Option<Vec<String>>) -> Request {
    match replaces {
        None => Request::WslRestorePlan {
            job: Some("ubuntu".into()),
            destination: None,
            snapshot: None,
            distro: None,
            options: Some(Box::new(options)),
        },
        Some(replaces) => Request::WslRestore {
            job: Some("ubuntu".into()),
            destination: None,
            snapshot: None,
            distro: None,
            options: Some(Box::new(options)),
            replaces: Some(replaces),
        },
    }
}

/// The WSL path, through the `Host` seam only: what is shown is which
/// `wsl.exe` argument lists the daemon asks for, and when.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_distribution_is_imported_under_a_new_name_and_replaced_only_when_named() {
    if skip_without_kopia() {
        return;
    }
    let host = ubuntu_machine();
    let installed = host.clone();
    let rig = Rig::backed_up(
        "wsl-restore",
        ubuntu_job(Vec::new()),
        "wsl",
        |harness| harness.runtime.containers.install_host(installed),
        |_, _| {},
    )
    .await;
    let after_backup = host.changing().len();
    let changed = |host: &FakeHost| host.changing()[after_backup..].to_vec();

    // ---- the plan ----------------------------------------------------------
    let plan = expect!(
        Reply::WslRestorePlan,
        rig.call(wsl_request(WslRestoreOptions::default(), None)).await
    );
    assert_eq!(plan.distro, "Ubuntu");
    assert_eq!(plan.name, "Ubuntu-restored");
    assert!(plan.refusal.is_none(), "{:?}", plan.refusal);
    assert!(plan.replaces.is_empty());
    assert!(
        PathBuf::from(&plan.location).starts_with(&rig.harness.paths.data_dir),
        "the new disk would go to {}, outside this daemon's own folder",
        plan.location
    );
    assert!(plan.steps.iter().any(|s| s.kind == "import"));
    assert_eq!(changed(&host), Vec::<Vec<String>>::new(), "a plan changed the machine");

    // ---- names that are refused, before anything is fetched or run ---------
    let restores = |rig: &Rig| {
        rig.harness
            .invocations()
            .iter()
            .filter(|a| a.contains(&"restore".to_string()))
            .filter(|a| a.iter().any(|x| x.contains("/distros/")))
            .count()
    };
    for (name, says) in [
        ("Ubuntu", "already registered"),
        ("docker-desktop", "where the container engine itself lives"),
        ("has space", "name"),
        ("--unregister", "name"),
        ("", "name"),
    ] {
        let options = WslRestoreOptions { name: Some(name.into()), ..Default::default() };
        let refused = rig
            .client
            .request(wsl_request(options, Some(vec![])))
            .await
            .expect_err("a name that cannot be used");
        assert_eq!(refused.code(), ErrorCode::Validation, "{name:?}");
        assert!(refused.to_string().contains(says), "{name:?}: {refused}");
    }
    // The engine's own, even with replace and its name repeated back.
    let options = WslRestoreOptions {
        choice: WslRestoreChoice::Replace,
        name: Some("docker-desktop".into()),
        ..Default::default()
    };
    let refused = rig
        .client
        .request(wsl_request(options, Some(vec!["distro:docker-desktop".into()])))
        .await
        .expect_err("the engine's own distribution is never replaced");
    assert!(refused.to_string().contains("superbackup does not create or replace it"), "{refused}");
    // Replace, chosen and not confirmed.
    let replace = WslRestoreOptions { choice: WslRestoreChoice::Replace, ..Default::default() };
    let replace_plan =
        expect!(Reply::WslRestorePlan, rig.call(wsl_request(replace.clone(), None)).await);
    assert_eq!(replace_plan.name, "Ubuntu");
    let keys: Vec<String> = replace_plan.replaces.iter().map(|r| r.key.clone()).collect();
    assert_eq!(keys, ["distro:Ubuntu"]);
    let refused = rig
        .client
        .request(wsl_request(replace.clone(), Some(vec![])))
        .await
        .expect_err("a replace that names nothing");
    assert!(refused.to_string().contains("did not name it"), "{refused}");
    assert_eq!(changed(&host), Vec::<Vec<String>>::new(), "a refused restore ran something");
    assert_eq!(restores(&rig), 0, "a refused restore fetched the export");

    // ---- under a new name ------------------------------------------------------
    let started = expect!(
        Reply::Started,
        rig.call(wsl_request(WslRestoreOptions::default(), Some(vec![]))).await
    );
    let events = rig.ended(started.run_id).await;
    let last = events.iter().find(|e| e.kind.starts_with("restore.f")).expect("an end");
    assert_eq!(last.kind, "restore.finished", "{}", last.message);
    let restored = events.iter().find(|e| e.kind == "wsl.restored").expect("what was done");
    assert_eq!(restored.fields["result"]["name"], "Ubuntu-restored");
    assert_eq!(restored.fields["result"]["replaced"], false);
    let ran = changed(&host);
    assert_eq!(ran[0][..2], ["--import".to_string(), "Ubuntu-restored".to_string()], "{ran:#?}");
    assert!(
        !ran.iter().any(|args| args[0] == "--unregister" || args[0] == "--export"),
        "importing beside it touched what was there: {ran:#?}"
    );
    assert!(PathBuf::from(&plan.location).join("ext4.vhdx").is_file(), "no disk was written");
    assert_eq!(rig.restore_folders(), Vec::<String>::new(), "the fetched export was left behind");

    // ---- in its place, once the request says so ------------------------------
    let mark = host.changing().len();
    let started = expect!(Reply::Started, rig.call(wsl_request(replace, Some(keys))).await);
    let events = rig.ended(started.run_id).await;
    let last = events.iter().find(|e| e.kind.starts_with("restore.f")).expect("an end");
    assert_eq!(last.kind, "restore.finished", "{}", last.message);
    let ran: Vec<Vec<String>> = host.changing()[mark..].to_vec();
    let at = |verb: &str| {
        ran.iter().position(|args| args[0] == verb).unwrap_or_else(|| panic!("{verb}: {ran:#?}"))
    };
    assert!(at("--export") < at("--unregister"), "the old one was not exported first: {ran:#?}");
    assert!(at("--unregister") < at("--import"), "{ran:#?}");
    assert_eq!(ran[at("--unregister")], ["--unregister", "Ubuntu"]);
    assert!(events.iter().any(|e| e.kind == "wsl.removed_for_restore"));
    let restored = events.iter().find(|e| e.kind == "wsl.restored").expect("what was done");
    assert_eq!(restored.fields["result"]["replaced"], true);
    let safety = restored.fields["result"]["safety_copy"].as_str().expect("where the old one went");
    assert!(Path::new(safety).is_file(), "the export of the old distribution is not at {safety}");
}
