//! Containers and WSL jobs in the configuration: what they look like on disk,
//! that older documents are untouched by their arrival, and every rule that
//! can refuse one without asking an engine.

use std::path::PathBuf;

use superbackup_core::config::{validate, ValidationReport};
use superbackup_core::model::*;
use uuid::Uuid;

fn abs(tail: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!(r"C:\{}", tail.replace('/', "\\")))
    } else {
        PathBuf::from(format!("/{tail}"))
    }
}

fn destination(name: &str, kind: DestinationKind) -> Destination {
    let repository = kind.is_repository();
    Destination {
        shared: false,
        id: Uuid::new_v4(),
        name: name.into(),
        kind,
        encryption: repository.then(EncryptionSettings::default),
        passphrase_ref: repository.then(|| SecretRef("repo.passphrase:0".into())),
        retention: RetentionPolicy::default(),
        enabled: true,
        auto_discovered: false,
        bandwidth: None,
        replicate_from: None,
        created_at: chrono::Utc::now(),
        last_verified_at: None,
    }
}

fn job(name: &str, content: JobContent, destinations: Vec<Uuid>) -> Job {
    Job {
        content,
        containers: None,
        wsl: None,
        id: Uuid::new_v4(),
        name: name.into(),
        project_id: None,
        description: String::new(),
        sources: Vec::new(),
        destination_ids: destinations,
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

fn engine() -> EngineRef {
    EngineRef {
        endpoint: "npipe:////./pipe/docker_engine".into(),
        context: Some("default".into()),
        label: "Docker Desktop".into(),
    }
}

fn shop() -> ContainerSource {
    let mut source = ContainerSource::with_defaults(engine(), &ContainerSettings::default());
    source.select = vec![Selector::ComposeProject("shop".into())];
    source
}

/// One repository, one mirror, one containers job and one WSL job, all valid.
struct Fixture {
    config: Config,
    repository: Uuid,
    mirror: Uuid,
}

fn fixture() -> Fixture {
    let repository =
        destination("Local repo", DestinationKind::LocalRepository { path: abs("backups/repo") });
    let mirror =
        destination("Plain copy", DestinationKind::LocalMirror { path: abs("backups/mirror") });
    let (repository_id, mirror_id) = (repository.id, mirror.id);

    let mut containers = job("Shop containers", JobContent::Containers, vec![repository_id]);
    containers.containers = Some(shop());
    let mut wsl = job("Ubuntu", JobContent::Wsl, vec![repository_id]);
    wsl.wsl = Some(WslSource::with_defaults("Ubuntu", &ContainerSettings::default()));

    let config = Config {
        destinations: vec![repository, mirror],
        jobs: vec![containers, wsl],
        ..Config::default()
    };
    Fixture { config, repository: repository_id, mirror: mirror_id }
}

fn errors(report: &ValidationReport) -> String {
    report.errors.iter().map(|e| e.to_string()).collect::<Vec<_>>().join("\n")
}

#[track_caller]
fn refused(config: &Config, needle: &str) {
    let report = validate(config);
    let all = errors(&report);
    assert!(
        all.to_lowercase().contains(&needle.to_lowercase()),
        "expected a refusal mentioning {needle:?}, got:\n{all}"
    );
}

// ---------------------------------------------------------------------------
// On disk
// ---------------------------------------------------------------------------

#[test]
fn the_control_configuration_is_accepted() {
    let report = validate(&fixture().config);
    assert!(report.errors.is_empty(), "unexpected errors:\n{}", errors(&report));
}

/// A document written before any of this existed: no `containers`, no `wsl`,
/// no `settings.containers`. It must load, mean what it meant, and be written
/// back without growing keys on its jobs — an older build can still open what
/// this one saves, so long as no containers job was added.
#[test]
fn a_document_from_before_containers_loads_and_is_written_back_without_new_job_keys() {
    let mut old = serde_json::to_value(Config::default()).expect("serialise");
    old["settings"].as_object_mut().expect("settings").remove("containers");
    let mut files = job("Documents", JobContent::Files, vec![]);
    files.sources = vec![Source::new(abs("Users/me/Documents"))];
    old["jobs"] = serde_json::json!([serde_json::to_value(files).expect("job")]);
    assert!(old["jobs"][0].get("containers").is_none(), "the fixture is not an old document");

    let config: Config = serde_json::from_value(old.clone()).expect("an old document loads");
    assert_eq!(config.schema_version, CONFIG_SCHEMA_VERSION);
    assert_eq!(config.jobs[0].content, JobContent::Files);
    assert!(config.jobs[0].containers.is_none() && config.jobs[0].wsl.is_none());
    assert_eq!(config.settings.containers, ContainerSettings::default());

    let written = serde_json::to_value(&config).expect("serialise");
    let written_job = written["jobs"][0].as_object().expect("job");
    assert!(!written_job.contains_key("containers") && !written_job.contains_key("wsl"));
    assert_eq!(written["jobs"], old["jobs"], "an old job must be written back as it was");
}

/// The schema version did not move: a new *kind* of job is refused by an
/// older build outright (it cannot parse the variant), which is the safe
/// outcome and the reason no bump was needed.
#[test]
fn the_schema_version_is_unchanged_and_the_new_kinds_have_stable_names() {
    assert_eq!(CONFIG_SCHEMA_VERSION, 2);
    assert_eq!(serde_json::to_value(JobContent::Containers).expect("ser"), "containers");
    assert_eq!(serde_json::to_value(JobContent::Wsl).expect("ser"), "wsl");
    assert_eq!(serde_json::to_value(WhenRunning::WaitThenSkip).expect("ser"), "wait_then_skip");
    assert_eq!(serde_json::to_value(WhenRunning::ExportAnyway).expect("ser"), "export_anyway");
}

#[test]
fn a_containers_job_round_trips_and_reads_as_documented() {
    let mut source = shop();
    source.select.push(Selector::Container("traefik".into()));
    source.extra_volumes = vec!["shared_certs".into()];
    source.overrides.insert(
        "shop/cache/1".into(),
        ContainerOverride { consistency: Some(Consistency::Live), ..Default::default() },
    );
    let mut original = job("Shop", JobContent::Containers, vec![Uuid::new_v4()]);
    original.containers = Some(source.clone());

    let text = serde_json::to_string_pretty(&original).expect("serialise");
    let value: serde_json::Value = serde_json::from_str(&text).expect("parse");
    assert_eq!(value["content"], "containers");
    assert_eq!(value["containers"]["engine"]["endpoint"], "npipe:////./pipe/docker_engine");
    assert_eq!(value["containers"]["select"][0], serde_json::json!({ "compose_project": "shop" }));
    assert_eq!(value["containers"]["select"][1], serde_json::json!({ "container": "traefik" }));
    assert_eq!(value["containers"]["consistency"], "stop");
    assert_eq!(value["containers"]["images"], "reference_only");
    assert_eq!(value["containers"]["volumes"], "all");
    assert_eq!(value["containers"]["stop_timeout_secs"], 30);
    assert!(value.get("wsl").is_none());

    let back: Job = serde_json::from_str(&text).expect("deserialise");
    assert_eq!(back.containers, Some(source));
}

/// The smallest thing a person might write by hand: an engine and a
/// selection. Everything else is the documented default.
#[test]
fn a_hand_written_source_gets_the_documented_defaults() {
    let source: ContainerSource = serde_json::from_value(serde_json::json!({
        "engine": { "endpoint": "unix:///var/run/docker.sock" },
        "select": ["all"],
    }))
    .expect("deserialise");
    assert_eq!(source.consistency, Consistency::Stop);
    assert!(source.always_stop_databases);
    assert_eq!(source.stop_timeout_secs, DEFAULT_STOP_TIMEOUT_SECS);
    assert_eq!(source.volumes, VolumeMode::All);
    assert!(source.include_compose_files);

    let wsl: WslSource =
        serde_json::from_value(serde_json::json!({ "distro": "Ubuntu" })).expect("deserialise");
    assert_eq!(wsl.when_running, WhenRunning::WaitThenSkip);
    assert_eq!(wsl.wait_minutes, DEFAULT_WSL_WAIT_MINUTES);
    assert!(wsl.start_again);
}

#[test]
fn a_job_made_from_the_settings_starts_with_what_the_settings_say() {
    let defaults = ContainerSettings {
        consistency: Consistency::Pause,
        always_stop_databases: false,
        stop_timeout_secs: 60,
        images: ImageMode::Full,
        wsl_when_running: WhenRunning::Skip,
        wsl_wait_minutes: 5,
        wsl_start_again: false,
        ..ContainerSettings::default()
    };
    let source = ContainerSource::with_defaults(engine(), &defaults);
    assert_eq!(source.consistency, Consistency::Pause);
    assert!(!source.always_stop_databases);
    assert_eq!(source.stop_timeout_secs, 60);
    assert_eq!(source.images, ImageMode::Full);
    let options = source.options();
    assert_eq!(options.consistency, Consistency::Pause);
    assert_eq!(options.stop_timeout_secs, 60);

    let wsl = WslSource::with_defaults("Ubuntu", &defaults);
    assert_eq!(wsl.when_running, WhenRunning::Skip);
    assert_eq!(wsl.wait_minutes, 5);
    assert!(!wsl.start_again);
}

// ---------------------------------------------------------------------------
// Refusals
// ---------------------------------------------------------------------------

/// The inspect document holds environment variables. A folder mirror would
/// copy it, readable, to wherever it points.
#[test]
fn a_containers_job_refuses_an_unencrypted_folder_mirror() {
    let mut f = fixture();
    f.config.jobs[0].destination_ids = vec![f.repository, f.mirror];
    refused(&f.config, "plain folder copy");
    refused(&f.config, "environment variables");
    refused(&f.config, "repository destination");
}

#[test]
fn a_wsl_job_refuses_an_unencrypted_folder_mirror() {
    let mut f = fixture();
    f.config.jobs[1].destination_ids = vec![f.mirror];
    refused(&f.config, "plain folder copy");
    refused(&f.config, "every file in it");
}

/// The mirror refusal is about containers and distributions, not mirrors: a
/// files job writes to one exactly as before.
#[test]
fn a_files_job_may_still_use_a_folder_mirror() {
    let mut f = fixture();
    let mut files = job("Documents", JobContent::Files, vec![f.mirror]);
    files.sources = vec![Source::new(abs("Users/me/Documents"))];
    f.config.jobs.push(files);
    let report = validate(&f.config);
    assert!(report.errors.is_empty(), "unexpected errors:\n{}", errors(&report));
}

#[test]
fn a_containers_job_must_say_which_containers() {
    let mut f = fixture();
    f.config.jobs[0].containers = None;
    refused(&f.config, "which engine and which containers");

    let mut f = fixture();
    f.config.jobs[0].containers.as_mut().expect("source").select.clear();
    refused(&f.config, "nothing is selected");

    let mut f = fixture();
    f.config.jobs[0].containers.as_mut().expect("source").select =
        vec![Selector::Container("  ".into())];
    refused(&f.config, "empty name");

    let mut f = fixture();
    f.config.jobs[0].containers.as_mut().expect("source").engine.endpoint.clear();
    refused(&f.config, "no engine is named");
}

/// A volume on its own is a selection: "back up this volume" needs no
/// container.
#[test]
fn a_volume_alone_is_a_selection() {
    let mut f = fixture();
    let source = f.config.jobs[0].containers.as_mut().expect("source");
    source.select.clear();
    source.extra_volumes = vec!["shop_db".into()];
    let report = validate(&f.config);
    assert!(report.errors.is_empty(), "unexpected errors:\n{}", errors(&report));
}

#[test]
fn the_details_and_the_kind_have_to_agree() {
    let mut f = fixture();
    let mut files = job("Documents", JobContent::Files, vec![f.repository]);
    files.sources = vec![Source::new(abs("Users/me/Documents"))];
    files.containers = Some(shop());
    f.config.jobs.push(files);
    refused(&f.config, "only a containers backup can name containers");

    let mut f = fixture();
    f.config.jobs[0].wsl = Some(WslSource::with_defaults("Ubuntu", &ContainerSettings::default()));
    refused(&f.config, "only a WSL backup can name a distribution");

    let mut f = fixture();
    f.config.jobs[1].wsl = None;
    refused(&f.config, "which distribution");
}

#[test]
fn a_containers_job_has_no_folders_of_its_own() {
    let mut f = fixture();
    f.config.jobs[0].sources = vec![Source::new(abs("srv/data"))];
    refused(&f.config, "has no sources of its own");
}

/// A path where a volume name belongs is the mistake that would otherwise
/// reach an engine as a bind mount.
#[test]
fn a_path_is_not_a_volume_name() {
    for bad in ["/var/lib/data", r"C:\data", "../etc", ""] {
        let mut f = fixture();
        f.config.jobs[0].containers.as_mut().expect("source").extra_volumes = vec![bad.into()];
        refused(&f.config, "is not a volume name");

        let mut f = fixture();
        f.config.jobs[0].containers.as_mut().expect("source").volumes =
            VolumeMode::Only(vec![bad.into()]);
        refused(&f.config, "is not a volume name");
    }
}

#[test]
fn stop_timeouts_have_a_floor_and_a_ceiling() {
    for bad in [0, MAX_STOP_TIMEOUT_SECS + 1] {
        let mut f = fixture();
        f.config.jobs[0].containers.as_mut().expect("source").stop_timeout_secs = bad;
        refused(&f.config, "seconds to stop");

        let mut f = fixture();
        f.config.settings.containers.stop_timeout_secs = bad;
        refused(&f.config, "settings.containers.stop_timeout_secs");
    }
}

#[test]
fn a_name_wsl_would_not_accept_is_refused_before_it_reaches_a_command_line() {
    for bad in ["", "-d", "Ubuntu; rm -rf /", "two words", ".."] {
        let mut f = fixture();
        f.config.jobs[1].wsl.as_mut().expect("source").distro = bad.into();
        refused(&f.config, "is not a name WSL accepts");
    }
}

/// Exporting the distribution an engine lives in stops the engine and every
/// container in it. Each product's names are refused, with the product named.
#[test]
fn an_engines_own_distribution_is_never_exported() {
    for (name, product) in [
        ("docker-desktop", "Docker Desktop"),
        ("docker-desktop-data", "Docker Desktop"),
        ("kiri", "Kiri"),
        ("kiri-data", "Kiri"),
        ("rancher-desktop", "Rancher Desktop"),
        ("podman-machine-default", "Podman"),
    ] {
        let mut f = fixture();
        f.config.jobs[1].wsl.as_mut().expect("source").distro = name.into();
        refused(&f.config, &format!("belongs to {product}"));
        refused(&f.config, "would stop the engine");
    }
}

#[test]
fn the_wait_for_a_distribution_is_bounded_only_when_the_job_waits() {
    let mut f = fixture();
    f.config.jobs[1].wsl.as_mut().expect("source").wait_minutes = 0;
    refused(&f.config, "to not wait at all, choose skip");

    let mut f = fixture();
    let source = f.config.jobs[1].wsl.as_mut().expect("source");
    source.wait_minutes = 0;
    source.when_running = WhenRunning::Skip;
    let report = validate(&f.config);
    assert!(report.errors.is_empty(), "unexpected errors:\n{}", errors(&report));

    let mut f = fixture();
    f.config.settings.containers.wsl_wait_minutes = MAX_WSL_WAIT_MINUTES + 1;
    refused(&f.config, "settings.containers.wsl_wait_minutes");
}

/// What is staged is an unencrypted copy of volumes and distributions. Inside
/// a folder some job backs up, it would be copied into that job's snapshots —
/// and by a mirror, in the clear.
#[test]
fn the_staging_folder_is_absolute_and_inside_nothing_that_is_backed_up() {
    let mut f = fixture();
    f.config.settings.containers.staging_dir = Some(PathBuf::from("staging"));
    refused(&f.config, "relative path");

    let mut f = fixture();
    let mut files = job("Documents", JobContent::Files, vec![f.repository]);
    files.sources = vec![Source::new(abs("Users/me"))];
    f.config.jobs.push(files);
    f.config.settings.containers.staging_dir = Some(abs("Users/me/staging"));
    refused(&f.config, "inside one another");
    refused(&f.config, "Documents");

    // And the other way round: a job whose folder is inside the staging
    // folder would back up half-written archives.
    f.config.settings.containers.staging_dir = Some(abs("Users"));
    refused(&f.config, "inside one another");

    f.config.settings.containers.staging_dir = Some(abs("backups/repo/staging"));
    refused(&f.config, "choose a folder of its own");

    f.config.settings.containers.staging_dir = Some(abs("scratch/superbackup"));
    let report = validate(&f.config);
    assert!(report.errors.is_empty(), "unexpected errors:\n{}", errors(&report));
}
