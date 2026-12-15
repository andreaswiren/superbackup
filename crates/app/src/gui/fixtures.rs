//! A believable machine, for render tests and for the screenshots the design
//! review works from.
//!
//! The ids are constants so a test can navigate straight to a fixture's editor,
//! and so a screenshot is byte-identical between runs of the same build.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]
use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{Duration, TimeZone, Utc};
use uuid::Uuid;

use superbackup_core::error::ErrorCode;
use superbackup_core::model::{
    BandwidthSettings, Destination, DestinationKind, EncryptionSettings, ExclusionSet, Job,
    JobHooks, ProviderKind, RetentionPolicy, S3Credentials, S3Flavour, Schedule, SecretRef, Source,
    StorageProvider, TimeOfDay,
};
use superbackup_core::state::{
    DestinationRun, Event, Health, JobRun, JobSummary, Progress, RunError, RunStatus, Severity,
    StatusSnapshot, Trigger,
};

use super::data::Data;

pub const JOB_DEV: Uuid = Uuid::from_u128(0x11110000_0000_4000_8000_000000000001);
pub const JOB_DOCS: Uuid = Uuid::from_u128(0x11110000_0000_4000_8000_000000000002);
pub const JOB_PHOTOS: Uuid = Uuid::from_u128(0x11110000_0000_4000_8000_000000000003);
pub const JOB_VM: Uuid = Uuid::from_u128(0x11110000_0000_4000_8000_000000000004);

pub const DEST_LOCAL: Uuid = Uuid::from_u128(0x22220000_0000_4000_8000_000000000001);
pub const DEST_ONEDRIVE: Uuid = Uuid::from_u128(0x22220000_0000_4000_8000_000000000002);
pub const DEST_S3: Uuid = Uuid::from_u128(0x22220000_0000_4000_8000_000000000003);
pub const DEST_MIRROR: Uuid = Uuid::from_u128(0x22220000_0000_4000_8000_000000000004);

pub const PROVIDER_STORJ: Uuid = Uuid::from_u128(0x33330000_0000_4000_8000_000000000001);
pub const PROVIDER_B2: Uuid = Uuid::from_u128(0x33330000_0000_4000_8000_000000000002);
/// A Google account. Not part of [`providers`]: the fixture machine has two
/// bucket providers and every count and screenshot was built on that. A shot
/// or test that is about Google Drive adds it with [`add_google`].
pub const PROVIDER_GOOGLE: Uuid = Uuid::from_u128(0x33330000_0000_4000_8000_000000000003);
pub const DEST_GOOGLE: Uuid = Uuid::from_u128(0x22220000_0000_4000_8000_000000000005);

pub const RUN_ACTIVE: Uuid = Uuid::from_u128(0x44440000_0000_4000_8000_000000000001);
pub const RUN_PARTIAL: Uuid = Uuid::from_u128(0x44440000_0000_4000_8000_000000000002);
pub const RUN_CLEAN: Uuid = Uuid::from_u128(0x44440000_0000_4000_8000_000000000003);

const PROJECT_WORK: Uuid = Uuid::from_u128(0x55550000_0000_4000_8000_000000000001);

fn path(windows: &str, unix: &str) -> PathBuf {
    PathBuf::from(if cfg!(windows) { windows } else { unix })
}

pub fn providers() -> Vec<StorageProvider> {
    vec![
        StorageProvider {
            id: PROVIDER_STORJ,
            name: "StorJ eu-1 (personal)".into(),
            kind: ProviderKind::S3 {
                endpoint: "https://gateway.storjshare.io".into(),
                region: "eu-1".into(),
                credentials: S3Credentials::for_provider(&PROVIDER_STORJ),
                tls: true,
                path_style: false,
                flavour: S3Flavour::Storj,
                admin_url: Some("https://storj.io/login".into()),
            },
            notes: "Offsite copies. Billed monthly.".into(),
            created_at: Utc::now() - Duration::days(120),
            last_verified_at: Some(Utc::now() - Duration::hours(30)),
        },
        StorageProvider {
            id: PROVIDER_B2,
            name: "Backblaze B2 (archive)".into(),
            kind: ProviderKind::S3 {
                endpoint: "https://s3.eu-central-003.backblazeb2.com".into(),
                region: "eu-central-003".into(),
                credentials: S3Credentials::for_provider(&PROVIDER_B2),
                tls: true,
                path_style: false,
                flavour: S3Flavour::BackblazeB2,
                admin_url: None,
            },
            notes: String::new(),
            created_at: Utc::now() - Duration::days(40),
            last_verified_at: None,
        },
    ]
}

pub fn destinations() -> Vec<Destination> {
    vec![
        Destination {
            shared: false,
            id: DEST_LOCAL,
            name: "Local repo".into(),
            kind: DestinationKind::LocalRepository {
                path: path(r"D:\superbackup\andreas-pc\repository", "/srv/backups/andreas-pc"),
            },
            encryption: Some(EncryptionSettings::default()),
            passphrase_ref: Some(SecretRef::new("repo", &DEST_LOCAL)),
            retention: RetentionPolicy::default(),
            enabled: true,
            auto_discovered: false,
            bandwidth: None,
            replicate_from: None,
            created_at: Utc::now() - Duration::days(120),
            last_verified_at: Some(Utc::now() - Duration::hours(2)),
        },
        Destination {
            shared: false,
            id: DEST_ONEDRIVE,
            name: "OneDrive".into(),
            kind: DestinationKind::OneDrive {
                path: path(
                    r"C:\Users\andreas\OneDrive\superbackup",
                    "/home/andreas/OneDrive/superbackup",
                ),
                account: Some("andreas@example.com".into()),
            },
            encryption: Some(EncryptionSettings::default()),
            passphrase_ref: Some(SecretRef::new("repo", &DEST_ONEDRIVE)),
            retention: RetentionPolicy::default(),
            enabled: true,
            auto_discovered: true,
            bandwidth: None,
            replicate_from: None,
            created_at: Utc::now() - Duration::days(120),
            last_verified_at: Some(Utc::now() - Duration::days(2)),
        },
        Destination {
            shared: false,
            id: DEST_S3,
            name: "StorJ offsite".into(),
            kind: DestinationKind::S3 {
                provider_id: PROVIDER_STORJ,
                bucket: "storj-backups".into(),
                prefix: "superbackup/andreas-pc-a3f9c2d1/".into(),
                credential_override: None,
            },
            encryption: Some(EncryptionSettings::default()),
            passphrase_ref: Some(SecretRef::new("repo", &DEST_S3)),
            retention: RetentionPolicy::default(),
            enabled: true,
            auto_discovered: false,
            bandwidth: Some(BandwidthSettings {
                upload_kbps: Some(2000),
                download_kbps: None,
                schedule: None,
            }),
            replicate_from: None,
            created_at: Utc::now() - Duration::days(110),
            last_verified_at: None,
        },
        Destination {
            shared: false,
            id: DEST_MIRROR,
            name: "Desktop mirror".into(),
            kind: DestinationKind::LocalMirror {
                path: path(r"E:\mirror\documents", "/media/usb/mirror/documents"),
            },
            encryption: None,
            passphrase_ref: None,
            retention: RetentionPolicy::default(),
            enabled: true,
            auto_discovered: false,
            bandwidth: None,
            replicate_from: None,
            created_at: Utc::now() - Duration::days(30),
            last_verified_at: Some(Utc::now() - Duration::days(9)),
        },
    ]
}

pub fn jobs() -> Vec<Job> {
    let base = |id: Uuid, name: &str| Job {
        content: superbackup_core::model::JobContent::Files,
        containers: None,
        wsl: None,
        id,
        name: name.into(),
        project_id: None,
        description: String::new(),
        sources: vec![],
        destination_ids: vec![],
        schedule: Schedule::Daily { times: vec![TimeOfDay { hour: 2, minute: 0 }] },
        exclusions: ExclusionSet::default(),
        retry: Default::default(),
        bandwidth: None,
        retention: None,
        enabled: true,
        timeout_minutes: None,
        hooks: JobHooks::default(),
        continue_on_destination_error: true,
        created_at: Utc::now() - Duration::days(120),
        tags: vec![],
    };

    let mut dev = base(JOB_DEV, "Dev code");
    dev.description = "Everything under the projects folder".into();
    dev.project_id = Some(PROJECT_WORK);
    dev.sources = vec![
        Source::new(path(r"C:\Users\andreas\dev", "/home/andreas/dev")),
        Source::new(path(r"C:\Users\andreas\source\repos", "/home/andreas/source/repos")),
    ];
    dev.destination_ids = vec![DEST_LOCAL, DEST_ONEDRIVE, DEST_S3];
    dev.exclusions = ExclusionSet::developer_defaults();
    dev.tags = vec!["work".into(), "code".into()];

    let mut docs = base(JOB_DOCS, "Documents");
    docs.sources = vec![
        Source::new(path(r"C:\Users\andreas\Documents", "/home/andreas/Documents")),
        Source::new(path(r"C:\Users\andreas\Desktop", "/home/andreas/Desktop")),
    ];
    docs.destination_ids = vec![DEST_LOCAL, DEST_ONEDRIVE, DEST_MIRROR];
    docs.schedule = Schedule::Daily {
        times: vec![TimeOfDay { hour: 9, minute: 0 }, TimeOfDay { hour: 18, minute: 0 }],
    };

    let mut photos = base(JOB_PHOTOS, "Photos");
    photos.sources = vec![Source::new(path(r"D:\Photos", "/home/andreas/Pictures"))];
    photos.destination_ids = vec![DEST_S3];
    photos.schedule =
        Schedule::Weekly { weekdays: vec![6], times: vec![TimeOfDay { hour: 3, minute: 30 }] };

    let mut vm = base(JOB_VM, "Scratch VM");
    vm.sources = vec![Source::new(path(r"D:\VMs", "/var/lib/libvirt/images"))];
    vm.destination_ids = vec![DEST_LOCAL];
    vm.enabled = false;
    vm.schedule = Schedule::Manual;

    vec![dev, docs, photos, vm]
}

fn destination_run(
    id: Uuid,
    name: &str,
    status: RunStatus,
    processed: u64,
    total: Option<u64>,
    uploaded: u64,
) -> DestinationRun {
    DestinationRun {
        destination_id: id,
        destination_name: name.into(),
        status,
        started_at: Some(Utc::now() - Duration::minutes(4)),
        finished_at: status.is_terminal().then(|| Utc::now() - Duration::seconds(20)),
        progress: Progress {
            files_processed: processed,
            files_total: Some(120_000),
            bytes_processed: (processed as f64 * 78_000.0) as u64,
            bytes_total: total,
            bytes_uploaded: uploaded,
            bytes_per_second: 19_100_000.0,
            upload_bytes_per_second: 8_400_000.0,
            files_cached: 71_090,
            errors_ignored: 0,
            current_path: None,
            estimated_seconds_remaining: (!status.is_terminal()).then_some(190),
        },
        snapshot_id: status.is_terminal().then(|| "k9f2ab7c31de4f0a8c2b".to_string()),
        error: None,
        warnings: vec![],
        notes: Vec::new(),
        replicated_from: None,
        skipped_reason: None,
    }
}

/// A job running to three destinations, at three different points — the shape
/// the whole product exists to make visible.
pub fn active_run() -> JobRun {
    let mut run = JobRun {
        skipped_because: None,
        run_id: RUN_ACTIVE,
        job_id: JOB_DEV,
        job_name: "Dev code".into(),
        trigger: Trigger::Schedule,
        status: RunStatus::Running,
        started_at: Utc::now() - Duration::seconds(252),
        finished_at: None,
        destinations: vec![
            destination_run(
                DEST_LOCAL,
                "Local repo",
                RunStatus::Running,
                85_200,
                Some(9_770_000_000),
                4_400_000_000,
            ),
            destination_run(
                DEST_ONEDRIVE,
                "OneDrive",
                RunStatus::Running,
                45_600,
                Some(9_770_000_000),
                2_360_000_000,
            ),
            destination_run(
                DEST_S3,
                "StorJ offsite",
                RunStatus::Succeeded,
                120_000,
                Some(9_770_000_000),
                883_000_000,
            ),
        ],
    };
    if let Some(first) = run.destinations.first_mut() {
        first.progress.current_path = Some(
            path(
                r"C:\Users\andreas\dev\web\src\components\Dashboard.tsx",
                "/home/andreas/dev/web/src/components/Dashboard.tsx",
            )
            .to_string_lossy()
            .into_owned(),
        );
    }
    run.status = run.derive_status();
    run
}

/// A finished run that succeeded to two destinations and failed at the third.
/// `derive_status` refuses to call this a success, and neither does the
/// interface.
pub fn partial_failure_run() -> JobRun {
    let mut failed = destination_run(
        DEST_S3,
        "StorJ offsite",
        RunStatus::Failed,
        18_400,
        Some(9_770_000_000),
        0,
    );
    failed.error = Some(RunError {
        code: ErrorCode::Kopia,
        message: "The endpoint answered, but rejected these credentials.".into(),
        hint: Some(
            "Check the access key on StorJ eu-1 (personal), then verify the destination.".into(),
        ),
        detail: Some(
            "kopia: error connecting to repository: unable to list from the blob store: \
             The request signature we calculated does not match the signature you provided.\n\
             AccessDenied: status 403"
                .into(),
        ),
        occurred_at: Utc::now() - Duration::hours(6),
    });
    failed.snapshot_id = None;

    let mut warned = destination_run(
        DEST_ONEDRIVE,
        "OneDrive",
        RunStatus::SucceededWithWarnings,
        119_940,
        Some(9_770_000_000),
        2_360_000_000,
    );
    warned.progress.errors_ignored = 12;
    warned.warnings = vec![
        "unreadable file: C:\\Users\\andreas\\dev\\web\\.next\\cache\\swc\\plugin.bin".into(),
        "skipped a socket: /home/andreas/dev/tmp/agent.sock".into(),
    ];

    let mut run = JobRun {
        skipped_because: None,
        run_id: RUN_PARTIAL,
        job_id: JOB_DEV,
        job_name: "Dev code".into(),
        trigger: Trigger::Schedule,
        status: RunStatus::Failed,
        started_at: Utc::now() - Duration::hours(6),
        finished_at: Some(Utc::now() - Duration::hours(6) + Duration::seconds(252)),
        destinations: vec![
            destination_run(
                DEST_LOCAL,
                "Local repo",
                RunStatus::Succeeded,
                120_000,
                Some(9_770_000_000),
                4_400_000_000,
            ),
            warned,
            failed,
        ],
    };
    run.status = run.derive_status();
    run
}

pub fn history() -> Vec<JobRun> {
    let mut runs = vec![partial_failure_run()];
    for day in 0..6 {
        for (index, (job_id, name)) in
            [(JOB_DOCS, "Documents"), (JOB_DEV, "Dev code")].into_iter().enumerate()
        {
            let started = Utc::now() - Duration::days(day) - Duration::hours(index as i64 * 5 + 3);
            let mut run = JobRun {
                skipped_because: None,
                run_id: if day == 0 && index == 0 { RUN_CLEAN } else { Uuid::new_v4() },
                job_id,
                job_name: name.into(),
                trigger: Trigger::Schedule,
                status: RunStatus::Succeeded,
                started_at: started,
                finished_at: Some(started + Duration::seconds(62 + day * 11)),
                destinations: vec![
                    destination_run(
                        DEST_LOCAL,
                        "Local repo",
                        RunStatus::Succeeded,
                        84_000,
                        Some(2_400_000_000),
                        46_000_000,
                    ),
                    destination_run(
                        DEST_ONEDRIVE,
                        "OneDrive",
                        RunStatus::Succeeded,
                        84_000,
                        Some(2_400_000_000),
                        46_000_000,
                    ),
                ],
            };
            run.status = run.derive_status();
            runs.push(run);
        }
    }
    runs
}

pub fn events() -> Vec<Event> {
    let mut out = vec![
        Event::info("job.started", "Dev code started (Schedule)")
            .with_job(JOB_DEV)
            .with_run(RUN_ACTIVE),
        Event::warn("dest.warning", "OneDrive finished with 12 unreadable files")
            .with_job(JOB_DEV)
            .with_destination(DEST_ONEDRIVE),
        Event::error("dest.failed", "StorJ offsite rejected the stored credentials")
            .with_job(JOB_DEV)
            .with_destination(DEST_S3),
        Event::info("vault.unlocked", "The vault was unlocked"),
        Event::info("repo.maintenance", "Maintenance finished on Local repo")
            .with_destination(DEST_LOCAL),
        Event::new(Severity::Debug, "kopia.invoke", "kopia snapshot create (2 sources)"),
    ];
    for (index, event) in out.iter_mut().enumerate() {
        event.at = Utc::now() - Duration::minutes(index as i64 * 37);
    }
    out
}

pub fn summaries() -> BTreeMap<Uuid, JobSummary> {
    let mut map = BTreeMap::new();
    map.insert(
        JOB_DEV,
        JobSummary {
            last_run: Some(Utc::now() - Duration::hours(6)),
            last_success: Some(Utc::now() - Duration::hours(30)),
            last_status: Some(RunStatus::Failed),
            last_error: None,
            next_run: Some(Utc::now() + Duration::hours(4)),
            consecutive_failures: 2,
            total_runs: 412,
            last_uploaded_bytes: 883_000_000,
            average_duration_seconds: Some(252),
        },
    );
    map.insert(
        JOB_DOCS,
        JobSummary {
            last_run: Some(Utc::now() - Duration::hours(6)),
            last_success: Some(Utc::now() - Duration::hours(6)),
            last_status: Some(RunStatus::Succeeded),
            last_error: None,
            next_run: Some(Utc::now() + Duration::hours(3)),
            consecutive_failures: 0,
            total_runs: 390,
            last_uploaded_bytes: 46_100_000,
            average_duration_seconds: Some(62),
        },
    );
    map.insert(
        JOB_PHOTOS,
        JobSummary {
            last_run: Some(Utc::now() - Duration::days(5)),
            last_success: Some(Utc::now() - Duration::days(5)),
            last_status: Some(RunStatus::Succeeded),
            last_error: None,
            next_run: Some(Utc::now() + Duration::days(2)),
            consecutive_failures: 0,
            total_runs: 24,
            last_uploaded_bytes: 1_400_000_000,
            average_duration_seconds: Some(1_840),
        },
    );
    map.insert(
        JOB_VM,
        JobSummary {
            last_run: Some(Utc::now() - Duration::days(11)),
            last_success: Some(Utc::now() - Duration::days(11)),
            last_status: Some(RunStatus::Succeeded),
            last_error: None,
            next_run: None,
            consecutive_failures: 0,
            total_runs: 6,
            last_uploaded_bytes: 12_800_000_000,
            average_duration_seconds: Some(3_120),
        },
    );
    map
}

pub fn snapshot() -> StatusSnapshot {
    StatusSnapshot {
        health: Health::Running,
        version: superbackup_core::VERSION.to_string(),
        machine_label: "ANDREAS-PC".into(),
        machine_hostname: "ANDREAS-PC".into(),
        machine_slug: "andreas-pc-a3f9c2d1".into(),
        unlocked: true,
        confirmed: true,
        paused: false,
        paused_until: None,
        service_installed: true,
        service_running: true,
        kopia_version: Some("0.17.0".into()),
        active_runs: vec![active_run()],
        jobs: summaries(),
        next_scheduled: Some((JOB_DOCS, Utc::now() + chrono::Duration::hours(4))),
        recent_events: events(),
        uptime_seconds: 273_600,
        generated_at: Utc::now(),
    }
}

/// A signed-in Google account, with its own OAuth client.
///
/// `expires` gives the sign-in the finite life Google hands out while the
/// app is still in Testing, which is the state the interface has to warn
/// about. Every value here is made up; the client ID belongs to nobody.
pub fn google_provider(expires: bool) -> StorageProvider {
    let (client_secret_ref, refresh_token_ref) = ProviderKind::google_secret_refs(&PROVIDER_GOOGLE);
    StorageProvider {
        id: PROVIDER_GOOGLE,
        name: "Google Drive (personal)".into(),
        kind: ProviderKind::GoogleDrive {
            client_id: "482913057746-k3f0q9d2m7v1x8b5.apps.googleusercontent.com".into(),
            client_secret_ref,
            refresh_token_ref,
            account_email: Some("andreas@example.com".into()),
            account_name: Some("Andreas".into()),
            signed_in_at: Some(Utc::now() - Duration::days(3)),
            sign_in_expires_at: expires.then(|| Utc::now() + Duration::days(4)),
        },
        notes: String::new(),
        created_at: Utc::now() - Duration::days(3),
        last_verified_at: Some(Utc::now() - Duration::hours(5)),
    }
}

/// A repository in that account's Drive.
pub fn google_destination() -> Destination {
    Destination {
        shared: false,
        id: DEST_GOOGLE,
        name: "Google Drive offsite".into(),
        kind: DestinationKind::GoogleDrive {
            provider_id: PROVIDER_GOOGLE,
            folder_id: "1FolderIdExampleOnly_0123456789".into(),
            folder_path: "Superbackup/andreas-pc-a3f9c2d1".into(),
        },
        encryption: Some(EncryptionSettings::default()),
        passphrase_ref: Some(SecretRef::new("repo", &DEST_GOOGLE)),
        retention: RetentionPolicy::default(),
        enabled: true,
        auto_discovered: false,
        bandwidth: None,
        replicate_from: None,
        created_at: Utc::now() - Duration::days(3),
        last_verified_at: Some(Utc::now() - Duration::hours(5)),
    }
}

/// Add the Google account and its destination to a seeded `Data`.
pub fn add_google(data: &mut Data, expires: bool) {
    data.providers.retain(|p| p.id != PROVIDER_GOOGLE);
    data.destinations.retain(|d| d.id != DEST_GOOGLE);
    data.providers.push(google_provider(expires));
    data.destinations.push(google_destination());
}

/// Fill a `Data` with the fixture machine.
pub fn seed(data: &mut Data) {
    data.snapshot = Some(snapshot());
    data.jobs = jobs();
    data.destinations = destinations();
    data.providers = providers();
    data.history = history();
    data.events = events();
    data.settings = superbackup_core::model::Settings::default();
    data.service = Some(superbackup_core::ipc::protocol::ServiceReply {
        installed: true,
        running: true,
        autostart: true,
        scope: "user".into(),
        detail: None,
        in_applications_menu: true,
        applications_menu_path: Some("Start Menu/Programs/superbackup.lnk".into()),
    });
    data.version = Some(superbackup_core::ipc::protocol::VersionReply {
        version: superbackup_core::VERSION.to_string(),
        protocol: superbackup_core::ipc::PROTOCOL_VERSION,
        min_protocol: superbackup_core::ipc::MIN_PROTOCOL_VERSION,
        target_os: std::env::consts::OS.to_string(),
        target_arch: std::env::consts::ARCH.to_string(),
        kopia_version: Some("0.17.0".into()),
        service_scope: false,
        build: "0.1.0+abc123def".to_string(),
    });
    data.link_up = true;
    data.loading = false;
}

/// The shapes a daemon should never send, which the interface must survive:
/// a destination pointing at a provider that does not exist, a run for a job
/// that has been deleted, a job referring to a destination that is gone, and
/// text where a name should be.
pub fn corrupt(data: &mut Data) {
    if let Some(d) = data.destinations.iter_mut().find(|d| d.id == DEST_S3) {
        if let DestinationKind::S3 { provider_id, .. } = &mut d.kind {
            *provider_id = Uuid::nil();
        }
    }
    if let Some(job) = data.jobs.iter_mut().find(|j| j.id == JOB_DOCS) {
        job.destination_ids.push(Uuid::nil());
        job.name = "A name that is very much longer than the sixty-four characters the editor allows for one".into();
    }
    if let Some(snapshot) = &mut data.snapshot {
        let mut orphan = active_run();
        orphan.run_id = Uuid::nil();
        orphan.job_id = Uuid::nil();
        orphan.job_name = String::new();
        orphan.destinations.clear();
        orphan.status = orphan.derive_status();
        snapshot.active_runs.push(orphan);
        snapshot.jobs.insert(Uuid::nil(), JobSummary::default());
        snapshot.machine_label = String::new();
        snapshot.kopia_version = None;
        snapshot.next_scheduled =
            Some((Uuid::nil(), Utc.timestamp_opt(0, 0).single().unwrap_or_else(Utc::now)));
    }
    data.providers.clear();
}

// ---------------------------------------------------------------------------
// Containers and WSL
// ---------------------------------------------------------------------------

/// The engine the fixture machine's contexts point at.
pub const ENGINE: &str = "npipe:////./pipe/dockerDesktopLinuxEngine";
/// `proxyman-dev-1`: the container the container page is drawn for.
pub const CONTAINER_DEV: &str = "4c1f09a2b7d34c1f09a2b7d34c1f09a2b7d34c1f09a2b7d34c1f09a2b7d34c1f";
/// The distribution the distribution page is drawn for.
pub const DISTRO: &str = "Ubuntu";

/// Sixty-four hex digits that begin with `short`.
fn long_id(short: &str) -> String {
    short.chars().cycle().take(64).collect()
}

fn port(host: u16, container: u16) -> superbackup_core::containers::view::PortRow {
    superbackup_core::containers::view::PortRow {
        ip: "0.0.0.0".into(),
        container_port: container,
        host_port: Some(host),
        protocol: "tcp".into(),
    }
}

fn mount(
    kind: &str,
    name: Option<&str>,
    source: Option<&str>,
    destination: &str,
) -> superbackup_core::containers::view::MountRow {
    superbackup_core::containers::view::MountRow {
        kind: kind.into(),
        name: name.map(str::to_string),
        source: source.map(str::to_string),
        destination: destination.into(),
        rw: true,
    }
}

#[allow(clippy::too_many_arguments)]
fn container(
    id: &str,
    name: &str,
    image: &str,
    state: &str,
    status: &str,
    ports: &[(u16, u16)],
    project: Option<(&str, &str)>,
    volumes: &[(&str, &str)],
) -> superbackup_core::containers::view::ContainerRow {
    superbackup_core::containers::view::ContainerRow {
        id: long_id(id),
        name: name.into(),
        image: image.into(),
        image_id: format!("sha256:{}", long_id(id)),
        command: String::new(),
        state: state.into(),
        status: status.into(),
        created: 1_796_850_000,
        ports: ports.iter().map(|(host, inside)| port(*host, *inside)).collect(),
        project: project.map(|(p, _)| p.to_string()),
        service: project.map(|(_, s)| s.to_string()),
        mounts: volumes.iter().map(|(v, at)| mount("volume", Some(v), None, at)).collect(),
        networks: vec![project.map_or("bridge".to_string(), |(p, _)| format!("{p}_default"))],
        database: None,
    }
}

pub fn engine_summary(
    context: &str,
    endpoint: &str,
    product: superbackup_core::containers::docker::endpoint::EngineProduct,
    status: superbackup_core::containers::view::EngineStatus,
    current: bool,
) -> superbackup_core::containers::view::EngineSummary {
    use superbackup_core::containers::docker::endpoint::Source;
    use superbackup_core::containers::view::EngineStatus;
    let ok = status == EngineStatus::Ok;
    superbackup_core::containers::view::EngineSummary {
        endpoint: endpoint.into(),
        context: Some(context.into()),
        label: context.into(),
        description: None,
        product,
        product_label: product.label().to_string(),
        source: if current { Source::CurrentContext } else { Source::OtherContext },
        current,
        status,
        reason: (!ok).then(|| "Nothing is listening at this address.".to_string()),
        version: ok.then(|| "28.5.1".to_string()),
        api_version: ok.then(|| "1.51".to_string()),
        os: ok.then(|| "linux".to_string()),
        arch: ok.then(|| "amd64".to_string()),
        same_as: None,
    }
}

fn distro(
    name: &str,
    running: bool,
    default: bool,
    managed_by: Option<&str>,
    gigabytes_tenths: u64,
) -> superbackup_core::containers::view::DistroRow {
    use superbackup_core::containers::view::{DistroKind, DistroRunState};
    const GB: u64 = 1024 * 1024 * 1024;
    superbackup_core::containers::view::DistroRow {
        name: name.into(),
        state: if running { DistroRunState::Running } else { DistroRunState::Stopped },
        state_text: None,
        version: Some(2),
        default,
        kind: if managed_by.is_some() { DistroKind::Engine } else { DistroKind::User },
        managed_by: managed_by.map(str::to_string),
        flavor: managed_by.is_none().then(|| "Ubuntu".to_string()),
        os_version: managed_by.is_none().then(|| "24.04".to_string()),
        disk_path: Some(format!(
            "C:\\Users\\Andreas\\AppData\\Local\\Packages\\{name}\\LocalState\\ext4.vhdx"
        )),
        disk_bytes: Some(gigabytes_tenths * GB / 10),
        default_uid: Some(if managed_by.is_some() { 0 } else { 1000 }),
        name_usable: true,
    }
}

/// The three engines the fixture machine has contexts for: one running.
fn fixture_engines(running: bool) -> Vec<superbackup_core::containers::view::EngineSummary> {
    use superbackup_core::containers::docker::endpoint::EngineProduct;
    use superbackup_core::containers::view::EngineStatus;
    vec![
        engine_summary(
            "default",
            "npipe:////./pipe/docker_engine",
            EngineProduct::DockerEngine,
            EngineStatus::NotRunning,
            false,
        ),
        engine_summary(
            "desktop-linux",
            ENGINE,
            EngineProduct::DockerDesktop,
            if running { EngineStatus::Ok } else { EngineStatus::NotRunning },
            true,
        ),
        engine_summary(
            "podman",
            "npipe:////./pipe/podman-machine-default",
            EngineProduct::Podman,
            EngineStatus::NotRunning,
            false,
        ),
    ]
}

fn fixture_wsl() -> superbackup_core::ipc::protocol::WslDistrosReply {
    superbackup_core::ipc::protocol::WslDistrosReply {
        availability: superbackup_core::containers::view::WslAvailability::Ok,
        reason: None,
        version: Some("2.6.1".into()),
        kernel: Some("6.6.87".into()),
        capabilities: None,
        distros: vec![
            distro("Ubuntu", true, true, None, 384),
            distro("proxyman-dev", false, false, None, 62),
            distro("docker-desktop", true, false, Some("Docker Desktop"), 41),
        ],
        truncated: false,
    }
}

/// A PC with Docker Desktop running and WSL 2 installed: the example data of
/// `SECTIONS_SPEC.md`, mockups S1 to S10. The gallery and the tests draw the
/// Containers and WSL sections from this. It is frozen: it asks the daemon
/// nothing and keeps what is here whatever the daemon says.
pub fn engines() -> super::engines::Engines {
    use superbackup_core::containers::view::{
        ContainerDetail, EnvName, ImageRow, LogLine, LogStreamKind, NetworkAttachment, NetworkRow,
        ProjectRow, VolumeRow,
    };
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    let mut e = super::engines::Engines::frozen();
    e.set_wsl_platform(true);
    e.engines = super::engines::fold(&fixture_engines(true));
    e.docker_cli = true;
    e.listed = Some(ENGINE.to_string());

    let proxyman = |service: &'static str| Some(("proxyman", service));
    e.containers = vec![
        container(
            "4c1f09a2b7d3",
            "proxyman-dev-1",
            "proxyman-dev:latest",
            "running",
            "Up 2 hours",
            &[(8080, 8080), (8443, 8443)],
            proxyman("dev"),
            &[("proxyman_data", "/var/lib/proxyman"), ("proxyman_certs", "/etc/proxyman/certs")],
        ),
        container(
            "483f62025c61",
            "proxyman-haproxy-1",
            "haproxy:3.0",
            "running",
            "Up 2 hours",
            &[(80, 80), (443, 443)],
            proxyman("haproxy"),
            &[("proxyman_haproxy-run", "/var/run/haproxy")],
        ),
        container(
            "8e3911ad8bb6",
            "proxyman-pebble-1",
            "ghcr.io/letsencrypt/pebble:latest",
            "running",
            "Up 2 hours",
            &[(14000, 14000), (15000, 15000)],
            proxyman("pebble"),
            &[],
        ),
        container(
            "776950312230",
            "proxyman-challtestsrv-1",
            "ghcr.io/letsencrypt/pebble-challtestsrv:latest",
            "running",
            "Up 2 hours",
            &[(8055, 8055)],
            proxyman("challtestsrv"),
            &[],
        ),
        container(
            "5b1c8e44a0d7",
            "pg-scratch",
            "postgres:17-alpine",
            "running",
            "Up 41 minutes",
            &[(5432, 5432)],
            None,
            &[("pg-scratch_data", "/var/lib/postgresql/data")],
        ),
        container(
            "9f50a25ba492",
            "node-build",
            "node:24-trixie-slim",
            "exited",
            "Exited (0) 6 hours ago",
            &[],
            None,
            &[
                ("node-build_cache", "/root/.npm"),
                (
                    "8f3a1c07d2b64e0f9a1c7d3e5b2f8a6c4d0e1f2a3b4c5d6e7f8091a25be9b0d2",
                    "/src/node_modules",
                ),
            ],
        ),
    ];
    e.containers[4].database =
        Some(superbackup_core::containers::docker::types::DatabaseKind::Postgres);
    e.projects = vec![ProjectRow {
        name: "proxyman".into(),
        working_dir: Some("C:\\Users\\Andreas\\workspace\\proxyman".into()),
        config_files: vec!["C:\\Users\\Andreas\\workspace\\proxyman\\compose.yaml".into()],
        services: vec!["dev".into(), "haproxy".into(), "pebble".into(), "challtestsrv".into()],
        container_ids: e.containers[..4].iter().map(|c| c.id.clone()).collect(),
        running: 4,
    }];

    let volume = |name: &str, bytes: u64, used_by: &[&str], project: Option<&str>| VolumeRow {
        name: name.into(),
        driver: "local".into(),
        anonymous: name.len() == 64,
        project: project.map(str::to_string),
        label_keys: Vec::new(),
        created_at: Some("2026-11-21T09:12:44Z".into()),
        size: Some(bytes),
        used_by: used_by.iter().map(|s| s.to_string()).collect(),
    };
    e.volumes = vec![
        volume("proxyman_data", 1126 * MB, &["proxyman-dev-1"], Some("proxyman")),
        volume("buildx_buildkit_default_state", 941 * MB, &[], None),
        volume("playwright-browsers", 688 * MB, &[], None),
        volume("node-build_cache", 412 * MB, &["node-build"], None),
        volume("pg-scratch_data", 186 * MB, &["pg-scratch"], None),
        volume("toolbox_home", 38 * MB, &[], None),
        volume("proxyman_haproxy-run", 212 * KB, &["proxyman-haproxy-1"], Some("proxyman")),
        volume("proxyman_certs", 84 * KB, &["proxyman-dev-1"], Some("proxyman")),
        volume(
            "8f3a1c07d2b64e0f9a1c7d3e5b2f8a6c4d0e1f2a3b4c5d6e7f8091a25be9b0d2",
            12 * KB,
            &["node-build"],
            None,
        ),
        volume("c41be0d96a7b3c2d1e0f9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f0377a2f1", 0, &[], None),
    ];

    let image =
        |id: &str, reference: &str, tenths_mb: u64, used_by: &[&str], pullable: bool| ImageRow {
            id: format!("sha256:{}", long_id(id)),
            refs: vec![reference.to_string()],
            size: tenths_mb * MB / 10,
            shared_size: None,
            pullable,
            used_by: used_by.iter().map(|s| s.to_string()).collect(),
        };
    e.images = vec![
        image("e2cad1601112", "mcr.microsoft.com/playwright:v1.65.2-noble", 9931, &[], true),
        image("adbca09bef12", "proxyman-toolbox:24", 2359, &[], false),
        image("236f4daf67fb", "proxyman-dev:latest", 1273, &["proxyman-dev-1"], false),
        image("5b1c8e44a0d7", "postgres:17-alpine", 964, &["pg-scratch"], true),
        image("9f50a25ba492", "node:24-trixie-slim", 859, &["node-build"], true),
        image("483f62025c61", "haproxy:3.0", 411, &["proxyman-haproxy-1"], true),
        image("cf7c9dcedc05", "debian:trixie-slim", 298, &[], true),
        image("444018b91268", "alpine:latest", 39, &[], true),
        image(
            "8e3911ad8bb6",
            "ghcr.io/letsencrypt/pebble:latest",
            38,
            &["proxyman-pebble-1"],
            true,
        ),
        image(
            "776950312230",
            "ghcr.io/letsencrypt/pebble-challtestsrv:latest",
            33,
            &["proxyman-challtestsrv-1"],
            true,
        ),
    ];

    let network =
        |id: &str, name: &str, driver: &str, subnet: Option<&str>, members: &[&str]| NetworkRow {
            id: long_id(id),
            name: name.into(),
            driver: driver.into(),
            scope: Some("local".into()),
            builtin: matches!(name, "bridge" | "host" | "none"),
            subnets: subnet.map(|s| vec![s.to_string()]).unwrap_or_default(),
            project: name.strip_suffix("_default").map(str::to_string),
            containers: members.iter().map(|s| s.to_string()).collect(),
        };
    e.networks = vec![
        network("a1b2c3d4e5f6", "bridge", "bridge", Some("172.17.0.0/16"), &["pg-scratch"]),
        network("b2c3d4e5f6a1", "host", "host", None, &[]),
        network("c3d4e5f6a1b2", "none", "null", None, &[]),
        network(
            "d4e5f6a1b2c3",
            "proxyman_default",
            "bridge",
            Some("172.20.0.0/16"),
            &[
                "proxyman-dev-1",
                "proxyman-haproxy-1",
                "proxyman-pebble-1",
                "proxyman-challtestsrv-1",
            ],
        ),
    ];
    e.loaded = [true; 4];
    e.refreshed_at = Some(Utc.with_ymd_and_hms(2026, 12, 10, 13, 2, 11).unwrap());
    e.sizes.measured_at = Some(Utc.with_ymd_and_hms(2026, 12, 10, 12, 58, 0).unwrap());
    e.sizes.layers = Some(1_600 * MB);

    let dev = &e.containers[0];
    let mut mounts = dev.mounts.clone();
    mounts.push(mount("bind", None, Some("C:\\Users\\Andreas\\workspace\\proxyman"), "/src"));
    mounts.push(mount("tmpfs", None, None, "/tmp"));
    let env = |name: &str, secret_like: bool| EnvName { name: name.into(), secret_like };
    let detail = ContainerDetail {
        id: dev.id.clone(),
        name: dev.name.clone(),
        image: dev.image.clone(),
        image_id: format!("sha256:{}", long_id("236f4daf67fb")),
        platform: Some("linux/amd64".into()),
        command: "proxyman serve --config /etc/proxyman/proxyman.toml".into(),
        created: Some("2026-12-09T20:14:03Z".into()),
        state: "running".into(),
        running: true,
        paused: false,
        started_at: Some("2026-12-10T01:01:22Z".into()),
        restart_policy: Some("unless-stopped".into()),
        auto_remove: false,
        tty: false,
        stop_timeout_secs: None,
        project: Some("proxyman".into()),
        service: Some("dev".into()),
        ports: dev.ports.clone(),
        mounts,
        networks: vec![NetworkAttachment {
            name: "proxyman_default".into(),
            ip_address: Some("172.20.0.2".into()),
            aliases: vec!["dev".into()],
        }],
        network_mode: Some("proxyman_default".into()),
        label_keys: vec!["com.docker.compose.project".into()],
        env: vec![
            env("PROXYMAN_ENV", false),
            env("ACME_DIRECTORY", false),
            env("PROXYMAN_ADMIN_TOKEN", true),
            env("DATABASE_URL", true),
            env("PATH", false),
            env("TZ", false),
        ],
        database: None,
        size_rw: Some(212 * KB),
    };
    e.details.insert(CONTAINER_DEV.to_string(), detail);
    let line =
        |text: &str, stream: LogStreamKind| LogLine { stream, time: None, text: text.to_string() };
    e.logs.insert(
        CONTAINER_DEV.to_string(),
        super::engines::Logs {
            lines: vec![
                line("proxyman 0.9.2 starting", LogStreamKind::Stdout),
                line("config: /etc/proxyman/proxyman.toml", LogStreamKind::Stdout),
                line("store: /var/lib/proxyman/proxyman.db (14 hosts)", LogStreamKind::Stdout),
                line("acme: directory https://pebble:14000/dir", LogStreamKind::Stdout),
                line(
                    "warn: certificate for dev.localtest.me expires in 9 days",
                    LogStreamKind::Stderr,
                ),
                line("listening on :8080 (http) and :8443 (https)", LogStreamKind::Stdout),
                line("GET /healthz 200 0.4ms", LogStreamKind::Stdout),
                line("GET /api/hosts 200 2.1ms", LogStreamKind::Stdout),
            ],
            truncated: false,
            loading: false,
            loaded: true,
            error: None,
            at: Some(Utc.with_ymd_and_hms(2026, 12, 10, 13, 2, 40).unwrap()),
            timestamps: false,
        },
    );

    e.wsl = Some(fixture_wsl());
    e.wsl_refreshed_at = e.refreshed_at;
    e
}

/// The same PC with Docker Desktop installed and not started.
pub fn engines_off() -> super::engines::Engines {
    let mut e = super::engines::Engines::frozen();
    e.set_wsl_platform(true);
    e.engines = super::engines::fold(&fixture_engines(false));
    e.docker_cli = true;
    e.wsl = Some(fixture_wsl());
    e
}

/// A PC with nothing on it but an engine holding `count` containers: what
/// the list is measured against. Every third is stopped, and they are spread
/// over ten Compose projects and none.
pub fn engines_with(count: usize) -> super::engines::Engines {
    let mut e = super::engines::Engines::frozen();
    e.set_wsl_platform(true);
    e.engines = super::engines::fold(&fixture_engines(true));
    e.docker_cli = true;
    e.listed = Some(ENGINE.to_string());
    e.containers = (0..count)
        .map(|n| {
            let project = format!("stack-{:02}", n % 11);
            let service = format!("svc-{n:03}");
            let name = format!("{project}-{service}-1");
            let up = n % 3 != 0;
            let mut row = container(
                &format!("{:012x}", 0x5eed_0000_0000_u64 + n as u64),
                &name,
                "registry.example.internal/platform/services/worker:2026.12.1",
                if up { "running" } else { "exited" },
                if up { "Up 3 days" } else { "Exited (0) 2 days ago" },
                &[(8000 + n as u16, 8000)],
                None,
                &[],
            );
            if n % 11 != 10 {
                row.project = Some(project);
                row.service = Some(service);
            } else {
                row.name = format!("loose-{n:03}");
            }
            row
        })
        .collect();
    e.projects = (0..10)
        .map(|n| {
            let name = format!("stack-{n:02}");
            let members: Vec<_> =
                e.containers.iter().filter(|c| c.project.as_deref() == Some(&name)).collect();
            superbackup_core::containers::view::ProjectRow {
                working_dir: Some(format!("/srv/{name}")),
                config_files: vec![format!("/srv/{name}/compose.yaml")],
                services: members.iter().filter_map(|c| c.service.clone()).collect(),
                container_ids: members.iter().map(|c| c.id.clone()).collect(),
                running: members.iter().filter(|c| c.state == "running").count(),
                name,
            }
        })
        .collect();
    e.loaded = [true; 4];
    e
}

/// What the sidebar, the engine card and the status bar draw of
/// [`engines`].
pub fn found() -> super::sections::Found {
    engines().found(&super::sections::ContainerPrefs::default())
}

/// The same PC with Docker Desktop installed and not started.
pub fn found_engine_off() -> super::sections::Found {
    engines_off().found(&super::sections::ContainerPrefs::default())
}

// ---------------------------------------------------------------------------
// Container and WSL backups: jobs, what a run of them would do, and a run
// ---------------------------------------------------------------------------

/// A job that backs up the Compose project of [`engines`]. Not part of
/// [`jobs`]: every count and screenshot was built on four jobs. A shot or a
/// test that is about these adds them with [`add_container_jobs`].
pub const JOB_CONTAINERS: Uuid = Uuid::from_u128(0x11110000_0000_4000_8000_000000000005);
/// A job that backs up one distribution of [`engines`], whole.
pub const JOB_WSL: Uuid = Uuid::from_u128(0x11110000_0000_4000_8000_000000000006);
pub const RUN_CONTAINERS: Uuid = Uuid::from_u128(0x44440000_0000_4000_8000_000000000005);

/// The engine of [`engines`], as a job names it.
pub fn engine_ref() -> superbackup_core::model::EngineRef {
    superbackup_core::model::EngineRef {
        endpoint: ENGINE.to_string(),
        context: Some("desktop-linux".into()),
        label: "desktop-linux".into(),
    }
}

/// What the containers job covers: the whole project, stopped for the copy.
pub fn containers_source() -> superbackup_core::model::ContainerSource {
    use superbackup_core::containers::plan::Selector;
    let mut source = superbackup_core::model::ContainerSource::with_defaults(
        engine_ref(),
        &superbackup_core::model::ContainerSettings::default(),
    );
    source.select = vec![Selector::ComposeProject("proxyman".into())];
    source
}

pub fn wsl_source() -> superbackup_core::model::WslSource {
    superbackup_core::model::WslSource::with_defaults(
        "proxyman-dev",
        &superbackup_core::model::ContainerSettings::default(),
    )
}

pub fn containers_job() -> Job {
    let mut job = jobs().remove(0);
    job.id = JOB_CONTAINERS;
    job.name = "Proxyman stack".into();
    job.description = String::new();
    job.project_id = None;
    job.tags = Vec::new();
    job.sources = Vec::new();
    job.exclusions = ExclusionSet::default();
    job.content = superbackup_core::model::JobContent::Containers;
    job.containers = Some(containers_source());
    job.destination_ids = vec![DEST_LOCAL, DEST_S3];
    job
}

pub fn wsl_job() -> Job {
    let mut job = containers_job();
    job.id = JOB_WSL;
    job.name = "proxyman-dev (WSL)".into();
    job.content = superbackup_core::model::JobContent::Wsl;
    job.containers = None;
    job.wsl = Some(wsl_source());
    job.destination_ids = vec![DEST_LOCAL];
    job.schedule =
        Schedule::Weekly { weekdays: vec![6], times: vec![TimeOfDay { hour: 2, minute: 0 }] };
    job
}

pub fn add_container_jobs(data: &mut Data) {
    data.jobs.push(containers_job());
    data.jobs.push(wsl_job());
    // Neither has run yet; both are scheduled, so both have a next run.
    if let Some(snapshot) = &mut data.snapshot {
        for (job, next) in [(JOB_CONTAINERS, Duration::hours(4)), (JOB_WSL, Duration::days(3))] {
            snapshot.jobs.insert(
                job,
                JobSummary { next_run: Some(Utc::now() + next), ..JobSummary::default() },
            );
        }
    }
}

/// What the daemon would say a run of [`containers_source`] does on
/// [`engines`]: sentences in the shape the planner writes them.
pub fn containers_plan() -> superbackup_core::ipc::protocol::ContainerBackupPlanReply {
    use superbackup_core::containers::manifest::VolumeConsistency;
    use superbackup_core::ipc::protocol::{
        ContainerBackupPlanReply, PlanContainerRow, PlanImageRow, PlanVolumeRow,
    };
    const MB: u64 = 1024 * 1024;
    let container = |name: &str, id: &str, order: Option<u32>| PlanContainerRow {
        name: name.into(),
        id: id.into(),
        action: if order.is_some() { "stop".into() } else { "none".into() },
        order,
        stop_timeout_secs: order.map(|_| 30),
    };
    let volume = |name: &str, bytes: u64, by: &str| PlanVolumeRow {
        name: name.into(),
        bytes: Some(bytes),
        consistency: VolumeConsistency::Stopped,
        used_by: vec![by.into()],
    };
    let image = |reference: &str, archived: bool, bytes: u64| PlanImageRow {
        reference: reference.into(),
        archived,
        bytes: Some(bytes),
    };
    ContainerBackupPlanReply {
        engine: ENGINE.into(),
        engine_label: "desktop-linux".into(),
        steps: Vec::new(),
        containers: vec![
            container("proxyman-dev-1", "4c1f09a2b7d3", Some(1)),
            container("proxyman-haproxy-1", "483f62025c61", Some(2)),
            container("proxyman-challtestsrv-1", "776950312230", None),
            container("proxyman-pebble-1", "8e3911ad8bb6", None),
        ],
        volumes: vec![
            volume("proxyman_data", 1126 * MB, "proxyman-dev-1"),
            volume("proxyman_certs", 84 * 1024, "proxyman-dev-1"),
            volume("proxyman_haproxy-run", 212 * 1024, "proxyman-haproxy-1"),
        ],
        images: vec![
            image("proxyman-dev:latest", true, 1273 * MB / 10),
            image("haproxy:3.0", false, 411 * MB / 10),
            image("ghcr.io/letsencrypt/pebble:latest", false, 38 * MB / 10),
            image("ghcr.io/letsencrypt/pebble-challtestsrv:latest", false, 33 * MB / 10),
        ],
        staging_bytes: 1410 * MB,
        staging_free_bytes: Some(412 * 1024 * MB),
        staging_dir: path(
            r"C:\Users\Andreas\AppData\Roaming\superbackup\data\staging\containers-5",
            "/home/andreas/.local/share/superbackup/staging/containers-5",
        )
        .to_string_lossy()
        .into_owned(),
        unknown_sizes: 0,
        repository_bytes_estimate: 1254 * MB,
        downtime_low_secs: 9,
        downtime_high_secs: 34,
        warnings: vec![format!(
            "proxyman-dev-1 uses the folder {} (as /workspace). Folders on this computer are \
             not part of a container backup; add it to a folder job.",
            path(r"C:\Users\Andreas\workspace\proxyman", "/home/andreas/workspace/proxyman")
                .display()
        )],
        notes: vec!["The image proxyman-dev:latest was built on this machine and no registry \
                     has it, so it is kept in full."
            .into()],
        refusal: None,
    }
}

/// The same for [`wsl_source`]: a stopped distribution of 6.2 GB.
pub fn wsl_plan() -> superbackup_core::ipc::protocol::WslBackupPlanReply {
    const GB: u64 = 1024 * 1024 * 1024;
    superbackup_core::ipc::protocol::WslBackupPlanReply {
        distro: "proxyman-dev".into(),
        state: "stopped".into(),
        would_stop: false,
        starts_again: true,
        when_running: superbackup_core::model::WhenRunning::WaitThenSkip,
        wait_minutes: 30,
        scheduled: "A scheduled run waits up to 30 minutes for proxyman-dev to stop, and skips \
                    the backup if it is still running."
            .into(),
        by_hand: "proxyman-dev is not running, so exporting it interrupts nothing.".into(),
        disk_bytes: Some(62 * GB / 10),
        staging_bytes: Some(62 * GB / 10 + 62 * GB / 1000 + 64 * 1024 * 1024),
        staging_free_bytes: Some(412 * GB),
        staging_dir: path(
            r"C:\Users\Andreas\AppData\Roaming\superbackup\data\staging\wsl-6",
            "/home/andreas/.local/share/superbackup/staging/wsl-6",
        )
        .to_string_lossy()
        .into_owned(),
        // What the daemon's sum gives for a disk of that size.
        downtime_low_secs: Some(47),
        downtime_high_secs: Some(136),
        warnings: Vec::new(),
        refusal: None,
    }
}

/// The containers job, part way through: its volumes are being copied and
/// one container is down for it.
pub fn containers_run() -> JobRun {
    let mut local = destination_run(DEST_LOCAL, "Local repo", RunStatus::Running, 0, None, 0);
    local.progress = Progress {
        bytes_processed: 612 * 1024 * 1024,
        bytes_total: Some(1126 * 1024 * 1024),
        current_path: Some("Copying the volume proxyman_data".into()),
        ..Progress::default()
    };
    let mut offsite = destination_run(DEST_S3, "StorJ offsite", RunStatus::Running, 0, None, 0);
    offsite.progress = Progress::default();
    let mut run = JobRun {
        skipped_because: None,
        run_id: RUN_CONTAINERS,
        job_id: JOB_CONTAINERS,
        job_name: "Proxyman stack".into(),
        trigger: Trigger::Schedule,
        status: RunStatus::Running,
        started_at: Utc::now() - Duration::seconds(41),
        finished_at: None,
        destinations: vec![local, offsite],
    };
    run.status = run.derive_status();
    run
}

/// What the daemon said while [`containers_run`] got to where it is, newest
/// first.
pub fn containers_run_events() -> Vec<Event> {
    let phase = |phase: &str, detail: &str| {
        Event::info("job.phase", format!("Proxyman stack: {detail}."))
            .with_job(JOB_CONTAINERS)
            .with_run(RUN_CONTAINERS)
            .with_field("phase", phase)
    };
    let stopped = |name: &str, id: &str| {
        Event::info(
            "containers.stopped_for_backup",
            format!(
                "Container {name} ({id}) was stopped by the backup Proxyman stack. It is \
                 started again as soon as its files are copied."
            ),
        )
        .with_job(JOB_CONTAINERS)
        .with_run(RUN_CONTAINERS)
        .with_field("name", name)
        .with_field("by", "backup")
    };
    let mut out = vec![
        phase("volumes", "Copying the volume proxyman_data"),
        stopped("proxyman-dev-1", "4c1f09a2b7d3"),
        phase("quiesce", "Interrupting proxyman-dev-1"),
        phase("images", "Saving the image proxyman-dev:latest"),
        phase("record", "Recording how each container is made"),
        phase("preflight", "Looking at desktop-linux"),
    ];
    for (index, event) in out.iter_mut().enumerate() {
        event.at = Utc::now() - Duration::seconds(index as i64 * 6);
    }
    out
}

/// A backup stopped a container and could not start it again: the line the
/// daemon writes, as an error.
pub fn left_stopped_event() -> Event {
    Event::error(
        "containers.left_stopped",
        "Container pg-scratch (5b1c8e44a0d7) was stopped by the backup Proxyman stack and \
         could not be started again: the engine did not answer. It is still stopped. Start it \
         yourself; superbackup also tries again the next time it starts.",
    )
    .with_job(JOB_CONTAINERS)
    .with_run(RUN_CONTAINERS)
    .with_field("name", "pg-scratch")
}

/// What the containers job has in its two repositories: the last three
/// nights at each, as `snapshot.list` gives them.
pub fn container_snapshots() -> Vec<superbackup_core::ipc::protocol::SnapshotInfo> {
    let mut out = Vec::new();
    for (night, bytes) in [(0_i64, 1_254_u64), (1, 1_251), (2, 1_248)] {
        for (destination, hours) in [(DEST_LOCAL, 19), (DEST_S3, 18)] {
            out.push(superbackup_core::ipc::protocol::SnapshotInfo {
                id: format!("k{:02x}f0c{night}", destination.as_u128() as u8),
                destination_id: destination,
                job_id: Some(JOB_CONTAINERS),
                created_at: Utc::now() - Duration::hours(hours + night * 24),
                source_path: "containers".into(),
                file_count: Some(14),
                total_bytes: Some(bytes * 1024 * 1024),
                incomplete: false,
                tags: vec![
                    format!("tag:superbackup-job={JOB_CONTAINERS}"),
                    "tag:superbackup-kind=containers".into(),
                    "tag:superbackup-engine=Docker Desktop".into(),
                    "tag:superbackup-count=4".into(),
                    "tag:superbackup-containers=proxyman/dev,proxyman/haproxy,proxyman/pebble,\
                     proxyman/challtestsrv"
                        .into(),
                ],
            });
        }
    }
    out.sort_by_key(|row| std::cmp::Reverse(row.created_at));
    out
}

/// What the distribution's job has in its repository: the last three weeks.
pub fn wsl_snapshots() -> Vec<superbackup_core::ipc::protocol::SnapshotInfo> {
    const GB: u64 = 1024 * 1024 * 1024;
    (0_i64..3)
        .map(|week| superbackup_core::ipc::protocol::SnapshotInfo {
            id: format!("k7d41e{week}"),
            destination_id: DEST_LOCAL,
            job_id: Some(JOB_WSL),
            created_at: Utc::now() - Duration::hours(31 + week * 168),
            source_path: "wsl".into(),
            file_count: Some(3),
            total_bytes: Some(62 * GB / 10 - week as u64 * 180 * 1024 * 1024),
            incomplete: false,
            tags: vec![
                format!("tag:superbackup-job={JOB_WSL}"),
                "tag:superbackup-kind=wsl".into(),
                "tag:superbackup-distros=proxyman-dev".into(),
            ],
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Restoring a containers or WSL backup: what the daemon says, in the shape
// it says it (`core/src/containers/restore.rs`, `wsl_restore.rs`).
// ---------------------------------------------------------------------------

/// A restore that is running, finished or failed, in the fixtures.
pub const RUN_RESTORE: Uuid = Uuid::from_u128(0x44440000_0000_4000_8000_000000000006);

fn restore_staging(name: &str) -> String {
    path(
        &format!(r"C:\Users\Andreas\AppData\Roaming\superbackup\data\staging\{name}"),
        &format!("/home/andreas/.local/share/superbackup/staging/{name}"),
    )
    .to_string_lossy()
    .into_owned()
}

fn restore_engine() -> superbackup_core::containers::restore::EngineNote {
    superbackup_core::containers::restore::EngineNote {
        label: "desktop-linux".into(),
        endpoint: ENGINE.into(),
        context: Some("desktop-linux".into()),
        os: "linux".into(),
        arch: "amd64".into(),
        version: "28.3.2".into(),
    }
}

fn plan_item(
    sign: &str,
    kind: &str,
    name: &str,
    from: Option<&str>,
    detail: &str,
    bytes: Option<u64>,
) -> superbackup_core::containers::restore::PlanItem {
    superbackup_core::containers::restore::PlanItem {
        sign: sign.into(),
        kind: kind.into(),
        name: name.into(),
        from: from.map(str::to_string),
        detail: detail.into(),
        bytes,
    }
}

fn plan_step(
    kind: &str,
    target: &str,
    text: &str,
) -> superbackup_core::containers::restore::RestoreStepRow {
    superbackup_core::containers::restore::RestoreStepRow {
        kind: kind.into(),
        target: target.into(),
        text: text.into(),
    }
}

fn plan_check(
    code: &str,
    level: &str,
    target: &str,
    text: &str,
    choices: &[(&str, &str)],
) -> superbackup_core::containers::restore::PlanCheck {
    superbackup_core::containers::restore::PlanCheck {
        code: code.into(),
        level: level.into(),
        target: target.into(),
        text: text.into(),
        choices: choices
            .iter()
            .map(|(option, text)| superbackup_core::containers::restore::PlanChoice {
                option: (*option).into(),
                text: (*text).into(),
            })
            .collect(),
    }
}

/// A volume the plan creates and fills: its two steps.
fn volume_steps(name: &str) -> [superbackup_core::containers::restore::RestoreStepRow; 2] {
    [
        plan_step("create_volume", name, &format!("Create the volume {name}")),
        plan_step("fill_volume", name, &format!("Unpack the backup's files into {name}")),
    ]
}

fn restore_plan_base(
    choice: superbackup_core::containers::restore::RestoreChoice,
) -> superbackup_core::ipc::protocol::ContainerRestorePlanReply {
    const MB: u64 = 1024 * 1024;
    let snapshot = container_snapshots().remove(0);
    superbackup_core::ipc::protocol::ContainerRestorePlanReply {
        choice,
        snapshot: snapshot.id,
        taken_at: snapshot.created_at.to_rfc3339(),
        summary: "2 containers, 3 volumes and 2 images of the project proxyman".into(),
        backed_up_on: restore_engine(),
        restoring_to: Some(restore_engine()),
        same_engine: true,
        staging_bytes: 1127 * MB,
        staging_free_bytes: Some(412 * 1024 * MB),
        staging_dir: restore_staging("restore-containers-5"),
        ..Default::default()
    }
}

/// `As new containers`, for two of the project's four containers, with the
/// originals still on the engine: every name gets its ending, and one
/// container's port is taken by the one it was copied from.
pub fn restore_plan_as_new() -> superbackup_core::ipc::protocol::ContainerRestorePlanReply {
    use superbackup_core::containers::restore::RestoreChoice;
    const MB: u64 = 1024 * 1024;
    let mut plan = restore_plan_base(RestoreChoice::AsNew);
    let dir = plan.staging_dir.clone();
    let filled = "created, and filled from this backup";
    plan.items = vec![
        plan_item(
            "+",
            "volume",
            "proxyman_data-restored",
            Some("proxyman_data"),
            filled,
            Some(1126 * MB),
        ),
        plan_item(
            "+",
            "volume",
            "proxyman_certs-restored",
            Some("proxyman_certs"),
            filled,
            Some(84 * 1024),
        ),
        plan_item(
            "+",
            "volume",
            "proxyman_haproxy-run-restored",
            Some("proxyman_haproxy-run"),
            filled,
            Some(212 * 1024),
        ),
        plan_item(
            "+",
            "container",
            "proxyman-dev-1-restored",
            Some("proxyman-dev-1"),
            "created, then started",
            None,
        ),
        plan_item(
            "+",
            "container",
            "proxyman-haproxy-1-restored",
            Some("proxyman-haproxy-1"),
            "created, not started",
            None,
        ),
        plan_item("=", "image", "proxyman-dev:latest", None, "already on the engine", None),
        plan_item("=", "image", "haproxy:3.0", None, "already on the engine", None),
        plan_item(
            "=",
            "network",
            "proxyman_default",
            None,
            "already on the engine, and used as it is",
            None,
        ),
    ];
    plan.steps = vec![plan_step("stage", "", &format!("Fetch 1.1 GB of the backup into {dir}"))];
    for volume in
        ["proxyman_data-restored", "proxyman_certs-restored", "proxyman_haproxy-run-restored"]
    {
        plan.steps.extend(volume_steps(volume));
    }
    for container in ["proxyman-dev-1-restored", "proxyman-haproxy-1-restored"] {
        plan.steps.push(plan_step(
            "create_container",
            container,
            &format!("Create the container {container}"),
        ));
    }
    plan.steps.push(plan_step("start", "proxyman-dev-1-restored", "Start proxyman-dev-1-restored"));
    let replace = [("choice=replace", "Replace what is there instead")];
    plan.checks = vec![
        plan_check("engine", "ok", ENGINE, "desktop-linux is running.", &[]),
        plan_check(
            "name",
            "info",
            "proxyman-dev-1-restored",
            "A container named proxyman-dev-1 already exists, so this one is restored as \
             proxyman-dev-1-restored.",
            &replace,
        ),
        plan_check(
            "name",
            "info",
            "proxyman-haproxy-1-restored",
            "A container named proxyman-haproxy-1 already exists, so this one is restored as \
             proxyman-haproxy-1-restored.",
            &replace,
        ),
        plan_check(
            "volume",
            "info",
            "proxyman_data-restored",
            "A volume named proxyman_data already exists, so this one is restored as \
             proxyman_data-restored.",
            &replace,
        ),
        plan_check(
            "port",
            "warning",
            "proxyman-haproxy-1-restored",
            "Port 8443 is already used by proxyman-haproxy-1, so proxyman-haproxy-1-restored is \
             created but not started.",
            &[
                ("ports", "Publish it on another port"),
                ("start=false", "Create it and leave it stopped"),
            ],
        ),
        plan_check(
            "folder",
            "info",
            "proxyman-dev-1",
            &format!(
                "proxyman-dev-1 mounts the folder {}, which is not in this backup. It exists on \
                 this computer.",
                path(r"C:\Users\Andreas\workspace\proxyman", "/home/andreas/workspace/proxyman")
                    .display()
            ),
            &[],
        ),
        plan_check(
            "space",
            "ok",
            &dir,
            &format!("1.1 GB is needed in {dir} to fetch the backup; 412.0 GB is free."),
            &[],
        ),
        plan_check(
            "space",
            "info",
            ENGINE,
            "About 1.1 GB is written onto the engine. An engine does not say how much room it \
             has, so that is not checked.",
            &[],
        ),
    ];
    plan.starts = vec!["proxyman-dev-1-restored".into()];
    plan.left_stopped = vec!["proxyman-haproxy-1-restored".into()];
    plan.engine_bytes = 1127 * MB;
    plan
}

/// `Replace what is there`, for the one container that holds the data: what
/// is there is listed to be removed, and has to be agreed to.
/// Where the fixture's copy of a volume goes before a replace deletes it.
pub fn volume_safety_copy(volume: &str) -> String {
    let file = format!("{volume}-before-restore-20261215-045212.tar");
    path(
        &format!(r"C:\Users\Andreas\AppData\Roaming\superbackup\data\volumes-replaced\{file}"),
        &format!("/home/andreas/.local/share/superbackup/volumes-replaced/{file}"),
    )
    .to_string_lossy()
    .into_owned()
}

pub fn restore_plan_replace() -> superbackup_core::ipc::protocol::ContainerRestorePlanReply {
    use superbackup_core::containers::restore::{KeptCopy, ReplaceRow, RestoreChoice};
    const MB: u64 = 1024 * 1024;
    let mut plan = restore_plan_base(RestoreChoice::Replace);
    let dir = plan.staging_dir.clone();
    let filled = "created, and filled from this backup";
    let copied = "copied to a file on this computer, then deleted";
    let (data_copy, certs_copy) =
        (volume_safety_copy("proxyman_data"), volume_safety_copy("proxyman_certs"));
    let copies_dir = std::path::Path::new(&data_copy)
        .parent()
        .map(|dir| dir.display().to_string())
        .unwrap_or_default();
    plan.summary = "1 container, 2 volumes and 1 image of the project proxyman".into();
    plan.items = vec![
        plan_item("-", "container", "proxyman-dev-1", None, "stopped and removed", None),
        plan_item("-", "volume", "proxyman_data", None, copied, None),
        plan_item("-", "volume", "proxyman_certs", None, copied, None),
        plan_item("+", "volume", "proxyman_data", Some("proxyman_data"), filled, Some(1126 * MB)),
        plan_item("+", "volume", "proxyman_certs", Some("proxyman_certs"), filled, Some(84 * 1024)),
        plan_item(
            "+",
            "container",
            "proxyman-dev-1",
            Some("proxyman-dev-1"),
            "created, then started",
            None,
        ),
        plan_item("=", "image", "proxyman-dev:latest", None, "already on the engine", None),
        plan_item(
            "=",
            "network",
            "proxyman_default",
            None,
            "already on the engine, and used as it is",
            None,
        ),
    ];
    plan.steps = vec![
        plan_step("stage", "", &format!("Fetch 1.1 GB of the backup into {dir}")),
        plan_step("stop", "proxyman-dev-1", "Stop proxyman-dev-1, which is being replaced"),
        plan_step(
            "safety_copy",
            "proxyman_data",
            &format!("Copy the volume proxyman_data as it is now to {data_copy}, unencrypted"),
        ),
        plan_step(
            "safety_copy",
            "proxyman_certs",
            &format!("Copy the volume proxyman_certs as it is now to {certs_copy}, unencrypted"),
        ),
        plan_step(
            "remove_container",
            "proxyman-dev-1",
            "Remove the existing container proxyman-dev-1",
        ),
        plan_step("remove_volume", "proxyman_data", "Delete the existing volume proxyman_data"),
        plan_step("remove_volume", "proxyman_certs", "Delete the existing volume proxyman_certs"),
    ];
    plan.steps.extend(volume_steps("proxyman_data"));
    plan.steps.extend(volume_steps("proxyman_certs"));
    plan.steps.push(plan_step(
        "create_container",
        "proxyman-dev-1",
        "Create the container proxyman-dev-1",
    ));
    plan.steps.push(plan_step("start", "proxyman-dev-1", "Start proxyman-dev-1"));
    let as_new = [("choice=as_new", "Restore beside what is there instead")];
    plan.checks = vec![
        plan_check("engine", "ok", ENGINE, "desktop-linux is running.", &[]),
        plan_check(
            "name",
            "destructive",
            "proxyman-dev-1",
            "The existing container proxyman-dev-1 will be stopped and removed.",
            &as_new,
        ),
        plan_check(
            "volume",
            "destructive",
            "proxyman_data",
            "The existing volume proxyman_data and everything in it will be deleted and replaced.",
            &as_new,
        ),
        plan_check(
            "volume",
            "destructive",
            "proxyman_certs",
            "The existing volume proxyman_certs and everything in it will be deleted and \
             replaced.",
            &as_new,
        ),
        plan_check(
            "privilege",
            "warning",
            "proxyman-dev-1",
            &format!(
                "proxyman-dev-1 mounts the folder {} of the computer the engine runs on: \
                 whatever runs in it can read and change everything in that folder.",
                path(r"C:\Users\Andreas\workspace\proxyman", "/home/andreas/workspace/proxyman")
                    .display()
            ),
            &[],
        ),
        plan_check(
            "space",
            "ok",
            &dir,
            &format!("1.1 GB is needed in {dir} to fetch the backup; 412.0 GB is free."),
            &[],
        ),
        plan_check(
            "space",
            "ok",
            &copies_dir,
            &format!(
                "Keeping a copy of the volumes before deleting needs about 1.1 GB in \
                 {copies_dir}; 412.0 GB is free."
            ),
            &[],
        ),
    ];
    plan.replaces = vec![
        ReplaceRow {
            key: "container:proxyman-dev-1".into(),
            text: "The container proxyman-dev-1 is stopped and removed.".into(),
        },
        ReplaceRow {
            key: "volume:proxyman_data".into(),
            text: "The volume proxyman_data and everything in it is deleted.".into(),
        },
        ReplaceRow {
            key: "volume:proxyman_certs".into(),
            text: "The volume proxyman_certs and everything in it is deleted.".into(),
        },
    ];
    plan.safety_copies = vec![
        KeptCopy { volume: "proxyman_data".into(), file: data_copy, bytes: Some(1126 * MB) },
        KeptCopy { volume: "proxyman_certs".into(), file: certs_copy, bytes: Some(84 * 1024) },
    ];
    plan.safety_free_bytes = Some(412 * 1024 * MB);
    plan.notes.push(format!(
        "Before a volume is deleted it is copied, as it is now, to a file in {copies_dir}. That \
         file is not encrypted, and superbackup never deletes it: delete it yourself once you \
         are sure of the restore."
    ));
    plan.starts = vec!["proxyman-dev-1".into()];
    plan.engine_bytes = 1127 * MB;
    plan
}

/// The folder the extract fixture writes to.
pub fn restore_folder() -> String {
    path(r"C:\Users\Andreas\Restores\proxyman", "/home/andreas/restores/proxyman")
        .to_string_lossy()
        .into_owned()
}

/// `Extract files to a folder`: ordinary files, and no engine.
pub fn restore_plan_extract() -> superbackup_core::ipc::protocol::ContainerRestorePlanReply {
    use superbackup_core::containers::restore::RestoreChoice;
    const MB: u64 = 1024 * 1024;
    let mut plan = restore_plan_base(RestoreChoice::Extract);
    let dir = plan.staging_dir.clone();
    let folder = restore_folder();
    plan.restoring_to = None;
    plan.items = vec![
        plan_item(
            "+",
            "folder",
            &folder,
            None,
            "ordinary files and folders; nothing on any engine is touched",
            None,
        ),
        plan_item(
            "+",
            "volume",
            "volumes/proxyman_data",
            Some("proxyman_data"),
            "the files of the volume proxyman_data",
            Some(1126 * MB),
        ),
        plan_item(
            "+",
            "volume",
            "volumes/proxyman_certs",
            Some("proxyman_certs"),
            "the files of the volume proxyman_certs",
            Some(84 * 1024),
        ),
        plan_item("+", "file", "compose/proxyman", None, "compose files, as saved", None),
        plan_item("+", "file", "manifest.json", None, "as recorded", None),
        plan_item("+", "file", "RESTORE.txt", None, "as recorded", None),
    ];
    plan.steps = vec![
        plan_step("stage", "", &format!("Fetch 1.1 GB of the backup into {dir}")),
        plan_step(
            "write_folder",
            "volumes/proxyman_data",
            "Unpack the volume proxyman_data into volumes/proxyman_data",
        ),
        plan_step(
            "write_folder",
            "volumes/proxyman_certs",
            "Unpack the volume proxyman_certs into volumes/proxyman_certs",
        ),
        plan_step("write_folder", "compose/proxyman", "Write compose/proxyman"),
        plan_step("write_folder", "manifest.json", "Write manifest.json"),
        plan_step("write_folder", "RESTORE.txt", "Write RESTORE.txt"),
    ];
    plan.checks = vec![
        plan_check(
            "folder",
            "ok",
            &folder,
            &format!("{folder} does not exist yet and is made."),
            &[],
        ),
        plan_check(
            "space",
            "ok",
            &dir,
            &format!("1.1 GB is needed in {dir} to fetch the backup; 412.0 GB is free."),
            &[],
        ),
    ];
    plan
}

/// `Volumes only`, over the volumes that exist, while a container that is
/// not part of the restore still uses one: the daemon will not start it.
pub fn restore_plan_refused() -> superbackup_core::ipc::protocol::ContainerRestorePlanReply {
    use superbackup_core::containers::restore::RestoreChoice;
    const MB: u64 = 1024 * 1024;
    let mut plan = restore_plan_base(RestoreChoice::VolumesOnly);
    let dir = plan.staging_dir.clone();
    let blocked = "The volume proxyman_data is used by proxyman-dev-1, which is not being \
                   restored. The engine will not replace a volume while a container refers to \
                   it: remove proxyman-dev-1 first, or restore as new.";
    plan.summary = "2 volumes of the project proxyman".into();
    plan.items = vec![plan_item(
        "+",
        "volume",
        "proxyman_data",
        Some("proxyman_data"),
        "created, and filled from this backup",
        Some(1126 * MB),
    )];
    plan.checks = vec![
        plan_check("engine", "ok", ENGINE, "desktop-linux is running.", &[]),
        plan_check(
            "volume",
            "blocked",
            "proxyman_data",
            blocked,
            &[("choice=as_new", "Restore beside what is there instead")],
        ),
        plan_check(
            "space",
            "ok",
            &dir,
            &format!("1.1 GB is needed in {dir} to fetch the backup; 412.0 GB is free."),
            &[],
        ),
    ];
    plan.refusal = Some(format!("Nothing was changed. {blocked}"));
    plan
}

fn wsl_folder(name: &str) -> String {
    path(
        &format!(r"C:\Users\Andreas\AppData\Roaming\superbackup\data\wsl\{name}"),
        &format!("/home/andreas/.local/share/superbackup/wsl/{name}"),
    )
    .to_string_lossy()
    .into_owned()
}

/// Where the fixture's safety copy of a replaced distribution goes.
pub fn wsl_safety_copy() -> String {
    let file = "proxyman-dev-before-restore-20261213-091204.tar";
    path(
        &format!(r"C:\Users\Andreas\AppData\Roaming\superbackup\data\wsl-replaced\{file}"),
        &format!("/home/andreas/.local/share/superbackup/wsl-replaced/{file}"),
    )
    .to_string_lossy()
    .into_owned()
}

/// What the daemon says restoring the distribution's newest snapshot would
/// do: beside the one that is installed, or in its place.
pub fn wsl_restore_plan(replace: bool) -> superbackup_core::ipc::protocol::WslRestorePlanReply {
    use superbackup_core::containers::restore::ReplaceRow;
    use superbackup_core::containers::wsl_restore::WslRestoreChoice;
    const GB: u64 = 1024 * 1024 * 1024;
    let snapshot = wsl_snapshots().remove(0);
    let name = if replace { "proxyman-dev" } else { "proxyman-dev-restored" };
    let location = wsl_folder(name);
    let dir = restore_staging("restore-wsl-6");
    let mut plan = superbackup_core::ipc::protocol::WslRestorePlanReply {
        choice: if replace { WslRestoreChoice::Replace } else { WslRestoreChoice::AsNew },
        snapshot: snapshot.id,
        taken_at: snapshot.created_at.to_rfc3339(),
        distro: "proxyman-dev".into(),
        name: name.into(),
        location: location.clone(),
        wsl_then: Some("2.5.9".into()),
        wsl_now: Some("2.5.9".into()),
        archive_bytes: Some(41 * GB / 10),
        disk_bytes: Some(62 * GB / 10),
        staging_bytes: Some(41 * GB / 10),
        staging_free_bytes: Some(412 * GB),
        staging_dir: dir.clone(),
        location_bytes: Some(62 * GB / 10),
        location_free_bytes: Some(412 * GB),
        opens_as: Some("andreas".into()),
        ..Default::default()
    };
    plan.steps.push(plan_step("stage", "", &format!("Fetch the export file (4.1 GB) into {dir}")));
    if replace {
        let safety = wsl_safety_copy();
        plan.steps.push(plan_step(
            "safety_copy",
            name,
            &format!("Export the existing {name} to {safety}, which stops it"),
        ));
        plan.steps.push(plan_step(
            "unregister",
            name,
            &format!("Unregister the existing {name}, which deletes its disk"),
        ));
        plan.safety_copy = Some(safety);
        plan.checks.push(plan_check(
            "name",
            "destructive",
            name,
            &format!(
                "The existing distribution {name} is unregistered, which deletes its disk and \
                 everything in it. There is no undo."
            ),
            &[("choice=as_new", "Import it under another name instead")],
        ));
        plan.replaces.push(ReplaceRow {
            key: format!("distro:{name}"),
            text: format!("The distribution {name} is unregistered and its disk deleted."),
        });
        plan.checks.push(plan_check(
            "original",
            "ok",
            name,
            "No other distribution is touched.",
            &[],
        ));
        plan.checks.push(plan_check(
            "location",
            "ok",
            &location,
            &format!("Its disk goes where the old one was, {location}."),
            &[],
        ));
    } else {
        plan.checks.push(plan_check(
            "name",
            "ok",
            name,
            &format!("No distribution is called {name}."),
            &[],
        ));
        plan.checks.push(plan_check(
            "original",
            "ok",
            "proxyman-dev",
            "No existing distribution is touched.",
            &[],
        ));
        plan.checks.push(plan_check(
            "location",
            "ok",
            &location,
            &format!("{location} is new or empty."),
            &[],
        ));
    }
    plan.steps.push(plan_step(
        "import",
        name,
        &format!("Import it as {name}, with its disk in {location}"),
    ));
    plan.steps.push(plan_step("set_user", name, "Make it open as andreas, as before"));
    plan.steps.push(plan_step("clean_up", "", &format!("Delete the staging copy in {dir}")));
    plan.checks.push(plan_check(
        "space",
        "ok",
        &dir,
        &format!("4.1 GB is needed in {dir} to fetch the export file; 412.0 GB is free."),
        &[],
    ));
    plan.checks.push(plan_check(
        "space",
        "ok",
        &location,
        &format!(
            "Its disk needs about 6.2 GB in {location}; 412.0 GB is free there. The staging copy \
             is deleted afterwards."
        ),
        &[],
    ));
    plan
}

fn restore_event(event: Event, seconds_ago: i64) -> Event {
    let mut event = event.with_job(JOB_CONTAINERS).with_run(RUN_RESTORE);
    event.at = Utc::now() - Duration::seconds(seconds_ago);
    event
}

/// What the daemon has said about a containers restore that is part way
/// through filling its first volume, oldest first.
pub fn restore_running_events() -> Vec<Event> {
    let phase = |phase: &str, detail: &str, ago: i64| {
        restore_event(
            Event::info("restore.phase", format!("Restoring Proxyman stack: {detail}."))
                .with_field("phase", phase),
            ago,
        )
    };
    vec![
        restore_event(
            Event::info(
                "restore.started",
                "Restoring Proxyman stack (snapshot k01f0c0) onto desktop-linux: as new \
                 containers.",
            )
            .with_field("kind", "containers")
            .with_field("choice", "as_new"),
            71,
        ),
        phase("stage", "Fetching 1.1 GB of the backup", 70),
        phase("volumes", "Creating the volume proxyman_data-restored", 22),
        restore_event(
            Event::info(
                "containers.restore_made",
                "The volume proxyman_data-restored was made by the restore of Proxyman stack.",
            )
            .with_field("kind", "volume")
            .with_field("name", "proxyman_data-restored"),
            21,
        ),
        phase("volumes", "Unpacking into the volume proxyman_data-restored", 20),
    ]
}

/// How far the byte count of [`restore_running_events`] has got.
pub fn restore_progress() -> Progress {
    const MB: u64 = 1024 * 1024;
    Progress {
        bytes_processed: 412 * MB,
        bytes_total: Some(1126 * MB),
        current_path: Some("Copying volume proxyman_data-restored".into()),
        ..Progress::default()
    }
}

/// The same restore, finished: one container started, and one left stopped
/// because its port is taken.
pub fn restore_done_events() -> Vec<Event> {
    use superbackup_core::containers::restore::{NotStarted, Restored, ThingRow};
    let thing = |kind: &str, name: &str, from: &str| ThingRow {
        kind: kind.into(),
        name: name.into(),
        id: None,
        from: Some(from.into()),
    };
    let done = Restored {
        safety_copies: Vec::new(),
        made: vec![
            thing("volume", "proxyman_data-restored", "proxyman_data"),
            thing("volume", "proxyman_certs-restored", "proxyman_certs"),
            thing("volume", "proxyman_haproxy-run-restored", "proxyman_haproxy-run"),
            thing("container", "proxyman-dev-1-restored", "proxyman-dev-1"),
            thing("container", "proxyman-haproxy-1-restored", "proxyman-haproxy-1"),
        ],
        images: Vec::new(),
        removed: Vec::new(),
        started: vec!["proxyman-dev-1-restored".into()],
        not_started: vec![NotStarted {
            name: "proxyman-haproxy-1-restored".into(),
            reason: "a port it publishes is in use".into(),
        }],
        warnings: Vec::new(),
        notes: vec!["proxyman-dev-1 had written 38.0 MB outside its volumes. That was never in \
                     the backup and does not come back."
            .into()],
    };
    let text = "The restore of Proxyman stack onto desktop-linux made 2 containers, 3 volumes: \
                proxyman_data-restored, proxyman_certs-restored, proxyman_haproxy-run-restored, \
                proxyman-dev-1-restored, proxyman-haproxy-1-restored.";
    let mut events = restore_running_events();
    for event in &mut events {
        event.at -= Duration::seconds(180);
    }
    events.push(restore_event(
        Event::info("restore.phase", "Restoring Proxyman stack: Creating proxyman-dev-1-restored.")
            .with_field("phase", "containers"),
        9,
    ));
    events.push(restore_event(
        Event::info(
            "containers.started_by_restore",
            "Container proxyman-dev-1-restored (9a4e11c07b52) was started by the restore of \
             Proxyman stack.",
        )
        .with_field("name", "proxyman-dev-1-restored"),
        4,
    ));
    events.push(restore_event(
        Event::info("containers.restored", text)
            .with_field("result", serde_json::to_value(&done).unwrap_or_default()),
        3,
    ));
    events.push(restore_event(Event::info("restore.finished", text), 3));
    events
}

/// The same restore, ended by the engine going away while a volume was
/// being filled: what it made is still there.
pub fn restore_failed_events() -> Vec<Event> {
    use superbackup_core::containers::restore::{Left, ThingRow};
    let left = Left {
        safety_copies: Vec::new(),
        made: vec![ThingRow {
            kind: "volume".into(),
            name: "proxyman_data-restored".into(),
            id: None,
            from: Some("proxyman_data".into()),
        }],
        removed: Vec::new(),
        undone: false,
    };
    let left_value = serde_json::to_value(&left).unwrap_or_default();
    let mut events = restore_running_events();
    events.push(restore_event(
        Event::warn(
            "containers.restore_left",
            "The restore of Proxyman stack did not finish. It left the volume \
             proxyman_data-restored on the engine. `superbackup doctor --fix` removes what a \
             restore left.",
        )
        .with_field("left", left_value.clone()),
        2,
    ));
    events.push(restore_event(
        Event::error(
            "restore.failed",
            "The volume proxyman_data-restored could not be filled: the engine stopped \
             answering. It left the volume proxyman_data-restored on the engine. `superbackup \
             doctor --fix` removes what a restore left.",
        )
        .with_field("cancelled", false)
        .with_field("left", left_value),
        2,
    ));
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_active_run_shows_three_destinations_at_three_points() {
        let run = active_run();
        assert_eq!(run.destinations.len(), 3);
        assert_eq!(run.status, RunStatus::Running);
        assert!(run.overall_fraction().is_some());
    }

    #[test]
    fn the_partial_run_is_a_failure_not_a_success() {
        let run = partial_failure_run();
        assert_eq!(run.status, RunStatus::Failed);
        assert_eq!(run.derive_status(), RunStatus::Failed);
        assert!(run.destinations.iter().any(|d| d.status == RunStatus::Succeeded));
        assert!(run.destinations.iter().any(|d| d.error.is_some()));
    }

    #[test]
    fn the_fixture_machine_is_internally_consistent() {
        let mut data = Data::new();
        seed(&mut data);
        for job in &data.jobs {
            for id in &job.destination_ids {
                assert!(data.destination(id).is_some(), "{} names a missing destination", job.name);
            }
        }
        for destination in &data.destinations {
            if let Some(provider) = destination.kind.provider_id() {
                assert!(data.provider(provider).is_some());
            }
        }
    }

    #[test]
    fn corrupting_the_fixture_breaks_exactly_the_links_the_tests_need() {
        let mut data = Data::new();
        seed(&mut data);
        corrupt(&mut data);
        assert!(data.providers.is_empty());
        assert!(data.destination(&Uuid::nil()).is_none());
        assert!(data.jobs.iter().any(|j| j.destination_ids.contains(&Uuid::nil())));
    }
}
