//! What a recorded container would be allowed to do, said before it is made.
//!
//! A container is created from its recorded description — `inspect.json`,
//! the document `docker inspect` gave when it was backed up. Most of what
//! that document asks for is ordinary. Some of it is not: a container can be
//! made privileged, be handed the engine's own socket, be put on the
//! computer's own network. A person's own containers have such things, so a
//! restore does not refuse them. It **says** them, in the plan, before
//! anything is made, and it makes nothing that the plan did not say.
//!
//! Three things live here.
//!
//! - [`powers`] reads one description and lists what it asks for that an
//!   ordinary container does not have. It reads the *create request* that
//!   [`container_body`] builds, not the description itself: a field that is
//!   not replayed gives nothing to anybody, and a field that is replayed
//!   cannot be missed by a second, slightly different reading of the same
//!   document. A test at the end of this file fails when a field is added
//!   to the request that this file has no answer for.
//! - [`vet`] compares a description with what the backup's index says of the
//!   same container. The plan a person reads is made from the index and the
//!   container from the description; a description of some other container,
//!   image or set of volumes is refused.
//! - [`Descriptions`] is both, for every container of a backup, read from a
//!   folder. It holds the documents, and so every environment value; its
//!   `Debug` prints none of it.
//!
//! Every sentence made here names the container and says what the power lets
//! it do. None holds an environment or label value: only names, paths and
//! the engine's own words for capabilities and namespaces, with control
//! characters taken out and anything long cut short.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

use super::docker::client::valid_volume_name;
use super::manifest::{self, ContainerRecord, Manifest, MountKind};
use super::plan::is_anonymous_volume_name;
use super::restore_body::{bind_source, container_body, is_windows, BindSource, ContainerSpec};

/// The `code` of a plan's check about one of these.
pub const CHECK_CODE: &str = "privilege";

/// The `code` of a plan's check about a description that cannot be used.
pub const DESCRIPTION_CODE: &str = "description";

/// The most that is read of one description.
const MAX_DESCRIPTION: u64 = 16 * 1024 * 1024;

/// `HostConfig` fields this file reads for what they let a container do.
#[cfg(test)]
const EXAMINED: [&str; 13] = [
    "Privileged",
    "CapAdd",
    "Devices",
    "DeviceCgroupRules",
    "SecurityOpt",
    "NetworkMode",
    "PidMode",
    "IpcMode",
    "UTSMode",
    "UsernsMode",
    "Binds",
    "Mounts",
    "VolumesFrom",
];

/// `HostConfig` fields that give a container nothing over the computer the
/// engine runs on: limits, names, what it is told about the network, and
/// what it gives up.
#[cfg(test)]
const HARMLESS: [&str; 17] = [
    "RestartPolicy",
    "CapDrop",
    "ReadonlyRootfs",
    "Tmpfs",
    "ExtraHosts",
    "Dns",
    "DnsOptions",
    "DnsSearch",
    "Init",
    "ShmSize",
    "Memory",
    "NanoCpus",
    "LogConfig",
    "Ulimits",
    "Sysctls",
    // What it publishes is the plan's `port` checks.
    "PortBindings",
    // A name for another container, on a network both are already on.
    "Links",
];

/// Networks every engine has, which no backup holds and none needs to.
const BUILT_IN_NETWORKS: [&str; 5] = ["bridge", "host", "none", "default", "nat"];

/// One thing a container would be allowed that an ordinary one is not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Power {
    /// What tells it from every other power of the same container. Compared,
    /// never shown.
    pub key: String,
    /// The engine's own socket: said first.
    pub loud: bool,
    /// The sentence, from after the container's name.
    says: String,
}

impl Power {
    fn new(key: String, says: String) -> Power {
        Power { key, loud: false, says }
    }

    /// One sentence for a person, about the container called `name`.
    pub fn sentence(&self, name: &str) -> String {
        format!("{name} {}", self.says)
    }
}

/// A string from a description, fit to be shown: no control characters, and
/// no longer than a name or a path has any business being.
fn shown(text: &str) -> String {
    const MOST: usize = 120;
    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
    if clean.chars().count() > MOST {
        let mut cut: String = clean.chars().take(MOST).collect();
        cut.push('…');
        cut
    } else {
        clean
    }
}

fn listed(items: &[String]) -> String {
    items.iter().map(|i| shown(i)).collect::<Vec<_>>().join(", ")
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// Whether a path on the engine's computer is its own socket, or a folder
/// the socket is in.
fn engine_socket(source: &str) -> Option<bool> {
    let path = source.replace('\\', "/").to_ascii_lowercase();
    let path = path.trim_end_matches('/');
    let last = path.rsplit('/').next().unwrap_or_default();
    let pipe = path.starts_with("//./pipe/") || path.starts_with("//?/pipe/");
    let is_socket = matches!(
        last,
        "docker.sock" | "docker.sock.raw" | "docker.raw.sock" | "podman.sock" | "containerd.sock"
    ) || (pipe
        && (last.contains("docker") || last.contains("podman") || last.contains("containerd")));
    if is_socket {
        return Some(true);
    }
    // Mounting the folder a socket is in is mounting the socket.
    let holds = path.is_empty()
        || matches!(
            path,
            "/var"
                | "/var/run"
                | "/run"
                | "/run/docker"
                | "/var/run/docker"
                | "/run/podman"
                | "/var/run/podman"
                | "/run/containerd"
                | "/var/run/containerd"
        )
        || path == "/run/user"
        || path.strip_prefix("/run/user/").is_some_and(|rest| {
            let mut parts = rest.split('/');
            let uid = parts.next().unwrap_or_default();
            let next = parts.next();
            !uid.is_empty()
                && uid.bytes().all(|b| b.is_ascii_digit())
                && matches!(next, None | Some("podman" | "docker"))
                && parts.next().is_none()
        });
    holds.then_some(false)
}

fn host_path_power(source: &str, read_only: bool) -> Power {
    let place = shown(source);
    match engine_socket(source) {
        Some(exact) => Power {
            key: format!("socket:{source}"),
            loud: true,
            says: format!(
                "mounts {}: whatever runs in it can tell the engine to create, read, stop and \
                 remove any container and volume, and through the engine can do anything on the \
                 computer it runs on.",
                if exact {
                    format!("the engine's own socket ({place})")
                } else {
                    format!("{place}, where the engine's own socket is")
                }
            ),
        },
        None => Power::new(
            format!("bind:{}:{source}", if read_only { "ro" } else { "rw" }),
            format!(
                "mounts the folder {place} of the computer the engine runs on: whatever runs in \
                 it can read {}everything in that folder.",
                if read_only { "" } else { "and change " }
            ),
        ),
    }
}

/// `host` or `container:NAME`, said of one namespace.
fn namespace_power(key: &str, mode: &str) -> Option<Power> {
    let (word, host_says) = match key {
        "NetworkMode" => (
            "network",
            "uses the network of the computer the engine runs on, not one of its own: whatever \
             runs in it can listen on any of that computer's ports and reach everything that \
             computer can.",
        ),
        "PidMode" => (
            "processes",
            "sees every process on the computer the engine runs on, not only its own: whatever \
             runs in it can watch them and, with the right to, signal them.",
        ),
        "IpcMode" => (
            "shared memory",
            "shares memory and message queues with the computer the engine runs on: whatever \
             runs in it can read and change what that computer's programs keep there.",
        ),
        "UTSMode" => (
            "host name",
            "shares the host name of the computer the engine runs on: whatever runs in it, with \
             the right to, can change that computer's name.",
        ),
        "UsernsMode" => (
            "users",
            "runs as the real users of the computer the engine runs on, its administrator \
             included, where the engine may otherwise stand in powerless ones for them.",
        ),
        _ => return None,
    };
    if mode == "host" {
        return Some(Power::new(format!("host:{key}"), host_says.to_string()));
    }
    let other = mode.strip_prefix("container:")?;
    Some(Power::new(
        format!("shares:{key}:{other}"),
        format!(
            "shares the {word} of the container {}: whatever runs in it can reach what that \
             container has there.",
            shown(other)
        ),
    ))
}

/// One `SecurityOpt` entry: `(key, sentence)`, or `None` for one that takes
/// nothing away.
fn security_power(option: &str) -> Option<Power> {
    let (kind, value) = option.split_once(['=', ':']).unwrap_or((option, ""));
    let kind = kind.trim().to_ascii_lowercase();
    let value = value.trim();
    // On or off, it gives a container nothing.
    if kind == "no-new-privileges" {
        return None;
    }
    let off = |what: &str, lets: &str| {
        Some(Power::new(
            format!("unconfined:{kind}"),
            format!("is created with {what} turned off ({kind}={value}): {lets}"),
        ))
    };
    match (kind.as_str(), value) {
        ("seccomp", "unconfined") => off(
            "the engine's filter on what it may ask of the system",
            "whatever runs in it can make requests of the computer's kernel that a container is \
             normally refused.",
        ),
        ("apparmor", "unconfined") => off(
            "the engine's AppArmor confinement",
            "whatever runs in it is not kept to the files and operations a container is \
             normally allowed.",
        ),
        ("label", "disable") => off(
            "SELinux separation",
            "whatever runs in it is not kept apart from other containers' files and the \
             computer's by their labels.",
        ),
        ("systempaths", "unconfined") => off(
            "the hiding of the computer's own system files",
            "whatever runs in it can read, and may change, parts of the computer's kernel \
             settings that a container is normally not shown.",
        ),
        _ => {
            let word: String = kind
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                .take(32)
                .collect();
            let word = if word.is_empty() { "unnamed".to_string() } else { word };
            Some(Power::new(
                // A profile is long and not ours to read; its length is
                // enough to tell one from another.
                format!("security-opt:{word}:{}", option.len()),
                format!(
                    "is created with a security setting of its own ({word}) in place of the \
                     engine's usual one: superbackup cannot tell what that setting allows."
                ),
            ))
        }
    }
}

/// What the create request for this description asks for that an ordinary
/// container does not have: privilege, capabilities, devices, the
/// computer's own namespaces, confinement turned off, folders of the
/// computer, the engine's socket, and volumes and networks that `manifest`
/// does not hold.
///
/// `Err` is the reason no create request can be made from it, as
/// [`container_body`] gives it: part of a sentence, holding no value from
/// the document.
pub fn powers(inspect: &Value, manifest: &Manifest) -> Result<Vec<Power>, String> {
    // As recorded, under the names recorded: a restore that renames a volume
    // or a container changes none of what is asked for here.
    let neutral = ContainerSpec { image: "-".to_string(), ..ContainerSpec::default() };
    let made = container_body(inspect, &neutral)?;
    let empty = serde_json::Map::new();
    let host = made.body.get("HostConfig").and_then(Value::as_object).unwrap_or(&empty);
    let windows = is_windows(inspect);
    let mut out: Vec<Power> = Vec::new();

    if host.get("Privileged").and_then(Value::as_bool) == Some(true) {
        out.push(Power::new(
            "privileged".to_string(),
            "is created privileged: whatever runs in it can do anything on the computer the \
             engine runs on that the engine itself can."
                .to_string(),
        ));
    }

    let mut capabilities: Vec<String> = strings(host.get("CapAdd"))
        .iter()
        .map(|c| c.trim().to_ascii_uppercase())
        .map(|c| c.strip_prefix("CAP_").map(str::to_string).unwrap_or(c))
        .filter(|c| !c.is_empty())
        .collect();
    capabilities.sort();
    capabilities.dedup();
    if !capabilities.is_empty() {
        out.push(Power::new(
            format!("capabilities:{}", capabilities.join(",")),
            format!(
                "is created with added capabilities ({}): whatever runs in it may do things to \
                 the computer the engine runs on that a container is normally kept from.",
                listed(&capabilities)
            ),
        ));
    }

    let mut devices: Vec<String> = host
        .get("Devices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|device| {
            device.get("PathOnHost").and_then(Value::as_str).unwrap_or("a device").to_string()
        })
        .collect();
    devices.sort();
    devices.dedup();
    if !devices.is_empty() {
        out.push(Power::new(
            format!("devices:{}", devices.join(",")),
            format!(
                "is given devices of the computer the engine runs on ({}): whatever runs in it \
                 can read and write them directly.",
                listed(&devices)
            ),
        ));
    }
    let mut rules = strings(host.get("DeviceCgroupRules"));
    rules.sort();
    rules.dedup();
    if !rules.is_empty() {
        out.push(Power::new(
            format!("device-rules:{}", rules.join(",")),
            format!(
                "is allowed whole kinds of device ({}): whatever runs in it can reach every \
                 device of the computer the engine runs on that such a rule matches.",
                listed(&rules)
            ),
        ));
    }

    for key in ["NetworkMode", "PidMode", "IpcMode", "UTSMode", "UsernsMode"] {
        if let Some(mode) = host.get(key).and_then(Value::as_str) {
            out.extend(namespace_power(key, mode));
        }
    }

    for option in strings(host.get("SecurityOpt")) {
        if let Some(power) = security_power(&option) {
            if !out.iter().any(|p| p.key == power.key) {
                out.push(power);
            }
        }
    }

    // --- what it mounts ------------------------------------------------------------
    let mut volumes: BTreeSet<String> = BTreeSet::new();
    for bind in strings(host.get("Binds")) {
        match bind_source(&bind, windows) {
            BindSource::Volume { name, .. } => {
                volumes.insert(name.to_string());
            }
            BindSource::Anonymous => {}
            BindSource::Host { source, rest } => {
                let read_only =
                    rest.rsplit(':').next().is_some_and(|o| o.split(',').any(|w| w == "ro"));
                out.push(host_path_power(source, read_only));
            }
        }
    }
    for mount in host.get("Mounts").and_then(Value::as_array).into_iter().flatten() {
        let kind = mount.get("Type").and_then(Value::as_str).unwrap_or_default();
        let source = mount.get("Source").and_then(Value::as_str).unwrap_or_default();
        let target = mount.get("Target").and_then(Value::as_str).unwrap_or_default();
        match kind {
            "bind" | "npipe" => {
                let read_only = mount.get("ReadOnly").and_then(Value::as_bool) == Some(true);
                out.push(host_path_power(source, read_only));
            }
            "volume" => {
                if !source.is_empty() {
                    volumes.insert(source.to_string());
                }
                let driver = mount.pointer("/VolumeOptions/DriverConfig");
                let named = driver
                    .and_then(|d| d.get("Name"))
                    .and_then(Value::as_str)
                    .is_some_and(|n| !n.is_empty() && n != "local");
                let with_options = driver
                    .and_then(|d| d.get("Options"))
                    .and_then(Value::as_object)
                    .is_some_and(|o| !o.is_empty());
                if named || with_options {
                    out.push(Power::new(
                        format!("volume-options:{source}:{target}"),
                        format!(
                            "mounts a volume made with settings of its own at {}: such settings \
                             can point a volume at any folder of the computer the engine runs \
                             on.",
                            shown(target)
                        ),
                    ));
                }
            }
            "tmpfs" => {}
            other => out.push(Power::new(
                format!("mount:{other}:{source}:{target}"),
                format!(
                    "has a mount of a kind superbackup does not know ({}) at {}: what it gives \
                     the container cannot be told from here.",
                    shown(other),
                    shown(target)
                ),
            )),
        }
    }
    for from in strings(host.get("VolumesFrom")) {
        let other = from.split(':').next().unwrap_or_default().to_string();
        out.push(Power::new(
            format!("volumes-from:{from}"),
            format!(
                "takes every mount of the container {}: it is given whatever that container \
                 mounts when this one is created, folders of the computer included.",
                shown(&other)
            ),
        ));
    }
    for volume in volumes {
        if is_anonymous_volume_name(&volume) || manifest.volume(&volume).is_some() {
            continue;
        }
        out.push(Power::new(
            format!("volume:{volume}"),
            format!(
                "uses the volume {}, which this backup does not hold: it is given whatever a \
                 volume of that name on the engine holds, or a new and empty one.",
                shown(&volume)
            ),
        ));
    }

    // --- the networks it joins ---------------------------------------------------------
    let mut networks: BTreeSet<String> = made
        .body
        .pointer("/NetworkingConfig/EndpointsConfig")
        .and_then(Value::as_object)
        .map(|endpoints| endpoints.keys().cloned().collect())
        .unwrap_or_default();
    networks.extend(made.more_networks.iter().map(|(name, _)| name.clone()));
    if let Some(mode) = host.get("NetworkMode").and_then(Value::as_str) {
        if !mode.starts_with("container:") {
            networks.insert(mode.to_string());
        }
    }
    for network in networks {
        let held = manifest.networks.iter().any(|n| n.name == network);
        if held || network.is_empty() || BUILT_IN_NETWORKS.contains(&network.as_str()) {
            continue;
        }
        out.push(Power::new(
            format!("network:{network}"),
            format!(
                "joins the network {}, which this backup does not hold: it can reach whatever \
                 is on a network of that name on the engine.",
                shown(&network)
            ),
        ));
    }

    // The loudest first; otherwise in the order found.
    out.sort_by_key(|p| !p.loud);
    Ok(out)
}

/// The named volumes a description's create request mounts, anonymous ones
/// left out.
fn named_volumes(inspect: &Value) -> BTreeSet<String> {
    let windows = is_windows(inspect);
    let host = inspect.get("HostConfig");
    let mut out = BTreeSet::new();
    for bind in strings(host.and_then(|h| h.get("Binds"))) {
        if let BindSource::Volume { name, .. } = bind_source(&bind, windows) {
            out.insert(name.to_string());
        }
    }
    for mount in host.and_then(|h| h.get("Mounts")).and_then(Value::as_array).into_iter().flatten()
    {
        if mount.get("Type").and_then(Value::as_str) == Some("volume") {
            if let Some(source) = mount.get("Source").and_then(Value::as_str) {
                if valid_volume_name(source) {
                    out.insert(source.to_string());
                }
            }
        }
    }
    out.retain(|name| !is_anonymous_volume_name(name));
    out
}

/// Whether a description is of the container the backup's index says it is.
///
/// The plan is made from the index. A description that names another
/// container, was made from another image, or mounts other volumes is not
/// what the plan described, and nothing is created from it. `Err` is the
/// reason, as part of a sentence.
pub fn vet(inspect: &Value, record: &ContainerRecord) -> Result<(), String> {
    let text = |key: &str| inspect.get(key).and_then(Value::as_str).unwrap_or_default();
    let name = text("Name").trim_start_matches('/');
    if name != record.name {
        return Err(format!(
            "the backup's description of it is of a container called {:?}, and the backup's \
             list says {:?}",
            shown(name),
            shown(&record.name)
        ));
    }
    let id = text("Id");
    if !record.id.is_empty() && !id.is_empty() && id != record.id {
        return Err("the backup's description of it is of another container than the backup's \
                    list says: the two do not have the same id"
            .to_string());
    }
    let image = text("Image");
    if !record.image_id.is_empty() && !image.is_empty() && image != record.image_id {
        return Err("the backup's description of it is of a container made from another image \
                    than the backup's list says"
            .to_string());
    }
    let listed: BTreeSet<String> = record
        .mounts
        .iter()
        .filter(|m| m.kind == MountKind::Volume)
        .filter_map(|m| m.volume.clone())
        .filter(|v| !is_anonymous_volume_name(v))
        .collect();
    let described = named_volumes(inspect);
    if let Some(extra) = described.difference(&listed).next() {
        return Err(format!(
            "the backup's description of it mounts the volume {}, which the backup's list does \
             not say it has",
            shown(extra)
        ));
    }
    // A container that borrows another's volumes has them in the list and
    // not in its own description.
    let borrows = !strings(inspect.pointer("/HostConfig/VolumesFrom")).is_empty();
    if !borrows {
        if let Some(missing) = listed.difference(&described).next() {
            return Err(format!(
                "the backup's description of it does not mount the volume {}, which the \
                 backup's list says it has",
                shown(missing)
            ));
        }
    }
    Ok(())
}

/// Which powers a plan said, by container identity: each one's keys.
pub type Shown = BTreeMap<String, BTreeSet<String>>;

/// One container's description, read and judged.
pub struct Described {
    document: Value,
    pub powers: Vec<Power>,
}

impl Described {
    /// The document itself. It holds the container's environment: for
    /// building the create request and nothing else.
    pub(crate) fn document(&self) -> &Value {
        &self.document
    }
}

impl std::fmt::Debug for Described {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Described").field("powers", &self.powers.len()).finish_non_exhaustive()
    }
}

/// The descriptions of a backup's containers, by identity: each either read
/// and judged, or the reason it cannot be used.
#[derive(Default)]
pub struct Descriptions {
    by_identity: BTreeMap<String, Result<Described, String>>,
}

impl std::fmt::Debug for Descriptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Names only. The documents hold every environment value.
        f.debug_list().entries(self.by_identity.keys()).finish()
    }
}

fn read_document(path: &Path) -> Result<Value, String> {
    let unreadable = |why: String| format!("the backup's description of it {why}");
    let meta =
        std::fs::metadata(path).map_err(|e| unreadable(format!("could not be read ({e})")))?;
    if !meta.is_file() {
        return Err(unreadable("is not a file".to_string()));
    }
    if meta.len() > MAX_DESCRIPTION {
        return Err(unreadable("is far larger than a description ever is".to_string()));
    }
    let bytes = std::fs::read(path).map_err(|e| unreadable(format!("could not be read ({e})")))?;
    // Where it stops being a document, never what it holds.
    serde_json::from_slice(&bytes).map_err(|e| {
        unreadable(format!("is not a document (line {}, column {})", e.line(), e.column()))
    })
}

impl Descriptions {
    /// Read and judge the descriptions of the containers `identities` names
    /// (`None`: every container of the backup) from `folder`, which is laid
    /// out as the snapshot is. Reads files; ask for it off the async threads.
    pub fn read(folder: &Path, manifest: &Manifest, identities: Option<&[String]>) -> Descriptions {
        let mut by_identity = BTreeMap::new();
        for record in &manifest.containers {
            if identities.is_some_and(|only| !only.contains(&record.identity)) {
                continue;
            }
            by_identity.insert(record.identity.clone(), Self::one(folder, manifest, record));
        }
        Descriptions { by_identity }
    }

    fn one(
        folder: &Path,
        manifest: &Manifest,
        record: &ContainerRecord,
    ) -> Result<Described, String> {
        if !manifest::is_safe_key(&record.key) {
            return Err("the backup's list gives it a name that is not one".to_string());
        }
        let mut path = folder.to_path_buf();
        path.extend(manifest::paths::container_inspect(&record.key).split('/'));
        let document = read_document(&path)?;
        Self::judge(document, manifest, record)
    }

    /// Judge one document that is already in hand.
    pub fn judge(
        document: Value,
        manifest: &Manifest,
        record: &ContainerRecord,
    ) -> Result<Described, String> {
        vet(&document, record)?;
        let powers = powers(&document, manifest)?;
        Ok(Described { document, powers })
    }

    /// One container's, by identity. `Err` is why it cannot be used, as part
    /// of a sentence.
    pub fn get(&self, identity: &str) -> Result<&Described, String> {
        match self.by_identity.get(identity) {
            Some(Ok(described)) => Ok(described),
            Some(Err(why)) => Err(why.clone()),
            None => Err("the backup's description of it was not read".to_string()),
        }
    }

    /// What a plan made from these says, for a restore to be held to.
    pub fn shown(&self) -> Shown {
        self.by_identity
            .iter()
            .filter_map(|(identity, read)| {
                let described = read.as_ref().ok()?;
                Some((identity.clone(), described.powers.iter().map(|p| p.key.clone()).collect()))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::containers::manifest::{MountRecord, NetworkRecord, VolumeRecord};
    use crate::containers::restore_body::replayed_host_keys;

    const SECRET: &str = "s3cr3t-hunter2-never-shown";

    /// A folder of this test's own, removed when the test ends.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new() -> Scratch {
            let dir =
                std::env::temp_dir().join(format!("sb-powers-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&dir).expect("a folder");
            Scratch(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn manifest() -> Manifest {
        let mut manifest = Manifest::new("2026-12-01T02:00:07Z".into(), "run".into());
        manifest.volumes.push(VolumeRecord {
            key: "shop_db-4e5f6a7b".into(),
            name: "shop_db".into(),
            ..VolumeRecord::default()
        });
        manifest.networks.push(NetworkRecord {
            key: "shop_default-0a0a0a0a".into(),
            name: "shop_default".into(),
            ..NetworkRecord::default()
        });
        manifest
    }

    /// An ordinary container: one volume the backup holds, one network it
    /// holds, a published port, a restart policy, and a password.
    fn plain() -> Value {
        json!({
            "Id": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "Name": "/shop-db-1",
            "Image": "sha256:feedface",
            "Platform": "linux",
            "Mounts": [{ "Type": "volume", "Name": "shop_db", "Destination": "/data" }],
            "Config": {
                "Image": "postgres:16",
                "Env": [format!("POSTGRES_PASSWORD={SECRET}")],
                "Labels": { "owner": SECRET }
            },
            "HostConfig": {
                "Binds": ["shop_db:/data"],
                "NetworkMode": "shop_default",
                "RestartPolicy": { "Name": "unless-stopped" },
                "PortBindings": { "5432/tcp": [{ "HostIp": "127.0.0.1", "HostPort": "5432" }] },
                "Privileged": false,
                "CapAdd": null,
                "CapDrop": ["MKNOD"],
                "Devices": [],
                "SecurityOpt": ["no-new-privileges:true"],
                "PidMode": "",
                "IpcMode": "private",
                "UTSMode": "",
                "UsernsMode": ""
            },
            "NetworkSettings": { "Networks": { "shop_default": { "Aliases": ["db"] } } }
        })
    }

    fn record() -> ContainerRecord {
        ContainerRecord {
            identity: "shop/db".into(),
            key: "shop-db-1-0a1b2c3d".into(),
            id: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
            name: "shop-db-1".into(),
            image_id: "sha256:feedface".into(),
            image_ref: "postgres:16".into(),
            mounts: vec![MountRecord {
                kind: MountKind::Volume,
                volume: Some("shop_db".into()),
                destination: "/data".into(),
                ..MountRecord::default()
            }],
            networks: vec!["shop_default".into()],
            ..ContainerRecord::default()
        }
    }

    /// The same container with one thing changed in its `HostConfig`.
    fn with(key: &str, value: Value) -> Value {
        let mut document = plain();
        document["HostConfig"][key] = value;
        document
    }

    fn keys(document: &Value) -> Vec<String> {
        powers(document, &manifest()).expect("powers").into_iter().map(|p| p.key).collect()
    }

    fn sentences(document: &Value) -> Vec<String> {
        powers(document, &manifest())
            .expect("powers")
            .iter()
            .map(|p| p.sentence("shop-db-1-restored"))
            .collect()
    }

    #[test]
    fn an_ordinary_container_has_none() {
        assert_eq!(keys(&plain()), Vec::<String>::new());
    }

    /// Every power the plan promises to say, one at a time: each gives
    /// exactly its own key, and a sentence that names the container.
    #[test]
    fn each_power_is_found_and_said_in_a_sentence_that_names_the_container() {
        let cases: Vec<(Value, &str, &str)> = vec![
            (with("Privileged", json!(true)), "privileged", "is created privileged"),
            (
                with("CapAdd", json!(["cap_sys_admin", "NET_ADMIN"])),
                "capabilities:NET_ADMIN,SYS_ADMIN",
                "added capabilities (NET_ADMIN, SYS_ADMIN)",
            ),
            (
                with("Devices", json!([{ "PathOnHost": "/dev/sda", "PathInContainer": "/dev/x" }])),
                "devices:/dev/sda",
                "devices of the computer the engine runs on (/dev/sda)",
            ),
            (
                with("DeviceCgroupRules", json!(["c 189:* rmw"])),
                "device-rules:c 189:* rmw",
                "whole kinds of device (c 189:* rmw)",
            ),
            (with("NetworkMode", json!("host")), "host:NetworkMode", "uses the network of the"),
            (with("PidMode", json!("host")), "host:PidMode", "sees every process"),
            (with("IpcMode", json!("host")), "host:IpcMode", "shares memory"),
            (with("UTSMode", json!("host")), "host:UTSMode", "shares the host name"),
            (with("UsernsMode", json!("host")), "host:UsernsMode", "runs as the real users"),
            (
                with("SecurityOpt", json!(["seccomp=unconfined"])),
                "unconfined:seccomp",
                "turned off (seccomp=unconfined)",
            ),
            (
                with("SecurityOpt", json!(["apparmor:unconfined"])),
                "unconfined:apparmor",
                "AppArmor confinement turned off",
            ),
            (
                with("SecurityOpt", json!(["label=disable"])),
                "unconfined:label",
                "SELinux separation turned off",
            ),
            (
                with("Binds", json!(["shop_db:/data", "/srv/site:/site"])),
                "bind:rw:/srv/site",
                "mounts the folder /srv/site of the computer the engine runs on: whatever runs \
                 in it can read and change everything",
            ),
            (
                with("Binds", json!(["shop_db:/data", "/srv/site:/site:ro"])),
                "bind:ro:/srv/site",
                "can read everything in that folder",
            ),
            (
                with(
                    "Mounts",
                    json!([{ "Type": "bind", "Source": "/etc", "Target": "/host-etc" }]),
                ),
                "bind:rw:/etc",
                "mounts the folder /etc",
            ),
            (
                with("PidMode", json!("container:shop-web-1")),
                "shares:PidMode:shop-web-1",
                "shares the processes of the container shop-web-1",
            ),
            (
                with("VolumesFrom", json!(["shop-conf-1:ro"])),
                "volumes-from:shop-conf-1:ro",
                "takes every mount of the container shop-conf-1",
            ),
        ];
        for (document, key, says) in cases {
            assert_eq!(keys(&document), vec![key.to_string()], "{key}");
            let said = sentences(&document);
            assert!(said[0].starts_with("shop-db-1-restored "), "{said:?}");
            assert!(said[0].contains(says), "{key}: {said:?}");
            assert!(said[0].ends_with('.'), "{said:?}");
            assert!(!said[0].contains(SECRET), "{said:?}");
        }
    }

    /// A setting that takes nothing away is not a power, and neither is
    /// turning `no-new-privileges` off.
    #[test]
    fn a_setting_that_gives_nothing_is_not_said() {
        for option in ["no-new-privileges", "no-new-privileges:false", "no-new-privileges=true"] {
            assert_eq!(keys(&with("SecurityOpt", json!([option]))), Vec::<String>::new());
        }
        assert_eq!(keys(&with("CapDrop", json!(["ALL"]))), Vec::<String>::new());
        assert_eq!(
            keys(&with("Binds", json!(["shop_db:/data", "/scratch"]))),
            Vec::<String>::new()
        );
        assert_eq!(
            keys(&with("Mounts", json!([{ "Type": "tmpfs", "Target": "/tmp" }]))),
            Vec::<String>::new()
        );
    }

    /// A profile of the person's own cannot be judged, so it is said — and
    /// what it holds is not repeated.
    #[test]
    fn a_security_profile_of_its_own_is_said_without_being_quoted() {
        let profile =
            format!("seccomp={{\"defaultAction\":\"SCMP_ACT_ALLOW\",\"x\":\"{SECRET}\"}}");
        let document = with("SecurityOpt", json!([profile]));
        let said = sentences(&document);
        assert_eq!(said.len(), 1);
        assert!(said[0].contains("a security setting of its own (seccomp)"), "{said:?}");
        assert!(!said[0].contains(SECRET) && !said[0].contains("SCMP"), "{said:?}");
    }

    /// The engine's socket is the whole engine. However it is mounted, it
    /// is said first and in other words than a folder.
    #[test]
    fn the_engines_socket_is_said_first_and_louder_than_a_folder() {
        for socket in [
            "/var/run/docker.sock",
            "/run/docker.sock",
            "//./pipe/docker_engine",
            r"\\.\pipe\docker_engine",
            "/run/podman/podman.sock",
            "/run/user/1000/podman/podman.sock",
            "/var/run/docker.sock.raw",
        ] {
            let document =
                with("Binds", json!(["/srv/site:/site", format!("{socket}:/var/run/docker.sock")]));
            let found = powers(&document, &manifest()).expect("powers");
            assert_eq!(found.len(), 2, "{socket}");
            assert!(found[0].loud && found[0].key == format!("socket:{socket}"), "{found:?}");
            assert!(!found[1].loud && found[1].key == "bind:rw:/srv/site", "{found:?}");
            let said = found[0].sentence("web");
            assert!(said.contains("the engine's own socket"), "{said}");
            assert!(said.contains("remove any container and volume"), "{said}");
        }
        // As a mount, read-only, and as the folder it lives in.
        let mount = with(
            "Mounts",
            json!([{ "Type": "bind", "Source": "/var/run/docker.sock", "Target": "/d", "ReadOnly": true }]),
        );
        assert_eq!(keys(&mount), vec!["socket:/var/run/docker.sock".to_string()]);
        let pipe = with(
            "Mounts",
            json!([{ "Type": "npipe", "Source": r"\\.\pipe\docker_engine", "Target": r"\\.\pipe\docker_engine" }]),
        );
        assert_eq!(keys(&pipe), vec![r"socket:\\.\pipe\docker_engine".to_string()]);
        for folder in ["/", "/var/run", "/run/", "/run/user/1000"] {
            let document = with("Binds", json!([format!("{folder}:/host")]));
            let found = powers(&document, &manifest()).expect("powers");
            assert!(found[0].loud, "{folder}");
            assert!(found[0].sentence("web").contains("where the engine's own socket is"));
        }
        // A folder that merely sounds like it is a folder.
        assert_eq!(
            keys(&with("Binds", json!(["/srv/docker.sock.d:/x"]))),
            vec!["bind:rw:/srv/docker.sock.d".to_string()]
        );
    }

    /// A volume or network the backup does not hold is somebody else's, or
    /// nobody's: the container gets whatever has that name.
    #[test]
    fn a_volume_or_network_the_backup_does_not_hold_is_said() {
        let volume = with("Binds", json!(["shop_db:/data", "other_data:/other"]));
        assert_eq!(keys(&volume), vec!["volume:other_data".to_string()]);
        assert!(sentences(&volume)[0].contains("which this backup does not hold"));

        let mount =
            with("Mounts", json!([{ "Type": "volume", "Source": "elsewhere", "Target": "/e" }]));
        assert_eq!(keys(&mount), vec!["volume:elsewhere".to_string()]);

        // An anonymous volume is the engine's to make afresh.
        let anonymous = with("Binds", json!([format!("{}:/cache", "a".repeat(64))]));
        assert_eq!(keys(&anonymous), Vec::<String>::new());

        let mut network = plain();
        network["HostConfig"]["NetworkMode"] = json!("backplane");
        network["NetworkSettings"]["Networks"] = json!({ "backplane": {}, "shop_default": {} });
        assert_eq!(keys(&network), vec!["network:backplane".to_string()]);

        // The engine's own networks are in no backup.
        let mut bridge = plain();
        bridge["HostConfig"]["NetworkMode"] = json!("bridge");
        bridge["NetworkSettings"]["Networks"] = json!({ "bridge": {} });
        assert_eq!(keys(&bridge), Vec::<String>::new());
    }

    /// A volume whose settings point it at a folder is a folder.
    #[test]
    fn a_volume_made_with_settings_of_its_own_is_said() {
        let document = with(
            "Mounts",
            json!([{
                "Type": "volume", "Target": "/host",
                "VolumeOptions": { "DriverConfig": { "Name": "local", "Options": { "o": "bind", "device": "/" } } }
            }]),
        );
        let said = sentences(&document);
        assert_eq!(said.len(), 1);
        assert!(said[0].contains("a volume made with settings of its own at /host"), "{said:?}");
    }

    /// What is shown of a description is cut to size and holds no control
    /// character, whatever the description holds.
    #[test]
    fn what_is_shown_of_a_description_is_made_fit_to_show() {
        let long = format!("/srv/{}\u{1b}[31m\n", "x".repeat(400));
        let document = with("Binds", json!([format!("{long}:/x")]));
        let said = sentences(&document);
        assert!(said[0].chars().count() < 400, "{}", said[0].len());
        assert!(!said[0].chars().any(char::is_control), "{said:?}");
    }

    /// On a Windows container a drive letter is a folder; anywhere else it
    /// is a volume with a one-letter name.
    #[test]
    fn a_drive_letter_is_a_folder_only_on_windows() {
        let mut windows = with("Binds", json!([r"C:\data:C:\data"]));
        windows["Platform"] = json!("windows");
        windows["Mounts"] = json!([]);
        assert_eq!(keys(&windows), vec![r"bind:rw:C:\data".to_string()]);
        assert_eq!(bind_source("c:/data", false), BindSource::Volume { name: "c", rest: "/data" });
        assert_eq!(
            bind_source("c:/data:d:/x", true),
            BindSource::Host { source: "c:/data", rest: "d:/x" }
        );
    }

    // --- the description against the index -----------------------------------------

    #[test]
    fn a_description_of_the_container_the_index_names_passes() {
        assert_eq!(vet(&plain(), &record()), Ok(()));
        let judged = Descriptions::judge(plain(), &manifest(), &record()).expect("judged");
        assert!(judged.powers.is_empty());
    }

    #[test]
    fn a_description_of_another_container_image_or_volumes_is_refused() {
        let mut other_name = plain();
        other_name["Name"] = json!("/somebody-else");
        let why = vet(&other_name, &record()).expect_err("another name");
        assert!(why.contains("somebody-else") && why.contains("shop-db-1"), "{why}");

        let mut other_id = plain();
        other_id["Id"] = json!("f".repeat(64));
        assert!(vet(&other_id, &record()).expect_err("another id").contains("same id"));

        let mut other_image = plain();
        other_image["Image"] = json!("sha256:0000");
        assert!(vet(&other_image, &record()).expect_err("another image").contains("another image"));

        let more = with("Binds", json!(["shop_db:/data", "payroll:/p"]));
        let why = vet(&more, &record()).expect_err("a volume the index does not list");
        assert!(why.contains("mounts the volume payroll"), "{why}");

        let through_mounts =
            with("Mounts", json!([{ "Type": "volume", "Source": "payroll", "Target": "/p" }]));
        assert!(vet(&through_mounts, &record()).is_err());

        let fewer = with("Binds", json!([]));
        let why = vet(&fewer, &record()).expect_err("a volume the description lost");
        assert!(why.contains("does not mount the volume shop_db"), "{why}");

        // Borrowed volumes are in the index and not in the description.
        let mut borrowed = with("Binds", json!([]));
        borrowed["HostConfig"]["VolumesFrom"] = json!(["shop-conf-1"]);
        assert_eq!(vet(&borrowed, &record()), Ok(()));
    }

    /// No refusal repeats an environment or label value.
    #[test]
    fn a_refusal_holds_no_value_from_the_description() {
        let mut document = plain();
        document["Name"] = json!("/somebody-else");
        let why = vet(&document, &record()).expect_err("refused");
        assert!(!why.contains(SECRET));
        let mut no_config = plain();
        no_config.as_object_mut().expect("object").remove("Config");
        let why = Descriptions::judge(no_config, &manifest(), &record()).expect_err("no config");
        assert!(why.contains("no configuration"), "{why}");
    }

    /// Reading from a folder: laid out as the snapshot is, and a file that
    /// is missing or is not a document is a reason, not a panic.
    #[test]
    fn descriptions_are_read_from_a_folder_laid_out_as_the_snapshot_is() {
        let dir = Scratch::new();
        let mut manifest = manifest();
        manifest.containers.push(record());
        let mut second = record();
        second.identity = "shop/web".into();
        second.key = "shop-web-1-11111111".into();
        manifest.containers.push(second);
        let mut third = record();
        third.identity = "shop/odd".into();
        third.key = "shop-odd-1-22222222".into();
        manifest.containers.push(third);

        let place = |key: &str| dir.path().join("containers").join(key);
        std::fs::create_dir_all(place("shop-db-1-0a1b2c3d")).expect("made");
        std::fs::write(
            place("shop-db-1-0a1b2c3d").join("inspect.json"),
            serde_json::to_vec(&with("Privileged", json!(true))).expect("bytes"),
        )
        .expect("written");
        std::fs::create_dir_all(place("shop-odd-1-22222222")).expect("made");
        std::fs::write(
            place("shop-odd-1-22222222").join("inspect.json"),
            format!("{{\"Config\": {SECRET}"),
        )
        .expect("written");

        let read = Descriptions::read(dir.path(), &manifest, None);
        assert_eq!(read.get("shop/db").expect("read").powers[0].key, "privileged");
        let missing = read.get("shop/web").expect_err("not there");
        assert!(missing.contains("could not be read"), "{missing}");
        let broken = read.get("shop/odd").expect_err("not a document");
        assert!(broken.contains("is not a document (line 1"), "{broken}");
        assert!(!broken.contains(SECRET), "{broken}");
        assert!(read.get("shop/nobody").is_err());
        assert_eq!(
            read.shown(),
            Shown::from([("shop/db".to_string(), BTreeSet::from(["privileged".to_string()]))])
        );
        assert!(!format!("{read:?}").contains(SECRET));

        let only = Descriptions::read(dir.path(), &manifest, Some(&["shop/db".to_string()]));
        assert!(only.get("shop/odd").expect_err("not asked for").contains("was not read"));
    }

    // --- nothing replayed goes unjudged ----------------------------------------------

    /// Every `HostConfig` field `docker inspect` gives, each with a value.
    fn everything() -> Value {
        const ALL: &[&str] = &[
            "Binds",
            "ContainerIDFile",
            "LogConfig",
            "NetworkMode",
            "PortBindings",
            "RestartPolicy",
            "AutoRemove",
            "VolumeDriver",
            "VolumesFrom",
            "ConsoleSize",
            "CapAdd",
            "CapDrop",
            "CgroupnsMode",
            "Dns",
            "DnsOptions",
            "DnsSearch",
            "ExtraHosts",
            "GroupAdd",
            "IpcMode",
            "Cgroup",
            "Links",
            "OomScoreAdj",
            "PidMode",
            "Privileged",
            "PublishAllPorts",
            "ReadonlyRootfs",
            "SecurityOpt",
            "StorageOpt",
            "Tmpfs",
            "UTSMode",
            "UsernsMode",
            "ShmSize",
            "Sysctls",
            "Runtime",
            "Isolation",
            "CpuShares",
            "Memory",
            "NanoCpus",
            "CgroupParent",
            "BlkioWeight",
            "BlkioWeightDevice",
            "BlkioDeviceReadBps",
            "BlkioDeviceWriteBps",
            "BlkioDeviceReadIOps",
            "BlkioDeviceWriteIOps",
            "CpuPeriod",
            "CpuQuota",
            "CpuRealtimePeriod",
            "CpuRealtimeRuntime",
            "CpusetCpus",
            "CpusetMems",
            "Devices",
            "DeviceCgroupRules",
            "DeviceRequests",
            "MemoryReservation",
            "MemorySwap",
            "MemorySwappiness",
            "OomKillDisable",
            "PidsLimit",
            "Ulimits",
            "CpuCount",
            "CpuPercent",
            "IOMaximumIOps",
            "IOMaximumBandwidth",
            "Mounts",
            "MaskedPaths",
            "ReadonlyPaths",
            "Init",
            "Annotations",
            "Capabilities",
            "KernelMemory",
            "KernelMemoryTCP",
            "MemorySwapLimit",
            "CgroupConf",
            "Unified",
            "IDMappings",
        ];
        let mut host = serde_json::Map::new();
        for key in ALL {
            let value = match *key {
                "Binds" | "VolumesFrom" | "Links" => json!(["a:/b"]),
                "Mounts" => json!([{ "Type": "tmpfs", "Target": "/t" }]),
                "PortBindings" => json!({ "80/tcp": [{ "HostPort": "80" }] }),
                _ => json!("x"),
            };
            host.insert(key.to_string(), value);
        }
        json!({ "Name": "/all", "Config": { "Image": "x" }, "HostConfig": host })
    }

    /// The lock. A field added to what a restore replays has to be given an
    /// answer here — a power, or the word that it is none — before this
    /// passes.
    #[test]
    fn every_field_a_restore_replays_is_one_this_file_has_an_answer_for() {
        let answered: BTreeSet<&str> = EXAMINED.iter().chain(&HARMLESS).copied().collect();
        assert_eq!(answered.len(), EXAMINED.len() + HARMLESS.len(), "a field is in both lists");
        let replayed: BTreeSet<&str> = replayed_host_keys().into_iter().collect();
        assert_eq!(
            replayed.difference(&answered).collect::<Vec<_>>(),
            Vec::<&&str>::new(),
            "replayed, and nothing here says what it lets a container do"
        );
        assert_eq!(
            answered.difference(&replayed).collect::<Vec<_>>(),
            Vec::<&&str>::new(),
            "answered for, and not replayed"
        );

        // And the list is the truth: a description with every field there is
        // gives a request with no field outside it.
        let spec = ContainerSpec { image: "x".into(), ..ContainerSpec::default() };
        let made = container_body(&everything(), &spec).expect("a body");
        let sent: BTreeSet<&str> = made.body["HostConfig"]
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            sent.difference(&replayed).collect::<Vec<_>>(),
            Vec::<&&str>::new(),
            "sent to the engine, and not in the list of what is replayed"
        );
    }
}
