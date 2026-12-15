//! Wire-contract tests.
//!
//! These are the tests that stop the protocol from rotting:
//!
//! * every [`Request`] variant round-trips through JSON;
//! * every [`Reply`] variant round-trips through JSON;
//! * **every `Request` variant appears in the generated schema**, and the
//!   schema's names and parameter names are the ones serde actually accepts —
//!   the check that makes `{"cmd":"schema"}` trustworthy;
//! * a passphrase never appears in `Debug`;
//! * a protocol-version mismatch is rejected with a message that says what to
//!   do about it.
//!
//! [`sample_requests`] is deliberately hand-written and exhaustive. Adding a
//! command to the table without adding it here makes
//! `every_request_variant_is_in_the_schema` fail on the count, which is the
//! drift alarm.

use std::collections::BTreeSet;
use std::path::PathBuf;

use chrono::Utc;
use superbackup_core::error::ErrorCode;
use superbackup_core::ipc::protocol::{
    self, AckReply, BandwidthReply, BucketInfo, BucketsReply, CheckStatus, ConflictPolicy,
    DestinationReply, DestinationsReply, DoctorCheck, DoctorReply, ErrorPayload, HealthReply,
    JobReply, JobsReply, ListingReply, ObjectInfo, ObjectsReply, PauseReply, ProbeReply,
    ProviderReply, ProvidersReply, RemoteDiffReply, RemoteStatusReply, Reply, RepositoryReply,
    Request, RequestId, RunsReply, SchemaReply, SecretRefsReply, SecretString, ServiceReply,
    SettingsReply, SnapshotsReply, StartedReply, StatusReply, StoppedReply, StorageStatsReply,
    SubscribedReply, UnlockedReply, UsedByReply, VersionReply,
};
use superbackup_core::ipc::testing::{
    MockHandler, MOCK_CONTAINER, MOCK_ENGINE, MOCK_STOPPED_CONTAINER,
};
use superbackup_core::ipc::{
    ClientFrame, RequestContext, ServerFrame, Topic, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION,
};
use superbackup_core::model::{
    BandwidthSettings, Destination, DestinationKind, EncryptionSettings, ExclusionSet, Job,
    JobHooks, ProviderKind, RetentionPolicy, S3Credentials, S3Flavour, Schedule, SecretRef,
    Settings, StorageProvider,
};
use superbackup_core::state::{
    DestinationRun, Health, JobRun, Progress, RunStatus, StatusSnapshot, Trigger,
};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

fn job() -> Job {
    Job {
        content: superbackup_core::model::JobContent::Files,
        containers: None,
        wsl: None,
        id: Uuid::nil(),
        name: "documents".into(),
        project_id: None,
        description: "Everything under ~/Documents".into(),
        sources: vec![],
        destination_ids: vec![],
        schedule: Schedule::Daily { times: vec![] },
        exclusions: ExclusionSet::default(),
        retry: Default::default(),
        bandwidth: None,
        retention: None,
        enabled: true,
        timeout_minutes: None,
        hooks: JobHooks::default(),
        continue_on_destination_error: true,
        created_at: Utc::now(),
        tags: vec![],
    }
}

fn destination() -> Destination {
    Destination {
        shared: false,
        id: Uuid::nil(),
        name: "external drive".into(),
        kind: DestinationKind::LocalRepository { path: PathBuf::from("/mnt/backup") },
        encryption: Some(EncryptionSettings::default()),
        passphrase_ref: None,
        retention: RetentionPolicy::default(),
        enabled: true,
        auto_discovered: false,
        bandwidth: None,
        replicate_from: None,
        created_at: Utc::now(),
        last_verified_at: None,
    }
}

fn provider() -> StorageProvider {
    let id = Uuid::nil();
    StorageProvider {
        id,
        name: "StorJ".into(),
        kind: ProviderKind::S3 {
            endpoint: "https://gateway.storjshare.io".into(),
            region: "eu-1".into(),
            credentials: S3Credentials::for_provider(&id),
            tls: true,
            path_style: false,
            flavour: S3Flavour::Storj,
            admin_url: None,
        },
        notes: String::new(),
        created_at: Utc::now(),
        last_verified_at: None,
    }
}

fn snapshot() -> StatusSnapshot {
    StatusSnapshot {
        health: Health::Idle,
        version: "0.1.0".into(),
        machine_label: "test".into(),
        machine_hostname: "test".into(),
        machine_slug: "test".into(),
        unlocked: false,
        confirmed: false,
        paused: false,
        paused_until: None,
        service_installed: false,
        service_running: false,
        kopia_version: None,
        active_runs: vec![],
        jobs: Default::default(),
        next_scheduled: None,
        recent_events: vec![],
        uptime_seconds: 0,
        generated_at: Utc::now(),
    }
}

fn secret(s: &str) -> SecretString {
    SecretString::from_string(s.to_string())
}

/// One value of **every** [`Request`] variant.
///
/// Exhaustiveness is enforced by
/// [`every_request_variant_is_in_the_schema`], which compares this list's
/// length against the generated schema's. Add a command to the table and this
/// test fails until it is added here too — which is the point.
fn sample_requests() -> Vec<Request> {
    vec![
        // status
        Request::Ping {},
        Request::Status {},
        Request::Version {},
        Request::Health {},
        Request::Doctor { fix: true },
        Request::KopiaProbe { destination: Some("drive".into()), check_for_update: false },
        // jobs
        Request::JobList { include_disabled: true },
        Request::JobGet { job: "documents".into() },
        Request::JobCreate { job: Box::new(job()) },
        Request::JobUpdate { job: Box::new(job()) },
        Request::JobDelete { job: "documents".into() },
        Request::JobSetEnabled { job: "documents".into(), enabled: false },
        Request::JobRun { job: "documents".into(), dry_run: true },
        Request::JobStop { run_id: Uuid::nil() },
        Request::JobStopAll {},
        Request::JobHistory { job: Some("documents".into()), limit: 20 },
        // destinations
        Request::DestinationList {},
        Request::DestinationGet { destination: "drive".into() },
        Request::DestinationCreate { destination: Box::new(destination()) },
        Request::DestinationUpdate { destination: Box::new(destination()) },
        Request::DestinationDelete { destination: "drive".into(), force: false },
        Request::GitInventory {
            job: Some("docs".into()),
            check_remotes: false,
            max_depth: Some(4),
        },
        Request::GitPull { path: "/w/thing".into() },
        Request::GitCommit {
            path: "/w/thing".into(),
            message: "save the work".into(),
            include_untracked: true,
        },
        Request::GitPush { path: "/w/thing".into() },
        Request::GitTrust { path: "/w/thing".into() },
        Request::GitSetExternal { path: "/w/thing".into(), external: true },
        Request::GitReadDocument { path: "/w/thing".into(), document: "README.md".into() },
        Request::CredentialList {},
        Request::CredentialGenerate {
            name: "id_ed25519".into(),
            key_type: "ed25519".into(),
            comment: "me@here".into(),
            protect: true,
        },
        Request::CredentialAgentStatus {},
        Request::CredentialAgentAdd { path: "/home/a/.ssh/id_ed25519".into() },
        Request::CredentialAgentRemove { path: "/home/a/.ssh/id_ed25519".into() },
        Request::GitGhPlan {},
        Request::GitGhInstall {},
        Request::CredentialSetRole {
            path: "/home/a/.ssh/id_ed25519".into(),
            backed_up: true,
            synced: false,
        },
        Request::CredentialSealKeys {
            folder: "/w/shared".into(),
            passphrase: SecretString::from_string("the master passphrase".into()),
        },
        Request::CredentialUnsealKeys {
            folder: "/w/shared".into(),
            overwrite: false,
            passphrase: SecretString::from_string("the master passphrase".into()),
        },
        Request::GitInit {
            path: "/w/thing".into(),
            branch: "main".into(),
            message: Some("Start tracking this".into()),
        },
        Request::GitAddRemote {
            path: "/w/thing".into(),
            name: "origin".into(),
            url: "git@github.com:me/thing.git".into(),
        },
        Request::GitCreateRemote {
            path: "/w/thing".into(),
            name: "thing".into(),
            owner: None,
            private: true,
            description: None,
            credential: None,
            client: None,
            host: None,
        },
        Request::GitClients {},
        Request::AppUpdateCheck { force: false },
        Request::AppUpdateInstall { version: None },
        Request::DestinationTest { destination: "drive".into() },
        Request::DestinationClearRepository {
            destination: "drive".into(),
            confirm: "drive".into(),
            dry_run: true,
        },
        Request::DestinationCheckKey {
            destination: "drive".into(),
            key: Some(SecretString::from_string("a candidate key".into())),
        },
        Request::DestinationRepoCreate {
            destination: "drive".into(),
            encryption: Some(EncryptionSettings::default()),
        },
        Request::DestinationRepoConnect { destination: "drive".into() },
        Request::DestinationRepoDisconnect { destination: "drive".into() },
        Request::DestinationStats { destination: "drive".into(), refresh: true },
        // providers
        Request::ProviderList {},
        Request::ProviderGet { provider: "storj".into() },
        Request::ProviderCreate { provider: Box::new(provider()) },
        Request::ProviderUpdate { provider: Box::new(provider()) },
        Request::ProviderDelete { provider: "storj".into(), force: false },
        Request::ProviderTest { provider: "storj".into() },
        Request::ProviderListBuckets { provider: "storj".into() },
        Request::ProviderListObjects {
            provider: "storj".into(),
            bucket: "dev-backups".into(),
            prefix: "superbackup/pc/".into(),
            max_keys: 100,
        },
        Request::ProviderUsedBy { provider: "storj".into() },
        Request::ProviderRotateCredentials {
            provider: "storj".into(),
            access_key_id: secret("AKIAEXAMPLE"),
            secret_access_key: secret("s3cr3t"),
            session_token: None,
        },
        // google drive
        Request::GoogleSignInStart {
            provider: None,
            client_id: Some("482913057746-example.apps.googleusercontent.com".into()),
            client_secret: Some(secret("GOCSPX-ExampleOnlyNotReal_0123456789")),
            name: Some("Google Drive (personal)".into()),
        },
        Request::GoogleSignInStatus { session: "abc".into() },
        Request::GoogleSignInCancel { session: "abc".into() },
        Request::GoogleEnsureFolder { provider: "google".into(), name: None },
        // snapshots
        Request::SnapshotList { destination: "drive".into(), job: None, limit: 50 },
        Request::SnapshotBrowse {
            destination: "drive".into(),
            snapshot: "k1234".into(),
            path: "Documents".into(),
        },
        Request::SnapshotRestore {
            destination: "drive".into(),
            snapshot: "k1234".into(),
            path: String::new(),
            target: PathBuf::from("/tmp/restore"),
            conflict: ConflictPolicy::Skip,
            dry_run: false,
        },
        Request::SnapshotDelete { destination: "drive".into(), snapshot: "k1234".into() },
        // vault
        Request::VaultUnlock { passphrase: secret("correct horse battery staple") },
        Request::VaultLock {},
        Request::VaultIsUnlocked {},
        Request::VaultChangePassphrase {
            current: secret("old one"),
            replacement: secret("new one"),
        },
        Request::VaultSetSecret {
            secret_ref: SecretRef::new("s3-access-key", &Uuid::nil()),
            value: secret("AKIAEXAMPLE"),
        },
        Request::VaultListRefs {},
        Request::VaultExportKeys {
            passphrase: SecretString::from_string("correct-horse-battery-staple".into()),
        },
        // control
        Request::ControlPause { seconds: Some(3600), reason: Some("presenting".into()) },
        Request::ControlResume {},
        Request::ControlPauseState {},
        Request::ControlSetBandwidth { bandwidth: BandwidthSettings::default() },
        Request::ControlReloadConfig {},
        Request::ControlShutdown { stop_runs: true },
        // settings
        Request::SettingsGet {},
        Request::SettingsUpdate { settings: Box::new(Settings::default()) },
        Request::MachineRename { label: "The Studio PC".into() },
        Request::AppSetShortcut { enabled: true },
        Request::SnapshotPreview {
            destination: "d".into(),
            snapshot: "k1".into(),
            path: "a/b.txt".into(),
        },
        Request::ConfigExport {},
        Request::ConfigImport { document: "AAAA".into(), allow_rollback: false },
        // remote
        Request::RemotePull {},
        Request::RemoteDiff {},
        Request::RemoteApply {},
        Request::RemotePush { message: Some("from the laptop".into()) },
        // service
        Request::ServiceStatus {},
        Request::ServiceInstall {},
        Request::ServiceUninstall {},
        Request::ServiceSetAutostart { enabled: true },
        // containers and wsl
        Request::ContainersEngines {},
        Request::ContainersList { engine: None },
        Request::ContainersInspect { engine: Some("kiri".into()), id: MOCK_CONTAINER.into() },
        Request::ContainersVolumes { engine: None },
        Request::ContainersImages { engine: None },
        Request::ContainersNetworks { engine: None },
        Request::ContainersSizes { engine: None, refresh: Some(true) },
        Request::ContainersStart { engine: None, id: MOCK_STOPPED_CONTAINER.into() },
        Request::ContainersStop { engine: None, id: MOCK_CONTAINER.into(), timeout_secs: Some(10) },
        Request::ContainersRestart { engine: None, id: MOCK_CONTAINER.into(), timeout_secs: None },
        Request::ContainersLogs {
            engine: None,
            id: MOCK_CONTAINER.into(),
            tail: Some(50),
            timestamps: Some(true),
        },
        Request::ContainersTerminal { engine: None, id: MOCK_CONTAINER.into() },
        Request::ContainersBackupPlan { job: Some("shop".into()), source: None },
        Request::WslBackupPlan {
            job: None,
            source: Some(Box::new(superbackup_core::model::WslSource::with_defaults(
                "Ubuntu",
                &superbackup_core::model::ContainerSettings::default(),
            ))),
        },
        Request::ContainersRestorePlan {
            job: Some("shop".into()),
            destination: None,
            snapshot: None,
            engine: None,
            only: None,
            options: None,
        },
        Request::ContainersRestore {
            job: Some("shop".into()),
            destination: None,
            snapshot: None,
            engine: None,
            only: Some(vec!["shop-db-1".into()]),
            options: None,
            replaces: None,
        },
        Request::WslRestorePlan {
            job: Some("ubuntu".into()),
            destination: None,
            snapshot: None,
            distro: None,
            options: None,
        },
        Request::WslRestore {
            job: None,
            destination: Some("nas".into()),
            snapshot: Some("k1".into()),
            distro: Some("Ubuntu".into()),
            options: None,
            replaces: None,
        },
        Request::WslList {},
        Request::WslTerminal { name: "Ubuntu".into(), user: Some("me".into()) },
        // transport-answered
        Request::Schema {},
        Request::Subscribe { topics: vec![Topic::Progress] },
    ]
}

/// The requests of [`sample_requests`] that are about containers or WSL.
fn container_requests() -> Vec<Request> {
    sample_requests()
        .into_iter()
        .filter(|r| r.command().starts_with("containers.") || r.command().starts_with("wsl."))
        .collect()
}

/// What the mock handler answers to each of [`container_requests`].
///
/// Asked through the real dispatcher rather than written out a second time:
/// the rows have thirty fields between them, and a fixture that restated
/// them would be a third copy to keep in step.
fn container_replies() -> Vec<Reply> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime for the mock handler");
    let handler = MockHandler::new();
    let ctx = RequestContext::local();
    container_requests()
        .into_iter()
        .map(|request| {
            let command = request.command();
            runtime
                .block_on(protocol::dispatch(&handler, &ctx, request))
                .unwrap_or_else(|e| panic!("the mock refused `{command}`: {e}"))
        })
        .collect()
}

/// One value of every [`Reply`] variant.
fn sample_replies() -> Vec<Reply> {
    let run = JobRun {
        skipped_because: None,
        run_id: Uuid::nil(),
        job_id: Uuid::nil(),
        job_name: "documents".into(),
        trigger: Trigger::Manual,
        status: RunStatus::Running,
        started_at: Utc::now(),
        finished_at: None,
        destinations: vec![DestinationRun {
            destination_id: Uuid::nil(),
            destination_name: "drive".into(),
            status: RunStatus::Running,
            started_at: None,
            finished_at: None,
            progress: Progress::default(),
            snapshot_id: None,
            error: None,
            warnings: vec![],
            notes: Vec::new(),
            replicated_from: None,
            skipped_reason: None,
        }],
    };

    vec![
        Reply::Ack(AckReply {}),
        Reply::Status(StatusReply { snapshot: Box::new(snapshot()) }),
        Reply::Version(VersionReply {
            version: "0.1.0".into(),
            protocol: PROTOCOL_VERSION,
            min_protocol: MIN_PROTOCOL_VERSION,
            target_os: "windows".into(),
            target_arch: "x86_64".into(),
            kopia_version: None,
            service_scope: false,
            build: "0.1.0".into(),
        }),
        Reply::Health(HealthReply {
            health: Health::Attention,
            summary: "The vault is locked".into(),
            reasons: vec!["vault.locked".into()],
        }),
        Reply::Doctor(DoctorReply {
            ok: false,
            checks: vec![DoctorCheck {
                id: "kopia.present".into(),
                title: "kopia is installed".into(),
                status: CheckStatus::Fail,
                detail: None,
                hint: Some("Run `superbackup doctor --fix`.".into()),
                fixable: true,
            }],
            fixed: vec![],
        }),
        Reply::Schema(SchemaReply { schema: Box::new(protocol::schema()) }),
        Reply::Jobs(JobsReply { jobs: vec![job()] }),
        Reply::Job(JobReply { job: Box::new(job()) }),
        Reply::Runs(RunsReply { runs: vec![run] }),
        Reply::Started(StartedReply { run_id: Uuid::nil(), started: true, note: None }),
        Reply::Stopped(StoppedReply { stopped: vec![Uuid::nil()] }),
        Reply::Destinations(DestinationsReply { destinations: vec![destination()] }),
        Reply::Destination(DestinationReply { destination: Box::new(destination()) }),
        Reply::Providers(ProvidersReply { providers: vec![provider()] }),
        Reply::Provider(ProviderReply { provider: Box::new(provider()) }),
        Reply::Probe(ProbeReply {
            reachable: true,
            writable: true,
            latency_ms: Some(12),
            repository_present: Some(true),
            detail: None,
        }),
        Reply::Buckets(BucketsReply {
            provider_id: Uuid::nil(),
            buckets: vec![BucketInfo { name: "dev-backups".into(), created_at: Some(Utc::now()) }],
            listed: true,
            credentials_ok: true,
            detail: None,
            latency_ms: Some(84),
        }),
        Reply::Objects(ObjectsReply {
            bucket: "dev-backups".into(),
            prefix: "superbackup/pc/".into(),
            keys: vec![ObjectInfo {
                key: "superbackup/pc/kopia.repository".into(),
                size: 661,
                last_modified: Some(Utc::now()),
            }],
            truncated: false,
            holds_repository: true,
            listed: true,
            detail: None,
        }),
        Reply::Repository(RepositoryReply {
            destination_id: Uuid::nil(),
            connected: true,
            repository_id: Some("abc".into()),
            created: false,
        }),
        Reply::StorageStats(StorageStatsReply {
            destination_id: Uuid::nil(),
            snapshot_count: 7,
            logical_bytes: Some(1024),
            stored_bytes: Some(512),
            last_snapshot_at: None,
            computed_at: Utc::now(),
        }),
        Reply::UsedBy(UsedByReply { destinations: vec![], jobs: vec![] }),
        Reply::Snapshots(SnapshotsReply { snapshots: vec![] }),
        Reply::Listing(ListingReply { path: String::new(), entries: vec![], truncated: false }),
        Reply::Unlocked(UnlockedReply { unlocked: true, auto_lock_at: None }),
        Reply::SecretRefs(SecretRefsReply {
            refs: vec![SecretRef::new("s3-access-key", &Uuid::nil())],
        }),
        Reply::Pause(PauseReply { pause: Default::default() }),
        Reply::Bandwidth(BandwidthReply { bandwidth: BandwidthSettings::default() }),
        Reply::Settings(SettingsReply { settings: Box::new(Settings::default()) }),
        Reply::RemoteStatus(RemoteStatusReply {
            url: None,
            branch: None,
            last_pull_at: None,
            last_known_commit: None,
            local_changes: false,
            remote_changes: false,
            detail: None,
        }),
        Reply::RemoteDiff(RemoteDiffReply { changes: vec![], remote_commit: None }),
        Reply::Service(ServiceReply {
            installed: true,
            running: true,
            autostart: false,
            scope: "system".into(),
            detail: None,
            in_applications_menu: true,
            applications_menu_path: Some(
                "/home/a/.local/share/applications/superbackup.desktop".into(),
            ),
        }),
        Reply::Subscribed(SubscribedReply { subscription: RequestId(7), topics: Topic::all() }),
    ]
    .into_iter()
    .chain(container_replies())
    .collect()
}

// ---------------------------------------------------------------------------
// Round trips
// ---------------------------------------------------------------------------

#[test]
fn every_request_round_trips_through_json() {
    for request in sample_requests() {
        let json = serde_json::to_string(&request)
            .unwrap_or_else(|e| panic!("{} failed to serialise: {e}", request.command()));
        let back: Request = serde_json::from_str(&json).unwrap_or_else(|e| {
            panic!("{} failed to deserialise from {json}: {e}", request.command())
        });
        assert_eq!(back.command(), request.command(), "round trip changed the command: {json}");

        // The wire form must carry the command under `cmd`, flat, so that a
        // request can be written by hand.
        let value: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(
            value.get("cmd").and_then(|v| v.as_str()),
            Some(request.command()),
            "the `cmd` discriminator is missing or wrong: {json}"
        );
    }
}

#[test]
fn every_reply_round_trips_through_json() {
    for reply in sample_replies() {
        let json = serde_json::to_string(&reply)
            .unwrap_or_else(|e| panic!("{} failed to serialise: {e}", reply.tag()));
        let back: Reply = serde_json::from_str(&json)
            .unwrap_or_else(|e| panic!("{} failed to deserialise: {e}", reply.tag()));
        assert_eq!(back.tag(), reply.tag(), "round trip changed the reply tag: {json}");

        let value: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(
            value.get("reply").and_then(|v| v.as_str()),
            Some(reply.tag()),
            "the `reply` discriminator is missing or wrong: {json}"
        );
    }
}

#[test]
fn frames_round_trip_through_json() {
    let frames = vec![
        ServerFrame::Hello {
            protocol: PROTOCOL_VERSION,
            min_protocol: MIN_PROTOCOL_VERSION,
            version: "0.1.0".into(),
            service_scope: false,
            handshake_timeout_ms: 1_000,
            idle_timeout_ms: 300_000,
        },
        ServerFrame::Ok { id: RequestId(1), body: Box::new(Reply::Ack(AckReply {})) },
        ServerFrame::Error {
            id: RequestId(2),
            body: ErrorPayload::new(ErrorCode::Locked, "the vault is locked"),
        },
        ServerFrame::End { id: RequestId(3) },
        ServerFrame::Bye { reason: "shutting down".into() },
    ];
    for frame in frames {
        let json = serde_json::to_string(&frame).expect("serialise");
        let _: ServerFrame = serde_json::from_str(&json)
            .unwrap_or_else(|e| panic!("frame did not round trip: {json}: {e}"));
    }

    let client = ClientFrame::Request {
        id: RequestId(4),
        protocol: PROTOCOL_VERSION,
        body: Request::Status {},
    };
    let json = serde_json::to_string(&client).expect("serialise");
    let _: ClientFrame = serde_json::from_str(&json).expect("round trip");

    // `protocol` may be omitted by a hand-written client.
    let terse: ClientFrame =
        serde_json::from_str(r#"{"type":"request","id":9,"body":{"cmd":"status"}}"#)
            .expect("a request without an explicit protocol must be accepted");
    match terse {
        ClientFrame::Request { protocol, .. } => assert_eq!(protocol, PROTOCOL_VERSION),
        other => panic!("expected a request frame, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Schema discovery
// ---------------------------------------------------------------------------

#[test]
fn every_request_variant_is_in_the_schema() {
    let schema = protocol::schema();
    let names: BTreeSet<&str> = schema.commands.iter().map(|c| c.name.as_str()).collect();

    for request in sample_requests() {
        assert!(
            names.contains(request.command()),
            "`{}` is a Request variant but is missing from the schema",
            request.command()
        );
    }

    // The count check is the drift alarm in the other direction: a command
    // added to the table but not to `sample_requests` fails here, which forces
    // whoever adds a command to also prove it round-trips.
    assert_eq!(
        sample_requests().len(),
        schema.commands.len(),
        "the schema has {} commands but only {} are covered by `sample_requests`; \
         add the new command to the test fixture",
        schema.commands.len(),
        sample_requests().len()
    );
    assert_eq!(names.len(), schema.commands.len(), "duplicate command names in the schema");
}

#[test]
fn schema_parameter_names_are_the_ones_serde_accepts() {
    // The check that makes `{"cmd":"schema"}` trustworthy: for every command,
    // build a request out of the schema's own description of it and prove the
    // deserialiser accepts it. A renamed field, a missing `#[serde(rename)]`,
    // or a stale hand-written entry all fail here.
    for command in protocol::schema().commands {
        let mut object = serde_json::Map::new();
        object.insert("cmd".into(), serde_json::Value::String(command.name.clone()));
        for param in &command.params {
            if param.optional {
                continue; // absence is legal by definition
            }
            object.insert(param.name.clone(), placeholder(&param.ty));
        }
        let json = serde_json::Value::Object(object);
        let parsed: Result<Request, _> = serde_json::from_value(json.clone());
        let request = parsed.unwrap_or_else(|e| {
            panic!("the schema entry for `{}` does not deserialise: {e}\n{json}", command.name)
        });
        assert_eq!(request.command(), command.name);
    }
}

/// A minimal legal value for a parameter type named in the schema.
///
/// Only the types the command table actually uses; an unhandled one is a
/// deliberate failure, because a new parameter type should be a considered
/// addition to the discovery story rather than silently untested.
fn placeholder(ty: &str) -> serde_json::Value {
    use serde_json::json;
    match ty {
        "bool" => json!(false),
        "u32" | "u64" => json!(0),
        "String" | "SecretString" => json!(""),
        "Uuid" => json!(Uuid::nil()),
        "PathBuf" => json!("/tmp/x"),
        "SecretRef" => json!("s3-access-key:00000000-0000-0000-0000-000000000000"),
        "ConflictPolicy" => json!("skip"),
        "Vec<Topic>" => json!([]),
        "BandwidthSettings" => serde_json::to_value(BandwidthSettings::default()).expect("ser"),
        "Job" => serde_json::to_value(job()).expect("ser"),
        "Destination" => serde_json::to_value(destination()).expect("ser"),
        "StorageProvider" => serde_json::to_value(provider()).expect("ser"),
        "Settings" => serde_json::to_value(Settings::default()).expect("ser"),
        other => panic!(
            "no schema placeholder for parameter type `{other}`; add one so the new type is \
             covered by discovery testing"
        ),
    }
}

#[test]
fn schema_describes_replies_error_codes_topics_and_limits() {
    let schema = protocol::schema();

    // Every command's declared reply tag must be a reply the schema also
    // describes, or a client cannot know what shape to expect.
    let replies: BTreeSet<&str> = schema.replies.iter().map(|r| r.name.as_str()).collect();
    for command in &schema.commands {
        assert!(
            replies.contains(command.reply.as_str()),
            "`{}` claims to return `{}`, which is not a described reply",
            command.name,
            command.reply
        );
    }

    // Every reply the schema describes must be produced by something.
    let produced: BTreeSet<&str> = schema.commands.iter().map(|c| c.reply.as_str()).collect();
    for reply in &schema.replies {
        assert!(
            produced.contains(reply.name.as_str()),
            "reply `{}` is described but no command produces it",
            reply.name
        );
    }

    // The error-code list must match what `ErrorCode` actually serialises to.
    for code in &schema.error_codes {
        let json = format!("\"{code}\"");
        serde_json::from_str::<ErrorCode>(&json)
            .unwrap_or_else(|e| panic!("`{code}` is not a real ErrorCode: {e}"));
    }

    assert_eq!(schema.protocol, PROTOCOL_VERSION);
    assert_eq!(schema.min_protocol, MIN_PROTOCOL_VERSION);
    assert!(schema.limits.max_line_bytes > 0);
    assert_eq!(schema.topics.len(), Topic::every().len());
    for topic in Topic::every() {
        let name = serde_json::to_value(topic).expect("a topic serialises");
        assert!(
            schema.topics.iter().any(|t| Some(t.name.as_str()) == name.as_str()),
            "the schema does not describe the topic {name}"
        );
    }
}

#[test]
fn schema_marks_secrets_and_mutations() {
    let schema = protocol::schema();

    let unlock =
        schema.commands.iter().find(|c| c.name == "vault.unlock").expect("vault.unlock must exist");
    let passphrase =
        unlock.params.iter().find(|p| p.name == "passphrase").expect("passphrase parameter");
    assert!(passphrase.secret, "the passphrase parameter must be flagged secret");

    let status = schema.commands.iter().find(|c| c.name == "status").expect("status must exist");
    assert!(!status.is_mutating(), "`status` must not be flagged mutating");

    let run = schema.commands.iter().find(|c| c.name == "job.run").expect("job.run must exist");
    assert!(run.is_mutating());
    assert!(run.needs_unlock(), "a run needs repository credentials");

    // A `Box<T>` parameter must be published as `T`: boxing is a layout
    // decision with no meaning to a client in another language.
    let create =
        schema.commands.iter().find(|c| c.name == "job.create").expect("job.create must exist");
    assert_eq!(create.params[0].ty, "Job", "Box<Job> must be published as Job");

    // Optional parameters must be marked, or a client will send `null` where
    // the key should be absent.
    let history =
        schema.commands.iter().find(|c| c.name == "job.history").expect("job.history must exist");
    let job_param = history.params.iter().find(|p| p.name == "job").expect("job parameter");
    assert!(job_param.optional);
}

#[test]
fn the_schema_itself_survives_json() {
    // An agent or another language's client generator consumes this. If it
    // cannot be parsed back, discovery is worthless.
    let json = serde_json::to_string(&protocol::schema()).expect("schema serialises");
    let back: superbackup_core::ipc::Schema =
        serde_json::from_str(&json).expect("schema deserialises");
    assert_eq!(back.commands.len(), protocol::schema().commands.len());
}

// ---------------------------------------------------------------------------
// Secrets
// ---------------------------------------------------------------------------

#[test]
fn a_passphrase_never_appears_in_debug_output() {
    const PASSPHRASE: &str = "correct-horse-battery-staple-9271";

    let request = Request::VaultUnlock { passphrase: secret(PASSPHRASE) };
    let rendered = format!("{request:?}");
    assert!(!rendered.contains(PASSPHRASE), "Debug for Request leaked the passphrase: {rendered}");
    assert!(rendered.contains("redacted"), "expected a redaction marker: {rendered}");

    // The same must hold once it is wrapped in a frame, which is what a
    // tracing span would actually print.
    let frame = ClientFrame::Request {
        id: RequestId(1),
        protocol: PROTOCOL_VERSION,
        body: Request::VaultUnlock { passphrase: secret(PASSPHRASE) },
    };
    let rendered = format!("{frame:?}");
    assert!(!rendered.contains(PASSPHRASE), "Debug for ClientFrame leaked it: {rendered}");

    // And for the other two secret-carrying commands.
    let change = Request::VaultChangePassphrase {
        current: secret(PASSPHRASE),
        replacement: secret("something else entirely"),
    };
    assert!(!format!("{change:?}").contains(PASSPHRASE));

    let rotate = Request::ProviderRotateCredentials {
        provider: "storj".into(),
        access_key_id: secret(PASSPHRASE),
        secret_access_key: secret(PASSPHRASE),
        session_token: Some(secret(PASSPHRASE)),
    };
    assert!(!format!("{rotate:?}").contains(PASSPHRASE));
}

#[test]
fn a_passphrase_deserialises_into_a_secret_and_serialises_only_outbound() {
    // Off the wire: the daemon's view. The value must be usable...
    let json = r#"{"cmd":"vault.unlock","passphrase":"hunter2"}"#;
    let received: Request = serde_json::from_str(json).expect("deserialise");
    match &received {
        Request::VaultUnlock { passphrase } => {
            assert_eq!(passphrase.expose().expose_str(), Some("hunter2"));
            assert!(!passphrase.is_outbound(), "a received secret is not outbound");
        }
        other => panic!("wrong variant: {other:?}"),
    }

    // ...but writing it back out is refused, so the one path that would turn
    // a received passphrase into a log line — someone reaching for
    // `Serialize` because `Debug` was redacted — fails loudly instead.
    let refused =
        serde_json::to_string(&received).expect_err("a received passphrase must not serialise");
    assert!(
        !refused.to_string().contains("hunter2"),
        "even the refusal must not quote the secret: {refused}"
    );

    // Built locally to send: this must work, or unlocking would be impossible.
    let outgoing = Request::VaultUnlock { passphrase: secret("hunter2") };
    let round = serde_json::to_string(&outgoing).expect("a client must be able to send this");
    assert!(round.contains("hunter2"));
}

/// The same boundary for the other two secret-carrying commands, so a future
/// command that forgets it is not the first place anyone notices.
#[test]
fn no_received_secret_in_any_request_can_be_written_back_out() {
    let received = [
        r#"{"cmd":"vault.unlock","passphrase":"s3cret-one"}"#,
        r#"{"cmd":"vault.change_passphrase","current":"s3cret-two","replacement":"s3cret-three"}"#,
        r#"{"cmd":"vault.set_secret","secret_ref":"k:1","value":"s3cret-four"}"#,
        r#"{"cmd":"provider.rotate_credentials","provider":"storj","access_key_id":"s3cret-five","secret_access_key":"s3cret-six","session_token":"s3cret-seven"}"#,
    ];
    for json in received {
        let request: Request = serde_json::from_str(json)
            .unwrap_or_else(|e| panic!("{json} did not deserialise: {e}"));
        assert!(
            serde_json::to_string(&request).is_err(),
            "`{}` re-serialised a secret it received",
            request.command()
        );
        // And `Debug` stays clean regardless of direction.
        let debugged = format!("{request:?}");
        for needle in [
            "s3cret-one",
            "s3cret-two",
            "s3cret-three",
            "s3cret-four",
            "s3cret-five",
            "s3cret-six",
            "s3cret-seven",
        ] {
            assert!(!debugged.contains(needle), "Debug leaked {needle}: {debugged}");
        }
    }
}

#[test]
fn there_is_no_request_that_reads_a_secret_back() {
    // The load-bearing security property of this protocol, asserted rather
    // than merely documented: no command returns plaintext secret material.
    let schema = protocol::schema();
    for command in &schema.commands {
        assert_ne!(command.reply, "secret", "a reply returning a secret was added");
    }
    assert!(
        schema.commands.iter().any(|c| c.name == "vault.set_secret"),
        "secrets must still be settable"
    );
    assert!(
        !schema.commands.iter().any(|c| c.name.contains("get_secret")),
        "a get_secret command was added; see the module documentation for why there is none"
    );

    // `vault.list_refs` returns handles, never values.
    let refs = schema
        .commands
        .iter()
        .find(|c| c.name == "vault.list_refs")
        .expect("vault.list_refs must exist");
    assert_eq!(refs.reply, "secret_refs");
}

// ---------------------------------------------------------------------------
// Version negotiation
// ---------------------------------------------------------------------------

#[test]
fn protocol_version_mismatch_is_rejected_with_an_actionable_message() {
    protocol::check_protocol(PROTOCOL_VERSION).expect("the current version must be accepted");

    let too_new =
        protocol::check_protocol(PROTOCOL_VERSION + 1).expect_err("a newer client must be refused");
    assert_eq!(too_new.code(), ErrorCode::Ipc);
    let message = too_new.to_string();
    assert!(message.contains("upgrade the daemon"), "unhelpful message: {message}");
    assert!(
        message.contains(&(PROTOCOL_VERSION + 1).to_string()),
        "the message must name the client's version: {message}"
    );

    if MIN_PROTOCOL_VERSION > 0 {
        let too_old = protocol::check_protocol(MIN_PROTOCOL_VERSION - 1)
            .expect_err("an older client must be refused");
        assert!(too_old.to_string().contains("upgrade the client"), "unhelpful message: {too_old}");
    }
}

// ---------------------------------------------------------------------------
// Redaction
// ---------------------------------------------------------------------------

#[test]
fn outbound_frames_are_scrubbed() {
    let leaky = "fatal: could not read https://ghp_AbC123DeadBeef@github.com/me/cfg.git";

    let frame = ServerFrame::Error {
        id: RequestId(1),
        body: ErrorPayload {
            code: ErrorCode::Remote,
            message: leaky.into(),
            hint: None,
            detail: None,
        },
    }
    .sanitise();
    let json = serde_json::to_string(&frame).expect("serialise");
    assert!(!json.contains("ghp_AbC123DeadBeef"), "a token survived sanitisation: {json}");

    let probe = ServerFrame::Ok {
        id: RequestId(2),
        body: Box::new(Reply::Probe(ProbeReply {
            reachable: false,
            writable: false,
            latency_ms: None,
            repository_present: None,
            detail: Some("AWS_SECRET_ACCESS_KEY=abc/def+123 rejected".into()),
        })),
    }
    .sanitise();
    let json = serde_json::to_string(&probe).expect("serialise");
    assert!(!json.contains("abc/def+123"), "a key survived sanitisation: {json}");
}

// ---------------------------------------------------------------------------
// Error mapping
// ---------------------------------------------------------------------------

#[test]
fn error_payloads_preserve_their_code_across_the_wire() {
    use superbackup_core::error::Error;

    for error in [
        Error::Locked,
        Error::BadPassphrase,
        Error::KopiaMissing,
        Error::DaemonUnreachable,
        Error::JobNotFound("documents".into()),
        Error::Validation("nope".into()),
        Error::Kopia { status: 1, stderr: "boom".into() },
    ] {
        let payload = ErrorPayload::from_error(&error);
        let json = serde_json::to_string(&payload).expect("serialise");
        let back: ErrorPayload = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(back.code, error.code(), "the error code must survive: {json}");

        // Reconstructing an `Error` is documented as lossy for the variants
        // that carry non-JSON fields; they collapse to `Internal`. Everything
        // else must come back with the same code, because that is what
        // callers are told to branch on.
        let lossy = matches!(
            error.code(),
            ErrorCode::Io | ErrorCode::VaultVersion | ErrorCode::Kopia | ErrorCode::Internal
        );
        if !lossy {
            assert_eq!(
                back.clone().into_error().code(),
                error.code(),
                "code changed on the way back: {json}"
            );
        }
    }
}

/// Regression guard: an error code must survive the round trip to the client.
///
/// `ErrorPayload::into_error` used to collapse every code it could not
/// reconstruct into `Error::Internal`, which rewrote the code itself. A daemon
/// reporting `kopia` reached the CLI as `internal`, so `--json` published the
/// wrong value for the one field the schema tells callers to branch on.
#[test]
fn every_error_code_survives_the_round_trip_to_a_client() {
    use superbackup_core::error::ErrorCode;
    use superbackup_core::ipc::protocol::ErrorPayload;

    // Deliberately includes the four that carry structured fields and must
    // therefore take the `Transported` path: Io, VaultVersion, Kopia, Internal.
    let codes = [
        ErrorCode::Config,
        ErrorCode::Io,
        ErrorCode::Locked,
        ErrorCode::BadPassphrase,
        ErrorCode::VaultCorrupt,
        ErrorCode::VaultVersion,
        ErrorCode::Crypto,
        ErrorCode::Kopia,
        ErrorCode::KopiaMissing,
        ErrorCode::RepoNotConnected,
        ErrorCode::RepoExists,
        ErrorCode::Schedule,
        ErrorCode::JobNotFound,
        ErrorCode::JobRunning,
        ErrorCode::JobCancelled,
        ErrorCode::Ipc,
        ErrorCode::DaemonUnreachable,
        ErrorCode::Service,
        ErrorCode::Platform,
        ErrorCode::Remote,
        ErrorCode::Validation,
        ErrorCode::Internal,
    ];

    for code in codes {
        let payload = ErrorPayload {
            code,
            message: "something went wrong".into(),
            hint: Some("try the other thing".into()),
            detail: None,
        };
        let rebuilt = payload.into_error();
        assert_eq!(
            rebuilt.code(),
            code,
            "code {code:?} was rewritten as {:?} on the way to the client",
            rebuilt.code()
        );
    }
}

/// A message must not gain its variant's prefix twice on the way to a client.
///
/// `Error::Config`'s `Display` is "configuration error: {0}". The payload
/// carries the *formatted* message, so rebuilding `Error::Config(message)`
/// produced "configuration error: configuration error: …" — which a user saw
/// verbatim in the destinations screen. Every prefixed variant was affected.
#[test]
fn a_transported_message_is_not_prefixed_twice() {
    use superbackup_core::error::{Error, ErrorCode};
    use superbackup_core::ipc::protocol::ErrorPayload;

    let original = Error::Config("the vault has no entry for that secret".into());
    let wire = original.to_string();
    assert_eq!(wire, "configuration error: the vault has no entry for that secret");

    let payload =
        ErrorPayload { code: ErrorCode::Config, message: wire.clone(), hint: None, detail: None };
    let rebuilt = payload.into_error();

    assert_eq!(rebuilt.to_string(), wire, "the prefix was applied a second time");
    assert_eq!(rebuilt.code(), ErrorCode::Config, "the code must still survive");
    assert_eq!(rebuilt.to_string().matches("configuration error").count(), 1);
}

// ---------------------------------------------------------------------------
// The second tier
// ---------------------------------------------------------------------------

/// The exception list, written out where a person has to look at it.
///
/// `needs_confirmation` is derived from the command table by exclusion, so a
/// command added without a thought about it lands on the safe side. That is
/// the right default, and it is exactly why the *unsafe* side needs a test:
/// marking something `operational` is a decision to let an unattended machine
/// do it without anybody proving they know the master passphrase, and a
/// decision like that should not be possible to make by editing one line in a
/// table of two hundred.
///
/// Everything here is something the tray offers a machine nobody is sitting
/// at. None of it reads a backup, redirects one, or reaches a credential.
#[test]
fn only_these_commands_may_be_used_without_a_person_present() {
    use std::collections::BTreeSet;

    let expected: BTreeSet<&str> = [
        // Operate the backups.
        "job.run",
        "job.stop",
        "job.stop_all",
        "job.set_enabled",
        // Operate the daemon.
        "control.pause",
        "control.resume",
        "control.set_bandwidth",
        "control.reload_config",
        "control.shutdown",
        // Locking needs no proof; unlocking *is* the proof.
        "vault.lock",
        "vault.unlock",
        // Operate one container, named by id. On the same footing as
        // `job.run` and `job.stop`: it acts on what is already there, it is
        // what the user could do with the `docker` command from the same
        // account, and it gives no way to read a backup, redirect one or
        // reach a credential. It is on this list — rather than needing the
        // passphrase — because the window promises that a locked vault still
        // lets a person start and stop their containers. What is *not* here
        // matters as much: nothing that removes, creates, pulls, executes or
        // prunes exists on this surface at all.
        "containers.start",
        "containers.stop",
        "containers.restart",
    ]
    .into_iter()
    .collect();

    let actual: BTreeSet<String> = superbackup_core::ipc::protocol::commands()
        .into_iter()
        .filter(|c| c.flags.iter().any(|f| f == "operational"))
        .map(|c| c.name)
        .collect();
    let actual: BTreeSet<&str> = actual.iter().map(String::as_str).collect();

    assert_eq!(actual, expected, "the set of commands an unattended machine may run has changed");
}

/// `operational` is an exception to `mutating`, so it is meaningless without
/// it — and a command carrying only `operational` would be silently exempt
/// from a gate it was never subject to, which reads as a deliberate hole.
#[test]
fn operational_is_only_ever_an_exception_to_mutating() {
    for command in superbackup_core::ipc::protocol::commands() {
        if command.flags.iter().any(|f| f == "operational") {
            assert!(
                command.flags.iter().any(|f| f == "mutating"),
                "{} is operational but not mutating, so the flag does nothing",
                command.name
            );
        }
    }
}

/// The two tiers, on the commands that show the difference.
#[test]
fn changing_things_needs_a_person_and_operating_them_does_not() {
    use superbackup_core::ipc::protocol::Request;
    use superbackup_core::ipc::protocol::SecretString;

    // Runs a backup on a machine nobody is at. This is the whole point.
    assert!(!Request::JobRun { job: "nightly".into(), dry_run: false }.needs_confirmation());
    assert!(!Request::ControlPause { seconds: None, reason: None }.needs_confirmation());
    assert!(!Request::JobSetEnabled { job: "nightly".into(), enabled: false }.needs_confirmation());

    // Reading is not changing.
    assert!(!Request::Status {}.needs_confirmation());
    assert!(!Request::JobList { include_disabled: true }.needs_confirmation());

    // Unlocking cannot require having already unlocked.
    assert!(!Request::VaultUnlock { passphrase: SecretString::from_string("x".to_string()) }
        .needs_confirmation());
    assert!(!Request::VaultLock {}.needs_confirmation());

    // And the things a person has to be present for. Redirecting a backup and
    // reading out a credential are the two that matter most.
    assert!(Request::JobDelete { job: "nightly".into() }.needs_confirmation());
    assert!(Request::DestinationDelete { destination: "offsite".into(), force: false }
        .needs_confirmation());
    assert!(Request::MachineRename { label: "elsewhere".into() }.needs_confirmation());
}

// ---------------------------------------------------------------------------
// Containers and WSL
// ---------------------------------------------------------------------------

/// The read commands read, the three that act on a container are marked as
/// acting, and none of those waits on the vault.
///
/// Restoring is the exception, and it is one on purpose. A restore reads a
/// repository, whose passphrase is in the vault, so its plan needs the vault
/// open; and a restore creates things on an engine — and, when told to in so
/// many words, removes them — so it is `mutating` and **not** `operational`:
/// a person has to have proved they are there.
#[test]
fn container_commands_are_flagged_for_what_they_do() {
    let acting: BTreeSet<&str> =
        ["containers.start", "containers.stop", "containers.restart"].into_iter().collect();
    let restoring: BTreeSet<&str> = ["containers.restore", "wsl.restore"].into_iter().collect();
    let planning_a_restore: BTreeSet<&str> =
        ["containers.restore_plan", "wsl.restore_plan"].into_iter().collect();
    let mut seen = 0;
    for command in protocol::commands() {
        let name = command.name.as_str();
        if !(name.starts_with("containers.") || name.starts_with("wsl.")) {
            continue;
        }
        seen += 1;
        let has = |flag: &str| command.flags.iter().any(|f| f == flag);
        assert_eq!(
            has("mutating"),
            acting.contains(name) || restoring.contains(name),
            "{name}: only starting, stopping, restarting and restoring change anything"
        );
        assert_eq!(
            has("operational"),
            acting.contains(name),
            "{name}: only starting, stopping and restarting are done without a person"
        );
        assert_eq!(
            has("needs_unlock"),
            restoring.contains(name) || planning_a_restore.contains(name),
            "{name}: only a restore reads a repository, and so only it needs the vault"
        );
        assert!(!has("kdf") && !has("streaming"), "{name}");
        assert!(
            !command.params.iter().any(|p| p.secret),
            "{name}: no container command takes a secret"
        );
    }
    assert_eq!(seen, container_requests().len());

    for request in container_requests() {
        assert_eq!(
            request.needs_confirmation(),
            restoring.contains(request.command()),
            "`{}`: everything but a restore must work on a machine whose vault is locked, and \
             a restore must not",
            request.command()
        );
    }
}

/// What makes a restore removing something a decision and not an accident,
/// on the schema a client is written against: the plan takes no `replaces`,
/// the restore does, and nothing but that parameter can carry the consent.
#[test]
fn a_restore_takes_what_its_plan_takes_and_one_thing_more() {
    let commands = protocol::commands();
    let params = |name: &str| -> Vec<(String, bool)> {
        let command = commands.iter().find(|c| c.name == name).expect(name);
        command.params.iter().map(|p| (p.name.clone(), p.optional)).collect()
    };
    for family in ["containers", "wsl"] {
        let plan = params(&format!("{family}.restore_plan"));
        let restore = params(&format!("{family}.restore"));
        assert!(plan.iter().all(|(_, optional)| *optional), "{family}: {plan:?}");
        assert!(!plan.iter().any(|(name, _)| name == "replaces"), "{family}: {plan:?}");
        let mut expected = plan.clone();
        expected.push(("replaces".to_string(), true));
        assert_eq!(restore, expected, "{family}");
    }

    // Left out, every choice is the one that removes nothing.
    use superbackup_core::containers::restore::{ContainerRestoreOptions, RestoreChoice};
    use superbackup_core::containers::wsl_restore::{WslRestoreChoice, WslRestoreOptions};
    let containers: ContainerRestoreOptions = serde_json::from_str("{}").expect("defaults");
    assert_eq!(containers.choice, RestoreChoice::AsNew);
    assert!(!containers.replaces_existing() && !containers.start && !containers.pull);
    // A copy of a volume is kept before a replace deletes it unless a request
    // says not to: one written before the option existed keeps one.
    assert!(containers.safety_copy);
    let wsl: WslRestoreOptions = serde_json::from_str("{}").expect("defaults");
    assert_eq!(wsl.choice, WslRestoreChoice::AsNew);
    assert!(wsl.name.is_none() && wsl.safety_copy);
}

/// Every option of a restore survives the wire, inside the request it
/// travels in — which is not the same as surviving on its own: a request is
/// read through serde's buffer for tagged enums, where a map keyed by a
/// number cannot be read back. `ports` was one, and a restore that moved a
/// port was a request the daemon could not parse.
#[test]
fn every_option_of_a_restore_survives_the_wire_inside_its_request() {
    use superbackup_core::containers::restore::{ContainerRestoreOptions, RestoreChoice};
    use superbackup_core::containers::wsl_restore::{WslRestoreChoice, WslRestoreOptions};

    let options = ContainerRestoreOptions {
        choice: RestoreChoice::VolumesOnly,
        container_suffix: "-copy".into(),
        volume_suffix: "-old".into(),
        start: true,
        ports: [(5432, 5433), (80, 8080)].into_iter().collect(),
        replace_volumes: true,
        pull: true,
        target: Some(std::path::PathBuf::from("/tmp/out")),
        safety_copy: false,
    };
    let request = Request::ContainersRestore {
        job: Some("shop".into()),
        destination: Some("offsite".into()),
        snapshot: Some("k1".into()),
        engine: Some("desktop-linux".into()),
        only: Some(vec!["shop-db-1".into()]),
        options: Some(Box::new(options.clone())),
        replaces: Some(vec!["volume:shop_db".into()]),
    };
    let json = serde_json::to_value(&request).expect("serialise");
    assert_eq!(
        json["options"]["ports"],
        serde_json::json!([{ "from": 80, "to": 8080 }, { "from": 5432, "to": 5433 }])
    );
    let back: Request = serde_json::from_value(json).expect("the request reads back");
    let Request::ContainersRestore { options: read, replaces, only, .. } = back else {
        panic!("a different request came back");
    };
    assert_eq!(read.as_deref(), Some(&options));
    assert_eq!(replaces, Some(vec!["volume:shop_db".to_string()]));
    assert_eq!(only, Some(vec!["shop-db-1".to_string()]));

    // The same port moved twice is a request that says two things.
    let twice = serde_json::json!({
        "cmd": "containers.restore_plan",
        "job": "shop",
        "options": { "ports": [{ "from": 80, "to": 81 }, { "from": 80, "to": 82 }] },
    });
    assert!(serde_json::from_value::<Request>(twice).is_err());

    let options = WslRestoreOptions {
        choice: WslRestoreChoice::Replace,
        name: Some("Ubuntu".into()),
        location: Some(std::path::PathBuf::from("D:/wsl/Ubuntu")),
        default_user: false,
        start: true,
        safety_copy: false,
        target: None,
    };
    let request = Request::WslRestore {
        job: Some("ubuntu".into()),
        destination: None,
        snapshot: None,
        distro: Some("Ubuntu".into()),
        options: Some(Box::new(options.clone())),
        replaces: Some(vec!["distro:Ubuntu".into()]),
    };
    let json = serde_json::to_string(&request).expect("serialise");
    let back: Request = serde_json::from_str(&json).expect("the request reads back");
    let Request::WslRestore { options: read, .. } = back else {
        panic!("a different request came back");
    };
    assert_eq!(read.as_deref(), Some(&options));
}

/// The rule the lifecycle commands exist under: one container, by id.
///
/// Expressed on the schema, because that is what a client is written
/// against: there is no parameter that could hold a list, a pattern or a
/// flag meaning "all of them", and no command on this surface whose
/// business is to remove, create or run something.
///
/// A restore does create, and can remove when its request says so twice;
/// that is one command per family with a rule of its own, checked in
/// `a_restore_takes_what_its_plan_takes_and_one_thing_more`, and not a verb
/// a client can point at an arbitrary container.
#[test]
fn a_container_is_acted_on_one_at_a_time_and_by_id() {
    let commands = protocol::commands();
    for name in ["containers.start", "containers.stop", "containers.restart"] {
        let command = commands.iter().find(|c| c.name == name).expect(name);
        let params: Vec<(&str, &str, bool)> =
            command.params.iter().map(|p| (p.name.as_str(), p.ty.as_str(), p.optional)).collect();
        assert_eq!(params[0], ("engine", "Option<String>", true), "{name}");
        assert_eq!(params[1], ("id", "String", false), "{name}");
        for (param, ty, _) in &params[2..] {
            assert_eq!((*param, *ty), ("timeout_secs", "Option<u32>"), "{name}");
        }
    }

    let surface: Vec<&str> = commands
        .iter()
        .map(|c| c.name.as_str())
        .filter(|n| n.starts_with("containers.") || n.starts_with("wsl."))
        .collect();
    for forbidden in
        ["remove", "delete", "prune", "kill", "exec", "pull", "create", "unregister", "import"]
    {
        assert!(
            !surface.iter().any(|name| name.contains(forbidden)),
            "there is a container command that can `{forbidden}`: {surface:?}"
        );
    }
}

/// A log is the one reply made of somebody else's text, so it is the one
/// that most needs the last line of defence.
#[test]
fn a_log_tail_is_scrubbed_on_the_way_out() {
    use superbackup_core::containers::view::{LogLine, LogStreamKind};
    use superbackup_core::ipc::protocol::ContainerLogsReply;

    let frame = ServerFrame::Ok {
        id: RequestId(3),
        body: Box::new(Reply::ContainerLogs(ContainerLogsReply {
            engine: MOCK_ENGINE.into(),
            id: MOCK_CONTAINER.into(),
            name: "shop-db-1".into(),
            lines: vec![
                LogLine {
                    stream: LogStreamKind::Stderr,
                    time: None,
                    text: "connecting with AWS_SECRET_ACCESS_KEY=abc/def+123".into(),
                },
                LogLine {
                    stream: LogStreamKind::Stdout,
                    time: None,
                    text: "clone https://ghp_AbC123DeadBeef@github.com/me/app.git".into(),
                },
                LogLine {
                    stream: LogStreamKind::Stdout,
                    time: None,
                    text: "listening on 0.0.0.0:8080".into(),
                },
            ],
            truncated: false,
        })),
    }
    .sanitise();
    let json = serde_json::to_string(&frame).expect("serialise");
    assert!(!json.contains("abc/def+123"), "a key survived: {json}");
    assert!(!json.contains("ghp_AbC123DeadBeef"), "a token survived: {json}");
    assert!(json.contains("listening on 0.0.0.0:8080"), "an ordinary line was damaged: {json}");
}

/// Scrubbing must not make an engine's address, or the sentence that says
/// why it did not answer, unreadable: those are what a person acts on.
#[test]
fn engine_addresses_and_reasons_survive_scrubbing() {
    let runtime =
        tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
    let handler = MockHandler::new();
    let reply = runtime
        .block_on(protocol::dispatch(
            &handler,
            &RequestContext::local(),
            Request::ContainersEngines {},
        ))
        .expect("engines");
    let before = serde_json::to_value(&reply).expect("serialise");
    let frame = ServerFrame::Ok { id: RequestId(4), body: Box::new(reply) }.sanitise();
    let ServerFrame::Ok { body, .. } = frame else { panic!("still an ok frame") };
    assert_eq!(serde_json::to_value(&*body).expect("serialise"), before);

    for sentence in [
        "The Docker engine at npipe:////./pipe/docker_engine is not running.",
        "The Docker engine at unix:///var/run/docker.sock refused this account.",
        "tcp://127.0.0.1:2375",
    ] {
        assert_eq!(superbackup_core::redact::scrub(sentence), sentence);
    }
}

/// `containers_changed` on the wire, and who gets it.
#[test]
fn a_container_change_reaches_only_those_who_asked_for_it() {
    use superbackup_core::ipc::StreamItem;

    let item = StreamItem::containers_changed(MOCK_ENGINE);
    let json = serde_json::to_value(&item).expect("serialise");
    // It is an event, so that every client there already is can parse it...
    assert_eq!(json["kind"], "event");
    assert_eq!(json["event"]["kind"], "containers.changed");
    assert_eq!(json["event"]["fields"]["engine"], MOCK_ENGINE);
    assert_eq!(json["event"]["severity"], "debug");
    let back: StreamItem = serde_json::from_value(json).expect("deserialise");
    // ...and it is not an activity-log line, so it is not on that topic.
    assert_eq!(back.topic(), Some(Topic::Containers));
    assert_eq!(back.changed_engine(), Some(MOCK_ENGINE));
    assert!(!back.matches(&[Topic::Events]));

    // Scrubbing on the way out leaves the address readable.
    let frame = ServerFrame::Stream { id: RequestId(9), body: Box::new(item.clone()) }.sanitise();
    let ServerFrame::Stream { body, .. } = frame else { panic!("still a stream frame") };
    assert_eq!(body.changed_engine(), Some(MOCK_ENGINE));

    // An ordinary event is not one, and stays where it was.
    let ordinary = StreamItem::Event {
        event: Box::new(superbackup_core::state::Event::info("job.started", "started")),
    };
    assert_eq!(ordinary.changed_engine(), None);
    assert_eq!(ordinary.topic(), Some(Topic::Events));

    assert!(item.matches(&[Topic::Containers]));
    assert!(item.matches(&Topic::every()));
    // The point of the topic being opt-in: a client that asked for
    // "everything", as the tray does, is not sent these — and so does not
    // make the daemon watch an engine.
    assert!(!item.matches(&Topic::all()));
    assert!(!Topic::all().contains(&Topic::Containers));
    assert_eq!(
        serde_json::to_value(Topic::Containers).expect("serialise"),
        serde_json::json!("containers")
    );
}

/// No reply about a container has a field that could hold an environment
/// value, a label value or the whole of a command line. Checked on the JSON
/// keys, so adding such a field later fails here by name.
#[test]
fn no_container_reply_has_a_place_for_a_secret() {
    fn keys(value: &serde_json::Value, into: &mut BTreeSet<String>) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, inner) in map {
                    into.insert(key.clone());
                    keys(inner, into);
                }
            }
            serde_json::Value::Array(items) => items.iter().for_each(|v| keys(v, into)),
            _ => {}
        }
    }
    let mut seen = BTreeSet::new();
    for reply in container_replies() {
        keys(&serde_json::to_value(&reply).expect("serialise"), &mut seen);
    }
    for forbidden in ["labels", "environment", "value", "values", "args", "cmd", "entrypoint"] {
        assert!(!seen.contains(forbidden), "a container reply has a `{forbidden}` field");
    }
    // What is there instead.
    for expected in ["env", "label_keys", "secret_like", "command"] {
        assert!(seen.contains(expected), "{expected} is gone: {seen:?}");
    }
}
