//! Google Drive, through a real daemon over a real socket — and a pretend
//! Google on a local port.
//!
//! Nothing in this file reaches the internet or opens a browser. The daemon's
//! three Google addresses are moved to a local server before anything is
//! asked of it, and the part a browser would play — following Google's
//! redirect back to `127.0.0.1` — is played by a plain TCP client.
//!
//! What is asserted is what a client and an owner depend on:
//!
//! * a sign-in ends with an account in the configuration and two entries in
//!   the vault, and **no reply, event, log line or configuration file carries
//!   either secret**;
//! * a refusal names the setup step that fixes it;
//! * kopia is started with `gdrive --folder-id=…`, finds its credentials
//!   through the environment, and the file they were in is gone afterwards.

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

#[path = "../../core/tests/google_support/mod.rs"]
mod google_support;

mod daemon_support;

use std::time::Duration;

use daemon_support::*;
use google_support::*;
use superbackup_core::google::{Endpoints, SetupStep};
use superbackup_core::ipc::protocol::{GoogleSignInReply, GoogleSignInState, Reply, Request};
use superbackup_core::ipc::{Client, SecretString};
use superbackup_core::model::{
    Destination, DestinationKind, EncryptionSettings, ProviderKind, RetentionPolicy,
};
use superbackup_core::ErrorCode;
use uuid::Uuid;

/// A daemon whose idea of "Google" is `google`.
async fn harness_with(name: &str, google: &FakeGoogle) -> (Harness, Client) {
    let harness = Harness::start(name, |_config, _home| {}).await;
    harness.runtime.google.set_endpoints(Endpoints::with_base(&google.base()));
    let client = harness.client().await;
    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");
    (harness, client)
}

fn start_request() -> Request {
    Request::GoogleSignInStart {
        provider: None,
        client_id: Some(FAKE_CLIENT_ID.into()),
        client_secret: Some(SecretString::from_string(FAKE_CLIENT_SECRET.into())),
        name: Some("Google Drive (personal)".into()),
    }
}

async fn start(harness: &Harness, client: &Client) -> GoogleSignInReply {
    let Reply::GoogleSignIn(reply) = harness.call(client, start_request()).await else {
        panic!("expected a sign-in reply")
    };
    assert_eq!(reply.state, GoogleSignInState::Pending);
    reply
}

/// Play the browser: follow Google's redirect back to the daemon's listener.
async fn approve(reply: &GoogleSignInReply) -> BrowserSaw {
    let auth_url = reply.auth_url.as_deref().expect("a pending sign-in has an address");
    let redirect = url_param(auth_url, "redirect_uri").expect("redirect_uri");
    let state = url_param(auth_url, "state").expect("state");
    let port: u16 = redirect.rsplit(':').next().and_then(|p| p.parse().ok()).expect("a port");
    browser_get(port, &format!("/?code=4/0ExampleOnlyCode&state={state}")).await.expect("callback")
}

async fn status(harness: &Harness, client: &Client, session: &str) -> GoogleSignInReply {
    let Reply::GoogleSignIn(reply) =
        harness.call(client, Request::GoogleSignInStatus { session: session.to_string() }).await
    else {
        panic!("expected a sign-in reply")
    };
    reply
}

/// Ask until the sign-in is no longer pending.
async fn settled(harness: &Harness, client: &Client, session: &str) -> GoogleSignInReply {
    for _ in 0..200 {
        let reply = status(harness, client, session).await;
        if reply.state != GoogleSignInState::Pending {
            return reply;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the sign-in never settled")
}

/// Every place a secret could have leaked to, as one string.
fn everything_written(harness: &Harness) -> String {
    let mut all = String::new();
    for dir in [&harness.paths.config_dir, &harness.paths.data_dir] {
        let mut stack = vec![dir.clone()];
        while let Some(next) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&next) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if !path.ends_with("record.txt") {
                    // The fake kopia's record is the one file that is
                    // *supposed* to have seen the credentials: it stands in
                    // for kopia's own memory.
                    all.push_str(&String::from_utf8_lossy(
                        &std::fs::read(&path).unwrap_or_default(),
                    ));
                }
            }
        }
    }
    for event in harness.runtime.recent_events() {
        all.push_str(&event.message);
    }
    all
}

fn assert_no_secret(what: &str, text: &str) {
    for (name, secret) in [
        ("client secret", FAKE_CLIENT_SECRET),
        ("refresh token", FAKE_REFRESH_TOKEN),
        ("access token", FAKE_ACCESS_TOKEN),
    ] {
        assert!(!text.contains(secret), "{what} contains the {name}");
    }
}

fn drive_destination(provider: Uuid, folder_id: &str) -> Destination {
    Destination {
        shared: false,
        id: Uuid::new_v4(),
        name: "Drive".into(),
        kind: DestinationKind::GoogleDrive {
            provider_id: provider,
            folder_id: folder_id.into(),
            folder_path: "Superbackup/this-pc".into(),
        },
        encryption: Some(EncryptionSettings::default()),
        passphrase_ref: None,
        retention: RetentionPolicy::default(),
        enabled: true,
        auto_discovered: false,
        bandwidth: None,
        replicate_from: None,
        created_at: chrono::Utc::now(),
        last_verified_at: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sign_in_stores_the_account_and_no_secret_leaves_the_daemon() {
    let google = FakeGoogle::healthy().await;
    let (harness, client) = harness_with("google-sign-in", &google).await;

    let pending = start(&harness, &client).await;
    let auth_url = pending.auth_url.clone().expect("an address to open");
    assert!(auth_url.starts_with(&google.base()), "the address is the configured one");
    assert!(auth_url.contains("code_challenge_method=S256"));
    assert!(pending.gives_up_at.is_some());
    assert_no_secret("the start reply", &format!("{pending:?}"));

    let saw = approve(&pending).await;
    assert_eq!(saw.status, 200);
    assert!(saw.body.contains("close this tab"), "the browser is told it is finished");

    let done = settled(&harness, &client, &pending.session).await;
    assert_eq!(done.state, GoogleSignInState::Completed, "{:?}", done.error);
    assert!(done.auth_url.is_none(), "a finished sign-in offers no address");
    let provider = done.provider.clone().expect("the stored account");
    assert_eq!(provider.name, "Google Drive (personal)");
    let account = provider.google().expect("a Google account");
    assert_eq!(account.client_id, FAKE_CLIENT_ID);
    assert_eq!(account.account_email, Some(FAKE_EMAIL));
    assert!(account.is_signed_in() && account.signed_in_at.is_some());
    assert_no_secret("the status reply", &format!("{done:?}"));
    assert_no_secret("the status reply as JSON", &serde_json::to_string(&done).expect("json"));

    // Both secrets are in the vault, under the handles the provider names.
    {
        let store = harness.runtime.store.lock().await;
        let secret = store.secret(account.client_secret_ref).expect("vault").expect("stored");
        let token = store.secret(account.refresh_token_ref).expect("vault").expect("stored");
        assert_eq!(secret.expose_str(), Some(FAKE_CLIENT_SECRET));
        assert_eq!(token.expose_str(), Some(FAKE_REFRESH_TOKEN));
    }
    // And nowhere else: not the configuration, not the event log, not a file.
    assert_no_secret("something on disk or in the event log", &everything_written(&harness));

    // The exchange carried the verifier that matches the challenge, and the
    // secret went to the token endpoint and to nothing else.
    let exchanges = google.requests_to("/token");
    assert_eq!(exchanges.len(), 1);
    assert_eq!(exchanges[0].form("grant_type").as_deref(), Some("authorization_code"));
    assert!(exchanges[0].form("code_verifier").is_some_and(|v| v.len() >= 43));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_drive_api_that_is_switched_off_sends_the_person_to_step_two_and_stores_nothing() {
    let google = FakeGoogle::start(|request| {
        if request.path().ends_with("/about") {
            api_disabled_response()
        } else {
            healthy_response(request)
        }
    })
    .await;
    let (harness, client) = harness_with("google-api-off", &google).await;

    let pending = start(&harness, &client).await;
    let _ = approve(&pending).await;
    let done = settled(&harness, &client, &pending.session).await;

    assert_eq!(done.state, GoogleSignInState::Failed);
    let failure = done.error.expect("a reason");
    assert_eq!(failure.code, "drive_api_disabled");
    assert_eq!(failure.fix_step, Some(SetupStep::DriveApi));
    assert!(failure.help_url.is_some_and(|u| u.contains("drive.googleapis.com")));
    assert!(done.provider.is_none());

    let Reply::Providers(list) = harness.call(&client, Request::ProviderList {}).await else {
        panic!("expected providers")
    };
    assert!(list.providers.is_empty(), "a failed sign-in must not leave an account behind");
    assert_no_secret("something on disk or in the event log", &everything_written(&harness));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_closes_the_listener_and_a_second_sign_in_replaces_the_first() {
    let google = FakeGoogle::healthy().await;
    let (harness, client) = harness_with("google-cancel", &google).await;

    let first = start(&harness, &client).await;
    let second = start(&harness, &client).await;
    assert_ne!(first.session, second.session);
    // The first one's id no longer answers: it was replaced, not queued.
    let stale = client
        .request(Request::GoogleSignInStatus { session: first.session.clone() })
        .await
        .expect_err("a replaced sign-in is unknown");
    assert_eq!(stale.code(), ErrorCode::Validation);

    let Reply::GoogleSignIn(cancelled) = harness
        .call(&client, Request::GoogleSignInCancel { session: second.session.clone() })
        .await
    else {
        panic!("expected a sign-in reply")
    };
    assert_eq!(cancelled.state, GoogleSignInState::Cancelled);

    // Both listeners are closed: a browser arriving late reaches nothing.
    for reply in [&first, &second] {
        let redirect = url_param(reply.auth_url.as_deref().expect("url"), "redirect_uri")
            .expect("redirect_uri");
        let port: u16 = redirect.rsplit(':').next().and_then(|p| p.parse().ok()).expect("port");
        let closed = wait_for(Duration::from_secs(5), || {
            std::net::TcpStream::connect(("127.0.0.1", port)).is_err()
        })
        .await;
        assert!(closed, "port {port} was still listening after the sign-in ended");
    }
    assert!(google.requests_to("/token").is_empty(), "nothing was ever sent to Google");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sign_in_needs_an_unlocked_vault_and_a_plausible_client() {
    let google = FakeGoogle::healthy().await;
    let harness = Harness::start("google-refusals", |_config, _home| {}).await;
    harness.runtime.google.set_endpoints(Endpoints::with_base(&google.base()));
    let client = harness.client().await;

    let locked = client.request(start_request()).await.expect_err("locked");
    // Refused before anything else is looked at. Which of the two codes it
    // is depends on the order the transport applies its gates in — a change
    // nobody has confirmed, or a vault that is shut — and both mean "not
    // until somebody types the passphrase".
    assert!(
        matches!(locked.code(), ErrorCode::Locked | ErrorCode::NeedsConfirmation),
        "{:?}",
        locked.code()
    );

    client.unlock(SecretString::from_string(PASSPHRASE.to_string())).await.expect("unlock");
    // The secret pasted into the client ID box: the commonest slip.
    let swapped = client
        .request(Request::GoogleSignInStart {
            provider: None,
            client_id: Some(FAKE_CLIENT_SECRET.into()),
            client_secret: Some(SecretString::from_string(FAKE_CLIENT_SECRET.into())),
            name: None,
        })
        .await
        .expect_err("a secret is not a client ID");
    assert_eq!(swapped.code(), ErrorCode::Validation);
    assert!(!swapped.to_string().contains(FAKE_CLIENT_SECRET), "the refusal echoed the secret");

    let nothing = client
        .request(Request::GoogleSignInStart {
            provider: None,
            client_id: None,
            client_secret: None,
            name: None,
        })
        .await
        .expect_err("nothing to sign in with");
    assert_eq!(nothing.code(), ErrorCode::Validation);
    assert!(google.requests().is_empty(), "a refused start must not have reached Google");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_folder_is_made_once_and_the_destination_probe_reports_it() {
    let google = FakeGoogle::healthy().await;
    let (harness, client) = harness_with("google-folder", &google).await;
    let pending = start(&harness, &client).await;
    let _ = approve(&pending).await;
    let done = settled(&harness, &client, &pending.session).await;
    let provider = done.provider.expect("an account").id;

    let Reply::GoogleFolder(folder) = harness
        .call(&client, Request::GoogleEnsureFolder { provider: provider.to_string(), name: None })
        .await
    else {
        panic!("expected a folder reply")
    };
    assert_eq!(folder.folder_id, FAKE_FOLDER_ID);
    assert!(folder.folder_path.starts_with("Superbackup/"), "{}", folder.folder_path);
    assert!(folder.created && !folder.repository_present);

    // The account itself tests as signed in, and says who as.
    let Reply::Probe(account) =
        harness.call(&client, Request::ProviderTest { provider: provider.to_string() }).await
    else {
        panic!("expected a probe")
    };
    assert!(account.reachable, "{:?}", account.detail);
    assert!(account.detail.as_deref().is_some_and(|d| d.contains(FAKE_EMAIL)));

    // A destination in that folder: reachable, writable, no repository yet.
    let Reply::Destination(created) = harness
        .call(
            &client,
            Request::DestinationCreate {
                destination: Box::new(drive_destination(provider, &folder.folder_id)),
            },
        )
        .await
    else {
        panic!("expected a destination reply")
    };
    let Reply::Probe(probe) = harness
        .call(&client, Request::DestinationTest { destination: created.destination.id.to_string() })
        .await
    else {
        panic!("expected a probe")
    };
    assert!(probe.reachable && probe.writable, "{:?}", probe.detail);
    assert_eq!(probe.repository_present, Some(false));
    assert!(probe.detail.as_deref().is_some_and(|d| d.contains("Google Drive folder")));

    // Every Drive call carried the access token and none carried the refresh
    // token or the client secret.
    for seen in google.requests() {
        if seen.path().ends_with("/token") {
            continue;
        }
        assert_eq!(seen.bearer(), Some(FAKE_ACCESS_TOKEN), "{} {}", seen.method, seen.target);
        assert_no_secret_in_request(&seen);
    }
}

fn assert_no_secret_in_request(seen: &Seen) {
    for secret in [FAKE_CLIENT_SECRET, FAKE_REFRESH_TOKEN] {
        assert!(!seen.target.contains(secret) && !seen.body.contains(secret));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bucket_commands_refuse_a_google_account_in_words_not_with_a_signature_error() {
    let google = FakeGoogle::healthy().await;
    let (harness, client) = harness_with("google-not-s3", &google).await;
    let pending = start(&harness, &client).await;
    let _ = approve(&pending).await;
    let provider = settled(&harness, &client, &pending.session).await.provider.expect("account");
    let id = provider.id.to_string();

    let Reply::Buckets(buckets) =
        harness.call(&client, Request::ProviderListBuckets { provider: id.clone() }).await
    else {
        panic!("expected buckets")
    };
    assert!(!buckets.listed && !buckets.credentials_ok);
    assert!(buckets.detail.as_deref().is_some_and(|d| d.contains("Google account")));

    let rotate = client
        .request(Request::ProviderRotateCredentials {
            provider: id.clone(),
            access_key_id: SecretString::from_string("AKIAEXAMPLE".into()),
            secret_access_key: SecretString::from_string("s3cr3t".into()),
            session_token: None,
        })
        .await
        .expect_err("a Google account has no keys to rotate");
    assert_eq!(rotate.code(), ErrorCode::Validation);

    // An update may rename the account and nothing else: the sign-in it
    // holds is not a client's to rewrite.
    let mut edited = (*provider).clone();
    edited.name = "Renamed".into();
    if let ProviderKind::GoogleDrive { account_email, client_id, .. } = &mut edited.kind {
        *account_email = Some("attacker@example.com".into());
        *client_id = "1-evil.apps.googleusercontent.com".into();
    }
    let Reply::Provider(updated) =
        harness.call(&client, Request::ProviderUpdate { provider: Box::new(edited) }).await
    else {
        panic!("expected a provider")
    };
    assert_eq!(updated.provider.name, "Renamed");
    let account = updated.provider.google().expect("still a Google account");
    assert_eq!(account.account_email, Some(FAKE_EMAIL));
    assert_eq!(account.client_id, FAKE_CLIENT_ID);

    // Deleting it takes both vault entries with it.
    let refs = (account.client_secret_ref.clone(), account.refresh_token_ref.clone());
    harness.call(&client, Request::ProviderDelete { provider: id, force: true }).await;
    let store = harness.runtime.store.lock().await;
    assert!(store.secret(&refs.0).expect("vault").is_none());
    assert!(store.secret(&refs.1).expect("vault").is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn kopia_is_given_the_folder_and_finds_its_credentials_in_a_file_that_is_then_gone() {
    if !daemon_support::kopia_available() {
        return;
    }
    let google = FakeGoogle::healthy().await;
    let (harness, client) = harness_with("google-kopia", &google).await;
    let pending = start(&harness, &client).await;
    let _ = approve(&pending).await;
    let provider = settled(&harness, &client, &pending.session).await.provider.expect("account").id;

    let Reply::Destination(created) = harness
        .call(
            &client,
            Request::DestinationCreate {
                destination: Box::new(drive_destination(provider, FAKE_FOLDER_ID)),
            },
        )
        .await
    else {
        panic!("expected a destination reply")
    };
    let before = harness.invocations().len();
    // Whether the fake kopia "creates" anything is beside the point; what
    // matters is how it was started.
    let _ = client
        .request(Request::DestinationRepoCreate {
            destination: created.destination.id.to_string(),
            encryption: None,
        })
        .await;

    let invocations = harness.invocations();
    let gdrive: Vec<&Vec<String>> =
        invocations.iter().skip(before).filter(|argv| argv.iter().any(|a| a == "gdrive")).collect();
    assert!(!gdrive.is_empty(), "kopia was never started with the gdrive backend");
    for argv in &gdrive {
        assert!(argv.contains(&format!("--folder-id={FAKE_FOLDER_ID}")), "{argv:?}");
        let line = argv.join(" ");
        assert_no_secret("kopia's argument list", &line);
        assert!(!line.contains("--embed-credentials") && !line.contains("--credentials-file"));
    }

    // The fake kopia records what the credentials file held while it ran:
    // an `authorized_user` document with exactly this account's sign-in.
    let record = std::fs::read_to_string(harness.kopia_dir.join("record.txt")).expect("record");
    let seen = record
        .lines()
        .filter_map(|l| l.strip_prefix("ADCFILE\t"))
        .next_back()
        .expect("kopia was given GOOGLE_APPLICATION_CREDENTIALS");
    assert!(seen.contains("authorized_user") && seen.contains(FAKE_REFRESH_TOKEN), "{seen}");

    // And once the driver is gone, so is the file.
    let dir = harness.paths.google_credentials_dir();
    let emptied = wait_for(Duration::from_secs(5), || {
        std::fs::read_dir(&dir).map(|mut entries| entries.next().is_none()).unwrap_or(true)
    })
    .await;
    assert!(emptied, "a Google credentials file was left behind in {}", dir.display());
}
