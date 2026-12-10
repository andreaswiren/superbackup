//! The index written into every container and WSL snapshot.
//!
//! # Why a snapshot needs one
//!
//! A container snapshot is a folder of tars and JSON documents. Without an
//! index, restoring it means opening every file to find out what it is; and
//! *listing* it — "which containers are in Tuesday's backup?" — means the
//! same, over the network, for every snapshot. The manifest is the one small
//! file that answers both, and it is written **last**, so a snapshot that has
//! one is a snapshot whose parts all finished.
//!
//! # It has to outlive what it describes
//!
//! The container may be deleted, the engine reinstalled, the machine
//! replaced. So the manifest carries everything needed to *show* a backed-up
//! container — its name, image, project, sizes — and never refers to the live
//! engine for any of it.
//!
//! # It has to outlive this version of the program
//!
//! Twice over:
//!
//! - **A newer superbackup wrote it.** Every struct keeps the fields it does
//!   not know (`extra`), every enum has a catch-all, and `version` alone
//!   never refuses a file: only `min_reader_version` does, which a future
//!   writer raises when an old reader would restore something *wrong* rather
//!   than merely incomplete.
//! - **An older superbackup wrote it.** Every field but the envelope has a
//!   default.
//!
//! # It is not trusted
//!
//! A manifest comes out of a repository, which may be on somebody else's
//! server. The names of the files it points at are never taken from it:
//! they are *derived* from keys, and a key that is not a plain file name is
//! refused at parse time. A manifest cannot make a restore read
//! `../../somewhere`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// `schema` of a container snapshot's manifest.
pub const SCHEMA_CONTAINERS: &str = "superbackup.containers";
/// `schema` of a WSL snapshot's manifest.
pub const SCHEMA_WSL: &str = "superbackup.wsl";
/// The manifest version this build writes, and the newest it fully
/// understands.
pub const VERSION: u32 = 1;
/// The file's name at the root of the snapshot.
pub const FILE_NAME: &str = "manifest.json";

/// The tag every container snapshot carries, so they can be found among a
/// repository's other snapshots without opening any.
pub const TAG_KIND: &str = "superbackup-kind";

fn one() -> u32 {
    1
}

/// Why a manifest cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    #[error("this is not a superbackup snapshot index: {0}")]
    NotAManifest(String),

    #[error("this snapshot holds {found:?}, not {expected}")]
    WrongSchema { found: String, expected: &'static str },

    /// Written by a version that says older readers must not try.
    #[error(
        "this snapshot was made by a newer superbackup and needs version {needs} of the \
         snapshot format to restore; this build understands up to {understands}. Update \
         superbackup."
    )]
    TooNew { needs: u32, understands: u32 },

    /// A key that is not a plain file name. See the module notes on trust.
    #[error("this snapshot's index names a part {0:?}, which is not a name it could have written")]
    UnsafeKey(String),
}

/// A file-name-safe, collision-free stand-in for a name.
///
/// Container, volume and image names become file names inside the snapshot.
/// They may contain `/` and `:` (images), differ only in case (which Windows
/// folds), or be long. So: the readable part, cleaned and shortened, then a
/// dash and eight hex digits of the SHA-256 of the *original* name. Two names
/// that clean to the same text still get different keys, and the same name
/// always gets the same key — which keeps a volume's path stable between
/// snapshots, and that is what lets kopia deduplicate it.
pub fn part_key(name: &str) -> String {
    let mut readable: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' })
        .take(48)
        .collect();
    // A leading dot hides the file on Unix and a trailing one is dropped by
    // Windows.
    readable = readable.trim_matches('.').to_string();
    if readable.is_empty() {
        readable.push('x');
    }
    let digest = Sha256::digest(name.as_bytes());
    format!("{readable}-{}", hex::encode(&digest[..4]))
}

/// Could [`part_key`] have produced this?
pub fn is_safe_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key != "."
        && key != ".."
        && !key.starts_with('.')
        && key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Where each part lives inside the snapshot. Always forward slashes: these
/// are paths inside a snapshot, not on a disk.
pub mod paths {
    pub fn container_inspect(key: &str) -> String {
        format!("containers/{key}/inspect.json")
    }
    pub fn image(key: &str) -> String {
        format!("images/{key}.tar")
    }
    pub fn volume(key: &str) -> String {
        format!("volumes/{key}.tar")
    }
    pub fn volume_index(key: &str) -> String {
        format!("volumes/{key}.index.jsonl")
    }
    pub fn network(key: &str) -> String {
        format!("networks/{key}.json")
    }
    pub fn compose_project(key: &str) -> String {
        format!("compose/{key}/project.json")
    }
    /// The `n`th file of a compose project, numbered so two files of the
    /// same name from different folders cannot collide.
    pub fn compose_file(key: &str, n: usize, file_name: &str) -> String {
        format!("compose/{key}/files/{n}-{file_name}")
    }
    pub fn distro(key: &str) -> String {
        format!("distros/{key}.tar")
    }
}

// ---------------------------------------------------------------------------
// Small vocabularies, each with a catch-all
// ---------------------------------------------------------------------------

/// What a container was doing when it was backed up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Running,
    Paused,
    #[default]
    Stopped,
    #[serde(other)]
    Unknown,
}

/// What superbackup did to a container for the copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Applied {
    Stopped,
    Paused,
    /// Left as it was: not running, or copied live.
    #[default]
    Nothing,
    #[serde(other)]
    Unknown,
}

/// How trustworthy a volume's copy is. Ordered: greater is better.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VolumeConsistency {
    /// Something was writing while it was copied. May not open.
    #[default]
    Live,
    /// Every writer was frozen. As if the power had been cut: a database
    /// recovers from its journal.
    Paused,
    /// Nothing was running that could write to it.
    Stopped,
    /// Something we could not recognise, from a newer writer. Sorts lowest:
    /// what is not understood is not vouched for.
    #[serde(other)]
    Unknown,
}

impl PartialOrd for VolumeConsistency {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for VolumeConsistency {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.rank().cmp(&other.rank())
    }
}

impl VolumeConsistency {
    fn rank(self) -> u8 {
        match self {
            Self::Unknown => 0,
            Self::Live => 1,
            Self::Paused => 2,
            Self::Stopped => 3,
        }
    }

    /// One line for the restore screen.
    pub fn describe(self) -> &'static str {
        match self {
            Self::Stopped => "copied with everything that writes to it stopped",
            Self::Paused => "copied with everything that writes to it paused",
            Self::Live => "copied while in use; files that were being written may be damaged",
            Self::Unknown => "copied in a way this version of superbackup does not recognise",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MountKind {
    Volume,
    Bind,
    Tmpfs,
    #[default]
    #[serde(other)]
    Other,
}

impl MountKind {
    pub fn from_engine(kind: &str) -> MountKind {
        match kind.to_ascii_lowercase().as_str() {
            "volume" => MountKind::Volume,
            "bind" => MountKind::Bind,
            "tmpfs" => MountKind::Tmpfs,
            _ => MountKind::Other,
        }
    }
}

// ---------------------------------------------------------------------------
// The container manifest
// ---------------------------------------------------------------------------

/// The index of a container snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: String,
    pub version: u32,
    /// The oldest reader that may restore from this. Raised only when an
    /// older reader would get something *wrong*.
    #[serde(default = "one")]
    pub min_reader_version: u32,
    /// RFC 3339, UTC.
    #[serde(default)]
    pub created_at: String,
    /// `superbackup 0.11.1`.
    #[serde(default)]
    pub created_by: String,
    #[serde(default)]
    pub run_id: String,
    #[serde(default)]
    pub engine: EngineRecord,
    /// The job's choices, for the record. Never interpreted on restore, so
    /// kept as whatever JSON the writer produced.
    #[serde(default)]
    pub options: Value,
    #[serde(default)]
    pub containers: Vec<ContainerRecord>,
    #[serde(default)]
    pub images: Vec<ImageRecord>,
    #[serde(default)]
    pub volumes: Vec<VolumeRecord>,
    #[serde(default)]
    pub networks: Vec<NetworkRecord>,
    #[serde(default)]
    pub compose: Vec<ComposeRecord>,
    #[serde(default)]
    pub warnings: Vec<WarningRecord>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// The engine a snapshot was taken from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EngineRecord {
    /// `npipe:////./pipe/docker_engine`
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub context: Option<String>,
    /// "Docker Desktop", "Kiri", …
    #[serde(default)]
    pub product: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub api_version: String,
    /// `linux` or `windows`: what the *containers* run on.
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub arch: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ContainerRecord {
    /// What makes this "the same container" as one in another snapshot:
    /// `project/service` for compose, the name otherwise. Ids change on every
    /// recreation and are not it.
    pub identity: String,
    pub key: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub image_id: String,
    /// The reference the container was created from: `postgres:16`.
    #[serde(default)]
    pub image_ref: String,
    /// The image's part in this snapshot, when it has one.
    #[serde(default)]
    pub image_key: Option<String>,
    #[serde(default)]
    pub state: RunState,
    #[serde(default)]
    pub applied: Applied,
    #[serde(default)]
    pub compose: Option<ComposeRef>,
    /// "PostgreSQL", when the image was recognised as a database.
    #[serde(default)]
    pub database: Option<String>,
    #[serde(default)]
    pub platform_os: String,
    #[serde(default)]
    pub auto_remove: bool,
    #[serde(default)]
    pub mounts: Vec<MountRecord>,
    #[serde(default)]
    pub networks: Vec<String>,
    #[serde(default)]
    pub published_ports: Vec<u16>,
    /// Identities of the containers this one must start after.
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// Bytes written outside volumes, which are **not** in the snapshot.
    #[serde(default)]
    pub writable_layer_bytes: Option<u64>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposeRef {
    pub project: String,
    #[serde(default)]
    pub service: String,
    #[serde(default)]
    pub number: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MountRecord {
    #[serde(default)]
    pub kind: MountKind,
    /// The volume's name, for a volume mount.
    #[serde(default)]
    pub volume: Option<String>,
    /// For a bind mount: the path as the engine saw it.
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub destination: String,
    #[serde(default)]
    pub rw: bool,
    /// Whether its contents are in this snapshot. Always `false` for a bind
    /// mount: a folder on the host is a folder job's business.
    #[serde(default)]
    pub included: bool,
    /// For a bind mount: the same folder as this machine names it, when that
    /// could be worked out.
    #[serde(default)]
    pub host_path: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImageRecord {
    pub key: String,
    #[serde(default)]
    pub id: String,
    /// Tags it had: `["shop-web:latest"]`.
    #[serde(default)]
    pub references: Vec<String>,
    /// Whether a registry could supply it again.
    #[serde(default)]
    pub pullable: bool,
    /// `name@sha256:…`, for pulling exactly this image.
    #[serde(default)]
    pub digests: Vec<String>,
    #[serde(default)]
    pub size: Option<u64>,
    /// Whether `images/<key>.tar` is in the snapshot.
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub os: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VolumeRecord {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub driver: String,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
    #[serde(default)]
    pub anonymous: bool,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub consistency: VolumeConsistency,
    /// How the bytes were read. `engine_archive` is the engine's own tar of
    /// the volume through a never-started container; a later version may add
    /// others with different fidelity.
    #[serde(default)]
    pub capture: String,
    /// Whether `volumes/<key>.index.jsonl` (a listing of the tar) is present.
    #[serde(default)]
    pub indexed: bool,
    /// Identities of the containers that had it mounted.
    #[serde(default)]
    pub used_by: Vec<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// [`VolumeRecord::capture`] for the only method there is so far.
pub const CAPTURE_ENGINE_ARCHIVE: &str = "engine_archive";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NetworkRecord {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub driver: String,
    #[serde(default)]
    pub subnets: Vec<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ComposeRecord {
    pub key: String,
    pub project: String,
    /// The folder compose was run in, as the process that ran it saw it.
    #[serde(default)]
    pub working_dir: Option<String>,
    #[serde(default)]
    pub files: Vec<ComposeFileRecord>,
    #[serde(default)]
    pub services: Vec<String>,
    /// The WSL distribution the files were inside, when the engine said.
    #[serde(default)]
    pub engine_distro: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ComposeFileRecord {
    /// Where it was.
    pub original: String,
    /// `compose` for a compose file, `env` for an environment file.
    #[serde(default)]
    pub role: String,
    /// Its path inside the snapshot, or `None` if it could not be read.
    #[serde(default)]
    pub stored: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Something the person restoring should know, in words that still make
/// sense years later without this program's source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarningRecord {
    pub code: String,
    pub message: String,
}

/// The envelope, read first and on its own: enough to decide whether to go
/// on, without requiring the rest to make sense.
#[derive(Debug, Deserialize)]
struct Envelope {
    #[serde(default)]
    schema: String,
    #[serde(default = "one")]
    min_reader_version: u32,
}

fn check_envelope(bytes: &[u8], expected: &'static str) -> Result<(), ManifestError> {
    let envelope: Envelope =
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
            .map_err(|e| ManifestError::NotAManifest(e.to_string()))?;
    if envelope.schema != expected {
        return Err(ManifestError::WrongSchema { found: envelope.schema, expected });
    }
    if envelope.min_reader_version > VERSION {
        return Err(ManifestError::TooNew {
            needs: envelope.min_reader_version,
            understands: VERSION,
        });
    }
    Ok(())
}

fn check_keys<'a>(keys: impl Iterator<Item = &'a str>) -> Result<(), ManifestError> {
    for key in keys {
        if !is_safe_key(key) {
            return Err(ManifestError::UnsafeKey(key.to_string()));
        }
    }
    Ok(())
}

impl Manifest {
    /// An empty manifest of this build's version.
    pub fn new(created_at: String, run_id: String) -> Manifest {
        Manifest {
            schema: SCHEMA_CONTAINERS.to_string(),
            version: VERSION,
            min_reader_version: 1,
            created_at,
            created_by: concat!("superbackup ", env!("CARGO_PKG_VERSION")).to_string(),
            run_id,
            engine: EngineRecord::default(),
            options: Value::Null,
            containers: Vec::new(),
            images: Vec::new(),
            volumes: Vec::new(),
            networks: Vec::new(),
            compose: Vec::new(),
            warnings: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    /// Read a manifest out of a snapshot.
    ///
    /// Refuses a file that is not one, one of the other kind, one that says
    /// this build is too old for it, and one whose part names are not names.
    /// Accepts everything else, including fields and values from a future
    /// version.
    pub fn parse(bytes: &[u8]) -> Result<Manifest, ManifestError> {
        check_envelope(bytes, SCHEMA_CONTAINERS)?;
        let manifest: Manifest =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
                .map_err(|e| ManifestError::NotAManifest(e.to_string()))?;
        check_keys(
            manifest
                .containers
                .iter()
                .map(|c| c.key.as_str())
                .chain(manifest.containers.iter().filter_map(|c| c.image_key.as_deref()))
                .chain(manifest.images.iter().map(|i| i.key.as_str()))
                .chain(manifest.volumes.iter().map(|v| v.key.as_str()))
                .chain(manifest.networks.iter().map(|n| n.key.as_str()))
                .chain(manifest.compose.iter().map(|c| c.key.as_str())),
        )?;
        Ok(manifest)
    }

    /// The bytes to write. Pretty-printed: this file is the thing a person
    /// opens when every other tool has failed them.
    pub fn to_bytes(&self) -> Vec<u8> {
        // A struct of strings, numbers and maps with string keys cannot fail
        // to serialize; the fallback is there so this is not a panic if that
        // ever stops being true.
        let mut out = serde_json::to_vec_pretty(self).unwrap_or_else(|_| b"{}".to_vec());
        out.push(b'\n');
        out
    }

    /// True when a newer version wrote it: restorable, but possibly with
    /// parts this build does not know to restore.
    pub fn is_from_a_newer_version(&self) -> bool {
        self.version > VERSION
    }

    pub fn volume(&self, name: &str) -> Option<&VolumeRecord> {
        self.volumes.iter().find(|v| v.name == name)
    }

    pub fn image(&self, key: &str) -> Option<&ImageRecord> {
        self.images.iter().find(|i| i.key == key)
    }

    pub fn container(&self, identity: &str) -> Option<&ContainerRecord> {
        self.containers.iter().find(|c| c.identity == identity)
    }

    /// One line for a list of snapshots: "3 containers (shop, blog), 2
    /// volumes, 2 images".
    pub fn summary(&self) -> String {
        let mut groups: Vec<String> = Vec::new();
        for container in &self.containers {
            let label = match &container.compose {
                Some(compose) => compose.project.clone(),
                None => container.name.clone(),
            };
            if !groups.contains(&label) {
                groups.push(label);
            }
        }
        let names = shorten_list(&groups, 4);
        let plural = |n: usize, one: &str, many: &str| {
            if n == 1 {
                format!("1 {one}")
            } else {
                format!("{n} {many}")
            }
        };
        let mut out = plural(self.containers.len(), "container", "containers");
        if !names.is_empty() {
            out.push_str(&format!(" ({names})"));
        }
        out.push_str(&format!(", {}", plural(self.volumes.len(), "volume", "volumes")));
        let archived = self.images.iter().filter(|i| i.archived).count();
        out.push_str(&format!(", {}", plural(archived, "image", "images")));
        out
    }

    /// Tags for the kopia snapshot, so container snapshots can be found and
    /// listed without downloading anything.
    ///
    /// Bounded: a snapshot's tags travel with every listing of the
    /// repository, so a machine with five hundred containers must not put
    /// five hundred names in them.
    pub fn tags(&self) -> BTreeMap<String, String> {
        let mut tags = BTreeMap::new();
        tags.insert(TAG_KIND.to_string(), "containers".to_string());
        tags.insert("superbackup-engine".to_string(), truncate(&self.engine.product, 64));
        let identities: Vec<String> = self.containers.iter().map(|c| c.identity.clone()).collect();
        tags.insert("superbackup-containers".to_string(), bounded_join(&identities, 1024));
        tags.insert("superbackup-count".to_string(), self.containers.len().to_string());
        tags
    }
}

/// "a, b, c and 4 more"
fn shorten_list(items: &[String], show: usize) -> String {
    if items.len() <= show {
        return items.join(", ");
    }
    format!("{} and {} more", items[..show].join(", "), items.len() - show)
}

fn truncate(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// Join with commas until `max` bytes would be passed, then say how many
/// were left out.
fn bounded_join(items: &[String], max: usize) -> String {
    let mut out = String::new();
    for (i, item) in items.iter().enumerate() {
        let addition = if out.is_empty() { item.len() } else { item.len() + 1 };
        if out.len() + addition > max {
            let left = items.len() - i;
            out.push_str(&format!(" (+{left})"));
            return out;
        }
        if !out.is_empty() {
            out.push(',');
        }
        out.push_str(item);
    }
    out
}

// ---------------------------------------------------------------------------
// The WSL manifest
// ---------------------------------------------------------------------------

/// The index of a WSL snapshot. The same envelope and the same promises.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WslManifest {
    pub schema: String,
    pub version: u32,
    #[serde(default = "one")]
    pub min_reader_version: u32,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub created_by: String,
    #[serde(default)]
    pub run_id: String,
    /// WSL's own version at backup time, as `wsl --version` gave it.
    #[serde(default)]
    pub wsl_version: String,
    #[serde(default)]
    pub distros: Vec<DistroRecord>,
    #[serde(default)]
    pub warnings: Vec<WarningRecord>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// How a distribution was captured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DistroCapture {
    /// `wsl --export`: the whole distribution, stopped for it. Restorable
    /// with `wsl --import`.
    #[default]
    FullExport,
    /// A tar made inside the running distribution. Restorable with
    /// `wsl --import` only when it covered the whole system.
    LiveArchive,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DistroRecord {
    pub key: String,
    pub name: String,
    /// The registration's GUID. Informational: an import gets a new one.
    #[serde(default)]
    pub guid: Option<String>,
    /// 1 or 2.
    #[serde(default)]
    pub wsl_generation: u8,
    /// The default user's id. **Not in the tar**: an import comes back as
    /// root until this is put back.
    #[serde(default)]
    pub default_uid: Option<u32>,
    /// The same user by name, when it could be resolved at backup time.
    #[serde(default)]
    pub default_user: Option<String>,
    /// `ubuntu`, `debian`, …
    #[serde(default)]
    pub flavor: Option<String>,
    #[serde(default)]
    pub os_version: Option<String>,
    #[serde(default)]
    pub was_running: bool,
    #[serde(default)]
    pub capture: DistroCapture,
    /// For a live archive: what was archived. `["."]` is the whole system.
    #[serde(default)]
    pub paths: Vec<String>,
    /// Bytes of the archive.
    #[serde(default)]
    pub size: Option<u64>,
    /// Bytes of the virtual disk at backup time — what a restore may need.
    #[serde(default)]
    pub disk_size: Option<u64>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl DistroRecord {
    /// Whether `wsl --import` of this archive gives back a distribution.
    pub fn is_importable(&self) -> bool {
        match self.capture {
            DistroCapture::FullExport => true,
            DistroCapture::LiveArchive => self.paths.iter().any(|p| p == "." || p == "/"),
            DistroCapture::Unknown => false,
        }
    }
}

impl WslManifest {
    pub fn new(created_at: String, run_id: String) -> WslManifest {
        WslManifest {
            schema: SCHEMA_WSL.to_string(),
            version: VERSION,
            min_reader_version: 1,
            created_at,
            created_by: concat!("superbackup ", env!("CARGO_PKG_VERSION")).to_string(),
            run_id,
            wsl_version: String::new(),
            distros: Vec::new(),
            warnings: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<WslManifest, ManifestError> {
        check_envelope(bytes, SCHEMA_WSL)?;
        let manifest: WslManifest =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
                .map_err(|e| ManifestError::NotAManifest(e.to_string()))?;
        check_keys(manifest.distros.iter().map(|d| d.key.as_str()))?;
        Ok(manifest)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = serde_json::to_vec_pretty(self).unwrap_or_else(|_| b"{}".to_vec());
        out.push(b'\n');
        out
    }

    pub fn summary(&self) -> String {
        let names: Vec<String> = self.distros.iter().map(|d| d.name.clone()).collect();
        match names.len() {
            0 => "no distributions".to_string(),
            1 => format!("WSL distribution {}", names[0]),
            n => format!("{n} WSL distributions ({})", shorten_list(&names, 4)),
        }
    }

    pub fn tags(&self) -> BTreeMap<String, String> {
        let mut tags = BTreeMap::new();
        tags.insert(TAG_KIND.to_string(), "wsl".to_string());
        let names: Vec<String> = self.distros.iter().map(|d| d.name.clone()).collect();
        tags.insert("superbackup-distros".to_string(), bounded_join(&names, 1024));
        tags
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Manifest {
        let mut manifest = Manifest::new("2026-12-10T09:00:00Z".into(), "run-1".into());
        manifest.engine = EngineRecord {
            endpoint: "npipe:////./pipe/docker_engine".into(),
            context: Some("default".into()),
            product: "Docker Desktop".into(),
            version: "27.5.1".into(),
            api_version: "1.47".into(),
            os: "linux".into(),
            arch: "amd64".into(),
            extra: BTreeMap::new(),
        };
        manifest.options = json!({ "consistency": "stop" });
        manifest.containers.push(ContainerRecord {
            identity: "shop/db".into(),
            key: part_key("shop-db-1"),
            id: "c".repeat(64),
            name: "shop-db-1".into(),
            image_id: "sha256:1111".into(),
            image_ref: "postgres:16".into(),
            image_key: Some(part_key("postgres:16")),
            state: RunState::Running,
            applied: Applied::Stopped,
            compose: Some(ComposeRef { project: "shop".into(), service: "db".into(), number: 1 }),
            database: Some("PostgreSQL".into()),
            platform_os: "linux".into(),
            mounts: vec![
                MountRecord {
                    kind: MountKind::Volume,
                    volume: Some("shop_pgdata".into()),
                    destination: "/var/lib/postgresql/data".into(),
                    rw: true,
                    included: true,
                    ..MountRecord::default()
                },
                MountRecord {
                    kind: MountKind::Bind,
                    source: "/mnt/c/work/shop/init".into(),
                    destination: "/docker-entrypoint-initdb.d".into(),
                    host_path: Some(r"C:\work\shop\init".into()),
                    ..MountRecord::default()
                },
            ],
            networks: vec!["shop_default".into()],
            published_ports: vec![5432],
            ..ContainerRecord::default()
        });
        manifest.images.push(ImageRecord {
            key: part_key("postgres:16"),
            id: "sha256:1111".into(),
            references: vec!["postgres:16".into()],
            pullable: true,
            archived: true,
            size: Some(438_000_000),
            os: "linux".into(),
            ..ImageRecord::default()
        });
        manifest.volumes.push(VolumeRecord {
            key: part_key("shop_pgdata"),
            name: "shop_pgdata".into(),
            driver: "local".into(),
            size: Some(1_098_514_432),
            consistency: VolumeConsistency::Stopped,
            capture: CAPTURE_ENGINE_ARCHIVE.into(),
            used_by: vec!["shop/db".into()],
            ..VolumeRecord::default()
        });
        manifest.warnings.push(WarningRecord {
            code: "bind_mount_not_included".into(),
            message: "The folder C:\\work\\shop\\init is not in this backup.".into(),
        });
        manifest
    }

    #[test]
    fn a_manifest_survives_being_written_and_read_back() {
        let original = sample();
        let read = Manifest::parse(&original.to_bytes()).expect("reads its own output");
        assert_eq!(read, original);
        assert!(!read.is_from_a_newer_version());
        assert_eq!(
            read.volume("shop_pgdata").map(|v| v.consistency),
            Some(VolumeConsistency::Stopped)
        );
        assert_eq!(read.container("shop/db").map(|c| c.name.as_str()), Some("shop-db-1"));
    }

    /// What a manifest from next year looks like to this build: a higher
    /// version, fields nobody has heard of at every level, enum values that
    /// do not exist yet. It reads, it keeps what it did not understand, and
    /// writing it back loses nothing.
    #[test]
    fn a_manifest_from_a_newer_version_reads_and_keeps_what_it_did_not_understand() {
        let mut future: Value = serde_json::from_slice(&sample().to_bytes()).expect("json");
        future["version"] = json!(7);
        future["signature"] = json!({ "alg": "ed25519", "value": "abcd" });
        future["containers"][0]["healthcheck_at_backup"] = json!("healthy");
        future["containers"][0]["state"] = json!("hibernating");
        future["containers"][0]["applied"] = json!("checkpointed");
        future["containers"][0]["mounts"][0]["kind"] = json!("image");
        future["containers"][0]["mounts"][0]["subpath"] = json!("data");
        future["volumes"][0]["consistency"] = json!("snapshotted");
        future["volumes"][0]["capture"] = json!("btrfs_send");
        future["engine"]["cluster"] = json!("swarm-1");

        let read = Manifest::parse(future.to_string().as_bytes()).expect("still reads");
        assert!(read.is_from_a_newer_version());
        assert_eq!(read.containers[0].state, RunState::Unknown);
        assert_eq!(read.containers[0].applied, Applied::Unknown);
        assert_eq!(read.containers[0].mounts[0].kind, MountKind::Other);
        assert_eq!(read.volumes[0].consistency, VolumeConsistency::Unknown);
        assert_eq!(read.volumes[0].capture, "btrfs_send");
        assert_eq!(read.extra["signature"]["alg"], "ed25519");
        assert_eq!(read.containers[0].extra["healthcheck_at_backup"], "healthy");
        assert_eq!(read.containers[0].mounts[0].extra["subpath"], "data");
        assert_eq!(read.engine.extra["cluster"], "swarm-1");

        // Unknown fields are carried through a rewrite.
        let rewritten: Value = serde_json::from_slice(&read.to_bytes()).expect("json");
        assert_eq!(rewritten["signature"], future["signature"]);
        assert_eq!(rewritten["containers"][0]["healthcheck_at_backup"], "healthy");
        assert_eq!(rewritten["volumes"][0]["capture"], "btrfs_send");
    }

    /// The only thing that refuses a newer file is the file saying so.
    #[test]
    fn only_min_reader_version_refuses_a_newer_manifest() {
        let mut future: Value = serde_json::from_slice(&sample().to_bytes()).expect("json");
        future["version"] = json!(3);
        future["min_reader_version"] = json!(1);
        assert!(Manifest::parse(future.to_string().as_bytes()).is_ok());

        future["min_reader_version"] = json!(2);
        let refused = Manifest::parse(future.to_string().as_bytes()).expect_err("too new");
        assert_eq!(refused, ManifestError::TooNew { needs: 2, understands: VERSION });
        assert!(refused.to_string().contains("Update superbackup"), "{refused}");
    }

    /// The oldest manifest there could be: the envelope and nothing else.
    #[test]
    fn a_manifest_with_only_its_envelope_reads_as_an_empty_snapshot() {
        let bare = br#"{"schema":"superbackup.containers","version":1}"#;
        let read = Manifest::parse(bare).expect("reads");
        assert_eq!(read.min_reader_version, 1);
        assert!(read.containers.is_empty() && read.volumes.is_empty());
        assert_eq!(read.summary(), "0 containers, 0 volumes, 0 images");

        // With a byte-order mark, as a Windows editor would save it.
        let mut with_bom = b"\xef\xbb\xbf".to_vec();
        with_bom.extend_from_slice(bare);
        assert!(Manifest::parse(&with_bom).is_ok());
    }

    #[test]
    fn something_that_is_not_a_container_manifest_is_named_as_what_it_is() {
        assert!(matches!(Manifest::parse(b"not json"), Err(ManifestError::NotAManifest(_))));
        assert!(matches!(Manifest::parse(b"[1,2,3]"), Err(ManifestError::NotAManifest(_))));
        assert_eq!(
            Manifest::parse(br#"{"schema":"superbackup.wsl","version":1}"#),
            Err(ManifestError::WrongSchema {
                found: "superbackup.wsl".into(),
                expected: SCHEMA_CONTAINERS
            })
        );
        assert!(matches!(Manifest::parse(b"{}"), Err(ManifestError::WrongSchema { .. })));
    }

    /// A manifest from an untrusted repository cannot point a restore
    /// outside the snapshot.
    #[test]
    fn a_part_name_that_is_not_a_plain_file_name_is_refused() {
        for bad in ["../../etc/passwd", "a/b", r"a\b", "..", ".", "", ".hidden", "C:evil", "a b"] {
            let mut tampered = sample();
            tampered.volumes[0].key = bad.to_string();
            assert_eq!(
                Manifest::parse(&tampered.to_bytes()),
                Err(ManifestError::UnsafeKey(bad.to_string())),
                "{bad:?}"
            );
        }
        let mut image_key = sample();
        image_key.containers[0].image_key = Some("../x".into());
        assert!(matches!(Manifest::parse(&image_key.to_bytes()), Err(ManifestError::UnsafeKey(_))));
    }

    /// Keys are stable, distinct, and safe on every filesystem we write to.
    #[test]
    fn part_keys_are_stable_distinct_and_plain_file_names() {
        assert_eq!(part_key("shop_pgdata"), part_key("shop_pgdata"));
        assert!(part_key("shop_pgdata").starts_with("shop_pgdata-"));

        // Names that clean to the same text, or differ only in case (which
        // Windows would fold), still get different keys.
        let pairs =
            [("ghcr.io/acme/web:1", "ghcr.io_acme_web_1"), ("Data", "data"), ("a:b", "a/b")];
        for (left, right) in pairs {
            assert_ne!(
                part_key(left).to_lowercase(),
                part_key(right).to_lowercase(),
                "{left} / {right}"
            );
        }

        let long = "x".repeat(300);
        for name in [
            "ghcr.io/acme/web:1.2@sha256:ff",
            "..",
            "",
            "CON",
            "weird name ü",
            ".env",
            long.as_str(),
        ] {
            let key = part_key(name);
            assert!(is_safe_key(&key), "{name:?} -> {key:?}");
            assert!(key.len() <= 64, "{key}");
        }
        assert_eq!(
            paths::volume(&part_key("shop_pgdata")),
            format!("volumes/{}.tar", part_key("shop_pgdata"))
        );
        assert_eq!(
            paths::compose_file("shop-1a2b3c4d", 0, "compose.yaml"),
            "compose/shop-1a2b3c4d/files/0-compose.yaml"
        );
    }

    /// What is not understood is not vouched for.
    #[test]
    fn consistency_orders_from_least_to_most_trustworthy() {
        use VolumeConsistency::*;
        assert!(Unknown < Live && Live < Paused && Paused < Stopped);
        assert_eq!([Stopped, Live, Paused].into_iter().min(), Some(Live));
    }

    #[test]
    fn the_summary_and_tags_describe_a_snapshot_without_the_engine() {
        let manifest = sample();
        assert_eq!(manifest.summary(), "1 container (shop), 1 volume, 1 image");
        let tags = manifest.tags();
        assert_eq!(tags[TAG_KIND], "containers");
        assert_eq!(tags["superbackup-containers"], "shop/db");
        assert_eq!(tags["superbackup-engine"], "Docker Desktop");
    }

    /// Five hundred containers do not become five hundred names in a tag.
    #[test]
    fn tags_stay_small_however_many_containers_there_are() {
        let mut manifest = sample();
        manifest.containers = (0..500)
            .map(|i| ContainerRecord {
                identity: format!("project-{i}/service-with-a-long-name"),
                key: part_key(&format!("c{i}")),
                name: format!("standalone-{i}"),
                ..ContainerRecord::default()
            })
            .collect();
        let tags = manifest.tags();
        let total: usize = tags.iter().map(|(k, v)| k.len() + v.len()).sum();
        assert!(total < 2048, "{total} bytes of tags");
        assert!(
            tags["superbackup-containers"].contains("(+"),
            "{}",
            tags["superbackup-containers"]
        );
        assert_eq!(tags["superbackup-count"], "500");
        assert!(manifest.summary().contains("and 496 more"), "{}", manifest.summary());
    }

    #[test]
    fn a_wsl_manifest_round_trips_and_knows_what_can_be_imported() {
        let mut manifest = WslManifest::new("2026-12-10T09:00:00Z".into(), "run-2".into());
        manifest.wsl_version = "2.6.2.0".into();
        manifest.distros.push(DistroRecord {
            key: part_key("Ubuntu"),
            name: "Ubuntu".into(),
            guid: Some("{00000000-0000-0000-0000-000000000001}".into()),
            wsl_generation: 2,
            default_uid: Some(1000),
            default_user: Some("dev".into()),
            flavor: Some("ubuntu".into()),
            os_version: Some("24.04".into()),
            was_running: true,
            capture: DistroCapture::FullExport,
            size: Some(12_000_000_000),
            disk_size: Some(31_000_000_000),
            ..DistroRecord::default()
        });
        manifest.distros.push(DistroRecord {
            key: part_key("dev"),
            name: "dev".into(),
            capture: DistroCapture::LiveArchive,
            paths: vec!["home".into(), "etc".into()],
            ..DistroRecord::default()
        });

        let read = WslManifest::parse(&manifest.to_bytes()).expect("reads");
        assert_eq!(read, manifest);
        assert!(read.distros[0].is_importable());
        assert!(!read.distros[1].is_importable(), "two folders are not a system");
        assert_eq!(read.summary(), "2 WSL distributions (Ubuntu, dev)");
        assert_eq!(read.tags()[TAG_KIND], "wsl");

        // The two kinds are not confused for each other.
        assert!(matches!(
            Manifest::parse(&manifest.to_bytes()),
            Err(ManifestError::WrongSchema { .. })
        ));
        assert!(matches!(
            WslManifest::parse(&sample().to_bytes()),
            Err(ManifestError::WrongSchema { .. })
        ));

        // A capture method from the future is readable and not importable.
        let mut future: Value = serde_json::from_slice(&manifest.to_bytes()).expect("json");
        future["distros"][0]["capture"] = json!("vhd_snapshot");
        let read = WslManifest::parse(future.to_string().as_bytes()).expect("reads");
        assert_eq!(read.distros[0].capture, DistroCapture::Unknown);
        assert!(!read.distros[0].is_importable());
    }
}
