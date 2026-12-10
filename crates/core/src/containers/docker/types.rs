//! The engine's JSON, read the way a careful stranger would read it.
//!
//! # Lenient on purpose
//!
//! Every struct here is `#[serde(default)]`, and every string and collection
//! additionally accepts `null`. That is not sloppiness. Docker's own schema
//! says `Mounts` is an array; the engine this was developed against sends
//! `"Mounts": null` for a container without any, omits `SizeRw` and volume
//! `UsageData` altogether, and adds two dozen keys of its own. An engine is
//! allowed to be newer, older or simply *other* than the one a model was
//! written against, and a backup program that cannot list containers because
//! a field it never uses is missing has its priorities backwards.
//!
//! Unknown fields are ignored for reading and **preserved for backup**:
//! [`ContainerInspect`] keeps the whole document as the engine sent it, and
//! that — not these structs — is what goes into the snapshot.
//!
//! # Secrets
//!
//! A container's environment is where its passwords live. Nothing here
//! deserializes `Config.Env`; it exists only inside the raw document, and the
//! types that hold a raw document print their id and nothing else under
//! `{:?}`.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::compose::ComposeLabels;

/// Accept `null` wherever a value is expected, as the type's default.
pub(crate) fn nullable<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

// ---------------------------------------------------------------------------
// Containers
// ---------------------------------------------------------------------------

/// One row of `GET /containers/json`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ContainerSummary {
    #[serde(rename = "Id", deserialize_with = "nullable")]
    pub id: String,
    /// With a leading `/`, as the engine sends them. See [`Self::name`].
    #[serde(rename = "Names", deserialize_with = "nullable")]
    pub names: Vec<String>,
    /// The image as the container was *created* with: a tag, or an id.
    #[serde(rename = "Image", deserialize_with = "nullable")]
    pub image: String,
    #[serde(rename = "ImageID", deserialize_with = "nullable")]
    pub image_id: String,
    #[serde(rename = "Command", deserialize_with = "nullable")]
    pub command: String,
    /// Seconds since the epoch.
    #[serde(rename = "Created", deserialize_with = "nullable")]
    pub created: i64,
    /// `running`, `exited`, `paused`, `created`, `restarting`, `dead`.
    #[serde(rename = "State", deserialize_with = "nullable")]
    pub state: String,
    /// The engine's own phrase: "Up 41 minutes", "Exited (137) 2 hours ago".
    #[serde(rename = "Status", deserialize_with = "nullable")]
    pub status: String,
    #[serde(rename = "Ports", deserialize_with = "nullable")]
    pub ports: Vec<PortSummary>,
    #[serde(rename = "Labels", deserialize_with = "nullable")]
    pub labels: BTreeMap<String, String>,
    #[serde(rename = "Mounts", deserialize_with = "nullable")]
    pub mounts: Vec<MountPoint>,
    /// Which WSL distribution the engine itself lives in, when the engine
    /// says. One engine does; it is how a compose project started from inside
    /// a distribution can be traced back to its files.
    #[serde(rename = "KiriWslDistro", deserialize_with = "nullable")]
    pub engine_distro: Option<String>,
    /// The networks it is attached to. Only the names are read.
    #[serde(rename = "NetworkSettings", deserialize_with = "nullable")]
    pub network_settings: NetworkSettings,
}

impl ContainerSummary {
    /// The container's name, without the engine's leading slash.
    pub fn name(&self) -> &str {
        self.names.first().map(|n| n.trim_start_matches('/')).unwrap_or_default()
    }

    pub fn is_running(&self) -> bool {
        self.state.eq_ignore_ascii_case("running")
    }

    /// The compose project this belongs to, if any.
    pub fn compose(&self) -> Option<ComposeLabels> {
        ComposeLabels::from_labels(&self.labels)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PortSummary {
    #[serde(rename = "IP", deserialize_with = "nullable")]
    pub ip: String,
    #[serde(rename = "PrivatePort", deserialize_with = "nullable")]
    pub private_port: u16,
    /// Zero when the port is exposed but not published.
    #[serde(rename = "PublicPort", deserialize_with = "nullable")]
    pub public_port: u16,
    #[serde(rename = "Type", deserialize_with = "nullable")]
    pub protocol: String,
}

/// One entry of a container's `Mounts`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct MountPoint {
    /// `volume`, `bind`, `tmpfs`, `npipe`, …
    #[serde(rename = "Type", deserialize_with = "nullable")]
    pub kind: String,
    /// The volume's name. Empty for a bind mount.
    #[serde(rename = "Name", deserialize_with = "nullable")]
    pub name: String,
    /// Where it comes from **as the engine sees it** — for an engine inside a
    /// VM, a path inside that VM.
    #[serde(rename = "Source", deserialize_with = "nullable")]
    pub source: String,
    #[serde(rename = "Destination", deserialize_with = "nullable")]
    pub destination: String,
    #[serde(rename = "Driver", deserialize_with = "nullable")]
    pub driver: String,
    #[serde(rename = "RW", deserialize_with = "nullable")]
    pub rw: bool,
}

/// The parts of `GET /containers/{id}/json` the planner reads.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ContainerDetails {
    #[serde(rename = "Id", deserialize_with = "nullable")]
    pub id: String,
    #[serde(rename = "Name", deserialize_with = "nullable")]
    pub name: String,
    /// The image **id** the container runs.
    #[serde(rename = "Image", deserialize_with = "nullable")]
    pub image_id: String,
    /// `linux` or `windows`.
    #[serde(rename = "Platform", deserialize_with = "nullable")]
    pub platform: String,
    #[serde(rename = "Config", deserialize_with = "nullable")]
    pub config: ContainerConfig,
    #[serde(rename = "HostConfig", deserialize_with = "nullable")]
    pub host_config: HostConfig,
    #[serde(rename = "State", deserialize_with = "nullable")]
    pub state: ContainerState,
    #[serde(rename = "Mounts", deserialize_with = "nullable")]
    pub mounts: Vec<MountPoint>,
    #[serde(rename = "NetworkSettings", deserialize_with = "nullable")]
    pub network_settings: NetworkSettings,
    /// Bytes changed outside volumes. Only present when asked for, and one
    /// engine never sends it here at all (it is in `/system/df` instead).
    #[serde(rename = "SizeRw", deserialize_with = "nullable")]
    pub size_rw: Option<i64>,
}

/// `Config`, minus the environment. See the module notes on secrets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ContainerConfig {
    /// The image reference the container was created from.
    #[serde(rename = "Image", deserialize_with = "nullable")]
    pub image: String,
    #[serde(rename = "Labels", deserialize_with = "nullable")]
    pub labels: BTreeMap<String, String>,
    #[serde(rename = "Tty", deserialize_with = "nullable")]
    pub tty: bool,
    /// Seconds the container's author wants it given to stop.
    #[serde(rename = "StopTimeout", deserialize_with = "nullable")]
    pub stop_timeout: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct HostConfig {
    /// `--rm`: the engine deletes the container when it stops.
    #[serde(rename = "AutoRemove", deserialize_with = "nullable")]
    pub auto_remove: bool,
    #[serde(rename = "NetworkMode", deserialize_with = "nullable")]
    pub network_mode: String,
    #[serde(rename = "Links", deserialize_with = "nullable")]
    pub links: Vec<String>,
    #[serde(rename = "VolumesFrom", deserialize_with = "nullable")]
    pub volumes_from: Vec<String>,
    /// `"8080/tcp"` → the host addresses it is published on.
    #[serde(rename = "PortBindings", deserialize_with = "nullable")]
    pub port_bindings: BTreeMap<String, Option<Vec<PortBinding>>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PortBinding {
    #[serde(rename = "HostIp", deserialize_with = "nullable")]
    pub host_ip: String,
    /// A string in the API. Empty means "any free port".
    #[serde(rename = "HostPort", deserialize_with = "nullable")]
    pub host_port: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ContainerState {
    #[serde(rename = "Status", deserialize_with = "nullable")]
    pub status: String,
    #[serde(rename = "Running", deserialize_with = "nullable")]
    pub running: bool,
    #[serde(rename = "Paused", deserialize_with = "nullable")]
    pub paused: bool,
    /// RFC 3339, or the year 1 for a container that never started.
    #[serde(rename = "StartedAt", deserialize_with = "nullable")]
    pub started_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NetworkSettings {
    /// Keyed by network name. The values are host-specific and not read.
    #[serde(rename = "Networks", deserialize_with = "nullable")]
    pub networks: BTreeMap<String, Value>,
}

/// A container's full inspect document, and the parts of it we understand.
///
/// `raw` is what is backed up. `details` is what decisions are made from.
#[derive(Clone, PartialEq)]
pub struct ContainerInspect {
    /// Exactly what the engine sent, unknown fields and all.
    pub raw: Value,
    pub details: ContainerDetails,
}

impl std::fmt::Debug for ContainerInspect {
    /// The id and the name. The document itself holds the container's
    /// environment, which is where its passwords are.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContainerInspect")
            .field("id", &self.details.id)
            .field("name", &self.details.name)
            .finish_non_exhaustive()
    }
}

impl ContainerInspect {
    pub fn from_value(raw: Value) -> Result<ContainerInspect, serde_json::Error> {
        let details = ContainerDetails::deserialize(&raw)?;
        Ok(ContainerInspect { raw, details })
    }

    /// The name without the engine's leading slash.
    pub fn name(&self) -> &str {
        self.details.name.trim_start_matches('/')
    }

    /// Host ports this container publishes, deduplicated and sorted.
    pub fn published_ports(&self) -> Vec<u16> {
        let mut ports: Vec<u16> = self
            .details
            .host_config
            .port_bindings
            .values()
            .flatten()
            .flatten()
            .filter_map(|binding| binding.host_port.trim().parse::<u16>().ok())
            .filter(|port| *port != 0)
            .collect();
        ports.sort_unstable();
        ports.dedup();
        ports
    }
}

// ---------------------------------------------------------------------------
// Images
// ---------------------------------------------------------------------------

/// One row of `GET /images/json`, and the shape of an image inspect.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ImageSummary {
    #[serde(rename = "Id", deserialize_with = "nullable")]
    pub id: String,
    #[serde(rename = "RepoTags", deserialize_with = "nullable")]
    pub repo_tags: Vec<String>,
    /// `name@sha256:…` for every registry this image is known to be in.
    /// **Empty for an image that was built or loaded here**, which is the
    /// only signal there is that it cannot be pulled again.
    #[serde(rename = "RepoDigests", deserialize_with = "nullable")]
    pub repo_digests: Vec<String>,
    #[serde(rename = "Size", deserialize_with = "nullable")]
    pub size: i64,
    /// `-1` when the engine did not work it out.
    #[serde(rename = "SharedSize", deserialize_with = "nullable")]
    pub shared_size: i64,
    #[serde(rename = "Os", deserialize_with = "nullable")]
    pub os: String,
    #[serde(rename = "Architecture", deserialize_with = "nullable")]
    pub architecture: String,
}

impl ImageSummary {
    /// Whether a registry could supply this image again.
    pub fn is_pullable(&self) -> bool {
        self.repo_digests.iter().any(|d| d.contains("@sha256:"))
    }

    /// Tags worth showing: `<none>:<none>` is the engine's way of saying
    /// there are none.
    pub fn tags(&self) -> impl Iterator<Item = &str> {
        self.repo_tags.iter().map(String::as_str).filter(|t| !t.starts_with("<none>"))
    }
}

/// What `POST /images/load` says it loaded.
///
/// Read from the reply and trusted over the id recorded at backup time: on at
/// least one engine an image comes back from a save and a load with a
/// different id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadedImage {
    /// `Loaded image: name:tag`
    Reference(String),
    /// `Loaded image ID: sha256:…`, for an image that had no tag.
    Id(String),
}

impl LoadedImage {
    /// Parse one line of the load reply's `stream` text.
    pub fn parse(stream: &str) -> Option<LoadedImage> {
        let line = stream.trim();
        if let Some(id) = line.strip_prefix("Loaded image ID:").map(str::trim) {
            return (!id.is_empty()).then(|| LoadedImage::Id(id.to_string()));
        }
        if let Some(reference) = line.strip_prefix("Loaded image:").map(str::trim) {
            return (!reference.is_empty()).then(|| LoadedImage::Reference(reference.to_string()));
        }
        None
    }

    /// What to create a container from.
    pub fn as_str(&self) -> &str {
        match self {
            LoadedImage::Reference(s) | LoadedImage::Id(s) => s,
        }
    }
}

// ---------------------------------------------------------------------------
// Volumes, networks, sizes
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Volume {
    #[serde(rename = "Name", deserialize_with = "nullable")]
    pub name: String,
    #[serde(rename = "Driver", deserialize_with = "nullable")]
    pub driver: String,
    /// A path inside the engine. Recorded, never read.
    #[serde(rename = "Mountpoint", deserialize_with = "nullable")]
    pub mountpoint: String,
    #[serde(rename = "Labels", deserialize_with = "nullable")]
    pub labels: BTreeMap<String, String>,
    #[serde(rename = "Options", deserialize_with = "nullable")]
    pub options: BTreeMap<String, String>,
    #[serde(rename = "CreatedAt", deserialize_with = "nullable")]
    pub created_at: String,
    /// Only in the `/system/df` reply, and not from every engine.
    #[serde(rename = "UsageData", deserialize_with = "nullable")]
    pub usage: Option<VolumeUsage>,
}

impl Volume {
    /// Bytes in the volume, when the engine knows.
    ///
    /// `-1` is the API's "not measured": a volume backed by NFS or a bind,
    /// or an engine that has not looked yet.
    pub fn size(&self) -> Option<u64> {
        self.usage.as_ref().and_then(|u| u64::try_from(u.size).ok())
    }

    /// A volume nobody named: 64 hex digits, made for a `VOLUME` line in an
    /// image.
    pub fn is_anonymous(&self) -> bool {
        self.name.len() == 64 && self.name.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct VolumeUsage {
    #[serde(rename = "Size", deserialize_with = "nullable")]
    pub size: i64,
    #[serde(rename = "RefCount", deserialize_with = "nullable")]
    pub ref_count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(crate) struct VolumeList {
    #[serde(rename = "Volumes", deserialize_with = "nullable")]
    pub volumes: Vec<Volume>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Network {
    #[serde(rename = "Id", deserialize_with = "nullable")]
    pub id: String,
    #[serde(rename = "Name", deserialize_with = "nullable")]
    pub name: String,
    #[serde(rename = "Driver", deserialize_with = "nullable")]
    pub driver: String,
    #[serde(rename = "Labels", deserialize_with = "nullable")]
    pub labels: BTreeMap<String, String>,
    #[serde(rename = "IPAM", deserialize_with = "nullable")]
    pub ipam: Ipam,
    /// `local` on a single engine; `swarm` or `global` on a cluster.
    #[serde(rename = "Scope", deserialize_with = "nullable")]
    pub scope: String,
}

impl Network {
    /// The three every engine has and nobody made. Never recorded, never
    /// recreated.
    pub fn is_builtin(&self) -> bool {
        matches!(self.name.as_str(), "bridge" | "host" | "none")
    }

    pub fn subnets(&self) -> Vec<String> {
        self.ipam.config.iter().map(|c| c.subnet.clone()).filter(|s| !s.is_empty()).collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Ipam {
    #[serde(rename = "Config", deserialize_with = "nullable")]
    pub config: Vec<IpamConfig>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct IpamConfig {
    #[serde(rename = "Subnet", deserialize_with = "nullable")]
    pub subnet: String,
    #[serde(rename = "Gateway", deserialize_with = "nullable")]
    pub gateway: String,
}

/// `GET /system/df`: the only place every size is.
///
/// Slow — seconds on a small machine, and an engine that has put its VM to
/// sleep has to wake it — so it is asked for once and separately from the
/// listings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct DiskUsage {
    /// Bytes of image layers, each counted once however many images share it.
    #[serde(rename = "LayersSize", deserialize_with = "nullable")]
    pub layers_size: i64,
    #[serde(rename = "Images", deserialize_with = "nullable")]
    pub images: Vec<ImageSummary>,
    #[serde(rename = "Containers", deserialize_with = "nullable")]
    pub containers: Vec<ContainerUsage>,
    #[serde(rename = "Volumes", deserialize_with = "nullable")]
    pub volumes: Vec<Volume>,
}

impl DiskUsage {
    pub fn volume_size(&self, name: &str) -> Option<u64> {
        self.volumes.iter().find(|v| v.name == name).and_then(Volume::size)
    }

    /// Bytes a container has written outside its volumes.
    pub fn writable_layer(&self, container_id: &str) -> Option<u64> {
        self.containers
            .iter()
            .find(|c| c.id == container_id)
            .and_then(|c| u64::try_from(c.size_rw).ok())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ContainerUsage {
    #[serde(rename = "Id", deserialize_with = "nullable")]
    pub id: String,
    #[serde(rename = "SizeRw", deserialize_with = "nullable")]
    pub size_rw: i64,
    #[serde(rename = "SizeRootFs", deserialize_with = "nullable")]
    pub size_root_fs: i64,
}

// ---------------------------------------------------------------------------
// The engine itself
// ---------------------------------------------------------------------------

/// `GET /version`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct EngineVersion {
    #[serde(rename = "Version", deserialize_with = "nullable")]
    pub version: String,
    #[serde(rename = "ApiVersion", deserialize_with = "nullable")]
    pub api_version: String,
    #[serde(rename = "MinAPIVersion", deserialize_with = "nullable")]
    pub min_api_version: String,
    #[serde(rename = "Os", deserialize_with = "nullable")]
    pub os: String,
    #[serde(rename = "Arch", deserialize_with = "nullable")]
    pub arch: String,
    #[serde(rename = "Platform", deserialize_with = "nullable")]
    pub platform: EnginePlatform,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct EnginePlatform {
    /// The product's own name for itself: "Docker Desktop 4.40.0 (187762)".
    #[serde(rename = "Name", deserialize_with = "nullable")]
    pub name: String,
}

/// The parts of `GET /info` that decide anything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct EngineInfo {
    /// The engine's own identifier for itself. The same at every address
    /// one engine listens on, which is what it is read for: Docker Desktop,
    /// Rancher Desktop and Kiri all answer on a pipe of their own *and* on
    /// the one called `docker_engine`.
    #[serde(rename = "ID", deserialize_with = "nullable")]
    pub id: String,
    /// `none` on a rootless engine without a cgroup to freeze.
    #[serde(rename = "CgroupDriver", deserialize_with = "nullable")]
    pub cgroup_driver: String,
    #[serde(rename = "OSType", deserialize_with = "nullable")]
    pub os_type: String,
}

impl EngineInfo {
    /// Whether `pause` can work here.
    ///
    /// Pausing is the cgroup freezer. A rootless engine on cgroup v1 has no
    /// cgroup of its own to freeze and reports its driver as `none`; Windows
    /// containers have no freezer at all.
    pub fn can_pause(&self) -> bool {
        !self.cgroup_driver.eq_ignore_ascii_case("none")
            && !self.os_type.eq_ignore_ascii_case("windows")
    }
}

/// One line of the `GET /events` stream.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct EngineEvent {
    /// `container`, `image`, `volume`, `network`, …
    #[serde(rename = "Type", deserialize_with = "nullable")]
    pub kind: String,
    /// `start`, `die`, `create`, `destroy`, …
    #[serde(rename = "Action", deserialize_with = "nullable")]
    pub action: String,
    #[serde(rename = "Actor", deserialize_with = "nullable")]
    pub actor: EventActor,
    /// Seconds since the epoch.
    #[serde(rename = "time", deserialize_with = "nullable")]
    pub time: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct EventActor {
    #[serde(rename = "ID", deserialize_with = "nullable")]
    pub id: String,
    /// The object's name and labels at the time.
    #[serde(rename = "Attributes", deserialize_with = "nullable")]
    pub attributes: BTreeMap<String, String>,
}

impl EngineEvent {
    /// Whether a list on screen is now out of date.
    ///
    /// `exec_*` events fire for every health check and every terminal
    /// keystroke's worth of process, and change nothing a list shows.
    pub fn changes_a_listing(&self) -> bool {
        !self.action.starts_with("exec_")
    }
}

// ---------------------------------------------------------------------------
// Databases
// ---------------------------------------------------------------------------

/// A database we recognise from its image name.
///
/// Recognising one changes a default, nothing more: its container is stopped
/// for the copy even when the job said "pause" or "copy while it runs",
/// because a database's files copied mid-write are the one case where "may be
/// inconsistent" most often means "will not open".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatabaseKind {
    Postgres,
    Mysql,
    Mariadb,
    Mongo,
    Redis,
    Mssql,
    Influxdb,
    Elasticsearch,
    Clickhouse,
    Couchdb,
    Cassandra,
    Neo4j,
    Etcd,
    Minio,
}

impl DatabaseKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Postgres => "PostgreSQL",
            Self::Mysql => "MySQL",
            Self::Mariadb => "MariaDB",
            Self::Mongo => "MongoDB",
            Self::Redis => "Redis",
            Self::Mssql => "SQL Server",
            Self::Influxdb => "InfluxDB",
            Self::Elasticsearch => "Elasticsearch",
            Self::Clickhouse => "ClickHouse",
            Self::Couchdb => "CouchDB",
            Self::Cassandra => "Cassandra",
            Self::Neo4j => "Neo4j",
            Self::Etcd => "etcd",
            Self::Minio => "MinIO",
        }
    }

    /// A command that produces a consistent dump while the database runs, to
    /// be run **inside the container**.
    ///
    /// Each is one `sh -c` script, and each reads its password from the
    /// container's own environment *inside the container*. That is the whole
    /// design: the secret never appears in an argument this process builds,
    /// so it cannot reach a log or another process's view of our command
    /// line.
    ///
    /// `None` for databases with no recipe yet. None of these has been run by
    /// the author; they are here so the table is in one place when the exec
    /// plumbing arrives.
    pub fn dump_script(self) -> Option<&'static str> {
        match self {
            Self::Postgres => Some(r#"exec pg_dumpall -U "${POSTGRES_USER:-postgres}""#),
            Self::Mysql => Some(
                r#"exec mysqldump --all-databases --single-transaction -uroot -p"$MYSQL_ROOT_PASSWORD""#,
            ),
            Self::Mariadb => Some(
                r#"exec mariadb-dump --all-databases --single-transaction -uroot -p"${MARIADB_ROOT_PASSWORD:-$MYSQL_ROOT_PASSWORD}""#,
            ),
            Self::Mongo => Some("exec mongodump --archive"),
            // Redis writes its own snapshot into the volume; there is nothing
            // to stream, only something to wait for.
            Self::Redis => Some("redis-cli BGSAVE"),
            _ => None,
        }
    }
}

/// The table: the last path segment of an image's repository → what it is.
const DATABASE_IMAGES: &[(&str, DatabaseKind)] = &[
    ("postgres", DatabaseKind::Postgres),
    ("postgresql", DatabaseKind::Postgres),
    ("postgis", DatabaseKind::Postgres),
    ("timescaledb", DatabaseKind::Postgres),
    ("pgvector", DatabaseKind::Postgres),
    ("mysql", DatabaseKind::Mysql),
    ("mysql-server", DatabaseKind::Mysql),
    ("percona", DatabaseKind::Mysql),
    ("mariadb", DatabaseKind::Mariadb),
    ("mongo", DatabaseKind::Mongo),
    ("mongodb", DatabaseKind::Mongo),
    ("mongodb-community-server", DatabaseKind::Mongo),
    ("redis", DatabaseKind::Redis),
    ("redis-stack", DatabaseKind::Redis),
    ("valkey", DatabaseKind::Redis),
    ("mssql", DatabaseKind::Mssql),
    ("mssql-server", DatabaseKind::Mssql),
    ("server", DatabaseKind::Mssql), // only as mcr.microsoft.com/mssql/server; see below
    ("influxdb", DatabaseKind::Influxdb),
    ("elasticsearch", DatabaseKind::Elasticsearch),
    ("opensearch", DatabaseKind::Elasticsearch),
    ("clickhouse", DatabaseKind::Clickhouse),
    ("clickhouse-server", DatabaseKind::Clickhouse),
    ("couchdb", DatabaseKind::Couchdb),
    ("cassandra", DatabaseKind::Cassandra),
    ("scylla", DatabaseKind::Cassandra),
    ("neo4j", DatabaseKind::Neo4j),
    ("etcd", DatabaseKind::Etcd),
    ("minio", DatabaseKind::Minio),
];

/// Is this image a database we know?
///
/// Matches on the repository's **last path segment** with the registry, the
/// tag and any digest removed, so `postgres`, `postgres:16-alpine`,
/// `docker.io/library/postgres` and `ghcr.io/acme/postgres@sha256:…` all
/// match, and `postgres-exporter`, `redis-commander` and `my-postgres-ui` do
/// not. A wrong "yes" stops a container that did not need stopping; a wrong
/// "no" copies a database live. The second is worse, but matching substrings
/// would get the first wrong constantly, and the list is the user's to edit.
pub fn database_kind(image_reference: &str) -> Option<DatabaseKind> {
    let repository = image_repository(image_reference);
    let mut segments = repository.rsplit('/');
    let last = segments.next()?.to_ascii_lowercase();
    let parent = segments.next().map(str::to_ascii_lowercase);
    DATABASE_IMAGES.iter().find_map(|(name, kind)| {
        if *name != last {
            return None;
        }
        // "server" alone means nothing; it is SQL Server's image only under
        // the `mssql` namespace.
        if *name == "server" && parent.as_deref() != Some("mssql") {
            return None;
        }
        Some(*kind)
    })
}

/// An image reference with its tag and digest removed.
///
/// `host:5000/team/app:1.2@sha256:…` → `host:5000/team/app`. The colon in a
/// registry's port is not a tag separator; a tag's colon always comes after
/// the last slash.
pub fn image_repository(reference: &str) -> &str {
    let without_digest = reference.split('@').next().unwrap_or(reference);
    match without_digest.rfind(':') {
        Some(colon) if !without_digest[colon..].contains('/') => &without_digest[..colon],
        _ => without_digest,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shapes that broke a strict reading: `null` for arrays and maps,
    /// fields missing entirely, and keys nobody has heard of.
    #[test]
    fn a_container_row_with_nulls_and_strangers_in_it_still_reads() {
        let row: ContainerSummary = serde_json::from_str(
            r#"{
                "Id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "Names": ["/web-1"],
                "Image": "example/web:latest",
                "State": "running",
                "Status": "Up 41 minutes",
                "Labels": null,
                "Mounts": null,
                "Ports": null,
                "KiriExitCode": 0,
                "KiriWslDistro": "engine-distro",
                "SomethingFromNextYear": {"nested": [1, 2, 3]}
            }"#,
        )
        .expect("reads");
        assert_eq!(row.name(), "web-1");
        assert!(row.is_running());
        assert!(row.labels.is_empty() && row.mounts.is_empty() && row.ports.is_empty());
        assert_eq!(row.engine_distro.as_deref(), Some("engine-distro"));
        assert_eq!(row.compose(), None);

        // And the emptiest thing that is still a JSON object.
        let nothing: ContainerSummary = serde_json::from_str("{}").expect("reads");
        assert_eq!(nothing.name(), "");
    }

    /// The whole document survives; the parts we understand are read; the
    /// environment is in neither the typed part nor the debug output.
    #[test]
    fn an_inspect_document_is_kept_whole_and_never_printed() {
        let raw = serde_json::json!({
            "Id": "bbbb",
            "Name": "/db-1",
            "Image": "sha256:cccc",
            "Platform": "linux",
            "Config": {
                "Image": "postgres:16",
                "Env": ["POSTGRES_PASSWORD=hunter2"],
                "Labels": {"com.docker.compose.project": "shop"},
                "StopTimeout": 45,
                "Tty": false
            },
            "HostConfig": {
                "AutoRemove": true,
                "Mounts": null,
                "Links": null,
                "PortBindings": {
                    "5432/tcp": [{"HostIp": "", "HostPort": "5432"}],
                    "9999/tcp": null,
                    "8080/tcp": [{"HostIp": "127.0.0.1", "HostPort": ""}]
                }
            },
            "State": {"Status": "running", "Running": true, "StartedAt": "2026-01-02T03:04:05Z"},
            "Mounts": [{"Type": "volume", "Name": "shop_pgdata", "Destination": "/var/lib/postgresql/data", "RW": true}],
            "FutureField": {"kept": true}
        });
        let inspect = ContainerInspect::from_value(raw.clone()).expect("reads");

        assert_eq!(inspect.raw, raw, "what is backed up is what the engine sent");
        assert_eq!(inspect.name(), "db-1");
        assert_eq!(inspect.details.config.stop_timeout, Some(45));
        assert!(inspect.details.host_config.auto_remove);
        assert_eq!(inspect.details.mounts[0].name, "shop_pgdata");
        assert_eq!(inspect.published_ports(), vec![5432], "an empty host port is not a port");

        let printed = format!("{inspect:?}");
        assert!(printed.contains("db-1"));
        assert!(!printed.contains("hunter2"), "a password reached the debug output: {printed}");
        assert!(!printed.contains("POSTGRES_PASSWORD"), "{printed}");
    }

    /// "Built here" is "no registry digest", and that is the only signal.
    #[test]
    fn an_image_without_a_registry_digest_cannot_be_pulled_again() {
        let built: ImageSummary = serde_json::from_str(
            r#"{"Id":"sha256:1","RepoTags":["shop-web:latest"],"RepoDigests":[],"Size":127270669,"SharedSize":-1}"#,
        )
        .expect("reads");
        assert!(!built.is_pullable());

        let pulled: ImageSummary = serde_json::from_str(
            r#"{"Id":"sha256:2","RepoTags":["alpine:latest"],"RepoDigests":["alpine@sha256:6944"],"Size":3870084}"#,
        )
        .expect("reads");
        assert!(pulled.is_pullable());

        let dangling: ImageSummary = serde_json::from_str(
            r#"{"Id":"sha256:3","RepoTags":["<none>:<none>"],"RepoDigests":null}"#,
        )
        .expect("reads");
        assert_eq!(dangling.tags().count(), 0);
        assert!(!dangling.is_pullable());
    }

    /// `-1` is "not measured", not a size, and an absent `UsageData` is the
    /// same thing said differently.
    #[test]
    fn a_volume_size_that_was_not_measured_is_unknown_not_negative() {
        let df: DiskUsage = serde_json::from_str(
            r#"{
                "LayersSize": 3780395008,
                "Volumes": [
                    {"Name": "data", "UsageData": {"Size": 1098514432, "RefCount": 1}},
                    {"Name": "nfs", "UsageData": {"Size": -1, "RefCount": 1}},
                    {"Name": "bare"}
                ],
                "Containers": [{"Id": "c1", "SizeRw": 2826240, "SizeRootFs": 386940928}],
                "BuildCache": []
            }"#,
        )
        .expect("reads");
        assert_eq!(df.volume_size("data"), Some(1_098_514_432));
        assert_eq!(df.volume_size("nfs"), None);
        assert_eq!(df.volume_size("bare"), None);
        assert_eq!(df.volume_size("missing"), None);
        assert_eq!(df.writable_layer("c1"), Some(2_826_240));
        assert_eq!(df.writable_layer("c2"), None);
    }

    #[test]
    fn anonymous_volumes_are_recognised_by_their_shape() {
        let anonymous = Volume { name: "0123456789abcdef".repeat(4), ..Volume::default() };
        assert!(anonymous.is_anonymous());
        let named = Volume { name: "shop_pgdata".into(), ..Volume::default() };
        assert!(!named.is_anonymous());
    }

    #[test]
    fn the_three_builtin_networks_are_never_someone_s_network() {
        for name in ["bridge", "host", "none"] {
            assert!(Network { name: name.into(), ..Network::default() }.is_builtin());
        }
        let user: Network = serde_json::from_str(
            r#"{"Name":"shop_default","Driver":"bridge","IPAM":{"Config":[{"Subnet":"172.20.0.0/16","Gateway":"172.20.0.1"}],"Options":null}}"#,
        )
        .expect("reads");
        assert!(!user.is_builtin());
        assert_eq!(user.subnets(), vec!["172.20.0.0/16".to_string()]);
    }

    #[test]
    fn what_was_loaded_is_read_from_the_engines_own_reply() {
        assert_eq!(
            LoadedImage::parse("Loaded image: shop-web:latest\n"),
            Some(LoadedImage::Reference("shop-web:latest".into()))
        );
        assert_eq!(
            LoadedImage::parse("Loaded image ID: sha256:4900\n"),
            Some(LoadedImage::Id("sha256:4900".into()))
        );
        assert_eq!(LoadedImage::parse("Loading layer 1/3"), None);
        assert_eq!(LoadedImage::parse("Loaded image: "), None);
    }

    /// Pausing is the cgroup freezer, and not every engine has one.
    #[test]
    fn an_engine_without_a_freezer_cannot_pause() {
        let ordinary: EngineInfo =
            serde_json::from_str(r#"{"CgroupDriver":"systemd","OSType":"linux"}"#).expect("reads");
        assert!(ordinary.can_pause());
        let rootless: EngineInfo =
            serde_json::from_str(r#"{"CgroupDriver":"none","OSType":"linux"}"#).expect("reads");
        assert!(!rootless.can_pause());
        let windows: EngineInfo =
            serde_json::from_str(r#"{"CgroupDriver":"","OSType":"windows"}"#).expect("reads");
        assert!(!windows.can_pause());
    }

    /// An event as the engine on the development machine sent it.
    #[test]
    fn an_event_line_reads_and_exec_noise_is_told_apart() {
        let start: EngineEvent = serde_json::from_str(
            r#"{"status":"start","id":"c6d3","from":"alpine","Type":"container","Action":"start","Actor":{"ID":"c6d3","Attributes":{"image":"alpine","name":"web-1"}},"scope":"local","time":1796862819,"timeNano":1796862819610010075}"#,
        )
        .expect("reads");
        assert_eq!((start.kind.as_str(), start.action.as_str()), ("container", "start"));
        assert_eq!(start.actor.attributes.get("name").map(String::as_str), Some("web-1"));
        assert!(start.changes_a_listing());

        let exec = EngineEvent { action: "exec_start: sh -c healthcheck".into(), ..start };
        assert!(!exec.changes_a_listing());
    }

    /// The registry, the tag and the digest are not part of what an image
    /// *is*; the last path segment is.
    #[test]
    fn databases_are_recognised_by_repository_not_by_substring() {
        for (reference, kind) in [
            ("postgres", DatabaseKind::Postgres),
            ("postgres:16-alpine", DatabaseKind::Postgres),
            ("docker.io/library/postgres:16", DatabaseKind::Postgres),
            ("ghcr.io/acme/postgres@sha256:abcd", DatabaseKind::Postgres),
            ("registry.local:5000/team/mariadb:11", DatabaseKind::Mariadb),
            ("timescale/timescaledb:latest-pg16", DatabaseKind::Postgres),
            ("mysql:8", DatabaseKind::Mysql),
            ("mongo", DatabaseKind::Mongo),
            ("redis:7", DatabaseKind::Redis),
            ("valkey/valkey:8", DatabaseKind::Redis),
            ("mcr.microsoft.com/mssql/server:2022-latest", DatabaseKind::Mssql),
            ("quay.io/coreos/etcd:v3.5.0", DatabaseKind::Etcd),
            ("minio/minio", DatabaseKind::Minio),
            ("POSTGRES:16", DatabaseKind::Postgres),
        ] {
            assert_eq!(database_kind(reference), Some(kind), "{reference}");
        }
        for not_a_database in [
            "postgres-exporter",
            "prometheuscommunity/postgres-exporter:latest",
            "rediscommander/redis-commander",
            "acme/my-postgres-ui",
            "nginx",
            "acme/server",
            "registry.local:5000/server:1",
            "",
            "sha256:444018b91268",
        ] {
            assert_eq!(database_kind(not_a_database), None, "{not_a_database:?}");
        }
    }

    #[test]
    fn a_registry_port_is_not_mistaken_for_a_tag() {
        assert_eq!(image_repository("host:5000/team/app:1.2@sha256:ff"), "host:5000/team/app");
        assert_eq!(image_repository("host:5000/team/app"), "host:5000/team/app");
        assert_eq!(image_repository("app:latest"), "app");
        assert_eq!(image_repository("app"), "app");
    }

    /// Every dump recipe reads its password inside the container, so none can
    /// put one on a command line we build.
    #[test]
    fn no_dump_recipe_contains_a_password_only_a_reference_to_one() {
        for kind in [
            DatabaseKind::Postgres,
            DatabaseKind::Mysql,
            DatabaseKind::Mariadb,
            DatabaseKind::Mongo,
            DatabaseKind::Redis,
        ] {
            let script = kind.dump_script().unwrap_or_else(|| panic!("{kind:?} has a recipe"));
            assert!(!script.contains('\n'), "{kind:?}: one line");
            if script.contains(" -p") {
                assert!(
                    script.contains(" -p\"$"),
                    "{kind:?} must take its password from the environment: {script}"
                );
            }
        }
        assert_eq!(DatabaseKind::Minio.dump_script(), None);
    }
}
