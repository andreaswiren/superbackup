//! A pretend Docker engine that remembers what was done to it.
//!
//! `containers_engine.rs` has a fake that answers each request from a
//! closure, which is right for testing the client one call at a time. The
//! tests that drive a whole daemon need something that behaves like an
//! engine *over* time: a container that is stopped stays stopped, stopping
//! it is announced on the event stream, a container created with `--rm`
//! is gone afterwards. This is that.
//!
//! It listens on a loopback port in the test's own process. Nothing here
//! talks to a real engine, and every name, id, path and secret in it is
//! invented.
//!
//! What a test can ask of it afterwards is the half that matters most:
//! [`FakeDocker::changes`] is every request that was not a read, so "the
//! daemon stopped exactly this container and did nothing else to anything"
//! is an assertion on a list.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use superbackup_core::containers::docker::Endpoint;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;

/// A secret planted in every place an engine keeps one — environment, label
/// value, command line. No reply, event or log line may ever contain it.
pub const ENGINE_SECRET: &str = "s3cr3t-hunter2-never-leaves-the-engine";

/// The running compose container: `shop-db-1`.
pub const DB_ID: &str = "1111111111111111111111111111111111111111111111111111111111111111";
/// A stopped container outside any project: `scratch`.
pub const SCRATCH_ID: &str = "2222222222222222222222222222222222222222222222222222222222222222";
/// A running container created with `--rm`: `oneshot`.
pub const ONESHOT_ID: &str = "3333333333333333333333333333333333333333333333333333333333333333";
/// A running container whose *name* is twelve hex digits — the beginning of
/// nobody's id.
pub const HEXNAME_ID: &str = "4444444444444444444444444444444444444444444444444444444444444444";
pub const HEXNAME: &str = "abcdef012345";

/// One container, as the fake engine holds it.
#[derive(Debug, Clone)]
pub struct FakeContainer {
    pub id: String,
    pub name: String,
    pub image: String,
    pub image_id: String,
    pub path: String,
    pub args: Vec<String>,
    pub running: bool,
    pub auto_remove: bool,
    pub tty: bool,
    pub env: Vec<String>,
    pub labels: BTreeMap<String, String>,
    pub stop_timeout: Option<i64>,
    /// `(stream, line)`: 1 is standard output, 2 is standard error.
    pub log: Vec<(u8, String)>,
    pub volume: Option<String>,
    pub network: String,
    /// The `t` the engine was last given on a stop or restart.
    pub last_timeout: Option<String>,
    pub paused: bool,
    /// Made and never started, as a helper is.
    pub created: bool,
}

impl FakeContainer {
    pub fn new(id: &str, name: &str, image: &str, running: bool) -> FakeContainer {
        FakeContainer {
            id: id.to_string(),
            name: name.to_string(),
            image: image.to_string(),
            image_id: format!("sha256:{}", id[..1].repeat(64)),
            path: "sleep".into(),
            args: vec!["infinity".into()],
            running,
            auto_remove: false,
            tty: false,
            env: vec!["PATH=/usr/bin".into()],
            labels: BTreeMap::new(),
            stop_timeout: None,
            log: Vec::new(),
            volume: None,
            network: "bridge".into(),
            last_timeout: None,
            paused: false,
            created: false,
        }
    }

    fn state(&self) -> &'static str {
        if self.paused {
            "paused"
        } else if self.running {
            "running"
        } else if self.created {
            "created"
        } else {
            "exited"
        }
    }

    fn summary(&self) -> Value {
        let mounts: Vec<Value> = self
            .volume
            .iter()
            .map(|volume| {
                json!({
                    "Type": "volume",
                    "Name": volume,
                    "Source": format!("/var/lib/fake-engine/volumes/{volume}/_data"),
                    "Destination": "/data",
                    "RW": true
                })
            })
            .collect();
        json!({
            "Id": self.id,
            "Names": [format!("/{}", self.name)],
            "Image": self.image,
            "ImageID": self.image_id,
            "Command": format!("{} {}", self.path, self.args.join(" ")),
            "Created": 1_796_860_000,
            "State": self.state(),
            "Status": if self.running { "Up 2 hours" } else { "Exited (0) 6 hours ago" },
            "Ports": if self.running && self.name == "shop-db-1" {
                json!([{"IP": "127.0.0.1", "PrivatePort": 5432, "PublicPort": 5432, "Type": "tcp"}])
            } else {
                Value::Null
            },
            "Labels": self.labels,
            "Mounts": mounts,
            "NetworkSettings": {"Networks": {self.network.clone(): {"IPAddress": "172.20.0.2"}}}
        })
    }

    fn inspect(&self) -> Value {
        let mounts = self.summary()["Mounts"].clone();
        json!({
            "Id": self.id,
            "Name": format!("/{}", self.name),
            "Created": "2026-12-01T08:00:00.000000000Z",
            "Path": self.path,
            "Args": self.args,
            "Image": self.image_id,
            "Platform": "linux",
            "State": {
                "Status": self.state(),
                "Running": self.running,
                "Paused": self.paused,
                "StartedAt": "2026-12-10T07:00:00Z"
            },
            "Config": {
                "Image": self.image,
                "Env": self.env,
                "Labels": self.labels,
                "Tty": self.tty,
                "StopTimeout": self.stop_timeout
            },
            "HostConfig": {
                "AutoRemove": self.auto_remove,
                "NetworkMode": self.network,
                "RestartPolicy": {"Name": "unless-stopped", "MaximumRetryCount": 0},
                "Binds": self.volume.iter().map(|v| format!("{v}:/data")).collect::<Vec<_>>(),
                "PortBindings": if self.name == "shop-db-1" {
                    json!({"5432/tcp": [{"HostIp": "127.0.0.1", "HostPort": "5432"}]})
                } else {
                    json!({})
                }
            },
            "Mounts": mounts,
            "NetworkSettings": {
                "Networks": {self.network.clone(): {"IPAddress": "172.20.0.2", "Aliases": ["db"]}}
            }
        })
    }
}

/// Everything the fake engine holds.
#[derive(Debug)]
pub struct State {
    pub containers: Vec<FakeContainer>,
    /// `(method, path and query)` of every request, in order, with the API
    /// version prefix removed.
    asked: Vec<(String, String)>,
    /// How many `/events` subscriptions are open right now.
    event_streams: usize,
    /// How many have ever been opened.
    event_streams_opened: usize,
    /// How long `/system/df` takes to answer.
    pub df_delay: Duration,
    /// Answer `/events` with an error, as an engine without them would.
    pub no_events: bool,
    /// The API version announced by `/_ping`.
    pub api_version: String,
    /// What `/info` gives as the engine's own identifier.
    pub engine_id: String,
    /// Requests the engine never answers: any whose `METHOD /path` contains
    /// one of these. How a test stops a flow dead at a chosen point.
    pub hang: Vec<String>,
    /// Requests the engine refuses: `(part of METHOD /path, status, message)`.
    pub fail: Vec<(String, u16, String)>,
    /// What each volume holds, as the bytes of the archive the engine serves
    /// for it. A volume not named here holds [`volume_bytes`] of its name.
    pub volume_data: BTreeMap<String, Vec<u8>>,
    /// Volumes that exist beside the two every listing has.
    pub extra_volumes: Vec<String>,
    /// Send half of an archive and then nothing, as a stalled copy would.
    pub archive_stall: bool,
    /// Image references `GET /images/{name}/json` knows.
    pub images: Vec<String>,
    /// The document of every container the engine was asked to create.
    pub created: Vec<Value>,
    /// Volumes made through `POST /volumes/create`, with their labels.
    pub made_volumes: BTreeMap<String, BTreeMap<String, String>>,
    /// Volumes deleted through `DELETE /volumes/{name}`.
    pub removed_volumes: Vec<String>,
    /// The archive unpacked into each volume through a helper, as received.
    pub received: BTreeMap<String, Vec<u8>>,
    /// Networks made through `POST /networks/create`: the request's
    /// document, with the `Id` the engine gave it.
    pub made_networks: Vec<Value>,
    /// `(network, container)` of every `POST /networks/{id}/connect`.
    pub connected: Vec<(String, String)>,
    /// What each `POST /images/load` was told it holds.
    pub loaded: Vec<Vec<String>>,
    /// Image names `GET /images/json` leaves out, as if never pulled.
    pub hidden_images: Vec<String>,
    /// Refuse to create a network that asks for an address range, as an
    /// engine does when the range is taken.
    pub refuse_subnets: bool,
    /// Requests that are carried out and then never answered: any whose
    /// `METHOD /path` contains one of these.
    pub hang_after: Vec<String>,
    /// Networks `GET /networks` leaves out, as if never made.
    pub hidden_networks: Vec<String>,
}

/// What the fake engine serves as the archive of a volume nobody filled.
pub fn volume_bytes(name: &str) -> Vec<u8> {
    let mut bytes = format!("archive of the volume {name}\n").into_bytes();
    bytes.resize(96 * 1024, b'v');
    bytes
}

/// What the fake engine serves as a saved image: an archive that names
/// the image, which is as much of `docker save` as it reads back.
pub fn image_bytes(reference: &str) -> Vec<u8> {
    let mut bytes = saved_image(&[reference]);
    // Zeroes after the end of an archive are part of no entry.
    bytes.resize(bytes.len().max(48 * 1024), 0);
    bytes
}

struct Shared {
    state: Mutex<State>,
    events: broadcast::Sender<String>,
}

/// The engine. Dropping it stops it.
pub struct FakeDocker {
    pub endpoint: Endpoint,
    shared: Arc<Shared>,
    accept: tokio::task::JoinHandle<()>,
}

impl Drop for FakeDocker {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

/// The containers every test starts with.
pub fn fixture() -> Vec<FakeContainer> {
    let mut db = FakeContainer::new(DB_ID, "shop-db-1", "postgres:16", true);
    db.path = "docker-entrypoint.sh".into();
    db.args = vec!["postgres".into(), "-c".into(), format!("password={ENGINE_SECRET}")];
    db.env = vec![
        format!("POSTGRES_PASSWORD={ENGINE_SECRET}"),
        format!("DATABASE_URL=postgres://shop:{ENGINE_SECRET}@db/shop"),
        format!("MOTD={ENGINE_SECRET}"),
        "PATH=/usr/local/bin:/usr/bin".into(),
    ];
    db.labels = BTreeMap::from([
        ("com.docker.compose.project".to_string(), "shop".to_string()),
        ("com.docker.compose.service".to_string(), "db".to_string()),
        ("com.docker.compose.project.working_dir".to_string(), "/work/shop".to_string()),
        (
            "com.docker.compose.project.config_files".to_string(),
            "/work/shop/compose.yaml".to_string(),
        ),
        (
            "traefik.http.middlewares.auth.basicauth.users".to_string(),
            format!("admin:{ENGINE_SECRET}"),
        ),
    ]);
    db.stop_timeout = Some(45);
    db.volume = Some("shop_db".into());
    db.network = "shop_default".into();
    db.log = vec![
        (1, "2026-12-10T09:15:01.000000000Z database system is starting".into()),
        (2, "2026-12-10T09:15:02.000000000Z warning: slow checkpoint".into()),
        (1, "2026-12-10T09:15:03.000000000Z ready to accept connections".into()),
        (
            1,
            "2026-12-10T09:15:04.000000000Z connecting with AWS_SECRET_ACCESS_KEY=abc/def+123"
                .into(),
        ),
    ];

    let scratch = FakeContainer::new(SCRATCH_ID, "scratch", "scratchpad:dev", false);

    let mut oneshot = FakeContainer::new(ONESHOT_ID, "oneshot", "alpine:3", true);
    oneshot.auto_remove = true;

    let hexname = FakeContainer::new(HEXNAME_ID, HEXNAME, "alpine:3", true);

    vec![db, scratch, oneshot, hexname]
}

impl FakeDocker {
    /// Start an engine holding [`fixture`].
    pub async fn start() -> FakeDocker {
        FakeDocker::with(fixture()).await
    }

    pub async fn with(containers: Vec<FakeContainer>) -> FakeDocker {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind a loopback port");
        FakeDocker::on(listener, containers)
    }

    /// Start on a port chosen earlier — how an engine that was off comes
    /// back at the address it had.
    pub async fn at(port: u16, containers: Vec<FakeContainer>) -> FakeDocker {
        let listener =
            TcpListener::bind(("127.0.0.1", port)).await.expect("bind the engine's old port");
        FakeDocker::on(listener, containers)
    }

    fn on(listener: TcpListener, containers: Vec<FakeContainer>) -> FakeDocker {
        let port = listener.local_addr().expect("local address").port();
        let (events, _) = broadcast::channel(256);
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                containers,
                asked: Vec::new(),
                event_streams: 0,
                event_streams_opened: 0,
                df_delay: Duration::ZERO,
                no_events: false,
                api_version: "1.47".into(),
                // Its own, so that two fake engines are two engines.
                engine_id: format!("FAKE:{port}"),
                hang: Vec::new(),
                fail: Vec::new(),
                volume_data: BTreeMap::new(),
                extra_volumes: Vec::new(),
                archive_stall: false,
                images: vec!["postgres:16".into(), "scratchpad:dev".into(), "alpine:3".into()],
                created: Vec::new(),
                made_volumes: BTreeMap::new(),
                removed_volumes: Vec::new(),
                received: BTreeMap::new(),
                made_networks: Vec::new(),
                connected: Vec::new(),
                loaded: Vec::new(),
                hidden_images: Vec::new(),
                refuse_subnets: false,
                hang_after: Vec::new(),
                hidden_networks: Vec::new(),
            }),
            events,
        });
        let serving = Arc::clone(&shared);
        let accept = tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    return;
                };
                let shared = Arc::clone(&serving);
                tokio::spawn(async move {
                    let _ = serve(socket, &shared).await;
                });
            }
        });
        FakeDocker { endpoint: Endpoint::Tcp { host: "127.0.0.1".into(), port }, shared, accept }
    }

    /// A loopback port with nothing listening on it: an engine that is off.
    pub async fn free_port() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind a loopback port");
        listener.local_addr().expect("local address").port()
    }

    pub fn port(&self) -> u16 {
        match &self.endpoint {
            Endpoint::Tcp { port, .. } => *port,
            _ => unreachable!("the fake engine is always on a port"),
        }
    }

    /// The address, as `containers.engines` reports it.
    pub fn url(&self) -> String {
        self.endpoint.url()
    }

    /// Look at, or change, what the engine holds.
    pub fn state<T>(&self, with: impl FnOnce(&mut State) -> T) -> T {
        with(&mut self.shared.state.lock().expect("the fake engine's state"))
    }

    pub fn container(&self, name: &str) -> Option<FakeContainer> {
        self.state(|s| s.containers.iter().find(|c| c.name == name).cloned())
    }

    /// Every request so far, the ping excluded.
    pub fn asked(&self) -> Vec<(String, String)> {
        self.state(|s| s.asked.iter().filter(|(_, target)| target != "/_ping").cloned().collect())
    }

    /// Every request that was not a read: the engine's whole record of what
    /// was *done* to it.
    pub fn changes(&self) -> Vec<String> {
        self.asked()
            .into_iter()
            .filter(|(method, _)| method != "GET" && method != "HEAD")
            .map(|(method, target)| format!("{method} {target}"))
            .collect()
    }

    /// How many `/events` subscriptions are open now.
    pub fn event_streams(&self) -> usize {
        self.state(|s| s.event_streams)
    }

    pub fn event_streams_opened(&self) -> usize {
        self.state(|s| s.event_streams_opened)
    }

    /// Announce something on the event stream, as the engine would when it
    /// happened by somebody else's hand.
    pub fn emit(&self, kind: &str, action: &str, id: &str) {
        let _ = self.shared.events.send(event_line(kind, action, id));
    }

    /// Stop answering, and hang up on everybody: the engine is quit.
    pub fn quit(&self) {
        self.accept.abort();
        let _ = self.shared.events.send(HANG_UP.to_string());
    }
}

const HANG_UP: &str = "\u{0}hang-up";

fn event_line(kind: &str, action: &str, id: &str) -> String {
    json!({
        "Type": kind,
        "Action": action,
        "Actor": {"ID": id, "Attributes": {"name": "not-for-the-wire"}},
        "time": 1_796_860_100,
        "timeNano": 1_796_860_100_000_000_000u64
    })
    .to_string()
        + "\n"
}

struct Answer {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

impl Answer {
    fn json(status: u16, value: &Value) -> Answer {
        Answer {
            status,
            headers: vec![("Content-Type", "application/json".into())],
            body: value.to_string().into_bytes(),
        }
    }

    fn empty(status: u16) -> Answer {
        Answer { status, headers: Vec::new(), body: Vec::new() }
    }

    fn error(status: u16, message: &str) -> Answer {
        Answer::json(status, &json!({ "message": message }))
    }
}

/// The payload of a chunked body, once all of it has arrived.
fn dechunk(raw: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut at = 0;
    loop {
        let line_end = at + find(&raw[at..], b"\r\n")?;
        let line = std::str::from_utf8(&raw[at..line_end]).ok()?;
        let size = usize::from_str_radix(line.split(';').next()?.trim(), 16).ok()?;
        let start = line_end + 2;
        if size == 0 {
            return Some(out);
        }
        let end = start.checked_add(size)?;
        if raw.len() < end + 2 {
            return None;
        }
        out.extend_from_slice(&raw[start..end]);
        at = end + 2;
    }
}

/// One entry of a hand-made archive: `(name, type flag, link target, data)`.
pub type TarEntry<'a> = (&'a str, u8, &'a str, &'a [u8]);

/// A tar archive, written by hand so that a test can put anything in it —
/// including names no well-behaved writer would accept.
pub fn tar_with(entries: &[TarEntry<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, kind, link, data) in entries {
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..108].copy_from_slice(b"0000644\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        header[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[156] = *kind;
        header[157..157 + link.len()].copy_from_slice(link.as_bytes());
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        header[148..156].copy_from_slice(b"        ");
        let sum: u32 = header.iter().map(|b| u32::from(*b)).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
        out.resize(out.len() + (512 - data.len() % 512) % 512, 0);
    }
    out.resize(out.len() + 1024, 0);
    out
}

/// An ordinary archive of ordinary files.
pub fn tar_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let entries: Vec<TarEntry<'_>> =
        files.iter().map(|(name, data)| (*name, b'0', "", *data)).collect();
    tar_with(&entries)
}

/// A `docker save` archive, as far as this engine reads one: a
/// `manifest.json` naming what it holds.
pub fn saved_image(references: &[&str]) -> Vec<u8> {
    let manifest = json!([{ "Config": "config.json", "RepoTags": references, "Layers": [] }]);
    tar_of(&[("manifest.json", manifest.to_string().as_bytes()), ("config.json", b"{}")])
}

/// The files of an archive, read by hand: `(name, data)` for each.
pub fn tar_files(archive: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    let mut at = 0;
    while at + 512 <= archive.len() {
        let header = &archive[at..at + 512];
        if header.iter().all(|b| *b == 0) {
            break;
        }
        let name_end = header[..100].iter().position(|b| *b == 0).unwrap_or(100);
        let name = String::from_utf8_lossy(&header[..name_end]).into_owned();
        let size_text = String::from_utf8_lossy(&header[124..135]).into_owned();
        let Ok(size) = usize::from_str_radix(size_text.trim_matches(['\0', ' ']), 8) else { break };
        let start = at + 512;
        let Some(data) = archive.get(start..start + size) else { break };
        files.push((name, data.to_vec()));
        at = start + size + (512 - size % 512) % 512;
    }
    files
}

/// The names a `docker save` archive says it holds: the `RepoTags` of its
/// `manifest.json`.
fn names_in_saved_image(archive: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    for (name, data) in tar_files(archive) {
        if name != "manifest.json" {
            continue;
        }
        if let Ok(Value::Array(images)) = serde_json::from_slice::<Value>(&data) {
            for image in images {
                for tag in image["RepoTags"].as_array().into_iter().flatten() {
                    names.extend(tag.as_str().map(str::to_string));
                }
            }
        }
    }
    names
}

fn labels_of(document: &Value) -> BTreeMap<String, String> {
    document["Labels"]
        .as_object()
        .map(|labels| {
            labels
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// `/v1.47/containers/json` → `/containers/json`.
fn without_version(target: &str) -> &str {
    if let Some(rest) = target.strip_prefix("/v") {
        if let Some(slash) = rest.find('/') {
            if rest[..slash].chars().all(|c| c.is_ascii_digit() || c == '.') {
                return &rest[slash..];
            }
        }
    }
    target
}

fn query_value(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| v.to_string())
    })
}

/// Find a container the way an engine does: by id, then by name, then by
/// the beginning of an id when that is unambiguous.
fn resolve(containers: &[FakeContainer], reference: &str) -> Result<usize, Answer> {
    if let Some(at) = containers.iter().position(|c| c.id == reference) {
        return Ok(at);
    }
    if let Some(at) = containers.iter().position(|c| c.name == reference) {
        return Ok(at);
    }
    let matching: Vec<usize> = containers
        .iter()
        .enumerate()
        .filter(|(_, c)| !reference.is_empty() && c.id.starts_with(reference))
        .map(|(at, _)| at)
        .collect();
    match matching.as_slice() {
        [one] => Ok(*one),
        [] => Err(Answer::error(404, &format!("No such container: {reference}"))),
        _ => Err(Answer::error(
            400,
            &format!("multiple IDs found with provided prefix: {reference}"),
        )),
    }
}

async fn serve(mut socket: TcpStream, shared: &Arc<Shared>) -> std::io::Result<()> {
    let mut buffer = Vec::new();
    let head_end = loop {
        if let Some(at) = find(&buffer, b"\r\n\r\n") {
            break at;
        }
        let mut piece = [0u8; 4096];
        let n = socket.read(&mut piece).await?;
        if n == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&piece[..n]);
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
    let mut request_line = head.split("\r\n").next().unwrap_or_default().split(' ');
    let method = request_line.next().unwrap_or_default().to_string();
    let target = without_version(request_line.next().unwrap_or_default()).to_string();
    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    let (path, query) = (path.to_string(), query.to_string());

    shared.state.lock().expect("state").asked.push((method.clone(), target.clone()));

    // The body, when one was announced: creating a container sends one.
    let announced = head
        .split("\r\n")
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let chunked =
        head.split("\r\n").filter_map(|line| line.split_once(':')).any(|(name, value)| {
            name.eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
        });
    let mut body = buffer[head_end + 4..].to_vec();
    if chunked {
        // An archive of unknown length: read to the last chunk, then take
        // the framing off.
        let mut whole = None;
        while whole.is_none() {
            whole = dechunk(&body);
            if whole.is_some() {
                break;
            }
            let mut piece = [0u8; 16 * 1024];
            let n = socket.read(&mut piece).await?;
            if n == 0 {
                // The sender went away part-way: nothing was received whole.
                return Ok(());
            }
            body.extend_from_slice(&piece[..n]);
        }
        body = whole.unwrap_or_default();
    }
    while body.len() < announced {
        let mut piece = [0u8; 4096];
        let n = socket.read(&mut piece).await?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&piece[..n]);
    }

    // What `hang` and `fail` are matched against: the request line, query
    // and all, so a test can pick out one container's creation by name.
    let line = format!("{method} {target}");
    let (hangs, refusal, stall, hangs_after) = {
        let state = shared.state.lock().expect("state");
        (
            state.hang.iter().any(|part| line.contains(part.as_str())),
            state.fail.iter().find(|(part, _, _)| line.contains(part.as_str())).cloned(),
            state.archive_stall,
            state.hang_after.iter().any(|part| line.contains(part.as_str())),
        )
    };
    if hangs {
        // Never answered. The socket is held open until the client gives up.
        std::future::pending::<()>().await;
    }

    if method == "GET" && path == "/events" {
        return serve_events(socket, shared).await;
    }
    if method == "GET" && path == "/system/df" {
        let delay = shared.state.lock().expect("state").df_delay;
        tokio::time::sleep(delay).await;
    }
    let answer = match refusal {
        Some((_, status, message)) => Answer::error(status, &message),
        None => answer(shared, &method, &path, &query, &body),
    };
    if hangs_after {
        // Done, and never said so: what a caller sees when it is killed, or
        // the connection dies, between the engine acting and answering.
        std::future::pending::<()>().await;
    }

    if stall && answer.status == 200 && path.ends_with("/archive") {
        let half = answer.body.len() / 2;
        let head = format!(
            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/x-tar\r\n\
             Content-Length: {}\r\n\r\n",
            answer.body.len()
        );
        socket.write_all(head.as_bytes()).await?;
        socket.write_all(&answer.body[..half]).await?;
        socket.flush().await?;
        std::future::pending::<()>().await;
    }

    let mut out =
        format!("HTTP/1.1 {} Whatever\r\nConnection: close\r\n", answer.status).into_bytes();
    for (name, value) in &answer.headers {
        out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
    }
    // 204 and 304 have no body and must not declare one.
    if answer.status != 204 && answer.status != 304 {
        out.extend_from_slice(format!("Content-Length: {}\r\n", answer.body.len()).as_bytes());
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(&answer.body);
    socket.write_all(&out).await?;
    socket.flush().await
}

/// An open `/events` subscription: one chunk per event until the client
/// goes away or the engine quits.
async fn serve_events(mut socket: TcpStream, shared: &Arc<Shared>) -> std::io::Result<()> {
    if shared.state.lock().expect("state").no_events {
        let body = json!({ "message": "events are not implemented" }).to_string();
        let out = format!(
            "HTTP/1.1 501 Whatever\r\nConnection: close\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(out.as_bytes()).await?;
        return socket.flush().await;
    }
    let mut events = shared.events.subscribe();
    {
        let mut state = shared.state.lock().expect("state");
        state.event_streams += 1;
        state.event_streams_opened += 1;
    }
    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                Transfer-Encoding: chunked\r\n\r\n";
    let result: std::io::Result<()> = async {
        socket.write_all(head.as_bytes()).await?;
        socket.flush().await?;
        let mut scrap = [0u8; 64];
        loop {
            tokio::select! {
                line = events.recv() => {
                    let Ok(line) = line else { break };
                    if line == HANG_UP {
                        break;
                    }
                    socket.write_all(format!("{:x}\r\n", line.len()).as_bytes()).await?;
                    socket.write_all(line.as_bytes()).await?;
                    socket.write_all(b"\r\n").await?;
                    socket.flush().await?;
                }
                // The client says nothing more on this connection, so
                // anything read here is it hanging up.
                read = socket.read(&mut scrap) => {
                    if matches!(read, Ok(0) | Err(_)) {
                        break;
                    }
                }
            }
        }
        Ok(())
    }
    .await;
    shared.state.lock().expect("state").event_streams -= 1;
    result
}

/// How the id of every container the fake engine was asked to make begins.
/// No fixture container's id does, so "only something we made was removed"
/// is a test on a prefix.
pub const MADE_PREFIX: &str = "ffee";

fn tar_answer(body: Vec<u8>) -> Answer {
    Answer { status: 200, headers: vec![("Content-Type", "application/x-tar".into())], body }
}

fn answer(shared: &Arc<Shared>, method: &str, path: &str, query: &str, body: &[u8]) -> Answer {
    let mut state = shared.state.lock().expect("state");
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    match (method, segments.as_slice()) {
        ("POST", ["containers", reference, verb @ ("pause" | "unpause")]) => {
            let at = match resolve(&state.containers, reference) {
                Ok(at) => at,
                Err(refusal) => return refusal,
            };
            let container = &mut state.containers[at];
            match *verb {
                "pause" if !container.running => Answer::error(409, "Container is not running"),
                "pause" if container.paused => Answer::error(409, "Container is already paused"),
                "pause" => {
                    container.paused = true;
                    Answer::empty(204)
                }
                _ if !container.paused => Answer::error(409, "Container is not paused"),
                _ => {
                    container.paused = false;
                    Answer::empty(204)
                }
            }
        }
        ("POST", ["containers", "create"]) => {
            let Ok(document) = serde_json::from_slice::<Value>(body) else {
                return Answer::error(400, "the request body is not JSON");
            };
            let name = query_value(query, "name").unwrap_or_else(|| "unnamed".to_string());
            if state.containers.iter().any(|c| c.name == name) {
                return Answer::error(409, &format!("Conflict. The name {name} is in use."));
            }
            let image = document["Image"].as_str().unwrap_or_default().to_string();
            if !state.images.contains(&image) {
                return Answer::error(404, &format!("No such image: {image}"));
            }
            // A fresh id each time, as an engine gives.
            let id = format!("{MADE_PREFIX}{:060x}", state.asked.len());
            let mut made = FakeContainer::new(&id, &name, &image, false);
            made.created = true;
            made.labels = labels_of(&document);
            if let Some(env) = document["Env"].as_array() {
                made.env = env.iter().filter_map(Value::as_str).map(str::to_string).collect();
            }
            made.volume = document["HostConfig"]["Binds"][0]
                .as_str()
                .and_then(|bind| bind.split(':').next())
                .map(str::to_string);
            made.network = "none".into();
            state.containers.push(made);
            state.created.push(document.clone());
            Answer::json(201, &json!({ "Id": id, "Warnings": [] }))
        }
        ("DELETE", ["containers", reference]) => match resolve(&state.containers, reference) {
            Ok(at) => {
                let forced = query_value(query, "force").is_some_and(|v| v == "1" || v == "true");
                if state.containers[at].running && !forced {
                    return Answer::error(
                        409,
                        "cannot remove container: container is running: stop the container \
                         before removing or force remove",
                    );
                }
                state.containers.remove(at);
                Answer::empty(204)
            }
            Err(refusal) => refusal,
        },
        ("PUT", ["containers", reference, "archive"]) => {
            match resolve(&state.containers, reference) {
                Ok(at) => match state.containers[at].volume.clone() {
                    Some(volume) => {
                        state.received.insert(volume, body.to_vec());
                        Answer::empty(200)
                    }
                    None => Answer::error(404, "Could not find the file in the container"),
                },
                Err(refusal) => refusal,
            }
        }
        ("POST", ["images", "load"]) => {
            let names = names_in_saved_image(body);
            if names.is_empty() {
                return Answer::json(
                    200,
                    &json!({"errorDetail": {"message": "open manifest.json: no such file"},
                            "error": "open manifest.json: no such file"}),
                );
            }
            let mut said = String::new();
            for name in &names {
                if !state.images.contains(name) {
                    state.images.push(name.clone());
                }
                state.hidden_images.retain(|hidden| hidden != name);
                said.push_str(&format!("Loaded image: {name}\n"));
            }
            state.loaded.push(names);
            Answer::json(200, &json!({ "stream": said }))
        }
        ("POST", ["images", "create"]) if query_value(query, "fromImage").is_some() => {
            let name = query_value(query, "fromImage").unwrap_or_default().replace("%2F", "/");
            let tag = query_value(query, "tag").unwrap_or_default().replace("%3A", ":");
            let reference = if tag.starts_with("sha256:") {
                format!("{name}@{tag}")
            } else {
                format!("{name}:{tag}")
            };
            state.hidden_images.retain(|hidden| *hidden != reference);
            if !state.images.contains(&reference) {
                state.images.push(reference.clone());
            }
            Answer::json(
                200,
                &json!({ "status": format!("Downloaded newer image for {reference}") }),
            )
        }
        ("POST", ["volumes", "create"]) => {
            let Ok(document) = serde_json::from_slice::<Value>(body) else {
                return Answer::error(400, "the request body is not JSON");
            };
            let name = document["Name"].as_str().unwrap_or_default().to_string();
            // As an engine does: asked for a volume that exists, it answers
            // with the one that exists, as if it had just made it.
            let builtin = (name == "shop_db"
                || state.extra_volumes.contains(&name)
                || state.volume_data.contains_key(&name))
                && !state.removed_volumes.contains(&name)
                && !state.made_volumes.contains_key(&name);
            let labels = if builtin {
                BTreeMap::new()
            } else {
                state.removed_volumes.retain(|removed| *removed != name);
                state
                    .made_volumes
                    .entry(name.clone())
                    .or_insert_with(|| labels_of(&document))
                    .clone()
            };
            Answer::json(
                201,
                &json!({
                    "Name": name,
                    "Driver": "local",
                    "Mountpoint": format!("/var/lib/fake-engine/volumes/{name}/_data"),
                    "Labels": labels,
                    "Options": {}
                }),
            )
        }
        ("DELETE", ["volumes", name]) => {
            let name = name.to_string();
            let exists = !state.removed_volumes.contains(&name)
                && (name == "shop_db"
                    || state.extra_volumes.contains(&name)
                    || state.made_volumes.contains_key(&name));
            if !exists {
                return Answer::error(404, &format!("get {name}: no such volume"));
            }
            if let Some(user) =
                state.containers.iter().find(|c| c.volume.as_deref() == Some(name.as_str()))
            {
                return Answer::error(
                    409,
                    &format!("remove {name}: volume is in use - [{}]", user.id),
                );
            }
            state.made_volumes.remove(&name);
            state.received.remove(&name);
            state.removed_volumes.push(name);
            Answer::empty(204)
        }
        ("POST", ["networks", "create"]) => {
            let Ok(mut document) = serde_json::from_slice::<Value>(body) else {
                return Answer::error(400, "the request body is not JSON");
            };
            let name = document["Name"].as_str().unwrap_or_default().to_string();
            let taken = ((name == "bridge" || name == "shop_default")
                && !state.hidden_networks.contains(&name))
                || state.made_networks.iter().any(|n| n["Name"] == name.as_str());
            if taken {
                return Answer::error(409, &format!("network with name {name} already exists"));
            }
            let wants_range =
                document["IPAM"]["Config"].as_array().is_some_and(|config| !config.is_empty());
            if state.refuse_subnets && wants_range {
                return Answer::error(403, "Pool overlaps with other one on this address space");
            }
            let id = format!("{MADE_PREFIX}{:060x}", state.asked.len());
            document["Id"] = json!(id);
            state.made_networks.push(document);
            Answer::json(201, &json!({ "Id": id, "Warning": "" }))
        }
        ("DELETE", ["networks", reference]) => {
            let before = state.made_networks.len();
            state.made_networks.retain(|n| n["Id"] != *reference && n["Name"] != *reference);
            if state.made_networks.len() == before {
                Answer::error(404, &format!("network {reference} not found"))
            } else {
                Answer::empty(204)
            }
        }
        ("POST", ["networks", reference, "connect"]) => {
            let Ok(document) = serde_json::from_slice::<Value>(body) else {
                return Answer::error(400, "the request body is not JSON");
            };
            let container = document["Container"].as_str().unwrap_or_default().to_string();
            state.connected.push((reference.to_string(), container));
            Answer::empty(200)
        }
        ("GET", ["containers", reference, "archive"]) => {
            match resolve(&state.containers, reference) {
                Ok(at) => match state.containers[at].volume.clone() {
                    Some(volume) => tar_answer(
                        state
                            .volume_data
                            .get(&volume)
                            .cloned()
                            .unwrap_or_else(|| volume_bytes(&volume)),
                    ),
                    None => Answer::error(404, "Could not find the file in the container"),
                },
                Err(refusal) => refusal,
            }
        }
        ("GET", ["images", "get"]) => {
            let reference = query_value(query, "names")
                .unwrap_or_default()
                .replace("%3A", ":")
                .replace("%2F", "/")
                .replace("%40", "@");
            tar_answer(image_bytes(&reference))
        }
        ("POST", ["images", "create"]) => {
            let repo = query_value(query, "repo").unwrap_or_default().replace("%2F", "/");
            let tag = query_value(query, "tag").unwrap_or_else(|| "latest".to_string());
            state.images.push(format!("{repo}:{tag}"));
            Answer::json(200, &json!({ "status": format!("sha256:{}", "9".repeat(64)) }))
        }
        ("GET", ["images", .., "json"]) if segments.len() > 2 => {
            let reference = segments[1..segments.len() - 1].join("/").replace("%2F", "/");
            if state.images.contains(&reference) {
                Answer::json(
                    200,
                    &json!({ "Id": format!("sha256:{}", "9".repeat(64)), "RepoTags": [reference] }),
                )
            } else {
                Answer::error(404, &format!("No such image: {reference}"))
            }
        }
        ("GET", ["volumes", name]) => {
            let known = (*name == "shop_db"
                || state.extra_volumes.iter().any(|v| v == name)
                || state.volume_data.contains_key(*name)
                || state.made_volumes.contains_key(*name))
                && !state.removed_volumes.iter().any(|v| v == name);
            if known {
                let labels = state.made_volumes.get(*name).cloned().unwrap_or_default();
                Answer::json(
                    200,
                    &json!({
                        "Name": name,
                        "Driver": "local",
                        "Mountpoint": format!("/var/lib/fake-engine/volumes/{name}/_data"),
                        "Labels": labels,
                        "Options": {}
                    }),
                )
            } else {
                Answer::error(404, &format!("get {name}: no such volume"))
            }
        }
        ("GET", ["networks", name])
            if state.made_networks.iter().any(|n| n["Id"] == *name || n["Name"] == *name) =>
        {
            let made = state
                .made_networks
                .iter()
                .find(|n| n["Id"] == *name || n["Name"] == *name)
                .cloned()
                .unwrap_or(Value::Null);
            Answer::json(200, &made)
        }
        ("GET", ["networks", name]) if state.hidden_networks.iter().any(|n| n == name) => {
            Answer::error(404, &format!("network {name} not found"))
        }
        ("GET", ["networks", name]) => Answer::json(
            200,
            &json!({ "Name": name, "Driver": "bridge", "Scope": "local",
                     "IPAM": {"Config": [{"Subnet": "172.20.0.0/16"}]},
                     "Labels": {"note": ENGINE_SECRET} }),
        ),
        ("GET", ["_ping"]) => Answer {
            status: 200,
            headers: vec![
                ("Api-Version", state.api_version.clone()),
                ("Ostype", "linux".to_string()),
            ],
            body: b"OK".to_vec(),
        },
        ("GET", ["version"]) => Answer::json(
            200,
            &json!({
                "Version": "27.5.1",
                "ApiVersion": state.api_version,
                "Os": "linux",
                "Arch": "amd64",
                "Platform": {"Name": "Fake Engine"}
            }),
        ),
        ("GET", ["info"]) => Answer::json(
            200,
            &json!({"ID": state.engine_id, "CgroupDriver": "cgroupfs", "OSType": "linux"}),
        ),
        ("GET", ["containers", "json"]) => {
            let all = query_value(query, "all").is_some_and(|v| v == "1" || v == "true");
            let rows: Vec<Value> = state
                .containers
                .iter()
                .filter(|c| all || c.running)
                .map(FakeContainer::summary)
                .collect();
            Answer::json(200, &Value::Array(rows))
        }
        ("GET", ["containers", reference, "json"]) => match resolve(&state.containers, reference) {
            Ok(at) => Answer::json(200, &state.containers[at].inspect()),
            Err(refusal) => refusal,
        },
        ("GET", ["containers", reference, "logs"]) => match resolve(&state.containers, reference) {
            Ok(at) => {
                let container = &state.containers[at];
                let timestamps = query_value(query, "timestamps").is_some_and(|v| v == "1");
                let tail = query_value(query, "tail").and_then(|v| v.parse::<usize>().ok());
                let skip = tail.map(|n| container.log.len().saturating_sub(n)).unwrap_or(0);
                let mut body = Vec::new();
                for (stream, line) in container.log.iter().skip(skip) {
                    let text = if timestamps {
                        line.clone()
                    } else {
                        line.split_once(' ').map(|(_, rest)| rest.to_string()).unwrap_or_default()
                    };
                    let payload = format!("{text}\n");
                    if container.tty {
                        body.extend_from_slice(payload.as_bytes());
                    } else {
                        body.extend_from_slice(&[*stream, 0, 0, 0]);
                        body.extend_from_slice(&(payload.len() as u32).to_be_bytes());
                        body.extend_from_slice(payload.as_bytes());
                    }
                }
                let kind = if container.tty {
                    "application/vnd.docker.raw-stream"
                } else {
                    "application/vnd.docker.multiplexed-stream"
                };
                Answer { status: 200, headers: vec![("Content-Type", kind.into())], body }
            }
            Err(refusal) => refusal,
        },
        ("POST", ["containers", reference, verb @ ("start" | "stop" | "restart")]) => {
            let at = match resolve(&state.containers, reference) {
                Ok(at) => at,
                Err(refusal) => return refusal,
            };
            let id = state.containers[at].id.clone();
            let timeout = query_value(query, "t");
            let was_running = state.containers[at].running;
            let (status, announce): (u16, Vec<&str>) = match *verb {
                "start" if was_running => (304, vec![]),
                "start" => {
                    state.containers[at].running = true;
                    (204, vec!["start"])
                }
                "stop" if !was_running => (304, vec![]),
                "stop" => {
                    state.containers[at].running = false;
                    state.containers[at].last_timeout = timeout;
                    (204, vec!["kill", "die", "stop"])
                }
                _ => {
                    state.containers[at].running = true;
                    state.containers[at].last_timeout = timeout;
                    (204, vec!["kill", "die", "stop", "start", "restart"])
                }
            };
            let mut lines: Vec<String> =
                announce.iter().map(|action| event_line("container", action, &id)).collect();
            if *verb == "stop" && status == 204 && state.containers[at].auto_remove {
                state.containers.remove(at);
                lines.push(event_line("container", "destroy", &id));
            }
            drop(state);
            for line in lines {
                let _ = shared.events.send(line);
            }
            Answer::empty(status)
        }
        ("GET", ["volumes"]) => {
            let extra = state.extra_volumes.clone();
            let mut listing = json!({
                "Volumes": [
                    {
                        "Name": "shop_db",
                        "Driver": "local",
                        "Mountpoint": "/var/lib/fake-engine/volumes/shop_db/_data",
                        "Labels": {"com.docker.compose.project": "shop", "note": ENGINE_SECRET},
                        "CreatedAt": "2026-11-30T10:00:00Z"
                    },
                    {
                        "Name": "0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f",
                        "Driver": "local",
                        "Mountpoint": "/var/lib/fake-engine/volumes/0f0f/_data",
                        "Labels": {"com.docker.volume.anonymous": ""}
                    }
                ],
                "Warnings": null
            });
            let made = state.made_volumes.clone();
            let removed = state.removed_volumes.clone();
            if let Some(rows) = listing["Volumes"].as_array_mut() {
                for name in extra {
                    rows.push(json!({
                        "Name": name,
                        "Driver": "local",
                        "Mountpoint": format!("/var/lib/fake-engine/volumes/{name}/_data"),
                        "Labels": {}
                    }));
                }
                for (name, labels) in made {
                    rows.retain(|row| row["Name"] != name.as_str());
                    rows.push(json!({
                        "Name": name,
                        "Driver": "local",
                        "Mountpoint": format!("/var/lib/fake-engine/volumes/{name}/_data"),
                        "Labels": labels
                    }));
                }
                rows.retain(|row| !removed.iter().any(|name| row["Name"] == name.as_str()));
            }
            Answer::json(200, &listing)
        }
        ("GET", ["images", "json"]) => {
            let mut rows = vec![
                json!({
                    "Id": format!("sha256:{}", "1".repeat(64)),
                    "RepoTags": ["postgres:16"],
                    "RepoDigests": ["postgres@sha256:abcd"],
                    "Size": 430_000_000,
                    "SharedSize": -1
                }),
                json!({
                    "Id": format!("sha256:{}", "2".repeat(64)),
                    "RepoTags": ["scratchpad:dev"],
                    "RepoDigests": [],
                    "Size": 7_000_000,
                    "SharedSize": -1
                }),
            ];
            rows.retain(|row| {
                !state.hidden_images.iter().any(|hidden| row["RepoTags"][0] == hidden.as_str())
            });
            Answer::json(200, &Value::Array(rows))
        }
        ("GET", ["networks"]) => {
            let mut rows = vec![
                json!({"Id": "a".repeat(64), "Name": "bridge", "Driver": "bridge", "Scope": "local",
                 "IPAM": {"Config": [{"Subnet": "172.17.0.0/16"}]}}),
                json!({"Id": "b".repeat(64), "Name": "shop_default", "Driver": "bridge",
                 "Scope": "local",
                 "Labels": {"com.docker.compose.project": "shop"},
                 "IPAM": {"Config": [{"Subnet": "172.20.0.0/16"}]}}),
            ];
            rows.retain(|row| {
                !state.hidden_networks.iter().any(|hidden| row["Name"] == hidden.as_str())
            });
            for made in &state.made_networks {
                rows.push(json!({
                    "Id": made["Id"], "Name": made["Name"],
                    "Driver": made.get("Driver").cloned().unwrap_or(json!("bridge")),
                    "Scope": "local", "Labels": made.get("Labels").cloned().unwrap_or(json!({})),
                    "IPAM": made.get("IPAM").cloned().unwrap_or(json!({}))
                }));
            }
            Answer::json(200, &Value::Array(rows))
        }
        ("GET", ["system", "df"]) => Answer::json(
            200,
            &json!({
                "LayersSize": 437_000_000,
                "Volumes": [
                    {"Name": "shop_db", "UsageData": {"Size": 50_331_648, "RefCount": 1}}
                ],
                "Containers": [{"Id": DB_ID, "SizeRw": 4096, "SizeRootFs": 430_000_000}]
            }),
        ),
        _ => Answer::error(404, "page not found"),
    }
}

// ---------------------------------------------------------------------------
// A pretend machine
// ---------------------------------------------------------------------------

use superbackup_core::containers::docker::endpoint::{Candidate, EngineProduct, Source};
use superbackup_core::containers::docker::Discovery;
use superbackup_core::containers::host::{Account, Host, Pending, WslOutput};
use superbackup_core::containers::wsl::{RegisteredDistro, WslCommand};

/// What `wsl.exe --list --verbose` prints for [`FakeHost::with_wsl`].
pub const WSL_LISTING: &str = "  NAME              STATE           VERSION\n\
                               * Ubuntu            Running         2\n\
                               \x20 docker-desktop    Stopped         2\n";
/// What `wsl.exe --version` prints for [`FakeHost::with_wsl`].
pub const WSL_VERSION: &str = "WSL version: 2.6.2.0\nKernel version: 6.6.87.2-1\n";

/// What a [`FakeHost`] says the machine is like. Every field can be changed
/// while a daemon is using it.
#[derive(Debug, Clone)]
pub struct Machine {
    pub candidates: Vec<Candidate>,
    pub notes: Vec<String>,
    pub docker_cli: bool,
    pub account: Account,
    /// Whether this is a machine that can have WSL at all.
    pub windows: bool,
    /// `(exit success, standard output)` of `wsl --list --verbose`, or
    /// `None` for "there is no wsl.exe".
    pub wsl_list: Option<(bool, String)>,
    pub wsl_version: Option<(bool, String)>,
    pub registered: Vec<RegisteredDistro>,
    /// What every distribution's virtual disk is said to weigh.
    pub disk_size: Option<u64>,
    /// What an export does.
    pub export: Export,
    /// Whether a distribution can be started again.
    pub start_works: bool,
    /// What an import does.
    pub import: Import,
    /// Whether `wsl --unregister` works.
    pub unregister_works: bool,
    /// Whether `wsl --manage … --set-default-user` works.
    pub set_user_works: bool,
    /// The user each distribution was told to open as.
    pub users: BTreeMap<String, String>,
}

/// What the pretend machine does when asked to import a distribution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Import {
    /// Register it, write its disk, and say it worked.
    Works,
    /// Do nothing and say it failed.
    Fails,
    /// Register it, write half a disk, and say it failed.
    RegistersThenFails,
    /// Write half a disk and never finish. Nothing is registered.
    Hangs,
}

/// What the pretend machine does when asked to export a distribution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Export {
    /// Write this many bytes to the file named, stop the distribution, and
    /// say it worked.
    Writes(usize),
    /// Stop the distribution, write nothing, and say it failed.
    Fails,
    /// Stop the distribution and never finish.
    Hangs,
}

/// A [`Host`] that answers from memory and records what it was asked to run.
#[derive(Debug)]
pub struct FakeHost {
    machine: Mutex<Machine>,
    ran: Mutex<Vec<Vec<String>>>,
}

/// One place an engine might be, as discovery would describe it.
pub fn candidate(
    label: &str,
    source: Source,
    context: Option<&str>,
    endpoint: &Endpoint,
) -> Candidate {
    Candidate {
        label: label.to_string(),
        source,
        context: context.map(str::to_string),
        description: None,
        address: endpoint.url(),
        endpoint: Ok(endpoint.clone()),
        product: EngineProduct::Unknown,
    }
}

impl FakeHost {
    /// A person's Linux-like machine with nothing on it.
    pub fn empty() -> Arc<FakeHost> {
        Arc::new(FakeHost {
            machine: Mutex::new(Machine {
                candidates: Vec::new(),
                notes: Vec::new(),
                docker_cli: true,
                account: Account::User,
                windows: false,
                wsl_list: None,
                wsl_version: None,
                registered: Vec::new(),
                disk_size: Some(8 * 1024 * 1024 * 1024),
                export: Export::Writes(64 * 1024),
                start_works: true,
                import: Import::Works,
                unregister_works: true,
                set_user_works: true,
                users: BTreeMap::new(),
            }),
            ran: Mutex::new(Vec::new()),
        })
    }

    /// A machine whose current Docker context, `fake`, is this engine.
    pub fn with_engine(engine: &FakeDocker) -> Arc<FakeHost> {
        let host = FakeHost::empty();
        host.set(|m| {
            m.candidates =
                vec![candidate("fake", Source::CurrentContext, Some("fake"), &engine.endpoint)];
        });
        host
    }

    /// Add a healthy WSL with two distributions to this machine.
    pub fn with_wsl(self: Arc<Self>) -> Arc<FakeHost> {
        self.set(|m| {
            m.windows = true;
            m.wsl_list = Some((true, WSL_LISTING.to_string()));
            m.wsl_version = Some((true, WSL_VERSION.to_string()));
        });
        self
    }

    pub fn set(&self, change: impl FnOnce(&mut Machine)) {
        change(&mut self.machine.lock().expect("the fake machine"));
    }

    /// Every `wsl.exe` argument list this host was asked to run.
    pub fn ran(&self) -> Vec<Vec<String>> {
        self.ran.lock().expect("the fake machine's record").clone()
    }

    fn machine(&self) -> Machine {
        self.machine.lock().expect("the fake machine").clone()
    }
}

impl Host for FakeHost {
    fn discover(&self) -> Discovery {
        let machine = self.machine();
        Discovery { candidates: machine.candidates, notes: machine.notes }
    }

    fn docker_cli(&self) -> bool {
        self.machine().docker_cli
    }

    fn account(&self) -> Account {
        self.machine().account
    }

    fn has_wsl(&self) -> bool {
        self.machine().windows
    }

    fn run_wsl<'a>(&'a self, command: &'a WslCommand) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(async move {
            let args = command.args_lossy();
            self.ran.lock().expect("the fake machine's record").push(args.clone());
            let machine = self.machine();
            let script = if args.iter().any(|a| a == "--version") {
                machine.wsl_version
            } else {
                machine.wsl_list
            };
            match script {
                Some((success, text)) => Ok(WslOutput { success, stdout: text.into_bytes() }),
                None => Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no wsl.exe here")),
            }
        })
    }

    /// An export, as the pretend machine does one. Like the real thing, it
    /// stops the distribution the moment it is asked — whatever comes of the
    /// export afterwards.
    fn export_distro<'a>(
        &'a self,
        command: &'a WslCommand,
    ) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(async move {
            let args = command.args_lossy();
            self.ran.lock().expect("the fake machine's record").push(args.clone());
            assert_eq!(args.first().map(String::as_str), Some("--export"), "not an export");
            let (name, file) = (args[1].clone(), std::path::PathBuf::from(&args[2]));
            self.set_state(&name, "Stopped");
            match self.machine().export {
                Export::Writes(bytes) => {
                    let mut content = format!("export of {name}\n").into_bytes();
                    content.resize(bytes.max(content.len()), b'w');
                    std::fs::write(&file, content)?;
                    Ok(WslOutput { success: true, stdout: Vec::new() })
                }
                Export::Fails => Ok(WslOutput { success: false, stdout: Vec::new() }),
                Export::Hangs => {
                    std::fs::write(&file, b"half an export")?;
                    std::future::pending().await
                }
            }
        })
    }

    fn start_distro<'a>(
        &'a self,
        command: &'a WslCommand,
    ) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(async move {
            let args = command.args_lossy();
            self.ran.lock().expect("the fake machine's record").push(args.clone());
            assert_eq!(args.first().map(String::as_str), Some("--distribution"), "not a start");
            if !self.machine().start_works {
                return Ok(WslOutput { success: false, stdout: Vec::new() });
            }
            self.set_state(&args[1], "Running");
            Ok(WslOutput { success: true, stdout: Vec::new() })
        })
    }

    /// An import, as the pretend machine does one: the name is registered,
    /// listed as stopped, and a disk file appears in its folder.
    fn import_distro<'a>(
        &'a self,
        command: &'a WslCommand,
    ) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(async move {
            let args = command.args_lossy();
            self.ran.lock().expect("the fake machine's record").push(args.clone());
            assert!(
                superbackup_core::containers::host::is_import(command),
                "not an import the real host would run: {args:?}"
            );
            let (name, folder, file) = (
                args[1].clone(),
                std::path::PathBuf::from(&args[2]),
                std::path::PathBuf::from(&args[3]),
            );
            assert!(file.is_file(), "the archive to import does not exist: {}", file.display());
            let already =
                self.machine().registered.iter().any(|r| r.name.eq_ignore_ascii_case(&name));
            if already {
                // What WSL itself does with a name that is taken.
                return Ok(WslOutput { success: false, stdout: Vec::new() });
            }
            let register = |host: &FakeHost| {
                host.set(|m| {
                    m.registered.push(RegisteredDistro {
                        guid: format!("{{fake-{}}}", m.registered.len()),
                        name: name.clone(),
                        base_path: Some(folder.display().to_string()),
                        vhd_file_name: Some("ext4.vhdx".into()),
                        generation: Some(2),
                        default_uid: Some(0),
                        ..RegisteredDistro::default()
                    });
                    if let Some((_, listing)) = m.wsl_list.as_mut() {
                        listing.push_str(&format!("  {name}    Stopped    2\n"));
                    }
                });
            };
            match self.machine().import {
                Import::Works => {
                    std::fs::copy(&file, folder.join("ext4.vhdx"))?;
                    register(self);
                    Ok(WslOutput { success: true, stdout: Vec::new() })
                }
                Import::Fails => Ok(WslOutput { success: false, stdout: Vec::new() }),
                Import::RegistersThenFails => {
                    std::fs::write(folder.join("ext4.vhdx"), b"half a disk")?;
                    register(self);
                    Ok(WslOutput { success: false, stdout: Vec::new() })
                }
                Import::Hangs => {
                    std::fs::write(folder.join("ext4.vhdx"), b"half a disk")?;
                    std::future::pending().await
                }
            }
        })
    }

    /// An unregistration: the name is gone from the list and the registry,
    /// and so is its disk.
    fn unregister_distro<'a>(
        &'a self,
        command: &'a WslCommand,
    ) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(async move {
            let args = command.args_lossy();
            self.ran.lock().expect("the fake machine's record").push(args.clone());
            assert!(
                superbackup_core::containers::host::is_unregister(command),
                "not an unregistration the real host would run: {args:?}"
            );
            if !self.machine().unregister_works {
                return Ok(WslOutput { success: false, stdout: Vec::new() });
            }
            let name = args[1].clone();
            let mut disk = None;
            self.set(|m| {
                if let Some(at) =
                    m.registered.iter().position(|r| r.name.eq_ignore_ascii_case(&name))
                {
                    // Not `disk_path()`: that joins with a backslash, as the
                    // Windows path it is, and on any other system names a
                    // file that is not the one in the folder.
                    let gone = m.registered.remove(at);
                    disk = gone.base_path.as_deref().map(|base| {
                        std::path::Path::new(base)
                            .join(gone.vhd_file_name.as_deref().unwrap_or("ext4.vhdx"))
                    });
                }
                if let Some((_, listing)) = m.wsl_list.as_mut() {
                    let kept: Vec<&str> = listing
                        .lines()
                        .filter(|line| {
                            let mut words = line.split_whitespace().filter(|w| *w != "*");
                            words.next().is_none_or(|w| !w.eq_ignore_ascii_case(&name))
                        })
                        .collect();
                    *listing = kept.join("\n") + "\n";
                }
            });
            if let Some(disk) = disk {
                let _ = std::fs::remove_file(disk);
            }
            Ok(WslOutput { success: true, stdout: Vec::new() })
        })
    }

    fn set_distro_user<'a>(
        &'a self,
        command: &'a WslCommand,
    ) -> Pending<'a, std::io::Result<WslOutput>> {
        Box::pin(async move {
            let args = command.args_lossy();
            self.ran.lock().expect("the fake machine's record").push(args.clone());
            assert!(
                superbackup_core::containers::host::is_set_user(command),
                "not a user change the real host would run: {args:?}"
            );
            if !self.machine().set_user_works {
                return Ok(WslOutput { success: false, stdout: Vec::new() });
            }
            self.set(|m| {
                m.users.insert(args[1].clone(), args[3].clone());
            });
            Ok(WslOutput { success: true, stdout: Vec::new() })
        })
    }

    fn registered_distros(&self) -> Vec<RegisteredDistro> {
        self.machine().registered
    }

    fn disk_size(&self, _distro: &RegisteredDistro) -> Option<u64> {
        self.machine().disk_size
    }
}

impl FakeHost {
    /// Rewrite one distribution's state in what `wsl --list --verbose` says.
    pub fn set_state(&self, name: &str, state: &str) {
        self.set(|machine| {
            let Some((_, listing)) = machine.wsl_list.as_mut() else { return };
            let rewritten: Vec<String> = listing
                .lines()
                .map(|line| {
                    let mut words: Vec<&str> = line.split_whitespace().collect();
                    let at = usize::from(words.first() == Some(&"*"));
                    if words.get(at) == Some(&name) && words.len() > at + 1 {
                        words[at + 1] = state;
                        let marker = if at == 1 { "* " } else { "  " };
                        format!("{marker}{}", words[at..].join("    "))
                    } else {
                        line.to_string()
                    }
                })
                .collect();
            *listing = rewritten.join("\n") + "\n";
        });
    }

    /// What `wsl --list --verbose` would say a distribution's state is.
    pub fn state_of(&self, name: &str) -> Option<String> {
        let (_, listing) = self.machine().wsl_list?;
        superbackup_core::containers::wsl::parse_list_verbose(&listing)
            .into_iter()
            .find(|row| row.name == name)
            .map(|row| format!("{:?}", row.state))
    }

    /// Every command that creates, replaces or changes a distribution.
    pub fn changing(&self) -> Vec<Vec<String>> {
        self.ran()
            .into_iter()
            .filter(|args| {
                matches!(
                    args.first().map(String::as_str),
                    Some("--import" | "--unregister" | "--manage" | "--export" | "--distribution")
                )
            })
            .collect()
    }

    /// Every export and start that was asked for.
    pub fn disruptive(&self) -> Vec<Vec<String>> {
        self.ran()
            .into_iter()
            .filter(|args| {
                matches!(args.first().map(String::as_str), Some("--export" | "--distribution"))
            })
            .collect()
    }
}
