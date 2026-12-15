//! What a container backup will do, decided before any of it is done.
//!
//! # Why a plan
//!
//! Backing up containers interrupts things. Which things, in what order, for
//! how long, and what will *not* be in the backup are questions a person
//! should be able to read the answers to before pressing the button — and
//! questions whose answers should be the same in a test as on a machine with
//! somebody's database on it.
//!
//! So this file is a function from *what the engine says exists* and *what
//! was asked for* to *an ordered list of steps*. It opens nothing, calls
//! nothing and reads no clock. Whatever runs the steps later has no decisions
//! left to make.
//!
//! # The rules, in the order they bite
//!
//! 1. **Nothing outside the selection is touched.** A container that was not
//!    chosen is never stopped or paused, even when it writes to a volume that
//!    is being copied. The volume is copied anyway, marked as a live copy,
//!    with a warning naming the container.
//! 2. **A volume is copied once**, however many containers mount it, with
//!    *all* its selected writers quiesced together.
//! 3. **Only what needs it is interrupted.** A container with no volume in
//!    the backup has nothing to make consistent and keeps running.
//! 4. **Everything slow happens first.** Images and documents are exported
//!    before anything is stopped, so downtime is the volume copy and nothing
//!    else.
//! 5. **Things come back in the order they need each other.** What depends on
//!    the database stops before it and starts after it.
//! 6. **A container the engine deletes on stop is never stopped.** `--rm`
//!    means stopping is deleting.
//!
//! # Deterministic
//!
//! The same input gives the same plan, byte for byte, whatever order the
//! engine listed things in. Every collection here is sorted on purpose.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::docker::compose::ComposeLabels;
use super::docker::types::{
    database_kind, ContainerInspect, DatabaseKind, DiskUsage, ImageSummary, Network, Volume,
};
use super::docker::{EngineProduct, TargetOs};
use super::manifest::{
    part_key, Applied, ComposeFileRecord, ComposeRecord, ComposeRef, ContainerRecord, EngineRecord,
    ImageRecord, Manifest, MountKind, MountRecord, NetworkRecord, RunState, VolumeConsistency,
    VolumeRecord, WarningRecord, CAPTURE_ENGINE_ARCHIVE,
};

// ---------------------------------------------------------------------------
// What the engine says exists
// ---------------------------------------------------------------------------

/// The engine, as far as planning cares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineFacts {
    pub endpoint: String,
    pub context: Option<String>,
    pub product: EngineProduct,
    pub version: String,
    pub api_version: String,
    /// What containers run on: `linux` or `windows`.
    pub os: String,
    pub arch: String,
    /// Whether `pause` works here. See
    /// [`EngineInfo::can_pause`](super::docker::types::EngineInfo::can_pause).
    pub can_pause: bool,
}

impl Default for EngineFacts {
    fn default() -> Self {
        EngineFacts {
            endpoint: String::new(),
            context: None,
            product: EngineProduct::Unknown,
            version: String::new(),
            api_version: String::new(),
            os: "linux".into(),
            arch: String::new(),
            can_pause: true,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MountFacts {
    pub kind: MountKind,
    /// The volume's name; empty for anything that is not a volume.
    pub name: String,
    /// Where it comes from, as the engine sees it.
    pub source: String,
    pub destination: String,
    pub rw: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContainerFacts {
    pub id: String,
    pub name: String,
    pub image_id: String,
    /// The reference it was created from: `postgres:16`.
    pub image_ref: String,
    pub state: RunState,
    /// `--rm`: stopping it deletes it.
    pub auto_remove: bool,
    /// RFC 3339. Used only to put things back in the order they came up.
    pub started_at: Option<String>,
    /// The stop timeout its author asked for, in seconds.
    pub stop_timeout: Option<u32>,
    pub mounts: Vec<MountFacts>,
    pub networks: Vec<String>,
    pub compose: Option<ComposeLabels>,
    /// Names of containers it is linked to (legacy `--link`).
    pub links: Vec<String>,
    /// The container whose network it shares (`--network container:x`).
    pub network_container: Option<String>,
    /// Containers whose volumes it borrows (`--volumes-from`).
    pub volumes_from: Vec<String>,
    /// Bytes written outside volumes, when the engine measured it.
    pub writable_layer_bytes: Option<u64>,
    /// `linux` or `windows`.
    pub platform_os: String,
    pub published_ports: Vec<u16>,
}

impl ContainerFacts {
    /// What makes this the same container next week, after it has been
    /// recreated with a new id: its place in a compose project, or failing
    /// that its name.
    pub fn identity(&self) -> String {
        match &self.compose {
            Some(compose) if !compose.oneoff && !compose.service.is_empty() => compose.identity(),
            _ => self.name.clone(),
        }
    }

    pub fn database(&self) -> Option<DatabaseKind> {
        database_kind(&self.image_ref)
    }

    pub fn is_windows(&self) -> bool {
        self.platform_os.eq_ignore_ascii_case("windows")
    }

    /// From the engine's inspect document. `writable_layer_bytes` comes from
    /// `/system/df`, which is the only place every engine reports it.
    pub fn from_inspect(
        inspect: &ContainerInspect,
        writable_layer_bytes: Option<u64>,
    ) -> ContainerFacts {
        let d = &inspect.details;
        let state = if d.state.paused {
            RunState::Paused
        } else if d.state.running {
            RunState::Running
        } else {
            RunState::Stopped
        };
        let strip_mode = |s: &String| {
            s.strip_suffix(":ro").or_else(|| s.strip_suffix(":rw")).unwrap_or(s).to_string()
        };
        ContainerFacts {
            id: d.id.clone(),
            name: inspect.name().to_string(),
            image_id: d.image_id.clone(),
            image_ref: d.config.image.clone(),
            state,
            auto_remove: d.host_config.auto_remove,
            // A container that never started reports the year 1.
            started_at: Some(d.state.started_at.clone())
                .filter(|t| !t.is_empty() && !t.starts_with("0001-")),
            stop_timeout: d.config.stop_timeout.and_then(|t| u32::try_from(t).ok()),
            mounts: d
                .mounts
                .iter()
                .map(|m| MountFacts {
                    kind: MountKind::from_engine(&m.kind),
                    name: m.name.clone(),
                    source: m.source.clone(),
                    destination: m.destination.clone(),
                    rw: m.rw,
                })
                .collect(),
            networks: d.network_settings.networks.keys().cloned().collect(),
            compose: ComposeLabels::from_labels(&d.config.labels),
            // `"/db:/web/db"`: the first part names the container linked to.
            links: d
                .host_config
                .links
                .iter()
                .filter_map(|l| l.split(':').next())
                .map(|l| l.trim_start_matches('/').to_string())
                .filter(|l| !l.is_empty())
                .collect(),
            network_container: d
                .host_config
                .network_mode
                .strip_prefix("container:")
                .map(str::to_string),
            volumes_from: d.host_config.volumes_from.iter().map(strip_mode).collect(),
            writable_layer_bytes: writable_layer_bytes
                .or_else(|| d.size_rw.and_then(|s| u64::try_from(s).ok())),
            platform_os: if d.platform.is_empty() { "linux".into() } else { d.platform.clone() },
            published_ports: inspect.published_ports(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageFacts {
    pub id: String,
    pub references: Vec<String>,
    pub digests: Vec<String>,
    /// Whether a registry could supply it again.
    pub pullable: bool,
    pub size: Option<u64>,
    pub os: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VolumeFacts {
    pub name: String,
    pub driver: String,
    pub labels: BTreeMap<String, String>,
    pub options: BTreeMap<String, String>,
    pub size: Option<u64>,
    pub anonymous: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetworkFacts {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub subnets: Vec<String>,
    pub labels: BTreeMap<String, String>,
    /// `bridge`, `host`, `none`: every engine has them and nobody made them.
    pub builtin: bool,
}

/// Everything the engine reported, gathered once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EngineState {
    pub engine: EngineFacts,
    pub containers: Vec<ContainerFacts>,
    pub images: Vec<ImageFacts>,
    pub volumes: Vec<VolumeFacts>,
    pub networks: Vec<NetworkFacts>,
}

impl EngineState {
    /// Assemble from what the client returned. `usage` is optional because
    /// `/system/df` is slow and may be skipped or may have failed; without it
    /// sizes are simply unknown.
    pub fn assemble(
        engine: EngineFacts,
        inspects: &[ContainerInspect],
        images: &[ImageSummary],
        volumes: &[Volume],
        networks: &[Network],
        usage: Option<&DiskUsage>,
    ) -> EngineState {
        EngineState {
            engine,
            containers: inspects
                .iter()
                .map(|i| {
                    ContainerFacts::from_inspect(
                        i,
                        usage.and_then(|u| u.writable_layer(&i.details.id)),
                    )
                })
                .collect(),
            images: images
                .iter()
                .map(|i| ImageFacts {
                    id: i.id.clone(),
                    references: i.tags().map(str::to_string).collect(),
                    digests: i.repo_digests.clone(),
                    pullable: i.is_pullable(),
                    size: u64::try_from(i.size).ok().filter(|s| *s > 0),
                    os: i.os.clone(),
                })
                .collect(),
            volumes: volumes
                .iter()
                .map(|v| VolumeFacts {
                    name: v.name.clone(),
                    driver: v.driver.clone(),
                    labels: v.labels.clone(),
                    options: v.options.clone(),
                    size: v.size().or_else(|| usage.and_then(|u| u.volume_size(&v.name))),
                    anonymous: v.is_anonymous(),
                })
                .collect(),
            networks: networks
                .iter()
                .map(|n| NetworkFacts {
                    id: n.id.clone(),
                    name: n.name.clone(),
                    driver: n.driver.clone(),
                    subnets: n.subnets(),
                    labels: n.labels.clone(),
                    builtin: n.is_builtin(),
                })
                .collect(),
        }
    }

    fn image(&self, id: &str) -> Option<&ImageFacts> {
        self.images.iter().find(|i| i.id == id)
    }

    fn volume(&self, name: &str) -> Option<&VolumeFacts> {
        self.volumes.iter().find(|v| v.name == name)
    }
}

// ---------------------------------------------------------------------------
// What was asked for
// ---------------------------------------------------------------------------

/// How to make a volume's copy trustworthy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Consistency {
    /// Stop what writes to it, copy, start it again. The only mode whose
    /// result is certain to open.
    #[default]
    Stop,
    /// Freeze what writes to it. No connection is dropped; the copy is what
    /// a power cut would have left.
    Pause,
    /// Copy while it runs.
    Live,
}

/// What to keep of each image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageMode {
    /// The image itself. Restores with no network and no registry account.
    #[default]
    Full,
    /// Only its name and digest; a restore pulls it. An image that no
    /// registry has is kept in full regardless.
    ReferenceOnly,
    /// Nothing.
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VolumeMode {
    #[default]
    All,
    Only(Vec<String>),
    /// "Excluding volumes": configuration and image only.
    None,
}

/// Which containers are quiesced together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grouping {
    /// Only containers that write to the same volume. The least downtime.
    #[default]
    SharedVolumes,
    /// A whole compose project at once, so its services are captured at the
    /// same moment even when they share no volume.
    ComposeProject,
}

/// One way of saying which containers.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Selector {
    /// Every container the engine has, including ones created later.
    All,
    /// One container, by [`ContainerFacts::identity`] or by name.
    Container(String),
    /// Every service of a compose project, including ones added later.
    ComposeProject(String),
    ComposeService {
        project: String,
        service: String,
    },
}

impl Selector {
    fn matches(&self, c: &ContainerFacts) -> bool {
        match self {
            Selector::All => true,
            Selector::Container(name) => c.identity() == *name || c.name == *name,
            Selector::ComposeProject(project) => {
                c.compose.as_ref().is_some_and(|l| l.project == *project)
            }
            Selector::ComposeService { project, service } => {
                c.compose.as_ref().is_some_and(|l| l.project == *project && l.service == *service)
            }
        }
    }

    fn describe(&self) -> String {
        match self {
            Selector::All => "every container".into(),
            Selector::Container(name) => format!("the container {name}"),
            Selector::ComposeProject(project) => format!("the compose project {project}"),
            Selector::ComposeService { project, service } => {
                format!("the service {service} of the compose project {project}")
            }
        }
    }
}

/// Different choices for one container.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ContainerOverride {
    #[serde(default)]
    pub consistency: Option<Consistency>,
    #[serde(default)]
    pub images: Option<ImageMode>,
    /// Volumes of this container to leave out.
    #[serde(default)]
    pub skip_volumes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupOptions {
    pub select: Vec<Selector>,
    /// Volumes to copy that no selected container mounts.
    #[serde(default)]
    pub extra_volumes: Vec<String>,
    #[serde(default)]
    pub images: ImageMode,
    #[serde(default)]
    pub volumes: VolumeMode,
    #[serde(default)]
    pub consistency: Consistency,
    /// Stop recognised databases whatever `consistency` says.
    #[serde(default = "yes")]
    pub always_stop_databases: bool,
    #[serde(default)]
    pub grouping: Grouping,
    /// Seconds a container gets to stop before the engine kills it, unless
    /// the container declares its own.
    #[serde(default = "default_stop_timeout")]
    pub stop_timeout_secs: u32,
    #[serde(default = "yes")]
    pub include_compose_files: bool,
    /// Warn when a container has written more than this outside its volumes.
    #[serde(default = "default_layer_warning")]
    pub writable_layer_warn_bytes: u64,
    /// Keyed by [`ContainerFacts::identity`].
    #[serde(default)]
    pub overrides: BTreeMap<String, ContainerOverride>,
}

fn yes() -> bool {
    true
}

fn default_stop_timeout() -> u32 {
    30
}

fn default_layer_warning() -> u64 {
    64 * 1024 * 1024
}

impl Default for BackupOptions {
    fn default() -> Self {
        BackupOptions {
            select: Vec::new(),
            extra_volumes: Vec::new(),
            images: ImageMode::default(),
            volumes: VolumeMode::default(),
            consistency: Consistency::default(),
            always_stop_databases: true,
            grouping: Grouping::default(),
            stop_timeout_secs: default_stop_timeout(),
            include_compose_files: true,
            writable_layer_warn_bytes: default_layer_warning(),
            overrides: BTreeMap::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Warnings
// ---------------------------------------------------------------------------

/// Something true about this backup that the person should know.
///
/// None of these stops a backup. Each is a place where what will be saved
/// differs from what "back up this container" might be taken to mean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    /// A selection that matches nothing — most often a container that has
    /// been deleted since the job was made.
    SelectorMatchedNothing {
        selector: String,
    },
    WindowsContainerSkipped {
        container: String,
    },
    /// A folder on the host. Never copied by a container job.
    BindMountNotIncluded {
        container: String,
        source: String,
        destination: String,
        host_path: Option<String>,
    },
    /// A container outside the selection writes to a volume being copied.
    VolumeSharedWithUnselected {
        volume: String,
        container: String,
    },
    /// The job said pause or live; this one is a database and is stopped.
    DatabaseStopped {
        container: String,
        database: &'static str,
    },
    /// Stopping it would delete it, so it is paused instead.
    AutoRemoveNotStopped {
        container: String,
        paused: bool,
    },
    /// The engine cannot pause, so it is stopped instead.
    PauseUnavailable {
        container: String,
    },
    CopiedWhileRunning {
        container: String,
    },
    /// No registry has this image. `kept` says whether it is in the backup.
    ImageCannotBePulled {
        image: String,
        kept: bool,
    },
    /// Data outside volumes, which is not backed up.
    WritableLayerNotIncluded {
        container: String,
        bytes: u64,
    },
    VolumeNotFound {
        volume: String,
    },
    /// A volume whose data lives somewhere a driver knows about.
    ExternalVolumeDriver {
        volume: String,
        driver: String,
    },
    DependencyCycle {
        containers: Vec<String>,
    },
    /// A compose project whose files cannot be located from its containers.
    ComposeFilesUnknown {
        project: String,
    },
}

impl Warning {
    /// Stable, for the manifest and for anything that wants to count them.
    pub fn code(&self) -> &'static str {
        match self {
            Warning::SelectorMatchedNothing { .. } => "selector_matched_nothing",
            Warning::WindowsContainerSkipped { .. } => "windows_container_skipped",
            Warning::BindMountNotIncluded { .. } => "bind_mount_not_included",
            Warning::VolumeSharedWithUnselected { .. } => "volume_shared_with_unselected",
            Warning::DatabaseStopped { .. } => "database_stopped",
            Warning::AutoRemoveNotStopped { .. } => "auto_remove_not_stopped",
            Warning::PauseUnavailable { .. } => "pause_unavailable",
            Warning::CopiedWhileRunning { .. } => "copied_while_running",
            Warning::ImageCannotBePulled { .. } => "image_cannot_be_pulled",
            Warning::WritableLayerNotIncluded { .. } => "writable_layer_not_included",
            Warning::VolumeNotFound { .. } => "volume_not_found",
            Warning::ExternalVolumeDriver { .. } => "external_volume_driver",
            Warning::DependencyCycle { .. } => "dependency_cycle",
            Warning::ComposeFilesUnknown { .. } => "compose_files_unknown",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Warning::SelectorMatchedNothing { selector } => format!(
                "This job backs up {selector}, and there is nothing by that name on the engine \
                 now. Earlier backups of it are still there."
            ),
            Warning::WindowsContainerSkipped { container } => format!(
                "{container} is a Windows container, which superbackup cannot back up yet. It \
                 is left out."
            ),
            Warning::BindMountNotIncluded { container, source, destination, host_path } => {
                let folder = host_path.as_deref().unwrap_or(source);
                format!(
                    "{container} uses the folder {folder} (as {destination}). Folders on this \
                     computer are not part of a container backup; add it to a folder job."
                )
            }
            Warning::VolumeSharedWithUnselected { volume, container } => format!(
                "The volume {volume} is also written to by {container}, which is not in this \
                 job and will be left running. The copy of {volume} may be inconsistent."
            ),
            Warning::DatabaseStopped { container, database } => format!(
                "{container} is a {database} database, so it is stopped for the copy instead \
                 of being copied while it runs."
            ),
            Warning::AutoRemoveNotStopped { container, paused: true } => format!(
                "{container} was started with --rm, so stopping it would delete it. It is \
                 paused for the copy instead."
            ),
            Warning::AutoRemoveNotStopped { container, paused: false } => format!(
                "{container} was started with --rm, so stopping it would delete it, and this \
                 engine cannot pause. Its volumes are copied while it runs."
            ),
            Warning::PauseUnavailable { container } => format!(
                "This engine cannot pause containers, so {container} is stopped for the copy \
                 instead."
            ),
            Warning::CopiedWhileRunning { container } => format!(
                "The volumes of {container} are copied while it runs. Files it is writing at \
                 that moment may be damaged in the backup."
            ),
            Warning::ImageCannotBePulled { image, kept: true } => format!(
                "The image {image} was built on this machine and no registry has it, so it is \
                 kept in the backup in full."
            ),
            Warning::ImageCannotBePulled { image, kept: false } => format!(
                "The image {image} was built on this machine and no registry has it, and this \
                 job does not keep images. Containers using it cannot be restored from this \
                 backup alone."
            ),
            Warning::WritableLayerNotIncluded { container, bytes } => format!(
                "{container} has written {} outside its volumes. That data is not in the \
                 backup and is lost whenever the container is recreated.",
                bytesize::ByteSize(*bytes)
            ),
            Warning::VolumeNotFound { volume } => {
                format!("The volume {volume} is in this job and does not exist on the engine now.")
            }
            Warning::ExternalVolumeDriver { volume, driver } => format!(
                "The volume {volume} is provided by the {driver} driver. Its files are copied \
                 as the engine presents them; the driver's own settings are recorded but a \
                 restore creates an ordinary local volume."
            ),
            Warning::DependencyCycle { containers } => format!(
                "{} depend on each other in a circle, so they are stopped and started in \
                 name order.",
                containers.join(", ")
            ),
            Warning::ComposeFilesUnknown { project } => format!(
                "The compose project {project} does not say where its files are, so they are \
                 not in the backup."
            ),
        }
    }

    fn record(&self) -> WarningRecord {
        WarningRecord { code: self.code().to_string(), message: self.message() }
    }
}

// ---------------------------------------------------------------------------
// The backup plan
// ---------------------------------------------------------------------------

/// What to do to one container before a copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuiesceAction {
    pub container_id: String,
    pub name: String,
    pub how: Quiesce,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quiesce {
    /// Stop, giving it this long before the engine kills it.
    Stop {
        timeout_secs: u32,
    },
    Pause,
}

/// One thing to do. Executed strictly in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupStep {
    /// Save the container's inspect document.
    RecordContainer {
        container_id: String,
        name: String,
        key: String,
    },
    RecordNetwork {
        name: String,
        key: String,
    },
    /// Copy a compose project's files. Paths are as the process that ran
    /// compose saw them; finding them from here is the executor's job.
    CopyComposeFiles {
        project: String,
        key: String,
    },
    ExportImage {
        reference: String,
        key: String,
    },
    /// Journal, then stop or pause — in this order.
    Quiesce {
        group: usize,
        actions: Vec<QuiesceAction>,
    },
    CopyVolume {
        volume: String,
        key: String,
    },
    /// Start or unpause — in this order, which is the reverse of the
    /// matching [`BackupStep::Quiesce`]. Must run even when a copy failed.
    Resume {
        group: usize,
        actions: Vec<QuiesceAction>,
    },
    /// Last, so a snapshot with a manifest is a complete one.
    WriteManifest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedContainer {
    pub id: String,
    pub name: String,
    pub identity: String,
    pub key: String,
    pub applied: Applied,
    /// Identities of containers it must start after.
    pub depends_on: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedVolume {
    pub name: String,
    pub key: String,
    pub size: Option<u64>,
    pub consistency: VolumeConsistency,
    /// Identities of the selected containers that mount it.
    pub used_by: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedImage {
    pub id: String,
    pub key: String,
    /// What to export it as, and what a container is recreated from.
    pub reference: String,
    pub archive: bool,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedCompose {
    pub project: String,
    pub key: String,
    pub working_dir: Option<String>,
    /// `(role, path)`, role being `compose` or `env`.
    pub files: Vec<(String, String)>,
    pub services: Vec<String>,
}

/// What a run will cost, before it starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Estimate {
    pub image_bytes: u64,
    pub volume_bytes: u64,
    /// Local disk needed to stage everything before it is uploaded. An upper
    /// bound: images that share layers are counted in full each.
    pub staging_bytes: u64,
    /// Parts whose size the engine did not report. When this is not zero the
    /// figures above are a floor, and the screen should say "at least".
    pub unknown_sizes: u32,
    /// Names of the containers that will be stopped or paused.
    pub interrupted: Vec<String>,
    /// Seconds spent waiting for containers to stop if every one of them
    /// ignores the request until it is killed.
    pub worst_case_stop_secs: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackupPlan {
    pub steps: Vec<BackupStep>,
    pub containers: Vec<PlannedContainer>,
    pub volumes: Vec<PlannedVolume>,
    pub images: Vec<PlannedImage>,
    pub networks: Vec<String>,
    pub compose: Vec<PlannedCompose>,
    pub warnings: Vec<Warning>,
    pub estimate: Estimate,
}

/// The effective treatment of one selected, running container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Treatment {
    Stop,
    Pause,
    Live,
}

/// Decide what to do with one running container, and say why when it is not
/// what was asked for.
fn treatment(
    c: &ContainerFacts,
    options: &BackupOptions,
    can_pause: bool,
    warnings: &mut Vec<Warning>,
) -> Treatment {
    let asked = options
        .overrides
        .get(&c.identity())
        .and_then(|o| o.consistency)
        .unwrap_or(options.consistency);
    let asked = match asked {
        Consistency::Stop => Treatment::Stop,
        Consistency::Pause => Treatment::Pause,
        Consistency::Live => Treatment::Live,
    };
    let database = c.database().filter(|_| options.always_stop_databases);
    let wanted = if database.is_some() { Treatment::Stop } else { asked };

    // Stopping a `--rm` container deletes it. This outranks everything,
    // including "it is a database": a backup must never destroy its subject.
    if wanted == Treatment::Stop && c.auto_remove {
        warnings
            .push(Warning::AutoRemoveNotStopped { container: c.name.clone(), paused: can_pause });
        return if can_pause { Treatment::Pause } else { Treatment::Live };
    }
    if wanted == Treatment::Pause && !can_pause {
        if c.auto_remove {
            warnings
                .push(Warning::AutoRemoveNotStopped { container: c.name.clone(), paused: false });
            return Treatment::Live;
        }
        warnings.push(Warning::PauseUnavailable { container: c.name.clone() });
        return Treatment::Stop;
    }
    if let Some(database) = database {
        if asked != Treatment::Stop {
            warnings.push(Warning::DatabaseStopped {
                container: c.name.clone(),
                database: database.label(),
            });
        }
    }
    wanted
}

/// Which of `members` each one must start after, as indexes into `members`.
fn dependencies(members: &[&ContainerFacts]) -> Vec<BTreeSet<usize>> {
    members
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut deps = BTreeSet::new();
            for (j, other) in members.iter().enumerate() {
                if i == j {
                    continue;
                }
                let same_ref = |r: &String| *r == other.id || *r == other.name;
                let compose_dep = match (&c.compose, &other.compose) {
                    (Some(mine), Some(theirs)) => {
                        mine.project == theirs.project && mine.depends_on.contains(&theirs.service)
                    }
                    _ => false,
                };
                if compose_dep
                    || c.links.contains(&other.name)
                    || c.network_container.as_ref().is_some_and(same_ref)
                    || c.volumes_from.iter().any(same_ref)
                {
                    deps.insert(j);
                }
            }
            deps
        })
        .collect()
}

/// The order to start `members` in: dependencies first, and among things
/// that do not depend on each other, the order they originally came up in.
///
/// Returns indexes into `members`, and whether a cycle had to be broken.
fn start_order(members: &[&ContainerFacts]) -> (Vec<usize>, bool) {
    let deps = dependencies(members);
    let rank = |i: usize| {
        let c = members[i];
        // No start time sorts last; then by name so the result never depends
        // on the order the engine listed things in.
        (c.started_at.is_none(), c.started_at.clone().unwrap_or_default(), c.name.clone())
    };
    let mut placed: Vec<usize> = Vec::new();
    let mut remaining: BTreeSet<usize> = (0..members.len()).collect();
    let mut cycle = false;
    while !remaining.is_empty() {
        let mut ready: Vec<usize> = remaining
            .iter()
            .copied()
            .filter(|i| deps[*i].iter().all(|d| !remaining.contains(d)))
            .collect();
        if ready.is_empty() {
            // A circle. Docker would not have started this either; put the
            // rest down in a fixed order and say so.
            cycle = true;
            ready = remaining.iter().copied().collect();
            ready.sort_by_key(|i| rank(*i));
            ready.truncate(1);
        }
        ready.sort_by_key(|i| rank(*i));
        let next = ready[0];
        placed.push(next);
        remaining.remove(&next);
    }
    (placed, cycle)
}

/// Disjoint sets, for "these containers must be quiesced together".
struct Groups {
    parent: Vec<usize>,
}

impl Groups {
    fn new(n: usize) -> Groups {
        Groups { parent: (0..n).collect() }
    }

    fn find(&mut self, i: usize) -> usize {
        let mut root = i;
        while self.parent[root] != root {
            root = self.parent[root];
        }
        let mut walk = i;
        while self.parent[walk] != root {
            let next = self.parent[walk];
            self.parent[walk] = root;
            walk = next;
        }
        root
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            // The smaller index wins, so the result does not depend on the
            // order of the joins.
            let (keep, fold) = if a < b { (a, b) } else { (b, a) };
            self.parent[fold] = keep;
        }
    }
}

/// A bind mount's source, as this machine would name the same folder.
///
/// An engine inside a VM sees the host's disks under a mount point, so the
/// path in a container's description is the VM's, not the user's. These are
/// the prefixes the engines in use put them under. `None` when it cannot be
/// told — a folder that exists only inside the VM, for one.
pub fn host_path_of(source: &str, host: TargetOs) -> Option<String> {
    match host {
        TargetOs::Windows => {
            // Already a Windows path: an engine that reports them as given.
            let bytes = source.as_bytes();
            if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
                return Some(source.replace('/', "\\"));
            }
            for prefix in ["/run/desktop/mnt/host/", "/host_mnt/", "/mnt/host/", "/mnt/"] {
                let Some(rest) = source.strip_prefix(prefix) else {
                    continue;
                };
                let (drive, tail) = rest.split_once('/').unwrap_or((rest, ""));
                if drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic() {
                    let tail = tail.replace('/', "\\");
                    return Some(format!("{}:\\{tail}", drive.to_ascii_uppercase()));
                }
            }
            None
        }
        TargetOs::MacOs | TargetOs::Linux => {
            if !source.starts_with('/') {
                return None;
            }
            Some(source.strip_prefix("/host_mnt").unwrap_or(source).to_string())
        }
    }
}

/// Decide what a backup of `options.select` on this engine consists of.
///
/// `host` is the operating system superbackup runs on, used only to name
/// bind-mounted folders the way the user knows them.
pub fn plan_backup(state: &EngineState, options: &BackupOptions, host: TargetOs) -> BackupPlan {
    let mut warnings: Vec<Warning> = Vec::new();

    // --- who --------------------------------------------------------------
    for selector in &options.select {
        if !state.containers.iter().any(|c| selector.matches(c)) {
            warnings.push(Warning::SelectorMatchedNothing { selector: selector.describe() });
        }
    }
    // Every walk over the engine's containers below goes through this sorted
    // view, so no warning's position depends on how the engine listed them.
    let mut all: Vec<&ContainerFacts> = state.containers.iter().collect();
    all.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    let mut selected: Vec<&ContainerFacts> = all
        .iter()
        .copied()
        .filter(|c| options.select.iter().any(|s| s.matches(c)))
        .filter(|c| {
            if c.is_windows() {
                warnings.push(Warning::WindowsContainerSkipped { container: c.name.clone() });
            }
            !c.is_windows()
        })
        .collect();
    selected.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    selected.dedup_by(|a, b| a.id == b.id);
    let selected_ids: BTreeSet<&str> = selected.iter().map(|c| c.id.as_str()).collect();

    // --- which volumes ----------------------------------------------------
    let wants = |c: &ContainerFacts, volume: &str| -> bool {
        let skipped = options
            .overrides
            .get(&c.identity())
            .is_some_and(|o| o.skip_volumes.iter().any(|s| s == volume));
        !skipped
            && match &options.volumes {
                VolumeMode::All => true,
                VolumeMode::Only(names) => names.iter().any(|n| n == volume),
                VolumeMode::None => false,
            }
    };
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    for c in &selected {
        for mount in &c.mounts {
            match mount.kind {
                MountKind::Volume if !mount.name.is_empty() => {
                    if wants(c, &mount.name) {
                        wanted.insert(mount.name.clone());
                    }
                }
                MountKind::Bind => warnings.push(Warning::BindMountNotIncluded {
                    container: c.name.clone(),
                    source: mount.source.clone(),
                    destination: mount.destination.clone(),
                    host_path: host_path_of(&mount.source, host),
                }),
                _ => {}
            }
        }
        if let Some(bytes) = c.writable_layer_bytes {
            if bytes > options.writable_layer_warn_bytes {
                warnings
                    .push(Warning::WritableLayerNotIncluded { container: c.name.clone(), bytes });
            }
        }
    }
    for volume in &options.extra_volumes {
        if state.volume(volume).is_some() {
            wanted.insert(volume.clone());
        } else {
            warnings.push(Warning::VolumeNotFound { volume: volume.clone() });
        }
    }
    for volume in &wanted {
        if let Some(facts) = state.volume(volume) {
            if !facts.driver.is_empty() && facts.driver != "local" {
                warnings.push(Warning::ExternalVolumeDriver {
                    volume: volume.clone(),
                    driver: facts.driver.clone(),
                });
            }
        }
    }

    let writes = |c: &ContainerFacts, volume: &str| {
        c.mounts.iter().any(|m| m.kind == MountKind::Volume && m.name == volume && m.rw)
    };

    // --- who is interrupted, and how ---------------------------------------
    // A selected, running container that writes to a volume being copied.
    let mut participants: Vec<&ContainerFacts> = selected
        .iter()
        .copied()
        .filter(|c| c.state == RunState::Running && wanted.iter().any(|v| writes(c, v)))
        .collect();
    if options.grouping == Grouping::ComposeProject {
        let projects: BTreeSet<String> = participants
            .iter()
            .filter_map(|c| c.compose.as_ref().map(|l| l.project.clone()))
            .collect();
        for c in selected.iter().copied() {
            let in_project = c.compose.as_ref().is_some_and(|l| projects.contains(&l.project));
            if c.state == RunState::Running
                && in_project
                && !participants.iter().any(|p| p.id == c.id)
            {
                participants.push(c);
            }
        }
        participants.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    }
    let treatments: Vec<Treatment> = participants
        .iter()
        .map(|c| treatment(c, options, state.engine.can_pause, &mut warnings))
        .collect();
    for (c, t) in participants.iter().zip(&treatments) {
        if *t == Treatment::Live {
            warnings.push(Warning::CopiedWhileRunning { container: c.name.clone() });
        }
    }

    // --- groups -------------------------------------------------------------
    let mut groups = Groups::new(participants.len());
    for volume in &wanted {
        let writers: Vec<usize> = participants
            .iter()
            .enumerate()
            .filter(|(_, c)| writes(c, volume))
            .map(|(i, _)| i)
            .collect();
        for pair in writers.windows(2) {
            groups.join(pair[0], pair[1]);
        }
    }
    if options.grouping == Grouping::ComposeProject {
        let mut by_project: BTreeMap<&str, usize> = BTreeMap::new();
        for (i, c) in participants.iter().enumerate() {
            if let Some(labels) = &c.compose {
                match by_project.get(labels.project.as_str()) {
                    Some(first) => groups.join(*first, i),
                    None => {
                        by_project.insert(labels.project.as_str(), i);
                    }
                }
            }
        }
    }
    // Group roots in a fixed order: by the name of their first member, which
    // is the root itself because participants are sorted and the smaller
    // index always wins a join.
    let mut roots: Vec<usize> = (0..participants.len()).map(|i| groups.find(i)).collect();
    let mut distinct = roots.clone();
    distinct.sort_unstable();
    distinct.dedup();
    for root in &mut roots {
        *root = distinct.iter().position(|d| d == root).unwrap_or(0);
    }
    let group_count = distinct.len();

    // --- each volume's consistency and group ---------------------------------
    let mut planned_volumes: Vec<PlannedVolume> = Vec::new();
    let mut volume_group: BTreeMap<String, Option<usize>> = BTreeMap::new();
    for volume in &wanted {
        let mut consistency = VolumeConsistency::Stopped;
        let mut group = None;
        for c in all.iter().copied().filter(|c| writes(c, volume)) {
            let level = match c.state {
                RunState::Stopped => VolumeConsistency::Stopped,
                // Frozen by somebody else. Not ours to thaw, and as good as
                // a pause of our own.
                RunState::Paused => VolumeConsistency::Paused,
                RunState::Running | RunState::Unknown => {
                    match participants.iter().position(|p| p.id == c.id) {
                        Some(i) => {
                            group = group.or(Some(roots[i]));
                            match treatments[i] {
                                Treatment::Stop => VolumeConsistency::Stopped,
                                Treatment::Pause => VolumeConsistency::Paused,
                                Treatment::Live => VolumeConsistency::Live,
                            }
                        }
                        None => {
                            if !selected_ids.contains(c.id.as_str()) {
                                warnings.push(Warning::VolumeSharedWithUnselected {
                                    volume: volume.clone(),
                                    container: c.name.clone(),
                                });
                            }
                            VolumeConsistency::Live
                        }
                    }
                }
            };
            consistency = consistency.min(level);
        }
        let mut used_by: Vec<String> = selected
            .iter()
            .filter(|c| c.mounts.iter().any(|m| m.kind == MountKind::Volume && m.name == *volume))
            .map(|c| c.identity())
            .collect();
        used_by.sort();
        used_by.dedup();
        volume_group.insert(volume.clone(), group);
        planned_volumes.push(PlannedVolume {
            name: volume.clone(),
            key: part_key(volume),
            size: state.volume(volume).and_then(|v| v.size),
            consistency,
            used_by,
        });
    }

    // --- images ----------------------------------------------------------------
    let mut image_ids: BTreeMap<String, (bool, String)> = BTreeMap::new();
    for c in &selected {
        let mode =
            options.overrides.get(&c.identity()).and_then(|o| o.images).unwrap_or(options.images);
        let pullable = state.image(&c.image_id).is_some_and(|i| i.pullable);
        let archive = match mode {
            ImageMode::Full => true,
            // Reference-only is a promise that a registry has it. When none
            // does, the reference restores nothing.
            ImageMode::ReferenceOnly => !pullable,
            ImageMode::None => false,
        };
        let entry =
            image_ids.entry(c.image_id.clone()).or_insert_with(|| (false, c.image_ref.clone()));
        entry.0 |= archive;
    }
    let mut planned_images: Vec<PlannedImage> = Vec::new();
    for (id, (archive, created_from)) in &image_ids {
        let facts = state.image(id);
        let pullable = facts.is_some_and(|i| i.pullable);
        // Export by a tag when there is one, so the archive carries the
        // name; by id only when the image has none.
        let reference = match facts {
            Some(f) if f.references.iter().any(|r| r == created_from) => created_from.clone(),
            Some(f) if !f.references.is_empty() => {
                let mut tags = f.references.clone();
                tags.sort();
                tags[0].clone()
            }
            _ => id.clone(),
        };
        // Said only when the job did not ask for the whole image anyway, and
        // only about an image the engine actually described.
        let asked_for_full = selected.iter().filter(|c| c.image_id == *id).all(|c| {
            options.overrides.get(&c.identity()).and_then(|o| o.images).unwrap_or(options.images)
                == ImageMode::Full
        });
        if facts.is_some() && !pullable && !asked_for_full {
            warnings
                .push(Warning::ImageCannotBePulled { image: reference.clone(), kept: *archive });
        }
        planned_images.push(PlannedImage {
            id: id.clone(),
            // By reference, which is unique to an image and reads as a name.
            key: part_key(&reference),
            reference,
            archive: *archive,
            size: facts.and_then(|f| f.size),
        });
    }

    // --- networks and compose -----------------------------------------------------
    let mut networks: BTreeSet<String> = BTreeSet::new();
    for c in &selected {
        for name in &c.networks {
            let builtin = state
                .networks
                .iter()
                .find(|n| n.name == *name)
                .map(|n| n.builtin)
                .unwrap_or(matches!(name.as_str(), "bridge" | "host" | "none"));
            if !builtin {
                networks.insert(name.clone());
            }
        }
    }
    let mut planned_compose: Vec<PlannedCompose> = Vec::new();
    if options.include_compose_files {
        let mut projects: BTreeMap<String, Vec<&ContainerFacts>> = BTreeMap::new();
        for c in &selected {
            if let Some(labels) = &c.compose {
                projects.entry(labels.project.clone()).or_default().push(c);
            }
        }
        for (project, members) in projects {
            // The most recently started container's word on where the files
            // are, as the nearest thing to what `up` would read today.
            let newest = members
                .iter()
                .max_by(|a, b| a.started_at.cmp(&b.started_at).then(b.name.cmp(&a.name)))
                .and_then(|c| c.compose.as_ref());
            let mut files: Vec<(String, String)> = Vec::new();
            if let Some(labels) = newest {
                files
                    .extend(labels.config_files.iter().map(|f| ("compose".to_string(), f.clone())));
                files.extend(
                    labels.environment_files.iter().map(|f| ("env".to_string(), f.clone())),
                );
            }
            if files.is_empty() {
                warnings.push(Warning::ComposeFilesUnknown { project: project.clone() });
            }
            let mut services: Vec<String> = members
                .iter()
                .filter_map(|c| c.compose.as_ref())
                .filter(|l| !l.oneoff)
                .map(|l| l.service.clone())
                .collect();
            services.sort();
            services.dedup();
            planned_compose.push(PlannedCompose {
                key: part_key(&project),
                working_dir: newest.and_then(|l| l.working_dir.clone()),
                project,
                files,
                services,
            });
        }
    }

    // --- the steps ------------------------------------------------------------------
    let mut steps: Vec<BackupStep> = Vec::new();
    for c in &selected {
        steps.push(BackupStep::RecordContainer {
            container_id: c.id.clone(),
            name: c.name.clone(),
            key: part_key(&c.name),
        });
    }
    for name in &networks {
        steps.push(BackupStep::RecordNetwork { name: name.clone(), key: part_key(name) });
    }
    for compose in &planned_compose {
        if !compose.files.is_empty() {
            steps.push(BackupStep::CopyComposeFiles {
                project: compose.project.clone(),
                key: compose.key.clone(),
            });
        }
    }
    for image in planned_images.iter().filter(|i| i.archive) {
        steps.push(BackupStep::ExportImage {
            reference: image.reference.clone(),
            key: image.key.clone(),
        });
    }

    let mut applied: BTreeMap<String, Applied> = BTreeMap::new();
    let mut estimate = Estimate::default();
    for group in 0..group_count {
        let members: Vec<usize> = (0..participants.len()).filter(|i| roots[*i] == group).collect();
        let acted: Vec<usize> =
            members.iter().copied().filter(|i| treatments[*i] != Treatment::Live).collect();
        let facts: Vec<&ContainerFacts> = acted.iter().map(|i| participants[*i]).collect();
        let (order, cycle) = start_order(&facts);
        if cycle {
            warnings.push(Warning::DependencyCycle {
                containers: facts.iter().map(|c| c.name.clone()).collect(),
            });
        }
        let action = |position: usize| -> QuiesceAction {
            let c = facts[position];
            let how = match treatments[acted[position]] {
                Treatment::Pause => Quiesce::Pause,
                _ => Quiesce::Stop {
                    timeout_secs: c.stop_timeout.unwrap_or(options.stop_timeout_secs),
                },
            };
            QuiesceAction { container_id: c.id.clone(), name: c.name.clone(), how }
        };
        let resume: Vec<QuiesceAction> = order.iter().map(|p| action(*p)).collect();
        let quiesce: Vec<QuiesceAction> = resume.iter().rev().cloned().collect();
        for a in &quiesce {
            let did = match a.how {
                Quiesce::Stop { timeout_secs } => {
                    estimate.worst_case_stop_secs += u64::from(timeout_secs);
                    Applied::Stopped
                }
                Quiesce::Pause => Applied::Paused,
            };
            applied.insert(a.container_id.clone(), did);
            estimate.interrupted.push(a.name.clone());
        }
        if !quiesce.is_empty() {
            steps.push(BackupStep::Quiesce { group, actions: quiesce });
        }
        for volume in planned_volumes.iter().filter(|v| volume_group[&v.name] == Some(group)) {
            steps.push(BackupStep::CopyVolume {
                volume: volume.name.clone(),
                key: volume.key.clone(),
            });
        }
        if !resume.is_empty() {
            steps.push(BackupStep::Resume { group, actions: resume });
        }
    }
    // Volumes nothing of ours had to be quiesced for.
    for volume in planned_volumes.iter().filter(|v| volume_group[&v.name].is_none()) {
        steps.push(BackupStep::CopyVolume { volume: volume.name.clone(), key: volume.key.clone() });
    }
    steps.push(BackupStep::WriteManifest);

    // --- the rest -----------------------------------------------------------------------
    let all_deps = dependencies(&selected);
    let containers: Vec<PlannedContainer> = selected
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut depends_on: Vec<String> =
                all_deps[i].iter().map(|j| selected[*j].identity()).collect();
            depends_on.sort();
            depends_on.dedup();
            PlannedContainer {
                id: c.id.clone(),
                name: c.name.clone(),
                identity: c.identity(),
                key: part_key(&c.name),
                applied: applied.get(&c.id).copied().unwrap_or(Applied::Nothing),
                depends_on,
            }
        })
        .collect();

    for image in planned_images.iter().filter(|i| i.archive) {
        match image.size {
            Some(size) => estimate.image_bytes += size,
            None => estimate.unknown_sizes += 1,
        }
    }
    for volume in &planned_volumes {
        match volume.size {
            Some(size) => estimate.volume_bytes += size,
            None => estimate.unknown_sizes += 1,
        }
    }
    estimate.staging_bytes = estimate.image_bytes + estimate.volume_bytes;
    estimate.interrupted.sort();

    BackupPlan {
        steps,
        containers,
        volumes: planned_volumes,
        images: planned_images,
        networks: networks.into_iter().collect(),
        compose: planned_compose,
        warnings,
        estimate,
    }
}

impl BackupPlan {
    /// The manifest this plan produces when every step succeeds.
    ///
    /// The executor amends it for what actually happened — a volume whose
    /// copy failed is removed, a compose file that could not be read loses
    /// its `stored` path — and writes it last.
    pub fn manifest(
        &self,
        state: &EngineState,
        options: &BackupOptions,
        host: TargetOs,
        created_at: String,
        run_id: String,
    ) -> Manifest {
        let mut manifest = Manifest::new(created_at, run_id);
        manifest.engine = EngineRecord {
            endpoint: state.engine.endpoint.clone(),
            context: state.engine.context.clone(),
            product: state.engine.product.label().to_string(),
            version: state.engine.version.clone(),
            api_version: state.engine.api_version.clone(),
            os: state.engine.os.clone(),
            arch: state.engine.arch.clone(),
            extra: BTreeMap::new(),
        };
        manifest.options = serde_json::to_value(options).unwrap_or(serde_json::Value::Null);

        for planned in &self.containers {
            let Some(c) = state.containers.iter().find(|c| c.id == planned.id) else {
                continue;
            };
            let image = self.images.iter().find(|i| i.id == c.image_id);
            manifest.containers.push(ContainerRecord {
                identity: planned.identity.clone(),
                key: planned.key.clone(),
                id: c.id.clone(),
                name: c.name.clone(),
                image_id: c.image_id.clone(),
                image_ref: image
                    .map(|i| i.reference.clone())
                    .unwrap_or_else(|| c.image_ref.clone()),
                image_key: image.filter(|i| i.archive).map(|i| i.key.clone()),
                state: c.state,
                applied: planned.applied,
                compose: c.compose.as_ref().map(|l| ComposeRef {
                    project: l.project.clone(),
                    service: l.service.clone(),
                    number: l.number,
                }),
                database: c.database().map(|d| d.label().to_string()),
                platform_os: c.platform_os.clone(),
                auto_remove: c.auto_remove,
                mounts: c
                    .mounts
                    .iter()
                    .map(|m| MountRecord {
                        kind: m.kind,
                        volume: (m.kind == MountKind::Volume && !m.name.is_empty())
                            .then(|| m.name.clone()),
                        source: m.source.clone(),
                        destination: m.destination.clone(),
                        rw: m.rw,
                        included: m.kind == MountKind::Volume
                            && self.volumes.iter().any(|v| v.name == m.name),
                        host_path: (m.kind == MountKind::Bind)
                            .then(|| host_path_of(&m.source, host))
                            .flatten(),
                        extra: BTreeMap::new(),
                    })
                    .collect(),
                networks: c.networks.clone(),
                published_ports: c.published_ports.clone(),
                depends_on: planned.depends_on.clone(),
                writable_layer_bytes: c.writable_layer_bytes,
                extra: BTreeMap::new(),
            });
        }
        for image in &self.images {
            let facts = state.image(&image.id);
            manifest.images.push(ImageRecord {
                key: image.key.clone(),
                id: image.id.clone(),
                references: facts.map(|f| f.references.clone()).unwrap_or_default(),
                pullable: facts.is_some_and(|f| f.pullable),
                digests: facts.map(|f| f.digests.clone()).unwrap_or_default(),
                size: image.size,
                archived: image.archive,
                os: facts.map(|f| f.os.clone()).unwrap_or_default(),
                extra: BTreeMap::new(),
            });
        }
        for volume in &self.volumes {
            let facts = state.volume(&volume.name);
            manifest.volumes.push(VolumeRecord {
                key: volume.key.clone(),
                name: volume.name.clone(),
                driver: facts.map(|f| f.driver.clone()).unwrap_or_default(),
                labels: facts.map(|f| f.labels.clone()).unwrap_or_default(),
                options: facts.map(|f| f.options.clone()).unwrap_or_default(),
                anonymous: facts.is_some_and(|f| f.anonymous),
                size: volume.size,
                consistency: volume.consistency,
                capture: CAPTURE_ENGINE_ARCHIVE.to_string(),
                indexed: false,
                used_by: volume.used_by.clone(),
                extra: BTreeMap::new(),
            });
        }
        for name in &self.networks {
            let facts = state.networks.iter().find(|n| n.name == *name);
            manifest.networks.push(NetworkRecord {
                key: part_key(name),
                name: name.clone(),
                driver: facts.map(|f| f.driver.clone()).unwrap_or_default(),
                subnets: facts.map(|f| f.subnets.clone()).unwrap_or_default(),
                labels: facts.map(|f| f.labels.clone()).unwrap_or_default(),
                extra: BTreeMap::new(),
            });
        }
        for compose in &self.compose {
            manifest.compose.push(ComposeRecord {
                key: compose.key.clone(),
                project: compose.project.clone(),
                working_dir: compose.working_dir.clone(),
                files: compose
                    .files
                    .iter()
                    .enumerate()
                    .map(|(n, (role, original))| ComposeFileRecord {
                        original: original.clone(),
                        role: role.clone(),
                        stored: Some(super::manifest::paths::compose_file(
                            &compose.key,
                            n,
                            file_name_of(original),
                        )),
                        extra: BTreeMap::new(),
                    })
                    .collect(),
                services: compose.services.clone(),
                engine_distro: None,
                extra: BTreeMap::new(),
            });
        }
        manifest.warnings = self.warnings.iter().map(Warning::record).collect();
        manifest
    }
}

/// The last component of a path written by either kind of system, cleaned
/// into something that is a file name on both.
fn file_name_of(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if name.is_empty() || name == "." || name == ".." || name.contains(':') {
        "file"
    } else {
        name
    }
}

// ---------------------------------------------------------------------------
// Restore
// ---------------------------------------------------------------------------

/// Whether to add to what is there or take its place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreMode {
    /// Touch nothing that exists. A name that is free is used as it was; one
    /// that is taken gets the suffix, then the suffix and a number.
    AsNew { container_suffix: String, volume_suffix: String },
    /// Remove the existing container and delete the existing volume first.
    /// Destructive, and marked as such in the plan.
    Replace,
}

impl Default for RestoreMode {
    fn default() -> Self {
        RestoreMode::AsNew {
            container_suffix: "-restored".into(),
            volume_suffix: "-restored".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreScope {
    #[default]
    Everything,
    VolumesOnly,
    ImagesOnly,
}

/// What to do when a port the container published is taken.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortHandling {
    /// Create it exactly as it was and do not start it. Nothing is changed
    /// behind the user's back.
    #[default]
    LeaveStopped,
    /// Publish these ports elsewhere: old host port → new host port.
    Remap(BTreeMap<u16, u16>),
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RestoreOptions {
    #[serde(default)]
    pub mode: RestoreMode,
    #[serde(default)]
    pub scope: RestoreScope,
    /// Identities of the containers to restore. `None` is all of them.
    #[serde(default)]
    pub only: Option<Vec<String>>,
    /// Start what was running when it was backed up.
    #[serde(default)]
    pub start: bool,
    #[serde(default)]
    pub ports: PortHandling,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreStep {
    LoadImage {
        key: String,
        reference: String,
    },
    PullImage {
        reference: String,
    },
    CreateNetwork {
        name: String,
        key: String,
    },
    /// **Destructive.**
    StopContainer {
        id: String,
        name: String,
    },
    /// **Destructive.**
    RemoveContainer {
        id: String,
        name: String,
    },
    /// **Destructive.**
    RemoveVolume {
        name: String,
    },
    CreateVolume {
        name: String,
        from: String,
    },
    RestoreVolume {
        key: String,
        into: String,
    },
    /// Recreate from the saved inspect document, with these substitutions.
    CreateContainer {
        identity: String,
        key: String,
        name: String,
        /// Original volume name → the name it was restored under.
        volumes: BTreeMap<String, String>,
        /// Original host port → the port to publish instead.
        ports: BTreeMap<u16, u16>,
    },
    StartContainer {
        name: String,
    },
}

impl RestoreStep {
    pub fn is_destructive(&self) -> bool {
        matches!(
            self,
            RestoreStep::StopContainer { .. }
                | RestoreStep::RemoveContainer { .. }
                | RestoreStep::RemoveVolume { .. }
        )
    }
}

/// Something about the target that the restore runs into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Conflict {
    ContainerRenamed {
        from: String,
        to: String,
    },
    VolumeRenamed {
        from: String,
        to: String,
    },
    ContainerWillBeRemoved {
        name: String,
    },
    VolumeWillBeDeleted {
        name: String,
    },
    /// The engine will not delete a volume a container refers to, running or
    /// not, and this container is not one being replaced.
    VolumeInUseByOther {
        volume: String,
        container: String,
    },
    PortInUse {
        port: u16,
        container: String,
        held_by: String,
    },
    NetworkSubnetDiffers {
        network: String,
        saved: Vec<String>,
        existing: Vec<String>,
    },
    /// The tag now names a different image. `loaded` says whether the plan
    /// loads the saved one anyway (which moves the tag).
    ImageTagMoved {
        reference: String,
        loaded: bool,
    },
    /// Not in the snapshot; a registry has to supply it.
    ImageMustBePulled {
        reference: String,
    },
    /// Not in the snapshot and no registry has it.
    ImageMissing {
        reference: String,
        container: String,
    },
    EngineDiffers {
        saved: String,
        now: String,
    },
    VolumeWasCopiedLive {
        volume: String,
    },
    /// The container mounts a named volume this backup does not hold, and a
    /// volume of that name is on the engine. Restored beside what is there,
    /// the new container would be attached to the volume in use now — two
    /// databases on one set of files. Not done.
    VolumeSharedWithExisting {
        volume: String,
        container: String,
    },
    /// The same, when the container is being replaced: the volume on the
    /// engine stays exactly as it is and the new container uses it.
    VolumeKeptAsIs {
        volume: String,
        container: String,
    },
    /// The container mounts a named volume this backup does not hold and
    /// the engine does not have: the engine makes an empty one.
    VolumeStartsEmpty {
        volume: String,
        container: String,
    },
    /// Written by a newer superbackup; some parts may not be restored.
    FromNewerVersion,
}

impl Conflict {
    /// Whether the plan cannot be run until this is resolved.
    pub fn is_blocking(&self) -> bool {
        matches!(
            self,
            Conflict::VolumeInUseByOther { .. }
                | Conflict::ImageMissing { .. }
                | Conflict::VolumeSharedWithExisting { .. }
        )
    }

    pub fn message(&self) -> String {
        match self {
            Conflict::ContainerRenamed { from, to } => {
                format!("A container named {from} already exists, so this one is restored as {to}.")
            }
            Conflict::VolumeRenamed { from, to } => {
                format!("A volume named {from} already exists, so this one is restored as {to}.")
            }
            Conflict::ContainerWillBeRemoved { name } => {
                format!("The existing container {name} will be stopped and removed.")
            }
            Conflict::VolumeWillBeDeleted { name } => format!(
                "The existing volume {name} and everything in it will be deleted and replaced."
            ),
            Conflict::VolumeInUseByOther { volume, container } => format!(
                "The volume {volume} is used by {container}, which is not being restored. The \
                 engine will not replace a volume while a container refers to it: remove \
                 {container} first, or restore as new."
            ),
            Conflict::PortInUse { port, container, held_by } => format!(
                "Port {port} is already used by {held_by}, so {container} is created but not \
                 started."
            ),
            Conflict::NetworkSubnetDiffers { network, saved, existing } => format!(
                "The network {network} exists with the address range {} and was {} when it \
                 was backed up. The existing one is used.",
                existing.join(", "),
                saved.join(", ")
            ),
            Conflict::ImageTagMoved { reference, loaded: false } => format!(
                "{reference} now names a different image than the one in the backup. The saved \
                 image is not loaded, because loading it would take the name away from the one \
                 you have."
            ),
            Conflict::ImageTagMoved { reference, loaded: true } => format!(
                "{reference} now names a different image than the one in the backup. Loading \
                 the saved image moves the name back to it."
            ),
            Conflict::ImageMustBePulled { reference } => format!(
                "The image {reference} is not in this backup and will be downloaded from its \
                 registry."
            ),
            Conflict::ImageMissing { reference, container } => format!(
                "The image {reference} is not in this backup and no registry has it, so \
                 {container} cannot be recreated."
            ),
            Conflict::EngineDiffers { saved, now } => format!(
                "This backup was made on a {saved} engine and this one is {now}. Images may \
                 not run."
            ),
            Conflict::VolumeWasCopiedLive { volume } => format!(
                "The volume {volume} was copied while in use. Files that were being written \
                 at that moment may be damaged."
            ),
            Conflict::VolumeSharedWithExisting { volume, container } => format!(
                "{container} uses the volume {volume}, which is not in this backup, and a volume \
                 of that name is on the engine. Restored beside what is there, {container} \
                 would be attached to the volume in use now, so it is not created. Restore it \
                 on an engine that has no volume {volume}, or replace the existing container."
            ),
            Conflict::VolumeKeptAsIs { volume, container } => format!(
                "The volume {volume} is not in this backup. The one on the engine is left as \
                 it is and {container} uses it."
            ),
            Conflict::VolumeStartsEmpty { volume, container } => format!(
                "The volume {volume} is not in this backup, so {container} starts with an \
                 empty one."
            ),
            Conflict::FromNewerVersion => "This backup was made by a newer version of \
                                           superbackup. What this version understands will be \
                                           restored; update to restore everything."
                .to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestorePlan {
    pub steps: Vec<RestoreStep>,
    pub conflicts: Vec<Conflict>,
    /// Some step removes or overwrites something that exists.
    pub destructive: bool,
    /// Some conflict has to be resolved before this can run.
    pub blocked: bool,
    /// Containers created but deliberately not started, by name.
    pub left_stopped: Vec<String>,
}

/// The first of `base`, `base+suffix`, `base+suffix-2`, … that is not taken.
fn free_name(base: &str, suffix: &str, taken: &BTreeSet<String>) -> String {
    if !taken.contains(base) {
        return base.to_string();
    }
    let with_suffix = format!("{base}{suffix}");
    if !suffix.is_empty() && !taken.contains(&with_suffix) {
        return with_suffix;
    }
    let mut n = 2u32;
    loop {
        let candidate = format!("{with_suffix}-{n}");
        if !taken.contains(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Decide how to put a snapshot back onto an engine as it is now.
pub fn plan_restore(
    manifest: &Manifest,
    target: &EngineState,
    options: &RestoreOptions,
) -> RestorePlan {
    let mut plan = RestorePlan::default();
    if manifest.is_from_a_newer_version() {
        plan.conflicts.push(Conflict::FromNewerVersion);
    }
    let saved_os = manifest.engine.os.to_ascii_lowercase();
    let now_os = target.engine.os.to_ascii_lowercase();
    let saved_arch = manifest.engine.arch.to_ascii_lowercase();
    let now_arch = target.engine.arch.to_ascii_lowercase();
    let differs = |a: &str, b: &str| !a.is_empty() && !b.is_empty() && a != b;
    if differs(&saved_os, &now_os) || differs(&saved_arch, &now_arch) {
        plan.conflicts.push(Conflict::EngineDiffers {
            saved: format!("{saved_os}/{saved_arch}").trim_matches('/').to_string(),
            now: format!("{now_os}/{now_arch}").trim_matches('/').to_string(),
        });
    }

    let replace = options.mode == RestoreMode::Replace;
    let chosen: Vec<&ContainerRecord> = manifest
        .containers
        .iter()
        .filter(|c| options.only.as_ref().is_none_or(|only| only.contains(&c.identity)))
        .collect();
    let with_containers = options.scope == RestoreScope::Everything;
    let with_volumes = options.scope != RestoreScope::ImagesOnly;
    let with_images = options.scope != RestoreScope::VolumesOnly;

    // --- images ---------------------------------------------------------------
    if with_images {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for c in &chosen {
            let record = c.image_key.as_deref().and_then(|k| manifest.image(k)).or_else(|| {
                manifest.images.iter().find(|i| !c.image_id.is_empty() && i.id == c.image_id)
            });
            let reference =
                if c.image_ref.is_empty() { c.image_id.as_str() } else { c.image_ref.as_str() };
            if !seen.insert(reference) {
                continue;
            }
            let present_by_id = target.images.iter().any(|i| i.id == c.image_id);
            let holder = target.images.iter().find(|i| i.references.iter().any(|r| r == reference));
            match record.filter(|r| r.archived) {
                Some(record) => {
                    if present_by_id {
                        continue;
                    }
                    // The same name on a different image. Ids are not
                    // comparable across a save and a load on every engine,
                    // so this errs toward asking.
                    if holder.is_some() {
                        plan.conflicts.push(Conflict::ImageTagMoved {
                            reference: reference.to_string(),
                            loaded: replace,
                        });
                        if !replace {
                            continue;
                        }
                    }
                    plan.steps.push(RestoreStep::LoadImage {
                        key: record.key.clone(),
                        reference: reference.to_string(),
                    });
                }
                None => {
                    if present_by_id || holder.is_some() {
                        continue;
                    }
                    let pullable = record.is_some_and(|r| r.pullable);
                    if pullable {
                        // By digest when there is one: the tag may have moved
                        // on the registry since.
                        let exact = record
                            .and_then(|r| r.digests.first().cloned())
                            .unwrap_or_else(|| reference.to_string());
                        plan.conflicts
                            .push(Conflict::ImageMustBePulled { reference: reference.to_string() });
                        plan.steps.push(RestoreStep::PullImage { reference: exact });
                    } else {
                        plan.conflicts.push(Conflict::ImageMissing {
                            reference: reference.to_string(),
                            container: c.name.clone(),
                        });
                    }
                }
            }
        }
    }

    // --- networks ---------------------------------------------------------------
    if with_containers {
        let needed: BTreeSet<&str> =
            chosen.iter().flat_map(|c| c.networks.iter().map(String::as_str)).collect();
        for record in manifest.networks.iter().filter(|n| needed.contains(n.name.as_str())) {
            match target.networks.iter().find(|n| n.name == record.name) {
                None => plan.steps.push(RestoreStep::CreateNetwork {
                    name: record.name.clone(),
                    key: record.key.clone(),
                }),
                Some(existing) => {
                    if !record.subnets.is_empty()
                        && !existing.subnets.is_empty()
                        && record.subnets != existing.subnets
                    {
                        plan.conflicts.push(Conflict::NetworkSubnetDiffers {
                            network: record.name.clone(),
                            saved: record.subnets.clone(),
                            existing: existing.subnets.clone(),
                        });
                    }
                }
            }
        }
    }

    // --- what is in the way -----------------------------------------------------
    // The existing containers a replace removes: same name as one restored.
    // In the order to take them down: what depends on something goes first.
    let replaced: Vec<&ContainerFacts> = if replace && with_containers {
        let mut existing: Vec<&ContainerFacts> =
            target.containers.iter().filter(|t| chosen.iter().any(|c| c.name == t.name)).collect();
        existing.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        let (order, _) = start_order(&existing);
        order.into_iter().rev().map(|i| existing[i]).collect()
    } else {
        Vec::new()
    };
    let replaced_ids: BTreeSet<&str> = replaced.iter().map(|c| c.id.as_str()).collect();

    let volume_records: Vec<&VolumeRecord> = if with_volumes {
        manifest
            .volumes
            .iter()
            .filter(|v| {
                options.only.is_none()
                    || chosen.iter().any(|c| {
                        c.mounts.iter().any(|m| m.volume.as_deref() == Some(v.name.as_str()))
                    })
            })
            .collect()
    } else {
        Vec::new()
    };

    let mut taken_volumes: BTreeSet<String> =
        target.volumes.iter().map(|v| v.name.clone()).collect();
    let mut volume_names: BTreeMap<String, String> = BTreeMap::new();
    let mut removals: Vec<RestoreStep> = Vec::new();

    for record in &volume_records {
        if record.consistency <= VolumeConsistency::Live {
            plan.conflicts.push(Conflict::VolumeWasCopiedLive { volume: record.name.clone() });
        }
        let exists = taken_volumes.contains(&record.name);
        match &options.mode {
            RestoreMode::AsNew { volume_suffix, .. } => {
                let name = free_name(&record.name, volume_suffix, &taken_volumes);
                if name != record.name {
                    plan.conflicts.push(Conflict::VolumeRenamed {
                        from: record.name.clone(),
                        to: name.clone(),
                    });
                }
                taken_volumes.insert(name.clone());
                volume_names.insert(record.name.clone(), name);
            }
            RestoreMode::Replace => {
                if exists {
                    // Replacing a volume means deleting it: unpacking over
                    // what is there would leave every file the backup does
                    // not have, and for a database those are exactly the
                    // files that make it refuse to start. The engine will
                    // not delete a volume a container refers to — running or
                    // not — so every user must be one this restore removes.
                    let mut users: Vec<&ContainerFacts> = target
                        .containers
                        .iter()
                        .filter(|t| !replaced_ids.contains(t.id.as_str()))
                        .filter(|t| {
                            t.mounts
                                .iter()
                                .any(|m| m.kind == MountKind::Volume && m.name == record.name)
                        })
                        .collect();
                    users.sort_by(|a, b| a.name.cmp(&b.name));
                    for user in &users {
                        plan.conflicts.push(Conflict::VolumeInUseByOther {
                            volume: record.name.clone(),
                            container: user.name.clone(),
                        });
                    }
                    if users.is_empty() {
                        plan.conflicts
                            .push(Conflict::VolumeWillBeDeleted { name: record.name.clone() });
                        removals.push(RestoreStep::RemoveVolume { name: record.name.clone() });
                    }
                }
                volume_names.insert(record.name.clone(), record.name.clone());
            }
        }
    }

    // --- destructive steps, all together and first --------------------------------
    // Everything is stopped before anything is removed. A container that
    // will not stop is then found while nothing is gone yet, and whatever
    // is to be kept of a volume first is copied from one nothing is
    // writing to, with every container still there to start again.
    for existing in &replaced {
        plan.conflicts.push(Conflict::ContainerWillBeRemoved { name: existing.name.clone() });
        if existing.state != RunState::Stopped {
            plan.steps.push(RestoreStep::StopContainer {
                id: existing.id.clone(),
                name: existing.name.clone(),
            });
        }
    }
    for existing in &replaced {
        plan.steps.push(RestoreStep::RemoveContainer {
            id: existing.id.clone(),
            name: existing.name.clone(),
        });
    }
    plan.steps.extend(removals);

    // --- volumes --------------------------------------------------------------------
    for record in &volume_records {
        let into = volume_names[&record.name].clone();
        let blocked = plan.conflicts.iter().any(
            |c| matches!(c, Conflict::VolumeInUseByOther { volume, .. } if *volume == record.name),
        );
        if blocked {
            continue;
        }
        plan.steps
            .push(RestoreStep::CreateVolume { name: into.clone(), from: record.name.clone() });
        plan.steps.push(RestoreStep::RestoreVolume { key: record.key.clone(), into });
    }

    // --- containers -------------------------------------------------------------------
    if with_containers {
        let mut taken: BTreeSet<String> = target
            .containers
            .iter()
            .filter(|t| !replaced_ids.contains(t.id.as_str()))
            .map(|t| t.name.clone())
            .collect();
        // Ports held by containers that will still be there and running.
        let mut held: BTreeMap<u16, String> = BTreeMap::new();
        for t in &target.containers {
            if t.state == RunState::Running && !replaced_ids.contains(t.id.as_str()) {
                for port in &t.published_ports {
                    held.entry(*port).or_insert_with(|| t.name.clone());
                }
            }
        }

        let order = restore_order(&chosen);
        let mut to_start: Vec<String> = Vec::new();
        for record in order {
            let missing_image = plan.conflicts.iter().any(
                |c| matches!(c, Conflict::ImageMissing { container, .. } if *container == record.name),
            );
            if missing_image {
                continue;
            }
            let name = match &options.mode {
                RestoreMode::AsNew { container_suffix, .. } => {
                    let name = free_name(&record.name, container_suffix, &taken);
                    if name != record.name {
                        plan.conflicts.push(Conflict::ContainerRenamed {
                            from: record.name.clone(),
                            to: name.clone(),
                        });
                    }
                    name
                }
                RestoreMode::Replace => record.name.clone(),
            };
            // A named volume this plan does not restore. The engine would
            // attach the new container to whatever has that name.
            let mut shared = false;
            for mount in record.mounts.iter().filter(|m| m.kind == MountKind::Volume) {
                let Some(volume) = mount.volume.as_ref() else { continue };
                let restored = plan
                    .steps
                    .iter()
                    .any(|s| matches!(s, RestoreStep::CreateVolume { from, .. } if from == volume));
                // An anonymous volume is the engine's to make afresh.
                if restored || is_anonymous_volume_name(volume) {
                    continue;
                }
                let exists = target.volumes.iter().any(|v| v.name == *volume);
                let conflict = match (exists, replace) {
                    (true, false) => {
                        shared = true;
                        Conflict::VolumeSharedWithExisting {
                            volume: volume.clone(),
                            container: record.name.clone(),
                        }
                    }
                    (true, true) => Conflict::VolumeKeptAsIs {
                        volume: volume.clone(),
                        container: record.name.clone(),
                    },
                    (false, _) => Conflict::VolumeStartsEmpty {
                        volume: volume.clone(),
                        container: record.name.clone(),
                    },
                };
                if !plan.conflicts.contains(&conflict) {
                    plan.conflicts.push(conflict);
                }
            }
            if shared {
                continue;
            }
            taken.insert(name.clone());

            let mut ports: BTreeMap<u16, u16> = BTreeMap::new();
            let mut clash = false;
            for port in &record.published_ports {
                let wanted = match &options.ports {
                    PortHandling::Remap(map) => map.get(port).copied().unwrap_or(*port),
                    PortHandling::LeaveStopped => *port,
                };
                if wanted != *port {
                    ports.insert(*port, wanted);
                }
                if let Some(holder) = held.get(&wanted) {
                    clash = true;
                    plan.conflicts.push(Conflict::PortInUse {
                        port: wanted,
                        container: name.clone(),
                        held_by: holder.clone(),
                    });
                }
            }
            let volumes: BTreeMap<String, String> = record
                .mounts
                .iter()
                .filter_map(|m| m.volume.as_ref())
                .filter_map(|v| volume_names.get(v).map(|to| (v.clone(), to.clone())))
                .filter(|(from, to)| from != to)
                .collect();
            plan.steps.push(RestoreStep::CreateContainer {
                identity: record.identity.clone(),
                key: record.key.clone(),
                name: name.clone(),
                volumes,
                ports: ports.clone(),
            });
            let was_up = matches!(record.state, RunState::Running | RunState::Paused);
            if options.start && was_up {
                if clash {
                    plan.left_stopped.push(name);
                } else {
                    // Its ports are now spoken for, for whatever comes next.
                    for port in &record.published_ports {
                        let published = ports.get(port).copied().unwrap_or(*port);
                        held.entry(published).or_insert_with(|| name.clone());
                    }
                    to_start.push(name);
                }
            }
        }
        plan.steps.extend(to_start.into_iter().map(|name| RestoreStep::StartContainer { name }));
    }

    plan.destructive = plan.steps.iter().any(RestoreStep::is_destructive);
    plan.blocked = plan.conflicts.iter().any(Conflict::is_blocking);
    plan
}

/// Whether a volume's name is one the engine invents for a volume nobody
/// named: 64 hex digits.
pub fn is_anonymous_volume_name(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Containers in the order to create and start them: what others depend on
/// first, ties by name.
fn restore_order<'a>(chosen: &[&'a ContainerRecord]) -> Vec<&'a ContainerRecord> {
    let mut remaining: Vec<&ContainerRecord> = chosen.to_vec();
    remaining.sort_by(|a, b| a.name.cmp(&b.name));
    let mut placed: Vec<&ContainerRecord> = Vec::new();
    while !remaining.is_empty() {
        let ready = remaining.iter().position(|c| {
            c.depends_on.iter().all(|dep| !remaining.iter().any(|r| r.identity == *dep))
        });
        // A circle, or a dependency on itself: take the first by name.
        let next = remaining.remove(ready.unwrap_or(0));
        placed.push(next);
    }
    placed
}

#[cfg(test)]
mod tests;
