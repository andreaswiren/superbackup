//! A WSL distribution's backup, through the `Host` seam and nowhere else.
//!
//! **No `wsl.exe` process is made by anything in this file, and no real
//! `wsl --export` has ever been run by this code on any machine.** The
//! machine here is [`FakeHost`], which answers `wsl --list --verbose` from a
//! string, "writes" an export by creating a file, and records every command
//! it was handed. What these tests can show is what superbackup *asks for*
//! and in what order; what `wsl.exe` then does is
//! `docs/design/CONTAINERS.md` §10's to say, and it says UNVERIFIED.
//!
//! The last section is about the three real entry points. It tests the rule
//! each applies before it makes a process, as a plain function of the
//! command; it never calls the entry points themselves.

mod containers_support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use containers_support::*;
use superbackup_core::containers::backup::{
    recover, BackupError, Engines, Limits, Notice, Phase, ResumeReason,
};
use superbackup_core::containers::docker::Client;
use superbackup_core::containers::host::{self, Account, Pending};
use superbackup_core::containers::journal::{EntryKind, Journal, WSL_ENDPOINT};
use superbackup_core::containers::manifest::{self, WslManifest};
use superbackup_core::containers::wsl::{
    self, Capabilities, DistroName, Effect, ExportFormat, RegisteredDistro, Stream,
};
use superbackup_core::containers::wsl_backup::{back_up, WslBackup, WslRequest};
use superbackup_core::engine::{CancelReason, CancelToken};
use superbackup_core::model::{ContainerSettings, WhenRunning, WslSource};

const RUN: &str = "5d0c2b9e-1b1e-4f6e-8c53-9a7f1d2e3c44";
const GIB: u64 = 1024 * 1024 * 1024;

struct Bench {
    host: Arc<FakeHost>,
    root: PathBuf,
    journal: Journal,
    notices: Arc<Mutex<Vec<Notice>>>,
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Bench {
    fn new() -> Bench {
        let host = FakeHost::empty().with_wsl();
        host.set(|m| {
            m.account = Account::User;
            m.registered = vec![RegisteredDistro {
                guid: "{00000000-0000-0000-0000-000000000001}".into(),
                name: "Ubuntu".into(),
                generation: Some(2),
                default_uid: Some(1000),
                is_default: true,
                ..RegisteredDistro::default()
            }];
        });
        let root =
            std::env::temp_dir().join(format!("sb-wsl-backup-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(root.join("staging")).expect("staging");
        Bench {
            host,
            journal: Journal::at(root.join("journal.jsonl")),
            root,
            notices: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn staging(&self) -> PathBuf {
        self.root.join("staging")
    }

    fn source(&self) -> WslSource {
        WslSource::with_defaults("Ubuntu", &ContainerSettings::default())
    }

    fn request<'a>(
        &'a self,
        source: &'a WslSource,
        staging: &'a Path,
        unattended: bool,
        cancel: CancelToken,
    ) -> WslRequest<'a> {
        let notices = Arc::clone(&self.notices);
        WslRequest {
            host: self.host.as_ref(),
            source,
            unattended,
            engine_hosts: &[],
            staging,
            journal: &self.journal,
            run_id: RUN.to_string(),
            journal_tags: BTreeMap::from([
                ("job_id".to_string(), serde_json::json!("job-9")),
                ("job".to_string(), serde_json::json!("Ubuntu, whole")),
            ]),
            cancel,
            notify: Arc::new(move |notice| notices.lock().expect("notices").push(notice)),
            wait: Duration::from_millis(250),
            poll: Duration::from_millis(40),
            free_bytes: Some(u64::MAX),
        }
    }

    async fn run(&self, source: &WslSource, unattended: bool) -> Result<WslBackup, BackupError> {
        let staging = self.staging();
        back_up(self.request(source, &staging, unattended, CancelToken::new())).await
    }

    async fn recover(&self) -> superbackup_core::containers::backup::RecoveryReport {
        recover(&self.journal, &NoEngines, self.host.as_ref(), &Limits::default())
            .await
            .expect("recover")
    }

    /// Every file under the staging folder's `distros`.
    fn archives(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.staging().join("distros"))
            .map(|entries| entries.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    }

    fn notices(&self) -> Vec<Notice> {
        self.notices.lock().expect("notices").clone()
    }

    fn running(&self) -> bool {
        self.host.state_of("Ubuntu").as_deref() == Some("Running")
    }

    /// The verbs asked of the machine, in order, without the listings.
    fn verbs(&self) -> Vec<String> {
        self.host.disruptive().into_iter().map(|args| args[0].clone()).collect()
    }
}

/// Recovery's view of a machine with no container engine on it.
struct NoEngines;

impl Engines for NoEngines {
    fn client<'a>(&'a self, _: &'a str) -> Pending<'a, Option<Client>> {
        Box::pin(async { None })
    }
}

// ---------------------------------------------------------------------------
// What an export is, and what is asked of the machine for it
// ---------------------------------------------------------------------------

/// Someone asked for this run. The distribution is running; the export stops
/// it; it is started again; and the activity says which of those superbackup
/// did.
#[tokio::test]
async fn a_run_someone_asked_for_exports_a_running_distribution_and_starts_it_again() {
    let bench = Bench::new();
    let done = bench.run(&bench.source(), false).await.expect("the backup");

    let staging = bench.staging();
    let archive = staging.join("distros").join(format!("{}.tar", manifest::part_key("Ubuntu")));
    assert_eq!(bench.archives(), vec![archive.clone()]);
    assert_eq!(std::fs::metadata(&archive).expect("the export").len(), 64 * 1024);
    assert_eq!(done.bytes, 64 * 1024);
    let on_disk =
        WslManifest::parse(&std::fs::read(staging.join(manifest::FILE_NAME)).expect("manifest"))
            .expect("a manifest");
    assert_eq!(on_disk, done.manifest);
    assert_eq!(done.manifest.distros.len(), 1);
    assert_eq!(done.manifest.distros[0].name, "Ubuntu");
    assert_eq!(done.manifest.distros[0].default_uid, Some(1000));
    assert_eq!(done.manifest.summary(), "WSL distribution Ubuntu");
    let restore = std::fs::read_to_string(staging.join("RESTORE.txt")).expect("restore notes");
    assert!(restore.contains("wsl --import Ubuntu"), "{restore}");
    assert!(restore.is_ascii());

    // Exactly one export and one start, in that order, and the export is of
    // the distribution named into the staging folder.
    let asked = bench.host.disruptive();
    assert_eq!(asked.len(), 2, "{asked:#?}");
    assert_eq!(asked[0][..2], ["--export".to_string(), "Ubuntu".to_string()]);
    assert_eq!(PathBuf::from(&asked[0][2]), archive);
    assert_eq!(asked[0].len(), 3, "a plain tar is asked for with no --format: {asked:#?}");
    assert_eq!(asked[1], ["--distribution", "Ubuntu", "--exec", "true"]);
    assert!(bench.running(), "the distribution was left stopped");
    assert!(bench.journal.recover().expect("journal").is_empty());
    assert!(done.warnings.is_empty() && done.notes.is_empty(), "{done:?}");

    let notices = bench.notices();
    assert!(notices.contains(&Notice::Interrupted {
        name: "Ubuntu".into(),
        id: "Ubuntu".into(),
        paused: false
    }));
    assert!(notices.contains(&Notice::Resumed {
        name: "Ubuntu".into(),
        id: "Ubuntu".into(),
        paused: false,
        reason: ResumeReason::AfterBackup
    }));
    assert!(
        notices.iter().any(|n| matches!(n, Notice::Phase { phase: Phase::Export, detail }
            if detail.contains("which stops it and everything running in it"))),
        "the run did not say the export stops the distribution: {notices:#?}"
    );
    // Nothing else was ever asked of WSL.
    for args in bench.host.ran() {
        let verb = args.first().map(String::as_str).unwrap_or_default();
        assert!(
            matches!(verb, "--list" | "--version" | "--export" | "--distribution"),
            "an unexpected wsl.exe command was asked for: {args:?}"
        );
    }
}

/// One that was not running is exported and left not running.
#[tokio::test]
async fn a_stopped_distribution_is_exported_and_left_stopped() {
    let bench = Bench::new();
    bench.host.set_state("Ubuntu", "Stopped");
    let done = bench.run(&bench.source(), true).await.expect("the backup");
    assert_eq!(bench.verbs(), ["--export"]);
    assert!(!bench.running());
    assert!(done.notes.is_empty());
    assert!(
        !bench.notices().iter().any(|n| matches!(n, Notice::Interrupted { .. })),
        "nothing was interrupted, and the activity must not say something was"
    );
}

/// "Start it again afterwards" switched off: it stays down, and the run says
/// that it was the one that stopped it.
#[tokio::test]
async fn a_job_told_not_to_start_it_again_leaves_it_stopped_and_says_so() {
    let bench = Bench::new();
    let source = WslSource { start_again: false, ..bench.source() };
    let done = bench.run(&source, false).await.expect("the backup");
    assert_eq!(bench.verbs(), ["--export"]);
    assert!(!bench.running());
    assert_eq!(done.notes.len(), 1, "{:?}", done.notes);
    assert!(done.notes[0].contains("was stopped by the export"), "{:?}", done.notes);
    assert!(bench.journal.recover().expect("journal").is_empty(), "nothing is owed a start");
}

// ---------------------------------------------------------------------------
// "If a distribution is in use"
// ---------------------------------------------------------------------------

#[tokio::test]
async fn unattended_a_job_that_skips_leaves_a_running_distribution_alone() {
    let bench = Bench::new();
    let source = WslSource { when_running: WhenRunning::Skip, ..bench.source() };
    let outcome = bench.run(&source, true).await;
    let Err(BackupError::Skip(reason)) = outcome else {
        panic!("expected a skip, got {outcome:?}");
    };
    assert!(reason.contains("Ubuntu is running"), "{reason}");
    assert_eq!(bench.verbs(), Vec::<String>::new(), "something was done to a distribution in use");
    assert!(bench.running());
    assert!(!bench.staging().join("distros").exists());
}

#[tokio::test]
async fn unattended_a_job_that_waits_gives_up_and_skips_when_it_stays_in_use() {
    let bench = Bench::new();
    let source = WslSource { when_running: WhenRunning::WaitThenSkip, ..bench.source() };
    let started = std::time::Instant::now();
    let outcome = bench.run(&source, true).await;
    let Err(BackupError::Skip(reason)) = outcome else {
        panic!("expected a skip, got {outcome:?}");
    };
    assert!(started.elapsed() >= Duration::from_millis(200), "it did not wait");
    assert!(reason.contains("was still running after 30 minutes"), "{reason}");
    assert_eq!(bench.verbs(), Vec::<String>::new());
    assert!(bench.running());
    let listings = bench.host.ran().iter().filter(|a| a[0] == "--list").count();
    assert!(listings >= 3, "it asked {listings} times while waiting");
}

/// The person closes their terminals while the job waits: it goes ahead, and
/// since it did not stop anything, starts nothing.
#[tokio::test]
async fn unattended_a_job_that_waits_goes_ahead_once_the_distribution_stops() {
    let bench = Bench::new();
    let source = WslSource { when_running: WhenRunning::WaitThenSkip, ..bench.source() };
    let host = Arc::clone(&bench.host);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        host.set_state("Ubuntu", "Stopped");
    });
    bench.run(&source, true).await.expect("the backup");
    assert_eq!(bench.verbs(), ["--export"]);
    assert!(!bench.running(), "a distribution its owner stopped was started");
}

#[tokio::test]
async fn unattended_a_job_told_to_export_anyway_does() {
    let bench = Bench::new();
    let source = WslSource { when_running: WhenRunning::ExportAnyway, ..bench.source() };
    bench.run(&source, true).await.expect("the backup");
    assert_eq!(bench.verbs(), ["--export", "--distribution"]);
    assert!(bench.running());
}

/// Cancelled while it waits: nothing was touched and it says cancelled, not
/// skipped.
#[tokio::test]
async fn cancelled_while_waiting_nothing_was_touched() {
    let bench = Bench::new();
    let source = WslSource { when_running: WhenRunning::WaitThenSkip, ..bench.source() };
    let cancel = CancelToken::new();
    let stopper = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(60)).await;
        stopper.cancel(CancelReason::Requested);
    });
    let staging = bench.staging();
    let outcome = back_up(bench.request(&source, &staging, true, cancel)).await;
    assert_eq!(outcome.err(), Some(BackupError::Cancelled));
    assert_eq!(bench.verbs(), Vec::<String>::new());
}

// ---------------------------------------------------------------------------
// Refusals, each before anything is touched
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_engines_own_distribution_is_refused() {
    let bench = Bench::new();
    let source = WslSource { distro: "docker-desktop".into(), ..bench.source() };
    let outcome = bench.run(&source, false).await;
    let Err(BackupError::Refused(reason)) = outcome else {
        panic!("expected a refusal, got {outcome:?}");
    };
    assert!(reason.contains("belongs to Docker Desktop"), "{reason}");
    assert_eq!(bench.verbs(), Vec::<String>::new());
}

#[tokio::test]
async fn the_service_account_is_told_it_has_no_distributions() {
    let bench = Bench::new();
    bench.host.set(|m| m.account = Account::Service);
    let outcome = bench.run(&bench.source(), false).await;
    let Err(BackupError::Refused(reason)) = outcome else {
        panic!("expected a refusal, got {outcome:?}");
    };
    assert!(reason.contains("Run superbackup as yourself"), "{reason}");
    assert_eq!(bench.host.ran(), Vec::<Vec<String>>::new(), "wsl.exe was run as the service");
}

#[tokio::test]
async fn a_computer_without_wsl_refuses_without_running_anything() {
    let bench = Bench::new();
    bench.host.set(|m| m.windows = false);
    let outcome = bench.run(&bench.source(), false).await;
    assert!(matches!(outcome, Err(BackupError::Refused(_))), "{outcome:?}");
    assert_eq!(bench.host.ran(), Vec::<Vec<String>>::new());
}

#[tokio::test]
async fn a_distribution_that_is_gone_fails_and_says_what_to_do() {
    let bench = Bench::new();
    let source = WslSource { distro: "Debian".into(), ..bench.source() };
    let outcome = bench.run(&source, false).await;
    let Err(BackupError::Failed(reason)) = outcome else {
        panic!("expected a failure, got {outcome:?}");
    };
    assert!(reason.contains("There is no WSL distribution called Debian any more"), "{reason}");
    assert_eq!(bench.verbs(), Vec::<String>::new());
}

#[tokio::test]
async fn a_name_that_could_be_an_option_never_reaches_wsl() {
    let bench = Bench::new();
    for name in ["--unregister", "Ubuntu --shutdown", "", "a/b"] {
        let source = WslSource { distro: name.into(), ..bench.source() };
        let outcome = bench.run(&source, false).await;
        assert!(matches!(outcome, Err(BackupError::Refused(_))), "{name:?}: {outcome:?}");
    }
    assert_eq!(bench.host.ran(), Vec::<Vec<String>>::new());
}

/// An 8 GB disk and 1 GB free. Found out while the distribution is still
/// running.
#[tokio::test]
async fn too_little_room_is_refused_with_numbers_while_it_is_still_running() {
    let bench = Bench::new();
    let staging = bench.staging();
    let source = bench.source();
    let mut request = bench.request(&source, &staging, false, CancelToken::new());
    request.free_bytes = Some(GIB);
    let outcome = back_up(request).await;
    let Err(BackupError::Refused(reason)) = outcome else {
        panic!("expected a refusal, got {outcome:?}");
    };
    assert!(reason.contains("Exporting Ubuntu needs about 8.1 GB free"), "{reason}");
    assert!(reason.contains("1.0 GB is available"), "{reason}");
    assert!(reason.contains("Nothing was stopped"), "{reason}");
    assert_eq!(bench.verbs(), Vec::<String>::new());
    assert!(bench.running());
}

// ---------------------------------------------------------------------------
// Going wrong, being stopped, being killed
// ---------------------------------------------------------------------------

/// The export fails. By then the distribution is down, so it is started
/// again all the same, and no half-written archive is left to be uploaded.
#[tokio::test]
async fn an_export_that_fails_still_starts_the_distribution_again() {
    let bench = Bench::new();
    bench.host.set(|m| m.export = Export::Fails);
    let outcome = bench.run(&bench.source(), false).await;
    let Err(BackupError::Failed(reason)) = outcome else {
        panic!("expected a failure, got {outcome:?}");
    };
    assert!(reason.contains("WSL reported a failure while exporting Ubuntu"), "{reason}");
    assert_eq!(bench.verbs(), ["--export", "--distribution"]);
    assert!(bench.running());
    assert_eq!(bench.archives(), Vec::<PathBuf>::new(), "a failed export was left behind");
    assert!(!bench.staging().join(manifest::FILE_NAME).exists());
    assert!(bench
        .notices()
        .iter()
        .any(|n| matches!(n, Notice::Resumed { reason: ResumeReason::AfterFailure, .. })));
    assert!(bench.journal.recover().expect("journal").is_empty());
}

#[tokio::test]
async fn cancelled_during_the_export_the_distribution_is_started_again() {
    for reason in [CancelReason::Requested, CancelReason::Timeout] {
        let bench = Bench::new();
        bench.host.set(|m| m.export = Export::Hangs);
        let cancel = CancelToken::new();
        let stopper = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            stopper.cancel(reason);
        });
        let staging = bench.staging();
        let source = bench.source();
        let outcome = tokio::time::timeout(
            Duration::from_secs(20),
            back_up(bench.request(&source, &staging, false, cancel)),
        )
        .await
        .expect("the run returned");
        assert_eq!(outcome.err(), Some(BackupError::Cancelled));
        assert_eq!(bench.verbs(), ["--export", "--distribution"]);
        assert!(bench.running(), "{reason:?}: the distribution was left stopped");
        assert_eq!(
            bench.archives(),
            Vec::<PathBuf>::new(),
            "half an export was left to be uploaded"
        );
        assert!(bench.journal.recover().expect("journal").is_empty());
    }
}

/// The process dies in the middle of the export. The journal already knows,
/// and the next start brings the distribution back.
#[tokio::test]
async fn killed_during_the_export_the_next_start_starts_the_distribution() {
    let bench = Bench::new();
    bench.host.set(|m| m.export = Export::Hangs);
    let outcome =
        tokio::time::timeout(Duration::from_millis(400), bench.run(&bench.source(), false)).await;
    assert!(outcome.is_err(), "the export was meant to still be going when it was killed");
    assert!(!bench.running());

    let left = bench.journal.recover().expect("journal");
    assert_eq!(left.distros.len(), 1, "{left:?}");
    assert_eq!(left.distros[0].kind, EntryKind::Distro);
    assert_eq!(left.distros[0].endpoint, WSL_ENDPOINT);
    assert_eq!(left.distros[0].container_id, "Ubuntu");
    assert_eq!(left.distros[0].run_id, RUN);

    let report = bench.recover().await;
    assert_eq!(report.resumed.len(), 1, "{report:?}");
    assert!(report.resumed[0].acted && report.resumed[0].error.is_none(), "{report:?}");
    assert_eq!(report.resumed[0].job_name.as_deref(), Some("Ubuntu, whole"));
    assert_eq!(report.interrupted_runs().len(), 1);
    assert!(bench.running());
    assert!(bench.journal.recover().expect("journal").is_empty());

    // Again: nothing is owed, nothing is run.
    let before = bench.host.ran().len();
    assert!(bench.recover().await.is_empty());
    assert_eq!(bench.host.ran().len(), before);
}

/// Its owner opened a terminal before superbackup came back: it is running,
/// and recovery asks first.
#[tokio::test]
async fn recovery_does_not_start_a_distribution_that_is_already_running() {
    let bench = Bench::new();
    bench.host.set(|m| m.export = Export::Hangs);
    let _ =
        tokio::time::timeout(Duration::from_millis(400), bench.run(&bench.source(), false)).await;
    bench.host.set_state("Ubuntu", "Running");
    let report = bench.recover().await;
    assert!(!report.resumed[0].acted, "{report:?}");
    assert_eq!(bench.verbs(), ["--export"], "a running distribution was started");
    assert!(bench.journal.recover().expect("journal").is_empty());
}

/// It will not start. That is a warning on a backup that was otherwise made,
/// and the journal keeps the entry for the next start to try.
#[tokio::test]
async fn a_distribution_that_will_not_start_again_is_reported_and_remembered() {
    let bench = Bench::new();
    bench.host.set(|m| m.start_works = false);
    let done = bench.run(&bench.source(), false).await.expect("the backup");
    assert_eq!(done.warnings.len(), 1, "{:?}", done.warnings);
    assert!(done.warnings[0].contains("Ubuntu could not be started again"), "{:?}", done.warnings);
    assert!(bench.notices().iter().any(|n| matches!(n, Notice::LeftStopped { .. })));
    assert_eq!(bench.journal.recover().expect("journal").distros.len(), 1);

    bench.host.set(|m| m.start_works = true);
    let report = bench.recover().await;
    assert!(report.left_stopped().is_empty(), "{report:?}");
    assert!(bench.running());
}

// ---------------------------------------------------------------------------
// The rule each real entry point applies before it makes a process
// ---------------------------------------------------------------------------

/// `run_read_only`, `run_export` and `run_start` each begin by asking one of
/// these three questions and refuse on a no. They are asked here of every
/// kind of command there is. The entry points themselves are never called:
/// no test in this repository makes a `wsl.exe` process that could change
/// anything.
#[test]
fn each_entry_point_accepts_its_own_kind_of_command_and_no_other() {
    let ubuntu = DistroName::parse("Ubuntu").expect("a name");
    let export = wsl::export(
        &ubuntu,
        &Stream::File(std::env::temp_dir().join("never-written.tar")),
        ExportFormat::Tar,
        Capabilities::for_version(None),
        None,
    )
    .expect("an export command");
    let start = wsl::start(&ubuntu);
    let terminate = wsl::terminate(&ubuntu);
    let unregister = wsl::unregister(&ubuntu);
    let whoami = wsl::user_of_uid(&ubuntu, 1000);
    let list = wsl::list_verbose();
    let version = wsl::version();

    // (command, reads, exports, starts)
    let table = [
        ("a listing", &list, true, false, false),
        ("the version", &version, true, false, false),
        ("an export", &export, false, true, false),
        ("a start", &start, false, false, true),
        ("a terminate", &terminate, false, false, false),
        ("an unregister", &unregister, false, false, false),
        ("another program run inside", &whoami, false, false, false),
    ];
    for (what, command, reads, exports, starts) in table {
        assert_eq!(host::is_read_only(command), reads, "{what}, as a read");
        assert_eq!(host::is_export(command), exports, "{what}, as an export");
        assert_eq!(host::is_start(command), starts, "{what}, as a start");
    }

    // A command is judged by its verb as well as by what it claims to be.
    for honest in [&terminate, &unregister, &export, &start] {
        for claimed in [Effect::ReadOnly, Effect::StopsDistribution, Effect::RunsInside] {
            let mut disguised = (*honest).clone();
            disguised.effect = claimed;
            let verb = disguised.args_lossy()[0].clone();
            assert!(!host::is_read_only(&disguised), "{verb} claiming {claimed:?}, as a read");
            assert_eq!(
                host::is_export(&disguised),
                verb == "--export" && claimed == Effect::StopsDistribution,
                "{verb} claiming {claimed:?}, as an export"
            );
            assert_eq!(
                host::is_start(&disguised),
                verb == "--distribution" && claimed == Effect::RunsInside,
                "{verb} claiming {claimed:?}, as a start"
            );
        }
    }
}
