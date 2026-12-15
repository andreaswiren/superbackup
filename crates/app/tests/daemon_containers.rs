//! Containers and WSL, through a real daemon over a real socket — and a
//! pretend engine on a loopback port, on a pretend machine.
//!
//! Nothing in this file talks to a real Docker engine, runs `wsl.exe`, or
//! reads the developer's Docker configuration. The daemon is handed a
//! [`FakeHost`] that says where "the engine" is, and that engine is
//! [`FakeDocker`], which lives in this process and remembers everything that
//! was asked of it.
//!
//! What is asserted is what an owner depends on:
//!
//! * a listing is what the engine holds, and asking for it changes nothing;
//! * **nothing an engine keeps secret crosses the socket, or reaches the
//!   activity log or the daemon's own log** — environment values, label
//!   values, the password on a command line;
//! * start, stop and restart act on exactly the one container that was named
//!   by id, and on nothing when it was named any other way;
//! * a daemon nobody is watching containers through does not talk to an
//!   engine at all, and one that is being watched says "something changed"
//!   once for a burst;
//! * `doctor` and `wsl.list` say what is so — including "I cannot see that
//!   from this account", which is not the same as "there is none".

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

#[path = "../../core/tests/containers_support/mod.rs"]
mod containers_support;

mod daemon_support;

use std::sync::Arc;
use std::time::Duration;

use containers_support::*;
use daemon_support::*;
use superbackup_core::containers::docker::endpoint::Source;
use superbackup_core::containers::docker::Endpoint;
use superbackup_core::containers::host::Account;
use superbackup_core::containers::view::{
    DistroRunState, EngineStatus, LogStreamKind, WslAvailability,
};
use superbackup_core::ipc::protocol::{CheckStatus, ContainerVerb, DoctorCheck, Reply, Request};
use superbackup_core::ipc::{Client, Subscription, Topic};
use superbackup_core::ErrorCode;

/// A daemon on a machine that is `host`.
async fn harness_on(name: &str, host: &Arc<FakeHost>) -> (Harness, Client) {
    let harness = Harness::start(name, |_config, _home| {}).await;
    harness.runtime.containers.install_host(host.clone());
    let client = harness.client().await;
    (harness, client)
}

/// Unwrap one kind of reply.
macro_rules! expect {
    ($variant:path, $reply:expr) => {
        match $reply {
            $variant(inner) => inner,
            other => panic!("expected {}, got {other:?}", stringify!($variant)),
        }
    };
}

/// The engine's secret is in no part of this reply.
fn carries_no_secret(what: &str, reply: &Reply) {
    let rendered = format!("{reply:?}");
    assert!(
        !rendered.contains(ENGINE_SECRET),
        "`{what}` carried something the engine keeps secret: {rendered}"
    );
}

/// The next "an engine's listing changed", or `None` when `limit` passes
/// without one.
async fn next_change(subscription: &mut Subscription, limit: Duration) -> Option<String> {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        match tokio::time::timeout_at(deadline, subscription.next()).await {
            Ok(Some(item)) => {
                if let Some(engine) = item.changed_engine() {
                    return Some(engine.to_string());
                }
            }
            Ok(None) | Err(_) => return None,
        }
    }
}

fn check_named<'a>(checks: &'a [DoctorCheck], id: &str) -> &'a DoctorCheck {
    checks.iter().find(|c| c.id == id).unwrap_or_else(|| {
        panic!("no `{id}` among {:?}", checks.iter().map(|c| &c.id).collect::<Vec<_>>())
    })
}

// ---------------------------------------------------------------------------
// Listings
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn listings_are_what_the_engine_holds_and_asking_changes_nothing() {
    let engine = FakeDocker::start().await;
    let host = FakeHost::with_engine(&engine);
    let (harness, client) = harness_on("ct-list", &host).await;

    let engines = expect!(
        Reply::ContainerEngines,
        harness.call(&client, Request::ContainersEngines {}).await
    );
    assert_eq!(engines.engines.len(), 1);
    let found = &engines.engines[0];
    assert_eq!(found.endpoint, engine.url());
    assert_eq!(found.context.as_deref(), Some("fake"));
    assert_eq!(found.status, EngineStatus::Ok);
    assert!(found.current, "the first engine found is the one `docker` uses");
    assert_eq!(found.version.as_deref(), Some("27.5.1"));
    assert_eq!(found.api_version.as_deref(), Some("1.47"));
    assert!(engines.docker_cli);
    assert!(!engines.service_account);

    let list = expect!(
        Reply::Containers,
        harness.call(&client, Request::ContainersList { engine: None }).await
    );
    assert_eq!(list.engine, engine.url());
    assert!(!list.truncated);
    let names: Vec<&str> = list.containers.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names.len(), 4, "stopped containers are listed too: {names:?}");
    let db = list.containers.iter().find(|c| c.id == DB_ID).expect("the database");
    assert_eq!(db.name, "shop-db-1");
    assert_eq!(db.state, "running");
    assert_eq!(db.project.as_deref(), Some("shop"));
    assert_eq!(db.service.as_deref(), Some("db"));
    assert_eq!(db.networks, vec!["shop_default".to_string()]);
    assert_eq!(db.ports.len(), 1);
    assert_eq!(db.ports[0].host_port, Some(5432));
    assert!(db.database.is_some(), "postgres is recognised as a database");
    let mount = &db.mounts[0];
    assert_eq!(mount.name.as_deref(), Some("shop_db"));
    assert_eq!(mount.source, None, "where the engine keeps a volume is not ours to pass on");
    let scratch = list.containers.iter().find(|c| c.id == SCRATCH_ID).expect("scratch");
    assert_eq!(scratch.state, "exited");
    assert_eq!(scratch.project, None);

    assert_eq!(list.projects.len(), 1);
    let project = &list.projects[0];
    assert_eq!(project.name, "shop");
    assert_eq!(project.container_ids, vec![DB_ID.to_string()]);
    assert_eq!(project.running, 1);
    assert_eq!(project.working_dir.as_deref(), Some("/work/shop"));

    let volumes = expect!(
        Reply::ContainerVolumes,
        harness.call(&client, Request::ContainersVolumes { engine: None }).await
    );
    assert_eq!(volumes.volumes.len(), 2);
    let named = volumes.volumes.iter().find(|v| v.name == "shop_db").expect("the named volume");
    assert!(!named.anonymous);
    assert_eq!(named.project.as_deref(), Some("shop"));
    assert_eq!(named.used_by, vec!["shop-db-1".to_string()]);
    assert_eq!(named.size, None, "nothing has been measured yet");
    assert!(volumes.volumes.iter().any(|v| v.anonymous), "the other one has no name of its own");

    let images = expect!(
        Reply::ContainerImages,
        harness.call(&client, Request::ContainersImages { engine: None }).await
    );
    assert_eq!(images.images.len(), 2);
    let postgres = images
        .images
        .iter()
        .find(|i| i.refs.iter().any(|r| r == "postgres:16"))
        .expect("the postgres image");
    assert!(postgres.pullable, "it has a registry digest");
    let local = images
        .images
        .iter()
        .find(|i| i.refs.iter().any(|r| r == "scratchpad:dev"))
        .expect("the locally built image");
    assert!(!local.pullable, "nothing could supply it again");

    let networks = expect!(
        Reply::ContainerNetworks,
        harness.call(&client, Request::ContainersNetworks { engine: None }).await
    );
    let bridge = networks.networks.iter().find(|n| n.name == "bridge").expect("bridge");
    assert!(bridge.builtin);
    let shop = networks.networks.iter().find(|n| n.name == "shop_default").expect("shop_default");
    assert!(!shop.builtin);
    assert_eq!(shop.project.as_deref(), Some("shop"));
    assert_eq!(shop.subnets, vec!["172.20.0.0/16".to_string()]);
    assert_eq!(shop.containers, vec!["shop-db-1".to_string()]);

    // All of that was reading.
    assert_eq!(engine.changes(), Vec::<String>::new());
    // And none of it needed the event stream.
    assert_eq!(engine.event_streams_opened(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_engine_is_one_that_was_found_and_never_an_address_to_try() {
    let engine = FakeDocker::start().await;
    // A second engine that is running, and that nothing on this machine
    // points at.
    let stranger = FakeDocker::start().await;
    let host = FakeHost::with_engine(&engine);
    let (harness, client) = harness_on("ct-engine", &host).await;

    // By address, by context name and by nothing at all, it is the same one.
    for name in [Some(engine.url()), Some("fake".to_string()), None] {
        let list = expect!(
            Reply::Containers,
            harness.call(&client, Request::ContainersList { engine: name }).await
        );
        assert_eq!(list.engine, engine.url());
    }

    let refused = client
        .request(Request::ContainersList { engine: Some(stranger.url()) })
        .await
        .expect_err("an address nobody discovered is not an engine");
    assert_eq!(refused.code(), ErrorCode::Validation);
    let refused = client
        .request(Request::ContainersStop {
            engine: Some(stranger.url()),
            id: DB_ID.to_string(),
            timeout_secs: None,
        })
        .await
        .expect_err("nor one to stop a container on");
    assert_eq!(refused.code(), ErrorCode::Validation);
    assert_eq!(stranger.asked(), Vec::new(), "the stranger was never so much as pinged");
    assert!(stranger.container("shop-db-1").expect("still there").running);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_engine_that_is_off_is_reported_as_off() {
    let port = FakeDocker::free_port().await;
    let endpoint = Endpoint::Tcp { host: "127.0.0.1".into(), port };
    let host = FakeHost::empty();
    host.set(|m| {
        m.candidates = vec![candidate("fake", Source::CurrentContext, Some("fake"), &endpoint)];
    });
    let (harness, client) = harness_on("ct-off", &host).await;

    let engines = expect!(
        Reply::ContainerEngines,
        harness.call(&client, Request::ContainersEngines {}).await
    );
    assert_eq!(engines.engines.len(), 1);
    assert_eq!(engines.engines[0].status, EngineStatus::NotRunning);
    assert!(engines.engines[0].reason.is_some());
    assert_eq!(engines.engines[0].version, None);

    let refused = client
        .request(Request::ContainersList { engine: None })
        .await
        .expect_err("there is nothing to list");
    assert_eq!(refused.code(), ErrorCode::Platform);

    let doctor =
        expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: false }).await);
    let check = check_named(&doctor.checks, "containers.engine.1");
    assert_eq!(check.status, CheckStatus::Skipped, "off is not a fault: {check:?}");
    assert!(check.detail.as_deref().unwrap_or_default().contains("Not running"));
}

// ---------------------------------------------------------------------------
// What does not cross
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_the_engine_keeps_secret_leaves_it() {
    let engine = FakeDocker::start().await;
    let host = FakeHost::with_engine(&engine);
    let (mut harness, client) = harness_on("ct-secret", &host).await;
    // Everything the daemon publishes, to look through afterwards.
    let mut everything = client.subscribe(Topic::every()).await.expect("subscribe");

    let detail = expect!(
        Reply::Container,
        harness
            .call(&client, Request::ContainersInspect { engine: None, id: DB_ID.to_string() })
            .await
    );
    let container = &detail.container;
    assert_eq!(container.id, DB_ID);
    assert_eq!(container.name, "shop-db-1");
    assert!(container.running);
    assert_eq!(container.stop_timeout_secs, Some(45));
    assert_eq!(container.restart_policy.as_deref(), Some("unless-stopped"));

    // The environment: every name, which of them look like secrets, and not
    // one value.
    let env: Vec<(&str, bool)> =
        container.env.iter().map(|e| (e.name.as_str(), e.secret_like)).collect();
    assert_eq!(
        env,
        vec![("POSTGRES_PASSWORD", true), ("DATABASE_URL", true), ("MOTD", false), ("PATH", false),]
    );
    // Labels: the keys.
    assert!(container
        .label_keys
        .iter()
        .any(|k| k == "traefik.http.middlewares.auth.basicauth.users"));
    // The command: what it runs, without the password it was given.
    assert!(container.command.starts_with("docker-entrypoint.sh postgres"));

    carries_no_secret("containers.inspect", &Reply::Container(detail));
    for (name, request) in [
        ("containers.engines", Request::ContainersEngines {}),
        ("containers.list", Request::ContainersList { engine: None }),
        ("containers.volumes", Request::ContainersVolumes { engine: None }),
        ("containers.images", Request::ContainersImages { engine: None }),
        ("containers.networks", Request::ContainersNetworks { engine: None }),
        ("containers.sizes", Request::ContainersSizes { engine: None, refresh: Some(true) }),
        (
            "containers.logs",
            Request::ContainersLogs {
                engine: None,
                id: DB_ID.to_string(),
                tail: None,
                timestamps: None,
            },
        ),
        (
            "containers.terminal",
            Request::ContainersTerminal { engine: None, id: DB_ID.to_string() },
        ),
        (
            "containers.restart",
            Request::ContainersRestart {
                engine: None,
                id: DB_ID.to_string(),
                timeout_secs: Some(1),
            },
        ),
        ("doctor", Request::Doctor { fix: false }),
        ("status", Request::Status {}),
    ] {
        let reply = harness.call(&client, request).await;
        carries_no_secret(name, &reply);
    }

    // What was published while that went on.
    let mut published = String::new();
    while let Ok(Some(item)) =
        tokio::time::timeout(Duration::from_millis(1500), everything.next()).await
    {
        published.push_str(&format!("{item:?}\n"));
    }
    assert!(published.contains("containers.restarted"), "the restart was recorded: {published}");
    assert!(!published.contains(ENGINE_SECRET), "the stream carried a secret: {published}");
    // The line a container printed is in the reply that was asked for it,
    // and nowhere else.
    assert!(!published.contains("ready to accept connections"));

    // And what was written down. The daemon is stopped first so that its log
    // is complete.
    harness.shutdown().await.expect("a clean shutdown");
    let mut written = String::new();
    for folder in [&harness.paths.data_dir, &harness.paths.log_dir, &harness.paths.config_dir] {
        read_folder(folder, &mut written);
    }
    assert!(written.contains("containers.restarted"), "the activity log has the restart");
    assert!(!written.contains(ENGINE_SECRET), "a file under the daemon's home holds a secret");
    assert!(!written.contains("ready to accept connections"), "a container's output was logged");
}

/// Everything readable under `folder`, appended to `into`.
fn read_folder(folder: &std::path::Path, into: &mut String) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            read_folder(&path, into);
        } else if let Ok(bytes) = std::fs::read(&path) {
            into.push_str(&String::from_utf8_lossy(&bytes));
            into.push('\n');
        }
    }
}

// ---------------------------------------------------------------------------
// Start, stop, restart
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_container_is_stopped_started_and_restarted_by_its_id() {
    let engine = FakeDocker::start().await;
    let host = FakeHost::with_engine(&engine);
    // The vault is locked, as it is on a machine that has just started: an
    // owner can still stop a container, exactly as they can still run a job.
    let (harness, client) = harness_on("ct-life", &host).await;

    let stop = |timeout_secs| Request::ContainersStop {
        engine: None,
        id: DB_ID.to_string(),
        timeout_secs,
    };
    let stopped = expect!(Reply::ContainerAction, harness.call(&client, stop(None)).await);
    assert_eq!(stopped.id, DB_ID);
    assert_eq!(stopped.name, "shop-db-1");
    assert_eq!(stopped.action, ContainerVerb::Stop);
    assert!(stopped.changed);
    assert_eq!(stopped.state, "exited");
    // Given as long to stop as its author asked for it to be given.
    assert_eq!(engine.changes(), vec![format!("POST /containers/{DB_ID}/stop?t=45")]);

    // Again: nothing to do, said as such, and not an error.
    let again = expect!(Reply::ContainerAction, harness.call(&client, stop(None)).await);
    assert!(!again.changed);
    assert_eq!(again.state, "exited");

    let started = expect!(
        Reply::ContainerAction,
        harness
            .call(&client, Request::ContainersStart { engine: None, id: DB_ID.to_string() })
            .await
    );
    assert!(started.changed);
    assert_eq!(started.state, "running");

    // A short id is still an id, and the full one is what the engine is told.
    let restarted = expect!(
        Reply::ContainerAction,
        harness
            .call(
                &client,
                Request::ContainersRestart {
                    engine: None,
                    id: DB_ID[..12].to_string(),
                    timeout_secs: Some(5),
                },
            )
            .await
    );
    assert_eq!(restarted.id, DB_ID);
    assert!(restarted.changed);
    assert_eq!(restarted.state, "running");

    // A timeout nobody could mean is brought down to the most that is allowed.
    let _ = harness.call(&client, stop(Some(86_400))).await;

    assert_eq!(
        engine.changes(),
        vec![
            format!("POST /containers/{DB_ID}/stop?t=45"),
            format!("POST /containers/{DB_ID}/stop?t=45"),
            format!("POST /containers/{DB_ID}/start"),
            format!("POST /containers/{DB_ID}/restart?t=5"),
            format!("POST /containers/{DB_ID}/stop?t=60"),
        ],
        "five requests, every one of them about the one container"
    );
    // Nothing else was touched.
    assert!(!engine.container("scratch").expect("scratch").running);
    assert!(engine.container("oneshot").expect("oneshot").running);

    // Each one that did something is in the activity log, by name; the one
    // that did nothing is not.
    //
    // The log is written by a task of its own, fed through a channel, so a
    // line is on disk a moment after the reply that caused it and not before.
    // Reading the file straight away passed here and failed on a slower
    // machine with the last line still on its way. The file is waited for;
    // what it must end up saying is unchanged.
    let read = || std::fs::read_to_string(harness.paths.event_log()).unwrap_or_default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while read().matches("containers.stopped").count() < 2 && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let events = read();
    assert_eq!(events.matches("containers.stopped").count(), 2, "{events}");
    assert_eq!(events.matches("containers.started").count(), 1);
    assert_eq!(events.matches("containers.restarted").count(), 1);
    assert!(events.contains("shop-db-1"));

    // Each says which container as a field of its own, and not only in its
    // sentence: a "left stopped" notice is cleared by the name.
    let named: Vec<(String, String)> = harness
        .runtime
        .recent_events()
        .into_iter()
        .filter(|e| e.kind.starts_with("containers.") && e.kind.ends_with("ed"))
        .map(|e| {
            let name = e.fields.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();
            (e.kind, name)
        })
        .collect();
    for kind in ["containers.started", "containers.restarted", "containers.stopped"] {
        assert!(
            named.contains(&(kind.to_string(), "shop-db-1".to_string())),
            "{kind} does not name the container: {named:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_container_named_any_other_way_is_not_acted_on() {
    let engine = FakeDocker::start().await;
    let host = FakeHost::with_engine(&engine);
    let (_harness, client) = harness_on("ct-refuse", &host).await;

    let attempts: Vec<(&str, String)> = vec![
        ("a name", "shop-db-1".to_string()),
        ("everything", "all".to_string()),
        ("a pattern", "*".to_string()),
        ("a pattern", "shop-*".to_string()),
        ("nothing", String::new()),
        ("too short to be an id", DB_ID[..8].to_string()),
        ("two ids", format!("{DB_ID} {SCRATCH_ID}")),
        ("two ids", format!("{DB_ID},{SCRATCH_ID}")),
        ("a path", format!("{DB_ID}/../{SCRATCH_ID}")),
        ("a query", format!("{}?all=1", &DB_ID[..12])),
        // Twelve hex digits that are a container's *name*. The engine would
        // resolve them; they are the beginning of nobody's id.
        ("a name that looks like an id", HEXNAME.to_string()),
        ("an id nothing has", "9".repeat(64)),
    ];
    for (what, id) in &attempts {
        for request in [
            Request::ContainersStop { engine: None, id: id.clone(), timeout_secs: None },
            Request::ContainersRestart { engine: None, id: id.clone(), timeout_secs: None },
            Request::ContainersStart { engine: None, id: id.clone() },
            Request::ContainersLogs { engine: None, id: id.clone(), tail: None, timestamps: None },
            Request::ContainersTerminal { engine: None, id: id.clone() },
            Request::ContainersInspect { engine: None, id: id.clone() },
        ] {
            let name = request.command();
            let refused = client
                .request(request)
                .await
                .expect_err(&format!("`{name}` accepted {what}: {id:?}"));
            assert_eq!(refused.code(), ErrorCode::Validation, "`{name}` on {what}: {refused}");
        }
    }
    assert_eq!(engine.changes(), Vec::<String>::new(), "and the engine was asked to do nothing");
    for name in ["shop-db-1", "oneshot", HEXNAME] {
        assert!(engine.container(name).expect("still there").running, "{name} is still running");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_container_made_to_be_removed_is_reported_removed() {
    let engine = FakeDocker::start().await;
    let host = FakeHost::with_engine(&engine);
    let (harness, client) = harness_on("ct-rm", &host).await;

    let stopped = expect!(
        Reply::ContainerAction,
        harness
            .call(
                &client,
                Request::ContainersStop {
                    engine: None,
                    id: ONESHOT_ID.to_string(),
                    timeout_secs: None,
                },
            )
            .await
    );
    assert!(stopped.changed);
    assert_eq!(stopped.name, "oneshot");
    assert_eq!(stopped.state, "removed", "the engine deleted it, which is what `--rm` asks for");
    // The daemon asked for a stop. The removal was the engine's own.
    assert_eq!(engine.changes(), vec![format!("POST /containers/{ONESHOT_ID}/stop?t=10")]);
}

// ---------------------------------------------------------------------------
// Logs and terminals
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_log_is_a_bounded_tail_with_its_secrets_masked() {
    let engine = FakeDocker::start().await;
    let host = FakeHost::with_engine(&engine);
    let (harness, client) = harness_on("ct-logs", &host).await;
    let logs = |tail, timestamps| Request::ContainersLogs {
        engine: None,
        id: DB_ID.to_string(),
        tail,
        timestamps,
    };

    let all = expect!(Reply::ContainerLogs, harness.call(&client, logs(None, None)).await);
    assert_eq!(all.id, DB_ID);
    assert_eq!(all.name, "shop-db-1");
    assert!(!all.truncated);
    let text: Vec<&str> = all.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(text.len(), 4);
    assert_eq!(text[0], "database system is starting");
    assert_eq!(all.lines[0].stream, LogStreamKind::Stdout);
    assert_eq!(all.lines[1].stream, LogStreamKind::Stderr);
    assert_eq!(all.lines[0].time, None);
    // A container that printed its own credentials does not get them carried
    // any further than its engine.
    assert!(text[3].starts_with("connecting with"));
    assert!(!text[3].contains("abc/def+123"), "the key's value was passed on: {}", text[3]);

    let last =
        expect!(Reply::ContainerLogs, harness.call(&client, logs(Some(2), Some(true))).await);
    assert_eq!(last.lines.len(), 2);
    assert_eq!(last.lines[0].text, "ready to accept connections");
    assert_eq!(last.lines[0].time.as_deref(), Some("2026-12-10T09:15:03.000000000Z"));

    // Nothing asked for, nothing fetched.
    let none = expect!(Reply::ContainerLogs, harness.call(&client, logs(Some(0), None)).await);
    assert!(none.lines.is_empty());

    // However much is asked for, the engine is asked for a bounded amount.
    let _ = harness.call(&client, logs(Some(u32::MAX), None)).await;
    let asked: Vec<String> = engine
        .asked()
        .into_iter()
        .filter(|(_, target)| target.contains("/logs?"))
        .map(|(_, target)| target)
        .collect();
    assert_eq!(asked.len(), 3, "the request for no lines never reached the engine: {asked:?}");
    assert!(asked[0].contains("tail=200"), "{asked:?}");
    assert!(asked[2].contains("tail=2000"), "{asked:?}");
    assert!(asked.iter().all(|target| !target.contains("follow=1")), "a tail does not follow");

    // A container with a terminal has one stream, not two.
    engine.state(|s| {
        let scratch = s.containers.iter_mut().find(|c| c.name == "scratch").expect("scratch");
        scratch.tty = true;
        scratch.log = vec![(1, "2026-12-10T09:00:00.000000000Z hello from a terminal".into())];
    });
    let tty = expect!(
        Reply::ContainerLogs,
        harness
            .call(
                &client,
                Request::ContainersLogs {
                    engine: None,
                    id: SCRATCH_ID.to_string(),
                    tail: None,
                    timestamps: None,
                },
            )
            .await
    );
    assert_eq!(tty.lines.len(), 1);
    assert_eq!(tty.lines[0].stream, LogStreamKind::Terminal);
    assert_eq!(tty.lines[0].text, "hello from a terminal");

    assert_eq!(engine.changes(), Vec::<String>::new(), "reading a log changes nothing");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_terminal_is_an_argument_list_and_running_it_is_somebody_elses_job() {
    let engine = FakeDocker::start().await;
    let host = FakeHost::with_engine(&engine).with_wsl();
    let (harness, client) = harness_on("ct-term", &host).await;

    let shell = expect!(
        Reply::Terminal,
        harness
            .call(&client, Request::ContainersTerminal { engine: None, id: DB_ID.to_string() })
            .await
    );
    assert!(shell.title.contains("shop-db-1"), "{:?}", shell.title);
    // The engine is named the way the user's own `docker` knows it.
    assert_eq!(
        &shell.argv[..6],
        ["docker", "--context", "fake", "exec", "-it", DB_ID].map(String::from).as_slice()
    );
    assert_eq!(shell.argv[6], "sh");
    assert_eq!(shell.cwd, None);

    // An engine found at an address rather than through a context is named
    // by its address.
    host.set(|m| {
        m.candidates = vec![candidate("somewhere", Source::EnvHost, None, &engine.endpoint)];
    });
    let shell = expect!(
        Reply::Terminal,
        harness
            .call(&client, Request::ContainersTerminal { engine: None, id: DB_ID.to_string() })
            .await
    );
    assert_eq!(&shell.argv[..3], ["docker".to_string(), "--host".to_string(), engine.url()]);

    let refused = client
        .request(Request::ContainersTerminal { engine: None, id: SCRATCH_ID.to_string() })
        .await
        .expect_err("a stopped container has nothing to open a terminal in");
    assert_eq!(refused.code(), ErrorCode::Validation);
    assert!(refused.to_string().contains("not running"), "{refused}");

    let distro = expect!(
        Reply::Terminal,
        harness
            .call(&client, Request::WslTerminal { name: "Ubuntu".into(), user: Some("ada".into()) })
            .await
    );
    assert!(distro.argv[0].to_ascii_lowercase().contains("wsl"), "{:?}", distro.argv);
    assert!(distro.argv.windows(2).any(|pair| pair == ["-d", "Ubuntu"]), "{:?}", distro.argv);
    assert!(distro.argv.iter().any(|a| a == "ada"));

    for name in ["--unregister", "Ubuntu --shutdown", "-d", ""] {
        let refused = client
            .request(Request::WslTerminal { name: name.into(), user: None })
            .await
            .expect_err(&format!("{name:?} is not a distribution's name"));
        assert_eq!(refused.code(), ErrorCode::Validation, "{name:?}: {refused}");
    }

    // Nothing was run to answer any of that: not on the engine, not by WSL.
    assert_eq!(engine.changes(), Vec::<String>::new());
    assert_eq!(host.ran(), Vec::<Vec<String>>::new());

    // Where there is no WSL there is no terminal in it either.
    host.set(|m| m.windows = false);
    let refused = client
        .request(Request::WslTerminal { name: "Ubuntu".into(), user: None })
        .await
        .expect_err("not on this kind of machine");
    assert_eq!(refused.code(), ErrorCode::Platform);
}

// ---------------------------------------------------------------------------
// Sizes
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sizes_are_measured_behind_the_answer_and_announced_when_ready() {
    let engine = FakeDocker::start().await;
    engine.state(|s| s.df_delay = Duration::from_millis(600));
    let host = FakeHost::with_engine(&engine);
    let (harness, client) = harness_on("ct-sizes", &host).await;
    let mut watching = client.subscribe(vec![Topic::Containers]).await.expect("subscribe");
    let sizes = |refresh| Request::ContainersSizes { engine: None, refresh };

    // The first answer comes back at once and says the measuring has begun.
    let first = expect!(Reply::ContainerSizes, harness.call(&client, sizes(None)).await);
    assert!(first.measuring);
    assert!(first.sizes.is_none());
    assert_eq!(first.measured_at, None);
    // Asking again while it runs does not start a second one.
    let second = expect!(Reply::ContainerSizes, harness.call(&client, sizes(Some(true))).await);
    assert!(second.measuring);

    // Whoever is watching is told when there is something to fill in.
    assert_eq!(next_change(&mut watching, Duration::from_secs(10)).await, Some(engine.url()));
    let done = expect!(Reply::ContainerSizes, harness.call(&client, sizes(None)).await);
    assert!(!done.measuring);
    assert!(done.measured_at.is_some());
    let measured = done.sizes.expect("sizes");
    assert_eq!(measured.layers_size, Some(437_000_000));
    assert_eq!(measured.volume("shop_db"), Some(50_331_648));
    let df = engine.asked().iter().filter(|(_, target)| target.starts_with("/system/df")).count();
    assert_eq!(df, 1, "one measurement, however many asked");

    // And the volume list now knows how big its volumes are.
    let volumes = expect!(
        Reply::ContainerVolumes,
        harness.call(&client, Request::ContainersVolumes { engine: None }).await
    );
    let named = volumes.volumes.iter().find(|v| v.name == "shop_db").expect("the named volume");
    assert_eq!(named.size, Some(50_331_648));
    assert!(volumes.sizes_measured_at.is_some());
}

// ---------------------------------------------------------------------------
// Events, and staying idle
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_daemon_nobody_watches_containers_through_leaves_the_engine_alone() {
    let engine = FakeDocker::start().await;
    let host = FakeHost::with_engine(&engine);
    let (harness, client) = harness_on("ct-idle", &host).await;

    // A tray's subscription: everything the daemon does of its own accord.
    let mut ordinary = client.subscribe(Vec::new()).await.expect("subscribe");
    assert!(!ordinary.topics().contains(&Topic::Containers), "{:?}", ordinary.topics());
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(engine.asked(), Vec::new(), "nobody asked about containers, so nobody was asked");
    assert_eq!(engine.event_streams_opened(), 0);

    // Somebody opens the containers page.
    let mut watching = client.subscribe(vec![Topic::Containers]).await.expect("subscribe");
    assert!(
        wait_for(Duration::from_secs(10), || engine.event_streams() == 1).await,
        "the daemon follows the engine while it is being watched"
    );

    // `compose up`: thirty things happen within a moment.
    for n in 0..30 {
        engine.emit("container", if n % 2 == 0 { "create" } else { "start" }, DB_ID);
    }
    assert_eq!(next_change(&mut watching, Duration::from_secs(5)).await, Some(engine.url()));
    assert_eq!(
        next_change(&mut watching, Duration::from_millis(1200)).await,
        None,
        "thirty events are one reason to look again, not thirty"
    );

    // A health check runs every few seconds on a busy machine, and changes
    // nothing a list shows.
    for _ in 0..5 {
        engine.emit("container", "exec_start: /bin/sh -c pg_isready", DB_ID);
    }
    assert_eq!(next_change(&mut watching, Duration::from_millis(1200)).await, None);

    // Something done through the daemon is announced the same way as
    // something done behind its back.
    let _ = harness
        .call(
            &client,
            Request::ContainersStop { engine: None, id: DB_ID.to_string(), timeout_secs: None },
        )
        .await;
    assert_eq!(next_change(&mut watching, Duration::from_secs(5)).await, Some(engine.url()));

    // The tray saw the activity line for the stop, and never once a
    // "containers changed": that is not an activity line and it did not ask.
    let mut saw_the_stop = false;
    while let Ok(Some(item)) =
        tokio::time::timeout(Duration::from_millis(600), ordinary.next()).await
    {
        assert_eq!(item.changed_engine(), None, "the tray was sent {item:?}");
        if format!("{item:?}").contains("containers.stopped") {
            saw_the_stop = true;
        }
    }
    assert!(saw_the_stop);
    let read = || std::fs::read_to_string(harness.paths.event_log()).unwrap_or_default();
    wait_for(Duration::from_secs(10), || read().contains("containers.stopped")).await;
    let log = read();
    assert!(log.contains("containers.stopped"));
    assert!(!log.contains("containers.changed"), "it is not written to the activity log");

    // The page is closed. The daemon lets go of the engine.
    drop(watching);
    assert!(
        wait_for(Duration::from_secs(10), || engine.event_streams() == 0).await,
        "nobody is watching, so nothing is held open"
    );
    let asked = engine.asked().len();
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(engine.asked().len(), asked, "and nothing more is asked");
    assert_eq!(engine.event_streams_opened(), 1, "one subscription, the whole time");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_engine_going_away_and_coming_back_are_both_news() {
    let engine = FakeDocker::start().await;
    let port = engine.port();
    let url = engine.url();
    let host = FakeHost::with_engine(&engine);
    let (_harness, client) = harness_on("ct-away", &host).await;
    let mut watching = client.subscribe(vec![Topic::Containers]).await.expect("subscribe");
    assert!(wait_for(Duration::from_secs(10), || engine.event_streams() == 1).await);

    engine.quit();
    assert_eq!(
        next_change(&mut watching, Duration::from_secs(10)).await,
        Some(url.clone()),
        "the list on screen is of an engine that is no longer there"
    );
    drop(engine);

    // It is looked for again every few seconds, and found.
    let back = FakeDocker::at(port, fixture()).await;
    assert_eq!(
        next_change(&mut watching, Duration::from_secs(30)).await,
        Some(url),
        "and now there is something to list again"
    );
    assert!(wait_for(Duration::from_secs(10), || back.event_streams() == 1).await);
}

// ---------------------------------------------------------------------------
// Doctor
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn doctor_says_what_is_there_and_never_fails_over_what_is_not() {
    // A machine with no Docker and no WSL: nothing to say but that, and
    // nothing wrong.
    let host = FakeHost::empty();
    let (harness, client) = harness_on("ct-doctor", &host).await;
    let doctor =
        expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: false }).await);
    let none = check_named(&doctor.checks, "containers.engine");
    assert_eq!(none.status, CheckStatus::Skipped);
    assert!(!doctor.checks.iter().any(|c| c.id.starts_with("wsl.")), "not a Windows machine");
    let ours = |c: &&DoctorCheck| c.id.starts_with("containers.") || c.id.starts_with("wsl.");
    assert!(doctor.checks.iter().filter(ours).all(|c| c.status != CheckStatus::Fail));

    // An engine and a current WSL.
    let engine = FakeDocker::start().await;
    host.set(|m| {
        m.candidates =
            vec![candidate("fake", Source::CurrentContext, Some("fake"), &engine.endpoint)];
        m.windows = true;
        m.wsl_list = Some((true, WSL_LISTING.to_string()));
        m.wsl_version = Some((true, WSL_VERSION.to_string()));
    });
    let doctor =
        expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: false }).await);
    let found = check_named(&doctor.checks, "containers.engine.1");
    assert_eq!(found.status, CheckStatus::Pass, "{found:?}");
    let detail = found.detail.as_deref().unwrap_or_default();
    assert!(detail.contains("27.5.1") && detail.contains("API 1.47"), "{detail}");
    assert!(detail.contains(&engine.url()), "{detail}");
    assert_eq!(check_named(&doctor.checks, "containers.docker_cli").status, CheckStatus::Pass);
    let wsl = check_named(&doctor.checks, "wsl.present");
    assert_eq!(wsl.status, CheckStatus::Pass);
    let detail = wsl.detail.as_deref().unwrap_or_default();
    assert!(detail.contains("2.6.2") && detail.contains("2 distributions"), "{detail}");
    assert_eq!(check_named(&doctor.checks, "wsl.version").status, CheckStatus::Pass);
    assert!(!doctor.checks.iter().any(|c| c.id == "containers.account"));

    // An engine too old to talk to is a warning that says so.
    engine.state(|s| s.api_version = "1.20".into());
    let doctor =
        expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: false }).await);
    let old = check_named(&doctor.checks, "containers.engine.1");
    assert_eq!(old.status, CheckStatus::Warn, "{old:?}");
    assert!(old.detail.as_deref().unwrap_or_default().contains("1.20"), "{old:?}");
    engine.state(|s| s.api_version = "1.47".into());

    // No `docker` command: listing does not need it, a terminal does.
    host.set(|m| m.docker_cli = false);
    let doctor =
        expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: false }).await);
    assert_eq!(check_named(&doctor.checks, "containers.docker_cli").status, CheckStatus::Warn);

    // The WSL that came with Windows: there, and too old for some of it.
    host.set(|m| m.wsl_version = Some((false, String::new())));
    let doctor =
        expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: false }).await);
    assert_eq!(check_named(&doctor.checks, "wsl.present").status, CheckStatus::Pass);
    let version = check_named(&doctor.checks, "wsl.version");
    assert_eq!(version.status, CheckStatus::Warn);
    assert!(version.hint.as_deref().unwrap_or_default().contains("wsl --update"));

    // No WSL at all is not a fault.
    host.set(|m| {
        m.wsl_list = None;
        m.wsl_version = None;
    });
    let doctor =
        expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: false }).await);
    assert_eq!(check_named(&doctor.checks, "wsl.present").status, CheckStatus::Skipped);
    assert!(doctor.checks.iter().filter(ours).all(|c| c.status != CheckStatus::Fail));

    // Every `wsl.exe` that was run to find all of that out only read.
    let ran = host.ran();
    assert!(!ran.is_empty());
    for args in &ran {
        assert!(
            args == &["--list", "--verbose"] || args == &["--version"],
            "doctor ran `wsl.exe {}`",
            args.join(" ")
        );
    }
    assert_eq!(engine.changes(), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_service_account_is_told_what_it_cannot_see_from_there() {
    // The service case: an engine at a well-known address still answers, but
    // the contexts and the distributions belong to the person, not to it.
    let engine = FakeDocker::start().await;
    let host = FakeHost::empty().with_wsl();
    host.set(|m| {
        m.account = Account::Service;
        m.candidates = vec![candidate("Docker", Source::WellKnown, None, &engine.endpoint)];
    });
    let (harness, client) = harness_on("ct-service", &host).await;

    let engines = expect!(
        Reply::ContainerEngines,
        harness.call(&client, Request::ContainersEngines {}).await
    );
    assert!(engines.service_account);
    assert_eq!(engines.engines[0].status, EngineStatus::Ok);

    let wsl = expect!(Reply::WslDistros, harness.call(&client, Request::WslList {}).await);
    assert_eq!(wsl.availability, WslAvailability::ServiceAccount);
    assert!(wsl.distros.is_empty());
    let reason = wsl.reason.as_deref().unwrap_or_default();
    assert!(!reason.is_empty());
    assert!(!reason.to_ascii_lowercase().contains("not installed"), "{reason}");

    let doctor =
        expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: false }).await);
    let account = check_named(&doctor.checks, "containers.account");
    assert_eq!(account.status, CheckStatus::Warn);
    assert!(account.detail.is_some() && account.hint.is_some(), "{account:?}");
    assert_eq!(check_named(&doctor.checks, "containers.engine.1").status, CheckStatus::Pass);
    let present = check_named(&doctor.checks, "wsl.present");
    assert_eq!(present.status, CheckStatus::Warn, "it is unknown, not absent: {present:?}");
    assert!(!doctor.checks.iter().any(|c| c.id == "wsl.version"));

    // `wsl.exe` was not asked: as this account its answer would have been
    // "no distributions", which is true of the account and false of the
    // machine.
    assert_eq!(host.ran(), Vec::<Vec<String>>::new());

    // With no engine either, the reason is the same one.
    host.set(|m| m.candidates.clear());
    let refused = client
        .request(Request::ContainersList { engine: None })
        .await
        .expect_err("nothing to list");
    assert_eq!(refused.code(), ErrorCode::Platform);
    assert!(refused.to_string().contains("service"), "{refused}");
}

// ---------------------------------------------------------------------------
// WSL
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn distributions_are_listed_by_reading_and_only_by_reading() {
    let host = FakeHost::empty().with_wsl();
    let (harness, client) = harness_on("ct-wsl", &host).await;

    let wsl = expect!(Reply::WslDistros, harness.call(&client, Request::WslList {}).await);
    assert_eq!(wsl.availability, WslAvailability::Ok);
    assert_eq!(wsl.reason, None);
    assert_eq!(wsl.version.as_deref(), Some("2.6.2"));
    assert_eq!(wsl.kernel.as_deref(), Some("6.6.87.2-1"));
    let capabilities = wsl.capabilities.expect("what this WSL can do");
    assert!(capabilities.set_default_user);
    assert!(capabilities.export_formats.len() > 1);
    assert_eq!(wsl.distros.len(), 2);
    let ubuntu = &wsl.distros[0];
    assert_eq!(ubuntu.name, "Ubuntu");
    assert!(ubuntu.default);
    assert_eq!(ubuntu.state, DistroRunState::Running);
    assert_eq!(ubuntu.version, Some(2));
    assert_eq!(wsl.distros[1].name, "docker-desktop");
    assert_eq!(wsl.distros[1].state, DistroRunState::Stopped);

    assert_eq!(
        host.ran(),
        vec![vec!["--list".to_string(), "--verbose".to_string()], vec!["--version".to_string()]],
        "two commands, both of which only read"
    );

    // No `wsl.exe`.
    host.set(|m| {
        m.wsl_list = None;
        m.wsl_version = None;
    });
    let wsl = expect!(Reply::WslDistros, harness.call(&client, Request::WslList {}).await);
    assert_eq!(wsl.availability, WslAvailability::NotInstalled);

    // Not Windows.
    host.set(|m| m.windows = false);
    let wsl = expect!(Reply::WslDistros, harness.call(&client, Request::WslList {}).await);
    assert_eq!(wsl.availability, WslAvailability::NotWindows);
    assert!(wsl.distros.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_engine_found_at_two_addresses_is_said_to_be_one() {
    // Docker Desktop, Rancher Desktop and Kiri each answer on a pipe of their
    // own and on the well-known one. Two listeners that give the same
    // identifier are, as far as anybody outside can tell, that.
    let by_context = FakeDocker::start().await;
    let well_known = FakeDocker::start().await;
    let another = FakeDocker::start().await;
    by_context.state(|s| s.engine_id = "ABCD:1234".into());
    well_known.state(|s| s.engine_id = "ABCD:1234".into());
    let host = FakeHost::empty();
    host.set(|m| {
        m.candidates = vec![
            candidate("mine", Source::CurrentContext, Some("mine"), &by_context.endpoint),
            candidate("Docker", Source::WellKnown, None, &well_known.endpoint),
            candidate("Other", Source::WellKnown, None, &another.endpoint),
        ];
    });
    let (harness, client) = harness_on("ct-same", &host).await;

    let engines = expect!(
        Reply::ContainerEngines,
        harness.call(&client, Request::ContainersEngines {}).await
    );
    let same: Vec<Option<&str>> = engines.engines.iter().map(|e| e.same_as.as_deref()).collect();
    let first = by_context.url();
    assert_eq!(same, vec![None, Some(first.as_str()), None]);
    assert!(engines.engines.iter().all(|e| e.status == EngineStatus::Ok));

    let doctor =
        expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: false }).await);
    let second = check_named(&doctor.checks, "containers.engine.2");
    assert!(second.detail.as_deref().unwrap_or_default().contains("The same engine"), "{second:?}");
    let third = check_named(&doctor.checks, "containers.engine.3");
    assert!(!third.detail.as_deref().unwrap_or_default().contains("The same engine"));
}

// ---------------------------------------------------------------------------
// The real machine
// ---------------------------------------------------------------------------

/// Containers and WSL through a real daemon, against the **real** engine and
/// the real `wsl.exe` on this machine.
///
/// **Every test here is `#[ignore]`d.** `cargo test` does not run them, CI
/// has no engine to run them against, and nothing else in the suite needs
/// one: the rest of this file covers the same ground against a pretend
/// engine. These exist to answer what a pretend one cannot — does a real
/// engine's inspect document parse, does a real stop come back within the
/// time the daemon allows, does the real event stream produce a "changed".
///
/// Run them on purpose:
///
/// ```text
/// cargo test -p superbackup --test daemon_containers -- --ignored --test-threads=1 --nocapture on_the_real_machine
/// ```
///
/// # What these tests may touch
///
/// The daemon under test has a private home, as in every other daemon test;
/// it never sees the real configuration or vault. Of the machine it is shown
/// exactly two things, both read-only: where Docker engines are (the
/// environment and `~/.docker`, as the `docker` command reads them), and what
/// `wsl.exe --list --verbose` and `wsl.exe --version` print. The registry is
/// not read.
///
/// On the engine:
///
/// - **Nothing that was already there is started, stopped, restarted,
///   paused, renamed, removed or written to.** Existing containers, volumes,
///   images and networks are listed and inspected, and one running
///   container's log tail is read. The lifecycle test records the state of
///   every other container before and after and fails if any differs.
/// - The one container the lifecycle test acts on is one it created: named
///   `sbtest-<random>-…`, labelled `superbackup.test=1`, from the `alpine`
///   image, with no network. It is removed afterwards by the id the engine
///   returned when it was created, by a request that first reads the label
///   back from the engine. Nothing is removed by a pattern or a prune.
/// - No image is pulled. If `alpine` is not on the engine the lifecycle test
///   stops and says so.
mod on_the_real_machine {
    use super::*;

    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    use serde_json::json;
    use superbackup_core::containers::docker::{Client, Discovery, Endpoint, EngineError};
    use superbackup_core::containers::host::{
        run_read_only, Account, Host, Pending, SystemHost, WslOutput,
    };
    use superbackup_core::containers::view::{name_looks_secret, EngineStatus, WslAvailability};
    use superbackup_core::containers::wsl::{RegisteredDistro, WslCommand};
    use superbackup_core::ipc::protocol::{ContainerVerb, Reply, Request};
    use superbackup_core::ipc::Topic;

    const TEST_LABEL: &str = "superbackup.test";
    const IMAGE: &str = "alpine";

    /// The real machine, as far as these tests let the daemon see it: where the
    /// engines are, and the two read-only `wsl.exe` commands. No registry.
    #[derive(Debug)]
    struct RealMachine {
        /// When set, the only engine there is — `SUPERBACKUP_TEST_DOCKER_HOST`.
        only: Option<Endpoint>,
        ran: Mutex<Vec<Vec<String>>>,
    }

    impl RealMachine {
        fn new() -> Arc<RealMachine> {
            let only = std::env::var("SUPERBACKUP_TEST_DOCKER_HOST").ok().map(|address| {
                Endpoint::parse(&address).expect("SUPERBACKUP_TEST_DOCKER_HOST parses")
            });
            Arc::new(RealMachine { only, ran: Mutex::new(Vec::new()) })
        }
    }

    impl Host for RealMachine {
        fn discover(&self) -> Discovery {
            let mut found = SystemHost::new(false).discover();
            if let Some(only) = &self.only {
                found.candidates.retain(|c| c.endpoint.as_ref().is_ok_and(|e| e == only));
            }
            found
        }

        fn docker_cli(&self) -> bool {
            true
        }

        fn account(&self) -> Account {
            Account::User
        }

        fn has_wsl(&self) -> bool {
            cfg!(windows)
        }

        fn run_wsl<'a>(
            &'a self,
            command: &'a WslCommand,
        ) -> Pending<'a, std::io::Result<WslOutput>> {
            Box::pin(async move {
                self.ran.lock().expect("the record").push(command.args_lossy());
                // Refuses anything that is not read-only before starting it.
                run_read_only(command).await
            })
        }

        fn registered_distros(&self) -> Vec<RegisteredDistro> {
            Vec::new()
        }

        fn disk_size(&self, _distro: &RegisteredDistro) -> Option<u64> {
            None
        }
    }

    /// The first engine that answers, and a client of our own to it.
    async fn the_engine(machine: &RealMachine) -> (String, Client) {
        let found = machine.discover();
        let mut tried = Vec::new();
        for (candidate, endpoint) in found.usable() {
            match Client::connect(endpoint.clone()).await {
                Ok(client) => return (endpoint.url(), client),
                Err(e) => tried.push(format!("{} ({endpoint}): {e}", candidate.label)),
            }
        }
        panic!("no container engine answered. Tried: {tried:#?}");
    }

    /// `id -> state` of every container but `except`.
    async fn everything_else(client: &Client, except: &str) -> BTreeMap<String, String> {
        client
            .containers(true)
            .await
            .expect("list containers")
            .into_iter()
            .filter(|c| c.id != except)
            .map(|c| (c.id.clone(), c.state.to_ascii_lowercase()))
            .collect()
    }

    // ---------------------------------------------------------------------------

    /// Looks, and touches nothing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs a real container engine; see this file's notes"]
    async fn the_real_engine_is_listed_and_nothing_on_it_is_touched() {
        let machine = RealMachine::new();
        let (url, direct) = the_engine(&machine).await;
        let before = everything_else(&direct, "").await;

        let harness = Harness::start("ct-real-list", |_config, _home| {}).await;
        harness.runtime.containers.install_host(machine.clone());
        let client = harness.client().await;
        let engine = Some(url.clone());

        let engines = expect!(
            Reply::ContainerEngines,
            harness.call(&client, Request::ContainersEngines {}).await
        );
        for e in &engines.engines {
            println!(
                "engine {:<16} {:<16} {:?} {} api {} at {}{}{}",
                e.label,
                e.product_label,
                e.status,
                e.version.as_deref().unwrap_or("-"),
                e.api_version.as_deref().unwrap_or("-"),
                e.endpoint,
                if e.current { " (current)" } else { "" },
                e.same_as
                    .as_ref()
                    .map(|other| format!(" (the same engine as {other})"))
                    .unwrap_or_default()
            );
        }
        assert!(engines.engines.iter().any(|e| e.endpoint == url && e.status == EngineStatus::Ok));

        let list = expect!(
            Reply::Containers,
            harness.call(&client, Request::ContainersList { engine: engine.clone() }).await
        );
        println!(
            "{} containers, {} compose projects{}",
            list.containers.len(),
            list.projects.len(),
            if list.truncated { " (truncated)" } else { "" }
        );
        assert_eq!(list.containers.len(), before.len(), "the list is every container");

        // Every container can be inspected, and nothing an engine holds as the
        // value of a secret-looking variable is in what comes back.
        let mut values_checked = 0usize;
        for row in &list.containers {
            let reply = harness
                .call(
                    &client,
                    Request::ContainersInspect { engine: engine.clone(), id: row.id.clone() },
                )
                .await;
            let rendered = format!("{reply:?}");
            let detail = expect!(Reply::Container, reply);
            assert_eq!(detail.container.id, row.id);

            let raw = direct.inspect_container(&row.id).await.expect("inspect directly");
            let env = raw
                .raw
                .pointer("/Config/Env")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            assert!(detail.container.env.len() <= env.len(), "a name for each variable, at most");
            for entry in env.iter().filter_map(|v| v.as_str()) {
                let Some((name, value)) = entry.split_once('=') else { continue };
                if name_looks_secret(name) && value.len() >= 8 {
                    values_checked += 1;
                    assert!(
                        !rendered.contains(value),
                        "the value of {name} on {} crossed the socket",
                        row.name
                    );
                }
            }
        }
        println!(
            "{values_checked} secret-looking environment values were looked for and not found"
        );

        for request in [
            Request::ContainersVolumes { engine: engine.clone() },
            Request::ContainersImages { engine: engine.clone() },
            Request::ContainersNetworks { engine: engine.clone() },
        ] {
            let name = request.command();
            let reply = harness.call(&client, request).await;
            let count = match &reply {
                Reply::ContainerVolumes(r) => r.volumes.len(),
                Reply::ContainerImages(r) => r.images.len(),
                Reply::ContainerNetworks(r) => r.networks.len(),
                other => panic!("unexpected {other:?}"),
            };
            println!("{name}: {count}");
        }

        // One running container's log tail, read and not kept.
        if let Some(running) = list.containers.iter().find(|c| c.state == "running") {
            let logs = expect!(
                Reply::ContainerLogs,
                harness
                    .call(
                        &client,
                        Request::ContainersLogs {
                            engine: engine.clone(),
                            id: running.id.clone(),
                            tail: Some(5),
                            timestamps: Some(true),
                        },
                    )
                    .await
            );
            assert!(logs.lines.len() <= 5);
            println!("read {} log lines of one running container", logs.lines.len());
        }

        let doctor =
            expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: false }).await);
        for check in doctor.checks.iter().filter(|c| c.id.starts_with("containers.")) {
            println!(
                "doctor {:<24} {:?} {}",
                check.id,
                check.status,
                check.detail.as_deref().unwrap_or("")
            );
        }

        assert_eq!(everything_else(&direct, "").await, before, "nothing changed state");
    }

    /// Start, stop and restart — of a container this test made, and of nothing
    /// else.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs a real container engine; see this file's notes"]
    async fn a_throwaway_container_is_started_stopped_and_restarted() {
        let machine = RealMachine::new();
        let (url, direct) = the_engine(&machine).await;
        // Never pull: if the image is not here, there is no test.
        if let Err(e) = direct.inspect_image(IMAGE).await {
            panic!(
                "this test uses the `{IMAGE}` image and does not pull it. It is not on this engine \
                 ({e}). Pull it yourself if you want to run this."
            );
        }
        let name = format!("sbtest-{}-life", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        println!("the one container this test creates and acts on is {name}");
        let body = json!({
            "Image": IMAGE,
            "Cmd": ["sh", "-c", "echo sbtest-says-hello; exec sleep 300"],
            "Labels": { TEST_LABEL: "1" },
            "NetworkDisabled": true,
            "HostConfig": { "NetworkMode": "none", "RestartPolicy": { "Name": "no" } },
        });
        let id = direct.create_container(Some(&name), &body).await.expect("create the container");

        let outcome = exercise(&machine, &url, &direct, &id, &name).await;

        // Clean up first, by the id the engine gave, after reading its label
        // back; then say how it went.
        match direct.remove_labelled_container(&id, TEST_LABEL, "1").await {
            Ok(()) | Err(EngineError::NotFound { .. }) => {}
            Err(e) => panic!("could not remove {name} ({id}): {e}"),
        }
        assert!(
            matches!(direct.inspect_container(&id).await, Err(EngineError::NotFound { .. })),
            "{name} is gone"
        );
        if let Err(why) = outcome {
            panic!("{why}");
        }
    }

    async fn exercise(
        machine: &Arc<RealMachine>,
        url: &str,
        direct: &Client,
        id: &str,
        name: &str,
    ) -> Result<(), String> {
        let before = everything_else(direct, id).await;

        let harness = Harness::start("ct-real-life", |_config, _home| {}).await;
        harness.runtime.containers.install_host(machine.clone());
        let client = harness.client().await;
        let engine = Some(url.to_string());
        let mut watching = client
            .subscribe(vec![Topic::Containers])
            .await
            .map_err(|e| format!("subscribe: {e}"))?;
        // Give the watcher a moment to be following the engine before anything
        // happens on it.
        tokio::time::sleep(Duration::from_secs(2)).await;

        let ask = |request: Request| async {
            let what = request.command();
            client.request(request).await.map_err(|e| format!("`{what}`: {e}"))
        };
        let action = |reply: Reply| match reply {
            Reply::ContainerAction(done) => Ok(done),
            other => Err(format!("expected an action reply, got {other:?}")),
        };

        let started = action(
            ask(Request::ContainersStart { engine: engine.clone(), id: id.to_string() }).await?,
        )?;
        if !(started.changed && started.state == "running" && started.id == id) {
            return Err(format!("start: {started:?}"));
        }
        if started.name != name || started.action != ContainerVerb::Start {
            return Err(format!("start named the wrong thing: {started:?}"));
        }
        // An engine that listens at two addresses is found twice and announces
        // twice, once as each; the one that was asked is among them.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            match next_change(&mut watching, left).await {
                Some(engine) if engine == url => break,
                Some(_) => {}
                None => return Err("starting it was not announced on the containers topic".into()),
            }
        }
        let again = action(
            ask(Request::ContainersStart { engine: engine.clone(), id: id.to_string() }).await?,
        )?;
        if again.changed {
            return Err(format!("starting a running container changed something: {again:?}"));
        }

        tokio::time::sleep(Duration::from_millis(500)).await;
        let logs = ask(Request::ContainersLogs {
            engine: engine.clone(),
            id: id.to_string(),
            tail: Some(10),
            timestamps: Some(true),
        })
        .await?;
        let Reply::ContainerLogs(logs) = logs else { return Err("not a log reply".into()) };
        if !logs.lines.iter().any(|l| l.text == "sbtest-says-hello" && l.time.is_some()) {
            return Err(format!("the log tail did not have the line it printed: {:?}", logs.lines));
        }

        let shell =
            ask(Request::ContainersTerminal { engine: engine.clone(), id: id.to_string() }).await?;
        let Reply::Terminal(shell) = shell else { return Err("not a terminal reply".into()) };
        println!("terminal: {:?}", shell.argv);
        if shell.argv.first().map(String::as_str) != Some("docker")
            || !shell.argv.iter().any(|a| a == id)
        {
            return Err(format!(
                "the terminal command does not name the container: {:?}",
                shell.argv
            ));
        }

        // `sleep` as process 1 ignores the polite signal, so each of these waits
        // out its one second and is then killed — the slow path, on purpose.
        let restarted = action(
            ask(Request::ContainersRestart {
                engine: engine.clone(),
                id: id[..12].to_string(),
                timeout_secs: Some(1),
            })
            .await?,
        )?;
        if !(restarted.changed && restarted.state == "running" && restarted.id == id) {
            return Err(format!("restart: {restarted:?}"));
        }
        let stopped = action(
            ask(Request::ContainersStop {
                engine: engine.clone(),
                id: id.to_string(),
                timeout_secs: Some(1),
            })
            .await?,
        )?;
        if !(stopped.changed && stopped.state == "exited") {
            return Err(format!("stop: {stopped:?}"));
        }
        let again = action(
            ask(Request::ContainersStop {
                engine: engine.clone(),
                id: id.to_string(),
                timeout_secs: Some(1),
            })
            .await?,
        )?;
        if again.changed {
            return Err(format!("stopping a stopped container changed something: {again:?}"));
        }

        // By name it is refused, and so is the terminal now that it is stopped.
        for refused in [
            Request::ContainersStart { engine: engine.clone(), id: name.to_string() },
            Request::ContainersTerminal { engine: engine.clone(), id: id.to_string() },
        ] {
            let what = refused.command();
            if client.request(refused).await.is_ok() {
                return Err(format!("`{what}` should have been refused"));
            }
        }

        let read = || std::fs::read_to_string(harness.paths.event_log()).unwrap_or_default();
        wait_for(Duration::from_secs(10), || read().contains("containers.stopped")).await;
        let events = read();
        for kind in ["containers.started", "containers.restarted", "containers.stopped"] {
            if !events.contains(kind) {
                return Err(format!("the activity log has no {kind}"));
            }
        }

        let after = everything_else(direct, id).await;
        if after != before {
            return Err(format!(
                "another container changed state while this ran.\nbefore: {before:#?}\nafter: {after:#?}"
            ));
        }
        println!("{} other containers were looked at before and after: none changed", before.len());
        Ok(())
    }

    /// The real `wsl.exe`, asked the two things it may be asked.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "runs the real wsl.exe (read-only); see this file's notes"]
    async fn real_wsl_is_listed_by_reading() {
        let machine = RealMachine::new();
        let harness = Harness::start("ct-real-wsl", |_config, _home| {}).await;
        harness.runtime.containers.install_host(machine.clone());
        let client = harness.client().await;

        let wsl = expect!(Reply::WslDistros, harness.call(&client, Request::WslList {}).await);
        println!(
            "wsl: {:?}, version {:?}, kernel {:?}, {:?}",
            wsl.availability, wsl.version, wsl.kernel, wsl.reason
        );
        for d in &wsl.distros {
            println!(
                "  {}{:<28} {:?} wsl{} {:?} {}",
                if d.default { "* " } else { "  " },
                d.name,
                d.state,
                d.version.map(|v| v.to_string()).unwrap_or_default(),
                d.kind,
                d.managed_by.as_deref().unwrap_or("")
            );
        }
        if cfg!(windows) {
            assert!(matches!(
                wsl.availability,
                WslAvailability::Ok | WslAvailability::NotInstalled
            ));
        } else {
            assert_eq!(wsl.availability, WslAvailability::NotWindows);
        }

        let doctor =
            expect!(Reply::Doctor, harness.call(&client, Request::Doctor { fix: false }).await);
        for check in doctor.checks.iter().filter(|c| c.id.starts_with("wsl.")) {
            println!(
                "doctor {:<12} {:?} {}",
                check.id,
                check.status,
                check.detail.as_deref().unwrap_or("")
            );
        }

        let ran = machine.ran.lock().expect("the record").clone();
        for args in &ran {
            assert!(
                args == &["--list", "--verbose"] || args == &["--version"],
                "ran `wsl.exe {}`",
                args.join(" ")
            );
        }
    }
}
