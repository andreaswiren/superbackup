//! The link to the daemon.
//!
//! The window is a client like any other: it opens one `ipc::Client`, keeps a
//! subscription open for events, progress and status, and issues requests for
//! everything else. A background thread owns the runtime; the UI thread never
//! blocks on I/O and never awaits.
//!
//! The transport is behind a trait with two implementations:
//!
//! * [`IpcDaemon`] — a real connection to a running instance.
//! * [`MockDaemon`] — `ipc::testing::MockHandler` dispatched in-process, which
//!   is how every screen is developed and smoke-tested without a daemon.
//!
//! # Repaints
//!
//! egui is immediate mode and repaints on demand (L14). This module is the only
//! thing that wakes the UI when nothing local changed: the worker calls
//! `Context::request_repaint()` after it posts a message, and at no other time.
//! An idle window with no running job therefore reaches zero frames per second.
//!
//! # The second subscription
//!
//! The daemon holds a connection open to every container engine it can find
//! for as long as anybody is subscribed to the `containers` topic, and for no
//! longer. So that topic is not part of the subscription above: it is a
//! second one, opened by [`Bridge::watch_engines`] while a screen that shows
//! containers is in front of somebody and dropped the moment it is not. What
//! arrives on it reaches the interface as [`Incoming::EnginesChanged`] and as
//! nothing else — it is never an activity-log line.
//!
//! # Requests that take longer than the others
//!
//! Stopping a container can take most of two minutes: the daemon allows the
//! engine a hundred seconds. The connection's own timeout would report "the
//! daemon did not answer" about a stop that then succeeds, so [`wait_for`]
//! gives those requests longer, and [`IpcDaemon`] sends each of them on a
//! connection of its own that waits that long.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]
use std::future::Future;
use std::pin::Pin;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use superbackup_core::error::{Error, ErrorCode};
use superbackup_core::ipc::protocol::{
    ContainerVerb, ErrorPayload, Reply, Request, RequestContext, StreamItem, Topic,
};

type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// What a reply is for. The app routes on this rather than on the reply's
/// shape, because several commands answer with the same payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    Status,
    Version,
    Service,
    Jobs,
    Destinations,
    Providers,
    Settings,
    History,
    Doctor,
    Unlock,
    Lock,
    Pause,
    /// A destination probe, keyed by the destination it belongs to.
    TestDestination(uuid::Uuid),
    TestProvider(uuid::Uuid),
    /// A bucket list was requested for the destination editor's picker, keyed
    /// by the provider it was asked of. Distinct from [`Intent::TestProvider`]
    /// so that listing buckets while editing a destination does not raise the
    /// "provider tested" toast or overwrite the editor's own test result.
    ListBuckets(uuid::Uuid),
    /// The objects under one destination's prefix, keyed by the provider.
    ListObjects(uuid::Uuid),
    CreateRepository(uuid::Uuid),
    /// One file being restored to a cache so it can be opened and read.
    PreviewFile(String),
    /// A machine rename, carrying the new label so the toast can name it.
    RenameMachine(String),
    /// A newly added repository destination, which is offered a repository
    /// once the daemon has answered with the id it assigned.
    CreateDestination(String),
    /// A job creation whose "run it now" was ticked in the wizard.
    ///
    /// Separate from [`Intent::SaveJob`] because the run can only be issued
    /// once the create has been *answered*: the daemon assigns the job's id
    /// itself — deliberately, so a client cannot overwrite a job by guessing
    /// one — so the wizard's draft id names nothing that exists.
    SaveJobAndRun(String),
    /// A git scan. One at a time — the screen disables its own button while
    /// one is in flight, so a second reply can only be a stale one.
    /// A rehearsal of clearing one destination's repository: it deletes
    /// nothing and comes back with what is there, which is what the
    /// confirmation is then built from.
    ClearPreview(uuid::Uuid),
    /// The clearing itself.
    ClearRepository(uuid::Uuid),
    /// One of a repository's own documents, for the reading panel.
    /// Space used at one destination, for the providers page.
    DestinationStats(uuid::Uuid),
    /// The credential list.
    Credentials,
    /// A key marked for backup or sharing.
    CredentialRole,
    /// A seal or unseal of the shared key bundle.
    KeyBundle,
    /// A folder being turned into a repository. Carries the dialog's state so
    /// the reply can go on to create it on a host, if that was asked for.
    GitInit(Box<crate::gui::modals::GitInitState>),
    /// A repository being created on a host, after a successful init.
    GitCreateRemote,
    /// Which forge clients this machine has, asked before the publish dialog.
    GitClients,
    /// Whether a newer superbackup exists.
    UpdateCheck,
    /// Replace this executable with a newer one.
    UpdateInstall,
    /// Which agent is running and what it holds.
    AgentStatus,
    /// A key being loaded into the agent.
    AgentAdd,
    AgentRemove,
    /// Installing the GitHub CLI from the dialog that needed it.
    InstallGh,
    /// A key pair being made. Carries whether to open it once it exists.
    GenerateKey(bool),
    GitDocument,
    GitInventory,
    /// A pull, commit, push or trust. The path is not carried: the screen
    /// already knows which repository it asked about, and the reply carries it
    /// back anyway.
    GitAction,
    Snapshots(uuid::Uuid),
    /// The same listing, but for one job's own page rather than the
    /// restore browser. A separate intent so a reply cannot land in the
    /// wrong screen's cache.
    JobSnapshots(uuid::Uuid),
    Browse(uuid::Uuid, String),
    Restore,
    /// A job run was requested; the name is carried so the toast can say which.
    RunJob(String),
    /// A rehearsal was requested. Distinct from [`Intent::RunJob`] so the
    /// window can open the preview screen on the run id it comes back with,
    /// and so no toast ever says "backing up" about a run that writes nothing.
    PreviewJob(uuid::Uuid, String),
    /// The kopia binary was interrogated: where it is, and what it printed.
    KopiaProbe,
    /// A repository encryption key was checked against its repository.
    CheckKey(uuid::Uuid),
    /// The encryption keys were exported. The reply carries secret material
    /// and is never stored in `Data`; only the export modal sees it.
    ExportKeys,
    StopRun,
    SaveJob(String),
    DeleteJob(String),
    SaveDestination(String),
    DeleteDestination(String),
    SaveProvider(String),
    DeleteProvider(String),
    /// A Google sign-in being started, asked after, or cancelled. One intent
    /// for all three: they answer with the same reply, and the reply carries
    /// the session it is about.
    GoogleSignIn,
    /// This machine's folder being found or made in a Google account's Drive.
    GoogleFolder(uuid::Uuid),
    /// "Does this Google sign-in still work?", asked of one account.
    GoogleAccountTest(uuid::Uuid),
    SecretRefs,
    /// Which Docker engines there are, and which of them answer.
    Engines,
    /// One listing of one engine. The reply says which by its own shape; the
    /// kind is carried for the case where there is no reply.
    EngineList(EngineListKind),
    /// How much room an engine's volumes, images and containers take.
    EngineSizes,
    /// The WSL distributions.
    Wsl,
    /// One container in detail, by id.
    ContainerInspect(String),
    /// The end of one container's log, by id.
    ContainerLogs(String),
    /// A start, stop or restart of one container, by id.
    ContainerAction(String, ContainerVerb),
    /// The command that is a shell inside one container, by id.
    ContainerTerminal(String),
    /// The command that is a shell in one distribution, by name.
    WslTerminal(String),
    /// What a containers or WSL backup would do, asked for the source a
    /// sheet or the job editor is showing. The number tells an answer from
    /// one to a question that has since been replaced.
    BackupPlan(u64),
    /// A containers or WSL job being made from its sheet; whether a run
    /// follows it.
    /// One destination's answer for a Snapshots page of Containers or WSL.
    /// `generation` is the read it belongs to.
    BackupSnapshots {
        generation: u64,
        destination: uuid::Uuid,
    },
    CreateBackupJob {
        name: String,
        run: bool,
    },
    /// What restoring a containers or WSL backup would do, asked for the
    /// choices its page is showing. The number tells an answer from one to
    /// a question that has since been replaced.
    RestorePlan(u64),
    /// A containers or WSL restore being started from its page.
    StartRestore,
    /// Anything whose reply the interface does not need to route.
    Fire,
}

/// The four listings an engine has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EngineListKind {
    Containers,
    Volumes,
    Images,
    Networks,
}

impl EngineListKind {
    pub const ALL: [EngineListKind; 4] = [
        EngineListKind::Containers,
        EngineListKind::Volumes,
        EngineListKind::Images,
        EngineListKind::Networks,
    ];

    pub fn index(self) -> usize {
        match self {
            EngineListKind::Containers => 0,
            EngineListKind::Volumes => 1,
            EngineListKind::Images => 2,
            EngineListKind::Networks => 3,
        }
    }
}

/// How long a start, stop or restart is waited for.
///
/// The daemon gives the engine a hundred seconds, and a stop with a long
/// grace period really does take most of that. The same floor the command
/// line uses (`cli/commands/containers.rs`).
pub const LIFECYCLE_WAIT: Duration = Duration::from_secs(110);

/// How long a log tail is waited for. The same floor the command line uses.
pub const LOG_WAIT: Duration = Duration::from_secs(60);

/// How long a containers or WSL restore plan, and the start of a restore,
/// are waited for. Both fetch the backup's description from its
/// repository first, and a repository can be on the other side of a slow
/// line. The same floor the command line uses
/// (`cli/commands/container_restore.rs`).
pub const RESTORE_WAIT: Duration = Duration::from_secs(180);

/// How long to wait for the answer to `request`, when `usual` is what every
/// other request is given. Never shorter than `usual`.
pub fn wait_for(request: &Request, usual: Duration) -> Duration {
    match request {
        Request::ContainersStart { .. }
        | Request::ContainersStop { .. }
        | Request::ContainersRestart { .. } => usual.max(LIFECYCLE_WAIT),
        Request::ContainersLogs { .. } => usual.max(LOG_WAIT),
        Request::ContainersRestorePlan { .. }
        | Request::ContainersRestore { .. }
        | Request::WslRestorePlan { .. }
        | Request::WslRestore { .. } => usual.max(RESTORE_WAIT),
        _ => usual,
    }
}

/// One message from the worker to the UI thread.
#[derive(Debug)]
pub enum Incoming {
    /// Boxed because [`Reply`] is by far the largest thing that crosses this
    /// channel, and an unboxed variant would make every `Link` and `Failed`
    /// message pay for it.
    Reply(Intent, Box<Reply>),
    /// A refusal, and the request that was refused.
    ///
    /// The request travels back because one refusal is worth retrying rather
    /// than reporting: a change made while the vault is open but unconfirmed
    /// is answered `NeedsConfirmation`, and the honest response to that is to
    /// ask for the passphrase and then do what the user asked. Without the
    /// request there is nothing to do afterwards but tell them to try again,
    /// which is a worse version of the same interaction.
    Failed(Intent, ErrorPayload, Box<Request>),
    Stream(Box<StreamItem>),
    /// A container engine's listing is no longer what it was: the reaction is
    /// to ask again. `Some` is the engine's address; `None` means announcements
    /// were dropped on the way, so any engine may have changed.
    ///
    /// Only ever produced by the subscription [`Bridge::watch_engines`] opens.
    /// It is not an [`Incoming::Stream`] item on purpose: nothing that keeps
    /// an activity list may ever be handed one.
    EnginesChanged(Option<String>),
    /// The link came up or went down. Drives the `DaemonUnreachable` banner.
    Link {
        up: bool,
        detail: Option<String>,
    },
}

struct Call {
    intent: Intent,
    request: Request,
}

/// What the UI thread asks of the worker.
enum Ask {
    Call(Box<Call>),
    /// Open or drop the `containers` subscription.
    Watch(bool),
}

/// The transport the worker drives.
pub trait Daemon: Send + Sync + 'static {
    fn call(self: Arc<Self>, request: Request) -> BoxFuture<superbackup_core::Result<Reply>>;

    /// Forward stream items into `sink` until the subscription ends.
    fn stream(
        self: Arc<Self>,
        topics: Vec<Topic>,
        sink: tokio::sync::mpsc::UnboundedSender<StreamItem>,
    ) -> BoxFuture<superbackup_core::Result<()>>;

    /// The kopia version and build identity, when the transport knows it
    /// without asking. Used only for the status strip's first paint.
    fn describe(&self) -> Option<String> {
        None
    }
}

// ---------------------------------------------------------------------------
// The bridge
// ---------------------------------------------------------------------------

/// The UI thread's handle on the worker.
pub struct Bridge {
    to_worker: Sender<Ask>,
    from_worker: Receiver<Incoming>,
    /// Whether the `containers` subscription has been asked for.
    watching: bool,
    /// Set once the first request succeeds or fails, so the interface can tell
    /// "not asked yet" from "asked and the daemon is not there".
    pub link_up: bool,
}

impl Bridge {
    /// Start a worker for `daemon`, subscribed to every topic.
    pub fn spawn(daemon: Arc<dyn Daemon>, ctx: egui::Context) -> Bridge {
        let (to_worker, calls) = std::sync::mpsc::channel::<Ask>();
        let (results, from_worker) = std::sync::mpsc::channel::<Incoming>();

        std::thread::Builder::new()
            .name("superbackup-gui-ipc".into())
            .spawn(move || worker(daemon, calls, results, ctx))
            .ok();

        Bridge { to_worker, from_worker, watching: false, link_up: false }
    }

    /// Hold the `containers` subscription open, or let it go.
    ///
    /// While it is open the daemon keeps a connection to every engine it can
    /// find, so this is `true` only while a screen that shows containers is
    /// in front of somebody. Saying the same thing twice costs nothing.
    pub fn watch_engines(&mut self, watch: bool) {
        if self.watching != watch {
            self.watching = watch;
            let _ = self.to_worker.send(Ask::Watch(watch));
        }
    }

    /// Whether the `containers` subscription has been asked for.
    pub fn watching_engines(&self) -> bool {
        self.watching
    }

    /// Ask the daemon for something. Dropping the worker is not an error the
    /// interface reports twice — the link banner already says so.
    pub fn send(&self, intent: Intent, request: Request) {
        let _ = self.to_worker.send(Ask::Call(Box::new(Call { intent, request })));
    }

    /// Everything that arrived since the last frame.
    pub fn drain(&mut self) -> Vec<Incoming> {
        let mut out = Vec::new();
        loop {
            match self.from_worker.try_recv() {
                Ok(msg) => {
                    if let Incoming::Link { up, .. } = &msg {
                        self.link_up = *up;
                    }
                    out.push(msg);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.link_up = false;
                    break;
                }
            }
        }
        out
    }
}

fn worker(
    daemon: Arc<dyn Daemon>,
    calls: Receiver<Ask>,
    results: Sender<Incoming>,
    ctx: egui::Context,
) {
    let runtime =
        match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
            Ok(rt) => rt,
            Err(e) => {
                let _ = results.send(Incoming::Link { up: false, detail: Some(e.to_string()) });
                ctx.request_repaint();
                return;
            }
        };

    // The subscription: one task forwarding into an unbounded channel, drained
    // below alongside the request results.
    let (stream_tx, mut stream_rx) = tokio::sync::mpsc::unbounded_channel::<StreamItem>();
    {
        let daemon = daemon.clone();
        let results = results.clone();
        let ctx = ctx.clone();
        runtime.spawn(async move {
            if let Err(e) = daemon.stream(Topic::all(), stream_tx).await {
                let _ = results.send(Incoming::Link { up: false, detail: Some(e.to_string()) });
                ctx.request_repaint();
            }
        });
    }

    // The second subscription, held only while it is asked for. Aborting the
    // task drops the subscription, which is what tells the daemon to let go
    // of the engines.
    let (watch_tx, mut watch_rx) = tokio::sync::mpsc::unbounded_channel::<StreamItem>();
    let mut watch: Option<tokio::task::JoinHandle<()>> = None;

    let (reply_tx, mut reply_rx) =
        tokio::sync::mpsc::unbounded_channel::<(Intent, superbackup_core::Result<Reply>, Request)>(
        );

    loop {
        // Block briefly on the UI thread's queue so this thread is asleep
        // whenever nothing is happening.
        match calls.recv_timeout(Duration::from_millis(25)) {
            Ok(Ask::Watch(wanted)) => {
                if let Some(task) = watch.take() {
                    task.abort();
                }
                if wanted {
                    let daemon = daemon.clone();
                    let sink = watch_tx.clone();
                    watch = Some(runtime.spawn(async move {
                        // A failure here is not reported: the link banner is
                        // the other subscription's to raise, and the lists
                        // fall back on asking again by the clock.
                        let _ = daemon.stream(vec![Topic::Containers], sink).await;
                    }));
                }
            }
            Ok(Ask::Call(call)) => {
                let daemon = daemon.clone();
                let reply_tx = reply_tx.clone();
                runtime.spawn(async move {
                    // Kept for the failure path only. A `Request` is small —
                    // the one large payload it carries is already boxed — and
                    // this is once per request, not once per frame.
                    let sent = call.request.clone();
                    let outcome = daemon.call(call.request).await;
                    let _ = reply_tx.send((call.intent, outcome, sent));
                });
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }

        let mut woke = false;
        while let Ok((intent, outcome, sent)) = reply_rx.try_recv() {
            woke = true;
            match outcome {
                Ok(reply) => {
                    if !matches!(intent, Intent::Fire) {
                        let _ = results.send(Incoming::Link { up: true, detail: None });
                    }
                    let _ = results.send(Incoming::Reply(intent, Box::new(reply)));
                }
                Err(e) => {
                    let payload = ErrorPayload::from_error(&e);
                    if matches!(payload.code, ErrorCode::DaemonUnreachable | ErrorCode::Ipc) {
                        let _ = results.send(Incoming::Link {
                            up: false,
                            detail: Some(payload.message.clone()),
                        });
                    }
                    let _ = results.send(Incoming::Failed(intent, payload, Box::new(sent)));
                }
            }
        }
        while let Ok(item) = stream_rx.try_recv() {
            woke = true;
            let _ = results.send(Incoming::Stream(Box::new(item)));
        }
        while let Ok(item) = watch_rx.try_recv() {
            // Only the two things this subscription exists for are passed
            // on, and neither as a stream item: an announcement, and the
            // news that announcements were lost.
            let changed = match &item {
                StreamItem::Lagged { .. } => Some(None),
                other => other.changed_engine().map(|engine| Some(engine.to_string())),
            };
            if let Some(engine) = changed {
                woke = true;
                let _ = results.send(Incoming::EnginesChanged(engine));
            }
        }
        if woke {
            // The only place the interface is woken from outside itself.
            ctx.request_repaint();
        }
    }
}

// ---------------------------------------------------------------------------
// The real transport
// ---------------------------------------------------------------------------

/// A connection to a running instance over the platform's local socket.
pub struct IpcDaemon {
    endpoint: String,
    timeout: Duration,
    client: tokio::sync::Mutex<Option<superbackup_core::ipc::Client>>,
}

impl IpcDaemon {
    pub fn new(endpoint: impl Into<String>, timeout: Duration) -> IpcDaemon {
        IpcDaemon { endpoint: endpoint.into(), timeout, client: tokio::sync::Mutex::new(None) }
    }

    async fn connected(&self) -> superbackup_core::Result<superbackup_core::ipc::Client> {
        let mut guard = self.client.lock().await;
        if let Some(client) = guard.as_ref() {
            return Ok(client.clone());
        }
        let client =
            superbackup_core::ipc::Client::connect_with(&self.endpoint, self.timeout).await?;
        *guard = Some(client.clone());
        Ok(client)
    }

    async fn drop_connection(&self) {
        *self.client.lock().await = None;
    }
}

impl Daemon for IpcDaemon {
    fn call(self: Arc<Self>, request: Request) -> BoxFuture<superbackup_core::Result<Reply>> {
        Box::pin(async move {
            // A request that may take longer than this connection waits goes
            // on a connection of its own that waits long enough, and that
            // connection is closed when the answer is in. The timeout belongs
            // to the connection, so this is the only way to lengthen one
            // request's without lengthening every other's.
            let wait = wait_for(&request, self.timeout);
            if wait > self.timeout {
                let client =
                    superbackup_core::ipc::Client::connect_with(&self.endpoint, wait).await?;
                return client.request(request).await;
            }
            let client = self.connected().await?;
            match client.request(request).await {
                Ok(reply) => Ok(reply),
                Err(e) => {
                    // A dead pipe must not be reused; the next call reconnects.
                    if matches!(e.code(), ErrorCode::Ipc | ErrorCode::DaemonUnreachable) {
                        self.drop_connection().await;
                    }
                    Err(e)
                }
            }
        })
    }

    fn stream(
        self: Arc<Self>,
        topics: Vec<Topic>,
        sink: tokio::sync::mpsc::UnboundedSender<StreamItem>,
    ) -> BoxFuture<superbackup_core::Result<()>> {
        Box::pin(async move {
            loop {
                let client = match self.connected().await {
                    Ok(c) => c,
                    Err(e) => {
                        // Retry rather than giving up: a daemon that is being
                        // restarted should reconnect on its own.
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        if sink.is_closed() {
                            return Err(e);
                        }
                        continue;
                    }
                };
                match client.subscribe(topics.clone()).await {
                    Ok(mut subscription) => {
                        while let Some(item) = subscription.next().await {
                            if sink.send(item).is_err() {
                                return Ok(());
                            }
                        }
                    }
                    Err(_) => {
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    }
                }
                self.drop_connection().await;
                if sink.is_closed() {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        })
    }
}

// ---------------------------------------------------------------------------
// The mock transport
// ---------------------------------------------------------------------------

/// `ipc::testing::MockHandler`, dispatched in-process through the same
/// `protocol::dispatch` the daemon uses.
///
/// This is not a stub of the interface's own making: every request travels the
/// real command table and comes back as a real `Reply`, so a screen developed
/// against it behaves the same against a daemon.
pub struct MockDaemon {
    handler: Arc<superbackup_core::ipc::testing::MockHandler>,
}

impl MockDaemon {
    pub fn new(handler: Arc<superbackup_core::ipc::testing::MockHandler>) -> MockDaemon {
        MockDaemon { handler }
    }

    pub fn handler(&self) -> &Arc<superbackup_core::ipc::testing::MockHandler> {
        &self.handler
    }
}

impl Daemon for MockDaemon {
    fn call(self: Arc<Self>, request: Request) -> BoxFuture<superbackup_core::Result<Reply>> {
        Box::pin(async move {
            let ctx = RequestContext::local();
            match request {
                // The transport answers these two itself, exactly as the
                // server does; reaching the dispatcher with them is a bug.
                Request::Schema {} => {
                    Ok(Reply::Schema(superbackup_core::ipc::protocol::SchemaReply {
                        schema: Box::new(superbackup_core::ipc::protocol::schema()),
                    }))
                }
                Request::Subscribe { .. } => Err(Error::Ipc(
                    "subscribe is answered by the transport, not by a request".into(),
                )),
                other => {
                    superbackup_core::ipc::protocol::dispatch(&*self.handler, &ctx, other).await
                }
            }
        })
    }

    fn stream(
        self: Arc<Self>,
        topics: Vec<Topic>,
        sink: tokio::sync::mpsc::UnboundedSender<StreamItem>,
    ) -> BoxFuture<superbackup_core::Result<()>> {
        Box::pin(async move {
            let ctx = RequestContext::local();
            let mut rx = {
                use superbackup_core::ipc::protocol::Handler;
                self.handler.event_stream(&ctx, &topics)?
            };
            loop {
                match rx.recv().await {
                    Ok(item) => {
                        // The mock hands every subscriber everything. The
                        // server does not: it delivers what was asked for,
                        // and a window that asked for `events` must never
                        // be handed a `containers.changed`.
                        if !item.matches(&topics) {
                            continue;
                        }
                        if sink.send(item).is_err() {
                            return Ok(());
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(missed)) => {
                        // Backpressure is a fact to report, not an error to
                        // hide: the interface resynchronises from `status`.
                        if sink.send(StreamItem::Lagged { missed }).is_err() {
                            return Ok(());
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return Ok(()),
                }
            }
        })
    }
}

/// The set of requests the window issues on open, in the order it wants them.
pub fn initial_requests() -> Vec<(Intent, Request)> {
    vec![
        (Intent::Version, Request::Version {}),
        (Intent::Status, Request::Status {}),
        (Intent::Settings, Request::SettingsGet {}),
        (Intent::Jobs, Request::JobList { include_disabled: true }),
        (Intent::Destinations, Request::DestinationList {}),
        (Intent::Providers, Request::ProviderList {}),
        (Intent::Service, Request::ServiceStatus {}),
        (Intent::History, Request::JobHistory { job: None, limit: 200 }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use superbackup_core::ipc::testing::MockHandler;

    fn mock() -> Arc<MockDaemon> {
        Arc::new(MockDaemon::new(Arc::new(MockHandler::new())))
    }

    #[test]
    fn the_mock_answers_every_command_the_window_opens_with() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a current-thread runtime");
        let daemon = mock();
        for (intent, request) in initial_requests() {
            let reply = runtime.block_on(daemon.clone().call(request));
            assert!(reply.is_ok(), "{intent:?} was refused: {:?}", reply.err());
        }
    }

    #[test]
    fn a_failing_daemon_produces_an_error_payload_rather_than_a_panic() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a current-thread runtime");
        let handler = Arc::new(MockHandler::new());
        // The mock maps most armed codes onto `Internal`; what matters here is
        // that a refusal comes back as an error the interface can render,
        // rather than as a panic or a malformed reply.
        handler.fail_with(Some(ErrorCode::DaemonUnreachable));
        let daemon = Arc::new(MockDaemon::new(handler.clone()));
        let outcome = runtime.block_on(daemon.clone().call(Request::Status {}));
        assert!(outcome.is_err(), "the handler was armed to fail");

        handler.fail_with(Some(ErrorCode::Locked));
        let outcome = runtime
            .block_on(daemon.call(Request::JobRun { job: "anything".into(), dry_run: false }));
        assert_eq!(outcome.expect_err("a locked vault refuses").code(), ErrorCode::Locked);
    }

    #[test]
    fn the_bridge_delivers_replies_to_the_ui_thread() {
        let ctx = egui::Context::default();
        let mut bridge = Bridge::spawn(mock(), ctx);
        bridge.send(Intent::Status, Request::Status {});

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut got = false;
        while std::time::Instant::now() < deadline && !got {
            for msg in bridge.drain() {
                if let Incoming::Reply(Intent::Status, reply) = msg {
                    if !matches!(*reply, Reply::Status(_)) {
                        continue;
                    }
                    got = true;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(got, "the status reply never reached the UI thread");
        assert!(bridge.link_up);
    }

    #[test]
    fn published_stream_items_reach_the_ui_thread() {
        let handler = Arc::new(MockHandler::new());
        let daemon = Arc::new(MockDaemon::new(handler.clone()));
        let mut bridge = Bridge::spawn(daemon, egui::Context::default());

        // Give the subscription a moment to attach before publishing.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while handler.subscriber_count() == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        handler.publish(StreamItem::Event {
            event: Box::new(superbackup_core::state::Event::info("job.started", "off we go")),
        });

        let mut got = false;
        while std::time::Instant::now() < deadline && !got {
            for msg in bridge.drain() {
                if let Incoming::Stream(item) = msg {
                    if let StreamItem::Event { event } = *item {
                        assert_eq!(event.kind, "job.started");
                        got = true;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(got, "the published event never arrived");
    }
}
