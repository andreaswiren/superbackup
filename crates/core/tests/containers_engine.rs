//! The Engine API client, against an engine that is not there.
//!
//! No Docker is needed and none is contacted: every test starts a small HTTP
//! server on a loopback port, in this process, and points the client at it.
//! The server answers with canned replies and remembers what it was asked,
//! so a test can assert both halves — what the client *sent* and what it
//! made of the answer.
//!
//! The replies are in the shapes real engines send, including the awkward
//! ones (`null` where the schema says array, fields nobody documented,
//! bodies cut off half way). Every name, id and path in them is invented.
//!
//! The same client against a real engine is in `containers_real_engine.rs`,
//! where every test is `#[ignore]`d.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use superbackup_core::containers::docker::stream::LogSource;
use superbackup_core::containers::docker::{
    ApiVersion, Client, Endpoint, EngineError, HelperSpec, LogOptions, Outcome, HELPER_IMAGE,
    LABEL_ROLE, LABEL_RUN, PREFERRED_API,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

// ---------------------------------------------------------------------------
// The pretend engine
// ---------------------------------------------------------------------------

/// A request as the server received it.
#[derive(Debug, Clone)]
struct Asked {
    method: String,
    /// Path and query, exactly as sent.
    target: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
    /// Whether the body arrived chunked (no declared length).
    chunked: bool,
}

impl Asked {
    fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or(&self.target)
    }

    fn query(&self) -> &str {
        self.target.split_once('?').map(|(_, q)| q).unwrap_or("")
    }
}

/// How the server sends a reply's body.
enum Sent {
    /// With its length.
    Whole(Vec<u8>),
    /// Chunked, in these pieces.
    Chunks(Vec<Vec<u8>>),
    /// Declares `claimed` bytes, sends fewer, and hangs up.
    CutShort { claimed: usize, sent: Vec<u8> },
    /// Chunked, and hangs up without the terminating chunk.
    ChunksCutShort(Vec<Vec<u8>>),
}

struct Reply {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Sent,
}

impl Reply {
    fn json(status: u16, body: &str) -> Reply {
        Reply {
            status,
            headers: vec![("Content-Type", "application/json".into())],
            body: Sent::Whole(body.as_bytes().to_vec()),
        }
    }

    fn empty(status: u16) -> Reply {
        Reply { status, headers: Vec::new(), body: Sent::Whole(Vec::new()) }
    }

    fn error(status: u16, message: &str) -> Reply {
        Reply::json(status, &serde_json::json!({ "message": message }).to_string())
    }

    /// What an engine answers to `GET /_ping`.
    fn ping(api_version: &str) -> Reply {
        Reply {
            status: 200,
            headers: vec![("Api-Version", api_version.into()), ("Ostype", "linux".into())],
            body: Sent::Whole(b"OK".to_vec()),
        }
    }
}

struct FakeEngine {
    endpoint: Endpoint,
    asked: Arc<Mutex<Vec<Asked>>>,
    accept: tokio::task::JoinHandle<()>,
}

impl Drop for FakeEngine {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

impl FakeEngine {
    /// Start an engine that answers every request with `answer(request)`.
    async fn start(answer: impl Fn(&Asked) -> Reply + Send + Sync + 'static) -> FakeEngine {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind a loopback port");
        let port = listener.local_addr().expect("local address").port();
        let asked: Arc<Mutex<Vec<Asked>>> = Arc::new(Mutex::new(Vec::new()));
        let answer = Arc::new(answer);
        let log = Arc::clone(&asked);
        let accept = tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    return;
                };
                let answer = Arc::clone(&answer);
                let log = Arc::clone(&log);
                tokio::spawn(async move {
                    let _ = serve(socket, answer.as_ref(), &log).await;
                });
            }
        });
        FakeEngine { endpoint: Endpoint::Tcp { host: "127.0.0.1".into(), port }, asked, accept }
    }

    /// An engine speaking API `1.47` that answers everything but the ping
    /// with `answer`.
    async fn speaking(answer: impl Fn(&Asked) -> Reply + Send + Sync + 'static) -> FakeEngine {
        FakeEngine::start(move |asked| {
            if asked.path() == "/_ping" {
                Reply::ping("1.47")
            } else {
                answer(asked)
            }
        })
        .await
    }

    async fn client(&self) -> Client {
        Client::connect(self.endpoint.clone()).await.expect("the fake engine answers")
    }

    /// Everything asked so far, the ping excluded.
    fn asked(&self) -> Vec<Asked> {
        self.asked.lock().expect("lock").iter().filter(|a| a.path() != "/_ping").cloned().collect()
    }

    fn last(&self) -> Asked {
        self.asked().last().cloned().expect("at least one request")
    }
}

async fn serve(
    mut socket: TcpStream,
    answer: &(impl Fn(&Asked) -> Reply + ?Sized),
    log: &Mutex<Vec<Asked>>,
) -> std::io::Result<()> {
    // The head.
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
    let mut rest = buffer[head_end + 4..].to_vec();
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next().unwrap_or_default().split(' ');
    let method = request_line.next().unwrap_or_default().to_string();
    let target = request_line.next().unwrap_or_default().to_string();
    let headers: BTreeMap<String, String> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();

    // The body.
    let chunked =
        headers.get("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked"));
    let body = if chunked {
        read_chunked(&mut socket, &mut rest).await?
    } else {
        let length: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
        while rest.len() < length {
            let mut piece = [0u8; 65536];
            let n = socket.read(&mut piece).await?;
            if n == 0 {
                break;
            }
            rest.extend_from_slice(&piece[..n]);
        }
        rest.truncate(length);
        rest
    };

    let asked = Asked { method, target, headers, body, chunked };
    let reply = answer(&asked);
    log.lock().expect("lock").push(asked);

    // The reply.
    let mut out =
        format!("HTTP/1.1 {} Whatever\r\nConnection: close\r\n", reply.status).into_bytes();
    for (name, value) in &reply.headers {
        out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
    }
    match reply.body {
        Sent::Whole(body) => {
            // 204 and 304 have no body and must not declare one.
            if reply.status != 204 && reply.status != 304 {
                out.extend_from_slice(format!("Content-Length: {}\r\n", body.len()).as_bytes());
            }
            out.extend_from_slice(b"\r\n");
            out.extend_from_slice(&body);
            socket.write_all(&out).await?;
        }
        Sent::CutShort { claimed, sent } => {
            out.extend_from_slice(format!("Content-Length: {claimed}\r\n\r\n").as_bytes());
            out.extend_from_slice(&sent);
            socket.write_all(&out).await?;
        }
        Sent::Chunks(chunks) => {
            write_chunks(&mut socket, out, &chunks).await?;
            // The chunk of length zero is what says "that was all of it".
            socket.write_all(b"0\r\n\r\n").await?;
        }
        Sent::ChunksCutShort(chunks) => {
            // No terminating chunk: the connection just closes.
            write_chunks(&mut socket, out, &chunks).await?;
        }
    }
    socket.flush().await?;
    Ok(())
}

async fn write_chunks(
    socket: &mut TcpStream,
    mut head: Vec<u8>,
    chunks: &[Vec<u8>],
) -> std::io::Result<()> {
    head.extend_from_slice(b"Transfer-Encoding: chunked\r\n\r\n");
    socket.write_all(&head).await?;
    for chunk in chunks {
        socket.write_all(format!("{:x}\r\n", chunk.len()).as_bytes()).await?;
        socket.write_all(chunk).await?;
        socket.write_all(b"\r\n").await?;
        socket.flush().await?;
        // Let the client see each piece on its own.
        tokio::task::yield_now().await;
    }
    Ok(())
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Read a chunked request body. `buffered` is what was already read past
/// the head.
async fn read_chunked(socket: &mut TcpStream, buffered: &mut Vec<u8>) -> std::io::Result<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        // The size line.
        let line_end = loop {
            if let Some(at) = find(buffered, b"\r\n") {
                break at;
            }
            let mut piece = [0u8; 65536];
            let n = socket.read(&mut piece).await?;
            if n == 0 {
                return Ok(body);
            }
            buffered.extend_from_slice(&piece[..n]);
        };
        let size_text = String::from_utf8_lossy(&buffered[..line_end]).into_owned();
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or("0").trim(), 16)
            .unwrap_or(0);
        buffered.drain(..line_end + 2);
        if size == 0 {
            return Ok(body);
        }
        while buffered.len() < size + 2 {
            let mut piece = [0u8; 65536];
            let n = socket.read(&mut piece).await?;
            if n == 0 {
                return Ok(body);
            }
            buffered.extend_from_slice(&piece[..n]);
        }
        body.extend_from_slice(&buffered[..size]);
        buffered.drain(..size + 2);
    }
}

// ---------------------------------------------------------------------------
// Canned replies, in the shapes engines send
// ---------------------------------------------------------------------------

/// A container list with one ordinary row and one the way a non-Docker
/// engine writes it: nulls for empty collections and keys of its own.
const CONTAINER_LIST: &str = r#"[
  {
    "Id": "1111111111111111111111111111111111111111111111111111111111111111",
    "Names": ["/shop-web-1"],
    "Image": "example/web:2",
    "ImageID": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    "Command": "nginx -g 'daemon off;'",
    "Created": 1796860000,
    "State": "running",
    "Status": "Up 2 hours",
    "Ports": [{"IP": "0.0.0.0", "PrivatePort": 80, "PublicPort": 8080, "Type": "tcp"}],
    "Labels": {
      "com.docker.compose.project": "shop",
      "com.docker.compose.service": "web",
      "com.docker.compose.project.working_dir": "/work/shop",
      "com.docker.compose.project.config_files": "/work/shop/compose.yaml",
      "com.docker.compose.depends_on": "db:service_started:false"
    },
    "Mounts": [
      {"Type": "bind", "Source": "/mnt/c/work/shop/html", "Destination": "/usr/share/nginx/html", "Mode": "", "RW": true, "Propagation": "rprivate"}
    ],
    "HostConfig": {"NetworkMode": "shop_default"},
    "NetworkSettings": {"Networks": {"shop_default": {"NetworkID": "n1"}}}
  },
  {
    "Id": "2222222222222222222222222222222222222222222222222222222222222222",
    "Names": ["/shop-db-1"],
    "Image": "postgres:16",
    "ImageID": "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    "Command": "docker-entrypoint.sh postgres",
    "Created": 1796850000,
    "State": "exited",
    "Status": "Exited (0) 3 hours ago",
    "Ports": null,
    "Labels": {"com.docker.compose.project": "shop", "com.docker.compose.service": "db"},
    "Mounts": [
      {"Type": "volume", "Name": "shop_pgdata", "Source": "/var/lib/engine/volumes/shop_pgdata", "Destination": "/var/lib/postgresql/data", "Driver": "local", "RW": true}
    ],
    "KiriExitCode": 0,
    "KiriWslDistro": "engine-distro",
    "KiriStartedAtMs": 1796850001234,
    "SomethingNew": {"nested": true}
  },
  {"Id": "3333", "Names": null, "Labels": null, "Mounts": null, "Ports": null}
]"#;

const INSPECT: &str = r#"{
  "Id": "2222222222222222222222222222222222222222222222222222222222222222",
  "Name": "/shop-db-1",
  "Image": "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  "Platform": "linux",
  "Path": "docker-entrypoint.sh",
  "Args": ["postgres"],
  "Config": {
    "Image": "postgres:16",
    "Env": ["POSTGRES_PASSWORD=not-a-real-password", "PGDATA=/var/lib/postgresql/data"],
    "Labels": {"com.docker.compose.project": "shop", "com.docker.compose.service": "db"},
    "Tty": false,
    "StopTimeout": 60,
    "Volumes": null
  },
  "HostConfig": {
    "AutoRemove": false,
    "Binds": ["shop_pgdata:/var/lib/postgresql/data"],
    "Mounts": null,
    "NetworkMode": "shop_default",
    "PortBindings": {},
    "RestartPolicy": {"Name": "unless-stopped", "MaximumRetryCount": 0},
    "VolumesFrom": null,
    "CapAdd": null
  },
  "State": {"Status": "running", "Running": true, "Paused": false, "StartedAt": "2026-12-01T10:00:00.123456789Z", "FinishedAt": "0001-01-01T00:00:00Z", "ExitCode": 0},
  "Mounts": [{"Type": "volume", "Name": "shop_pgdata", "Source": "/var/lib/engine/volumes/shop_pgdata", "Destination": "/var/lib/postgresql/data", "Driver": "local", "Mode": "", "RW": true, "Propagation": ""}],
  "NetworkSettings": {"Networks": {"shop_default": {"NetworkID": "n1", "IPAddress": "172.20.0.3"}}, "Ports": {}},
  "AFieldFromTheFuture": {"kept": ["verbatim", 1, null]}
}"#;

fn inspect_with_labels(labels: serde_json::Value) -> String {
    serde_json::json!({
        "Id": "4444444444444444444444444444444444444444444444444444444444444444",
        "Name": "/some-container",
        "Config": { "Labels": labels },
    })
    .to_string()
}

fn log_frame(stream: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![stream, 0, 0, 0];
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

// ---------------------------------------------------------------------------
// Finding the engine and agreeing on a version
// ---------------------------------------------------------------------------

/// The first thing said is an unversioned ping; everything after is pinned
/// to the version the engine advertised.
#[tokio::test]
async fn every_request_after_the_ping_is_pinned_to_the_engines_version() {
    let engine = FakeEngine::start(|asked| match asked.path() {
        "/_ping" => Reply::ping("1.43"),
        _ => Reply::json(200, "[]"),
    })
    .await;
    let client = engine.client().await;
    assert_eq!(client.api_version(), ApiVersion { major: 1, minor: 43 });
    assert_eq!(client.endpoint(), &engine.endpoint);

    client.containers(true).await.expect("listed");
    let all = engine.asked.lock().expect("lock").clone();
    assert_eq!(all[0].target, "/_ping", "the ping carries no version");
    assert_eq!(all[0].method, "GET");
    assert_eq!(all[1].target, "/v1.43/containers/json?all=1");
    // What HTTP/1.1 and good manners require.
    assert!(all[1].headers.get("host").is_some_and(|h| h.starts_with("127.0.0.1:")));
    assert!(all[1].headers.get("user-agent").is_some_and(|ua| ua.starts_with("superbackup/")));
}

/// An engine that would answer a newer version is still spoken to in the one
/// this client was written against.
#[tokio::test]
async fn a_newer_engine_is_spoken_to_in_the_version_this_client_knows() {
    let engine = FakeEngine::start(|asked| match asked.path() {
        "/_ping" => Reply::ping("1.99"),
        _ => Reply::json(200, "[]"),
    })
    .await;
    let client = engine.client().await;
    assert_eq!(client.api_version(), PREFERRED_API);
    assert_eq!(client.advertised_api_version(), ApiVersion { major: 1, minor: 99 });
    client.images().await.expect("listed");
    assert_eq!(engine.last().target, format!("/v{PREFERRED_API}/images/json"));
}

#[tokio::test]
async fn an_engine_too_old_to_trust_is_refused_with_its_version() {
    let engine = FakeEngine::start(|_| Reply::ping("1.30")).await;
    match Client::connect(engine.endpoint.clone()).await {
        Err(EngineError::ApiTooOld { found, .. }) => assert_eq!(found, "1.30"),
        other => panic!("{other:?}"),
    }
}

/// An engine that leaves the header off the ping is asked directly.
#[tokio::test]
async fn an_engine_that_does_not_advertise_on_the_ping_is_asked_for_its_version() {
    let engine = FakeEngine::start(|asked| match asked.path() {
        "/_ping" => Reply { status: 200, headers: Vec::new(), body: Sent::Whole(b"OK".to_vec()) },
        "/version" => Reply::json(
            200,
            r#"{"Version":"24.0.7","ApiVersion":"1.43","MinAPIVersion":"1.12","Os":"linux","Arch":"amd64","Platform":{"Name":"Docker Engine - Community"},"Components":null}"#,
        ),
        _ => Reply::empty(500),
    })
    .await;
    let client = engine.client().await;
    assert_eq!(client.api_version().to_string(), "1.43");
}

/// The commonest "failure" there is: the engine is simply off.
#[tokio::test]
async fn an_engine_that_is_not_running_is_told_apart_from_one_that_failed() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("address").port();
    drop(listener);
    let error = Client::connect(Endpoint::Tcp { host: "127.0.0.1".into(), port })
        .await
        .expect_err("nothing is listening");
    assert!(error.is_not_running(), "{error:?}");
    assert!(error.to_string().contains("Start it"), "{error}");

    // Something that answers, but not as an engine.
    let not_an_engine = FakeEngine::start(|_| Reply::empty(500)).await;
    let error = Client::connect(not_an_engine.endpoint.clone()).await.expect_err("refused");
    assert!(!error.is_not_running(), "{error:?}");
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_container_list_reads_whatever_an_engine_left_out_or_added() {
    let engine = FakeEngine::speaking(|_| Reply::json(200, CONTAINER_LIST)).await;
    let containers = engine.client().await.containers(true).await.expect("listed");

    assert_eq!(containers.len(), 3);
    let web = &containers[0];
    assert_eq!(web.name(), "shop-web-1");
    assert!(web.is_running());
    assert_eq!(web.ports[0].public_port, 8080);
    let compose = web.compose().expect("a compose container");
    assert_eq!((compose.project.as_str(), compose.service.as_str()), ("shop", "web"));
    assert_eq!(compose.depends_on, vec!["db"]);
    assert_eq!(web.mounts[0].kind, "bind");

    let db = &containers[1];
    assert!(!db.is_running());
    assert!(db.ports.is_empty(), "null is an empty list");
    assert_eq!(db.mounts[0].name, "shop_pgdata");
    assert_eq!(db.engine_distro.as_deref(), Some("engine-distro"));

    assert_eq!(containers[2].name(), "", "a row with almost nothing in it still reads");

    // Not asked for stopped containers: the query says so.
    engine.client().await.containers(false).await.expect("listed");
    assert_eq!(engine.last().query(), "all=0");
}

/// The document that goes into a backup is the one the engine sent — every
/// field, including the ones this code has never heard of.
#[tokio::test]
async fn an_inspect_document_is_handed_back_exactly_as_the_engine_sent_it() {
    let engine = FakeEngine::speaking(|_| Reply::json(200, INSPECT)).await;
    let inspect = engine.client().await.inspect_container("shop-db-1").await.expect("read");

    let sent: serde_json::Value = serde_json::from_str(INSPECT).expect("the fixture is JSON");
    assert_eq!(inspect.raw, sent);
    assert_eq!(inspect.raw["AFieldFromTheFuture"]["kept"][0], "verbatim");
    assert_eq!(inspect.name(), "shop-db-1");
    assert_eq!(inspect.details.config.stop_timeout, Some(60));
    assert_eq!(inspect.details.mounts[0].name, "shop_pgdata");
    assert_eq!(engine.last().path(), "/v1.47/containers/shop-db-1/json");

    // The environment is in the raw document and nowhere that gets printed.
    assert!(inspect.raw["Config"]["Env"][0]
        .as_str()
        .is_some_and(|e| e.contains("POSTGRES_PASSWORD")));
    assert!(!format!("{inspect:?}").contains("not-a-real-password"));
}

#[tokio::test]
async fn volumes_networks_and_sizes_are_read() {
    let engine = FakeEngine::speaking(|asked| match asked.path() {
        "/v1.47/volumes" => Reply::json(
            200,
            r#"{"Volumes":[{"CreatedAt":"2026-11-01T08:00:00Z","Driver":"local","Labels":{"com.docker.compose.project":"shop","com.docker.compose.volume":"pgdata"},"Mountpoint":"/var/lib/engine/volumes/shop_pgdata","Name":"shop_pgdata","Options":null,"Scope":"local"}],"Warnings":[]}"#,
        ),
        "/v1.47/networks" => Reply::json(
            200,
            r#"[{"Name":"bridge","Id":"b0","Driver":"bridge","IPAM":{"Config":[{"Subnet":"172.17.0.0/16","Gateway":"172.17.0.1"}],"Driver":"default","Options":null},"Labels":{}},
                {"Name":"shop_default","Id":"n1","Driver":"bridge","EnableIPv6":false,"IPAM":{"Config":null},"Labels":{"com.docker.compose.project":"shop"},"Containers":{}}]"#,
        ),
        "/v1.47/system/df" => Reply::json(
            200,
            r#"{"LayersSize":3780395008,"Images":[{"Id":"sha256:bbbb","RepoTags":["postgres:16"],"RepoDigests":["postgres@sha256:feed"],"Size":438000000,"SharedSize":-1,"Containers":1}],
                "Containers":[{"Id":"2222","Names":["/shop-db-1"],"SizeRw":2826240,"SizeRootFs":440826240}],
                "Volumes":[{"Name":"shop_pgdata","Driver":"local","UsageData":{"Size":1098514432,"RefCount":1}},{"Name":"unmeasured","UsageData":{"Size":-1,"RefCount":0}}],
                "BuildCache":[]}"#,
        ),
        "/v1.47/info" => Reply::json(200, r#"{"ID":"x","CgroupDriver":"systemd","OSType":"linux","Containers":2}"#),
        "/v1.47/version" => Reply::json(200, r#"{"Version":"27.5.1","ApiVersion":"1.47","Os":"linux","Arch":"amd64","Platform":{"Name":"Some Engine"}}"#),
        other => Reply::error(404, &format!("page not found: {other}")),
    })
    .await;
    let client = engine.client().await;

    let volumes = client.volumes().await.expect("volumes");
    assert_eq!(volumes[0].name, "shop_pgdata");
    assert!(volumes[0].options.is_empty());
    assert_eq!(volumes[0].size(), None, "a listing has no sizes");

    let networks = client.networks().await.expect("networks");
    assert!(networks[0].is_builtin() && !networks[1].is_builtin());
    assert!(networks[1].subnets().is_empty());

    let usage = client.disk_usage().await.expect("df");
    assert_eq!(usage.volume_size("shop_pgdata"), Some(1_098_514_432));
    assert_eq!(usage.volume_size("unmeasured"), None);
    assert_eq!(usage.writable_layer("2222"), Some(2_826_240));
    assert!(usage.images[0].is_pullable());

    assert!(client.info().await.expect("info").can_pause());
    assert_eq!(client.version().await.expect("version").platform.name, "Some Engine");
}

// ---------------------------------------------------------------------------
// Starting and stopping
// ---------------------------------------------------------------------------

/// `304` is "it already was". That is success, and it is also the fact that
/// decides whether the container gets started again afterwards.
#[tokio::test]
async fn stopping_tells_a_container_we_stopped_from_one_that_already_was() {
    let engine = FakeEngine::speaking(|asked| {
        if asked.path().contains("/already-stopped/") {
            Reply::empty(304)
        } else if asked.path().contains("/gone/") {
            Reply::error(404, "No such container: gone")
        } else {
            Reply::empty(204)
        }
    })
    .await;
    let client = engine.client().await;

    assert_eq!(client.stop("web", 45).await.expect("stopped"), Outcome::Changed);
    let sent = engine.last();
    assert_eq!(
        (sent.method.as_str(), sent.target.as_str()),
        ("POST", "/v1.47/containers/web/stop?t=45")
    );

    assert_eq!(client.stop("already-stopped", 10).await.expect("ok"), Outcome::AlreadySo);
    assert_eq!(client.start("already-stopped").await.expect("ok"), Outcome::AlreadySo);
    assert_eq!(client.start("web").await.expect("started"), Outcome::Changed);

    match client.stop("gone", 10).await {
        Err(EngineError::NotFound { message }) => assert_eq!(message, "No such container: gone"),
        other => panic!("{other:?}"),
    }

    client.restart("web", 5).await.expect("restarted");
    assert_eq!(engine.last().target, "/v1.47/containers/web/restart?t=5");
}

/// Unpausing what is not paused is "done"; pausing what cannot be paused is
/// a refusal the caller has to see.
#[tokio::test]
async fn resuming_what_is_not_paused_is_done_and_pausing_what_cannot_be_is_refused() {
    let engine = FakeEngine::speaking(|asked| {
        if asked.path().ends_with("/unpause") {
            Reply::error(409, "Container web is not paused")
        } else if asked.path().contains("/stopped-one/") {
            Reply::error(409, "Container stopped-one is not running")
        } else {
            Reply::empty(204)
        }
    })
    .await;
    let client = engine.client().await;
    assert_eq!(client.unpause("web").await.expect("done"), Outcome::AlreadySo);
    client.pause("web").await.expect("paused");
    match client.pause("stopped-one").await {
        Err(EngineError::Conflict { message }) => assert!(message.contains("not running")),
        other => panic!("{other:?}"),
    }
}

/// A name with characters that mean something in a URL stays one path
/// segment.
#[tokio::test]
async fn a_container_reference_cannot_change_which_request_is_made() {
    let engine = FakeEngine::speaking(|_| Reply::empty(204)).await;
    engine.client().await.stop("web/../../volumes?x=1#y", 1).await.expect("sent");
    assert_eq!(engine.last().path(), "/v1.47/containers/web%2F..%2F..%2Fvolumes%3Fx%3D1%23y/stop");
}

/// A proxy's error page is not shown to anybody.
#[tokio::test]
async fn a_refusal_that_is_not_the_engines_json_still_reads_sensibly() {
    let engine = FakeEngine::speaking(|_| Reply {
        status: 502,
        headers: vec![("Content-Type", "text/html".into())],
        body: Sent::Whole(b"<html><h1>Bad Gateway</h1></html>".to_vec()),
    })
    .await;
    let error = engine.client().await.containers(true).await.expect_err("refused");
    assert_eq!(error.to_string(), "The Docker engine refused (502): it gave no explanation");
}

// ---------------------------------------------------------------------------
// Logs
// ---------------------------------------------------------------------------

/// Frames cut across chunk boundaries, which is how they really arrive.
#[tokio::test]
async fn a_log_arrives_split_anywhere_and_comes_apart_into_its_two_streams() {
    let mut wire = log_frame(1, b"listening on 8080\n");
    wire.extend(log_frame(2, b"warning: no config file\n"));
    wire.extend(log_frame(1, b"ready\n"));
    // Cut in the middle of a header and in the middle of a payload.
    let pieces = vec![wire[..5].to_vec(), wire[5..30].to_vec(), wire[30..].to_vec()];

    let engine = FakeEngine::speaking(move |_| Reply {
        status: 200,
        headers: vec![("Content-Type", "application/vnd.docker.multiplexed-stream".into())],
        body: Sent::Chunks(pieces.clone()),
    })
    .await;
    let client = engine.client().await;
    let mut log = client
        .logs("web", &LogOptions { tail: Some(50), follow: false, timestamps: true })
        .await
        .expect("a log");

    let (mut out, mut err) = (Vec::new(), Vec::new());
    while let Some(chunk) = log.next().await.expect("a chunk") {
        match chunk.source {
            LogSource::Stdout => out.extend(chunk.bytes),
            LogSource::Stderr => err.extend(chunk.bytes),
            LogSource::Terminal => panic!("this container has no terminal"),
        }
    }
    assert_eq!(String::from_utf8_lossy(&out), "listening on 8080\nready\n");
    assert_eq!(String::from_utf8_lossy(&err), "warning: no config file\n");
    assert_eq!(engine.last().query(), "stdout=1&stderr=1&follow=0&timestamps=1&tail=50");
}

/// A container with a terminal sends plain bytes; reading them as frames
/// would produce garbage, so the engine's own label is believed.
#[tokio::test]
async fn a_terminals_log_is_passed_through_as_it_is() {
    let engine = FakeEngine::speaking(|_| Reply {
        status: 200,
        headers: vec![("Content-Type", "application/vnd.docker.raw-stream".into())],
        body: Sent::Whole(b"\x1b[32mgreen prompt\x1b[0m $ ls\r\n".to_vec()),
    })
    .await;
    let text = engine
        .client()
        .await
        .logs("shell", &LogOptions::default())
        .await
        .expect("a log")
        .read_to_string(1024)
        .await
        .expect("text");
    assert!(text.contains("green prompt"), "{text:?}");
    assert_eq!(engine.asked().len(), 1, "the label was enough: no second request");
}

/// An older engine does not say which format it is; the container's own
/// description does.
#[tokio::test]
async fn an_engine_that_does_not_label_its_logs_is_asked_whether_there_is_a_terminal() {
    let framed = log_frame(1, b"from a container without a terminal\n");
    let engine = FakeEngine::speaking(move |asked| {
        if asked.path().ends_with("/logs") {
            Reply { status: 200, headers: Vec::new(), body: Sent::Whole(framed.clone()) }
        } else {
            Reply::json(200, r#"{"Id":"x","Name":"/web","Config":{"Tty":false}}"#)
        }
    })
    .await;
    let text = engine
        .client()
        .await
        .logs("web", &LogOptions::default())
        .await
        .expect("a log")
        .read_to_string(1024)
        .await
        .expect("text");
    assert_eq!(text, "from a container without a terminal\n");
    assert!(engine.asked().iter().any(|a| a.path().ends_with("/containers/web/json")));
}

// ---------------------------------------------------------------------------
// Archives
// ---------------------------------------------------------------------------

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

#[tokio::test]
async fn a_volume_archive_streams_out_byte_for_byte() {
    let data = pattern(1024 * 1024 + 17);
    let chunks: Vec<Vec<u8>> = data.chunks(64 * 1024 + 3).map(<[u8]>::to_vec).collect();
    let engine = FakeEngine::speaking(move |_| Reply {
        status: 200,
        headers: vec![("Content-Type", "application/x-tar".into())],
        body: Sent::Chunks(chunks.clone()),
    })
    .await;
    let client = engine.client().await;
    let mut stream = client.helper_archive("helper-1").await.expect("a stream");
    let mut received = Vec::new();
    let copied = stream.copy_to(&mut received).await.expect("copied");

    assert_eq!(copied as usize, data.len());
    assert_eq!(stream.bytes_read() as usize, data.len());
    assert!(received == data, "the bytes differ");
    let sent = engine.last();
    assert_eq!(sent.path(), "/v1.47/containers/helper-1/archive");
    assert_eq!(sent.query(), "path=%2Fsuperbackup%2Fvolume%2F.", "the contents, not the folder");
}

/// The worst thing this client could do is hand back a truncated archive as
/// if it were complete. Both ways an engine can cut one short are errors.
#[tokio::test]
async fn an_archive_the_engine_cut_short_is_an_error_not_a_short_archive() {
    let declared = FakeEngine::speaking(|_| Reply {
        status: 200,
        headers: Vec::new(),
        body: Sent::CutShort { claimed: 100_000, sent: pattern(1000) },
    })
    .await;
    let mut stream = declared.client().await.archive_get("c", "/data/.").await.expect("headers");
    let mut sink = Vec::new();
    let result = stream.copy_to(&mut sink).await;
    assert!(result.is_err(), "a body shorter than it declared was accepted: {} bytes", sink.len());

    let chunked = FakeEngine::speaking(|_| Reply {
        status: 200,
        headers: Vec::new(),
        body: Sent::ChunksCutShort(vec![pattern(5000), pattern(5000)]),
    })
    .await;
    let mut stream = chunked.client().await.archive_get("c", "/data/.").await.expect("headers");
    let mut sink = Vec::new();
    let result = stream.copy_to(&mut sink).await;
    assert!(result.is_err(), "a chunked body with no end was accepted: {} bytes", sink.len());
}

/// A restore streams the tar up as it reads it: no length is declared, and
/// what arrives is what was read.
#[tokio::test]
async fn restoring_into_a_volume_streams_the_archive_up_without_knowing_its_length() {
    let engine = FakeEngine::speaking(|_| Reply::empty(200)).await;
    let data = pattern(300_000);
    engine
        .client()
        .await
        .helper_restore("helper-2", std::io::Cursor::new(data.clone()))
        .await
        .expect("uploaded");

    let sent = engine.last();
    assert_eq!(sent.method, "PUT");
    assert_eq!(sent.target, "/v1.47/containers/helper-2/archive?path=%2Fsuperbackup%2Fvolume");
    assert_eq!(sent.headers.get("content-type").map(String::as_str), Some("application/x-tar"));
    assert!(sent.chunked, "streamed, not buffered to learn its length");
    assert!(!sent.headers.contains_key("content-length"));
    assert!(sent.body == data, "the engine received different bytes");
}

/// The engine's refusal of a write into a read-only mount comes back as the
/// engine worded it.
#[tokio::test]
async fn writing_into_a_read_only_mount_is_refused_in_the_engines_own_words() {
    let engine =
        FakeEngine::speaking(|_| Reply::error(403, "mounted volume is marked read-only")).await;
    let error = engine
        .client()
        .await
        .helper_restore("helper-ro", std::io::Cursor::new(vec![0u8; 2048]))
        .await
        .expect_err("refused");
    assert!(matches!(&error, EngineError::Refused { status: 403, .. }), "{error:?}");
    assert!(error.to_string().contains("read-only"), "{error}");
}

// ---------------------------------------------------------------------------
// Helpers: ours by label, and only ours are removed
// ---------------------------------------------------------------------------

fn helper(volume: &str) -> HelperSpec {
    let mut labels = BTreeMap::new();
    labels.insert("example.purpose".to_string(), "test".to_string());
    HelperSpec {
        run_id: "run-42".into(),
        image: HELPER_IMAGE.into(),
        volume: volume.into(),
        read_only: true,
        labels,
    }
}

#[tokio::test]
async fn a_helper_is_created_labelled_off_the_network_and_never_started() {
    let engine = FakeEngine::speaking(|asked| match (asked.method.as_str(), asked.path()) {
        ("GET", "/v1.47/volumes/shop_pgdata") => {
            Reply::json(200, r#"{"Name":"shop_pgdata","Driver":"local","Labels":null}"#)
        }
        ("POST", "/v1.47/containers/create") => {
            Reply::json(201, r#"{"Id":"5555555555555555","Warnings":[]}"#)
        }
        _ => Reply::error(500, "unexpected"),
    })
    .await;
    let id = engine.client().await.create_helper(&helper("shop_pgdata")).await.expect("created");
    assert_eq!(id, "5555555555555555");

    let asked = engine.asked();
    assert_eq!(asked.len(), 2, "look for the volume, create the container — and nothing else");
    assert!(!asked.iter().any(|a| a.path().ends_with("/start")), "a helper is never started");

    let create = &asked[1];
    assert!(create.query().starts_with("name=superbackup-helper-run-42-"), "{}", create.query());
    let body: serde_json::Value = serde_json::from_slice(&create.body).expect("a JSON body");
    assert_eq!(body["Labels"][LABEL_ROLE], "helper");
    assert_eq!(body["Labels"][LABEL_RUN], "run-42");
    assert_eq!(body["Labels"]["example.purpose"], "test");
    assert_eq!(body["HostConfig"]["Binds"][0], "shop_pgdata:/superbackup/volume:ro");
    assert_eq!(body["HostConfig"]["NetworkMode"], "none");
    assert_eq!(body["Image"], HELPER_IMAGE);
}

/// Mounting a volume that does not exist would *create* it. A mistyped name
/// must fail, not leave an empty volume behind and back up nothing.
#[tokio::test]
async fn a_helper_for_a_volume_that_does_not_exist_creates_nothing() {
    let engine = FakeEngine::speaking(|asked| {
        if asked.method == "GET" {
            Reply::error(404, "get shop_pgdatq: no such volume")
        } else {
            Reply::json(201, r#"{"Id":"should-not-happen"}"#)
        }
    })
    .await;
    let error =
        engine.client().await.create_helper(&helper("shop_pgdatq")).await.expect_err("refused");
    assert!(matches!(error, EngineError::NotFound { .. }), "{error:?}");
    assert!(engine.asked().iter().all(|a| a.method == "GET"), "a create was sent anyway");

    // And a name that is not a volume name is refused before anything is
    // asked of the engine at all.
    let error = engine.client().await.create_helper(&helper("/etc")).await.expect_err("refused");
    assert!(matches!(error, EngineError::Declined(_)), "{error:?}");
    assert_eq!(engine.asked().len(), 1);
}

/// The request that deletes a container is only ever sent for a container
/// the engine itself says carries our label.
#[tokio::test]
async fn a_container_that_is_not_labelled_as_ours_is_never_removed() {
    let engine = FakeEngine::speaking(|asked| match asked.method.as_str() {
        "GET" if asked.path().contains("/somebodys-database/") => {
            Reply::json(200, &inspect_with_labels(serde_json::json!({ "app": "postgres" })))
        }
        "GET" if asked.path().contains("/unlabelled/") => {
            Reply::json(200, &inspect_with_labels(serde_json::Value::Null))
        }
        "GET" if asked.path().contains("/lookalike/") => Reply::json(
            200,
            &inspect_with_labels(serde_json::json!({ "com.superbackup.role": "not-a-helper" })),
        ),
        "GET" => Reply::json(
            200,
            &inspect_with_labels(serde_json::json!({ "com.superbackup.role": "helper" })),
        ),
        _ => Reply::empty(204),
    })
    .await;
    let client = engine.client().await;

    for not_ours in ["somebodys-database", "unlabelled", "lookalike"] {
        let error = client.remove_helper(not_ours).await.expect_err("declined");
        assert!(matches!(&error, EngineError::Declined(_)), "{not_ours}: {error:?}");
        assert!(error.to_string().contains("will not remove"), "{error}");
    }
    assert!(
        engine.asked().iter().all(|a| a.method != "DELETE"),
        "a DELETE was sent for a container that is not ours"
    );

    client.remove_helper("our-helper").await.expect("removed");
    let delete = engine.last();
    assert_eq!(delete.method, "DELETE");
    // By the id the engine reported, not by what the caller passed.
    assert_eq!(
        delete.target,
        "/v1.47/containers/4444444444444444444444444444444444444444444444444444444444444444?force=1&v=1"
    );
}

#[tokio::test]
async fn a_volume_is_only_removed_when_it_carries_the_label_named() {
    let engine = FakeEngine::speaking(|asked| match asked.method.as_str() {
        "GET" if asked.path().ends_with("/half-restored") => Reply::json(
            200,
            r#"{"Name":"half-restored","Labels":{"com.superbackup.restore":"run-9"}}"#,
        ),
        "GET" => Reply::json(
            200,
            r#"{"Name":"shop_pgdata","Labels":{"com.docker.compose.project":"shop"}}"#,
        ),
        _ => Reply::empty(204),
    })
    .await;
    let client = engine.client().await;

    let error = client
        .remove_labelled_volume("shop_pgdata", "com.superbackup.restore", "run-9")
        .await
        .expect_err("declined");
    assert!(matches!(error, EngineError::Declined(_)));
    // The right key with another run's value is not ours either.
    assert!(client
        .remove_labelled_volume("half-restored", "com.superbackup.restore", "run-8")
        .await
        .is_err());
    assert!(engine.asked().iter().all(|a| a.method != "DELETE"));

    client
        .remove_labelled_volume("half-restored", "com.superbackup.restore", "run-9")
        .await
        .expect("removed");
    assert_eq!(engine.last().target, "/v1.47/volumes/half-restored");
    assert_eq!(engine.last().method, "DELETE");
}

#[tokio::test]
async fn a_volume_is_created_with_its_labels() {
    let engine = FakeEngine::speaking(|_| {
        Reply::json(201, r#"{"Name":"shop_pgdata-restored","Driver":"local"}"#)
    })
    .await;
    let mut labels = BTreeMap::new();
    labels.insert("com.superbackup.restore".to_string(), "run-9".to_string());
    let made = engine
        .client()
        .await
        .create_volume("shop_pgdata-restored", &labels)
        .await
        .expect("created");
    assert_eq!(made.name, "shop_pgdata-restored");
    let body: serde_json::Value = serde_json::from_slice(&engine.last().body).expect("json");
    assert_eq!(
        body,
        serde_json::json!({"Name": "shop_pgdata-restored", "Labels": {"com.superbackup.restore": "run-9"}})
    );
    assert_eq!(
        engine.last().headers.get("content-type").map(String::as_str),
        Some("application/json")
    );

    let error =
        engine.client().await.create_volume("../escape", &labels).await.expect_err("declined");
    assert!(matches!(error, EngineError::Declined(_)));
}

// ---------------------------------------------------------------------------
// Images
// ---------------------------------------------------------------------------

/// The helper image is made here, from nothing, only when it is missing.
#[tokio::test]
async fn the_helper_image_is_built_once_and_without_a_registry() {
    let present = FakeEngine::speaking(|_| {
        Reply::json(200, r#"{"Id":"sha256:1","RepoTags":["superbackup/helper:1"]}"#)
    })
    .await;
    assert_eq!(present.client().await.ensure_helper_image().await.expect("ok"), HELPER_IMAGE);
    assert_eq!(present.asked().len(), 1, "it is there: nothing is built");
    assert_eq!(present.last().path(), "/v1.47/images/superbackup/helper%3A1/json");

    let missing = FakeEngine::speaking(|asked| {
        if asked.method == "GET" {
            Reply::error(404, "No such image: superbackup/helper:1")
        } else {
            Reply::json(200, "{\"status\":\"sha256:abcdef\"}\r\n")
        }
    })
    .await;
    missing.client().await.ensure_helper_image().await.expect("built");
    let build = missing.last();
    assert_eq!(build.method, "POST");
    assert_eq!(build.target, "/v1.47/images/create?fromSrc=-&repo=superbackup%2Fhelper&tag=1");
    assert!(!build.target.contains("fromImage"), "nothing is pulled");
    // The body is a tar with one directory in it.
    assert_eq!(build.body.len() % 512, 0);
    assert!(build.body.starts_with(b"superbackup/"));

    let failing = FakeEngine::speaking(|asked| {
        if asked.method == "GET" {
            Reply::error(404, "no such image")
        } else {
            Reply::json(200, "{\"errorDetail\":{\"message\":\"no space left on device\"},\"error\":\"no space left on device\"}\n")
        }
    })
    .await;
    let error = failing.client().await.ensure_helper_image().await.expect_err("failed");
    assert!(
        matches!(&error, EngineError::Failed { message, .. } if message.contains("no space")),
        "{error:?}"
    );
}

/// What was loaded is read from the engine's reply, because an image can
/// come back under a different id than it was saved with.
#[tokio::test]
async fn loading_an_image_reports_what_the_engine_says_it_loaded() {
    let engine = FakeEngine::speaking(|_| Reply {
        status: 200,
        headers: vec![("Content-Type", "application/json".into())],
        body: Sent::Chunks(vec![
            b"{\"stream\":\"Loaded image: shop-web:latest\\n\"}\r\n{\"stre".to_vec(),
            b"am\":\"Loaded image ID: sha256:4900\\n\"}\r\n".to_vec(),
        ]),
    })
    .await;
    let tar = pattern(70_000);
    let loaded =
        engine.client().await.load_image(std::io::Cursor::new(tar.clone())).await.expect("loaded");
    let names: Vec<&str> = loaded.iter().map(|l| l.as_str()).collect();
    assert_eq!(names, vec!["shop-web:latest", "sha256:4900"]);

    let sent = engine.last();
    assert_eq!(sent.target, "/v1.47/images/load?quiet=1");
    assert!(sent.chunked && sent.body == tar);

    // A 200 that carries an error is a failure.
    let failing =
        FakeEngine::speaking(|_| Reply::json(200, "{\"error\":\"invalid tar header\"}\n")).await;
    let error = failing
        .client()
        .await
        .load_image(std::io::Cursor::new(vec![0u8; 10]))
        .await
        .expect_err("failed");
    assert!(error.to_string().contains("invalid tar header"), "{error}");
}

#[tokio::test]
async fn several_images_are_exported_as_one_archive() {
    let engine = FakeEngine::speaking(|_| Reply {
        status: 200,
        headers: Vec::new(),
        body: Sent::Whole(pattern(4096)),
    })
    .await;
    let mut stream = engine
        .client()
        .await
        .export_images(&["example/web:2".to_string(), "postgres:16".to_string()])
        .await
        .expect("a stream");
    let mut sink = Vec::new();
    assert_eq!(stream.copy_to(&mut sink).await.expect("copied"), 4096);
    assert_eq!(
        engine.last().target,
        "/v1.47/images/get?names=example%2Fweb%3A2&names=postgres%3A16"
    );
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// Events are one JSON object per line, delivered in whatever pieces the
/// connection felt like.
#[tokio::test]
async fn events_are_read_one_at_a_time_however_they_were_delivered() {
    let one = r#"{"status":"start","id":"1111","from":"example/web:2","Type":"container","Action":"start","Actor":{"ID":"1111","Attributes":{"image":"example/web:2","name":"shop-web-1"}},"scope":"local","time":1796862819,"timeNano":1796862819610010075}"#;
    let two = r#"{"Type":"volume","Action":"create","Actor":{"ID":"shop_cache","Attributes":{"driver":"local"}},"scope":"local","time":1796862820}"#;
    let three = r#"{"Type":"container","Action":"exec_start: sh -c healthcheck","Actor":{"ID":"1111","Attributes":{}},"time":1796862821}"#;
    let wire = format!("{one}\n{two}\nnot json at all\n{three}\n");
    let bytes = wire.as_bytes();
    let pieces = vec![bytes[..100].to_vec(), bytes[100..301].to_vec(), bytes[301..].to_vec()];

    let engine = FakeEngine::speaking(move |_| Reply {
        status: 200,
        headers: vec![("Content-Type", "application/json".into())],
        body: Sent::Chunks(pieces.clone()),
    })
    .await;
    let mut events = engine.client().await.events().await.expect("subscribed");

    let first = events.next().await.expect("ok").expect("an event");
    assert_eq!((first.kind.as_str(), first.action.as_str()), ("container", "start"));
    assert_eq!(first.actor.attributes.get("name").map(String::as_str), Some("shop-web-1"));
    assert!(first.changes_a_listing());

    let second = events.next().await.expect("ok").expect("an event");
    assert_eq!((second.kind.as_str(), second.actor.id.as_str()), ("volume", "shop_cache"));

    // The line that was not an event is skipped, not fatal.
    let third = events.next().await.expect("ok").expect("an event");
    assert!(!third.changes_a_listing(), "health checks are not news");

    assert!(events.next().await.expect("ok").is_none(), "the engine closed the subscription");
    assert!(engine.last().query().starts_with("filters=%7B%22type%22%3A%5B%22container%22"));
}
