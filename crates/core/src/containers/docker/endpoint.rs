//! Where a Docker engine listens, and how to find out.
//!
//! # Why this is its own file
//!
//! Because it is the part that has to be right on a machine we have never
//! seen, and the only part that can be tested exhaustively without an engine:
//! it is a function of some environment variables, a home directory and an
//! operating system. Nothing in here opens a socket.
//!
//! # The order
//!
//! The same one the `docker` command uses, because the whole point is to land
//! on the engine the user means when they type `docker ps`:
//!
//! 1. `DOCKER_CONTEXT` — a context *name*. It beats `DOCKER_HOST`.
//! 2. `DOCKER_HOST` — an address.
//! 3. `currentContext` in the Docker config file.
//! 4. The platform's default address.
//!
//! and then, unlike the `docker` command, every other engine that can be
//! named: the other contexts, and the well-known addresses of the engines
//! people actually run. A machine with two engines has two sets of
//! containers, and which one to back up is the user's decision to make from a
//! list, not ours to make by precedence.
//!
//! # What is refused, and why it is not simply hidden
//!
//! A context that points at another machine, or needs TLS client
//! certificates, or tunnels through SSH, is real and the user knows it is
//! there. Leaving it out of the list reads as a bug. So it is listed, with
//! its [`EndpointError`] saying in a sentence why superbackup will not use it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The TCP port a Docker engine listens on when nobody said otherwise and
/// there is no TLS.
const DEFAULT_TCP_PORT: u16 = 2375;

/// One address an engine can be reached at.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Endpoint {
    /// A Windows named pipe, as a path Windows accepts: `\\.\pipe\name`.
    NamedPipe { path: String },
    /// A Unix domain socket.
    Unix { path: PathBuf },
    /// Plain HTTP to this machine. Never another one; see [`Endpoint::parse`].
    Tcp { host: String, port: u16 },
}

/// Why an address cannot be used.
///
/// Every variant is a complete sentence when displayed, because these are
/// shown beside the engine in the list.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EndpointError {
    #[error("{0:?} is not a Docker address superbackup understands")]
    Malformed(String),

    /// A scheme we know and have decided not to speak.
    #[error("{reason}")]
    Unsupported { scheme: String, reason: String },

    /// Right scheme, wrong operating system.
    #[error("{reason}")]
    WrongPlatform { reason: String },
}

impl Endpoint {
    /// Parse the address forms Docker uses.
    ///
    /// `npipe:////./pipe/name` (and the shorter `npipe://./pipe/name`, which
    /// the CLI also accepts), `unix:///path/to.sock`, and `tcp://host:port`.
    ///
    /// # Only this machine
    ///
    /// `tcp://` is accepted for loopback addresses and refused for anything
    /// else. A remote engine means the volumes of somebody's server crossing
    /// the network unencrypted, and a laptop able to stop them; neither is
    /// something to enable by parsing a string generously.
    pub fn parse(address: &str) -> Result<Endpoint, EndpointError> {
        let address = address.trim();
        let Some((scheme, rest)) = address.split_once("://") else {
            return Err(EndpointError::Malformed(address.to_string()));
        };
        match scheme.to_ascii_lowercase().as_str() {
            "npipe" => parse_pipe(address, rest),
            "unix" => {
                if rest.is_empty() || !rest.starts_with('/') {
                    return Err(EndpointError::Malformed(address.to_string()));
                }
                Ok(Endpoint::Unix { path: PathBuf::from(rest) })
            }
            "tcp" => parse_tcp(address, rest),
            "ssh" => Err(EndpointError::Unsupported {
                scheme: "ssh".into(),
                reason: "This Docker context connects to another machine over SSH. Superbackup \
                         backs up containers on this computer only; run it on that machine \
                         instead."
                    .into(),
            }),
            "http" | "https" => Err(EndpointError::Unsupported {
                scheme: scheme.to_ascii_lowercase(),
                reason: "This Docker address is a web address. Superbackup talks to an engine \
                         through its local pipe or socket only."
                    .into(),
            }),
            other => Err(EndpointError::Unsupported {
                scheme: other.to_string(),
                reason: format!(
                    "Superbackup does not know how to reach a Docker engine at a {other}:// \
                     address."
                ),
            }),
        }
    }

    /// The address in the form Docker writes it, for display and for
    /// `docker --host`.
    pub fn url(&self) -> String {
        match self {
            Endpoint::NamedPipe { path } => {
                // `\\.\pipe\kiri` is written `npipe:////./pipe/kiri`.
                format!("npipe://{}", path.replace('\\', "/"))
            }
            Endpoint::Unix { path } => format!("unix://{}", path.display()),
            Endpoint::Tcp { host, port } => {
                if host.contains(':') {
                    format!("tcp://[{host}]:{port}")
                } else {
                    format!("tcp://{host}:{port}")
                }
            }
        }
    }
}

impl std::fmt::Display for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.url())
    }
}

/// `////./pipe/name`, `//./pipe/name` or `./pipe/name`, in either slash.
fn parse_pipe(address: &str, rest: &str) -> Result<Endpoint, EndpointError> {
    let unified = rest.replace('\\', "/");
    let trimmed = unified.trim_start_matches('/');
    let Some(name) = trimmed.strip_prefix("./pipe/") else {
        return Err(EndpointError::Malformed(address.to_string()));
    };
    // A pipe name is one path segment in practice. Docker's are, and a name
    // with further separators or a dot-segment is more likely a mistake or
    // mischief than an engine.
    let acceptable = !name.is_empty()
        && name.len() <= 200
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && name != "."
        && name != "..";
    if !acceptable {
        return Err(EndpointError::Malformed(address.to_string()));
    }
    Ok(Endpoint::NamedPipe { path: format!(r"\\.\pipe\{name}") })
}

fn parse_tcp(address: &str, rest: &str) -> Result<Endpoint, EndpointError> {
    // Anything after the authority is not part of an engine address.
    let authority = rest.split('/').next().unwrap_or_default();
    if authority.is_empty() {
        return Err(EndpointError::Malformed(address.to_string()));
    }
    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        // `[::1]:2375`
        let Some((host, after)) = bracketed.split_once(']') else {
            return Err(EndpointError::Malformed(address.to_string()));
        };
        (host, after.strip_prefix(':'))
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    let port = match port {
        None | Some("") => DEFAULT_TCP_PORT,
        Some(text) => {
            text.parse::<u16>().map_err(|_| EndpointError::Malformed(address.to_string()))?
        }
    };
    if host.is_empty() || port == 0 {
        return Err(EndpointError::Malformed(address.to_string()));
    }
    if !is_loopback(host) {
        return Err(EndpointError::Unsupported {
            scheme: "tcp".into(),
            reason: format!(
                "This Docker address is another machine ({host}). Superbackup backs up \
                 containers on this computer only; run it on that machine instead."
            ),
        });
    }
    Ok(Endpoint::Tcp { host: host.to_string(), port })
}

/// Is this host name this machine, without asking a resolver?
///
/// Deliberately not a DNS lookup: a name that *resolves* to loopback today is
/// not a promise about tomorrow, and discovery must not touch the network.
fn is_loopback(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.is_loopback(),
        Err(_) => false,
    }
}

// ---------------------------------------------------------------------------
// Whose engine is it
// ---------------------------------------------------------------------------

/// The product behind an address, as far as it can be told without asking.
///
/// Used for the label in the engine list and to decide whether superbackup
/// knows how to offer "start it". A guess from names, and labelled as one:
/// when the engine answers, its own `/version` is the authority
/// ([`EngineProduct::from_platform_name`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineProduct {
    DockerDesktop,
    DockerEngine,
    Kiri,
    RancherDesktop,
    Podman,
    Colima,
    OrbStack,
    Unknown,
}

impl EngineProduct {
    /// What to call it. "Kiri" here is the name of a detected product, the
    /// same way "Docker Desktop" is — not a claim about this application.
    pub fn label(self) -> &'static str {
        match self {
            Self::DockerDesktop => "Docker Desktop",
            Self::DockerEngine => "Docker Engine",
            Self::Kiri => "Kiri",
            Self::RancherDesktop => "Rancher Desktop",
            Self::Podman => "Podman",
            Self::Colima => "Colima",
            Self::OrbStack => "OrbStack",
            Self::Unknown => "Docker-compatible engine",
        }
    }

    /// Guess from a context's name and description and the address.
    pub fn guess(context: Option<&str>, description: Option<&str>, address: &str) -> Self {
        let haystack =
            format!("{} {} {}", context.unwrap_or(""), description.unwrap_or(""), address)
                .to_ascii_lowercase();
        // Most specific first: "docker" appears in nearly all of them.
        if haystack.contains("kiri") {
            Self::Kiri
        } else if haystack.contains("orbstack") {
            Self::OrbStack
        } else if haystack.contains("colima") {
            Self::Colima
        } else if haystack.contains("rancher") || haystack.contains("/.rd/") {
            Self::RancherDesktop
        } else if haystack.contains("podman") {
            Self::Podman
        } else if haystack.contains("desktop") {
            Self::DockerDesktop
        } else if haystack.contains("docker") {
            Self::DockerEngine
        } else {
            Self::Unknown
        }
    }

    /// From `Platform.Name` in the engine's own `/version` reply.
    pub fn from_platform_name(name: &str) -> Self {
        Self::guess(None, Some(name), "")
    }
}

// ---------------------------------------------------------------------------
// Discovery
// ---------------------------------------------------------------------------

/// The operating system discovery is being done *for*.
///
/// A parameter, not `cfg!`, so that the macOS rules are tested on the Windows
/// machine this was written on and the Windows rules on the Linux runner in
/// CI. Every one of this project's "works on my machine" bugs came from a
/// branch that only one platform compiled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetOs {
    Windows,
    Linux,
    MacOs,
}

impl TargetOs {
    /// The one this build runs on.
    pub fn host() -> TargetOs {
        if cfg!(windows) {
            TargetOs::Windows
        } else if cfg!(target_os = "macos") {
            TargetOs::MacOs
        } else {
            TargetOs::Linux
        }
    }
}

/// How a candidate was found. Also its rank: earlier variants win.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// `DOCKER_CONTEXT`.
    EnvContext,
    /// `DOCKER_HOST`.
    EnvHost,
    /// `currentContext` in the config file.
    CurrentContext,
    /// A context that exists but is not the current one.
    OtherContext,
    /// An address engines are known to use, tried without being told.
    WellKnown,
}

/// One place an engine might be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// What to call it in a list: the context name, or the product.
    pub label: String,
    pub source: Source,
    /// The context this came from, when it came from one. `docker --context`
    /// needs it; a job only keeps it for display.
    pub context: Option<String>,
    pub description: Option<String>,
    /// The address as written, before parsing — kept so a refused candidate
    /// can still show what it was.
    pub address: String,
    pub endpoint: Result<Endpoint, EndpointError>,
    pub product: EngineProduct,
}

/// Everything discovery found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Discovery {
    /// In rank order; the first is the engine `docker` itself would use.
    /// Deduplicated by address, so an engine reachable both as the current
    /// context and at a well-known pipe appears once, under its better name.
    pub candidates: Vec<Candidate>,
    /// Things that went wrong while looking that are worth a line in
    /// `doctor`: an unreadable config file, a context named by the
    /// environment that does not exist.
    pub notes: Vec<String>,
}

impl Discovery {
    /// The engine the `docker` command would talk to, if it is one we can.
    pub fn preferred(&self) -> Option<&Candidate> {
        self.candidates.first()
    }

    /// The candidates superbackup is able to connect to.
    pub fn usable(&self) -> impl Iterator<Item = (&Candidate, &Endpoint)> {
        self.candidates.iter().filter_map(|c| c.endpoint.as_ref().ok().map(|e| (c, e)))
    }
}

/// The `Endpoints.docker` part of a context's `meta.json`.
#[derive(Debug, Default, Deserialize)]
struct ContextDockerEndpoint {
    #[serde(rename = "Host", default)]
    host: String,
    #[serde(rename = "SkipTLSVerify", default)]
    skip_tls_verify: bool,
}

#[derive(Debug, Default, Deserialize)]
struct ContextEndpoints {
    #[serde(default)]
    docker: ContextDockerEndpoint,
}

#[derive(Debug, Default, Deserialize)]
struct ContextMetadata {
    #[serde(rename = "Description", default)]
    description: Option<String>,
}

/// A context's `meta.json`. `Metadata` carries whatever the product that made
/// it wanted to keep there, so everything unknown is ignored.
#[derive(Debug, Default, Deserialize)]
struct ContextMeta {
    #[serde(rename = "Name", default)]
    name: String,
    #[serde(rename = "Metadata", default)]
    metadata: ContextMetadata,
    #[serde(rename = "Endpoints", default)]
    endpoints: ContextEndpoints,
}

#[derive(Debug, Default, Deserialize)]
struct DockerConfigFile {
    #[serde(rename = "currentContext", default)]
    current_context: Option<String>,
}

/// A context as read from disk.
#[derive(Debug, Clone)]
struct StoredContext {
    name: String,
    description: Option<String>,
    host: String,
    /// The context has TLS material beside it, or asks to skip verification.
    /// Either way it is not a plain local socket.
    tls: bool,
}

/// Find every engine that can be named from this environment.
///
/// `env` is the process environment as a map — passed in so tests state
/// exactly what is set instead of inheriting whatever the developer's shell
/// had. `home` is the user's home directory.
///
/// Reads `config.json` and the context store under it; touches nothing else,
/// and opens no socket. Whether anything *answers* at these addresses is the
/// client's business.
pub fn discover(env: &BTreeMap<String, String>, home: &Path, os: TargetOs) -> Discovery {
    let mut out = Discovery::default();
    let var = |name: &str| env.get(name).map(|v| v.trim()).filter(|v| !v.is_empty());

    let config_dir = match var("DOCKER_CONFIG") {
        Some(dir) => PathBuf::from(dir),
        None => home.join(".docker"),
    };
    let contexts = read_contexts(&config_dir, &mut out.notes);
    let tls_env = var("DOCKER_TLS_VERIFY").is_some() || var("DOCKER_TLS").is_some();

    // 1. DOCKER_CONTEXT. A name, and it beats DOCKER_HOST.
    let mut named: Vec<(Source, String)> = Vec::new();
    if let Some(name) = var("DOCKER_CONTEXT") {
        named.push((Source::EnvContext, name.to_string()));
    }

    // 2. DOCKER_HOST. An address, used as it stands.
    let env_host = var("DOCKER_HOST").map(str::to_string);

    // 3. currentContext.
    match read_current_context(&config_dir) {
        Ok(Some(name)) => named.push((Source::CurrentContext, name)),
        Ok(None) => {}
        Err(note) => out.notes.push(note),
    }

    let push = |candidate: Candidate, list: &mut Vec<Candidate>| {
        // Deduplicate on the parsed address when there is one, so the two
        // spellings of the same pipe are one engine.
        let key = |c: &Candidate| match &c.endpoint {
            Ok(endpoint) => endpoint.url(),
            Err(_) => c.address.clone(),
        };
        let this = key(&candidate);
        if !list.iter().any(|existing| key(existing) == this) {
            list.push(candidate);
        }
    };

    let mut candidates = Vec::new();
    let mut seen_context_names: Vec<String> = Vec::new();

    let from_context = |context: &StoredContext, source: Source| Candidate {
        label: context.name.clone(),
        source,
        context: Some(context.name.clone()),
        description: context.description.clone(),
        address: context.host.clone(),
        endpoint: if context.tls && context.host.to_ascii_lowercase().starts_with("tcp://") {
            Err(tls_refusal())
        } else {
            Endpoint::parse(&context.host).and_then(|e| check_platform(e, os))
        },
        product: EngineProduct::guess(
            Some(&context.name),
            context.description.as_deref(),
            &context.host,
        ),
    };

    let mut env_host_placed = false;
    let mut place_env_host = |list: &mut Vec<Candidate>| {
        if env_host_placed {
            return;
        }
        env_host_placed = true;
        if let Some(address) = &env_host {
            let endpoint = if tls_env && address.to_ascii_lowercase().starts_with("tcp://") {
                Err(tls_refusal())
            } else {
                Endpoint::parse(address).and_then(|e| check_platform(e, os))
            };
            push(
                Candidate {
                    label: "DOCKER_HOST".to_string(),
                    source: Source::EnvHost,
                    context: None,
                    description: None,
                    address: address.clone(),
                    endpoint,
                    product: EngineProduct::guess(None, None, address),
                },
                list,
            );
        }
    };

    for (source, name) in &named {
        // DOCKER_HOST ranks between DOCKER_CONTEXT and the config file.
        if *source == Source::CurrentContext {
            place_env_host(&mut candidates);
        }
        if name == "default" {
            // "default" is not a stored context: it means the platform
            // default, which the well-known list below supplies.
            continue;
        }
        match contexts.iter().find(|c| &c.name == name) {
            Some(context) => {
                seen_context_names.push(context.name.clone());
                push(from_context(context, *source), &mut candidates);
            }
            None => out.notes.push(format!(
                "The Docker context {name:?} is selected but does not exist in {}.",
                config_dir.join("contexts").display()
            )),
        }
    }
    place_env_host(&mut candidates);

    // Every other context, by name, so the list is the same every time.
    for context in &contexts {
        if !seen_context_names.contains(&context.name) {
            push(from_context(context, Source::OtherContext), &mut candidates);
        }
    }

    // 4. The addresses engines are known to use.
    for (label, endpoint) in well_known(env, home, os) {
        let address = endpoint.url();
        push(
            Candidate {
                product: EngineProduct::guess(None, Some(label), &address),
                label: label.to_string(),
                source: Source::WellKnown,
                context: None,
                description: None,
                address,
                endpoint: Ok(endpoint),
            },
            &mut candidates,
        );
    }

    out.candidates = candidates;
    out
}

fn tls_refusal() -> EndpointError {
    EndpointError::Unsupported {
        scheme: "tcp+tls".into(),
        reason: "This Docker context uses TLS certificates, which superbackup does not support \
                 yet. Use the engine's local pipe or socket instead."
            .into(),
    }
}

/// A pipe is no use on Linux and a socket path is no use on Windows.
///
/// Windows does have Unix sockets, and Docker contexts written by WSL-aware
/// tools sometimes carry one. The async runtime here cannot open them, so it
/// is refused with the reason instead of failing later with a bare OS error.
fn check_platform(endpoint: Endpoint, os: TargetOs) -> Result<Endpoint, EndpointError> {
    match (&endpoint, os) {
        (Endpoint::NamedPipe { .. }, TargetOs::Linux | TargetOs::MacOs) => {
            Err(EndpointError::WrongPlatform {
                reason: "This Docker address is a Windows named pipe, which does not exist on \
                         this system."
                    .into(),
            })
        }
        (Endpoint::Unix { .. }, TargetOs::Windows) => Err(EndpointError::WrongPlatform {
            reason: "This Docker address is a Unix socket. On Windows, superbackup reaches an \
                     engine through its named pipe."
                .into(),
        }),
        _ => Ok(endpoint),
    }
}

fn read_current_context(config_dir: &Path) -> Result<Option<String>, String> {
    let path = config_dir.join("config.json");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        // No config file is the ordinary state of a machine that has an
        // engine and has never run `docker login` or `docker context use`.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{} could not be read: {e}", path.display())),
    };
    let parsed: DockerConfigFile = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("{} is not valid JSON: {e}", path.display()))?;
    Ok(parsed.current_context.map(|c| c.trim().to_string()).filter(|c| !c.is_empty()))
}

/// Every context in the store, sorted by name.
///
/// The directories are named after the SHA-256 of the context name. They are
/// *scanned* here, not computed: the name inside `meta.json` is what the
/// `docker` command trusts, and a directory that was copied or renamed by
/// hand still describes a context.
fn read_contexts(config_dir: &Path, notes: &mut Vec<String>) -> Vec<StoredContext> {
    let meta_dir = config_dir.join("contexts").join("meta");
    let Ok(entries) = std::fs::read_dir(&meta_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let file = entry.path().join("meta.json");
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let meta: ContextMeta = match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
            Ok(meta) => meta,
            Err(e) => {
                notes.push(format!("{} is not a readable Docker context: {e}", file.display()));
                continue;
            }
        };
        if meta.name.trim().is_empty() || meta.endpoints.docker.host.trim().is_empty() {
            continue;
        }
        // TLS material for a context lives beside the metadata, in a
        // directory of the same name under `tls`.
        let tls_dir = config_dir.join("contexts").join("tls").join(entry.file_name());
        out.push(StoredContext {
            name: meta.name.trim().to_string(),
            description: meta.metadata.description.filter(|d| !d.trim().is_empty()),
            host: meta.endpoints.docker.host.trim().to_string(),
            tls: meta.endpoints.docker.skip_tls_verify || tls_dir.is_dir(),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The addresses to try when nobody said where the engine is.
///
/// In the order `docker` itself would have reached them, then alphabetically
/// by product. Only Kiri's, and Docker Desktop's context entry, have been
/// seen on a real machine by the author; the rest are from each product's
/// documentation and are listed as unverified in the design document.
fn well_known(
    env: &BTreeMap<String, String>,
    home: &Path,
    os: TargetOs,
) -> Vec<(&'static str, Endpoint)> {
    let pipe = |name: &str| Endpoint::NamedPipe { path: format!(r"\\.\pipe\{name}") };
    let socket = |path: PathBuf| Endpoint::Unix { path };
    let runtime_dir =
        env.get("XDG_RUNTIME_DIR").map(|v| v.trim()).filter(|v| !v.is_empty()).map(PathBuf::from);

    match os {
        TargetOs::Windows => vec![
            ("Docker", pipe("docker_engine")),
            ("Docker Desktop", pipe("dockerDesktopLinuxEngine")),
            ("Kiri", pipe("kiri")),
            ("Podman", pipe("podman-machine-default")),
        ],
        TargetOs::Linux => {
            let mut list = vec![("Docker", socket(PathBuf::from("/var/run/docker.sock")))];
            if let Some(dir) = &runtime_dir {
                list.push(("Docker (rootless)", socket(dir.join("docker.sock"))));
            }
            list.push(("Docker Desktop", socket(home.join(".docker/desktop/docker.sock"))));
            list.push(("Kiri", socket(PathBuf::from("/run/kiri/docker.sock"))));
            list.push(("Kiri", socket(home.join(".kiri/run/docker.sock"))));
            if let Some(dir) = &runtime_dir {
                list.push(("Podman", socket(dir.join("podman/podman.sock"))));
            }
            list.push(("Podman", socket(PathBuf::from("/run/podman/podman.sock"))));
            list.push(("Rancher Desktop", socket(home.join(".rd/docker.sock"))));
            list
        }
        TargetOs::MacOs => vec![
            ("Docker", socket(PathBuf::from("/var/run/docker.sock"))),
            ("Docker Desktop", socket(home.join(".docker/run/docker.sock"))),
            ("Colima", socket(home.join(".colima/default/docker.sock"))),
            ("Kiri", socket(home.join(".kiri/run/docker.sock"))),
            ("OrbStack", socket(home.join(".orbstack/run/docker.sock"))),
            ("Podman", socket(home.join(".local/share/containers/podman/machine/podman.sock"))),
            ("Rancher Desktop", socket(home.join(".rd/docker.sock"))),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A throwaway `~` with a Docker config directory inside it.
    struct Home {
        root: PathBuf,
    }

    impl Home {
        fn new() -> Home {
            let root = std::env::temp_dir()
                .join(format!("sb-docker-home-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(root.join(".docker")).expect("home");
            Home { root }
        }

        fn current(&self, name: &str) -> &Self {
            // The real file has other keys in it; they must not matter.
            let body = format!(
                r#"{{"aliases":{{"builder":"buildx"}},"auths":{{}},"credsStore":"desktop","currentContext":"{name}"}}"#
            );
            std::fs::write(self.root.join(".docker/config.json"), body).expect("config.json");
            self
        }

        /// Write a context the way the docker CLI stores one: a directory
        /// named after the SHA-256 of its name.
        fn context(&self, name: &str, description: &str, host: &str) -> &Self {
            use sha2::{Digest, Sha256};
            let dir = hex::encode(Sha256::digest(name.as_bytes()));
            let dir = self.root.join(".docker/contexts/meta").join(dir);
            std::fs::create_dir_all(&dir).expect("context dir");
            let meta = serde_json::json!({
                "Name": name,
                // Docker Desktop keeps unrelated things in here.
                "Metadata": { "Description": description, "otel": { "x": "y" }, "GODEBUG": "z" },
                "Endpoints": { "docker": { "Host": host, "SkipTLSVerify": false } },
            });
            std::fs::write(dir.join("meta.json"), meta.to_string()).expect("meta.json");
            self
        }

        fn tls_for(&self, name: &str) -> &Self {
            use sha2::{Digest, Sha256};
            let dir = hex::encode(Sha256::digest(name.as_bytes()));
            std::fs::create_dir_all(
                self.root.join(".docker/contexts/tls").join(dir).join("docker"),
            )
            .expect("tls dir");
            self
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn pipe(name: &str) -> Endpoint {
        Endpoint::NamedPipe { path: format!(r"\\.\pipe\{name}") }
    }

    // --- parsing -----------------------------------------------------------

    /// The spelling in every context file, and the shorter one the CLI also
    /// takes, are the same pipe.
    #[test]
    fn both_spellings_of_a_named_pipe_are_the_same_pipe() {
        let long = Endpoint::parse("npipe:////./pipe/docker_engine").expect("long form");
        let short = Endpoint::parse("npipe://./pipe/docker_engine").expect("short form");
        assert_eq!(long, pipe("docker_engine"));
        assert_eq!(long, short);
        assert_eq!(
            long.url(),
            "npipe:////./pipe/docker_engine",
            "and it is written back as Docker writes it"
        );
    }

    /// A pipe address is one name under `\\.\pipe\`, and nothing that could
    /// walk somewhere else.
    #[test]
    fn a_pipe_address_that_is_not_one_plain_name_is_refused() {
        for bad in [
            "npipe://",
            "npipe:////./pipe/",
            "npipe:////./pipe/a/b",
            "npipe:////./pipe/..",
            "npipe:////server/pipe/docker_engine",
            "npipe:////./pipe/has space",
        ] {
            assert!(
                matches!(Endpoint::parse(bad), Err(EndpointError::Malformed(_))),
                "{bad:?} must not become a pipe path"
            );
        }
    }

    #[test]
    fn a_unix_socket_address_keeps_its_path() {
        assert_eq!(
            Endpoint::parse("unix:///var/run/docker.sock"),
            Ok(Endpoint::Unix { path: PathBuf::from("/var/run/docker.sock") })
        );
        assert!(Endpoint::parse("unix://").is_err());
        assert!(Endpoint::parse("unix://relative.sock").is_err());
    }

    /// Loopback is this machine. Everything else is somebody's server.
    #[test]
    fn tcp_is_accepted_for_this_machine_and_refused_for_any_other() {
        assert_eq!(
            Endpoint::parse("tcp://127.0.0.1:2375"),
            Ok(Endpoint::Tcp { host: "127.0.0.1".into(), port: 2375 })
        );
        assert_eq!(
            Endpoint::parse("tcp://localhost"),
            Ok(Endpoint::Tcp { host: "localhost".into(), port: 2375 }),
            "no port means Docker's plain-HTTP default"
        );
        assert_eq!(
            Endpoint::parse("tcp://[::1]:9999"),
            Ok(Endpoint::Tcp { host: "::1".into(), port: 9999 })
        );

        for remote in ["tcp://192.168.1.20:2375", "tcp://build-server:2376", "tcp://example.com"] {
            let refused = Endpoint::parse(remote).expect_err(remote);
            assert!(
                matches!(&refused, EndpointError::Unsupported { scheme, .. } if scheme == "tcp"),
                "{remote}: {refused:?}"
            );
            assert!(
                refused.to_string().contains("this computer only"),
                "the refusal has to say what to do instead: {refused}"
            );
        }
        assert!(Endpoint::parse("tcp://127.0.0.1:notaport").is_err());
        assert!(Endpoint::parse("tcp://").is_err());
    }

    /// An SSH context is real and the user knows it exists. It gets a
    /// sentence, not a parse error.
    #[test]
    fn ssh_and_web_addresses_are_refused_with_a_reason_a_person_can_read() {
        let ssh = Endpoint::parse("ssh://me@build-server").expect_err("ssh");
        assert!(matches!(&ssh, EndpointError::Unsupported { scheme, .. } if scheme == "ssh"));
        assert!(ssh.to_string().contains("SSH"), "{ssh}");

        assert!(matches!(
            Endpoint::parse("https://example.com:2376"),
            Err(EndpointError::Unsupported { .. })
        ));
        assert!(matches!(Endpoint::parse("fd://"), Err(EndpointError::Unsupported { .. })));
        assert!(matches!(Endpoint::parse("docker_engine"), Err(EndpointError::Malformed(_))));
    }

    // --- discovery ---------------------------------------------------------

    /// The machine this was written on: two contexts, the current one a
    /// third-party engine. That engine comes first, the other context is
    /// still offered, and the default pipe is tried too.
    #[test]
    fn the_current_context_comes_first_and_the_others_are_still_listed() {
        let home = Home::new();
        home.current("kiri").context("kiri", "Kiri (WSL2)", "npipe:////./pipe/kiri").context(
            "desktop-linux",
            "Docker Desktop",
            "npipe:////./pipe/dockerDesktopLinuxEngine",
        );

        let found = discover(&env(&[]), &home.root, TargetOs::Windows);
        assert!(found.notes.is_empty(), "{:?}", found.notes);

        let first = found.preferred().expect("a preferred engine");
        assert_eq!(first.label, "kiri");
        assert_eq!(first.source, Source::CurrentContext);
        assert_eq!(first.context.as_deref(), Some("kiri"));
        assert_eq!(first.endpoint, Ok(pipe("kiri")));
        assert_eq!(first.product, EngineProduct::Kiri);

        let desktop = found.candidates.iter().find(|c| c.label == "desktop-linux").expect("listed");
        assert_eq!(desktop.source, Source::OtherContext);
        assert_eq!(desktop.product, EngineProduct::DockerDesktop);

        // Each pipe once, although two of them are also well-known addresses.
        let addresses: Vec<String> = found.usable().map(|(_, e)| e.url()).collect();
        let mut unique = addresses.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(addresses.len(), unique.len(), "{addresses:?}");
        assert!(addresses.contains(&"npipe:////./pipe/docker_engine".to_string()));
    }

    /// `DOCKER_CONTEXT` beats `DOCKER_HOST`, which beats the config file —
    /// the `docker` command's own order.
    #[test]
    fn the_environment_outranks_the_config_file_and_context_outranks_host() {
        let home = Home::new();
        home.current("kiri").context("kiri", "Kiri (WSL2)", "npipe:////./pipe/kiri").context(
            "other",
            "",
            "npipe:////./pipe/other_engine",
        );

        let both = discover(
            &env(&[("DOCKER_CONTEXT", "other"), ("DOCKER_HOST", "npipe:////./pipe/from_host")]),
            &home.root,
            TargetOs::Windows,
        );
        let order: Vec<(Source, String)> =
            both.candidates.iter().take(3).map(|c| (c.source, c.address.clone())).collect();
        assert_eq!(
            order,
            vec![
                (Source::EnvContext, "npipe:////./pipe/other_engine".to_string()),
                (Source::EnvHost, "npipe:////./pipe/from_host".to_string()),
                (Source::CurrentContext, "npipe:////./pipe/kiri".to_string()),
            ]
        );

        let host_only = discover(
            &env(&[("DOCKER_HOST", "npipe:////./pipe/from_host")]),
            &home.root,
            TargetOs::Windows,
        );
        assert_eq!(host_only.preferred().map(|c| c.source), Some(Source::EnvHost));
    }

    /// No config, no contexts, nothing set: the platform's own default, then
    /// the engines people run instead.
    #[test]
    fn a_machine_with_no_docker_config_still_gets_the_default_address() {
        let home = Home::new();
        std::fs::remove_dir_all(home.root.join(".docker")).expect("no config dir at all");

        let windows = discover(&env(&[]), &home.root, TargetOs::Windows);
        assert_eq!(
            windows.preferred().map(|c| c.endpoint.clone()),
            Some(Ok(pipe("docker_engine")))
        );
        assert!(windows.notes.is_empty(), "a missing config is not worth a note");

        let linux =
            discover(&env(&[("XDG_RUNTIME_DIR", "/run/user/1000")]), &home.root, TargetOs::Linux);
        assert_eq!(
            linux.preferred().map(|c| c.endpoint.clone()),
            Some(Ok(Endpoint::Unix { path: PathBuf::from("/var/run/docker.sock") }))
        );
        let rootless = Endpoint::Unix { path: PathBuf::from("/run/user/1000").join("docker.sock") };
        assert!(linux.usable().any(|(_, e)| *e == rootless), "rootless Docker is tried");
        let podman =
            Endpoint::Unix { path: PathBuf::from("/run/user/1000").join("podman/podman.sock") };
        assert!(linux.usable().any(|(c, e)| *e == podman && c.product == EngineProduct::Podman));

        let mac = discover(&env(&[]), &home.root, TargetOs::MacOs);
        let colima = Endpoint::Unix { path: home.root.join(".colima/default/docker.sock") };
        assert!(mac.usable().any(|(c, e)| *e == colima && c.product == EngineProduct::Colima));
        let orbstack = Endpoint::Unix { path: home.root.join(".orbstack/run/docker.sock") };
        assert!(mac.usable().any(|(c, e)| *e == orbstack && c.product == EngineProduct::OrbStack));
    }

    /// Without `XDG_RUNTIME_DIR` there is no rootless socket to name, and
    /// nothing is invented in its place.
    #[test]
    fn no_runtime_directory_means_no_rootless_candidates() {
        let home = Home::new();
        let linux = discover(&env(&[]), &home.root, TargetOs::Linux);
        assert!(
            linux.candidates.iter().all(|c| c.label != "Docker (rootless)"),
            "{:?}",
            linux.candidates.iter().map(|c| &c.label).collect::<Vec<_>>()
        );
    }

    /// `currentContext: "default"` is how the CLI writes "no context".
    #[test]
    fn a_current_context_of_default_means_the_platform_default() {
        let home = Home::new();
        home.current("default");
        let found = discover(&env(&[]), &home.root, TargetOs::Windows);
        assert_eq!(found.preferred().map(|c| c.source), Some(Source::WellKnown));
        assert!(found.notes.is_empty(), "{:?}", found.notes);
    }

    /// A context that was deleted while still selected. `docker` itself
    /// errors here; we say so and carry on to what does exist.
    #[test]
    fn a_selected_context_that_does_not_exist_is_reported_and_skipped() {
        let home = Home::new();
        home.current("gone").context("kiri", "Kiri (WSL2)", "npipe:////./pipe/kiri");
        let found = discover(&env(&[]), &home.root, TargetOs::Windows);
        assert_eq!(found.notes.len(), 1);
        assert!(found.notes[0].contains("\"gone\""), "{}", found.notes[0]);
        assert_eq!(found.preferred().map(|c| c.label.as_str()), Some("kiri"));
    }

    /// Remote, TLS and SSH contexts stay in the list, each with its reason.
    #[test]
    fn contexts_superbackup_will_not_use_are_listed_with_the_reason() {
        let home = Home::new();
        home.current("prod")
            .context("prod", "production", "ssh://deploy@prod.example.com")
            .context("lab", "lab box", "tcp://10.0.0.7:2376")
            .context("secure-local", "tls on loopback", "tcp://127.0.0.1:2376")
            .tls_for("secure-local");

        let found = discover(&env(&[]), &home.root, TargetOs::Linux);
        let by_label = |label: &str| {
            found.candidates.iter().find(|c| c.label == label).unwrap_or_else(|| panic!("{label}"))
        };
        assert!(matches!(
            &by_label("prod").endpoint,
            Err(EndpointError::Unsupported { scheme, .. }) if scheme == "ssh"
        ));
        assert!(matches!(
            &by_label("lab").endpoint,
            Err(EndpointError::Unsupported { scheme, .. }) if scheme == "tcp"
        ));
        let tls = by_label("secure-local").endpoint.clone().expect_err("tls is refused");
        assert!(tls.to_string().contains("TLS"), "{tls}");

        // None of them is "usable", and the machine's own socket still is.
        assert!(found.usable().all(|(c, _)| c.source == Source::WellKnown));
        assert!(found.usable().count() > 0);
    }

    /// `DOCKER_TLS_VERIFY` turns a `tcp://` `DOCKER_HOST` into a TLS one.
    #[test]
    fn a_tls_environment_makes_a_tcp_host_unusable_but_not_a_socket() {
        let home = Home::new();
        let tcp = discover(
            &env(&[("DOCKER_HOST", "tcp://127.0.0.1:2376"), ("DOCKER_TLS_VERIFY", "1")]),
            &home.root,
            TargetOs::Linux,
        );
        assert!(tcp.candidates[0].endpoint.is_err());

        let socket = discover(
            &env(&[("DOCKER_HOST", "unix:///tmp/engine.sock"), ("DOCKER_TLS_VERIFY", "1")]),
            &home.root,
            TargetOs::Linux,
        );
        assert_eq!(
            socket.candidates[0].endpoint,
            Ok(Endpoint::Unix { path: PathBuf::from("/tmp/engine.sock") })
        );
    }

    /// A context copied from the other operating system — a pipe on Linux, a
    /// socket on Windows — is named as that, not attempted.
    #[test]
    fn an_address_for_the_other_operating_system_says_so() {
        let home = Home::new();
        home.context("win", "", "npipe:////./pipe/docker_engine").context(
            "nix",
            "",
            "unix:///var/run/docker.sock",
        );

        let on_linux = discover(&env(&[]), &home.root, TargetOs::Linux);
        let win = on_linux.candidates.iter().find(|c| c.label == "win").expect("listed");
        assert!(matches!(win.endpoint, Err(EndpointError::WrongPlatform { .. })));

        let on_windows = discover(&env(&[]), &home.root, TargetOs::Windows);
        let nix = on_windows.candidates.iter().find(|c| c.label == "nix").expect("listed");
        assert!(matches!(nix.endpoint, Err(EndpointError::WrongPlatform { .. })));
    }

    /// `DOCKER_CONFIG` moves the whole config directory, contexts included.
    #[test]
    fn docker_config_relocates_the_context_store() {
        let home = Home::new();
        let elsewhere = home.root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).expect("dir");
        std::fs::write(elsewhere.join("config.json"), r#"{"currentContext":"moved"}"#)
            .expect("config");
        let dir = elsewhere.join("contexts/meta/anything-at-all");
        std::fs::create_dir_all(&dir).expect("context dir");
        std::fs::write(
            dir.join("meta.json"),
            r#"{"Name":"moved","Endpoints":{"docker":{"Host":"npipe:////./pipe/moved"}}}"#,
        )
        .expect("meta");

        let found = discover(
            &env(&[("DOCKER_CONFIG", &elsewhere.display().to_string())]),
            &home.root,
            TargetOs::Windows,
        );
        // The directory is not named after the hash, and that is fine: the
        // name inside the file is the context's name.
        assert_eq!(found.preferred().map(|c| c.endpoint.clone()), Some(Ok(pipe("moved"))));
    }

    /// A config file somebody broke by hand is a note for `doctor`, and the
    /// default address is still offered.
    #[test]
    fn a_config_file_that_is_not_json_is_a_note_not_a_failure() {
        let home = Home::new();
        std::fs::write(home.root.join(".docker/config.json"), "{ not json").expect("write");
        let found = discover(&env(&[]), &home.root, TargetOs::Windows);
        assert_eq!(found.notes.len(), 1);
        assert!(found.notes[0].contains("not valid JSON"), "{}", found.notes[0]);
        assert!(found.preferred().is_some());
    }

    #[test]
    fn products_are_told_apart_by_name_and_by_the_engines_own_answer() {
        assert_eq!(
            EngineProduct::guess(Some("desktop-linux"), Some("Docker Desktop"), ""),
            EngineProduct::DockerDesktop
        );
        assert_eq!(
            EngineProduct::guess(Some("default"), None, "npipe:////./pipe/docker_engine"),
            EngineProduct::DockerEngine
        );
        assert_eq!(EngineProduct::from_platform_name("Kiri"), EngineProduct::Kiri);
        assert_eq!(
            EngineProduct::from_platform_name("Docker Desktop 4.40.0 (187762)"),
            EngineProduct::DockerDesktop
        );
        assert_eq!(
            EngineProduct::from_platform_name("Docker Engine - Community"),
            EngineProduct::DockerEngine
        );
        assert_eq!(EngineProduct::from_platform_name(""), EngineProduct::Unknown);
    }
}
