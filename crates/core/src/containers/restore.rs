//! Putting a containers backup back onto an engine.
//!
//! The caller has already fetched the parts of the snapshot this needs into
//! a private folder (`needed_parts` says which). From there:
//!
//! 1. the engine is read, and the plan is made again from what it holds
//!    *now* — the plan a person was shown may be minutes old;
//! 2. anything the fresh plan would remove that the request did not name is
//!    a refusal, before anything is touched;
//! 3. every container's recorded description is read, compared with the
//!    backup's index, and judged for what it would let the container do
//!    ([`super::powers`]); one that asks for something the plan did not say
//!    is a refusal, before anything is touched;
//! 4. the steps run in the plan's order: images, networks, what a replace
//!    removes, volumes, containers, and starting.
//!
//! # What is never done
//!
//! * **Nothing that exists is removed or written over unless the request
//!   chose the option that says so**, and named the thing. Restoring beside
//!   what is there is the default, and it only ever *adds*: a name that is
//!   taken gets a suffix.
//! * **A volume is not deleted until a copy of it is on this computer**,
//!   unless the request said to keep none. The copy is the engine's own
//!   archive of the volume, written through a helper that is never started,
//!   after everything using the volume has been stopped and before anything
//!   is removed. A copy that fails or is stopped deletes nothing.
//! * **A volume is only ever filled if this run made it.** An engine answers
//!   "created" when asked for a volume that already exists, so the volume
//!   that comes back is checked for this run's label before a byte goes in.
//! * **An archive is read before the engine is.** `tarsafe::scan` goes over
//!   every name in a volume's or an image's archive first; one with a name
//!   that is absolute or climbs out with `..` is not sent.
//! * **No value of an environment variable or a label is put in a notice, an
//!   error or the journal.** They go from the snapshot's files to the engine
//!   and nowhere else; what the engine says back about a container is
//!   struck of them (`Redactor`) before it is passed on.
//!
//! # The journal
//!
//! The same file a backup uses. A container a replace stops is recorded as
//! stopped before it is, exactly as a backup records one, so a crash before
//! it is removed has it started again. Everything this makes is recorded as
//! `made` before it is made, under its name, and carries the label
//! `com.superbackup.restore=<run id>` on the engine. A restore that ends —
//! well or badly — settles its own entries; one that is killed leaves them,
//! and [`left_things`] reads back what it left. [`remove_left`] removes
//! those, and only those the engine confirms carry the label of the run the
//! journal names.
//!
//! # When it fails
//!
//! Restoring beside what is there, a failed or cancelled run removes what it
//! made, in reverse, and the engine is as it was. A replace that has already
//! removed something does not: what it restored so far is all there is of
//! that data on the engine, so it is kept and reported, and running the same
//! replace again starts over from it.
//!
//! A replace also writes down the name of each thing it is about to remove,
//! as something it is going to make: the new one will have that name. So a
//! replace that is killed between removing and making still has a line in
//! the journal that says a restore was at work on that name. Nothing a
//! replace recorded is ever removed by [`remove_left`]: it took the place of
//! something that is gone.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWriteExt, ReadBuf};

use super::backup::{
    cancellable, human, survey, within, BackupError, Engine, Engines, HelperOptions, Limits,
};
use super::docker::client::{helper_body, valid_volume_name, HelperSpec, LABEL_RESTORE};
use super::docker::types::LoadedImage;
use super::docker::{Client, EngineError};
use super::journal::{made_key, Entry, EntryKind, Journal, MadeKind};
use super::manifest::{self, ContainerRecord, Manifest, MountKind, RunState};
use super::plan::{
    plan_restore, Conflict, EngineState, PortHandling, RestoreMode, RestoreOptions, RestorePlan,
    RestoreScope, RestoreStep,
};
use super::powers::{self, Descriptions, Shown};
use super::restore_body::{container_body, network_body, ContainerSpec, Redactor};
use super::tarsafe;
use crate::engine::CancelToken;

/// What a name that is taken gets added to it.
pub const DEFAULT_SUFFIX: &str = "-restored";

/// The most that is read of one small recorded document.
const MAX_RECORD: u64 = 16 * 1024 * 1024;

fn default_suffix() -> String {
    DEFAULT_SUFFIX.to_string()
}

fn yes() -> bool {
    true
}

/// Which of the five things a containers restore can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreChoice {
    /// New containers and new volumes, beside whatever is there. Touches
    /// nothing that exists.
    #[default]
    AsNew,
    /// **Removes** each existing container of the same name and **deletes**
    /// its volumes, then puts the backup in their place.
    Replace,
    /// The volumes and nothing else: into new volumes, or — with
    /// `replace_volumes` — in place of the existing ones.
    VolumesOnly,
    /// The images and nothing else. Never moves a name off an image that
    /// has it.
    ImagesOnly,
    /// To a folder on this computer. Needs no engine.
    Extract,
}

impl RestoreChoice {
    pub fn as_str(self) -> &'static str {
        match self {
            RestoreChoice::AsNew => "as_new",
            RestoreChoice::Replace => "replace",
            RestoreChoice::VolumesOnly => "volumes_only",
            RestoreChoice::ImagesOnly => "images_only",
            RestoreChoice::Extract => "extract",
        }
    }
}

/// How a containers restore was asked for. Everything has a default, and
/// the defaults remove nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerRestoreOptions {
    #[serde(default)]
    pub choice: RestoreChoice,
    /// Added to a container's name when it is taken.
    #[serde(default = "default_suffix")]
    pub container_suffix: String,
    /// Added to a volume's name when it is taken.
    #[serde(default = "default_suffix")]
    pub volume_suffix: String,
    /// Start what was running when it was backed up.
    #[serde(default)]
    pub start: bool,
    /// Publish these host ports elsewhere: as recorded → as wanted now.
    ///
    /// On the wire a list, `[{"from": 5432, "to": 5433}]`, and not an object
    /// keyed by port: a request is an internally tagged enum, which serde
    /// reads through a buffer in which an object's keys are strings, so a
    /// map keyed by a number arrives as one that cannot be read at all.
    #[serde(default, with = "port_moves")]
    pub ports: BTreeMap<u16, u16>,
    /// For `volumes_only`: **delete** each existing volume of the same name
    /// and put the backup's in its place.
    #[serde(default)]
    pub replace_volumes: bool,
    /// Let the engine download an image that is not in the backup.
    #[serde(default)]
    pub pull: bool,
    /// For `extract`: the folder to write into. New or empty.
    #[serde(default)]
    pub target: Option<PathBuf>,
    /// Before a volume is deleted (`replace`, or `volumes_only` with
    /// `replace_volumes`), copy it to a file on this computer. On unless a
    /// request turns it off. The file is not encrypted and is never deleted
    /// by superbackup.
    #[serde(default = "yes")]
    pub safety_copy: bool,
}

/// [`ContainerRestoreOptions::ports`] as a list of moves.
mod port_moves {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Move {
        from: u16,
        to: u16,
    }

    pub fn serialize<S: Serializer>(
        ports: &BTreeMap<u16, u16>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(ports.iter().map(|(from, to)| Move { from: *from, to: *to }))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<u16, u16>, D::Error> {
        let moves = Vec::<Move>::deserialize(deserializer)?;
        let mut ports = BTreeMap::new();
        for Move { from, to } in moves {
            if ports.insert(from, to).is_some() {
                return Err(serde::de::Error::custom(format!(
                    "port {from} is given a new port twice"
                )));
            }
        }
        Ok(ports)
    }
}

impl Default for ContainerRestoreOptions {
    fn default() -> Self {
        ContainerRestoreOptions {
            choice: RestoreChoice::AsNew,
            container_suffix: default_suffix(),
            volume_suffix: default_suffix(),
            start: false,
            ports: BTreeMap::new(),
            replace_volumes: false,
            pull: false,
            target: None,
            safety_copy: true,
        }
    }
}

fn valid_suffix(suffix: &str) -> bool {
    !suffix.is_empty()
        && suffix.len() <= 32
        && suffix.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

impl ContainerRestoreOptions {
    /// Whether this asks, in so many words, for something existing to be
    /// removed.
    pub fn replaces_existing(&self) -> bool {
        match self.choice {
            RestoreChoice::Replace => true,
            RestoreChoice::VolumesOnly => self.replace_volumes,
            _ => false,
        }
    }

    /// `Err` is a sentence for a person.
    pub fn validate(&self) -> Result<(), String> {
        for (what, suffix) in
            [("containers", &self.container_suffix), ("volumes", &self.volume_suffix)]
        {
            if !valid_suffix(suffix) {
                return Err(format!(
                    "The ending for restored {what} must be 1 to 32 letters, digits, dots, \
                     dashes or underscores."
                ));
            }
        }
        if self.ports.iter().any(|(from, to)| *from == 0 || *to == 0) {
            return Err("A port is a number from 1 to 65535.".to_string());
        }
        if self.replace_volumes && self.choice != RestoreChoice::VolumesOnly {
            return Err(
                "Replacing volumes on their own goes with restoring volumes only. To replace a \
                 container and its volumes, choose replace."
                    .to_string(),
            );
        }
        match (&self.target, self.choice) {
            (None, RestoreChoice::Extract) => {
                Err("Extracting needs a folder to write into.".to_string())
            }
            (Some(_), choice) if choice != RestoreChoice::Extract => {
                Err("A folder goes with extracting; a restore onto an engine has none.".to_string())
            }
            (Some(target), _) if !target.is_absolute() => {
                Err("The folder to extract into must be given in full.".to_string())
            }
            _ => Ok(()),
        }
    }

    /// The same choice, as the planner takes it. Not for `extract`.
    pub fn plan_options(&self, only: Option<Vec<String>>) -> RestoreOptions {
        let as_new = RestoreMode::AsNew {
            container_suffix: self.container_suffix.clone(),
            volume_suffix: self.volume_suffix.clone(),
        };
        let (mode, scope) = match self.choice {
            RestoreChoice::AsNew | RestoreChoice::Extract => (as_new, RestoreScope::Everything),
            RestoreChoice::Replace => (RestoreMode::Replace, RestoreScope::Everything),
            RestoreChoice::VolumesOnly if self.replace_volumes => {
                (RestoreMode::Replace, RestoreScope::VolumesOnly)
            }
            RestoreChoice::VolumesOnly => (as_new, RestoreScope::VolumesOnly),
            RestoreChoice::ImagesOnly => (as_new, RestoreScope::ImagesOnly),
        };
        RestoreOptions {
            mode,
            scope,
            only,
            start: self.start,
            ports: if self.ports.is_empty() {
                PortHandling::LeaveStopped
            } else {
                PortHandling::Remap(self.ports.clone())
            },
        }
    }
}

/// Turn the names a person gave into the identities the manifest uses.
///
/// A name is a container's name or its identity (`project/service`). One
/// that is neither is a mistake to report, not a restore of nothing.
pub fn resolve_only(manifest: &Manifest, names: &[String]) -> Result<Option<Vec<String>>, String> {
    if names.is_empty() {
        return Ok(None);
    }
    let mut out = Vec::new();
    for name in names {
        let found = manifest.containers.iter().find(|c| c.identity == *name || c.name == *name);
        match found {
            Some(record) => {
                if !out.contains(&record.identity) {
                    out.push(record.identity.clone());
                }
            }
            None => {
                let held: Vec<&str> = manifest.containers.iter().map(|c| c.name.as_str()).collect();
                let shown: String = name.chars().filter(|c| !c.is_control()).take(120).collect();
                return Err(format!(
                    "This backup holds no container called {shown:?}. It holds: {}.",
                    if held.is_empty() { "none".to_string() } else { held.join(", ") }
                ));
            }
        }
    }
    Ok(Some(out))
}

// ---------------------------------------------------------------------------
// What a plan says, for a person and for a window
// ---------------------------------------------------------------------------

/// One line of "what will be created".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanItem {
    /// `+` made new, `=` there already and used as it is, `-` removed.
    pub sign: String,
    /// `container`, `volume`, `network`, `image` or `folder`.
    pub kind: String,
    /// The name it will have.
    pub name: String,
    /// The name it had in the backup, when that differs.
    #[serde(default)]
    pub from: Option<String>,
    pub detail: String,
    #[serde(default)]
    pub bytes: Option<u64>,
}

/// One thing a restore would do, in the order it would do it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreStepRow {
    /// `stage`, `load_image`, `pull_image`, `create_network`, `stop`,
    /// `safety_copy`, `remove_container`, `remove_volume`, `create_volume`,
    /// `fill_volume`, `create_container`, `start` or `write_folder`. Branch
    /// on this.
    pub kind: String,
    #[serde(default)]
    pub target: String,
    pub text: String,
}

/// One pre-flight line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanCheck {
    /// What it is about: `name`, `volume`, `port`, `image`, `network`,
    /// `folder`, `engine`, `space`, `consistency`, `version`, `privilege`
    /// (the container would be created with a power an ordinary one does not
    /// have; always a `warning`) or `description` (a container's recorded
    /// description cannot be used; always `blocked`).
    pub code: String,
    /// `ok`, `info`, `warning`, `destructive` (it removes something, and the
    /// request asked for that) or `blocked` (the restore will not run).
    pub level: String,
    #[serde(default)]
    pub target: String,
    pub text: String,
    /// What can be chosen instead, when there is a choice.
    #[serde(default)]
    pub choices: Vec<PlanChoice>,
}

/// One way out of a conflict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanChoice {
    /// The option to set, as `name=value` in the request's `options`:
    /// `choice=replace`, `choice=as_new`, `choice=volumes_only`, `pull=true`,
    /// `ports`, `start=false`, `safety_copy=false`.
    pub option: String,
    pub text: String,
}

/// Something existing that the restore would remove. Its `key` is what the
/// restore request must repeat back in `replaces` for the removal to
/// happen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceRow {
    /// `container:NAME`, `volume:NAME` or `image:REFERENCE`.
    pub key: String,
    pub text: String,
}

/// A volume as it was before a restore deleted it, in a file on this
/// computer. The file is the engine's own archive of the volume. It is
/// **not encrypted**, and superbackup never deletes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptCopy {
    pub volume: String,
    pub file: String,
    /// In a plan, what the engine last measured the volume at, when it has.
    /// In a result, what was written.
    #[serde(default)]
    pub bytes: Option<u64>,
}

/// The engine a backup was taken on, or the one it would be restored to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineNote {
    pub label: String,
    pub endpoint: String,
    #[serde(default)]
    pub context: Option<String>,
    /// `linux` or `windows`: what its containers run on.
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub arch: String,
    #[serde(default)]
    pub version: String,
}

/// What a containers restore would do, worked out from the snapshot's
/// manifest and the engine as it is now. Nothing has been changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestorePlanReply {
    pub choice: RestoreChoice,
    pub snapshot: String,
    /// When the backup was made, RFC 3339.
    pub taken_at: String,
    /// `2 containers (shop), 1 volume, 2 images`.
    pub summary: String,
    pub backed_up_on: EngineNote,
    /// `None` for `extract`, which needs no engine.
    #[serde(default)]
    pub restoring_to: Option<EngineNote>,
    /// Whether that is the engine the backup was taken on.
    #[serde(default)]
    pub same_engine: bool,
    pub items: Vec<PlanItem>,
    pub steps: Vec<RestoreStepRow>,
    pub checks: Vec<PlanCheck>,
    /// What would be removed. Empty unless the request chose to replace.
    #[serde(default)]
    pub replaces: Vec<ReplaceRow>,
    /// Containers that would be started.
    #[serde(default)]
    pub starts: Vec<String>,
    /// Containers that were running, would be created, and would not be
    /// started although starting was asked for: a port is taken.
    #[serde(default)]
    pub left_stopped: Vec<String>,
    /// The file each volume this would delete is copied to first. Empty
    /// when nothing is deleted, and when the request said to keep no copy.
    #[serde(default)]
    pub safety_copies: Vec<KeptCopy>,
    /// What is free where those files go, when that could be read.
    #[serde(default)]
    pub safety_free_bytes: Option<u64>,
    /// Local disk the staging folder would need, with headroom.
    pub staging_bytes: u64,
    #[serde(default)]
    pub staging_free_bytes: Option<u64>,
    pub staging_dir: String,
    /// What would be written onto the engine: volumes and loaded images.
    pub engine_bytes: u64,
    /// Parts whose size the backup did not record.
    #[serde(default)]
    pub unknown_sizes: u32,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub notes: Vec<String>,
    /// Why a restore asked for now would stop before touching anything.
    #[serde(default)]
    pub refusal: Option<String>,
}

/// One file or folder of the snapshot that a restore needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// Inside the snapshot, with forward slashes.
    pub path: String,
    pub bytes: Option<u64>,
    pub directory: bool,
}

/// The parts of the snapshot a plan's steps read.
pub fn needed_parts(manifest: &Manifest, plan: &RestorePlan) -> Vec<Part> {
    let mut parts = Vec::new();
    let small = |path: String| Part { path, bytes: Some(64 * 1024), directory: false };
    for step in &plan.steps {
        match step {
            RestoreStep::LoadImage { key, .. } => parts.push(Part {
                path: manifest::paths::image(key),
                bytes: manifest.image(key).and_then(|i| i.size),
                directory: false,
            }),
            RestoreStep::RestoreVolume { key, .. } => parts.push(Part {
                path: manifest::paths::volume(key),
                bytes: manifest.volumes.iter().find(|v| v.key == *key).and_then(|v| v.size),
                directory: false,
            }),
            RestoreStep::CreateNetwork { key, .. } => {
                parts.push(small(manifest::paths::network(key)))
            }
            RestoreStep::CreateContainer { key, .. } => {
                parts.push(small(manifest::paths::container_inspect(key)))
            }
            _ => {}
        }
    }
    parts
}

/// The parts "extract to a folder" writes out: each chosen container's
/// description, its volumes, the networks, and the compose files.
pub fn extract_parts(manifest: &Manifest, only: Option<&[String]>) -> Vec<Part> {
    let chosen: Vec<&ContainerRecord> = manifest
        .containers
        .iter()
        .filter(|c| only.is_none_or(|only| only.contains(&c.identity)))
        .collect();
    let small = |path: String| Part { path, bytes: Some(64 * 1024), directory: false };
    let mut parts = Vec::new();
    for c in &chosen {
        parts.push(small(manifest::paths::container_inspect(&c.key)));
    }
    for v in &manifest.volumes {
        let wanted = only.is_none()
            || chosen
                .iter()
                .any(|c| c.mounts.iter().any(|m| m.volume.as_deref() == Some(v.name.as_str())));
        if wanted {
            parts.push(Part {
                path: manifest::paths::volume(&v.key),
                bytes: v.size,
                directory: false,
            });
        }
    }
    let networks: BTreeSet<&str> =
        chosen.iter().flat_map(|c| c.networks.iter().map(String::as_str)).collect();
    for n in manifest.networks.iter().filter(|n| networks.contains(n.name.as_str())) {
        parts.push(small(manifest::paths::network(&n.key)));
    }
    let projects: BTreeSet<&str> =
        chosen.iter().filter_map(|c| c.compose.as_ref()).map(|c| c.project.as_str()).collect();
    for p in manifest.compose.iter().filter(|p| projects.contains(p.project.as_str())) {
        if p.files.iter().any(|f| f.stored.is_some()) {
            parts.push(Part {
                // The folder: `project.json` and every file saved beside it.
                path: format!("compose/{}", p.key),
                bytes: Some(1024 * 1024),
                directory: true,
            });
        }
    }
    parts
}

/// What the staging folder needs for these parts, with headroom, and how
/// many of them have no recorded size.
pub fn staging_need(parts: &[Part]) -> (u64, u32) {
    let payload: u64 = parts.iter().filter_map(|p| p.bytes).sum();
    let unknown = parts.iter().filter(|p| p.bytes.is_none()).count() as u32;
    (payload + payload / 100 + 64 * 1024 * 1024, unknown)
}

/// The keys of what a plan removes: what a restore request must repeat.
pub fn replaces(plan: &RestorePlan) -> Vec<ReplaceRow> {
    let mut rows = Vec::new();
    for step in &plan.steps {
        match step {
            RestoreStep::RemoveContainer { name, .. } => rows.push(ReplaceRow {
                key: format!("container:{name}"),
                text: format!("The container {name} is stopped and removed."),
            }),
            RestoreStep::RemoveVolume { name } => rows.push(ReplaceRow {
                key: format!("volume:{name}"),
                text: format!("The volume {name} and everything in it is deleted."),
            }),
            _ => {}
        }
    }
    for conflict in &plan.conflicts {
        if let Conflict::ImageTagMoved { reference, loaded: true } = conflict {
            rows.push(ReplaceRow {
                key: format!("image:{reference}"),
                text: format!(
                    "The name {reference} is taken off the image that has it now and given to \
                     the one from the backup."
                ),
            });
        }
    }
    rows
}

/// What [`outline`] is told about where it is.
pub struct OutlineContext<'a> {
    pub snapshot: &'a str,
    pub engine: &'a Engine,
    /// Whether the daemon knows this to be the engine the backup was taken
    /// on, when it can tell better than by comparing addresses.
    pub same_engine: Option<bool>,
    pub staging_dir: &'a Path,
    pub staging_free: Option<u64>,
    /// Whether a folder of this computer exists; `None` when that cannot be
    /// told from here.
    pub folder_exists: &'a (dyn Fn(&str) -> Option<bool> + Sync),
    /// Each container's recorded description, read and judged. `None` when
    /// they were not looked at: the plan then says nothing of what a
    /// container would be allowed, and a restore held to it creates only
    /// containers that are allowed nothing out of the ordinary.
    pub descriptions: Option<&'a Descriptions>,
    /// Where a volume is copied before it is deleted. `None` when there is
    /// nowhere: a plan that would need it is then blocked.
    pub safety: Option<&'a SafetyPlace>,
}

/// Where volumes are copied before a restore deletes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafetyPlace {
    pub dir: PathBuf,
    /// What tells one restore's files from another's: when it was, as
    /// `20261201-020007`.
    pub stamp: String,
    /// Bytes free there; `None` when the platform would not say.
    pub free: Option<u64>,
}

impl SafetyPlace {
    /// In `dir`, as of now.
    pub fn now(dir: PathBuf, free: Option<u64>) -> SafetyPlace {
        SafetyPlace { dir, stamp: chrono::Utc::now().format("%Y%m%d-%H%M%S").to_string(), free }
    }

    /// The file for one volume. `None` for a name no engine gives a volume:
    /// it would not be a file name either.
    pub fn file(&self, volume: &str) -> Option<PathBuf> {
        valid_volume_name(volume)
            .then(|| self.dir.join(format!("{volume}-before-restore-{}.tar", self.stamp)))
    }
}

/// The volumes a plan deletes, in the order it deletes them.
fn doomed_volumes(plan: &RestorePlan) -> Vec<&str> {
    plan.steps
        .iter()
        .filter_map(|s| match s {
            RestoreStep::RemoveVolume { name } => Some(name.as_str()),
            _ => None,
        })
        .collect()
}

fn the_volumes(names: &[&str]) -> String {
    match names {
        [one] => format!("the volume {one}"),
        many => format!("the volumes {}", many.join(", ")),
    }
}

/// Whether copies of `doomed` fit where they go: one check, `blocked` when
/// they do not.
fn safety_room(state: &EngineState, doomed: &[&str], place: &SafetyPlace) -> PlanCheck {
    let dir = place.dir.display().to_string();
    let what = the_volumes(doomed);
    if let Some(unusable) = doomed.iter().find(|name| place.file(name).is_none()) {
        return check(
            "space",
            "blocked",
            &dir,
            format!(
                "The volume {unusable:?} has a name no file can be given, so no copy of it can \
                 be kept before it is deleted."
            ),
        );
    }
    let sizes: Vec<Option<u64>> = doomed
        .iter()
        .map(|name| state.volumes.iter().find(|v| v.name == *name).and_then(|v| v.size))
        .collect();
    let known: u64 = sizes.iter().flatten().sum();
    let unknown = sizes.iter().filter(|s| s.is_none()).count();
    let unmeasured = match unknown {
        0 => String::new(),
        n if n == doomed.len() => " The engine has not said how large that is.".to_string(),
        n => format!(" The engine has not said how large {n} of them are; that is on top."),
    };
    match place.free {
        Some(free) if free < known => {
            let mut row = check(
                "space",
                "blocked",
                &dir,
                format!(
                    "Keeping a copy of {what} before deleting needs about {} in {dir} and {} is \
                     free there.{unmeasured}",
                    human(known),
                    human(free)
                ),
            );
            row.choices.push(choice("safety_copy=false", "Delete without keeping a copy"));
            row
        }
        Some(free) => check(
            "space",
            if unknown == 0 { "ok" } else { "info" },
            &dir,
            format!(
                "Keeping a copy of {what} before deleting needs about {} in {dir}; {} is \
                 free.{unmeasured}",
                human(known),
                human(free)
            ),
        ),
        None => check(
            "space",
            "info",
            &dir,
            format!(
                "Keeping a copy of {what} before deleting needs about {} in {dir}; how much is \
                 free there could not be read.{unmeasured}",
                human(known)
            ),
        ),
    }
}

/// The check for a restore that has to keep copies and has nowhere to.
fn no_safety_place(doomed: &[&str]) -> PlanCheck {
    let mut row = check(
        "space",
        "blocked",
        "",
        format!(
            "There is nowhere on this computer to keep a copy of {} before deleting.",
            the_volumes(doomed)
        ),
    );
    row.choices.push(choice("safety_copy=false", "Delete without keeping a copy"));
    row
}

/// What a plan says of one container's description: its powers, or why it
/// cannot be used.
fn description_checks(descriptions: &Descriptions, identity: &str, name: &str) -> Vec<PlanCheck> {
    match descriptions.get(identity) {
        Ok(described) => described
            .powers
            .iter()
            .map(|power| check(powers::CHECK_CODE, "warning", name, power.sentence(name)))
            .collect(),
        Err(why) => {
            let mut row = check(
                powers::DESCRIPTION_CODE,
                "blocked",
                name,
                format!("{name} cannot be created from this backup: {why}."),
            );
            row.choices
                .push(choice("choice=volumes_only", "Restore the volumes without the containers"));
            vec![row]
        }
    }
}

impl std::fmt::Debug for OutlineContext<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutlineContext")
            .field("snapshot", &self.snapshot)
            .field("engine", &self.engine.url)
            .finish_non_exhaustive()
    }
}

fn engine_note_of(manifest: &Manifest) -> EngineNote {
    let e = &manifest.engine;
    EngineNote {
        label: if e.product.is_empty() { "a Docker engine".to_string() } else { e.product.clone() },
        endpoint: e.endpoint.clone(),
        context: e.context.clone(),
        os: e.os.clone(),
        arch: e.arch.clone(),
        version: e.version.clone(),
    }
}

fn check(code: &str, level: &str, target: &str, text: String) -> PlanCheck {
    PlanCheck {
        code: code.to_string(),
        level: level.to_string(),
        target: target.to_string(),
        text,
        choices: Vec::new(),
    }
}

fn choice(option: &str, text: &str) -> PlanChoice {
    PlanChoice { option: option.to_string(), text: text.to_string() }
}

/// Say what a restore would do. Pure: reads the manifest and the engine
/// state it is handed, and touches nothing.
pub fn outline(
    manifest: &Manifest,
    state: &EngineState,
    options: &ContainerRestoreOptions,
    only: Option<Vec<String>>,
    ctx: &OutlineContext<'_>,
) -> RestorePlanReply {
    let plan_options = options.plan_options(only);
    let plan = plan_restore(manifest, state, &plan_options);
    let chosen: Vec<&ContainerRecord> = manifest
        .containers
        .iter()
        .filter(|c| plan_options.only.as_ref().is_none_or(|only| only.contains(&c.identity)))
        .collect();

    let parts = needed_parts(manifest, &plan);
    let (staging_bytes, unknown_sizes) = staging_need(&parts);
    let backed_up_on = engine_note_of(manifest);
    let now = EngineNote {
        label: ctx.engine.label.clone(),
        endpoint: ctx.engine.url.clone(),
        context: ctx.engine.context.clone(),
        os: state.engine.os.clone(),
        arch: state.engine.arch.clone(),
        version: state.engine.version.clone(),
    };
    let same_engine = ctx
        .same_engine
        .unwrap_or(!backed_up_on.endpoint.is_empty() && backed_up_on.endpoint == now.endpoint);

    let mut reply = RestorePlanReply {
        choice: options.choice,
        snapshot: ctx.snapshot.to_string(),
        taken_at: manifest.created_at.clone(),
        summary: manifest.summary(),
        backed_up_on: backed_up_on.clone(),
        restoring_to: Some(now.clone()),
        same_engine,
        staging_bytes,
        staging_free_bytes: ctx.staging_free,
        staging_dir: ctx.staging_dir.display().to_string(),
        unknown_sizes,
        replaces: replaces(&plan),
        left_stopped: plan.left_stopped.clone(),
        ..RestorePlanReply::default()
    };

    // --- the engine ------------------------------------------------------------
    reply.checks.push(check("engine", "ok", &now.endpoint, format!("{} is running.", now.label)));
    if !same_engine {
        reply.checks.push(check(
            "engine",
            "info",
            &now.endpoint,
            format!(
                "Taken on {}{}; restoring to {}.",
                backed_up_on.label,
                backed_up_on.context.as_ref().map(|c| format!(" ({c})")).unwrap_or_default(),
                now.label
            ),
        ));
    }

    // --- steps and items ---------------------------------------------------------
    if !parts.is_empty() {
        reply.steps.push(RestoreStepRow {
            kind: "stage".into(),
            target: String::new(),
            text: format!(
                "Fetch {} of the backup into {}",
                human(parts.iter().filter_map(|p| p.bytes).sum()),
                reply.staging_dir
            ),
        });
    }
    let mut item = |sign: &str, kind: &str, name: &str, from: Option<&str>, detail: &str, bytes| {
        reply.items.push(PlanItem {
            sign: sign.to_string(),
            kind: kind.to_string(),
            name: name.to_string(),
            from: from.filter(|f| *f != name).map(str::to_string),
            detail: detail.to_string(),
            bytes,
        });
    };
    let mut steps: Vec<RestoreStepRow> = Vec::new();
    let mut step = |kind: &str, target: &str, text: String| {
        steps.push(RestoreStepRow { kind: kind.to_string(), target: target.to_string(), text });
    };
    let mut engine_bytes = 0u64;
    let mut starts = Vec::new();
    let mut ok_checks: Vec<PlanCheck> = Vec::new();
    // What is deleted, and the file each is copied to first.
    let doomed = doomed_volumes(&plan);
    let keeping = options.safety_copy && !doomed.is_empty();
    let copies: Vec<KeptCopy> = match ctx.safety {
        Some(place) if keeping => doomed
            .iter()
            .filter_map(|name| {
                Some(KeptCopy {
                    volume: (*name).to_string(),
                    file: place.file(name)?.display().to_string(),
                    bytes: state.volumes.iter().find(|v| v.name == *name).and_then(|v| v.size),
                })
            })
            .collect(),
        _ => Vec::new(),
    };
    let mut copies_said = false;
    let mut described: Vec<PlanCheck> = Vec::new();
    for s in &plan.steps {
        // Everything being replaced has been stopped by now and nothing has
        // been removed: this is where the copies are made.
        if matches!(s, RestoreStep::RemoveContainer { .. } | RestoreStep::RemoveVolume { .. })
            && !copies_said
        {
            copies_said = true;
            for copy in &copies {
                step(
                    "safety_copy",
                    &copy.volume,
                    format!(
                        "Copy the volume {} as it is now to {}, unencrypted",
                        copy.volume, copy.file
                    ),
                );
            }
        }
        match s {
            RestoreStep::LoadImage { key, reference } => {
                let bytes = manifest.image(key).and_then(|i| i.size);
                engine_bytes += bytes.unwrap_or(0);
                item("+", "image", reference, None, "loaded from this backup", bytes);
                step(
                    "load_image",
                    reference,
                    format!("Load the image {reference} from the backup"),
                );
                ok_checks.push(check(
                    "image",
                    "ok",
                    reference,
                    format!("{reference} is in this backup and is loaded from it."),
                ));
            }
            RestoreStep::PullImage { reference } => {
                item("+", "image", reference, None, "downloaded from its registry", None);
                step("pull_image", reference, format!("Have the engine download {reference}"));
            }
            RestoreStep::CreateNetwork { name, .. } => {
                item("+", "network", name, None, "created as it was", None);
                step("create_network", name, format!("Create the network {name}"));
                ok_checks.push(check(
                    "network",
                    "ok",
                    name,
                    format!("The network {name} is not on the engine and is created."),
                ));
            }
            RestoreStep::StopContainer { name, .. } => {
                step("stop", name, format!("Stop {name}, which is being replaced"));
            }
            RestoreStep::RemoveContainer { name, .. } => {
                item("-", "container", name, None, "stopped and removed", None);
                step("remove_container", name, format!("Remove the existing container {name}"));
            }
            RestoreStep::RemoveVolume { name } => {
                let detail = if copies.iter().any(|c| c.volume == *name) {
                    "copied to a file on this computer, then deleted"
                } else {
                    "deleted, with everything in it"
                };
                item("-", "volume", name, None, detail, None);
                step("remove_volume", name, format!("Delete the existing volume {name}"));
            }
            RestoreStep::CreateVolume { name, from } => {
                let bytes = manifest.volume(from).and_then(|v| v.size);
                engine_bytes += bytes.unwrap_or(0);
                item(
                    "+",
                    "volume",
                    name,
                    Some(from),
                    "created, and filled from this backup",
                    bytes,
                );
                step("create_volume", name, format!("Create the volume {name}"));
                if name == from && !reply_has_removed(&plan, name) {
                    ok_checks.push(check(
                        "volume",
                        "ok",
                        name,
                        format!("No volume is called {name}; it is restored under its own name."),
                    ));
                }
            }
            RestoreStep::RestoreVolume { into, .. } => {
                step("fill_volume", into, format!("Unpack the backup's files into {into}"));
            }
            RestoreStep::CreateContainer { identity, name, .. } => {
                let from = manifest.container(identity).map(|c| c.name.as_str());
                item("+", "container", name, from, "created, not started", None);
                step("create_container", name, format!("Create the container {name}"));
                if let Some(descriptions) = ctx.descriptions {
                    described.extend(description_checks(descriptions, identity, name));
                }
                if from == Some(name.as_str()) && !reply_has_removed(&plan, name) {
                    ok_checks.push(check(
                        "name",
                        "ok",
                        name,
                        format!(
                            "No container is called {name}; it is restored under its own name."
                        ),
                    ));
                }
            }
            RestoreStep::StartContainer { name } => {
                starts.push(name.clone());
                step("start", name, format!("Start {name}"));
            }
        }
    }
    // What is there already and is used as it is.
    let mut seen: BTreeSet<String> = BTreeSet::new();
    if plan_options.scope != RestoreScope::VolumesOnly {
        for c in &chosen {
            let reference = if c.image_ref.is_empty() { &c.image_id } else { &c.image_ref };
            let planned = plan.steps.iter().any(|s| match s {
                RestoreStep::LoadImage { reference: r, .. } => r == reference,
                RestoreStep::PullImage { .. } => plan.conflicts.iter().any(
                    |k| matches!(k, Conflict::ImageMustBePulled { reference: r } if r == reference),
                ),
                _ => false,
            });
            let missing = plan.conflicts.iter().any(
                |k| matches!(k, Conflict::ImageMissing { reference: r, .. } if r == reference),
            );
            if !planned && !missing && !reference.is_empty() && seen.insert(reference.clone()) {
                item("=", "image", reference, None, "already on the engine", None);
                ok_checks.push(check(
                    "image",
                    "ok",
                    reference,
                    format!("{reference} is already on the engine."),
                ));
            }
        }
    }
    if plan_options.scope == RestoreScope::Everything {
        let needed: BTreeSet<&str> =
            chosen.iter().flat_map(|c| c.networks.iter().map(String::as_str)).collect();
        for name in needed {
            let created = plan
                .steps
                .iter()
                .any(|s| matches!(s, RestoreStep::CreateNetwork { name: n, .. } if n == name));
            if !created && state.networks.iter().any(|n| n.name == name) {
                item("=", "network", name, None, "already on the engine, and used as it is", None);
                ok_checks.push(check(
                    "network",
                    "ok",
                    name,
                    format!("The network {name} exists and is used as it is."),
                ));
            }
        }
        // Folders of the computer that a container mounts: never in a
        // containers backup.
        let mut folders: BTreeSet<(String, String)> = BTreeSet::new();
        for c in &chosen {
            for m in c.mounts.iter().filter(|m| m.kind == MountKind::Bind) {
                let shown = m.host_path.clone().unwrap_or_else(|| m.source.clone());
                if folders.insert((c.name.clone(), shown.clone())) {
                    let (level, state_text) =
                        match m.host_path.as_deref().and_then(|p| (ctx.folder_exists)(p)) {
                            Some(true) => ("info", "It exists on this computer."),
                            Some(false) => (
                                "warning",
                                "It does not exist on this computer; the engine makes an empty \
                                 one, or refuses to start the container.",
                            ),
                            None => ("info", "Whether it exists could not be told from here."),
                        };
                    ok_checks.push(check(
                        "folder",
                        level,
                        &c.name,
                        format!(
                            "{} mounts the folder {shown}, which is not in this backup. \
                             {state_text}",
                            c.name
                        ),
                    ));
                }
            }
        }
    }
    reply.steps.extend(steps);
    reply.starts = starts;
    // A container this restore goes on to start is not "not started": the
    // row said so beside a line that said it would be.
    for row in &mut reply.items {
        if row.sign == "+" && row.kind == "container" && reply.starts.contains(&row.name) {
            row.detail = "created, then started".into();
        }
    }
    reply.engine_bytes = engine_bytes;

    // --- conflicts -----------------------------------------------------------------
    let replace_text = "Replace what is there instead";
    let as_new_text = "Restore beside what is there instead";
    for conflict in &plan.conflicts {
        let text = conflict.message();
        let mut row = match conflict {
            Conflict::ContainerRenamed { to, .. } => {
                let mut row = check("name", "info", to, text);
                row.choices.push(choice("choice=replace", replace_text));
                row
            }
            Conflict::VolumeRenamed { to, .. } => {
                let mut row = check("volume", "info", to, text);
                row.choices.push(choice("choice=replace", replace_text));
                row
            }
            Conflict::ContainerWillBeRemoved { name } => {
                let mut row = check("name", "destructive", name, text);
                row.choices.push(choice("choice=as_new", as_new_text));
                row
            }
            Conflict::VolumeWillBeDeleted { name } => {
                let mut row = check("volume", "destructive", name, text);
                row.choices.push(choice("choice=as_new", as_new_text));
                row
            }
            Conflict::VolumeInUseByOther { volume, .. } => {
                let mut row = check("volume", "blocked", volume, text);
                row.choices.push(choice("choice=as_new", as_new_text));
                row
            }
            Conflict::PortInUse { container, .. } => {
                let mut row = check("port", "warning", container, text);
                row.choices.push(choice("ports", "Publish it on another port"));
                row.choices.push(choice("start=false", "Create it and leave it stopped"));
                row
            }
            Conflict::NetworkSubnetDiffers { network, .. } => {
                check("network", "warning", network, text)
            }
            Conflict::ImageTagMoved { reference, loaded } => {
                if *loaded {
                    check("image", "destructive", reference, text)
                } else {
                    let mut row = check(
                        "image",
                        "warning",
                        reference,
                        format!(
                            "{text} A container restored from {reference} is created from the \
                             image that has the name now."
                        ),
                    );
                    row.choices
                        .push(choice("choice=replace", "Load the saved image over the name"));
                    row
                }
            }
            Conflict::ImageMustBePulled { reference } => {
                if options.pull {
                    check("image", "info", reference, text)
                } else {
                    let mut row = check(
                        "image",
                        "blocked",
                        reference,
                        format!(
                            "The image {reference} is not in this backup and not on the engine. \
                             The backup kept its name and digest only."
                        ),
                    );
                    row.choices.push(choice("pull=true", "Let the engine download it"));
                    row
                }
            }
            Conflict::ImageMissing { reference, .. } => check("image", "blocked", reference, text),
            Conflict::EngineDiffers { .. } => check("engine", "warning", &now.endpoint, text),
            Conflict::VolumeWasCopiedLive { volume } => {
                check("consistency", "warning", volume, text)
            }
            Conflict::VolumeSharedWithExisting { volume, .. } => {
                let mut row = check("volume", "blocked", volume, text);
                row.choices.push(choice("choice=replace", "Replace the existing container"));
                row
            }
            Conflict::VolumeKeptAsIs { volume, .. } => check("volume", "info", volume, text),
            Conflict::VolumeStartsEmpty { volume, .. } => check("volume", "warning", volume, text),
            Conflict::FromNewerVersion => check("version", "warning", "", text),
        };
        row.choices.dedup();
        reply.checks.push(row);
    }
    // --- what each container would be allowed ----------------------------------------
    reply.checks.extend(described);
    reply.checks.extend(ok_checks);

    // --- what is kept of a volume that is deleted --------------------------------------
    if keeping {
        match ctx.safety {
            Some(place) => {
                reply.checks.push(safety_room(state, &doomed, place));
                reply.safety_free_bytes = place.free;
                reply.notes.push(format!(
                    "Before a volume is deleted it is copied, as it is now, to a file in {}. \
                     That file is not encrypted, and superbackup never deletes it: delete it \
                     yourself once you are sure of the restore.",
                    place.dir.display()
                ));
            }
            None => reply.checks.push(no_safety_place(&doomed)),
        }
        reply.safety_copies = copies;
    } else if !doomed.is_empty() {
        reply.warnings.push(format!(
            "No copy is kept of {} before deleting. Once that is done, this backup is the only \
             copy of what was there.",
            the_volumes(&doomed)
        ));
    }

    // --- volumes that come back as something plainer ---------------------------------
    for s in &plan.steps {
        if let RestoreStep::CreateVolume { name, from } = s {
            if let Some(record) = manifest.volume(from) {
                let plain_driver = record.driver.is_empty() || record.driver == "local";
                if !plain_driver || !record.options.is_empty() {
                    reply.warnings.push(plain_volume_warning(from, name, &record.driver));
                }
            }
        }
    }
    for c in &chosen {
        if c.writable_layer_bytes.is_some_and(|b| b > 0)
            && plan_options.scope == RestoreScope::Everything
        {
            reply.notes.push(format!(
                "{} had written {} outside its volumes. That was never in the backup and does \
                 not come back.",
                c.name,
                human(c.writable_layer_bytes.unwrap_or(0))
            ));
        }
    }
    if plan_options.scope == RestoreScope::Everything && !options.start {
        let were_up = chosen
            .iter()
            .filter(|c| matches!(c.state, RunState::Running | RunState::Paused))
            .count();
        if were_up > 0 {
            reply.notes.push(
                "Nothing is started. Containers are created stopped, for you to look at first."
                    .to_string(),
            );
        }
    }

    // --- room ---------------------------------------------------------------------------
    match ctx.staging_free {
        Some(free) if free < staging_bytes => reply.checks.push(check(
            "space",
            "blocked",
            &reply.staging_dir,
            format!(
                "Fetching the backup needs about {} free in {} and {} is available.",
                human(staging_bytes),
                reply.staging_dir,
                human(free)
            ),
        )),
        Some(free) => reply.checks.push(check(
            "space",
            "ok",
            &reply.staging_dir,
            format!(
                "{} is needed in {} to fetch the backup; {} is free.",
                human(staging_bytes),
                reply.staging_dir,
                human(free)
            ),
        )),
        None => reply.checks.push(check(
            "space",
            "info",
            &reply.staging_dir,
            format!(
                "{} is needed in {} to fetch the backup; how much is free could not be read.",
                human(staging_bytes),
                reply.staging_dir
            ),
        )),
    }
    if engine_bytes > 0 {
        reply.checks.push(check(
            "space",
            "info",
            &now.endpoint,
            format!(
                "About {} is written onto the engine. An engine does not say how much room it \
                 has, so that is not checked.",
                human(engine_bytes)
            ),
        ));
    }

    reply.refusal = refusal_of(&plan, options, None).or_else(|| {
        reply
            .checks
            .iter()
            .find(|c| c.level == "blocked")
            .map(|c| format!("Nothing was changed. {}", c.text))
    });
    if plan.steps.is_empty() && reply.refusal.is_none() {
        reply
            .notes
            .push("There is nothing to do: everything this would restore is already there.".into());
    }
    reply
}

/// What a folder a person named holds now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderState {
    /// Nothing is there. It would be made.
    New,
    Empty,
    NotEmpty,
    /// It is a file, or it could not be read.
    Unusable(String),
}

impl FolderState {
    /// Look at a folder. Reads its listing and nothing else.
    pub fn of(path: &Path) -> FolderState {
        match std::fs::read_dir(path) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    FolderState::NotEmpty
                } else {
                    FolderState::Empty
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => FolderState::New,
            Err(e) => FolderState::Unusable(e.to_string()),
        }
    }
}

/// What [`outline_extract`] is told about where it is.
#[derive(Debug, Clone)]
pub struct ExtractContext<'a> {
    pub snapshot: &'a str,
    pub staging_dir: &'a Path,
    pub staging_free: Option<u64>,
    pub folder: FolderState,
    /// Free bytes where the folder is, or would be.
    pub folder_free: Option<u64>,
}

/// Say what "extract to a folder" would write. Pure, and needs no engine.
pub fn outline_extract(
    manifest: &Manifest,
    options: &ContainerRestoreOptions,
    only: Option<Vec<String>>,
    ctx: &ExtractContext<'_>,
) -> RestorePlanReply {
    let parts = extract_parts(manifest, only.as_deref());
    let (staging_bytes, unknown_sizes) = staging_need(&parts);
    let folder = options.target.as_ref().map(|t| t.display().to_string()).unwrap_or_default();
    let mut reply = RestorePlanReply {
        choice: RestoreChoice::Extract,
        snapshot: ctx.snapshot.to_string(),
        taken_at: manifest.created_at.clone(),
        summary: manifest.summary(),
        backed_up_on: engine_note_of(manifest),
        restoring_to: None,
        staging_bytes,
        staging_free_bytes: ctx.staging_free,
        staging_dir: ctx.staging_dir.display().to_string(),
        unknown_sizes,
        ..RestorePlanReply::default()
    };
    if let Err(invalid) = options.validate() {
        reply.refusal = Some(format!("Nothing was written. {invalid}"));
        return reply;
    }

    let payload: u64 = parts.iter().filter_map(|p| p.bytes).sum();
    if !parts.is_empty() {
        reply.steps.push(RestoreStepRow {
            kind: "stage".into(),
            target: String::new(),
            text: format!("Fetch {} of the backup into {}", human(payload), reply.staging_dir),
        });
    }
    reply.items.push(PlanItem {
        sign: "+".into(),
        kind: "folder".into(),
        name: folder.clone(),
        from: None,
        detail: "ordinary files and folders; nothing on any engine is touched".into(),
        bytes: None,
    });
    let mut volume_bytes = 0u64;
    for part in &parts {
        let volume = manifest.volumes.iter().find(|v| manifest::paths::volume(&v.key) == part.path);
        let (name, detail) = match volume {
            Some(v) => {
                volume_bytes += v.size.unwrap_or(0);
                (format!("volumes/{}", v.key), format!("the files of the volume {}", v.name))
            }
            None if part.directory => (part.path.clone(), "compose files, as saved".to_string()),
            None => (part.path.clone(), "as recorded".to_string()),
        };
        reply.items.push(PlanItem {
            sign: "+".into(),
            kind: if volume.is_some() { "volume" } else { "file" }.to_string(),
            name: name.clone(),
            from: volume.map(|v| v.name.clone()),
            detail,
            bytes: volume.and_then(|v| v.size),
        });
        reply.steps.push(RestoreStepRow {
            kind: "write_folder".into(),
            target: name.clone(),
            text: match volume {
                Some(v) => format!("Unpack the volume {} into {name}", v.name),
                None => format!("Write {name}"),
            },
        });
    }

    match &ctx.folder {
        FolderState::New => reply.checks.push(check(
            "folder",
            "ok",
            &folder,
            format!("{folder} does not exist yet and is made."),
        )),
        FolderState::Empty => {
            reply.checks.push(check("folder", "ok", &folder, format!("{folder} is empty.")))
        }
        FolderState::NotEmpty => reply.checks.push(check(
            "folder",
            "blocked",
            &folder,
            format!(
                "The folder {folder} is not empty. Choose a new or an empty folder: nothing \
                 that is already there is ever written over."
            ),
        )),
        FolderState::Unusable(why) => reply.checks.push(check(
            "folder",
            "blocked",
            &folder,
            format!("{folder} cannot be used as a folder: {why}."),
        )),
    }
    match ctx.staging_free {
        Some(free) if free < staging_bytes => reply.checks.push(check(
            "space",
            "blocked",
            &reply.staging_dir,
            format!(
                "Fetching the backup needs about {} free in {} and {} is available.",
                human(staging_bytes),
                reply.staging_dir,
                human(free)
            ),
        )),
        Some(free) => reply.checks.push(check(
            "space",
            "ok",
            &reply.staging_dir,
            format!(
                "{} is needed in {} to fetch the backup; {} is free.",
                human(staging_bytes),
                reply.staging_dir,
                human(free)
            ),
        )),
        None => reply.checks.push(check(
            "space",
            "info",
            &reply.staging_dir,
            format!(
                "{} is needed in {} to fetch the backup; how much is free could not be read.",
                human(staging_bytes),
                reply.staging_dir
            ),
        )),
    }
    match ctx.folder_free {
        Some(free) if free < volume_bytes => reply.checks.push(check(
            "space",
            "blocked",
            &folder,
            format!(
                "The volumes unpack to about {} and {} is free where {folder} is.",
                human(volume_bytes),
                human(free)
            ),
        )),
        Some(_) | None => {}
    }
    reply.notes.push(
        "The descriptions written to the folder hold each container's environment variables, \
         which is where its passwords are. Keep the folder as private as the backup."
            .to_string(),
    );
    reply.notes.push(
        "Links, devices and pipes in a volume are not written: a folder on this computer holds \
         files and folders only. Owners and permissions are not carried over."
            .to_string(),
    );
    if parts.is_empty() {
        reply.notes.push("There is nothing to write: the backup holds none of that.".to_string());
    }
    reply.refusal = reply
        .checks
        .iter()
        .find(|c| c.level == "blocked")
        .map(|c| format!("Nothing was written. {}", c.text));
    reply
}

fn reply_has_removed(plan: &RestorePlan, name: &str) -> bool {
    plan.steps.iter().any(|s| match s {
        RestoreStep::RemoveContainer { name: n, .. } | RestoreStep::RemoveVolume { name: n } => {
            n == name
        }
        _ => false,
    })
}

fn plain_volume_warning(from: &str, name: &str, driver: &str) -> String {
    let made_by = if driver.is_empty() || driver == "local" {
        "was made with options of its own".to_string()
    } else {
        format!("was made by the driver {driver}")
    };
    format!(
        "The volume {from} {made_by}. {name} is an ordinary volume holding the same files; the \
         driver and its options are not put back."
    )
}

/// Why this plan will not be run as asked, if it will not. `consented` is
/// what the request named for removal; `None` skips that check (for a plan
/// that is only being shown).
fn refusal_of(
    plan: &RestorePlan,
    options: &ContainerRestoreOptions,
    consented: Option<&[String]>,
) -> Option<String> {
    if let Some(blocking) = plan.conflicts.iter().find(|c| c.is_blocking()) {
        return Some(format!("Nothing was changed. {}", blocking.message()));
    }
    if plan.destructive && !options.replaces_existing() {
        return Some(
            "Nothing was changed. This restore would remove something that exists, and it was \
             not asked to."
                .to_string(),
        );
    }
    if !options.pull {
        if let Some(reference) = plan.conflicts.iter().find_map(|c| match c {
            Conflict::ImageMustBePulled { reference } => Some(reference),
            _ => None,
        }) {
            return Some(format!(
                "Nothing was changed. The image {reference} is not in this backup and not on \
                 the engine: the backup kept its name and digest only. Allow the restore to \
                 have the engine download it, or pull it yourself and restore again."
            ));
        }
    }
    consented.and_then(|consented| unnamed_refusal(&replaces(plan), consented))
}

/// The refusal for a restore that would remove something its request did
/// not name: `rows` are a plan's `replaces`, `consented` the keys the
/// request repeated back.
pub fn unnamed_refusal(rows: &[ReplaceRow], consented: &[String]) -> Option<String> {
    let unnamed: Vec<String> = rows
        .iter()
        .filter(|row| !consented.contains(&row.key))
        .map(|row| row.key.replacen(':', " ", 1))
        .collect();
    if unnamed.is_empty() {
        return None;
    }
    Some(format!(
        "Nothing was changed. This restore would remove or take over the {}, and the request \
         did not name {}. Ask for the plan again and confirm what it shows.",
        unnamed.join(", the "),
        if unnamed.len() == 1 { "it" } else { "them" }
    ))
}

// ---------------------------------------------------------------------------
// Carrying it out
// ---------------------------------------------------------------------------

/// Where a restore is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RestorePhase {
    Stage,
    Images,
    Networks,
    Volumes,
    Containers,
    Start,
    /// WSL only.
    Import,
}

impl RestorePhase {
    pub fn as_str(self) -> &'static str {
        match self {
            RestorePhase::Stage => "stage",
            RestorePhase::Images => "images",
            RestorePhase::Networks => "networks",
            RestorePhase::Volumes => "volumes",
            RestorePhase::Containers => "containers",
            RestorePhase::Start => "start",
            RestorePhase::Import => "import",
        }
    }
}

/// What a restore says while it runs. Names and sizes; never a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreNotice {
    Phase {
        phase: RestorePhase,
        detail: String,
    },
    Copying {
        what: String,
        bytes: u64,
        total: Option<u64>,
    },
    /// Something existing was stopped, because it is being replaced.
    Stopped {
        name: String,
        id: String,
    },
    /// Something existing was removed, because the request said to.
    Removed {
        kind: MadeKind,
        name: String,
    },
    Made {
        kind: MadeKind,
        name: String,
    },
    Started {
        name: String,
        id: String,
    },
}

pub type RestoreNotify = Arc<dyn Fn(RestoreNotice) + Send + Sync>;

/// One thing a restore made, or removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThingRow {
    /// `container`, `volume`, `network` or `distro`.
    pub kind: String,
    pub name: String,
    /// The engine's id for it, when it has one and it is known.
    #[serde(default)]
    pub id: Option<String>,
    /// The name it had in the backup, when that differs.
    #[serde(default)]
    pub from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotStarted {
    pub name: String,
    pub reason: String,
}

/// What a restore that finished did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restored {
    pub made: Vec<ThingRow>,
    /// Images loaded or downloaded, by reference.
    pub images: Vec<String>,
    /// What was removed because the request said to.
    pub removed: Vec<ThingRow>,
    pub started: Vec<String>,
    pub not_started: Vec<NotStarted>,
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
    /// The file each deleted volume was copied to first. Not encrypted;
    /// never deleted by superbackup.
    #[serde(default)]
    pub safety_copies: Vec<KeptCopy>,
}

/// What a restore that did not finish left on the engine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Left {
    /// Made by the run and still there.
    pub made: Vec<ThingRow>,
    /// Removed by the run, because the request said to, and not put back.
    pub removed: Vec<ThingRow>,
    /// Whether everything the run made was taken away again, so that the
    /// engine holds nothing of it.
    pub undone: bool,
    /// Copies of volumes the run wrote before deleting anything. They are
    /// there whether or not the volume was then deleted.
    #[serde(default)]
    pub safety_copies: Vec<KeptCopy>,
}

impl Left {
    pub fn is_empty(&self) -> bool {
        self.made.is_empty() && self.removed.is_empty()
    }
}

/// Where the copies of deleted volumes are: one sentence, empty when there
/// are none. Said in a result and in every error after a copy was written.
pub fn safety_sentence(copies: &[KeptCopy]) -> String {
    let places: Vec<String> =
        copies.iter().map(|c| format!("the volume {} is at {}", c.volume, c.file)).collect();
    match places.as_slice() {
        [] => String::new(),
        [one] => format!(
            "A copy of {one}, as it was before this restore: it is not encrypted, and \
             superbackup does not delete it."
        ),
        many => format!(
            "Copies as they were before this restore: {}. They are not encrypted, and \
             superbackup does not delete them.",
            many.join("; ")
        ),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreError {
    /// The engine is not running. Nothing was touched.
    Skip(String),
    /// The restore will not be done as asked. Nothing was touched.
    Refused(String),
    Cancelled(Left),
    Failed {
        message: String,
        left: Left,
    },
}

impl RestoreError {
    pub fn left(&self) -> Option<&Left> {
        match self {
            RestoreError::Cancelled(left) | RestoreError::Failed { left, .. } => Some(left),
            _ => None,
        }
    }
}

impl std::fmt::Display for RestoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RestoreError::Skip(m) | RestoreError::Refused(m) => write!(f, "{m}"),
            RestoreError::Cancelled(left) => {
                write!(f, "The restore was stopped before it finished. {}", left_sentence(left))
            }
            RestoreError::Failed { message, left } => {
                write!(f, "{message} {}", left_sentence(left))
            }
        }
    }
}

/// What a person is told about what is on the engine after a restore that
/// did not finish.
pub fn left_sentence(left: &Left) -> String {
    let names = |rows: &[ThingRow]| {
        rows.iter().map(|r| format!("the {} {}", r.kind, r.name)).collect::<Vec<_>>().join(", ")
    };
    let mut text = String::new();
    if !left.removed.is_empty() {
        text.push_str(&format!(
            "It had already removed {}, as it was asked to; that is not undone.",
            names(&left.removed)
        ));
    }
    if left.made.is_empty() {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(if left.removed.is_empty() {
            "Everything it had made was removed again; the engine is as it was."
        } else {
            "It left nothing else behind."
        });
    } else {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&format!(
            "It left {} on the engine. {}",
            names(&left.made),
            if left.removed.is_empty() {
                "`superbackup doctor --fix` removes what a restore left."
            } else {
                "Run the same restore again to finish it."
            }
        ));
    }
    let kept = safety_sentence(&left.safety_copies);
    if !kept.is_empty() {
        text.push(' ');
        text.push_str(&kept);
    }
    text
}

/// Everything one containers restore needs.
pub struct RestoreRequest<'a> {
    pub engine: &'a Engine,
    pub manifest: &'a Manifest,
    /// A folder holding the parts [`needed_parts`] named, laid out as the
    /// snapshot is.
    pub staging: &'a Path,
    pub options: &'a ContainerRestoreOptions,
    /// Identities of the containers to restore; `None` is all of them.
    pub only: Option<Vec<String>>,
    /// What the request named for removal: the `key`s of the plan's
    /// `replaces`.
    pub consented: &'a [String],
    pub journal: &'a Journal,
    pub run_id: String,
    /// Added to every journal entry: which job, by name and id.
    pub journal_tags: BTreeMap<String, Value>,
    pub cancel: CancelToken,
    pub notify: RestoreNotify,
    pub limits: Limits,
    pub helper: HelperOptions,
    /// What the plan this restore was asked against said each container
    /// would be allowed: [`Descriptions::shown`] of the descriptions that
    /// plan was made from. A container whose staged description asks for
    /// anything not in here is not created, and neither is anything else.
    pub shown: &'a Shown,
    /// Where a volume is copied before it is deleted. `None` is nowhere: a
    /// restore that deletes a volume and was not told to keep no copy is
    /// then refused.
    pub safety: Option<&'a SafetyPlace>,
}

impl std::fmt::Debug for RestoreRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestoreRequest")
            .field("engine", &self.engine.url)
            .field("choice", &self.options.choice)
            .field("run_id", &self.run_id)
            .finish_non_exhaustive()
    }
}

enum Stop {
    Cancelled,
    Failed(String),
}

/// How a copy of a volume ended early. `made` is whether the file is this
/// run's to take away again.
enum Keep {
    Cancelled { made: bool },
    Failed { why: String, made: bool },
}

impl From<String> for Stop {
    fn from(message: String) -> Stop {
        Stop::Failed(message)
    }
}

/// A file being read, counted.
struct Counting<R> {
    inner: R,
    read: Arc<AtomicU64>,
}

impl<R: AsyncRead + Unpin> AsyncRead for Counting<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let polled = Pin::new(&mut self.inner).poll_read(cx, buf);
        let added = buf.filled().len().saturating_sub(before);
        self.read.fetch_add(added as u64, Ordering::Relaxed);
        polled
    }
}

struct Run<'a> {
    request: &'a RestoreRequest<'a>,
    state: &'a EngineState,
    done: Restored,
    /// In the order made, for undoing in reverse.
    made: Vec<(MadeKind, ThingRow)>,
    /// Existing containers this run stopped and has not yet removed.
    stopped: Vec<(String, String)>,
    /// What each loaded archive turned out to hold, by image key.
    loaded: BTreeMap<String, Vec<LoadedImage>>,
    pulled: BTreeSet<String>,
    /// Recorded container name or id → the name it has now.
    renames: BTreeMap<String, String>,
    /// New name → new id.
    created: BTreeMap<String, String>,
    redactors: BTreeMap<String, Redactor>,
    helper_image: Option<String>,
    /// Something that existed has been removed. From here a failure keeps
    /// what was made instead of removing it.
    destroyed: bool,
    /// The plan removes something: every entry this run writes says so.
    replacing: bool,
    /// Names written down as "about to be replaced", to forget at the end.
    markers: Vec<(MadeKind, String)>,
    /// Every description a container is created from, read and judged
    /// before the first step ran. Nothing is read from the staging folder
    /// for a container after that.
    descriptions: Descriptions,
    /// The copies of what is deleted have been made, or were not wanted.
    kept: bool,
}

impl<'a> Run<'a> {
    fn client(&self) -> &Client {
        &self.request.engine.client
    }

    fn url(&self) -> &str {
        &self.request.engine.url
    }

    fn label(&self) -> BTreeMap<String, String> {
        BTreeMap::from([(LABEL_RESTORE.to_string(), self.request.run_id.clone())])
    }

    fn notify(&self, notice: RestoreNotice) {
        (self.request.notify)(notice);
    }

    fn phase(&self, phase: RestorePhase, detail: String) {
        self.notify(RestoreNotice::Phase { phase, detail });
    }

    fn path(&self, relative: &str) -> PathBuf {
        let mut path = self.request.staging.to_path_buf();
        path.extend(relative.split('/'));
        path
    }

    fn tagged(&self, mut entry: Entry) -> Entry {
        entry.extra.extend(self.request.journal_tags.clone());
        entry.extra.insert("restore".to_string(), Value::Bool(true));
        if self.replacing {
            entry.extra.insert("replacing".to_string(), Value::Bool(true));
        }
        entry
    }

    /// Write down that `name` is about to be made. Nothing is made that
    /// could not be written down first.
    fn record_made(&self, kind: MadeKind, name: &str) -> Result<(), Stop> {
        let entry = self.tagged(Entry::made(kind, self.request.run_id.clone(), self.url(), name));
        // One line per name: an earlier run's, or this run's own note that
        // the name was about to be replaced, gives way to this one.
        let cleared = self.request.journal.clear(self.url(), &made_key(kind, name));
        cleared.and_then(|()| self.request.journal.record(entry)).map_err(|e| {
            Stop::Failed(format!(
                "The {} {name} was not made, because the record that would let a crashed \
                 restore say what it left could not be written: {e}",
                kind.as_str()
            ))
        })
    }

    fn forget_made(&self, kind: MadeKind, name: &str) {
        if let Err(e) = self.request.journal.clear(self.url(), &made_key(kind, name)) {
            tracing::warn!(error = %e, "could not clear a restore's journal entry");
        }
    }

    fn remember(&mut self, kind: MadeKind, name: &str, id: Option<String>, from: Option<&str>) {
        if let Some(id) = &id {
            let _ = self.request.journal.annotate(
                self.url(),
                &made_key(kind, name),
                "id",
                Value::String(id.clone()),
            );
        }
        let row = ThingRow {
            kind: kind.as_str().to_string(),
            name: name.to_string(),
            id,
            from: from.filter(|f| *f != name).map(str::to_string),
        };
        self.done.made.push(row.clone());
        self.made.push((kind, row));
        self.notify(RestoreNotice::Made { kind, name: name.to_string() });
    }

    async fn read_record(&self, relative: &str, what: &str) -> Result<Value, Stop> {
        let path = self.path(relative);
        let missing = |e: String| {
            Stop::Failed(format!("The backup's record of {what} could not be read: {e}."))
        };
        let meta = tokio::fs::metadata(&path).await.map_err(|e| missing(e.to_string()))?;
        if meta.len() > MAX_RECORD {
            return Err(missing("it is far larger than such a record ever is".to_string()));
        }
        let bytes = tokio::fs::read(&path).await.map_err(|e| missing(e.to_string()))?;
        // The parse error names a line and a column, never the contents.
        serde_json::from_slice(&bytes).map_err(|e| {
            missing(format!("it is not a document (line {}, column {})", e.line(), e.column()))
        })
    }

    /// Read every name in an archive before an engine is handed it.
    async fn scan(&self, relative: &str, what: &str) -> Result<tarsafe::Counts, Stop> {
        let path = self.path(relative);
        let scanned = tokio::task::spawn_blocking(move || tarsafe::scan(&path))
            .await
            .map_err(|e| Stop::Failed(format!("The archive of {what} could not be read: {e}.")))?;
        scanned.map_err(|refusal| {
            Stop::Failed(format!(
                "The archive of {what} was not given to the engine: {refusal}. Nothing of it \
                 was unpacked."
            ))
        })
    }

    async fn execute(&mut self, plan: &RestorePlan) -> Result<(), Stop> {
        for step in &plan.steps {
            if self.request.cancel.is_cancelled() {
                return Err(Stop::Cancelled);
            }
            if matches!(
                step,
                RestoreStep::RemoveContainer { .. } | RestoreStep::RemoveVolume { .. }
            ) {
                // Before the first thing is removed, and after everything
                // being replaced was stopped.
                self.keep_all(plan).await?;
            }
            match step {
                RestoreStep::LoadImage { key, reference } => {
                    self.phase(RestorePhase::Images, format!("Loading the image {reference}"));
                    self.load(key, reference).await?;
                }
                RestoreStep::PullImage { reference } => {
                    self.phase(
                        RestorePhase::Images,
                        format!("Having the engine download {reference}"),
                    );
                    self.pull(reference).await?;
                }
                RestoreStep::CreateNetwork { name, key } => {
                    self.phase(RestorePhase::Networks, format!("Creating the network {name}"));
                    self.network(name, key).await?;
                }
                RestoreStep::StopContainer { id, name } => {
                    self.phase(
                        RestorePhase::Containers,
                        format!("Stopping {name}, which is being replaced"),
                    );
                    self.stop(id, name).await?;
                }
                RestoreStep::RemoveContainer { id, name } => {
                    self.phase(
                        RestorePhase::Containers,
                        format!("Removing {name}, which is being replaced"),
                    );
                    self.remove_container(id, name).await?;
                }
                RestoreStep::RemoveVolume { name } => {
                    self.phase(
                        RestorePhase::Volumes,
                        format!("Deleting the volume {name}, which is being replaced"),
                    );
                    self.remove_volume(name).await?;
                }
                RestoreStep::CreateVolume { name, from } => {
                    self.phase(RestorePhase::Volumes, format!("Creating the volume {name}"));
                    self.create_volume(name, from).await?;
                }
                RestoreStep::RestoreVolume { key, into } => {
                    self.phase(RestorePhase::Volumes, format!("Unpacking into the volume {into}"));
                    self.fill(key, into).await?;
                }
                RestoreStep::CreateContainer { identity, name, volumes, ports, .. } => {
                    self.phase(RestorePhase::Containers, format!("Creating {name}"));
                    self.create(identity, name, volumes, ports).await?;
                }
                RestoreStep::StartContainer { name } => {
                    self.phase(RestorePhase::Start, format!("Starting {name}"));
                    self.start(name).await;
                }
            }
        }
        for name in &plan.left_stopped {
            self.done.not_started.push(NotStarted {
                name: name.clone(),
                reason: "a port it publishes is in use".to_string(),
            });
        }
        Ok(())
    }

    // --- images ------------------------------------------------------------------

    async fn load(&mut self, key: &str, reference: &str) -> Result<(), Stop> {
        let relative = manifest::paths::image(key);
        self.scan(&relative, &format!("the image {reference}")).await?;
        let path = self.path(&relative);
        let file = tokio::fs::File::open(&path).await.map_err(|e| {
            Stop::Failed(format!(
                "The backup's copy of the image {reference} could not be read: {e}."
            ))
        })?;
        let total = file.metadata().await.ok().map(|m| m.len());
        let read = Arc::new(AtomicU64::new(0));
        let reader = Counting { inner: file, read: Arc::clone(&read) };
        let client = self.client().clone();
        let loading = client.load_image(reader);
        let loaded = self
            .watched(loading, &format!("image {reference}"), &read, total)
            .await?
            .map_err(|e| Stop::Failed(format!("The image {reference} could not be loaded: {e}")))?;
        // An image archive names itself, and loading it gives it those
        // names. A name the backup's own list does not have for this image
        // is one the archive should not have carried: it cannot be taken
        // back from here, and it is not kept quiet.
        let listed = self.request.manifest.image(key).map(|i| i.references.as_slice());
        let strangers: Vec<&str> = loaded
            .iter()
            .filter_map(|l| match l {
                LoadedImage::Reference(name) => Some(name.as_str()),
                LoadedImage::Id(_) => None,
            })
            .filter(|name| *name != reference)
            .filter(|name| !listed.is_some_and(|listed| listed.iter().any(|l| l == name)))
            .collect();
        if !strangers.is_empty() {
            self.done.warnings.push(format!(
                "The backup's archive of the image {reference} also carried {}, which the \
                 backup's list does not have for it. The engine now gives {} to what was \
                 loaded; if you did not expect that, do not start anything from it.",
                strangers.join(", "),
                if strangers.len() == 1 { "that name" } else { "those names" }
            ));
        }
        self.loaded.insert(key.to_string(), loaded);
        self.done.images.push(reference.to_string());
        Ok(())
    }

    async fn pull(&mut self, reference: &str) -> Result<(), Stop> {
        let client = self.client().clone();
        let pulled = cancellable(&self.request.cancel, client.pull_image(reference))
            .await
            .map_err(|_| Stop::Cancelled)?;
        pulled.map_err(|e| {
            Stop::Failed(format!(
                "The engine could not download {reference}: {e} Pull it yourself (`docker pull \
                 {reference}`) and restore again."
            ))
        })?;
        self.pulled.insert(reference.to_string());
        self.done.images.push(reference.to_string());
        Ok(())
    }

    /// Wait for a transfer, saying how far it is and stopping it when the
    /// run is cancelled.
    async fn watched<T>(
        &self,
        work: impl std::future::Future<Output = T>,
        what: &str,
        read: &AtomicU64,
        total: Option<u64>,
    ) -> Result<T, Stop> {
        tokio::pin!(work);
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        loop {
            tokio::select! {
                biased;
                _ = self.request.cancel.cancelled() => return Err(Stop::Cancelled),
                done = &mut work => return Ok(done),
                _ = tick.tick() => self.notify(RestoreNotice::Copying {
                    what: what.to_string(),
                    bytes: read.load(Ordering::Relaxed),
                    total,
                }),
            }
        }
    }

    fn image_for(&self, record: &ContainerRecord) -> String {
        let key = record.image_key.as_deref();
        if let Some(loaded) = key.and_then(|k| self.loaded.get(k)) {
            let named = |wanted: &str| {
                loaded.iter().any(|l| matches!(l, LoadedImage::Reference(r) if r == wanted))
            };
            if !record.image_ref.is_empty() && named(&record.image_ref) {
                return record.image_ref.clone();
            }
            if let Some(first) = loaded.iter().find(|l| matches!(l, LoadedImage::Reference(_))) {
                return first.as_str().to_string();
            }
            if let Some(first) = loaded.first() {
                return first.as_str().to_string();
            }
        }
        let images = &self.state.images;
        let holder = images.iter().find(|i| i.references.contains(&record.image_ref));
        if holder.is_some_and(|i| i.id == record.image_id) {
            return record.image_ref.clone();
        }
        if !record.image_id.is_empty() && images.iter().any(|i| i.id == record.image_id) {
            return record.image_id.clone();
        }
        // Downloaded by digest: the name may not have come with it.
        let manifest = self.request.manifest;
        let kept = key.and_then(|k| manifest.image(k)).or_else(|| {
            manifest.images.iter().find(|i| !record.image_id.is_empty() && i.id == record.image_id)
        });
        if let Some(digest) =
            kept.and_then(|i| i.digests.first()).filter(|d| self.pulled.contains(*d))
        {
            return digest.clone();
        }
        if record.image_ref.is_empty() {
            record.image_id.clone()
        } else {
            record.image_ref.clone()
        }
    }

    // --- networks -----------------------------------------------------------------

    async fn network(&mut self, name: &str, key: &str) -> Result<(), Stop> {
        let limits = &self.request.limits;
        let existing =
            within(limits.listing, "listing networks", self.client().networks()).await.map_err(
                |e| Stop::Failed(format!("The engine's networks could not be read: {e}")),
            )?;
        if existing.iter().any(|n| n.name == name) {
            self.done.notes.push(format!(
                "A network called {name} appeared after the plan was made. It is used as it is."
            ));
            return Ok(());
        }
        let recorded = self
            .read_record(&manifest::paths::network(key), &format!("the network {name}"))
            .await?;
        let failed =
            |why: String| Stop::Failed(format!("The network {name} was not created: {why}."));
        let body = network_body(&recorded, name, &self.label(), true).map_err(failed)?;
        self.record_made(MadeKind::Network, name)?;
        let has_addresses =
            body.pointer("/IPAM/Config").and_then(Value::as_array).is_some_and(|c| !c.is_empty());
        let first =
            within(limits.lifecycle, "creating a network", self.client().create_network(&body))
                .await;
        let id = match first {
            Ok(id) => id,
            // Its old address range is taken, most likely. An engine can
            // choose another; containers that asked for a fixed address on
            // it may then not start, which is said.
            Err(EngineError::Refused { .. } | EngineError::Conflict { .. }) if has_addresses => {
                let body = network_body(&recorded, name, &self.label(), false).map_err(failed)?;
                match within(
                    limits.lifecycle,
                    "creating a network",
                    self.client().create_network(&body),
                )
                .await
                {
                    Ok(id) => {
                        self.done.warnings.push(format!(
                            "The network {name} was created with another address range, because \
                             the engine refused the one it had. A container that asks for a \
                             fixed address on it may not start."
                        ));
                        id
                    }
                    Err(e) => {
                        self.forget_made(MadeKind::Network, name);
                        return Err(failed(e.to_string()));
                    }
                }
            }
            Err(e @ EngineError::Timeout { .. }) => return Err(failed(e.to_string())),
            Err(e) => {
                self.forget_made(MadeKind::Network, name);
                return Err(failed(e.to_string()));
            }
        };
        self.remember(MadeKind::Network, name, Some(id), None);
        Ok(())
    }

    // --- what a replace removes ----------------------------------------------------

    async fn stop(&mut self, id: &str, name: &str) -> Result<(), Stop> {
        let entry = self.tagged(Entry::new(
            EntryKind::Stopped,
            self.request.run_id.clone(),
            self.url(),
            id,
            name,
        ));
        self.request.journal.record(entry).map_err(|e| {
            Stop::Failed(format!(
                "{name} was not stopped, because the record that would let it be started again \
                 after a crash could not be written: {e}"
            ))
        })?;
        let timeout = self
            .state
            .containers
            .iter()
            .find(|c| c.id == id)
            .and_then(|c| c.stop_timeout)
            .unwrap_or(10);
        self.stopped.push((id.to_string(), name.to_string()));
        within(
            self.request.limits.stop_grace + Duration::from_secs(u64::from(timeout)),
            "stopping a container",
            self.client().stop(id, timeout),
        )
        .await
        .map_err(|e| Stop::Failed(format!("{name} could not be stopped: {e}")))?;
        self.notify(RestoreNotice::Stopped { name: name.to_string(), id: id.to_string() });
        Ok(())
    }

    async fn remove_container(&mut self, id: &str, name: &str) -> Result<(), Stop> {
        let listing = self.request.limits.listing;
        // Read again, by id: it must still be the container the plan named.
        match within(listing, "inspecting a container", self.client().inspect_container(id)).await {
            Err(EngineError::NotFound { .. }) => {
                // Gone already. Nothing to remove, nothing to start again.
                self.settle_stopped(id);
                return Ok(());
            }
            Err(e) => return Err(Stop::Failed(format!("{name} could not be looked at: {e}"))),
            Ok(found) if found.name() != name => {
                return Err(Stop::Failed(format!(
                    "The container the plan called {name} is now called {}. It was not removed.",
                    found.name()
                )));
            }
            Ok(_) => {}
        }
        self.mark_replacing(MadeKind::Container, name)?;
        within(
            self.request.limits.lifecycle,
            "removing a container",
            self.client().remove_existing_container(id),
        )
        .await
        .map_err(|e| Stop::Failed(format!("{name} could not be removed: {e}")))?;
        self.destroyed = true;
        self.settle_stopped(id);
        self.done.removed.push(ThingRow {
            kind: "container".into(),
            name: name.to_string(),
            id: Some(id.to_string()),
            from: None,
        });
        self.notify(RestoreNotice::Removed { kind: MadeKind::Container, name: name.to_string() });
        Ok(())
    }

    /// Write down that something called `name` is about to be removed so
    /// that this run can put its own in its place. Kept until the run ends:
    /// it is what tells a later start that a replace was killed part-way.
    fn mark_replacing(&mut self, kind: MadeKind, name: &str) -> Result<(), Stop> {
        self.record_made(kind, name)?;
        self.markers.push((kind, name.to_string()));
        Ok(())
    }

    /// The container is gone: there is nothing to start again.
    fn settle_stopped(&mut self, id: &str) {
        self.stopped.retain(|(stopped, _)| stopped != id);
        if let Err(e) = self.request.journal.clear(self.url(), id) {
            tracing::warn!(error = %e, "could not clear a journal entry");
        }
    }

    /// Copy every volume the plan deletes to a file, once, before anything
    /// is removed. Any that fails stops the restore with nothing removed.
    async fn keep_all(&mut self, plan: &RestorePlan) -> Result<(), Stop> {
        if std::mem::replace(&mut self.kept, true) || !self.request.options.safety_copy {
            return Ok(());
        }
        for volume in doomed_volumes(plan) {
            if self.request.cancel.is_cancelled() {
                return Err(Stop::Cancelled);
            }
            self.phase(
                RestorePhase::Volumes,
                format!("Copying the volume {volume} to a file before it is deleted"),
            );
            self.keep(volume).await?;
        }
        Ok(())
    }

    /// Copy one volume, as it is, to its file. The engine's own archive of
    /// it, through a helper that is never started; nothing here opens it.
    async fn keep(&mut self, volume: &str) -> Result<(), Stop> {
        let file = self.request.safety.and_then(|place| place.file(volume)).ok_or_else(|| {
            Stop::Failed(format!(
                "There is nowhere to keep a copy of the volume {volume}, so it was not deleted \
                 and nothing was removed."
            ))
        })?;
        let shown = file.display().to_string();
        let kept = |why: String| {
            Stop::Failed(format!(
                "The volume {volume} could not be copied to {shown} first, so it was not \
                 deleted and nothing was removed: {why}"
            ))
        };
        let limits = self.request.limits.clone();
        // Asked to mount a name it does not know, an engine makes an empty
        // volume of that name. One that has gone since the plan was made
        // has nothing to copy, and nothing to delete either.
        match within(limits.listing, "looking at a volume", self.client().inspect_volume(volume))
            .await
        {
            Ok(_) => {}
            Err(EngineError::NotFound { .. }) => return Ok(()),
            Err(e) => return Err(kept(e.to_string())),
        }
        if let Some(dir) = file.parent() {
            tokio::fs::create_dir_all(dir).await.map_err(|e| {
                kept(format!("the folder {} could not be made ({e}).", dir.display()))
            })?;
            // A copy of a volume is as private as the volume.
            if let Err(e) = crate::paths::harden_dir(dir) {
                tracing::warn!(error = %e, "could not restrict the folder for safety copies");
            }
        }
        let image = self.helper_image().await.map_err(|stop| match stop {
            Stop::Failed(why) => kept(why),
            Stop::Cancelled => Stop::Cancelled,
        })?;
        let name = format!(
            "{}-{}-{}",
            self.request.helper.name_prefix,
            self.request.run_id.chars().take(12).collect::<String>(),
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );
        let spec = HelperSpec {
            run_id: self.request.run_id.clone(),
            image,
            volume: volume.to_string(),
            read_only: true,
            labels: self.request.helper.labels.clone(),
        };
        let body = helper_body(&spec).map_err(|e| kept(e.to_string()))?;
        let entry = self.tagged(Entry::new(
            EntryKind::Helper,
            self.request.run_id.clone(),
            self.url(),
            name.as_str(),
            name.as_str(),
        ));
        self.request.journal.record(entry).map_err(|e| kept(e.to_string()))?;

        let outcome = self.keep_through(&name, &body, &file, volume).await;

        // Whatever happened, the helper goes.
        let removed =
            within(limits.lifecycle, "removing a helper", self.client().remove_helper(&name)).await;
        match removed {
            Ok(()) | Err(EngineError::NotFound { .. }) | Err(EngineError::Declined(_)) => {
                if let Err(e) = self.request.journal.clear(self.url(), &name) {
                    tracing::warn!(error = %e, "could not clear a helper's journal entry");
                }
            }
            Err(e) => tracing::warn!(error = %e, "a helper container could not be removed"),
        }
        match outcome {
            Ok(bytes) => {
                self.done.safety_copies.push(KeptCopy {
                    volume: volume.to_string(),
                    file: shown,
                    bytes: Some(bytes),
                });
                Ok(())
            }
            Err(ended) => {
                let (made, stop) = match ended {
                    Keep::Failed { why, made } => (made, kept(why)),
                    Keep::Cancelled { made } => (made, Stop::Cancelled),
                };
                // Half a copy is not a copy, and must not be taken for one.
                // A file that was there already is somebody's, and stays.
                if made {
                    let _ = tokio::fs::remove_file(&file).await;
                }
                Err(stop)
            }
        }
    }

    /// Stream one volume's archive into `file`, which must not exist.
    async fn keep_through(
        &mut self,
        helper: &str,
        body: &Value,
        file: &Path,
        volume: &str,
    ) -> Result<u64, Keep> {
        // Never over a file that is there: it may be the only copy of
        // something.
        let mut out =
            tokio::fs::OpenOptions::new().write(true).create_new(true).open(file).await.map_err(
                |e| Keep::Failed { why: format!("the file could not be made ({e})."), made: false },
            )?;
        let failed = |why: String| Keep::Failed { why, made: true };
        if let Err(e) = crate::paths::harden_file(file) {
            tracing::warn!(error = %e, "could not restrict a safety copy");
        }
        within(
            self.request.limits.lifecycle,
            "making a helper",
            self.client().create_container(Some(helper), body),
        )
        .await
        .map_err(|e| failed(e.to_string()))?;
        let cancel = self.request.cancel.clone();
        let mut stream = match cancellable(&cancel, self.client().helper_archive(helper)).await {
            Err(_) => return Err(Keep::Cancelled { made: true }),
            Ok(stream) => stream.map_err(|e| failed(e.to_string()))?,
        };
        let total = self.state.volumes.iter().find(|v| v.name == volume).and_then(|v| v.size);
        let what = format!("copy of the volume {volume}");
        let unwritten = |e: std::io::Error| failed(format!("the file could not be written ({e})."));
        let mut bytes = 0u64;
        let mut last: Option<std::time::Instant> = None;
        loop {
            let chunk = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(Keep::Cancelled { made: true }),
                chunk = stream.next() => chunk.map_err(|e| failed(e.to_string()))?,
            };
            let Some(chunk) = chunk else { break };
            out.write_all(&chunk).await.map_err(unwritten)?;
            bytes += chunk.len() as u64;
            if last.is_none_or(|at| at.elapsed() >= Duration::from_millis(250)) {
                last = Some(std::time::Instant::now());
                self.notify(RestoreNotice::Copying { what: what.clone(), bytes, total });
            }
        }
        // On the disk before the volume goes.
        out.flush().await.map_err(unwritten)?;
        out.sync_all().await.map_err(unwritten)?;
        self.notify(RestoreNotice::Copying { what, bytes, total });
        Ok(bytes)
    }

    async fn remove_volume(&mut self, name: &str) -> Result<(), Stop> {
        if self.request.options.safety_copy
            && !self.done.safety_copies.iter().any(|c| c.volume == name)
        {
            // Not there when the copies were made. If it is there now it is
            // not the volume the plan meant, and no copy of it exists.
            let now = within(
                self.request.limits.listing,
                "looking at a volume",
                self.client().inspect_volume(name),
            )
            .await;
            return match now {
                Err(EngineError::NotFound { .. }) => Ok(()),
                _ => Err(Stop::Failed(format!(
                    "The volume {name} was not deleted: no copy of it had been made first."
                ))),
            };
        }
        self.mark_replacing(MadeKind::Volume, name)?;
        let removed = within(
            self.request.limits.lifecycle,
            "deleting a volume",
            self.client().remove_existing_volume(name),
        )
        .await;
        match removed {
            Ok(()) => {}
            Err(EngineError::NotFound { .. }) => return Ok(()),
            Err(EngineError::Conflict { message }) => {
                return Err(Stop::Failed(format!(
                    "The engine will not delete the volume {name} while a container refers to \
                     it ({message}). It was not touched."
                )))
            }
            Err(e) => {
                return Err(Stop::Failed(format!("The volume {name} could not be deleted: {e}")))
            }
        }
        self.destroyed = true;
        self.done.removed.push(ThingRow {
            kind: "volume".into(),
            name: name.to_string(),
            id: None,
            from: None,
        });
        self.notify(RestoreNotice::Removed { kind: MadeKind::Volume, name: name.to_string() });
        Ok(())
    }

    // --- volumes ------------------------------------------------------------------

    async fn create_volume(&mut self, name: &str, from: &str) -> Result<(), Stop> {
        let limits = &self.request.limits;
        let appeared = || {
            Stop::Failed(format!(
                "A volume called {name} is on the engine now, and was not when the plan was \
                 made. It was not touched. Run the restore again."
            ))
        };
        // Never onto something that is there.
        match within(limits.listing, "looking for a volume", self.client().inspect_volume(name))
            .await
        {
            Err(EngineError::NotFound { .. }) => {}
            Ok(_) => return Err(appeared()),
            Err(e) => {
                return Err(Stop::Failed(format!("The volume {name} could not be looked for: {e}")))
            }
        }
        let record = self.request.manifest.volume(from);
        let mut labels: BTreeMap<String, String> = record
            .map(|r| r.labels.clone())
            .unwrap_or_default()
            .into_iter()
            // Under another name it is not the Compose project's volume.
            .filter(|(k, _)| name == from || !k.starts_with("com.docker.compose."))
            .collect();
        labels.extend(self.label());
        self.record_made(MadeKind::Volume, name)?;
        let made = within(
            limits.lifecycle,
            "creating a volume",
            self.client().create_volume(name, &labels),
        )
        .await;
        let made = match made {
            Ok(made) => made,
            Err(e @ EngineError::Timeout { .. }) => {
                return Err(Stop::Failed(format!("The volume {name} was not created: {e}")))
            }
            Err(e) => {
                self.forget_made(MadeKind::Volume, name);
                return Err(Stop::Failed(format!("The volume {name} was not created: {e}")));
            }
        };
        // An engine answers "created" for a volume that was already there.
        // Only one that carries this run's label is this run's to fill.
        if made.labels.get(LABEL_RESTORE) != Some(&self.request.run_id) {
            self.forget_made(MadeKind::Volume, name);
            return Err(appeared());
        }
        self.remember(MadeKind::Volume, name, None, Some(from));
        if let Some(record) = record {
            let plain_driver = record.driver.is_empty() || record.driver == "local";
            if !plain_driver || !record.options.is_empty() {
                self.done.warnings.push(plain_volume_warning(from, name, &record.driver));
            }
        }
        Ok(())
    }

    async fn helper_image(&mut self) -> Result<String, Stop> {
        if let Some(image) = &self.helper_image {
            return Ok(image.clone());
        }
        let image = match &self.request.helper.image {
            Some(image) => image.clone(),
            None => within(
                self.request.limits.lifecycle,
                "preparing the helper image",
                self.client().ensure_helper_image(),
            )
            .await
            .map_err(|e| {
                Stop::Failed(format!(
                    "The engine could not make the small image volumes are written through: {e}"
                ))
            })?,
        };
        self.helper_image = Some(image.clone());
        Ok(image)
    }

    async fn fill(&mut self, key: &str, into: &str) -> Result<(), Stop> {
        let ours =
            self.made.iter().any(|(kind, row)| *kind == MadeKind::Volume && row.name == into);
        if !ours {
            return Err(Stop::Failed(format!(
                "The volume {into} was not made by this restore, so nothing was written into it."
            )));
        }
        let relative = manifest::paths::volume(key);
        let counts = self.scan(&relative, &format!("the volume {into}")).await?;
        if counts.devices > 0 {
            self.done.warnings.push(format!(
                "The backup of the volume {into} holds {} device files or pipes. An engine may \
                 put them back as empty files.",
                counts.devices
            ));
        }
        let image = self.helper_image().await?;
        let limits = self.request.limits.clone();
        let name = format!(
            "{}-{}-{}",
            self.request.helper.name_prefix,
            self.request.run_id.chars().take(12).collect::<String>(),
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );
        let spec = HelperSpec {
            run_id: self.request.run_id.clone(),
            image,
            volume: into.to_string(),
            read_only: false,
            labels: self.request.helper.labels.clone(),
        };
        let failed =
            |e: String| Stop::Failed(format!("The volume {into} could not be filled: {e}"));
        let body = helper_body(&spec).map_err(|e| failed(e.to_string()))?;
        // Under its name, before it exists, as a backup records its helper.
        let entry = self.tagged(Entry::new(
            EntryKind::Helper,
            self.request.run_id.clone(),
            self.url(),
            name.as_str(),
            name.as_str(),
        ));
        self.request.journal.record(entry).map_err(|e| failed(e.to_string()))?;

        let outcome = self.fill_through(&name, &body, &relative, into).await;

        // Whatever happened, the helper goes.
        let removed =
            within(limits.lifecycle, "removing a helper", self.client().remove_helper(&name)).await;
        match removed {
            Ok(()) | Err(EngineError::NotFound { .. }) | Err(EngineError::Declined(_)) => {
                if let Err(e) = self.request.journal.clear(self.url(), &name) {
                    tracing::warn!(error = %e, "could not clear a helper's journal entry");
                }
            }
            Err(e) => tracing::warn!(error = %e, "a helper container could not be removed"),
        }
        outcome
    }

    async fn fill_through(
        &mut self,
        helper: &str,
        body: &Value,
        relative: &str,
        into: &str,
    ) -> Result<(), Stop> {
        let failed =
            |e: String| Stop::Failed(format!("The volume {into} could not be filled: {e}"));
        within(
            self.request.limits.lifecycle,
            "making a helper",
            self.client().create_container(Some(helper), body),
        )
        .await
        .map_err(|e| failed(e.to_string()))?;
        let path = self.path(relative);
        let file = tokio::fs::File::open(&path)
            .await
            .map_err(|e| failed(format!("the backup's copy of it could not be read: {e}.")))?;
        let total = file.metadata().await.ok().map(|m| m.len());
        let read = Arc::new(AtomicU64::new(0));
        let reader = Counting { inner: file, read: Arc::clone(&read) };
        let client = self.client().clone();
        let helper = helper.to_string();
        let putting = async move { client.helper_restore(&helper, reader).await };
        self.watched(putting, &format!("volume {into}"), &read, total)
            .await?
            .map_err(|e| failed(e.to_string()))
    }

    // --- containers ---------------------------------------------------------------

    async fn create(
        &mut self,
        identity: &str,
        name: &str,
        volumes: &BTreeMap<String, String>,
        ports: &BTreeMap<u16, u16>,
    ) -> Result<(), Stop> {
        let manifest = self.request.manifest;
        let record = manifest.container(identity).ok_or_else(|| {
            Stop::Failed(format!("The backup's list has no container for {name}."))
        })?;
        // Read, compared with the index and judged before the first step:
        // what is created is what was looked at.
        let inspect = self
            .descriptions
            .get(identity)
            .map(|described| described.document().clone())
            .map_err(|why| Stop::Failed(format!("{name} was not created: {why}.")))?;
        let image = self.image_for(record);
        let mut known: Vec<&str> = vec![name, &record.name, &record.image_ref, &image];
        known.extend(volumes.keys().map(String::as_str));
        known.extend(volumes.values().map(String::as_str));
        let redactor = Redactor::new(&inspect, &known);

        let restored_as = |volume: &String| volumes.get(volume).unwrap_or(volume).clone();
        let anonymous: Vec<(String, String)> = record
            .mounts
            .iter()
            .filter(|m| m.kind == MountKind::Volume)
            .filter_map(|m| m.volume.as_ref().map(|v| (v, &m.destination)))
            .filter(|(v, _)| manifest.volume(v).is_some_and(|r| r.anonymous))
            .map(|(v, destination)| (restored_as(v), destination.clone()))
            .filter(|(v, _)| {
                self.made.iter().any(|(kind, row)| *kind == MadeKind::Volume && row.name == *v)
            })
            .collect();
        let spec = ContainerSpec {
            image,
            volumes: volumes.clone(),
            anonymous,
            ports: ports.clone(),
            containers: self.renames.clone(),
            beside_original: name != record.name,
            labels: self.label(),
        };
        let body = container_body(&inspect, &spec)
            .map_err(|why| Stop::Failed(format!("{name} could not be recreated: {why}.")))?;

        self.record_made(MadeKind::Container, name)?;
        let created = within(
            self.request.limits.lifecycle,
            "creating a container",
            self.client().create_container(Some(name), &body.body),
        )
        .await;
        let id = match created {
            Ok(id) => id,
            Err(e) => {
                // A request that timed out may yet have been carried out;
                // the entry stays so that it can be found.
                if !matches!(e, EngineError::Timeout { .. }) {
                    self.forget_made(MadeKind::Container, name);
                }
                return Err(Stop::Failed(format!(
                    "{name} could not be created: {}",
                    redactor.clean(&e.to_string())
                )));
            }
        };
        self.remember(MadeKind::Container, name, Some(id.clone()), Some(&record.name));
        self.renames.insert(record.name.clone(), name.to_string());
        if !record.id.is_empty() {
            self.renames.insert(record.id.clone(), name.to_string());
        }
        self.created.insert(name.to_string(), id.clone());

        for (network, endpoint) in &body.more_networks {
            let attached = within(
                self.request.limits.lifecycle,
                "attaching a container to a network",
                self.client().connect_network(network, &id, endpoint),
            )
            .await;
            if let Err(e) = attached {
                self.done.warnings.push(format!(
                    "{name} was created but could not be attached to the network {network}: {}",
                    redactor.clean(&e.to_string())
                ));
            }
        }
        if body.binds > 0 {
            self.done.notes.push(format!(
                "{name} mounts {} of this computer's folders, which a containers backup does \
                 not hold. They are used as they are now.",
                body.binds
            ));
        }
        if name != record.name && record.compose.is_some() {
            self.done.notes.push(format!(
                "{name} is a copy beside {}: it is not part of the Compose project, so `docker \
                 compose` leaves it alone.",
                record.name
            ));
        }
        self.redactors.insert(name.to_string(), redactor);
        Ok(())
    }

    /// Start one. Failing to start is not failing to restore: the container
    /// is there, and the reason is reported.
    async fn start(&mut self, name: &str) {
        let Some(id) = self.created.get(name).cloned() else { return };
        let started =
            within(self.request.limits.lifecycle, "starting a container", self.client().start(&id))
                .await;
        match started {
            Ok(_) => {
                self.done.started.push(name.to_string());
                self.notify(RestoreNotice::Started { name: name.to_string(), id });
            }
            Err(e) => {
                let said = e.to_string();
                let reason = self.redactors.get(name).map(|r| r.clean(&said)).unwrap_or(said);
                self.done.not_started.push(NotStarted { name: name.to_string(), reason });
            }
        }
    }

    // --- endings ------------------------------------------------------------------

    /// It worked: nothing of this run's is a leftover any more.
    fn settle(&mut self) {
        for (kind, row) in &self.made {
            self.forget_made(*kind, &row.name);
        }
        for (kind, name) in &self.markers {
            self.forget_made(*kind, name);
        }
    }

    /// It did not work. Start again what was stopped and is still there;
    /// then either take away what was made, or — once something that
    /// existed has been removed — keep it and say so.
    async fn give_up(&mut self) -> Left {
        let limits = self.request.limits.clone();
        for (id, name) in std::mem::take(&mut self.stopped).into_iter().rev() {
            match within(limits.lifecycle, "starting a container", self.client().start(&id)).await {
                Ok(_) | Err(EngineError::NotFound { .. }) => {
                    if let Err(e) = self.request.journal.clear(self.url(), &id) {
                        tracing::warn!(error = %e, "could not clear a journal entry");
                    }
                    self.notify(RestoreNotice::Started { name, id });
                }
                // Left in the journal: the next start tries again.
                Err(e) => tracing::warn!(error = %e, container = %name, "could not start again"),
            }
        }
        let mut left = Left {
            removed: self.done.removed.clone(),
            safety_copies: self.done.safety_copies.clone(),
            ..Left::default()
        };
        if self.destroyed {
            // Kept, and said: `left` goes back in the error. The journal is
            // for runs that could not say anything.
            left.made = self.made.iter().map(|(_, row)| row.clone()).collect();
            self.settle();
            return left;
        }
        for (kind, name) in std::mem::take(&mut self.markers) {
            self.forget_made(kind, &name);
        }
        let run = self.request.run_id.clone();
        for (kind, row) in std::mem::take(&mut self.made).into_iter().rev() {
            let target = row.id.clone().unwrap_or_else(|| row.name.clone());
            let removed = match kind {
                MadeKind::Container => {
                    within(
                        limits.lifecycle,
                        "removing a container",
                        self.client().remove_labelled_container(&target, LABEL_RESTORE, &run),
                    )
                    .await
                }
                MadeKind::Volume => {
                    within(
                        limits.lifecycle,
                        "removing a volume",
                        self.client().remove_labelled_volume(&row.name, LABEL_RESTORE, &run),
                    )
                    .await
                }
                MadeKind::Network => {
                    within(
                        limits.lifecycle,
                        "removing a network",
                        self.client().remove_labelled_network(&target, LABEL_RESTORE, &run),
                    )
                    .await
                }
                MadeKind::Distro => Ok(()),
            };
            match removed {
                // Gone, or not this run's after all: either way there is
                // nothing of this run's left under that name.
                Ok(()) | Err(EngineError::NotFound { .. }) | Err(EngineError::Declined(_)) => {
                    self.forget_made(kind, &row.name);
                }
                Err(e) => {
                    tracing::warn!(error = %e, name = %row.name, "could not undo part of a restore");
                    left.made.insert(0, row);
                }
            }
        }
        left.undone = left.made.is_empty();
        left
    }
}

/// Restore containers, volumes, images and networks onto an engine.
pub async fn restore(request: RestoreRequest<'_>) -> Result<Restored, RestoreError> {
    let options = request.options;
    options.validate().map_err(RestoreError::Refused)?;
    if options.choice == RestoreChoice::Extract {
        return Err(RestoreError::Refused(
            "Extracting to a folder is not a restore onto an engine.".to_string(),
        ));
    }
    let surveyed = survey(request.engine, &request.limits).await.map_err(|e| match e {
        BackupError::Skip(m) => RestoreError::Skip(format!("{m} Nothing was restored.")),
        other => RestoreError::Failed { message: other.to_string(), left: Left::default() },
    })?;
    let plan_options = options.plan_options(request.only.clone());
    let plan = plan_restore(request.manifest, &surveyed.state, &plan_options);
    if let Some(refusal) = refusal_of(&plan, options, Some(request.consented)) {
        return Err(RestoreError::Refused(refusal));
    }
    // Everything the steps read is there before the first one runs.
    for part in needed_parts(request.manifest, &plan) {
        let mut path = request.staging.to_path_buf();
        path.extend(part.path.split('/'));
        if !path.is_file() {
            return Err(RestoreError::Failed {
                message: format!(
                    "Nothing was changed. The backup's {} was not fetched, so the restore did \
                     not begin.",
                    part.path
                ),
                left: Left::default(),
            });
        }
    }
    // Every description a container is made from: the one the backup's index
    // says it is, asking for nothing the plan did not say.
    let creates: Vec<(&str, &str)> = plan
        .steps
        .iter()
        .filter_map(|s| match s {
            RestoreStep::CreateContainer { identity, name, .. } => {
                Some((identity.as_str(), name.as_str()))
            }
            _ => None,
        })
        .collect();
    let descriptions = if creates.is_empty() {
        Descriptions::default()
    } else {
        let folder = request.staging.to_path_buf();
        let manifest = request.manifest.clone();
        let identities: Vec<String> = creates.iter().map(|(i, _)| (*i).to_string()).collect();
        tokio::task::spawn_blocking(move || {
            Descriptions::read(&folder, &manifest, Some(&identities))
        })
        .await
        .map_err(|e| RestoreError::Failed {
            message: format!(
                "Nothing was changed. The backup's descriptions of its containers could not be \
                 read: {e}."
            ),
            left: Left::default(),
        })?
    };
    for (identity, name) in &creates {
        let described = descriptions.get(identity).map_err(|why| {
            RestoreError::Refused(format!("Nothing was changed. {name} was not created: {why}."))
        })?;
        let said = request.shown.get(*identity);
        let unsaid: Vec<String> = described
            .powers
            .iter()
            .filter(|power| !said.is_some_and(|keys| keys.contains(&power.key)))
            .map(|power| power.sentence(name))
            .collect();
        if !unsaid.is_empty() {
            return Err(RestoreError::Refused(format!(
                "Nothing was changed. The backup's description of {name} asks for what the plan \
                 for this restore did not say: {} Ask for the plan again and read what it says \
                 of {name}.",
                unsaid.join(" ")
            )));
        }
    }
    // Room for a copy of everything that is deleted.
    let doomed = doomed_volumes(&plan);
    if options.safety_copy && !doomed.is_empty() {
        let row = match request.safety {
            Some(place) => safety_room(&surveyed.state, &doomed, place),
            None => no_safety_place(&doomed),
        };
        if row.level == "blocked" {
            return Err(RestoreError::Refused(format!("Nothing was changed. {}", row.text)));
        }
    }
    if request.cancel.is_cancelled() {
        return Err(RestoreError::Cancelled(Left { undone: true, ..Left::default() }));
    }

    let mut run = Run {
        request: &request,
        state: &surveyed.state,
        done: Restored::default(),
        made: Vec::new(),
        stopped: Vec::new(),
        loaded: BTreeMap::new(),
        pulled: BTreeSet::new(),
        renames: BTreeMap::new(),
        created: BTreeMap::new(),
        redactors: BTreeMap::new(),
        helper_image: None,
        destroyed: false,
        replacing: plan.destructive,
        markers: Vec::new(),
        descriptions,
        kept: false,
    };
    match run.execute(&plan).await {
        Ok(()) => {
            run.settle();
            Ok(run.done)
        }
        Err(stop) => {
            let left = run.give_up().await;
            Err(match stop {
                Stop::Cancelled => RestoreError::Cancelled(left),
                Stop::Failed(message) => RestoreError::Failed { message, left },
            })
        }
    }
}

// ---------------------------------------------------------------------------
// To a folder
// ---------------------------------------------------------------------------

/// What "extract to a folder" wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedReply {
    pub folder: String,
    /// One row per volume: its name, and what was and was not written.
    pub volumes: Vec<ExtractedVolume>,
    /// The small files written beside them: descriptions, networks, compose
    /// files. Paths inside the folder.
    pub files: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedVolume {
    pub name: String,
    /// Inside the folder.
    pub path: String,
    pub files: u64,
    pub bytes: u64,
    /// Links, devices and pipes in the backup, which are not written.
    pub skipped: u64,
    /// Names this computer's file system cannot hold.
    pub unusable_names: u64,
}

fn copy_tree(
    from: &Path,
    to: &Path,
    written: &mut Vec<String>,
    root: &Path,
) -> std::io::Result<()> {
    // `symlink_metadata`: a link in the staging folder is not followed. The
    // staging folder is this application's own, and there should be none.
    let meta = std::fs::symlink_metadata(from)?;
    if meta.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()), written, root)?;
        }
    } else if meta.is_file() {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut source = std::fs::File::open(from)?;
        let mut target = std::fs::OpenOptions::new().write(true).create_new(true).open(to)?;
        std::io::copy(&mut source, &mut target)?;
        if let Ok(relative) = to.strip_prefix(root) {
            written.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

/// Write the fetched parts of a backup into a folder of this computer.
///
/// Needs no engine. The descriptions, networks and compose files are copied
/// as they are; each volume's archive is unpacked by `tarsafe::extract`
/// into `volumes/<name>/`, which makes ordinary files and folders and
/// nothing else. `target` must be new or empty: nothing that is there is
/// written over.
///
/// The descriptions hold each container's environment. They are written to
/// the folder that was asked for, and their contents are not in what this
/// returns.
pub fn extract_to_folder(
    manifest: &Manifest,
    staging: &Path,
    target: &Path,
    only: Option<&[String]>,
    cancel: &CancelToken,
) -> Result<ExtractedReply, String> {
    match std::fs::read_dir(target) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                return Err(format!(
                    "Nothing was written. The folder {} is not empty. Choose a new or an empty \
                     folder: nothing that is already there is ever written over.",
                    target.display()
                ));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(target)
                .map_err(|e| format!("The folder {} could not be made: {e}", target.display()))?;
        }
        Err(e) => return Err(format!("The folder {} could not be read: {e}", target.display())),
    }
    let mut reply =
        ExtractedReply { folder: target.display().to_string(), ..ExtractedReply::default() };
    let staged = |relative: &str| {
        let mut path = staging.to_path_buf();
        path.extend(relative.split('/'));
        path
    };
    let placed = |relative: &str| {
        let mut path = target.to_path_buf();
        path.extend(relative.split('/'));
        path
    };
    for part in extract_parts(manifest, only) {
        if cancel.is_cancelled() {
            return Err(format!(
                "Extracting was stopped. What had been written so far is in {}.",
                target.display()
            ));
        }
        let from = staged(&part.path);
        if !from.exists() {
            reply.warnings.push(format!("The backup's {} could not be fetched.", part.path));
            continue;
        }
        let volume = manifest.volumes.iter().find(|v| manifest::paths::volume(&v.key) == part.path);
        match volume {
            Some(volume) => {
                let relative = format!("volumes/{}", volume.key);
                match tarsafe::extract(&from, &placed(&relative)) {
                    Ok(done) => {
                        let s = &done.skipped;
                        reply.volumes.push(ExtractedVolume {
                            name: volume.name.clone(),
                            path: relative,
                            files: done.written.files,
                            bytes: done.written.bytes,
                            skipped: s.symlinks + s.hard_links + s.devices + s.other,
                            unusable_names: done.unusable_names,
                        });
                    }
                    Err(refusal) => reply
                        .warnings
                        .push(format!("The volume {} was not unpacked: {refusal}.", volume.name)),
                }
            }
            None => {
                copy_tree(&from, &placed(&part.path), &mut reply.files, target)
                    .map_err(|e| format!("The backup's {} could not be written: {e}", part.path))?;
            }
        }
    }
    reply.files.sort();
    for volume in &reply.volumes {
        if volume.skipped > 0 {
            reply.warnings.push(format!(
                "{} links, devices or pipes in the volume {} were not written: a folder on this \
                 computer holds files and folders only.",
                volume.skipped, volume.name
            ));
        }
        if volume.unusable_names > 0 {
            reply.warnings.push(format!(
                "{} entries of the volume {} have names this computer's file system cannot \
                 hold, or the same name as another. They were not written.",
                volume.unusable_names, volume.name
            ));
        }
    }
    Ok(reply)
}

// ---------------------------------------------------------------------------
// What a restore that never finished left
// ---------------------------------------------------------------------------

/// One thing a restore made, read back from the journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftThing {
    pub kind: MadeKind,
    pub name: String,
    pub id: Option<String>,
    /// The engine's address, or [`super::journal::WSL_ENDPOINT`].
    pub endpoint: String,
    pub run_id: String,
    pub job_name: Option<String>,
    /// For a distribution: the folder its disk was being put in.
    pub folder: Option<String>,
    /// Whether the restore that wrote this was replacing something: this
    /// took, or was to take, the place of something the restore removed.
    pub replacing: bool,
    /// For a distribution being replaced: where the old one was exported.
    pub safety: Option<String>,
}

impl LeftThing {
    fn of(entry: &Entry) -> Option<LeftThing> {
        let text = |key: &str| entry.extra.get(key).and_then(Value::as_str).map(str::to_string);
        Some(LeftThing {
            kind: entry.made_kind()?,
            name: entry.name.clone(),
            id: entry.made_id().map(str::to_string),
            endpoint: entry.endpoint.clone(),
            run_id: entry.run_id.clone(),
            job_name: text("job"),
            folder: text("folder"),
            replacing: entry.extra.get("replacing").and_then(Value::as_bool).unwrap_or(false),
            safety: text("safety"),
        })
    }

    pub fn row(&self) -> ThingRow {
        ThingRow {
            kind: self.kind.as_str().to_string(),
            name: self.name.clone(),
            id: self.id.clone(),
            from: None,
        }
    }
}

/// What restores that are not running now recorded making and never
/// settled. Reads the journal; touches nothing.
pub fn left_things(
    journal: &Journal,
    is_live: &(dyn Fn(&str) -> bool + Sync),
) -> crate::error::Result<Vec<LeftThing>> {
    Ok(journal
        .recover()?
        .made
        .iter()
        .filter(|entry| !is_live(&entry.run_id))
        .filter_map(LeftThing::of)
        .collect())
}

/// Whether something a restore recorded is on its engine now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Presence {
    /// There, and carrying the label of the run the journal names.
    Ours,
    /// Something of that name is there, without that label: somebody
    /// else's, or what the restore was about to replace.
    NotOurs,
    /// Nothing of that name is there.
    Gone,
    /// The engine could not be asked.
    Unknown(String),
}

/// Look at what restores that never finished recorded. Reads the journal
/// and the engines; changes neither.
pub async fn look_at_left(
    journal: &Journal,
    engines: &dyn Engines,
    limits: &Limits,
    is_live: &(dyn Fn(&str) -> bool + Sync),
) -> crate::error::Result<Vec<(LeftThing, Presence)>> {
    let mut out = Vec::new();
    for thing in left_things(journal, is_live)? {
        if thing.kind == MadeKind::Distro {
            continue;
        }
        let Some(client) = engines.client(&thing.endpoint).await else {
            out.push((thing, Presence::Unknown("its engine is not running".to_string())));
            continue;
        };
        let target = thing.id.clone().unwrap_or_else(|| thing.name.clone());
        let label: Result<Option<String>, EngineError> = match thing.kind {
            MadeKind::Container => {
                within(limits.listing, "reading a container", client.inspect_container(&target))
                    .await
                    .map(|found| found.details.config.labels.get(LABEL_RESTORE).cloned())
            }
            MadeKind::Volume => {
                within(limits.listing, "reading a volume", client.inspect_volume(&thing.name))
                    .await
                    .map(|found| found.labels.get(LABEL_RESTORE).cloned())
            }
            MadeKind::Network => {
                within(limits.listing, "reading a network", client.inspect_network(&target))
                    .await
                    .map(|found| {
                        found
                            .pointer("/Labels")
                            .and_then(|labels| labels.get(LABEL_RESTORE))
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
            }
            MadeKind::Distro => continue,
        };
        let presence = match label {
            Ok(Some(run)) if run == thing.run_id => Presence::Ours,
            Ok(_) => Presence::NotOurs,
            Err(EngineError::NotFound { .. }) => Presence::Gone,
            Err(e) => Presence::Unknown(e.to_string()),
        };
        out.push((thing, presence));
    }
    Ok(out)
}

/// What [`remove_left`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cleanup {
    /// Removed from the engine, after it confirmed the label.
    pub removed: Vec<LeftThing>,
    /// Not there any more. Forgotten.
    pub gone: Vec<LeftThing>,
    /// There, and not removed, with the reason. Forgotten: it is either not
    /// this application's, or not this application's to delete.
    pub left_alone: Vec<(LeftThing, String)>,
    /// Could not be dealt with now. Still in the journal.
    pub failed: Vec<(LeftThing, String)>,
}

/// Remove what restores that never finished left on their engines.
///
/// Only what the journal names, and of that only what the engine confirms
/// carries `com.superbackup.restore=<the run the journal names>` — read
/// from the engine immediately before each removal. Containers first, then
/// volumes, then networks, because an engine will not remove a volume or a
/// network a container still refers to.
///
/// What a replace recorded is never removed: it is forgotten, and said.
///
/// A WSL distribution is never unregistered here: see
/// [`super::wsl_restore::settle_left`].
pub async fn remove_left(
    journal: &Journal,
    engines: &dyn Engines,
    limits: &Limits,
    is_live: &(dyn Fn(&str) -> bool + Sync),
) -> crate::error::Result<Cleanup> {
    let mut things: Vec<LeftThing> =
        left_things(journal, is_live)?.into_iter().filter(|t| t.kind != MadeKind::Distro).collect();
    things.sort_by_key(|t| t.kind);
    let mut report = Cleanup::default();
    for thing in things {
        let key = made_key(thing.kind, &thing.name);
        let Some(client) = engines.client(&thing.endpoint).await else {
            report.failed.push((
                thing,
                "its engine is not running, or is not one this computer has any more".to_string(),
            ));
            continue;
        };
        if thing.replacing {
            // It stands where something this restore removed used to. Taking
            // it away as well would leave nothing under that name.
            journal.clear(&thing.endpoint, &key)?;
            let why = format!(
                "the restore that made the {} {} was replacing one of that name, which it had \
                 removed; run that restore again, or remove it yourself",
                thing.kind.as_str(),
                thing.name
            );
            report.left_alone.push((thing, why));
            continue;
        }
        let target = thing.id.clone().unwrap_or_else(|| thing.name.clone());
        let run = thing.run_id.as_str();
        let removed = match thing.kind {
            MadeKind::Container => {
                within(
                    limits.lifecycle,
                    "removing a container",
                    client.remove_labelled_container(&target, LABEL_RESTORE, run),
                )
                .await
            }
            MadeKind::Volume => {
                within(
                    limits.lifecycle,
                    "removing a volume",
                    client.remove_labelled_volume(&thing.name, LABEL_RESTORE, run),
                )
                .await
            }
            MadeKind::Network => {
                within(
                    limits.lifecycle,
                    "removing a network",
                    client.remove_labelled_network(&target, LABEL_RESTORE, run),
                )
                .await
            }
            MadeKind::Distro => continue,
        };
        match removed {
            Ok(()) => {
                journal.clear(&thing.endpoint, &key)?;
                report.removed.push(thing);
            }
            Err(EngineError::NotFound { .. }) => {
                journal.clear(&thing.endpoint, &key)?;
                report.gone.push(thing);
            }
            Err(EngineError::Declined(_)) => {
                journal.clear(&thing.endpoint, &key)?;
                let why = format!(
                    "the {} called {} on the engine does not carry this restore's label, so it \
                     is somebody else's",
                    thing.kind.as_str(),
                    thing.name
                );
                report.left_alone.push((thing, why));
            }
            Err(e) => report.failed.push((thing, e.to_string())),
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_remove_nothing_and_say_so() {
        let options = ContainerRestoreOptions::default();
        assert_eq!(options.choice, RestoreChoice::AsNew);
        assert!(!options.replaces_existing());
        assert!(!options.start && !options.pull && !options.replace_volumes);
        options.validate().expect("the defaults are valid");
        // And an empty request is the defaults.
        let parsed: ContainerRestoreOptions = serde_json::from_str("{}").expect("parses");
        assert_eq!(parsed, options);
        let plan = options.plan_options(None);
        assert!(matches!(plan.mode, RestoreMode::AsNew { .. }));
    }

    #[test]
    fn only_two_choices_remove_anything_and_each_is_spelled_out() {
        let with = |choice, replace_volumes| ContainerRestoreOptions {
            choice,
            replace_volumes,
            ..ContainerRestoreOptions::default()
        };
        assert!(with(RestoreChoice::Replace, false).replaces_existing());
        assert!(with(RestoreChoice::VolumesOnly, true).replaces_existing());
        for (choice, flag) in [
            (RestoreChoice::AsNew, false),
            (RestoreChoice::VolumesOnly, false),
            (RestoreChoice::ImagesOnly, false),
            (RestoreChoice::Extract, false),
        ] {
            let options = with(choice, flag);
            assert!(!options.replaces_existing(), "{choice:?}");
            assert!(
                matches!(options.plan_options(None).mode, RestoreMode::AsNew { .. }),
                "{choice:?} plans as new"
            );
        }
        // `replace_volumes` on anything but volumes-only is a mistake, not
        // a quiet way to replace.
        assert!(with(RestoreChoice::AsNew, true).validate().is_err());
        assert!(with(RestoreChoice::ImagesOnly, true).validate().is_err());
    }

    #[test]
    fn options_that_make_no_sense_are_refused_in_a_sentence() {
        let base = ContainerRestoreOptions::default;
        for bad in ["", "has space", "a/b", "semi;colon", &"x".repeat(33)] {
            let options = ContainerRestoreOptions { container_suffix: bad.into(), ..base() };
            assert!(options.validate().is_err(), "{bad:?}");
            let options = ContainerRestoreOptions { volume_suffix: bad.into(), ..base() };
            assert!(options.validate().is_err(), "{bad:?}");
        }
        let options = ContainerRestoreOptions { ports: BTreeMap::from([(80, 0)]), ..base() };
        assert!(options.validate().is_err());
        let extract = ContainerRestoreOptions { choice: RestoreChoice::Extract, ..base() };
        assert!(extract.validate().is_err(), "no folder");
        let relative = ContainerRestoreOptions {
            choice: RestoreChoice::Extract,
            target: Some(PathBuf::from("out")),
            ..base()
        };
        assert!(relative.validate().is_err(), "not in full");
        let stray =
            ContainerRestoreOptions { target: Some(std::env::temp_dir().join("x")), ..base() };
        assert!(stray.validate().is_err(), "a folder without extract");
    }

    #[test]
    fn what_was_left_is_said_in_one_sentence_that_names_no_value() {
        let row = |kind: &str, name: &str| ThingRow {
            kind: kind.into(),
            name: name.into(),
            id: None,
            from: None,
        };
        let undone = Left { undone: true, ..Left::default() };
        assert!(left_sentence(&undone).contains("the engine is as it was"));
        let left = Left { made: vec![row("volume", "db-restored")], ..Left::default() };
        let text = left_sentence(&left);
        assert!(text.contains("the volume db-restored") && text.contains("doctor --fix"), "{text}");
        let replaced = Left {
            made: vec![row("volume", "db")],
            removed: vec![row("container", "db-1")],
            undone: false,
            safety_copies: Vec::new(),
        };
        let text = left_sentence(&replaced);
        assert!(text.contains("already removed the container db-1"), "{text}");
        assert!(text.contains("Run the same restore again"), "{text}");
        assert!(!text.contains("copy"), "{text}");

        // Once a copy of a volume has been written, every ending says where.
        let copy = |volume: &str| KeptCopy {
            volume: volume.into(),
            file: format!("/data/volumes-replaced/{volume}-before-restore-20261201-020007.tar"),
            bytes: Some(1),
        };
        let kept = Left { safety_copies: vec![copy("db")], ..replaced.clone() };
        let text = left_sentence(&kept);
        assert!(
            text.ends_with(
                "A copy of the volume db is at \
                 /data/volumes-replaced/db-before-restore-20261201-020007.tar, as it was before \
                 this restore: it is not encrypted, and superbackup does not delete it."
            ),
            "{text}"
        );
        let both = safety_sentence(&[copy("db"), copy("files")]);
        assert!(both.contains("the volume db is at") && both.contains("; the volume files is at"));
        assert!(both.ends_with("superbackup does not delete them."), "{both}");
    }

    /// A request written before there was a safety copy keeps one: the
    /// option is on unless it is turned off.
    #[test]
    fn a_request_that_does_not_mention_the_safety_copy_keeps_one() {
        let old: ContainerRestoreOptions =
            serde_json::from_str(r#"{"choice":"replace","start":true}"#).expect("an old request");
        assert!(old.safety_copy);
        let off: ContainerRestoreOptions =
            serde_json::from_str(r#"{"choice":"replace","safety_copy":false}"#).expect("off");
        assert!(!off.safety_copy);
        assert!(ContainerRestoreOptions::default().safety_copy);
        // A file is only ever named for a name an engine gives a volume.
        let place = SafetyPlace { dir: PathBuf::from("kept"), stamp: "s".into(), free: None };
        assert_eq!(
            place.file("shop_db"),
            Some(Path::new("kept").join("shop_db-before-restore-s.tar"))
        );
        for bad in ["", "../up", "a/b", "a:b", ".hidden"] {
            assert_eq!(place.file(bad), None, "{bad:?}");
        }
    }
}
