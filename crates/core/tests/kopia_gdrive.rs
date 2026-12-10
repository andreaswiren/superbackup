//! The kopia driver, pointed at Google Drive, against the stand-in kopia.
//!
//! A Google Drive destination is the one kind whose credentials kopia will
//! only read from a *file*. Everything asserted here follows from that: the
//! file is named in the child's environment and nowhere on its command line,
//! it holds a user's sign-in and not one field more, it exists while a kopia
//! process that needs it is running, and it is gone afterwards.
//!
//! The stand-in kopia (see `kopia_support`) records, for each launch, its
//! argv, its environment, and what the credentials file contained *at that
//! moment* — which is what lets "the file existed exactly as long as it was
//! needed" be a recorded fact rather than an inference.

mod kopia_support;

use std::path::Path;

use kopia_support::{Invocation, Scenario};
use superbackup_core::google::GoogleCredentials;
use superbackup_core::kopia::*;
use superbackup_core::model::*;
use superbackup_core::secret::Secret;

// Every value here is invented. They have the shape of Google's.
const PASSPHRASE: &str = "correct-horse-battery-staple-42";
const CLIENT_ID: &str = "482913057746-k3f0q9d2m7v1x8b5.apps.googleusercontent.com";
const CLIENT_SECRET: &str = "GOCSPX-ExampleOnlyNotReal_0123456789";
const REFRESH_TOKEN: &str = "1//0gExampleOnlyNotARealRefreshToken-0123456789";
const OTHER_REFRESH_TOKEN: &str = "1//0hAnotherAccountExampleOnly-9876543210zyxwv";
const FOLDER_ID: &str = "1FolderIdExampleOnly_0123456789";
const OTHER_FOLDER_ID: &str = "1OffsiteFolderExampleOnly_987654";
const ACCESS_KEY: &str = "AKIAFAKEACCESSKEY01";
const SECRET_KEY: &str = "s3cr3t/Sup3r+Secret/AccessKey0123456789";

fn google_provider(name: &str) -> StorageProvider {
    let id = uuid::Uuid::new_v4();
    let (client_secret_ref, refresh_token_ref) = ProviderKind::google_secret_refs(&id);
    StorageProvider {
        id,
        name: name.into(),
        kind: ProviderKind::GoogleDrive {
            client_id: CLIENT_ID.into(),
            client_secret_ref,
            refresh_token_ref,
            account_email: Some("someone@example.com".into()),
            account_name: None,
            signed_in_at: Some(chrono::Utc::now()),
            sign_in_expires_at: None,
        },
        notes: String::new(),
        created_at: chrono::Utc::now(),
        last_verified_at: None,
    }
}

fn destination(name: &str, kind: DestinationKind) -> Destination {
    Destination {
        shared: false,
        id: uuid::Uuid::new_v4(),
        name: name.into(),
        kind,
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

fn drive_destination(provider: &StorageProvider, folder_id: &str) -> Destination {
    destination(
        "Google Drive",
        DestinationKind::GoogleDrive {
            provider_id: provider.id,
            folder_id: folder_id.into(),
            folder_path: "Superbackup/this-pc".into(),
        },
    )
}

fn credentials(refresh_token: &str) -> GoogleCredentials {
    GoogleCredentials {
        client_id: CLIENT_ID.into(),
        client_secret: Secret::from_str(CLIENT_SECRET),
        refresh_token: Secret::from_str(refresh_token),
    }
}

fn drive_secrets() -> DestinationSecrets {
    DestinationSecrets::with_passphrase(Secret::from_str(PASSPHRASE))
        .with_google(credentials(REFRESH_TOKEN))
}

fn drive_driver(s: &Scenario) -> (KopiaDriver, StorageProvider) {
    let provider = google_provider("Google Drive (personal)");
    let dest = drive_destination(&provider, FOLDER_ID);
    let driver = KopiaDriver::new(s.binary(), &s.paths(), &dest, Some(&provider), drive_secrets())
        .expect("a driver");
    (driver, provider)
}

/// No secret on the command line, in any spelling.
fn assert_argv_is_clean(inv: &Invocation) {
    let line = inv.joined();
    for secret in [PASSPHRASE, CLIENT_SECRET, REFRESH_TOKEN, OTHER_REFRESH_TOKEN, SECRET_KEY] {
        assert!(!line.contains(secret), "a secret reached the command line: {line}");
    }
    // The two flags that would put a credential somewhere it does not belong.
    assert!(!inv.has_flag("--credentials-file"), "that flag is for service accounts: {line}");
    assert!(!inv.has_flag("--embed-credentials"), "never embedded in kopia's config: {line}");
    assert_ne!(inv.bool_flag("--embed-credentials"), Some(true));
}

/// The credentials file as the stand-in kopia saw it.
fn credentials_seen(inv: &Invocation) -> serde_json::Value {
    let text = inv.google_credentials.as_deref().expect("the variable was set");
    assert_ne!(text, "<missing>", "kopia was pointed at a file that was not there");
    serde_json::from_str(text).expect("the credentials file is JSON")
}

#[tokio::test]
async fn creating_a_drive_repository_names_the_folder_and_hands_over_the_sign_in_by_file() {
    let _ = fake_or_skip!();
    let s = Scenario::new("gdrive-create");
    let (driver, _provider) = drive_driver(&s);

    driver.create_repository(&RunContext::new()).await.expect("the stand-in exits 0");

    let inv = s.only();
    assert_eq!(inv.words(), vec!["repository", "create", "gdrive"]);
    assert_eq!(inv.flag_value("--folder-id").as_deref(), Some(FOLDER_ID));
    assert_argv_is_clean(&inv);

    // The sign-in arrived the only way kopia accepts one: a path in the
    // environment, to a file holding a *user's* credentials.
    let path = inv.env.get("GOOGLE_APPLICATION_CREDENTIALS").expect("the variable is set");
    assert_eq!(Some(Path::new(path)), driver.google_credentials_file());
    assert!(
        Path::new(path).starts_with(s.paths().google_credentials_dir()),
        "{path} is outside superbackup's own private directory"
    );
    let seen = credentials_seen(&inv);
    assert_eq!(seen["type"], "authorized_user");
    assert_eq!(seen["client_id"], CLIENT_ID);
    assert_eq!(seen["client_secret"], CLIENT_SECRET);
    assert_eq!(seen["refresh_token"], REFRESH_TOKEN);
    assert_eq!(seen.as_object().map(|o| o.len()), Some(4), "and nothing else: {seen}");

    // The passphrase still travels the way it always has.
    assert_eq!(inv.env.get("KOPIA_PASSWORD").map(String::as_str), Some(PASSPHRASE));
    // And nothing S3-shaped came along.
    assert!(!inv.env_names.contains("AWS_ACCESS_KEY_ID"));
}

#[tokio::test]
async fn every_later_command_reaches_the_same_repository_through_the_same_file() {
    let _ = fake_or_skip!();
    let s = Scenario::new("gdrive-lifecycle");
    let (driver, _provider) = drive_driver(&s);
    let ctx = RunContext::new();

    driver.connect_repository(&ctx).await.expect("connect");
    // The stand-in prints nothing, so these fail to *parse* — after having
    // been launched, which is the part under test.
    let _ = driver.repository_status(&ctx).await;
    let _ = driver.blob_stats(&ctx).await;
    let _ = driver.validate_provider(&ctx).await;
    driver.disconnect_repository(&ctx).await.expect("disconnect");

    let record = s.record();
    assert_eq!(record.len(), 5, "{record:#?}");
    assert_eq!(record[0].words(), vec!["repository", "connect", "gdrive"]);
    assert_eq!(record[0].flag_value("--folder-id").as_deref(), Some(FOLDER_ID));
    let expected = driver.google_credentials_file().expect("a file").display().to_string();
    for inv in &record {
        assert_argv_is_clean(inv);
        assert_eq!(
            inv.env.get("GOOGLE_APPLICATION_CREDENTIALS"),
            Some(&expected),
            "{} ran without the sign-in",
            inv.joined()
        );
        assert_eq!(credentials_seen(inv)["refresh_token"], REFRESH_TOKEN);
    }
}

#[tokio::test]
async fn the_credentials_file_is_gone_when_the_last_copy_of_the_driver_is() {
    let _ = fake_or_skip!();
    let s = Scenario::new("gdrive-drop");
    let (driver, _provider) = drive_driver(&s);
    let file = driver.google_credentials_file().expect("a file").to_path_buf();
    assert!(file.is_file());

    // A driver is cloned into the tasks that use it.
    let clone = driver.clone();
    drop(driver);
    assert!(file.is_file(), "a clone still needs it");
    clone.connect_repository(&RunContext::new()).await.expect("connect");
    drop(clone);
    assert!(!file.exists(), "the sign-in was left on disk after the last driver went away");

    // And nothing else is left in the directory either.
    let leftovers: Vec<_> = std::fs::read_dir(s.paths().google_credentials_dir())
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn the_credentials_file_is_readable_by_its_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let _ = fake_or_skip!();
    let s = Scenario::new("gdrive-mode");
    let (driver, _provider) = drive_driver(&s);
    let file = driver.google_credentials_file().expect("a file");
    let mode = std::fs::metadata(file).expect("metadata").permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "{mode:o}");
}

#[test]
fn a_drive_destination_without_a_sign_in_gets_no_driver_at_all() {
    let s = Scenario::new("gdrive-nosecret");
    let provider = google_provider("Google Drive (personal)");
    let dest = drive_destination(&provider, FOLDER_ID);
    // The passphrase is there; the Google sign-in is not.
    let secrets = DestinationSecrets::with_passphrase(Secret::from_str(PASSPHRASE));
    let error = KopiaDriver::new(s.binary(), &s.paths(), &dest, Some(&provider), secrets)
        .expect_err("kopia would otherwise go looking for somebody else's credentials");
    assert_eq!(error.failure, KopiaFailure::GoogleSignInExpired);
    assert!(error.message.contains("sign in to the Google account again"), "{}", error.message);
}

#[test]
fn a_drive_destination_whose_account_was_deleted_is_reported_not_panicked_on() {
    let s = Scenario::new("gdrive-noprovider");
    let provider = google_provider("gone");
    let dest = drive_destination(&provider, FOLDER_ID);
    let error = KopiaDriver::new(s.binary(), &s.paths(), &dest, None, drive_secrets())
        .expect_err("no account to sign in with");
    assert_eq!(error.failure, KopiaFailure::Unusable);
    assert!(error.message.contains("no longer exists"), "{}", error.message);
    // And no file was written for a driver that was never built.
    assert!(std::fs::read_dir(s.paths().google_credentials_dir())
        .map(|mut d| d.next().is_none())
        .unwrap_or(true));
}

#[tokio::test]
async fn a_folder_id_that_is_not_one_never_reaches_a_command_line() {
    let _ = fake_or_skip!();
    let s = Scenario::new("gdrive-badid");
    let provider = google_provider("Google Drive (personal)");
    for bad in ["", "   ", "abc def", "id\";rm", "a/b", "id --embed-credentials"] {
        let dest = drive_destination(&provider, bad);
        let driver =
            KopiaDriver::new(s.binary(), &s.paths(), &dest, Some(&provider), drive_secrets())
                .expect("the driver itself builds");
        let error = driver
            .connect_repository(&RunContext::new())
            .await
            .expect_err("there is no folder to connect to");
        assert_eq!(error.failure, KopiaFailure::Unusable, "{bad:?}");
    }
    assert!(s.record().is_empty(), "kopia was launched with a folder id that is not one");

    // An id may legitimately begin with a dash. It is passed as the value of
    // its flag, joined by `=`, so it cannot be read as a flag of its own.
    let dest = drive_destination(&provider, "-AbC_123");
    let driver = KopiaDriver::new(s.binary(), &s.paths(), &dest, Some(&provider), drive_secrets())
        .expect("a driver");
    driver.connect_repository(&RunContext::new()).await.expect("connect");
    let inv = s.only();
    assert!(inv.args.iter().any(|a| a == "--folder-id=-AbC_123"), "{}", inv.joined());
    assert_argv_is_clean(&inv);
}

#[tokio::test]
async fn a_destination_that_is_not_in_drive_is_never_given_google_credentials() {
    let _ = fake_or_skip!();
    let s = Scenario::new("gdrive-notdrive");
    let dest =
        destination("Local disk", DestinationKind::LocalRepository { path: s.root.join("repo") });
    // Handed a Google sign-in it has no use for.
    let driver =
        KopiaDriver::new(s.binary(), &s.paths(), &dest, None, drive_secrets()).expect("a driver");
    assert!(driver.google_credentials_file().is_none());
    driver.connect_repository(&RunContext::new()).await.expect("connect");
    let inv = s.only();
    assert!(!inv.env_names.contains("GOOGLE_APPLICATION_CREDENTIALS"));
    assert!(inv.google_credentials.is_none());
}

#[tokio::test]
async fn copying_to_drive_signs_in_as_the_target_for_exactly_that_one_command() {
    let _ = fake_or_skip!();
    let s = Scenario::new("gdrive-syncto");
    let source =
        destination("Local disk", DestinationKind::LocalRepository { path: s.root.join("repo") });
    let driver = KopiaDriver::new(
        s.binary(),
        &s.paths(),
        &source,
        None,
        DestinationSecrets::with_passphrase(Secret::from_str(PASSPHRASE)),
    )
    .expect("the source driver");

    let provider = google_provider("Google Drive (personal)");
    let mut offsite = drive_destination(&provider, OTHER_FOLDER_ID);
    offsite.replicate_from = Some(source.id);
    offsite.encryption = None;
    let target = SyncTarget::new(
        &offsite,
        Some(&provider),
        DestinationSecrets::default().with_google(credentials(REFRESH_TOKEN)),
    )
    .expect("a sync target");

    driver
        .sync_to(&target, &SyncOptions::default(), &RunContext::new())
        .await
        .expect("sync-to succeeds");

    let inv = s.only();
    assert_eq!(inv.words(), vec!["repository", "sync-to", "gdrive"]);
    assert_eq!(inv.flag_value("--folder-id").as_deref(), Some(OTHER_FOLDER_ID));
    assert_argv_is_clean(&inv);
    assert_eq!(credentials_seen(&inv)["refresh_token"], REFRESH_TOKEN);

    // The file was the target's, for the length of that command, and is gone.
    let path = inv.env.get("GOOGLE_APPLICATION_CREDENTIALS").expect("the variable is set");
    assert!(!Path::new(path).exists(), "the target's sign-in outlived the copy: {path}");
}

#[tokio::test]
async fn copying_from_drive_to_a_bucket_keeps_the_source_signed_in() {
    let _ = fake_or_skip!();
    let s = Scenario::new("gdrive-syncfrom");
    let (driver, _provider) = drive_driver(&s);

    let bucket_provider_id = uuid::Uuid::new_v4();
    let bucket_provider = StorageProvider {
        id: bucket_provider_id,
        name: "StorJ".into(),
        kind: ProviderKind::S3 {
            endpoint: "https://gateway.storjshare.io".into(),
            region: "eu-1".into(),
            credentials: S3Credentials::for_provider(&bucket_provider_id),
            tls: true,
            path_style: false,
            flavour: S3Flavour::Storj,
            admin_url: None,
        },
        notes: String::new(),
        created_at: chrono::Utc::now(),
        last_verified_at: None,
    };
    let mut offsite = destination(
        "StorJ offsite",
        DestinationKind::S3 {
            provider_id: bucket_provider.id,
            bucket: "offsite".into(),
            prefix: normalise_prefix("superbackup/this-pc"),
            credential_override: None,
        },
    );
    offsite.replicate_from = Some(*driver.destination_id());
    offsite.encryption = None;
    let target = SyncTarget::new(
        &offsite,
        Some(&bucket_provider),
        DestinationSecrets::default()
            .with_s3(Secret::from_str(ACCESS_KEY), Secret::from_str(SECRET_KEY)),
    )
    .expect("a sync target");

    driver
        .sync_to(&target, &SyncOptions::default(), &RunContext::new())
        .await
        .expect("sync-to succeeds");

    let inv = s.only();
    assert_eq!(inv.words(), vec!["repository", "sync-to", "s3"]);
    assert_argv_is_clean(&inv);
    // kopia opens the *source* from its config file, which holds a folder id
    // and no credentials — so the source's sign-in has to still be there.
    assert_eq!(credentials_seen(&inv)["refresh_token"], REFRESH_TOKEN);
    assert_eq!(inv.env.get("AWS_ACCESS_KEY_ID").map(String::as_str), Some(ACCESS_KEY));
}

#[tokio::test]
async fn drive_to_drive_works_inside_one_account_and_is_refused_across_two() {
    let _ = fake_or_skip!();
    let s = Scenario::new("gdrive-sync-both");
    let (driver, provider) = drive_driver(&s);

    // Same Google account, another folder: fine.
    let mut same = drive_destination(&provider, OTHER_FOLDER_ID);
    same.replicate_from = Some(*driver.destination_id());
    let target = SyncTarget::new(
        &same,
        Some(&provider),
        DestinationSecrets::default().with_google(credentials(REFRESH_TOKEN)),
    )
    .expect("a sync target");
    driver
        .sync_to(&target, &SyncOptions::default(), &RunContext::new())
        .await
        .expect("one account can copy between its own folders");
    assert_eq!(s.only().flag_value("--folder-id").as_deref(), Some(OTHER_FOLDER_ID));

    // A second Google account: kopia has one variable for two sign-ins.
    let other_account = google_provider("Google Drive (work)");
    let mut across = drive_destination(&other_account, OTHER_FOLDER_ID);
    across.replicate_from = Some(*driver.destination_id());
    let target = SyncTarget::new(
        &across,
        Some(&other_account),
        DestinationSecrets::default().with_google(credentials(OTHER_REFRESH_TOKEN)),
    )
    .expect("the target itself is well formed");
    let error = driver
        .sync_to(&target, &SyncOptions::default(), &RunContext::new())
        .await
        .expect_err("two accounts through one variable cannot work");
    assert_eq!(error.failure, KopiaFailure::Unusable);
    assert!(error.message.contains("two different Google accounts"), "{}", error.message);
    assert_eq!(s.record().len(), 1, "the refused copy must not have launched kopia");
}

#[tokio::test]
async fn copying_to_drive_without_a_sign_in_is_refused_before_kopia_starts() {
    let _ = fake_or_skip!();
    let s = Scenario::new("gdrive-sync-nosecret");
    let source =
        destination("Local disk", DestinationKind::LocalRepository { path: s.root.join("repo") });
    let driver = KopiaDriver::new(
        s.binary(),
        &s.paths(),
        &source,
        None,
        DestinationSecrets::with_passphrase(Secret::from_str(PASSPHRASE)),
    )
    .expect("the source driver");
    let provider = google_provider("Google Drive (personal)");
    let offsite = drive_destination(&provider, OTHER_FOLDER_ID);
    let target = SyncTarget::new(&offsite, Some(&provider), DestinationSecrets::default())
        .expect("a sync target");
    let error = driver
        .sync_to(&target, &SyncOptions::default(), &RunContext::new())
        .await
        .expect_err("nothing to sign in with");
    assert_eq!(error.failure, KopiaFailure::GoogleSignInExpired);
    assert!(s.record().is_empty());
}

#[tokio::test]
async fn googles_refusals_come_back_from_kopia_as_something_to_do() {
    let _ = fake_or_skip!();
    let s = Scenario::new("gdrive-errors");
    let (driver, _provider) = drive_driver(&s);

    // Verbatim from kopia 0.23.1 with a client ID Google does not know.
    s.script(&[
        ("mode", "fail"),
        (
            "stderr",
            "can't connect to storage: unable to list from the folder: List in ListBlobs(kopia-gdrive-storage-initializing-1): unexpected Google Drive error: Get \"https://www.googleapis.com/drive/v3/files?alt=json\": oauth2: \"invalid_client\" \"The OAuth client was not found.\"",
        ),
    ]);
    let error = driver.connect_repository(&RunContext::new()).await.expect_err("refused");
    assert_eq!(error.failure, KopiaFailure::GoogleClientRejected);

    s.script(&[
        ("mode", "fail"),
        (
            "stderr",
            "unable to list: oauth2: \"invalid_grant\" \"Token has been expired or revoked.\"",
        ),
    ]);
    let error = driver.connect_repository(&RunContext::new()).await.expect_err("refused");
    assert_eq!(error.failure, KopiaFailure::GoogleSignInExpired);
    assert!(error.hint.unwrap_or_default().contains("Sign in again"));
    assert!(!error.is_transient());

    // An empty folder is still simply "nothing here yet".
    s.script(&[("mode", "fail"), ("stderr", "repository not initialized in the provided storage")]);
    let test = driver.test_connection(&RunContext::new()).await.expect("reachable");
    assert!(!test.has_repository());
}
