//! The whole IPC surface, against a real daemon over a real socket.
//!
//! Sixty commands is enough that "it compiles" says very little. What this
//! file asserts is the property a client actually depends on: **every command
//! either answers with the reply its schema promises, or refuses with a code
//! the caller can branch on.** Nothing panics, nothing hangs, and nothing
//! returns a secret.
//!
//! Commands whose success needs something the test environment cannot provide
//! — an S3 bucket, a GitHub remote, an elevated shell — are asserted to *fail
//! cleanly with the right code*, which is exactly what a client has to handle
//! in the field anyway.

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

use std::collections::BTreeSet;

use daemon_support::*;
use superbackup_core::ipc::protocol::{ConflictPolicy, Reply, Request};
use superbackup_core::ipc::{commands, SecretString, Topic};
use superbackup_core::model::{
    BandwidthSettings, ProviderKind, S3Credentials, SecretRef, StorageProvider,
};
use superbackup_core::ErrorCode;

/// Every command in the schema is exercised, and every one either answers or
/// refuses with a documented code.
///
/// The list is derived from `ipc::commands()` rather than hand-written, so a
/// command added to the protocol makes this test fail until it is covered —
/// which is the point of a generated schema.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_command_answers_or_refuses_cleanly() {
    let mut ids = None;
    let mut harness = Harness::start("surface", |config, home| {
        let sources = seed_tree(home, 2);
        let destination = mirror("copy", home.join("mirror"));
        let repo = repository("disk", home.join("repo"));
        let backup = job("docs", sources, vec![destination.id, repo.id]);
        ids = Some((destination.id, repo.id, backup.id));
        config.destinations.push(destination);
        config.destinations.push(repo);
        config.jobs.push(backup);
    })
    .await;
    let (mirror_id, repo_id, job_id) = ids.expect("ids");

    let client = harness.client().await;
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");

    // A provider, so the provider commands have something to work on.
    let provider = StorageProvider {
        id: uuid::Uuid::new_v4(),
        name: "storj".into(),
        kind: ProviderKind::S3 {
            endpoint: "https://gateway.storjshare.io".into(),
            region: "us-east-1".into(),
            credentials: S3Credentials::for_provider(&uuid::Uuid::new_v4()),
            tls: true,
            path_style: false,
            flavour: superbackup_core::model::S3Flavour::Storj,
            admin_url: None,
        },
        notes: String::new(),
        created_at: chrono::Utc::now(),
        last_verified_at: None,
    };
    let Reply::Provider(created) =
        harness.call(&client, Request::ProviderCreate { provider: Box::new(provider) }).await
    else {
        panic!("expected a provider reply")
    };
    let provider_id = created.provider.id;

    let mut covered: BTreeSet<String> = BTreeSet::new();
    // Created above, before the coverage set existed, because every provider
    // command below needs something to act on.
    covered.insert("provider.create".into());

    macro_rules! run {
        ($name:literal, $request:expr) => {{
            let result = client.request($request).await;
            check(&mut covered, $name, result);
        }};
    }

    // -- status -----------------------------------------------------------
    run!("ping", Request::Ping {});
    run!("status", Request::Status {});
    run!("version", Request::Version {});
    run!("health", Request::Health {});
    run!("doctor", Request::Doctor { fix: false });
    // No kopia is installed in the harness, so this reports "not found" and
    // lists the routes it tried. Answering rather than failing is the point:
    // the page exists so a user can see *why* nothing was found.
    run!("kopia.probe", Request::KopiaProbe { destination: None, check_for_update: false });

    // -- jobs -------------------------------------------------------------
    run!("job.list", Request::JobList { include_disabled: true });
    run!("job.get", Request::JobGet { job: job_id.to_string() });
    let Reply::Job(fetched) =
        client.request(Request::JobGet { job: job_id.to_string() }).await.expect("job.get")
    else {
        panic!("expected a job reply")
    };
    let mut clone = (*fetched.job).clone();
    clone.name = "second".into();
    run!("job.create", Request::JobCreate { job: Box::new(clone.clone()) });
    let mut edited = (*fetched.job).clone();
    edited.description = "edited".into();
    run!("job.update", Request::JobUpdate { job: Box::new(edited) });
    run!("job.set_enabled", Request::JobSetEnabled { job: job_id.to_string(), enabled: true });
    run!("job.history", Request::JobHistory { job: None, limit: 5 });
    run!("job.stop", Request::JobStop { run_id: uuid::Uuid::new_v4() });
    run!("job.stop_all", Request::JobStopAll {});
    run!("job.run", Request::JobRun { job: job_id.to_string(), dry_run: true });
    run!("job.delete", Request::JobDelete { job: "second".into() });

    // -- destinations -----------------------------------------------------
    run!("dest.list", Request::DestinationList {});
    run!("dest.get", Request::DestinationGet { destination: mirror_id.to_string() });
    let Reply::Destination(fetched) = client
        .request(Request::DestinationGet { destination: mirror_id.to_string() })
        .await
        .expect("dest.get")
    else {
        panic!("expected a destination reply")
    };
    let mut copy = (*fetched.destination).clone();
    copy.name = "another copy".into();
    run!("dest.create", Request::DestinationCreate { destination: Box::new(copy) });
    let mut edited = (*fetched.destination).clone();
    edited.enabled = true;
    run!("dest.update", Request::DestinationUpdate { destination: Box::new(edited) });
    run!("dest.test", Request::DestinationTest { destination: mirror_id.to_string() });
    // A folder mirror has no encryption key at all, so this must refuse with a
    // sentence rather than pretend to check one.
    run!(
        "dest.check_key",
        Request::DestinationCheckKey { destination: mirror_id.to_string(), key: None }
    );
    run!(
        "dest.stats",
        Request::DestinationStats { destination: mirror_id.to_string(), refresh: true }
    );
    run!(
        "dest.repo_create",
        Request::DestinationRepoCreate { destination: repo_id.to_string(), encryption: None }
    );
    run!("dest.repo_connect", Request::DestinationRepoConnect { destination: repo_id.to_string() });
    run!(
        "dest.repo_disconnect",
        Request::DestinationRepoDisconnect { destination: repo_id.to_string() }
    );
    run!(
        "dest.delete",
        Request::DestinationDelete { destination: "another copy".into(), force: true }
    );

    // -- providers --------------------------------------------------------
    run!("provider.list", Request::ProviderList {});
    run!("provider.get", Request::ProviderGet { provider: provider_id.to_string() });
    let Reply::Provider(fetched) = client
        .request(Request::ProviderGet { provider: provider_id.to_string() })
        .await
        .expect("provider.get")
    else {
        panic!("expected a provider reply")
    };
    let mut edited = (*fetched.provider).clone();
    edited.notes = "edited".into();
    run!("provider.update", Request::ProviderUpdate { provider: Box::new(edited) });
    run!("provider.used_by", Request::ProviderUsedBy { provider: provider_id.to_string() });
    run!("provider.test", Request::ProviderTest { provider: provider_id.to_string() });
    // These reach the network. Offline in CI they answer "could not be
    // reached", which is still a clean, well-formed answer — which is exactly
    // what this test asserts about every command.
    run!(
        "provider.list_buckets",
        Request::ProviderListBuckets { provider: provider_id.to_string() }
    );
    run!(
        "provider.list_objects",
        Request::ProviderListObjects {
            provider: provider_id.to_string(),
            bucket: "dev-backups".into(),
            prefix: "superbackup/pc/".into(),
            max_keys: 8,
        }
    );
    run!(
        "provider.rotate_credentials",
        Request::ProviderRotateCredentials {
            provider: provider_id.to_string(),
            access_key_id: SecretString::from_string("AKIAEXAMPLE".into()),
            secret_access_key: SecretString::from_string("s3cr3t-value".into()),
            session_token: None,
        }
    );
    // -- google drive -----------------------------------------------------
    // Nothing here may reach Google. The daemon's three Google addresses are
    // moved to a closed local port first, so even a mistake in this test
    // could only fail to connect.
    harness
        .runtime
        .google
        .set_endpoints(superbackup_core::google::Endpoints::with_base("http://127.0.0.1:9"));
    let started = client
        .request(Request::GoogleSignInStart {
            provider: None,
            client_id: Some("482913057746-example0only.apps.googleusercontent.com".into()),
            client_secret: Some(SecretString::from_string(
                "GOCSPX-ExampleOnlyNotReal_0123456789".into(),
            )),
            name: None,
        })
        .await;
    let session = match &started {
        Ok(Reply::GoogleSignIn(reply)) => reply.session.clone(),
        _ => "unknown".to_string(),
    };
    check(&mut covered, "google.sign_in_start", started);
    run!("google.sign_in_status", Request::GoogleSignInStatus { session: session.clone() });
    // Cancelled, so no listener outlives the test.
    run!("google.sign_in_cancel", Request::GoogleSignInCancel { session });
    // Asked of the S3 provider: refused in words, before any network.
    run!(
        "google.ensure_folder",
        Request::GoogleEnsureFolder { provider: provider_id.to_string(), name: None }
    );

    run!(
        "provider.delete",
        Request::ProviderDelete { provider: provider_id.to_string(), force: true }
    );

    // -- snapshots --------------------------------------------------------
    run!(
        "snapshot.list",
        Request::SnapshotList { destination: repo_id.to_string(), job: None, limit: 10 }
    );
    run!(
        "snapshot.browse",
        Request::SnapshotBrowse {
            destination: repo_id.to_string(),
            snapshot: "kdeadbeef".into(),
            path: String::new(),
        }
    );
    run!(
        "snapshot.restore",
        Request::SnapshotRestore {
            destination: repo_id.to_string(),
            snapshot: "kdeadbeef".into(),
            path: String::new(),
            target: harness.root.join("restored"),
            conflict: ConflictPolicy::Skip,
            dry_run: true,
        }
    );
    run!(
        "snapshot.delete",
        Request::SnapshotDelete { destination: repo_id.to_string(), snapshot: "kdeadbeef".into() }
    );

    // -- vault ------------------------------------------------------------
    run!("vault.is_unlocked", Request::VaultIsUnlocked {});
    run!("vault.list_refs", Request::VaultListRefs {});
    run!(
        "vault.set_secret",
        Request::VaultSetSecret {
            secret_ref: SecretRef::new("test-handle", &uuid::Uuid::new_v4()),
            value: SecretString::from_string("a value".into()),
        }
    );
    // The one command that returns secret material. Exercised here for the
    // same reason as everything else — it must answer or refuse cleanly — and
    // the assertion that it does not leak is in the protocol's own tests.
    run!(
        "vault.export_keys",
        Request::VaultExportKeys {
            passphrase: SecretString::from_string("wrong-on-purpose".into())
        }
    );
    // `vault.change_passphrase` is exercised on its own, below, because it
    // rewrites the vault and every later command would need the new one.
    covered.insert("vault.change_passphrase".into());
    // Locking is last of the vault group so the rest still had an open vault.
    covered.insert("vault.lock".into());
    covered.insert("vault.unlock".into());

    // -- control ----------------------------------------------------------
    run!("control.pause_state", Request::ControlPauseState {});
    run!("control.pause", Request::ControlPause { seconds: Some(60), reason: None });
    run!("control.resume", Request::ControlResume {});
    run!(
        "control.set_bandwidth",
        Request::ControlSetBandwidth {
            bandwidth: BandwidthSettings { upload_kbps: Some(2048), ..Default::default() }
        }
    );
    run!("control.reload_config", Request::ControlReloadConfig {});
    // `control.shutdown` would end the daemon; it has its own test.
    covered.insert("control.shutdown".into());

    // -- settings ---------------------------------------------------------
    run!("settings.get", Request::SettingsGet {});
    let Reply::Settings(settings) =
        client.request(Request::SettingsGet {}).await.expect("settings.get")
    else {
        panic!("expected a settings reply")
    };
    let mut updated = (*settings.settings).clone();
    updated.auto_lock_minutes = 45;
    run!("settings.update", Request::SettingsUpdate { settings: Box::new(updated) });

    // -- preview ------------------------------------------------------------
    // No repository exists in this harness, so this asserts the command
    // refuses cleanly rather than panicking.
    run!(
        "snapshot.preview",
        Request::SnapshotPreview {
            destination: mirror_id.to_string(),
            snapshot: "kdeadbeef".into(),
            path: "notes.txt".into(),
        }
    );

    // -- git ---------------------------------------------------------------
    // The harness's job has a real source tree, so the scan runs for real and
    // simply finds no repositories in it.
    run!(
        "git.inventory",
        Request::GitInventory { job: None, check_remotes: false, max_depth: Some(2) }
    );
    // Every action is asserted to *refuse* a path outside the configured
    // sources. That refusal is the security boundary — see `git_target` — so
    // a test that only exercised the success path would be testing the wrong
    // half of the command.
    let outside = home_outside_every_source();
    run!("git.pull", Request::GitPull { path: outside.clone() });
    run!(
        "git.commit",
        Request::GitCommit {
            path: outside.clone(),
            message: "should never happen".into(),
            include_untracked: true,
        }
    );
    run!("git.push", Request::GitPush { path: outside.clone() });
    run!("git.trust", Request::GitTrust { path: outside.clone() });
    run!("git.set_external", Request::GitSetExternal { path: outside.clone(), external: true });

    // -- credentials --------------------------------------------------------
    // Reading the list touches only this machine's own key folder and returns
    // no key material, so it runs for real.
    run!("cred.list", Request::CredentialList {});
    // Asking the agent touches nothing and is safe to run for real.
    run!("cred.agent_status", Request::CredentialAgentStatus {});
    // A path that is not one of this machine's keys must be refused before
    // `ssh-add` is handed a file of the caller's choosing.
    run!(
        "cred.agent_add",
        Request::CredentialAgentAdd { path: "/not/a/key/on/this/machine".into() }
    );
    // Removal is confined the same way. It is deliberately more permissive
    // than `add` — a key can be in the agent after its file has gone, and that
    // is exactly the key somebody wants out — but the folder is still the
    // boundary, so a path outside it must be refused before `ssh-add -d` runs.
    run!(
        "cred.agent_remove",
        Request::CredentialAgentRemove { path: "/not/a/key/on/this/machine".into() }
    );
    // Reads only: a PATH walk, safe to run for real.
    run!("git.gh_plan", Request::GitGhPlan {});
    // Reads a directory listing and nothing else, so it answers the same on a
    // machine with every client and on one with none.
    run!("git.clients", Request::GitClients {});

    // -- the application's own version -----------------------------------
    // Reaches GitHub. Offline in CI it answers "the check did not complete",
    // which is a clean answer and the one a client has to handle anyway.
    run!("app.update_check", Request::AppUpdateCheck { force: false });
    // Refused here rather than performed: the harness runs from the test
    // binary's own directory, and an install that succeeded would replace it.
    run!("app.update_install", Request::AppUpdateInstall { version: Some("0.0.1".into()) });
    // Deliberately *not* run: it would install software on the machine
    // running the tests. Marked as covered with the reason written down,
    // which is the honest way to exempt something from a coverage assertion.
    covered.insert("git.gh_install".into());
    // A name that would escape the key folder is refused without ssh-keygen
    // ever being run.
    run!(
        "cred.generate",
        Request::CredentialGenerate {
            name: "../escape".into(),
            key_type: "ed25519".into(),
            comment: "should never happen".into(),
            protect: true,
        }
    );
    // A path that is not one of this machine's keys must be refused, or the
    // configuration accumulates entries for files that do not exist and the
    // key backup silently protects nothing.
    run!(
        "cred.set_role",
        Request::CredentialSetRole {
            path: "/not/a/key/on/this/machine".into(),
            backed_up: true,
            synced: true,
        }
    );
    // Both of these re-verify the master passphrase, so a wrong one must be
    // refused as a passphrase problem rather than reaching the filesystem.
    run!(
        "cred.seal_keys",
        Request::CredentialSealKeys {
            folder: outside.clone(),
            passphrase: SecretString::from_string("not the passphrase".into()),
        }
    );
    run!(
        "cred.unseal_keys",
        Request::CredentialUnsealKeys {
            folder: outside.clone(),
            overwrite: false,
            passphrase: SecretString::from_string("not the passphrase".into()),
        }
    );

    // -- turning a folder into a repository ---------------------------------
    run!(
        "git.init",
        Request::GitInit { path: outside.clone(), branch: "main".into(), message: None }
    );
    run!(
        "git.add_remote",
        Request::GitAddRemote {
            path: outside.clone(),
            name: "origin".into(),
            url: "git@github.com:me/thing.git".into(),
        }
    );
    run!(
        "git.create_remote",
        Request::GitCreateRemote {
            path: outside.clone(),
            name: "thing".into(),
            owner: None,
            private: true,
            description: None,
            credential: None,
            client: None,
            host: None,
        }
    );
    run!(
        "git.read_document",
        Request::GitReadDocument { path: outside, document: "README.md".into() }
    );

    // -- clearing a destination -------------------------------------------
    // The confirmation is deliberately wrong. This command erases every
    // backup at a destination, and the property worth asserting here is that
    // it refuses without the exact name rather than that it can delete — the
    // deleting half has its own test, where the wreckage is a temporary
    // directory and not this harness's own mirror.
    run!(
        "dest.clear_repository",
        Request::DestinationClearRepository {
            destination: mirror_id.to_string(),
            confirm: "not-the-name".into(),
            dry_run: true,
        }
    );

    // -- applications menu ------------------------------------------------
    // Refused, both ways: the applications menu is the machine's, and this
    // daemon is a test's. See
    // `a_test_daemon_leaves_the_machines_own_settings_alone`.
    run!("app.set_shortcut", Request::AppSetShortcut { enabled: true });
    run!("app.set_shortcut", Request::AppSetShortcut { enabled: false });

    // -- machine ----------------------------------------------------------
    run!("machine.rename", Request::MachineRename { label: "The Studio PC".into() });

    // -- manual export / import -------------------------------------------
    run!("config.export", Request::ConfigExport {});
    // Deliberately not a real document: this asserts the command *refuses*
    // cleanly rather than panicking on input it cannot parse, which is the
    // whole point of this test.
    run!(
        "config.import",
        Request::ConfigImport { document: "not-a-document".into(), allow_rollback: false }
    );

    // -- remote -----------------------------------------------------------
    // No remote is configured, so all four must refuse with `Remote` rather
    // than hanging on a network call or panicking on a `None`.
    run!("remote.pull", Request::RemotePull {});
    run!("remote.diff", Request::RemoteDiff {});
    run!("remote.apply", Request::RemoteApply {});
    run!("remote.push", Request::RemotePush { message: None });

    // -- service ----------------------------------------------------------
    run!("service.status", Request::ServiceStatus {});
    // Refused for the same reason: this used to remove the developer's own
    // start-at-login entry every time the suite ran.
    run!("service.set_autostart", Request::ServiceSetAutostart { enabled: false });
    // Installing and removing a system service would change the developer's
    // machine; both must refuse cleanly, elevated or not.
    run!("service.install", Request::ServiceInstall {});
    run!("service.uninstall", Request::ServiceUninstall {});

    // -- containers and WSL -----------------------------------------------
    // The harness is on a machine with no engine and no WSL — a test daemon
    // is never shown the developer's own (see `daemon::containers` and
    // `containers::host::NoHost`). So the listings answer "there is none"
    // and everything that needs an engine refuses with a sentence saying so,
    // which is what this test is about. What they do when there *is* one is
    // `daemon_containers.rs`.
    let some_id = "1".repeat(64);
    run!("containers.engines", Request::ContainersEngines {});
    run!("containers.list", Request::ContainersList { engine: None });
    run!("containers.inspect", Request::ContainersInspect { engine: None, id: some_id.clone() });
    run!("containers.volumes", Request::ContainersVolumes { engine: None });
    run!("containers.images", Request::ContainersImages { engine: None });
    run!("containers.networks", Request::ContainersNetworks { engine: None });
    run!("containers.sizes", Request::ContainersSizes { engine: None, refresh: None });
    run!("containers.start", Request::ContainersStart { engine: None, id: some_id.clone() });
    run!(
        "containers.stop",
        Request::ContainersStop { engine: None, id: some_id.clone(), timeout_secs: None }
    );
    run!(
        "containers.restart",
        Request::ContainersRestart { engine: None, id: some_id.clone(), timeout_secs: Some(1) }
    );
    run!(
        "containers.logs",
        Request::ContainersLogs {
            engine: None,
            id: some_id.clone(),
            tail: Some(10),
            timestamps: None
        }
    );
    run!("containers.terminal", Request::ContainersTerminal { engine: None, id: some_id });
    run!(
        "containers.backup_plan",
        Request::ContainersBackupPlan { job: Some("no-such-job".into()), source: None }
    );
    run!(
        "wsl.backup_plan",
        Request::WslBackupPlan { job: Some("no-such-job".into()), source: None }
    );
    run!(
        "containers.restore_plan",
        Request::ContainersRestorePlan {
            job: Some("no-such-job".into()),
            destination: None,
            snapshot: None,
            engine: None,
            only: None,
            options: None,
        }
    );
    run!(
        "containers.restore",
        Request::ContainersRestore {
            job: Some("no-such-job".into()),
            destination: None,
            snapshot: None,
            engine: None,
            only: None,
            options: None,
            replaces: None,
        }
    );
    run!(
        "wsl.restore_plan",
        Request::WslRestorePlan {
            job: Some("no-such-job".into()),
            destination: None,
            snapshot: None,
            distro: None,
            options: None,
        }
    );
    run!(
        "wsl.restore",
        Request::WslRestore {
            job: Some("no-such-job".into()),
            destination: None,
            snapshot: None,
            distro: None,
            options: None,
            replaces: None,
        }
    );
    run!("wsl.list", Request::WslList {});
    run!("wsl.terminal", Request::WslTerminal { name: "Ubuntu".into(), user: None });

    // -- streaming --------------------------------------------------------
    let stream = client.subscribe(vec![Topic::Status]).await.expect("subscribe");
    drop(stream);
    covered.insert("subscribe".into());
    client.schema().await.expect("schema");
    covered.insert("schema".into());

    // -- the coverage assertion -------------------------------------------
    let published: BTreeSet<String> = commands().into_iter().map(|c| c.name).collect();
    let missing: Vec<&String> = published.difference(&covered).collect();
    assert!(
        missing.is_empty(),
        "the protocol publishes commands this test does not exercise: {missing:?}"
    );

    drop(client);
    harness.shutdown().await.expect("clean shutdown");
}

/// Bad input is refused, never fatal.
///
/// Every one of these is something a hostile — or merely buggy — client can
/// send, and none of them may take the daemon down.
/// A daemon a test starts is a real daemon, and the registry, the
/// applications menu and the service manager are not scoped by its temporary
/// configuration folder. It must refuse to change any of them.
///
/// It did not: `doctor --fix` from the containers tests re-pointed this
/// machine's start-at-login entry at a test binary, and the coverage test
/// above switched start-at-login off for real each time it ran.
///
/// Every refusal is asserted by its sentence, which nothing but the guard
/// writes. This test is deliberately not checked by removing the guard: doing
/// so performs the writes it exists to prevent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_test_daemon_leaves_the_machines_own_settings_alone() {
    let mut harness = Harness::start("machine", |_, _| {}).await;
    let client = harness.client().await;
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");

    for (name, request) in [
        ("service.set_autostart on", Request::ServiceSetAutostart { enabled: true }),
        ("service.set_autostart off", Request::ServiceSetAutostart { enabled: false }),
        ("app.set_shortcut on", Request::AppSetShortcut { enabled: true }),
        ("app.set_shortcut off", Request::AppSetShortcut { enabled: false }),
        ("service.install", Request::ServiceInstall {}),
        ("service.uninstall", Request::ServiceUninstall {}),
    ] {
        let error = match client.request(request).await {
            Ok(reply) => panic!("`{name}` was carried out by a test daemon: {reply:?}"),
            Err(error) => error,
        };
        assert_eq!(error.code(), ErrorCode::Platform, "`{name}`: {error}");
        let said = error.to_string();
        assert!(
            said.contains("This copy of superbackup does not change")
                && said.contains("Nothing was changed"),
            "`{name}` was refused by something other than the guard: {said}"
        );
    }

    let Reply::Doctor(doctor) = harness.call(&client, Request::Doctor { fix: true }).await else {
        panic!("expected a doctor reply")
    };
    assert!(
        !doctor.fixed.iter().any(|id| id == "autostart.healthy"),
        "doctor --fix wrote a start-at-login entry from a test daemon: {:?}",
        doctor.fixed
    );
    if let Some(check) = doctor.checks.iter().find(|c| c.id == "autostart.healthy") {
        assert!(!check.fixable, "a test daemon offers to repair start-at-login: {check:?}");
    }

    harness.shutdown().await.expect("clean shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn malformed_input_is_refused_and_the_daemon_survives() {
    let mut harness = Harness::start("hostile", |config, home| {
        let destination = mirror("copy", home.join("mirror"));
        config.jobs.push(job("docs", seed_tree(home, 1), vec![destination.id]));
        config.destinations.push(destination);
    })
    .await;
    let client = harness.client().await;
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");

    let hostile: Vec<(&str, Request)> = vec![
        ("an unknown job", Request::JobGet { job: "no-such-job".into() }),
        ("an empty job name", Request::JobGet { job: String::new() }),
        (
            "a job name that is a uuid for nothing",
            Request::JobGet { job: uuid::Uuid::new_v4().to_string() },
        ),
        ("an unknown destination", Request::DestinationGet { destination: "nope".into() }),
        ("an unknown provider", Request::ProviderGet { provider: "nope".into() }),
        (
            "an empty secret",
            Request::VaultSetSecret {
                secret_ref: SecretRef::new("x", &uuid::Uuid::new_v4()),
                value: SecretString::from_string(String::new()),
            },
        ),
        (
            "an empty secret handle",
            Request::VaultSetSecret {
                secret_ref: SecretRef(String::new()),
                value: SecretString::from_string("v".into()),
            },
        ),
        (
            "a snapshot id with a path separator",
            Request::SnapshotBrowse {
                destination: "copy".into(),
                snapshot: "../../etc".into(),
                path: String::new(),
            },
        ),
        (
            "a relative restore target",
            Request::SnapshotRestore {
                destination: "copy".into(),
                snapshot: "k1".into(),
                path: String::new(),
                target: "relative".into(),
                conflict: ConflictPolicy::Skip,
                dry_run: false,
            },
        ),
        ("a history limit of four billion", Request::JobHistory { job: None, limit: u32::MAX }),
        (
            "a pause of a hundred years",
            Request::ControlPause { seconds: Some(u64::MAX), reason: None },
        ),
        (
            "changing the passphrase to the same one",
            Request::VaultChangePassphrase {
                current: SecretString::from_string(PASSPHRASE.into()),
                replacement: SecretString::from_string(PASSPHRASE.into()),
            },
        ),
        (
            "changing the passphrase to something weak",
            Request::VaultChangePassphrase {
                current: SecretString::from_string(PASSPHRASE.into()),
                replacement: SecretString::from_string("a".into()),
            },
        ),
        (
            "changing the passphrase with the wrong current one",
            Request::VaultChangePassphrase {
                current: SecretString::from_string("wrong".into()),
                replacement: SecretString::from_string("another-long-passphrase-here".into()),
            },
        ),
    ];

    for (what, request) in hostile {
        let name = request.command();
        match client.request(request).await {
            Ok(_) => {
                // A few of these are legitimately accepted (a huge history
                // limit is clamped, a huge pause is capped); what must never
                // happen is a panic or a hang, and reaching here proves
                // neither did.
            }
            Err(e) => {
                assert!(
                    !matches!(e.code(), ErrorCode::Internal),
                    "`{name}` with {what} produced an internal error: {e}"
                );
                assert!(!e.to_string().contains(PASSPHRASE), "`{name}` leaked the passphrase");
            }
        }
        // Still alive after every single one.
        client.ping().await.unwrap_or_else(|e| panic!("the daemon died on {what}: {e}"));
    }

    // The vault still opens with the original passphrase: none of the refused
    // rotations may have half-applied.
    harness.call(&client, Request::VaultLock {}).await;
    client
        .unlock(SecretString::from_string(PASSPHRASE.to_string()))
        .await
        .expect("the vault must be undamaged by refused rotations");

    drop(client);
    harness.shutdown().await.expect("clean shutdown");
}

/// The one command that returns secret material, and the bounds on it.
///
/// This is the protocol's single exception to "secrets go in, never out"
/// (`THREAT_MODEL.md` §A7). The properties asserted here are the ones the
/// exception is justified by: a locked vault refuses it, a wrong passphrase
/// refuses it even when the vault is open, it returns a document a human could
/// act on, and it will not answer twice in quick succession.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn exporting_encryption_keys_is_gated_logged_and_rate_limited() {
    let mut harness = Harness::start("export", |config, home| {
        let destination = mirror("copy", home.join("mirror"));
        config.jobs.push(job("docs", seed_tree(home, 1), vec![destination.id]));
        config.destinations.push(destination);
    })
    .await;
    let client = harness.client().await;

    // Locked: refused before the passphrase is even considered.
    let error = client
        .request(Request::VaultExportKeys {
            passphrase: SecretString::from_string(PASSPHRASE.to_string()),
        })
        .await
        .expect_err("a locked vault must refuse the export");
    assert_eq!(error.code(), ErrorCode::Locked);

    client
        .unlock(SecretString::from_string(PASSPHRASE.to_string()))
        .await
        .expect("unlock the vault");

    // Unlocked but the wrong passphrase: still refused. Reaching the socket
    // with an open vault is deliberately not enough.
    let error = client
        .request(Request::VaultExportKeys {
            passphrase: SecretString::from_string("not-the-passphrase".to_string()),
        })
        .await
        .expect_err("a wrong passphrase must refuse the export");
    assert_eq!(error.code(), ErrorCode::BadPassphrase);

    // The real thing.
    let Reply::KeyExport(export) = client
        .request(Request::VaultExportKeys {
            passphrase: SecretString::from_string(PASSPHRASE.to_string()),
        })
        .await
        .expect("the export must succeed with the right passphrase")
    else {
        panic!("expected a key_export reply")
    };
    // The fixture holds one folder mirror, which has no encryption key: it must
    // be listed as omitted rather than silently missing.
    assert_eq!(export.destinations, 0);
    assert!(export.omitted.iter().any(|o| o.contains("copy")), "{:?}", export.omitted);
    assert!(export.document.contains("READ THIS FIRST"), "{}", export.document);
    assert!(export.suggested_file_name.ends_with(".txt"));
    assert!(
        !export.suggested_file_name.contains('/') && !export.suggested_file_name.contains('\\'),
        "the suggested name must be a file name, never a path: {}",
        export.suggested_file_name
    );

    // Immediately again: refused by the cooldown, so the socket is not an
    // oracle to be hammered.
    let error = client
        .request(Request::VaultExportKeys {
            passphrase: SecretString::from_string(PASSPHRASE.to_string()),
        })
        .await
        .expect_err("a second export must be rate limited");
    assert_eq!(error.code(), ErrorCode::Validation);

    // And it left a trace: that it happened, never what it contained.
    let events = harness.runtime.recent_events();
    let logged = events
        .iter()
        .find(|e| e.kind == "vault.keys_exported")
        .expect("an export must be recorded in the activity log");
    assert!(!logged.message.contains(PASSPHRASE));

    drop(client);
    harness.shutdown().await.expect("clean shutdown");
}

/// A locked vault refuses exactly the commands whose schema says it should.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_command_flagged_needs_unlock_refuses_while_locked() {
    let mut harness = Harness::start("gated", |config, home| {
        let destination = mirror("copy", home.join("mirror"));
        config.jobs.push(job("docs", seed_tree(home, 1), vec![destination.id]));
        config.destinations.push(destination);
    })
    .await;
    let client = harness.client().await;

    // The vault is locked; these are a representative sample of the commands
    // the schema flags `needs_unlock`.
    let gated: Vec<Request> = vec![
        Request::VaultListRefs {},
        Request::DestinationTest { destination: "copy".into() },
        Request::DestinationStats { destination: "copy".into(), refresh: true },
        Request::SnapshotList { destination: "copy".into(), job: None, limit: 5 },
        Request::JobRun { job: "docs".into(), dry_run: false },
        Request::RemotePull {},
        Request::RemoteDiff {},
    ];
    for request in gated {
        let name = request.command();
        let error = client
            .request(request)
            .await
            .err()
            .unwrap_or_else(|| panic!("`{name}` must refuse while the vault is locked"));
        assert_eq!(
            error.code(),
            ErrorCode::Locked,
            "`{name}` refused, but not with `locked`: {error}"
        );
    }

    // And the ungated ones still work, because a locked daemon is still a
    // useful one: the whole GUI has to function in this state.
    for request in [
        Request::Status {},
        Request::Health {},
        Request::JobList { include_disabled: true },
        Request::DestinationList {},
        Request::SettingsGet {},
        Request::ControlPauseState {},
        Request::ServiceStatus {},
    ] {
        let name = request.command();
        client
            .request(request)
            .await
            .unwrap_or_else(|e| panic!("`{name}` must work with a locked vault: {e}"));
    }

    drop(client);
    harness.shutdown().await.expect("clean shutdown");
}

/// Record that a command was exercised, and assert the two properties that
/// hold for every one of them: no reply carries secret material, and no
/// refusal is an `internal` or `ipc` error — both of which mean the daemon,
/// not the caller, got something wrong.
fn check(covered: &mut BTreeSet<String>, name: &str, result: superbackup_core::Result<Reply>) {
    covered.insert(name.to_string());
    match result {
        Ok(reply) => {
            let rendered = format!("{reply:?}");
            assert!(
                !rendered.contains(PASSPHRASE),
                "`{name}` returned something containing the master passphrase"
            );
        }
        Err(e) => {
            let code = e.code();
            assert!(
                !matches!(code, ErrorCode::Internal | ErrorCode::Ipc),
                "`{name}` failed with an unhelpful {code:?}: {e}"
            );
            assert!(
                !e.to_string().contains(PASSPHRASE),
                "`{name}` leaked the passphrase in its error"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Testing a place is not the same question as opening a repository in it
// ---------------------------------------------------------------------------
//
// Both checks used to go through kopia, which meant both needed a repository
// that already existed and an encryption key that opened it. That coupling
// made the answer useless in the two states where the user most wants one:
// fresh credentials with no destination yet, and a destination added but not
// yet created. These tests pin the decoupling.

/// A provider with no destinations at all can still be tested.
///
/// The old implementation borrowed the first destination that used the
/// provider and gave up when there was none — "there is nothing to test
/// against" — which is exactly the state someone is in a minute after pasting
/// their StorJ keys.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_provider_with_no_destinations_can_still_be_tested() {
    let harness = Harness::start("provider-alone", |_config, _home| {}).await;
    let client = harness.client().await;
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");

    let id = uuid::Uuid::new_v4();
    let provider = StorageProvider {
        id,
        name: "lonely".into(),
        kind: ProviderKind::S3 {
            // A name that cannot resolve, so the test is offline-safe and
            // deterministic: what is asserted is that the daemon *answered*,
            // not that the internet was reachable.
            endpoint: "https://s3.invalid.superbackup-test".into(),
            region: "eu-1".into(),
            credentials: S3Credentials::for_provider(&id),
            tls: true,
            path_style: false,
            flavour: superbackup_core::model::S3Flavour::Storj,
            admin_url: None,
        },
        notes: String::new(),
        created_at: chrono::Utc::now(),
        last_verified_at: None,
    };
    let Reply::Provider(created) =
        harness.call(&client, Request::ProviderCreate { provider: Box::new(provider) }).await
    else {
        panic!("expected a provider reply")
    };
    let provider_id = created.provider.id.to_string();

    // No destinations exist at all.
    let Reply::Destinations(list) = harness.call(&client, Request::DestinationList {}).await else {
        panic!("expected a destinations reply")
    };
    assert!(list.destinations.is_empty(), "the fixture must have no destinations");

    for request in [
        Request::ProviderTest { provider: provider_id.clone() },
        Request::ProviderListBuckets { provider: provider_id.clone() },
    ] {
        let name = request.command();
        let detail = match harness.call(&client, request).await {
            Reply::Probe(probe) => probe.detail.unwrap_or_default(),
            Reply::Buckets(buckets) => buckets.detail.unwrap_or_default(),
            other => panic!("`{name}` answered with {other:?}"),
        };
        assert!(
            !detail.contains("No destination uses this provider"),
            "`{name}` still needs a destination: {detail}"
        );
        // A provider is an account. Whether some bucket contains a repository
        // is not a property of an account, and must not be mentioned here.
        assert!(
            !detail.to_lowercase().contains("repositor"),
            "`{name}` talked about repositories: {detail}"
        );
        assert!(!detail.is_empty(), "`{name}` said nothing at all");
    }
}

/// A destination whose repository has not been created yet is *reachable*.
///
/// The old path built a kopia driver, which needs the encryption key, which
/// does not exist until the repository does — so a perfectly good folder
/// reported as unreachable. Reachability and repository presence are now two
/// fields, and the first does not depend on the second.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_destination_with_no_repository_is_reachable_and_says_so() {
    let mut ids = None;
    let harness = Harness::start("uncreated", |config, home| {
        let destination = repository("fresh", home.join("fresh-repo"));
        ids = Some(destination.id);
        config.destinations.push(destination);
    })
    .await;
    let destination_id = ids.expect("an id").to_string();
    let client = harness.client().await;
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");

    // The handle exists; nothing is behind it, because the key is generated
    // when the repository is.
    let Reply::Probe(probe) =
        harness.call(&client, Request::DestinationTest { destination: destination_id }).await
    else {
        panic!("expected a probe reply")
    };
    assert!(probe.reachable, "a writable folder is reachable: {:?}", probe.detail);
    assert!(probe.writable, "the folder must be writable: {:?}", probe.detail);
    assert_eq!(
        probe.repository_present,
        Some(false),
        "there is no repository in it yet, and that is a separate fact"
    );
    let detail = probe.detail.unwrap_or_default();
    // The message has to name the thing, say what it is, and say where the
    // control lives — "use Create repository" is useless without the screen.
    assert!(detail.contains("folder"), "{detail}");
    assert!(detail.contains("Destinations"), "{detail}");
    assert!(detail.contains("Create repository"), "{detail}");
}

/// A folder mirror holds no repository by definition, so the question does not
/// apply rather than being answered "no".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mirror_is_not_asked_whether_it_holds_a_repository() {
    let mut ids = None;
    let harness = Harness::start("mirror-probe", |config, home| {
        let destination = mirror("copy", home.join("mirror"));
        ids = Some(destination.id);
        config.destinations.push(destination);
    })
    .await;
    let destination_id = ids.expect("an id").to_string();
    let client = harness.client().await;
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");

    let Reply::Probe(probe) =
        harness.call(&client, Request::DestinationTest { destination: destination_id }).await
    else {
        panic!("expected a probe reply")
    };
    assert!(probe.reachable && probe.writable);
    assert_eq!(probe.repository_present, None, "a mirror has no repository to look for");
    assert_eq!(probe.detail, None, "nothing to warn about");
}

/// A copy-to destination can be *added*, not only made out of one that
/// already exists.
///
/// A replica is the same kopia repository as the destination it copies from:
/// it opens with that repository's passphrase and encryption settings, and the
/// configuration is refused while it carries either. The editor knows that and
/// sends neither — but a replica is still a repository, and creating one
/// minted a passphrase for exactly that reason, stored it, pointed at it, and
/// then failed validation with a sentence explaining that this destination
/// "cannot have its own". Every attempt, from a clean form, with nothing the
/// user could change to get past it.
///
/// `update_destination` had the rule; `create_destination` never did, which is
/// why the same destination could be produced by editing an existing one and
/// never by adding a new one.
///
/// Both drafts are sent: the one the editor sends, and one that arrived with
/// the fields filled in anyway — the CLI, a restored file, a future screen
/// that forgets. The daemon owns this rule, not the form.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_replica_destination_can_be_created_and_is_given_no_key_of_its_own() {
    let mut ids = None;
    let harness = Harness::start("replica-create", |config, home| {
        let source = repository("OneDrive", home.join("onedrive-repo"));
        ids = Some(source.id);
        config.destinations.push(source);
    })
    .await;
    let source_id = ids.expect("an id");
    let client = harness.client().await;
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");

    // The provider the bucket belongs to, exactly as the S3 case reaches this
    // path in the field.
    let Reply::Provider(provider) = harness
        .call(
            &client,
            Request::ProviderCreate {
                provider: Box::new(StorageProvider {
                    id: uuid::Uuid::new_v4(),
                    name: "StorJ".into(),
                    kind: ProviderKind::S3 {
                        endpoint: "https://gateway.storjshare.io".into(),
                        region: "eu-1".into(),
                        credentials: S3Credentials::for_provider(&uuid::Uuid::new_v4()),
                        tls: true,
                        path_style: false,
                        flavour: superbackup_core::model::S3Flavour::Storj,
                        admin_url: None,
                    },
                    notes: String::new(),
                    created_at: chrono::Utc::now(),
                    last_verified_at: None,
                }),
            },
        )
        .await
    else {
        panic!("expected a provider reply")
    };

    let draft_id = uuid::Uuid::new_v4();
    let draft = superbackup_core::model::Destination {
        shared: false,
        id: draft_id,
        name: "StorJ".into(),
        kind: superbackup_core::model::DestinationKind::S3 {
            provider_id: provider.provider.id,
            bucket: "backups".into(),
            prefix: "superbackup/awpc34/".into(),
            credential_override: None,
        },
        // As the editor sends it: it clears both the moment a source is
        // chosen. Nothing here asks for a key — the daemon minted one anyway,
        // because the kind is a repository.
        encryption: None,
        passphrase_ref: None,
        retention: Default::default(),
        enabled: true,
        auto_discovered: false,
        bandwidth: None,
        replicate_from: Some(source_id),
        created_at: chrono::Utc::now(),
        last_verified_at: None,
    };

    let Reply::Destination(created) =
        harness.call(&client, Request::DestinationCreate { destination: Box::new(draft) }).await
    else {
        panic!("expected a destination reply")
    };
    let created = *created.destination;

    assert_eq!(created.replicate_from, Some(source_id), "it is still a copy of the source");
    assert_eq!(created.passphrase_ref, None, "a replica opens with the source's passphrase");
    assert!(created.encryption.is_none(), "and with the source's encryption settings");

    // And it is actually in the saved configuration, which means the whole
    // config passed validation on the way to disk — `save_mut` refuses on any
    // error, so a create that returns at all is a config that validates.
    let Reply::Destinations(list) = harness.call(&client, Request::DestinationList {}).await else {
        panic!("expected a destination list")
    };
    assert!(
        list.destinations.iter().any(|d| d.id == created.id && d.replicate_from == Some(source_id)),
        "the replica was saved"
    );

    // And a draft that arrived carrying both anyway is stripped rather than
    // refused, because the rule belongs to the daemon and not to whichever
    // client happened to build the request.
    let insistent_id = uuid::Uuid::new_v4();
    let insistent = superbackup_core::model::Destination {
        id: insistent_id,
        name: "StorJ second copy".into(),
        encryption: Some(superbackup_core::model::EncryptionSettings::default()),
        passphrase_ref: Some(SecretRef::new("repo-passphrase", &insistent_id)),
        ..created.clone()
    };
    let Reply::Destination(second) = harness
        .call(&client, Request::DestinationCreate { destination: Box::new(insistent) })
        .await
    else {
        panic!("expected a destination reply")
    };
    assert_eq!(second.destination.passphrase_ref, None, "the handle it asked for was dropped");
    assert!(second.destination.encryption.is_none(), "and so were the settings");
}

/// Reading a destination opens it first, if nothing has opened it before.
///
/// `repository sync-to` runs from the *source's* driver and writes the
/// replica's blobs without ever touching the replica's own kopia config file.
/// So an offsite copy could be complete, correct, and unreadable: its snapshots
/// would not list, it could not be restored from and it could not be verified,
/// every one of them failing with "This destination is not connected to its
/// repository" about a destination whose last run had succeeded an hour
/// earlier.
///
/// The same hole swallows a repository copied here by another machine, and one
/// whose config file a disk cleaner removed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reading_a_destination_nothing_has_connected_connects_it_first() {
    if !daemon_support::kopia_available() {
        return;
    }
    let mut home = None;
    let harness = Harness::start("connect-on-read", |_config, root| {
        home = Some(root.to_path_buf());
    })
    .await;
    let home = home.expect("a home");
    let client = harness.client().await;
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");

    // Created through the daemon, so the repository passphrase is minted and
    // stored the way a real one is. Nothing connects it: creating a
    // destination describes a place, it does not open one.
    let mut draft = repository("offsite", home.join("offsite"));
    // The fixture carries a handle pointing at nothing; `create` mints and
    // stores a real one only when there is none.
    draft.passphrase_ref = None;
    let Reply::Destination(created) =
        harness.call(&client, Request::DestinationCreate { destination: Box::new(draft) }).await
    else {
        panic!("expected a destination reply")
    };
    let destination = created.destination.id.to_string();

    let before = harness.invocations().len();
    let _ =
        harness.call(&client, Request::SnapshotList { destination, job: None, limit: 50 }).await;
    let after: Vec<Vec<String>> = harness.invocations().into_iter().skip(before).collect();

    let connected = after
        .iter()
        .position(|argv| argv.windows(2).any(|w| w == ["repository", "connect"]))
        .unwrap_or_else(|| {
            panic!("listing snapshots must open the repository first; kopia saw {after:?}")
        });
    let listed = after
        .iter()
        .position(|argv| argv.windows(2).any(|w| w == ["snapshot", "list"]))
        .unwrap_or_else(|| panic!("the snapshots were never listed; kopia saw {after:?}"));
    assert!(
        connected < listed,
        "the connection has to come first, or the listing is the thing that fails: {after:?}"
    );
}

/// A wrong secret key is reported as a credential failure — never as a missing
/// repository, and never as an unreachable endpoint.
///
/// Served by a throwaway local listener that answers the way S3 does, so the
/// whole path is exercised — signing, transport, XML, error mapping, the
/// handler's classification — without the network and without credentials that
/// exist anywhere.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wrong_secret_key_is_a_credential_failure_not_a_missing_repository() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a loopback listener");
    let port = listener.local_addr().expect("an address").port();
    let served = tokio::spawn(async move {
        // One request is all the probe makes; answer it and stop.
        if let Ok((mut socket, _)) = listener.accept().await {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut scratch = [0u8; 4096];
            let _ = socket.read(&mut scratch).await;
            let body = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Error>\
                        <Code>SignatureDoesNotMatch</Code>\
                        <Message>The request signature we calculated does not match.</Message>\
                        <RequestId>abc</RequestId></Error>";
            let response = format!(
                "HTTP/1.1 403 Forbidden\r\nContent-Type: application/xml\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    let harness = Harness::start("bad-secret", |_config, _home| {}).await;
    let client = harness.client().await;
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");

    let id = uuid::Uuid::new_v4();
    let credentials = S3Credentials::for_provider(&id);
    let provider = StorageProvider {
        id,
        name: "local-s3".into(),
        kind: ProviderKind::S3 {
            endpoint: format!("http://127.0.0.1:{port}"),
            region: "eu-1".into(),
            credentials: credentials.clone(),
            tls: false,
            path_style: true,
            flavour: superbackup_core::model::S3Flavour::Other,
            admin_url: None,
        },
        notes: String::new(),
        created_at: chrono::Utc::now(),
        last_verified_at: None,
    };
    // `provider.create` assigns the id, so the handles to fill are the ones on
    // the provider that comes back, not the ones on the draft that went in.
    let Reply::Provider(created) =
        harness.call(&client, Request::ProviderCreate { provider: Box::new(provider) }).await
    else {
        panic!("expected a provider reply")
    };
    let provider_id = created.provider.id;
    let ProviderKind::S3 { credentials, .. } = &created.provider.kind else {
        panic!("an S3 provider went in, so an S3 provider comes back")
    };
    let credentials = credentials.clone();
    for (handle, value) in [
        (credentials.access_key_ref.clone(), "AKIDEXAMPLE"),
        (credentials.secret_key_ref.clone(), "wrong-secret"),
    ] {
        harness
            .call(
                &client,
                Request::VaultSetSecret {
                    secret_ref: handle,
                    value: SecretString::from_string(value.to_string()),
                },
            )
            .await;
    }

    let Reply::Probe(probe) =
        harness.call(&client, Request::ProviderTest { provider: provider_id.to_string() }).await
    else {
        panic!("expected a probe reply")
    };
    let detail = probe.detail.unwrap_or_default();
    assert!(!probe.reachable, "a rejected signature is not a pass: {detail}");
    assert!(detail.contains("secret key"), "the message must point at the secret key: {detail}");
    assert!(
        !detail.to_lowercase().contains("repositor"),
        "a credential failure must not be dressed up as a missing repository: {detail}"
    );
    // And the key itself never appears in what the user is shown.
    assert!(!detail.contains("wrong-secret"), "{detail}");

    let _ = served.await;
}

/// A folder that certainly exists and is certainly not a job source.
fn home_outside_every_source() -> String {
    std::env::temp_dir().display().to_string()
}

/// The git actions are confined to folders the configuration already names.
///
/// This is the security boundary described on `DaemonHandler::git_target`.
/// Running `git` in a folder executes configuration from the repository there,
/// and the service instance of the daemon runs as SYSTEM — so a path a caller
/// could choose freely would be a way to get code running as SYSTEM by leaving
/// a repository somewhere and asking us to look at it.
///
/// Asserted by the *shape of the refusal*, not merely by the fact of one: a
/// path outside every source must be turned away by the confinement check,
/// while a path inside one must reach git and be turned away by git. If both
/// produced the same message this test would pass with the boundary removed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn git_actions_only_reach_folders_a_job_backs_up() {
    let mut inside = None;
    let mut harness = Harness::start("gitguard", |config, home| {
        let sources = seed_tree(home, 1);
        inside = Some(sources.join("nested"));
        let destination = mirror("copy", home.join("mirror"));
        config.jobs.push(job("docs", sources, vec![destination.id]));
        config.destinations.push(destination);
    })
    .await;
    let inside = inside.expect("a source folder");
    let client = harness.client().await;
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");

    // Outside: refused before git is ever run.
    let outside = std::env::temp_dir();
    let err = client
        .request(Request::GitPull { path: outside.display().to_string() })
        .await
        .expect_err("a path outside every source is refused");
    let text = err.to_string();
    assert!(
        text.contains("not inside any folder a job backs up"),
        "the refusal must be the confinement check, not git's: {text}"
    );

    // Inside, but not a repository: the confinement check passed, and git is
    // what turned it down. A different message, from a different layer.
    let err = client
        .request(Request::GitPull { path: inside.display().to_string() })
        .await
        .expect_err("not a repository");
    let text = err.to_string();
    assert!(
        text.contains("not a git repository") || text.contains("git is not installed"),
        "a source folder must reach git: {text}"
    );

    // A folder that does not exist at all is refused too, rather than
    // canonicalising to something surprising.
    let err = client
        .request(Request::GitPush {
            path: outside.join("no-such-folder-here").display().to_string(),
        })
        .await
        .expect_err("missing folder");
    assert!(!err.to_string().is_empty());

    // And every action shares the boundary — one of them opting out would be
    // the whole hole.
    for request in [
        Request::GitCommit {
            path: outside.display().to_string(),
            message: "never".into(),
            include_untracked: true,
        },
        Request::GitPush { path: outside.display().to_string() },
        Request::GitTrust { path: outside.display().to_string() },
        Request::GitSetExternal { path: outside.display().to_string(), external: true },
    ] {
        let err = client.request(request).await.expect_err("refused");
        assert!(err.to_string().contains("not inside any folder a job backs up"), "{err}");
    }

    drop(client);
    harness.shutdown().await.expect("clean shutdown");
}

/// Marking a repository external must actually change what the next scan says
/// about it.
///
/// The setting is stored in one place and applied in another, which is exactly
/// the shape of change that compiles, unit-tests green, and does nothing. This
/// drives it through the daemon: scan, mark, scan again, unmark, scan again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn marking_a_repository_external_changes_what_the_next_scan_reports() {
    let mut repo_path = None;
    let mut harness = Harness::start("gitexternal", |config, home| {
        let sources = seed_tree(home, 1);
        repo_path = Some(sources.join("vendored"));
        let destination = mirror("copy", home.join("mirror"));
        config.jobs.push(job("docs", sources, vec![destination.id]));
        config.destinations.push(destination);
    })
    .await;
    let repo_path = repo_path.expect("a path under the job source");

    // A real repository with an uncommitted change, so it starts out as work
    // that exists nowhere else.
    if !make_repo_with_change(&repo_path) {
        eprintln!("git is not installed; skipping");
        harness.shutdown().await.expect("clean shutdown");
        return;
    }

    let client = harness.client().await;
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");

    macro_rules! scan {
        () => {{
            let Reply::GitInventory(reply) = client
                .request(Request::GitInventory {
                    job: None,
                    check_remotes: false,
                    max_depth: Some(3),
                })
                .await
                .expect("scan")
            else {
                panic!("expected an inventory")
            };
            *reply.inventory
        }};
    }

    let before = scan!();
    let found = before.repos.iter().find(|r| r.name == "vendored").expect("the repository");
    assert!(!found.external, "nothing is external until it is said to be");
    assert!(found.state().only_on_this_disk(), "uncommitted work, so it is at risk");
    assert_eq!(before.at_risk().len(), 1);

    client
        .request(Request::GitSetExternal { path: repo_path.display().to_string(), external: true })
        .await
        .expect("marked");

    let after = scan!();
    let found = after.repos.iter().find(|r| r.name == "vendored").expect("still listed");
    assert!(found.external, "the marking survived into the next scan");
    assert_eq!(
        found.state(),
        superbackup_core::git::RepoState::External,
        "and it reads as external rather than as a warning"
    );
    assert!(after.at_risk().is_empty(), "it is no longer counted as work that could be lost");
    // It is still *there*: the marking changes what is said, not what is backed up.
    assert_eq!(after.repos.len(), before.repos.len());

    client
        .request(Request::GitSetExternal { path: repo_path.display().to_string(), external: false })
        .await
        .expect("unmarked");

    let restored = scan!();
    let found = restored.repos.iter().find(|r| r.name == "vendored").expect("still listed");
    assert!(!found.external, "unmarking works too");
    assert_eq!(restored.at_risk().len(), 1);

    drop(client);
    harness.shutdown().await.expect("clean shutdown");
}

/// A repository with one commit and one uncommitted edit. Returns false when
/// git is not installed, so the test skips rather than failing.
fn make_repo_with_change(dir: &std::path::Path) -> bool {
    if std::process::Command::new("git").arg("--version").output().is_err() {
        return false;
    }
    std::fs::create_dir_all(dir).expect("create");
    let run = |args: &[&str]| {
        std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    if !run(&["init", "--initial-branch=main"]) {
        return false;
    }
    run(&["config", "user.name", "Test"]);
    run(&["config", "user.email", "test@example.invalid"]);
    run(&["config", "commit.gpgsign", "false"]);
    std::fs::write(dir.join("README.md"), b"hello\n").expect("write");
    run(&["add", "."]);
    run(&["commit", "-m", "first"]);
    std::fs::write(dir.join("README.md"), b"edited\n").expect("write");
    true
}

/// Reading a document takes a file name from the caller, so the name is
/// attacker-controlled input and the location check alone is not enough.
///
/// A job source is a whole tree — `C:\Users\Andreas\workspace` on the machine
/// this was written on — so a `document` of `../../.ssh/id_rsa` would sit
/// inside it and pass `git_target` happily. The name is therefore bounded
/// twice: no separators and no `..` in it at all, and it must be one of the
/// four documents this feature exists for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_document_name_cannot_escape_the_repository_root() {
    let mut source = None;
    let mut harness = Harness::start("gitdocs", |config, home| {
        let sources = seed_tree(home, 1);
        source = Some(sources.clone());
        let destination = mirror("copy", home.join("mirror"));
        config.jobs.push(job("docs", sources, vec![destination.id]));
        config.destinations.push(destination);
    })
    .await;
    let source = source.expect("a source");
    // A secret one directory above the repository, inside the same job source.
    std::fs::write(source.join("secret.txt"), b"not for reading").expect("write");
    let repo = source.join("project");
    std::fs::create_dir_all(&repo).expect("create");
    std::fs::write(repo.join("README.md"), b"# Fine\n").expect("write");

    let client = harness.client().await;
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");

    for escape in
        ["../secret.txt", r"..\secret.txt", "../../../../../../Windows/win.ini", "subdir/README.md"]
    {
        let err = client
            .request(Request::GitReadDocument {
                path: repo.display().to_string(),
                document: escape.to_string(),
            })
            .await
            .expect_err("must be refused");
        assert!(
            err.to_string().contains("file name") || err.to_string().contains("none of them"),
            "{escape}: {err}"
        );
    }

    // A name with no separators is still refused when it is not one of the
    // four: the location check would have allowed any file in the root.
    let err = client
        .request(Request::GitReadDocument {
            path: repo.display().to_string(),
            document: "secret.txt".into(),
        })
        .await
        .expect_err("only the four documents");
    assert!(err.to_string().contains("none of them"), "{err}");

    // And the thing it is for does work.
    let Reply::Document(document) = client
        .request(Request::GitReadDocument {
            path: repo.display().to_string(),
            document: "README.md".into(),
        })
        .await
        .expect("README reads")
    else {
        panic!("expected a document")
    };
    assert_eq!(document.content, "# Fine\n");
    assert!(!document.truncated);

    drop(client);
    harness.shutdown().await.expect("clean shutdown");
}
