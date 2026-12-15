//! Turning what a backup recorded into what an engine is asked to create.
//!
//! A snapshot holds each container as `docker inspect` gave it and each
//! network as `docker network inspect` gave it. Neither is a create request:
//! an inspect document describes a container that exists — its id, its
//! paths on the engine's disk, the addresses it was given — and most of that
//! must not be asked for again. `docs/design/CONTAINERS.md` §2.1 lists which
//! fields are replayed and which are not, and this file is that list.
//!
//! Nothing here talks to an engine, and nothing here is shown to a person:
//! the documents built carry the container's environment and its labels'
//! values, which go to the engine and nowhere else. The one function that
//! produces text for a person is [`Redactor::clean`], whose whole purpose is
//! to take those values *out* of something an engine said.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use super::docker::client::valid_volume_name;

/// `Config` fields copied as they are.
const CONFIG_KEYS: [&str; 14] = [
    "Cmd",
    "Entrypoint",
    "Env",
    "WorkingDir",
    "User",
    "ExposedPorts",
    "Volumes",
    "Tty",
    "OpenStdin",
    "StopSignal",
    "StopTimeout",
    "Healthcheck",
    "Hostname",
    "Domainname",
];

/// `HostConfig` fields copied as they are. `Binds`, `Mounts`,
/// `PortBindings`, `VolumesFrom`, `Links` and the [`NAMESPACE_KEYS`] are
/// copied too, after the names in them are brought up to date.
const HOST_KEYS: [&str; 20] = [
    "RestartPolicy",
    "Privileged",
    "CapAdd",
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
    "SecurityOpt",
    "Devices",
    "DeviceCgroupRules",
    "Ulimits",
    "Sysctls",
];

/// The namespaces a container can be told to take from somewhere else.
/// `host` is the computer's own; `container:NAME` is another container's,
/// and that name is brought up to date.
const NAMESPACE_KEYS: [&str; 5] = ["NetworkMode", "PidMode", "IpcMode", "UTSMode", "UsernsMode"];

/// `HostConfig` fields copied after the names in them are brought up to
/// date. With [`HOST_KEYS`] and [`NAMESPACE_KEYS`] this is every field of
/// `HostConfig` a create request ever carries.
#[cfg(test)]
const RENAMED_HOST_KEYS: [&str; 5] = ["Binds", "Mounts", "PortBindings", "VolumesFrom", "Links"];

/// Every `HostConfig` field a create request can carry.
///
/// [`super::powers`] says of each one either what it lets a container do or
/// that it lets it do nothing, and a test there fails for a field added here
/// that it has no answer for.
#[cfg(test)]
pub(crate) fn replayed_host_keys() -> Vec<&'static str> {
    HOST_KEYS.iter().chain(&NAMESPACE_KEYS).chain(&RENAMED_HOST_KEYS).copied().collect()
}

/// What one entry of `HostConfig.Binds` mounts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BindSource<'a> {
    /// A named volume, and what follows its name: `/path` or `/path:ro`.
    Volume { name: &'a str, rest: &'a str },
    /// A path inside the container and nothing else: the engine makes a
    /// volume for it.
    Anonymous,
    /// A path on the computer the engine runs on, and what follows it.
    Host { source: &'a str, rest: &'a str },
}

/// Read one entry of `HostConfig.Binds` the way an engine does.
///
/// `windows` is whether the container is a Windows one: only there is
/// `C:\data:C:\data` a folder of the computer. Anywhere else `c:/data` is the
/// volume `c`, mounted at `/data`.
pub(crate) fn bind_source(text: &str, windows: bool) -> BindSource<'_> {
    let bytes = text.as_bytes();
    let drive = windows
        && bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    if drive {
        return match text[2..].find(':') {
            Some(at) => BindSource::Host { source: &text[..at + 2], rest: &text[at + 3..] },
            None => BindSource::Host { source: text, rest: "" },
        };
    }
    match text.split_once(':') {
        Some((source, rest)) if valid_volume_name(source) && !rest.is_empty() => {
            BindSource::Volume { name: source, rest }
        }
        Some((source, rest)) => BindSource::Host { source, rest },
        None if text.starts_with('/') => BindSource::Anonymous,
        None => BindSource::Host { source: text, rest: "" },
    }
}

/// Whether a recorded container is a Windows one.
pub(crate) fn is_windows(inspect: &Value) -> bool {
    inspect
        .get("Platform")
        .and_then(Value::as_str)
        .is_some_and(|os| os.eq_ignore_ascii_case("windows"))
}

/// The labels Compose reads to decide which containers are its own.
const COMPOSE_LABELS: &str = "com.docker.compose.";

/// What to change on the way from the recorded container to the new one.
#[derive(Debug, Clone, Default)]
pub struct ContainerSpec {
    /// What to create it from: a reference, or the id a load reported.
    pub image: String,
    /// Volume names: as recorded → as restored. Only those that differ.
    pub volumes: BTreeMap<String, String>,
    /// Anonymous volumes that were restored: `(the volume, where it was
    /// mounted)`. The recorded container does not name them anywhere a
    /// create request can use, so each is bound by name.
    pub anonymous: Vec<(String, String)>,
    /// Host ports: as recorded → as published now.
    pub ports: BTreeMap<u16, u16>,
    /// Other containers: recorded name or id → the name it has now.
    pub containers: BTreeMap<String, String>,
    /// The container is being made beside its original, under another name.
    /// It is then not a member of the original's Compose project, and does
    /// not ask for the original's fixed addresses.
    pub beside_original: bool,
    /// Added after the recorded labels, so they cannot be overridden.
    pub labels: BTreeMap<String, String>,
}

/// A create request, and what has to follow it.
#[derive(Debug, Clone, PartialEq)]
pub struct ContainerBody {
    pub body: Value,
    /// Networks to attach after creation, with each one's endpoint settings.
    /// An engine takes one network at creation on every API version; the
    /// rest are attached one by one.
    pub more_networks: Vec<(String, Value)>,
    /// Names of the bind-mounted host folders, for nothing but counting.
    pub binds: usize,
}

fn object<'a>(value: &'a Value, key: &str) -> Option<&'a Map<String, Value>> {
    value.get(key).and_then(Value::as_object)
}

/// The create request for a recorded container.
///
/// `Err` is a sentence for a person and holds no value from the document.
pub fn container_body(inspect: &Value, spec: &ContainerSpec) -> Result<ContainerBody, String> {
    let config = object(inspect, "Config")
        .ok_or("its recorded description has no configuration in it".to_string())?;
    let empty = Map::new();
    let host = object(inspect, "HostConfig").unwrap_or(&empty);
    let old_id = inspect.get("Id").and_then(Value::as_str).unwrap_or_default();
    let short_id: String = old_id.chars().take(12).collect();

    let mut out = Map::new();
    for key in CONFIG_KEYS {
        match config.get(key) {
            Some(Value::Null) | None => {}
            Some(value) => {
                out.insert(key.to_string(), value.clone());
            }
        }
    }
    // An engine names a container's host after its id unless told
    // otherwise. That name was never chosen and the id is gone.
    let hostname = out.get("Hostname").and_then(Value::as_str).unwrap_or_default();
    if hostname.is_empty() || (!short_id.is_empty() && hostname == short_id) {
        out.remove("Hostname");
    }
    if spec.image.is_empty() {
        return Err("there is no image to create it from".to_string());
    }
    out.insert("Image".to_string(), Value::String(spec.image.clone()));

    let mut labels: Map<String, Value> = config
        .get("Labels")
        .and_then(Value::as_object)
        .map(|labels| {
            labels
                .iter()
                .filter(|(_, v)| v.is_string())
                .filter(|(k, _)| !(spec.beside_original && k.starts_with(COMPOSE_LABELS)))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default();
    for (key, value) in &spec.labels {
        labels.insert(key.clone(), Value::String(value.clone()));
    }
    out.insert("Labels".to_string(), Value::Object(labels));

    let mut hc = Map::new();
    for key in HOST_KEYS {
        match host.get(key) {
            Some(Value::Null) | None => {}
            Some(value) => {
                hc.insert(key.to_string(), value.clone());
            }
        }
    }

    // --- volumes -------------------------------------------------------------
    let mut bind_count = 0;
    let mut binds: Vec<Value> = Vec::new();
    let windows = is_windows(inspect);
    for bind in host.get("Binds").and_then(Value::as_array).into_iter().flatten() {
        let Some(text) = bind.as_str() else { continue };
        match bind_source(text, windows) {
            BindSource::Volume { name, rest } => {
                let name = spec.volumes.get(name).map(String::as_str).unwrap_or(name);
                binds.push(Value::String(format!("{name}:{rest}")));
            }
            BindSource::Anonymous => binds.push(bind.clone()),
            BindSource::Host { .. } => {
                bind_count += 1;
                binds.push(bind.clone());
            }
        }
    }
    for (volume, destination) in &spec.anonymous {
        if valid_volume_name(volume) && destination.starts_with('/') && !destination.contains(':') {
            binds.push(Value::String(format!("{volume}:{destination}")));
        }
    }
    if !binds.is_empty() {
        hc.insert("Binds".to_string(), Value::Array(binds));
    }
    if let Some(mounts) = host.get("Mounts").and_then(Value::as_array) {
        let mounts: Vec<Value> = mounts
            .iter()
            .map(|mount| {
                let mut mount = mount.clone();
                let kind = mount.get("Type").and_then(Value::as_str).unwrap_or_default();
                if kind == "bind" {
                    bind_count += 1;
                }
                if kind == "volume" {
                    let renamed = mount
                        .get("Source")
                        .and_then(Value::as_str)
                        .and_then(|source| spec.volumes.get(source))
                        .cloned();
                    if let (Some(name), Some(map)) = (renamed, mount.as_object_mut()) {
                        map.insert("Source".to_string(), Value::String(name));
                    }
                }
                mount
            })
            .collect();
        if !mounts.is_empty() {
            hc.insert("Mounts".to_string(), Value::Array(mounts));
        }
    }

    // --- ports ---------------------------------------------------------------
    if let Some(bindings) = host.get("PortBindings").and_then(Value::as_object) {
        let mut bindings = bindings.clone();
        for list in bindings.values_mut() {
            for binding in list.as_array_mut().into_iter().flatten() {
                let old = binding
                    .get("HostPort")
                    .and_then(Value::as_str)
                    .and_then(|p| p.parse::<u16>().ok());
                if let (Some(new), Some(map)) =
                    (old.and_then(|p| spec.ports.get(&p)), binding.as_object_mut())
                {
                    map.insert("HostPort".to_string(), Value::String(new.to_string()));
                }
            }
        }
        if !bindings.is_empty() {
            hc.insert("PortBindings".to_string(), Value::Object(bindings));
        }
    }

    // --- other containers ------------------------------------------------------
    let other = |reference: &str| -> String {
        let bare = reference.trim_start_matches('/');
        spec.containers.get(bare).cloned().unwrap_or_else(|| bare.to_string())
    };
    for key in NAMESPACE_KEYS {
        let Some(mode) = host.get(key).and_then(Value::as_str) else { continue };
        let mode = match mode.strip_prefix("container:") {
            Some(reference) => format!("container:{}", other(reference)),
            None => mode.to_string(),
        };
        if !mode.is_empty() {
            hc.insert(key.to_string(), Value::String(mode));
        }
    }
    if let Some(from) = host.get("VolumesFrom").and_then(Value::as_array) {
        let from: Vec<Value> = from
            .iter()
            .filter_map(Value::as_str)
            .map(|entry| match entry.split_once(':') {
                Some((name, mode)) => format!("{}:{mode}", other(name)),
                None => other(entry),
            })
            .map(Value::String)
            .collect();
        if !from.is_empty() {
            hc.insert("VolumesFrom".to_string(), Value::Array(from));
        }
    }
    if let Some(links) = host.get("Links").and_then(Value::as_array) {
        // Recorded as `/target:/this-container/alias`; asked for as
        // `target:alias`.
        let links: Vec<Value> = links
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|link| {
                let (target, alias) = link.split_once(':')?;
                let alias = alias.rsplit('/').next().filter(|a| !a.is_empty())?;
                Some(Value::String(format!("{}:{alias}", other(target))))
            })
            .collect();
        if !links.is_empty() {
            hc.insert("Links".to_string(), Value::Array(links));
        }
    }

    // --- networks ------------------------------------------------------------
    let mode = hc.get("NetworkMode").and_then(Value::as_str).unwrap_or("default").to_string();
    let own_stack = !(mode == "host" || mode == "none" || mode.starts_with("container:"));
    let mut more_networks = Vec::new();
    if own_stack {
        let recorded = inspect
            .pointer("/NetworkSettings/Networks")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let endpoint = |settings: &Value| -> Value {
            let mut endpoint = Map::new();
            let aliases: Vec<Value> = settings
                .get("Aliases")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                // An engine adds the container's own short id as an alias.
                .filter(|alias| !alias.is_empty() && *alias != short_id)
                .map(|alias| Value::String(alias.to_string()))
                .collect();
            if !aliases.is_empty() {
                endpoint.insert("Aliases".to_string(), Value::Array(aliases));
            }
            // A fixed address belongs to the original while it is there.
            if !spec.beside_original {
                if let Some(ipam) = settings.get("IPAMConfig").filter(|v| v.is_object()) {
                    endpoint.insert("IPAMConfig".to_string(), ipam.clone());
                }
            }
            Value::Object(endpoint)
        };
        let primary = if recorded.contains_key(&mode) {
            Some(mode.clone())
        } else if matches!(mode.as_str(), "default" | "bridge") && recorded.contains_key("bridge") {
            Some("bridge".to_string())
        } else {
            recorded.keys().next().cloned()
        };
        if let Some(primary) = &primary {
            let mut endpoints = Map::new();
            endpoints.insert(primary.clone(), endpoint(&recorded[primary]));
            out.insert("NetworkingConfig".to_string(), json!({ "EndpointsConfig": endpoints }));
            // The default bridge is asked for by leaving the mode alone.
            if primary != "bridge" {
                hc.insert("NetworkMode".to_string(), Value::String(primary.clone()));
            }
        }
        for (name, settings) in &recorded {
            if Some(name) != primary.as_ref() {
                more_networks.push((name.clone(), endpoint(settings)));
            }
        }
    }

    out.insert("HostConfig".to_string(), Value::Object(hc));
    Ok(ContainerBody { body: Value::Object(out), more_networks, binds: bind_count })
}

/// The create request for a recorded network, under `name`.
///
/// `Err` is a sentence for a person.
pub fn network_body(
    inspect: &Value,
    name: &str,
    labels: &BTreeMap<String, String>,
    with_addresses: bool,
) -> Result<Value, String> {
    let scope = inspect.get("Scope").and_then(Value::as_str).unwrap_or("local");
    if scope != "local" {
        return Err(format!(
            "it belongs to a cluster (its scope is {scope:?}), and a cluster's networks are made \
             by the cluster"
        ));
    }
    let mut out = Map::new();
    out.insert("Name".to_string(), Value::String(name.to_string()));
    // Asked for on every version; ignored by the ones that always check.
    out.insert("CheckDuplicate".to_string(), Value::Bool(true));
    for key in ["Driver", "Internal", "Attachable", "EnableIPv6", "Options"] {
        match inspect.get(key) {
            Some(Value::Null) | None => {}
            Some(value) => {
                out.insert(key.to_string(), value.clone());
            }
        }
    }
    if let Some(ipam) = inspect.get("IPAM").and_then(Value::as_object) {
        let mut wanted = Map::new();
        for key in ["Driver", "Options"] {
            if let Some(value) = ipam.get(key).filter(|v| !v.is_null()) {
                wanted.insert(key.to_string(), value.clone());
            }
        }
        if with_addresses {
            if let Some(config) = ipam.get("Config").filter(|v| v.is_array()) {
                wanted.insert("Config".to_string(), config.clone());
            }
        }
        out.insert("IPAM".to_string(), Value::Object(wanted));
    }
    let mut all: Map<String, Value> = inspect
        .get("Labels")
        .and_then(Value::as_object)
        .map(|l| {
            l.iter().filter(|(_, v)| v.is_string()).map(|(k, v)| (k.clone(), v.clone())).collect()
        })
        .unwrap_or_default();
    for (key, value) in labels {
        all.insert(key.clone(), Value::String(value.clone()));
    }
    out.insert("Labels".to_string(), Value::Object(all));
    Ok(Value::Object(out))
}

/// Takes a container's secrets out of text an engine wrote.
///
/// An engine's refusal is passed on to the person, because it is usually
/// the most useful thing anyone can tell them. An engine can also quote
/// back what it was sent — and what it was sent holds every environment
/// variable the container had. So before a refusal about creating a
/// container is passed on, every environment value and every label value of
/// that container is struck out of it.
#[derive(Debug, Clone, Default)]
pub struct Redactor {
    /// Longest first, so a value that contains another is struck whole.
    secrets: Vec<String>,
}

/// What stands where a value was.
pub const HIDDEN: &str = "[hidden]";

impl Redactor {
    /// From a recorded container. `known` are strings that are shown anyway
    /// — the container's name, its image, its volumes — so that a label
    /// whose value is one of those does not blank out the name in a message
    /// about it.
    pub fn new(inspect: &Value, known: &[&str]) -> Redactor {
        let mut secrets: Vec<String> = Vec::new();
        let config = inspect.get("Config");
        for variable in config
            .and_then(|c| c.get("Env"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if let Some((_, value)) = variable.split_once('=') {
                secrets.push(value.to_string());
            }
        }
        for value in config
            .and_then(|c| c.get("Labels"))
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|labels| labels.values())
            .filter_map(Value::as_str)
        {
            secrets.push(value.to_string());
        }
        // Anything shorter says nothing by being there, and striking `1` or
        // `true` out of every message would leave nothing to read.
        secrets.retain(|s| s.len() >= 6 && !known.iter().any(|k| k.contains(s.as_str())));
        secrets.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
        secrets.dedup();
        Redactor { secrets }
    }

    pub fn clean(&self, text: &str) -> String {
        let mut out = text.to_string();
        for secret in &self.secrets {
            if out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), HIDDEN);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "s3cr3t-hunter2-never-shown";

    fn recorded() -> Value {
        json!({
            "Id": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "Created": "2026-12-01T10:00:00Z",
            "Name": "/shop-db-1",
            "Image": "sha256:feedfacefeedfacefeedfacefeedfacefeedfacefeedfacefeedfacefeedface",
            "State": { "Running": true, "Pid": 4242 },
            "LogPath": "/var/lib/docker/containers/0123/0123-json.log",
            "ResolvConfPath": "/var/lib/docker/containers/0123/resolv.conf",
            "GraphDriver": { "Name": "overlay2" },
            "Mounts": [
                { "Type": "volume", "Name": "shop_db", "Source": "/var/lib/docker/volumes/shop_db/_data",
                  "Destination": "/var/lib/postgresql/data" }
            ],
            "Config": {
                "Hostname": "0123456789ab",
                "Image": "postgres:16",
                "Cmd": ["postgres"],
                "Entrypoint": ["docker-entrypoint.sh"],
                "Env": [format!("POSTGRES_PASSWORD={SECRET}"), "PGDATA=/var/lib/postgresql/data"],
                "WorkingDir": "/",
                "User": "postgres",
                "ExposedPorts": { "5432/tcp": {} },
                "Volumes": { "/var/lib/postgresql/data": {} },
                "StopSignal": "SIGINT",
                "StopTimeout": 45,
                "Labels": {
                    "com.docker.compose.project": "shop",
                    "com.docker.compose.service": "db",
                    "com.docker.compose.config-hash": "abcdefabcdef",
                    "maintainer": "somebody@example.com"
                },
                "MacAddress": "02:42:ac:11:00:02"
            },
            "HostConfig": {
                "Binds": ["shop_db:/var/lib/postgresql/data", "/srv/conf:/etc/conf:ro"],
                "Mounts": [
                    { "Type": "volume", "Source": "shop_wal", "Target": "/wal" },
                    { "Type": "bind", "Source": "/srv/init", "Target": "/init" }
                ],
                "PortBindings": { "5432/tcp": [{ "HostIp": "127.0.0.1", "HostPort": "5432" }] },
                "RestartPolicy": { "Name": "unless-stopped" },
                "NetworkMode": "shop_default",
                "Privileged": false,
                "CapAdd": ["NET_ADMIN"],
                "ExtraHosts": ["mail:10.0.0.9"],
                "Memory": 1073741824u64,
                "PidMode": "container:fedcba9876543210",
                "VolumesFrom": ["shop-conf-1:ro"],
                "Links": ["/shop-cache-1:/shop-db-1/cache"],
                "MaskedPaths": ["/proc/kcore"],
                "ReadonlyPaths": ["/proc/bus"],
                "Runtime": "runc",
                "CgroupParent": "x"
            },
            "NetworkSettings": {
                "IPAddress": "172.17.0.2",
                "SandboxID": "ffff",
                "Networks": {
                    "shop_default": {
                        "Aliases": ["db", "shop-db-1", "0123456789ab"],
                        "IPAMConfig": { "IPv4Address": "172.20.0.5" },
                        "IPAddress": "172.20.0.5",
                        "EndpointID": "eeee",
                        "MacAddress": "02:42:ac:14:00:05"
                    },
                    "backplane": { "Aliases": ["db"], "IPAMConfig": null }
                }
            }
        })
    }

    fn spec() -> ContainerSpec {
        ContainerSpec { image: "postgres:16".into(), ..ContainerSpec::default() }
    }

    /// The list in §2.1, both halves: what is replayed is there, and what
    /// describes the container that is gone is not.
    #[test]
    fn a_container_is_asked_for_as_it_was_configured_not_as_it_was_found() {
        let made = container_body(&recorded(), &spec()).expect("a body");
        let body = &made.body;
        assert_eq!(body["Image"], "postgres:16");
        assert_eq!(body["Cmd"], json!(["postgres"]));
        assert_eq!(body["Env"][0], format!("POSTGRES_PASSWORD={SECRET}"), "to the engine, whole");
        assert_eq!(body["StopTimeout"], 45);
        assert_eq!(body["Labels"]["com.docker.compose.project"], "shop");
        assert_eq!(body["HostConfig"]["RestartPolicy"]["Name"], "unless-stopped");
        assert_eq!(body["HostConfig"]["CapAdd"], json!(["NET_ADMIN"]));
        assert_eq!(body["HostConfig"]["Memory"], 1073741824u64);
        assert_eq!(body["HostConfig"]["NetworkMode"], "shop_default");
        assert_eq!(
            body["HostConfig"]["Binds"],
            json!(["shop_db:/var/lib/postgresql/data", "/srv/conf:/etc/conf:ro"])
        );
        assert_eq!(made.binds, 2, "one in Binds and one in Mounts");

        // Not replayed: the old id's hostname, anything about the old
        // container's place on the engine, and what the engine fills in.
        assert!(body.get("Hostname").is_none(), "it was the old id");
        for gone in [
            "Id",
            "Created",
            "State",
            "LogPath",
            "ResolvConfPath",
            "GraphDriver",
            "Mounts",
            "NetworkSettings",
            "MacAddress",
            "Name",
        ] {
            assert!(body.get(gone).is_none(), "{gone}");
        }
        for gone in ["MaskedPaths", "ReadonlyPaths", "Runtime", "CgroupParent"] {
            assert!(body["HostConfig"].get(gone).is_none(), "{gone}");
        }
        let text = body.to_string();
        for gone in ["/var/lib/docker", "sha256:feedface", "172.17.0.2", "ffff", "eeee", "02:42:ac"]
        {
            assert!(!text.contains(gone), "{gone} was replayed");
        }

        // One network at creation, with its aliases less the old id; the
        // other afterwards.
        let endpoint = &body["NetworkingConfig"]["EndpointsConfig"]["shop_default"];
        assert_eq!(endpoint["Aliases"], json!(["db", "shop-db-1"]));
        assert_eq!(endpoint["IPAMConfig"]["IPv4Address"], "172.20.0.5");
        assert_eq!(made.more_networks.len(), 1);
        assert_eq!(made.more_networks[0].0, "backplane");
        assert!(made.more_networks[0].1.get("IPAMConfig").is_none());
    }

    #[test]
    fn names_that_changed_are_changed_everywhere_they_are_written() {
        let spec = ContainerSpec {
            image: "postgres:16".into(),
            volumes: BTreeMap::from([
                ("shop_db".to_string(), "shop_db-restored".to_string()),
                ("shop_wal".to_string(), "shop_wal-restored".to_string()),
            ]),
            anonymous: vec![("0a".repeat(32), "/scratch".to_string())],
            ports: BTreeMap::from([(5432, 15432)]),
            containers: BTreeMap::from([
                ("fedcba9876543210".to_string(), "shop-app-1-restored".to_string()),
                ("shop-conf-1".to_string(), "shop-conf-1-restored".to_string()),
                ("shop-cache-1".to_string(), "shop-cache-1-restored".to_string()),
            ]),
            beside_original: true,
            labels: BTreeMap::from([
                ("com.superbackup.restore".to_string(), "run-9".to_string()),
                ("maintainer".to_string(), "overridden".to_string()),
            ]),
        };
        let made = container_body(&recorded(), &spec).expect("a body");
        let hc = &made.body["HostConfig"];
        assert_eq!(
            hc["Binds"],
            json!([
                "shop_db-restored:/var/lib/postgresql/data",
                "/srv/conf:/etc/conf:ro",
                format!("{}:/scratch", "0a".repeat(32)),
            ]),
            "a host folder is never taken for a volume"
        );
        assert_eq!(hc["Mounts"][0]["Source"], "shop_wal-restored");
        assert_eq!(hc["Mounts"][1]["Source"], "/srv/init");
        assert_eq!(hc["PortBindings"]["5432/tcp"][0]["HostPort"], "15432");
        assert_eq!(hc["PortBindings"]["5432/tcp"][0]["HostIp"], "127.0.0.1");
        assert_eq!(hc["PidMode"], "container:shop-app-1-restored");
        assert_eq!(hc["VolumesFrom"], json!(["shop-conf-1-restored:ro"]));
        assert_eq!(hc["Links"], json!(["shop-cache-1-restored:cache"]));

        // Beside its original it is not the project's container, and does
        // not ask for the original's address.
        let labels = made.body["Labels"].as_object().expect("labels");
        assert!(!labels.keys().any(|k| k.starts_with("com.docker.compose.")), "{labels:?}");
        assert_eq!(labels["com.superbackup.restore"], "run-9");
        assert_eq!(labels["maintainer"], "overridden", "ours are added last");
        let endpoint = &made.body["NetworkingConfig"]["EndpointsConfig"]["shop_default"];
        assert!(endpoint.get("IPAMConfig").is_none());
    }

    #[test]
    fn a_container_on_the_hosts_network_asks_for_no_network_of_its_own() {
        let mut inspect = recorded();
        inspect["HostConfig"]["NetworkMode"] = json!("host");
        let made = container_body(&inspect, &spec()).expect("a body");
        assert!(made.body.get("NetworkingConfig").is_none());
        assert!(made.more_networks.is_empty());
        assert_eq!(made.body["HostConfig"]["NetworkMode"], "host");

        // The default bridge is asked for by saying nothing about it.
        let mut inspect = recorded();
        inspect["HostConfig"]["NetworkMode"] = json!("default");
        inspect["NetworkSettings"]["Networks"] = json!({ "bridge": { "Aliases": null } });
        let made = container_body(&inspect, &spec()).expect("a body");
        assert_eq!(made.body["HostConfig"]["NetworkMode"], "default");
        assert!(made.body["NetworkingConfig"]["EndpointsConfig"].get("bridge").is_some());
    }

    #[test]
    fn a_description_with_nothing_in_it_is_refused_in_a_sentence() {
        let refused = container_body(&json!({ "Id": "x" }), &spec()).expect_err("no Config");
        assert!(refused.contains("no configuration"), "{refused}");
        let refused = container_body(&recorded(), &ContainerSpec::default()).expect_err("no image");
        assert!(refused.contains("no image"), "{refused}");
    }

    #[test]
    fn a_network_is_asked_for_by_what_it_was_not_by_what_it_had() {
        let recorded = json!({
            "Name": "shop_default",
            "Id": "9999",
            "Created": "2026-01-01T00:00:00Z",
            "Scope": "local",
            "Driver": "bridge",
            "EnableIPv6": false,
            "Internal": true,
            "Attachable": false,
            "IPAM": { "Driver": "default", "Options": null,
                      "Config": [{ "Subnet": "172.20.0.0/16", "Gateway": "172.20.0.1" }] },
            "Containers": { "0123": { "Name": "shop-db-1", "IPv4Address": "172.20.0.5/16" } },
            "Options": { "com.docker.network.bridge.name": "br-shop" },
            "Labels": { "com.docker.compose.network": "default" }
        });
        let ours = BTreeMap::from([("com.superbackup.restore".to_string(), "run-9".to_string())]);
        let body = network_body(&recorded, "shop_default", &ours, true).expect("a body");
        assert_eq!(body["Name"], "shop_default");
        assert_eq!(body["Driver"], "bridge");
        assert_eq!(body["Internal"], true);
        assert_eq!(body["IPAM"]["Config"][0]["Subnet"], "172.20.0.0/16");
        assert_eq!(body["Labels"]["com.docker.compose.network"], "default");
        assert_eq!(body["Labels"]["com.superbackup.restore"], "run-9");
        for gone in ["Id", "Created", "Containers", "Scope"] {
            assert!(body.get(gone).is_none(), "{gone}");
        }
        // With another address range: the engine chooses.
        let body = network_body(&recorded, "shop_default", &ours, false).expect("a body");
        assert!(body["IPAM"].get("Config").is_none());

        let mut cluster = recorded.clone();
        cluster["Scope"] = json!("swarm");
        assert!(network_body(&cluster, "ingress", &ours, true).is_err());
    }

    #[test]
    fn what_an_engine_quotes_back_is_struck_out_before_anyone_reads_it() {
        let redactor = Redactor::new(&recorded(), &["shop-db-1", "postgres:16", "shop_db"]);
        let said = format!(
            "invalid environment variable: POSTGRES_PASSWORD={SECRET} for shop-db-1 \
             (somebody@example.com, abcdefabcdef)"
        );
        let cleaned = redactor.clean(&said);
        assert!(!cleaned.contains(SECRET), "{cleaned}");
        assert!(!cleaned.contains("somebody@example.com"), "{cleaned}");
        assert!(!cleaned.contains("abcdefabcdef"), "{cleaned}");
        assert!(cleaned.contains("POSTGRES_PASSWORD=[hidden]"), "the name stays: {cleaned}");
        assert!(cleaned.contains("shop-db-1"), "what is shown anyway stays: {cleaned}");
        // Short values are not secrets worth the damage of striking them.
        assert_eq!(redactor.clean("the project shop has a db"), "the project shop has a db");
    }
}
