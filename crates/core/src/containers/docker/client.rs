//! The requests superbackup makes of an engine, and only those.
//!
//! # What this client can and cannot do to a machine
//!
//! It can start, stop, restart, pause and unpause a container it is given.
//! It can read everything. It can create containers, volumes and images.
//!
//! It can **delete** only what carries a label the caller names — in
//! practice, superbackup's own helper containers and the volumes of a restore
//! that failed half way. There is no `remove(id)` here and no `prune`. A bug
//! upstream of this file can leave a container stopped; it cannot make this
//! file remove somebody's database, because the request to do so does not
//! exist in it.
//!
//! # Versions
//!
//! Every request after the first is pinned to one API version, chosen once
//! in [`Client::connect`]: the lower of what the engine advertises and what
//! this was written against. See [`super::PREFERRED_API`] for why it is never
//! simply "whatever answers".

use std::collections::BTreeMap;
use std::time::Duration;

use hyper::{HeaderMap, Method, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use tokio::io::AsyncRead;

use super::endpoint::Endpoint;
use super::stream::{ByteStream, EventStream, LineSplitter, LogStream, ARCHIVE_IDLE};
use super::transport::{exchange, Exchange, ReqBody};
use super::types::{
    ContainerInspect, ContainerSummary, DiskUsage, EngineInfo, EngineVersion, ImageSummary,
    LoadedImage, Network, Volume, VolumeList,
};
use super::{ApiVersion, EngineError, EngineResult, MINIMUM_API, PREFERRED_API};

/// The label that marks a container as one of superbackup's own.
pub const LABEL_ROLE: &str = "com.superbackup.role";
/// The run a helper belongs to, so a crashed run's helpers can be found.
pub const LABEL_RUN: &str = "com.superbackup.run";
/// [`LABEL_ROLE`]'s value for the container a volume is read through.
pub const ROLE_HELPER: &str = "helper";
/// The label a restore puts on every container, volume and network it
/// makes. Its value is the restore's run id. Nothing is ever removed as
/// "made by a restore" unless the engine says it carries this label with
/// the run id the journal recorded.
pub const LABEL_RESTORE: &str = "com.superbackup.restore";
/// Where a helper has the volume mounted.
pub const HELPER_MOUNT: &str = "/superbackup/volume";
/// The image helpers are created from: nothing but an empty directory.
pub const HELPER_IMAGE: &str = "superbackup/helper:1";

/// An ordinary request: a listing, an inspect, a state change.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// `/system/df` walks every layer and volume, and an engine whose VM has gone
/// to sleep wakes it first. Measured at 2.7 s on a small machine; one engine
/// documents up to two minutes for the wake alone.
const DISK_USAGE_TIMEOUT: Duration = Duration::from_secs(150);
/// Starting can mean waking a VM too.
const START_TIMEOUT: Duration = Duration::from_secs(120);
/// How much longer than the container's own stop timeout to wait for the
/// engine to say it has stopped.
const STOP_GRACE: Duration = Duration::from_secs(30);

/// The largest JSON document read whole. A listing of a few thousand
/// containers is single megabytes; this is a ceiling, not an expectation.
const MAX_DOCUMENT: usize = 64 * 1024 * 1024;
/// How much of an error body is worth reading.
const MAX_ERROR_BODY: usize = 64 * 1024;

/// Whether a request changed anything.
///
/// The engine answers `304` when a container is already in the state asked
/// for. That is success — and it matters which, because a container that was
/// *already* stopped is not one this run stopped, and must not be started
/// again afterwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Changed,
    AlreadySo,
}

/// What to read of a container's log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogOptions {
    /// The last this-many lines. `None` is everything the engine kept.
    pub tail: Option<u32>,
    /// Stay connected and deliver new output as it is written.
    pub follow: bool,
    /// Prefix each line with the engine's RFC 3339 timestamp.
    pub timestamps: bool,
}

impl Default for LogOptions {
    fn default() -> Self {
        LogOptions { tail: Some(200), follow: false, timestamps: false }
    }
}

/// A helper container: the way a volume is read without running anything.
///
/// It is created and never started. The engine will archive a path out of a
/// container that has never run, and with the volume mounted read-only the
/// backup cannot write to it even by mistake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperSpec {
    /// The run this helper belongs to. Letters, digits, `-`, `_`, `.`.
    pub run_id: String,
    /// Any image; it is never run. [`Client::ensure_helper_image`] makes one
    /// that is certain to exist and declares no volumes of its own.
    pub image: String,
    pub volume: String,
    /// `true` to read a volume, `false` to restore into one.
    pub read_only: bool,
    /// Further labels. The role and run labels are always set and cannot be
    /// overridden from here.
    pub labels: BTreeMap<String, String>,
}

/// A connection to one engine, version already agreed.
#[derive(Debug, Clone)]
pub struct Client {
    endpoint: Endpoint,
    api: ApiVersion,
    advertised: ApiVersion,
}

/// One request in the making.
struct Call<'a> {
    method: Method,
    path: String,
    query: Vec<(&'static str, String)>,
    body: ReqBody,
    content_type: Option<&'static str>,
    header_timeout: Option<Duration>,
    idle: Option<Duration>,
    what: &'a str,
}

impl<'a> Call<'a> {
    fn new(method: Method, path: impl Into<String>, what: &'a str) -> Call<'a> {
        Call {
            method,
            path: path.into(),
            query: Vec::new(),
            body: ReqBody::Empty,
            content_type: None,
            header_timeout: Some(REQUEST_TIMEOUT),
            idle: Some(REQUEST_TIMEOUT),
            what,
        }
    }

    fn get(path: impl Into<String>, what: &'a str) -> Call<'a> {
        Call::new(Method::GET, path, what)
    }

    fn post(path: impl Into<String>, what: &'a str) -> Call<'a> {
        Call::new(Method::POST, path, what)
    }

    fn query(mut self, key: &'static str, value: impl Into<String>) -> Self {
        self.query.push((key, value.into()));
        self
    }

    fn json(mut self, value: &Value) -> Self {
        self.body = ReqBody::json(value);
        self.content_type = Some("application/json");
        self
    }

    fn tar(mut self, body: ReqBody) -> Self {
        self.body = body;
        self.content_type = Some("application/x-tar");
        self
    }

    fn timeouts(mut self, header: Option<Duration>, idle: Option<Duration>) -> Self {
        self.header_timeout = header;
        self.idle = idle;
        self
    }

    fn target(&self, version: Option<ApiVersion>) -> String {
        let mut out = String::new();
        if let Some(version) = version {
            out.push_str(&format!("/v{version}"));
        }
        out.push_str(&self.path);
        for (i, (key, value)) in self.query.iter().enumerate() {
            out.push(if i == 0 { '?' } else { '&' });
            out.push_str(key);
            out.push('=');
            out.push_str(&encode(value));
        }
        out
    }
}

/// A response whose status was acceptable.
struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: ByteStream,
}

impl Client {
    /// Find out whether an engine is there and which API it speaks.
    ///
    /// The one call whose failure is usually not a failure:
    /// [`EngineError::is_not_running`] is the ordinary answer on a machine
    /// whose engine is started on demand.
    pub async fn connect(endpoint: Endpoint) -> EngineResult<Client> {
        let ping = Call::get("/_ping", "asking the engine whether it is there");
        let reply = send(&endpoint, None, ping).await?;
        let advertised = match reply.headers.get("api-version").and_then(|v| v.to_str().ok()) {
            Some(text) => text.to_string(),
            // Every Docker since 2017 sends the header. An engine that does
            // not is asked directly.
            None => {
                let call = Call::get("/version", "asking the engine for its version");
                let version: EngineVersion =
                    read_json(send(&endpoint, None, call).await?, "reading the engine's version")
                        .await?;
                version.api_version
            }
        };
        let (api, advertised) = negotiate(&endpoint, &advertised)?;
        Ok(Client { endpoint, api, advertised })
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// The API version requests are pinned to.
    pub fn api_version(&self) -> ApiVersion {
        self.api
    }

    /// The newest API version the engine said it speaks.
    pub fn advertised_api_version(&self) -> ApiVersion {
        self.advertised
    }

    async fn send(&self, call: Call<'_>) -> EngineResult<Reply> {
        send(&self.endpoint, Some(self.api), call).await
    }

    async fn get_json<T: DeserializeOwned>(&self, call: Call<'_>) -> EngineResult<T> {
        let what = call.what;
        read_json(self.send(call).await?, what).await
    }

    // --- the engine ---------------------------------------------------------

    pub async fn version(&self) -> EngineResult<EngineVersion> {
        self.get_json(Call::get("/version", "asking the engine for its version")).await
    }

    pub async fn info(&self) -> EngineResult<EngineInfo> {
        self.get_json(Call::get("/info", "asking the engine about itself")).await
    }

    /// Every size the engine knows. Slow; ask once and keep the answer.
    pub async fn disk_usage(&self) -> EngineResult<DiskUsage> {
        let call = Call::get("/system/df", "measuring what the engine stores")
            .timeouts(Some(DISK_USAGE_TIMEOUT), Some(DISK_USAGE_TIMEOUT));
        self.get_json(call).await
    }

    /// Subscribe to changes to containers, volumes, images and networks.
    ///
    /// Stays open until the returned stream is dropped.
    pub async fn events(&self) -> EngineResult<EventStream> {
        let filters = json!({ "type": ["container", "volume", "image", "network"] });
        // No header timeout: an engine may send nothing at all, headers
        // included, until the first event. No idle timeout either — a quiet
        // engine is the normal case.
        let call = Call::get("/events", "listening for engine events")
            .query("filters", filters.to_string())
            .timeouts(None, None);
        Ok(EventStream::new(self.send(call).await?.body))
    }

    // --- containers ---------------------------------------------------------

    /// List containers. `all` includes the ones that are not running, which
    /// for backup is the only useful answer.
    pub async fn containers(&self, all: bool) -> EngineResult<Vec<ContainerSummary>> {
        let call = Call::get("/containers/json", "listing containers")
            .query("all", if all { "1" } else { "0" });
        self.get_json(call).await
    }

    /// Containers carrying `key=value`, running or not.
    pub async fn containers_labelled(
        &self,
        key: &str,
        value: &str,
    ) -> EngineResult<Vec<ContainerSummary>> {
        let filters = json!({ "label": [format!("{key}={value}")] });
        let call = Call::get("/containers/json", "listing containers")
            .query("all", "1")
            .query("filters", filters.to_string());
        self.get_json(call).await
    }

    /// A container's full description: the document that is backed up.
    pub async fn inspect_container(&self, id: &str) -> EngineResult<ContainerInspect> {
        let what = "reading a container's configuration";
        let raw: Value =
            self.get_json(Call::get(format!("/containers/{}/json", encode(id)), what)).await?;
        ContainerInspect::from_value(raw).map_err(|e| EngineError::protocol(what, e.to_string()))
    }

    pub async fn start(&self, id: &str) -> EngineResult<Outcome> {
        let call = Call::post(format!("/containers/{}/start", encode(id)), "starting a container")
            .timeouts(Some(START_TIMEOUT), Some(REQUEST_TIMEOUT));
        Ok(outcome(self.send(call).await?.status))
    }

    /// Ask a container to stop, giving it `timeout_secs` before the engine
    /// kills it.
    ///
    /// There is no "ask nicely and leave it running if it does not listen":
    /// the engine's stop *is* signal, wait, kill. A caller that must not
    /// kill has to pause instead.
    pub async fn stop(&self, id: &str, timeout_secs: u32) -> EngineResult<Outcome> {
        let wait = Duration::from_secs(u64::from(timeout_secs)) + STOP_GRACE;
        let call = Call::post(format!("/containers/{}/stop", encode(id)), "stopping a container")
            .query("t", timeout_secs.to_string())
            .timeouts(Some(wait), Some(REQUEST_TIMEOUT));
        Ok(outcome(self.send(call).await?.status))
    }

    pub async fn restart(&self, id: &str, timeout_secs: u32) -> EngineResult<()> {
        let wait = Duration::from_secs(u64::from(timeout_secs)) + STOP_GRACE + START_TIMEOUT;
        let call =
            Call::post(format!("/containers/{}/restart", encode(id)), "restarting a container")
                .query("t", timeout_secs.to_string())
                .timeouts(Some(wait), Some(REQUEST_TIMEOUT));
        self.send(call).await.map(|_| ())
    }

    /// Freeze a container's processes. Fails with [`EngineError::Conflict`]
    /// when it is not running or is already paused.
    pub async fn pause(&self, id: &str) -> EngineResult<()> {
        let call = Call::post(format!("/containers/{}/pause", encode(id)), "pausing a container");
        self.send(call).await.map(|_| ())
    }

    /// Thaw a container. One that is not paused is [`Outcome::AlreadySo`]:
    /// the engine calls that a conflict, and for a resume after a backup it
    /// is simply done.
    pub async fn unpause(&self, id: &str) -> EngineResult<Outcome> {
        let call =
            Call::post(format!("/containers/{}/unpause", encode(id)), "resuming a container");
        match self.send(call).await {
            Ok(_) => Ok(Outcome::Changed),
            Err(EngineError::Conflict { .. }) => Ok(Outcome::AlreadySo),
            Err(e) => Err(e),
        }
    }

    /// Read a container's output.
    pub async fn logs(&self, id: &str, options: &LogOptions) -> EngineResult<LogStream> {
        let what = "reading a container's log";
        let idle = if options.follow { None } else { Some(REQUEST_TIMEOUT) };
        let call = Call::get(format!("/containers/{}/logs", encode(id)), what)
            .query("stdout", "1")
            .query("stderr", "1")
            .query("follow", if options.follow { "1" } else { "0" })
            .query("timestamps", if options.timestamps { "1" } else { "0" })
            .query("tail", options.tail.map(|n| n.to_string()).unwrap_or_else(|| "all".into()))
            .timeouts(Some(REQUEST_TIMEOUT), idle);
        let reply = self.send(call).await?;
        // Newer engines say which of the two formats this is. Older ones
        // leave it to the caller to know whether the container has a
        // terminal, so ask.
        let content_type = reply
            .headers
            .get(hyper::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let framed = if content_type.contains("multiplexed-stream") {
            true
        } else if content_type.contains("raw-stream") {
            false
        } else {
            !self.inspect_container(id).await?.details.config.tty
        };
        Ok(LogStream::new(reply.body, framed))
    }

    /// A tar of `path` inside a container, running or not.
    ///
    /// End `path` in `/.` for the *contents* of a directory.
    pub async fn archive_get(&self, id: &str, path: &str) -> EngineResult<ByteStream> {
        let call = Call::get(
            format!("/containers/{}/archive", encode(id)),
            "copying files out of a container",
        )
        .query("path", path)
        .timeouts(Some(DISK_USAGE_TIMEOUT), Some(ARCHIVE_IDLE));
        Ok(self.send(call).await?.body)
    }

    /// Unpack a tar into the directory `path` inside a container.
    ///
    /// The archive is streamed from `tar`, never held in memory.
    pub async fn archive_put(
        &self,
        id: &str,
        path: &str,
        tar: impl AsyncRead + Send + Unpin + 'static,
    ) -> EngineResult<()> {
        let call = Call::new(
            Method::PUT,
            format!("/containers/{}/archive", encode(id)),
            "copying files into a container",
        )
        .query("path", path)
        .tar(ReqBody::stream(tar))
        // The answer only comes once the engine has unpacked everything.
        .timeouts(None, Some(REQUEST_TIMEOUT));
        self.send(call).await.map(|_| ())
    }

    /// Create a container from a create-request document. Returns its id.
    pub async fn create_container(&self, name: Option<&str>, body: &Value) -> EngineResult<String> {
        let what = "creating a container";
        let mut call = Call::post("/containers/create", what).json(body);
        if let Some(name) = name {
            call = call.query("name", name);
        }
        let created: Value = self.get_json(call).await?;
        created
            .get("Id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .ok_or_else(|| {
                EngineError::protocol(what, "the engine did not say which container it made")
            })
    }

    /// Remove a container, **only if it carries `key=value`**.
    ///
    /// The label is read from the engine immediately before, not trusted
    /// from the caller's memory of what it created.
    pub async fn remove_labelled_container(
        &self,
        id: &str,
        key: &str,
        value: &str,
    ) -> EngineResult<()> {
        let inspect = self.inspect_container(id).await?;
        if inspect.details.config.labels.get(key).map(String::as_str) != Some(value) {
            return Err(EngineError::Declined(format!(
                "Superbackup will not remove the container {} because it is not labelled \
                 {key}={value}.",
                inspect.name()
            )));
        }
        let call = Call::new(
            Method::DELETE,
            format!("/containers/{}", encode(&inspect.details.id)),
            "removing a container superbackup made",
        )
        .query("force", "1")
        // Anonymous volumes only: the ones the engine made for this container
        // because its image declared them. A named volume is never removed
        // by this flag.
        .query("v", "1");
        self.send(call).await.map(|_| ())
    }

    /// Remove a container that was there before superbackup came along.
    ///
    /// **Destructive, and only for a restore that was asked to replace this
    /// container.** No force: the container must already be stopped, so a
    /// running one is refused by the engine instead of being killed here.
    /// Its anonymous volumes are left where they are.
    pub async fn remove_existing_container(&self, id: &str) -> EngineResult<()> {
        let call = Call::new(
            Method::DELETE,
            format!("/containers/{}", encode(id)),
            "removing the container being replaced",
        );
        self.send(call).await.map(|_| ())
    }

    /// Attach a container to one more network.
    pub async fn connect_network(
        &self,
        network: &str,
        container: &str,
        endpoint: &Value,
    ) -> EngineResult<()> {
        let call = Call::post(
            format!("/networks/{}/connect", encode(network)),
            "attaching a container to a network",
        )
        .json(&json!({ "Container": container, "EndpointConfig": endpoint }));
        self.send(call).await.map(|_| ())
    }

    // --- helpers ------------------------------------------------------------

    /// Make sure [`HELPER_IMAGE`] exists, building it from nothing if not.
    ///
    /// No registry is involved: the image is one empty directory, imported
    /// from a tar made here. It works offline and it declares no volumes, so
    /// a helper made from it leaves nothing behind.
    pub async fn ensure_helper_image(&self) -> EngineResult<String> {
        let (repo, tag) = HELPER_IMAGE.split_once(':').unwrap_or((HELPER_IMAGE, "latest"));
        let inspect = Call::get(
            format!("/images/{}/json", encode_path(HELPER_IMAGE)),
            "looking for the helper image",
        );
        match self.send(inspect).await {
            Ok(_) => return Ok(HELPER_IMAGE.to_string()),
            Err(EngineError::NotFound { .. }) => {}
            Err(e) => return Err(e),
        }
        let what = "building the helper image";
        let call = Call::post("/images/create", what)
            .query("fromSrc", "-")
            .query("repo", repo)
            .query("tag", tag)
            .tar(ReqBody::bytes(empty_image_tar().map_err(|e| EngineError::io(what, e))?));
        let reply = self.send(call).await?;
        let lines = progress_lines(reply.body.collect(MAX_DOCUMENT).await?, what)?;
        if let Some(message) = first_error(&lines) {
            return Err(EngineError::Failed { what: what.to_string(), message });
        }
        Ok(HELPER_IMAGE.to_string())
    }

    /// Create (never start) a container with one volume mounted. Returns its
    /// id.
    ///
    /// For reading, the volume must already exist: the engine would otherwise
    /// *create* an empty volume of that name, and a mistyped name would back
    /// up nothing and leave a volume behind.
    pub async fn create_helper(&self, spec: &HelperSpec) -> EngineResult<String> {
        let body = helper_body(spec)?;
        if spec.read_only {
            self.inspect_volume(&spec.volume).await?;
        }
        let name = format!(
            "superbackup-helper-{}-{}",
            spec.run_id.chars().take(12).collect::<String>(),
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );
        self.create_container(Some(&name), &body).await
    }

    /// Remove a helper. Refuses anything that is not labelled as one.
    pub async fn remove_helper(&self, id: &str) -> EngineResult<()> {
        self.remove_labelled_container(id, LABEL_ROLE, ROLE_HELPER).await
    }

    /// The contents of the volume a helper has mounted, as a tar.
    pub async fn helper_archive(&self, helper_id: &str) -> EngineResult<ByteStream> {
        self.archive_get(helper_id, &format!("{HELPER_MOUNT}/.")).await
    }

    /// Unpack a tar into the volume a helper has mounted.
    pub async fn helper_restore(
        &self,
        helper_id: &str,
        tar: impl AsyncRead + Send + Unpin + 'static,
    ) -> EngineResult<()> {
        self.archive_put(helper_id, HELPER_MOUNT, tar).await
    }

    // --- images -------------------------------------------------------------

    pub async fn images(&self) -> EngineResult<Vec<ImageSummary>> {
        self.get_json(Call::get("/images/json", "listing images")).await
    }

    /// An image's description. The same lenient shape as a list row, which
    /// is enough to know whether a registry could supply it again.
    pub async fn inspect_image(&self, reference: &str) -> EngineResult<ImageSummary> {
        let call = Call::get(
            format!("/images/{}/json", encode_path(reference)),
            "reading an image's description",
        );
        self.get_json(call).await
    }

    /// The images as one `docker save` archive. Layers shared between them
    /// are in it once.
    pub async fn export_images(&self, references: &[String]) -> EngineResult<ByteStream> {
        let mut call = Call::get("/images/get", "exporting an image")
            .timeouts(Some(DISK_USAGE_TIMEOUT), Some(ARCHIVE_IDLE));
        for reference in references {
            call = call.query("names", reference.as_str());
        }
        Ok(self.send(call).await?.body)
    }

    /// Load a `docker save` archive. Returns what the engine says it loaded,
    /// which is what a restored container must be created from.
    pub async fn load_image(
        &self,
        tar: impl AsyncRead + Send + Unpin + 'static,
    ) -> EngineResult<Vec<LoadedImage>> {
        let what = "loading an image";
        let call = Call::post("/images/load", what)
            .query("quiet", "1")
            .tar(ReqBody::stream(tar))
            .timeouts(None, Some(ARCHIVE_IDLE));
        let reply = self.send(call).await?;
        let lines = progress_lines(reply.body.collect(MAX_DOCUMENT).await?, what)?;
        if let Some(message) = first_error(&lines) {
            return Err(EngineError::Failed { what: what.to_string(), message });
        }
        Ok(lines
            .iter()
            .filter_map(|line| line.get("stream").and_then(Value::as_str))
            .flat_map(str::lines)
            .filter_map(LoadedImage::parse)
            .collect())
    }

    /// Ask the engine to download an image from its registry.
    ///
    /// The engine does the downloading, with no credentials from here: an
    /// image that needs a login is refused by the registry, and the person
    /// pulls it themselves. `reference` is `name:tag` or `name@sha256:…`.
    pub async fn pull_image(&self, reference: &str) -> EngineResult<()> {
        let what = "downloading an image";
        let (name, tag) = split_reference(reference);
        if name.is_empty() || name.starts_with('-') {
            return Err(EngineError::Declined(format!("{reference:?} is not an image reference.")));
        }
        let call = Call::post("/images/create", what)
            .query("fromImage", name)
            .query("tag", tag)
            .timeouts(None, Some(ARCHIVE_IDLE));
        let reply = self.send(call).await?;
        let lines = progress_lines(reply.body.collect(MAX_DOCUMENT).await?, what)?;
        if let Some(message) = first_error(&lines) {
            return Err(EngineError::Failed { what: what.to_string(), message });
        }
        Ok(())
    }

    // --- volumes and networks -------------------------------------------------

    pub async fn volumes(&self) -> EngineResult<Vec<Volume>> {
        let list: VolumeList = self.get_json(Call::get("/volumes", "listing volumes")).await?;
        Ok(list.volumes)
    }

    pub async fn inspect_volume(&self, name: &str) -> EngineResult<Volume> {
        self.get_json(Call::get(format!("/volumes/{}", encode(name)), "reading a volume")).await
    }

    /// Create an empty volume with the default driver.
    pub async fn create_volume(
        &self,
        name: &str,
        labels: &BTreeMap<String, String>,
    ) -> EngineResult<Volume> {
        if !valid_volume_name(name) {
            return Err(EngineError::Declined(format!("{name:?} is not a usable volume name.")));
        }
        let call = Call::post("/volumes/create", "creating a volume")
            .json(&json!({ "Name": name, "Labels": labels }));
        self.get_json(call).await
    }

    /// Remove a volume, **only if it carries `key=value`**. For undoing a
    /// restore that failed after creating its volumes.
    pub async fn remove_labelled_volume(
        &self,
        name: &str,
        key: &str,
        value: &str,
    ) -> EngineResult<()> {
        let volume = self.inspect_volume(name).await?;
        if volume.labels.get(key).map(String::as_str) != Some(value) {
            return Err(EngineError::Declined(format!(
                "Superbackup will not remove the volume {name} because it is not labelled \
                 {key}={value}."
            )));
        }
        let call = Call::new(
            Method::DELETE,
            format!("/volumes/{}", encode(name)),
            "removing a volume superbackup made",
        );
        self.send(call).await.map(|_| ())
    }

    /// Delete a volume that was there before superbackup came along, and
    /// everything in it.
    ///
    /// **Destructive, and only for a restore that was asked to replace this
    /// volume.** No force: the engine refuses while any container refers to
    /// it, and that refusal is passed on.
    pub async fn remove_existing_volume(&self, name: &str) -> EngineResult<()> {
        if !valid_volume_name(name) {
            return Err(EngineError::Declined(format!("{name:?} is not a usable volume name.")));
        }
        let call = Call::new(
            Method::DELETE,
            format!("/volumes/{}", encode(name)),
            "deleting the volume being replaced",
        );
        self.send(call).await.map(|_| ())
    }

    /// Create a network from a create-request document. Returns its id.
    pub async fn create_network(&self, body: &Value) -> EngineResult<String> {
        let what = "creating a network";
        let created: Value = self.get_json(Call::post("/networks/create", what).json(body)).await?;
        created
            .get("Id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .ok_or_else(|| {
                EngineError::protocol(what, "the engine did not say which network it made")
            })
    }

    /// Remove a network, **only if it carries `key=value`**. For undoing a
    /// restore that failed after creating its networks.
    pub async fn remove_labelled_network(
        &self,
        id: &str,
        key: &str,
        value: &str,
    ) -> EngineResult<()> {
        let network = self.inspect_network(id).await?;
        let labelled = network.pointer("/Labels").and_then(|l| l.get(key)).and_then(Value::as_str)
            == Some(value);
        let found = network.get("Id").and_then(Value::as_str).filter(|i| !i.is_empty());
        let (true, Some(found)) = (labelled, found) else {
            return Err(EngineError::Declined(format!(
                "Superbackup will not remove the network {id} because it is not labelled \
                 {key}={value}."
            )));
        };
        let call = Call::new(
            Method::DELETE,
            format!("/networks/{}", encode(found)),
            "removing a network superbackup made",
        );
        self.send(call).await.map(|_| ())
    }

    pub async fn networks(&self) -> EngineResult<Vec<Network>> {
        self.get_json(Call::get("/networks", "listing networks")).await
    }

    /// A network's full description, verbatim, for the snapshot.
    pub async fn inspect_network(&self, id: &str) -> EngineResult<Value> {
        self.get_json(Call::get(format!("/networks/{}", encode(id)), "reading a network")).await
    }
}

// ---------------------------------------------------------------------------
// The pieces, each testable without an engine
// ---------------------------------------------------------------------------

/// Decide which API version to speak.
///
/// Returns `(the version to pin, the version the engine advertised)`.
pub(crate) fn negotiate(
    endpoint: &Endpoint,
    advertised: &str,
) -> EngineResult<(ApiVersion, ApiVersion)> {
    let Some(server) = ApiVersion::parse(advertised) else {
        return Err(EngineError::protocol(
            "asking the engine whether it is there",
            format!("it gave its API version as {advertised:?}"),
        ));
    };
    if server < MINIMUM_API {
        return Err(EngineError::ApiTooOld {
            endpoint: endpoint.url(),
            found: server.to_string(),
            minimum: MINIMUM_API,
        });
    }
    Ok((server.min(PREFERRED_API), server))
}

fn outcome(status: StatusCode) -> Outcome {
    if status == StatusCode::NOT_MODIFIED {
        Outcome::AlreadySo
    } else {
        Outcome::Changed
    }
}

async fn send(
    endpoint: &Endpoint,
    version: Option<ApiVersion>,
    call: Call<'_>,
) -> EngineResult<Reply> {
    let target = call.target(version);
    let what = call.what;
    let idle = call.idle;
    let (response, driver) = exchange(
        endpoint,
        Exchange {
            method: call.method,
            target: &target,
            body: call.body,
            content_type: call.content_type,
            header_timeout: call.header_timeout,
            what,
        },
    )
    .await?;
    let (head, body) = response.into_parts();
    let mut body = ByteStream::new(body, driver, idle, what);
    if head.status.is_client_error() || head.status.is_server_error() {
        // Read what the engine had to say, up to a point, and never fail
        // *because* the explanation could not be read.
        let mut text = Vec::new();
        while text.len() < MAX_ERROR_BODY {
            match body.next().await {
                Ok(Some(piece)) => text.extend_from_slice(&piece),
                _ => break,
            }
        }
        text.truncate(MAX_ERROR_BODY);
        return Err(error_from_status(head.status.as_u16(), &text));
    }
    Ok(Reply { status: head.status, headers: head.headers, body })
}

async fn read_json<T: DeserializeOwned>(reply: Reply, what: &str) -> EngineResult<T> {
    let bytes = reply.body.collect(MAX_DOCUMENT).await?;
    serde_json::from_slice(&bytes).map_err(|e| EngineError::protocol(what, e.to_string()))
}

/// The engine's refusal, as the error a caller can branch on.
///
/// Engines put their explanation in `{"message": "…"}`. When the body is
/// something else — a proxy's HTML, nothing at all — the status is all there
/// is, and it is better to say so than to show a page of markup.
pub(crate) fn error_from_status(status: u16, body: &[u8]) -> EngineError {
    let message = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_string))
        .or_else(|| {
            let text = String::from_utf8_lossy(body);
            let text = text.trim();
            (!text.is_empty() && !text.starts_with('<') && text.len() <= 500)
                .then(|| text.to_string())
        })
        .unwrap_or_else(|| "it gave no explanation".to_string());
    match status {
        404 => EngineError::NotFound { message },
        409 => EngineError::Conflict { message },
        _ => EngineError::Refused { status, message },
    }
}

/// A body of JSON lines (image load and import progress), parsed.
fn progress_lines(body: Vec<u8>, what: &str) -> EngineResult<Vec<Value>> {
    let mut splitter = LineSplitter::new();
    let mut lines = splitter.feed(&body).map_err(|detail| EngineError::protocol(what, detail))?;
    lines.extend(splitter.finish());
    Ok(lines.iter().filter_map(|line| serde_json::from_slice(line).ok()).collect())
}

/// The first `{"error": …}` among progress lines. The engine reports a
/// failed load with status 200 and says what went wrong in the body.
fn first_error(lines: &[Value]) -> Option<String> {
    lines.iter().find_map(|line| {
        line.get("error")
            .and_then(Value::as_str)
            .or_else(|| line.pointer("/errorDetail/message").and_then(Value::as_str))
            .map(str::to_string)
    })
}

/// The create-request for a helper container.
///
/// [`Client::create_helper`] is the usual way in; this is public for a caller
/// that has to choose the container's name itself (the tests against a real
/// engine do, so that everything they create is recognisably theirs).
pub fn helper_body(spec: &HelperSpec) -> EngineResult<Value> {
    if !valid_volume_name(&spec.volume) {
        // A volume name goes into a `source:target:mode` string. One with a
        // colon or a slash in it would be read as something else entirely —
        // a host path, for one.
        return Err(EngineError::Declined(format!(
            "{:?} is not a usable volume name.",
            spec.volume
        )));
    }
    let run_ok = !spec.run_id.is_empty()
        && spec.run_id.len() <= 64
        && spec.run_id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !run_ok {
        return Err(EngineError::Declined(format!("{:?} is not a usable run id.", spec.run_id)));
    }
    let mut labels = spec.labels.clone();
    // After the caller's, so these two cannot be overridden.
    labels.insert(LABEL_ROLE.to_string(), ROLE_HELPER.to_string());
    labels.insert(LABEL_RUN.to_string(), spec.run_id.clone());
    let mode = if spec.read_only { "ro" } else { "rw" };
    Ok(json!({
        "Image": spec.image,
        // Never run. It names a file that does not exist, so that if
        // something did start this container it would fail at once instead
        // of doing whatever the image's default command does.
        "Cmd": ["/superbackup-helper"],
        "Entrypoint": [],
        "Labels": labels,
        "NetworkDisabled": true,
        "HostConfig": {
            "NetworkMode": "none",
            "Binds": [format!("{}:{HELPER_MOUNT}:{mode}", spec.volume)],
            "RestartPolicy": { "Name": "no" },
        },
    }))
}

/// Split an image reference into what the engine's pull takes apart: the
/// name, and the tag or digest.
///
/// `postgres:16` is `("postgres", "16")`; `ghcr.io/a/b@sha256:…` is
/// `("ghcr.io/a/b", "sha256:…")`; a registry's port is not a tag; no tag is
/// `latest`, as it is for `docker pull` — never "every tag there is", which
/// is what the engine does when handed none.
pub fn split_reference(reference: &str) -> (&str, &str) {
    if let Some((name, digest)) = reference.split_once('@') {
        return (name, digest);
    }
    let last_segment = reference.rfind('/').map_or(0, |at| at + 1);
    match reference[last_segment..].rfind(':') {
        Some(at) => {
            let at = last_segment + at;
            let tag = &reference[at + 1..];
            if tag.is_empty() {
                (&reference[..at], "latest")
            } else {
                (&reference[..at], tag)
            }
        }
        None => (reference, "latest"),
    }
}

/// Docker's rule for volume names.
pub fn valid_volume_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    name.len() <= 255
        && first.is_ascii_alphanumeric()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// A tar containing one empty directory: the whole helper image.
fn empty_image_tar() -> std::io::Result<Vec<u8>> {
    let mut builder = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Directory);
    header.set_mode(0o755);
    header.set_size(0);
    // A fixed time, so the image is the same bytes every time it is built.
    header.set_mtime(0);
    builder.append_data(&mut header, "superbackup/", std::io::empty())?;
    builder.into_inner()
}

/// Percent-encode one path segment or query value.
pub(crate) fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Percent-encode an image reference for use in a path: its slashes are part
/// of the path, as the API expects, and everything else is encoded.
fn encode_path(reference: &str) -> String {
    reference.split('/').map(encode).collect::<Vec<_>>().join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_is_split_where_the_engine_splits_it() {
        assert_eq!(split_reference("postgres:16"), ("postgres", "16"));
        assert_eq!(split_reference("postgres"), ("postgres", "latest"));
        assert_eq!(split_reference("postgres:"), ("postgres", "latest"));
        assert_eq!(
            split_reference("localhost:5000/shop/web"),
            ("localhost:5000/shop/web", "latest")
        );
        assert_eq!(split_reference("localhost:5000/shop/web:2"), ("localhost:5000/shop/web", "2"));
        assert_eq!(
            split_reference("ghcr.io/a/b@sha256:0123abcd"),
            ("ghcr.io/a/b", "sha256:0123abcd")
        );
        assert_eq!(
            split_reference("ghcr.io/a/b:1@sha256:0123abcd"),
            ("ghcr.io/a/b:1", "sha256:0123abcd")
        );
    }

    fn pipe() -> Endpoint {
        Endpoint::NamedPipe { path: r"\\.\pipe\docker_engine".into() }
    }

    /// The engine's version is a ceiling as well as a floor.
    #[test]
    fn the_pinned_version_is_never_newer_than_the_engine_or_than_us() {
        let (pinned, advertised) = negotiate(&pipe(), "1.47").expect("ok");
        assert_eq!((pinned.to_string(), advertised.to_string()), ("1.47".into(), "1.47".into()));

        // An older engine: speak its version.
        assert_eq!(negotiate(&pipe(), "1.41").expect("ok").0.to_string(), "1.41");
        // A newer engine: speak ours, and remember what it said.
        let (pinned, advertised) = negotiate(&pipe(), "1.52").expect("ok");
        assert_eq!(pinned, PREFERRED_API);
        assert_eq!(advertised.to_string(), "1.52");
        // The floor itself is accepted.
        assert_eq!(negotiate(&pipe(), "1.40").expect("ok").0, MINIMUM_API);
    }

    #[test]
    fn an_engine_older_than_the_floor_is_named_as_too_old() {
        match negotiate(&pipe(), "1.39") {
            Err(EngineError::ApiTooOld { found, minimum, .. }) => {
                assert_eq!(found, "1.39");
                assert_eq!(minimum, MINIMUM_API);
            }
            other => panic!("{other:?}"),
        }
        let text = negotiate(&pipe(), "1.24").expect_err("too old").to_string();
        assert!(text.contains("1.24") && text.contains("Update the engine"), "{text}");

        assert!(matches!(negotiate(&pipe(), "soon"), Err(EngineError::Protocol { .. })));
    }

    /// The statuses that were measured, each as the thing to do about it.
    #[test]
    fn refusals_become_the_error_a_caller_can_act_on() {
        let missing = error_from_status(404, br#"{"message":"No such container: web"}"#);
        assert!(
            matches!(&missing, EngineError::NotFound { message } if message == "No such container: web")
        );
        assert_eq!(
            missing.to_string(),
            "No such container: web",
            "the engine's sentence, unadorned"
        );

        let taken = error_from_status(409, br#"{"message":"name is already in use"}"#);
        assert!(matches!(taken, EngineError::Conflict { .. }));

        let read_only =
            error_from_status(403, br#"{"message":"mounted volume is marked read-only"}"#);
        assert!(matches!(&read_only, EngineError::Refused { status: 403, .. }));
        assert!(read_only.to_string().contains("read-only"));
    }

    /// A proxy's error page, or silence, is not shown to anybody.
    #[test]
    fn a_refusal_that_is_not_the_engines_json_still_reads_sensibly() {
        let html = error_from_status(502, b"<html><body><h1>Bad Gateway</h1></body></html>");
        assert_eq!(html.to_string(), "The Docker engine refused (502): it gave no explanation");

        let silent = error_from_status(500, b"");
        assert!(silent.to_string().contains("no explanation"));

        let plain = error_from_status(400, b"client version 1.20 is too old\n");
        assert!(plain.to_string().contains("client version 1.20 is too old"), "{plain}");
    }

    #[test]
    fn a_container_already_in_the_state_asked_for_is_not_a_change() {
        assert_eq!(outcome(StatusCode::NO_CONTENT), Outcome::Changed);
        assert_eq!(outcome(StatusCode::NOT_MODIFIED), Outcome::AlreadySo);
    }

    fn spec() -> HelperSpec {
        HelperSpec {
            run_id: "run-0123".into(),
            image: HELPER_IMAGE.into(),
            volume: "shop_pgdata".into(),
            read_only: true,
            labels: BTreeMap::new(),
        }
    }

    /// What a helper is: ours by label, off the network, one volume, and a
    /// command that cannot do anything.
    #[test]
    fn a_helper_is_labelled_as_ours_and_mounts_the_volume_read_only() {
        let body = helper_body(&spec()).expect("a body");
        assert_eq!(body["Labels"][LABEL_ROLE], ROLE_HELPER);
        assert_eq!(body["Labels"][LABEL_RUN], "run-0123");
        assert_eq!(body["HostConfig"]["Binds"], json!(["shop_pgdata:/superbackup/volume:ro"]));
        assert_eq!(body["HostConfig"]["NetworkMode"], "none");
        assert_eq!(body["NetworkDisabled"], true);
        assert_eq!(body["HostConfig"]["RestartPolicy"]["Name"], "no");

        let writable = helper_body(&HelperSpec { read_only: false, ..spec() }).expect("a body");
        assert_eq!(writable["HostConfig"]["Binds"], json!(["shop_pgdata:/superbackup/volume:rw"]));
    }

    /// A caller's labels are added, and cannot be used to disown the helper.
    #[test]
    fn extra_labels_cannot_override_the_ones_that_mark_it_as_ours() {
        let mut labels = BTreeMap::new();
        labels.insert("superbackup.test".to_string(), "1".to_string());
        labels.insert(LABEL_ROLE.to_string(), "somebody-elses".to_string());
        let body = helper_body(&HelperSpec { labels, ..spec() }).expect("a body");
        assert_eq!(body["Labels"]["superbackup.test"], "1");
        assert_eq!(body["Labels"][LABEL_ROLE], ROLE_HELPER);
    }

    /// The volume name goes into `name:path:mode`. Anything that would change
    /// what that string means never gets there.
    #[test]
    fn a_volume_name_that_could_be_read_as_a_path_is_refused() {
        for bad in
            ["", "/etc", "C:\\Users", "data:/host", "a b", "../up", ".hidden", "-flag", "a/b"]
        {
            assert!(!valid_volume_name(bad), "{bad:?}");
            let refused = helper_body(&HelperSpec { volume: bad.into(), ..spec() });
            assert!(matches!(refused, Err(EngineError::Declined(_))), "{bad:?}");
        }
        for good in ["shop_pgdata", "a", "A1.b-c_d", &"0123456789abcdef".repeat(4)] {
            assert!(valid_volume_name(good), "{good:?}");
        }
        assert!(!valid_volume_name(&"a".repeat(256)));
    }

    #[test]
    fn a_run_id_that_is_not_a_plain_token_is_refused() {
        for bad in ["", "has space", "a/b", &"x".repeat(65)] {
            let refused = helper_body(&HelperSpec { run_id: bad.into(), ..spec() });
            assert!(matches!(refused, Err(EngineError::Declined(_))), "{bad:?}");
        }
    }

    #[test]
    fn query_values_and_path_segments_are_encoded() {
        assert_eq!(encode("abc-DEF_1.2~"), "abc-DEF_1.2~");
        assert_eq!(encode("/superbackup/volume/."), "%2Fsuperbackup%2Fvolume%2F.");
        assert_eq!(encode(r#"{"label":["a=b"]}"#), "%7B%22label%22%3A%5B%22a%3Db%22%5D%7D");
        assert_eq!(encode("naïve name"), "na%C3%AFve%20name");
        assert_eq!(encode_path("ghcr.io/acme/web:1.2"), "ghcr.io/acme/web%3A1.2");
    }

    #[test]
    fn a_request_target_carries_the_pinned_version_and_its_query() {
        let call = Call::get("/containers/json", "listing").query("all", "1").query("x", "a b");
        assert_eq!(
            call.target(Some(ApiVersion { major: 1, minor: 44 })),
            "/v1.44/containers/json?all=1&x=a%20b"
        );
        assert_eq!(Call::get("/_ping", "ping").target(None), "/_ping");
    }

    /// The image is one directory entry and the same bytes every time.
    #[test]
    fn the_helper_image_is_one_empty_directory_and_reproducible() {
        let first = empty_image_tar().expect("tar");
        assert_eq!(first, empty_image_tar().expect("tar"));
        let mut archive = tar::Archive::new(first.as_slice());
        let entries: Vec<(String, bool, u64)> = archive
            .entries()
            .expect("entries")
            .map(|e| {
                let e = e.expect("entry");
                (
                    e.path().expect("path").to_string_lossy().into_owned(),
                    e.header().entry_type().is_dir(),
                    e.size(),
                )
            })
            .collect();
        assert_eq!(entries, vec![("superbackup/".to_string(), true, 0)]);
    }

    /// A load that failed says so in a 200 response's body.
    #[test]
    fn a_failure_reported_inside_a_successful_response_is_found() {
        let lines = progress_lines(
            b"{\"stream\":\"Loaded image: shop-web:latest\\n\"}\r\n{\"errorDetail\":{\"message\":\"no space left on device\"},\"error\":\"no space left on device\"}\n".to_vec(),
            "loading",
        )
        .expect("lines");
        assert_eq!(lines.len(), 2);
        assert_eq!(first_error(&lines).as_deref(), Some("no space left on device"));

        let fine =
            progress_lines(b"{\"status\":\"sha256:abcd\"}".to_vec(), "importing").expect("lines");
        assert_eq!(fine.len(), 1, "a last line without a newline still counts");
        assert_eq!(first_error(&fine), None);
    }
}
