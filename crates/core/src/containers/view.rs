//! What may be said about a container or a distribution to another process.
//!
//! # Why this is its own file
//!
//! The engine's own description of a container is the most sensitive
//! document this application reads that it did not write. `Config.Env` is
//! where `POSTGRES_PASSWORD` lives; labels hold reverse-proxy password
//! hashes; a command line can end in `--requirepass`. The backup wants all of
//! it, verbatim, inside an encrypted repository. A list on screen wants a
//! name, a state and a port.
//!
//! So nothing outside this file turns an engine document into something that
//! crosses the IPC socket. Every type here is built **by naming the fields
//! that are safe**, never by copying a document and removing the fields that
//! are not — the second kind of code is correct until the engine adds a
//! field. What that leaves out, on purpose:
//!
//! - **environment values.** Names only ([`EnvName`]), with a hint for the
//!   names that usually hold a secret so a screen can say so;
//! - **label values.** Keys only. The handful of labels a screen needs — the
//!   compose project and service — are read out into fields of their own;
//! - **the command line** beyond [`COMMAND_DISPLAY_CHARS`] characters, and
//!   that much only after the redaction pass;
//! - **paths inside the engine's virtual machine**, which mean nothing to
//!   anybody and describe somebody else's disk layout.
//!
//! The tests at the bottom put a recognisable secret in every one of those
//! places and assert that it is in none of the output.
//!
//! # Bounded
//!
//! A reply is one line of at most a megabyte. Lists are cut to a byte budget
//! with [`fit`], and a log tail is assembled by [`LogTail`], which keeps the
//! newest lines that fit and says when it dropped any.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::docker::compose::{self, ComposeLabels};
use super::docker::stream::{LogChunk, LogSource};
use super::docker::types::{
    ContainerInspect, ContainerSummary, DiskUsage, EngineVersion, ImageSummary, MountPoint,
    Network, Volume,
};
use super::docker::{
    database_kind, ApiVersion, Candidate, DatabaseKind, EngineError, EngineProduct, Source,
};
use super::wsl::{Capabilities, Distro, DistroName, DistroRole, DistroState, WslVersion};

/// How much of a command line is shown.
///
/// Enough to tell `nginx -g 'daemon off;'` from `postgres -c …`; not enough
/// to be a way of reading a container's arguments out of the daemon.
pub const COMMAND_DISPLAY_CHARS: usize = 96;

/// The most bytes of JSON one list in a reply may take.
///
/// Half the transport's line cap, which leaves room for the envelope, a
/// second list in the same reply, and JSON's escaping.
pub const LIST_BUDGET: usize = 512 * 1024;

/// The most bytes of JSON a log tail may take.
pub const LOG_BUDGET: usize = 512 * 1024;

/// The longest single log line kept. A longer one is cut and marked.
pub const MAX_LOG_LINE_BYTES: usize = 8 * 1024;

/// The most log lines one request may ask for.
pub const MAX_LOG_TAIL: u32 = 2_000;

const MAX_NAME_CHARS: usize = 256;
const MAX_NAMES: usize = 512;
const COMPOSE_PROJECT: &str = "com.docker.compose.project";

// ---------------------------------------------------------------------------
// Engines
// ---------------------------------------------------------------------------

/// What happened when an engine was asked whether it is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineStatus {
    /// It answered and speaks an API this build can use.
    Ok,
    /// Nothing is listening. Ordinary: most engines are started on demand.
    NotRunning,
    /// Something is listening and will not let this account in.
    PermissionDenied,
    /// An address or an engine this build will not use; `reason` says why.
    Unsupported,
    /// It is there and did not answer properly.
    Error,
}

/// One place a Docker engine is, or might be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineSummary {
    /// The address, in the form Docker writes it. This is what names the
    /// engine in every other request.
    pub endpoint: String,
    /// The Docker context it was found through, when it was.
    #[serde(default)]
    pub context: Option<String>,
    /// What to call it in a list: the context's name, or the product's.
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    pub product: EngineProduct,
    /// [`EngineProduct::label`], so a client need not keep its own table.
    pub product_label: String,
    pub source: Source,
    /// The engine the `docker` command itself would talk to.
    pub current: bool,
    pub status: EngineStatus,
    /// Why, when `status` is not `ok`. A whole sentence.
    #[serde(default)]
    pub reason: Option<String>,
    /// The engine's own version, when it answered.
    #[serde(default)]
    pub version: Option<String>,
    /// The API version requests are pinned to.
    #[serde(default)]
    pub api_version: Option<String>,
    #[serde(default)]
    pub os: Option<String>,
    #[serde(default)]
    pub arch: Option<String>,
    /// The `endpoint` of an earlier entry in the same list that is this
    /// same engine, reached at another address — when the engine itself says
    /// so, by answering with the same identifier at both.
    ///
    /// An engine that serves both its own pipe and the well-known one is
    /// found twice. Both entries are true and both work; a list for people
    /// should show the one without this set.
    #[serde(default)]
    pub same_as: Option<String>,
}

impl EngineSummary {
    /// A candidate nobody has asked yet.
    ///
    /// One whose address was refused is already final: `unsupported`, with
    /// the refusal as the reason. Anything else starts as `not_running` and
    /// is expected to be replaced by [`Self::answered`] or [`Self::failed`].
    pub fn unprobed(candidate: &Candidate, current: bool) -> EngineSummary {
        let (endpoint, status, reason) = match &candidate.endpoint {
            Ok(endpoint) => (endpoint.url(), EngineStatus::NotRunning, None),
            Err(refusal) => {
                (candidate.address.clone(), EngineStatus::Unsupported, Some(refusal.to_string()))
            }
        };
        EngineSummary {
            endpoint,
            context: candidate.context.clone(),
            label: candidate.label.clone(),
            description: candidate.description.clone(),
            product: candidate.product,
            product_label: candidate.product.label().to_string(),
            source: candidate.source,
            current,
            status,
            reason,
            version: None,
            api_version: None,
            os: None,
            arch: None,
            same_as: None,
        }
    }

    /// The engine answered.
    ///
    /// Its own name for itself replaces the guess made from the address: a
    /// pipe called `docker_engine` is served by at least four products.
    pub fn answered(mut self, version: &EngineVersion, api: ApiVersion) -> EngineSummary {
        let said = EngineProduct::from_platform_name(&version.platform.name);
        if said != EngineProduct::Unknown {
            self.product = said;
            self.product_label = said.label().to_string();
        }
        self.status = EngineStatus::Ok;
        self.reason = None;
        self.version = non_empty(&version.version);
        self.api_version = Some(api.to_string());
        self.os = non_empty(&version.os);
        self.arch = non_empty(&version.arch);
        self
    }

    /// The engine did not answer, or answered with a refusal.
    pub fn failed(mut self, error: &EngineError) -> EngineSummary {
        self.status = engine_status(error);
        self.reason = Some(error.to_string());
        self
    }
}

/// Which state an engine error puts the engine in.
pub fn engine_status(error: &EngineError) -> EngineStatus {
    match error {
        EngineError::NotRunning { .. } => EngineStatus::NotRunning,
        EngineError::PermissionDenied { .. } => EngineStatus::PermissionDenied,
        EngineError::Unsupported { .. } | EngineError::ApiTooOld { .. } => {
            EngineStatus::Unsupported
        }
        _ => EngineStatus::Error,
    }
}

// ---------------------------------------------------------------------------
// Containers
// ---------------------------------------------------------------------------

/// One port of a container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortRow {
    /// The host address it is published on; empty when it is not published.
    #[serde(default)]
    pub ip: String,
    pub container_port: u16,
    /// `None` for a port that is exposed and not published.
    #[serde(default)]
    pub host_port: Option<u16>,
    /// `tcp`, `udp`, `sctp`.
    pub protocol: String,
}

/// One mount of a container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MountRow {
    /// `volume`, `bind`, `tmpfs`, `npipe`.
    pub kind: String,
    /// The volume's name, for a volume.
    #[serde(default)]
    pub name: Option<String>,
    /// The host folder, for a bind mount. Never given for a volume, whose
    /// source is a path inside the engine.
    #[serde(default)]
    pub source: Option<String>,
    pub destination: String,
    pub rw: bool,
}

impl MountRow {
    fn of(mount: &MountPoint) -> MountRow {
        let is_volume = mount.kind.eq_ignore_ascii_case("volume");
        MountRow {
            kind: mount.kind.to_ascii_lowercase(),
            name: non_empty(&mount.name),
            source: if is_volume { None } else { non_empty(&mount.source) },
            destination: mount.destination.clone(),
            rw: mount.rw,
        }
    }
}

/// One row of a container list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerRow {
    /// All 64 hex digits. The first twelve are what people read.
    pub id: String,
    pub name: String,
    /// The image as the container was created with: a tag, or an id.
    pub image: String,
    pub image_id: String,
    /// The start of its command line, redacted. For display only.
    pub command: String,
    /// `running`, `exited`, `paused`, `created`, `restarting`, `dead`.
    pub state: String,
    /// The engine's own phrase: "Up 41 minutes".
    pub status: String,
    /// Seconds since the epoch.
    pub created: i64,
    #[serde(default)]
    pub ports: Vec<PortRow>,
    /// The compose project it belongs to, when it belongs to one.
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub service: Option<String>,
    #[serde(default)]
    pub mounts: Vec<MountRow>,
    /// The networks it is attached to, by name.
    #[serde(default)]
    pub networks: Vec<String>,
    /// Set when the image is a database this application recognises.
    #[serde(default)]
    pub database: Option<DatabaseKind>,
}

impl ContainerRow {
    pub fn of(container: &ContainerSummary) -> ContainerRow {
        let compose = container.compose();
        let mut ports: Vec<PortRow> = container
            .ports
            .iter()
            .map(|p| PortRow {
                ip: p.ip.clone(),
                container_port: p.private_port,
                host_port: (p.public_port != 0).then_some(p.public_port),
                protocol: p.protocol.to_ascii_lowercase(),
            })
            .collect();
        ports.dedup();
        ContainerRow {
            id: container.id.clone(),
            name: container.name().to_string(),
            image: container.image.clone(),
            image_id: container.image_id.clone(),
            command: display_command(&container.command),
            state: container.state.to_ascii_lowercase(),
            status: container.status.clone(),
            created: container.created,
            ports,
            project: compose.as_ref().map(|c| c.project.clone()),
            service: compose.as_ref().map(|c| c.service.clone()).filter(|s| !s.is_empty()),
            mounts: container.mounts.iter().map(MountRow::of).collect(),
            networks: container.network_settings.networks.keys().cloned().collect(),
            database: database_kind(&container.image),
        }
    }
}

/// One compose project, as far as its containers describe it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRow {
    pub name: String,
    /// The folder `docker compose` was run in, as that process saw it.
    #[serde(default)]
    pub working_dir: Option<String>,
    /// The compose files, in the order compose merged them. Paths, not
    /// contents.
    #[serde(default)]
    pub config_files: Vec<String>,
    pub services: Vec<String>,
    /// The ids of its containers, one-off `compose run` containers excluded.
    pub container_ids: Vec<String>,
    /// How many of those are running.
    pub running: usize,
}

/// Group a container list into its compose projects.
pub fn project_rows(containers: &[ContainerSummary]) -> Vec<ProjectRow> {
    compose::projects(containers)
        .into_iter()
        .map(|project| {
            let container_ids: Vec<String> = project.services.values().flatten().cloned().collect();
            let running = containers
                .iter()
                .filter(|c| c.is_running() && container_ids.contains(&c.id))
                .count();
            ProjectRow {
                name: project.name,
                working_dir: project.working_dir,
                config_files: project.config_files,
                services: project.services.into_keys().collect(),
                container_ids,
                running,
            }
        })
        .collect()
}

/// The name of an environment variable, and whether its value is probably a
/// secret. **Never the value.**
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvName {
    pub name: String,
    /// The name is of a kind that usually holds a secret, or the value is an
    /// address with a user and password in it. A screen draws these as
    /// hidden; nothing here could show them if it wanted to.
    pub secret_like: bool,
}

/// One network a container is attached to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkAttachment {
    pub name: String,
    #[serde(default)]
    pub ip_address: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
}

/// One container in full — the parts of its description a person looks at.
///
/// Compare the engine's own document, which this is made from and which
/// never leaves the daemon: see the notes at the top of this file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerDetail {
    pub id: String,
    pub name: String,
    /// The image reference it was created from.
    pub image: String,
    pub image_id: String,
    /// `linux` or `windows`.
    #[serde(default)]
    pub platform: Option<String>,
    /// The start of its command line, redacted. For display only.
    pub command: String,
    /// RFC 3339, as the engine wrote it.
    #[serde(default)]
    pub created: Option<String>,
    /// `running`, `exited`, `paused`, …
    pub state: String,
    pub running: bool,
    pub paused: bool,
    /// RFC 3339. `None` for a container that has never started.
    #[serde(default)]
    pub started_at: Option<String>,
    /// `no`, `always`, `unless-stopped`, `on-failure`.
    #[serde(default)]
    pub restart_policy: Option<String>,
    /// Created with `--rm`: **stopping it deletes it.**
    pub auto_remove: bool,
    pub tty: bool,
    /// Seconds its author wants it given to stop, when they said.
    #[serde(default)]
    pub stop_timeout_secs: Option<u32>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub service: Option<String>,
    #[serde(default)]
    pub ports: Vec<PortRow>,
    #[serde(default)]
    pub mounts: Vec<MountRow>,
    #[serde(default)]
    pub networks: Vec<NetworkAttachment>,
    #[serde(default)]
    pub network_mode: Option<String>,
    /// The *keys* of its labels, sorted. Values are not sent: labels are
    /// where reverse proxies keep password hashes.
    #[serde(default)]
    pub label_keys: Vec<String>,
    /// The *names* of its environment variables, in the engine's order.
    #[serde(default)]
    pub env: Vec<EnvName>,
    #[serde(default)]
    pub database: Option<DatabaseKind>,
    /// Bytes changed outside its volumes, when the engine says.
    #[serde(default)]
    pub size_rw: Option<u64>,
}

impl ContainerDetail {
    pub fn of(inspect: &ContainerInspect) -> ContainerDetail {
        let details = &inspect.details;
        let compose = ComposeLabels::from_labels(&details.config.labels);
        let mut ports = Vec::new();
        for (key, bindings) in &details.host_config.port_bindings {
            let (port, protocol) = key.split_once('/').unwrap_or((key.as_str(), "tcp"));
            let Ok(container_port) = port.trim().parse::<u16>() else {
                continue;
            };
            for binding in bindings.iter().flatten() {
                ports.push(PortRow {
                    ip: binding.host_ip.clone(),
                    container_port,
                    host_port: binding.host_port.trim().parse::<u16>().ok().filter(|p| *p != 0),
                    protocol: protocol.to_ascii_lowercase(),
                });
            }
        }
        let networks = details
            .network_settings
            .networks
            .iter()
            .map(|(name, value)| NetworkAttachment {
                name: name.clone(),
                ip_address: value.get("IPAddress").and_then(Value::as_str).and_then(non_empty),
                aliases: value
                    .get("Aliases")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(Value::as_str)
                            .take(MAX_NAMES)
                            .map(clean_name)
                            .collect()
                    })
                    .unwrap_or_default(),
            })
            .collect();
        let raw = &inspect.raw;
        ContainerDetail {
            id: details.id.clone(),
            name: inspect.name().to_string(),
            image: details.config.image.clone(),
            image_id: details.image_id.clone(),
            platform: non_empty(&details.platform),
            command: display_command(&command_line(raw)),
            created: raw.get("Created").and_then(Value::as_str).and_then(non_empty),
            state: details.state.status.to_ascii_lowercase(),
            running: details.state.running,
            paused: details.state.paused,
            // The engine writes the year 1 for "never".
            started_at: non_empty(&details.state.started_at).filter(|t| !t.starts_with("0001-")),
            restart_policy: raw
                .pointer("/HostConfig/RestartPolicy/Name")
                .and_then(Value::as_str)
                .and_then(non_empty),
            auto_remove: details.host_config.auto_remove,
            tty: details.config.tty,
            stop_timeout_secs: details
                .config
                .stop_timeout
                .and_then(|seconds| u32::try_from(seconds).ok()),
            project: compose.as_ref().map(|c| c.project.clone()),
            service: compose.as_ref().map(|c| c.service.clone()).filter(|s| !s.is_empty()),
            ports,
            mounts: details.mounts.iter().map(MountRow::of).collect(),
            networks,
            network_mode: non_empty(&details.host_config.network_mode),
            label_keys: details
                .config
                .labels
                .keys()
                .take(MAX_NAMES)
                .map(|k| clean_name(k))
                .collect(),
            env: env_names(raw),
            database: database_kind(&details.config.image),
            size_rw: details.size_rw.and_then(|bytes| u64::try_from(bytes).ok()),
        }
    }
}

/// `Path` and `Args` of an inspect document, as one line.
fn command_line(raw: &Value) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if let Some(path) = raw.get("Path").and_then(Value::as_str) {
        parts.push(path);
    }
    if let Some(args) = raw.get("Args").and_then(Value::as_array) {
        parts.extend(args.iter().filter_map(Value::as_str));
    }
    parts.join(" ")
}

/// The start of a command line, on one line, after the redaction pass.
///
/// Redacted *before* it is cut, so a secret cannot survive by having its
/// second half fall off the end.
fn display_command(command: &str) -> String {
    let one_line: String = command.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let masked = mask_flag_values(one_line.trim());
    let scrubbed = crate::redact::scrub(&masked);
    let mut out: String = scrubbed.chars().take(COMMAND_DISPLAY_CHARS).collect();
    if scrubbed.chars().count() > COMMAND_DISPLAY_CHARS {
        out.push('…');
    }
    out
}

/// Mask the word after a flag whose name says it takes a secret.
///
/// The redaction pass knows `--password=hunter2`, `PASSWORD=hunter2` and the
/// shapes of tokens. It does not know `redis-server --requirepass hunter2`,
/// where the secret is a word of its own — and that is how the two commonest
/// database images are given theirs. A flag is a word beginning with `-`;
/// its name is judged the way a variable's is, by [`name_looks_secret`],
/// plus `pass` for `--requirepass` and its relations. A word that is itself
/// a flag is not a value, so `--no-auth --port 80` is left alone.
///
/// Generous on purpose: `--key-file /run/keys/tls` loses its path, which
/// costs a reader nothing they needed.
fn mask_flag_values(command: &str) -> String {
    let mut out = String::with_capacity(command.len());
    let mut secret_follows = false;
    for word in command.split(' ') {
        if !out.is_empty() {
            out.push(' ');
        }
        // Runs of spaces are kept as they were.
        if word.is_empty() {
            continue;
        }
        let is_flag = word.starts_with('-');
        if secret_follows && !is_flag {
            out.push_str("[redacted]");
        } else {
            out.push_str(word);
        }
        secret_follows = is_flag
            && !word.contains('=')
            && (name_looks_secret(word) || word.to_ascii_lowercase().contains("pass"));
    }
    out
}

/// The names of a container's environment variables. Never a value.
///
/// Reads `Config.Env` out of the engine's own document, where each entry is
/// `NAME=value`, and keeps what is before the first `=`.
pub fn env_names(raw: &Value) -> Vec<EnvName> {
    let Some(entries) = raw.pointer("/Config/Env").and_then(Value::as_array) else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(Value::as_str)
        .take(MAX_NAMES)
        .filter_map(|entry| {
            let (name, value) = entry.split_once('=').unwrap_or((entry, ""));
            let name = clean_name(name);
            if name.is_empty() {
                return None;
            }
            // The value is looked at for exactly one bit and then dropped.
            let secret_like = name_looks_secret(&name) || has_url_credentials(value);
            Some(EnvName { name, secret_like })
        })
        .collect()
}

/// Whether a variable of this name usually holds a secret.
///
/// By name alone, and generous: the cost of a wrong "yes" is a row drawn as
/// hidden.
pub fn name_looks_secret(name: &str) -> bool {
    const HINTS: &[&str] = &[
        "PASSWORD",
        "PASSWD",
        "PASSPHRASE",
        "SECRET",
        "TOKEN",
        "KEY",
        "CREDENTIAL",
        "AUTH",
        "DSN",
    ];
    let upper = name.to_ascii_uppercase();
    HINTS.iter().any(|hint| upper.contains(hint)) || upper.ends_with("_PASS") || upper == "PASS"
}

/// `scheme://user:password@host/…` — an address that carries its own login.
fn has_url_credentials(value: &str) -> bool {
    let mut rest = value;
    while let Some(at) = rest.find("://") {
        let authority = &rest[at + 3..];
        let end = authority.find(['/', '?', '#', ' ']).unwrap_or(authority.len());
        if authority[..end].contains('@') {
            return true;
        }
        rest = authority;
    }
    false
}

/// A name fit to show: no control characters, and not unboundedly long.
fn clean_name(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(MAX_NAME_CHARS).collect()
}

fn non_empty(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

// ---------------------------------------------------------------------------
// Volumes, images, networks, sizes
// ---------------------------------------------------------------------------

/// The names of the containers for which `uses` holds, sorted.
fn users(containers: &[ContainerSummary], uses: impl Fn(&ContainerSummary) -> bool) -> Vec<String> {
    let mut names: Vec<String> =
        containers.iter().filter(|c| uses(c)).map(|c| c.name().to_string()).collect();
    names.sort();
    names.dedup();
    names
}

/// One named volume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeRow {
    pub name: String,
    pub driver: String,
    /// Nobody named it: it was made for a `VOLUME` line in an image.
    pub anonymous: bool,
    /// The compose project that made it, when one did. This survives
    /// `compose down`, which removes the containers.
    #[serde(default)]
    pub project: Option<String>,
    /// The *keys* of its labels.
    #[serde(default)]
    pub label_keys: Vec<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    /// Bytes, when they have been measured. See `containers.sizes`.
    #[serde(default)]
    pub size: Option<u64>,
    /// The containers that mount it, by name, running or not.
    #[serde(default)]
    pub used_by: Vec<String>,
}

impl VolumeRow {
    /// `sizes` is the last measurement of this engine, when there is one.
    pub fn of(
        volume: &Volume,
        containers: &[ContainerSummary],
        sizes: Option<&SizesView>,
    ) -> VolumeRow {
        VolumeRow {
            name: volume.name.clone(),
            driver: volume.driver.clone(),
            anonymous: volume.is_anonymous(),
            project: volume.labels.get(COMPOSE_PROJECT).and_then(|p| non_empty(p)),
            label_keys: volume.labels.keys().take(MAX_NAMES).map(|k| clean_name(k)).collect(),
            created_at: non_empty(&volume.created_at),
            size: volume.size().or_else(|| sizes.and_then(|s| s.volume(&volume.name))),
            used_by: users(containers, |c| {
                c.mounts
                    .iter()
                    .any(|m| m.kind.eq_ignore_ascii_case("volume") && m.name == volume.name)
            }),
        }
    }
}

/// One image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageRow {
    pub id: String,
    /// Its tags. Empty for a dangling image.
    pub refs: Vec<String>,
    pub size: u64,
    /// Bytes shared with other images, when the engine worked it out.
    #[serde(default)]
    pub shared_size: Option<u64>,
    /// Whether a registry could supply it again. `false` for an image that
    /// was built or loaded on this machine — which a backup has to keep in
    /// full, because nothing else has it.
    pub pullable: bool,
    /// The containers made from it, by name.
    #[serde(default)]
    pub used_by: Vec<String>,
}

impl ImageRow {
    pub fn of(image: &ImageSummary, containers: &[ContainerSummary]) -> ImageRow {
        ImageRow {
            id: image.id.clone(),
            refs: image.tags().map(String::from).collect(),
            size: u64::try_from(image.size).unwrap_or(0),
            shared_size: u64::try_from(image.shared_size).ok(),
            pullable: image.is_pullable(),
            used_by: users(containers, |c| c.image_id == image.id),
        }
    }
}

/// One network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkRow {
    pub id: String,
    pub name: String,
    pub driver: String,
    #[serde(default)]
    pub scope: Option<String>,
    /// `bridge`, `host` or `none`: every engine has them and nobody made
    /// them.
    pub builtin: bool,
    #[serde(default)]
    pub subnets: Vec<String>,
    #[serde(default)]
    pub project: Option<String>,
    /// The containers attached to it, by name.
    #[serde(default)]
    pub containers: Vec<String>,
}

impl NetworkRow {
    pub fn of(network: &Network, containers: &[ContainerSummary]) -> NetworkRow {
        NetworkRow {
            id: network.id.clone(),
            name: network.name.clone(),
            driver: network.driver.clone(),
            scope: non_empty(&network.scope),
            builtin: network.is_builtin(),
            subnets: network.subnets(),
            project: network.labels.get(COMPOSE_PROJECT).and_then(|p| non_empty(p)),
            containers: users(containers, |c| {
                c.network_settings.networks.contains_key(&network.name)
            }),
        }
    }
}

/// The size of one volume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeSize {
    pub name: String,
    /// `None` when the engine did not measure it: a volume on a network
    /// share, or a driver that does not say.
    #[serde(default)]
    pub size: Option<u64>,
}

/// What one container occupies besides its image and volumes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerSize {
    pub id: String,
    /// Bytes it has written outside its volumes. **Not backed up.**
    #[serde(default)]
    pub size_rw: Option<u64>,
    #[serde(default)]
    pub size_root_fs: Option<u64>,
}

/// Every size an engine knows, from one slow call.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizesView {
    /// Bytes of image layers, each counted once however many images share it.
    #[serde(default)]
    pub layers_size: Option<u64>,
    #[serde(default)]
    pub volumes: Vec<VolumeSize>,
    #[serde(default)]
    pub containers: Vec<ContainerSize>,
}

impl SizesView {
    pub fn of(usage: &DiskUsage) -> SizesView {
        SizesView {
            layers_size: u64::try_from(usage.layers_size).ok(),
            volumes: usage
                .volumes
                .iter()
                .map(|v| VolumeSize { name: v.name.clone(), size: v.size() })
                .collect(),
            containers: usage
                .containers
                .iter()
                .map(|c| ContainerSize {
                    id: c.id.clone(),
                    size_rw: u64::try_from(c.size_rw).ok(),
                    size_root_fs: u64::try_from(c.size_root_fs).ok(),
                })
                .collect(),
        }
    }

    /// Bytes in a volume, when it was measured.
    pub fn volume(&self, name: &str) -> Option<u64> {
        self.volumes.iter().find(|v| v.name == name).and_then(|v| v.size)
    }
}

// ---------------------------------------------------------------------------
// Keeping a reply inside a line
// ---------------------------------------------------------------------------

/// Keep the leading rows whose JSON fits in `budget` bytes.
///
/// Returns `true` when some were dropped. Measured on the rows' own JSON, so
/// it holds whatever is in them — a thousand ordinary containers fit, and
/// two hundred with a kilobyte of mounts each are cut where they stop
/// fitting, not at a row count somebody guessed.
pub fn fit<T: Serialize>(rows: &mut Vec<T>, budget: usize) -> bool {
    let mut used = 0usize;
    for (index, row) in rows.iter().enumerate() {
        // A row that will not serialise is counted as filling the budget:
        // it could not have been sent either.
        let size = serde_json::to_vec(row).map(|json| json.len() + 1).unwrap_or(budget);
        used = used.saturating_add(size);
        if used > budget {
            rows.truncate(index);
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Logs
// ---------------------------------------------------------------------------

/// Which of a container's streams a log line came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogStreamKind {
    Stdout,
    Stderr,
    /// The container has a terminal, so there is one merged stream.
    Terminal,
}

/// One line of a container's log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogLine {
    pub stream: LogStreamKind,
    /// The engine's RFC 3339 timestamp, when timestamps were asked for.
    #[serde(default)]
    pub time: Option<String>,
    pub text: String,
}

/// Turns the pieces a log arrives in into lines, and keeps the newest that
/// fit.
///
/// A log does not arrive in lines: it arrives in whatever the engine read
/// from the container, cut wherever a buffer ended, the two streams
/// interleaved. Each stream's unfinished line is kept until its newline
/// comes. A line longer than [`MAX_LOG_LINE_BYTES`] is cut there and marked;
/// when the total passes the budget the **oldest** lines go, because the end
/// of a log is the part anybody asked for.
#[derive(Debug)]
pub struct LogTail {
    budget: usize,
    timestamps: bool,
    partial: [Vec<u8>; 3],
    overlong: [bool; 3],
    lines: VecDeque<(usize, LogLine)>,
    used: usize,
    truncated: bool,
}

impl LogTail {
    /// `budget` is in bytes of JSON; `timestamps` says each line begins with
    /// one, to be split off.
    pub fn new(budget: usize, timestamps: bool) -> LogTail {
        LogTail {
            budget,
            timestamps,
            partial: [Vec::new(), Vec::new(), Vec::new()],
            overlong: [false; 3],
            lines: VecDeque::new(),
            used: 0,
            truncated: false,
        }
    }

    fn slot(source: LogSource) -> (usize, LogStreamKind) {
        match source {
            LogSource::Stdout => (0, LogStreamKind::Stdout),
            LogSource::Stderr => (1, LogStreamKind::Stderr),
            LogSource::Terminal => (2, LogStreamKind::Terminal),
        }
    }

    pub fn push(&mut self, chunk: &LogChunk) {
        let (slot, stream) = Self::slot(chunk.source);
        for piece in chunk.bytes.split_inclusive(|b| *b == b'\n') {
            let (body, ended) = match piece.split_last() {
                Some((b'\n', body)) => (body, true),
                _ => (piece, false),
            };
            let room = MAX_LOG_LINE_BYTES.saturating_sub(self.partial[slot].len());
            if body.len() > room {
                self.overlong[slot] = true;
            }
            self.partial[slot].extend_from_slice(&body[..body.len().min(room)]);
            if ended {
                self.finish_line(slot, stream);
            }
        }
    }

    fn finish_line(&mut self, slot: usize, stream: LogStreamKind) {
        let bytes = std::mem::take(&mut self.partial[slot]);
        let overlong = std::mem::take(&mut self.overlong[slot]);
        let decoded = String::from_utf8_lossy(&bytes);
        let mut text = decoded.trim_end_matches('\r').to_string();
        let mut time = None;
        if self.timestamps {
            if let Some((stamp, rest)) = text.split_once(' ') {
                // 2026-12-10T09:15:02.123456789Z — a digit first, a `T` in it.
                if stamp.starts_with(|c: char| c.is_ascii_digit()) && stamp.contains('T') {
                    time = Some(stamp.to_string());
                    text = rest.to_string();
                }
            }
        }
        if overlong {
            text.push_str(" …");
            self.truncated = true;
        }
        let line = LogLine { stream, time, text };
        let cost = serde_json::to_vec(&line).map(|json| json.len() + 1).unwrap_or(self.budget);
        self.used = self.used.saturating_add(cost);
        self.lines.push_back((cost, line));
        while self.used > self.budget {
            let Some((dropped, _)) = self.lines.pop_front() else {
                break;
            };
            self.used = self.used.saturating_sub(dropped);
            self.truncated = true;
        }
    }

    /// The lines, oldest first, and whether anything was cut or dropped.
    pub fn finish(mut self) -> (Vec<LogLine>, bool) {
        // A last line with no newline is still a line.
        for source in [LogSource::Stdout, LogSource::Stderr, LogSource::Terminal] {
            let (slot, stream) = Self::slot(source);
            if !self.partial[slot].is_empty() {
                self.finish_line(slot, stream);
            }
        }
        (self.lines.into_iter().map(|(_, line)| line).collect(), self.truncated)
    }
}

// ---------------------------------------------------------------------------
// WSL
// ---------------------------------------------------------------------------

/// Whether this process can see WSL at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WslAvailability {
    /// WSL is here. There may still be no distributions.
    Ok,
    /// This is Windows and WSL is not installed.
    NotInstalled,
    /// This process runs as a service account. Distributions are registered
    /// per user, so it sees none of them — whether or not the person at the
    /// keyboard has any.
    ServiceAccount,
    /// This is not Windows.
    NotWindows,
    /// WSL is installed and could not be asked; `reason` says what happened.
    Failed,
}

/// What a distribution is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DistroRunState {
    Running,
    Stopped,
    /// Being installed, converted, exported or removed.
    Busy,
    /// WSL did not say, or said a word this build does not know.
    Unknown,
}

/// What a distribution is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DistroKind {
    /// Somebody's Linux.
    User,
    /// Where a container engine lives. Never exported: exporting it would
    /// stop the engine and every container in it.
    Engine,
}

/// One WSL distribution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DistroRow {
    pub name: String,
    pub state: DistroRunState,
    /// WSL's own word for the state, when it is not simply running or
    /// stopped.
    #[serde(default)]
    pub state_text: Option<String>,
    /// 1 or 2.
    #[serde(default)]
    pub version: Option<u8>,
    /// What a bare `wsl` starts.
    pub default: bool,
    pub kind: DistroKind,
    /// The product an engine distribution belongs to.
    #[serde(default)]
    pub managed_by: Option<String>,
    #[serde(default)]
    pub flavor: Option<String>,
    #[serde(default)]
    pub os_version: Option<String>,
    /// Its virtual disk file.
    #[serde(default)]
    pub disk_path: Option<String>,
    /// The size of that file: an **upper bound** on an export, because a
    /// virtual disk does not shrink when files are deleted from it.
    #[serde(default)]
    pub disk_bytes: Option<u64>,
    #[serde(default)]
    pub default_uid: Option<u32>,
    /// Whether its name is one this application will put on a command line.
    /// WSL made it, so it exists; one that fails WSL's own rule for names
    /// cannot be opened in a terminal or backed up from here.
    pub name_usable: bool,
}

impl DistroRow {
    /// `disk_bytes` is passed in so that building a row reads no file.
    pub fn of(distro: &Distro, disk_bytes: Option<u64>) -> DistroRow {
        let (state, state_text) = match &distro.state {
            Some(DistroState::Running) => (DistroRunState::Running, None),
            Some(DistroState::Stopped) => (DistroRunState::Stopped, None),
            Some(DistroState::Busy(word)) => (DistroRunState::Busy, Some(clean_name(word))),
            Some(DistroState::Other(word)) => (DistroRunState::Unknown, Some(clean_name(word))),
            None => (DistroRunState::Unknown, None),
        };
        let (kind, managed_by) = match distro.role {
            DistroRole::User => (DistroKind::User, None),
            DistroRole::Engine { product } => (DistroKind::Engine, Some(product.to_string())),
        };
        let registered = distro.registered.as_ref();
        DistroRow {
            name: distro.name.clone(),
            state,
            state_text,
            version: distro.generation,
            default: distro.is_default,
            kind,
            managed_by,
            flavor: registered.and_then(|r| r.flavor.clone()),
            os_version: registered.and_then(|r| r.os_version.clone()),
            disk_path: registered
                .and_then(|r| r.disk_path())
                .map(|path| path.to_string_lossy().into_owned()),
            disk_bytes,
            default_uid: registered.and_then(|r| r.default_uid),
            name_usable: DistroName::parse(&distro.name).is_ok(),
        }
    }
}

/// What this machine's WSL can be asked to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WslCapabilityView {
    /// The archive formats `wsl --export` can write here.
    pub export_formats: Vec<String>,
    /// `wsl --manage <name> --set-default-user` exists.
    pub set_default_user: bool,
    /// Output can be asked for as UTF-8.
    pub utf8: bool,
}

impl WslCapabilityView {
    pub fn of(version: Option<WslVersion>) -> WslCapabilityView {
        let capabilities = Capabilities::for_version(version);
        let mut export_formats = vec!["tar".to_string()];
        if capabilities.export_format {
            export_formats.push("tar.gz".to_string());
        }
        if capabilities.export_xz {
            export_formats.push("tar.xz".to_string());
        }
        if capabilities.vhd {
            export_formats.push("vhd".to_string());
        }
        WslCapabilityView {
            export_formats,
            set_default_user: capabilities.set_default_user,
            utf8: capabilities.utf8_output,
        }
    }
}

/// The kernel version from `wsl --version`, when it prints one.
///
/// By position, not by label — the labels are translated. The second line
/// with a dotted number on it is the kernel's.
pub fn kernel_version(version_output: &str) -> Option<String> {
    version_output
        .lines()
        .filter_map(|line| {
            line.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))).find(
                |token| {
                    token.starts_with(|c: char| c.is_ascii_digit())
                        && token.matches('.').count() >= 2
                },
            )
        })
        .nth(1)
        .map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::containers::docker::{discover, TargetOs};
    use crate::containers::wsl::{classify, RegisteredDistro};
    use std::collections::BTreeMap;
    use std::time::Duration;

    /// The secret every test below hides somewhere and then looks for.
    const SECRET: &str = "hunter2-do-not-leak";

    fn inspect() -> ContainerInspect {
        let raw = serde_json::json!({
            "Id": "1111111111111111111111111111111111111111111111111111111111111111",
            "Name": "/shop-db-1",
            "Created": "2026-12-01T08:00:00.000000000Z",
            "Path": "docker-entrypoint.sh",
            "Args": ["postgres", "-c", format!("password={SECRET}")],
            "Image": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "Platform": "linux",
            "State": {"Status": "running", "Running": true, "StartedAt": "2026-12-10T07:00:00Z"},
            "Config": {
                "Image": "postgres:16",
                "Env": [
                    format!("POSTGRES_PASSWORD={SECRET}"),
                    format!("DATABASE_URL=postgres://shop:{SECRET}@db/shop"),
                    format!("MOTD={SECRET}"),
                    "PATH=/usr/local/bin:/usr/bin",
                    "INHERITED"
                ],
                "Labels": {
                    "com.docker.compose.project": "shop",
                    "com.docker.compose.service": "db",
                    "traefik.http.middlewares.auth.basicauth.users": format!("admin:{SECRET}")
                },
                "Tty": false,
                "StopTimeout": 45
            },
            "HostConfig": {
                "AutoRemove": false,
                "NetworkMode": "shop_default",
                "RestartPolicy": {"Name": "unless-stopped", "MaximumRetryCount": 0},
                "PortBindings": {"5432/tcp": [{"HostIp": "127.0.0.1", "HostPort": "5432"}]}
            },
            "Mounts": [
                {"Type": "volume", "Name": "shop_db",
                 "Source": "/var/lib/engine/volumes/shop_db/_data",
                 "Destination": "/var/lib/postgresql/data", "RW": true},
                {"Type": "bind", "Source": "/work/shop/init",
                 "Destination": "/docker-entrypoint-initdb.d", "RW": false}
            ],
            "NetworkSettings": {
                "Networks": {"shop_default": {"IPAddress": "172.20.0.2", "Aliases": ["db"]}}
            }
        });
        ContainerInspect::from_value(raw).expect("a valid inspect document")
    }

    /// The reason this file exists.
    #[test]
    fn nothing_secret_in_a_containers_description_crosses_over() {
        let detail = ContainerDetail::of(&inspect());
        let json = serde_json::to_string(&detail).expect("serialises");
        assert!(!json.contains(SECRET), "a secret reached the wire: {json}");
        assert!(!json.contains("/var/lib/engine"), "a path inside the engine reached the wire");

        // And what a screen needs is all there.
        assert_eq!(detail.name, "shop-db-1");
        assert_eq!(detail.image, "postgres:16");
        assert_eq!(detail.restart_policy.as_deref(), Some("unless-stopped"));
        assert_eq!(detail.stop_timeout_secs, Some(45));
        assert_eq!(detail.project.as_deref(), Some("shop"));
        assert_eq!(detail.service.as_deref(), Some("db"));
        assert_eq!(detail.database, Some(DatabaseKind::Postgres));
        assert_eq!(detail.started_at.as_deref(), Some("2026-12-10T07:00:00Z"));
        assert_eq!(
            detail.ports,
            vec![PortRow {
                ip: "127.0.0.1".into(),
                container_port: 5432,
                host_port: Some(5432),
                protocol: "tcp".into()
            }]
        );
        assert_eq!(detail.networks[0].name, "shop_default");
        assert_eq!(detail.networks[0].ip_address.as_deref(), Some("172.20.0.2"));
        assert_eq!(detail.networks[0].aliases, vec!["db".to_string()]);
        assert!(detail.label_keys.iter().any(|k| k.starts_with("traefik.")));
        // The bind mount's folder is the user's own and is shown; the
        // volume's is the engine's and is not.
        assert_eq!(detail.mounts[0].source, None);
        assert_eq!(detail.mounts[1].source.as_deref(), Some("/work/shop/init"));
    }

    #[test]
    fn environment_variables_are_names_with_a_hint_and_never_values() {
        let names = env_names(&inspect().raw);
        let seen: Vec<(&str, bool)> =
            names.iter().map(|e| (e.name.as_str(), e.secret_like)).collect();
        assert_eq!(
            seen,
            vec![
                ("POSTGRES_PASSWORD", true),
                // Not by its name: by the login inside its value.
                ("DATABASE_URL", true),
                // A secret under an innocent name is exactly why no value is
                // ever sent, hint or no hint.
                ("MOTD", false),
                ("PATH", false),
                ("INHERITED", false),
            ]
        );
        for name in ["API_KEY", "GITHUB_TOKEN", "AWS_SECRET_ACCESS_KEY", "SMTP_PASS", "pgpassword"]
        {
            assert!(name_looks_secret(name), "{name}");
        }
        for name in ["PATH", "LANG", "NODE_ENV", "PASSIVE_MODE", "TZ"] {
            assert!(!name_looks_secret(name), "{name}");
        }
        // A document with no environment at all is not an error.
        assert!(env_names(&serde_json::json!({"Config": {"Env": null}})).is_empty());
        assert!(env_names(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn a_command_line_is_redacted_and_then_cut() {
        let detail = ContainerDetail::of(&inspect());
        assert!(detail.command.starts_with("docker-entrypoint.sh postgres"), "{}", detail.command);
        assert!(!detail.command.contains(SECRET));

        let long = format!("serve {}", "x".repeat(500));
        let shown = display_command(&long);
        assert_eq!(shown.chars().count(), COMMAND_DISPLAY_CHARS + 1);
        assert!(shown.ends_with('…'));
        // A newline in a command would otherwise be a second line in a table.
        assert_eq!(display_command("sh -c\n'echo hi'"), "sh -c 'echo hi'");
    }

    #[test]
    fn a_secret_given_as_the_word_after_a_flag_is_masked_too() {
        for (command, secret) in [
            ("redis-server --requirepass hunter2-is-here --appendonly yes", "hunter2-is-here"),
            ("mysqld --password hunter2-is-here", "hunter2-is-here"),
            ("serve --api-token   abcdef123456 --port 80", "abcdef123456"),
            ("serve --auth-secret=abcdef123456", "abcdef123456"),
            ("minio server --secret-key abcdef123456 /data", "abcdef123456"),
        ] {
            let shown = display_command(command);
            assert!(!shown.contains(secret), "{command:?} was shown as {shown:?}");
        }
        // What is not a secret is left to be read.
        let shown = display_command("redis-server --requirepass hunter2 --appendonly yes");
        assert!(shown.starts_with("redis-server --requirepass "), "{shown}");
        assert!(shown.ends_with("--appendonly yes"), "{shown}");
        assert_eq!(display_command("nginx -g 'daemon off;'"), "nginx -g 'daemon off;'");
        assert_eq!(display_command("postgres -p 5433"), "postgres -p 5433");
        // A flag that is the last word has nothing after it to mask, and one
        // followed by another flag was given no value.
        assert_eq!(display_command("serve --password"), "serve --password");
        assert_eq!(display_command("serve --no-auth --port 80"), "serve --no-auth --port 80");
    }

    fn summary(json: serde_json::Value) -> ContainerSummary {
        serde_json::from_value(json).expect("a container row")
    }

    fn two_containers() -> Vec<ContainerSummary> {
        vec![
            summary(serde_json::json!({
                "Id": "1111111111111111111111111111111111111111111111111111111111111111",
                "Names": ["/shop-web-1"],
                "Image": "example/web:2",
                "ImageID": "sha256:aaaa",
                "Command": "nginx -g 'daemon off;'",
                "Created": 1796860000,
                "State": "running",
                "Status": "Up 2 hours",
                "Ports": [
                    {"IP": "0.0.0.0", "PrivatePort": 80, "PublicPort": 8080, "Type": "tcp"},
                    {"IP": "0.0.0.0", "PrivatePort": 80, "PublicPort": 8080, "Type": "tcp"},
                    {"PrivatePort": 443, "Type": "tcp"}
                ],
                "Labels": {
                    "com.docker.compose.project": "shop",
                    "com.docker.compose.service": "web",
                    "com.docker.compose.project.working_dir": "/work/shop",
                    "com.docker.compose.project.config_files": "/work/shop/compose.yaml",
                    "secret.label": SECRET
                },
                "Mounts": [{"Type": "volume", "Name": "shop_assets",
                            "Source": "/var/lib/engine/volumes/shop_assets/_data",
                            "Destination": "/srv", "RW": true}],
                "NetworkSettings": {"Networks": {"shop_default": {"IPAddress": "172.20.0.3"}}}
            })),
            summary(serde_json::json!({
                "Id": "2222222222222222222222222222222222222222222222222222222222222222",
                "Names": ["/scratch"],
                "Image": "redis:7",
                "ImageID": "sha256:bbbb",
                "Command": format!("redis-server password={SECRET}"),
                "Created": 1796850000,
                "State": "exited",
                "Status": "Exited (0) 6 hours ago",
                "Ports": null,
                "Labels": null,
                "Mounts": null
            })),
        ]
    }

    #[test]
    fn a_container_row_carries_what_a_list_shows_and_no_label_at_all() {
        let containers = two_containers();
        let rows: Vec<ContainerRow> = containers.iter().map(ContainerRow::of).collect();
        let json = serde_json::to_string(&rows).expect("serialises");
        assert!(!json.contains(SECRET), "a secret reached the wire: {json}");
        assert!(!json.contains("secret.label"), "label keys are not in a list row");
        assert!(!json.contains("/var/lib/engine"));

        let web = &rows[0];
        assert_eq!(web.name, "shop-web-1");
        assert_eq!(web.project.as_deref(), Some("shop"));
        assert_eq!(web.service.as_deref(), Some("web"));
        assert_eq!(web.ports.len(), 2, "the duplicate published port is listed once");
        assert_eq!(web.ports[0].host_port, Some(8080));
        assert_eq!(web.ports[1].host_port, None, "exposed, not published");
        assert_eq!(web.mounts[0].name.as_deref(), Some("shop_assets"));
        assert_eq!(web.mounts[0].source, None);
        assert_eq!(web.networks, vec!["shop_default".to_string()]);
        assert_eq!(web.database, None);

        let scratch = &rows[1];
        assert_eq!(scratch.state, "exited");
        assert_eq!(scratch.database, Some(DatabaseKind::Redis));
        assert_eq!(scratch.project, None);
        assert!(scratch.command.starts_with("redis-server"), "{}", scratch.command);

        let projects = project_rows(&containers);
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].name, "shop");
        assert_eq!(projects[0].services, vec!["web".to_string()]);
        assert_eq!(projects[0].running, 1);
        assert_eq!(projects[0].config_files, vec!["/work/shop/compose.yaml".to_string()]);
    }

    #[test]
    fn volumes_images_and_networks_say_who_uses_them() {
        let containers = two_containers();
        let volume: Volume = serde_json::from_value(serde_json::json!({
            "Name": "shop_assets", "Driver": "local",
            "Mountpoint": "/var/lib/engine/volumes/shop_assets/_data",
            "Labels": {"com.docker.compose.project": "shop", "note": SECRET},
            "CreatedAt": "2026-11-30T10:00:00Z"
        }))
        .expect("a volume");
        let sizes = SizesView {
            layers_size: Some(10),
            volumes: vec![VolumeSize { name: "shop_assets".into(), size: Some(4096) }],
            containers: Vec::new(),
        };
        let row = VolumeRow::of(&volume, &containers, Some(&sizes));
        let json = serde_json::to_string(&row).expect("serialises");
        assert!(!json.contains(SECRET) && !json.contains("/var/lib/engine"), "{json}");
        assert_eq!(row.project.as_deref(), Some("shop"));
        assert_eq!(row.used_by, vec!["shop-web-1".to_string()]);
        assert_eq!(row.size, Some(4096), "the last measurement fills in the size");
        assert!(!row.anonymous);
        assert_eq!(VolumeRow::of(&volume, &containers, None).size, None);

        let image: ImageSummary = serde_json::from_value(serde_json::json!({
            "Id": "sha256:bbbb", "RepoTags": ["redis:7", "<none>:<none>"],
            "RepoDigests": [], "Size": 120, "SharedSize": -1
        }))
        .expect("an image");
        let row = ImageRow::of(&image, &containers);
        assert_eq!(row.refs, vec!["redis:7".to_string()]);
        assert!(!row.pullable, "no registry digest: it cannot be pulled again");
        assert_eq!(row.shared_size, None, "-1 is the engine's `not worked out`");
        assert_eq!(row.used_by, vec!["scratch".to_string()]);

        let network: Network = serde_json::from_value(serde_json::json!({
            "Id": "n1", "Name": "shop_default", "Driver": "bridge", "Scope": "local",
            "Labels": {"com.docker.compose.project": "shop"},
            "IPAM": {"Config": [{"Subnet": "172.20.0.0/16"}]}
        }))
        .expect("a network");
        let row = NetworkRow::of(&network, &containers);
        assert_eq!(row.containers, vec!["shop-web-1".to_string()]);
        assert_eq!(row.subnets, vec!["172.20.0.0/16".to_string()]);
        assert_eq!(row.scope.as_deref(), Some("local"));
        assert!(!row.builtin);
    }

    #[test]
    fn a_list_is_cut_where_it_stops_fitting_and_says_so() {
        let mut rows: Vec<String> = (0..100).map(|i| format!("row-{i:03}")).collect();
        // Each is nine bytes of JSON and a separator.
        assert!(!fit(&mut rows, 100 * 10));
        assert_eq!(rows.len(), 100);
        assert!(fit(&mut rows, 55));
        assert_eq!(rows.len(), 5);
        let mut empty: Vec<String> = Vec::new();
        assert!(!fit(&mut empty, 0));
    }

    fn chunk(source: LogSource, text: &str) -> LogChunk {
        LogChunk { source, bytes: text.as_bytes().to_vec() }
    }

    #[test]
    fn a_log_arriving_in_pieces_comes_out_in_lines() {
        let mut tail = LogTail::new(LOG_BUDGET, false);
        tail.push(&chunk(LogSource::Stdout, "listening on "));
        tail.push(&chunk(LogSource::Stderr, "warning: slow\r\n"));
        tail.push(&chunk(LogSource::Stdout, "8080\nready\nhalf a li"));
        tail.push(&chunk(LogSource::Stdout, "ne"));
        let (lines, truncated) = tail.finish();
        assert!(!truncated);
        let seen: Vec<(LogStreamKind, &str)> =
            lines.iter().map(|l| (l.stream, l.text.as_str())).collect();
        assert_eq!(
            seen,
            vec![
                (LogStreamKind::Stderr, "warning: slow"),
                (LogStreamKind::Stdout, "listening on 8080"),
                (LogStreamKind::Stdout, "ready"),
                (LogStreamKind::Stdout, "half a line"),
            ]
        );
    }

    #[test]
    fn a_log_tail_splits_off_timestamps_only_when_asked() {
        let line = "2026-12-10T09:15:02.123456789Z GET /health 200\n";
        let mut with = LogTail::new(LOG_BUDGET, true);
        with.push(&chunk(LogSource::Terminal, line));
        // A line that does not start with a timestamp keeps its first word.
        with.push(&chunk(LogSource::Terminal, "panic: at the disco\n"));
        let (lines, _) = with.finish();
        assert_eq!(lines[0].time.as_deref(), Some("2026-12-10T09:15:02.123456789Z"));
        assert_eq!(lines[0].text, "GET /health 200");
        assert_eq!(lines[1].time, None);
        assert_eq!(lines[1].text, "panic: at the disco");

        let mut without = LogTail::new(LOG_BUDGET, false);
        without.push(&chunk(LogSource::Terminal, line));
        let (lines, _) = without.finish();
        assert_eq!(lines[0].time, None);
        assert!(lines[0].text.starts_with("2026-12-10T"));
    }

    #[test]
    fn a_log_tail_keeps_the_newest_lines_that_fit_and_admits_dropping() {
        let mut tail = LogTail::new(400, false);
        for i in 0..100 {
            tail.push(&chunk(LogSource::Stdout, &format!("line number {i:03}\n")));
        }
        let (lines, truncated) = tail.finish();
        assert!(truncated);
        assert!(lines.len() < 100 && !lines.is_empty());
        assert_eq!(lines.last().map(|l| l.text.as_str()), Some("line number 099"));
        let json = serde_json::to_vec(&lines).expect("serialises");
        assert!(json.len() <= 400 + 2, "{} bytes", json.len());

        // One enormous line is cut, marked, and does not take the rest with it.
        let mut tail = LogTail::new(LOG_BUDGET, false);
        tail.push(&chunk(LogSource::Stdout, &"x".repeat(MAX_LOG_LINE_BYTES * 3)));
        tail.push(&chunk(LogSource::Stdout, "\nafter\n"));
        let (lines, truncated) = tail.finish();
        assert!(truncated);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].text.ends_with(" …"));
        assert!(lines[0].text.len() <= MAX_LOG_LINE_BYTES + 8);
        assert_eq!(lines[1].text, "after");
    }

    #[test]
    fn a_log_line_that_is_not_text_does_not_stop_the_tail() {
        let mut tail = LogTail::new(LOG_BUDGET, false);
        tail.push(&LogChunk {
            source: LogSource::Stdout,
            bytes: vec![0xff, 0xfe, b'o', b'k', b'\n'],
        });
        let (lines, _) = tail.finish();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].text.ends_with("ok"));
    }

    fn candidates(env: &[(&str, &str)]) -> Vec<Candidate> {
        let env: BTreeMap<String, String> =
            env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        // A home that does not exist: only the environment and the
        // well-known addresses can produce candidates.
        let home = std::env::temp_dir().join(format!("sb-view-{}", uuid::Uuid::new_v4().simple()));
        discover(&env, &home, TargetOs::Linux).candidates
    }

    #[test]
    fn an_engine_is_reported_as_what_happened_when_it_was_asked() {
        let found = candidates(&[("DOCKER_HOST", "tcp://127.0.0.1:2375")]);
        let first = &found[0];
        let unprobed = EngineSummary::unprobed(first, true);
        assert_eq!(unprobed.endpoint, "tcp://127.0.0.1:2375");
        assert_eq!(unprobed.status, EngineStatus::NotRunning);
        assert!(unprobed.current);

        let version: EngineVersion = serde_json::from_value(serde_json::json!({
            "Version": "27.5.1", "ApiVersion": "1.47", "Os": "linux", "Arch": "amd64",
            "Platform": {"Name": "Kiri"}
        }))
        .expect("a version");
        let ok = unprobed.clone().answered(&version, ApiVersion { major: 1, minor: 47 });
        assert_eq!(ok.status, EngineStatus::Ok);
        assert_eq!(ok.product, EngineProduct::Kiri, "the engine's own name beats the guess");
        assert_eq!(ok.product_label, "Kiri");
        assert_eq!(ok.api_version.as_deref(), Some("1.47"));
        assert_eq!(ok.version.as_deref(), Some("27.5.1"));

        let off = unprobed.clone().failed(&EngineError::NotRunning {
            endpoint: "tcp://127.0.0.1:2375".into(),
            detail: "os error 111".into(),
        });
        assert_eq!(off.status, EngineStatus::NotRunning);
        assert!(off.reason.as_deref().is_some_and(|r| r.contains("not running")));

        let denied = unprobed
            .clone()
            .failed(&EngineError::PermissionDenied { endpoint: "x".into(), hint: "y".into() });
        assert_eq!(denied.status, EngineStatus::PermissionDenied);

        let old = unprobed.clone().failed(&EngineError::ApiTooOld {
            endpoint: "x".into(),
            found: "1.24".into(),
            minimum: ApiVersion { major: 1, minor: 40 },
        });
        assert_eq!(old.status, EngineStatus::Unsupported);

        let slow = unprobed
            .failed(&EngineError::Timeout { what: "asking".into(), after: Duration::from_secs(3) });
        assert_eq!(slow.status, EngineStatus::Error);
    }

    #[test]
    fn a_refused_address_is_listed_with_the_reason_it_was_refused() {
        let found = candidates(&[("DOCKER_HOST", "ssh://me@elsewhere")]);
        let refused = EngineSummary::unprobed(&found[0], true);
        assert_eq!(refused.status, EngineStatus::Unsupported);
        assert_eq!(refused.endpoint, "ssh://me@elsewhere");
        assert!(refused.reason.as_deref().is_some_and(|r| r.contains("SSH")), "{refused:?}");
    }

    #[test]
    fn a_distribution_row_says_whose_it_is_and_how_big_its_disk_is() {
        let registered = RegisteredDistro {
            guid: "{1}".into(),
            name: "Ubuntu".into(),
            base_path: Some(r"\\?\C:\Users\me\AppData\Local\wsl\{1}".into()),
            vhd_file_name: None,
            generation: Some(2),
            default_uid: Some(1000),
            flavor: Some("ubuntu".into()),
            os_version: Some("24.04".into()),
            is_default: true,
        };
        let distro = Distro {
            name: "Ubuntu".into(),
            role: classify("Ubuntu"),
            state: Some(DistroState::Running),
            generation: Some(2),
            is_default: true,
            registered: Some(registered),
        };
        let row = DistroRow::of(&distro, Some(42));
        assert_eq!(row.kind, DistroKind::User);
        assert_eq!(row.state, DistroRunState::Running);
        assert_eq!(row.disk_bytes, Some(42));
        assert_eq!(row.disk_path.as_deref(), Some(r"C:\Users\me\AppData\Local\wsl\{1}\ext4.vhdx"));
        assert_eq!(row.default_uid, Some(1000));
        assert!(row.default && row.name_usable);

        let engine = Distro {
            name: "docker-desktop".into(),
            role: classify("docker-desktop"),
            state: Some(DistroState::Busy("Installing".into())),
            generation: Some(2),
            is_default: false,
            registered: None,
        };
        let row = DistroRow::of(&engine, None);
        assert_eq!(row.kind, DistroKind::Engine);
        assert_eq!(row.managed_by.as_deref(), Some("Docker Desktop"));
        assert_eq!(row.state, DistroRunState::Busy);
        assert_eq!(row.state_text.as_deref(), Some("Installing"));

        let odd = Distro {
            name: "my distro".into(),
            role: DistroRole::User,
            state: None,
            generation: None,
            is_default: false,
            registered: None,
        };
        let row = DistroRow::of(&odd, None);
        assert_eq!(row.state, DistroRunState::Unknown);
        assert!(!row.name_usable, "a name with a space cannot go on a command line");
    }

    #[test]
    fn capabilities_follow_the_wsl_version() {
        let new = WslCapabilityView::of(Some(WslVersion::new(2, 6, 2)));
        assert_eq!(new.export_formats, vec!["tar", "tar.gz", "tar.xz", "vhd"]);
        assert!(new.set_default_user && new.utf8);
        // The WSL that came with Windows has no version to report.
        let inbox = WslCapabilityView::of(None);
        assert_eq!(inbox.export_formats, vec!["tar"]);
        assert!(!inbox.set_default_user && !inbox.utf8);
    }

    #[test]
    fn the_kernel_version_is_found_by_position_whatever_the_labels_say() {
        let english = "WSL version: 2.6.2.0\nKernel version: 6.6.87.2-1\nWSLg version: 1.0.66\n";
        assert_eq!(kernel_version(english).as_deref(), Some("6.6.87.2-1"));
        let swedish = "WSL-version: 2.6.2.0\nKernelversion: 6.6.87.2-1\n";
        assert_eq!(kernel_version(swedish).as_deref(), Some("6.6.87.2-1"));
        assert_eq!(kernel_version("Usage: wsl.exe [Argument]"), None);
        assert_eq!(kernel_version(""), None);
    }
}
