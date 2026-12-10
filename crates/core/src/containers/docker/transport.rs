//! One HTTP/1.1 exchange with an engine, over whatever it listens on.
//!
//! # One connection per request
//!
//! No pool, no keep-alive. The engine is on this machine and a connection to
//! a pipe costs microseconds; what a pool would buy is nothing, and what it
//! would cost is real: the long-lived requests here (an event subscription, a
//! 40 GB volume archive, a log being followed) each own their connection for
//! minutes, and a half-read stream that is dropped must not leave bytes in a
//! connection somebody else is about to reuse.
//!
//! # Why not `reqwest`, which is already here
//!
//! It dials host names. A named pipe and a Unix socket are not host names,
//! and `reqwest` has no seam for supplying a connection made some other way.
//! `hyper` underneath it does, and is already in the binary.

use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use hyper::body::{Body, Bytes, Frame, Incoming, SizeHint};
use hyper::{Method, Request, Response};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use super::endpoint::Endpoint;
use super::{EngineError, EngineResult};

/// How long to wait for the engine to accept a connection.
///
/// A pipe or socket that exists answers at once. The slack is for a pipe
/// whose every instance is busy, which is retried inside this budget.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// An open connection to an engine.
pub(crate) enum Conn {
    Tcp(tokio::net::TcpStream),
    #[cfg(unix)]
    Unix(tokio::net::UnixStream),
    #[cfg(windows)]
    Pipe(tokio::net::windows::named_pipe::NamedPipeClient),
}

impl AsyncRead for Conn {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Conn::Tcp(s) => Pin::new(s).poll_read(cx, buf),
            #[cfg(unix)]
            Conn::Unix(s) => Pin::new(s).poll_read(cx, buf),
            #[cfg(windows)]
            Conn::Pipe(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Conn {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Conn::Tcp(s) => Pin::new(s).poll_write(cx, buf),
            #[cfg(unix)]
            Conn::Unix(s) => Pin::new(s).poll_write(cx, buf),
            #[cfg(windows)]
            Conn::Pipe(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Conn::Tcp(s) => Pin::new(s).poll_flush(cx),
            #[cfg(unix)]
            Conn::Unix(s) => Pin::new(s).poll_flush(cx),
            #[cfg(windows)]
            Conn::Pipe(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Conn::Tcp(s) => Pin::new(s).poll_shutdown(cx),
            #[cfg(unix)]
            Conn::Unix(s) => Pin::new(s).poll_shutdown(cx),
            #[cfg(windows)]
            Conn::Pipe(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

/// Turn "could not connect" into the thing a person can act on.
///
/// Pure, and takes the error apart by [`std::io::ErrorKind`] instead of by
/// raw OS number, so the mapping is the same sentence on every platform and
/// is tested on whichever one the tests happen to run on.
pub(crate) fn classify_connect_error(endpoint: &Endpoint, e: std::io::Error) -> EngineError {
    use std::io::ErrorKind;
    let address = endpoint.url();
    match e.kind() {
        // No pipe, no socket file, nobody listening on the port: the engine
        // is not started. Not an error worth a stack of detail.
        ErrorKind::NotFound | ErrorKind::ConnectionRefused => {
            EngineError::NotRunning { endpoint: address, detail: e.to_string() }
        }
        ErrorKind::PermissionDenied => EngineError::PermissionDenied {
            endpoint: address,
            hint: permission_hint(endpoint).to_string(),
        },
        _ => EngineError::io(format!("connecting to the Docker engine at {address}"), e),
    }
}

/// What usually fixes a permission error, per kind of address.
fn permission_hint(endpoint: &Endpoint) -> &'static str {
    match endpoint {
        Endpoint::NamedPipe { .. } => {
            "The engine's pipe only admits the user who started it and administrators. If \
             superbackup runs as a Windows service, containers have to be backed up from your \
             own session instead."
        }
        Endpoint::Unix { .. } => {
            "On Linux the engine's socket usually belongs to the docker group: add your user to \
             it (and sign in again), or use rootless Docker."
        }
        Endpoint::Tcp { .. } => "The connection was refused by this machine's own rules.",
    }
}

/// Open a connection.
pub(crate) async fn open(endpoint: &Endpoint) -> EngineResult<Conn> {
    let attempt = async {
        match endpoint {
            Endpoint::Tcp { host, port } => tokio::net::TcpStream::connect((host.as_str(), *port))
                .await
                .map(Conn::Tcp)
                .map_err(|e| classify_connect_error(endpoint, e)),
            Endpoint::Unix { path } => open_unix(endpoint, path).await,
            Endpoint::NamedPipe { path } => open_pipe(endpoint, path).await,
        }
    };
    match tokio::time::timeout(CONNECT_TIMEOUT, attempt).await {
        Ok(result) => result,
        Err(_) => Err(EngineError::Timeout {
            what: format!("connecting to {}", endpoint.url()),
            after: CONNECT_TIMEOUT,
        }),
    }
}

#[cfg(unix)]
async fn open_unix(endpoint: &Endpoint, path: &std::path::Path) -> EngineResult<Conn> {
    tokio::net::UnixStream::connect(path)
        .await
        .map(Conn::Unix)
        .map_err(|e| classify_connect_error(endpoint, e))
}

/// Windows has Unix sockets, but the async runtime here does not open them.
/// Discovery already refuses these addresses; this is the same answer for a
/// caller that built the endpoint by hand.
#[cfg(not(unix))]
async fn open_unix(endpoint: &Endpoint, path: &std::path::Path) -> EngineResult<Conn> {
    Err(EngineError::Unsupported {
        reason: format!(
            "{} is a Unix socket ({}), which this build of superbackup cannot open.",
            endpoint.url(),
            path.display()
        ),
    })
}

#[cfg(windows)]
async fn open_pipe(endpoint: &Endpoint, path: &str) -> EngineResult<Conn> {
    use tokio::net::windows::named_pipe::ClientOptions;

    /// `ERROR_PIPE_BUSY`: the pipe exists and every instance of it is taken.
    ///
    /// Not a failure. A named pipe server creates instances one at a time,
    /// and a client that arrives between one being taken and the next being
    /// created sees this. The engine is running; ask again in a moment. The
    /// overall wait is bounded by the caller's connect timeout.
    const ERROR_PIPE_BUSY: i32 = 231;

    loop {
        match ClientOptions::new().open(path) {
            Ok(client) => return Ok(Conn::Pipe(client)),
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Err(e) => return Err(classify_connect_error(endpoint, e)),
        }
    }
}

#[cfg(not(windows))]
async fn open_pipe(endpoint: &Endpoint, path: &str) -> EngineResult<Conn> {
    Err(EngineError::Unsupported {
        reason: format!(
            "{} is a Windows named pipe ({path}), which does not exist on this system.",
            endpoint.url()
        ),
    })
}

/// The `Host` header for an endpoint.
///
/// HTTP/1.1 requires one and a pipe has no host. Docker's own client sends a
/// placeholder; engines ignore it but some reject a request without it.
fn host_header(endpoint: &Endpoint) -> String {
    match endpoint {
        Endpoint::Tcp { host, port } if host.contains(':') => format!("[{host}]:{port}"),
        Endpoint::Tcp { host, port } => format!("{host}:{port}"),
        _ => "localhost".to_string(),
    }
}

// ---------------------------------------------------------------------------
// Request bodies
// ---------------------------------------------------------------------------

/// Bytes read from a reader per frame when uploading.
const UPLOAD_CHUNK: usize = 64 * 1024;

/// What is sent with a request.
pub(crate) enum ReqBody {
    Empty,
    /// A small document, sent with its length.
    Full(Option<Bytes>),
    /// An archive of unknown length, sent chunked as it is read. Never
    /// buffered: this is how a volume of any size is restored.
    Stream {
        reader: Box<dyn AsyncRead + Send + Unpin>,
        done: bool,
    },
}

impl ReqBody {
    pub(crate) fn json(value: &serde_json::Value) -> ReqBody {
        ReqBody::Full(Some(Bytes::from(value.to_string().into_bytes())))
    }

    pub(crate) fn bytes(data: Vec<u8>) -> ReqBody {
        ReqBody::Full(Some(Bytes::from(data)))
    }

    pub(crate) fn stream(reader: impl AsyncRead + Send + Unpin + 'static) -> ReqBody {
        ReqBody::Stream { reader: Box::new(reader), done: false }
    }
}

impl Body for ReqBody {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, std::io::Error>>> {
        match self.get_mut() {
            ReqBody::Empty => Poll::Ready(None),
            ReqBody::Full(data) => Poll::Ready(data.take().map(|d| Ok(Frame::data(d)))),
            ReqBody::Stream { done: true, .. } => Poll::Ready(None),
            ReqBody::Stream { reader, done } => {
                let mut chunk = vec![0u8; UPLOAD_CHUNK];
                let mut buf = ReadBuf::new(&mut chunk);
                match Pin::new(reader).poll_read(cx, &mut buf) {
                    Poll::Pending => Poll::Pending,
                    Poll::Ready(Err(e)) => {
                        *done = true;
                        Poll::Ready(Some(Err(e)))
                    }
                    Poll::Ready(Ok(())) => {
                        let filled = buf.filled().len();
                        if filled == 0 {
                            *done = true;
                            return Poll::Ready(None);
                        }
                        chunk.truncate(filled);
                        Poll::Ready(Some(Ok(Frame::data(Bytes::from(chunk)))))
                    }
                }
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        match self {
            ReqBody::Empty => true,
            ReqBody::Full(data) => data.is_none(),
            ReqBody::Stream { done, .. } => *done,
        }
    }

    fn size_hint(&self) -> SizeHint {
        match self {
            ReqBody::Empty => SizeHint::with_exact(0),
            ReqBody::Full(data) => {
                SizeHint::with_exact(data.as_ref().map(|d| d.len() as u64).unwrap_or(0))
            }
            // Unknown, which is what makes the request chunked.
            ReqBody::Stream { .. } => SizeHint::default(),
        }
    }
}

// ---------------------------------------------------------------------------
// The exchange
// ---------------------------------------------------------------------------

/// Keeps a connection's driver task alive for as long as its response is
/// being read, and stops it when the reader goes away.
///
/// Dropping a half-read archive must close the connection — that is how the
/// engine learns to stop producing it.
pub(crate) struct Driver(tokio::task::JoinHandle<()>);

impl Drop for Driver {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// One request, described.
pub(crate) struct Exchange<'a> {
    pub method: Method,
    /// Path and query, already encoded, starting with `/`.
    pub target: &'a str,
    pub body: ReqBody,
    pub content_type: Option<&'static str>,
    /// How long to wait for the response *headers*. `None` for uploads, whose
    /// headers only arrive once the engine has taken the whole body.
    pub header_timeout: Option<Duration>,
    /// For error messages: "listing containers".
    pub what: &'a str,
}

/// Send one request and return the response head with its unread body.
pub(crate) async fn exchange(
    endpoint: &Endpoint,
    request: Exchange<'_>,
) -> EngineResult<(Response<Incoming>, Driver)> {
    let what = request.what;
    let conn = open(endpoint).await?;
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake::<_, ReqBody>(TokioIo::new(conn))
            .await
            .map_err(|e| EngineError::protocol(what, e.to_string()))?;
    let driver = Driver(tokio::spawn(async move {
        // Errors surface through the request future or the body; this task
        // only moves bytes.
        let _ = connection.await;
    }));

    let mut builder = Request::builder()
        .method(request.method)
        .uri(request.target)
        .header(hyper::header::HOST, host_header(endpoint))
        .header(hyper::header::USER_AGENT, concat!("superbackup/", env!("CARGO_PKG_VERSION")));
    if let Some(content_type) = request.content_type {
        builder = builder.header(hyper::header::CONTENT_TYPE, content_type);
    }
    let http_request =
        builder.body(request.body).map_err(|e| EngineError::protocol(what, e.to_string()))?;

    let sending = sender.send_request(http_request);
    let response = match request.header_timeout {
        Some(limit) => match tokio::time::timeout(limit, sending).await {
            Ok(result) => result,
            Err(_) => {
                return Err(EngineError::Timeout { what: what.to_string(), after: limit });
            }
        },
        None => sending.await,
    };
    let response = response.map_err(|e| describe_hyper_error(what, e))?;
    Ok((response, driver))
}

/// A `hyper` error, as something worth reading.
pub(crate) fn describe_hyper_error(what: &str, e: hyper::Error) -> EngineError {
    use std::error::Error as _;
    // An I/O error underneath is the informative part: the upload's reader
    // failed, or the engine closed the pipe.
    let mut source = e.source();
    while let Some(inner) = source {
        if let Some(io) = inner.downcast_ref::<std::io::Error>() {
            return EngineError::io(
                format!("talking to the Docker engine while {what}"),
                std::io::Error::new(io.kind(), io.to_string()),
            );
        }
        source = inner.source();
    }
    if e.is_incomplete_message() || e.is_canceled() {
        return EngineError::protocol(what, "the engine closed the connection before it finished");
    }
    EngineError::protocol(what, e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error, ErrorKind};
    use std::path::PathBuf;

    fn pipe() -> Endpoint {
        Endpoint::NamedPipe { path: r"\\.\pipe\docker_engine".into() }
    }

    fn socket() -> Endpoint {
        Endpoint::Unix { path: PathBuf::from("/var/run/docker.sock") }
    }

    /// No pipe and no socket file both mean "not started", and so does a
    /// refused TCP connection.
    #[test]
    fn nothing_listening_is_an_engine_that_is_not_running() {
        for (endpoint, kind) in [
            (pipe(), ErrorKind::NotFound),
            (socket(), ErrorKind::NotFound),
            (socket(), ErrorKind::ConnectionRefused),
            (Endpoint::Tcp { host: "127.0.0.1".into(), port: 2375 }, ErrorKind::ConnectionRefused),
        ] {
            let mapped = classify_connect_error(&endpoint, Error::from(kind));
            assert!(mapped.is_not_running(), "{endpoint}: {mapped:?}");
            assert!(mapped.to_string().contains(&endpoint.url()), "{mapped}");
        }
    }

    /// The two permission failures need different advice.
    #[test]
    fn a_permission_error_says_what_usually_fixes_it_on_this_kind_of_address() {
        let on_pipe = classify_connect_error(&pipe(), Error::from(ErrorKind::PermissionDenied));
        assert!(matches!(on_pipe, EngineError::PermissionDenied { .. }));
        assert!(on_pipe.to_string().contains("Windows service"), "{on_pipe}");

        let on_socket = classify_connect_error(&socket(), Error::from(ErrorKind::PermissionDenied));
        assert!(on_socket.to_string().contains("docker group"), "{on_socket}");
    }

    #[test]
    fn any_other_connect_failure_keeps_the_operating_systems_own_words() {
        let mapped = classify_connect_error(&socket(), Error::other("something specific"));
        assert!(matches!(mapped, EngineError::Io { .. }));
        assert!(mapped.to_string().contains("something specific"), "{mapped}");
    }

    /// An address for the other operating system fails with a sentence, on
    /// whichever system this runs on.
    #[tokio::test]
    async fn the_other_platforms_address_is_refused_not_attempted() {
        #[cfg(windows)]
        let foreign = socket();
        #[cfg(not(windows))]
        let foreign = pipe();
        match open(&foreign).await {
            Err(EngineError::Unsupported { reason }) => {
                assert!(reason.contains(&foreign.url()), "{reason}")
            }
            Err(other) => panic!("expected Unsupported, got {other:?}"),
            Ok(_) => panic!("opened an address this platform does not have"),
        }
    }

    /// A port nobody listens on, on this machine: the real path, end to end.
    #[tokio::test]
    async fn a_closed_local_port_reads_as_not_running() {
        // Bind and drop to get a port that was free a moment ago.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);
        let endpoint = Endpoint::Tcp { host: "127.0.0.1".into(), port };
        match open(&endpoint).await {
            Err(e) => assert!(e.is_not_running(), "{e:?}"),
            Ok(_) => panic!("something answered on a port that was just closed"),
        }
    }

    #[test]
    fn a_pipe_gets_a_placeholder_host_and_tcp_gets_its_own() {
        assert_eq!(host_header(&pipe()), "localhost");
        assert_eq!(
            host_header(&Endpoint::Tcp { host: "127.0.0.1".into(), port: 2375 }),
            "127.0.0.1:2375"
        );
        assert_eq!(host_header(&Endpoint::Tcp { host: "::1".into(), port: 9 }), "[::1]:9");
    }

    /// The upload body hands on exactly the bytes it read, in order, and
    /// declares no length (which is what makes the request chunked).
    #[tokio::test]
    async fn a_streamed_body_is_the_readers_bytes_and_has_no_declared_length() {
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let mut body = ReqBody::stream(std::io::Cursor::new(data.clone()));
        assert_eq!(body.size_hint().exact(), None);
        assert!(!body.is_end_stream());

        let mut seen = Vec::new();
        while let Some(frame) = std::future::poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await
        {
            let frame = frame.expect("frame");
            let chunk = frame.into_data().unwrap_or_else(|_| panic!("a data frame"));
            assert!(chunk.len() <= UPLOAD_CHUNK);
            seen.extend_from_slice(&chunk);
        }
        assert_eq!(seen, data);
        assert!(body.is_end_stream());
    }

    #[test]
    fn a_small_body_declares_its_length() {
        let body = ReqBody::json(&serde_json::json!({"a": 1}));
        assert_eq!(body.size_hint().exact(), Some(7));
        assert_eq!(ReqBody::Empty.size_hint().exact(), Some(0));
        assert!(ReqBody::Empty.is_end_stream());
    }
}
