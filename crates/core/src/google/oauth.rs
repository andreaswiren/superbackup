//! The sign-in: Google's OAuth flow for a desktop application.
//!
//! ```text
//!  superbackup                    browser                     Google
//!      │  bind 127.0.0.1:<port>      │                           │
//!      │  build the sign-in URL ───▶ │ ── opens the URL ───────▶ │
//!      │                             │ ◀── account, consent ──── │
//!      │ ◀── GET /?state=…&code=… ── │ ◀── redirect to 127.0.0.1 │
//!      │ ── POST code + verifier ──────────────────────────────▶ │
//!      │ ◀── refresh token ───────────────────────────────────── │
//!      │ ── "you can close this tab" ▶                           │
//! ```
//!
//! This is the authorization-code flow with a loopback redirect, which is what
//! Google documents for clients of type "Desktop app". Three things keep it
//! honest, and all three are checked rather than assumed:
//!
//! * **PKCE (S256).** A fresh random verifier per sign-in; only its hash goes
//!   through the browser. A code intercepted on the way back is useless
//!   without the verifier, which never leaves this process.
//! * **`state`.** A fresh random value per sign-in, compared in constant time.
//!   The listener is on a port any local program can connect to, and without
//!   this any of them could hand it a code for *their* Google account — after
//!   which the user's backups would be going to somebody else's Drive.
//! * **Loopback only.** The listener binds `127.0.0.1`, never `0.0.0.0`, so
//!   nothing off this machine can reach it at all.
//!
//! The password is never seen. Signing in happens on Google's page in the
//! user's own browser; what comes back is a one-time code.
//!
//! # What is kept
//!
//! Exactly one thing: the refresh token, which the caller puts in the vault.
//! The access token Google returns alongside it is used once, to read the
//! account's address back so the interface can show *which* account was
//! approved, and then dropped.

use std::future::Future;
use std::time::Duration;

use base64::Engine;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::drive::{self, DriveAccount};
use super::error::GoogleError;
use super::{encode_pairs, percent_decode, Endpoints, GoogleClient, SCOPE_DRIVE_FILE};
use crate::secret::Secret;

/// How long a sign-in may take before the listener is closed.
///
/// Five minutes is long enough to find the right Google account, read a
/// warning page and approve; short enough that an abandoned attempt does not
/// leave a port open all afternoon.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// The most of one request the listener will read. A real callback is a few
/// hundred bytes; anything approaching this is not one.
const MAX_REQUEST_HEAD: usize = 8 * 1024;
/// How long one connection gets to send its request line.
const REQUEST_READ_TIMEOUT: Duration = Duration::from_secs(5);
/// Connections being read at once. A browser opens a handful speculatively;
/// more than this is something else, and it waits its turn.
const MAX_CONCURRENT_CONNECTIONS: usize = 16;

const CLIENT_ID_SUFFIX: &str = ".apps.googleusercontent.com";
const CLIENT_SECRET_PREFIX: &str = "GOCSPX-";

// ---------------------------------------------------------------------------
// What the user pastes
// ---------------------------------------------------------------------------

/// Why a pasted client ID cannot be one.
///
/// Each of these is a mistake somebody actually makes with two long strings
/// side by side in a dialog, so each gets its own sentence rather than
/// "invalid client ID".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientIdProblem {
    Empty,
    /// The client *secret* was pasted into the client ID box.
    LooksLikeSecret,
    /// It has a space or a line break in it: a partial copy, or two values.
    HasWhitespace,
    /// It does not end in `.apps.googleusercontent.com`.
    MissingSuffix,
    /// The suffix is there and nothing sensible is in front of it.
    Malformed,
}

impl ClientIdProblem {
    pub fn message(self) -> &'static str {
        match self {
            ClientIdProblem::Empty => "Paste the client ID from Google here.",
            ClientIdProblem::LooksLikeSecret => {
                "That looks like the client secret. It goes in the box below; the client ID is \
                 the longer one ending in .apps.googleusercontent.com."
            }
            ClientIdProblem::HasWhitespace => {
                "There is a space or a line break in this. Copy the client ID again, on its own."
            }
            ClientIdProblem::MissingSuffix => {
                "Not a client ID yet. It is a long number, a dash, some letters, and it ends in \
                 .apps.googleusercontent.com."
            }
            ClientIdProblem::Malformed => {
                "This ends the right way but the part before it is not a client ID. Copy it \
                 again from Google's box."
            }
        }
    }
}

/// Check the *shape* of a client ID. Whether Google knows it is found out by
/// signing in, and by nothing else.
pub fn check_client_id(input: &str) -> Result<(), ClientIdProblem> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(ClientIdProblem::Empty);
    }
    if trimmed.starts_with(CLIENT_SECRET_PREFIX) {
        return Err(ClientIdProblem::LooksLikeSecret);
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(ClientIdProblem::HasWhitespace);
    }
    let Some(prefix) = trimmed.strip_suffix(CLIENT_ID_SUFFIX) else {
        return Err(ClientIdProblem::MissingSuffix);
    };
    let well_formed = !prefix.is_empty()
        && prefix.len() <= 128
        && prefix.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && prefix.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric());
    if !well_formed {
        return Err(ClientIdProblem::Malformed);
    }
    Ok(())
}

/// Check the shape of a client secret, as far as it has one.
///
/// Deliberately weaker than [`check_client_id`]. Secrets made since 2022 start
/// with `GOCSPX-`, but older clients have secrets that do not, and refusing a
/// working one over its spelling would be worse than letting a wrong one
/// through to Google, which says so within a second. The two mistakes worth
/// catching are the empty box and the client ID pasted into it.
pub fn check_client_secret(input: &str) -> Result<(), &'static str> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Paste the client secret from Google here.");
    }
    if trimmed.ends_with(CLIENT_ID_SUFFIX) {
        return Err("That is the client ID. The secret is the shorter one, and it usually \
                    starts with GOCSPX-.");
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err("There is a space or a line break in this. Copy the client secret again, \
                    on its own.");
    }
    Ok(())
}

/// The two values out of the JSON file Google offers as "Download JSON".
#[derive(Debug, Clone)]
pub struct ImportedClient {
    pub client_id: String,
    pub client_secret: Secret,
}

impl ImportedClient {
    /// Read Google's `client_secret_….json`.
    ///
    /// The file has one top-level key naming the client's type. `installed` is
    /// a Desktop app and is the only one accepted; `web` is refused *with the
    /// reason*, because a Web application client is the single most common way
    /// to get this setup wrong and this is the earliest it can be caught —
    /// before a browser has opened.
    pub fn parse(json: &str) -> Result<ImportedClient, String> {
        let value: serde_json::Value = serde_json::from_str(json.trim_start_matches('\u{feff}'))
            .map_err(|_| "That file is not JSON, so it is not the one Google's \"Download JSON\" button gives you.".to_string())?;
        if value.get("web").is_some() {
            return Err("This file is for a client of type \"Web application\". superbackup \
                        needs a \"Desktop app\" client: Google only sends the browser back to \
                        this computer for that type. Create a new client, choose Desktop app, \
                        and download its file."
                .to_string());
        }
        let Some(installed) = value.get("installed") else {
            return Err("This is not the file for a \"Desktop app\" client. It should come from \
                        the \"Download JSON\" button in the box Google shows after creating the \
                        client."
                .to_string());
        };
        let field = |name: &str| {
            installed.get(name).and_then(|v| v.as_str()).map(str::trim).unwrap_or_default()
        };
        let client_id = field("client_id").to_string();
        let client_secret = field("client_secret").to_string();
        check_client_id(&client_id).map_err(|p| p.message().to_string())?;
        if client_secret.is_empty() {
            return Err("The file has a client ID but no client secret. Google includes the \
                        secret only in the file downloaded when the client is created; add a \
                        new secret on the client's page and paste it instead."
                .to_string());
        }
        Ok(ImportedClient { client_id, client_secret: Secret::from_string(client_secret) })
    }
}

// ---------------------------------------------------------------------------
// PKCE and state
// ---------------------------------------------------------------------------

/// A PKCE verifier and the challenge derived from it (RFC 7636, `S256`).
#[derive(Debug, Clone)]
pub struct Pkce {
    verifier: Secret,
    challenge: String,
}

impl Pkce {
    /// 32 random bytes, which base64url-encode to the 43 characters RFC 7636
    /// gives as the minimum verifier length and which are 256 bits of entropy.
    pub fn generate() -> Result<Pkce, GoogleError> {
        Ok(Pkce::from_verifier(random_token()?))
    }

    /// Derive the challenge for a given verifier. Public for the test that
    /// pins this to RFC 7636's own worked example.
    pub fn from_verifier(verifier: String) -> Pkce {
        let digest = Sha256::digest(verifier.as_bytes());
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest);
        Pkce { verifier: Secret::from_string(verifier), challenge }
    }

    pub fn challenge(&self) -> &str {
        &self.challenge
    }

    fn verifier(&self) -> &str {
        self.verifier.expose_str().unwrap_or_default()
    }
}

/// 32 bytes from the operating system's generator, base64url without padding.
///
/// Through [`crate::crypto::fill_random`] like every other unpredictable value
/// in this crate, and failing rather than falling back: a `state` somebody
/// could guess is not a `state`.
fn random_token() -> Result<String, GoogleError> {
    let mut bytes = [0u8; 32];
    crate::crypto::fill_random(&mut bytes).map_err(|e| GoogleError::Unexpected {
        status: None,
        detail: format!("could not start a sign-in: {e}"),
    })?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}

/// Build the address the browser is sent to.
///
/// `access_type=offline` asks for a refresh token; `prompt=consent` makes
/// Google ask for approval even when this account approved this client
/// before, which is the only way to be *sure* of getting one — without it a
/// second sign-in returns an access token and nothing else, and the sign-in
/// that just "worked" stops an hour later.
pub fn authorization_url(
    endpoints: &Endpoints,
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    challenge: &str,
    login_hint: Option<&str>,
) -> String {
    let mut pairs = vec![
        ("client_id", client_id.trim()),
        ("redirect_uri", redirect_uri),
        ("response_type", "code"),
        ("scope", SCOPE_DRIVE_FILE),
        ("state", state),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("access_type", "offline"),
        ("prompt", "consent"),
    ];
    if let Some(hint) = login_hint.map(str::trim).filter(|h| !h.is_empty()) {
        pairs.push(("login_hint", hint));
    }
    format!("{}?{}", endpoints.auth(), encode_pairs(&pairs))
}

// ---------------------------------------------------------------------------
// The callback
// ---------------------------------------------------------------------------

/// What one request to the loopback listener turned out to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Callback {
    /// Google's redirect, with this sign-in's `state` and a code.
    Code(String),
    /// Google's redirect, with this sign-in's `state` and a refusal.
    Refused(GoogleError),
    /// A request to the right path carrying somebody else's `state`, or none.
    /// Answered with an error and otherwise ignored: the listener keeps
    /// waiting for the real one.
    WrongState,
    /// Anything else — `/favicon.ico`, a port scan, a browser preconnect.
    NotOurs,
}

/// Classify the target of one `GET`.
///
/// Only a request that proves it belongs to this sign-in, by carrying its
/// `state`, can end the wait — in either direction. An `error=access_denied`
/// without the right `state` is as untrusted as a code without it: otherwise
/// any local program could cancel a sign-in it could not hijack.
pub fn parse_callback(target: &str, expected_state: &str) -> Callback {
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path, query),
        None => (target, ""),
    };
    if path != "/" {
        return Callback::NotOurs;
    }
    let query = query.split('#').next().unwrap_or("");
    let mut state: Option<String> = None;
    let mut code: Option<String> = None;
    let mut error: Option<String> = None;
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = percent_decode(value);
        // First occurrence wins: a duplicated parameter is not something
        // Google sends, and "last wins" is how parameter pollution works.
        match percent_decode(key).as_str() {
            "state" if state.is_none() => state = Some(value),
            "code" if code.is_none() => code = Some(value),
            "error" if error.is_none() => error = Some(value),
            _ => {}
        }
    }
    if state.is_none() && code.is_none() && error.is_none() {
        return Callback::NotOurs;
    }
    let matches =
        state.as_deref().is_some_and(|s| bool::from(s.as_bytes().ct_eq(expected_state.as_bytes())));
    if !matches {
        return Callback::WrongState;
    }
    if let Some(error) = error {
        return Callback::Refused(match error.as_str() {
            "access_denied" => GoogleError::AccessDenied,
            "redirect_uri_mismatch" => GoogleError::WrongClientType,
            "client_user_mismatch" => GoogleError::WrongAccount,
            other => GoogleError::Blocked { reason: printable(other, 80) },
        });
    }
    match code {
        Some(code) if !code.is_empty() => Callback::Code(code),
        _ => Callback::WrongState,
    }
}

/// Keep text that came from outside to something safe to show: printable
/// ASCII, bounded.
fn printable(text: &str, max: usize) -> String {
    text.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(max).collect()
}

/// The loopback listener Google's redirect lands on.
#[derive(Debug)]
pub struct LoopbackListener {
    listener: TcpListener,
    port: u16,
}

impl LoopbackListener {
    /// Bind `127.0.0.1` on a port the operating system picks.
    ///
    /// Never `0.0.0.0` and never a fixed port. A Desktop app client needs no
    /// redirect address registered with Google, so any free port works, and a
    /// fixed one would be a port another program could squat on in advance.
    pub async fn bind() -> Result<LoopbackListener, GoogleError> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|e| GoogleError::Listener { detail: e.to_string() })?;
        let port = listener
            .local_addr()
            .map_err(|e| GoogleError::Listener { detail: e.to_string() })?
            .port();
        Ok(LoopbackListener { listener, port })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The `redirect_uri` for this listener. The literal address, not
    /// `localhost`: Google's guidance, because `localhost` can be resolved to
    /// something else by a hosts file or a firewall product.
    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Wait for the one request that belongs to this sign-in.
    ///
    /// Everything else is answered and forgotten: a favicon request gets a
    /// 404, a request with the wrong `state` gets a 400, and neither ends the
    /// wait. Returns the classified callback together with the connection it
    /// arrived on, still open, so the caller can answer the browser once it
    /// knows how the sign-in ended.
    ///
    /// Never returns on its own for lack of a callback; the caller races it
    /// against a timeout and a cancellation.
    pub async fn accept_callback(
        &self,
        expected_state: &str,
    ) -> Result<(Callback, BrowserReply), GoogleError> {
        let (tx, mut rx) = tokio::sync::mpsc::channel::<(Callback, TcpStream)>(1);
        let slots = std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_CONNECTIONS));
        loop {
            tokio::select! {
                found = rx.recv() => {
                    if let Some((callback, stream)) = found {
                        return Ok((callback, BrowserReply { stream }));
                    }
                }
                accepted = self.listener.accept() => {
                    let (stream, peer) = match accepted {
                        Ok(pair) => pair,
                        // One failed accept (a connection reset before it was
                        // picked up) is not a reason to abandon the sign-in.
                        Err(_) => continue,
                    };
                    // Bound to loopback, so this cannot be false. Checked
                    // anyway: it is one line, and the day somebody changes the
                    // bind address this is what stands between a code and the
                    // network.
                    if !peer.ip().is_loopback() {
                        continue;
                    }
                    let Ok(permit) = std::sync::Arc::clone(&slots).try_acquire_owned() else {
                        continue;
                    };
                    let tx = tx.clone();
                    let expected = expected_state.to_string();
                    tokio::spawn(async move {
                        let _permit = permit;
                        serve_one(stream, &expected, tx).await;
                    });
                }
            }
        }
    }
}

/// Read one request, and either hand it on as the callback or answer it here.
async fn serve_one(
    mut stream: TcpStream,
    expected_state: &str,
    found: tokio::sync::mpsc::Sender<(Callback, TcpStream)>,
) {
    let target =
        match tokio::time::timeout(REQUEST_READ_TIMEOUT, read_request_target(&mut stream)).await {
            Ok(Some(target)) => target,
            // Silence, garbage, or something that is not a GET: close it.
            _ => return,
        };
    match parse_callback(&target, expected_state) {
        callback @ (Callback::Code(_) | Callback::Refused(_)) => {
            // If the receiver is gone the sign-in already ended; the stream is
            // simply dropped.
            let _ = found.send((callback, stream)).await;
        }
        Callback::WrongState => {
            let page = page(
                "This is not the sign-in superbackup is waiting for",
                "The address does not match the sign-in that was started. Go back to \
                 superbackup and press \"Sign in with Google\" again.",
                false,
            );
            write_response(&mut stream, "400 Bad Request", &page).await;
        }
        Callback::NotOurs => {
            write_response(&mut stream, "404 Not Found", "").await;
        }
    }
}

/// The request target of a `GET`, or `None` for anything else.
async fn read_request_target(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            break;
        }
        head.extend_from_slice(&chunk[..read]);
        if head.windows(2).any(|w| w == b"\r\n") || head.contains(&b'\n') {
            break;
        }
        if head.len() > MAX_REQUEST_HEAD {
            return None;
        }
    }
    let line_end = head.iter().position(|b| *b == b'\n')?;
    let line = std::str::from_utf8(&head[..line_end]).ok()?.trim_end_matches('\r');
    let mut parts = line.split(' ');
    let (method, target, version) = (parts.next()?, parts.next()?, parts.next()?);
    if method != "GET" || !version.starts_with("HTTP/") || !target.starts_with('/') {
        return None;
    }
    Some(target.to_string())
}

/// The browser connection a callback arrived on, waiting for its page.
#[derive(Debug)]
pub struct BrowserReply {
    stream: TcpStream,
}

impl BrowserReply {
    /// Tell the person in the browser how it went.
    ///
    /// Best effort: the tab may already be closed, and the sign-in's outcome
    /// does not depend on whether this page was delivered.
    pub async fn respond(mut self, outcome: &Result<SignedIn, GoogleError>) {
        let html = match outcome {
            Ok(signed_in) => page(
                "superbackup is signed in to Google Drive",
                &format!(
                    "Signed in as {}. You can close this tab and go back to superbackup.",
                    signed_in.account.email
                ),
                true,
            ),
            Err(error) => {
                let mut text = error.message();
                if let Some(hint) = error.hint() {
                    text.push(' ');
                    text.push_str(&hint);
                }
                page("The sign-in did not finish", &text, false)
            }
        };
        write_response(&mut self.stream, "200 OK", &html).await;
    }
}

async fn write_response(stream: &mut TcpStream, status: &str, body: &str) {
    // No scripts, no external resources, and a policy that says so: this page
    // is served from a port on the user's machine, and it should be incapable
    // of doing anything but being read.
    let response = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         Referrer-Policy: no-referrer\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// The page shown in the browser when the sign-in ends. Self-contained: no
/// script, no image, no font, nothing fetched from anywhere.
pub fn page(title: &str, body: &str, success: bool) -> String {
    let (title, body) = (escape_html(title), escape_html(body));
    let accent = if success { "#2f9e6b" } else { "#c2553d" };
    let mark = if success { "&#10003;" } else { "!" };
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{title}</title><style>\
         body{{margin:0;font:16px/1.5 system-ui,-apple-system,'Segoe UI',sans-serif;\
         background:#f6f4f1;color:#1f1d1a;display:flex;min-height:100vh;align-items:center;\
         justify-content:center}}\
         main{{max-width:30rem;margin:2rem;padding:2rem;background:#fff;border-radius:12px;\
         box-shadow:0 1px 3px rgba(0,0,0,.12)}}\
         .mark{{width:2.5rem;height:2.5rem;border-radius:50%;background:{accent};color:#fff;\
         display:flex;align-items:center;justify-content:center;font-weight:700;\
         margin-bottom:1rem}}\
         h1{{font-size:1.25rem;margin:0 0 .5rem}}p{{margin:0;color:#55504a}}\
         @media (prefers-color-scheme:dark){{body{{background:#171513;color:#f1ede8}}\
         main{{background:#211e1b;box-shadow:none}}p{{color:#b8b0a6}}}}\
         </style></head><body><main><div class=\"mark\">{mark}</div>\
         <h1>{title}</h1><p>{body}</p></main></body></html>"
    )
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// The token endpoint
// ---------------------------------------------------------------------------

/// What the token endpoint returned for an authorization code.
#[derive(Debug, Clone)]
pub struct TokenSet {
    pub access_token: Secret,
    /// Absent when Google decided this account had already approved this
    /// client and no `prompt=consent` was sent. Always requested here, so its
    /// absence is reported as [`GoogleError::NoRefreshToken`] by the caller.
    pub refresh_token: Option<Secret>,
    /// The scopes actually granted, space-separated, when Google said.
    pub scope: Option<String>,
    /// Seconds until the *refresh* token stops working, when it has a finite
    /// life. Google documents the field as "the remaining lifetime of the
    /// refresh token"; in practice it appears for a consent screen still in
    /// "Testing", where it is seven days.
    pub refresh_token_expires_in: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenCall {
    Exchange,
    Refresh,
}

/// Trade the one-time code for tokens.
///
/// The client secret is sent even though Google's documentation now lists it
/// as optional for desktop clients: clients created as "Desktop app" are, in
/// practice, still refused without it.
pub async fn exchange_code(
    client: &GoogleClient,
    client_id: &str,
    client_secret: &Secret,
    code: &str,
    verifier: &Pkce,
    redirect_uri: &str,
) -> Result<TokenSet, GoogleError> {
    let secret = client_secret.expose_str().unwrap_or_default();
    let body = encode_pairs(&[
        ("grant_type", "authorization_code"),
        ("code", code),
        ("client_id", client_id.trim()),
        ("client_secret", secret),
        ("redirect_uri", redirect_uri),
        ("code_verifier", verifier.verifier()),
    ]);
    token_request(client, body, TokenCall::Exchange).await
}

/// Get a fresh access token from a stored refresh token.
///
/// Called every time superbackup itself needs to talk to Drive. Nothing is
/// cached: an access token is good for an hour, these calls are seconds apart
/// at most a few times a day, and a token that is never kept cannot be leaked.
pub async fn refresh_access_token(
    client: &GoogleClient,
    client_id: &str,
    client_secret: &Secret,
    refresh_token: &Secret,
) -> Result<Secret, GoogleError> {
    let body = encode_pairs(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token.expose_str().unwrap_or_default()),
        ("client_id", client_id.trim()),
        ("client_secret", client_secret.expose_str().unwrap_or_default()),
    ]);
    Ok(token_request(client, body, TokenCall::Refresh).await?.access_token)
}

async fn token_request(
    client: &GoogleClient,
    body: String,
    call: TokenCall,
) -> Result<TokenSet, GoogleError> {
    let url = client.endpoints().token().to_string();
    let request = client
        .http()
        .post(&url)
        .header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(reqwest::header::ACCEPT, "application/json")
        .body(body);
    let (status, bytes) = client.send(request, &url).await?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(token_error(call, status, &value));
    }
    let text = |name: &str| value.get(name).and_then(|v| v.as_str()).map(str::to_string);
    let Some(access_token) = text("access_token").filter(|t| !t.is_empty()) else {
        return Err(GoogleError::Unexpected {
            status: Some(status),
            detail: "the token endpoint answered without an access token".into(),
        });
    };
    Ok(TokenSet {
        access_token: Secret::from_string(access_token),
        refresh_token: text("refresh_token").filter(|t| !t.is_empty()).map(Secret::from_string),
        scope: text("scope"),
        refresh_token_expires_in: value.get("refresh_token_expires_in").and_then(|v| v.as_u64()),
    })
}

/// Turn the token endpoint's `{"error": …, "error_description": …}` into the
/// thing a person does about it.
///
/// The same error name means different things on the two calls.
/// `invalid_grant` on an exchange is a stale code; on a refresh it is the
/// sign-in itself having expired or been revoked, which is the one that
/// silently stops backups and so the one that most needs its own sentence.
fn token_error(call: TokenCall, status: u16, value: &serde_json::Value) -> GoogleError {
    let text = |name: &str| value.get(name).and_then(|v| v.as_str()).unwrap_or_default();
    let (error, description) = (text("error"), printable(text("error_description"), 200));
    match error {
        "invalid_client" | "unauthorized_client" | "deleted_client" => {
            GoogleError::InvalidClient { description }
        }
        // Reported, as of late 2026, for a desktop client sent without its
        // secret. The remedy is the same as for a wrong one.
        "invalid_request" if description.to_ascii_lowercase().contains("client_secret") => {
            GoogleError::InvalidClient { description }
        }
        "redirect_uri_mismatch" => GoogleError::WrongClientType,
        "client_user_mismatch" => GoogleError::WrongAccount,
        "invalid_grant" => match call {
            TokenCall::Exchange => GoogleError::CodeRejected { description },
            TokenCall::Refresh => GoogleError::SignInExpired { description },
        },
        "org_internal" | "admin_policy_enforced" | "access_denied" => {
            GoogleError::Blocked { reason: error.to_string() }
        }
        "" => GoogleError::Unexpected {
            status: Some(status),
            detail: "the token endpoint refused the request without saying why".into(),
        },
        other => GoogleError::Unexpected {
            status: Some(status),
            detail: if description.is_empty() {
                printable(other, 80)
            } else {
                format!("{}: {description}", printable(other, 80))
            },
        },
    }
}

// ---------------------------------------------------------------------------
// The whole sign-in
// ---------------------------------------------------------------------------

/// A sign-in that has been started and is waiting for the browser.
#[derive(Debug)]
pub struct PendingSignIn {
    listener: LoopbackListener,
    client_id: String,
    state: String,
    pkce: Pkce,
    redirect_uri: String,
    auth_url: String,
}

/// A sign-in that finished.
#[derive(Debug, Clone)]
pub struct SignedIn {
    /// The thing to put in the vault.
    pub refresh_token: Secret,
    /// Which Google account approved it, read back from Google.
    pub account: DriveAccount,
    /// Seconds until Google says this sign-in stops working, if it said so.
    /// See [`TokenSet::refresh_token_expires_in`].
    pub expires_in: Option<u64>,
}

impl PendingSignIn {
    /// Open the listener and build the address to send the browser to.
    ///
    /// Nothing has been sent anywhere when this returns. The URL is opened by
    /// whoever is in front of the user — the daemon may be running as a
    /// service with no desktop to open a browser on.
    pub async fn begin(
        endpoints: &Endpoints,
        client_id: &str,
        login_hint: Option<&str>,
    ) -> Result<PendingSignIn, GoogleError> {
        let listener = LoopbackListener::bind().await?;
        let state = random_token()?;
        let pkce = Pkce::generate()?;
        let redirect_uri = listener.redirect_uri();
        let auth_url = authorization_url(
            endpoints,
            client_id,
            &redirect_uri,
            &state,
            pkce.challenge(),
            login_hint,
        );
        Ok(PendingSignIn {
            listener,
            client_id: client_id.trim().to_string(),
            state,
            pkce,
            redirect_uri,
            auth_url,
        })
    }

    /// The address to open in the user's browser.
    pub fn auth_url(&self) -> &str {
        &self.auth_url
    }

    pub fn port(&self) -> u16 {
        self.listener.port()
    }

    /// The `state` this sign-in expects back. Exposed for tests, which play
    /// the part of the browser.
    pub fn state(&self) -> &str {
        &self.state
    }

    /// Wait for Google's redirect and finish the sign-in.
    ///
    /// Ends in exactly one of four ways: the browser came back and everything
    /// after it worked; the browser came back and something did not; nobody
    /// came back within `wait`; or `cancel` resolved. The listener is closed
    /// in all four, because it is owned by `self` and `self` is consumed.
    pub async fn complete<C>(
        self,
        client: &GoogleClient,
        client_secret: &Secret,
        wait: Duration,
        cancel: C,
    ) -> Result<SignedIn, GoogleError>
    where
        C: Future<Output = ()>,
    {
        tokio::pin!(cancel);
        let (callback, reply) = tokio::select! {
            accepted = self.listener.accept_callback(&self.state) => accepted?,
            _ = tokio::time::sleep(wait) => return Err(GoogleError::TimedOut),
            _ = &mut cancel => return Err(GoogleError::Cancelled),
        };
        let outcome = self.finish(client, client_secret, callback).await;
        reply.respond(&outcome).await;
        outcome
    }

    async fn finish(
        &self,
        client: &GoogleClient,
        client_secret: &Secret,
        callback: Callback,
    ) -> Result<SignedIn, GoogleError> {
        let code = match callback {
            Callback::Code(code) => code,
            Callback::Refused(error) => return Err(error),
            // `accept_callback` never hands these on.
            Callback::WrongState | Callback::NotOurs => {
                return Err(GoogleError::Unexpected {
                    status: None,
                    detail: "the sign-in ended without an answer from Google".into(),
                })
            }
        };
        let tokens = exchange_code(
            client,
            &self.client_id,
            client_secret,
            &code,
            &self.pkce,
            &self.redirect_uri,
        )
        .await?;
        let Some(refresh_token) = tokens.refresh_token else {
            return Err(GoogleError::NoRefreshToken);
        };
        // Google lets a person untick individual permissions on the consent
        // page. A sign-in without the one permission asked for is not one.
        if let Some(scope) = &tokens.scope {
            if !scope.split_whitespace().any(|s| s == SCOPE_DRIVE_FILE) {
                return Err(GoogleError::ScopeNotGranted);
            }
        }
        // Also the first Drive API call, so it is where a project with the
        // API switched off is found out — before anything is saved.
        let account = drive::about(client, &tokens.access_token).await?;
        Ok(SignedIn { refresh_token, account, expires_in: tokens.refresh_token_expires_in })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_challenge_is_the_s256_of_the_verifier_as_rfc_7636_works_it_out() {
        // Appendix B of RFC 7636.
        let pkce = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".to_string());
        assert_eq!(pkce.challenge(), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn every_sign_in_gets_its_own_verifier_and_state() {
        let (a, b) = (Pkce::generate().expect("rng"), Pkce::generate().expect("rng"));
        assert_ne!(a.verifier(), b.verifier());
        assert_ne!(a.challenge(), b.challenge());
        // RFC 7636 §4.1: 43 to 128 characters from the unreserved set.
        assert_eq!(a.verifier().len(), 43);
        assert!(a.verifier().bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
        assert_ne!(random_token().expect("rng"), random_token().expect("rng"));
    }

    #[test]
    fn a_pkce_verifier_does_not_print_itself() {
        let pkce = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".to_string());
        assert!(!format!("{pkce:?}").contains("dBjftJeZ4CVP"));
    }

    #[test]
    fn the_sign_in_address_asks_for_one_scope_offline_with_pkce() {
        let url = authorization_url(
            &Endpoints::google(),
            " 123-abc.apps.googleusercontent.com ",
            "http://127.0.0.1:53124",
            "the-state",
            "the-challenge",
            None,
        );
        assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"), "{url}");
        for expected in [
            "client_id=123-abc.apps.googleusercontent.com",
            "redirect_uri=http%3A%2F%2F127.0.0.1%3A53124",
            "response_type=code",
            "scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fdrive.file",
            "state=the-state",
            "code_challenge=the-challenge",
            "code_challenge_method=S256",
            "access_type=offline",
            "prompt=consent",
        ] {
            assert!(url.contains(expected), "{expected} is missing from {url}");
        }
        // One scope, and it is the narrow one.
        assert_eq!(url.matches("scope=").count(), 1);
        assert!(!url.contains("auth%2Fdrive&") && !url.ends_with("auth%2Fdrive"));
        assert!(!url.contains("login_hint"));
        // Nothing secret is in an address that ends up in browser history.
        assert!(!url.contains("client_secret") && !url.contains("code_verifier"));
    }

    #[test]
    fn a_login_hint_is_added_only_when_there_is_one() {
        let with = authorization_url(
            &Endpoints::google(),
            "1-a.apps.googleusercontent.com",
            "http://127.0.0.1:1",
            "s",
            "c",
            Some("someone@example.com"),
        );
        assert!(with.contains("login_hint=someone%40example.com"));
    }

    #[test]
    fn a_callback_with_the_right_state_and_a_code_is_accepted() {
        assert_eq!(
            parse_callback("/?state=abc&code=4%2F0Ab_cd&scope=x", "abc"),
            Callback::Code("4/0Ab_cd".into())
        );
        // Order does not matter, and extra parameters are ignored.
        assert_eq!(
            parse_callback("/?iss=https%3A%2F%2Faccounts.google.com&code=xyz&state=abc", "abc"),
            Callback::Code("xyz".into())
        );
    }

    #[test]
    fn a_callback_with_the_wrong_state_is_rejected_however_good_its_code() {
        assert_eq!(parse_callback("/?state=other&code=real", "abc"), Callback::WrongState);
        assert_eq!(parse_callback("/?code=real", "abc"), Callback::WrongState);
        assert_eq!(parse_callback("/?state=&code=real", "abc"), Callback::WrongState);
        assert_eq!(parse_callback("/?state=ab&code=real", "abc"), Callback::WrongState);
        assert_eq!(parse_callback("/?state=abcd&code=real", "abc"), Callback::WrongState);
    }

    #[test]
    fn a_refusal_only_counts_when_it_carries_this_sign_ins_state() {
        assert_eq!(
            parse_callback("/?error=access_denied&state=abc", "abc"),
            Callback::Refused(GoogleError::AccessDenied)
        );
        // Without the state, any local program could cancel the sign-in.
        assert_eq!(parse_callback("/?error=access_denied", "abc"), Callback::WrongState);
        assert_eq!(parse_callback("/?error=access_denied&state=zzz", "abc"), Callback::WrongState);
    }

    #[test]
    fn googles_other_refusals_are_named_or_passed_on_safely() {
        assert_eq!(
            parse_callback("/?error=client_user_mismatch&state=s", "s"),
            Callback::Refused(GoogleError::WrongAccount)
        );
        let Callback::Refused(GoogleError::Blocked { reason }) =
            parse_callback("/?error=org_internal%3Cscript%3E%0A&state=s", "s")
        else {
            panic!("expected a refusal")
        };
        assert_eq!(reason, "org_internal<script>", "control characters are dropped");
    }

    #[test]
    fn a_duplicated_parameter_cannot_replace_the_first_one() {
        assert_eq!(
            parse_callback("/?state=abc&code=first&code=second&state=zzz", "abc"),
            Callback::Code("first".into())
        );
    }

    #[test]
    fn requests_that_are_not_googles_redirect_are_not_ours() {
        for target in ["/favicon.ico", "/", "/?", "/robots.txt?state=abc&code=x", "/x", "/?foo=1"] {
            assert_eq!(parse_callback(target, "abc"), Callback::NotOurs, "{target}");
        }
    }

    #[test]
    fn a_right_state_with_an_empty_code_is_not_a_sign_in() {
        assert_eq!(parse_callback("/?state=abc&code=", "abc"), Callback::WrongState);
        assert_eq!(parse_callback("/?state=abc", "abc"), Callback::WrongState);
    }

    #[test]
    fn a_client_id_is_recognised_by_its_shape() {
        assert_eq!(
            check_client_id(
                "482913057746-k3f0q9d2m7v1x8b5c6n4t2r9h0s7a1e3.apps.googleusercontent.com"
            ),
            Ok(())
        );
        assert_eq!(check_client_id("  1-a.apps.googleusercontent.com\n"), Ok(()));
        assert_eq!(check_client_id(""), Err(ClientIdProblem::Empty));
        assert_eq!(check_client_id("   "), Err(ClientIdProblem::Empty));
        assert_eq!(
            check_client_id("GOCSPX-example-only-not-real"),
            Err(ClientIdProblem::LooksLikeSecret)
        );
        assert_eq!(check_client_id("482913057746-k3f0"), Err(ClientIdProblem::MissingSuffix));
        assert_eq!(
            check_client_id("482913057746-k3f0.apps.googleusercontent.com.evil.example"),
            Err(ClientIdProblem::MissingSuffix)
        );
        assert_eq!(
            check_client_id("1-a.apps.googleusercontent.com 2-b.apps.googleusercontent.com"),
            Err(ClientIdProblem::HasWhitespace)
        );
        assert_eq!(check_client_id(".apps.googleusercontent.com"), Err(ClientIdProblem::Malformed));
        assert_eq!(
            check_client_id("https://x/.apps.googleusercontent.com"),
            Err(ClientIdProblem::Malformed)
        );
    }

    #[test]
    fn the_secret_pasted_as_an_id_is_told_where_it_belongs() {
        let message = ClientIdProblem::LooksLikeSecret.message();
        assert!(message.contains("box below"), "{message}");
        assert!(message.contains(".apps.googleusercontent.com"), "{message}");
    }

    #[test]
    fn a_client_secret_is_checked_only_for_the_mistakes_worth_catching() {
        assert!(check_client_secret("GOCSPX-example-only-not-real").is_ok());
        // Secrets older than the GOCSPX- prefix still work and must not be refused.
        assert!(check_client_secret("aBcD3fGh1jKlMn0pQrStUvWx").is_ok());
        assert!(check_client_secret("").is_err());
        assert!(check_client_secret("1-a.apps.googleusercontent.com")
            .unwrap_err()
            .contains("client ID"));
        assert!(check_client_secret("GOCSPX-abc def").is_err());
    }

    #[test]
    fn googles_json_for_a_desktop_client_is_imported() {
        let json = r#"{"installed":{"client_id":"482913057746-k3f0.apps.googleusercontent.com",
            "project_id":"superbackup","auth_uri":"https://accounts.google.com/o/oauth2/auth",
            "token_uri":"https://oauth2.googleapis.com/token",
            "client_secret":"GOCSPX-example-only-not-real","redirect_uris":["http://localhost"]}}"#;
        let imported = ImportedClient::parse(json).expect("a desktop client");
        assert_eq!(imported.client_id, "482913057746-k3f0.apps.googleusercontent.com");
        assert_eq!(imported.client_secret.expose_str(), Some("GOCSPX-example-only-not-real"));
        // And the secret does not print itself.
        assert!(!format!("{imported:?}").contains("GOCSPX"));
    }

    #[test]
    fn a_web_client_file_is_refused_with_the_desktop_app_explanation() {
        let json = r#"{"web":{"client_id":"1-a.apps.googleusercontent.com","client_secret":"x"}}"#;
        let error = ImportedClient::parse(json).expect_err("a web client is the wrong type");
        assert!(error.contains("Web application") && error.contains("Desktop app"), "{error}");
    }

    #[test]
    fn files_that_are_not_googles_are_refused_without_a_panic() {
        for input in ["", "not json", "[]", "{}", "{\"installed\":{}}", "{\"installed\":5}"] {
            assert!(ImportedClient::parse(input).is_err(), "{input:?} was accepted");
        }
        let no_secret = r#"{"installed":{"client_id":"1-a.apps.googleusercontent.com"}}"#;
        assert!(ImportedClient::parse(no_secret).unwrap_err().contains("no client secret"));
        // A byte-order mark, which Windows editors add, is not a reason to fail.
        let bom = "\u{feff}{\"installed\":{\"client_id\":\"1-a.apps.googleusercontent.com\",\"client_secret\":\"s\"}}";
        assert!(ImportedClient::parse(bom).is_ok());
    }

    #[test]
    fn the_same_error_name_means_different_things_on_the_two_token_calls() {
        let body =
            serde_json::json!({"error": "invalid_grant", "error_description": "Bad Request"});
        assert!(matches!(
            token_error(TokenCall::Exchange, 400, &body),
            GoogleError::CodeRejected { .. }
        ));
        assert!(matches!(
            token_error(TokenCall::Refresh, 400, &body),
            GoogleError::SignInExpired { .. }
        ));
    }

    #[test]
    fn token_endpoint_refusals_are_classified() {
        let error = |name: &str, description: &str| {
            token_error(
                TokenCall::Exchange,
                400,
                &serde_json::json!({"error": name, "error_description": description}),
            )
        };
        assert!(matches!(
            error("invalid_client", "Unauthorized"),
            GoogleError::InvalidClient { .. }
        ));
        assert!(matches!(error("unauthorized_client", ""), GoogleError::InvalidClient { .. }));
        assert!(matches!(error("deleted_client", ""), GoogleError::InvalidClient { .. }));
        assert!(matches!(
            error("invalid_request", "client_secret is missing."),
            GoogleError::InvalidClient { .. }
        ));
        assert_eq!(error("redirect_uri_mismatch", "Bad Request"), GoogleError::WrongClientType);
        assert_eq!(error("client_user_mismatch", ""), GoogleError::WrongAccount);
        assert!(matches!(error("org_internal", ""), GoogleError::Blocked { .. }));
        assert!(matches!(error("something_new", "words"), GoogleError::Unexpected { .. }));
        assert!(matches!(
            token_error(TokenCall::Exchange, 502, &serde_json::Value::Null),
            GoogleError::Unexpected { status: Some(502), .. }
        ));
    }

    #[test]
    fn the_browser_page_is_self_contained_and_escapes_what_it_is_given() {
        let html = page("A <title>", "Signed in as a&b@example.com \"x\"", true);
        assert!(html.contains("A &lt;title&gt;"));
        assert!(html.contains("a&amp;b@example.com &quot;x&quot;"));
        for forbidden in ["<script", "http://", "https://", "src=", "@import", "url("] {
            assert!(!html.contains(forbidden), "the page must fetch nothing: found {forbidden}");
        }
    }
}
