//! A containers backup, carried out against a pretend engine.
//!
//! Nothing here talks to a real Docker engine. The engine is
//! [`FakeDocker`], in this process, and everything asked of it is on record
//! — so "the backup stopped exactly this container, started it again, and
//! touched nothing else" is an assertion on a list.
//!
//! What is pinned:
//!
//! * the folder a backup writes, and that a container's environment is in
//!   its inspect document and **nowhere else** — no notice, warning, note,
//!   error or journal line carries it;
//! * the journal entry is on disk before the stop is asked for;
//! * **killed at any point** — the flow simply ceasing, as a crashed process
//!   does — the next start's recovery leaves every container as it was
//!   found, removes the helper, and empties the journal;
//! * **cancelled at any point**, the run itself puts everything back before
//!   it returns;
//! * a container outside the selection is never stopped, a `--rm` container
//!   is never stopped, and a refusal happens before anything is touched.

mod containers_support;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use containers_support::*;
use superbackup_core::containers::backup::{
    self, back_up, recover, Backup, BackupError, BackupRequest, Engine, Engines, HelperOptions,
    Limits, Notice, Phase, ResumeReason,
};
use superbackup_core::containers::docker::client::{LABEL_ROLE, LABEL_RUN, ROLE_HELPER};
use superbackup_core::containers::docker::{Client, EngineProduct, TargetOs};
use superbackup_core::containers::host::{NoHost, Pending};
use superbackup_core::containers::journal::{EntryKind, Journal};
use superbackup_core::containers::manifest::{self, Manifest};
use superbackup_core::containers::plan::{
    BackupOptions, Consistency, ImageMode, Selector, VolumeMode,
};
use superbackup_core::engine::{CancelReason, CancelToken};

const RUN: &str = "0f6c1d0e-7a51-4d0b-9a55-1f2f6f7f0a11";

struct Bench {
    fake: FakeDocker,
    engine: Engine,
    root: PathBuf,
    journal: Journal,
    notices: Arc<Mutex<Vec<Notice>>>,
    limits: Limits,
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Bench {
    async fn new() -> Bench {
        Bench::with(fixture()).await
    }

    async fn with(containers: Vec<FakeContainer>) -> Bench {
        let fake = FakeDocker::with(containers).await;
        let client = Client::connect(fake.endpoint.clone()).await.expect("connect to the fake");
        let root =
            std::env::temp_dir().join(format!("sb-ct-backup-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(root.join("staging")).expect("staging");
        Bench {
            engine: Engine {
                client,
                url: fake.url(),
                context: Some("fake".into()),
                product: EngineProduct::Unknown,
                label: "the fake engine".into(),
            },
            journal: Journal::at(root.join("journal.jsonl")),
            fake,
            root,
            notices: Arc::new(Mutex::new(Vec::new())),
            limits: Limits {
                stop_grace: Duration::from_millis(300),
                lifecycle: Duration::from_secs(5),
                listing: Duration::from_secs(5),
                usage: Duration::from_secs(5),
            },
        }
    }

    fn staging(&self) -> PathBuf {
        self.root.join("staging")
    }

    async fn back_up(
        &self,
        options: &BackupOptions,
        cancel: CancelToken,
    ) -> Result<Backup, BackupError> {
        self.back_up_with(options, cancel, None).await
    }

    async fn back_up_with(
        &self,
        options: &BackupOptions,
        cancel: CancelToken,
        free_bytes: Option<u64>,
    ) -> Result<Backup, BackupError> {
        // Each run starts from an empty folder, as `Staging::create` gives.
        let _ = std::fs::remove_dir_all(self.staging());
        std::fs::create_dir_all(self.staging()).expect("staging");
        let notices = Arc::clone(&self.notices);
        back_up(BackupRequest {
            engine: &self.engine,
            options,
            host: TargetOs::Linux,
            staging: &self.staging(),
            journal: &self.journal,
            run_id: RUN.to_string(),
            journal_tags: BTreeMap::from([
                ("job_id".to_string(), serde_json::json!("job-1")),
                ("job".to_string(), serde_json::json!("Shop containers")),
            ]),
            cancel,
            notify: Arc::new(move |notice| notices.lock().expect("notices").push(notice)),
            limits: self.limits.clone(),
            // An image the fake already has: no test here builds one.
            helper: HelperOptions { image: Some("alpine:3".into()), ..HelperOptions::default() },
            free_bytes: free_bytes.or(Some(u64::MAX)),
        })
        .await
    }

    fn notices(&self) -> Vec<Notice> {
        self.notices.lock().expect("notices").clone()
    }

    fn container(&self, name: &str) -> FakeContainer {
        self.fake.container(name).unwrap_or_else(|| panic!("{name} is gone"))
    }

    /// Requests that changed something and were not about `allowed`.
    fn changes_outside(&self, allowed: &[String]) -> Vec<String> {
        self.fake
            .changes()
            .into_iter()
            .filter(|line| !allowed.iter().any(|part| line.contains(part.as_str())))
            .collect()
    }

    fn helpers_left(&self) -> Vec<String> {
        self.fake
            .state(|s| s.containers.iter().filter(|c| c.created).map(|c| c.name.clone()).collect())
    }

    /// Stop the flow dead while it waits on a request containing `hang`.
    async fn killed_at(&self, hang: &str, options: &BackupOptions) {
        self.fake.state(|s| s.hang.push(hang.to_string()));
        let outcome = tokio::time::timeout(
            Duration::from_millis(700),
            self.back_up(options, CancelToken::new()),
        )
        .await;
        assert!(
            outcome.is_err(),
            "the flow was meant to still be waiting on `{hang}` when it was killed: {outcome:?}"
        );
        self.fake.state(|s| s.hang.clear());
    }

    /// What the next daemon start does.
    async fn recover(&self) -> backup::RecoveryReport {
        recover(&self.journal, &Only(&self.engine), &NoHost, &self.limits).await.expect("recover")
    }

    /// Every fixture container is as it was before anything ran, nothing of
    /// ours is left on the engine, and the journal has nothing to say.
    fn assert_as_found(&self, what: &str) {
        assert!(self.container("shop-db-1").running, "{what}: the database is not running");
        assert!(!self.container("shop-db-1").paused, "{what}: the database is paused");
        assert!(!self.container("scratch").running, "{what}: a stopped container was started");
        assert!(self.container("oneshot").running, "{what}: the --rm container is gone");
        assert!(self.container(HEXNAME).running, "{what}: an unrelated container was stopped");
        assert_eq!(self.helpers_left(), Vec::<String>::new(), "{what}: a helper was left behind");
        let left = self.journal.recover().expect("read the journal");
        assert!(left.is_empty(), "{what}: the journal still holds {left:?}");
    }
}

/// Recovery's view of the machine: this one engine, and no other.
struct Only<'a>(&'a Engine);

impl Engines for Only<'_> {
    fn client<'a>(&'a self, endpoint: &'a str) -> Pending<'a, Option<Client>> {
        Box::pin(async move { (endpoint == self.0.url).then(|| self.0.client.clone()) })
    }
}

fn shop() -> BackupOptions {
    BackupOptions {
        select: vec![Selector::ComposeProject("shop".into())],
        // What a new job is given: the image's name, not the image.
        images: ImageMode::ReferenceOnly,
        ..BackupOptions::default()
    }
}

/// The requests that are a backup going about its own business: the
/// container it is backing up, and helpers it made itself.
fn own(id: &str) -> Vec<String> {
    vec![
        format!("/containers/{id}/"),
        "POST /containers/create".to_string(),
        format!("DELETE /containers/{MADE_PREFIX}"),
    ]
}

fn read(path: PathBuf) -> Vec<u8> {
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn carries_no_secret(what: &str, text: &str) {
    assert!(!text.contains(ENGINE_SECRET), "{what} carries a container's secret: {text}");
}

// ---------------------------------------------------------------------------
// The whole thing, once
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_backup_writes_its_folder_and_leaves_every_container_as_it_found_it() {
    let bench = Bench::new().await;
    let done = bench.back_up(&shop(), CancelToken::new()).await.expect("the backup");

    // The folder.
    let staging = bench.staging();
    let manifest = Manifest::parse(&read(staging.join(manifest::FILE_NAME))).expect("manifest");
    assert_eq!(manifest.run_id, RUN);
    assert_eq!(manifest.containers.len(), 1);
    assert_eq!(manifest.containers[0].name, "shop-db-1");
    assert_eq!(manifest.volumes.len(), 1);
    assert_eq!(manifest.volumes[0].name, "shop_db");
    let volume_key = manifest.volumes[0].key.clone();
    let container_key = manifest.containers[0].key.clone();
    assert_eq!(
        read(staging.join("volumes").join(format!("{volume_key}.tar"))),
        volume_bytes("shop_db"),
        "the volume's archive is what the engine served, byte for byte"
    );
    assert!(staging.join(backup::RESTORE_FILE).is_file());
    assert_eq!(done.manifest, manifest);
    assert!(done.warnings.is_empty(), "{:?}", done.warnings);

    // The inspect document is the engine's own, secrets and all: that is what
    // restores the container. It is the only place they are.
    let inspect = String::from_utf8(read(
        staging.join("containers").join(&container_key).join("inspect.json"),
    ))
    .expect("utf-8");
    assert!(inspect.contains(ENGINE_SECRET), "the inspect document was sanitised");
    // The manifest keeps volume and network labels, which a restore needs
    // to make them again; like the inspect document it is only ever inside
    // the encrypted snapshot. What is said *about* the snapshot outside it
    // is the summary and the tags.
    carries_no_secret("the snapshot's description", &manifest.summary());
    carries_no_secret("the snapshot's tags", &format!("{:?}", manifest.tags()));
    carries_no_secret(
        "the restore notes",
        &String::from_utf8_lossy(&read(staging.join(backup::RESTORE_FILE))),
    );
    carries_no_secret("the notices", &format!("{:?}", bench.notices()));
    carries_no_secret("the result", &format!("{:?} {:?}", done.warnings, done.notes));

    // What was done to the engine, in order, and nothing else.
    let changes = bench.fake.changes();
    assert_eq!(changes.len(), 4, "{changes:#?}");
    assert_eq!(changes[0], format!("POST /containers/{DB_ID}/stop?t=45"));
    assert!(changes[1].starts_with("POST /containers/create?name=superbackup-helper-"));
    assert!(changes[2].starts_with(&format!("DELETE /containers/{MADE_PREFIX}")), "{changes:#?}");
    assert_eq!(changes[3], format!("POST /containers/{DB_ID}/start"));
    bench.assert_as_found("after a backup");

    // The helper: never started, the volume read-only, labelled as ours.
    let made = bench.fake.state(|s| s.created.clone());
    assert_eq!(made.len(), 1);
    assert_eq!(made[0]["HostConfig"]["Binds"][0], "shop_db:/superbackup/volume:ro");
    assert_eq!(made[0]["Labels"][LABEL_ROLE], ROLE_HELPER);
    assert_eq!(made[0]["Labels"][LABEL_RUN], RUN);
    assert!(
        !bench
            .fake
            .changes()
            .iter()
            .any(|c| c.contains("superbackup-helper") && c.contains("/start")),
        "a helper was started"
    );

    // What a person watching was told.
    let notices = bench.notices();
    let mut phases: Vec<Phase> = notices
        .iter()
        .filter_map(|n| match n {
            Notice::Phase { phase, .. } => Some(*phase),
            _ => None,
        })
        .collect();
    // A phase may speak more than once; what is pinned is their order.
    phases.dedup();
    assert_eq!(
        phases,
        vec![
            Phase::Preflight,
            Phase::Record,
            Phase::Quiesce,
            Phase::Volumes,
            Phase::Resume,
            Phase::Manifest
        ]
    );
    assert!(notices.contains(&Notice::Interrupted {
        name: "shop-db-1".into(),
        id: DB_ID.into(),
        paused: false
    }));
    assert!(notices.contains(&Notice::Resumed {
        name: "shop-db-1".into(),
        id: DB_ID.into(),
        paused: false,
        reason: ResumeReason::AfterBackup
    }));
}

#[tokio::test]
async fn without_volumes_nothing_is_stopped_at_all() {
    let bench = Bench::new().await;
    let options = BackupOptions { volumes: VolumeMode::None, ..shop() };
    let done = bench.back_up(&options, CancelToken::new()).await.expect("the backup");
    assert!(done.manifest.volumes.is_empty());
    assert_eq!(done.manifest.containers.len(), 1);
    assert_eq!(
        bench.fake.changes(),
        Vec::<String>::new(),
        "a configuration-only backup changed something"
    );
    bench.assert_as_found("after a backup without volumes");
}

#[tokio::test]
async fn an_image_kept_in_full_is_saved_before_anything_is_stopped() {
    let bench = Bench::new().await;
    let options = BackupOptions { images: ImageMode::Full, ..shop() };
    let done = bench.back_up(&options, CancelToken::new()).await.expect("the backup");
    let image = done.manifest.images.iter().find(|i| i.archived).expect("an archived image");
    let saved = read(bench.staging().join("images").join(format!("{}.tar", image.key)));
    assert_eq!(
        tar_files(&saved).first().map(|(name, _)| name.as_str()),
        Some("manifest.json"),
        "the image archive is not what the engine sent"
    );

    let asked: Vec<String> = bench
        .fake
        .asked()
        .into_iter()
        .map(|(method, target)| format!("{method} {target}"))
        .collect();
    let export = asked.iter().position(|l| l.starts_with("GET /images/get")).expect("an export");
    let stop = asked.iter().position(|l| l.contains("/stop")).expect("a stop");
    assert!(export < stop, "the image was exported while the container was down: {asked:#?}");
    bench.assert_as_found("after a backup with an image");
}

// ---------------------------------------------------------------------------
// The journal, and being killed
// ---------------------------------------------------------------------------

/// The engine is asked to stop the container and never answers. At that
/// moment — before the engine has said anything — the journal already holds
/// the entry.
#[tokio::test]
async fn the_journal_entry_is_on_disk_before_the_stop_is_answered() {
    let bench = Bench::new().await;
    bench.killed_at(&format!("POST /containers/{DB_ID}/stop"), &shop()).await;

    let left = bench.journal.recover().expect("read the journal");
    assert_eq!(left.resume.len(), 1, "{left:?}");
    assert_eq!(left.resume[0].kind, EntryKind::Stopped);
    assert_eq!(left.resume[0].container_id, DB_ID);
    assert_eq!(left.resume[0].endpoint, bench.fake.url());
    assert_eq!(left.resume[0].run_id, RUN);
    let on_disk = String::from_utf8(read(bench.journal.path().to_path_buf())).expect("utf-8");
    assert!(on_disk.contains("Shop containers"), "the entry does not name its job: {on_disk}");
    carries_no_secret("the journal", &on_disk);
}

/// Killed while waiting on each request a backup makes, in turn. Whatever
/// the flow had done by then, the next start puts it right.
#[tokio::test]
async fn killed_at_any_point_the_next_start_leaves_everything_as_it_was() {
    let full = BackupOptions { images: ImageMode::Full, ..shop() };
    let points: Vec<(&str, String, bool)> = vec![
        // (what, the request the flow dies waiting on, whether the database
        // had been stopped by then)
        ("exporting an image", "GET /images/get".into(), false),
        ("stopping the database", format!("POST /containers/{DB_ID}/stop"), false),
        ("making the helper", "POST /containers/create".into(), true),
        ("copying the volume", "/archive".into(), true),
        ("removing the helper", "DELETE /containers/".into(), true),
        ("starting the database again", format!("POST /containers/{DB_ID}/start"), true),
    ];
    for (what, hang, stopped) in points {
        let bench = Bench::new().await;
        bench.killed_at(&hang, &full).await;
        assert_eq!(
            !bench.container("shop-db-1").running,
            stopped,
            "killed while {what}: the database is in an unexpected state"
        );

        let report = bench.recover().await;
        bench.assert_as_found(&format!("killed while {what}, then recovered"));
        if stopped {
            let db = report.resumed.iter().find(|r| r.id == DB_ID).expect("the database");
            assert!(db.acted && db.error.is_none(), "killed while {what}: {report:?}");
            assert_eq!(db.job_name.as_deref(), Some("Shop containers"));
            assert_eq!(report.interrupted_runs().len(), 1);
        }
        // Recovery itself only ever touched the database and the helper.
        assert_eq!(
            bench.changes_outside(&own(DB_ID)),
            Vec::<String>::new(),
            "killed while {what}: something else was changed"
        );
        // Run twice, it does nothing the second time.
        let before = bench.fake.changes().len();
        assert!(bench.recover().await.is_empty());
        assert_eq!(bench.fake.changes().len(), before, "a second recovery changed something");
    }
}

/// The copy stalls halfway through the archive, and the process dies there.
#[tokio::test]
async fn killed_halfway_through_a_volume_the_next_start_recovers() {
    let bench = Bench::new().await;
    bench.fake.state(|s| s.archive_stall = true);
    let outcome = tokio::time::timeout(
        Duration::from_millis(700),
        bench.back_up(&shop(), CancelToken::new()),
    )
    .await;
    assert!(outcome.is_err(), "the copy was meant to stall");
    assert!(!bench.container("shop-db-1").running);
    assert_eq!(bench.helpers_left().len(), 1, "the helper should still exist at this point");

    bench.fake.state(|s| s.archive_stall = false);
    let report = bench.recover().await;
    assert_eq!(report.helpers_removed, 1);
    bench.assert_as_found("killed halfway through a volume, then recovered");
}

/// A container a person started again themselves, or removed, between the
/// crash and the next start is left exactly as they have it.
#[tokio::test]
async fn recovery_asks_the_engine_first_and_leaves_what_a_person_has_changed() {
    let bench = Bench::new().await;
    bench.killed_at("POST /containers/create", &shop()).await;
    assert!(!bench.container("shop-db-1").running);
    // The owner notices and starts it by hand.
    bench
        .fake
        .state(|s| s.containers.iter_mut().find(|c| c.id == DB_ID).expect("db").running = true);
    let before = bench.fake.changes().len();
    let report = bench.recover().await;
    let db = report.resumed.iter().find(|r| r.id == DB_ID).expect("the database");
    assert!(!db.acted && db.error.is_none(), "{report:?}");
    let after: Vec<String> = bench.fake.changes().into_iter().skip(before).collect();
    assert!(
        !after.iter().any(|c| c.contains("/start")),
        "a running container was started: {after:?}"
    );
    bench.assert_as_found("started by hand, then recovered");

    // And one that was removed.
    let bench = Bench::new().await;
    bench.killed_at("POST /containers/create", &shop()).await;
    bench.fake.state(|s| s.containers.retain(|c| c.id != DB_ID));
    let report = bench.recover().await;
    assert!(report.left_stopped().is_empty(), "{report:?}");
    assert!(bench.journal.recover().expect("journal").is_empty());
}

/// An engine that is not there when the daemon starts: the entry stays, and
/// is acted on the next time.
#[tokio::test]
async fn an_engine_that_is_not_there_keeps_its_entries_for_next_time() {
    let bench = Bench::new().await;
    bench.killed_at("POST /containers/create", &shop()).await;

    struct Nobody;
    impl Engines for Nobody {
        fn client<'a>(&'a self, _: &'a str) -> Pending<'a, Option<Client>> {
            Box::pin(async { None })
        }
    }
    let report = recover(&bench.journal, &Nobody, &NoHost, &bench.limits).await.expect("recover");
    assert_eq!(report.left_stopped().len(), 1, "{report:?}");
    assert!(!bench.journal.recover().expect("journal").is_empty(), "the entry was dropped");

    bench.recover().await;
    bench.assert_as_found("recovered once the engine was back");
}

// ---------------------------------------------------------------------------
// Being stopped, and things going wrong
// ---------------------------------------------------------------------------

/// Cancelled while waiting on each interruptible request in turn. The run
/// itself puts everything back before it returns.
#[tokio::test]
async fn cancelled_at_any_point_the_run_puts_everything_back_itself() {
    let full = BackupOptions { images: ImageMode::Full, ..shop() };
    for (what, hang, stall) in [
        ("exporting an image", Some("GET /images/get"), false),
        ("asking for the volume", Some("/archive"), false),
        ("halfway through the volume", None, true),
    ] {
        let bench = Bench::new().await;
        bench.fake.state(|s| {
            s.hang.extend(hang.map(str::to_string));
            s.archive_stall = stall;
        });
        let cancel = CancelToken::new();
        let stopper = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            stopper.cancel(CancelReason::Requested);
        });
        let outcome = tokio::time::timeout(Duration::from_secs(20), bench.back_up(&full, cancel))
            .await
            .unwrap_or_else(|_| panic!("cancelled while {what}: the run never returned"));
        assert_eq!(outcome.err(), Some(BackupError::Cancelled), "cancelled while {what}");
        bench.assert_as_found(&format!("cancelled while {what}"));
        assert!(
            !bench.staging().join(manifest::FILE_NAME).exists(),
            "cancelled while {what}: a manifest was written for half a backup"
        );
        if what == "exporting an image" {
            assert_eq!(bench.fake.changes(), Vec::<String>::new(), "nothing had been stopped yet");
        } else {
            assert!(bench
                .notices()
                .iter()
                .any(|n| matches!(n, Notice::Resumed { reason: ResumeReason::AfterFailure, .. })));
        }
    }
}

/// A time limit is a cancellation with another reason; the containers do not
/// care which.
#[tokio::test]
async fn a_time_limit_puts_everything_back_as_a_cancellation_does() {
    let bench = Bench::new().await;
    bench.fake.state(|s| s.archive_stall = true);
    let cancel = CancelToken::new();
    let stopper = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        stopper.cancel(CancelReason::Timeout);
    });
    let outcome = bench.back_up(&shop(), cancel).await;
    assert_eq!(outcome.err(), Some(BackupError::Cancelled));
    bench.assert_as_found("after a time limit");
}

/// The engine never says the container stopped. The run gives up after the
/// stop timeout and its grace, says so, and asks for the container to be
/// started — which is harmless to one that never stopped and essential to one
/// that did.
#[tokio::test]
async fn a_stop_the_engine_never_answers_is_given_up_on_and_undone() {
    let mut containers = fixture();
    containers[0].stop_timeout = None;
    let bench = Bench::with(containers).await;
    bench.fake.state(|s| s.hang.push(format!("POST /containers/{DB_ID}/stop")));
    let options = BackupOptions { stop_timeout_secs: 1, ..shop() };
    let outcome = bench.back_up(&options, CancelToken::new()).await;
    let Err(BackupError::Failed(message)) = outcome else {
        panic!("expected a failure, got {outcome:?}");
    };
    assert!(message.contains("shop-db-1 could not be stopped"), "{message}");
    assert!(message.contains("started again"), "{message}");
    assert!(
        bench.fake.changes().contains(&format!("POST /containers/{DB_ID}/start")),
        "the container was not asked to start: {:#?}",
        bench.fake.changes()
    );
    bench.assert_as_found("after a stop that was never answered");
    assert!(bench.fake.state(|s| s.created.is_empty()), "the copy went ahead regardless");
}

/// The copy of one volume fails. The container still comes back, the helper
/// still goes, and the backup says which volume it does not have.
#[tokio::test]
async fn a_volume_that_cannot_be_read_is_left_out_and_said_so() {
    let bench = Bench::new().await;
    bench.fake.state(|s| s.fail.push(("/archive".into(), 500, "input/output error".into())));
    let done = bench.back_up(&shop(), CancelToken::new()).await.expect("the backup");
    assert!(done.manifest.volumes.is_empty(), "the manifest offers a volume it does not have");
    assert_eq!(done.warnings.len(), 1, "{:?}", done.warnings);
    assert!(
        done.warnings[0].contains("The volume shop_db was not backed up"),
        "{:?}",
        done.warnings
    );
    let left: Vec<PathBuf> = std::fs::read_dir(bench.staging().join("volumes"))
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    assert!(left.is_empty(), "half a volume was left to be uploaded: {left:?}");
    assert!(bench.staging().join(manifest::FILE_NAME).is_file());
    bench.assert_as_found("after a volume that could not be read");
}

/// The engine refuses to start the container again. That is said, loudly,
/// and the journal keeps the entry so the next start tries once more.
#[tokio::test]
async fn a_container_that_will_not_start_again_is_reported_and_remembered() {
    let bench = Bench::new().await;
    let start = format!("POST /containers/{DB_ID}/start");
    bench.fake.state(|s| s.fail.push((start.clone(), 500, "port is already allocated".into())));
    let done = bench.back_up(&shop(), CancelToken::new()).await.expect("the backup");
    assert!(
        done.warnings.iter().any(|w| w.contains("shop-db-1 could not be started again")),
        "{:?}",
        done.warnings
    );
    assert!(bench
        .notices()
        .iter()
        .any(|n| matches!(n, Notice::LeftStopped { name, .. } if name == "shop-db-1")));
    let left = bench.journal.recover().expect("journal");
    assert_eq!(left.resume.len(), 1, "the entry was dropped: {left:?}");

    bench.fake.state(|s| s.fail.clear());
    let report = bench.recover().await;
    assert!(report.left_stopped().is_empty(), "{report:?}");
    bench.assert_as_found("recovered after a start that failed");
}

// ---------------------------------------------------------------------------
// What is never stopped, and what is refused
// ---------------------------------------------------------------------------

/// Two containers write to one volume and only one is in the job. The other
/// is never touched, and the run says the copy may be inconsistent.
#[tokio::test]
async fn a_container_outside_the_selection_is_never_stopped() {
    let mut containers = fixture();
    let mut other = FakeContainer::new(&"5".repeat(64), "reports", "alpine:3", true);
    other.volume = Some("shop_db".into());
    containers.push(other);
    let bench = Bench::with(containers).await;

    let done = bench.back_up(&shop(), CancelToken::new()).await.expect("the backup");
    assert!(
        done.warnings.iter().any(|w| w.contains("shop_db") && w.contains("reports")),
        "nothing said the volume is shared: {:?}",
        done.warnings
    );
    assert_eq!(bench.changes_outside(&own(DB_ID)), Vec::<String>::new());
    assert!(bench.container("reports").running);
    bench.assert_as_found("after a shared volume");
}

/// Stopping a `--rm` container deletes it. It is paused for the copy instead,
/// and resumed.
#[tokio::test]
async fn a_container_that_stopping_would_delete_is_paused_instead() {
    let mut containers = fixture();
    containers[2].volume = Some("oneshot_data".into());
    let bench = Bench::with(containers).await;
    bench.fake.state(|s| s.extra_volumes.push("oneshot_data".into()));
    let options = BackupOptions {
        select: vec![Selector::Container("oneshot".into())],
        ..BackupOptions::default()
    };
    let done = bench.back_up(&options, CancelToken::new()).await.expect("the backup");
    assert_eq!(done.manifest.volumes.len(), 1);
    let changes = bench.fake.changes();
    assert!(
        !changes.iter().any(|c| c.contains("/stop")),
        "a --rm container was stopped: {changes:#?}"
    );
    assert!(changes.contains(&format!("POST /containers/{ONESHOT_ID}/pause")));
    assert!(changes.contains(&format!("POST /containers/{ONESHOT_ID}/unpause")));
    bench.assert_as_found("after backing up a --rm container");
}

/// Paused, killed, recovered: the entry says paused, so it is unpaused.
#[tokio::test]
async fn a_paused_container_is_unpaused_by_recovery() {
    let mut containers = fixture();
    containers[3].volume = Some("cache_data".into());
    let bench = Bench::with(containers).await;
    bench.fake.state(|s| s.extra_volumes.push("cache_data".into()));
    let options = BackupOptions {
        select: vec![Selector::Container(HEXNAME.into())],
        consistency: Consistency::Pause,
        ..BackupOptions::default()
    };
    bench.killed_at("/archive", &options).await;
    assert!(bench.container(HEXNAME).paused, "the container was meant to be paused by now");
    let left = bench.journal.recover().expect("journal");
    assert_eq!(left.resume[0].kind, EntryKind::Paused);

    let report = bench.recover().await;
    assert!(report.left_stopped().is_empty(), "{report:?}");
    assert!(bench.fake.changes().contains(&format!("POST /containers/{HEXNAME_ID}/unpause")));
    bench.assert_as_found("paused, killed, recovered");
}

#[tokio::test]
async fn a_selection_that_matches_nothing_fails_without_touching_anything() {
    let bench = Bench::new().await;
    let options = BackupOptions {
        select: vec![Selector::ComposeProject("gone".into())],
        ..BackupOptions::default()
    };
    let outcome = bench.back_up(&options, CancelToken::new()).await;
    let Err(BackupError::Failed(message)) = outcome else {
        panic!("expected a failure, got {outcome:?}");
    };
    assert!(
        message.contains("None of the containers this job backs up exist any more"),
        "{message}"
    );
    assert_eq!(bench.fake.changes(), Vec::<String>::new());
    assert!(!bench.staging().join(manifest::FILE_NAME).exists());
}

/// Short of room is found out with everything still running, and the refusal
/// has the numbers in it.
#[tokio::test]
async fn too_little_room_is_refused_with_numbers_before_anything_is_stopped() {
    let bench = Bench::new().await;
    let outcome = bench.back_up_with(&shop(), CancelToken::new(), Some(10 * 1024 * 1024)).await;
    let Err(BackupError::Refused(message)) = outcome else {
        panic!("expected a refusal, got {outcome:?}");
    };
    // 48 MB of volume, 1 %, and 64 MB.
    assert!(message.contains("needs 112.5 MB free"), "{message}");
    assert!(message.contains("10.0 MB is available"), "{message}");
    assert!(message.contains("Nothing was stopped"), "{message}");
    assert_eq!(bench.fake.changes(), Vec::<String>::new());
    bench.assert_as_found("after a refusal");
}

/// The helper image is made from nothing when the caller names none, and
/// that happens before any container is stopped.
#[tokio::test]
async fn the_helper_image_is_built_locally_before_anything_is_stopped() {
    let bench = Bench::new().await;
    let _ = std::fs::remove_dir_all(bench.staging());
    std::fs::create_dir_all(bench.staging()).expect("staging");
    let done = back_up(BackupRequest {
        engine: &bench.engine,
        options: &shop(),
        host: TargetOs::Linux,
        staging: &bench.staging(),
        journal: &bench.journal,
        run_id: RUN.to_string(),
        journal_tags: BTreeMap::new(),
        cancel: CancelToken::new(),
        notify: backup::quiet(),
        limits: bench.limits.clone(),
        helper: HelperOptions::default(),
        free_bytes: Some(u64::MAX),
    })
    .await
    .expect("the backup");
    assert_eq!(done.manifest.volumes.len(), 1);
    let changes = bench.fake.changes();
    assert!(changes[0].starts_with("POST /images/create?fromSrc=-"), "{changes:#?}");
    assert!(
        changes[0].contains("repo=superbackup%2Fhelper")
            || changes[0].contains("repo=superbackup/helper")
    );
    assert!(changes[1].contains("/stop"), "{changes:#?}");
    assert!(
        !bench.fake.asked().iter().any(|(_, target)| target.contains("fromImage")),
        "something was pulled from a registry"
    );
    bench.assert_as_found("after building the helper image");
}
