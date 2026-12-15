//! A containers restore, carried out against a pretend engine.
//!
//! Nothing here talks to a real Docker engine. The engine is
//! [`FakeDocker`], in this process, and everything asked of it is on record
//! — so "the restore made exactly these and removed nothing" is an
//! assertion on a list.
//!
//! Each test first takes a real backup of the fixture (through the same
//! code a backup uses), and restores from the folder that wrote. What is
//! pinned:
//!
//! * **nothing that exists is removed or written over unless the request
//!   chose the option that says so and named the thing** — each conflict,
//!   both ways;
//! * a container's environment and a label's value go to the engine and
//!   **nowhere else**: no notice, result, error, plan or journal line;
//! * an archive with a name that leaves its folder **never reaches the
//!   engine**;
//! * **killed at any point** — the flow simply ceasing, as a crashed process
//!   does — the journal names everything the restore made, recovery starts
//!   again anything it stopped, and the clean-up removes only what carries
//!   the restore's label;
//! * **cancelled or failed**, a restore beside what is there leaves the
//!   engine as it found it, and a replace that had already removed
//!   something says exactly what is and is not there.

mod containers_support;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use containers_support::*;
use serde_json::Value;
use superbackup_core::containers::backup::{
    self, back_up, recover, BackupRequest, Engine, Engines, HelperOptions, Limits,
};
use superbackup_core::containers::docker::client::LABEL_RESTORE;
use superbackup_core::containers::docker::{Client, EngineProduct, TargetOs};
use superbackup_core::containers::host::{NoHost, Pending};
use superbackup_core::containers::journal::{Journal, MadeKind};
use superbackup_core::containers::manifest::Manifest;
use superbackup_core::containers::plan::{BackupOptions, ImageMode, Selector};
use superbackup_core::containers::powers::{Descriptions, Shown};
use superbackup_core::containers::restore::{
    self, extract_to_folder, left_things, look_at_left, outline, remove_left, resolve_only,
    ContainerRestoreOptions, OutlineContext, Presence, RestoreChoice, RestoreError, RestoreNotice,
    RestorePhase, RestorePlanReply, RestoreRequest, Restored, SafetyPlace,
};
use superbackup_core::engine::{CancelReason, CancelToken};

const BACKUP_RUN: &str = "0f6c1d0e-7a51-4d0b-9a55-1f2f6f7f0a11";
const RUN: &str = "7e57ab1e-0000-4000-8000-00000000cafe";

/// What the volume held when it was backed up.
fn volume_files() -> Vec<u8> {
    tar_of(&[("PG_VERSION", b"16\n"), ("base/1/rows", b"one row\nanother row\n")])
}

struct Bench {
    fake: FakeDocker,
    engine: Engine,
    root: PathBuf,
    journal: Journal,
    notices: Arc<Mutex<Vec<RestoreNotice>>>,
    limits: Limits,
    manifest: Manifest,
    /// How many changes the engine had seen when the backup was done.
    mark: usize,
    /// Where a volume is copied before a replace deletes it.
    safety: SafetyPlace,
    /// What the plan the restore is held to said of each container. `None`:
    /// whatever a plan made from the backup as it is right now says.
    shown: Option<Shown>,
    /// How many restores this bench has run: each is at its own time.
    runs: std::sync::atomic::AtomicUsize,
}

/// When every restore here says it ran: the files it keeps are named for it.
const STAMP: &str = "20261201-020007";

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Recovery's view of the machine: this one engine, and no other.
struct Only<'a>(&'a Engine);

impl Engines for Only<'_> {
    fn client<'a>(&'a self, endpoint: &'a str) -> Pending<'a, Option<Client>> {
        Box::pin(async move { (endpoint == self.0.url).then(|| self.0.client.clone()) })
    }
}

fn nobody_is_running(_: &str) -> bool {
    false
}

impl Bench {
    /// A backup that kept the image itself.
    async fn new() -> Bench {
        Bench::backed_up(ImageMode::Full).await
    }

    async fn backed_up(images: ImageMode) -> Bench {
        let fake = FakeDocker::start().await;
        fake.state(|s| {
            s.volume_data.insert("shop_db".into(), volume_files());
        });
        let client = Client::connect(fake.endpoint.clone()).await.expect("connect to the fake");
        let root =
            std::env::temp_dir().join(format!("sb-ct-restore-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(root.join("backup")).expect("backup folder");
        let engine = Engine {
            client,
            url: fake.url(),
            context: Some("fake".into()),
            product: EngineProduct::Unknown,
            label: "the fake engine".into(),
        };
        let journal = Journal::at(root.join("journal.jsonl"));
        let limits = Limits {
            stop_grace: Duration::from_millis(300),
            lifecycle: Duration::from_secs(5),
            listing: Duration::from_secs(5),
            usage: Duration::from_secs(5),
        };
        let options = BackupOptions {
            select: vec![Selector::ComposeProject("shop".into())],
            images,
            ..BackupOptions::default()
        };
        let done = back_up(BackupRequest {
            engine: &engine,
            options: &options,
            host: TargetOs::Linux,
            staging: &root.join("backup"),
            journal: &journal,
            run_id: BACKUP_RUN.to_string(),
            journal_tags: BTreeMap::new(),
            cancel: CancelToken::new(),
            notify: Arc::new(|_| {}),
            limits: limits.clone(),
            helper: HelperOptions { image: Some("alpine:3".into()), ..HelperOptions::default() },
            free_bytes: Some(u64::MAX),
        })
        .await
        .expect("the backup the restore is from");
        assert!(journal.recover().expect("journal").is_empty(), "the backup left a journal");
        // The volume's own entry in the listing is its data, not a second
        // volume of that name.
        fake.state(|s| s.volume_data.clear());
        let mark = fake.changes().len();
        let safety = SafetyPlace {
            dir: root.join("volumes-replaced"),
            stamp: STAMP.to_string(),
            free: Some(u64::MAX),
        };
        Bench {
            fake,
            engine,
            root,
            journal,
            notices: Arc::new(Mutex::new(Vec::new())),
            limits,
            manifest: done.manifest,
            mark,
            safety,
            shown: None,
            runs: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// The backup's descriptions of its containers, read and judged as a
    /// plan reads them.
    fn descriptions(&self) -> Descriptions {
        Descriptions::read(&self.backup(), &self.manifest, None)
    }

    /// The one container's recorded description, on disk.
    fn inspect_file(&self) -> PathBuf {
        let key = &self.manifest.containers[0].key;
        self.backup().join("containers").join(key).join("inspect.json")
    }

    /// Change the recorded description of the one container.
    fn rewrite_inspect(&self, change: impl FnOnce(&mut Value)) {
        let path = self.inspect_file();
        let mut document: Value =
            serde_json::from_slice(&std::fs::read(&path).expect("the description"))
                .expect("a document");
        change(&mut document);
        std::fs::write(&path, serde_json::to_vec_pretty(&document).expect("bytes"))
            .expect("written back");
    }

    /// The file the volume is copied to before a replace deletes it.
    fn safety_file(&self) -> PathBuf {
        self.safety.dir.join(format!("shop_db-before-restore-{STAMP}.tar"))
    }

    /// Every file under the folder safety copies go to.
    fn kept_files(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.safety.dir) else { return Vec::new() };
        let mut names: Vec<String> =
            entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    fn backup(&self) -> PathBuf {
        self.root.join("backup")
    }

    fn volume_tar(&self) -> PathBuf {
        let key = &self.manifest.volumes[0].key;
        self.backup().join("volumes").join(format!("{key}.tar"))
    }

    fn image_tar(&self) -> PathBuf {
        let key = &self.manifest.images[0].key;
        self.backup().join("images").join(format!("{key}.tar"))
    }

    /// The project is gone from the engine, as on a new computer: no
    /// container, no volume, no image, no network. Other people's things
    /// are still there.
    fn moved(&self) {
        self.fake.state(|s| {
            s.containers.retain(|c| c.name != "shop-db-1");
            s.removed_volumes.push("shop_db".into());
            s.hidden_images.push("postgres:16".into());
            s.images.retain(|i| i != "postgres:16");
            s.hidden_networks.push("shop_default".into());
            s.extra_volumes.push("keepme".into());
        });
    }

    async fn restore(
        &self,
        options: &ContainerRestoreOptions,
        consented: &[String],
    ) -> Result<Restored, RestoreError> {
        self.restore_with(options, consented, CancelToken::new()).await
    }

    async fn restore_with(
        &self,
        options: &ContainerRestoreOptions,
        consented: &[String],
        cancel: CancelToken,
    ) -> Result<Restored, RestoreError> {
        let notices = Arc::clone(&self.notices);
        let shown = self.shown.clone().unwrap_or_else(|| self.descriptions().shown());
        // The first restore runs at the time the plan was made; a later one
        // runs later, and keeps its copies under another name.
        let safety = match self.runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
            0 => self.safety.clone(),
            n => SafetyPlace { stamp: format!("{STAMP}-{n}"), ..self.safety.clone() },
        };
        restore::restore(RestoreRequest {
            engine: &self.engine,
            manifest: &self.manifest,
            staging: &self.backup(),
            options,
            only: None,
            consented,
            journal: &self.journal,
            run_id: RUN.to_string(),
            journal_tags: BTreeMap::from([
                ("job_id".to_string(), serde_json::json!("job-1")),
                ("job".to_string(), serde_json::json!("Shop containers")),
            ]),
            cancel,
            notify: Arc::new(move |notice| notices.lock().expect("notices").push(notice)),
            limits: self.limits.clone(),
            helper: HelperOptions { image: Some("alpine:3".into()), ..HelperOptions::default() },
            shown: &shown,
            safety: Some(&safety),
        })
        .await
    }

    /// What a restore would do, as the window is told it.
    async fn plan(&self, options: &ContainerRestoreOptions) -> RestorePlanReply {
        let surveyed = backup::survey(&self.engine, &self.limits).await.expect("survey");
        outline(
            &self.manifest,
            &surveyed.state,
            options,
            None,
            &OutlineContext {
                snapshot: "k0123456789abcdef",
                engine: &self.engine,
                same_engine: None,
                staging_dir: &self.root.join("staging"),
                staging_free: Some(u64::MAX),
                folder_exists: &|_| None,
                descriptions: Some(&self.descriptions()),
                safety: Some(&self.safety),
            },
        )
    }

    /// The keys a plan says the request must repeat.
    async fn consent(&self, options: &ContainerRestoreOptions) -> Vec<String> {
        self.plan(options).await.replaces.into_iter().map(|row| row.key).collect()
    }

    /// Everything done to the engine since the backup.
    fn changes(&self) -> Vec<String> {
        self.fake.changes().into_iter().skip(self.mark).collect()
    }

    fn notices(&self) -> Vec<RestoreNotice> {
        self.notices.lock().expect("notices").clone()
    }

    fn phases(&self) -> Vec<RestorePhase> {
        let mut phases = Vec::new();
        for notice in self.notices() {
            if let RestoreNotice::Phase { phase, .. } = notice {
                if phases.last() != Some(&phase) {
                    phases.push(phase);
                }
            }
        }
        phases
    }

    /// Everything on the engine that carries this restore's label.
    fn labelled(&self) -> BTreeSet<String> {
        self.fake.state(|s| {
            let mut found = BTreeSet::new();
            for c in &s.containers {
                if c.labels.get(LABEL_RESTORE).map(String::as_str) == Some(RUN) {
                    found.insert(format!("container {}", c.name));
                }
            }
            for (name, labels) in &s.made_volumes {
                if labels.get(LABEL_RESTORE).map(String::as_str) == Some(RUN) {
                    found.insert(format!("volume {name}"));
                }
            }
            for network in &s.made_networks {
                if network["Labels"][LABEL_RESTORE] == RUN {
                    found.insert(format!("network {}", network["Name"].as_str().unwrap_or("")));
                }
            }
            found
        })
    }

    fn helpers_left(&self) -> Vec<String> {
        self.fake.state(|s| {
            s.containers
                .iter()
                .filter(|c| c.name.starts_with("superbackup-helper"))
                .map(|c| c.name.clone())
                .collect()
        })
    }

    fn container(&self, name: &str) -> FakeContainer {
        self.fake.container(name).unwrap_or_else(|| panic!("{name} is gone"))
    }

    fn journal_text(&self) -> String {
        std::fs::read_to_string(self.journal.path()).unwrap_or_default()
    }

    /// Nothing in the journal, and nothing of the restore's on the engine.
    fn assert_nothing_left(&self, what: &str) {
        let left = self.journal.recover().expect("read the journal");
        assert!(left.is_empty(), "{what}: the journal still holds {left:?}");
        assert_eq!(self.labelled(), BTreeSet::new(), "{what}: something of the restore's is left");
        assert_eq!(self.helpers_left(), Vec::<String>::new(), "{what}: a helper is left");
    }

    /// The things that were on the engine before, and are nobody's to touch.
    fn assert_others_untouched(&self, what: &str) {
        assert!(!self.container("scratch").running, "{what}: a stopped container was started");
        assert!(self.container("oneshot").running, "{what}: the --rm container is gone");
        assert!(self.container(HEXNAME).running, "{what}: an unrelated container was stopped");
        for id in [SCRATCH_ID, ONESHOT_ID, HEXNAME_ID] {
            let touched: Vec<String> =
                self.changes().into_iter().filter(|line| line.contains(id)).collect();
            assert!(touched.is_empty(), "{what}: {touched:?}");
        }
    }

    /// Stop the flow dead while it waits on a request containing `at`.
    /// `after`: the engine carries the request out first and then never
    /// answers.
    async fn killed(
        &self,
        options: &ContainerRestoreOptions,
        consented: &[String],
        at: &str,
        after: bool,
    ) {
        self.fake.state(|s| {
            if after {
                s.hang_after.push(at.to_string());
            } else {
                s.hang.push(at.to_string());
            }
        });
        let outcome =
            tokio::time::timeout(Duration::from_millis(900), self.restore(options, consented))
                .await;
        assert!(
            outcome.is_err(),
            "the flow was meant to still be waiting on `{at}` when it was killed: {outcome:?}"
        );
        self.fake.state(|s| {
            s.hang.clear();
            s.hang_after.clear();
        });
    }

    async fn recover(&self) -> backup::RecoveryReport {
        recover(&self.journal, &Only(&self.engine), &NoHost, &self.limits).await.expect("recover")
    }
}

fn as_new() -> ContainerRestoreOptions {
    ContainerRestoreOptions::default()
}

fn replace() -> ContainerRestoreOptions {
    ContainerRestoreOptions { choice: RestoreChoice::Replace, ..ContainerRestoreOptions::default() }
}

fn carries_no_secret(what: &str, text: &str) {
    assert!(!text.contains(ENGINE_SECRET), "{what} carries a container's secret: {text}");
}

fn removals(changes: &[String]) -> Vec<String> {
    changes
        .iter()
        // A helper is this run's own, made and removed by it.
        .filter(|line| line.starts_with("DELETE") && !line.contains(MADE_PREFIX))
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------
// Beside what is there
// ---------------------------------------------------------------------------

#[tokio::test]
async fn restoring_beside_what_is_there_adds_a_copy_and_touches_nothing_that_exists() {
    let bench = Bench::new().await;
    let done = bench.restore(&as_new(), &[]).await.expect("the restore");

    // What it made, and under which names.
    let made: Vec<(String, String, Option<String>)> =
        done.made.iter().map(|m| (m.kind.clone(), m.name.clone(), m.from.clone())).collect();
    assert_eq!(
        made,
        vec![
            ("volume".to_string(), "shop_db-restored".to_string(), Some("shop_db".to_string())),
            (
                "container".to_string(),
                "shop-db-1-restored".to_string(),
                Some("shop-db-1".to_string())
            ),
        ]
    );
    assert!(done.removed.is_empty() && done.started.is_empty(), "{done:?}");

    // The volume holds exactly what the backup held.
    let received = bench.fake.state(|s| s.received.get("shop_db-restored").cloned());
    assert_eq!(received, Some(std::fs::read(bench.volume_tar()).expect("the volume's archive")));
    assert_eq!(
        tar_files(&received.expect("received"))
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        vec!["PG_VERSION", "base/1/rows"]
    );

    // The container is the one that was backed up: its environment went to
    // the engine, it mounts the *new* volume, and it is not the project's.
    let created = bench.fake.state(|s| s.created.last().cloned()).expect("a container was created");
    assert!(
        created["Env"].to_string().contains(ENGINE_SECRET),
        "the environment is what restores the container: {created}"
    );
    assert_eq!(created["HostConfig"]["Binds"], serde_json::json!(["shop_db-restored:/data"]));
    assert_eq!(created["Labels"][LABEL_RESTORE], RUN);
    assert!(
        created["Labels"].get("com.docker.compose.project").is_none(),
        "a copy beside the original is not the Compose project's: {created}"
    );
    let copy = bench.container("shop-db-1-restored");
    assert!(!copy.running, "nothing is started unless it is asked for");

    // Nothing that was there was touched.
    let changes = bench.changes();
    assert_eq!(removals(&changes), Vec::<String>::new(), "{changes:?}");
    assert!(!changes.iter().any(|c| c.contains(DB_ID)), "{changes:?}");
    assert!(bench.container("shop-db-1").running);
    bench.assert_others_untouched("restored beside");
    assert_eq!(bench.helpers_left(), Vec::<String>::new());
    assert!(
        bench.journal.recover().expect("journal").is_empty(),
        "a finished restore owes nothing"
    );

    // And none of it was told to anyone.
    carries_no_secret("the result", &format!("{done:?}"));
    carries_no_secret("the result as JSON", &serde_json::to_string(&done).expect("json"));
    carries_no_secret("the notices", &format!("{:?}", bench.notices()));
    assert_eq!(bench.phases(), vec![RestorePhase::Volumes, RestorePhase::Containers]);
}

#[tokio::test]
async fn nothing_is_started_unless_asked_and_a_taken_port_leaves_it_stopped() {
    let bench = Bench::new().await;
    // The original is running and holds 5432.
    let options = ContainerRestoreOptions { start: true, ..as_new() };
    let plan = bench.plan(&options).await;
    assert_eq!(plan.left_stopped, vec!["shop-db-1-restored"]);
    assert!(plan.starts.is_empty());
    let row = plan.items.iter().find(|i| i.name == "shop-db-1-restored" && i.kind == "container");
    assert_eq!(row.expect("the container's row").detail, "created, not started");
    let port = plan.checks.iter().find(|c| c.code == "port").expect("a port line");
    assert_eq!(port.level, "warning");
    assert_eq!(
        port.choices.iter().map(|c| c.option.as_str()).collect::<Vec<_>>(),
        vec!["ports", "start=false"]
    );
    let done = bench.restore(&options, &[]).await.expect("the restore");
    assert!(done.started.is_empty(), "{done:?}");
    assert_eq!(done.not_started.len(), 1);
    assert_eq!(done.not_started[0].name, "shop-db-1-restored");
    assert!(!bench.container("shop-db-1-restored").running);
    assert!(!bench.changes().iter().any(|c| c.contains("/start")));
}

#[tokio::test]
async fn a_port_published_elsewhere_lets_the_copy_start() {
    let bench = Bench::new().await;
    let options =
        ContainerRestoreOptions { start: true, ports: BTreeMap::from([(5432, 15432)]), ..as_new() };
    let plan = bench.plan(&options).await;
    assert_eq!(plan.starts, vec!["shop-db-1-restored"]);
    // And its row does not say "not started" beside that.
    let row = plan.items.iter().find(|i| i.name == "shop-db-1-restored" && i.kind == "container");
    assert_eq!(row.expect("the container's row").detail, "created, then started");
    let done = bench.restore(&options, &[]).await.expect("the restore");
    assert_eq!(done.started, vec!["shop-db-1-restored"]);
    assert!(bench.container("shop-db-1-restored").running);
    let created = bench.fake.state(|s| s.created.last().cloned()).expect("created");
    assert_eq!(created["HostConfig"]["PortBindings"]["5432/tcp"][0]["HostPort"], "15432");
    assert_eq!(
        bench.phases(),
        vec![RestorePhase::Volumes, RestorePhase::Containers, RestorePhase::Start]
    );
}

#[tokio::test]
async fn no_choice_but_replace_removes_anything_even_when_everything_is_named() {
    // Every key a replace would need, handed to requests that are not one.
    let everything = vec![
        "container:shop-db-1".to_string(),
        "volume:shop_db".to_string(),
        "image:postgres:16".to_string(),
    ];
    for choice in [RestoreChoice::AsNew, RestoreChoice::VolumesOnly, RestoreChoice::ImagesOnly] {
        let bench = Bench::new().await;
        let options = ContainerRestoreOptions { choice, ..as_new() };
        assert!(!options.replaces_existing());
        bench.restore(&options, &everything).await.expect("the restore");
        let changes = bench.changes();
        assert_eq!(removals(&changes), Vec::<String>::new(), "{choice:?}: {changes:?}");
        assert!(!changes.iter().any(|c| c.contains("/stop")), "{choice:?}: {changes:?}");
        assert!(bench.container("shop-db-1").running, "{choice:?}");
        assert!(
            bench.fake.state(|s| s.removed_volumes.is_empty()),
            "{choice:?}: a volume was deleted"
        );
        bench.assert_others_untouched(&format!("{choice:?}"));
    }
}

// ---------------------------------------------------------------------------
// Replace
// ---------------------------------------------------------------------------

#[tokio::test]
async fn replace_needs_the_choice_and_the_names_of_what_it_removes() {
    let bench = Bench::new().await;
    let plan = bench.plan(&replace()).await;
    assert_eq!(
        plan.replaces.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(),
        vec!["container:shop-db-1", "volume:shop_db"]
    );
    assert!(plan.refusal.is_none(), "a plan that is only shown is not refused: {plan:?}");
    assert!(plan.checks.iter().any(|c| c.level == "destructive" && c.code == "name"));
    assert!(plan.checks.iter().any(|c| c.level == "destructive" && c.code == "volume"));

    // The choice alone is not enough.
    let refused = bench.restore(&replace(), &[]).await.expect_err("nothing was named");
    let RestoreError::Refused(sentence) = &refused else { panic!("{refused:?}") };
    assert!(sentence.starts_with("Nothing was changed."), "{sentence}");
    assert!(
        sentence.contains("container shop-db-1") && sentence.contains("volume shop_db"),
        "{sentence}"
    );
    assert_eq!(bench.changes(), Vec::<String>::new(), "a refusal touches nothing");

    // Naming one of two is not enough either, and says which is missing.
    let refused = bench
        .restore(&replace(), &["container:shop-db-1".to_string()])
        .await
        .expect_err("the volume was not named");
    let RestoreError::Refused(sentence) = &refused else { panic!("{refused:?}") };
    assert!(sentence.contains("volume shop_db") && !sentence.contains("container"), "{sentence}");
    assert_eq!(bench.changes(), Vec::<String>::new());
    assert!(bench.container("shop-db-1").running);
    assert!(bench.journal.recover().expect("journal").is_empty());
}

#[tokio::test]
async fn a_replace_that_was_asked_for_puts_the_backup_in_place_of_what_was_there() {
    let bench = Bench::new().await;
    let options = ContainerRestoreOptions { start: true, ..replace() };
    let consent = bench.consent(&options).await;
    let done = bench.restore(&options, &consent).await.expect("the replace");

    let changes = bench.changes();
    let at = |part: &str| {
        changes
            .iter()
            .position(|c| c.contains(part))
            .unwrap_or_else(|| panic!("no `{part}` in {changes:?}"))
    };
    // Stopped, removed, the volume deleted — and only then anything made.
    let stop = at(&format!("POST /containers/{DB_ID}/stop"));
    let remove = at(&format!("DELETE /containers/{DB_ID}"));
    let delete = at("DELETE /volumes/shop_db");
    let create = at("POST /volumes/create");
    assert!(stop < remove && remove < delete && delete < create, "{changes:?}");
    assert!(
        !changes[remove].contains("force"),
        "an existing container is never killed, only removed once stopped: {}",
        changes[remove]
    );
    assert_eq!(
        done.removed.iter().map(|r| format!("{} {}", r.kind, r.name)).collect::<Vec<_>>(),
        vec!["container shop-db-1", "volume shop_db"]
    );
    assert_eq!(
        done.made.iter().map(|r| format!("{} {}", r.kind, r.name)).collect::<Vec<_>>(),
        vec!["volume shop_db", "container shop-db-1"]
    );
    // The new one has the old one's name, is the project's, and runs.
    let new = bench.container("shop-db-1");
    assert!(new.id.starts_with(MADE_PREFIX), "it is a new container");
    assert_eq!(new.labels.get("com.docker.compose.project").map(String::as_str), Some("shop"));
    assert!(new.running);
    assert_eq!(done.started, vec!["shop-db-1"]);
    assert_eq!(
        bench.fake.state(|s| s.received.get("shop_db").cloned()),
        Some(std::fs::read(bench.volume_tar()).expect("archive"))
    );
    bench.assert_others_untouched("replaced");
    assert!(bench.journal.recover().expect("journal").is_empty());
    carries_no_secret("the result", &serde_json::to_string(&done).expect("json"));
    carries_no_secret("the notices", &format!("{:?}", bench.notices()));
}

#[tokio::test]
async fn a_replace_refuses_when_the_engine_changed_after_the_plan_was_shown() {
    let bench = Bench::new().await;
    let consent = bench.consent(&replace()).await;
    // Somebody adds a second user of the volume in the meantime.
    bench.fake.state(|s| {
        let mut other = FakeContainer::new(&"5".repeat(64), "reporting", "alpine:3", false);
        other.volume = Some("shop_db".into());
        s.containers.push(other);
    });
    let refused = bench.restore(&replace(), &consent).await.expect_err("the volume is shared now");
    let RestoreError::Refused(sentence) = &refused else { panic!("{refused:?}") };
    assert!(sentence.contains("reporting"), "{sentence}");
    assert_eq!(bench.changes(), Vec::<String>::new());
    assert!(bench.container("shop-db-1").running);
}

// ---------------------------------------------------------------------------
// Volumes only, images only
// ---------------------------------------------------------------------------

#[tokio::test]
async fn volumes_only_makes_new_volumes_and_no_container() {
    let bench = Bench::new().await;
    let options = ContainerRestoreOptions { choice: RestoreChoice::VolumesOnly, ..as_new() };
    let done = bench.restore(&options, &[]).await.expect("volumes only");
    assert_eq!(done.made.len(), 1);
    assert_eq!(done.made[0].name, "shop_db-restored");
    let created: Vec<String> = bench
        .changes()
        .into_iter()
        .filter(|c| c.contains("/containers/create"))
        .filter(|c| !c.contains("superbackup-helper"))
        .collect();
    assert_eq!(created, Vec::<String>::new(), "no container is made for volumes only");
    assert!(bench.fake.state(|s| s.received.contains_key("shop_db-restored")));
}

#[tokio::test]
async fn replacing_a_volume_in_place_is_refused_while_a_container_uses_it() {
    let bench = Bench::new().await;
    let options = ContainerRestoreOptions {
        choice: RestoreChoice::VolumesOnly,
        replace_volumes: true,
        ..as_new()
    };
    let plan = bench.plan(&options).await;
    let blocked = plan.checks.iter().find(|c| c.level == "blocked").expect("a blocked line");
    assert_eq!(blocked.code, "volume");
    assert!(blocked.text.contains("shop-db-1"), "{}", blocked.text);
    assert!(plan.refusal.is_some());
    let refused = bench
        .restore(&options, &["volume:shop_db".to_string()])
        .await
        .expect_err("the volume is in use");
    assert!(matches!(refused, RestoreError::Refused(_)), "{refused:?}");
    assert_eq!(bench.changes(), Vec::<String>::new());
}

#[tokio::test]
async fn replacing_a_volume_nobody_uses_deletes_it_only_when_named() {
    let bench = Bench::new().await;
    bench.fake.state(|s| s.containers.retain(|c| c.name != "shop-db-1"));
    let options = ContainerRestoreOptions {
        choice: RestoreChoice::VolumesOnly,
        replace_volumes: true,
        ..as_new()
    };
    let refused = bench.restore(&options, &[]).await.expect_err("not named");
    assert!(matches!(refused, RestoreError::Refused(_)), "{refused:?}");
    assert_eq!(bench.changes(), Vec::<String>::new());

    let done = bench.restore(&options, &["volume:shop_db".to_string()]).await.expect("replaced");
    assert_eq!(done.removed.len(), 1);
    assert_eq!(done.made[0].name, "shop_db");
    let changes = bench.changes();
    assert!(changes.iter().any(|c| c == "DELETE /volumes/shop_db"), "{changes:?}");
    assert!(bench.fake.state(|s| s.received.contains_key("shop_db")));
}

#[tokio::test]
async fn images_only_loads_what_is_missing_and_nothing_else() {
    let bench = Bench::new().await;
    let options = ContainerRestoreOptions { choice: RestoreChoice::ImagesOnly, ..as_new() };

    // The image is there: nothing to do, and nothing is done.
    let plan = bench.plan(&options).await;
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
    let done = bench.restore(&options, &[]).await.expect("nothing to do");
    assert!(done.images.is_empty());
    assert_eq!(bench.changes(), Vec::<String>::new());

    // The image is gone: it is loaded from the backup.
    bench.fake.state(|s| {
        s.hidden_images.push("postgres:16".into());
        s.images.retain(|i| i != "postgres:16");
    });
    let done = bench.restore(&options, &[]).await.expect("loaded");
    assert_eq!(done.images, vec!["postgres:16"]);
    assert_eq!(bench.fake.state(|s| s.loaded.clone()), vec![vec!["postgres:16".to_string()]]);
    let changes = bench.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(changes[0].starts_with("POST /images/load"), "{changes:?}");
    assert_eq!(bench.phases(), vec![RestorePhase::Images]);
}

// ---------------------------------------------------------------------------
// Onto an engine that has none of it
// ---------------------------------------------------------------------------

#[tokio::test]
async fn onto_an_engine_without_the_project_everything_comes_back_under_its_own_name() {
    let bench = Bench::new().await;
    bench.moved();
    let options = ContainerRestoreOptions { start: true, ..as_new() };
    let plan = bench.plan(&options).await;
    assert_eq!(
        plan.steps.iter().map(|s| s.kind.as_str()).collect::<Vec<_>>(),
        vec![
            "stage",
            "load_image",
            "create_network",
            "create_volume",
            "fill_volume",
            "create_container",
            "start"
        ]
    );
    assert!(plan.replaces.is_empty() && plan.refusal.is_none(), "{plan:?}");
    assert!(plan.items.iter().all(|i| i.sign == "+"), "{:?}", plan.items);

    let done = bench.restore(&options, &[]).await.expect("the restore");
    assert_eq!(
        done.made.iter().map(|r| format!("{} {}", r.kind, r.name)).collect::<Vec<_>>(),
        vec!["network shop_default", "volume shop_db", "container shop-db-1"]
    );
    assert!(done.made.iter().all(|r| r.from.is_none()), "nothing was renamed: {done:?}");
    assert_eq!(done.images, vec!["postgres:16"]);
    assert_eq!(done.started, vec!["shop-db-1"]);
    // Under its own name it is the project's again.
    let back = bench.container("shop-db-1");
    assert_eq!(back.labels.get("com.docker.compose.project").map(String::as_str), Some("shop"));
    assert_eq!(back.volume.as_deref(), Some("shop_db"));
    let network = bench.fake.state(|s| s.made_networks[0].clone());
    assert_eq!(network["Name"], "shop_default");
    assert_eq!(network["IPAM"]["Config"][0]["Subnet"], "172.20.0.0/16");
    assert_eq!(
        bench.phases(),
        vec![
            RestorePhase::Images,
            RestorePhase::Networks,
            RestorePhase::Volumes,
            RestorePhase::Containers,
            RestorePhase::Start
        ]
    );
    assert_eq!(removals(&bench.changes()), Vec::<String>::new());
    bench.assert_others_untouched("restored onto a new engine");
    assert!(bench.fake.state(|s| !s.removed_volumes.contains(&"keepme".to_string())));
    assert!(bench.journal.recover().expect("journal").is_empty());
    carries_no_secret("the result", &serde_json::to_string(&done).expect("json"));
    carries_no_secret("the notices", &format!("{:?}", bench.notices()));
}

#[tokio::test]
async fn a_network_whose_addresses_are_taken_is_made_with_others_and_that_is_said() {
    let bench = Bench::new().await;
    bench.moved();
    bench.fake.state(|s| s.refuse_subnets = true);
    let done = bench.restore(&as_new(), &[]).await.expect("the restore");
    let network = bench.fake.state(|s| s.made_networks[0].clone());
    assert!(
        network["IPAM"]["Config"].as_array().is_none_or(|config| config.is_empty()),
        "{network}"
    );
    assert!(
        done.warnings.iter().any(|w| w.contains("shop_default") && w.contains("address range")),
        "{:?}",
        done.warnings
    );
}

#[tokio::test]
async fn an_image_kept_by_name_only_is_downloaded_only_when_the_request_allows_it() {
    let bench = Bench::backed_up(ImageMode::ReferenceOnly).await;
    assert!(!bench.manifest.images[0].archived, "the backup kept the name only");
    bench.moved();

    let plan = bench.plan(&as_new()).await;
    let image = plan.checks.iter().find(|c| c.code == "image").expect("an image line");
    assert_eq!(image.level, "blocked");
    assert_eq!(image.choices[0].option, "pull=true");
    assert!(plan.refusal.as_deref().is_some_and(|r| r.contains("postgres:16")), "{plan:?}");

    let refused = bench.restore(&as_new(), &[]).await.expect_err("downloading was not allowed");
    let RestoreError::Refused(sentence) = &refused else { panic!("{refused:?}") };
    assert!(sentence.contains("postgres:16") && sentence.contains("download"), "{sentence}");
    assert_eq!(bench.changes(), Vec::<String>::new());

    let allowed = ContainerRestoreOptions { pull: true, ..as_new() };
    let plan = bench.plan(&allowed).await;
    assert!(plan.refusal.is_none(), "{plan:?}");
    assert!(plan.steps.iter().any(|s| s.kind == "pull_image"));
    let done = bench.restore(&allowed, &[]).await.expect("pulled and restored");
    let changes = bench.changes();
    let pull = changes.iter().find(|c| c.contains("/images/create")).expect("a pull");
    // By digest: the name may mean another image on the registry by now.
    assert!(pull.contains("fromImage=postgres") && pull.contains("sha256"), "{pull}");
    assert_eq!(done.images.len(), 1);
    assert!(bench.fake.container("shop-db-1").is_some());
}

#[tokio::test]
async fn an_image_that_is_nowhere_blocks_the_restore_before_anything_is_touched() {
    let mut bench = Bench::backed_up(ImageMode::ReferenceOnly).await;
    bench.moved();
    // No registry has it either.
    bench.manifest.images[0].pullable = false;
    bench.manifest.images[0].digests.clear();
    let plan = bench.plan(&ContainerRestoreOptions { pull: true, ..as_new() }).await;
    assert!(plan.checks.iter().any(|c| c.code == "image" && c.level == "blocked"), "{plan:?}");
    let refused = bench
        .restore(&ContainerRestoreOptions { pull: true, ..as_new() }, &[])
        .await
        .expect_err("there is no image to make it from");
    assert!(matches!(refused, RestoreError::Refused(_)), "{refused:?}");
    assert_eq!(bench.changes(), Vec::<String>::new());
}

// ---------------------------------------------------------------------------
// The plan, as the window is told it
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_plan_says_what_is_made_kept_and_refused_and_carries_no_value() {
    let bench = Bench::new().await;
    let before = bench.fake.changes().len();
    let plan = bench.plan(&as_new()).await;
    let rows: Vec<(String, String, String, Option<String>)> = plan
        .items
        .iter()
        .map(|i| (i.sign.clone(), i.kind.clone(), i.name.clone(), i.from.clone()))
        .collect();
    let row = |sign: &str, kind: &str, name: &str, from: Option<&str>| {
        (sign.to_string(), kind.to_string(), name.to_string(), from.map(str::to_string))
    };
    assert_eq!(
        rows,
        vec![
            row("+", "volume", "shop_db-restored", Some("shop_db")),
            row("+", "container", "shop-db-1-restored", Some("shop-db-1")),
            row("=", "image", "postgres:16", None),
            row("=", "network", "shop_default", None),
        ]
    );
    assert!(plan.replaces.is_empty() && plan.refusal.is_none());
    assert!(plan.same_engine);
    // Each taken name says so, and offers the other way.
    for code in ["name", "volume"] {
        let line = plan.checks.iter().find(|c| c.code == code).expect(code);
        assert_eq!(line.level, "info", "{line:?}");
        assert_eq!(line.choices[0].option, "choice=replace");
    }
    assert!(plan.checks.iter().any(|c| c.code == "space" && c.level == "ok"));
    assert!(plan.staging_bytes > 64 * 1024 * 1024);
    carries_no_secret("the plan", &serde_json::to_string(&plan).expect("json"));
    carries_no_secret("the plan", &format!("{plan:?}"));
    assert_eq!(bench.fake.changes().len(), before, "a plan changes nothing");
}

#[tokio::test]
async fn a_plan_for_another_engine_says_so_and_a_full_disk_blocks_it() {
    let mut bench = Bench::new().await;
    bench.manifest.engine.endpoint = "npipe:////./pipe/docker_engine".into();
    bench.manifest.engine.product = "Docker Desktop".into();
    bench.manifest.engine.arch = "arm64".into();
    let surveyed = backup::survey(&bench.engine, &bench.limits).await.expect("survey");
    let plan = outline(
        &bench.manifest,
        &surveyed.state,
        &as_new(),
        None,
        &OutlineContext {
            snapshot: "k0123456789abcdef",
            engine: &bench.engine,
            same_engine: None,
            staging_dir: &bench.root.join("staging"),
            staging_free: Some(1024),
            folder_exists: &|_| None,
            descriptions: None,
            safety: None,
        },
    );
    assert!(!plan.same_engine);
    assert_eq!(plan.backed_up_on.label, "Docker Desktop");
    assert_eq!(plan.restoring_to.as_ref().map(|e| e.label.as_str()), Some("the fake engine"));
    let engine: Vec<&str> =
        plan.checks.iter().filter(|c| c.code == "engine").map(|c| c.level.as_str()).collect();
    assert!(engine.contains(&"warning"), "a different architecture is a warning: {plan:?}");
    assert!(engine.contains(&"info"), "a different engine is said: {plan:?}");
    let space = plan.checks.iter().find(|c| c.code == "space" && c.level == "blocked");
    assert!(space.is_some(), "{plan:?}");
    assert!(plan.refusal.as_deref().is_some_and(|r| r.contains("free")), "{plan:?}");
}

#[tokio::test]
async fn a_name_the_backup_does_not_hold_is_a_mistake_not_a_restore_of_nothing() {
    let bench = Bench::new().await;
    let identity = bench.manifest.containers[0].identity.clone();
    assert_eq!(resolve_only(&bench.manifest, &[]).expect("none"), None);
    assert_eq!(
        resolve_only(&bench.manifest, &["shop-db-1".to_string()]).expect("by name"),
        Some(vec![identity.clone()])
    );
    assert_eq!(
        resolve_only(&bench.manifest, &[identity.clone(), "shop-db-1".to_string()]).expect("both"),
        Some(vec![identity])
    );
    let wrong = resolve_only(&bench.manifest, &["shop-web-1".to_string()]).expect_err("unknown");
    assert!(wrong.contains("shop-web-1") && wrong.contains("shop-db-1"), "{wrong}");
}

// ---------------------------------------------------------------------------
// A volume that is not this run's is never filled
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_volume_that_appeared_since_the_plan_is_never_written_into() {
    let bench = Bench::new().await;
    // There, and not in the listing the plan was made from: somebody made
    // it between the two. An engine asked to create it answers "created".
    bench.fake.state(|s| {
        s.volume_data.insert("shop_db-restored".into(), b"somebody else's".to_vec());
    });
    let failed = bench.restore(&as_new(), &[]).await.expect_err("the name is taken now");
    let RestoreError::Failed { message, left } = &failed else { panic!("{failed:?}") };
    assert!(message.contains("shop_db-restored") && message.contains("not touched"), "{message}");
    assert!(left.is_empty() && left.undone, "{left:?}");
    let changes = bench.changes();
    assert!(!changes.iter().any(|c| c.starts_with("PUT")), "nothing was unpacked: {changes:?}");
    assert!(!changes.iter().any(|c| c.starts_with("DELETE /volumes")), "{changes:?}");
    assert!(bench.fake.state(|s| s.received.is_empty()), "somebody else's volume was written into");
    bench.assert_nothing_left("a volume appeared");
}

// ---------------------------------------------------------------------------
// Hostile archives
// ---------------------------------------------------------------------------

fn hostile_archives() -> Vec<(&'static str, Vec<u8>)> {
    let truncated = {
        let mut whole = tar_of(&[("big", &[b'x'; 4096][..])]);
        whole.truncate(512 + 100);
        whole
    };
    vec![
        ("an absolute name", tar_of(&[("/etc/cron.d/planted", b"x")])),
        ("a drive", tar_of(&[("C:\\Windows\\planted", b"x")])),
        ("a name that climbs out", tar_of(&[("../../planted", b"x")])),
        ("a name that climbs out half-way", tar_of(&[("data/../../planted", b"x")])),
        ("a hard link to somewhere else", tar_with(&[("inside", b'1', "../../etc/shadow", b"")])),
        (
            "a file beneath a link",
            tar_with(&[("door", b'2', "/etc", b""), ("door/planted", b'0', "", b"x")]),
        ),
        ("an archive that stops half-way", truncated),
        ("something that is not an archive", b"this is not a tar at all".repeat(64)),
    ]
}

#[tokio::test]
async fn an_archive_with_a_name_that_leaves_its_folder_never_reaches_the_engine() {
    for (what, archive) in hostile_archives() {
        let bench = Bench::new().await;
        std::fs::write(bench.volume_tar(), &archive).expect("plant the archive");
        let failed = bench.restore(&as_new(), &[]).await.expect_err(what);
        let RestoreError::Failed { message, left } = &failed else { panic!("{what}: {failed:?}") };
        assert!(message.contains("was not given to the engine"), "{what}: {message}");
        assert!(!message.contains("planted") && !message.contains("shadow"), "{what}: {message}");
        let changes = bench.changes();
        assert!(!changes.iter().any(|c| c.starts_with("PUT")), "{what}: {changes:?}");
        assert!(bench.fake.state(|s| s.received.is_empty()), "{what}: the engine was sent it");
        // And the volume that was made for it is gone again.
        assert!(left.undone && left.is_empty(), "{what}: {left:?}");
        bench.assert_nothing_left(what);
        assert!(bench.container("shop-db-1").running, "{what}");
        bench.assert_others_untouched(what);
    }
}

#[tokio::test]
async fn a_hostile_image_archive_is_not_loaded() {
    let bench = Bench::new().await;
    bench.moved();
    std::fs::write(bench.image_tar(), tar_of(&[("../../planted", b"x")])).expect("plant");
    let failed = bench.restore(&as_new(), &[]).await.expect_err("the image archive is hostile");
    let RestoreError::Failed { message, .. } = &failed else { panic!("{failed:?}") };
    assert!(message.contains("was not given to the engine"), "{message}");
    assert_eq!(bench.changes(), Vec::<String>::new(), "it was the first step");
    assert!(bench.fake.state(|s| s.loaded.is_empty()));
}

/// An image archive says what it is called, and an engine believes it. One
/// that carries a name the backup's own list does not have for that image
/// cannot be stopped from here — the name is given when it is loaded — and
/// is not passed over in silence.
#[tokio::test]
async fn an_image_archive_that_names_more_than_the_backup_lists_is_said() {
    let bench = Bench::new().await;
    bench.moved();
    std::fs::write(bench.image_tar(), saved_image(&["postgres:16", "nginx:latest"]))
        .expect("an archive that carries a second name");
    let done = bench.restore(&as_new(), &[]).await.expect("restored");
    let said: Vec<&String> = done.warnings.iter().filter(|w| w.contains("nginx:latest")).collect();
    assert_eq!(said.len(), 1, "{:?}", done.warnings);
    assert!(said[0].contains("the image postgres:16 also carried"), "{}", said[0]);
    assert!(!said[0].contains("postgres:16,"), "its own name is not a stranger: {}", said[0]);

    // An honest archive says nothing of the kind.
    let bench = Bench::new().await;
    bench.moved();
    let done = bench.restore(&as_new(), &[]).await.expect("restored");
    assert!(!done.warnings.iter().any(|w| w.contains("also carried")), "{:?}", done.warnings);
}

#[tokio::test]
async fn links_and_devices_are_the_engine_s_to_unpack_and_the_devices_are_mentioned() {
    let bench = Bench::new().await;
    let archive = tar_with(&[
        ("data", b'0', "", b"x"),
        ("current", b'2', "/var/lib/elsewhere", b""),
        ("up", b'2', "../outside", b""),
        ("null", b'3', "", b""),
    ]);
    std::fs::write(bench.volume_tar(), &archive).expect("write the archive");
    let done = bench.restore(&as_new(), &[]).await.expect("an ordinary volume");
    assert_eq!(
        bench.fake.state(|s| s.received.get("shop_db-restored").cloned()),
        Some(archive),
        "the engine was sent the archive as it is"
    );
    assert!(done.warnings.iter().any(|w| w.contains("device")), "{:?}", done.warnings);
}

// ---------------------------------------------------------------------------
// Failing, and being stopped
// ---------------------------------------------------------------------------

#[tokio::test]
async fn what_the_engine_says_about_a_container_is_struck_of_its_values() {
    let bench = Bench::new().await;
    bench.fake.state(|s| {
        s.fail.push((
            "create?name=shop-db-1-restored".into(),
            400,
            format!("invalid environment variable: POSTGRES_PASSWORD={ENGINE_SECRET}"),
        ));
    });
    let failed = bench.restore(&as_new(), &[]).await.expect_err("the engine refused");
    let RestoreError::Failed { message, left } = &failed else { panic!("{failed:?}") };
    carries_no_secret("the error", message);
    carries_no_secret("the error", &failed.to_string());
    assert!(message.contains("shop-db-1-restored") && message.contains("[hidden]"), "{message}");
    // Beside what is there, a failure takes away what it made.
    assert!(left.undone && left.is_empty(), "{left:?}");
    let changes = bench.changes();
    assert!(changes.iter().any(|c| c == "DELETE /volumes/shop_db-restored"), "{changes:?}");
    bench.assert_nothing_left("failed beside");
    assert!(bench.container("shop-db-1").running);
    carries_no_secret("the notices", &format!("{:?}", bench.notices()));
}

#[tokio::test]
async fn a_cancelled_restore_beside_what_is_there_leaves_the_engine_as_it_found_it() {
    let bench = Bench::new().await;
    bench.moved();
    bench.fake.state(|s| s.hang.push("PUT /containers/".into()));
    let cancel = CancelToken::new();
    let stopper = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        stopper.cancel(CancelReason::Requested);
    });
    let stopped =
        tokio::time::timeout(Duration::from_secs(10), bench.restore_with(&as_new(), &[], cancel))
            .await
            .expect("a cancelled restore returns")
            .expect_err("it was cancelled");
    let RestoreError::Cancelled(left) = &stopped else { panic!("{stopped:?}") };
    assert!(left.undone && left.is_empty(), "{left:?}");
    assert!(stopped.to_string().contains("the engine is as it was"), "{stopped}");
    bench.assert_nothing_left("cancelled");
    assert!(bench.fake.state(|s| s.made_networks.is_empty()), "the network was left");
    bench.assert_others_untouched("cancelled");
}

#[tokio::test]
async fn a_replace_that_fails_after_removing_keeps_what_it_made_and_says_both() {
    let bench = Bench::new().await;
    let consent = bench.consent(&replace()).await;
    bench
        .fake
        .state(|s| s.fail.push(("create?name=shop-db-1".into(), 500, "no space left".into())));
    let failed = bench.restore(&replace(), &consent).await.expect_err("the container failed");
    let RestoreError::Failed { left, .. } = &failed else { panic!("{failed:?}") };
    assert_eq!(
        left.removed.iter().map(|r| format!("{} {}", r.kind, r.name)).collect::<Vec<_>>(),
        vec!["container shop-db-1", "volume shop_db"]
    );
    assert_eq!(
        left.made.iter().map(|r| format!("{} {}", r.kind, r.name)).collect::<Vec<_>>(),
        vec!["volume shop_db"]
    );
    assert!(!left.undone);
    let said = failed.to_string();
    assert!(
        said.contains("already removed the container shop-db-1")
            && said.contains("left the volume shop_db")
            && said.contains("Run the same restore again"),
        "{said}"
    );
    // The restored volume is all there is of that data now: it stays.
    assert_eq!(bench.labelled(), BTreeSet::from(["volume shop_db".to_string()]));
    assert!(bench.fake.state(|s| s.received.contains_key("shop_db")));
    // It was said; the journal is for runs that could say nothing.
    assert!(bench.journal.recover().expect("journal").is_empty());

    // Running it again finishes it.
    bench.fake.state(|s| s.fail.clear());
    let consent = bench.consent(&replace()).await;
    assert_eq!(consent, vec!["volume:shop_db"]);
    bench.restore(&replace(), &consent).await.expect("the second go");
    assert!(bench.fake.container("shop-db-1").is_some());
    assert!(bench.journal.recover().expect("journal").is_empty());
}

#[tokio::test]
async fn a_replace_that_cannot_remove_starts_what_it_stopped_and_removes_nothing() {
    let bench = Bench::new().await;
    let consent = bench.consent(&replace()).await;
    bench.fake.state(|s| s.fail.push((format!("DELETE /containers/{DB_ID}"), 500, "busy".into())));
    let failed = bench.restore(&replace(), &consent).await.expect_err("removal failed");
    let RestoreError::Failed { left, .. } = &failed else { panic!("{failed:?}") };
    assert!(left.is_empty() && left.undone, "{left:?}");
    let db = bench.container("shop-db-1");
    assert_eq!(db.id, DB_ID, "it is still the original");
    assert!(db.running, "what was stopped for the replace was started again");
    assert!(bench.fake.state(|s| s.removed_volumes.is_empty()));
    bench.assert_nothing_left("removal failed");
}

// ---------------------------------------------------------------------------
// Killed
// ---------------------------------------------------------------------------

#[tokio::test]
async fn killed_at_any_point_the_journal_names_what_was_made_and_only_that_is_removed() {
    // `(where, whether the engine carried the request out before going
    // quiet)`.
    let points: &[(&str, bool)] = &[
        ("POST /images/load", false),
        ("POST /images/load", true),
        ("POST /networks/create", false),
        ("POST /networks/create", true),
        ("POST /volumes/create", false),
        ("POST /volumes/create", true),
        ("create?name=superbackup-helper", false),
        ("create?name=superbackup-helper", true),
        ("PUT /containers/", false),
        ("PUT /containers/", true),
        ("DELETE /containers/", false),
        ("create?name=shop-db-1", false),
        ("create?name=shop-db-1", true),
        ("/start", false),
        ("/start", true),
    ];
    let options = ContainerRestoreOptions { start: true, ..as_new() };
    for (at, after) in points {
        let what = format!("killed at `{at}`{}", if *after { " after it was done" } else { "" });
        let bench = Bench::new().await;
        bench.moved();
        bench.killed(&options, &[], at, *after).await;

        // The journal holds no value, whatever was in flight.
        carries_no_secret(&what, &bench.journal_text());

        // Everything the restore made is named.
        let left = left_things(&bench.journal, &nobody_is_running).expect("read the journal");
        let named: BTreeSet<String> =
            left.iter().map(|t| format!("{} {}", t.kind.as_str(), t.name)).collect();
        for thing in bench.labelled() {
            assert!(
                named.contains(&thing),
                "{what}: {thing} is on the engine and not in {named:?}"
            );
        }
        assert!(left.iter().all(|t| t.run_id == RUN && !t.replacing), "{what}: {left:?}");
        assert!(
            left.iter().all(|t| t.job_name.as_deref() == Some("Shop containers")),
            "{what}: {left:?}"
        );
        // And what is really there is told apart from what was only begun.
        let looked = look_at_left(&bench.journal, &Only(&bench.engine), &bench.limits, &|_| false)
            .await
            .expect("look");
        for (thing, presence) in &looked {
            let key = format!("{} {}", thing.kind.as_str(), thing.name);
            let there = bench.labelled().contains(&key);
            assert_eq!(*presence == Presence::Ours, there, "{what}: {key} is {presence:?}");
        }

        // The next start removes the helper and starts nothing.
        let report = bench.recover().await;
        assert!(report.left_stopped().is_empty(), "{what}: {report:?}");
        assert_eq!(bench.helpers_left(), Vec::<String>::new(), "{what}");

        // The clean-up removes what carries the label, and nothing else.
        let before = bench.fake.changes().len();
        let cleaned = remove_left(&bench.journal, &Only(&bench.engine), &bench.limits, &|_| false)
            .await
            .expect("clean up");
        assert!(cleaned.failed.is_empty() && cleaned.left_alone.is_empty(), "{what}: {cleaned:?}");
        let removed: Vec<String> = bench.fake.changes().into_iter().skip(before).collect();
        assert!(removed.iter().all(|c| c.starts_with("DELETE")), "{what}: {removed:?}");
        bench.assert_nothing_left(&what);
        assert!(bench.fake.state(|s| s.made_networks.is_empty()), "{what}: a network is left");
        bench.assert_others_untouched(&what);
        assert!(
            bench.fake.state(|s| !s.removed_volumes.contains(&"keepme".to_string())),
            "{what}: somebody else's volume was deleted"
        );

        // And the restore can simply be run again.
        bench.restore(&options, &[]).await.unwrap_or_else(|e| panic!("{what}: run again: {e}"));
        assert!(bench.fake.container("shop-db-1").is_some(), "{what}");
        assert!(bench.journal.recover().expect("journal").is_empty(), "{what}");
    }
}

#[tokio::test]
async fn a_replace_killed_at_any_point_is_put_right_and_nothing_it_put_in_place_is_removed() {
    let stop = format!("POST /containers/{DB_ID}/stop");
    let remove = format!("DELETE /containers/{DB_ID}");
    let points: Vec<(String, bool)> = vec![
        (stop.clone(), false),
        (stop, true),
        (remove.clone(), false),
        (remove, true),
        ("DELETE /volumes/shop_db".into(), false),
        ("DELETE /volumes/shop_db".into(), true),
        ("POST /volumes/create".into(), true),
        ("PUT /containers/".into(), true),
        ("create?name=shop-db-1".into(), false),
    ];
    for (at, after) in points {
        let what = format!("killed at `{at}`{}", if after { " after it was done" } else { "" });
        let bench = Bench::new().await;
        let consent = bench.consent(&replace()).await;
        bench.killed(&replace(), &consent, &at, after).await;
        carries_no_secret(&what, &bench.journal_text());
        let original_is_there = bench.fake.container("shop-db-1").is_some_and(|c| c.id == DB_ID);

        // Before the stop is even asked for, it is written down.
        if at.ends_with("/stop") && !after {
            let journal = bench.journal.recover().expect("journal");
            assert!(
                journal.resume.iter().any(|e| e.container_id == DB_ID),
                "{what}: the stop was asked for before it was recorded"
            );
        }

        // The next start: what was stopped and is still there runs again.
        let report = bench.recover().await;
        assert!(report.left_stopped().is_empty(), "{what}: {report:?}");
        if original_is_there {
            assert!(bench.container("shop-db-1").running, "{what}: the original was left stopped");
        }
        assert_eq!(bench.helpers_left(), Vec::<String>::new(), "{what}");

        // Once the container is gone, the journal still says a replace was
        // at work on that name.
        let left = left_things(&bench.journal, &nobody_is_running).expect("journal");
        if !original_is_there {
            assert!(
                left.iter().any(|t| t.kind == MadeKind::Container && t.name == "shop-db-1"),
                "{what}: nothing says a restore was replacing shop-db-1: {left:?}"
            );
        }
        assert!(left.iter().all(|t| t.replacing), "{what}: {left:?}");

        // The clean-up forgets a replace's entries and removes nothing.
        let before = bench.fake.changes().len();
        let cleaned = remove_left(&bench.journal, &Only(&bench.engine), &bench.limits, &|_| false)
            .await
            .expect("clean up");
        assert!(cleaned.removed.is_empty() && cleaned.failed.is_empty(), "{what}: {cleaned:?}");
        assert_eq!(cleaned.left_alone.len(), left.len(), "{what}: {cleaned:?}");
        assert_eq!(bench.fake.changes().len(), before, "{what}: the clean-up changed the engine");
        assert!(bench.journal.recover().expect("journal").is_empty(), "{what}");
        bench.assert_others_untouched(&what);

        // Asking again, with the plan as it is now, finishes it.
        let consent = bench.consent(&replace()).await;
        bench
            .restore(&replace(), &consent)
            .await
            .unwrap_or_else(|e| panic!("{what}: run again: {e}"));
        let back = bench.container("shop-db-1");
        assert!(back.id.starts_with(MADE_PREFIX), "{what}");
        assert_eq!(back.volume.as_deref(), Some("shop_db"), "{what}");
        assert!(bench.journal.recover().expect("journal").is_empty(), "{what}");
    }
}

#[tokio::test]
async fn the_clean_up_leaves_alone_what_does_not_carry_the_restore_s_label() {
    let bench = Bench::new().await;
    bench.moved();
    bench.killed(&as_new(), &[], "create?name=shop-db-1", false).await;
    // Somebody removes the restore's volume and makes their own under the
    // same name before the clean-up runs.
    bench.fake.state(|s| {
        s.made_volumes.insert(
            "shop_db".into(),
            BTreeMap::from([("owner".to_string(), "somebody else".to_string())]),
        );
    });
    bench.recover().await;
    let cleaned = remove_left(&bench.journal, &Only(&bench.engine), &bench.limits, &|_| false)
        .await
        .expect("clean up");
    assert!(
        cleaned.left_alone.iter().any(|(t, why)| t.name == "shop_db" && why.contains("label")),
        "{cleaned:?}"
    );
    assert!(
        bench.fake.state(|s| s.made_volumes.contains_key("shop_db")),
        "somebody else's volume was deleted"
    );
    assert!(bench.journal.recover().expect("journal").is_empty());
}

#[tokio::test]
async fn a_restore_that_is_still_running_is_not_cleaned_up_after() {
    let bench = Bench::new().await;
    bench.moved();
    bench.killed(&as_new(), &[], "create?name=shop-db-1", false).await;
    let before = bench.fake.changes().len();
    let live = |run: &str| run == RUN;
    assert!(left_things(&bench.journal, &live).expect("journal").is_empty());
    let cleaned = remove_left(&bench.journal, &Only(&bench.engine), &bench.limits, &live)
        .await
        .expect("clean up");
    assert_eq!(cleaned, restore::Cleanup::default());
    assert_eq!(bench.fake.changes().len(), before);
    assert!(!bench.labelled().is_empty(), "the running restore's volume was removed");
}

// ---------------------------------------------------------------------------
// To a folder
// ---------------------------------------------------------------------------

#[tokio::test]
async fn extracting_writes_files_into_an_empty_folder_and_asks_nothing_of_the_engine() {
    let bench = Bench::new().await;
    let target = bench.root.join("out");
    let done =
        extract_to_folder(&bench.manifest, &bench.backup(), &target, None, &CancelToken::new())
            .expect("extract");
    assert_eq!(bench.changes(), Vec::<String>::new(), "extracting needs no engine");
    assert_eq!(done.volumes.len(), 1);
    assert_eq!(done.volumes[0].name, "shop_db");
    assert_eq!(done.volumes[0].files, 2);
    let volume = target.join("volumes").join(&bench.manifest.volumes[0].key);
    assert_eq!(std::fs::read(volume.join("PG_VERSION")).expect("file"), b"16\n");
    assert!(volume.join("base").join("1").join("rows").is_file());
    // The description is written where it was asked for, values and all —
    // and what is said about it names files, not what is in them.
    let inspect = done.files.iter().find(|f| f.ends_with("inspect.json")).expect("inspect.json");
    let mut on_disk = target.clone();
    on_disk.extend(inspect.split('/'));
    assert!(std::fs::read_to_string(on_disk).expect("read").contains(ENGINE_SECRET));
    carries_no_secret("the reply", &serde_json::to_string(&done).expect("json"));

    // A folder with anything in it is refused, and nothing is added to it.
    let again =
        extract_to_folder(&bench.manifest, &bench.backup(), &target, None, &CancelToken::new())
            .expect_err("not empty");
    assert!(again.contains("not empty"), "{again}");
}

#[tokio::test]
async fn extracting_a_hostile_archive_writes_nothing_outside_the_folder() {
    for (what, archive) in hostile_archives() {
        let bench = Bench::new().await;
        std::fs::write(bench.volume_tar(), &archive).expect("plant the archive");
        let target = bench.root.join("deep").join("out");
        let done =
            extract_to_folder(&bench.manifest, &bench.backup(), &target, None, &CancelToken::new())
                .expect("the rest is still extracted");
        // Everything under the test's own folder that is not the backup, the
        // journal or the target is something that got out.
        let mut strays = Vec::new();
        for entry in std::fs::read_dir(&bench.root).expect("root").flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !["backup", "deep", "journal.jsonl"].contains(&name.as_str()) {
                strays.push(name);
            }
        }
        for entry in std::fs::read_dir(bench.root.join("deep")).expect("deep").flatten() {
            if entry.file_name() != "out" {
                strays.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        assert_eq!(strays, Vec::<String>::new(), "{what}: something was written outside");
        let planted = walk(&target).into_iter().any(|p| p.contains("planted"));
        if what == "a file beneath a link" {
            // Not refused when unpacking here: no link is ever made, so the
            // file lands in an ordinary folder inside the target.
            assert!(planted, "{what}");
            assert!(target
                .join("volumes")
                .join(&bench.manifest.volumes[0].key)
                .join("door")
                .is_dir());
        } else {
            assert!(!planted, "{what}: {:?}", walk(&target));
            assert!(!done.warnings.is_empty(), "{what}: refusing the volume was not said");
        }
    }
}

fn walk(root: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            found.push(path.display().to_string());
            if path.is_dir() {
                todo.push(path);
            }
        }
    }
    found
}

// ---------------------------------------------------------------------------
// The restore's own files
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_restore_does_not_begin_without_the_files_it_will_read() {
    let bench = Bench::new().await;
    std::fs::remove_file(bench.volume_tar()).expect("remove the staged archive");
    let failed = bench.restore(&as_new(), &[]).await.expect_err("a part is missing");
    let RestoreError::Failed { message, left } = &failed else { panic!("{failed:?}") };
    assert!(message.starts_with("Nothing was changed."), "{message}");
    assert!(left.is_empty());
    assert_eq!(bench.changes(), Vec::<String>::new());
}

#[tokio::test]
async fn the_inspect_document_in_the_backup_is_read_as_data() {
    let bench = Bench::new().await;
    let key = &bench.manifest.containers[0].key;
    let path = bench.backup().join("containers").join(key).join("inspect.json");
    // Not a document at all: the error says where, never what.
    std::fs::write(&path, format!("{{\"Config\": {{\"Env\": [\"X={ENGINE_SECRET}\"] oops"))
        .expect("w");
    let failed = bench.restore(&as_new(), &[]).await.expect_err("not a document");
    carries_no_secret("the error", &failed.to_string());
    assert!(matches!(failed, RestoreError::Refused(_)), "{failed:?}");
    assert!(failed.to_string().starts_with("Nothing was changed."), "{failed}");
    assert!(failed.to_string().contains("is not a document (line 1"), "{failed}");
    assert_eq!(bench.changes(), Vec::<String>::new(), "found before anything was made");
    bench.assert_nothing_left("a damaged description");

    // A document that asks for more than a container: only what a create
    // request has is sent.
    let mut inspect: Value = serde_json::json!({
        "Id": DB_ID, "Name": "/shop-db-1",
        "Config": {"Image": "postgres:16", "Env": ["A=b"], "Labels": {}},
        "HostConfig": {"Binds": ["shop_db:/data", "/srv/site:/site"], "Privileged": true,
                        "NetworkMode": "shop_default"},
        "NetworkSettings": {"Networks": {"shop_default": {}}}
    });
    inspect["HostConfig"]["Unheard"] = serde_json::json!({"of": true});
    std::fs::write(&path, inspect.to_string()).expect("w");
    // What the backed-up container was allowed is what the restored one is:
    // that is what restoring it means, and the plan says each such thing.
    let plan = bench.plan(&as_new()).await;
    let said: Vec<&str> =
        plan.checks.iter().filter(|c| c.code == "privilege").map(|c| c.text.as_str()).collect();
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[0].contains("is created privileged"), "{said:?}");
    assert!(said[1].contains("mounts the folder /srv/site"), "{said:?}");
    bench.restore(&as_new(), &[]).await.expect("restored as the document says");
    let created = bench.fake.state(|s| s.created.last().cloned()).expect("created");
    assert!(created["HostConfig"].get("Unheard").is_none(), "{created}");
    assert_eq!(created["HostConfig"]["Privileged"], true);
}

// ---------------------------------------------------------------------------
// What a container would be allowed
// ---------------------------------------------------------------------------

/// The `privilege` lines of a plan, as text.
fn powers_said(plan: &RestorePlanReply) -> Vec<&str> {
    plan.checks.iter().filter(|c| c.code == "privilege").map(|c| c.text.as_str()).collect()
}

#[tokio::test]
async fn the_plan_says_each_thing_a_container_is_allowed_before_anything_is_made() {
    let bench = Bench::new().await;
    assert_eq!(powers_said(&bench.plan(&as_new()).await), Vec::<&str>::new(), "an ordinary one");

    bench.rewrite_inspect(|d| {
        let host = &mut d["HostConfig"];
        host["Privileged"] = serde_json::json!(true);
        host["CapAdd"] = serde_json::json!(["SYS_ADMIN"]);
        host["PidMode"] = serde_json::json!("host");
        host["SecurityOpt"] = serde_json::json!(["seccomp=unconfined", "no-new-privileges:true"]);
        host["Binds"] = serde_json::json!([
            "shop_db:/data",
            "/srv/site:/site:ro",
            "/var/run/docker.sock:/var/run/docker.sock"
        ]);
    });
    let before = bench.fake.changes().len();
    for options in [as_new(), replace()] {
        let name = if options.choice == RestoreChoice::Replace {
            "shop-db-1"
        } else {
            "shop-db-1-restored"
        };
        let plan = bench.plan(&options).await;
        let rows: Vec<_> = plan.checks.iter().filter(|c| c.code == "privilege").collect();
        assert!(rows.iter().all(|c| c.level == "warning" && c.target == name), "{rows:?}");
        let said = powers_said(&plan);
        assert_eq!(said.len(), 6, "{said:?}");
        // The engine's own socket first, and in other words than a folder.
        assert!(said[0].starts_with(&format!("{name} mounts the engine's own socket")), "{said:?}");
        for (line, part) in [
            (said[1], "is created privileged"),
            (said[2], "added capabilities (SYS_ADMIN)"),
            (said[3], "sees every process"),
            (said[4], "turned off (seccomp=unconfined)"),
            (said[5], "mounts the folder /srv/site"),
        ] {
            assert!(line.starts_with(name) && line.contains(part), "{line}");
        }
        // Said, and not refused: a person's own containers have such things.
        assert!(!plan.checks.iter().any(|c| c.code == "description"), "{:?}", plan.checks);
        if options.choice == RestoreChoice::AsNew {
            assert_eq!(plan.refusal, None);
        }
        carries_no_secret("the plan", &serde_json::to_string(&plan).expect("json"));
    }
    assert_eq!(bench.fake.changes().len(), before, "a plan changes nothing");
}

#[tokio::test]
async fn a_description_that_asks_for_more_than_the_plan_said_is_not_created_nor_is_anything_else() {
    for options in [as_new(), replace()] {
        let mut bench = Bench::new().await;
        let consent = bench.consent(&options).await;
        // The plan was made, and said nothing out of the ordinary.
        bench.shown = Some(bench.descriptions().shown());
        assert!(bench.shown.as_ref().is_some_and(|s| s.values().all(BTreeSet::is_empty)));
        // What is staged for the restore asks for more.
        bench.rewrite_inspect(|d| {
            d["HostConfig"]["Privileged"] = serde_json::json!(true);
            d["HostConfig"]["Binds"] =
                serde_json::json!(["shop_db:/data", "/var/run/docker.sock:/var/run/docker.sock"]);
        });
        let refused = bench.restore(&options, &consent).await.expect_err("more than was said");
        let RestoreError::Refused(why) = &refused else { panic!("{refused:?}") };
        assert!(why.starts_with("Nothing was changed."), "{why}");
        assert!(why.contains("asks for what the plan for this restore did not say"), "{why}");
        assert!(why.contains("mounts the engine's own socket"), "{why}");
        assert!(why.contains("is created privileged"), "{why}");
        carries_no_secret("the refusal", why);
        // And nothing was: not the volume, not the network, not a stop.
        assert_eq!(bench.changes(), Vec::<String>::new(), "{:?}", options.choice);
        bench.assert_nothing_left("refused");
        assert!(bench.container("shop-db-1").running);
        assert_eq!(bench.kept_files(), Vec::<String>::new());

        // One power said and another not: still refused, for the one not said.
        bench.shown = Some(
            bench
                .manifest
                .containers
                .iter()
                .map(|c| (c.identity.clone(), BTreeSet::from(["privileged".to_string()])))
                .collect(),
        );
        let refused = bench.restore(&options, &consent).await.expect_err("one was not said");
        let why = refused.to_string();
        assert!(why.contains("the engine's own socket") && !why.contains("privileged"), "{why}");
        assert_eq!(bench.changes(), Vec::<String>::new());

        // Held to a plan that said all of it, it is made as described.
        bench.shown = None;
        bench.restore(&options, &consent).await.expect("as the plan said");
        let created = bench.fake.state(|s| s.created.last().cloned()).expect("created");
        assert_eq!(created["HostConfig"]["Privileged"], true);
    }
}

#[tokio::test]
async fn a_description_of_another_container_image_or_volumes_is_refused_and_nothing_is_made() {
    type Change = fn(&mut Value);
    let cases: [(&str, Change, &str); 4] = [
        ("another name", |d| d["Name"] = serde_json::json!("/somebody-else"), "somebody-else"),
        ("another image", |d| d["Image"] = serde_json::json!("sha256:0000"), "another image"),
        (
            "a volume the index does not give it",
            |d| d["HostConfig"]["Binds"] = serde_json::json!(["shop_db:/data", "payroll:/p"]),
            "mounts the volume payroll",
        ),
        (
            "without the volume the index gives it",
            |d| d["HostConfig"]["Binds"] = serde_json::json!([]),
            "does not mount the volume shop_db",
        ),
    ];
    for (what, change, says) in cases {
        let bench = Bench::new().await;
        bench.rewrite_inspect(change);

        // The plan says so, and says a restore would not run.
        let plan = bench.plan(&as_new()).await;
        let row = plan
            .checks
            .iter()
            .find(|c| c.code == "description")
            .unwrap_or_else(|| panic!("{what}: {:?}", plan.checks));
        assert_eq!(row.level, "blocked", "{what}");
        assert_eq!(row.target, "shop-db-1-restored", "{what}");
        assert!(row.text.contains(says), "{what}: {}", row.text);
        assert_eq!(row.choices[0].option, "choice=volumes_only", "{what}");
        let refusal = plan.refusal.as_deref().unwrap_or_default();
        assert!(refusal.starts_with("Nothing was changed.") && refusal.contains(says), "{what}");
        carries_no_secret(what, &serde_json::to_string(&plan).expect("json"));

        // And a restore asked for anyway does not.
        for options in [as_new(), replace()] {
            let consent = bench.consent(&options).await;
            let refused = bench.restore(&options, &consent).await.expect_err(what);
            let RestoreError::Refused(why) = &refused else { panic!("{what}: {refused:?}") };
            assert!(why.starts_with("Nothing was changed.") && why.contains(says), "{what}: {why}");
            carries_no_secret(what, why);
            assert_eq!(bench.changes(), Vec::<String>::new(), "{what}");
            bench.assert_nothing_left(what);
        }

        // The volumes are still to be had on their own.
        let volumes = ContainerRestoreOptions {
            choice: RestoreChoice::VolumesOnly,
            ..ContainerRestoreOptions::default()
        };
        assert_eq!(bench.plan(&volumes).await.refusal, None, "{what}");
        bench.restore(&volumes, &[]).await.unwrap_or_else(|e| panic!("{what}: {e}"));
    }
}

// ---------------------------------------------------------------------------
// What is kept of a volume that is deleted
// ---------------------------------------------------------------------------

/// The requests the engine got since the backup, as `METHOD /path`.
fn asked_since(bench: &Bench, from: usize) -> Vec<String> {
    bench.fake.asked().into_iter().skip(from).map(|(m, p)| format!("{m} {p}")).collect()
}

fn position(lines: &[String], what: &str, has: impl Fn(&str) -> bool) -> usize {
    lines.iter().position(|l| has(l)).unwrap_or_else(|| panic!("no {what} in {lines:#?}"))
}

#[tokio::test]
async fn a_replace_copies_the_volume_to_the_file_the_plan_named_before_anything_is_removed() {
    let bench = Bench::new().await;
    // What the volume holds now, which is not what the backup holds.
    let now = tar_of(&[("PG_VERSION", b"16\n"), ("base/1/rows", b"rows written since\n")]);
    bench.fake.state(|s| {
        s.volume_data.insert("shop_db".into(), now.clone());
    });

    let plan = bench.plan(&replace()).await;
    let kinds: Vec<&str> = plan.steps.iter().map(|s| s.kind.as_str()).collect();
    assert_eq!(
        kinds,
        vec![
            "stage",
            "stop",
            "safety_copy",
            "remove_container",
            "remove_volume",
            "create_volume",
            "fill_volume",
            "create_container"
        ]
    );
    let file = bench.safety_file();
    assert_eq!(plan.safety_copies.len(), 1);
    assert_eq!(plan.safety_copies[0].volume, "shop_db");
    assert_eq!(plan.safety_copies[0].file, file.display().to_string());
    assert_eq!(plan.safety_copies[0].bytes, Some(50_331_648), "what the engine measured");
    let step = plan.steps.iter().find(|s| s.kind == "safety_copy").expect("the step");
    assert_eq!(step.target, "shop_db");
    assert!(step.text.contains(&file.display().to_string()), "{}", step.text);
    assert!(step.text.contains("unencrypted"), "{}", step.text);
    // The room it needs and has, and what the file is.
    let room = plan
        .checks
        .iter()
        .find(|c| c.code == "space" && c.text.contains("Keeping a copy"))
        .expect("the room");
    assert_eq!(room.level, "ok");
    assert!(room.text.contains("48.0 MB"), "{}", room.text);
    assert!(
        plan.notes.iter().any(|n| n.contains("not encrypted")
            && n.contains("superbackup never deletes it")
            && n.contains(&bench.safety.dir.display().to_string())),
        "{:?}",
        plan.notes
    );
    assert!(!file.exists(), "a plan writes nothing");

    let from = bench.fake.asked().len();
    let consent = bench.consent(&replace()).await;
    let done = bench.restore(&replace(), &consent).await.expect("the replace");

    // The copy is where the plan said, and is the volume as it was.
    assert_eq!(std::fs::read(&file).expect("the copy"), now);
    assert_eq!(bench.kept_files(), vec![format!("shop_db-before-restore-{STAMP}.tar")]);
    assert_eq!(done.safety_copies.len(), 1);
    assert_eq!(done.safety_copies[0].file, file.display().to_string());
    assert_eq!(done.safety_copies[0].bytes, Some(now.len() as u64));
    // Not the backup's files: those are what the new volume was given.
    assert_ne!(now, std::fs::read(bench.volume_tar()).expect("the backup's archive"));

    // Stopped, then copied through a helper that was never started, and only
    // then was anything removed.
    let asked = asked_since(&bench, from);
    let stopped =
        position(&asked, "stop", |l| l.starts_with(&format!("POST /containers/{DB_ID}/stop")));
    let copied = position(&asked, "copy", |l| {
        l.starts_with("GET /containers/superbackup-helper") && l.contains("/archive")
    });
    let removed = position(&asked, "removal", |l| l == format!("DELETE /containers/{DB_ID}"));
    let deleted = position(&asked, "deletion", |l| l == "DELETE /volumes/shop_db");
    assert!(stopped < copied && copied < removed && removed < deleted, "{asked:#?}");
    assert!(!asked.iter().any(|l| l.contains("superbackup-helper") && l.ends_with("/start")));
    // The helper that read the volume could not have written to it.
    let helper = bench.fake.state(|s| {
        s.created
            .iter()
            .find(|c| c["HostConfig"]["Binds"][0] == "shop_db:/superbackup/volume:ro")
            .cloned()
    });
    assert!(helper.is_some(), "the volume was not mounted read-only for the copy");
    assert_eq!(bench.helpers_left(), Vec::<String>::new(), "the helper was left");
    assert!(bench.journal.recover().expect("journal").is_empty());
}

#[tokio::test]
async fn a_safety_copy_that_fails_or_is_stopped_leaves_the_volume_and_removes_nothing() {
    for stopped in [false, true] {
        let what = if stopped { "a copy that was stopped" } else { "a copy that failed" };
        let bench = Bench::new().await;
        let consent = bench.consent(&replace()).await;
        let outcome = if stopped {
            // Half the archive arrives, and then nothing.
            bench.fake.state(|s| s.archive_stall = true);
            let cancel = CancelToken::new();
            let later = cancel.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(400)).await;
                later.cancel(CancelReason::Requested);
            });
            tokio::time::timeout(
                Duration::from_secs(10),
                bench.restore_with(&replace(), &consent, cancel),
            )
            .await
            .expect("a stopped restore returns")
        } else {
            bench.fake.state(|s| s.fail.push(("/archive".into(), 500, "read error".into())));
            bench.restore(&replace(), &consent).await
        };
        let failed = outcome.expect_err(what);
        match (&failed, stopped) {
            (RestoreError::Cancelled(left), true) => assert!(left.is_empty(), "{left:?}"),
            (RestoreError::Failed { message, left }, false) => {
                assert!(left.is_empty() && left.undone, "{left:?}");
                assert!(
                    message.contains("The volume shop_db could not be copied to")
                        && message.contains("it was not deleted and nothing was removed"),
                    "{message}"
                );
                assert!(message.contains(&bench.safety_file().display().to_string()), "{message}");
            }
            other => panic!("{what}: {other:?}"),
        }
        bench.fake.state(|s| {
            s.archive_stall = false;
            s.fail.clear();
        });

        // The volume is there, and so is the container it belongs to — the
        // very one, running again.
        assert!(bench.fake.state(|s| s.removed_volumes.is_empty()), "{what}: the volume went");
        let db = bench.container("shop-db-1");
        assert_eq!(db.id, DB_ID, "{what}: the container was replaced");
        assert!(db.running, "{what}: what was stopped for the copy was not started again");
        assert_eq!(removals(&bench.changes()), Vec::<String>::new(), "{what}");
        assert!(!bench.changes().iter().any(|l| l.contains("/volumes/")), "{what}");
        // Half a copy is not kept as if it were one.
        assert_eq!(bench.kept_files(), Vec::<String>::new(), "{what}");
        bench.assert_nothing_left(what);
        bench.assert_others_untouched(what);
    }
}

#[tokio::test]
async fn a_safety_copy_never_writes_over_a_file_that_is_there() {
    let bench = Bench::new().await;
    let consent = bench.consent(&replace()).await;
    std::fs::create_dir_all(&bench.safety.dir).expect("the folder");
    std::fs::write(bench.safety_file(), b"somebody's only copy").expect("a file in the way");
    let failed = bench.restore(&replace(), &consent).await.expect_err("a file is in the way");
    assert!(failed.to_string().contains("it was not deleted and nothing was removed"), "{failed}");
    assert_eq!(std::fs::read(bench.safety_file()).expect("still there"), b"somebody's only copy");
    assert!(bench.fake.state(|s| s.removed_volumes.is_empty()));
    assert_eq!(bench.container("shop-db-1").id, DB_ID);
    bench.assert_nothing_left("a file in the way");
}

#[tokio::test]
async fn too_little_room_for_the_copy_is_refused_with_the_numbers_before_anything_is_touched() {
    let mut bench = Bench::new().await;
    let consent = bench.consent(&replace()).await;
    bench.safety.free = Some(1024 * 1024);

    let plan = bench.plan(&replace()).await;
    let room = plan
        .checks
        .iter()
        .find(|c| c.code == "space" && c.level == "blocked")
        .unwrap_or_else(|| panic!("{:?}", plan.checks));
    assert_eq!(room.target, bench.safety.dir.display().to_string());
    assert!(
        room.text.contains("the volume shop_db")
            && room.text.contains("48.0 MB")
            && room.text.contains("1.0 MB"),
        "{}",
        room.text
    );
    assert_eq!(room.choices[0].option, "safety_copy=false");
    assert_eq!(plan.safety_free_bytes, Some(1024 * 1024));
    let refusal = plan.refusal.as_deref().unwrap_or_default();
    assert!(
        refusal.starts_with("Nothing was changed.") && refusal.contains("48.0 MB"),
        "{refusal}"
    );

    let refused = bench.restore(&replace(), &consent).await.expect_err("no room");
    let RestoreError::Refused(why) = &refused else { panic!("{refused:?}") };
    assert!(
        why.starts_with("Nothing was changed.")
            && why.contains("48.0 MB")
            && why.contains("1.0 MB"),
        "{why}"
    );
    assert_eq!(bench.changes(), Vec::<String>::new());
    assert!(bench.container("shop-db-1").running);
    assert_eq!(bench.kept_files(), Vec::<String>::new());

    // Nowhere at all to keep one is refused the same way.
    let surveyed = backup::survey(&bench.engine, &bench.limits).await.expect("survey");
    let nowhere = outline(
        &bench.manifest,
        &surveyed.state,
        &replace(),
        None,
        &OutlineContext {
            snapshot: "k0123456789abcdef",
            engine: &bench.engine,
            same_engine: None,
            staging_dir: &bench.root.join("staging"),
            staging_free: Some(u64::MAX),
            folder_exists: &|_| None,
            descriptions: Some(&bench.descriptions()),
            safety: None,
        },
    );
    assert!(nowhere.refusal.as_deref().is_some_and(|r| r.contains("nowhere on this computer")));
}

#[tokio::test]
async fn told_to_keep_no_copy_a_replace_keeps_none_and_the_plan_says_what_that_means() {
    let bench = Bench::new().await;
    let options = ContainerRestoreOptions { safety_copy: false, ..replace() };
    let plan = bench.plan(&options).await;
    assert!(!plan.steps.iter().any(|s| s.kind == "safety_copy"), "{:?}", plan.steps);
    assert!(plan.safety_copies.is_empty());
    assert!(
        plan.warnings.iter().any(|w| w.contains("No copy is kept of the volume shop_db")
            && w.contains("this backup is the only copy")),
        "{:?}",
        plan.warnings
    );
    let item = plan.items.iter().find(|i| i.sign == "-" && i.kind == "volume").expect("the volume");
    assert_eq!(item.detail, "deleted, with everything in it");
    assert_eq!(plan.refusal, None);

    let from = bench.fake.asked().len();
    let consent = bench.consent(&options).await;
    let done = bench.restore(&options, &consent).await.expect("the replace");
    assert!(done.safety_copies.is_empty());
    assert_eq!(bench.kept_files(), Vec::<String>::new());
    assert!(!bench.safety.dir.exists(), "not even the folder");
    let asked = asked_since(&bench, from);
    assert!(
        !asked.iter().any(|l| l.starts_with("GET /containers/") && l.contains("/archive")),
        "{asked:#?}"
    );
    assert!(asked.iter().any(|l| l == "DELETE /volumes/shop_db"), "{asked:#?}");

    // With a copy, the plan's line for the volume says so instead.
    let kept = bench.plan(&replace()).await;
    let item = kept.items.iter().find(|i| i.sign == "-" && i.kind == "volume").expect("the volume");
    assert_eq!(item.detail, "copied to a file on this computer, then deleted");
    assert!(kept.warnings.iter().all(|w| !w.contains("No copy is kept")));
}

#[tokio::test]
async fn replacing_volumes_on_their_own_keeps_a_copy_too() {
    let bench = Bench::new().await;
    // Nothing uses the volume, so it can be replaced on its own.
    bench.fake.state(|s| s.containers.retain(|c| c.name != "shop-db-1"));
    let options = ContainerRestoreOptions {
        choice: RestoreChoice::VolumesOnly,
        replace_volumes: true,
        ..ContainerRestoreOptions::default()
    };
    let plan = bench.plan(&options).await;
    let kinds: Vec<&str> = plan.steps.iter().map(|s| s.kind.as_str()).collect();
    assert_eq!(
        kinds,
        vec!["stage", "safety_copy", "remove_volume", "create_volume", "fill_volume"]
    );
    let consent = bench.consent(&options).await;
    let done = bench.restore(&options, &consent).await.expect("volumes replaced");
    assert_eq!(done.safety_copies.len(), 1);
    assert_eq!(std::fs::read(bench.safety_file()).expect("the copy"), volume_bytes("shop_db"));
}

#[tokio::test]
async fn an_error_after_the_copy_names_the_file_and_so_does_the_result() {
    let bench = Bench::new().await;
    let consent = bench.consent(&replace()).await;
    bench
        .fake
        .state(|s| s.fail.push(("create?name=shop-db-1".into(), 500, "no space left".into())));
    let failed = bench.restore(&replace(), &consent).await.expect_err("the container failed");
    let file = bench.safety_file().display().to_string();
    let RestoreError::Failed { left, .. } = &failed else { panic!("{failed:?}") };
    assert_eq!(left.safety_copies.len(), 1);
    assert_eq!(left.safety_copies[0].file, file);
    let said = failed.to_string();
    assert!(said.contains("already removed the container shop-db-1"), "{said}");
    assert!(
        said.contains(&format!("A copy of the volume shop_db is at {file}"))
            && said.contains("not encrypted")
            && said.contains("superbackup does not delete it"),
        "{said}"
    );
    assert!(bench.safety_file().is_file(), "the copy outlives the failure");
    assert_eq!(restore::safety_sentence(&[]), "");
}
