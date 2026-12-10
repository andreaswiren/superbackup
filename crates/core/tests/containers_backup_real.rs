//! A containers backup against the engine on this machine — on throwaway
//! resources only, and only when asked for.
//!
//! Everything else about the backup is tested against a pretend engine
//! (`containers_backup.rs`). This is the one place the executor meets a real
//! one, and it is `#[ignore]`d: a plain `cargo test` never runs it.
//!
//! ```text
//! cargo test -p superbackup-core --test containers_backup_real -- --ignored --nocapture
//! ```
//!
//! # What this test may touch
//!
//! - **Nothing that was already on the engine is started, stopped, paused,
//!   removed, read from or written to.** Before and after, the test records
//!   the state of every other container (status, when it last started and
//!   finished, how often it has restarted), the name of every other volume
//!   and the id of every image, and fails if any of it differs.
//! - What it acts on is what it created: one volume and one container, named
//!   `sbtest-<random>-…`, labelled `superbackup.test=1`, from the `alpine`
//!   image, with no network. The helper the backup creates to read the
//!   volume is named and labelled the same way and is made from `alpine` too,
//!   so no image is built on the engine either.
//! - They are removed afterwards by the id or name the engine returned when
//!   each was created, by requests that first read the label back from the
//!   engine. Nothing is removed by a pattern or a prune.
//! - No image is pulled. If `alpine` is not on the engine the test stops and
//!   says so.
//! - The staging folder and the journal are in a temporary directory. No
//!   configuration, vault or repository of this machine is opened, and no
//!   kopia is run.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::json;
use superbackup_core::containers::backup::{
    self, back_up, BackupRequest, Engine, HelperOptions, Limits,
};
use superbackup_core::containers::docker::{Client, EngineError, TargetOs};
use superbackup_core::containers::host::{Host, SystemHost};
use superbackup_core::containers::journal::Journal;
use superbackup_core::containers::manifest::{self, Manifest, VolumeConsistency};
use superbackup_core::containers::plan::{
    BackupOptions, Consistency, ImageMode, Selector, VolumeMode,
};
use superbackup_core::engine::CancelToken;

const TEST_LABEL: &str = "superbackup.test";
const IMAGE: &str = "alpine";
/// Stands in for a password in the container's environment.
const SECRET: &str = "sbtest-not-a-real-secret-7f3a";
const MARKER: &str = "written-by-the-throwaway-container";

/// The first engine that answers.
async fn the_engine() -> Engine {
    let found = SystemHost::new(false).discover();
    let mut tried = Vec::new();
    for (candidate, endpoint) in found.usable() {
        match Client::connect(endpoint.clone()).await {
            Ok(client) => {
                return Engine {
                    client,
                    url: endpoint.url(),
                    context: candidate.context.clone(),
                    product: candidate.product,
                    label: candidate.label.clone(),
                }
            }
            Err(e) => tried.push(format!("{} ({endpoint}): {e}", candidate.label)),
        }
    }
    panic!("no container engine answered. Tried: {tried:#?}");
}

/// Everything on the engine that is not ours, in a form that can be compared.
async fn everything_else(client: &Client, ours: &str) -> BTreeMap<String, String> {
    let mut seen = BTreeMap::new();
    for container in client.containers(true).await.expect("list containers") {
        if container.names.iter().any(|n| n.trim_start_matches('/').starts_with(ours)) {
            continue;
        }
        let inspect = client.inspect_container(&container.id).await.expect("inspect");
        let state = &inspect.raw["State"];
        seen.insert(
            format!("container {}", container.id),
            format!(
                "{} started {} finished {} restarts {}",
                state["Status"],
                state["StartedAt"],
                state["FinishedAt"],
                inspect.raw["RestartCount"]
            ),
        );
    }
    for volume in client.volumes().await.expect("list volumes") {
        if !volume.name.starts_with(ours) {
            seen.insert(format!("volume {}", volume.name), volume.driver.clone());
        }
    }
    for image in client.images().await.expect("list images") {
        seen.insert(format!("image {}", image.id), String::new());
    }
    seen
}

fn started_at(raw: &serde_json::Value) -> String {
    raw["State"]["StartedAt"].as_str().unwrap_or_default().to_string()
}

/// Every file under `folder`, as text, but for `skip`.
fn read_all_but(folder: &Path, skip: &Path, into: &mut String) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            read_all_but(&path, skip, into);
        } else if path != skip {
            if let Ok(bytes) = std::fs::read(&path) {
                into.push_str(&String::from_utf8_lossy(&bytes));
            }
        }
    }
}

/// The backup itself, and what it must have done. Returns instead of
/// panicking so that the caller always gets to clean up.
async fn exercise(
    engine: &Engine,
    root: &Path,
    tag: &str,
    container_id: &str,
    container: &str,
    volume: &str,
) -> Result<(), String> {
    let client = &engine.client;
    client.start(container_id).await.map_err(|e| format!("starting {container}: {e}"))?;
    // Long enough for one `echo` to have happened.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let before = client.inspect_container(container_id).await.map_err(|e| e.to_string())?;
    if !before.details.state.running {
        return Err(format!("{container} is not running, so there is nothing to stop"));
    }

    let staging = root.join("staging");
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let journal = Journal::at(root.join("journal.jsonl"));
    let options = BackupOptions {
        select: vec![Selector::Container(container.to_string())],
        images: ImageMode::ReferenceOnly,
        volumes: VolumeMode::All,
        consistency: Consistency::Stop,
        stop_timeout_secs: 5,
        ..BackupOptions::default()
    };
    let started = std::time::Instant::now();
    let done = back_up(BackupRequest {
        engine,
        options: &options,
        host: TargetOs::host(),
        staging: &staging,
        journal: &journal,
        run_id: uuid::Uuid::new_v4().to_string(),
        journal_tags: BTreeMap::new(),
        cancel: CancelToken::new(),
        notify: backup::quiet(),
        limits: Limits::default(),
        helper: HelperOptions {
            image: Some(IMAGE.to_string()),
            name_prefix: format!("{tag}-helper"),
            labels: BTreeMap::from([(TEST_LABEL.to_string(), "1".to_string())]),
        },
        free_bytes: None,
    })
    .await
    .map_err(|e| format!("the backup failed: {e}"))?;
    println!(
        "backed up in {:.1} s: {}; {} bytes staged; warnings {:?}; notes {:?}",
        started.elapsed().as_secs_f32(),
        done.manifest.summary(),
        done.bytes,
        done.warnings,
        done.notes
    );

    // It is running again, and it was really stopped in between.
    let after = client.inspect_container(container_id).await.map_err(|e| e.to_string())?;
    if !after.details.state.running {
        return Err(format!("{container} was left stopped"));
    }
    if started_at(&after.raw) == started_at(&before.raw) {
        return Err(format!("{container} was never stopped: it has been up since the same moment"));
    }
    if !journal.recover().map_err(|e| e.to_string())?.is_empty() {
        return Err("the journal still says something is stopped".to_string());
    }
    let helpers: Vec<String> = client
        .containers_labelled(TEST_LABEL, "1")
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|c| c.id != container_id)
        .flat_map(|c| c.names)
        .collect();
    if !helpers.is_empty() {
        return Err(format!("a helper was left on the engine: {helpers:?}"));
    }

    // What is in the folder.
    let on_disk = std::fs::read(staging.join("manifest.json")).map_err(|e| e.to_string())?;
    let manifest = Manifest::parse(&on_disk).map_err(|e| e.to_string())?;
    let record =
        manifest.volume(volume).ok_or_else(|| format!("{volume} is not in the manifest"))?;
    if record.consistency != VolumeConsistency::Stopped {
        return Err(format!("{volume} was copied as {:?}", record.consistency));
    }
    let archive = staging.join(manifest::paths::volume(&record.key));
    let file = std::fs::File::open(&archive)
        .map_err(|e| format!("{} is not there: {e}", archive.display()))?;
    let mut found = None;
    let mut names = Vec::new();
    let mut tar = tar::Archive::new(file);
    for entry in tar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let name = entry.path().map_err(|e| e.to_string())?.display().to_string();
        if name.ends_with("marker.txt") {
            let mut text = String::new();
            entry.read_to_string(&mut text).map_err(|e| e.to_string())?;
            found = Some(text);
        }
        names.push(name);
    }
    println!("the volume's archive holds {names:?}");
    match found {
        Some(text) if text.trim() == MARKER => {}
        other => {
            return Err(format!("the file the container wrote is not in the archive: {other:?}"))
        }
    }

    // The environment is in the inspect document, and nowhere else.
    let identity = manifest.containers.first().ok_or("no container in the manifest")?;
    let inspect = staging.join(manifest::paths::container_inspect(&identity.key));
    let document = std::fs::read_to_string(&inspect)
        .map_err(|e| format!("{} is not there: {e}", inspect.display()))?;
    if !document.contains(SECRET) {
        return Err("the inspect document does not hold the container's environment".to_string());
    }
    let mut rest = String::new();
    read_all_but(&staging, &inspect, &mut rest);
    read_all_but(root, &inspect, &mut rest);
    if rest.contains(SECRET) {
        return Err("an environment value is somewhere other than the inspect document".to_string());
    }
    let said = format!(
        "{:?} {:?} {} {:?}",
        done.warnings,
        done.notes,
        manifest.summary(),
        manifest.tags()
    );
    if said.contains(SECRET) {
        return Err("an environment value is in what the run reports".to_string());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a real container engine and creates throwaway resources on it; see this file's notes"]
async fn a_throwaway_container_and_its_volume_are_backed_up_and_nothing_else_is_touched() {
    let engine = the_engine().await;
    let client = engine.client.clone();
    // Never pull: if the image is not here, there is no test.
    if let Err(e) = client.inspect_image(IMAGE).await {
        panic!(
            "this test uses the `{IMAGE}` image and does not pull it. It is not on this engine \
             ({e}). Pull it yourself if you want to run this."
        );
    }
    let tag = format!("sbtest-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let container = format!("{tag}-db");
    let volume = format!("{tag}-data");
    let root: PathBuf = std::env::temp_dir().join(format!("{tag}-backup"));
    std::fs::create_dir_all(&root).expect("a temporary folder");
    println!("engine: {} ({})", engine.label, engine.url);
    println!("this test creates and acts on {container} and {volume}, and nothing else");

    let before = everything_else(&client, &tag).await;

    let labels = BTreeMap::from([(TEST_LABEL.to_string(), "1".to_string())]);
    client.create_volume(&volume, &labels).await.expect("create the volume");
    let body = json!({
        "Image": IMAGE,
        "Cmd": ["sh", "-c", format!("echo {MARKER} > /data/marker.txt; exec sleep 300")],
        "Env": [format!("SBTEST_PASSWORD={SECRET}")],
        "Labels": { TEST_LABEL: "1" },
        "NetworkDisabled": true,
        // `sleep` as the first process ignores a polite request to stop.
        "StopSignal": "SIGKILL",
        "HostConfig": {
            "NetworkMode": "none",
            "RestartPolicy": { "Name": "no" },
            "Binds": [format!("{volume}:/data")],
        },
    });
    let created = client.create_container(Some(&container), &body).await;

    let outcome = match &created {
        Ok(id) => exercise(&engine, &root, &tag, id, &container, &volume).await,
        Err(e) => Err(format!("creating {container}: {e}")),
    };

    // Clean up first — by the id and the name the engine gave, after reading
    // each label back — and only then say how it went.
    let mut left = Vec::new();
    for ours in client.containers_labelled(TEST_LABEL, "1").await.unwrap_or_default() {
        if !ours.names.iter().any(|n| n.trim_start_matches('/').starts_with(&tag)) {
            continue;
        }
        let _ = client.stop(&ours.id, 1).await;
        match client.remove_labelled_container(&ours.id, TEST_LABEL, "1").await {
            Ok(()) | Err(EngineError::NotFound { .. }) => {}
            Err(e) => left.push(format!("container {:?}: {e}", ours.names)),
        }
    }
    match client.remove_labelled_volume(&volume, TEST_LABEL, "1").await {
        Ok(()) | Err(EngineError::NotFound { .. }) => {}
        Err(e) => left.push(format!("volume {volume}: {e}")),
    }
    let _ = std::fs::remove_dir_all(&root);
    assert!(left.is_empty(), "could not remove what this test created: {left:#?}");

    let after = everything_else(&client, &tag).await;
    println!("{} other containers, volumes and images compared before and after", before.len());
    assert_eq!(before, after, "something this test did not create has changed");

    if let Err(why) = outcome {
        panic!("{why}");
    }
}
