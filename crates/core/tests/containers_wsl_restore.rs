//! Restoring a WSL distribution, through the `Host` seam and nowhere else.
//!
//! **No `wsl.exe` process is made by anything in this file, and no real
//! `wsl --import` or `wsl --unregister` has ever been run by this code on
//! any machine.** The machine here is [`FakeHost`], which answers `wsl
//! --list --verbose` from a string, "imports" by adding a line to it and
//! copying a file, "unregisters" by taking the line away, and records every
//! command it was handed. What these tests can show is what superbackup
//! *asks for*, in what order, and what it refuses to ask for; what `wsl.exe`
//! then does is `docs/design/CONTAINERS.md` §10's to say, and it says
//! UNVERIFIED.
//!
//! The pretend machine checks each command it is handed against the rule
//! the real host applies (`host::is_import`, `is_unregister`,
//! `is_set_user`), so a command the real host would refuse fails here too.

mod containers_support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use containers_support::*;
use superbackup_core::containers::backup::{recover, Engines, Limits};
use superbackup_core::containers::docker::Client;
use superbackup_core::containers::host::{Account, Pending};
use superbackup_core::containers::journal::{Journal, MadeKind};
use superbackup_core::containers::manifest::{self, DistroCapture, DistroRecord, WslManifest};
use superbackup_core::containers::restore::{
    left_things, RestoreError, RestoreNotice, RestorePhase,
};
use superbackup_core::containers::wsl::RegisteredDistro;
use superbackup_core::containers::wsl_restore::{
    outline, restore, settle_left, WslRestoreChoice, WslRestoreContext, WslRestoreOptions,
    WslRestorePlanReply, WslRestoreRequest, WslRestored,
};
use superbackup_core::engine::{CancelReason, CancelToken};

const RUN: &str = "7e57ab1e-0000-4000-8000-0000000b0b0b";
const GIB: u64 = 1024 * 1024 * 1024;

struct NoEngines;

impl Engines for NoEngines {
    fn client<'a>(&'a self, _: &'a str) -> Pending<'a, Option<Client>> {
        Box::pin(async { None })
    }
}

struct Bench {
    host: Arc<FakeHost>,
    root: PathBuf,
    journal: Journal,
    manifest: WslManifest,
    notices: Arc<Mutex<Vec<RestoreNotice>>>,
    /// What the pretend disks say is free, everywhere.
    free: Arc<Mutex<Option<u64>>>,
    engine_hosts: Vec<String>,
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Bench {
    /// A machine with `Ubuntu` on it, and a backup of `Ubuntu` to restore.
    fn new() -> Bench {
        let root =
            std::env::temp_dir().join(format!("sb-wsl-restore-{}", uuid::Uuid::new_v4().simple()));
        let old = root.join("wsl").join("Ubuntu");
        std::fs::create_dir_all(&old).expect("the old distribution's folder");
        std::fs::write(old.join("ext4.vhdx"), b"the disk that is there now").expect("old disk");
        let host = FakeHost::empty().with_wsl();
        host.set(|m| {
            m.account = Account::User;
            m.registered = vec![RegisteredDistro {
                guid: "{00000000-0000-0000-0000-000000000001}".into(),
                name: "Ubuntu".into(),
                base_path: Some(old.display().to_string()),
                generation: Some(2),
                default_uid: Some(1000),
                is_default: true,
                ..RegisteredDistro::default()
            }];
            m.disk_size = Some(4 * GIB);
        });

        let mut manifest =
            WslManifest::new("2026-12-10T09:00:00Z".into(), "0000-backup-run".into());
        manifest.wsl_version = "2.6.2.0".into();
        let key = manifest::part_key("Ubuntu");
        manifest.distros.push(DistroRecord {
            key: key.clone(),
            name: "Ubuntu".into(),
            wsl_generation: 2,
            default_uid: Some(1000),
            default_user: Some("andreas".into()),
            capture: DistroCapture::FullExport,
            size: Some(64 * 1024),
            disk_size: Some(3 * GIB),
            ..DistroRecord::default()
        });
        let staged = root.join("staging").join("distros");
        std::fs::create_dir_all(&staged).expect("staging");
        std::fs::write(staged.join(format!("{key}.tar")), vec![b'e'; 64 * 1024]).expect("export");
        std::fs::create_dir_all(root.join("new")).expect("where new distributions go");
        std::fs::create_dir_all(root.join("safety")).expect("where safety copies go");

        Bench {
            host,
            journal: Journal::at(root.join("journal.jsonl")),
            root,
            manifest,
            notices: Arc::new(Mutex::new(Vec::new())),
            free: Arc::new(Mutex::new(Some(100 * GIB))),
            engine_hosts: Vec::new(),
        }
    }

    fn staged(&self) -> PathBuf {
        let key = &self.manifest.distros[0].key;
        self.root.join("staging").join("distros").join(format!("{key}.tar"))
    }

    fn old_folder(&self) -> PathBuf {
        self.root.join("wsl").join("Ubuntu")
    }

    async fn plan(&self, options: &WslRestoreOptions) -> WslRestorePlanReply {
        let free = Arc::clone(&self.free);
        let free_at = move |_: &Path| *free.lock().expect("free");
        outline(
            self.host.as_ref(),
            &self.manifest,
            None,
            options,
            &WslRestoreContext {
                snapshot: "k0123456789abcdef",
                engine_hosts: &self.engine_hosts,
                default_root: &self.root.join("new"),
                safety_dir: &self.root.join("safety"),
                staging_dir: &self.root.join("staging"),
                free_at: &free_at,
            },
        )
        .await
    }

    async fn restore(
        &self,
        options: &WslRestoreOptions,
        consented: &[String],
    ) -> Result<WslRestored, RestoreError> {
        self.restore_with(options, consented, CancelToken::new()).await
    }

    async fn restore_with(
        &self,
        options: &WslRestoreOptions,
        consented: &[String],
        cancel: CancelToken,
    ) -> Result<WslRestored, RestoreError> {
        let free = Arc::clone(&self.free);
        let free_at = move |_: &Path| *free.lock().expect("free");
        let notices = Arc::clone(&self.notices);
        restore(WslRestoreRequest {
            host: self.host.as_ref(),
            manifest: &self.manifest,
            distro: None,
            staging: &self.root.join("staging"),
            options,
            consented,
            ctx: WslRestoreContext {
                snapshot: "k0123456789abcdef",
                engine_hosts: &self.engine_hosts,
                default_root: &self.root.join("new"),
                safety_dir: &self.root.join("safety"),
                staging_dir: &self.root.join("staging"),
                free_at: &free_at,
            },
            journal: &self.journal,
            run_id: RUN.to_string(),
            journal_tags: BTreeMap::from([
                ("job_id".to_string(), serde_json::json!("job-9")),
                ("job".to_string(), serde_json::json!("Ubuntu, whole")),
            ]),
            cancel,
            notify: Arc::new(move |notice| notices.lock().expect("notices").push(notice)),
        })
        .await
    }

    /// The first word of every command that creates, removes, stops or
    /// changes a distribution.
    fn changing(&self) -> Vec<String> {
        self.host.changing().into_iter().map(|args| args[0].clone()).collect()
    }

    fn registered(&self) -> Vec<String> {
        use superbackup_core::containers::host::Host;
        self.host.registered_distros().into_iter().map(|r| r.name).collect()
    }

    fn safety_copies(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.root.join("safety"))
            .expect("safety folder")
            .flatten()
            .map(|e| e.path())
            .collect()
    }
}

fn as_new() -> WslRestoreOptions {
    WslRestoreOptions::default()
}

fn replace() -> WslRestoreOptions {
    WslRestoreOptions { choice: WslRestoreChoice::Replace, ..WslRestoreOptions::default() }
}

fn named(name: &str) -> WslRestoreOptions {
    WslRestoreOptions { name: Some(name.to_string()), ..WslRestoreOptions::default() }
}

fn refusal(outcome: Result<WslRestored, RestoreError>) -> String {
    match outcome {
        Err(RestoreError::Refused(sentence)) => sentence,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Under a new name
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_distribution_comes_back_under_a_new_name_and_the_one_that_is_there_is_not_touched() {
    let bench = Bench::new();
    let plan = bench.plan(&as_new()).await;
    assert_eq!(plan.name, "Ubuntu-restored");
    assert_eq!(plan.distro, "Ubuntu");
    assert_eq!(
        plan.steps.iter().map(|s| s.kind.as_str()).collect::<Vec<_>>(),
        vec!["stage", "import", "set_user", "clean_up"]
    );
    assert!(plan.replaces.is_empty() && plan.refusal.is_none(), "{plan:?}");
    assert_eq!(plan.opens_as.as_deref(), Some("andreas"));
    assert!(plan.checks.iter().any(|c| c.code == "name" && c.level == "ok"));
    assert!(plan.checks.iter().any(|c| c.code == "location" && c.level == "ok"));
    assert_eq!(bench.changing(), Vec::<String>::new(), "a plan changes nothing");

    let done = bench.restore(&as_new(), &[]).await.expect("the restore");
    assert_eq!(done.name, "Ubuntu-restored");
    assert!(!done.replaced && done.safety_copy.is_none());
    assert_eq!(done.opens_as.as_deref(), Some("andreas"));

    // Exactly two commands that change anything, and neither is about the
    // distribution that was already there.
    let ran = bench.host.changing();
    let folder = bench.root.join("new").join("Ubuntu-restored");
    assert_eq!(
        ran,
        vec![
            vec![
                "--import".to_string(),
                "Ubuntu-restored".to_string(),
                folder.display().to_string(),
                bench.staged().display().to_string(),
                "--version".to_string(),
                "2".to_string(),
            ],
            vec![
                "--manage".to_string(),
                "Ubuntu-restored".to_string(),
                "--set-default-user".to_string(),
                "andreas".to_string(),
            ],
        ]
    );
    assert_eq!(bench.registered(), vec!["Ubuntu", "Ubuntu-restored"]);
    assert_eq!(
        std::fs::read(bench.old_folder().join("ext4.vhdx")).expect("the old disk"),
        b"the disk that is there now"
    );
    assert!(folder.join("ext4.vhdx").is_file());
    assert!(
        bench.journal.recover().expect("journal").is_empty(),
        "a finished restore owes nothing"
    );
    let notices = bench.notices.lock().expect("notices").clone();
    assert!(notices
        .iter()
        .any(|n| matches!(n, RestoreNotice::Phase { phase: RestorePhase::Import, .. })));
    assert!(notices
        .iter()
        .any(|n| matches!(n, RestoreNotice::Made { kind: MadeKind::Distro, .. })));
}

#[tokio::test]
async fn a_name_that_is_registered_is_refused_unless_replacing_was_chosen() {
    let bench = Bench::new();
    let plan = bench.plan(&named("Ubuntu")).await;
    let line = plan.checks.iter().find(|c| c.code == "name").expect("a name line");
    assert_eq!(line.level, "blocked");
    assert_eq!(
        line.choices.iter().map(|c| c.option.as_str()).collect::<Vec<_>>(),
        vec!["name", "choice=replace"]
    );
    let sentence = refusal(bench.restore(&named("Ubuntu"), &[]).await);
    assert!(sentence.starts_with("Nothing was changed."), "{sentence}");
    assert!(sentence.contains("already registered"), "{sentence}");
    // WSL ignores case in names; so does this.
    let sentence = refusal(bench.restore(&named("ubuntu"), &[]).await);
    assert!(sentence.contains("already registered"), "{sentence}");
    // Naming it for removal does not make a restore under a new name a
    // replacement.
    refusal(bench.restore(&named("Ubuntu"), &["distro:Ubuntu".to_string()]).await);
    assert_eq!(bench.changing(), Vec::<String>::new());
    assert_eq!(bench.registered(), vec!["Ubuntu"]);
    assert!(bench.journal.recover().expect("journal").is_empty());
}

#[tokio::test]
async fn an_engine_s_own_distribution_is_never_created_or_replaced() {
    for name in
        ["docker-desktop", "docker-desktop-data", "Docker-Desktop", "rancher-desktop", "kiri"]
    {
        for options in [named(name), WslRestoreOptions { name: Some(name.into()), ..replace() }] {
            let bench = Bench::new();
            let sentence = refusal(bench.restore(&options, &[format!("distro:{name}")]).await);
            assert!(sentence.contains("belongs to"), "{name}: {sentence}");
            assert_eq!(bench.changing(), Vec::<String>::new(), "{name}");
            let plan = bench.plan(&options).await;
            assert!(plan.refusal.is_some() && plan.steps.is_empty(), "{name}: {plan:?}");
        }
    }
    // A distribution an engine was found living in is the engine's too.
    let mut bench = Bench::new();
    bench.engine_hosts = vec!["Ubuntu".to_string()];
    let sentence = refusal(bench.restore(&replace(), &["distro:Ubuntu".to_string()]).await);
    assert!(sentence.contains("belongs to"), "{sentence}");
    assert_eq!(bench.changing(), Vec::<String>::new());
}

#[tokio::test]
async fn a_name_that_could_be_an_option_is_refused_before_any_command_exists() {
    for name in ["--unregister", "-d", "--import", "a b", "", "x;y", "a/b", "a\\b", "..", "né"] {
        for options in [named(name), WslRestoreOptions { name: Some(name.into()), ..replace() }] {
            let bench = Bench::new();
            let sentence = refusal(bench.restore(&options, &[format!("distro:{name}")]).await);
            assert!(sentence.starts_with("Nothing was changed."), "{name:?}: {sentence}");
            assert_eq!(
                bench.host.ran(),
                Vec::<Vec<String>>::new(),
                "{name:?}: not even a listing was asked for"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Replacing
// ---------------------------------------------------------------------------

#[tokio::test]
async fn replacing_needs_the_choice_and_the_name_and_exports_what_is_there_first() {
    let bench = Bench::new();
    let plan = bench.plan(&replace()).await;
    assert_eq!(plan.name, "Ubuntu");
    assert_eq!(
        plan.replaces.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(),
        vec!["distro:Ubuntu"]
    );
    assert_eq!(
        plan.steps.iter().map(|s| s.kind.as_str()).collect::<Vec<_>>(),
        vec!["stage", "safety_copy", "unregister", "import", "set_user", "clean_up"]
    );
    let line = plan.checks.iter().find(|c| c.code == "name").expect("a name line");
    assert_eq!(line.level, "destructive");
    assert!(
        line.text.contains("deletes its disk") && line.text.contains("no undo"),
        "{}",
        line.text
    );
    assert!(plan.safety_copy.is_some());
    assert!(plan.refusal.is_none(), "a plan that is only shown is not refused");

    // The choice alone is not enough.
    let sentence = refusal(bench.restore(&replace(), &[]).await);
    assert!(sentence.contains("unregister the distribution Ubuntu"), "{sentence}");
    assert_eq!(bench.changing(), Vec::<String>::new());
    assert_eq!(bench.registered(), vec!["Ubuntu"]);

    let done =
        bench.restore(&replace(), &["distro:Ubuntu".to_string()]).await.expect("the replace");
    assert_eq!(bench.changing(), vec!["--export", "--unregister", "--import", "--manage"]);
    assert!(done.replaced);
    let copies = bench.safety_copies();
    assert_eq!(copies.len(), 1);
    assert_eq!(done.safety_copy.as_deref(), Some(copies[0].display().to_string().as_str()));
    assert!(std::fs::read(&copies[0]).expect("safety copy").starts_with(b"export of Ubuntu"));
    // Where the old one was.
    assert_eq!(done.location, bench.old_folder().display().to_string());
    assert_eq!(
        std::fs::read(bench.old_folder().join("ext4.vhdx")).expect("the new disk"),
        std::fs::read(bench.staged()).expect("the export")
    );
    assert_eq!(bench.registered(), vec!["Ubuntu"]);
    assert!(bench.journal.recover().expect("journal").is_empty());
}

#[tokio::test]
async fn replacing_without_a_safety_copy_says_what_that_means() {
    let bench = Bench::new();
    let options = WslRestoreOptions { safety_copy: false, ..replace() };
    let plan = bench.plan(&options).await;
    assert!(plan.safety_copy.is_none());
    assert!(plan.warnings.iter().any(|w| w.contains("only copy")), "{:?}", plan.warnings);
    let done = bench.restore(&options, &["distro:Ubuntu".to_string()]).await.expect("replaced");
    assert_eq!(bench.changing(), vec!["--unregister", "--import", "--manage"]);
    assert!(done.safety_copy.is_none());
    assert!(bench.safety_copies().is_empty());
}

#[tokio::test]
async fn when_the_safety_copy_fails_nothing_is_unregistered() {
    let bench = Bench::new();
    bench.host.set(|m| m.export = Export::Fails);
    let failed = bench
        .restore(&replace(), &["distro:Ubuntu".to_string()])
        .await
        .expect_err("the export failed");
    let RestoreError::Failed { message, left } = &failed else { panic!("{failed:?}") };
    assert!(message.contains("was not replaced"), "{message}");
    assert!(left.is_empty());
    assert_eq!(bench.changing(), vec!["--export"]);
    assert_eq!(bench.registered(), vec!["Ubuntu"]);
    assert!(bench.old_folder().join("ext4.vhdx").is_file());
    assert!(bench.safety_copies().is_empty(), "half a safety copy was left");
    assert!(bench.journal.recover().expect("journal").is_empty());
}

#[tokio::test]
async fn when_unregistering_fails_the_backup_is_not_imported() {
    let bench = Bench::new();
    bench.host.set(|m| m.unregister_works = false);
    let failed = bench
        .restore(&replace(), &["distro:Ubuntu".to_string()])
        .await
        .expect_err("unregister failed");
    assert!(matches!(failed, RestoreError::Failed { .. }), "{failed:?}");
    assert_eq!(bench.changing(), vec!["--export", "--unregister"]);
    assert_eq!(bench.registered(), vec!["Ubuntu"]);
    assert!(bench.journal.recover().expect("journal").is_empty());
}

#[tokio::test]
async fn when_the_import_fails_after_unregistering_the_error_says_where_the_old_one_is() {
    let bench = Bench::new();
    bench.host.set(|m| m.import = Import::Fails);
    let failed = bench
        .restore(&replace(), &["distro:Ubuntu".to_string()])
        .await
        .expect_err("the import failed");
    let RestoreError::Failed { message, left } = &failed else { panic!("{failed:?}") };
    let copy = bench.safety_copies().pop().expect("the safety copy");
    assert!(message.contains("is gone"), "{message}");
    assert!(message.contains(&copy.display().to_string()), "{message}");
    assert!(message.contains("wsl --import Ubuntu"), "{message}");
    assert_eq!(
        left.removed.iter().map(|r| format!("{} {}", r.kind, r.name)).collect::<Vec<_>>(),
        vec!["distro Ubuntu"]
    );
    assert!(left.made.is_empty() && !left.undone, "{left:?}");
    assert_eq!(bench.registered(), Vec::<String>::new());
    assert!(copy.is_file(), "the safety copy is what is left of it");
    assert!(bench.journal.recover().expect("journal").is_empty());
}

// ---------------------------------------------------------------------------
// Half-done
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_import_that_fails_half_way_is_reported_and_never_unregistered() {
    let bench = Bench::new();
    bench.host.set(|m| m.import = Import::RegistersThenFails);
    let failed = bench.restore(&as_new(), &[]).await.expect_err("the import failed");
    let RestoreError::Failed { message, left } = &failed else { panic!("{failed:?}") };
    assert_eq!(
        left.made.iter().map(|r| format!("{} {}", r.kind, r.name)).collect::<Vec<_>>(),
        vec!["distro Ubuntu-restored"]
    );
    assert!(message.contains("wsl --unregister Ubuntu-restored"), "it says how: {message}");
    assert_eq!(bench.changing(), vec!["--import"], "and does not do it itself");
    assert_eq!(bench.registered(), vec!["Ubuntu", "Ubuntu-restored"]);

    // It is in the journal, for a later start to mention.
    let left = left_things(&bench.journal, &|_| false).expect("journal");
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].kind, left[0].name.as_str()), (MadeKind::Distro, "Ubuntu-restored"));
    // The ordinary recovery has nothing to do with it.
    let report = recover(&bench.journal, &NoEngines, bench.host.as_ref(), &Limits::default())
        .await
        .expect("recover");
    assert!(report.is_empty(), "{report:?}");

    let said = settle_left(&bench.journal, bench.host.as_ref(), &|_| false).expect("settle");
    assert_eq!(said.len(), 1);
    assert!(said[0].contains("wsl --unregister Ubuntu-restored"), "{}", said[0]);
    assert_eq!(bench.changing(), vec!["--import"], "settling never unregisters");
    assert_eq!(bench.registered(), vec!["Ubuntu", "Ubuntu-restored"]);
    assert!(bench.journal.recover().expect("journal").is_empty());
}

#[tokio::test]
async fn killed_during_the_import_the_journal_says_which_distribution_and_where() {
    let bench = Bench::new();
    bench.host.set(|m| m.import = Import::Hangs);
    let outcome =
        tokio::time::timeout(Duration::from_millis(700), bench.restore(&as_new(), &[])).await;
    assert!(outcome.is_err(), "the import was meant to still be running: {outcome:?}");

    let folder = bench.root.join("new").join("Ubuntu-restored");
    let left = left_things(&bench.journal, &|_| false).expect("journal");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].name, "Ubuntu-restored");
    assert_eq!(left[0].folder.as_deref(), Some(folder.display().to_string().as_str()));
    assert!(!left[0].replacing);
    assert_eq!(left[0].job_name.as_deref(), Some("Ubuntu, whole"));
    // A restore that is still running is not anybody's leftover.
    assert!(left_things(&bench.journal, &|run| run == RUN).expect("journal").is_empty());

    let said = settle_left(&bench.journal, bench.host.as_ref(), &|_| false).expect("settle");
    assert_eq!(said.len(), 1);
    assert!(said[0].contains("nothing registered under that name"), "{}", said[0]);
    assert!(said[0].contains(&folder.display().to_string()), "{}", said[0]);
    assert!(folder.join("ext4.vhdx").is_file(), "a folder with something in it is not deleted");
    assert_eq!(bench.changing(), vec!["--import"]);
    assert!(bench.journal.recover().expect("journal").is_empty());
}

#[tokio::test]
async fn killed_between_unregistering_and_importing_the_journal_says_where_the_old_one_went() {
    let bench = Bench::new();
    bench.host.set(|m| m.import = Import::Hangs);
    let outcome = tokio::time::timeout(
        Duration::from_millis(700),
        bench.restore(&replace(), &["distro:Ubuntu".to_string()]),
    )
    .await;
    assert!(outcome.is_err(), "{outcome:?}");
    assert_eq!(bench.registered(), Vec::<String>::new());
    let copy = bench.safety_copies().pop().expect("the safety copy");
    let left = left_things(&bench.journal, &|_| false).expect("journal");
    assert_eq!(left.len(), 1);
    assert!(left[0].replacing);
    assert_eq!(left[0].safety.as_deref(), Some(copy.display().to_string().as_str()));
    let said = settle_left(&bench.journal, bench.host.as_ref(), &|_| false).expect("settle");
    assert!(said[0].contains(&copy.display().to_string()), "{}", said[0]);
    assert!(copy.is_file());
}

#[tokio::test]
async fn a_cancelled_import_under_a_new_name_leaves_nothing() {
    let bench = Bench::new();
    bench.host.set(|m| m.import = Import::Hangs);
    let cancel = CancelToken::new();
    let stopper = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        stopper.cancel(CancelReason::Requested);
    });
    let stopped =
        tokio::time::timeout(Duration::from_secs(10), bench.restore_with(&as_new(), &[], cancel))
            .await
            .expect("a cancelled restore returns")
            .expect_err("it was cancelled");
    let RestoreError::Cancelled(left) = &stopped else { panic!("{stopped:?}") };
    assert!(left.is_empty() && left.undone, "{left:?}");
    assert_eq!(bench.registered(), vec!["Ubuntu"]);
    assert!(!bench.root.join("new").join("Ubuntu-restored").exists(), "its folder was left");
    assert_eq!(bench.changing(), vec!["--import"]);
    assert!(bench.journal.recover().expect("journal").is_empty());
}

// ---------------------------------------------------------------------------
// Refusals
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_folder_that_holds_something_is_refused() {
    let bench = Bench::new();
    let taken = bench.root.join("taken");
    std::fs::create_dir_all(&taken).expect("folder");
    std::fs::write(taken.join("notes.txt"), b"mine").expect("file");
    let options = WslRestoreOptions { location: Some(taken.clone()), ..as_new() };
    let plan = bench.plan(&options).await;
    let line = plan.checks.iter().find(|c| c.code == "location").expect("a location line");
    assert_eq!(line.level, "blocked");
    let sentence = refusal(bench.restore(&options, &[]).await);
    assert!(sentence.contains("not empty"), "{sentence}");
    assert_eq!(std::fs::read(taken.join("notes.txt")).expect("still there"), b"mine");

    // Another distribution's folder, even for a replace of a different one.
    let options = WslRestoreOptions {
        name: Some("Fresh".into()),
        location: Some(bench.old_folder()),
        ..as_new()
    };
    let sentence = refusal(bench.restore(&options, &[]).await);
    assert!(sentence.contains("another distribution"), "{sentence}");

    // A path that is not given in full.
    let options = WslRestoreOptions { location: Some(PathBuf::from("relative")), ..as_new() };
    refusal(bench.restore(&options, &[]).await);
    assert_eq!(bench.changing(), Vec::<String>::new());
}

#[tokio::test]
async fn too_little_room_is_a_refusal_with_the_numbers() {
    let bench = Bench::new();
    *bench.free.lock().expect("free") = Some(1024);
    let plan = bench.plan(&as_new()).await;
    let blocked: Vec<&str> =
        plan.checks.iter().filter(|c| c.level == "blocked").map(|c| c.code.as_str()).collect();
    assert_eq!(blocked, vec!["space", "space"], "staging and the disk's folder: {plan:?}");
    let sentence = refusal(bench.restore(&as_new(), &[]).await);
    assert!(sentence.contains("free") || sentence.contains("available"), "{sentence}");
    assert_eq!(bench.changing(), Vec::<String>::new());
}

#[tokio::test]
async fn a_backup_that_is_not_a_whole_distribution_is_not_imported() {
    let mut bench = Bench::new();
    bench.manifest.distros[0].capture = DistroCapture::LiveArchive;
    bench.manifest.distros[0].paths = vec!["/home".into()];
    let sentence = refusal(bench.restore(&as_new(), &[]).await);
    assert!(sentence.contains("not a whole distribution"), "{sentence}");
    assert_eq!(bench.changing(), Vec::<String>::new());
}

#[tokio::test]
async fn a_machine_without_wsl_and_the_system_account_are_refused() {
    let bench = Bench::new();
    bench.host.set(|m| m.windows = false);
    let sentence = refusal(bench.restore(&as_new(), &[]).await);
    assert!(sentence.contains("WSL is part of Windows"), "{sentence}");

    let bench = Bench::new();
    bench.host.set(|m| m.account = Account::Service);
    let sentence = refusal(bench.restore(&as_new(), &[]).await);
    assert!(sentence.contains("system account"), "{sentence}");
    assert_eq!(bench.host.ran(), Vec::<Vec<String>>::new());
}

#[tokio::test]
async fn which_distribution_must_be_said_when_the_backup_holds_several() {
    let mut bench = Bench::new();
    let mut second = bench.manifest.distros[0].clone();
    second.name = "Debian".into();
    second.key = manifest::part_key("Debian");
    bench.manifest.distros.push(second);
    let sentence = refusal(bench.restore(&as_new(), &[]).await);
    assert!(sentence.contains("Ubuntu") && sentence.contains("Debian"), "{sentence}");
}

// ---------------------------------------------------------------------------
// The user it opens as, and starting it
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_older_wsl_imports_and_says_how_to_set_the_user_by_hand() {
    let bench = Bench::new();
    bench.host.set(|m| m.wsl_version = Some((true, "WSL version: 2.0.9.0\n".into())));
    let plan = bench.plan(&as_new()).await;
    assert!(plan.opens_as.is_none());
    assert!(!plan.steps.iter().any(|s| s.kind == "set_user"));
    assert!(plan.warnings.iter().any(|w| w.contains("/etc/wsl.conf")), "{:?}", plan.warnings);
    let done = bench.restore(&as_new(), &[]).await.expect("imported");
    assert_eq!(bench.changing(), vec!["--import"]);
    assert!(done.opens_as.is_none());
    assert!(done.warnings.iter().any(|w| w.contains("default=andreas")), "{:?}", done.warnings);
}

#[tokio::test]
async fn failing_to_set_the_user_does_not_fail_the_restore() {
    let bench = Bench::new();
    bench.host.set(|m| m.set_user_works = false);
    let done = bench.restore(&as_new(), &[]).await.expect("imported");
    assert!(done.opens_as.is_none());
    assert!(done.warnings.iter().any(|w| w.contains("opens as root")), "{:?}", done.warnings);
    assert_eq!(bench.registered(), vec!["Ubuntu", "Ubuntu-restored"]);
    assert!(bench.journal.recover().expect("journal").is_empty());
}

#[tokio::test]
async fn the_user_is_left_alone_when_asked_and_starting_is_only_done_when_asked() {
    let bench = Bench::new();
    let options = WslRestoreOptions { default_user: false, start: true, ..as_new() };
    let done = bench.restore(&options, &[]).await.expect("imported");
    assert_eq!(bench.changing(), vec!["--import", "--distribution"]);
    assert!(done.started);
    assert_eq!(
        bench.host.changing()[1],
        vec!["--distribution", "Ubuntu-restored", "--exec", "true"]
    );
}

// ---------------------------------------------------------------------------
// To a file
// ---------------------------------------------------------------------------

#[tokio::test]
async fn saving_the_export_writes_one_new_file_and_runs_nothing() {
    let bench = Bench::new();
    let target = bench.root.join("ubuntu.tar");
    let options = WslRestoreOptions {
        choice: WslRestoreChoice::SaveExport,
        target: Some(target.clone()),
        ..as_new()
    };
    let plan = bench.plan(&options).await;
    assert_eq!(
        plan.steps.iter().map(|s| s.kind.as_str()).collect::<Vec<_>>(),
        vec!["stage", "save_file"]
    );
    bench.restore(&options, &[]).await.expect("saved");
    assert_eq!(
        std::fs::read(&target).expect("the file"),
        std::fs::read(bench.staged()).expect("the export")
    );
    assert_eq!(bench.host.ran(), Vec::<Vec<String>>::new(), "saving a file needs no WSL");

    // A file that is there is never written over.
    let sentence = refusal(bench.restore(&options, &[]).await);
    assert!(sentence.contains("exists"), "{sentence}");
}
