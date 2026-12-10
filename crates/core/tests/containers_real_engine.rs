//! The Engine API client against a real engine.
//!
//! **Every test here is `#[ignore]`d.** `cargo test` does not run them, CI
//! has no engine to run them against, and nothing else in the suite needs
//! one. They exist to answer the questions a pretend engine cannot: does a
//! real one accept the upload this client streams, does it hand a volume
//! back byte for byte, does removing a helper leave the volume alone.
//!
//! Run them on purpose, on a machine whose engine you are willing to have a
//! few small things created in and removed from:
//!
//! ```text
//! cargo test -p superbackup-core --test containers_real_engine -- --ignored --test-threads=1
//! ```
//!
//! # What these tests may touch
//!
//! Only what they made. The rules, which the code below keeps to:
//!
//! - Everything created is named `sbtest-<random>-…` and labelled
//!   `superbackup.test=1`.
//! - Everything is removed by the id or name returned when it was created,
//!   through requests that first check the engine says it carries that
//!   label. Nothing is ever removed by a pattern, a filter or a prune.
//! - Nothing that was already there is started, stopped, paused, renamed or
//!   written to. Existing containers and volumes are only listed and
//!   inspected.
//! - No image is pulled or built. The tests use `alpine`, and stop with an
//!   explanation if it is not already on the machine.
//! - Clean-up runs whether the test passed or not, and a test that could not
//!   clean up fails saying exactly what is left.
//!
//! The engine is the one a `docker` command would reach (`DOCKER_HOST`,
//! `DOCKER_CONTEXT`, the current context). Set
//! `SUPERBACKUP_TEST_DOCKER_HOST` to point somewhere else.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::json;
use superbackup_core::containers::docker::stream::LogSource;
use superbackup_core::containers::docker::{
    discover, helper_body, Client, Endpoint, EngineError, HelperSpec, LogOptions, Outcome, TargetOs,
};

const TEST_LABEL: &str = "superbackup.test";
const IMAGE: &str = "alpine";

/// A connection, and a list of everything this test created.
struct Sandbox {
    client: Client,
    /// `sbtest-<random>`: the start of every name.
    tag: String,
    containers: Vec<String>,
    volumes: Vec<String>,
}

type Step<T = ()> = Result<T, String>;

fn said(what: &str) -> impl Fn(EngineError) -> String + '_ {
    move |e| format!("{what}: {e}")
}

fn test_labels() -> BTreeMap<String, String> {
    BTreeMap::from([(TEST_LABEL.to_string(), "1".to_string())])
}

impl Sandbox {
    async fn open() -> Sandbox {
        let client = connect().await;
        // Never pull: if the image is not here, there is no test.
        if let Err(e) = client.inspect_image(IMAGE).await {
            panic!(
                "these tests use the `{IMAGE}` image and do not pull it. It is not on this \
                 engine ({e}). Pull it yourself if you want to run them."
            );
        }
        let tag = format!("sbtest-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        println!("everything this test creates is named {tag}-…");
        Sandbox { client, tag, containers: Vec::new(), volumes: Vec::new() }
    }

    fn name(&self, suffix: &str) -> String {
        format!("{}-{suffix}", self.tag)
    }

    async fn volume(&mut self, suffix: &str) -> Step<String> {
        let name = self.name(suffix);
        let made = self
            .client
            .create_volume(&name, &test_labels())
            .await
            .map_err(said("create volume"))?;
        self.volumes.push(made.name.clone());
        Ok(made.name)
    }

    /// A helper on `volume`, named and labelled as this test's.
    async fn helper(&mut self, suffix: &str, volume: &str, read_only: bool) -> Step<String> {
        let spec = HelperSpec {
            run_id: self.tag.clone(),
            image: IMAGE.into(),
            volume: volume.into(),
            read_only,
            labels: test_labels(),
        };
        let body = helper_body(&spec).map_err(said("helper body"))?;
        let name = self.name(suffix);
        let id = self
            .client
            .create_container(Some(&name), &body)
            .await
            .map_err(said("create helper"))?;
        self.containers.push(id.clone());
        Ok(id)
    }

    async fn container(&mut self, suffix: &str, command: &[&str]) -> Step<String> {
        let body = json!({
            "Image": IMAGE,
            "Cmd": command,
            "Labels": test_labels(),
            "NetworkDisabled": true,
            "HostConfig": { "NetworkMode": "none", "RestartPolicy": { "Name": "no" } },
        });
        let name = self.name(suffix);
        let id = self
            .client
            .create_container(Some(&name), &body)
            .await
            .map_err(said("create container"))?;
        self.containers.push(id.clone());
        Ok(id)
    }

    /// Remove exactly what was created, containers first. Returns what could
    /// not be removed.
    async fn clean_up(self) -> Vec<String> {
        let mut left = Vec::new();
        for id in self.containers.iter().rev() {
            match self.client.remove_labelled_container(id, TEST_LABEL, "1").await {
                Ok(()) | Err(EngineError::NotFound { .. }) => {}
                Err(e) => left.push(format!("container {id}: {e}")),
            }
        }
        for name in self.volumes.iter().rev() {
            match self.client.remove_labelled_volume(name, TEST_LABEL, "1").await {
                Ok(()) | Err(EngineError::NotFound { .. }) => {}
                Err(e) => left.push(format!("volume {name}: {e}")),
            }
        }
        left
    }
}

/// Finish a test: clean up first, then say how it went.
async fn finish(sandbox: Sandbox, outcome: Step) {
    let tag = sandbox.tag.clone();
    let left = sandbox.clean_up().await;
    assert!(
        left.is_empty(),
        "could not remove everything this test created (names start with {tag}): {left:#?}"
    );
    if let Err(why) = outcome {
        panic!("{why}");
    }
}

async fn connect() -> Client {
    if let Ok(address) = std::env::var("SUPERBACKUP_TEST_DOCKER_HOST") {
        let endpoint = Endpoint::parse(&address).expect("SUPERBACKUP_TEST_DOCKER_HOST parses");
        return Client::connect(endpoint).await.expect("the engine named there answers");
    }
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_default();
    let found = discover(&env, &home, TargetOs::host());
    let mut tried = Vec::new();
    for (candidate, endpoint) in found.usable() {
        match Client::connect(endpoint.clone()).await {
            Ok(client) => return client,
            Err(e) => tried.push(format!("{} ({endpoint}): {e}", candidate.label)),
        }
    }
    panic!("no container engine answered. Tried: {tried:#?}");
}

/// A small tree with the things a volume has in it: nested folders, an empty
/// file, a file bigger than one upload chunk, a name with a space, a mode
/// that is not the default.
fn sample_tree() -> Vec<(&'static str, Vec<u8>, u32)> {
    let big: Vec<u8> =
        (0..300_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    vec![
        ("hello.txt", b"hello from a test\n".to_vec(), 0o644),
        ("empty", Vec::new(), 0o600),
        ("data/nested/deeper/big.bin", big, 0o640),
        ("data/with space.txt", b"spaces are ordinary\n".to_vec(), 0o644),
        ("bin/run.sh", b"#!/bin/sh\necho ok\n".to_vec(), 0o755),
    ]
}

fn tar_of(files: &[(&'static str, Vec<u8>, u32)]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for (path, bytes, mode) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(*mode);
        header.set_uid(1000);
        header.set_gid(1000);
        header.set_mtime(1_796_860_000);
        header.set_cksum();
        builder
            .append_data(&mut header, path, bytes.as_slice())
            .expect("append to an in-memory tar");
    }
    builder.into_inner().expect("finish an in-memory tar")
}

/// Regular files in a tar: path (without a leading `./`) to contents, mode
/// and owner.
fn files_in(tar_bytes: &[u8]) -> BTreeMap<String, (Vec<u8>, u32, u64)> {
    let mut out = BTreeMap::new();
    let mut archive = tar::Archive::new(tar_bytes);
    for entry in archive.entries().expect("a tar") {
        let mut entry = entry.expect("an entry");
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path().expect("a path").to_string_lossy().replace('\\', "/");
        let path = path.trim_start_matches("./").to_string();
        let mode = entry.header().mode().expect("a mode") & 0o7777;
        let uid = entry.header().uid().expect("a uid");
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).expect("contents");
        out.insert(path, (bytes, mode, uid));
    }
    out
}

async fn archive_of(client: &Client, helper: &str) -> Step<Vec<u8>> {
    let mut stream = client.helper_archive(helper).await.map_err(said("archive"))?;
    let mut bytes = Vec::new();
    stream.copy_to(&mut bytes).await.map_err(said("reading the archive"))?;
    Ok(bytes)
}

// ---------------------------------------------------------------------------

/// Looks, and touches nothing: every listing parses on this engine, and
/// every container it has can be inspected.
#[tokio::test]
#[ignore = "needs a real container engine; see this file's notes"]
async fn a_real_engine_can_be_read_from_end_to_end() {
    let client = connect().await;
    let version = client.version().await.expect("version");
    let info = client.info().await.expect("info");
    let containers = client.containers(true).await.expect("containers");
    let images = client.images().await.expect("images");
    let volumes = client.volumes().await.expect("volumes");
    let networks = client.networks().await.expect("networks");
    let usage = client.disk_usage().await.expect("disk usage");

    for container in &containers {
        let inspect = client.inspect_container(&container.id).await.expect("inspect");
        assert!(inspect.raw.is_object());
        assert_eq!(inspect.details.id, container.id);
        assert_eq!(inspect.name(), container.name());
    }
    for volume in volumes.iter().take(5) {
        assert_eq!(
            client.inspect_volume(&volume.name).await.expect("inspect volume").name,
            volume.name
        );
    }
    assert!(networks.iter().any(|n| n.is_builtin()), "an engine has its built-in networks");

    // Counts only: what is on the machine is nobody else's business.
    println!(
        "engine {} (API {}, speaking {}), {}: {} containers, {} images, {} volumes ({} measured), \
         {} networks, pause {}",
        version.version,
        client.advertised_api_version(),
        client.api_version(),
        client.endpoint(),
        containers.len(),
        images.len(),
        volumes.len(),
        usage.volumes.iter().filter(|v| usage.volume_size(&v.name).is_some()).count(),
        networks.len(),
        if info.can_pause() { "available" } else { "unavailable" },
    );
}

/// The whole point: a volume's contents go in, come out, go into another
/// volume and come out again the same — through containers that never run.
#[tokio::test]
#[ignore = "needs a real container engine; see this file's notes"]
async fn a_volume_survives_the_round_trip_through_never_started_helpers() {
    let mut sandbox = Sandbox::open().await;
    let outcome = volume_round_trip(&mut sandbox).await;
    finish(sandbox, outcome).await;
}

async fn volume_round_trip(sandbox: &mut Sandbox) -> Step {
    let client = sandbox.client.clone();
    let tree = sample_tree();
    let upload = tar_of(&tree);

    // Fill the first volume through a read-write helper.
    let first = sandbox.volume("a").await?;
    let writer = sandbox.helper("a-rw", &first, false).await?;
    client
        .helper_restore(&writer, std::io::Cursor::new(upload))
        .await
        .map_err(said("streaming a tar into the volume"))?;
    client.remove_helper(&writer).await.map_err(said("remove the writing helper"))?;

    // Removing a helper asks the engine to take the helper's anonymous
    // volumes with it. The named volume it had mounted is not one of those.
    client
        .inspect_volume(&first)
        .await
        .map_err(said("the volume is gone after its helper was removed"))?;

    // Read it back through a read-only helper.
    let reader = sandbox.helper("a-ro", &first, true).await?;
    let first_archive = archive_of(&client, &reader).await?;
    let read_back = files_in(&first_archive);
    for (path, bytes, mode) in &tree {
        let Some((got, got_mode, got_uid)) = read_back.get(*path) else {
            return Err(format!("{path} did not come back; got {:?}", read_back.keys()));
        };
        if got != bytes {
            return Err(format!("{path} came back with different contents"));
        }
        if got_mode != mode {
            return Err(format!("{path} came back with mode {got_mode:o}, not {mode:o}"));
        }
        if *got_uid != 1000 {
            return Err(format!("{path} came back owned by {got_uid}, not 1000"));
        }
    }
    if read_back.len() != tree.len() {
        return Err(format!("extra files came back: {:?}", read_back.keys()));
    }

    // A read-only helper cannot be written through.
    let refused = client.helper_restore(&reader, std::io::Cursor::new(tar_of(&tree[..1]))).await;
    if refused.is_ok() {
        return Err("a write through a read-only helper was accepted".into());
    }
    println!(
        "writing through a read-only helper: {}",
        refused.err().map(|e| e.to_string()).unwrap_or_default()
    );

    // The archive as the engine wrote it goes into a second volume, and
    // comes out of that one the same.
    let second = sandbox.volume("b").await?;
    let restorer = sandbox.helper("b-rw", &second, false).await?;
    client
        .helper_restore(&restorer, std::io::Cursor::new(first_archive.clone()))
        .await
        .map_err(said("restoring the engine's own archive"))?;
    let second_archive = archive_of(&client, &restorer).await?;
    if files_in(&second_archive) != read_back {
        return Err("the second volume does not hold what the first did".into());
    }
    println!(
        "round trip: {} files, {} bytes of tar out of the first volume, {} out of the second",
        read_back.len(),
        first_archive.len(),
        second_archive.len()
    );

    // The safety net itself, against a real engine: a container that is not
    // a helper is not removed by the helper's remover.
    let bystander = sandbox.container("bystander", &["true"]).await?;
    match client.remove_helper(&bystander).await {
        Err(EngineError::Declined(_)) => {}
        other => return Err(format!("removing a non-helper was not declined: {other:?}")),
    }
    client.inspect_container(&bystander).await.map_err(said("the bystander is gone"))?;
    Ok(())
}

/// Start, pause, resume, stop and read the log of a container this test
/// made — and learn each time whether anything actually changed.
#[tokio::test]
#[ignore = "needs a real container engine; see this file's notes"]
async fn a_throwaway_container_is_started_paused_resumed_and_stopped() {
    let mut sandbox = Sandbox::open().await;
    let outcome = lifecycle(&mut sandbox).await;
    finish(sandbox, outcome).await;
}

async fn lifecycle(sandbox: &mut Sandbox) -> Step {
    let client = sandbox.client.clone();
    let id = sandbox
        .container("run", &["sh", "-c", "echo sbtest-out; echo sbtest-err >&2; exec sleep 300"])
        .await?;
    let mut events = client.events().await.map_err(said("subscribe to events"))?;

    let expect = |what: &str, got: Outcome, want: Outcome| {
        if got == want {
            Ok(())
        } else {
            Err(format!("{what}: {got:?}, expected {want:?}"))
        }
    };

    expect("first start", client.start(&id).await.map_err(said("start"))?, Outcome::Changed)?;
    expect(
        "second start",
        client.start(&id).await.map_err(said("start again"))?,
        Outcome::AlreadySo,
    )?;

    // The engine told its subscribers.
    let heard = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            match events.next().await {
                Ok(Some(event)) if event.actor.id == id && event.action == "start" => return Ok(()),
                Ok(Some(_)) => {}
                Ok(None) => return Err("the event stream ended".to_string()),
                Err(e) => return Err(format!("the event stream failed: {e}")),
            }
        }
    })
    .await;
    match heard {
        Ok(result) => result?,
        Err(_) => return Err("no start event for the container within 15 seconds".into()),
    }
    drop(events);

    // Give the two echoes a moment, then read the log apart.
    tokio::time::sleep(Duration::from_millis(800)).await;
    let mut log = client
        .logs(&id, &LogOptions { tail: Some(20), follow: false, timestamps: false })
        .await
        .map_err(said("logs"))?;
    let (mut out, mut err) = (String::new(), String::new());
    while let Some(chunk) = log.next().await.map_err(said("reading the log"))? {
        let text = String::from_utf8_lossy(&chunk.bytes).into_owned();
        match chunk.source {
            LogSource::Stdout => out.push_str(&text),
            LogSource::Stderr => err.push_str(&text),
            LogSource::Terminal => {
                return Err("a container without a terminal logged as one".into())
            }
        }
    }
    if out.trim() != "sbtest-out" || err.trim() != "sbtest-err" {
        return Err(format!("the log came apart wrong: stdout {out:?}, stderr {err:?}"));
    }

    let inspect = client.inspect_container(&id).await.map_err(said("inspect"))?;
    if !inspect.details.state.running {
        return Err("the engine does not say the container is running".into());
    }

    if client.info().await.map_err(said("info"))?.can_pause() {
        client.pause(&id).await.map_err(said("pause"))?;
        let paused = client.inspect_container(&id).await.map_err(said("inspect"))?;
        if !paused.details.state.paused {
            return Err("paused, but the engine does not say so".into());
        }
        expect("resume", client.unpause(&id).await.map_err(said("unpause"))?, Outcome::Changed)?;
    }
    expect(
        "resuming what is not paused",
        client.unpause(&id).await.map_err(said("unpause again"))?,
        Outcome::AlreadySo,
    )?;

    expect("stop", client.stop(&id, 1).await.map_err(said("stop"))?, Outcome::Changed)?;
    expect(
        "second stop",
        client.stop(&id, 1).await.map_err(said("stop again"))?,
        Outcome::AlreadySo,
    )?;

    // And it is found by its label, which is how a crashed run's leftovers
    // would be.
    let ours = client.containers_labelled(TEST_LABEL, "1").await.map_err(said("list by label"))?;
    if !ours.iter().any(|c| c.id == id) {
        return Err("the container was not found by its label".into());
    }
    Ok(())
}
