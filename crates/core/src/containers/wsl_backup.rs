//! Backing up a WSL distribution: a whole export into a staging folder.
//!
//! # What an export does to the distribution
//!
//! `wsl --export` **force-stops it.** Every terminal, server and editor
//! session in it ends, as surely as `wsl --terminate` would end them. There
//! is no way to export a running distribution without that, so everything
//! here is arranged around it:
//!
//! - a run that nobody is watching does not stop a distribution somebody is
//!   using unless the job says to ([`WhenRunning`]); it waits, or skips;
//! - a run a person started by hand has been told what it does and exports;
//! - before the export, when the distribution was running and the job says
//!   to start it again, that intent is written to the [`Journal`] — so a
//!   crash halfway does not leave it down;
//! - afterwards it is started again, by running nothing in it. That boots the
//!   distribution. It does not bring back what was running inside.
//!
//! # What is never exported
//!
//! The distribution a container engine lives in — Docker Desktop's, Kiri's,
//! Rancher Desktop's, Podman's machine. Exporting one stops the engine and
//! every container in it, and what it holds is the engine's own; containers
//! are backed up through the engine. Refused by name here, as the
//! configuration refuses it, and again for a distribution an engine was told
//! to live in under an ordinary name.
//!
//! # Through the `Host`, always
//!
//! Nothing in this file starts a process. Listing goes through
//! [`Host::run_wsl`], which refuses anything that is not read-only; the
//! export goes through [`Host::export_distro`] and the start through
//! [`Host::start_distro`], each of which refuses everything else.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use super::backup::{human, BackupError, Notice, Notify, Phase, ResumeReason};
use super::host::{Account, Host};
use super::journal::{Entry, EntryKind, Journal, WSL_ENDPOINT};
use super::manifest::{self, DistroCapture, DistroRecord, WslManifest};
use super::wsl::{
    self, Capabilities, Distro, DistroName, DistroRole, ExportFormat, Stream, WslVersion,
};
use crate::engine::CancelToken;
use crate::model::{WhenRunning, WslSource};

/// How often a waiting run looks again.
pub const DEFAULT_POLL: Duration = Duration::from_secs(30);

/// Everything one distribution backup needs.
pub struct WslRequest<'a> {
    pub host: &'a dyn Host,
    pub source: &'a WslSource,
    /// True when nobody asked for this run just now: a schedule, a catch-up,
    /// a retry. Only then does [`WhenRunning`] apply.
    pub unattended: bool,
    /// Distributions a container engine was found living in, beside the ones
    /// known by name.
    pub engine_hosts: &'a [String],
    pub staging: &'a Path,
    pub journal: &'a Journal,
    pub run_id: String,
    pub journal_tags: BTreeMap<String, Value>,
    pub cancel: CancelToken,
    pub notify: Notify,
    /// How long a waiting run waits. The job's `wait_minutes`, as a
    /// duration.
    pub wait: Duration,
    pub poll: Duration,
    /// Free bytes where the staging folder is. `None` asks the platform.
    pub free_bytes: Option<u64>,
}

impl std::fmt::Debug for WslRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WslRequest")
            .field("distro", &self.source.distro)
            .field("run_id", &self.run_id)
            .finish_non_exhaustive()
    }
}

/// A finished staging folder.
#[derive(Debug, Clone)]
pub struct WslBackup {
    pub manifest: WslManifest,
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
    pub bytes: u64,
}

/// What is known about a distribution before anything is done to it.
#[derive(Debug, Clone)]
pub struct Looked {
    pub name: DistroName,
    pub distro: Distro,
    pub version: Option<WslVersion>,
    /// Bytes of its virtual disk, when that can be read.
    pub disk_size: Option<u64>,
}

impl Looked {
    pub fn is_running(&self) -> bool {
        // A state WSL did not report, or one this does not know, is treated
        // as running: the cautious reading is the one that does not stop
        // somebody's work by mistake.
        self.distro.state.as_ref().is_none_or(|state| state.may_be_running())
    }
}

/// Why a distribution an engine lives in is not exported.
pub fn engine_refusal(name: &str, product: &str) -> String {
    format!(
        "{name:?} belongs to {product}: it is where the container engine itself lives. \
         Exporting it would stop the engine and every container in it, and what it holds is the \
         engine's own. Back the containers up with a containers backup instead."
    )
}

/// Find the distribution and say what it is. Runs only `wsl --list` and
/// `wsl --version`.
pub async fn look(
    host: &dyn Host,
    distro: &str,
    engine_hosts: &[String],
) -> Result<Looked, BackupError> {
    let name = DistroName::parse(distro).map_err(|e| BackupError::Refused(e.to_string()))?;
    if !host.has_wsl() {
        return Err(BackupError::Refused(
            "WSL is part of Windows; there is no distribution to back up on this computer."
                .to_string(),
        ));
    }
    if host.account() == Account::Service {
        return Err(BackupError::Refused(
            "superbackup is running as a Windows service under the system account, which has \
             no WSL distributions of its own and cannot see yours. Run superbackup as yourself \
             (the tray application) to back up a distribution."
                .to_string(),
        ));
    }
    // Refused by name before anything is run at all.
    if let DistroRole::Engine { product } = wsl::classify_with_hosts(name.as_str(), engine_hosts) {
        return Err(BackupError::Refused(engine_refusal(name.as_str(), product)));
    }

    let list_command = wsl::list_verbose();
    let version_command = wsl::version();
    let (listed, versioned) =
        tokio::join!(host.run_wsl(&list_command), host.run_wsl(&version_command));
    let listed = listed.map_err(|e| {
        BackupError::Failed(format!("WSL could not be asked for its distributions: {e}."))
    })?;
    let version =
        versioned.ok().and_then(|output| WslVersion::parse(&wsl::decode_output(&output.stdout)));
    let rows = wsl::parse_list_verbose(&wsl::decode_output(&listed.stdout));
    let registered = host.registered_distros();
    let found = wsl::combine(&rows, &registered, engine_hosts)
        .into_iter()
        .find(|d| d.name.eq_ignore_ascii_case(name.as_str()))
        .ok_or_else(|| {
            BackupError::Failed(format!(
                "There is no WSL distribution called {name} any more. Nothing was backed up. \
                 Edit the job to choose one that exists, or remove it."
            ))
        })?;
    if let DistroRole::Engine { product } = found.role {
        return Err(BackupError::Refused(engine_refusal(name.as_str(), product)));
    }
    let disk_size = found.registered.as_ref().and_then(|r| host.disk_size(r));
    Ok(Looked { name, distro: found, version, disk_size })
}

/// Start a distribution an export stopped. `Ok(false)` when it is running
/// already or is no longer there.
pub async fn start_again(host: &dyn Host, distro: &str) -> Result<bool, String> {
    let name = DistroName::parse(distro).map_err(|e| e.to_string())?;
    // Look first: one a person has started since, or unregistered, is left
    // as they have it.
    let list_command = wsl::list_verbose();
    if let Ok(output) = host.run_wsl(&list_command).await {
        let rows = wsl::parse_list_verbose(&wsl::decode_output(&output.stdout));
        match rows.iter().find(|r| r.name.eq_ignore_ascii_case(name.as_str())) {
            None if output.success => return Ok(false),
            Some(row) if row.state == wsl::DistroState::Running => return Ok(false),
            _ => {}
        }
    }
    let command = wsl::start(&name);
    match host.start_distro(&command).await {
        Ok(output) if output.success => Ok(true),
        Ok(_) => Err("WSL reported a failure when asked to start it".to_string()),
        Err(e) => Err(e.to_string()),
    }
}

async fn sleep_or_cancel(cancel: &CancelToken, wait: Duration) -> Result<(), BackupError> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(BackupError::Cancelled),
        _ = tokio::time::sleep(wait) => Ok(()),
    }
}

/// Export one distribution into `request.staging`.
pub async fn back_up(request: WslRequest<'_>) -> Result<WslBackup, BackupError> {
    let notify = &request.notify;
    let source = request.source;
    notify(Notice::Phase {
        phase: Phase::Preflight,
        detail: format!("Looking at the distribution {}", source.distro),
    });
    let mut looked = look(request.host, &source.distro, request.engine_hosts).await?;
    let name = looked.name.clone();

    // In use, and nobody here to ask.
    if looked.is_running() && request.unattended {
        match source.when_running {
            WhenRunning::ExportAnyway => {}
            WhenRunning::Skip => {
                return Err(BackupError::Skip(format!(
                    "{name} is running, and this job leaves a running distribution alone. It \
                     will be backed up the next time the job runs and finds it stopped."
                )));
            }
            WhenRunning::WaitThenSkip => {
                let limit = request.wait;
                notify(Notice::Phase {
                    phase: Phase::Preflight,
                    detail: format!(
                        "{name} is running; waiting up to {} minutes for it to stop",
                        source.wait_minutes
                    ),
                });
                let started = std::time::Instant::now();
                loop {
                    let left = limit.saturating_sub(started.elapsed());
                    if left.is_zero() {
                        return Err(BackupError::Skip(format!(
                            "{name} was still running after {} minutes, and this job does not \
                             stop a distribution that is in use.",
                            source.wait_minutes
                        )));
                    }
                    sleep_or_cancel(&request.cancel, request.poll.min(left)).await?;
                    looked = look(request.host, &source.distro, request.engine_hosts).await?;
                    if !looked.is_running() {
                        break;
                    }
                }
            }
        }
    }
    if request.cancel.is_cancelled() {
        return Err(BackupError::Cancelled);
    }

    // Room for it, before it is stopped.
    let free = request
        .free_bytes
        .or_else(|| crate::platform::disk_space(request.staging).map(|(free, _)| free));
    if let (Some(size), Some(free)) = (looked.disk_size, free) {
        let needed = size + size / 100 + 64 * 1024 * 1024;
        if free < needed {
            return Err(BackupError::Refused(format!(
                "Exporting {name} needs about {} free in the staging folder {} and {} is \
                 available. Nothing was stopped. Free some space, or choose another staging \
                 folder in Settings.",
                human(needed),
                request.staging.display(),
                human(free),
            )));
        }
    }

    let was_running = looked.is_running();
    let restart = was_running && source.start_again;
    let key = manifest::part_key(name.as_str());
    let relative = manifest::paths::distro(&key);
    let mut target = request.staging.to_path_buf();
    target.extend(relative.split('/'));
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            BackupError::Failed(format!("The staging folder could not be prepared: {e}"))
        })?;
    }
    let command = wsl::export(
        &name,
        &Stream::File(target.clone()),
        ExportFormat::Tar,
        Capabilities::for_version(looked.version),
        looked.version,
    )
    .map_err(|e| BackupError::Failed(e.to_string()))?;

    // The journal first, as with a container: once the export is asked for
    // the distribution is going down, and this is what remembers to bring it
    // back if the process does not live to do it.
    if restart {
        let mut entry = Entry::new(
            EntryKind::Distro,
            request.run_id.clone(),
            WSL_ENDPOINT,
            name.as_str(),
            name.as_str(),
        );
        entry.extra.extend(request.journal_tags.clone());
        request.journal.record(entry).map_err(|e| {
            BackupError::Failed(format!(
                "{name} was not exported, because the record that would let it be started again \
                 after a crash could not be written: {e}"
            ))
        })?;
    }
    notify(Notice::Phase {
        phase: Phase::Export,
        detail: if was_running {
            format!("Exporting {name}, which stops it and everything running in it")
        } else {
            format!("Exporting {name}")
        },
    });
    if was_running {
        notify(Notice::Interrupted { name: name.to_string(), id: name.to_string(), paused: false });
    }

    // The export, watched: the file's size is the only progress there is.
    let export = request.host.export_distro(&command);
    tokio::pin!(export);
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    let outcome: Result<(), BackupError> = loop {
        tokio::select! {
            biased;
            // Dropping `export` ends the process.
            _ = request.cancel.cancelled() => break Err(BackupError::Cancelled),
            done = &mut export => break match done {
                Ok(output) if output.success => Ok(()),
                Ok(_) => Err(BackupError::Failed(format!(
                    "WSL reported a failure while exporting {name}. Nothing was backed up."
                ))),
                Err(e) => Err(BackupError::Failed(format!(
                    "{name} could not be exported: {e}. Nothing was backed up."
                ))),
            },
            _ = tick.tick() => {
                let bytes = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
                notify(Notice::Copying {
                    what: format!("distribution {name}"),
                    bytes,
                    total: looked.disk_size,
                });
            }
        }
    };

    // Put it back, whatever came of the export.
    let mut warnings = Vec::new();
    if restart {
        let reason =
            if outcome.is_ok() { ResumeReason::AfterBackup } else { ResumeReason::AfterFailure };
        notify(Notice::Phase { phase: Phase::Resume, detail: format!("Starting {name} again") });
        match start_again(request.host, name.as_str()).await {
            Ok(_) => {
                if let Err(e) = request.journal.clear(WSL_ENDPOINT, name.as_str()) {
                    tracing::warn!(error = %e, "could not clear a WSL journal entry");
                }
                notify(Notice::Resumed {
                    name: name.to_string(),
                    id: name.to_string(),
                    paused: false,
                    reason,
                });
            }
            Err(error) => {
                warnings.push(format!(
                    "{name} could not be started again after the export: {error}. It starts \
                     when you next open it; superbackup will also try again when it next starts."
                ));
                notify(Notice::LeftStopped { name: name.to_string(), id: name.to_string(), error });
            }
        }
    }
    if let Err(error) = outcome {
        let _ = std::fs::remove_file(&target);
        return Err(error);
    }

    let size = std::fs::metadata(&target).map(|m| m.len()).map_err(|e| {
        BackupError::Failed(format!(
            "WSL said it exported {name}, and the export is not there to back up: {e}"
        ))
    })?;
    if size == 0 {
        return Err(BackupError::Failed(format!(
            "WSL said it exported {name}, and the export is empty. Nothing was backed up."
        )));
    }

    notify(Notice::Phase { phase: Phase::Manifest, detail: "Writing the manifest".into() });
    let created_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let mut wsl_manifest = WslManifest::new(created_at, request.run_id.clone());
    wsl_manifest.wsl_version = looked.version.map(|v| v.to_string()).unwrap_or_default();
    let registered = looked.distro.registered.as_ref();
    wsl_manifest.distros.push(DistroRecord {
        key,
        name: name.to_string(),
        guid: registered.map(|r| r.guid.clone()),
        wsl_generation: looked
            .distro
            .generation
            .or_else(|| registered.and_then(|r| r.generation).and_then(|g| u8::try_from(g).ok()))
            .unwrap_or_default(),
        default_uid: registered.and_then(|r| r.default_uid),
        flavor: registered.and_then(|r| r.flavor.clone()),
        os_version: registered.and_then(|r| r.os_version.clone()),
        was_running,
        capture: DistroCapture::FullExport,
        size: Some(size),
        disk_size: looked.disk_size,
        ..DistroRecord::default()
    });
    let restore = restore_text(&wsl_manifest, name.as_str(), &relative);
    let write = |file: &str, bytes: &[u8]| {
        std::fs::write(request.staging.join(file), bytes).map_err(|e| {
            BackupError::Failed(format!("The backup's manifest could not be written: {e}"))
        })
    };
    write(super::backup::RESTORE_FILE, restore.as_bytes())?;
    write(manifest::FILE_NAME, &wsl_manifest.to_bytes())?;

    let mut notes = Vec::new();
    if was_running && !source.start_again {
        notes.push(format!(
            "{name} was running and was stopped by the export. This job does not start it again."
        ));
    }
    Ok(WslBackup { manifest: wsl_manifest, warnings, notes, bytes: size })
}

fn restore_text(manifest: &WslManifest, name: &str, archive: &str) -> String {
    format!(
        "This is a superbackup backup of a WSL distribution.\n\n\
         Made {} by {}.\n\
         It holds: {}.\n\n\
         superbackup restores it for you. Without superbackup, {archive} is exactly what\n\
         `wsl --export` wrote, and `wsl --import` reads it back:\n\n\
         \x20   wsl --import {name} C:\\WSL\\{name} {archive}\n\n\
         The folder is where the distribution's disk will live; choose any empty one.\n\
         An imported distribution starts as root. manifest.json records the user it used\n\
         before, under default_uid.\n\n\
         The archive holds every file in the distribution, unencrypted. Keep this backup as\n\
         carefully as you would keep the machine itself.\n",
        manifest.created_at,
        manifest.created_by,
        manifest.summary(),
    )
}
