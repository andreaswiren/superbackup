//! The planner's promises, each as a small engine and what must come out.
//!
//! Every engine here is made up. No name, path or image in this file comes
//! from a real machine.

use super::*;

// --- building a pretend engine ---------------------------------------------

fn volume(name: &str) -> MountFacts {
    MountFacts {
        kind: MountKind::Volume,
        name: name.into(),
        source: format!("/var/lib/docker/volumes/{name}/_data"),
        destination: format!("/mnt/{name}"),
        rw: true,
    }
}

fn read_only(name: &str) -> MountFacts {
    MountFacts { rw: false, ..volume(name) }
}

fn bind(source: &str, destination: &str) -> MountFacts {
    MountFacts {
        kind: MountKind::Bind,
        name: String::new(),
        source: source.into(),
        destination: destination.into(),
        rw: true,
    }
}

/// A running Linux container with its own image and nothing else.
fn running(name: &str) -> ContainerFacts {
    ContainerFacts {
        id: format!("id-{name}"),
        name: name.into(),
        image_id: format!("sha256:{name}"),
        image_ref: format!("example/{name}:1"),
        state: RunState::Running,
        started_at: Some("2026-12-01T10:00:00Z".into()),
        platform_os: "linux".into(),
        ..ContainerFacts::default()
    }
}

fn with(mut c: ContainerFacts, mounts: &[MountFacts]) -> ContainerFacts {
    c.mounts = mounts.to_vec();
    c
}

fn service(
    mut c: ContainerFacts,
    project: &str,
    service: &str,
    depends_on: &[&str],
) -> ContainerFacts {
    c.compose = Some(ComposeLabels {
        project: project.into(),
        service: service.into(),
        number: 1,
        working_dir: Some(format!("/work/{project}")),
        config_files: vec![format!("/work/{project}/compose.yaml")],
        depends_on: depends_on.iter().map(|s| s.to_string()).collect(),
        ..ComposeLabels::default()
    });
    c.networks = vec![format!("{project}_default")];
    c
}

fn started(mut c: ContainerFacts, at: &str) -> ContainerFacts {
    c.started_at = Some(at.into());
    c
}

/// An engine holding these containers, with a 100 MiB volume for every
/// volume they mount, a 50 MiB pullable image for each, and their networks.
fn engine(containers: Vec<ContainerFacts>) -> EngineState {
    let mut state = EngineState { containers, ..EngineState::default() };
    state.engine.endpoint = "npipe:////./pipe/docker_engine".into();
    state.engine.product = EngineProduct::DockerEngine;
    state.engine.arch = "amd64".into();
    let mut volumes = BTreeSet::new();
    let mut images = BTreeMap::new();
    let mut networks = BTreeSet::new();
    for c in &state.containers {
        for m in c.mounts.iter().filter(|m| m.kind == MountKind::Volume) {
            volumes.insert(m.name.clone());
        }
        images.insert(c.image_id.clone(), c.image_ref.clone());
        networks.extend(c.networks.iter().cloned());
    }
    state.volumes = volumes
        .into_iter()
        .map(|name| VolumeFacts {
            name,
            driver: "local".into(),
            size: Some(100 * 1024 * 1024),
            ..VolumeFacts::default()
        })
        .collect();
    state.images = images
        .into_iter()
        .map(|(id, reference)| ImageFacts {
            digests: vec![format!("{}@sha256:feed", reference.split(':').next().unwrap_or(""))],
            id,
            references: vec![reference],
            pullable: true,
            size: Some(50 * 1024 * 1024),
            os: "linux".into(),
        })
        .collect();
    state.networks = networks
        .into_iter()
        .map(|name| NetworkFacts {
            id: format!("net-{name}"),
            name,
            driver: "bridge".into(),
            subnets: vec!["172.20.0.0/16".into()],
            ..NetworkFacts::default()
        })
        .collect();
    state
}

fn everything() -> BackupOptions {
    BackupOptions { select: vec![Selector::All], ..BackupOptions::default() }
}

fn only(names: &[&str]) -> BackupOptions {
    BackupOptions {
        select: names.iter().map(|n| Selector::Container(n.to_string())).collect(),
        ..BackupOptions::default()
    }
}

fn plan(state: &EngineState, options: &BackupOptions) -> BackupPlan {
    plan_backup(state, options, TargetOs::Windows)
}

// --- reading a plan ----------------------------------------------------------

fn copied(plan: &BackupPlan) -> Vec<String> {
    plan.steps
        .iter()
        .filter_map(|s| match s {
            BackupStep::CopyVolume { volume, .. } => Some(volume.clone()),
            _ => None,
        })
        .collect()
}

/// The names in each quiesce step, in order.
fn quiesced(plan: &BackupPlan) -> Vec<Vec<String>> {
    plan.steps
        .iter()
        .filter_map(|s| match s {
            BackupStep::Quiesce { actions, .. } => {
                Some(actions.iter().map(|a| a.name.clone()).collect())
            }
            _ => None,
        })
        .collect()
}

fn resumed(plan: &BackupPlan) -> Vec<Vec<String>> {
    plan.steps
        .iter()
        .filter_map(|s| match s {
            BackupStep::Resume { actions, .. } => {
                Some(actions.iter().map(|a| a.name.clone()).collect())
            }
            _ => None,
        })
        .collect()
}

fn how(plan: &BackupPlan, name: &str) -> Option<Quiesce> {
    plan.steps.iter().find_map(|s| match s {
        BackupStep::Quiesce { actions, .. } => {
            actions.iter().find(|a| a.name == name).map(|a| a.how)
        }
        _ => None,
    })
}

fn consistency(plan: &BackupPlan, volume: &str) -> VolumeConsistency {
    plan.volumes.iter().find(|v| v.name == volume).map(|v| v.consistency).expect("planned")
}

fn codes(plan: &BackupPlan) -> Vec<&'static str> {
    plan.warnings.iter().map(Warning::code).collect()
}

/// Everything the plan would do to anything, as text, for "this name appears
/// nowhere".
fn everything_touched(plan: &BackupPlan) -> String {
    plan.steps
        .iter()
        .filter(|s| matches!(s, BackupStep::Quiesce { .. } | BackupStep::Resume { .. }))
        .map(|s| format!("{s:?}"))
        .collect()
}

// --- the rules ---------------------------------------------------------------

/// Two containers writing to one volume: the volume is copied once, and both
/// are down while it is.
#[test]
fn a_shared_volume_is_copied_once_with_both_its_writers_stopped() {
    let state = engine(vec![
        with(running("web"), &[volume("uploads")]),
        with(running("worker"), &[volume("uploads")]),
    ]);
    let plan = plan(&state, &everything());

    assert_eq!(copied(&plan), vec!["uploads"], "once, not once per container");
    assert_eq!(quiesced(&plan).len(), 1, "one group");
    let mut stopped = quiesced(&plan)[0].clone();
    stopped.sort();
    assert_eq!(stopped, vec!["web", "worker"]);
    assert_eq!(consistency(&plan, "uploads"), VolumeConsistency::Stopped);
    assert_eq!(plan.volumes[0].used_by, vec!["web", "worker"]);
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);

    // Stop, copy, start: in that order and nothing else in between.
    let kinds: Vec<&str> = plan
        .steps
        .iter()
        .filter_map(|s| match s {
            BackupStep::Quiesce { .. } => Some("quiesce"),
            BackupStep::CopyVolume { .. } => Some("copy"),
            BackupStep::Resume { .. } => Some("resume"),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, vec!["quiesce", "copy", "resume"]);
}

/// The rule that matters most: a container that was not chosen is not
/// touched, whatever it would do for the copy.
#[test]
fn a_container_outside_the_selection_is_never_stopped_and_the_plan_says_so() {
    let state = engine(vec![
        with(running("web"), &[volume("uploads")]),
        with(running("worker"), &[volume("uploads")]),
    ]);
    let plan = plan(&state, &only(&["web"]));

    assert_eq!(quiesced(&plan), vec![vec!["web".to_string()]]);
    assert!(
        !everything_touched(&plan).contains("worker"),
        "an unselected container appears in a stop or start: {}",
        everything_touched(&plan)
    );
    assert_eq!(copied(&plan), vec!["uploads"], "the volume is still backed up");
    assert_eq!(
        consistency(&plan, "uploads"),
        VolumeConsistency::Live,
        "and honestly labelled: something was writing to it"
    );
    assert_eq!(
        plan.warnings,
        vec![Warning::VolumeSharedWithUnselected {
            volume: "uploads".into(),
            container: "worker".into()
        }]
    );
    assert!(plan.warnings[0].message().contains("left running"), "{}", plan.warnings[0].message());
}

/// A reader does not make a copy inconsistent, so it is left alone — selected
/// or not.
#[test]
fn a_container_that_only_reads_a_volume_is_not_interrupted() {
    let state = engine(vec![
        with(running("db"), &[volume("data")]),
        with(running("exporter"), &[read_only("data")]),
        with(running("outsider"), &[read_only("data")]),
    ]);
    let plan = plan(&state, &only(&["db", "exporter"]));
    assert_eq!(quiesced(&plan), vec![vec!["db".to_string()]]);
    assert_eq!(consistency(&plan, "data"), VolumeConsistency::Stopped);
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
}

/// What depends on the database goes down before it and comes up after it.
#[test]
fn restart_order_honours_compose_depends_on() {
    let state = engine(vec![
        started(
            service(
                with(running("shop-web-1"), &[volume("shop_uploads")]),
                "shop",
                "web",
                &["db", "cache"],
            ),
            "2026-12-01T10:00:02Z",
        ),
        started(
            service(
                with(running("shop-worker-1"), &[volume("shop_uploads")]),
                "shop",
                "worker",
                &["db"],
            ),
            "2026-12-01T10:00:03Z",
        ),
        started(
            service(with(running("shop-db-1"), &[volume("shop_pgdata")]), "shop", "db", &[]),
            "2026-12-01T10:00:00Z",
        ),
        started(
            service(with(running("shop-cache-1"), &[volume("shop_cache")]), "shop", "cache", &[]),
            "2026-12-01T10:00:01Z",
        ),
    ]);
    let options = BackupOptions { grouping: Grouping::ComposeProject, ..everything() };
    let plan = plan(&state, &options);

    assert_eq!(
        resumed(&plan),
        vec![vec![
            "shop-db-1".to_string(),
            "shop-cache-1".to_string(),
            "shop-web-1".to_string(),
            "shop-worker-1".to_string()
        ]],
        "dependencies first, then the order they originally came up in"
    );
    let mut stop = resumed(&plan)[0].clone();
    stop.reverse();
    assert_eq!(quiesced(&plan), vec![stop], "and stopped in exactly the reverse");

    // What restore needs to do the same: the edges are in the plan.
    let web = plan.containers.iter().find(|c| c.name == "shop-web-1").expect("web");
    assert_eq!(web.depends_on, vec!["shop/cache", "shop/db"]);
}

/// The same ordering from the older ways of saying "needs".
#[test]
fn links_and_shared_network_namespaces_order_restarts_too() {
    let mut app = with(running("app"), &[volume("shared")]);
    app.network_container = Some("id-vpn".into());
    let mut legacy = with(running("legacy"), &[volume("shared")]);
    legacy.links = vec!["app".into()];
    let vpn = started(with(running("vpn"), &[volume("shared")]), "2026-12-01T12:00:00Z");
    // vpn started *last* by the clock, and still has to come up first.
    let plan = plan(&engine(vec![legacy, app, vpn]), &everything());
    assert_eq!(
        resumed(&plan),
        vec![vec!["vpn".to_string(), "app".to_string(), "legacy".to_string()]]
    );
}

/// A circle cannot be ordered. It is planned anyway, and said.
#[test]
fn containers_that_depend_on_each_other_in_a_circle_are_still_planned() {
    let mut a = with(running("a"), &[volume("shared")]);
    a.links = vec!["b".into()];
    let mut b = with(running("b"), &[volume("shared")]);
    b.links = vec!["a".into()];
    let plan = plan(&engine(vec![b, a]), &everything());
    assert_eq!(resumed(&plan), vec![vec!["a".to_string(), "b".to_string()]]);
    assert_eq!(codes(&plan), vec!["dependency_cycle"]);
}

/// By default only what writes to a copied volume is interrupted: the web
/// server of a project keeps serving while its database is copied.
#[test]
fn only_what_writes_to_a_copied_volume_is_interrupted() {
    let containers = vec![
        service(running("shop-web-1"), "shop", "web", &["db"]),
        service(with(running("shop-db-1"), &[volume("shop_pgdata")]), "shop", "db", &[]),
    ];
    let by_volume = plan(&engine(containers.clone()), &everything());
    assert_eq!(quiesced(&by_volume), vec![vec!["shop-db-1".to_string()]]);
    assert_eq!(by_volume.estimate.interrupted, vec!["shop-db-1"]);

    // Asked to treat the project as one thing, both go down together.
    let whole = BackupOptions { grouping: Grouping::ComposeProject, ..everything() };
    let by_project = plan(&engine(containers), &whole);
    assert_eq!(
        quiesced(&by_project),
        vec![vec!["shop-web-1".to_string(), "shop-db-1".to_string()]]
    );
}

/// Unrelated containers are separate groups, and the first is running again
/// before the second is stopped.
#[test]
fn unrelated_containers_are_interrupted_one_group_at_a_time() {
    let state = engine(vec![
        with(running("alpha"), &[volume("a-data")]),
        with(running("beta"), &[volume("b-data")]),
    ]);
    let plan = plan(&state, &everything());
    let shape: Vec<String> = plan
        .steps
        .iter()
        .filter_map(|s| match s {
            BackupStep::Quiesce { group, .. } => Some(format!("stop {group}")),
            BackupStep::CopyVolume { volume, .. } => Some(format!("copy {volume}")),
            BackupStep::Resume { group, .. } => Some(format!("start {group}")),
            _ => None,
        })
        .collect();
    assert_eq!(shape, vec!["stop 0", "copy a-data", "start 0", "stop 1", "copy b-data", "start 1"]);
}

/// Downtime is the volume copy and nothing else.
#[test]
fn everything_slow_happens_before_anything_is_stopped_and_the_manifest_is_last() {
    let state = engine(vec![
        service(with(running("shop-db-1"), &[volume("shop_pgdata")]), "shop", "db", &[]),
        with(running("solo"), &[volume("solo-data")]),
    ]);
    let plan = plan(&state, &everything());
    let first_stop =
        plan.steps.iter().position(|s| matches!(s, BackupStep::Quiesce { .. })).expect("a stop");
    for (i, step) in plan.steps.iter().enumerate() {
        let before = matches!(
            step,
            BackupStep::RecordContainer { .. }
                | BackupStep::RecordNetwork { .. }
                | BackupStep::CopyComposeFiles { .. }
                | BackupStep::ExportImage { .. }
        );
        if before {
            assert!(i < first_stop, "{step:?} is after the first stop");
        }
    }
    assert_eq!(plan.steps.last(), Some(&BackupStep::WriteManifest));
    assert_eq!(plan.steps.iter().filter(|s| matches!(s, BackupStep::WriteManifest)).count(), 1);
    assert_eq!(plan.networks, vec!["shop_default"]);
    assert_eq!(plan.compose.len(), 1);
    assert_eq!(
        plan.compose[0].files,
        vec![("compose".to_string(), "/work/shop/compose.yaml".to_string())]
    );
}

/// "Copy while it runs" does not apply to a database.
#[test]
fn a_database_is_stopped_even_when_the_job_says_pause_or_live() {
    let mut db = with(running("db"), &[volume("pgdata")]);
    db.image_ref = "postgres:16-alpine".into();
    let app = with(running("app"), &[volume("files")]);
    let state = engine(vec![db, app]);

    for asked in [Consistency::Pause, Consistency::Live] {
        let options = BackupOptions { consistency: asked, ..everything() };
        let plan = plan(&state, &options);
        assert!(matches!(how(&plan, "db"), Some(Quiesce::Stop { .. })), "{asked:?}");
        assert_eq!(consistency(&plan, "pgdata"), VolumeConsistency::Stopped);
        assert!(codes(&plan).contains(&"database_stopped"), "{:?}", plan.warnings);
    }

    // The other container got what was asked for.
    let live = plan(&state, &BackupOptions { consistency: Consistency::Live, ..everything() });
    assert_eq!(how(&live, "app"), None);
    assert_eq!(consistency(&live, "files"), VolumeConsistency::Live);
    assert!(codes(&live).contains(&"copied_while_running"));

    // And the user can turn the rule off, with their eyes open.
    let off = BackupOptions {
        consistency: Consistency::Live,
        always_stop_databases: false,
        ..everything()
    };
    let plan = plan(&state, &off);
    assert!(quiesced(&plan).is_empty());
    assert_eq!(consistency(&plan, "pgdata"), VolumeConsistency::Live);

    // With Stop asked for anyway, there is nothing to remark on.
    assert!(
        !codes(&plan_backup(&state, &everything(), TargetOs::Linux)).contains(&"database_stopped")
    );
}

/// `--rm` means the engine deletes it when it stops. A backup must never
/// destroy the thing it is backing up.
#[test]
fn a_container_the_engine_would_delete_on_stop_is_paused_never_stopped() {
    let mut scratch = with(running("scratch"), &[volume("work")]);
    scratch.auto_remove = true;
    scratch.image_ref = "postgres:16".into();
    let mut state = engine(vec![scratch]);

    let plan = plan(&state, &everything());
    assert_eq!(how(&plan, "scratch"), Some(Quiesce::Pause), "even though it is a database");
    assert_eq!(consistency(&plan, "work"), VolumeConsistency::Paused);
    assert_eq!(codes(&plan), vec!["auto_remove_not_stopped"]);

    // On an engine that cannot pause there is nothing safe left to do to it.
    state.engine.can_pause = false;
    let plan = plan_backup(&state, &everything(), TargetOs::Linux);
    assert!(quiesced(&plan).is_empty(), "{:?}", plan.steps);
    assert_eq!(consistency(&plan, "work"), VolumeConsistency::Live);
    assert_eq!(codes(&plan), vec!["auto_remove_not_stopped", "copied_while_running"]);
}

#[test]
fn an_engine_that_cannot_pause_stops_instead_and_says_so() {
    let mut state = engine(vec![with(running("app"), &[volume("files")])]);
    state.engine.can_pause = false;
    let options = BackupOptions { consistency: Consistency::Pause, ..everything() };
    let plan = plan(&state, &options);
    assert!(matches!(how(&plan, "app"), Some(Quiesce::Stop { .. })));
    assert_eq!(codes(&plan), vec!["pause_unavailable"]);

    state.engine.can_pause = true;
    let plan = plan_backup(&state, &options, TargetOs::Linux);
    assert_eq!(how(&plan, "app"), Some(Quiesce::Pause));
    assert_eq!(consistency(&plan, "files"), VolumeConsistency::Paused);
    assert_eq!(plan.containers[0].applied, Applied::Paused);
}

/// A container that was not running is not started afterwards, because it is
/// never in a resume step to begin with.
#[test]
fn a_container_that_was_not_running_is_left_exactly_as_it_was() {
    let mut stopped = with(running("stopped"), &[volume("old-data")]);
    stopped.state = RunState::Stopped;
    let mut frozen = with(running("frozen"), &[volume("frozen-data")]);
    frozen.state = RunState::Paused;
    let plan = plan(&engine(vec![stopped, frozen]), &everything());

    assert!(quiesced(&plan).is_empty() && resumed(&plan).is_empty(), "{:?}", plan.steps);
    assert_eq!(copied(&plan), vec!["frozen-data", "old-data"]);
    assert_eq!(consistency(&plan, "old-data"), VolumeConsistency::Stopped);
    assert_eq!(
        consistency(&plan, "frozen-data"),
        VolumeConsistency::Paused,
        "paused by somebody else is as good as paused by us, and not ours to undo"
    );
    assert!(plan.containers.iter().all(|c| c.applied == Applied::Nothing));
    assert!(plan.estimate.interrupted.is_empty());
}

/// A folder on the host belongs to a folder job. It is recorded, named the
/// way the user knows it, and not copied.
#[test]
fn a_bind_mounted_folder_is_recorded_and_not_copied() {
    let state = engine(vec![with(
        running("web"),
        &[bind("/mnt/c/work/site/html", "/usr/share/nginx/html"), volume("cache")],
    )]);
    let plan = plan(&state, &everything());
    assert_eq!(copied(&plan), vec!["cache"]);
    assert_eq!(
        plan.warnings,
        vec![Warning::BindMountNotIncluded {
            container: "web".into(),
            source: "/mnt/c/work/site/html".into(),
            destination: "/usr/share/nginx/html".into(),
            host_path: Some(r"C:\work\site\html".into()),
        }]
    );
    let message = plan.warnings[0].message();
    assert!(message.contains(r"C:\work\site\html") && message.contains("folder job"), "{message}");

    let manifest =
        plan.manifest(&state, &everything(), TargetOs::Windows, "now".into(), "run".into());
    let mounts = &manifest.containers[0].mounts;
    assert_eq!((mounts[0].kind, mounts[0].included), (MountKind::Bind, false));
    assert_eq!(mounts[0].host_path.as_deref(), Some(r"C:\work\site\html"));
    assert_eq!((mounts[1].kind, mounts[1].included), (MountKind::Volume, true));
}

#[test]
fn a_path_inside_the_engines_vm_is_named_as_the_host_knows_it() {
    use TargetOs::*;
    for (source, expected) in [
        ("/mnt/c/Users/someone/project", Some(r"C:\Users\someone\project")),
        ("/run/desktop/mnt/host/d/data", Some(r"D:\data")),
        ("/host_mnt/c/work", Some(r"C:\work")),
        ("/mnt/c", Some(r"C:\")),
        ("C:\\work\\site", Some(r"C:\work\site")),
        ("C:/work/site", Some(r"C:\work\site")),
        // Inside the VM only: there is no host folder to name.
        ("/var/lib/something", None),
        ("/mnt/wsl/shared", None),
        ("/mnt/data/files", None),
    ] {
        assert_eq!(host_path_of(source, Windows).as_deref(), expected, "{source}");
    }
    assert_eq!(host_path_of("/home/someone/site", Linux).as_deref(), Some("/home/someone/site"));
    assert_eq!(
        host_path_of("/host_mnt/Users/someone/site", MacOs).as_deref(),
        Some("/Users/someone/site")
    );
    assert_eq!(host_path_of("relative", Linux), None);
}

/// "Reference only" is a promise that a registry has the image. Where none
/// does, the image is kept whatever the job says.
#[test]
fn an_image_no_registry_has_is_kept_in_full_whatever_the_job_says() {
    let mut state = engine(vec![running("pulled"), running("built")]);
    for image in &mut state.images {
        if image.id == "sha256:built" {
            image.pullable = false;
            image.digests.clear();
        }
    }
    let reference_only = BackupOptions { images: ImageMode::ReferenceOnly, ..everything() };
    let plan = plan(&state, &reference_only);
    let exported: Vec<&str> = plan
        .steps
        .iter()
        .filter_map(|s| match s {
            BackupStep::ExportImage { reference, .. } => Some(reference.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(exported, vec!["example/built:1"]);
    assert_eq!(
        plan.warnings,
        vec![Warning::ImageCannotBePulled { image: "example/built:1".into(), kept: true }]
    );

    // With images off entirely, it says what that costs.
    let none = BackupOptions { images: ImageMode::None, ..everything() };
    let plan = plan_backup(&state, &none, TargetOs::Linux);
    assert!(!plan.steps.iter().any(|s| matches!(s, BackupStep::ExportImage { .. })));
    assert_eq!(
        plan.warnings,
        vec![Warning::ImageCannotBePulled { image: "example/built:1".into(), kept: false }]
    );
    assert!(plan.warnings[0].message().contains("cannot be restored"));

    // In full mode there is nothing to say: everything is kept.
    assert!(plan_backup(&state, &everything(), TargetOs::Linux).warnings.is_empty());
}

#[test]
fn an_image_shared_by_two_containers_is_exported_once() {
    let mut a = running("a");
    let mut b = running("b");
    a.image_id = "sha256:same".into();
    b.image_id = "sha256:same".into();
    a.image_ref = "example/app:1".into();
    b.image_ref = "example/app:1".into();
    let plan = plan(&engine(vec![a, b]), &everything());
    assert_eq!(
        plan.steps.iter().filter(|s| matches!(s, BackupStep::ExportImage { .. })).count(),
        1
    );
    assert_eq!(plan.estimate.image_bytes, 50 * 1024 * 1024);
}

/// The engine lists containers in whatever order it likes. The plan does not
/// care.
#[test]
fn the_same_engine_listed_in_another_order_gives_the_same_plan() {
    let mut containers = vec![
        service(
            with(running("shop-web-1"), &[volume("shop_uploads"), bind("/mnt/c/a", "/a")]),
            "shop",
            "web",
            &["db"],
        ),
        service(with(running("shop-db-1"), &[volume("shop_pgdata")]), "shop", "db", &[]),
        with(running("solo"), &[volume("solo-data"), volume("shop_uploads")]),
        with(running("outsider"), &[volume("shop_pgdata")]),
        with(running("other-outsider"), &[volume("shop_pgdata")]),
    ];
    let options = BackupOptions {
        select: vec![Selector::ComposeProject("shop".into()), Selector::Container("solo".into())],
        ..BackupOptions::default()
    };
    let forward = plan(&engine(containers.clone()), &options);
    containers.reverse();
    let backward = plan(&engine(containers.clone()), &options);
    containers.swap(0, 2);
    let shuffled = plan(&engine(containers), &options);
    assert_eq!(forward, backward);
    assert_eq!(forward, shuffled);
    assert_eq!(
        forward.warnings.iter().filter(|w| w.code() == "volume_shared_with_unselected").count(),
        2
    );
}

/// A job whose container has been deleted still runs, and says what it could
/// not find — it does not fail, and it does not silently back up nothing.
#[test]
fn a_selection_that_matches_nothing_is_reported_not_fatal() {
    let state = engine(vec![with(running("web"), &[volume("uploads")])]);
    let options = BackupOptions {
        select: vec![
            Selector::Container("web".into()),
            Selector::Container("deleted-last-week".into()),
            Selector::ComposeProject("gone".into()),
        ],
        ..BackupOptions::default()
    };
    let plan = plan(&state, &options);
    assert_eq!(plan.containers.len(), 1);
    assert_eq!(codes(&plan), vec!["selector_matched_nothing", "selector_matched_nothing"]);
    assert!(plan.warnings[0].message().contains("deleted-last-week"));
    assert!(
        plan.warnings[0].message().contains("Earlier backups"),
        "{}",
        plan.warnings[0].message()
    );

    // Nothing selected at all is an empty plan that still writes a manifest.
    let nothing = plan_backup(&state, &BackupOptions::default(), TargetOs::Linux);
    assert_eq!(nothing.steps, vec![BackupStep::WriteManifest]);
}

/// A container can be chosen by its place in a project, which survives the
/// container being recreated under a new id and name.
#[test]
fn a_compose_service_is_selected_by_identity_not_by_id() {
    let mut renamed =
        service(with(running("custom-name"), &[volume("shop_pgdata")]), "shop", "db", &[]);
    renamed.id = "a-brand-new-id".into();
    let state = engine(vec![renamed, service(running("shop-web-1"), "shop", "web", &[])]);

    for selector in [
        Selector::Container("shop/db".into()),
        Selector::Container("custom-name".into()),
        Selector::ComposeService { project: "shop".into(), service: "db".into() },
    ] {
        let options = BackupOptions { select: vec![selector.clone()], ..BackupOptions::default() };
        let plan = plan(&state, &options);
        assert_eq!(plan.containers.len(), 1, "{selector:?}");
        assert_eq!(plan.containers[0].identity, "shop/db");
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    }
}

#[test]
fn a_windows_container_is_left_out_with_a_reason() {
    let mut windows = with(running("iis"), &[volume("sites")]);
    windows.platform_os = "windows".into();
    let plan = plan(&engine(vec![windows, running("linux-one")]), &everything());
    assert_eq!(
        plan.containers.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        vec!["linux-one"]
    );
    assert!(copied(&plan).is_empty());
    assert_eq!(codes(&plan), vec!["windows_container_skipped"]);
}

/// The container's author knows how long it needs better than a default does.
#[test]
fn a_containers_own_stop_timeout_wins_over_the_jobs() {
    let mut slow = with(running("slow"), &[volume("a")]);
    slow.stop_timeout = Some(120);
    let quick = with(running("quick"), &[volume("b")]);
    let options = BackupOptions { stop_timeout_secs: 45, ..everything() };
    let plan = plan(&engine(vec![slow, quick]), &options);
    assert_eq!(how(&plan, "slow"), Some(Quiesce::Stop { timeout_secs: 120 }));
    assert_eq!(how(&plan, "quick"), Some(Quiesce::Stop { timeout_secs: 45 }));
    assert_eq!(plan.estimate.worst_case_stop_secs, 165);
}

/// "Excluding volumes": nothing is copied, so nothing is stopped.
#[test]
fn without_volumes_nothing_is_interrupted() {
    let state = engine(vec![with(running("db"), &[volume("pgdata")])]);
    let options = BackupOptions { volumes: VolumeMode::None, ..everything() };
    let plan = plan(&state, &options);
    assert!(quiesced(&plan).is_empty() && copied(&plan).is_empty());
    assert!(plan.steps.iter().any(|s| matches!(s, BackupStep::RecordContainer { .. })));
    assert!(plan.steps.iter().any(|s| matches!(s, BackupStep::ExportImage { .. })));

    let manifest = plan.manifest(&state, &options, TargetOs::Linux, "now".into(), "run".into());
    assert!(!manifest.containers[0].mounts[0].included);
    assert!(manifest.volumes.is_empty());
}

#[test]
fn volumes_can_be_chosen_by_name_and_left_out_per_container() {
    let state = engine(vec![
        with(running("app"), &[volume("data"), volume("cache")]),
        with(running("other"), &[volume("logs")]),
    ]);
    let chosen = BackupOptions { volumes: VolumeMode::Only(vec!["data".into()]), ..everything() };
    let plan_chosen = plan(&state, &chosen);
    assert_eq!(copied(&plan_chosen), vec!["data"]);
    assert_eq!(quiesced(&plan_chosen), vec![vec!["app".to_string()]], "other has nothing copied");

    let mut skipping = everything();
    skipping.overrides.insert(
        "app".into(),
        ContainerOverride { skip_volumes: vec!["cache".into()], ..ContainerOverride::default() },
    );
    assert_eq!(copied(&plan(&state, &skipping)), vec!["data", "logs"]);
}

#[test]
fn one_container_can_be_treated_differently_from_the_rest() {
    let state = engine(vec![
        with(running("careful"), &[volume("a")]),
        with(running("busy"), &[volume("b")]),
    ]);
    let mut options = everything();
    options.overrides.insert(
        "busy".into(),
        ContainerOverride {
            consistency: Some(Consistency::Pause),
            images: Some(ImageMode::None),
            ..ContainerOverride::default()
        },
    );
    let plan = plan(&state, &options);
    assert!(matches!(how(&plan, "careful"), Some(Quiesce::Stop { .. })));
    assert_eq!(how(&plan, "busy"), Some(Quiesce::Pause));
    let archived: Vec<(&str, bool)> =
        plan.images.iter().map(|i| (i.reference.as_str(), i.archive)).collect();
    assert_eq!(archived, vec![("example/busy:1", false), ("example/careful:1", true)]);
}

/// A volume nobody selected mounts can still be backed up, under the same
/// rule: whatever writes to it is not ours to stop.
#[test]
fn an_extra_volume_is_copied_and_one_that_is_gone_is_reported() {
    let mut state = engine(vec![with(running("writer"), &[volume("orphan")])]);
    state.volumes.push(VolumeFacts {
        name: "idle".into(),
        driver: "local".into(),
        ..VolumeFacts::default()
    });
    let options = BackupOptions {
        select: Vec::new(),
        extra_volumes: vec!["orphan".into(), "idle".into(), "missing".into()],
        ..BackupOptions::default()
    };
    let plan = plan(&state, &options);
    assert_eq!(copied(&plan), vec!["idle", "orphan"]);
    assert!(quiesced(&plan).is_empty());
    assert_eq!(consistency(&plan, "idle"), VolumeConsistency::Stopped);
    assert_eq!(consistency(&plan, "orphan"), VolumeConsistency::Live);
    assert_eq!(codes(&plan), vec!["volume_not_found", "volume_shared_with_unselected"]);
    assert_eq!(plan.estimate.unknown_sizes, 1, "idle has no size");
}

#[test]
fn the_estimate_adds_up_what_is_known_and_counts_what_is_not() {
    let mut state = engine(vec![
        with(running("a"), &[volume("one"), volume("two")]),
        with(running("b"), &[volume("three")]),
    ]);
    state.volumes[0].size = None;
    state.images[1].size = None;
    state.containers[0].writable_layer_bytes = Some(200 * 1024 * 1024);
    let plan = plan(&state, &everything());
    assert_eq!(plan.estimate.volume_bytes, 200 * 1024 * 1024);
    assert_eq!(plan.estimate.image_bytes, 50 * 1024 * 1024);
    assert_eq!(plan.estimate.staging_bytes, 250 * 1024 * 1024);
    assert_eq!(plan.estimate.unknown_sizes, 2);
    assert_eq!(plan.estimate.interrupted, vec!["a", "b"]);
    assert_eq!(plan.estimate.worst_case_stop_secs, 60);
    // And the data outside volumes is called out, with its size.
    assert_eq!(codes(&plan), vec!["writable_layer_not_included"]);
    assert!(plan.warnings[0].message().contains("200.0 MiB"), "{}", plan.warnings[0].message());
}

#[test]
fn a_volume_from_another_driver_is_copied_and_remarked_on() {
    let mut state = engine(vec![with(running("app"), &[volume("nfs-share")])]);
    state.volumes[0].driver = "vieux/sshfs".into();
    let plan = plan(&state, &everything());
    assert_eq!(copied(&plan), vec!["nfs-share"]);
    assert_eq!(codes(&plan), vec!["external_volume_driver"]);
}

#[test]
fn a_project_that_does_not_say_where_its_files_are_is_reported() {
    let mut c = service(running("old-app-1"), "old", "app", &[]);
    if let Some(labels) = &mut c.compose {
        labels.config_files.clear();
    }
    let plan = plan(&engine(vec![c]), &everything());
    assert_eq!(codes(&plan), vec!["compose_files_unknown"]);
    assert!(!plan.steps.iter().any(|s| matches!(s, BackupStep::CopyComposeFiles { .. })));

    let without = BackupOptions { include_compose_files: false, ..everything() };
    let state = engine(vec![service(running("shop-web-1"), "shop", "web", &[])]);
    assert!(plan_backup(&state, &without, TargetOs::Linux).compose.is_empty());
}

/// Every warning has a stable code and a sentence that names its subject.
#[test]
fn every_warning_reads_as_a_sentence_about_something() {
    let warnings = [
        Warning::SelectorMatchedNothing { selector: "the container web".into() },
        Warning::WindowsContainerSkipped { container: "web".into() },
        Warning::BindMountNotIncluded {
            container: "web".into(),
            source: "/x".into(),
            destination: "/y".into(),
            host_path: None,
        },
        Warning::VolumeSharedWithUnselected { volume: "v".into(), container: "web".into() },
        Warning::DatabaseStopped { container: "web".into(), database: "PostgreSQL" },
        Warning::AutoRemoveNotStopped { container: "web".into(), paused: true },
        Warning::AutoRemoveNotStopped { container: "web".into(), paused: false },
        Warning::PauseUnavailable { container: "web".into() },
        Warning::CopiedWhileRunning { container: "web".into() },
        Warning::ImageCannotBePulled { image: "web".into(), kept: true },
        Warning::ImageCannotBePulled { image: "web".into(), kept: false },
        Warning::WritableLayerNotIncluded { container: "web".into(), bytes: 1 },
        Warning::VolumeNotFound { volume: "web".into() },
        Warning::ExternalVolumeDriver { volume: "web".into(), driver: "d".into() },
        Warning::DependencyCycle { containers: vec!["web".into()] },
        Warning::ComposeFilesUnknown { project: "web".into() },
    ];
    for warning in &warnings {
        let message = warning.message();
        assert!(message.contains("web") || message.contains('v'), "{message}");
        assert!(message.ends_with('.'), "{message}");
        assert!(!warning.code().is_empty() && !warning.code().contains(' '));
    }
}

// --- facts from the engine's own documents -------------------------------------

/// A made-up inspect document with the awkward shapes in it.
#[test]
fn facts_are_read_from_an_inspect_document() {
    let inspect = ContainerInspect::from_value(serde_json::json!({
        "Id": "f00d",
        "Name": "/shop-web-1",
        "Image": "sha256:beef",
        "Platform": "",
        "Config": {
            "Image": "example/web:2",
            "StopTimeout": 90,
            "Labels": {
                "com.docker.compose.project": "shop",
                "com.docker.compose.service": "web",
                "com.docker.compose.container-number": "1",
                "com.docker.compose.depends_on": "db:service_healthy:false"
            }
        },
        "HostConfig": {
            "AutoRemove": false,
            "NetworkMode": "container:abc123",
            "Links": ["/shop-db-1:/shop-web-1/db"],
            "VolumesFrom": ["data-holder:ro"],
            "PortBindings": { "80/tcp": [{ "HostIp": "", "HostPort": "8080" }] }
        },
        "State": { "Running": true, "Paused": false, "StartedAt": "2026-12-01T10:00:00.5Z" },
        "Mounts": [
            { "Type": "volume", "Name": "shop_uploads", "Destination": "/uploads", "RW": true },
            { "Type": "bind", "Source": "/mnt/c/work/shop", "Destination": "/app", "RW": false },
            { "Type": "tmpfs", "Destination": "/tmp" }
        ],
        "NetworkSettings": { "Networks": { "shop_default": { "NetworkID": "n1" } } }
    }))
    .expect("reads");

    let facts = ContainerFacts::from_inspect(&inspect, Some(4096));
    assert_eq!(facts.name, "shop-web-1");
    assert_eq!(facts.identity(), "shop/web");
    assert_eq!(facts.state, RunState::Running);
    assert_eq!(facts.platform_os, "linux", "an engine that leaves it out runs Linux containers");
    assert_eq!(facts.stop_timeout, Some(90));
    assert_eq!(facts.links, vec!["shop-db-1"]);
    assert_eq!(facts.network_container.as_deref(), Some("abc123"));
    assert_eq!(facts.volumes_from, vec!["data-holder"]);
    assert_eq!(facts.published_ports, vec![8080]);
    assert_eq!(facts.networks, vec!["shop_default"]);
    assert_eq!(facts.writable_layer_bytes, Some(4096));
    assert_eq!(
        facts.mounts.iter().map(|m| m.kind).collect::<Vec<_>>(),
        vec![MountKind::Volume, MountKind::Bind, MountKind::Tmpfs]
    );
    assert_eq!(facts.compose.as_ref().map(|c| c.depends_on.clone()), Some(vec!["db".to_string()]));

    // Never started: the engine reports the year 1, which is not a time.
    let never = ContainerInspect::from_value(serde_json::json!({
        "Id": "x", "Name": "/x", "State": { "Running": false, "StartedAt": "0001-01-01T00:00:00Z" }
    }))
    .expect("reads");
    let facts = ContainerFacts::from_inspect(&never, None);
    assert_eq!((facts.state, facts.started_at), (RunState::Stopped, None));

    // A `compose run` container is not "the web service".
    let oneoff = ContainerInspect::from_value(serde_json::json!({
        "Id": "y", "Name": "/shop-web-run-1a2b",
        "Config": { "Labels": {
            "com.docker.compose.project": "shop",
            "com.docker.compose.service": "web",
            "com.docker.compose.oneoff": "True"
        } }
    }))
    .expect("reads");
    assert_eq!(ContainerFacts::from_inspect(&oneoff, None).identity(), "shop-web-run-1a2b");
}

// --- the manifest a plan produces -----------------------------------------------

fn shop() -> EngineState {
    let mut web = service(running("shop-web-1"), "shop", "web", &["db"]);
    web.published_ports = vec![8080];
    web.mounts = vec![bind("/mnt/c/work/shop/html", "/html")];
    let mut db = service(with(running("shop-db-1"), &[volume("shop_pgdata")]), "shop", "db", &[]);
    db.image_ref = "postgres:16".into();
    engine(vec![web, db])
}

fn shop_manifest(options: &BackupOptions) -> Manifest {
    let state = shop();
    plan(&state, options).manifest(
        &state,
        options,
        TargetOs::Windows,
        "2026-12-10T09:00:00Z".into(),
        "run-1".into(),
    )
}

/// The manifest has to list a backup's contents after the containers are
/// gone, so everything a list shows is in it.
#[test]
fn the_manifest_can_show_a_backup_without_the_engine() {
    let manifest = shop_manifest(&everything());
    let read = Manifest::parse(&manifest.to_bytes()).expect("round trip");
    assert_eq!(read, manifest);

    let db = read.container("shop/db").expect("by identity");
    assert_eq!(db.name, "shop-db-1");
    assert_eq!(db.image_ref, "postgres:16");
    assert_eq!(db.database.as_deref(), Some("PostgreSQL"));
    assert_eq!(db.state, RunState::Running);
    assert_eq!(db.applied, Applied::Stopped);
    assert_eq!(
        db.compose.as_ref().map(|c| (c.project.as_str(), c.service.as_str())),
        Some(("shop", "db"))
    );
    assert!(db.image_key.is_some());

    let web = read.container("shop/web").expect("by identity");
    assert_eq!(web.depends_on, vec!["shop/db"]);
    assert_eq!(web.published_ports, vec![8080]);
    assert_eq!(web.applied, Applied::Nothing, "it has no volume, so it was never interrupted");

    let volume = read.volume("shop_pgdata").expect("volume");
    assert_eq!(volume.consistency, VolumeConsistency::Stopped);
    assert_eq!(volume.used_by, vec!["shop/db"]);
    assert_eq!(volume.capture, CAPTURE_ENGINE_ARCHIVE);

    assert_eq!(read.engine.product, "Docker Engine");
    assert_eq!(read.networks[0].name, "shop_default");
    assert_eq!(read.compose[0].project, "shop");
    assert_eq!(
        read.compose[0].files[0].stored.as_deref(),
        Some(format!("compose/{}/files/0-compose.yaml", part_key("shop")).as_str())
    );
    assert_eq!(read.warnings.len(), 1);
    assert_eq!(read.warnings[0].code, "bind_mount_not_included");
    assert_eq!(read.summary(), "2 containers (shop), 1 volume, 2 images");
    assert_eq!(read.options["consistency"], "stop");
}

/// Keys are derived from names, so a volume lands at the same path in every
/// snapshot — which is what lets the repository deduplicate it.
#[test]
fn a_part_has_the_same_path_in_every_snapshot() {
    let first = shop_manifest(&everything());
    let second = shop_manifest(&BackupOptions { consistency: Consistency::Pause, ..everything() });
    assert_eq!(first.volumes[0].key, second.volumes[0].key);
    assert_eq!(first.volumes[0].key, part_key("shop_pgdata"));
    assert_eq!(first.containers[0].key, second.containers[0].key);
    assert_eq!(first.images[0].key, second.images[0].key);
}

// --- restore ---------------------------------------------------------------------

fn empty_engine() -> EngineState {
    let mut state = EngineState::default();
    state.engine.arch = "amd64".into();
    state
}

fn restore(manifest: &Manifest, target: &EngineState, options: &RestoreOptions) -> RestorePlan {
    plan_restore(manifest, target, options)
}

fn names_of(plan: &RestorePlan) -> Vec<String> {
    plan.steps
        .iter()
        .map(|s| match s {
            RestoreStep::LoadImage { reference, .. } => format!("load {reference}"),
            RestoreStep::PullImage { reference } => format!("pull {reference}"),
            RestoreStep::CreateNetwork { name, .. } => format!("network {name}"),
            RestoreStep::StopContainer { name, .. } => format!("stop {name}"),
            RestoreStep::RemoveContainer { name, .. } => format!("remove {name}"),
            RestoreStep::RemoveVolume { name } => format!("delete volume {name}"),
            RestoreStep::CreateVolume { name, .. } => format!("volume {name}"),
            RestoreStep::RestoreVolume { into, .. } => format!("fill {into}"),
            RestoreStep::CreateContainer { name, .. } => format!("create {name}"),
            RestoreStep::StartContainer { name } => format!("start {name}"),
        })
        .collect()
}

/// A new machine: everything is put back under its own name, in an order
/// that works, and nothing needs deciding.
#[test]
fn onto_an_empty_engine_everything_comes_back_under_its_own_name() {
    let manifest = shop_manifest(&everything());
    let options = RestoreOptions { start: true, ..RestoreOptions::default() };
    let plan = restore(&manifest, &empty_engine(), &options);

    assert_eq!(
        names_of(&plan),
        vec![
            "load postgres:16",
            "load example/shop-web-1:1",
            "network shop_default",
            "volume shop_pgdata",
            "fill shop_pgdata",
            "create shop-db-1",
            "create shop-web-1",
            "start shop-db-1",
            "start shop-web-1",
        ]
    );
    assert!(plan.conflicts.is_empty(), "{:?}", plan.conflicts);
    assert!(!plan.destructive && !plan.blocked);
    assert!(plan.left_stopped.is_empty());
}

/// Without being asked, nothing is started.
#[test]
fn a_restore_does_not_start_anything_unless_asked() {
    let manifest = shop_manifest(&everything());
    let plan = restore(&manifest, &empty_engine(), &RestoreOptions::default());
    assert!(!plan.steps.iter().any(|s| matches!(s, RestoreStep::StartContainer { .. })));
    assert!(plan.steps.iter().any(|s| matches!(s, RestoreStep::CreateContainer { .. })));
}

/// The default, on the machine the backup came from: the originals are all
/// still there and running, and none of them is touched.
#[test]
fn as_new_beside_the_originals_touches_nothing_that_exists() {
    let manifest = shop_manifest(&everything());
    let target = shop();
    let options = RestoreOptions { start: true, ..RestoreOptions::default() };
    let plan = restore(&manifest, &target, &options);

    assert_eq!(
        names_of(&plan),
        vec![
            "volume shop_pgdata-restored",
            "fill shop_pgdata-restored",
            "create shop-db-1-restored",
            "create shop-web-1-restored",
            "start shop-db-1-restored",
        ],
        "images and network are already there; the web container's port is taken"
    );
    assert!(!plan.destructive && !plan.blocked);
    assert!(!plan.steps.iter().any(RestoreStep::is_destructive));
    assert_eq!(plan.left_stopped, vec!["shop-web-1-restored"]);
    assert!(plan.conflicts.contains(&Conflict::PortInUse {
        port: 8080,
        container: "shop-web-1-restored".into(),
        held_by: "shop-web-1".into()
    }));
    assert!(plan.conflicts.contains(&Conflict::VolumeRenamed {
        from: "shop_pgdata".into(),
        to: "shop_pgdata-restored".into()
    }));

    // The restored database is pointed at the restored volume, not the live one.
    let db = plan
        .steps
        .iter()
        .find_map(|s| match s {
            RestoreStep::CreateContainer { name, volumes, .. } if name == "shop-db-1-restored" => {
                Some(volumes.clone())
            }
            _ => None,
        })
        .expect("db is created");
    assert_eq!(db.get("shop_pgdata").map(String::as_str), Some("shop_pgdata-restored"));
}

#[test]
fn a_taken_port_can_be_published_somewhere_else_instead() {
    let manifest = shop_manifest(&everything());
    let mut remap = BTreeMap::new();
    remap.insert(8080u16, 8081u16);
    let options = RestoreOptions {
        start: true,
        ports: PortHandling::Remap(remap),
        ..RestoreOptions::default()
    };
    let plan = restore(&manifest, &shop(), &options);
    assert!(plan.left_stopped.is_empty());
    assert!(names_of(&plan).contains(&"start shop-web-1-restored".to_string()));
    assert!(!plan.conflicts.iter().any(|c| matches!(c, Conflict::PortInUse { .. })));
    let ports = plan
        .steps
        .iter()
        .find_map(|s| match s {
            RestoreStep::CreateContainer { name, ports, .. } if name == "shop-web-1-restored" => {
                Some(ports.clone())
            }
            _ => None,
        })
        .expect("web is created");
    assert_eq!(ports.get(&8080), Some(&8081));

    // Remapped onto another taken port is still a clash.
    let mut onto_taken = BTreeMap::new();
    onto_taken.insert(8080u16, 9000u16);
    let mut target = shop();
    target.containers.push({
        let mut other = running("other");
        other.published_ports = vec![9000];
        other
    });
    let options = RestoreOptions {
        start: true,
        ports: PortHandling::Remap(onto_taken),
        ..RestoreOptions::default()
    };
    assert_eq!(restore(&manifest, &target, &options).left_stopped, vec!["shop-web-1-restored"]);
}

#[test]
fn a_suffix_that_is_also_taken_gets_a_number() {
    let taken: BTreeSet<String> =
        ["db", "db-restored", "db-restored-2"].iter().map(|s| s.to_string()).collect();
    assert_eq!(free_name("web", "-restored", &taken), "web");
    assert_eq!(free_name("db", "-restored", &taken), "db-restored-3");
    assert_eq!(free_name("db", "", &taken), "db-2");
    assert_eq!(free_name("db", "-copy", &taken), "db-copy");
}

/// Replace is the one mode that removes things, and every step that does is
/// marked.
#[test]
fn replace_removes_what_is_there_and_marks_every_step_that_does() {
    let manifest = shop_manifest(&everything());
    let options =
        RestoreOptions { mode: RestoreMode::Replace, start: true, ..RestoreOptions::default() };
    let plan = restore(&manifest, &shop(), &options);

    assert_eq!(
        names_of(&plan),
        vec![
            // What depends on the database goes before it, and everything
            // is stopped before anything is removed.
            "stop shop-web-1",
            "stop shop-db-1",
            "remove shop-web-1",
            "remove shop-db-1",
            "delete volume shop_pgdata",
            "volume shop_pgdata",
            "fill shop_pgdata",
            "create shop-db-1",
            "create shop-web-1",
            "start shop-db-1",
            "start shop-web-1",
        ]
    );
    assert!(plan.destructive && !plan.blocked);
    assert_eq!(plan.steps.iter().filter(|s| s.is_destructive()).count(), 5);
    assert!(plan
        .conflicts
        .contains(&Conflict::ContainerWillBeRemoved { name: "shop-db-1".into() }));
    assert!(plan.conflicts.contains(&Conflict::VolumeWillBeDeleted { name: "shop_pgdata".into() }));
    assert!(
        !plan.conflicts.iter().any(|c| matches!(c, Conflict::PortInUse { .. })),
        "the port's holder is the container being replaced"
    );

    // Onto an empty engine, replace has nothing to remove and is not
    // destructive.
    let fresh = restore(&manifest, &empty_engine(), &options);
    assert!(!fresh.destructive);
}

/// A volume cannot be replaced under a container that is staying. That is a
/// decision for a person, not something to work around.
#[test]
fn replace_is_blocked_by_a_container_it_would_not_remove() {
    let manifest = shop_manifest(&everything());
    let mut target = shop();
    let mut admin = with(running("adminer"), &[volume("shop_pgdata")]);
    admin.state = RunState::Stopped;
    target.containers.push(admin);
    let options = RestoreOptions { mode: RestoreMode::Replace, ..RestoreOptions::default() };
    let plan = restore(&manifest, &target, &options);

    assert!(plan.blocked);
    let blocking: Vec<&Conflict> = plan.conflicts.iter().filter(|c| c.is_blocking()).collect();
    assert_eq!(
        blocking,
        vec![&Conflict::VolumeInUseByOther {
            volume: "shop_pgdata".into(),
            container: "adminer".into()
        }]
    );
    assert!(blocking[0].message().contains("restore as new"), "{}", blocking[0].message());
    assert!(!names_of(&plan).iter().any(|s| s.contains("shop_pgdata")), "{:?}", names_of(&plan));
    assert!(!names_of(&plan).iter().any(|s| s.contains("adminer")));
}

#[test]
fn volumes_only_and_images_only_do_only_that() {
    let manifest = shop_manifest(&everything());
    let volumes = RestoreOptions { scope: RestoreScope::VolumesOnly, ..RestoreOptions::default() };
    assert_eq!(
        names_of(&restore(&manifest, &empty_engine(), &volumes)),
        vec!["volume shop_pgdata", "fill shop_pgdata"]
    );
    // Beside the original, under a new name; the running database is untouched.
    assert_eq!(
        names_of(&restore(&manifest, &shop(), &volumes)),
        vec!["volume shop_pgdata-restored", "fill shop_pgdata-restored"]
    );
    // Over the original while its container exists: refused, with the reason.
    let over = RestoreOptions {
        scope: RestoreScope::VolumesOnly,
        mode: RestoreMode::Replace,
        ..RestoreOptions::default()
    };
    let plan = restore(&manifest, &shop(), &over);
    assert!(plan.blocked && plan.steps.is_empty(), "{:?}", plan.steps);
    // Over a volume nothing refers to: deleted and refilled, and marked.
    let mut orphaned = empty_engine();
    orphaned.volumes.push(VolumeFacts { name: "shop_pgdata".into(), ..VolumeFacts::default() });
    let plan = restore(&manifest, &orphaned, &over);
    assert_eq!(
        names_of(&plan),
        vec!["delete volume shop_pgdata", "volume shop_pgdata", "fill shop_pgdata"]
    );
    assert!(plan.destructive && !plan.blocked);

    let images = RestoreOptions { scope: RestoreScope::ImagesOnly, ..RestoreOptions::default() };
    assert_eq!(
        names_of(&restore(&manifest, &empty_engine(), &images)),
        vec!["load postgres:16", "load example/shop-web-1:1"]
    );
}

#[test]
fn one_container_can_be_restored_with_just_its_own_parts() {
    let manifest = shop_manifest(&everything());
    let options =
        RestoreOptions { only: Some(vec!["shop/db".into()]), ..RestoreOptions::default() };
    assert_eq!(
        names_of(&restore(&manifest, &empty_engine(), &options)),
        vec![
            "load postgres:16",
            "network shop_default",
            "volume shop_pgdata",
            "fill shop_pgdata",
            "create shop-db-1"
        ]
    );
    let web_only =
        RestoreOptions { only: Some(vec!["shop/web".into()]), ..RestoreOptions::default() };
    assert!(!names_of(&restore(&manifest, &empty_engine(), &web_only))
        .iter()
        .any(|s| s.contains("pgdata")));
}

/// An image that was only referenced has to come from its registry — by
/// digest, because the tag may have moved since.
#[test]
fn an_image_kept_by_reference_is_pulled_by_digest() {
    let options = BackupOptions { images: ImageMode::ReferenceOnly, ..everything() };
    let manifest = shop_manifest(&options);
    assert!(manifest.images.iter().all(|i| !i.archived && i.pullable));

    let plan = restore(&manifest, &empty_engine(), &RestoreOptions::default());
    assert_eq!(
        &names_of(&plan)[..2],
        &["pull postgres@sha256:feed", "pull example/shop-web-1@sha256:feed"]
    );
    assert!(!plan.blocked);
    assert_eq!(
        plan.conflicts.iter().filter(|c| matches!(c, Conflict::ImageMustBePulled { .. })).count(),
        2
    );

    // Already here: nothing to pull.
    let plan = restore(&manifest, &shop(), &RestoreOptions::default());
    assert!(!names_of(&plan).iter().any(|s| s.starts_with("pull")));
}

/// A backup made without images of an image nobody else has cannot recreate
/// that container, and says so before starting — while restoring the rest.
#[test]
fn a_container_whose_image_is_nowhere_blocks_the_restore_and_is_not_created() {
    let state = {
        let mut state = shop();
        for image in &mut state.images {
            if image.references.iter().any(|r| r.starts_with("example/")) {
                image.pullable = false;
                image.digests.clear();
            }
        }
        state
    };
    let options = BackupOptions { images: ImageMode::None, ..everything() };
    let manifest = plan(&state, &options).manifest(
        &state,
        &options,
        TargetOs::Linux,
        "now".into(),
        "run".into(),
    );
    let plan = restore(&manifest, &empty_engine(), &RestoreOptions::default());

    assert!(plan.blocked);
    assert!(plan.conflicts.contains(&Conflict::ImageMissing {
        reference: "example/shop-web-1:1".into(),
        container: "shop-web-1".into()
    }));
    let steps = names_of(&plan);
    assert!(steps.contains(&"pull postgres@sha256:feed".to_string()), "{steps:?}");
    assert!(steps.contains(&"create shop-db-1".to_string()));
    assert!(!steps.contains(&"create shop-web-1".to_string()));
}

/// Loading an image takes its tag. If the tag now belongs to another image,
/// loading would quietly re-point it.
#[test]
fn a_tag_that_now_names_another_image_is_not_taken_from_it_without_asking() {
    let manifest = shop_manifest(&everything());
    let mut target = empty_engine();
    target.images.push(ImageFacts {
        id: "sha256:a-newer-postgres".into(),
        references: vec!["postgres:16".into()],
        pullable: true,
        ..ImageFacts::default()
    });

    let as_new = restore(&manifest, &target, &RestoreOptions::default());
    assert!(!names_of(&as_new).contains(&"load postgres:16".to_string()));
    assert!(as_new
        .conflicts
        .contains(&Conflict::ImageTagMoved { reference: "postgres:16".into(), loaded: false }));
    assert!(!as_new.blocked);

    let replace = RestoreOptions { mode: RestoreMode::Replace, ..RestoreOptions::default() };
    let replaced = restore(&manifest, &target, &replace);
    assert!(names_of(&replaced).contains(&"load postgres:16".to_string()));
    assert!(replaced
        .conflicts
        .contains(&Conflict::ImageTagMoved { reference: "postgres:16".into(), loaded: true }));
}

#[test]
fn an_existing_network_is_used_and_a_different_address_range_is_remarked_on() {
    let manifest = shop_manifest(&everything());
    let mut target = empty_engine();
    target.networks.push(NetworkFacts {
        name: "shop_default".into(),
        subnets: vec!["10.9.0.0/24".into()],
        ..NetworkFacts::default()
    });
    let plan = restore(&manifest, &target, &RestoreOptions::default());
    assert!(!names_of(&plan).iter().any(|s| s.starts_with("network")));
    assert_eq!(
        plan.conflicts,
        vec![Conflict::NetworkSubnetDiffers {
            network: "shop_default".into(),
            saved: vec!["172.20.0.0/16".into()],
            existing: vec!["10.9.0.0/24".into()],
        }]
    );
    assert!(!plan.blocked);
}

#[test]
fn a_different_kind_of_engine_is_remarked_on_before_anything_runs() {
    let manifest = shop_manifest(&everything());
    let mut arm = empty_engine();
    arm.engine.arch = "arm64".into();
    let plan = restore(&manifest, &arm, &RestoreOptions::default());
    assert_eq!(
        plan.conflicts,
        vec![Conflict::EngineDiffers { saved: "linux/amd64".into(), now: "linux/arm64".into() }]
    );
    assert!(plan.conflicts[0].message().contains("may not run"));
    assert!(!plan.blocked, "a warning: emulation exists");
}

/// What the backup knew about its own quality is said again at restore.
#[test]
fn a_volume_that_was_copied_live_says_so_when_it_is_restored() {
    let options = BackupOptions {
        consistency: Consistency::Live,
        always_stop_databases: false,
        ..everything()
    };
    let manifest = shop_manifest(&options);
    let plan = restore(&manifest, &empty_engine(), &RestoreOptions::default());
    assert_eq!(
        plan.conflicts,
        vec![Conflict::VolumeWasCopiedLive { volume: "shop_pgdata".into() }]
    );

    let mut newer = shop_manifest(&everything());
    newer.version = VERSION_AFTER_THIS_ONE;
    let plan = restore(&newer, &empty_engine(), &RestoreOptions::default());
    assert_eq!(plan.conflicts, vec![Conflict::FromNewerVersion]);
    assert!(!plan.blocked);
}

const VERSION_AFTER_THIS_ONE: u32 = crate::containers::manifest::VERSION + 1;

/// Creation order follows what was recorded, not the alphabet.
#[test]
fn containers_are_recreated_in_the_order_they_depend_on_each_other() {
    let state = engine(vec![
        service(running("app-api-1"), "app", "api", &["zdb"]),
        service(with(running("app-zdb-1"), &[volume("app_data")]), "app", "zdb", &[]),
    ]);
    let manifest = plan(&state, &everything()).manifest(
        &state,
        &everything(),
        TargetOs::Linux,
        "now".into(),
        "run".into(),
    );
    let options = RestoreOptions { start: true, ..RestoreOptions::default() };
    let steps = names_of(&restore(&manifest, &empty_engine(), &options));
    let position =
        |s: &str| steps.iter().position(|x| x == s).unwrap_or_else(|| panic!("{s} in {steps:?}"));
    assert!(position("create app-zdb-1") < position("create app-api-1"));
    assert!(position("start app-zdb-1") < position("start app-api-1"));
}

#[test]
fn every_conflict_reads_as_a_sentence_and_only_two_kinds_block() {
    let conflicts = [
        Conflict::ContainerRenamed { from: "a".into(), to: "b".into() },
        Conflict::VolumeRenamed { from: "a".into(), to: "b".into() },
        Conflict::ContainerWillBeRemoved { name: "a".into() },
        Conflict::VolumeWillBeDeleted { name: "a".into() },
        Conflict::VolumeInUseByOther { volume: "a".into(), container: "b".into() },
        Conflict::PortInUse { port: 80, container: "a".into(), held_by: "b".into() },
        Conflict::NetworkSubnetDiffers { network: "a".into(), saved: vec![], existing: vec![] },
        Conflict::ImageTagMoved { reference: "a".into(), loaded: true },
        Conflict::ImageTagMoved { reference: "a".into(), loaded: false },
        Conflict::ImageMustBePulled { reference: "a".into() },
        Conflict::ImageMissing { reference: "a".into(), container: "b".into() },
        Conflict::EngineDiffers { saved: "a".into(), now: "b".into() },
        Conflict::VolumeWasCopiedLive { volume: "a".into() },
        Conflict::FromNewerVersion,
    ];
    for conflict in &conflicts {
        assert!(conflict.message().ends_with('.'), "{}", conflict.message());
    }
    let blocking: Vec<&Conflict> = conflicts.iter().filter(|c| c.is_blocking()).collect();
    assert_eq!(blocking.len(), 2);
}

/// A backup made without its volumes names them all the same. Restored
/// beside the original, the new container would be attached to the volume
/// the original is using — so it is not created, and the plan says why.
#[test]
fn a_container_is_never_attached_to_an_existing_volume_the_backup_does_not_hold() {
    let options = BackupOptions { volumes: VolumeMode::None, ..everything() };
    let manifest = shop_manifest(&options);
    assert!(manifest.volumes.is_empty(), "the backup holds no volume");

    // Beside the originals: refused, and the database is not created.
    let plan = restore(&manifest, &shop(), &RestoreOptions::default());
    assert!(plan.blocked, "{:?}", plan.conflicts);
    assert!(plan.conflicts.contains(&Conflict::VolumeSharedWithExisting {
        volume: "shop_pgdata".into(),
        container: "shop-db-1".into(),
    }));
    assert!(
        !names_of(&plan).iter().any(|s| s.starts_with("create shop-db-1")),
        "{:?}",
        names_of(&plan)
    );
    assert!(!plan.destructive);

    // Replacing it: the volume on the engine stays, and the plan says so.
    let replace = RestoreOptions { mode: RestoreMode::Replace, ..RestoreOptions::default() };
    let plan = restore(&manifest, &shop(), &replace);
    assert!(!plan.blocked, "{:?}", plan.conflicts);
    assert!(plan.conflicts.contains(&Conflict::VolumeKeptAsIs {
        volume: "shop_pgdata".into(),
        container: "shop-db-1".into(),
    }));
    assert!(!names_of(&plan).iter().any(|s| s == "delete volume shop_pgdata"));
    assert!(names_of(&plan).iter().any(|s| s == "create shop-db-1"));

    // Onto an engine that has no such volume: the engine makes an empty one.
    let plan = restore(&manifest, &empty_engine(), &RestoreOptions::default());
    assert!(!plan.blocked, "{:?}", plan.conflicts);
    assert!(plan.conflicts.contains(&Conflict::VolumeStartsEmpty {
        volume: "shop_pgdata".into(),
        container: "shop-db-1".into(),
    }));
    assert!(names_of(&plan).iter().any(|s| s == "create shop-db-1"));
}

#[test]
fn a_name_the_engine_invented_is_told_from_one_a_person_chose() {
    assert!(is_anonymous_volume_name(&"0a".repeat(32)));
    assert!(!is_anonymous_volume_name("shop_pgdata"));
    assert!(!is_anonymous_volume_name(&"0a".repeat(31)));
    assert!(!is_anonymous_volume_name(&"zz".repeat(32)));
}
