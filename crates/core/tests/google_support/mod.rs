//! A pretend Google, on a loopback port, for the test suites.
//!
//! Nothing in the test suite may contact the real Google, open a browser, or
//! depend on an account existing. So the token endpoint and the handful of
//! Drive calls superbackup makes are answered here, by a few dozen lines of
//! HTTP that say whatever the test scripted, and every request that arrives is
//! kept so a test can assert on exactly what was sent — which is how "the
//! client secret never appears in a URL" becomes a thing that is checked.
//!
//! Shared by `crates/core/tests/google_signin.rs` and, through a `#[path]`
//! include, by the daemon's handler tests.

#![allow(dead_code)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// One request the pretend Google received.
#[derive(Debug, Clone)]
pub struct Seen {
    pub method: String,
    /// Path and query, as sent.
    pub target: String,
    pub headers: HashMap<String, String>,
    pub body: String,
}

impl Seen {
    pub fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or("")
    }

    /// A query parameter, percent-decoded.
    pub fn query(&self, name: &str) -> Option<String> {
        let query = self.target.split_once('?')?.1;
        pair(query, name)
    }

    /// A form field of the body, percent-decoded.
    pub fn form(&self, name: &str) -> Option<String> {
        pair(&self.body, name)
    }

    pub fn bearer(&self) -> Option<&str> {
        self.headers.get("authorization")?.strip_prefix("Bearer ")
    }
}

fn pair(encoded: &str, name: &str) -> Option<String> {
    encoded.split('&').find_map(|p| {
        let (k, v) = p.split_once('=')?;
        (k == name).then(|| decode(v))
    })
}

pub fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) =
                u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"), 16)
            {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What to answer with.
#[derive(Debug, Clone)]
pub struct Canned {
    pub status: u16,
    pub body: String,
}

impl Canned {
    pub fn json(status: u16, body: serde_json::Value) -> Canned {
        Canned { status, body: body.to_string() }
    }
}

type Responder = dyn Fn(&Seen) -> Canned + Send + Sync;

/// The server. Dropping it stops it.
pub struct FakeGoogle {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<Seen>>>,
    task: tokio::task::JoinHandle<()>,
}

impl FakeGoogle {
    /// Start a server that answers every request with `respond`.
    pub async fn start(respond: impl Fn(&Seen) -> Canned + Send + Sync + 'static) -> FakeGoogle {
        let listener =
            tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a loopback listener");
        let addr = listener.local_addr().expect("its address");
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::new(Mutex::new(Vec::new()));
        let respond: Arc<Responder> = Arc::new(respond);
        let record = Arc::clone(&seen);
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { break };
                let respond = Arc::clone(&respond);
                let record = Arc::clone(&record);
                tokio::spawn(async move {
                    let _ = serve(stream, respond, record).await;
                });
            }
        });
        FakeGoogle { addr, seen, task }
    }

    /// A server that behaves like a Google where everything is set up
    /// correctly: the token endpoint hands out tokens, `about` names an
    /// account, and folders can be listed and created.
    pub async fn healthy() -> FakeGoogle {
        FakeGoogle::start(healthy_response).await
    }

    pub fn base(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn requests(&self) -> Vec<Seen> {
        self.seen.lock().expect("the record").clone()
    }

    /// Requests whose path ends with `suffix`.
    pub fn requests_to(&self, suffix: &str) -> Vec<Seen> {
        self.requests().into_iter().filter(|r| r.path().ends_with(suffix)).collect()
    }
}

impl Drop for FakeGoogle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Every value here is invented. They have the shape of Google's.
pub const FAKE_ACCESS_TOKEN: &str = "ya29.a0ExampleOnlyNotARealAccessToken-0123456789";
pub const FAKE_REFRESH_TOKEN: &str = "1//0gExampleOnlyNotARealRefreshToken-0123456789";
pub const FAKE_CLIENT_ID: &str = "482913057746-k3f0q9d2m7v1x8b5.apps.googleusercontent.com";
pub const FAKE_CLIENT_SECRET: &str = "GOCSPX-ExampleOnlyNotReal_0123456789";
pub const FAKE_EMAIL: &str = "someone@example.com";
pub const FAKE_FOLDER_ID: &str = "1FolderIdExampleOnly_0123456789";

pub fn token_response() -> Canned {
    Canned::json(
        200,
        serde_json::json!({
            "access_token": FAKE_ACCESS_TOKEN,
            "expires_in": 3599,
            "refresh_token": FAKE_REFRESH_TOKEN,
            "scope": "https://www.googleapis.com/auth/drive.file",
            "token_type": "Bearer",
        }),
    )
}

pub fn about_response() -> Canned {
    Canned::json(
        200,
        serde_json::json!({
            "user": {"emailAddress": FAKE_EMAIL, "displayName": "Some One"},
            "storageQuota": {"limit": "16106127360", "usage": "1073741824"},
        }),
    )
}

/// Google's answer when the Drive API is switched off in the project.
pub fn api_disabled_response() -> Canned {
    Canned::json(
        403,
        serde_json::json!({"error": {
            "code": 403,
            "status": "PERMISSION_DENIED",
            "message": "Google Drive API has not been used in project 482913057746 before or it is disabled. Enable it by visiting https://console.developers.google.com/apis/api/drive.googleapis.com/overview?project=482913057746 then retry.",
            "errors": [{"domain": "usageLimits", "reason": "accessNotConfigured"}],
            "details": [{"@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": "SERVICE_DISABLED",
                "metadata": {"service": "drive.googleapis.com", "consumer": "projects/482913057746"}}],
        }}),
    )
}

pub fn healthy_response(request: &Seen) -> Canned {
    let path = request.path();
    if path.ends_with("/token") {
        return token_response();
    }
    if path.ends_with("/about") {
        return about_response();
    }
    if path.ends_with("/files") && request.method == "POST" {
        return Canned::json(200, serde_json::json!({"id": FAKE_FOLDER_ID}));
    }
    if path.ends_with("/files") {
        // Nothing exists until it is created.
        return Canned::json(200, serde_json::json!({"files": []}));
    }
    if path.contains("/files/") {
        return Canned::json(
            200,
            serde_json::json!({
                "id": FAKE_FOLDER_ID,
                "name": "this-pc",
                "mimeType": "application/vnd.google-apps.folder",
                "trashed": false,
                "capabilities": {"canAddChildren": true},
            }),
        );
    }
    Canned { status: 404, body: String::new() }
}

async fn serve(
    mut stream: tokio::net::TcpStream,
    respond: Arc<Responder>,
    record: Arc<Mutex<Vec<Seen>>>,
) -> std::io::Result<()> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(at) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&chunk[..read]);
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
    let mut lines = head.lines();
    let mut first = lines.next().unwrap_or("").split(' ');
    let method = first.next().unwrap_or("").to_string();
    let target = first.next().unwrap_or("").to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let length: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    while buffer.len() < head_end + length {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    let body = String::from_utf8_lossy(&buffer[head_end..]).into_owned();
    let seen = Seen { method, target, headers, body };
    let canned = respond(&seen);
    record.lock().expect("the record").push(seen);

    let response = format!(
        "HTTP/1.1 {} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        canned.status,
        canned.body.len(),
        canned.body
    );
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await
}

/// What the browser got back from superbackup's loopback listener.
#[derive(Debug, Clone)]
pub struct BrowserSaw {
    pub status: u16,
    pub body: String,
}

/// Play the browser: one `GET` to superbackup's loopback listener.
///
/// This is the only "browser" the test suite has. It is a TCP connection.
pub async fn browser_get(port: u16, target: &str) -> std::io::Result<BrowserSaw> {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
    let request = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await?;
    let text = String::from_utf8_lossy(&response).into_owned();
    let status = text.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let body = text.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
    Ok(BrowserSaw { status, body })
}

/// Send bytes that are not HTTP at all, and hang up.
pub async fn browser_garbage(port: u16, bytes: &[u8]) {
    if let Ok(mut stream) = tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
        let _ = stream.write_all(bytes).await;
        let _ = stream.shutdown().await;
    }
}

/// A query parameter out of a URL, percent-decoded.
pub fn url_param(url: &str, name: &str) -> Option<String> {
    pair(url.split_once('?')?.1, name)
}
