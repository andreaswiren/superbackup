//! Remote configuration sync, end to end, without a network.
//!
//! [`RemoteClient`] is the only part that needs one; everything that decides
//! whether bytes are trustworthy — [`verify_pull`], [`verify_signature`],
//! [`apply_pull`] — is pure, and that is exactly the part worth testing hard.

use std::path::PathBuf;

use superbackup_core::config::{Store, StoreState};
use superbackup_core::crypto::{KdfParams, Vault};
use superbackup_core::error::Error;
use superbackup_core::model::*;
use superbackup_core::paths::Paths;
use superbackup_core::remote::{
    apply_pull, apply_pull_with, verify_pull, FetchedVault, Freshness, PullOptions,
};
use superbackup_core::secret::Secret;
use uuid::Uuid;

struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Home {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!("sb-rem-{tag}-{}-{nanos}", std::process::id()));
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

/// These fixtures model a machine adopting *another installation's* vault,
/// which is the one legitimate reason to accept a different `vault_id` — the
/// "join an existing setup" flow. `apply_pull` refuses it by default, so the
/// intent has to be stated. `applying_a_pull_from_a_different_vault_is_refused`
/// below guards the default.
const JOINING: PullOptions = PullOptions { allow_rollback: false, allow_different_vault: true };

fn abs(tail: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!(r"C:\{}", tail.replace('/', "\\")))
    } else {
        PathBuf::from(format!("/{tail}"))
    }
}

fn kdf() -> KdfParams {
    KdfParams::insecure_for_tests().expect("kdf")
}

fn remote_source(trusted: Vec<String>) -> RemoteConfigSource {
    RemoteConfigSource {
        url: "https://github.com/andreas/superbackup-config".into(),
        branch: "main".into(),
        path: "config.sbvault".into(),
        auth: RemoteAuth::None,
        auto_pull: false,
        pull_interval_minutes: 60,
        allow_push: false,
        last_pull_at: None,
        last_known_commit: None,
        trusted_signers: trusted,
    }
}

fn job(name: &str, destination_ids: Vec<Uuid>) -> Job {
    Job {
        content: superbackup_core::model::JobContent::Files,
        containers: None,
        wsl: None,
        id: Uuid::new_v4(),
        name: name.into(),
        project_id: None,
        description: String::new(),
        sources: vec![Source::new(abs("code"))],
        destination_ids,
        schedule: Schedule::Manual,
        exclusions: ExclusionSet::default(),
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

fn destination(name: &str) -> Destination {
    Destination {
        shared: false,
        id: Uuid::new_v4(),
        name: name.into(),
        kind: DestinationKind::LocalRepository { path: abs("backups/repo") },
        encryption: Some(EncryptionSettings::default()),
        passphrase_ref: Some(SecretRef("repo.passphrase:0".into())),
        retention: RetentionPolicy::default(),
        enabled: true,
        auto_discovered: false,
        bandwidth: None,
        replicate_from: None,
        created_at: chrono::Utc::now(),
        last_verified_at: None,
    }
}

fn store(home: &Home, passphrase: &str) -> Store {
    Store::initialise_with(
        home.paths(),
        Vault::create_unchecked(&Secret::from_str(passphrase), kdf()).expect("vault"),
    )
    .expect("initialise")
}

/// What the publishing machine would upload.
fn published(passphrase: &str, config: &Config, secrets: &[(&str, &str)]) -> FetchedVault {
    let mut vault = Vault::create_unchecked(&Secret::from_str(passphrase), kdf()).expect("vault");
    for (handle, value) in secrets {
        vault.put(SecretRef((*handle).into()), Secret::from_str(value)).expect("put");
    }
    vault.set_embedded_config(Some(config.clone())).expect("embed");
    FetchedVault {
        bytes: vault.seal().expect("seal"),
        source_url: "https://raw.githubusercontent.com/andreas/cfg/main/config.sbvault".into(),
        sha: Some("abc123".into()),
    }
}

/// The same, signed by the publishing machine, plus that machine's signer
/// fingerprint for pinning.
fn published_signed(
    passphrase: &str,
    config: &Config,
    secrets: &[(&str, &str)],
) -> (FetchedVault, String) {
    let mut vault = Vault::create_unchecked(&Secret::from_str(passphrase), kdf()).expect("vault");
    for (handle, value) in secrets {
        vault.put(SecretRef((*handle).into()), Secret::from_str(value)).expect("put");
    }
    vault.set_embedded_config(Some(config.clone())).expect("embed");
    let bytes = vault.seal_signed().expect("sign");
    let fingerprint = vault.signer_fingerprint().expect("fingerprint");
    (
        FetchedVault {
            bytes,
            source_url: "https://raw.githubusercontent.com/andreas/cfg/main/config.sbvault".into(),
            sha: Some("abc123".into()),
        },
        fingerprint,
    )
}

// ---------------------------------------------------------------------------

#[test]
fn a_full_pull_shows_a_diff_and_then_applies_it() {
    let home = Home::new("pull");
    let mut local = store(&home, "shared master");

    // The local machine has one job.
    let existing_destination = destination("Local repo");
    let existing_destination_id = existing_destination.id;
    let mut config = local.config().clone();
    config.machine.slug = "pc-1".into();
    config.destinations.push(existing_destination);
    config.jobs.push(job("dev-code", vec![existing_destination_id]));
    local.set_config(config.clone()).expect("set config");
    let local_vault_bytes_before = std::fs::read(home.paths().vault_file()).expect("read");

    // The other machine publishes the same config plus a second job and a
    // credential the local machine has never seen.
    let mut theirs = config.clone();
    theirs.jobs.push(job("documents", vec![existing_destination_id]));
    theirs.jobs[0].description = "renamed and re-described".into();
    let fetched = published("shared master", &theirs, &[("s3.access:9", "AKIAFROMTHEOTHERPC")]);

    let source = remote_source(vec![]);
    let plan = verify_pull(
        &fetched,
        local.config(),
        local.vault(),
        &source,
        &Secret::from_str("shared master"),
    )
    .expect("verify");

    assert_eq!(plan.diff.jobs.added.len(), 1);
    assert_eq!(plan.diff.jobs.added[0].name, "documents");
    assert_eq!(plan.diff.jobs.modified.len(), 1);
    assert_eq!(plan.diff.jobs.modified[0].name, "dev-code");
    assert!(plan.diff.jobs.removed.is_empty());
    assert!(plan.diff.destinations.is_empty(), "{:?}", plan.diff.destinations);
    assert_eq!(plan.secrets_added, vec!["s3.access:9".to_string()]);
    assert!(plan.secrets_removed.is_empty());
    assert!(plan.different_vault);

    // Nothing has been written yet: the user is still looking at the diff.
    assert_eq!(std::fs::read(home.paths().vault_file()).expect("read"), local_vault_bytes_before);
    assert_eq!(local.config().jobs.len(), 1);

    apply_pull_with(&mut local, &plan, &JOINING).expect("apply");

    assert_eq!(local.config().jobs.len(), 2);
    assert!(local.config().jobs.iter().any(|j| j.name == "documents"));

    // The local vault was backed up before being replaced.
    let backups = local.vault_file().list_backups().expect("backups");
    assert_eq!(backups.len(), 1);
    assert_eq!(std::fs::read(&backups[0]).expect("read"), local_vault_bytes_before);

    // And the new secret is there once the replaced vault is unlocked.
    assert_eq!(local.state(), StoreState::ConfigOnly, "a replaced vault arrives locked");
    local.unlock(&Secret::from_str("shared master")).expect("unlock");
    assert_eq!(local.state(), StoreState::Unlocked);
    assert_eq!(
        local.secret(&SecretRef("s3.access:9".into())).expect("get").expect("present").expose(),
        b"AKIAFROMTHEOTHERPC"
    );
}

#[test]
fn a_pull_with_the_wrong_passphrase_never_reaches_the_disk() {
    let home = Home::new("pullwrong");
    let mut local = store(&home, "my master");
    let before = std::fs::read(home.paths().vault_file()).expect("read");

    let fetched = published("their master", &Config::default(), &[]);
    let err = verify_pull(
        &fetched,
        local.config(),
        local.vault(),
        &remote_source(vec![]),
        &Secret::from_str("my master"),
    )
    .expect_err("must not accept a vault it cannot open");
    assert!(matches!(err, Error::BadPassphrase));

    assert_eq!(std::fs::read(home.paths().vault_file()).expect("read"), before);
    assert!(local.vault_file().list_backups().expect("backups").is_empty());
    local.unlock(&Secret::from_str("my master")).expect("the local vault still opens");
}

#[test]
fn a_tampered_remote_vault_is_rejected_before_anything_is_written() {
    let home = Home::new("pulltampered");
    let local = store(&home, "shared");
    let before = std::fs::read(home.paths().vault_file()).expect("read");

    let mut fetched = published("shared", &Config::default(), &[("a:1", "value")]);
    // Someone with write access to the repository flips a bit.
    let mut document: serde_json::Value = serde_json::from_slice(&fetched.bytes).expect("json");
    let ciphertext = document["ciphertext"].as_str().expect("ct").to_string();
    let mut chars: Vec<char> = ciphertext.chars().collect();
    let middle = chars.len() / 2;
    chars[middle] = if chars[middle] == 'A' { 'B' } else { 'A' };
    document["ciphertext"] = serde_json::json!(chars.into_iter().collect::<String>());
    fetched.bytes = serde_json::to_vec(&document).expect("serialise");

    assert!(verify_pull(
        &fetched,
        local.config(),
        local.vault(),
        &remote_source(vec![]),
        &Secret::from_str("shared"),
    )
    .is_err());
    assert_eq!(std::fs::read(home.paths().vault_file()).expect("read"), before);
}

#[test]
fn garbage_served_instead_of_a_vault_is_rejected() {
    let home = Home::new("pullgarbage");
    let local = store(&home, "shared");

    for body in [
        &b"<!DOCTYPE html><html><body>404 Not Found</body></html>"[..],
        &b"version https://git-lfs.github.com/spec/v1\noid sha256:deadbeef\nsize 1\n"[..],
        &b""[..],
        &b"{}"[..],
    ] {
        let fetched = FetchedVault {
            bytes: body.to_vec(),
            source_url: "https://example.com/config.sbvault".into(),
            sha: None,
        };
        assert!(
            verify_pull(
                &fetched,
                local.config(),
                local.vault(),
                &remote_source(vec![]),
                &Secret::from_str("shared"),
            )
            .is_err(),
            "{:?} must be rejected",
            String::from_utf8_lossy(body)
        );
    }
}

#[test]
fn a_good_signature_from_a_pinned_key_verifies() {
    let home = Home::new("pullpinned");
    let local = store(&home, "shared");
    let (fetched, signer) = published_signed("shared", &Config::default(), &[]);

    let plan = verify_pull(
        &fetched,
        local.config(),
        local.vault(),
        &remote_source(vec![signer.clone()]),
        &Secret::from_str("shared"),
    )
    .expect("a vault signed by a pinned key must be accepted");
    assert_eq!(plan.vault_id, Vault::open_locked(&fetched.bytes).expect("parse").id());

    // Pinning tolerates case and stray whitespace, because the value gets
    // copied between machines by hand.
    assert!(verify_pull(
        &fetched,
        local.config(),
        local.vault(),
        &remote_source(vec![format!("  {}  ", signer.to_uppercase())]),
        &Secret::from_str("shared"),
    )
    .is_ok());
}

#[test]
fn a_good_signature_from_an_unpinned_key_is_rejected() {
    // The vault is perfectly valid and opens with the right passphrase. It was
    // simply published by a machine this remote does not trust, which is
    // exactly the case pinning exists for.
    let home = Home::new("pullunpinned");
    let local = store(&home, "shared");
    let (fetched, signer) = published_signed("shared", &Config::default(), &[]);
    let (_, someone_else) = published_signed("a different master", &Config::default(), &[]);
    assert_ne!(signer, someone_else);

    let err = verify_pull(
        &fetched,
        local.config(),
        local.vault(),
        &remote_source(vec![someone_else]),
        &Secret::from_str("shared"),
    )
    .expect_err("an unpinned signer must be rejected");
    assert!(format!("{err}").contains("trusted signer list"), "{err}");
}

#[test]
fn a_signature_over_a_tampered_payload_is_rejected() {
    let home = Home::new("pullforged");
    let local = store(&home, "shared");
    let (mut fetched, signer) = published_signed("shared", &Config::default(), &[("a:1", "value")]);

    // Flip a bit in the ciphertext, leaving the signature and its fingerprint
    // untouched. The signature covers the ciphertext, so it must stop
    // verifying — and this is caught before the passphrase is even used.
    let mut document: serde_json::Value = serde_json::from_slice(&fetched.bytes).expect("json");
    let ciphertext = document["ciphertext"].as_str().expect("ciphertext").to_string();
    let mut chars: Vec<char> = ciphertext.chars().collect();
    let middle = chars.len() / 2;
    chars[middle] = if chars[middle] == 'A' { 'B' } else { 'A' };
    document["ciphertext"] = serde_json::json!(chars.into_iter().collect::<String>());
    fetched.bytes = serde_json::to_vec(&document).expect("serialise");

    let err = verify_pull(
        &fetched,
        local.config(),
        local.vault(),
        &remote_source(vec![signer]),
        &Secret::from_str("shared"),
    )
    .expect_err("a tampered payload must not verify");
    assert!(format!("{err}").contains("did not verify"), "{err}");
}

#[test]
fn a_signature_whose_key_does_not_match_its_fingerprint_is_rejected() {
    // The attacker re-signs with their own key but keeps the pinned
    // fingerprint in the `signer` field, so that the "is this signer pinned?"
    // check passes. The key-to-fingerprint binding is what stops the two
    // checks from passing against two different keys.
    let home = Home::new("pullswapped");
    let local = store(&home, "shared");
    let (victim, pinned) = published_signed("shared", &Config::default(), &[]);
    let (attacker, _) = published_signed("attacker master", &Config::default(), &[]);

    let mut document: serde_json::Value = serde_json::from_slice(&victim.bytes).expect("json");
    let forged: serde_json::Value = serde_json::from_slice(&attacker.bytes).expect("json");
    // The attacker's key and the attacker's signature, but the pinned
    // fingerprint and the original ciphertext.
    document["signature"]["public_key"] = forged["signature"]["public_key"].clone();
    document["signature"]["signature"] = forged["signature"]["signature"].clone();
    let fetched = FetchedVault {
        bytes: serde_json::to_vec(&document).expect("serialise"),
        source_url: victim.source_url.clone(),
        sha: None,
    };

    let err = verify_pull(
        &fetched,
        local.config(),
        local.vault(),
        &remote_source(vec![pinned]),
        &Secret::from_str("shared"),
    )
    .expect_err("a substituted key must be rejected");
    assert!(format!("{err}").contains("tampered"), "{err}");
}

#[test]
fn an_absent_signature_with_pinning_enabled_is_rejected() {
    // Fail closed: stripping the signature must not be a way to downgrade to
    // "no pinning configured".
    let home = Home::new("pullunsigned");
    let local = store(&home, "shared");
    let fetched = published("shared", &Config::default(), &[]);

    let err = verify_pull(
        &fetched,
        local.config(),
        local.vault(),
        &remote_source(vec!["0123456789abcdef0123456789abcdef".into()]),
        &Secret::from_str("shared"),
    )
    .expect_err("an unsigned vault must not satisfy a pinned signer list");
    assert!(format!("{err}").contains("not signed"), "{err}");

    // With no pinning configured, the same unsigned vault is accepted.
    assert!(verify_pull(
        &fetched,
        local.config(),
        local.vault(),
        &remote_source(vec![]),
        &Secret::from_str("shared"),
    )
    .is_ok());
}

#[test]
fn a_published_config_that_does_not_validate_is_refused() {
    let home = Home::new("pullinvalid");
    let mut local = store(&home, "shared");
    let before = std::fs::read(home.paths().vault_file()).expect("read");

    // A configuration referring to a destination that does not exist. The
    // publishing machine could only produce this by hand or by a bug, and
    // applying it would leave the local machine with a new vault and an
    // unusable configuration.
    let mut broken = Config::default();
    broken.jobs.push(job("dev", vec![Uuid::new_v4()]));

    let fetched = published("shared", &broken, &[]);
    let err = verify_pull(
        &fetched,
        local.config(),
        local.vault(),
        &remote_source(vec![]),
        &Secret::from_str("shared"),
    )
    .expect_err("must refuse an invalid published configuration");
    assert!(format!("{err}").contains("not valid"), "{err}");

    assert_eq!(std::fs::read(home.paths().vault_file()).expect("read"), before);
    assert_eq!(local.config().jobs.len(), 0);
    local.unlock(&Secret::from_str("shared")).expect("local vault untouched");
}

#[test]
fn a_vault_with_no_published_config_updates_only_the_secrets() {
    let home = Home::new("secretsonly");
    let mut local = store(&home, "shared");

    let destination = destination("Local repo");
    let destination_id = destination.id;
    let mut config = local.config().clone();
    config.destinations.push(destination);
    config.jobs.push(job("keep-me", vec![destination_id]));
    local.set_config(config).expect("set config");

    // The remote vault carries credentials but no configuration: the sharing
    // machine chose to share keys, not schedules.
    let mut remote_vault =
        Vault::create_unchecked(&Secret::from_str("shared"), kdf()).expect("vault");
    remote_vault.put(SecretRef("s3.access:1".into()), Secret::from_str("SHAREDKEY")).expect("put");
    let fetched = FetchedVault {
        bytes: remote_vault.seal().expect("seal"),
        source_url: "https://example.com/config.sbvault".into(),
        sha: None,
    };

    let plan = verify_pull(
        &fetched,
        local.config(),
        local.vault(),
        &remote_source(vec![]),
        &Secret::from_str("shared"),
    )
    .expect("verify");
    assert!(plan.incoming_config.is_none());
    assert!(plan.diff.is_empty());

    apply_pull_with(&mut local, &plan, &JOINING).expect("apply");
    assert_eq!(local.config().jobs.len(), 1, "local job definitions must survive");
    assert_eq!(local.config().jobs[0].name, "keep-me");

    local.unlock(&Secret::from_str("shared")).expect("unlock");
    assert_eq!(
        local.secret(&SecretRef("s3.access:1".into())).expect("get").expect("present").expose(),
        b"SHAREDKEY"
    );
}

#[test]
fn a_pull_plan_never_renders_secret_material() {
    let home = Home::new("plandebug");
    let local = store(&home, "shared");
    let fetched = published("shared", &Config::default(), &[("s3.secret:1", "TOPSECRETCANARY")]);
    let plan = verify_pull(
        &fetched,
        local.config(),
        local.vault(),
        &remote_source(vec![]),
        &Secret::from_str("shared"),
    )
    .expect("verify");

    let rendered = format!("{plan:?}");
    assert!(!rendered.contains("TOPSECRETCANARY"), "{rendered}");
    // The plan holds the sealed bytes, which are ciphertext, and the handle
    // names, which are not secret.
    assert!(rendered.contains("s3.secret:1"));
}

#[test]
fn a_publication_payload_round_trips_to_a_second_machine() {
    // The full loop, both directions: machine A stages and publishes, machine
    // B pulls the same bytes and ends up with A's jobs and A's keys.
    let a_home = Home::new("pubA");
    let mut a = store(&a_home, "shared");
    let destination = destination("Local repo");
    let destination_id = destination.id;
    let mut config = a.config().clone();
    config.destinations.push(destination);
    config.jobs.push(job("nightly", vec![destination_id]));
    a.set_config(config).expect("set config");
    a.put_secret(SecretRef("s3.access:1".into()), Secret::from_str("AKIAFROMA")).expect("put");

    let payload = a.publication_payload().expect("payload");
    let request = superbackup_core::remote::PushRequest::new(payload.clone(), "publish");
    assert!(!request.is_confirmed(), "building a payload must not authorise a push");

    let b_home = Home::new("pubB");
    let mut b = store(&b_home, "unrelated local");
    let fetched = FetchedVault {
        bytes: payload,
        source_url: "https://example.com/config.sbvault".into(),
        sha: Some("sha1".into()),
    };
    let plan = verify_pull(
        &fetched,
        b.config(),
        b.vault(),
        &remote_source(vec![]),
        &Secret::from_str("shared"),
    )
    .expect("verify");
    assert_eq!(plan.diff.jobs.added.len(), 1);
    assert_eq!(plan.diff.destinations.added.len(), 1);
    assert!(plan.incoming_warnings.iter().all(|w| !w.message.is_empty()));

    apply_pull_with(&mut b, &plan, &JOINING).expect("apply");
    b.unlock(&Secret::from_str("shared")).expect("unlock with the publisher passphrase");
    assert_eq!(b.config().jobs[0].name, "nightly");
    assert_eq!(
        b.secret(&SecretRef("s3.access:1".into())).expect("get").expect("present").expose(),
        b"AKIAFROMA"
    );
}

// ---------------------------------------------------------------------------
// Freshness and identity (added by the hostile review: H4 and M2)
// ---------------------------------------------------------------------------

#[test]
fn applying_a_pull_from_a_different_vault_is_refused_by_default() {
    // The same fixture as the happy path above, minus the explicit `JOINING`
    // confirmation. `vault_id` is documented as the thing that distinguishes
    // "a newer version of mine" from "a stranger's key material", and the
    // refusal has to live in `apply_pull` rather than in a caller's dialog.
    let home = Home::new("difffefault");
    let mut local = store(&home, "shared");
    let before = std::fs::read(home.paths().vault_file()).expect("read");

    let fetched = published("shared", &Config::default(), &[("s3.access:1", "THEIRS")]);
    let plan = verify_pull(
        &fetched,
        local.config(),
        local.vault(),
        &remote_source(vec![]),
        &Secret::from_str("shared"),
    )
    .expect("verification succeeds; application is what must refuse");
    assert!(plan.different_vault);
    assert_eq!(plan.freshness, Freshness::Unrelated, "ages are not comparable across vaults");

    let err = apply_pull(&mut local, &plan).expect_err("must refuse without confirmation");
    assert!(format!("{err}").contains("different vault"), "{err}");
    assert_eq!(std::fs::read(home.paths().vault_file()).expect("read"), before);
}

#[test]
fn pulling_a_newer_version_of_the_same_vault_needs_no_confirmation() {
    // The ordinary case must stay ordinary: the freshness check exists to stop
    // replays, not to make routine sync require a dialog.
    let home = Home::new("newer");
    let mut local = store(&home, "shared");
    local.unlock(&Secret::from_str("shared")).expect("unlock");

    // Same vault, sealed again with a new secret: strictly newer.
    local
        .vault_file_mut()
        .vault_mut()
        .put(SecretRef("s3.access:1".into()), Secret::from_str("NEWER"))
        .expect("put");
    let bytes = local.vault_file_mut().vault_mut().seal().expect("seal");
    let fetched =
        FetchedVault { bytes, source_url: "https://example.com/config.sbvault".into(), sha: None };

    let plan = verify_pull(
        &fetched,
        local.config(),
        local.vault(),
        &remote_source(vec![]),
        &Secret::from_str("shared"),
    )
    .expect("a newer version of my own vault needs no confirmation");
    assert!(!plan.different_vault);
    assert!(matches!(plan.freshness, Freshness::Newer | Freshness::Same), "{:?}", plan.freshness);
    assert!(!plan.rollback_confirmed);
    apply_pull(&mut local, &plan).expect("apply");
}

#[test]
fn a_pull_never_adopts_the_publishers_remote_block() {
    // H5 at the level of this suite: whatever the publisher says about
    // `trusted_signers`, `url` or `auth`, the local block wins.
    let home = Home::new("remotelocal");
    let mut local = store(&home, "shared");

    let theirs = Config {
        remote: Some({
            let mut r = remote_source(vec![]);
            r.url = "https://github.com/them/theirs".into();
            r
        }),
        ..Config::default()
    };
    // Correctly signed by a publisher this machine pins, so every authenticity
    // check passes and only the remote-block rule is under test.
    let (fetched, signer) = published_signed("shared", &theirs, &[]);

    let mut mine = remote_source(vec![signer]);
    mine.url = "https://github.com/me/mine".into();
    let mut config = local.config().clone();
    config.remote = Some(mine.clone());
    local.set_config(config).expect("set config");

    let plan =
        verify_pull(&fetched, local.config(), local.vault(), &mine, &Secret::from_str("shared"))
            .expect("verify");
    assert!(plan.incoming_remote_ignored);
    let incoming = plan.incoming_config.as_ref().expect("config").remote.as_ref().expect("remote");
    assert_eq!(incoming.trusted_signers, mine.trusted_signers);
    assert_eq!(incoming.url, mine.url);

    apply_pull_with(&mut local, &plan, &JOINING).expect("apply");
    let after = local.config().remote.as_ref().expect("remote");
    assert_eq!(after.trusted_signers, mine.trusted_signers);
    assert_eq!(after.url, mine.url);
}

#[test]
fn taking_only_the_config_also_keeps_the_local_remote_block() {
    // `apply_config_only` is the "take their jobs, keep my keys" path. It is
    // the one place a pulled configuration reaches disk without going through
    // `apply_pull`, so it needs the same rule.
    let home = Home::new("configonly");
    let mut local = store(&home, "shared");

    let mut mine = remote_source(vec!["bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into()]);
    mine.url = "https://github.com/me/mine".into();
    let mut config = local.config().clone();
    config.destinations.push(destination("Local repo"));
    config.remote = Some(mine.clone());
    local.set_config(config).expect("set config");

    let theirs = Config { remote: Some(remote_source(vec![])), ..Config::default() };
    let (fetched, signer) = published_signed("shared", &theirs, &[]);
    let mut pinned = mine.clone();
    pinned.trusted_signers = vec![signer];
    let mut config = local.config().clone();
    config.remote = Some(pinned.clone());
    local.set_config(config).expect("re-pin");

    let plan =
        verify_pull(&fetched, local.config(), local.vault(), &pinned, &Secret::from_str("shared"))
            .expect("verify");

    superbackup_core::remote::apply_config_only(&home.paths(), &plan).expect("apply config");

    local.reload_config().expect("reload");
    let after = local.config().remote.as_ref().expect("the remote block must survive");
    assert_eq!(after.trusted_signers, pinned.trusted_signers);
    assert_eq!(after.url, pinned.url);

    // And the vault really was left alone.
    assert!(local.vault_file().list_backups().expect("backups").is_empty());
}
