//! Putting a WSL distribution back from its backup.
//!
//! A WSL backup is one tar, made by `wsl --export`. Restoring it is `wsl
//! --import <name> <folder> <tar>`, which registers a new distribution and
//! writes its disk into the folder. This file decides the name and the
//! folder, checks both, and asks the [`Host`] to run it.
//!
//! # What is never done
//!
//! * **An existing distribution is never replaced unless the request chose
//!   `replace` and named it.** The default is a new name, and a name that is
//!   taken is a refusal, not a rename and not a replacement. WSL itself
//!   refuses an import onto a registered name; this checks first anyway.
//! * **A container engine's own distribution is never created or replaced**
//!   (`docker-desktop`, `kiri`, `rancher-desktop`, `podman-machine-…`, and
//!   whatever distribution an engine was found living in). The same refusal
//!   a backup gives, and [`super::host::is_unregister`] gives it again
//!   underneath.
//! * **A name that could be read as an option never reaches a command
//!   line.** [`DistroName::parse`] turns it away before a command is built.
//! * **Nothing is unregistered to tidy up.** A restore that fails or is
//!   stopped part-way says what it left and how to remove it; it does not
//!   run `--unregister` on its own judgement, even on what it just made.
//!
//! # Replacing
//!
//! `wsl --unregister` deletes a distribution's disk and cannot be undone,
//! so a replace first exports the existing distribution to a file of its
//! own (unless the request said not to), and only then unregisters it and
//! imports the backup under its name. If the import then fails, the old
//! distribution is gone and the safety copy is what is left of it; the
//! error says where it is.
//!
//! # The archive
//!
//! It is handed to `wsl.exe` unopened. WSL unpacks it inside the new
//! distribution's own virtual disk, not onto this computer's file system,
//! so a name in it cannot reach a Windows folder. It is not scanned here: a
//! real export has never been read by this code, and refusing a restore
//! because of a tar feature `tarsafe` does not know would be the worse
//! mistake.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::backup::human;
use super::host::{Account, Host};
use super::journal::{made_key, Entry, Journal, MadeKind, WSL_ENDPOINT};
use super::manifest::{self, DistroRecord, WslManifest};
use super::restore::{
    left_things, Left, PlanCheck, PlanChoice, ReplaceRow, RestoreError, RestoreNotice,
    RestoreNotify, RestorePhase, RestoreStepRow, ThingRow, DEFAULT_SUFFIX,
};
use super::wsl::{
    self, Capabilities, Distro, DistroName, DistroRole, DistroState, ExportFormat, Stream,
    WslVersion,
};
use crate::engine::CancelToken;

/// The file `wsl --import` writes a distribution's disk to.
const DISK_FILE: &str = "ext4.vhdx";

/// Which of the three things a WSL restore can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WslRestoreChoice {
    /// A new distribution under a name nothing has. Touches nothing that
    /// exists.
    #[default]
    AsNew,
    /// **Unregisters** the existing distribution of that name — which
    /// deletes its disk — and imports the backup in its place.
    Replace,
    /// Write the export file to a path. Needs no WSL.
    SaveExport,
}

impl WslRestoreChoice {
    pub fn as_str(self) -> &'static str {
        match self {
            WslRestoreChoice::AsNew => "as_new",
            WslRestoreChoice::Replace => "replace",
            WslRestoreChoice::SaveExport => "save_export",
        }
    }
}

fn yes() -> bool {
    true
}

/// How a WSL restore was asked for. The defaults replace nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WslRestoreOptions {
    #[serde(default)]
    pub choice: WslRestoreChoice,
    /// The name to register. Default: the backed-up name with `-restored`
    /// for a new distribution; the backed-up name for a replace.
    #[serde(default)]
    pub name: Option<String>,
    /// The folder for its disk. Default: a folder of its own under
    /// superbackup's data folder; for a replace, where the old one was.
    #[serde(default)]
    pub location: Option<PathBuf>,
    /// Make it open as the user it opened as when it was backed up. An
    /// import on its own always opens as root.
    #[serde(default = "yes")]
    pub default_user: bool,
    /// Start it once when it is imported, to see that it boots.
    #[serde(default)]
    pub start: bool,
    /// For a replace: export the existing distribution to a file first.
    #[serde(default = "yes")]
    pub safety_copy: bool,
    /// For `save_export`: the file to write.
    #[serde(default)]
    pub target: Option<PathBuf>,
}

impl Default for WslRestoreOptions {
    fn default() -> Self {
        WslRestoreOptions {
            choice: WslRestoreChoice::AsNew,
            name: None,
            location: None,
            default_user: true,
            start: false,
            safety_copy: true,
            target: None,
        }
    }
}

/// What a WSL restore would do, from the snapshot's manifest, `wsl --list`,
/// `wsl --version` and the registry. Nothing has been changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WslRestorePlanReply {
    pub choice: WslRestoreChoice,
    pub snapshot: String,
    pub taken_at: String,
    /// The distribution's name in the backup.
    pub distro: String,
    /// The name it would be registered under.
    pub name: String,
    /// The folder its disk would be written to; the file, for `save_export`.
    pub location: String,
    /// WSL's version when the backup was made, and now.
    #[serde(default)]
    pub wsl_then: Option<String>,
    #[serde(default)]
    pub wsl_now: Option<String>,
    /// Bytes of the export file.
    #[serde(default)]
    pub archive_bytes: Option<u64>,
    /// Bytes its disk had when it was backed up.
    #[serde(default)]
    pub disk_bytes: Option<u64>,
    /// Local disk the staging folder would need, with headroom.
    #[serde(default)]
    pub staging_bytes: Option<u64>,
    #[serde(default)]
    pub staging_free_bytes: Option<u64>,
    pub staging_dir: String,
    /// What the folder for the disk would need, and what is free there.
    #[serde(default)]
    pub location_bytes: Option<u64>,
    #[serde(default)]
    pub location_free_bytes: Option<u64>,
    /// The user it would open as afterwards. `None`: root.
    #[serde(default)]
    pub opens_as: Option<String>,
    pub steps: Vec<RestoreStepRow>,
    pub checks: Vec<PlanCheck>,
    /// The distribution that would be unregistered. Empty unless the
    /// request chose to replace. The restore request must repeat the `key`.
    #[serde(default)]
    pub replaces: Vec<ReplaceRow>,
    /// Where the existing distribution would be exported to first.
    #[serde(default)]
    pub safety_copy: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub notes: Vec<String>,
    /// Why a restore asked for now would stop before touching anything.
    #[serde(default)]
    pub refusal: Option<String>,
}

/// What a WSL restore that finished did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WslRestored {
    /// The distribution's name in the backup.
    pub distro: String,
    /// The name it is registered under now; empty for `save_export`.
    pub name: String,
    pub location: String,
    /// The distribution of that name that was unregistered first.
    #[serde(default)]
    pub replaced: bool,
    #[serde(default)]
    pub safety_copy: Option<String>,
    /// The user it now opens as, when that was set.
    #[serde(default)]
    pub opens_as: Option<String>,
    #[serde(default)]
    pub started: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub notes: Vec<String>,
}

/// Where a WSL restore is, as far as the daemon knows and this cannot.
pub struct WslRestoreContext<'a> {
    pub snapshot: &'a str,
    /// Distributions a container engine was found living in.
    pub engine_hosts: &'a [String],
    /// Where a new distribution's folder is made when none is named.
    pub default_root: &'a Path,
    /// Where a replaced distribution is exported to first.
    pub safety_dir: &'a Path,
    pub staging_dir: &'a Path,
    /// Free bytes at a path; `None` when the platform would not say.
    pub free_at: &'a (dyn Fn(&Path) -> Option<u64> + Sync),
}

impl std::fmt::Debug for WslRestoreContext<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WslRestoreContext")
            .field("snapshot", &self.snapshot)
            .finish_non_exhaustive()
    }
}

/// Everything a plan decided that the restore then acts on.
#[derive(Debug, Clone)]
struct Resolved {
    name: DistroName,
    location: PathBuf,
    /// The registered distribution of that name, when there is one.
    existing: Option<Distro>,
    version: Option<WslVersion>,
    user: Option<String>,
    safety: Option<PathBuf>,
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

fn step(kind: &str, target: &str, text: String) -> RestoreStepRow {
    RestoreStepRow { kind: kind.to_string(), target: target.to_string(), text }
}

/// The refusal for a name a container engine keeps for itself.
pub fn engine_refusal(name: &str, product: &str) -> String {
    format!(
        "{name:?} belongs to {product}: it is where the container engine itself lives. \
         superbackup does not create or replace it. To put the engine right, reset or reinstall \
         {product}; to put containers back, restore a containers backup."
    )
}

/// Pick the distribution a request is about.
fn record_of<'m>(
    manifest: &'m WslManifest,
    wanted: Option<&str>,
) -> Result<&'m DistroRecord, String> {
    match wanted {
        Some(wanted) => {
            manifest.distros.iter().find(|d| d.name.eq_ignore_ascii_case(wanted)).ok_or_else(|| {
                let shown: String = wanted.chars().filter(|c| !c.is_control()).take(120).collect();
                format!(
                    "This backup holds no distribution called {shown:?}. It holds: {}.",
                    manifest.distros.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ")
                )
            })
        }
        None => match manifest.distros.as_slice() {
            [one] => Ok(one),
            [] => Err("This backup holds no distribution.".to_string()),
            many => Err(format!(
                "This backup holds {} distributions; say which: {}.",
                many.len(),
                many.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ")
            )),
        },
    }
}

fn same_folder(a: &Path, b: &str) -> bool {
    let clean = |text: &str| {
        text.trim()
            .trim_start_matches(r"\\?\")
            .trim_end_matches(['\\', '/'])
            .replace('/', "\\")
            .to_ascii_lowercase()
    };
    clean(&a.display().to_string()) == clean(b)
}

/// Whether a folder is absent or has nothing in it.
fn is_free_folder(path: &Path) -> std::io::Result<bool> {
    match std::fs::read_dir(path) {
        Ok(mut entries) => Ok(entries.next().is_none()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

/// Look, decide, and say. Reads; changes nothing.
async fn look(
    host: &dyn Host,
    manifest: &WslManifest,
    distro: Option<&str>,
    options: &WslRestoreOptions,
    ctx: &WslRestoreContext<'_>,
) -> (WslRestorePlanReply, Option<Resolved>) {
    let mut reply = WslRestorePlanReply {
        choice: options.choice,
        snapshot: ctx.snapshot.to_string(),
        taken_at: manifest.created_at.clone(),
        staging_dir: ctx.staging_dir.display().to_string(),
        wsl_then: Some(manifest.wsl_version.clone()).filter(|v| !v.is_empty()),
        ..WslRestorePlanReply::default()
    };
    macro_rules! refuse {
        ($($arg:tt)*) => {{
            reply.refusal = Some(format!("Nothing was changed. {}", format!($($arg)*)));
            return (reply, None);
        }};
    }
    let record = match record_of(manifest, distro) {
        Ok(record) => record.clone(),
        Err(why) => refuse!("{why}"),
    };
    reply.distro = record.name.clone();
    reply.archive_bytes = record.size;
    reply.disk_bytes = record.disk_size;
    let staging_bytes = record.size.map(|size| size + size / 100 + 64 * 1024 * 1024);
    reply.staging_bytes = staging_bytes;
    reply.staging_free_bytes = (ctx.free_at)(ctx.staging_dir);
    let fetch = step(
        "stage",
        &record.name,
        match record.size {
            Some(size) => {
                format!("Fetch the export file ({}) into {}", human(size), reply.staging_dir)
            }
            None => format!("Fetch the export file into {}", reply.staging_dir),
        },
    );
    let room_to_fetch =
        |reply: &mut WslRestorePlanReply| match (staging_bytes, reply.staging_free_bytes) {
            (Some(need), Some(free)) if free < need => reply.checks.push(check(
                "space",
                "blocked",
                &reply.staging_dir.clone(),
                format!(
                    "Fetching the export file needs about {} free in {} and {} is available.",
                    human(need),
                    reply.staging_dir,
                    human(free)
                ),
            )),
            (Some(need), Some(free)) => reply.checks.push(check(
                "space",
                "ok",
                &reply.staging_dir.clone(),
                format!(
                    "{} is needed in {} to fetch the export file; {} is free.",
                    human(need),
                    reply.staging_dir,
                    human(free)
                ),
            )),
            _ => reply.checks.push(check(
                "space",
                "info",
                &reply.staging_dir.clone(),
                "How much room fetching the export file needs, or how much is free, is not \
                 known."
                    .to_string(),
            )),
        };

    // --- to a file: no WSL in it at all ---------------------------------------------
    if options.choice == WslRestoreChoice::SaveExport {
        let Some(target) = options.target.as_ref().filter(|t| t.is_absolute()) else {
            refuse!("Saving the export file needs the file to write, given in full.");
        };
        reply.location = target.display().to_string();
        if target.exists() {
            refuse!(
                "{} exists. Choose a name nothing has: a file that is there is never written \
                 over.",
                target.display()
            );
        }
        if !target.parent().is_some_and(Path::is_dir) {
            refuse!("The folder for {} does not exist.", target.display());
        }
        room_to_fetch(&mut reply);
        reply.steps.push(fetch);
        reply.steps.push(step(
            "save_file",
            &record.name,
            format!("Write it to {}", target.display()),
        ));
        reply.notes.push(format!(
            "The file is what `wsl --export` wrote. `wsl --import NAME FOLDER {}` makes a \
             distribution of it.",
            target.display()
        ));
        reply.refusal = first_blocked(&reply);
        return (reply, None);
    }
    if options.target.is_some() {
        refuse!("A file to write goes with saving the export file; an import has none.");
    }

    // --- the name, before anything is asked of the machine ------------------------------
    let replace = options.choice == WslRestoreChoice::Replace;
    let wanted = options.name.clone().unwrap_or_else(|| {
        if replace {
            record.name.clone()
        } else {
            format!("{}{DEFAULT_SUFFIX}", record.name)
        }
    });
    let name = match DistroName::parse(&wanted) {
        Ok(name) => name,
        Err(e) => refuse!("{e}"),
    };
    reply.name = name.to_string();
    if !host.has_wsl() {
        refuse!(
            "WSL is part of Windows; a distribution cannot be imported on this computer. The \
             export file can be saved to a folder instead."
        );
    }
    if host.account() == Account::Service {
        refuse!(
            "superbackup is running as a Windows service under the system account, which has \
             no WSL distributions of its own: one imported here would be the system account's \
             and you would not see it. Run superbackup as yourself (the tray application) to \
             restore a distribution."
        );
    }
    if let DistroRole::Engine { product } =
        wsl::classify_with_hosts(name.as_str(), ctx.engine_hosts)
    {
        refuse!("{}", engine_refusal(name.as_str(), product));
    }
    if !record.is_importable() {
        refuse!(
            "This backup of {} is not a whole distribution, so WSL cannot import it. The \
             archive can be saved to a folder instead.",
            record.name
        );
    }

    // --- what is there now -------------------------------------------------------------
    let list_command = wsl::list_verbose();
    let version_command = wsl::version();
    let (listed, versioned) =
        tokio::join!(host.run_wsl(&list_command), host.run_wsl(&version_command));
    let listed = match listed {
        Ok(listed) => listed,
        Err(e) => refuse!("WSL could not be asked for its distributions: {e}."),
    };
    let version =
        versioned.ok().and_then(|output| WslVersion::parse(&wsl::decode_output(&output.stdout)));
    reply.wsl_now = version.map(|v| v.to_string());
    let rows = wsl::parse_list_verbose(&wsl::decode_output(&listed.stdout));
    let registered = host.registered_distros();
    let all = wsl::combine(&rows, &registered, ctx.engine_hosts);
    let existing = all.iter().find(|d| d.name.eq_ignore_ascii_case(name.as_str())).cloned();
    if let Some(DistroRole::Engine { product }) = existing.as_ref().map(|d| d.role) {
        refuse!("{}", engine_refusal(name.as_str(), product));
    }

    match (&existing, replace) {
        (Some(_), false) => {
            let mut row = check(
                "name",
                "blocked",
                name.as_str(),
                format!(
                    "A distribution called {name} is already registered. It is not touched. \
                     Choose another name, or choose to replace it."
                ),
            );
            row.choices.push(PlanChoice {
                option: "name".into(),
                text: "Import it under another name".into(),
            });
            row.choices.push(PlanChoice {
                option: "choice=replace".into(),
                text: format!("Replace {name}"),
            });
            reply.checks.push(row);
        }
        (None, false) => reply.checks.push(check(
            "name",
            "ok",
            name.as_str(),
            format!("No distribution is called {name}."),
        )),
        (None, true) => reply.notes.push(format!(
            "There is no distribution called {name} now, so nothing is replaced: it is \
             imported as a new one."
        )),
        (Some(found), true) => {
            if matches!(found.state, Some(DistroState::Busy(_))) {
                refuse!(
                    "{name} is being installed, converted or exported right now. Try again \
                     when WSL has finished with it."
                );
            }
            let running = found.state.as_ref().is_none_or(|s| s.may_be_running());
            let mut row = check(
                "name",
                "destructive",
                name.as_str(),
                format!(
                    "The existing distribution {name} is unregistered, which deletes its disk \
                     and everything in it.{} There is no undo.",
                    if running { " It is running: everything running in it ends." } else { "" }
                ),
            );
            row.choices.push(PlanChoice {
                option: "choice=as_new".into(),
                text: "Import it under another name instead".into(),
            });
            reply.checks.push(row);
            reply.replaces.push(ReplaceRow {
                key: format!("distro:{name}"),
                text: format!("The distribution {name} is unregistered and its disk deleted."),
            });
        }
    }
    reply.checks.push(check(
        "original",
        "ok",
        &record.name,
        if replace && existing.is_some() {
            "No other distribution is touched.".to_string()
        } else {
            "No existing distribution is touched.".to_string()
        },
    ));

    // --- the folder --------------------------------------------------------------------
    let old_folder = existing
        .as_ref()
        .and_then(|d| d.registered.as_ref())
        .and_then(|r| r.base_path.clone())
        .filter(|p| !p.trim().is_empty());
    let location = match (&options.location, &old_folder) {
        (Some(location), _) => location.clone(),
        (None, Some(old)) if replace => PathBuf::from(old.trim().trim_start_matches(r"\\?\")),
        _ => ctx.default_root.join(name.as_str()),
    };
    reply.location = location.display().to_string();
    if !location.is_absolute() {
        refuse!("The folder for the distribution's disk must be given in full.");
    }
    let is_old_folder = old_folder.as_deref().is_some_and(|old| same_folder(&location, old));
    let others_disk = registered.iter().any(|r| {
        !r.name.eq_ignore_ascii_case(name.as_str())
            && r.base_path.as_deref().is_some_and(|base| same_folder(&location, base))
    });
    if others_disk {
        reply.checks.push(check(
            "location",
            "blocked",
            &reply.location.clone(),
            format!(
                "{} is where another distribution keeps its disk. Choose a folder of its own.",
                location.display()
            ),
        ));
    } else if replace && is_old_folder {
        reply.checks.push(check(
            "location",
            "ok",
            &reply.location.clone(),
            format!("Its disk goes where the old one was, {}.", location.display()),
        ));
    } else {
        match is_free_folder(&location) {
            Ok(true) => reply.checks.push(check(
                "location",
                "ok",
                &reply.location.clone(),
                format!("{} is new or empty.", location.display()),
            )),
            Ok(false) => reply.checks.push(check(
                "location",
                "blocked",
                &reply.location.clone(),
                format!(
                    "The folder {} exists and is not empty. Nothing in it is touched. Choose \
                     a new or an empty folder.",
                    location.display()
                ),
            )),
            Err(e) => reply.checks.push(check(
                "location",
                "blocked",
                &reply.location.clone(),
                format!("The folder {} could not be read: {e}.", location.display()),
            )),
        }
    }

    // --- room ---------------------------------------------------------------------------
    room_to_fetch(&mut reply);
    let location_need = record.size.map(|size| size + size / 10 + 256 * 1024 * 1024);
    reply.location_bytes = location_need;
    reply.location_free_bytes = (ctx.free_at)(&location);
    match (location_need, reply.location_free_bytes) {
        (Some(need), Some(free)) if free < need => reply.checks.push(check(
            "space",
            "blocked",
            &reply.location.clone(),
            format!(
                "The distribution's disk needs about {} in {} and {} is free there.",
                human(need),
                location.display(),
                human(free)
            ),
        )),
        (Some(need), Some(free)) => reply.checks.push(check(
            "space",
            "ok",
            &reply.location.clone(),
            format!(
                "Its disk needs about {} in {}; {} is free there. The staging copy is deleted \
                 afterwards.",
                human(need),
                location.display(),
                human(free)
            ),
        )),
        _ => reply.checks.push(check(
            "space",
            "info",
            &reply.location.clone(),
            "How much room its disk needs, or how much is free there, is not known.".to_string(),
        )),
    }

    // --- WSL's version, then and now -----------------------------------------------------
    let then = WslVersion::parse(&manifest.wsl_version);
    match (then, version) {
        (Some(then), Some(now)) if now < then => reply.checks.push(check(
            "version",
            "warning",
            "",
            format!(
                "This backup was made with WSL {then} and this computer has WSL {now}. An \
                 older WSL may not read everything a newer one wrote; `wsl --update` brings \
                 it up to date."
            ),
        )),
        (_, None) => reply.checks.push(check(
            "version",
            "info",
            "",
            "This is the WSL that came with Windows, which reports no version. `wsl --update` \
             installs the current one."
                .to_string(),
        )),
        _ => {}
    }
    if record.wsl_generation == 1 {
        reply
            .notes
            .push(format!("{} was a WSL 1 distribution. It is imported as WSL 2.", record.name));
    }

    // --- steps ------------------------------------------------------------------------------
    reply.steps.push(fetch);
    let mut safety = None;
    if replace && existing.is_some() {
        if options.safety_copy {
            let file = ctx.safety_dir.join(format!(
                "{}-before-restore-{}.tar",
                name,
                chrono::Utc::now().format("%Y%m%d-%H%M%S")
            ));
            reply.safety_copy = Some(file.display().to_string());
            reply.steps.push(step(
                "safety_copy",
                name.as_str(),
                format!("Export the existing {name} to {}, which stops it", file.display()),
            ));
            let size = existing
                .as_ref()
                .and_then(|d| d.registered.as_ref())
                .and_then(|r| host.disk_size(r));
            if let (Some(size), Some(free)) = (size, (ctx.free_at)(ctx.safety_dir)) {
                if free < size {
                    reply.checks.push(check(
                        "space",
                        "blocked",
                        &ctx.safety_dir.display().to_string(),
                        format!(
                            "Exporting the existing {name} first needs up to {} in {} and {} \
                             is free there.",
                            human(size),
                            ctx.safety_dir.display(),
                            human(free)
                        ),
                    ));
                }
            }
            safety = Some(file);
        } else {
            reply.warnings.push(format!(
                "The existing {name} is not exported first. Once it is unregistered, this \
                 backup is the only copy of anything."
            ));
        }
        reply.steps.push(step(
            "unregister",
            name.as_str(),
            format!("Unregister the existing {name}, which deletes its disk"),
        ));
    }
    reply.steps.push(step(
        "import",
        name.as_str(),
        format!("Import it as {name}, with its disk in {}", location.display()),
    ));
    let caps = Capabilities::for_version(version);
    let mut user = None;
    if options.default_user {
        match (&record.default_user, record.default_uid) {
            (Some(recorded), _) if recorded != "root" && wsl::valid_user(recorded) => {
                if caps.set_default_user {
                    reply.steps.push(step(
                        "set_user",
                        name.as_str(),
                        format!("Make it open as {recorded}, as before"),
                    ));
                    reply.opens_as = Some(recorded.clone());
                    user = Some(recorded.clone());
                } else {
                    reply.warnings.push(wsl_conf_note(name.as_str(), recorded));
                }
            }
            (None, Some(uid)) if uid != 0 => reply.warnings.push(format!(
                "{name} will open as root. It opened as the user with the id {uid}, whose name \
                 the backup did not record; put `[user]` and `default=NAME` in /etc/wsl.conf \
                 inside it to change that."
            )),
            _ => {}
        }
    }
    if options.start {
        reply.steps.push(step(
            "start",
            name.as_str(),
            format!("Start {name} once, to see that it boots"),
        ));
    }
    reply.steps.push(step(
        "clean_up",
        "",
        format!("Delete the staging copy in {}", reply.staging_dir),
    ));

    reply.refusal = first_blocked(&reply);
    let resolved = reply.refusal.is_none().then_some(Resolved {
        name,
        location,
        existing: existing.filter(|_| replace),
        version,
        user,
        safety,
    });
    (reply, resolved)
}

fn wsl_conf_note(name: &str, user: &str) -> String {
    format!(
        "{name} will open as root: this WSL cannot set the default user (that needs WSL 2.4.4). \
         To open it as {user}, put `[user]` and `default={user}` in /etc/wsl.conf inside it."
    )
}

fn first_blocked(reply: &WslRestorePlanReply) -> Option<String> {
    reply
        .checks
        .iter()
        .find(|c| c.level == "blocked")
        .map(|c| format!("Nothing was changed. {}", c.text))
}

/// Say what a WSL restore would do. Runs `wsl --list --verbose` and `wsl
/// --version`, reads the registry, and changes nothing.
pub async fn outline(
    host: &dyn Host,
    manifest: &WslManifest,
    distro: Option<&str>,
    options: &WslRestoreOptions,
    ctx: &WslRestoreContext<'_>,
) -> WslRestorePlanReply {
    look(host, manifest, distro, options, ctx).await.0
}

/// The one file of the snapshot a WSL restore needs, and its size.
pub fn needed_part(
    manifest: &WslManifest,
    distro: Option<&str>,
) -> Result<(String, Option<u64>), String> {
    let record = record_of(manifest, distro)?;
    Ok((manifest::paths::distro(&record.key), record.size))
}

/// Everything one WSL restore needs.
pub struct WslRestoreRequest<'a> {
    pub host: &'a dyn Host,
    pub manifest: &'a WslManifest,
    /// Which distribution of the backup; `None` when it holds one.
    pub distro: Option<&'a str>,
    /// A folder holding the export file, laid out as the snapshot is.
    pub staging: &'a Path,
    pub options: &'a WslRestoreOptions,
    /// What the request named for removal: the `key`s of the plan's
    /// `replaces`.
    pub consented: &'a [String],
    pub ctx: WslRestoreContext<'a>,
    pub journal: &'a Journal,
    pub run_id: String,
    pub journal_tags: BTreeMap<String, Value>,
    pub cancel: CancelToken,
    pub notify: RestoreNotify,
}

impl std::fmt::Debug for WslRestoreRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WslRestoreRequest")
            .field("choice", &self.options.choice)
            .field("run_id", &self.run_id)
            .finish_non_exhaustive()
    }
}

fn failed(message: String) -> RestoreError {
    RestoreError::Failed { message, left: Left::default() }
}

/// Whether WSL lists a distribution of this name now.
async fn is_listed(host: &dyn Host, name: &str) -> Result<bool, String> {
    let command = wsl::list_verbose();
    let output = host.run_wsl(&command).await.map_err(|e| e.to_string())?;
    let rows = wsl::parse_list_verbose(&wsl::decode_output(&output.stdout));
    Ok(rows.iter().any(|r| r.name.eq_ignore_ascii_case(name)))
}

/// Restore a distribution: import it, or write its export file to a path.
pub async fn restore(request: WslRestoreRequest<'_>) -> Result<WslRestored, RestoreError> {
    let options = request.options;
    let host = request.host;
    let notify = &request.notify;
    let (plan, resolved) =
        look(host, request.manifest, request.distro, options, &request.ctx).await;
    if let Some(refusal) = plan.refusal.clone() {
        return Err(RestoreError::Refused(refusal));
    }
    let record =
        record_of(request.manifest, request.distro).map_err(RestoreError::Refused)?.clone();
    let mut staged = request.staging.to_path_buf();
    staged.extend(manifest::paths::distro(&record.key).split('/'));
    if !staged.is_file() {
        return Err(failed(
            "Nothing was changed. The backup's export file was not fetched, so the restore did \
             not begin."
                .to_string(),
        ));
    }
    let mut done = WslRestored {
        distro: record.name.clone(),
        location: plan.location.clone(),
        warnings: plan.warnings.clone(),
        notes: plan.notes.clone(),
        ..WslRestored::default()
    };

    // --- to a file ---------------------------------------------------------------------
    if options.choice == WslRestoreChoice::SaveExport {
        let target = options.target.clone().unwrap_or_default();
        notify(RestoreNotice::Phase {
            phase: RestorePhase::Import,
            detail: format!("Writing the export file to {}", target.display()),
        });
        let from = staged.clone();
        let to = target.clone();
        let written = tokio::task::spawn_blocking(move || {
            // `create_new`: never onto a file that appeared in the meantime.
            let mut source = std::fs::File::open(&from)?;
            let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&to)?;
            std::io::copy(&mut source, &mut out).map(|_| ())
        })
        .await
        .map_err(|e| failed(format!("The export file could not be written: {e}.")))?;
        written.map_err(|e| {
            failed(format!("The export file could not be written to {}: {e}.", target.display()))
        })?;
        return Ok(done);
    }

    let Some(resolved) = resolved else {
        return Err(RestoreError::Refused("Nothing was changed.".to_string()));
    };
    let name = resolved.name.clone();
    done.name = name.to_string();
    let caps = Capabilities::for_version(resolved.version);
    let replacing = resolved.existing.is_some();
    if replacing && !request.consented.contains(&format!("distro:{name}")) {
        return Err(RestoreError::Refused(format!(
            "Nothing was changed. This restore would unregister the distribution {name}, and \
             the request did not name it. Ask for the plan again and confirm what it shows."
        )));
    }
    if request.cancel.is_cancelled() {
        return Err(RestoreError::Cancelled(Left { undone: true, ..Left::default() }));
    }

    let row = ThingRow { kind: "distro".into(), name: name.to_string(), id: None, from: None };
    let key = made_key(MadeKind::Distro, name.as_str());
    let record_entry = |safety: Option<&Path>| -> Result<(), RestoreError> {
        let mut entry =
            Entry::made(MadeKind::Distro, request.run_id.clone(), WSL_ENDPOINT, name.as_str());
        entry.extra.extend(request.journal_tags.clone());
        entry.extra.insert("restore".into(), Value::Bool(true));
        entry.extra.insert("folder".into(), Value::String(resolved.location.display().to_string()));
        entry.extra.insert("replacing".into(), Value::Bool(replacing));
        if let Some(safety) = safety {
            entry.extra.insert("safety".into(), Value::String(safety.display().to_string()));
        }
        request.journal.record(entry).map_err(|e| {
            failed(format!(
                "Nothing was changed. {name} was not imported, because the record that would \
                 let a crashed restore say what it left could not be written: {e}"
            ))
        })
    };
    let forget = || {
        if let Err(e) = request.journal.clear(WSL_ENDPOINT, &key) {
            tracing::warn!(error = %e, "could not clear a WSL restore's journal entry");
        }
    };

    // --- replacing: export what is there, then unregister it ---------------------------
    let mut removed: Vec<ThingRow> = Vec::new();
    if replacing {
        if let Some(safety) = &resolved.safety {
            if let Some(parent) = safety.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    failed(format!(
                        "Nothing was changed. The folder for the safety copy could not be made: \
                         {e}"
                    ))
                })?;
            }
            notify(RestoreNotice::Phase {
                phase: RestorePhase::Import,
                detail: format!("Exporting the existing {name} first, which stops it"),
            });
            let command = wsl::export(
                &name,
                &Stream::File(safety.clone()),
                ExportFormat::Tar,
                caps,
                resolved.version,
            )
            .map_err(|e| failed(format!("Nothing was changed. {e}")))?;
            let exported = tokio::select! {
                biased;
                _ = request.cancel.cancelled() => {
                    let _ = std::fs::remove_file(safety);
                    return Err(RestoreError::Cancelled(Left { undone: true, ..Left::default() }));
                }
                exported = host.export_distro(&command) => exported,
            };
            let good = matches!(&exported, Ok(output) if output.success)
                && std::fs::metadata(safety).map(|m| m.len() > 0).unwrap_or(false);
            if !good {
                let _ = std::fs::remove_file(safety);
                return Err(failed(format!(
                    "The existing {name} could not be exported first, so it was not replaced. \
                     It is as it was, except that the export stopped it."
                )));
            }
            done.safety_copy = Some(safety.display().to_string());
        }
        record_entry(resolved.safety.as_deref())?;
        notify(RestoreNotice::Phase {
            phase: RestorePhase::Import,
            detail: format!("Unregistering the existing {name}"),
        });
        let command = wsl::unregister(&name);
        match host.unregister_distro(&command).await {
            Ok(output) if output.success => {}
            other => {
                forget();
                let why = match other {
                    Err(e) => e.to_string(),
                    Ok(_) => "WSL reported a failure".to_string(),
                };
                return Err(failed(format!(
                    "The existing {name} could not be unregistered ({why}), so it was not \
                     replaced."
                )));
            }
        }
        match is_listed(host, name.as_str()).await {
            Ok(false) => {}
            _ => {
                forget();
                return Err(failed(format!(
                    "WSL still lists {name} after being asked to unregister it, so the backup \
                     was not imported over it."
                )));
            }
        }
        done.replaced = true;
        removed.push(row.clone());
        notify(RestoreNotice::Removed { kind: MadeKind::Distro, name: name.to_string() });
        if resolved.location.join(DISK_FILE).exists() {
            return Err(RestoreError::Failed {
                message: format!(
                    "{name} was unregistered, and {} still holds a disk file, so the backup \
                     was not imported there.{}",
                    resolved.location.display(),
                    safety_sentence(&done)
                ),
                left: Left { removed, ..Left::default() },
            });
        }
    } else {
        record_entry(None)?;
    }

    // --- import ----------------------------------------------------------------------------
    let made_folder = !resolved.location.exists();
    if let Err(e) = std::fs::create_dir_all(&resolved.location) {
        forget();
        return Err(RestoreError::Failed {
            message: format!(
                "The folder {} could not be made: {e}.{}",
                resolved.location.display(),
                safety_sentence(&done)
            ),
            left: Left { removed, ..Left::default() },
        });
    }
    notify(RestoreNotice::Phase {
        phase: RestorePhase::Import,
        detail: format!("Importing {name} into {}", resolved.location.display()),
    });
    let command = wsl::import(&name, &resolved.location, &Stream::File(staged.clone()));
    let disk = resolved.location.join(DISK_FILE);
    let outcome: Result<(), Option<String>> = {
        let import = host.import_distro(&command);
        tokio::pin!(import);
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        loop {
            tokio::select! {
                biased;
                _ = request.cancel.cancelled() => break Err(None),
                finished = &mut import => break match finished {
                    Ok(output) if output.success => Ok(()),
                    Ok(_) => Err(Some("WSL reported a failure".to_string())),
                    Err(e) => Err(Some(e.to_string())),
                },
                _ = tick.tick() => notify(RestoreNotice::Copying {
                    what: format!("distribution {name}"),
                    bytes: std::fs::metadata(&disk).map(|m| m.len()).unwrap_or(0),
                    total: record.disk_size.or(record.size),
                }),
            }
        }
    };
    let registered_now =
        || host.registered_distros().iter().any(|r| r.name.eq_ignore_ascii_case(name.as_str()));
    if let Err(why) = outcome {
        // Nothing is unregistered to tidy up. What is there is reported.
        let mut left = Left { removed, ..Left::default() };
        if registered_now() || is_listed(host, name.as_str()).await.unwrap_or(false) {
            left.made.push(row.clone());
        } else {
            // Not registered: what is in the folder is a file this run was
            // writing, in a folder this run made.
            if made_folder {
                let _ = std::fs::remove_file(&disk);
                let _ = std::fs::remove_dir(&resolved.location);
            }
            forget();
            left.undone = left.removed.is_empty();
        }
        let tail = format!(
            "{}{}",
            if left.made.is_empty() {
                String::new()
            } else {
                format!(
                    " WSL has {name} registered all the same; it may be incomplete. Remove it \
                     with `wsl --unregister {name}` if it does not open."
                )
            },
            safety_sentence(&done)
        );
        return Err(match why {
            None => {
                if tail.is_empty() {
                    RestoreError::Cancelled(left)
                } else {
                    RestoreError::Failed {
                        message: format!(
                            "The restore was stopped before {name} was imported.{tail}"
                        ),
                        left,
                    }
                }
            }
            Some(why) => RestoreError::Failed {
                message: format!("{name} could not be imported: {why}.{tail}"),
                left,
            },
        });
    }
    if !(registered_now() || is_listed(host, name.as_str()).await.unwrap_or(false)) {
        forget();
        return Err(RestoreError::Failed {
            message: format!(
                "WSL said it imported {name}, and does not list it.{}",
                safety_sentence(&done)
            ),
            left: Left { removed, ..Left::default() },
        });
    }
    notify(RestoreNotice::Made { kind: MadeKind::Distro, name: name.to_string() });
    forget();

    // --- afterwards: neither of these failing un-restores anything -------------------------
    if let Some(user) = &resolved.user {
        let set = match wsl::set_default_user(&name, user, caps, resolved.version) {
            Ok(command) => match host.set_distro_user(&command).await {
                Ok(output) if output.success => Ok(()),
                Ok(_) => Err("WSL reported a failure".to_string()),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(e.to_string()),
        };
        match set {
            Ok(()) => done.opens_as = Some(user.clone()),
            Err(why) => done.warnings.push(format!(
                "{name} was imported and opens as root: its default user could not be set \
                 ({why}). Put `[user]` and `default={user}` in /etc/wsl.conf inside it."
            )),
        }
    }
    if options.start {
        notify(RestoreNotice::Phase {
            phase: RestorePhase::Start,
            detail: format!("Starting {name} once"),
        });
        let command = wsl::start(&name);
        match host.start_distro(&command).await {
            Ok(output) if output.success => {
                done.started = true;
                notify(RestoreNotice::Started { name: name.to_string(), id: name.to_string() });
            }
            Ok(_) => done.warnings.push(format!(
                "{name} was imported, and WSL reported a failure when asked to start it."
            )),
            Err(e) => {
                done.warnings.push(format!("{name} was imported, and could not be started: {e}."))
            }
        }
    }
    Ok(done)
}

fn safety_sentence(done: &WslRestored) -> String {
    match (&done.safety_copy, done.replaced) {
        (Some(path), true) => format!(
            " The distribution that was there is gone; its export is at {path}, and `wsl \
             --import {} FOLDER {path}` brings it back.",
            done.name
        ),
        (None, true) => {
            " The distribution that was there is gone, and was not exported first.".to_string()
        }
        _ => String::new(),
    }
}

/// Deal with what WSL restores that never finished left in the journal.
///
/// **Never unregisters anything.** A distribution a crashed import left
/// registered may be whole — `wsl.exe` carries on after the process that
/// started it dies — and nothing on the machine says which. So each is
/// reported, with how to remove it, and its entry is cleared; a folder this
/// left empty is removed. Returns one sentence per entry.
pub fn settle_left(
    journal: &Journal,
    host: &dyn Host,
    is_live: &(dyn Fn(&str) -> bool + Sync),
) -> crate::error::Result<Vec<String>> {
    let mut said = Vec::new();
    for thing in left_things(journal, is_live)?.into_iter().filter(|t| t.kind == MadeKind::Distro) {
        let registered =
            host.registered_distros().iter().any(|r| r.name.eq_ignore_ascii_case(&thing.name));
        let folder = thing.folder.clone().unwrap_or_default();
        let was_replacing = match (thing.replacing, &thing.safety) {
            (true, Some(safety)) => format!(
                " It was replacing a distribution of that name, which it exported to {safety} \
                 before unregistering it."
            ),
            (true, None) => " It was replacing a distribution of that name, which it did not \
                             export first."
                .to_string(),
            _ => String::new(),
        };
        if registered {
            said.push(format!(
                "A restore of the distribution {} did not finish. WSL has it registered{}, and \
                 it may be incomplete: open it to see, and remove it with `wsl --unregister \
                 {}` if it is not wanted. superbackup does not unregister a distribution on \
                 its own.{was_replacing}",
                thing.name,
                if folder.is_empty() { String::new() } else { format!(" in {folder}") },
                thing.name
            ));
        } else {
            let mut remains = String::new();
            if !folder.is_empty() {
                // Only if empty: `remove_dir` refuses anything else.
                let _ = std::fs::remove_dir(&folder);
                if Path::new(&folder).exists() {
                    remains = format!(
                        " The folder {folder} was being written to and may hold part of a \
                         disk; nothing uses it, and it can be deleted."
                    );
                }
            }
            said.push(format!(
                "A restore of the distribution {} did not finish, and WSL has nothing \
                 registered under that name.{remains}{was_replacing}",
                thing.name
            ));
        }
        journal.clear(&thing.endpoint, &made_key(MadeKind::Distro, &thing.name))?;
    }
    Ok(said)
}
