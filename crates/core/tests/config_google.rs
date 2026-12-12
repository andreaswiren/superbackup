//! Google Drive in the configuration: that it loads, saves, validates, and
//! that an older document still opens.
//!
//! The two new kinds are *variants*, added without a schema bump. These tests
//! are what that decision rests on: a document written before they existed
//! loads unchanged, a document with them round-trips, and every way the two
//! halves — the account and the destination that signs in with it — can come
//! apart is reported as a sentence rather than discovered as a panic.

use std::path::PathBuf;

use superbackup_core::config::{plan_gc, validate, ConfigStore, Store, ValidationReport};
use superbackup_core::crypto::{KdfParams, Vault};
use superbackup_core::model::*;
use superbackup_core::paths::Paths;
use superbackup_core::secret::Secret;
use uuid::Uuid;

const CLIENT_ID: &str = "482913057746-k3f0q9d2m7v1x8b5.apps.googleusercontent.com";
const FOLDER_ID: &str = "1FolderIdExampleOnly_0123456789";

struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Home {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir()
            .join(format!("sb-cfg-google-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        Home(dir)
    }
    fn paths(&self) -> Paths {
        Paths::rooted_at(&self.0, false)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn abs(tail: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!(r"C:\{}", tail.replace('/', "\\")))
    } else {
        PathBuf::from(format!("/{tail}"))
    }
}

fn google_provider(name: &str) -> StorageProvider {
    let id = Uuid::new_v4();
    let (client_secret_ref, refresh_token_ref) = ProviderKind::google_secret_refs(&id);
    StorageProvider {
        id,
        name: name.into(),
        kind: ProviderKind::GoogleDrive {
            client_id: CLIENT_ID.into(),
            client_secret_ref,
            refresh_token_ref,
            account_email: Some("someone@example.com".into()),
            account_name: Some("Some One".into()),
            signed_in_at: Some(chrono::Utc::now()),
            sign_in_expires_at: None,
        },
        notes: String::new(),
        created_at: chrono::Utc::now(),
        last_verified_at: None,
    }
}

fn s3_provider(name: &str) -> StorageProvider {
    let id = Uuid::new_v4();
    StorageProvider {
        id,
        name: name.into(),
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
        created_at: chrono::Utc::now(),
        last_verified_at: None,
    }
}

fn destination(name: &str, kind: DestinationKind) -> Destination {
    let id = Uuid::new_v4();
    Destination {
        shared: false,
        id,
        name: name.into(),
        kind,
        encryption: Some(EncryptionSettings::default()),
        passphrase_ref: Some(SecretRef(format!("repo.passphrase:{id}"))),
        retention: RetentionPolicy::default(),
        enabled: true,
        auto_discovered: false,
        bandwidth: None,
        replicate_from: None,
        created_at: chrono::Utc::now(),
        last_verified_at: None,
    }
}

fn drive_destination(name: &str, provider_id: Uuid, folder_id: &str) -> Destination {
    destination(
        name,
        DestinationKind::GoogleDrive {
            provider_id,
            folder_id: folder_id.into(),
            folder_path: "Superbackup/pc-1".into(),
        },
    )
}

fn job(destinations: Vec<Uuid>) -> Job {
    Job {
        content: JobContent::Files,
        containers: None,
        wsl: None,
        id: Uuid::new_v4(),
        name: "dev-code".into(),
        project_id: None,
        description: String::new(),
        sources: vec![Source::new(abs("code"))],
        destination_ids: destinations,
        schedule: Schedule::Daily { times: vec![TimeOfDay { hour: 2, minute: 30 }] },
        exclusions: ExclusionSet::developer_defaults(),
        retry: Default::default(),
        bandwidth: None,
        retention: None,
        enabled: true,
        timeout_minutes: None,
        hooks: JobHooks::default(),
        continue_on_destination_error: true,
        created_at: chrono::Utc::now(),
        tags: Vec::new(),
    }
}

/// One Google account, one Drive destination, one job writing to it.
fn drive_config() -> Config {
    let provider = google_provider("Google Drive (personal)");
    let drive = drive_destination("Drive", provider.id, FOLDER_ID);
    let mut config = Config::default();
    config.machine.slug = "pc-1".into();
    config.machine.label = "Workstation".into();
    config.jobs.push(job(vec![drive.id]));
    config.providers.push(provider);
    config.destinations.push(drive);
    config
}

/// The same, with a local repository first and the Drive folder as its copy.
fn local_then_drive() -> Config {
    let mut config = drive_config();
    let local =
        destination("Fast local", DestinationKind::LocalRepository { path: abs("backups/local") });
    let replica = &mut config.destinations[0];
    replica.replicate_from = Some(local.id);
    replica.encryption = None;
    replica.passphrase_ref = None;
    config.jobs[0].destination_ids.insert(0, local.id);
    config.destinations.insert(0, local);
    config
}

fn assert_error_mentioning(report: &ValidationReport, needle: &str) {
    assert!(
        report.errors.iter().any(|e| e.to_string().contains(needle)),
        "expected an error mentioning {needle:?}, got: {:#?}",
        report.errors
    );
}

// ---------------------------------------------------------------------------
// Loading and saving
// ---------------------------------------------------------------------------

#[test]
fn a_config_with_a_google_account_and_a_drive_destination_round_trips() {
    let home = Home::new("roundtrip");
    let store = ConfigStore::new(home.paths());
    let config = drive_config();
    store.save(&config).expect("save");
    let (loaded, outcome) = store.load().expect("load");
    assert!(!outcome.migrated, "new kinds are not a migration");
    assert_eq!(loaded.schema_version, CONFIG_SCHEMA_VERSION);

    let account = loaded.providers[0].google().expect("still a Google account");
    assert_eq!(account.client_id, CLIENT_ID);
    assert_eq!(account.account_email, Some("someone@example.com"));
    assert!(account.is_signed_in());
    assert_eq!(
        account.client_secret_ref.as_str(),
        format!("google.client-secret:{}", loaded.providers[0].id)
    );
    match &loaded.destinations[0].kind {
        DestinationKind::GoogleDrive { provider_id, folder_id, folder_path } => {
            assert_eq!(*provider_id, loaded.providers[0].id);
            assert_eq!(folder_id, FOLDER_ID);
            assert_eq!(folder_path, "Superbackup/pc-1");
        }
        other => panic!("unexpected kind {other:?}"),
    }
    assert_eq!(loaded.destinations[0].kind.label(), "Repository in Google Drive");
    assert!(loaded.destinations[0].kind.is_repository());
    assert!(loaded.destinations[0].kind.local_path().is_none());
}

#[test]
fn the_saved_file_holds_handles_and_never_a_google_secret() {
    let home = Home::new("nosecret");
    let paths = home.paths();
    let store = ConfigStore::new(paths.clone());
    store.save(&drive_config()).expect("save");
    let text = std::fs::read_to_string(paths.config_file()).expect("read");
    let value: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let provider = &value["providers"][0]["kind"];
    assert_eq!(provider["type"], "google_drive");
    // The client ID is not a secret and is stored; the two secrets are handles.
    assert_eq!(provider["client_id"], CLIENT_ID);
    assert!(provider["client_secret_ref"]
        .as_str()
        .unwrap_or("")
        .starts_with("google.client-secret:"));
    assert!(provider["refresh_token_ref"]
        .as_str()
        .unwrap_or("")
        .starts_with("google.refresh-token:"));
    for forbidden in
        ["client_secret\"", "refresh_token\"", "access_token", "GOCSPX-", "1//", "ya29."]
    {
        assert!(!text.contains(forbidden), "{forbidden} is in config.json:\n{text}");
    }
    assert_eq!(value["destinations"][0]["kind"]["type"], "google_drive");
}

/// A document written by a build that had never heard of Google Drive.
#[test]
fn a_config_from_before_google_drive_existed_still_loads_unchanged() {
    let home = Home::new("old");
    let paths = home.paths();
    // Everything that existed before: a bucket provider, a bucket, a folder.
    let bucket = s3_provider("StorJ");
    let offsite = destination(
        "Offsite",
        DestinationKind::S3 {
            provider_id: bucket.id,
            bucket: "backups".into(),
            prefix: "superbackup/pc-1/".into(),
            credential_override: None,
        },
    );
    let local =
        destination("Local", DestinationKind::LocalRepository { path: abs("backups/local") });
    let mut config = Config::default();
    config.machine.slug = "pc-1".into();
    config.machine.label = "Workstation".into();
    config.jobs.push(job(vec![local.id, offsite.id]));
    config.providers.push(bucket);
    config.destinations.push(local);
    config.destinations.push(offsite);

    // The premise of "no schema bump": adding the Google variants changed
    // nothing about how the existing ones are written. So this text is what
    // the previous build wrote, byte for byte in every field that matters —
    // and there is no trace of the new kinds in it for an older build to
    // trip over.
    let text = serde_json::to_string_pretty(&config).expect("serialise");
    for new_thing in ["google", "folder_id", "client_id", "sign_in"] {
        assert!(!text.contains(new_thing), "{new_thing} leaked into a document without Drive");
    }
    std::fs::create_dir_all(&paths.config_dir).expect("config dir");
    std::fs::write(paths.config_file(), &text).expect("write");

    let (loaded, outcome) = ConfigStore::new(paths).load().expect("an older document still loads");
    assert!(!outcome.migrated);
    assert_eq!(loaded.schema_version, 2, "and the schema version did not move");
    assert_eq!(loaded.providers.len(), 1);
    assert!(loaded.providers[0].s3().is_some() && loaded.providers[0].google().is_none());
    assert!(matches!(loaded.destinations[1].kind, DestinationKind::S3 { .. }));
    assert!(validate(&loaded).is_ok());
}

/// The fields added for display all default, so a provider saved the moment
/// its client was pasted — before anybody signed in — is a valid document.
#[test]
fn a_google_account_saved_before_its_first_sign_in_loads_as_not_signed_in() {
    let provider_id = Uuid::new_v4();
    let json = serde_json::json!({
        "id": provider_id, "name": "Google Drive (personal)", "created_at": "2026-12-01T00:00:00Z",
        "kind": {"type": "google_drive", "client_id": CLIENT_ID,
                 "client_secret_ref": format!("google.client-secret:{provider_id}"),
                 "refresh_token_ref": format!("google.refresh-token:{provider_id}")},
    });
    let provider: StorageProvider = serde_json::from_value(json).expect("loads");
    let account = provider.google().expect("a Google account");
    assert!(!account.is_signed_in());
    assert_eq!(account.sign_in_expires_at, None);
    assert_eq!(provider.location_summary(), "Google Drive · not signed in");

    let destination: DestinationKind = serde_json::from_value(serde_json::json!({
        "type": "google_drive", "provider_id": provider_id, "folder_id": FOLDER_ID,
    }))
    .expect("a destination without the display path loads");
    assert!(
        matches!(destination, DestinationKind::GoogleDrive { ref folder_path, .. } if folder_path.is_empty())
    );
}

#[test]
fn deleting_a_google_account_makes_both_of_its_vault_entries_collectable() {
    let home = Home::new("gc");
    let paths = home.paths();
    let mut config = drive_config();
    let provider = config.providers[0].clone();

    let vault = Vault::create_unchecked(
        &Secret::from_str("master"),
        KdfParams::insecure_for_tests().expect("kdf"),
    )
    .expect("a vault");
    let mut store = Store::initialise_with(paths, vault).expect("initialise");
    let account = provider.google().expect("google");
    store
        .put_secret(account.client_secret_ref.clone(), Secret::from_str("GOCSPX-example"))
        .expect("put");
    store
        .put_secret(account.refresh_token_ref.clone(), Secret::from_str("1//example"))
        .expect("put");

    // While the account exists, both entries are live.
    let report = plan_gc(&config, store.vault()).expect("plan");
    assert!(report.orphans.is_empty(), "{report:?}");
    assert_eq!(report.live, 2);

    // Once it is gone, both are orphans — recognised by handle shape and id.
    config.destinations.clear();
    config.jobs.clear();
    config.providers.clear();
    let report = plan_gc(&config, store.vault()).expect("plan");
    assert_eq!(report.orphans.len(), 2, "{report:?}");
    assert!(report.unrecognised.is_empty(), "{report:?}");
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

#[test]
fn a_signed_in_account_and_its_drive_destination_validate_cleanly() {
    let report = validate(&drive_config());
    assert!(report.is_ok(), "{:#?}", report.errors);
    assert!(report.warnings.is_empty(), "{:#?}", report.warnings);
}

#[test]
fn a_drive_destination_whose_account_was_deleted_is_reported_not_panicked_on() {
    let mut config = drive_config();
    config.providers.clear();
    let report = validate(&config);
    assert!(!report.is_ok());
    assert_error_mentioning(&report, "the Google account this destination signs in with is gone");
    // Everything that asks the model about it answers instead of unwrapping.
    let destination = &config.destinations[0];
    assert!(destination.kind.provider_id().is_some());
    assert!(config.provider(destination.kind.provider_id().expect("an id")).is_none());
    assert!(destination.kind.effective_credentials(None).is_none());
}

#[test]
fn a_drive_destination_cannot_sign_in_with_a_bucket_provider_or_the_other_way_round() {
    let mut config = drive_config();
    let bucket = s3_provider("StorJ");
    if let DestinationKind::GoogleDrive { provider_id, .. } = &mut config.destinations[0].kind {
        *provider_id = bucket.id;
    }
    let google_id = config.providers[0].id;
    let wrong_way = destination(
        "Bucket on a Google account",
        DestinationKind::S3 {
            provider_id: google_id,
            bucket: "backups".into(),
            prefix: "superbackup/pc-1/".into(),
            credential_override: None,
        },
    );
    config.jobs[0].destination_ids.push(wrong_way.id);
    config.destinations.push(wrong_way);
    config.providers.push(bucket);

    let report = validate(&config);
    assert_error_mentioning(&report, "is not a Google account");
    assert_error_mentioning(&report, "is a Google account, not an S3 provider");
}

#[test]
fn a_drive_destination_needs_a_folder_id_that_is_one() {
    for (bad, needle) in [
        ("", "no Drive folder has been created"),
        ("   ", "no Drive folder has been created"),
        ("Superbackup/pc-1", "not a Google Drive folder id"),
        ("https://drive.google.com/drive/folders/abc", "not a Google Drive folder id"),
    ] {
        let mut config = drive_config();
        if let DestinationKind::GoogleDrive { folder_id, .. } = &mut config.destinations[0].kind {
            *folder_id = bad.into();
        }
        assert_error_mentioning(&validate(&config), needle);
    }
}

#[test]
fn a_client_id_that_is_really_the_secret_is_caught_in_the_file_too() {
    let mut config = drive_config();
    if let ProviderKind::GoogleDrive { client_id, .. } = &mut config.providers[0].kind {
        *client_id = "GOCSPX-ExampleOnlyNotReal_0123456789".into();
    }
    assert_error_mentioning(&validate(&config), "looks like the client secret");
}

#[test]
fn an_account_nobody_has_signed_in_to_is_a_warning_not_an_error() {
    let mut config = drive_config();
    if let ProviderKind::GoogleDrive { account_email, signed_in_at, .. } =
        &mut config.providers[0].kind
    {
        *account_email = None;
        *signed_in_at = None;
    }
    let report = validate(&config);
    assert!(report.is_ok(), "an unfinished setup is still a valid file: {:#?}", report.errors);
    assert!(
        report.warnings.iter().any(|w| w.to_string().contains("has not been signed in to yet")),
        "{:#?}",
        report.warnings
    );
}

#[test]
fn a_sign_in_google_gave_an_expiry_is_warned_about_with_the_date() {
    let mut config = drive_config();
    if let ProviderKind::GoogleDrive { sign_in_expires_at, .. } = &mut config.providers[0].kind {
        *sign_in_expires_at =
            chrono::DateTime::parse_from_rfc3339("2026-12-17T09:00:00Z").ok().map(Into::into);
    }
    let report = validate(&config);
    assert!(report.is_ok());
    let warning = report
        .warnings
        .iter()
        .map(|w| w.to_string())
        .find(|w| w.contains("expiry"))
        .expect("a warning about the expiry");
    assert!(warning.contains("2026-12-17") && warning.contains("Testing"), "{warning}");
}

// ---------------------------------------------------------------------------
// Chains
// ---------------------------------------------------------------------------

#[test]
fn a_local_repository_copied_on_to_drive_validates() {
    let report = validate(&local_then_drive());
    assert!(report.is_ok(), "{:#?}", report.errors);
}

#[test]
fn a_drive_repository_copied_on_to_a_bucket_validates() {
    let mut config = drive_config();
    let bucket = s3_provider("StorJ");
    let mut offsite = destination(
        "Offsite",
        DestinationKind::S3 {
            provider_id: bucket.id,
            bucket: "backups".into(),
            prefix: "superbackup/pc-1/".into(),
            credential_override: None,
        },
    );
    offsite.replicate_from = Some(config.destinations[0].id);
    offsite.encryption = None;
    offsite.passphrase_ref = None;
    config.jobs[0].destination_ids.push(offsite.id);
    config.destinations.push(offsite);
    config.providers.push(bucket);
    let report = validate(&config);
    assert!(report.is_ok(), "{:#?}", report.errors);
}

#[test]
fn drive_to_drive_validates_inside_one_account_and_is_refused_across_two() {
    let mut config = drive_config();
    let account = config.providers[0].id;
    let mut second = drive_destination("Drive, second folder", account, "1AnotherFolder_abc");
    second.replicate_from = Some(config.destinations[0].id);
    second.encryption = None;
    second.passphrase_ref = None;
    config.jobs[0].destination_ids.push(second.id);
    config.destinations.push(second);
    let report = validate(&config);
    assert!(report.is_ok(), "one account, two folders: {:#?}", report.errors);

    // Now move the copy into a second Google account.
    let other = google_provider("Google Drive (work)");
    if let DestinationKind::GoogleDrive { provider_id, .. } = &mut config.destinations[1].kind {
        *provider_id = other.id;
    }
    config.providers.push(other);
    let report = validate(&config);
    assert!(!report.is_ok());
    assert_error_mentioning(&report, "two different Google accounts");
}

#[test]
fn a_drive_replica_may_not_have_a_key_of_its_own_like_any_other() {
    let mut config = local_then_drive();
    config.destinations[1].passphrase_ref = Some(SecretRef("repo.passphrase:x".into()));
    assert_error_mentioning(&validate(&config), "it cannot");
}

// ---------------------------------------------------------------------------
// The names
// ---------------------------------------------------------------------------

#[test]
fn the_default_drive_folder_is_named_like_the_machines_other_destinations() {
    assert_eq!(default_google_drive_folder("awpc34-3d27b710"), ["Superbackup", "awpc34-3d27b710"]);
    // The same slug the S3 prefix is built from.
    assert!(default_s3_prefix("awpc34-3d27b710").contains("awpc34-3d27b710"));
}

#[test]
fn a_folder_name_cannot_smuggle_in_a_second_level_or_be_empty() {
    assert_eq!(sanitise_drive_folder_name("a/b\\c"), "a-b-c");
    assert_eq!(sanitise_drive_folder_name("  pc-1  "), "pc-1");
    assert_eq!(sanitise_drive_folder_name(""), "this-pc");
    assert_eq!(sanitise_drive_folder_name(" .. "), "this-pc");
    assert_eq!(sanitise_drive_folder_name("tab\there"), "tab-here");
    assert_eq!(sanitise_drive_folder_name(&"x".repeat(500)).len(), 120);
}
