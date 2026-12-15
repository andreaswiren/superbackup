//! The [`Handler`] implementation: sixty commands wired to the store, the
//! engine, the kopia driver, the platform layer and the remote.
//!
//! ## What every method here obeys
//!
//! 1. **No secret leaves.** There is no `GetSecret` in the protocol and this
//!    file adds none. `vault.set_secret` and
//!    `provider.rotate_credentials` take [`SecretString`]s in; nothing returns
//!    one, and no error message, hint, detail or status field is built from
//!    one. `vault.list_refs` returns handles, never values.
//! 2. **No panic from input.** Every lookup is a `Result`, every numeric
//!    conversion is saturating, and no method indexes, unwraps or slices on
//!    data that arrived over the socket.
//! 3. **No lock across an await that could re-enter.** The store's `tokio`
//!    mutex is taken, used, and dropped inside one statement group; nothing
//!    calls back into the handler while holding it.
//! 4. **Handlers return promptly.** Anything that can take minutes — a
//!    backup, a restore, a repository creation over a slow link — returns a
//!    run id and does its work on a task. That is the transport's documented
//!    expectation, and the reason `handler_timeout` exists as a backstop
//!    rather than as a normal path.
//!
//! ## Authorisation
//!
//! The daemon may run as SYSTEM while its clients are ordinary user
//! processes, so authorisation is on what the caller *knows*, not on the fact
//! that it reached the socket. Everything that touches secret material goes
//! through [`DaemonHandler::require_unlocked`], which is the single place that
//! turns "the vault is locked" into [`Error::Locked`].

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use superbackup_core::ipc::protocol::*;
use superbackup_core::ipc::{Handler, RequestContext, StreamItem, Topic};
use superbackup_core::kopia::{
    cancellation, EventSink, KopiaEvent, RestoreOptions, RunContext, MINIMUM_KOPIA_VERSION,
};
use superbackup_core::model::{
    ContainerSource, Destination, DestinationKind, EncryptionSettings, Job, JobContent, PauseState,
    ProviderKind, SecretRef, Settings, StorageProvider, WslSource,
};
use superbackup_core::platform::{self, ServiceScope};
use superbackup_core::secret::Secret;
use superbackup_core::state::{Event, RunStatus, Severity, Trigger};
use superbackup_core::{Error, ErrorCode, Result};
use tokio::sync::broadcast;
use uuid::Uuid;

use super::executor::build_driver;
use super::runtime::{
    health_summary, resolve_destination, resolve_job, resolve_provider, settings_changed_event,
    Runtime,
};

/// Largest directory listing `snapshot.browse` will serialise in one reply.
///
/// A `node_modules` with forty thousand entries must not become a forty-
/// megabyte IPC frame; the reply carries `truncated: true` and the caller
/// descends or filters instead.
const MAX_LISTING_ENTRIES: usize = 2_000;

/// Cap on `snapshot.list` when the caller passes 0 or something absurd.
const MAX_SNAPSHOTS: usize = 500;

/// Kopia's format blob. Its presence, and nothing else, is what "there is a
/// repository here" means — reading it needs the repository key, and needing
/// the key is precisely the coupling `dest.test` exists without.
const KOPIA_FORMAT_BLOB: &str = "kopia.repository";

/// The same blob as kopia's **filesystem** backend writes it.
///
/// `repo/blob/filesystem` appends a `.f` suffix to every blob id it stores, so
/// on a local folder or a OneDrive folder the format blob is on disk as
/// `kopia.repository.f`. Object stores have no such suffix, which is why the
/// S3 path matches the bare name.
///
/// Looking only for the bare name meant a local repository that had just been
/// created successfully still reported "reachable, but it has no backup
/// repository in it yet" — sending the user to press "Create repository" on a
/// repository that already existed.
const KOPIA_FORMAT_BLOB_FS: &str = "kopia.repository.f";

/// What one `ListBuckets` against a provider established.
///
/// Deliberately not a `Result`: "the endpoint answered and refused to list"
/// is neither a success nor a failure, it is a *qualified* success, and a type
/// with only two outcomes would force that third case into whichever of them
/// fitted worse. `credentials_ok` without `listed` is the case that exists.
#[derive(Debug, Clone)]
struct BucketProbe {
    buckets: Vec<BucketInfo>,
    listed: bool,
    credentials_ok: bool,
    detail: Option<String>,
    latency_ms: Option<u64>,
}

/// The IPC surface of a running daemon.
#[derive(Debug, Clone)]
pub struct DaemonHandler {
    pub(super) runtime: Arc<Runtime>,
}

impl DaemonHandler {
    pub fn new(runtime: Arc<Runtime>) -> DaemonHandler {
        DaemonHandler { runtime }
    }

    /// Refuse anything that needs secret material while the vault is locked.
    pub(super) async fn require_unlocked(&self) -> Result<()> {
        if self.runtime.store.lock().await.is_locked() {
            return Err(Error::Locked);
        }
        Ok(())
    }

    /// The current configuration, cloned out from under the lock.
    pub(super) async fn config(&self) -> superbackup_core::model::Config {
        self.runtime.store.lock().await.config().clone()
    }

    /// Apply a change to the configuration: validate, persist, hand it to the
    /// scheduler, and publish a fresh status.
    ///
    /// Every mutating command funnels through this so that "saved but the
    /// scheduler never heard about it" cannot happen — the failure that makes
    /// a user edit a schedule twice and then stop trusting the app.
    pub(super) async fn commit(
        &self,
        mutate: impl FnOnce(&mut superbackup_core::model::Config) -> Result<()>,
    ) -> Result<superbackup_core::model::Config> {
        let mut store = self.runtime.store.lock().await;
        let mut config = store.config().clone();
        mutate(&mut config)?;
        store.set_config(config)?;
        let saved = store.config().clone();
        drop(store);
        self.runtime.push_config(&saved);
        self.runtime.publish_status().await;
        Ok(saved)
    }

    /// The answer both update commands give, assembled once.
    fn update_reply(
        &self,
        status: superbackup_core::update::UpdateStatus,
        checked_at: Option<DateTime<Utc>>,
        restart_required: bool,
    ) -> AppUpdateReply {
        let blocked =
            superbackup_core::update::Installation::current().ok().and_then(|i| i.why_not());
        AppUpdateReply {
            current: superbackup_core::VERSION.to_string(),
            status,
            checked_at,
            installable: blocked.is_none(),
            blocked,
            restart_required,
        }
    }

    /// Look up a destination and build a kopia driver for it.
    /// The object id of a snapshot's root directory.
    ///
    /// Accepts either identifier: an object id is returned unchanged, so a
    /// caller that already resolved one pays nothing, and a manifest id is
    /// looked up. A snapshot that cannot be found is named in the error rather
    /// than surfacing as one of kopia's content-id complaints.
    async fn snapshot_root_object(
        &self,
        driver: &superbackup_core::kopia::KopiaDriver,
        snapshot: &str,
    ) -> Result<String> {
        let snapshot = snapshot.trim();
        if snapshot.is_empty() {
            return Err(Error::Validation("no snapshot was named".into()));
        }
        if is_object_id(snapshot) {
            return Ok(snapshot.to_string());
        }
        let manifests = driver.browse_roots(&RunContext::new()).await.map_err(kopia_to_error)?;
        let found = manifests
            .iter()
            .find(|m| m.id == snapshot)
            .ok_or_else(|| Error::Validation(format!("no snapshot with id {snapshot} is here")))?;
        let root = found
            .root_entry
            .as_ref()
            .map(|e| e.object_id.clone())
            .filter(|o| !o.is_empty())
            .ok_or_else(|| {
                Error::Validation(format!(
                    "snapshot {snapshot} records no root directory, so there is nothing to browse.                      A run that was interrupted before it finished can leave one like this."
                ))
            })?;
        Ok(root)
    }

    /// The containers or WSL snapshot a restore request means.
    ///
    /// A request names a job, a snapshot, or both. With a job and no
    /// snapshot it is the job's newest complete one; with no job, the
    /// destination and the snapshot must both be given — which is how a
    /// backup whose job is gone, or was made on another computer, is
    /// restored. Either way the snapshot must carry the tag a backup of
    /// that kind writes: a snapshot of files is never read as one.
    async fn backup_to_restore(
        &self,
        job: Option<String>,
        destination: Option<String>,
        snapshot: Option<String>,
        wanted: JobContent,
    ) -> Result<super::container_restore::Chosen> {
        use superbackup_core::containers::manifest::TAG_KIND;
        self.require_unlocked().await?;
        let config = self.config().await;
        let job = match job.as_deref().map(str::trim).filter(|j| !j.is_empty()) {
            Some(needle) => {
                let job = resolve_job(&config, needle)?.clone();
                if job.content != wanted {
                    return Err(Error::Validation(format!(
                        "{} is a {} backup, not a {} backup.",
                        job.name,
                        job.content.noun(),
                        wanted.noun()
                    )));
                }
                Some(job)
            }
            None => None,
        };
        let snapshot = snapshot.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let needle =
            match (destination.map(|d| d.trim().to_string()).filter(|d| !d.is_empty()), &job) {
                (Some(named), _) => named,
                (None, Some(job)) => job
                    .destination_ids
                    .iter()
                    .filter_map(|id| config.destination(id))
                    .find(|d| d.kind.is_repository())
                    .map(|d| d.id.to_string())
                    .ok_or_else(|| {
                        Error::Validation(format!(
                            "{} has no repository destination to restore from.",
                            job.name
                        ))
                    })?,
                (None, None) => {
                    return Err(Error::Validation(
                    "Give `job`, or `destination` and `snapshot`: there is nothing else to say \
                     which backup to restore."
                        .into(),
                ));
                }
            };
        if job.is_none() && snapshot.is_none() {
            return Err(Error::Validation(
                "Without a `job`, name the `snapshot` to restore: `snapshot.list` lists them."
                    .into(),
            ));
        }
        let (target, driver) = self.driver_ready(&needle).await?;
        let manifests = driver.browse_roots(&RunContext::new()).await.map_err(kopia_to_error)?;
        let kind = if wanted == JobContent::Wsl { "wsl" } else { "containers" };
        let found = match &snapshot {
            Some(wanted_id) => {
                let matches: Vec<_> = manifests
                    .iter()
                    .filter(|m| m.id == *wanted_id || m.id.starts_with(wanted_id.as_str()))
                    .collect();
                match matches.as_slice() {
                    [one] => *one,
                    [] => {
                        return Err(Error::Validation(format!(
                            "No snapshot with id {wanted_id} is at {}.",
                            target.name
                        )));
                    }
                    _ => {
                        return Err(Error::Validation(format!(
                            "{wanted_id} matches {} snapshots at {}. Give more of the id.",
                            matches.len(),
                            target.name
                        )));
                    }
                }
            }
            None => {
                let job_id = job.as_ref().map(|j| j.id.to_string()).unwrap_or_default();
                manifests
                    .iter()
                    .filter(|m| m.tag("superbackup-job") == Some(job_id.as_str()))
                    .filter(|m| m.tag(TAG_KIND) == Some(kind) && m.is_complete())
                    .max_by_key(|m| m.start_time)
                    .ok_or_else(|| {
                        Error::Validation(format!(
                            "{} has no finished {} backup at {} to restore from.",
                            job.as_ref().map(|j| j.name.as_str()).unwrap_or("That job"),
                            wanted.noun(),
                            target.name
                        ))
                    })?
            }
        };
        if found.tag(TAG_KIND) != Some(kind) {
            return Err(Error::Validation(format!(
                "Snapshot {} is not a {} backup, so there is nothing of that kind in it to \
                 restore. A snapshot of files is restored with `snapshot.restore`.",
                found.id,
                wanted.noun()
            )));
        }
        let root = found.root_object_id().map(str::to_string).ok_or_else(|| {
            Error::Validation(format!(
                "Snapshot {} records no root directory, so there is nothing in it to restore. \
                 A run that was interrupted before it finished can leave one like this.",
                found.id
            ))
        })?;
        Ok(super::container_restore::Chosen {
            job,
            destination: target,
            driver,
            snapshot: found.id.clone(),
            root,
        })
    }

    async fn driver_for(
        &self,
        needle: &str,
    ) -> Result<(Destination, superbackup_core::kopia::KopiaDriver)> {
        let binary = self.runtime.kopia().ok_or(Error::KopiaMissing)?;
        let store = self.runtime.store.lock().await;
        let destination = resolve_destination(store.config(), needle)?.clone();
        let driver = build_driver(&store, &self.runtime.paths, binary, &destination);
        drop(store);
        Ok((destination, driver?))
    }

    /// [`Self::driver_for`], with the repository actually open.
    ///
    /// # Why reading has to connect
    ///
    /// kopia keeps a per-destination config file describing a connection, and
    /// nothing creates one for a **copy**. `repository sync-to` runs from the
    /// *source's* driver and writes the replica's blobs without touching the
    /// replica's own config file — so an offsite copy could be complete,
    /// correct, and unreadable. Its snapshots would not list, it could not be
    /// restored from and it could not be verified, all with "This destination
    /// is not connected to its repository", about a destination whose last run
    /// had succeeded an hour earlier.
    ///
    /// The same hole swallows a repository copied here by another machine, and
    /// one whose config file a disk cleaner removed.
    ///
    /// Connecting is idempotent and costs one kopia call that is skipped
    /// entirely when a connection already exists, which is nearly always. It
    /// cannot invent anything: with no repository at the location it fails, and
    /// the caller reports that, which is the honest answer to "show me what is
    /// in here".
    async fn driver_ready(
        &self,
        needle: &str,
    ) -> Result<(Destination, superbackup_core::kopia::KopiaDriver)> {
        let (target, driver) = self.driver_for(needle).await?;
        let ctx = RunContext::new();
        if !driver.is_connected(&ctx).await {
            driver.connect_repository(&ctx).await.map_err(kopia_to_error)?;
            self.runtime.record_event(
                Event::info(
                    "repo.connected",
                    format!("Opened the repository at \"{}\" for reading.", target.name),
                )
                .with_destination(target.id),
            );
        }
        Ok((target, driver))
    }

    /// Resolve a provider's stored key pair for one S3 request.
    ///
    /// The resolved material lives only as long as the returned [`S3Keys`],
    /// which zeroes both halves on drop. Nothing here logs, formats or
    /// returns it: the only thing that ever sees the secret is the signer.
    async fn provider_keys(
        &self,
        provider: &StorageProvider,
    ) -> Result<superbackup_core::s3::S3Keys> {
        let Some(s3) = provider.s3() else {
            // Every caller of this is about buckets and objects. A Google
            // account has neither, and saying so beats signing an S3 request
            // with nothing.
            return Err(Error::Validation(format!(
                "\"{}\" is a Google account, not an S3 provider, so it has no access keys and \
                 no buckets.",
                provider.name
            )));
        };
        self.resolve_keys(s3.credentials, &provider.name).await
    }

    /// Resolve one credential handle set. Shared by the provider probe and the
    /// destination probe so a destination with its own key pair and a
    /// destination inheriting the provider's are read the same way.
    async fn resolve_keys(
        &self,
        credentials: &superbackup_core::model::S3Credentials,
        owner: &str,
    ) -> Result<superbackup_core::s3::S3Keys> {
        let store = self.runtime.store.lock().await;
        let access = store.secret(&credentials.access_key_ref)?;
        let secret = store.secret(&credentials.secret_key_ref)?;
        let (Some(access), Some(secret)) = (access, secret) else {
            // Not `Error::Locked` and not a vault error: the vault is fine and
            // simply has nothing under this handle, which is what an unsaved
            // provider looks like. Saying "the vault has no entry for
            // s3.access:…" reads like corruption for what is an unfinished
            // form.
            return Err(Error::Validation(format!(
                "\"{owner}\" has no credentials stored yet. Enter an access key and a secret key \
                 and save it first."
            )));
        };
        let token = match &credentials.session_token_ref {
            Some(handle) => store.secret(handle)?,
            None => None,
        };
        Ok(superbackup_core::s3::S3Keys::new(access, secret).with_session_token(token))
    }

    /// Record that this provider's credentials were accepted just now.
    ///
    /// `last_verified_at` was cleared on a key rotation but never set by
    /// anything, so the providers screen's "Last checked" column could only
    /// ever be empty. A successful, authenticated `ListBuckets` is precisely
    /// the event that column is about.
    ///
    /// A failure to persist it is swallowed: a bookkeeping timestamp must
    /// never turn a successful credential check into a reported failure.
    pub(super) async fn mark_provider_verified(&self, id: Uuid) {
        let now = Utc::now();
        if let Err(e) = self
            .commit(move |config| {
                if let Some(slot) = config.providers.iter_mut().find(|p| p.id == id) {
                    slot.last_verified_at = Some(now);
                }
                Ok(())
            })
            .await
        {
            tracing::warn!(error = %e, "could not record the provider check timestamp");
        }
    }

    /// Check a re-presented master passphrase against the sealed vault, and
    /// hand it back for use.
    ///
    /// Verified against the sealed bytes rather than against the cached master
    /// key, for the same reason `vault.export_keys` does it: the cached key
    /// proves only that *somebody* unlocked this daemon at some point, which
    /// is exactly the assumption a command that gathers a machine's private
    /// keys into one file must not make.
    ///
    /// An unlocked vault is not enough here. Sealing every SSH key on a
    /// machine into a single portable file, or writing keys out of one, are
    /// the two operations where "the screen was left unlocked" is the whole
    /// attack — so both ask again.
    async fn verified_master(&self, passphrase: SecretString) -> Result<Secret> {
        let secret = passphrase.into_secret();
        let sealed = {
            let store = self.runtime.store.lock().await;
            store.vault().sealed_bytes().to_vec()
        };
        superbackup_core::crypto::Vault::unlock(&sealed, &secret)
            .map_err(|_| Error::BadPassphrase)?;
        Ok(secret)
    }

    /// Record that this destination was reached and written to just now.
    ///
    /// `Destination::last_verified_at` existed, was cleared on a key rotation,
    /// and was set by nothing at all — so every destination read "Last
    /// verified: never" however many times it had been verified, including
    /// ones a backup had just successfully written to.
    ///
    /// A failure to persist it is swallowed: a bookkeeping timestamp must
    /// never turn a successful check into a reported failure.
    async fn mark_destination_verified(&self, id: Uuid) {
        let now = Utc::now();
        if let Err(e) = self
            .commit(move |config| {
                if let Some(slot) = config.destinations.iter_mut().find(|d| d.id == id) {
                    slot.last_verified_at = Some(now);
                }
                Ok(())
            })
            .await
        {
            tracing::warn!(error = %e, "could not record the destination check timestamp");
        }
    }

    /// Reach an S3 destination without a repository key.
    ///
    /// Three facts in at most three round trips: the bucket answers and the
    /// credentials are accepted (the listing), the prefix can be written to
    /// (the probe), and whether a repository is already there (the listing
    /// again, targeted at the exact format-blob key).
    async fn probe_s3_destination(
        &self,
        destination: &Destination,
        bucket: &str,
        prefix: &str,
    ) -> ProbeReply {
        let unreachable = |detail: String| ProbeReply {
            reachable: false,
            writable: false,
            latency_ms: None,
            repository_present: None,
            detail: Some(detail),
        };

        let config = self.config().await;
        let Some(provider) =
            destination.kind.provider_id().and_then(|id| config.provider(id)).cloned()
        else {
            return unreachable(format!(
                "\"{}\" points at a storage provider that is no longer in the configuration.",
                destination.name
            ));
        };
        // A destination may pin its own key pair; `effective_credentials`
        // resolves the override before the provider's.
        let credentials = match destination.kind.effective_credentials(Some(&provider)) {
            Some(c) => c.clone(),
            None => return unreachable(format!("\"{}\" has no credentials.", destination.name)),
        };
        let keys = match self.resolve_keys(&credentials, &provider.name).await {
            Ok(keys) => keys,
            Err(e) => return unreachable(e.to_string()),
        };
        let client = match superbackup_core::s3::S3Client::new() {
            Ok(client) => client,
            Err(e) => return unreachable(e.message()),
        };

        let describe = |e: superbackup_core::s3::S3Error| match e.hint() {
            Some(hint) => format!("{} {hint}", e.message()),
            None => e.message(),
        };

        // One targeted listing: it proves endpoint, TLS, credentials and
        // bucket existence, and its result *is* the repository answer.
        let format_blob = format!("{prefix}{}", KOPIA_FORMAT_BLOB);
        let repository_present =
            match client.object_exists(&provider, &keys, bucket, &format_blob).await {
                Ok(present) => present,
                Err(e) => return unreachable(describe(e)),
            };

        // Reachable and authenticated from here on: a write failure is a
        // permission problem to report, not a reason to claim the bucket
        // cannot be reached.
        let (writable, write_problem) =
            match client.write_probe(&provider, &keys, bucket, prefix).await {
                Ok(()) => (true, None),
                Err(e) => (false, Some(describe(e))),
            };

        ProbeReply {
            reachable: true,
            writable,
            latency_ms: None,
            repository_present: Some(repository_present),
            detail: match (writable, repository_present) {
                (false, _) => write_problem,
                (true, false) => Some(copy_no_repository_yet(
                    &destination.kind,
                    replica_source_name(&config, destination).as_deref(),
                )),
                (true, true) => None,
            },
        }
    }

    /// Ask a provider for its bucket list, and classify what came back.
    ///
    /// One place, because `provider.test`, `provider.list_buckets` and the
    /// destination editor's picker must agree about what "the credentials are
    /// fine but the key cannot list" means. Three call sites deciding that
    /// separately is how one of them ends up telling the user their key is
    /// wrong when it is not.
    async fn probe_provider(&self, provider: &StorageProvider) -> BucketProbe {
        let keys = match self.provider_keys(provider).await {
            Ok(keys) => keys,
            Err(e) => {
                return BucketProbe {
                    buckets: Vec::new(),
                    listed: false,
                    credentials_ok: false,
                    detail: Some(e.to_string()),
                    latency_ms: None,
                }
            }
        };
        let client = match superbackup_core::s3::S3Client::new() {
            Ok(client) => client,
            Err(e) => {
                return BucketProbe {
                    buckets: Vec::new(),
                    listed: false,
                    credentials_ok: false,
                    detail: Some(e.message()),
                    latency_ms: None,
                }
            }
        };
        let started = std::time::Instant::now();
        let result = client.list_buckets(provider, &keys).await;
        let latency = Some(started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
        match result {
            Ok(buckets) => BucketProbe {
                buckets: buckets
                    .into_iter()
                    .map(|b| BucketInfo { name: b.name, created_at: b.created_at })
                    .collect(),
                listed: true,
                credentials_ok: true,
                detail: None,
                latency_ms: latency,
            },
            Err(e) => BucketProbe {
                buckets: Vec::new(),
                listed: false,
                // `AccessDenied` means the signature verified before the
                // policy refused, so the key pair is provably right.
                credentials_ok: e.credentials_accepted(),
                detail: Some(match e.hint() {
                    Some(hint) => format!("{} {hint}", e.message()),
                    None => e.message(),
                }),
                latency_ms: latency,
            },
        }
    }

    fn unlocked_reply(&self, unlocked: bool) -> UnlockedReply {
        UnlockedReply { unlocked, auto_lock_at: self.runtime.auto_lock_at() }
    }

    async fn pause_reply(&self) -> PauseReply {
        PauseReply { pause: self.config().await.settings.pause.clone() }
    }

    fn service_reply(&self, detail: Option<String>) -> ServiceReply {
        let status = self.runtime.service_status();
        let autostart = platform::autostart::is_enabled().unwrap_or(false);
        // Never fatal: a launcher entry that cannot be read must not stop the
        // service page from telling the user about the service.
        let (in_menu, menu_path) = match platform::autostart::AutostartSpec::current() {
            Ok(spec) => (
                platform::shortcut::status(&spec).is_installed(),
                Some(platform::shortcut::location()),
            ),
            Err(_) => (false, None),
        };
        ServiceReply {
            installed: status.installed,
            running: status.state == platform::ServiceState::Running,
            autostart,
            scope: if self.runtime.paths.service_scope { "system".into() } else { "user".into() },
            detail: detail.or(status.detail),
            in_applications_menu: in_menu,
            applications_menu_path: menu_path,
        }
    }

    /// `repository status` against one destination, captured verbatim.
    ///
    /// Every reason it could not run — a locked vault, a folder mirror, a
    /// missing destination — becomes a *record* rather than an error, because
    /// `kopia.probe` is a diagnostic and half an answer beats none.
    async fn status_invocation(
        &self,
        needle: &str,
        ctx: &RunContext,
    ) -> superbackup_core::kopia::RawInvocation {
        use superbackup_core::kopia::RawInvocation;
        const LABEL: &str = "repository status";

        if self.runtime.store.lock().await.is_locked() {
            return RawInvocation::not_attempted(
                LABEL,
                "The vault is locked, so the repository's encryption key cannot be resolved. \
                 Unlock superbackup and check again.",
            );
        }
        match self.driver_for(needle).await {
            Ok((_, driver)) => driver.status_invocation(ctx).await,
            Err(e) => RawInvocation::not_attempted(LABEL, e.to_string()),
        }
    }

    async fn remote_status_reply(&self, detail: Option<String>) -> RemoteStatusReply {
        let config = self.config().await;
        let Some(remote) = &config.remote else {
            return RemoteStatusReply {
                url: None,
                branch: None,
                last_pull_at: None,
                last_known_commit: None,
                local_changes: false,
                remote_changes: false,
                detail: Some("No remote configuration repository is set up.".into()),
            };
        };
        let staged = self.runtime.pull();
        let remote_changes = staged.as_ref().map(|p| !p.diff.is_empty()).unwrap_or(false);
        RemoteStatusReply {
            url: Some(remote.url.clone()),
            branch: Some(remote.branch.clone()),
            last_pull_at: remote.last_pull_at,
            last_known_commit: remote.last_known_commit.clone(),
            local_changes: config.updated_at > remote.last_pull_at,
            remote_changes,
            detail,
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers that are pure enough to test on their own
// ---------------------------------------------------------------------------

/// Map the protocol's conflict policy onto kopia's restore flags.
///
/// `KeepBoth` is refused rather than approximated. kopia's `restore`
/// (`cli/command_restore.go`) offers overwrite, skip-existing and
/// delete-extra, and nothing that writes `file (1).txt` — so honouring the
/// request would mean silently doing something else with the user's data
/// during a *restore*, which is the last operation in the program where a
/// surprise is acceptable.
pub fn restore_options(conflict: ConflictPolicy) -> Result<RestoreOptions> {
    let base = RestoreOptions::default();
    match conflict {
        ConflictPolicy::Skip => {
            Ok(RestoreOptions { overwrite_files: false, skip_existing: true, ..base })
        }
        ConflictPolicy::Overwrite => {
            Ok(RestoreOptions { overwrite_files: true, skip_existing: false, ..base })
        }
        // Neither overwrite nor skip: kopia then fails on the first collision,
        // which is exactly `Fail`.
        ConflictPolicy::Fail => {
            Ok(RestoreOptions { overwrite_files: false, skip_existing: false, ..base })
        }
        ConflictPolicy::KeepBoth => Err(Error::Validation(
            "kopia cannot restore a file alongside an existing one. Choose Skip, Overwrite or \
             Fail, or restore into an empty folder and merge afterwards."
                .into(),
        )),
    }
}

/// `snapshot.browse` addresses an entry as `<snapshot id>/<path inside it>`.
/// Normalise the caller's path into that shape without letting it escape.
/// Is this already a kopia object id, rather than a snapshot manifest id?
///
/// The two are easy to confuse and kopia accepts them in different places: a
/// manifest id names a snapshot, an object id names the directory *inside* it,
/// and `kopia show` takes only the second. A directory object id is `k`
/// followed by 64 hex characters; a manifest id is 32 hex characters with no
/// prefix, so the two cannot be mistaken for one another.
/// Would opening this file *run* it?
///
/// A preview opens the copy with whatever the system associates with it, which
/// for an executable or a script means executing it. Restoring a file from a
/// backup is not consent to run it, so these are shown rather than launched.
/// The list is deliberately broad: being wrong in the cautious direction costs
/// a click, and being wrong the other way runs a program.
fn looks_executable(name: &str) -> bool {
    const RUNNABLE: [&str; 20] = [
        "exe", "com", "scr", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh",
        "msi", "msp", "cpl", "lnk", "pif", "reg", "sh",
    ];
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .is_some_and(|ext| RUNNABLE.contains(&ext.as_str()))
}

/// A destination's location as one line: a path, or `s3://bucket/prefix`.
fn gui_location(destination: &Destination) -> String {
    use superbackup_core::model::DestinationKind as K;
    match &destination.kind {
        K::LocalRepository { path } | K::OneDrive { path, .. } | K::LocalMirror { path } => {
            path.display().to_string()
        }
        K::S3 { bucket, prefix, .. } => format!("s3://{bucket}/{prefix}"),
        K::GoogleDrive { folder_path, .. } => format!("Google Drive/{folder_path}"),
    }
}

/// A sibling prefix that is almost certainly free.
///
/// Dated rather than numbered: `-2` collides the second time somebody does
/// this, and a date says *when* the move happened, which is the thing a person
/// staring at two prefixes in a console a year later actually wants to know.
fn suggest_free_prefix(prefix: &str) -> String {
    let stem = prefix.trim_end_matches('/');
    format!("{stem}-{}/", Utc::now().format("%Y%m%d"))
}

/// Build the "could not empty it, do this instead" answer.
///
/// The user is going to act on this in someone else's console — the StorJ or
/// AWS web UI — where nothing is labelled for them, so the location to delete
/// is spelled out in full rather than described.
fn blocked_with_alternative(
    reason: &str,
    bucket: Option<String>,
    delete_by_hand: &str,
    suggested: &str,
) -> ClearBlocked {
    ClearBlocked {
        reason: format!(
            "The existing backups could not be deleted: {reason} A bucket with Object Lock or a \
             retention policy refuses deletes until retention expires, for every user including \
             the account owner, which is what the setting is for."
        ),
        suggested_location: suggested.to_string(),
        bucket,
        delete_by_hand: delete_by_hand.to_string(),
        // Always. A copy is a fresh repository sharing no blobs with the old
        // one, so the first run after a move sends everything again.
        reupload_required: true,
    }
}

/// Does this directory entry belong to a kopia repository?
///
/// Taken from what a repository on disk actually looks like rather than from
/// the documentation:
///
/// ```text
/// .shards              {"default":[3,3],"maxNonShardedLength":20}
/// kopia.repository.f   kopia.blobcfg.f   kopia.maintenance.f
/// p00/ p01/ … q01/ … s3f/ … xn0/ xe1/ _lo/     sharded blobs, 3 characters
/// xe1.f  xw1788377916.f                        short blob ids, stored whole
/// _superbackup/                                *ours*, not kopia's
/// ```
///
/// So: the named files, three-character shard directories under a blob-id
/// prefix, and `.f` files under the same prefixes. Everything else stays —
/// including `_superbackup/`, which carries the machine identities and has to
/// outlive the repository it sits beside, and anything a user put there.
///
/// Three characters is short enough that `pdf` and `src` are shaped exactly
/// like shard directories, which is why [`clear_repository_folder`] refuses to
/// run at all unless the folder is a repository root, and reports back
/// everything it chose not to delete.
fn is_kopia_blob_name(name: &str) -> bool {
    if name == ".shards" || name.starts_with("kopia.") {
        return true;
    }
    // `_log_…` shards to `_lo`, so the underscore is one of the prefixes.
    let starts_with_blob_prefix =
        matches!(name.chars().next(), Some('p' | 'q' | 's' | 'x' | 'n' | 'm' | 'e' | '_'));
    if !starts_with_blob_prefix {
        return false;
    }
    // A shard directory is the first three characters of a blob id; a blob
    // short enough to skip sharding is written whole, with a `.f` suffix.
    name.chars().count() == 3 || name.ends_with(".f")
}

/// What clearing a folder did, and what it deliberately left behind.
#[derive(Debug)]
struct FolderCleared {
    removed: u64,
    preserved: Vec<String>,
    /// The first few names that went, so a rehearsal can show what it found.
    sample: Vec<String>,
}

/// Remove a kopia repository's files from a folder, leaving anything else.
///
/// Refuses outright unless the folder holds `kopia.repository`. That one check
/// is the difference between a command that empties a repository and a command
/// that empties whatever folder it was pointed at: without it, a destination
/// misconfigured to a documents folder would lose the documents. With it, the
/// worst case is a repository root that also holds something shaped like a
/// shard directory — and those names come back in `preserved` either way, so
/// the answer says what survived rather than leaving it to be discovered.
async fn clear_repository_folder(path: &std::path::Path, dry_run: bool) -> Result<FolderCleared> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let is_repository = ["kopia.repository.f", "kopia.repository"]
            .iter()
            .any(|marker| path.join(marker).exists());
        if !is_repository {
            return Err(Error::Validation(format!(
                "there is no kopia repository at {} — nothing was deleted. Only a folder holding \
                 kopia.repository can be cleared.",
                path.display()
            )));
        }

        let mut removed = 0u64;
        let mut preserved = Vec::new();
        let mut sample: Vec<String> = Vec::new();
        let entries = std::fs::read_dir(&path)
            .map_err(|e| Error::io(format!("reading {}", path.display()), e))?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !is_kopia_blob_name(&name) {
                preserved.push(name);
                continue;
            }
            if sample.len() < 12 {
                sample.push(name);
            }
            removed += 1;
            if dry_run {
                continue;
            }
            let target = entry.path();
            let result = if target.is_dir() {
                std::fs::remove_dir_all(&target)
            } else {
                std::fs::remove_file(&target)
            };
            result.map_err(|e| Error::io(format!("removing {}", target.display()), e))?;
        }
        preserved.sort();
        sample.sort();
        Ok(FolderCleared { removed, preserved, sample })
    })
    .await
    .map_err(|e| Error::Config(format!("clearing the folder did not finish: {e}")))?
}

/// Do two paths name the same folder?
///
/// Not a string comparison. `git_target` canonicalises what a client sends,
/// which on Windows returns the extended-length `\?\C:\...` form; the scan
/// reports paths built by walking the configured source, which is whatever the
/// user typed. `C:\w\thing` and `\?\C:\w\thing` are one folder and were not
/// equal, so a repository marked as external was still reported as at risk on
/// the very next scan — the setting stored perfectly and did nothing.
///
/// Canonicalising both sides also folds away `..`, a trailing separator, and
/// case on the platforms that ignore it. A path that cannot be canonicalised
/// (it no longer exists) falls back to a plain comparison, which is the best
/// available answer rather than a panic.
fn same_folder(a: &std::path::Path, b: &std::path::Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// The vault handle a key's passphrase is kept under.
///
/// Keyed by the key's own path, so `cred.list` can say which keys superbackup
/// holds a passphrase for without keeping a second list that could disagree
/// with the first. Normalised the same way everything else here that compares
/// paths is, so two spellings of one file are one key rather than two.
fn key_passphrase_ref(private_key: &std::path::Path) -> superbackup_core::model::SecretRef {
    let normalised = private_key.display().to_string().replace('\\', "/").to_lowercase();
    superbackup_core::model::SecretRef(format!("ssh.key:{normalised}"))
}

/// Which folders a git scan may look in.
///
/// Every source of the named job, or of every job when none is named. The
/// roots come from the stored configuration and never from the request, which
/// is what keeps a scan — which spawns processes — from being pointed at an
/// arbitrary part of the disk by a client.
fn git_roots(config: &superbackup_core::model::Config, job: Option<&str>) -> Result<Vec<PathBuf>> {
    let jobs: Vec<&superbackup_core::model::Job> = match job {
        Some(needle) => vec![resolve_job(config, needle)?],
        None => config.jobs.iter().collect(),
    };
    let mut roots: Vec<PathBuf> = Vec::new();
    for job in jobs {
        for source in &job.sources {
            // Two jobs backing up the same tree is normal, and scanning it
            // twice would list every repository in it twice.
            if !roots.contains(&source.path) {
                roots.push(source.path.clone());
            }
        }
    }
    if roots.is_empty() {
        return Err(Error::Validation(
            "no job has any source folders yet, so there is nothing to look in".into(),
        ));
    }
    Ok(roots)
}

/// Read a previewed file back as text, when that is what it is.
///
/// A README, a licence, a changelog or a config pulled out of a backup is
/// something the user wants to *look at*. Handing it to the operating system
/// opens an editor over a copy in a cache directory — surprising, and easy to
/// mistake for the real file, which is exactly the mistake a restore tool must
/// not encourage.
///
/// Only by extension, and only up to a cap. Sniffing content would mean
/// reading a file of unknown size to decide whether to read it.
fn preview_text(path: &std::path::Path, size: u64) -> (Option<String>, bool) {
    /// Beyond this, reading it in a dialog is not what anybody wants.
    const MAX_BYTES: usize = 512 * 1024;

    const TEXT: &[&str] = &[
        "md", "markdown", "txt", "rst", "adoc", "log", "json", "toml", "yaml", "yml", "ini", "cfg",
        "conf", "csv", "xml", "sql", "sh", "ps1", "bat", "rs", "go", "py", "js", "ts", "tsx",
        "jsx", "c", "h", "cpp", "hpp", "java", "rb", "php", "css", "html", "lock",
    ];
    let named = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .map(|e| TEXT.contains(&e.as_str()))
        .unwrap_or(false)
        // LICENSE, README and friends often have no extension at all.
        || path
            .file_name()
            .map(|n| {
                let stem = n.to_string_lossy().to_ascii_uppercase();
                superbackup_core::git::parse::DOCUMENTS.contains(&stem.as_str())
            })
            .unwrap_or(false);
    if !named {
        return (None, false);
    }

    let Ok(bytes) = std::fs::read(path) else { return (None, false) };
    let truncated = bytes.len() > MAX_BYTES;
    let slice = if truncated { &bytes[..MAX_BYTES] } else { &bytes[..] };
    // Valid UTF-8 or nothing: a file whose extension says text and whose bytes
    // say otherwise is a file this should not be guessing about.
    match std::str::from_utf8(slice) {
        Ok(text) => (Some(text.to_string()), truncated),
        // A truncated read can split a multi-byte character; that is not a
        // reason to refuse the whole file.
        Err(error) if truncated && error.valid_up_to() > 0 => {
            (Some(String::from_utf8_lossy(&slice[..error.valid_up_to()]).into_owned()), true)
        }
        Err(_) => {
            let _ = size;
            (None, false)
        }
    }
}

fn is_object_id(candidate: &str) -> bool {
    let Some(rest) = candidate.strip_prefix('k') else { return false };
    rest.len() > 32 && rest.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn browse_target(snapshot: &str, path: &str) -> Result<String> {
    if snapshot.trim().is_empty() {
        return Err(Error::Validation("no snapshot was named".into()));
    }
    if snapshot.contains('/') || snapshot.contains('\\') {
        return Err(Error::Validation("a snapshot id contains no path separators".into()));
    }
    let cleaned: Vec<&str> =
        path.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").collect();
    if cleaned.contains(&"..") {
        return Err(Error::Validation("a path inside a snapshot cannot contain `..`".into()));
    }
    if cleaned.is_empty() {
        return Ok(snapshot.to_string());
    }
    Ok(format!("{snapshot}/{}", cleaned.join("/")))
}

/// Normalise the `path` echoed back in a listing reply.
pub fn normalised_path(path: &str) -> String {
    path.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").collect::<Vec<_>>().join("/")
}

fn entry_kind(entry: &superbackup_core::kopia::DirEntry) -> EntryKind {
    use superbackup_core::kopia::EntryType;
    match entry.entry_type {
        EntryType::Directory => EntryKind::Directory,
        EntryType::Symlink => EntryKind::Symlink,
        _ => EntryKind::File,
    }
}

/// Turn a kopia manifest into the protocol's snapshot summary.
fn snapshot_info(
    manifest: &superbackup_core::kopia::SnapshotManifest,
    destination_id: Uuid,
) -> SnapshotInfo {
    let totals = manifest.totals();
    SnapshotInfo {
        id: manifest.id.clone(),
        destination_id,
        job_id: manifest.tag("superbackup-job").and_then(|v| Uuid::parse_str(v).ok()),
        created_at: manifest.start_time.unwrap_or_else(Utc::now),
        source_path: manifest.source.path.clone(),
        file_count: totals.map(|(files, _)| files),
        total_bytes: totals.map(|(_, bytes)| bytes),
        incomplete: !manifest.is_complete(),
        tags: manifest.tags.iter().map(|(k, v)| format!("{k}={v}")).collect(),
    }
}

/// Map the driver's own provenance type onto the wire one.
///
/// Two enums rather than one re-export, because the protocol deliberately
/// depends on nothing below the model layer; see [`KopiaProvenance`].
pub fn provenance_of(source: superbackup_core::kopia::KopiaSource) -> KopiaProvenance {
    use superbackup_core::kopia::KopiaSource;
    match source {
        KopiaSource::Configured => KopiaProvenance::Configured,
        KopiaSource::SystemPath => KopiaProvenance::SystemPath,
        KopiaSource::Bundled => KopiaProvenance::Bundled,
    }
}

/// The wire spelling of an update policy, matching its serde rename.
fn update_policy_wire(policy: superbackup_core::model::UpdatePolicy) -> &'static str {
    use superbackup_core::model::UpdatePolicy;
    match policy {
        UpdatePolicy::Off => "off",
        UpdatePolicy::Notify => "notify",
        UpdatePolicy::Automatic => "automatic",
    }
}

fn invocation(raw: superbackup_core::kopia::RawInvocation) -> KopiaInvocation {
    KopiaInvocation {
        label: raw.label,
        command_line: raw.command_line,
        secret_env: raw.secret_env,
        exit_code: raw.exit_code,
        stdout: raw.stdout,
        stderr: raw.stderr,
        duration_ms: raw.duration_ms,
        ok: raw.ok,
    }
}

/// Put every discovery route on the wire, marking the one that won.
///
/// The descriptions come from
/// [`superbackup_core::kopia::describe_routes`], which lives beside discovery
/// itself so the two cannot drift; this only translates them and adds the
/// "chosen" bit, which is the caller's knowledge rather than discovery's.
pub fn discovery_routes(
    settings: &Settings,
    paths: &superbackup_core::paths::Paths,
    chosen: KopiaProvenance,
) -> Vec<KopiaRoute> {
    let mut routes: Vec<KopiaRoute> = superbackup_core::kopia::describe_routes(settings, paths)
        .into_iter()
        .map(|r| {
            let provenance = r.source.map(provenance_of).unwrap_or(KopiaProvenance::None);
            KopiaRoute {
                provenance,
                path: r.path,
                outcome: r.outcome,
                chosen: provenance == chosen,
            }
        })
        .collect();
    if chosen == KopiaProvenance::None {
        routes.push(KopiaRoute {
            provenance: KopiaProvenance::None,
            path: None,
            outcome: "No route produced a usable kopia.".into(),
            chosen: true,
        });
    }
    routes
}

fn check(id: &str, title: &str, status: CheckStatus) -> DoctorCheck {
    DoctorCheck {
        id: id.to_string(),
        title: title.to_string(),
        status,
        detail: None,
        hint: None,
        fixable: false,
    }
}

// ---------------------------------------------------------------------------
// The Handler
// ---------------------------------------------------------------------------

impl Handler for DaemonHandler {
    // -- status -----------------------------------------------------------

    async fn ping(&self, _ctx: &RequestContext) -> Result<AckReply> {
        Ok(AckReply {})
    }

    async fn status(&self, _ctx: &RequestContext) -> Result<StatusReply> {
        Ok(StatusReply { snapshot: Box::new(self.runtime.current_snapshot().await) })
    }

    async fn version(&self, _ctx: &RequestContext) -> Result<VersionReply> {
        Ok(VersionReply {
            version: superbackup_core::VERSION.to_string(),
            protocol: superbackup_core::ipc::PROTOCOL_VERSION,
            min_protocol: superbackup_core::ipc::MIN_PROTOCOL_VERSION,
            target_os: std::env::consts::OS.to_string(),
            target_arch: std::env::consts::ARCH.to_string(),
            kopia_version: self.runtime.kopia_version(),
            service_scope: self.runtime.paths.service_scope,
            build: crate::build::short(),
        })
    }

    async fn health(&self, _ctx: &RequestContext) -> Result<HealthReply> {
        let snapshot = self.runtime.current_snapshot().await;
        let config = self.config().await;
        let (summary, reasons) = health_summary(&snapshot, &config);
        Ok(HealthReply { health: snapshot.health, summary, reasons })
    }

    async fn doctor(&self, _ctx: &RequestContext, fix: bool) -> Result<DoctorReply> {
        let mut checks = Vec::new();
        let mut fixed = Vec::new();

        // kopia
        match self.runtime.kopia() {
            Some(binary) => {
                let mut c = check("kopia.present", "kopia is installed", CheckStatus::Pass);
                c.detail = Some(format!("{} ({})", binary.version(), binary.source().title()));
                checks.push(c);
            }
            None => {
                let mut c = check("kopia.present", "kopia is installed", CheckStatus::Fail);
                c.hint = Some(format!(
                    "superbackup needs kopia {MINIMUM_KOPIA_VERSION} or newer. Open Settings → \
                     Kopia binary to install it."
                ));
                checks.push(c);
            }
        }

        // vault and configuration
        let store = self.runtime.store.lock().await;
        let locked = store.is_locked();
        let config = store.config().clone();
        let report = superbackup_core::config::validate(&config);
        drop(store);

        let mut vault = check(
            "vault.unlocked",
            "The vault is unlocked",
            if locked { CheckStatus::Warn } else { CheckStatus::Pass },
        );
        if locked {
            vault.hint = Some("Unlock superbackup so scheduled backups can run.".into());
        }
        checks.push(vault);

        let mut valid = check(
            "config.valid",
            "The configuration is valid",
            if report.is_ok() { CheckStatus::Pass } else { CheckStatus::Fail },
        );
        if !report.is_ok() {
            valid.detail =
                Some(report.errors.iter().map(|e| e.to_string()).collect::<Vec<_>>().join("; "));
        }
        checks.push(valid);

        // jobs with no destination at all — a job that can never run
        let orphaned: Vec<&str> = config
            .jobs
            .iter()
            .filter(|j| j.destination_ids.iter().all(|id| config.destination(id).is_none()))
            .map(|j| j.name.as_str())
            .collect();
        let mut wired = check(
            "job.destinations",
            "Every job has a destination",
            if orphaned.is_empty() { CheckStatus::Pass } else { CheckStatus::Fail },
        );
        if !orphaned.is_empty() {
            wired.detail = Some(format!("{} has no usable destination", orphaned.join(", ")));
            wired.hint = Some("Open the job and choose where it should back up to.".into());
        }
        checks.push(wired);

        // destinations, only when there is a vault to resolve them against
        if locked {
            checks.push(check(
                "dest.reachable",
                "Destinations are reachable",
                CheckStatus::Skipped,
            ));
        } else {
            for destination in &config.destinations {
                if !destination.enabled {
                    continue;
                }
                let id = format!("dest.reachable.{}", destination.id);
                match &destination.kind {
                    DestinationKind::LocalMirror { path }
                    | DestinationKind::LocalRepository { path }
                    | DestinationKind::OneDrive { path, .. } => {
                        let exists = path.exists();
                        let mut c = check(
                            &id,
                            &format!("\"{}\" is reachable", destination.name),
                            if exists { CheckStatus::Pass } else { CheckStatus::Fail },
                        );
                        if !exists {
                            c.hint = Some(
                                "The folder is missing. Reconnect the drive, or point the \
                                 destination somewhere else."
                                    .into(),
                            );
                        }
                        checks.push(c);
                    }
                    DestinationKind::S3 { .. } | DestinationKind::GoogleDrive { .. } => {
                        // A network round trip per destination would make
                        // `doctor` take minutes on a laptop with a dozen
                        // buckets. `dest.test` is the deliberate, per
                        // destination version of this check.
                        checks.push(check(
                            &id,
                            &format!("\"{}\" is reachable", destination.name),
                            CheckStatus::Skipped,
                        ));
                    }
                }
            }
        }

        // service and autostart
        let service = self.runtime.service_status();
        let mut svc = check(
            "service.healthy",
            "The background service is healthy",
            match (service.installed, service.state) {
                (false, _) => CheckStatus::Skipped,
                (true, platform::ServiceState::Running) => CheckStatus::Pass,
                _ => CheckStatus::Fail,
            },
        );
        svc.detail = service.detail.clone();
        checks.push(svc);

        // Can a notification actually reach anybody?
        //
        // Every alert superbackup raises — a failed job, a locked vault
        // blocking a schedule — goes through this, and on Windows an
        // unregistered application's toasts are attributed to whatever process
        // raised them and are easy not to see at all. Both alerts existed and
        // worked and could reach nobody, which is indistinguishable from not
        // having them.
        {
            let registration = platform::notify::toast_registration();
            let mut c = check(
                "notifications.deliverable",
                "Notifications can reach you",
                if registration.registered { CheckStatus::Pass } else { CheckStatus::Warn },
            );
            c.detail = registration.warning.clone().or_else(|| {
                // Say what is being held and why, when something is. A person
                // who has just tested notifications during a game should be
                // told that is why nothing appeared.
                platform::attention::attention()
                    .reason()
                    .map(|r| format!("Notifications are being held because {}.", r.describe()))
            });
            checks.push(c);
        }

        let autostart_spec = platform::autostart::AutostartSpec::current().ok();
        if let Some(spec) = &autostart_spec {
            let status = platform::autostart::status(spec).ok();
            // Against the setting, not only against the executable's path.
            //
            // `needs_repair` covers an entry that exists and points somewhere
            // wrong. It says nothing about an entry that is simply not there,
            // which is indistinguishable from "the user turned it off" unless
            // the setting is consulted — and it was not. A configuration saying
            // `start_at_login: true` with no entry on the machine passed this
            // check while superbackup silently never started.
            let wanted = self.config().await.settings.start_at_login;
            let missing = wanted
                && status.as_ref().is_some_and(|s| {
                    matches!(s.state, platform::autostart::AutostartState::Disabled)
                });
            let needs_repair =
                missing || status.as_ref().map(|s| s.state.needs_repair()).unwrap_or(false);
            let mut c = check(
                "autostart.healthy",
                "Start at login is set up the way settings say",
                if needs_repair { CheckStatus::Warn } else { CheckStatus::Pass },
            );
            if missing {
                c.detail = Some(
                    "Start at login is switched on in settings, but this machine has no entry                      for it, so superbackup does not start by itself."
                        .to_string(),
                );
            }
            // A throwaway copy reports and never repairs: the entry it would
            // write is the machine's, and would name a test binary.
            let throwaway = super::throwaway_copy(&self.runtime.paths);
            let fix = fix && throwaway.is_none();
            c.fixable = needs_repair && throwaway.is_none();
            if missing && fix {
                match platform::autostart::enable(spec) {
                    Ok(()) => {
                        fixed.push("autostart.healthy".to_string());
                        c.status = CheckStatus::Pass;
                        c.fixable = false;
                        c.detail = Some("Start at login was set up.".to_string());
                    }
                    Err(e) => c.detail = Some(e.to_string()),
                }
            } else if needs_repair && fix {
                match platform::autostart::heal(spec) {
                    Ok(Some(event)) => {
                        self.runtime.record_event(event);
                        fixed.push("autostart.healthy".to_string());
                        c.status = CheckStatus::Pass;
                        c.fixable = false;
                    }
                    Ok(None) => {}
                    Err(e) => c.detail = Some(e.to_string()),
                }
            }
            checks.push(c);
        }

        // Container engines and WSL: what was found, what answers, and —
        // when this is a service account that cannot see the user's — that.
        // None of these can fail the run.
        checks.extend(self.runtime.containers.doctor_checks().await);
        // And whether a backup that never finished still owes something a
        // start. The fix is the same recovery the daemon runs when it starts.
        let (journal, repaired) = super::container_backup::doctor_check(&self.runtime, fix).await;
        if repaired {
            fixed.push(journal.id.clone());
        }
        checks.push(journal);
        // And whether a restore that never finished left something half
        // made. The fix removes only what the engine confirms is that
        // restore's own.
        let (left, cleaned) = super::container_restore::doctor_check(&self.runtime, fix).await;
        if cleaned {
            fixed.push(left.id.clone());
        }
        checks.push(left);

        // Warnings do not clear `ok`; only failures do.
        let ok = !checks.iter().any(|c| c.status == CheckStatus::Fail);
        Ok(DoctorReply { ok, checks, fixed })
    }

    /// Everything the Settings screen needs to let a user satisfy themselves
    /// that kopia works, including the raw output of running it.
    ///
    /// Discovery is re-run rather than served from the cached
    /// [`KopiaBinary`](superbackup_core::kopia::KopiaBinary) the daemon found
    /// at startup. A cached answer says what was true when the process
    /// started, possibly days ago and possibly before an antivirus quarantined
    /// the file; the whole point of this command is to answer "is it working
    /// *now*".
    async fn kopia_probe(
        &self,
        _ctx: &RequestContext,
        destination: Option<String>,
        check_for_update: bool,
    ) -> Result<KopiaProbeReply> {
        use superbackup_core::kopia::{configured_floor, KopiaBinary, KopiaInstaller};

        let config = self.config().await;
        let settings = config.settings.clone();
        let paths = &self.runtime.paths;
        let managed_path = paths.bundled_kopia();

        let resolved = KopiaBinary::discover(&settings, paths).await;
        let (path, provenance, version, banner, detail) = match &resolved {
            Ok(binary) => (
                Some(binary.path().display().to_string()),
                provenance_of(binary.source()),
                Some(binary.version().to_string()),
                Some(binary.banner().to_string()),
                None,
            ),
            Err(e) => (None, KopiaProvenance::None, None, None, Some(e.to_string())),
        };

        let mut invocations = Vec::new();
        let run_ctx = RunContext::new();
        if let Ok(binary) = &resolved {
            invocations.push(invocation(
                superbackup_core::kopia::version_invocation(binary.path(), &run_ctx).await,
            ));
        } else {
            invocations.push(invocation(superbackup_core::kopia::RawInvocation::not_attempted(
                "--version",
                detail.clone().unwrap_or_else(|| "no kopia executable was found".into()),
            )));
        }

        // The repository half, when a destination was named. It needs the
        // vault, so a locked one is reported as a not-attempted invocation
        // rather than failing the whole command — the version half is still
        // worth having.
        if let Some(needle) = &destination {
            invocations.push(invocation(self.status_invocation(needle, &run_ctx).await));
        }

        let installer = KopiaInstaller::new(paths).ok();
        let managed_version = match &installer {
            Some(i) => i.installed_version().await.map(|v| v.to_string()),
            None => None,
        };
        let (update_available, update_summary) = match (&installer, check_for_update) {
            (Some(i), true) => {
                let check = i.check_for_update(&settings, Utc::now()).await;
                (check.available_version().map(|v| v.to_string()), Some(check.summary()))
            }
            _ => (None, None),
        };

        Ok(KopiaProbeReply {
            path,
            provenance,
            version,
            banner,
            routes: discovery_routes(&settings, paths, provenance),
            managed_path: managed_path.display().to_string(),
            managed_version,
            update_policy: update_policy_wire(settings.kopia.auto_update).to_string(),
            update_available,
            update_summary,
            minimum_version: configured_floor(&settings).to_string(),
            invocations,
            detail,
        })
    }

    // -- jobs -------------------------------------------------------------

    async fn list_jobs(&self, _ctx: &RequestContext, include_disabled: bool) -> Result<JobsReply> {
        let config = self.config().await;
        let jobs = config.jobs.iter().filter(|j| include_disabled || j.enabled).cloned().collect();
        Ok(JobsReply { jobs })
    }

    async fn get_job(&self, _ctx: &RequestContext, job: String) -> Result<JobReply> {
        let config = self.config().await;
        Ok(JobReply { job: Box::new(resolve_job(&config, &job)?.clone()) })
    }

    async fn create_job(&self, _ctx: &RequestContext, job: Box<Job>) -> Result<JobReply> {
        let mut created = *job;
        // The daemon assigns the id, whatever the client sent: a client that
        // could choose ids could overwrite a job by guessing one.
        created.id = Uuid::new_v4();
        created.created_at = Utc::now();
        let name = created.name.clone();
        let id = created.id;
        let stored = created.clone();
        self.commit(move |config| {
            if config.jobs.iter().any(|j| j.name.eq_ignore_ascii_case(&stored.name)) {
                return Err(Error::Validation(format!(
                    "a job called \"{}\" already exists",
                    stored.name
                )));
            }
            config.jobs.push(stored);
            Ok(())
        })
        .await?;
        self.runtime.record_event(
            Event::info("job.created", format!("Job \"{name}\" was created.")).with_job(id),
        );
        let config = self.config().await;
        Ok(JobReply {
            job: Box::new(
                config.job(&id).cloned().ok_or_else(|| Error::JobNotFound(id.to_string()))?,
            ),
        })
    }

    async fn update_job(&self, _ctx: &RequestContext, job: Box<Job>) -> Result<JobReply> {
        let replacement = *job;
        let id = replacement.id;
        let name = replacement.name.clone();
        let stored = replacement.clone();
        self.commit(move |config| {
            let slot = config
                .jobs
                .iter_mut()
                .find(|j| j.id == stored.id)
                .ok_or_else(|| Error::JobNotFound(stored.id.to_string()))?;
            // `created_at` is history, not intent: a client that round-trips a
            // job must not be able to rewrite when it was made.
            let created_at = slot.created_at;
            *slot = stored;
            slot.created_at = created_at;
            Ok(())
        })
        .await?;
        self.runtime.record_event(
            Event::info("job.updated", format!("Job \"{name}\" was updated.")).with_job(id),
        );
        let config = self.config().await;
        Ok(JobReply {
            job: Box::new(
                config.job(&id).cloned().ok_or_else(|| Error::JobNotFound(id.to_string()))?,
            ),
        })
    }

    async fn delete_job(&self, _ctx: &RequestContext, job: String) -> Result<AckReply> {
        let config = self.config().await;
        let target = resolve_job(&config, &job)?.clone();
        // Stopping first, so a job cannot be deleted out from under a run that
        // is still writing to a repository.
        if let Some(scheduler) = self.runtime.scheduler() {
            let _ = scheduler.cancel_job(target.id);
        }
        let id = target.id;
        self.commit(move |config| {
            config.jobs.retain(|j| j.id != id);
            Ok(())
        })
        .await?;
        self.runtime.record_event(Event::info(
            "job.deleted",
            format!("Job \"{}\" was deleted. Its snapshots were kept.", target.name),
        ));
        Ok(AckReply {})
    }

    async fn set_job_enabled(
        &self,
        _ctx: &RequestContext,
        job: String,
        enabled: bool,
    ) -> Result<JobReply> {
        let config = self.config().await;
        let id = resolve_job(&config, &job)?.id;
        self.commit(move |config| {
            let slot = config.job_mut(&id).ok_or_else(|| Error::JobNotFound(id.to_string()))?;
            slot.enabled = enabled;
            Ok(())
        })
        .await?;
        let config = self.config().await;
        let updated = config.job(&id).cloned().ok_or_else(|| Error::JobNotFound(id.to_string()))?;
        self.runtime.record_event(
            Event::info(
                "job.enabled",
                format!(
                    "Job \"{}\" was {}.",
                    updated.name,
                    if enabled { "enabled" } else { "disabled" }
                ),
            )
            .with_job(id),
        );
        Ok(JobReply { job: Box::new(updated) })
    }

    async fn run_job(
        &self,
        _ctx: &RequestContext,
        job: String,
        dry_run: bool,
    ) -> Result<StartedReply> {
        let config = self.config().await;
        let target = resolve_job(&config, &job)?.clone();
        if self.runtime.store.lock().await.is_locked() {
            return Err(Error::Locked);
        }

        if dry_run && target.content.interrupts_services() {
            // Said here, before a run exists, so the person asking gets the
            // answer and the way forward as the reply and not as a failed
            // run to go and read.
            let plan = match target.content {
                JobContent::Wsl => "wsl plan",
                _ => "containers plan",
            };
            return Err(Error::Validation(format!(
                "A {} backup cannot be rehearsed: preparing it is the part that stops things. \
                 Ask for its plan instead (`superbackup {plan} {}`), which says what would be \
                 stopped and for how long without touching anything.",
                target.content.noun(),
                target.name
            )));
        }
        if dry_run {
            return super::dryrun::start(&self.runtime, target).await;
        }

        let scheduler = self.runtime.require_scheduler()?;
        let run_id = scheduler.run_now(target.id, Trigger::Manual).await?;

        // A queued-but-not-started run is a normal answer, not a failure: it
        // means `max_parallel_jobs` is already satisfied.
        let status = scheduler.status().await.ok();
        let started =
            status.as_ref().map(|s| s.running.values().any(|r| *r == run_id)).unwrap_or(true);
        let note = (!started).then(|| {
            "Queued behind another backup; it will start when a slot frees up.".to_string()
        });
        Ok(StartedReply { run_id, started, note })
    }

    async fn stop_run(&self, _ctx: &RequestContext, run_id: Uuid) -> Result<StoppedReply> {
        // Idempotent by contract: stopping a run that already finished is a
        // success with an empty list, not an error.
        // A containers or WSL restore is not a run of a job, so the
        // scheduler does not know it; it has a stop of its own.
        if self.runtime.containers.stop_restore(&run_id) {
            return Ok(StoppedReply { stopped: vec![run_id] });
        }
        let Some(job_id) = self.runtime.job_for_run(&run_id) else {
            return Ok(StoppedReply { stopped: vec![] });
        };
        let scheduler = self.runtime.require_scheduler()?;
        scheduler.cancel_job(job_id)?;
        Ok(StoppedReply { stopped: vec![run_id] })
    }

    async fn stop_all_runs(&self, _ctx: &RequestContext) -> Result<StoppedReply> {
        let runs = self.runtime.active_runs();
        let scheduler = self.runtime.require_scheduler()?;
        // Restores first: "stop everything" means them too.
        let mut stopped = self.runtime.containers.stop_restores();
        for run in runs {
            if scheduler.cancel_job(run.job_id).is_ok() {
                stopped.push(run.run_id);
            }
        }
        Ok(StoppedReply { stopped })
    }

    async fn job_history(
        &self,
        _ctx: &RequestContext,
        job: Option<String>,
        limit: u32,
    ) -> Result<RunsReply> {
        let filter = match &job {
            Some(needle) => {
                let config = self.config().await;
                Some(resolve_job(&config, needle)?.id)
            }
            None => None,
        };
        // 0 means "the daemon's own cap"; anything larger is clamped rather
        // than refused, so a client asking for a million gets two hundred.
        let cap = if limit == 0 {
            superbackup_core::state::MAX_HISTORY
        } else {
            (limit as usize).min(superbackup_core::state::MAX_HISTORY)
        };
        let persisted = self.runtime.persisted.lock().await;
        let runs = persisted
            .history
            .iter()
            .filter(|r| filter.is_none_or(|id| r.job_id == id))
            .take(cap)
            .cloned()
            .collect();
        Ok(RunsReply { runs })
    }

    // -- destinations -----------------------------------------------------

    async fn list_destinations(&self, _ctx: &RequestContext) -> Result<DestinationsReply> {
        Ok(DestinationsReply { destinations: self.config().await.destinations })
    }

    async fn get_destination(
        &self,
        _ctx: &RequestContext,
        destination: String,
    ) -> Result<DestinationReply> {
        let config = self.config().await;
        Ok(DestinationReply {
            destination: Box::new(resolve_destination(&config, &destination)?.clone()),
        })
    }

    async fn create_destination(
        &self,
        _ctx: &RequestContext,
        destination: Box<Destination>,
    ) -> Result<DestinationReply> {
        let mut created = *destination;
        created.id = Uuid::new_v4();
        created.created_at = Utc::now();
        // A replica has no key of its own, and must not be given one.
        //
        // It is a copy of another repository: it opens with that repository's
        // passphrase and its encryption settings, and the configuration is
        // invalid while it carries either. But a replica *is* a repository, so
        // the test below was true for one and a passphrase was minted, stored
        // and pointed at — and the save then failed validation, every time,
        // with a message about a destination that "cannot have its own".
        //
        // `update_destination` has reasoned this out for a while and does the
        // same thing when an existing destination becomes a replica. Creating
        // one never did, so a copy-to destination could be made by editing a
        // destination that already existed and never added as a new one.
        if created.replicate_from.is_some() {
            created.passphrase_ref = None;
            created.encryption = None;
        }

        // The passphrase, and only then the handle that names it.
        //
        // This used to mint the handle on its own, with a comment explaining
        // that a generated passphrase "needs a handle before anything can
        // store one against it" — and nothing ever did. Every repository
        // destination was therefore written with a `passphrase_ref` pointing
        // at a vault entry that did not exist, and every operation needing it
        // failed with "the vault has no entry for repo-passphrase:…": creating
        // the repository, verifying it, restoring from it. A reference that
        // resolves to nothing is worse than no reference, because the rest of
        // the application reads it as "this is set up".
        //
        // So the secret is generated and stored first, and the handle is
        // written only once it points at something real.
        if created.replicate_from.is_none()
            && created.kind.is_repository()
            && created.passphrase_ref.is_none()
        {
            let source = created
                .encryption
                .as_ref()
                .map(|e| e.passphrase_source)
                .unwrap_or(superbackup_core::model::PassphraseSource::Generated);
            match source {
                // Derived from the master key on demand; there is nothing to
                // store and nothing to point at.
                superbackup_core::model::PassphraseSource::DerivedFromMaster => {}
                superbackup_core::model::PassphraseSource::Generated => {
                    self.require_unlocked().await?;
                    let passphrase = superbackup_core::crypto::generate_passphrase()?;
                    let handle = SecretRef::new("repo-passphrase", &created.id);
                    let mut store = self.runtime.store.lock().await;
                    store.put_secret(handle.clone(), passphrase)?;
                    drop(store);
                    created.passphrase_ref = Some(handle);
                }
                // The user supplies this one. No handle is written until they
                // have, because a handle is what tells the rest of the
                // application the passphrase exists.
                superbackup_core::model::PassphraseSource::UserSupplied => {}
            }
        }
        let id = created.id;
        let name = created.name.clone();
        let stored = created.clone();
        self.commit(move |config| {
            if config.destinations.iter().any(|d| d.name.eq_ignore_ascii_case(&stored.name)) {
                return Err(Error::Validation(format!(
                    "a destination called \"{}\" already exists",
                    stored.name
                )));
            }
            config.destinations.push(stored);
            Ok(())
        })
        .await?;
        self.runtime.record_event(
            Event::info("dest.created", format!("Destination \"{name}\" was added."))
                .with_destination(id),
        );
        let config = self.config().await;
        Ok(DestinationReply {
            destination: Box::new(config.destination(&id).cloned().ok_or_else(|| {
                Error::Validation(format!("destination {id} vanished during creation"))
            })?),
        })
    }

    async fn update_destination(
        &self,
        _ctx: &RequestContext,
        destination: Box<Destination>,
    ) -> Result<DestinationReply> {
        let replacement = *destination;
        let id = replacement.id;
        let name = replacement.name.clone();
        let stored = replacement.clone();
        self.commit(move |config| {
            let slot =
                config.destinations.iter_mut().find(|d| d.id == stored.id).ok_or_else(|| {
                    Error::Validation(format!("no destination with id {}", stored.id))
                })?;
            let created_at = slot.created_at;
            // The passphrase handle is not the client's to *repoint*: aiming
            // it at another destination's secret would open the wrong
            // repository, or silently orphan this one's key.
            //
            // Clearing it is different, and is the one change a client may
            // legitimately make: a destination that becomes a copy of another
            // has no key of its own — it opens with its source's — and the
            // configuration is invalid while it still carries one. Preserving
            // the handle unconditionally made "copy this from that" impossible
            // to save at all: the editor dropped the handle, this put it back,
            // and validation then rejected the result.
            let becoming_a_replica = stored.replicate_from.is_some();
            let passphrase_ref =
                if becoming_a_replica { None } else { slot.passphrase_ref.clone() };
            *slot = stored;
            slot.created_at = created_at;
            slot.passphrase_ref = passphrase_ref;
            if becoming_a_replica {
                // Same reasoning: the settings are the source's too.
                slot.encryption = None;
            }
            Ok(())
        })
        .await?;
        // Configuration changes belong in Activity too. Only backup runs were
        // recorded, so the log could not answer "when did this destination
        // change?" — which is the question asked right after a backup starts
        // going somewhere unexpected.
        self.runtime.record_event(
            Event::info("dest.updated", format!("Destination \"{name}\" was changed."))
                .with_destination(id),
        );
        let config = self.config().await;
        Ok(DestinationReply {
            destination: Box::new(config.destination(&id).cloned().ok_or_else(|| {
                Error::Validation(format!("destination {id} vanished during update"))
            })?),
        })
    }

    /// Erase the repository at a destination so the location can be reused.
    ///
    /// This destroys backups, so it is fenced three ways: the caller must type
    /// the destination's name back, only the destination's own folder or key
    /// prefix is touched, and the whole thing is recorded as an event.
    ///
    /// When the location *cannot* be emptied — an S3 bucket under Object Lock
    /// in compliance mode will refuse every delete until retention expires, by
    /// design and for everyone — this does not simply fail. Failing would
    /// leave the user with a destination that can never become a copy and
    /// nothing to do about it. Instead it comes back with a prefix that is
    /// free, and the exact location to remove by hand if the old data really
    /// has to go.
    async fn git_inventory(
        &self,
        _ctx: &RequestContext,
        job: Option<String>,
        check_remotes: bool,
        max_depth: Option<u32>,
    ) -> Result<GitInventoryReply> {
        let config = self.config().await;
        let roots = git_roots(&config, job.as_deref())?;
        let options = superbackup_core::git::ScanOptions {
            check_remotes,
            // Clamped rather than trusted. Depth is exponential in a source
            // tree, and a client asking for 40 would turn a scan into a walk
            // of the whole drive.
            max_depth: max_depth.unwrap_or(4).clamp(1, 8) as usize,
            ..Default::default()
        };
        let mut inventory = superbackup_core::git::inventory(&roots, &options).await?;

        // The scan reads git and knows nothing about what the user has said.
        // Marking is applied here, and the list re-sorted, because a
        // repository that has just been marked external must stop appearing
        // among the ones holding work at risk — which is the entire effect the
        // setting is supposed to have.
        let external = &config.settings.external_git_repos;
        if !external.is_empty() {
            for repo in &mut inventory.repos {
                repo.external = external.iter().any(|p| same_folder(p, &repo.path));
            }
            inventory.repos.sort_by_key(|r| (r.state(), r.name.to_lowercase()));
        }
        Ok(GitInventoryReply { inventory: Box::new(inventory) })
    }

    async fn git_pull(&self, _ctx: &RequestContext, path: String) -> Result<GitActionReply> {
        let path = self.git_target(&path).await?;
        let outcome = superbackup_core::git::pull(&path).await?;
        self.record_git(&outcome);
        Ok(GitActionReply { outcome })
    }

    async fn git_commit(
        &self,
        _ctx: &RequestContext,
        path: String,
        message: String,
        include_untracked: bool,
    ) -> Result<GitActionReply> {
        let path = self.git_target(&path).await?;
        let outcome = superbackup_core::git::commit(&path, &message, include_untracked).await?;
        self.record_git(&outcome);
        Ok(GitActionReply { outcome })
    }

    async fn git_push(&self, _ctx: &RequestContext, path: String) -> Result<GitActionReply> {
        let path = self.git_target(&path).await?;
        let outcome = superbackup_core::git::push(&path).await?;
        self.record_git(&outcome);
        Ok(GitActionReply { outcome })
    }

    async fn git_set_external(
        &self,
        _ctx: &RequestContext,
        path: String,
        external: bool,
    ) -> Result<GitActionReply> {
        let target = self.git_target(&path).await?;
        let marked = target.clone();
        self.commit(move |config| {
            let list = &mut config.settings.external_git_repos;
            list.retain(|p| !same_folder(p, &marked));
            if external {
                list.push(marked.clone());
            }
            Ok(())
        })
        .await?;

        let outcome = superbackup_core::git::ActionOutcome {
            path: target.clone(),
            action: "set_external".into(),
            ok: true,
            detail: if external {
                format!(
                    "{} is marked as somebody else's code. It is still backed up; it is no \
                     longer counted as work you could lose.",
                    target.display()
                )
            } else {
                format!("{} counts as your own work again.", target.display())
            },
        };
        self.record_git(&outcome);
        Ok(GitActionReply { outcome })
    }

    async fn git_read_document(
        &self,
        _ctx: &RequestContext,
        path: String,
        document: String,
    ) -> Result<DocumentReply> {
        /// A document longer than this is not being read on a panel; the
        /// beginning of it plus a note is more useful than a wall.
        const MAX_BYTES: usize = 512 * 1024;

        let root = self.git_target(&path).await?;

        // Bounded by *name* as well as by location. This reads a file the
        // caller names, so the file name is attacker-controlled input: a
        // `document` of `../../../.ssh/id_rsa` inside a folder that is
        // legitimately a job source would otherwise be read and returned. The
        // name must be one of the four this feature is for, in the root, with
        // no path separators in it at all.
        if document.contains('/') || document.contains('\\') || document.contains("..") {
            return Err(Error::Validation(
                "a document is a file name in the repository root, not a path".into(),
            ));
        }
        let stem = document
            .rsplit_once('.')
            .map(|(stem, _)| stem)
            .unwrap_or(&document)
            .to_ascii_uppercase();
        if !superbackup_core::git::parse::DOCUMENTS.contains(&stem.as_str()) {
            return Err(Error::Validation(format!(
                "only a repository's own README, CHANGELOG, LICENSE or CONTRIBUTING can be read \
                 here, and \"{document}\" is none of them"
            )));
        }

        let file = root.join(&document);
        let bytes = tokio::fs::read(&file)
            .await
            .map_err(|e| Error::io(format!("reading {}", file.display()), e))?;
        let truncated = bytes.len() > MAX_BYTES;
        let slice = if truncated { &bytes[..MAX_BYTES] } else { &bytes[..] };
        // Lossy rather than a refusal: a document with one stray byte in it is
        // still worth reading, and this is not parsing, it is displaying.
        let content = String::from_utf8_lossy(slice).into_owned();

        Ok(DocumentReply { name: document, path: file.display().to_string(), content, truncated })
    }

    async fn credential_list(&self, _ctx: &RequestContext) -> Result<CredentialsReply> {
        let config = self.config().await;
        let settings = &config.settings;
        // Discovery reads the filesystem, so it runs off the async thread.
        let mut credentials =
            tokio::task::spawn_blocking(superbackup_core::credentials::Credential::discover)
                .await
                .map_err(|e| Error::Internal(format!("looking for keys did not finish: {e}")))?;

        for credential in &mut credentials {
            let path = std::path::PathBuf::from(&credential.id);
            credential.backed_up = settings.backed_up_keys.iter().any(|p| p == &path);
            credential.synced = settings.synced_keys.iter().any(|p| p == &path);
        }
        Ok(CredentialsReply {
            credentials,
            sync_folder: settings.key_sync_folder.as_ref().map(|p| p.display().to_string()),
        })
    }

    async fn credential_set_role(
        &self,
        _ctx: &RequestContext,
        path: String,
        backed_up: bool,
        synced: bool,
    ) -> Result<AckReply> {
        // The path has to name a key this machine actually has. Otherwise the
        // configuration accumulates entries for files that do not exist, and
        // the key backup silently protects nothing.
        let target = std::path::PathBuf::from(&path);
        let known = tokio::task::spawn_blocking(superbackup_core::credentials::ssh::discover)
            .await
            .map_err(|e| Error::Internal(format!("looking for keys did not finish: {e}")))?;
        if !known.iter().any(|k| k.private_path == target) {
            return Err(Error::Validation(format!(
                "{path} is not one of the keys found in this machine's key folder"
            )));
        }

        let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(path);
        self.commit(move |config| {
            let settings = &mut config.settings;
            settings.backed_up_keys.retain(|p| p != &target);
            settings.synced_keys.retain(|p| p != &target);
            if backed_up {
                settings.backed_up_keys.push(target.clone());
            }
            if synced {
                settings.synced_keys.push(target.clone());
            }
            Ok(())
        })
        .await?;

        self.runtime.record_event(Event::info(
            "cred.role",
            format!(
                "{name}: {}",
                match (backed_up, synced) {
                    (true, true) => "backed up and shared with your other machines",
                    (true, false) => "backed up",
                    (false, true) => "shared with your other machines",
                    (false, false) => "no longer backed up or shared",
                }
            ),
        ));
        Ok(AckReply {})
    }

    async fn credential_seal_keys(
        &self,
        _ctx: &RequestContext,
        folder: String,
        passphrase: SecretString,
    ) -> Result<KeyBundleReply> {
        self.require_unlocked().await?;
        let passphrase = self.verified_master(passphrase).await?;
        let config = self.config().await;
        let keys = config.settings.synced_keys.clone();
        if keys.is_empty() {
            return Err(Error::Validation(
                "no keys are marked for sharing. Mark one on the Credentials page first.".into(),
            ));
        }

        let folder = std::path::PathBuf::from(folder.trim());
        if !folder.is_absolute() {
            return Err(Error::Validation("the shared folder must be an absolute path".into()));
        }

        // Every file of every marked pair: the public half travels with the
        // private one, because a key without its `.pub` is a key ssh can still
        // use and a person cannot identify.
        let mut paths = Vec::new();
        for key in &keys {
            paths.push(key.clone());
            let public = key.with_extension("pub");
            if public.is_file() {
                paths.push(public);
            }
        }

        let machine = config.machine.label.clone();
        let bundle = tokio::task::spawn_blocking(move || {
            superbackup_core::credentials::KeyBundle::gather(&machine, &paths)
        })
        .await
        .map_err(|e| Error::Internal(format!("reading the keys did not finish: {e}")))??;

        let names: Vec<String> = bundle.files.iter().map(|f| f.name.clone()).collect();
        let sealed = bundle.seal(&passphrase)?;
        let target = folder.join(superbackup_core::credentials::BUNDLE_FILE);
        tokio::fs::create_dir_all(&folder)
            .await
            .map_err(|e| Error::io(format!("creating {}", folder.display()), e))?;
        superbackup_core::paths::write_atomic(&target, &sealed)?;

        self.runtime.record_event(Event::info(
            "cred.sealed",
            format!(
                "{} key files were sealed into {}. The bundle is encrypted under the master \
                 passphrase; the folder holds no usable key.",
                names.len(),
                target.display()
            ),
        ));
        Ok(KeyBundleReply {
            path: target.display().to_string(),
            files: names,
            from_machine: None,
            skipped: Vec::new(),
        })
    }

    async fn credential_unseal_keys(
        &self,
        _ctx: &RequestContext,
        folder: String,
        overwrite: bool,
        passphrase: SecretString,
    ) -> Result<KeyBundleReply> {
        self.require_unlocked().await?;
        let passphrase = self.verified_master(passphrase).await?;
        let folder = std::path::PathBuf::from(folder.trim());
        let source = folder.join(superbackup_core::credentials::BUNDLE_FILE);
        let sealed = tokio::fs::read(&source)
            .await
            .map_err(|e| Error::io(format!("reading {}", source.display()), e))?;

        let bundle = superbackup_core::credentials::KeyBundle::unseal(&sealed, &passphrase)?;
        let from_machine = bundle.machine.clone();
        let all: Vec<String> = bundle.files.iter().map(|f| f.name.clone()).collect();

        let Some(ssh) = superbackup_core::credentials::ssh::ssh_dir() else {
            return Err(Error::Config("this account has no home directory".into()));
        };
        let written = tokio::task::spawn_blocking(move || bundle.write_into(&ssh, overwrite))
            .await
            .map_err(|e| Error::Internal(format!("writing the keys did not finish: {e}")))??;

        let skipped: Vec<String> = all.into_iter().filter(|name| !written.contains(name)).collect();
        self.runtime.record_event(Event::info(
            "cred.unsealed",
            format!(
                "{} key files from \"{from_machine}\" were written into this machine's key \
                 folder{}.",
                written.len(),
                if skipped.is_empty() {
                    String::new()
                } else {
                    format!("; {} already existed and were left alone", skipped.len())
                }
            ),
        ));
        Ok(KeyBundleReply {
            path: source.display().to_string(),
            files: written,
            from_machine: Some(from_machine),
            skipped,
        })
    }

    async fn git_init(
        &self,
        _ctx: &RequestContext,
        path: String,
        branch: String,
        message: Option<String>,
    ) -> Result<GitActionReply> {
        let target = self.git_target(&path).await?;
        let outcome =
            superbackup_core::git::init_repository(&target, message.as_deref(), &branch).await?;
        self.record_git(&outcome);
        Ok(GitActionReply { outcome })
    }

    async fn git_add_remote(
        &self,
        _ctx: &RequestContext,
        path: String,
        name: String,
        url: String,
    ) -> Result<GitActionReply> {
        let target = self.git_target(&path).await?;
        let outcome = superbackup_core::git::add_remote(&target, &name, &url).await?;
        self.record_git(&outcome);
        Ok(GitActionReply { outcome })
    }
    async fn git_clients(&self, _ctx: &RequestContext) -> Result<GitClientsReply> {
        use superbackup_core::git::forge::Client;
        Ok(GitClientsReply {
            clients: Client::ALL
                .into_iter()
                .map(|client| {
                    let path = client.locate();
                    superbackup_core::ipc::protocol::GitClientInfo {
                        client: client.program().to_string(),
                        title: client.title().to_string(),
                        forge: client.forge().label().to_string(),
                        installed: path.is_some(),
                        path: path.map(|p| p.display().to_string()),
                        how_to_get: client.how_to_get().to_string(),
                    }
                })
                .collect(),
        })
    }

    async fn git_create_remote(
        &self,
        _ctx: &RequestContext,
        path: String,
        name: String,
        owner: Option<String>,
        private: bool,
        description: Option<String>,
        credential: Option<String>,
        client: Option<String>,
        host: Option<String>,
    ) -> Result<GitCreatedReply> {
        use superbackup_core::git::forge::Client;

        self.require_unlocked().await?;
        let target = self.git_target(&path).await?;
        let repo = superbackup_core::git::forge::NewRepo { name, owner, description, private };
        repo.validate()?;

        if credential.is_some() {
            return Err(Error::Validation(
                "creating a repository with a stored token is not wired up in this build. Sign                  in with the forge's own client instead - `gh auth login`, `tea login add` or                  `glab auth login` - and superbackup will borrow that, which is better anyway:                  it never holds a token of yours."
                    .into(),
            ));
        }

        // Named, or `gh`, which is what every caller before this meant.
        let client = match client.as_deref() {
            None | Some("") | Some("gh") => Client::Gh,
            Some("tea") => Client::Tea,
            Some("glab") => Client::Glab,
            Some(other) => {
                return Err(Error::Validation(format!(
                    "{other:?} is not a forge client superbackup knows. Use `gh` for GitHub,                      `tea` for Gitea or Forgejo, or `glab` for GitLab."
                )))
            }
        };
        let created = superbackup_core::git::forge::create_with_client(
            client,
            &repo,
            host.as_deref().filter(|h| !h.trim().is_empty()),
        )
        .await?;

        // Point the local repository at it, but push nothing: creating an empty
        // repository is reversible in one click and pushing a tree that turned
        // out to hold a .env is not.
        let remote =
            superbackup_core::git::add_remote(&target, "origin", &created.clone_url).await?;
        self.runtime.record_event(Event::info(
            "git.created",
            format!(
                "{} was created on {} and {} now points at it. Nothing has been pushed.",
                created.full_name,
                created.via,
                target.display()
            ),
        ));
        Ok(GitCreatedReply {
            full_name: created.full_name,
            clone_url: created.clone_url,
            web_url: created.web_url,
            private: created.private,
            via: created.via,
            remote_added: remote.ok,
        })
    }

    async fn credential_generate(
        &self,
        _ctx: &RequestContext,
        name: String,
        key_type: String,
        comment: String,
        protect: bool,
    ) -> Result<GeneratedKeyReply> {
        use superbackup_core::credentials::keygen;
        self.require_unlocked().await?;

        let key_type = match key_type.trim().to_ascii_lowercase().as_str() {
            "ed25519" | "" => keygen::KeyType::Ed25519,
            "rsa4096" | "rsa" => keygen::KeyType::Rsa4096,
            other => {
                return Err(Error::Validation(format!(
                    "\"{other}\" is not a key type this makes. Use `ed25519`, or `rsa4096` for a \
                     host too old to accept it."
                )))
            }
        };
        let Some(dir) = superbackup_core::credentials::ssh::ssh_dir() else {
            return Err(Error::Config("this account has no home directory".into()));
        };
        let spec = keygen::NewKey { name, key_type, comment };

        // Generated here rather than typed: a passphrase a person invents for
        // a key they will never type it into is a passphrase they will reuse.
        let passphrase = protect.then(superbackup_core::crypto::generate_passphrase).transpose()?;
        let made = keygen::generate(&dir, &spec, passphrase.as_ref()).await?;

        // Into the vault, keyed by the path so `cred.list` can say which keys
        // superbackup holds a passphrase for. Stored *after* the key exists,
        // so a failed generation leaves no orphan entry claiming otherwise.
        if let Some(passphrase) = &passphrase {
            let handle = key_passphrase_ref(&made.private_path);
            let mut store = self.runtime.store.lock().await;
            store.put_secret(handle, passphrase.clone())?;
        }

        // Worth logging: a key that appears in `~/.ssh` without explanation is
        // exactly the thing a careful person investigates.
        self.runtime.record_event(Event::info(
            "cred.generated",
            format!(
                "A new {} key was created at {}. It has no passphrase, so it can be loaded at \
                 boot without being asked for.",
                key_type.label(),
                made.private_path.display()
            ),
        ));
        Ok(GeneratedKeyReply {
            private_path: made.private_path.display().to_string(),
            public_path: made.public_path.display().to_string(),
            fingerprint: made.fingerprint,
            protected: made.protected,
            // Returned once. It is in the vault as well, but a passphrase kept
            // only inside the thing it protects is a passphrase nobody can
            // reach on the day that thing is what has been lost.
            passphrase: passphrase.as_ref().and_then(|p| p.expose_str().map(str::to_string)),
            public_key: made.public_key,
        })
    }

    async fn credential_agent_status(&self, _ctx: &RequestContext) -> Result<AgentStatusReply> {
        Ok(AgentStatusReply { status: superbackup_core::credentials::agent::status().await })
    }

    async fn credential_agent_add(&self, _ctx: &RequestContext, path: String) -> Result<AckReply> {
        // Must be one of this machine's own keys. The path comes from a
        // client, and `ssh-add` on an arbitrary path would read a file of the
        // caller's choosing with the daemon's privilege.
        let target = std::path::PathBuf::from(&path);
        let known = tokio::task::spawn_blocking(superbackup_core::credentials::ssh::discover)
            .await
            .map_err(|e| Error::Internal(format!("looking for keys did not finish: {e}")))?;
        let Some(key) = known.into_iter().find(|k| k.private_path == target) else {
            return Err(Error::Validation(format!(
                "{path} is not one of the keys found in this machine's key folder"
            )));
        };

        let detail =
            superbackup_core::credentials::agent::add(&key.private_path, key.encrypted).await?;
        self.runtime.record_event(Event::info("cred.agent_add", detail));
        Ok(AckReply {})
    }

    async fn git_gh_plan(&self, _ctx: &RequestContext) -> Result<GhPlanReply> {
        // A PATH walk and a few `is_file` calls, off the runtime thread
        // because it touches the filesystem.
        let plan = tokio::task::spawn_blocking(superbackup_core::git::gh::plan)
            .await
            .map_err(|e| Error::Internal(format!("looking for the GitHub CLI failed: {e}")))?;
        Ok(GhPlanReply { plan })
    }

    async fn git_gh_install(&self, _ctx: &RequestContext) -> Result<AckReply> {
        // No parameters, by design: this installs software, and a function
        // that installs software must not be one a caller can aim.
        let detail = superbackup_core::git::gh::install().await?;
        self.runtime.record_event(Event::info("git.gh_installed", detail));
        Ok(AckReply {})
    }

    async fn credential_agent_remove(
        &self,
        _ctx: &RequestContext,
        path: String,
    ) -> Result<AckReply> {
        // Confined the same way `credential_agent_add` is, and for the same
        // reason: the path comes from a client, and this runs a tool against
        // it with the daemon's privilege.
        //
        // Deliberately *not* requiring the key to still be on disk in the way
        // `add` does — a key whose file has been moved or deleted can still be
        // in the agent, and that is exactly the key somebody most wants out.
        // It must still be one of the keys this machine knows about, so the
        // check is against the key folder's contents by name as well as path.
        let target = std::path::PathBuf::from(&path);
        let known = tokio::task::spawn_blocking(superbackup_core::credentials::ssh::discover)
            .await
            .map_err(|e| Error::Internal(format!("looking for keys did not finish: {e}")))?;
        let recognised = known.iter().any(|k| k.private_path == target)
            || (in_key_folder(&target)
                && target.file_name().map(|n| !n.is_empty()).unwrap_or(false));
        if !recognised {
            return Err(Error::Validation(format!(
                "{path} is not one of the keys in this machine's key folder"
            )));
        }

        let detail = superbackup_core::credentials::agent::remove(&target).await?;
        self.runtime.record_event(Event::info("cred.agent_remove", detail));
        Ok(AckReply {})
    }

    async fn git_trust(&self, _ctx: &RequestContext, path: String) -> Result<GitActionReply> {
        let path = self.git_target(&path).await?;
        let outcome = superbackup_core::git::trust(&path).await?;
        self.record_git(&outcome);
        Ok(GitActionReply { outcome })
    }

    async fn clear_repository(
        &self,
        _ctx: &RequestContext,
        destination: String,
        confirm: String,
        dry_run: bool,
    ) -> Result<ClearedReply> {
        self.require_unlocked().await?;
        let config = self.config().await;
        let target = resolve_destination(&config, &destination)?.clone();

        if confirm.trim() != target.name {
            return Err(Error::Validation(format!(
                "to erase the backups at \"{}\", type its name back exactly. This cannot be \
                 undone.",
                target.name
            )));
        }

        let location = gui_location(&target);
        let outcome = match &target.kind {
            superbackup_core::model::DestinationKind::S3 {
                bucket, prefix, provider_id, ..
            } => {
                let provider = config.provider(provider_id).cloned().ok_or_else(|| {
                    Error::Validation(format!(
                        "\"{}\" names a storage provider that no longer exists",
                        target.name
                    ))
                })?;
                let keys = self.provider_keys(&provider).await?;
                let client = superbackup_core::s3::S3Client::new()?;
                match client.delete_prefix(&provider, &keys, bucket, prefix, dry_run).await {
                    Ok(removal) => ClearedReply {
                        removed: removal.count as u64,
                        location,
                        preserved: Vec::new(),
                        dry_run,
                        sample: removal.keys,
                        blocked: None,
                    },
                    Err(e) => ClearedReply {
                        removed: 0,
                        location: location.clone(),
                        preserved: Vec::new(),
                        dry_run,
                        sample: Vec::new(),
                        blocked: Some(blocked_with_alternative(
                            &e.message(),
                            Some(bucket.clone()),
                            &location,
                            &suggest_free_prefix(prefix),
                        )),
                    },
                }
            }
            _ => {
                let Some(path) = target.kind.local_path() else {
                    return Err(Error::Validation(
                        "a folder mirror holds plain files and has no repository to erase".into(),
                    ));
                };
                match clear_repository_folder(path, dry_run).await {
                    Ok(cleared) => ClearedReply {
                        removed: cleared.removed,
                        location,
                        preserved: cleared.preserved,
                        dry_run,
                        sample: cleared.sample,
                        blocked: None,
                    },
                    // "There is no repository here" is not something a
                    // different folder would fix, so it is an error rather
                    // than a suggestion to move. Only a refusal to delete —
                    // a read-only volume, a file held open — is.
                    Err(e @ Error::Validation(_)) => return Err(e),
                    Err(e) => ClearedReply {
                        removed: 0,
                        location: location.clone(),
                        preserved: Vec::new(),
                        dry_run,
                        sample: Vec::new(),
                        blocked: Some(blocked_with_alternative(
                            &e.to_string(),
                            None,
                            &location,
                            &format!("{}-2", path.display()),
                        )),
                    },
                }
            }
        };

        if outcome.blocked.is_none() {
            self.runtime.record_event(Event::warn(
                "dest.cleared",
                format!(
                    "The repository at \"{}\" was erased ({} items). Any backups it held are \
                     gone.",
                    target.name, outcome.removed
                ),
            ));
        }
        Ok(outcome)
    }

    async fn delete_destination(
        &self,
        _ctx: &RequestContext,
        destination: String,
        force: bool,
    ) -> Result<AckReply> {
        let config = self.config().await;
        let target = resolve_destination(&config, &destination)?.clone();
        let users: Vec<String> =
            config.jobs_using(&target.id).iter().map(|j| j.name.clone()).collect();
        if !users.is_empty() && !force {
            return Err(Error::Validation(format!(
                "\"{}\" is still used by {} ({}). Delete it with force to remove it from those \
                 jobs.",
                target.name,
                users.len(),
                users.join(", ")
            )));
        }
        let id = target.id;
        self.commit(move |config| {
            config.destinations.retain(|d| d.id != id);
            for job in &mut config.jobs {
                job.destination_ids.retain(|d| *d != id);
            }
            Ok(())
        })
        .await?;
        self.runtime.record_event(Event::warn(
            "dest.deleted",
            format!(
                "Destination \"{}\" was removed from the configuration. Its stored data was not \
                 touched.",
                target.name
            ),
        ));
        Ok(AckReply {})
    }

    /// Answer "can I reach this place with these credentials?" — and report
    /// "is there a repository here?" as a separate fact.
    ///
    /// These used to be one answer, and the coupling was backwards. The old
    /// path built a [`superbackup_core::kopia::KopiaDriver`] and asked kopia to
    /// open the repository, which needs the repository encryption key. A
    /// destination that has been added but not yet created has no key, so the
    /// test could not run at all — and a perfectly reachable bucket with
    /// correct credentials reported as *unreachable*, which sends the user to
    /// debug the one thing that was never wrong.
    ///
    /// So reachability is now established without any key at all:
    ///
    /// * S3 — one `ListObjectsV2`, which proves the endpoint resolves, TLS
    ///   succeeds, the credentials are accepted and the bucket exists, plus a
    ///   bounded write probe, because a bucket that cannot be written to fails
    ///   every backup.
    /// * local, OneDrive — the directory probe: exists, and a file can be
    ///   written and removed.
    ///
    /// Whether a repository is present is then answered by *looking for*
    /// kopia's `kopia.repository` format blob, never by opening it. Opening it
    /// is `dest.check_key`'s job and needs the key this deliberately does not
    /// touch.
    async fn test_destination(
        &self,
        _ctx: &RequestContext,
        destination: String,
    ) -> Result<ProbeReply> {
        self.require_unlocked().await?;
        let config = self.config().await;
        let target = resolve_destination(&config, &destination)?.clone();
        let started = std::time::Instant::now();
        let elapsed = || started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;

        if let DestinationKind::S3 { bucket, prefix, .. } = &target.kind {
            let reply = self.probe_s3_destination(&target, bucket, prefix).await;
            if reply.reachable && reply.writable {
                self.mark_destination_verified(target.id).await;
            }
            return Ok(ProbeReply { latency_ms: Some(elapsed()), ..reply });
        }
        if let DestinationKind::GoogleDrive { folder_id, .. } = &target.kind {
            let reply = self.probe_google_destination(&target, folder_id).await;
            if reply.reachable && reply.writable {
                self.mark_destination_verified(target.id).await;
            }
            return Ok(ProbeReply { latency_ms: Some(elapsed()), ..reply });
        }

        let Some(path) = target.kind.local_path().cloned() else {
            return Err(Error::Internal(format!("\"{}\" has no location to test", target.name)));
        };
        let (reachable, writable, problem) = probe_directory(&path).await;

        // A folder mirror is a plain copy and holds no repository, so the
        // question does not apply to it rather than being answered "no".
        let repository_present = if target.kind.is_repository() && reachable {
            Some(
                tokio::task::spawn_blocking(move || {
                    path.join(KOPIA_FORMAT_BLOB_FS).is_file()
                        || path.join(KOPIA_FORMAT_BLOB).is_file()
                })
                .await
                .unwrap_or(false),
            )
        } else {
            None
        };

        let detail =
            match (reachable, writable, repository_present) {
                (true, true, Some(false)) => Some(copy_no_repository_yet(
                    &target.kind,
                    replica_source_name(&config, &target).as_deref(),
                )),
                (true, true, _) => None,
                _ => Some(problem.unwrap_or_else(|| {
                    "The location could not be reached or written to.".to_string()
                })),
            };
        if reachable && writable {
            self.mark_destination_verified(target.id).await;
        }
        Ok(ProbeReply {
            reachable,
            writable,
            latency_ms: Some(elapsed()),
            repository_present,
            detail,
        })
    }

    async fn check_encryption_key(
        &self,
        _ctx: &RequestContext,
        destination: String,
        key: Option<SecretString>,
    ) -> Result<KeyCheckReply> {
        self.require_unlocked().await?;
        let config = self.config().await;
        let target = resolve_destination(&config, &destination)?.clone();
        if !target.kind.is_repository() {
            return Err(Error::Validation(format!(
                "\"{}\" is a folder mirror. It holds plain copies, has no encryption key, and \
                 there is nothing to check.",
                target.name
            )));
        }

        let binary = self.runtime.kopia().ok_or(Error::KopiaMissing)?;
        let candidate = key.map(|k| k.into_secret());
        if candidate.as_ref().is_some_and(|c| c.is_empty()) {
            return Err(Error::Validation("an empty key cannot open a repository".into()));
        }
        let driver = {
            let store = self.runtime.store.lock().await;
            super::executor::build_driver_with(
                &store,
                &self.runtime.paths,
                binary,
                &target,
                candidate,
            )?
        };

        let ctx = RunContext::new();
        let outcome = driver.test_connection(&ctx).await;
        let reply = match outcome {
            Ok(superbackup_core::kopia::ConnectionTest::Connected { status }) => KeyCheckReply {
                destination_id: target.id,
                valid: true,
                no_repository: false,
                repository_id: status.and_then(|s| s.unique_id),
                detail: None,
            },
            // Reachable, but empty. The key is neither right nor wrong, and
            // saying "wrong key" here would send a user hunting for a problem
            // they do not have.
            Ok(superbackup_core::kopia::ConnectionTest::ReachableButEmpty) => KeyCheckReply {
                destination_id: target.id,
                valid: false,
                no_repository: true,
                repository_id: None,
                detail: Some(format!(
                    "The location for \"{}\" is reachable but holds no repository yet, so there \
                     is nothing to check the key against.",
                    target.name
                )),
            },
            Err(e) => KeyCheckReply {
                destination_id: target.id,
                valid: false,
                no_repository: false,
                repository_id: None,
                detail: Some(e.message.clone()),
            },
        };

        // The outcome is worth recording either way: a key that stopped
        // working is the single most important thing that can happen to a
        // backup, and a check that says so should leave a trace.
        self.runtime.record_event(
            Event::new(
                if reply.valid { Severity::Info } else { Severity::Warning },
                "dest.key_checked",
                if reply.valid {
                    format!("The encryption key for \"{}\" opened the repository.", target.name)
                } else if reply.no_repository {
                    format!("\"{}\" holds no repository to check a key against.", target.name)
                } else {
                    format!(
                        "The encryption key offered for \"{}\" did not open the repository.",
                        target.name
                    )
                },
            )
            .with_destination(target.id),
        );
        Ok(reply)
    }

    async fn create_repository(
        &self,
        _ctx: &RequestContext,
        destination: String,
        encryption: Option<EncryptionSettings>,
    ) -> Result<RepositoryReply> {
        self.require_unlocked().await?;

        // Encryption settings belong to the destination, and the driver reads
        // them from it, so an override is stored first and then used.
        if let Some(settings) = encryption {
            let config = self.config().await;
            let id = resolve_destination(&config, &destination)?.id;
            self.commit(move |config| {
                let slot = config
                    .destinations
                    .iter_mut()
                    .find(|d| d.id == id)
                    .ok_or_else(|| Error::Validation(format!("no destination with id {id}")))?;
                slot.encryption = Some(settings);
                Ok(())
            })
            .await?;
        }

        // A repository with a generated passphrase needs one *before* the
        // repository exists, and it must be written to the vault first: a
        // repository whose password is not in the vault is unopenable.
        self.ensure_repository_passphrase(&destination).await?;

        let (target, driver) = self.driver_for(&destination).await?;
        let ctx = RunContext::new();
        let created = match driver.connect_repository(&ctx).await {
            Ok(()) => false,
            Err(e) if e.failure == superbackup_core::kopia::KopiaFailure::RepositoryNotFound => {
                driver.create_repository(&ctx).await.map_err(kopia_to_error)?;
                driver.connect_repository(&ctx).await.map_err(kopia_to_error)?;
                true
            }
            Err(e) => return Err(kopia_to_error(e)),
        };
        let status = driver.repository_status(&ctx).await.ok();
        self.runtime.record_event(
            Event::info(
                if created { "repo.created" } else { "repo.connected" },
                format!(
                    "{} the repository at \"{}\".",
                    if created { "Created" } else { "Connected to" },
                    target.name
                ),
            )
            .with_destination(target.id),
        );
        self.runtime.publish_status().await;
        Ok(RepositoryReply {
            destination_id: target.id,
            connected: true,
            repository_id: status.and_then(|s| s.unique_id),
            created,
        })
    }

    async fn connect_repository(
        &self,
        _ctx: &RequestContext,
        destination: String,
    ) -> Result<RepositoryReply> {
        self.require_unlocked().await?;
        let (target, driver) = self.driver_for(&destination).await?;
        let ctx = RunContext::new();
        driver.connect_repository(&ctx).await.map_err(kopia_to_error)?;
        let status = driver.repository_status(&ctx).await.ok();
        self.runtime.record_event(
            Event::info(
                "repo.connected",
                format!("Connected to the repository at \"{}\".", target.name),
            )
            .with_destination(target.id),
        );
        Ok(RepositoryReply {
            destination_id: target.id,
            connected: true,
            repository_id: status.and_then(|s| s.unique_id),
            created: false,
        })
    }

    async fn disconnect_repository(
        &self,
        _ctx: &RequestContext,
        destination: String,
    ) -> Result<RepositoryReply> {
        let config = self.config().await;
        let target = resolve_destination(&config, &destination)?.clone();
        // Disconnecting must work with a locked vault: it is how a user gets
        // out of trouble, and it needs no secret. Best effort against kopia,
        // then remove the per-destination config file either way.
        if !self.runtime.store.lock().await.is_locked() {
            if let Ok((_, driver)) = self.driver_for(&destination).await {
                let _ = driver.disconnect_repository(&RunContext::new()).await;
            }
        }
        let config_file = self.runtime.paths.kopia_config_for(&target.id);
        if config_file.exists() {
            if let Err(e) = std::fs::remove_file(&config_file) {
                tracing::warn!(error = %e, "could not remove the kopia config file");
            }
        }
        self.runtime.record_event(
            Event::info(
                "repo.disconnected",
                format!("Disconnected from the repository at \"{}\".", target.name),
            )
            .with_destination(target.id),
        );
        Ok(RepositoryReply {
            destination_id: target.id,
            connected: false,
            repository_id: None,
            created: false,
        })
    }

    async fn destination_stats(
        &self,
        _ctx: &RequestContext,
        destination: String,
        refresh: bool,
    ) -> Result<StorageStatsReply> {
        self.require_unlocked().await?;
        let config = self.config().await;
        let target = resolve_destination(&config, &destination)?.clone();

        if !refresh {
            if let Some(cached) = self.runtime.cached_stats(&target.id) {
                return Ok(cached);
            }
        }

        // A folder mirror has no repository to interrogate; the honest answer
        // is the size on disk, which nothing here is willing to walk. Report
        // what is known and no more.
        if !target.kind.is_repository() {
            let reply = StorageStatsReply {
                destination_id: target.id,
                snapshot_count: 0,
                logical_bytes: None,
                stored_bytes: None,
                last_snapshot_at: None,
                computed_at: Utc::now(),
            };
            self.runtime.cache_stats(reply.clone());
            return Ok(reply);
        }

        let (_, driver) = self.driver_ready(&destination).await?;
        let ctx = RunContext::new();
        let snapshots = driver.list_snapshots(None, true, &ctx).await.map_err(kopia_to_error)?;
        let blobs = driver.blob_stats(&ctx).await.ok();
        let logical: u64 =
            snapshots.iter().filter_map(|s| s.totals().map(|(_, bytes)| bytes)).sum();
        let reply = StorageStatsReply {
            destination_id: target.id,
            snapshot_count: snapshots.len() as u64,
            logical_bytes: (logical > 0).then_some(logical),
            stored_bytes: blobs.map(|b| b.total_bytes),
            last_snapshot_at: snapshots.iter().filter_map(|s| s.start_time).max(),
            computed_at: Utc::now(),
        };
        self.runtime.cache_stats(reply.clone());
        Ok(reply)
    }

    // -- providers --------------------------------------------------------

    async fn list_providers(&self, _ctx: &RequestContext) -> Result<ProvidersReply> {
        Ok(ProvidersReply { providers: self.config().await.providers })
    }

    async fn get_provider(&self, _ctx: &RequestContext, provider: String) -> Result<ProviderReply> {
        let config = self.config().await;
        Ok(ProviderReply { provider: Box::new(resolve_provider(&config, &provider)?.clone()) })
    }

    async fn create_provider(
        &self,
        _ctx: &RequestContext,
        provider: Box<StorageProvider>,
    ) -> Result<ProviderReply> {
        let mut created = *provider;
        created.id = Uuid::new_v4();
        created.created_at = Utc::now();
        let name = created.name.clone();
        // Credential handles name the provider that owns them, so they can
        // only be minted once the id is known.
        match &mut created.kind {
            ProviderKind::S3 { credentials, .. } => {
                *credentials = superbackup_core::model::S3Credentials::for_provider(&created.id);
            }
            // A Google account made this way has a client and no sign-in: the
            // handles are minted here and everything a sign-in establishes is
            // cleared, so a client cannot create an account that claims to be
            // signed in. `google.sign_in_start` fills those in, and is the
            // normal way to create one in the first place.
            ProviderKind::GoogleDrive {
                client_id,
                client_secret_ref,
                refresh_token_ref,
                account_email,
                account_name,
                signed_in_at,
                sign_in_expires_at,
            } => {
                superbackup_core::google::check_client_id(client_id)
                    .map_err(|problem| Error::Validation(problem.message().to_string()))?;
                *client_id = client_id.trim().to_string();
                (*client_secret_ref, *refresh_token_ref) =
                    ProviderKind::google_secret_refs(&created.id);
                *account_email = None;
                *account_name = None;
                *signed_in_at = None;
                *sign_in_expires_at = None;
            }
        }
        let id = created.id;
        let stored = created.clone();
        self.commit(move |config| {
            if config.providers.iter().any(|p| p.name.eq_ignore_ascii_case(&stored.name)) {
                return Err(Error::Validation(format!(
                    "a provider called \"{}\" already exists",
                    stored.name
                )));
            }
            config.providers.push(stored);
            Ok(())
        })
        .await?;
        self.runtime.record_event(Event::info(
            "provider.created",
            format!("Storage provider \"{name}\" was added."),
        ));
        let config = self.config().await;
        Ok(ProviderReply {
            provider: Box::new(config.provider(&id).cloned().ok_or_else(|| {
                Error::Validation(format!("provider {id} vanished during creation"))
            })?),
        })
    }

    async fn update_provider(
        &self,
        _ctx: &RequestContext,
        provider: Box<StorageProvider>,
    ) -> Result<ProviderReply> {
        let replacement = *provider;
        let id = replacement.id;
        let name = replacement.name.clone();
        let stored = replacement.clone();
        self.commit(move |config| {
            let slot =
                config.providers.iter_mut().find(|p| p.id == stored.id).ok_or_else(|| {
                    Error::Validation(format!("no provider with id {}", stored.id))
                })?;
            let created_at = slot.created_at;
            match (&slot.kind, stored.kind.clone()) {
                // Credential handles are the daemon's, not the client's — see
                // `update_destination` for the same reasoning.
                (ProviderKind::S3 { credentials, .. }, ProviderKind::S3 { .. }) => {
                    let existing = credentials.clone();
                    *slot = stored;
                    if let ProviderKind::S3 { credentials, .. } = &mut slot.kind {
                        *credentials = existing;
                    }
                }
                // Everything inside a Google account is established by a
                // sign-in: which client, which account, when, until when. A
                // client editing the provider may rename it and annotate it;
                // changing any of the rest is `google.sign_in_start`'s job,
                // because only a sign-in makes it true.
                (ProviderKind::GoogleDrive { .. }, ProviderKind::GoogleDrive { .. }) => {
                    slot.name = stored.name;
                    slot.notes = stored.notes;
                }
                _ => {
                    return Err(Error::Validation(format!(
                        "\"{}\" cannot be turned into a different kind of provider. Add a new \
                         one instead.",
                        slot.name
                    )))
                }
            }
            slot.created_at = created_at;
            Ok(())
        })
        .await?;
        self.runtime.record_event(Event::info(
            "provider.updated",
            format!("Storage provider \"{name}\" was changed."),
        ));
        let config = self.config().await;
        Ok(ProviderReply {
            provider: Box::new(config.provider(&id).cloned().ok_or_else(|| {
                Error::Validation(format!("provider {id} vanished during update"))
            })?),
        })
    }

    async fn delete_provider(
        &self,
        _ctx: &RequestContext,
        provider: String,
        force: bool,
    ) -> Result<AckReply> {
        let config = self.config().await;
        let target = resolve_provider(&config, &provider)?.clone();
        let users = config.destinations_using(&target.id);
        if !users.is_empty() && !force {
            return Err(Error::Validation(format!(
                "\"{}\" is still used by {} destination(s). Delete it with force to remove it \
                 anyway.",
                target.name,
                users.len()
            )));
        }
        let id = target.id;
        let handles: Vec<SecretRef> = target.secret_refs().into_iter().cloned().collect();
        self.commit(move |config| {
            config.providers.retain(|p| p.id != id);
            Ok(())
        })
        .await?;
        // Forget the credentials, but only when the vault is open: silently
        // skipping is better than refusing the delete, and the orphan
        // collector will catch them later.
        let mut store = self.runtime.store.lock().await;
        if !store.is_locked() {
            for handle in handles {
                if let Err(e) = store.vault_file_mut().vault_mut().remove(&handle) {
                    tracing::warn!(error = %e, "could not remove a provider credential");
                }
            }
            if let Err(e) = store.vault_file_mut().save() {
                tracing::warn!(error = %e, "could not save the vault after deleting a provider");
            }
        }
        drop(store);
        self.runtime.record_event(Event::info(
            "provider.deleted",
            format!("Storage provider \"{}\" was deleted.", target.name),
        ));
        Ok(AckReply {})
    }

    /// Test a provider by signing a real `ListBuckets` against it.
    ///
    /// This used to borrow the first destination that used the provider and
    /// ask kopia to open a repository there, because kopia is the only thing
    /// that could talk to S3. That made the answer useless exactly when it was
    /// wanted: before any destination exists — which is when someone has just
    /// pasted a key pair and wants to know whether it is right — it could only
    /// say "there is nothing to test against".
    ///
    /// `ListBuckets` is authenticated, so a success proves the endpoint
    /// resolves, TLS works, the clock is close enough, and both halves of the
    /// key pair are correct. It writes nothing, which is why `writable` is
    /// false rather than optimistic: proving a write needs a destination and a
    /// repository, and claiming otherwise here would be a lie the user only
    /// discovers during a backup.
    async fn test_provider(&self, _ctx: &RequestContext, provider: String) -> Result<ProbeReply> {
        self.require_unlocked().await?;
        let config = self.config().await;
        let target = resolve_provider(&config, &provider)?.clone();
        if target.kind.is_google() {
            return Ok(self.probe_google_account(&target).await);
        }
        let probe = self.probe_provider(&target).await;

        // A key that authenticates and then is not allowed to list buckets is
        // a *working* key — scoping a key to one bucket is the recommended
        // shape, and `s3:ListAllMyBuckets` is exactly what such a key lacks.
        // Reporting that as unreachable would send the user to regenerate
        // credentials that were never wrong.
        let reachable = probe.listed || probe.credentials_ok;
        let detail =
            probe.detail.clone().or_else(|| Some(copy_buckets_visible(probe.buckets.len())));
        if reachable {
            self.mark_provider_verified(target.id).await;
        }
        Ok(ProbeReply {
            reachable,
            // A provider is an account, not a place. Nothing was written to,
            // and nothing here may claim otherwise.
            writable: false,
            latency_ms: probe.latency_ms,
            // Whether some bucket contains a repository is not a property of
            // an account, so the question does not apply.
            repository_present: None,
            detail,
        })
    }

    async fn list_buckets(&self, _ctx: &RequestContext, provider: String) -> Result<BucketsReply> {
        self.require_unlocked().await?;
        let config = self.config().await;
        let target = resolve_provider(&config, &provider)?.clone();
        let probe = self.probe_provider(&target).await;
        if probe.listed || probe.credentials_ok {
            self.mark_provider_verified(target.id).await;
        }
        Ok(BucketsReply {
            provider_id: target.id,
            buckets: probe.buckets,
            listed: probe.listed,
            credentials_ok: probe.credentials_ok,
            detail: probe.detail,
            latency_ms: probe.latency_ms,
        })
    }

    async fn list_objects(
        &self,
        _ctx: &RequestContext,
        provider: String,
        bucket: String,
        prefix: String,
        max_keys: u32,
    ) -> Result<ObjectsReply> {
        self.require_unlocked().await?;
        let config = self.config().await;
        let target = resolve_provider(&config, &provider)?.clone();
        let keys = self.provider_keys(&target).await?;
        let client =
            superbackup_core::s3::S3Client::new().map_err(superbackup_core::Error::from)?;

        // A failed listing is an answer, not an error: "I could not look" must
        // never be the thing that stops a destination being created.
        let unavailable = |detail: String| ObjectsReply {
            bucket: bucket.clone(),
            prefix: prefix.clone(),
            keys: Vec::new(),
            truncated: false,
            holds_repository: false,
            listed: false,
            detail: Some(detail),
        };
        match client.list_objects_v2(&target, &keys, &bucket, &prefix, max_keys).await {
            Ok(listing) => {
                // `holds_repository` is answered by an exact lookup rather
                // than by scanning the page above, because the page is capped:
                // a prefix with more objects than `max_keys` could hold a
                // repository the caller never saw, and answering "no" to
                // "would creating one here collide?" is the wrong way round to
                // be wrong.
                let format_blob = format!("{prefix}{KOPIA_FORMAT_BLOB}");
                let holds_repository = listing.holds_kopia_repository()
                    || client
                        .object_exists(&target, &keys, &bucket, &format_blob)
                        .await
                        .unwrap_or(false);
                Ok(ObjectsReply {
                    bucket,
                    prefix,
                    holds_repository,
                    truncated: listing.truncated,
                    keys: listing
                        .keys
                        .into_iter()
                        .map(|o| ObjectInfo {
                            key: o.key,
                            size: o.size,
                            last_modified: o.last_modified,
                        })
                        .collect(),
                    listed: true,
                    detail: None,
                })
            }
            Err(e) => Ok(unavailable(match e.hint() {
                Some(hint) => format!("{} {hint}", e.message()),
                None => e.message(),
            })),
        }
    }

    async fn provider_used_by(
        &self,
        _ctx: &RequestContext,
        provider: String,
    ) -> Result<UsedByReply> {
        let config = self.config().await;
        let target = resolve_provider(&config, &provider)?;
        let destinations: Vec<Reference> = config
            .destinations_using(&target.id)
            .iter()
            .map(|d| Reference { id: d.id, name: d.name.clone() })
            .collect();
        let destination_ids: BTreeSet<Uuid> = destinations.iter().map(|d| d.id).collect();
        let jobs = config
            .jobs
            .iter()
            .filter(|j| j.destination_ids.iter().any(|id| destination_ids.contains(id)))
            .map(|j| Reference { id: j.id, name: j.name.clone() })
            .collect();
        Ok(UsedByReply { destinations, jobs })
    }

    async fn rotate_provider_credentials(
        &self,
        _ctx: &RequestContext,
        provider: String,
        access_key_id: SecretString,
        secret_access_key: SecretString,
        session_token: Option<SecretString>,
    ) -> Result<ProviderReply> {
        self.require_unlocked().await?;
        if access_key_id.expose().is_empty() || secret_access_key.expose().is_empty() {
            return Err(Error::Validation("an access key and secret are both required".into()));
        }
        let config = self.config().await;
        let target = resolve_provider(&config, &provider)?.clone();
        // A Google account has no key pair to replace. What it has instead
        // is a sign-in, and the way to replace that is to sign in again.
        let Some(credentials) = target.s3().map(|s3| s3.credentials) else {
            return Err(Error::Validation(format!(
                "\"{}\" is a Google account and has no access keys to replace. Sign in to it \
                 again instead.",
                target.name
            )));
        };

        let mut store = self.runtime.store.lock().await;
        store.put_secret(credentials.access_key_ref.clone(), access_key_id.into_secret())?;
        store.put_secret(credentials.secret_key_ref.clone(), secret_access_key.into_secret())?;
        match (&credentials.session_token_ref, session_token) {
            (Some(handle), Some(token)) => {
                store.put_secret(handle.clone(), token.into_secret())?;
            }
            (Some(handle), None) => {
                // Rotating to a long-lived key pair: the stale session token
                // must go, or kopia will present an expired one.
                let handle = handle.clone();
                if let Err(e) = store.vault_file_mut().vault_mut().remove(&handle) {
                    tracing::warn!(error = %e, "could not clear the old session token");
                }
                store.vault_file_mut().save()?;
            }
            _ => {}
        }
        drop(store);

        let id = target.id;
        self.commit(move |config| {
            if let Some(slot) = config.providers.iter_mut().find(|p| p.id == id) {
                slot.last_verified_at = None;
            }
            Ok(())
        })
        .await?;
        self.runtime.record_event(Event::info(
            "provider.rotated",
            format!("The credentials for \"{}\" were replaced.", target.name),
        ));
        let config = self.config().await;
        Ok(ProviderReply {
            provider: Box::new(config.provider(&id).cloned().ok_or_else(|| {
                Error::Validation(format!("provider {id} vanished during rotation"))
            })?),
        })
    }

    // -- google drive ----------------------------------------------------
    //
    // The work is in `daemon::google`, beside the sign-in slot it operates.

    async fn google_sign_in_start(
        &self,
        _ctx: &RequestContext,
        provider: Option<String>,
        client_id: Option<String>,
        client_secret: Option<SecretString>,
        name: Option<String>,
    ) -> Result<GoogleSignInReply> {
        self.start_google_sign_in(provider, client_id, client_secret, name).await
    }

    async fn google_sign_in_status(
        &self,
        _ctx: &RequestContext,
        session: String,
    ) -> Result<GoogleSignInReply> {
        self.google_sign_in_reply(&session).await
    }

    async fn google_sign_in_cancel(
        &self,
        _ctx: &RequestContext,
        session: String,
    ) -> Result<GoogleSignInReply> {
        self.cancel_google_sign_in(&session).await
    }

    async fn google_ensure_folder(
        &self,
        _ctx: &RequestContext,
        provider: String,
        name: Option<String>,
    ) -> Result<GoogleFolderReply> {
        self.ensure_google_folder(&provider, name).await
    }

    // -- snapshots and restore -------------------------------------------

    async fn list_snapshots(
        &self,
        _ctx: &RequestContext,
        destination: String,
        job: Option<String>,
        limit: u32,
    ) -> Result<SnapshotsReply> {
        self.require_unlocked().await?;
        let config = self.config().await;
        let job_filter = match &job {
            Some(needle) => Some(resolve_job(&config, needle)?.id),
            None => None,
        };
        let (target, driver) = self.driver_ready(&destination).await?;
        let manifests = driver.browse_roots(&RunContext::new()).await.map_err(kopia_to_error)?;
        let cap = if limit == 0 { MAX_SNAPSHOTS } else { (limit as usize).min(MAX_SNAPSHOTS) };
        let snapshots = manifests
            .iter()
            .map(|m| snapshot_info(m, target.id))
            .filter(|s| job_filter.is_none_or(|id| s.job_id == Some(id)))
            .take(cap)
            .collect();
        Ok(SnapshotsReply { snapshots })
    }

    async fn browse_snapshot(
        &self,
        _ctx: &RequestContext,
        destination: String,
        snapshot: String,
        path: String,
    ) -> Result<ListingReply> {
        self.require_unlocked().await?;
        // The path is checked first, before anything is opened. A `..` is
        // refused on its own terms rather than depending on whether the
        // destination resolves or the snapshot exists — otherwise a traversal
        // attempt gets whatever error those happen to produce instead.
        browse_target(&snapshot, &path)?;
        let (_, driver) = self.driver_ready(&destination).await?;
        // Browsing addresses a kopia **object**, not a snapshot manifest.
        //
        // `snapshot.list` reports a manifest id, and that is what every client
        // holds and passes back — but `kopia show` wants the object id of the
        // snapshot's root directory, and rejects a manifest id outright:
        // `invalid content ID: "3e0f…" (17 vs 33)`. So the restore browser has
        // never listed anything on any platform.
        //
        // Resolving here rather than changing the wire format keeps clients
        // holding the one identifier they already know, and means a caller
        // cannot get this wrong again by passing the obvious thing.
        let root = self.snapshot_root_object(&driver, &snapshot).await?;
        let target = browse_target(&root, &path)?;
        let entries =
            driver.list_directory(&target, &RunContext::new()).await.map_err(kopia_to_error)?;
        let truncated = entries.len() > MAX_LISTING_ENTRIES;
        Ok(ListingReply {
            path: normalised_path(&path),
            entries: entries
                .iter()
                .take(MAX_LISTING_ENTRIES)
                .map(|e| SnapshotEntry {
                    name: e.name.clone(),
                    kind: entry_kind(e),
                    size_bytes: e.size,
                    modified_at: e.modified_at,
                    object_id: (!e.object_id.is_empty()).then(|| e.object_id.clone()),
                })
                .collect(),
            truncated,
        })
    }

    /// Restore one file somewhere private so it can be looked at.
    ///
    /// The point is answering "is this the version I want?" without restoring
    /// over anything. The copy lands in superbackup's own cache, never at the
    /// file's original path, so a preview can never be mistaken for a restore
    /// and cannot overwrite the live file it came from.
    ///
    /// The cache directory is wiped per preview rather than accumulating:
    /// these are copies of the user's own documents and there is no reason for
    /// them to pile up on disk after they have been read.
    async fn preview_file(
        &self,
        _ctx: &RequestContext,
        destination: String,
        snapshot: String,
        path: String,
    ) -> Result<PreviewReply> {
        self.require_unlocked().await?;
        // Same validation as browsing, and first: a `..` is refused before
        // anything is opened.
        browse_target(&snapshot, &path)?;
        let name = path
            .rsplit(['/', '\\'])
            .find(|s| !s.is_empty())
            .ok_or_else(|| Error::Validation("no file was named".into()))?
            .to_string();

        let root = self.runtime.paths.cache_dir.join("preview");
        // Start clean, so what is opened is unambiguously what was just asked
        // for rather than something left from a previous look.
        let _ = tokio::fs::remove_dir_all(&root).await;
        tokio::fs::create_dir_all(&root)
            .await
            .map_err(|e| Error::io(format!("creating {}", root.display()), e))?;
        superbackup_core::paths::harden_dir(&root)?;

        let (_, driver) = self.driver_ready(&destination).await?;
        let object = self.snapshot_root_object(&driver, &snapshot).await?;
        let source = browse_target(&object, &path)?;

        let options = superbackup_core::kopia::RestoreOptions {
            overwrite_files: true,
            write_files_atomically: true,
            // A preview is a copy to read, not a restoration of ownership.
            // Carrying the original's permissions into a cache directory would
            // only make the copy harder to open.
            skip_permissions: true,
            skip_owners: true,
            ..Default::default()
        };
        // The file *path*, not the folder. `kopia restore` writes a single
        // file **at** the target it is given, so passing the directory made it
        // try to replace the directory with the file:
        //
        //   cannot replace "…\cache\preview" with tempfile
        //   "…\preview612007630": Access is denied.
        //
        // which is what every double-click-to-preview had been failing with.
        let landed = root.join(&name);
        driver
            .restore(&source, &landed, &options, &RunContext::new())
            .await
            .map_err(kopia_to_error)?;

        let size_bytes = tokio::fs::metadata(&landed).await.map(|m| m.len()).unwrap_or(0);
        self.runtime.record_event(Event::info(
            "snapshot.previewed",
            format!("A copy of {name} was restored for inspection."),
        ));
        let (text, text_truncated) = preview_text(&landed, size_bytes);
        Ok(PreviewReply {
            path: landed.display().to_string(),
            size_bytes,
            executable: looks_executable(&name),
            text,
            text_truncated,
        })
    }

    async fn restore_snapshot(
        &self,
        _ctx: &RequestContext,
        destination: String,
        snapshot: String,
        path: String,
        target: PathBuf,
        conflict: ConflictPolicy,
        dry_run: bool,
    ) -> Result<StartedReply> {
        self.require_unlocked().await?;
        if !target.is_absolute() {
            return Err(Error::Validation("the restore target must be an absolute path".into()));
        }
        let options = restore_options(conflict)?;
        let (dest, driver) = self.driver_ready(&destination).await?;
        // The same resolution browsing uses. `kopia restore` happens to accept
        // a manifest id as well, but a *path inside* one has to be addressed
        // from the root object — and having restore and browse disagree about
        // what a snapshot id means is how the two drift apart.
        // As in `browse_snapshot`: the path is checked before the snapshot is
        // looked up.
        browse_target(&snapshot, &path)?;
        let root = self.snapshot_root_object(&driver, &snapshot).await?;
        let source = browse_target(&root, &path)?;

        if dry_run {
            // kopia's restore has no dry run. Listing the entry is the closest
            // honest thing: it proves the snapshot and path resolve, without
            // writing anything.
            driver.list_directory(&source, &RunContext::new()).await.map_err(kopia_to_error)?;
            return Ok(StartedReply {
                run_id: Uuid::new_v4(),
                started: false,
                note: Some(format!(
                    "Dry run: {} would be restored to {}. Nothing was written.",
                    source,
                    target.display()
                )),
            });
        }

        let run_id = Uuid::new_v4();
        let runtime = Arc::clone(&self.runtime);
        let destination_id = dest.id;
        let destination_name = dest.name.clone();
        let target_display = target.display().to_string();
        let restore_into = target.clone();

        // Which job wrote this destination. A restore is an event in the life
        // of the thing that was backed up, so it belongs on that job's page
        // and not only in a global list — "did anyone ever restore from this?"
        // is a question asked about a job.
        //
        // The first job that writes here: a destination shared by two jobs
        // cannot say which of them a given file came from without opening the
        // snapshot, and attributing it to both would be worse than attributing
        // it to the one that is nearly always right.
        let job_id = self
            .config()
            .await
            .jobs
            .iter()
            .find(|job| job.destination_ids.contains(&destination_id))
            .map(|job| job.id);

        // Logged when it *starts*, not only when it ends. A restore that hangs
        // or is killed left no trace at all, so the activity log could not
        // show that anyone had tried.
        let mut started_event = Event::info(
            "restore.started",
            format!(
                "Restoring {} from \"{destination_name}\" into {target_display}.",
                if path.is_empty() { "everything".to_string() } else { path.clone() }
            ),
        )
        .with_destination(destination_id)
        .with_run(run_id);
        if let Some(job) = job_id {
            started_event = started_event.with_job(job);
        }
        self.runtime.record_event(started_event);

        tokio::spawn(async move {
            let (events, rx) = EventSink::channel(64);
            let (handle, token) = cancellation();
            // A restore ends when the daemon does; nothing else can cancel it,
            // so it is bound to the shutdown signal rather than to a run.
            let mut shutdown = runtime.subscribe_shutdown();
            tokio::spawn(async move {
                if shutdown.recv().await.is_ok() {
                    handle.cancel();
                }
            });

            let pump_runtime = Arc::clone(&runtime);
            let pump = tokio::spawn(async move {
                let mut rx = rx;
                while let Some(event) = rx.recv().await {
                    if let KopiaEvent::Progress(progress) = event {
                        pump_runtime.publish(StreamItem::Progress {
                            run_id,
                            job_id: run_id,
                            destination_id,
                            status: RunStatus::Running,
                            progress: Box::new(progress),
                        });
                    }
                }
            });

            let ctx = RunContext::new().with_cancel(token).with_events(events);
            let outcome = driver.restore(&source, &restore_into, &options, &ctx).await;
            // `ctx` owns an `EventSink`; the pump ends only when the last one
            // is dropped, so joining before this would wait for ever.
            drop(ctx);
            let _ = pump.await;

            let event = match &outcome {
                Ok(result) => {
                    runtime.publish(StreamItem::Progress {
                        run_id,
                        job_id: run_id,
                        destination_id,
                        status: RunStatus::Succeeded,
                        progress: Box::new(result.progress.clone()),
                    });
                    Event::info(
                        "restore.finished",
                        format!(
                            "Restore from \"{destination_name}\" to {target_display} finished."
                        ),
                    )
                }
                Err(e) => Event::error(
                    "restore.failed",
                    format!("Restore from \"{destination_name}\" failed: {}", e.message),
                ),
            }
            .with_destination(destination_id)
            .with_run(run_id);
            let event = match job_id {
                Some(job) => event.with_job(job),
                None => event,
            };
            runtime.record_event(event);
        });

        Ok(StartedReply {
            run_id,
            started: true,
            note: Some(format!("Restoring into {}.", target.display())),
        })
    }

    async fn delete_snapshot(
        &self,
        _ctx: &RequestContext,
        destination: String,
        snapshot: String,
    ) -> Result<AckReply> {
        self.require_unlocked().await?;
        if snapshot.trim().is_empty() {
            return Err(Error::Validation("no snapshot was named".into()));
        }
        let (target, driver) = self.driver_ready(&destination).await?;
        // `confirm: true` is this call site stating, in code, that a human
        // asked. The IPC command is itself the confirmation.
        driver
            .delete_snapshot(&snapshot, true, &RunContext::new())
            .await
            .map_err(kopia_to_error)?;
        self.runtime.record_event(
            Event::warn(
                "snapshot.deleted",
                format!("A snapshot was deleted from \"{}\".", target.name),
            )
            .with_destination(target.id),
        );
        Ok(AckReply {})
    }

    // -- vault ------------------------------------------------------------

    async fn unlock_vault(
        &self,
        _ctx: &RequestContext,
        passphrase: SecretString,
    ) -> Result<UnlockedReply> {
        let secret = passphrase.into_secret();
        {
            let mut store = self.runtime.store.lock().await;
            if store.is_locked() {
                store.unlock(&secret)?;
            }
        }
        // A passphrase arrived over IPC, which means a person typed it: this
        // is the one path that grants the second tier.
        super::lifecycle::on_unlocked(&self.runtime, secret, super::lifecycle::Opened::ByHand)
            .await;
        Ok(self.unlocked_reply(true))
    }

    async fn lock_vault(&self, _ctx: &RequestContext) -> Result<UnlockedReply> {
        super::lifecycle::lock(&self.runtime, "vault.locked", "The vault was locked.").await;
        Ok(self.unlocked_reply(false))
    }

    async fn vault_is_unlocked(&self, _ctx: &RequestContext) -> Result<UnlockedReply> {
        let unlocked = !self.runtime.store.lock().await.is_locked();
        Ok(self.unlocked_reply(unlocked))
    }

    async fn change_passphrase(
        &self,
        _ctx: &RequestContext,
        current: SecretString,
        replacement: SecretString,
    ) -> Result<AckReply> {
        self.require_unlocked().await?;
        super::rekey::change_passphrase(
            &self.runtime,
            current.into_secret(),
            replacement.into_secret(),
        )
        .await?;
        Ok(AckReply {})
    }

    async fn set_secret(
        &self,
        _ctx: &RequestContext,
        secret_ref: SecretRef,
        value: SecretString,
    ) -> Result<AckReply> {
        self.require_unlocked().await?;
        if value.expose().is_empty() {
            return Err(Error::Validation("refusing to store an empty secret".into()));
        }
        if secret_ref.as_str().trim().is_empty() {
            return Err(Error::Validation("a secret needs a handle".into()));
        }
        let handle = secret_ref.clone();
        let mut store = self.runtime.store.lock().await;
        store.put_secret(handle, value.into_secret())?;
        drop(store);
        // The handle is not secret; the value is, and it appears nowhere here.
        self.runtime.record_event(Event::info(
            "vault.secret_set",
            format!("A credential was stored under {secret_ref}."),
        ));
        Ok(AckReply {})
    }

    /// The protocol's one sanctioned path for secret material to leave the
    /// daemon. Read the `vault.export_keys` entry in
    /// `crates/core/src/ipc/protocol.rs` before touching this, and
    /// `THREAT_MODEL.md` §A7 for the recorded exception.
    ///
    /// This method's share of the bounds:
    ///
    /// * The vault must be unlocked **and** the master passphrase must be
    ///   re-presented and verified against the sealed vault. Reaching the
    ///   socket is not enough — the daemon may be SYSTEM while the caller is
    ///   not, and this is the one request where that distinction is decisive.
    /// * Rate-limited, so the socket is not an oracle.
    /// * Logged: that an export happened, how many repositories it covered,
    ///   and nothing else. No part of the document reaches a log, an event, an
    ///   error message or a tracing span.
    /// * No file is written here. The document goes back to the caller, which
    ///   saves it where the *user* chose. A path parameter would turn an
    ///   elevated daemon into an arbitrary-file-write primitive, which is a
    ///   far worse hole than the disclosure this feature is about.
    async fn export_encryption_keys(
        &self,
        _ctx: &RequestContext,
        passphrase: SecretString,
    ) -> Result<KeyExportReply> {
        self.require_unlocked().await?;
        if let Some(wait) = self.runtime.export_cooldown_remaining() {
            return Err(Error::Validation(format!(
                "An encryption key export was made moments ago. Try again in {} second{}.",
                wait.as_secs().max(1),
                if wait.as_secs() == 1 { "" } else { "s" }
            )));
        }

        // Verified against the sealed vault rather than against the cached
        // master key: the cached key proves only that *somebody* unlocked this
        // daemon at some point, which is exactly the assumption this check
        // exists to refuse.
        let secret = passphrase.into_secret();
        {
            let store = self.runtime.store.lock().await;
            let sealed = store.vault().sealed_bytes().to_vec();
            drop(store);
            superbackup_core::crypto::Vault::unlock(&sealed, &secret)
                .map_err(|_| Error::BadPassphrase)?;
        }

        let generated_at = Utc::now();
        let (export, file_name) = {
            let store = self.runtime.store.lock().await;
            let name = super::keyexport::suggested_file_name(store.config(), generated_at);
            (super::keyexport::build(&store, generated_at), name)
        };
        self.runtime.note_export();

        // Counts and names of what was *left out*; never a byte of the
        // document itself.
        self.runtime.record_event(Event::new(
            Severity::Warning,
            "vault.keys_exported",
            format!(
                "Repository encryption keys were exported for {} destination{}. Anyone holding \
                 that file can read those backups.",
                export.exported,
                if export.exported == 1 { "" } else { "s" }
            ),
        ));
        tracing::warn!(
            destinations = export.exported,
            omitted = export.omitted.len(),
            "repository encryption keys were exported"
        );

        Ok(KeyExportReply {
            document: export.document,
            json: export.json,
            destinations: export.exported,
            omitted: export.omitted,
            suggested_file_name: file_name,
            generated_at,
        })
    }

    async fn list_secret_refs(&self, _ctx: &RequestContext) -> Result<SecretRefsReply> {
        self.require_unlocked().await?;
        let store = self.runtime.store.lock().await;
        let refs = store.vault().list_refs()?;
        Ok(SecretRefsReply { refs })
    }

    // -- control ----------------------------------------------------------

    async fn pause(
        &self,
        _ctx: &RequestContext,
        seconds: Option<u64>,
        reason: Option<String>,
    ) -> Result<PauseReply> {
        // A pause longer than a year is a typo, not an intention.
        let until = match seconds {
            Some(s) if s > 0 => {
                Some(Utc::now() + ChronoDuration::seconds(s.min(365 * 24 * 3600) as i64))
            }
            _ => None,
        };
        let state = PauseState { paused: true, until, reason: reason.clone() };
        self.commit(move |config| {
            config.settings.pause = state;
            Ok(())
        })
        .await?;
        self.runtime.record_event(Event::info(
            "control.paused",
            match until {
                Some(at) => format!("Backups paused until {}.", at.format("%H:%M")),
                None => "Backups paused until you resume them.".to_string(),
            },
        ));
        Ok(self.pause_reply().await)
    }

    async fn resume(&self, _ctx: &RequestContext) -> Result<PauseReply> {
        self.commit(|config| {
            config.settings.pause = PauseState::default();
            Ok(())
        })
        .await?;
        self.runtime.record_event(Event::info("control.resumed", "Backups resumed."));
        Ok(self.pause_reply().await)
    }

    async fn pause_state(&self, _ctx: &RequestContext) -> Result<PauseReply> {
        Ok(self.pause_reply().await)
    }

    async fn set_bandwidth(
        &self,
        _ctx: &RequestContext,
        bandwidth: superbackup_core::model::BandwidthSettings,
    ) -> Result<BandwidthReply> {
        let stored = bandwidth.clone();
        self.commit(move |config| {
            config.settings.bandwidth = stored;
            Ok(())
        })
        .await?;
        Ok(BandwidthReply { bandwidth })
    }

    async fn reload_config(&self, _ctx: &RequestContext) -> Result<AckReply> {
        let mut store = self.runtime.store.lock().await;
        store.reload_config()?;
        let config = store.config().clone();
        drop(store);
        self.runtime.push_config(&config);
        self.runtime.publish_status().await;
        self.runtime.record_event(Event::info(
            "config.reloaded",
            "The configuration was re-read from disk.",
        ));
        Ok(AckReply {})
    }

    async fn shutdown(&self, _ctx: &RequestContext, stop_runs: bool) -> Result<AckReply> {
        self.runtime.record_event(Event::info(
            "daemon.stopping",
            if stop_runs {
                "Shutting down and stopping any running backups."
            } else {
                "Shutting down once running backups finish."
            },
        ));
        // Returns immediately; the reply must reach the client before the
        // socket closes, so the actual teardown happens on the main task.
        self.runtime.request_shutdown(stop_runs);
        Ok(AckReply {})
    }

    // -- settings ---------------------------------------------------------

    async fn get_settings(&self, _ctx: &RequestContext) -> Result<SettingsReply> {
        Ok(SettingsReply { settings: Box::new(self.config().await.settings) })
    }

    /// Rename this machine, without moving its destination folder.
    ///
    /// The label and the slug are deliberately separate. The slug is the
    /// folder name under every destination root, and renaming it would leave
    /// repositories where kopia can no longer find them — so a rename changes
    /// what people read and nothing on disk. The manifest written beside the
    /// backups carries the new label, so someone browsing the drive still sees
    /// the current name.
    ///
    /// Until this existed there was no way at all to rename a machine: the
    /// Settings field rebuilt itself from the snapshot on every frame, so it
    /// discarded each keystroke, and there was nothing for it to call anyway.
    async fn rename_machine(&self, _ctx: &RequestContext, label: String) -> Result<AckReply> {
        let label = label.trim().to_string();
        if label.is_empty() {
            return Err(Error::Validation("a machine label cannot be empty".into()));
        }
        if label.chars().count() > 64 {
            return Err(Error::Validation("a machine label is at most 64 characters".into()));
        }

        let mut event = None;
        self.commit(|config| {
            event = superbackup_core::platform::identity::rename(&mut config.machine, &label);
            Ok(())
        })
        .await?;

        if let Some(event) = event {
            self.runtime.record_event(event);
        }
        Ok(AckReply {})
    }

    async fn update_settings(
        &self,
        _ctx: &RequestContext,
        settings: Box<Settings>,
    ) -> Result<SettingsReply> {
        let before = self.config().await.settings;
        let replacement = (*settings).clone();
        self.commit(move |config| {
            config.settings = replacement;
            Ok(())
        })
        .await?;
        let after = self.config().await.settings;

        self.runtime.notifier.update_settings(after.notifications.clone());
        // Re-arm the auto-lock against the new interval, so shortening it
        // takes effect now rather than after the next unlock.
        let unlocked = !self.runtime.store.lock().await.is_locked();
        if unlocked {
            self.runtime.arm_auto_lock(after.auto_lock_minutes);
        }

        // The setting *is* the consent, so it takes effect on the transition
        // rather than at the next unlock: switching it off must destroy what
        // is already cached, and switching it on must cache what the daemon is
        // holding right now — otherwise a user who ticks the box and reboots
        // finds it did nothing.
        if before.use_os_keychain != after.use_os_keychain {
            self.apply_keychain_setting(after.use_os_keychain, unlocked).await;
        }

        if let Some(event) = settings_changed_event(&before, &after) {
            self.runtime.record_event(event);
        }
        Ok(SettingsReply { settings: Box::new(after) })
    }

    // -- remote configuration ---------------------------------------------

    async fn remote_pull(&self, _ctx: &RequestContext) -> Result<RemoteStatusReply> {
        self.require_unlocked().await?;
        let config = self.config().await;
        let source = config
            .remote
            .clone()
            .ok_or_else(|| Error::Remote("no remote configuration repository is set up".into()))?;

        let token = match &source.auth {
            superbackup_core::model::RemoteAuth::Token { token_ref } => {
                let store = self.runtime.store.lock().await;
                store.secret(token_ref)?
            }
            _ => None,
        };
        let client = superbackup_core::remote::RemoteClient::new()?;
        let fetched = client.fetch(&source, token.as_ref()).await?;

        // Verification needs the passphrase, not the derived keys: the fetched
        // vault is a *different* file with a different salt.
        let passphrase = self.runtime.master()?;
        let store = self.runtime.store.lock().await;
        let plan = superbackup_core::remote::verify_pull(
            &fetched,
            store.config(),
            store.vault(),
            &source,
            &passphrase,
        )?;
        drop(store);

        let changes = plan.diff.total();
        self.runtime.set_pull(Some(plan));
        self.runtime.record_event(Event::info(
            "remote.pulled",
            format!(
                "Fetched the shared configuration: {changes} change(s) are waiting to be applied."
            ),
        ));
        Ok(self.remote_status_reply(Some(format!("{changes} change(s) available"))).await)
    }

    /// Hand out the sealed configuration so it can be written to a file.
    ///
    /// The same document `remote.push` publishes — sealed under the master
    /// passphrase — so moving a configuration between machines does not
    /// require setting up a Git remote first. It carries every repository key,
    /// which is precisely why it is handed out sealed rather than as readable
    /// configuration: this is a copy of the vault, not an export of its
    /// contents, and it is worth exactly as much to an attacker as the vault
    /// file already on disk, which is to say nothing without the passphrase.
    async fn export_config(&self, _ctx: &RequestContext) -> Result<ConfigDocumentReply> {
        self.require_unlocked().await?;
        let payload = {
            let mut store = self.runtime.store.lock().await;
            store.publication_payload()?
        };
        let size_bytes = payload.len() as u64;
        let label = superbackup_core::model::slugify(&self.config().await.machine.label);
        let stamp = Utc::now().format("%Y%m%d");
        self.runtime.record_event(Event::info(
            "config.exported",
            "The sealed configuration was exported to a document.",
        ));
        Ok(ConfigDocumentReply {
            document: superbackup_core::crypto::base64_for_upload(&payload),
            suggested_filename: format!("superbackup-{label}-{stamp}.sbvault"),
            size_bytes,
        })
    }

    /// Verify an exported document and report what applying it would change.
    ///
    /// Deliberately routed through the very same verification a pull uses:
    /// signature checking, decryption under the master passphrase, validation
    /// of the incoming configuration, the rollback guard, and the "this is a
    /// different vault entirely" guard. A manual file is not more trustworthy
    /// than a Git remote for having been carried on a stick — if anything it
    /// is less, because nothing recorded where it came from.
    ///
    /// Nothing is written. The plan is staged exactly as a pull's is, so
    /// `remote.apply` accepts it through the code path that already exists.
    async fn import_config(
        &self,
        _ctx: &RequestContext,
        document: String,
        allow_rollback: bool,
    ) -> Result<RemoteDiffReply> {
        self.require_unlocked().await?;
        let bytes = superbackup_core::crypto::base64_from_download(document.trim()).map_err(|_| {
            Error::Validation(
                "that is not a superbackup configuration document. Export one with                  `config.export`, or choose the .sbvault file you were given."
                    .into(),
            )
        })?;
        if bytes.is_empty() {
            return Err(Error::Validation("the configuration document is empty".into()));
        }

        let fetched = superbackup_core::remote::FetchedVault {
            bytes,
            // Recorded in the audit log, so it says what actually happened.
            source_url: "a file chosen on this machine".to_string(),
            // No blob SHA: a file has no place to be pushed back to, and
            // pretending otherwise would let a later push overwrite a remote
            // using a marker that never came from it.
            sha: None,
        };
        let passphrase = self.runtime.master()?;
        let options =
            superbackup_core::remote::PullOptions { allow_rollback, allow_different_vault: false };

        let plan = {
            let store = self.runtime.store.lock().await;
            let config = store.config().clone();
            let source = config.remote.clone().unwrap_or_else(imported_source);
            superbackup_core::remote::verify_pull_with(
                &fetched,
                &config,
                store.vault(),
                &source,
                &passphrase,
                &options,
            )?
        };
        let changes = describe_diff(&plan.diff);
        self.runtime.set_pull(Some(plan));
        self.runtime.record_event(Event::info(
            "config.imported",
            format!("A configuration document was read: {} change(s) to review.", changes.len()),
        ));
        Ok(RemoteDiffReply { changes, remote_commit: None })
    }

    async fn remote_diff(&self, _ctx: &RequestContext) -> Result<RemoteDiffReply> {
        self.require_unlocked().await?;
        let plan = self.runtime.pull().ok_or_else(|| {
            Error::Remote("nothing has been pulled yet; run `remote.pull` first".into())
        })?;
        Ok(RemoteDiffReply { changes: describe_diff(&plan.diff), remote_commit: plan.sha.clone() })
    }

    async fn remote_apply(&self, _ctx: &RequestContext) -> Result<RemoteStatusReply> {
        self.require_unlocked().await?;
        let plan = self.runtime.pull().ok_or_else(|| {
            Error::Remote(
                "nothing has been pulled yet. Pull and review the changes before applying them."
                    .into(),
            )
        })?;
        let changes = plan.diff.total();

        let mut store = self.runtime.store.lock().await;
        superbackup_core::remote::apply_pull(&mut store, &plan)?;
        // The pulled vault is sealed under the same master passphrase, so the
        // daemon can reopen it without asking again — and must, or the machine
        // would be silently locked out until the next manual unlock.
        let passphrase = self.runtime.master()?;
        store.unlock(&passphrase)?;
        let config = store.config().clone();
        drop(store);

        self.runtime.set_pull(None);
        self.runtime.push_config(&config);
        self.runtime.publish_status().await;
        self.runtime.record_event(Event::info(
            "remote.applied",
            format!("Applied {changes} change(s) from the shared configuration."),
        ));
        Ok(self.remote_status_reply(Some("applied".into())).await)
    }

    async fn remote_push(
        &self,
        _ctx: &RequestContext,
        message: Option<String>,
    ) -> Result<RemoteStatusReply> {
        self.require_unlocked().await?;
        let config = self.config().await;
        let source = config
            .remote
            .clone()
            .ok_or_else(|| Error::Remote("no remote configuration repository is set up".into()))?;
        if !source.allow_push {
            return Err(Error::Remote(
                "publishing is disabled for this remote; enable it in Settings first".into(),
            ));
        }
        let superbackup_core::model::RemoteAuth::Token { token_ref } = &source.auth else {
            return Err(Error::Remote(
                "publishing needs a personal access token; add one in Settings".into(),
            ));
        };
        let store_token = {
            let store = self.runtime.store.lock().await;
            store.require_secret(token_ref)?
        };

        let (payload, sha) = {
            let mut store = self.runtime.store.lock().await;
            let payload = store.publication_payload()?;
            (payload, source.last_known_commit.clone())
        };
        let request = superbackup_core::remote::PushRequest::new(
            payload,
            message.unwrap_or_else(|| {
                format!("superbackup: configuration from {}", config.machine.label)
            }),
        )
        .replacing(sha)
        .confirmed();
        let client = superbackup_core::remote::RemoteClient::new()?;
        let new_sha = client.push(&source, &store_token, &request).await?;

        self.commit(move |config| {
            if let Some(remote) = &mut config.remote {
                remote.last_known_commit = Some(new_sha.clone());
            }
            Ok(())
        })
        .await?;
        self.runtime.record_event(Event::info(
            "remote.pushed",
            "The sealed configuration was published to the shared repository.",
        ));
        Ok(self.remote_status_reply(Some("published".into())).await)
    }

    // -- service ----------------------------------------------------------

    async fn service_status(&self, _ctx: &RequestContext) -> Result<ServiceReply> {
        Ok(self.service_reply(None))
    }

    async fn install_service(&self, _ctx: &RequestContext) -> Result<ServiceReply> {
        self.machine_settings_are_ours("the background service")?;
        let options = platform::ServiceOptions::current(&self.runtime.paths)?;
        if options.requires_elevation() && !platform::service::is_elevated() {
            return Err(Error::Service(
                "installing the background service needs administrator rights. Start superbackup \
                 with \"Run as administrator\" and try again."
                    .into(),
            ));
        }
        platform::service::install(&options)?;
        // Started here rather than left to the next boot: an installed service
        // that is not running looks identical to a broken one.
        if let Err(e) = platform::service::start(&options.name, options.scope) {
            tracing::warn!(error = %e, "the service was installed but did not start");
        }
        self.runtime.invalidate_service_status();
        self.runtime.record_event(Event::info(
            "service.installed",
            "The background service was installed.",
        ));
        Ok(self.service_reply(Some(service_reach_summary(&self.config().await))))
    }

    async fn uninstall_service(&self, _ctx: &RequestContext) -> Result<ServiceReply> {
        self.machine_settings_are_ours("the background service")?;
        let options = platform::ServiceOptions::current(&self.runtime.paths)?;
        if options.requires_elevation() && !platform::service::is_elevated() {
            return Err(Error::Service(
                "removing the background service needs administrator rights.".into(),
            ));
        }
        let _ = platform::service::stop(&options.name, options.scope);
        platform::service::uninstall(&options.name, options.scope)?;
        self.runtime.invalidate_service_status();
        self.runtime.record_event(Event::info(
            "service.uninstalled",
            "The background service was removed. Your configuration and backups were not touched.",
        ));
        Ok(self.service_reply(None))
    }
    /// Ask whether a newer superbackup has been released.
    ///
    /// Never an error the caller has to handle. A machine that cannot reach
    /// GitHub still backs up perfectly well, and reporting a failed check as a
    /// failed *command* would put a red error in front of somebody whose
    /// backups are fine.
    async fn app_update_check(&self, _ctx: &RequestContext, force: bool) -> Result<AppUpdateReply> {
        use superbackup_core::update;

        let mut settings = self.config().await.settings.self_update.clone();
        let now = Utc::now();

        let status = if !settings.enabled {
            update::UpdateStatus::Disabled
        } else if !force && !settings.is_due(now) {
            // Not due, and nothing to report beyond what the last check found.
            // Said as "up to date" rather than invented: the caller asked a
            // question and this is the last answer superbackup actually has.
            match &settings.last_seen_version {
                Some(seen) if seen.as_str() > superbackup_core::VERSION => {
                    update::UpdateStatus::Available(update::ReleaseInfo {
                        version: seen.clone(),
                        tag: format!("v{seen}"),
                        name: None,
                        url: format!("https://github.com/{}/releases/tag/v{seen}", settings.repo),
                        published_at: None,
                        prerelease: false,
                        notes: None,
                    })
                }
                _ => update::UpdateStatus::UpToDate {
                    current: superbackup_core::VERSION.to_string(),
                },
            }
        } else {
            let found = update::check(&settings, superbackup_core::VERSION).await?;
            // Recorded whatever the answer was, including a failure: the point
            // of the interval is to stop a machine with no network asking every
            // few minutes for ever.
            settings.last_check_at = Some(now);
            settings.last_seen_version = found.newer_version().map(str::to_string);
            let saved = settings.clone();
            self.commit(move |config| {
                config.settings.self_update = saved;
                Ok(())
            })
            .await?;
            if let Some(version) = found.newer_version() {
                self.runtime.record_event(Event::info(
                    "app.update_available",
                    format!("superbackup {version} has been released."),
                ));
            }
            found
        };

        Ok(self.update_reply(status, settings.last_check_at, false))
    }

    /// Download the newest release, verify it, and replace this executable.
    ///
    /// The rules in [`superbackup_core::update`] that belong to a caller are
    /// enforced here: no job running, and a person having asked. The ones that
    /// belong to the swap are enforced by `update::apply`.
    async fn app_update_install(
        &self,
        _ctx: &RequestContext,
        version: Option<String>,
    ) -> Result<AppUpdateReply> {
        use superbackup_core::update;

        // A snapshot interrupted by its own binary being swapped is a
        // corrupt-looking repository and a support case nobody can
        // reconstruct. This is the first check for that reason.
        let running = self.runtime.active_runs();
        if !running.is_empty() {
            let names: Vec<String> = running
                .iter()
                .map(|r| r.job_name.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            return Err(Error::Validation(format!(
                "{} is running. Updating replaces the program that is running it, so it waits \
                 until nothing is backing up.",
                names.join(", ")
            )));
        }

        let installation = update::Installation::current()?;
        if let Some(why) = installation.why_not() {
            return Err(Error::Validation(why));
        }

        let settings = self.config().await.settings.self_update.clone();
        let found = update::check(&settings, superbackup_core::VERSION).await?;
        let release = match (&found, &version) {
            (update::UpdateStatus::Available(r), None) => r.clone(),
            (update::UpdateStatus::Available(r), Some(asked)) if &r.version == asked => r.clone(),
            (_, Some(asked)) => {
                return Err(Error::Validation(format!(
                    "{asked} is not the release superbackup would install. Check for updates \
                     again and install what it found."
                )))
            }
            _ => {
                return Err(Error::Validation("there is no newer release to install.".to_string()))
            }
        };

        // The assets, from the release this check just saw.
        let assets = update::release_assets(&settings.repo, &release.tag).await?;
        let target = update::downloadable(&release.version, &assets).map_err(Error::Validation)?;
        let binary = update::fetch(&target).await?;
        let applied = update::apply(installation.exe(), &binary, &release.version)?;

        self.runtime.record_event(Event::info(
            "app.updated",
            format!(
                "superbackup {} was installed over {}. The previous version is kept at {} until \
                 the next start. Restart superbackup to run it.",
                applied.version,
                superbackup_core::VERSION,
                applied.previous.display()
            ),
        ));

        Ok(self.update_reply(found, settings.last_check_at, true))
    }

    /// Add superbackup to this user's applications menu, or take it out.
    ///
    /// Deliberately its own switch rather than a side effect of autostart:
    /// "be findable in the Start menu" and "run at every login" are different
    /// decisions, and plenty of people want the first without the second.
    async fn set_shortcut(&self, _ctx: &RequestContext, enabled: bool) -> Result<ServiceReply> {
        self.machine_settings_are_ours("the applications menu")?;
        let spec = platform::autostart::AutostartSpec::current()?;
        let detail = if enabled {
            let path = platform::shortcut::install(&spec)?;
            self.runtime.record_event(Event::info(
                "app.shortcut_added",
                "superbackup was added to the applications menu.",
            ));
            Some(format!("Added to the applications menu: {}", path.display()))
        } else {
            let removed = platform::shortcut::remove()?;
            self.runtime.record_event(Event::info(
                "app.shortcut_removed",
                "superbackup was removed from the applications menu.",
            ));
            Some(if removed {
                "Removed from the applications menu.".to_string()
            } else {
                "It was not in the applications menu.".to_string()
            })
        };
        Ok(self.service_reply(detail))
    }

    async fn set_autostart(&self, _ctx: &RequestContext, enabled: bool) -> Result<ServiceReply> {
        self.machine_settings_are_ours("what starts at login")?;
        if enabled {
            platform::autostart::enable(&platform::autostart::AutostartSpec::current()?)?;
        } else {
            platform::autostart::disable()?;
        }
        self.commit(move |config| {
            config.settings.start_at_login = enabled;
            Ok(())
        })
        .await?;
        Ok(self.service_reply(None))
    }

    // -- streaming --------------------------------------------------------

    // ------------------------------------------------------------------
    // Containers and WSL. See `daemon::containers`.
    // ------------------------------------------------------------------

    async fn container_engines(&self, _ctx: &RequestContext) -> Result<ContainerEnginesReply> {
        Ok(self.runtime.containers.engines().await)
    }

    async fn list_containers(
        &self,
        _ctx: &RequestContext,
        engine: Option<String>,
    ) -> Result<ContainersReply> {
        self.runtime.containers.list(engine).await
    }

    async fn inspect_container(
        &self,
        _ctx: &RequestContext,
        engine: Option<String>,
        id: String,
    ) -> Result<ContainerReply> {
        self.runtime.containers.inspect(engine, id).await
    }

    async fn list_container_volumes(
        &self,
        _ctx: &RequestContext,
        engine: Option<String>,
    ) -> Result<ContainerVolumesReply> {
        self.runtime.containers.volumes(engine).await
    }

    async fn list_container_images(
        &self,
        _ctx: &RequestContext,
        engine: Option<String>,
    ) -> Result<ContainerImagesReply> {
        self.runtime.containers.images(engine).await
    }

    async fn list_container_networks(
        &self,
        _ctx: &RequestContext,
        engine: Option<String>,
    ) -> Result<ContainerNetworksReply> {
        self.runtime.containers.networks(engine).await
    }

    async fn container_sizes(
        &self,
        _ctx: &RequestContext,
        engine: Option<String>,
        refresh: Option<bool>,
    ) -> Result<ContainerSizesReply> {
        self.runtime.containers.sizes(engine, refresh.unwrap_or(false)).await
    }

    async fn start_container(
        &self,
        _ctx: &RequestContext,
        engine: Option<String>,
        id: String,
    ) -> Result<ContainerActionReply> {
        self.container_action(engine, id, ContainerVerb::Start, None).await
    }

    async fn stop_container(
        &self,
        _ctx: &RequestContext,
        engine: Option<String>,
        id: String,
        timeout_secs: Option<u32>,
    ) -> Result<ContainerActionReply> {
        self.container_action(engine, id, ContainerVerb::Stop, timeout_secs).await
    }

    async fn restart_container(
        &self,
        _ctx: &RequestContext,
        engine: Option<String>,
        id: String,
        timeout_secs: Option<u32>,
    ) -> Result<ContainerActionReply> {
        self.container_action(engine, id, ContainerVerb::Restart, timeout_secs).await
    }

    async fn container_logs(
        &self,
        _ctx: &RequestContext,
        engine: Option<String>,
        id: String,
        tail: Option<u32>,
        timestamps: Option<bool>,
    ) -> Result<ContainerLogsReply> {
        self.runtime.containers.logs(engine, id, tail, timestamps).await
    }

    async fn container_terminal(
        &self,
        _ctx: &RequestContext,
        engine: Option<String>,
        id: String,
    ) -> Result<TerminalReply> {
        self.runtime.containers.terminal(engine, id).await
    }

    async fn list_wsl(&self, _ctx: &RequestContext) -> Result<WslDistrosReply> {
        Ok(self.runtime.containers.wsl().await)
    }

    async fn container_backup_plan(
        &self,
        _ctx: &RequestContext,
        job: Option<String>,
        source: Option<Box<ContainerSource>>,
    ) -> Result<ContainerBackupPlanReply> {
        super::container_backup::container_plan(&self.runtime, job, source).await
    }

    async fn wsl_backup_plan(
        &self,
        _ctx: &RequestContext,
        job: Option<String>,
        source: Option<Box<WslSource>>,
    ) -> Result<WslBackupPlanReply> {
        super::container_backup::wsl_plan(&self.runtime, job, source).await
    }

    async fn container_restore_plan(
        &self,
        _ctx: &RequestContext,
        job: Option<String>,
        destination: Option<String>,
        snapshot: Option<String>,
        engine: Option<String>,
        only: Option<Vec<String>>,
        options: Option<Box<ContainerRestoreOptions>>,
    ) -> Result<ContainerRestorePlanReply> {
        let chosen =
            self.backup_to_restore(job, destination, snapshot, JobContent::Containers).await?;
        super::container_restore::container_plan(
            &self.runtime,
            chosen,
            engine,
            only.unwrap_or_default(),
            options.map(|o| *o).unwrap_or_default(),
        )
        .await
    }

    async fn container_restore(
        &self,
        _ctx: &RequestContext,
        job: Option<String>,
        destination: Option<String>,
        snapshot: Option<String>,
        engine: Option<String>,
        only: Option<Vec<String>>,
        options: Option<Box<ContainerRestoreOptions>>,
        replaces: Option<Vec<String>>,
    ) -> Result<StartedReply> {
        let chosen =
            self.backup_to_restore(job, destination, snapshot, JobContent::Containers).await?;
        super::container_restore::start_containers(
            &self.runtime,
            chosen,
            engine,
            only.unwrap_or_default(),
            options.map(|o| *o).unwrap_or_default(),
            replaces.unwrap_or_default(),
        )
        .await
    }

    async fn wsl_restore_plan(
        &self,
        _ctx: &RequestContext,
        job: Option<String>,
        destination: Option<String>,
        snapshot: Option<String>,
        distro: Option<String>,
        options: Option<Box<WslRestoreOptions>>,
    ) -> Result<WslRestorePlanReply> {
        let chosen = self.backup_to_restore(job, destination, snapshot, JobContent::Wsl).await?;
        super::container_restore::wsl_plan(
            &self.runtime,
            chosen,
            distro,
            options.map(|o| *o).unwrap_or_default(),
        )
        .await
    }

    async fn wsl_restore(
        &self,
        _ctx: &RequestContext,
        job: Option<String>,
        destination: Option<String>,
        snapshot: Option<String>,
        distro: Option<String>,
        options: Option<Box<WslRestoreOptions>>,
        replaces: Option<Vec<String>>,
    ) -> Result<StartedReply> {
        let chosen = self.backup_to_restore(job, destination, snapshot, JobContent::Wsl).await?;
        super::container_restore::start_wsl(
            &self.runtime,
            chosen,
            distro,
            options.map(|o| *o).unwrap_or_default(),
            replaces.unwrap_or_default(),
        )
        .await
    }

    async fn wsl_terminal(
        &self,
        _ctx: &RequestContext,
        name: String,
        user: Option<String>,
    ) -> Result<TerminalReply> {
        self.runtime.containers.wsl_terminal(&name, user.as_deref())
    }

    fn event_stream(
        &self,
        _ctx: &RequestContext,
        topics: &[Topic],
    ) -> Result<broadcast::Receiver<StreamItem>> {
        Ok(self.runtime.subscribe_stream(topics))
    }

    /// The second tier, answered for the transport's gate.
    ///
    /// A locked vault is *not* confirmed, and says so through this as well as
    /// through `require_unlocked`. Which of the two errors the caller sees is
    /// decided by the gate running first, and `Locked` would be the more
    /// useful of the two — but a locked vault refuses these commands either
    /// way, so nothing turns on it.
    async fn confirmed(&self, _ctx: &RequestContext) -> bool {
        if self.runtime.store.lock().await.is_locked() {
            return false;
        }
        self.runtime.is_confirmed()
    }
}

// ---------------------------------------------------------------------------
// Support
// ---------------------------------------------------------------------------

impl DaemonHandler {
    /// Refuse, from a copy of superbackup that is not an installed one, what
    /// would change the machine's own settings. See [`super::throwaway_copy`].
    fn machine_settings_are_ours(&self, what: &str) -> Result<()> {
        match super::throwaway_copy(&self.runtime.paths) {
            None => Ok(()),
            Some(why) => Err(Error::Platform(format!(
                "This copy of superbackup does not change {what}, because {why}. Nothing was \
                 changed. Use the installed copy."
            ))),
        }
    }

    /// Resolve a client-supplied repository path, or refuse it.
    ///
    /// **This is the security boundary for every git action.** The `elevated`
    /// contract in the protocol says that nothing takes a path from a caller
    /// and acts on it with the daemon's privilege — and running `git` in a
    /// folder is emphatically acting on it: git reads that repository's own
    /// configuration, and `core.fsmonitor` there names a program git will
    /// execute. In the service instance the daemon is SYSTEM, so an
    /// unconstrained path would let any local user get code running as SYSTEM
    /// by leaving a repository somewhere and asking us to look at it.
    ///
    /// So the path is only ever accepted when it lies inside a folder the
    /// stored configuration already names as a job source — which is a set the
    /// caller can only change through `job.update`, itself gated. Symlinks are
    /// resolved before the comparison, because `sources/link -> C:\Windows`
    /// would otherwise pass a textual prefix check.
    async fn git_target(&self, path: &str) -> Result<PathBuf> {
        let config = self.config().await;
        let requested = PathBuf::from(path);
        if requested.as_os_str().is_empty() {
            return Err(Error::Validation("no folder was named".into()));
        }
        let resolved = std::fs::canonicalize(&requested)
            .map_err(|e| Error::io(format!("{} cannot be opened", requested.display()), e))?;

        let mut sources = Vec::new();
        for job in &config.jobs {
            for source in &job.sources {
                if let Ok(root) = std::fs::canonicalize(&source.path) {
                    if resolved.starts_with(&root) {
                        return Ok(resolved);
                    }
                    sources.push(root);
                }
            }
        }
        Err(Error::Validation(format!(
            "{} is not inside any folder a job backs up. Superbackup only acts on repositories              it has been asked to protect{}.",
            requested.display(),
            if sources.is_empty() {
                String::from(", and no job has any sources yet")
            } else {
                String::new()
            }
        )))
    }

    /// Put a git action in the activity log.
    ///
    /// Commits and pushes change the user's repositories and their remotes;
    /// an action that changed something and left no trace is the kind of thing
    /// that makes a tool feel untrustworthy the first time somebody wonders
    /// where a commit came from.
    fn record_git(&self, outcome: &superbackup_core::git::ActionOutcome) {
        let where_ = outcome.path.display().to_string();
        let event = if outcome.ok {
            Event::info(
                format!("git.{}", outcome.action),
                format!("{} in {}: {}", outcome.action, where_, outcome.detail),
            )
        } else {
            Event::warn(
                format!("git.{}", outcome.action),
                format!("{} failed in {}: {}", outcome.action, where_, outcome.detail),
            )
        };
        self.runtime.record_event(event);
    }

    /// React to `use_os_keychain` being switched on or off.
    ///
    /// Turning it off is destructive and immediate: the cache is the thing the
    /// user just withdrew consent for. Turning it on is best effort — the
    /// vault may be locked, in which case there is nothing to cache yet and
    /// the next unlock will do it.
    async fn apply_keychain_setting(&self, enabled: bool, unlocked: bool) {
        if !enabled {
            match super::keychain::forget(&self.runtime.paths).await {
                Ok(()) => self.runtime.record_event(Event::info(
                    "vault.keychain_cleared",
                    "The saved passphrase was removed. superbackup will ask for it again.",
                )),
                Err(e) => self.runtime.record_event(Event::new(
                    Severity::Warning,
                    "vault.keychain_not_cleared",
                    format!(
                        "The saved passphrase could not be removed from the keychain ({e}). Remove the superbackup entry by hand."
                    ),
                )),
            }
            return;
        }
        if !unlocked {
            // Nothing to cache: the passphrase is only in memory while open.
            return;
        }
        let Ok(passphrase) = self.runtime.master() else { return };
        match super::keychain::store(&self.runtime.paths, &passphrase).await {
            Ok(()) => self.runtime.record_event(Event::info(
                "vault.keychain_stored",
                "Your passphrase is now saved in this machine's credential store.",
            )),
            Err(e) => self.runtime.record_event(Event::new(
                Severity::Warning,
                "vault.keychain_failed",
                format!("{} ({e})", super::keychain::explain_unavailable()),
            )),
        }
    }

    /// Make sure a repository destination has a passphrase in the vault before
    /// its repository is created.
    ///
    /// Order matters and is not negotiable: a repository whose passphrase was
    /// never written to the vault is unopenable, and no amount of retrying
    /// recovers it. So the secret is generated and *saved* first, and only
    /// then does kopia create anything.
    async fn ensure_repository_passphrase(&self, needle: &str) -> Result<()> {
        let mut store = self.runtime.store.lock().await;
        let destination = resolve_destination(store.config(), needle)?.clone();
        if !destination.kind.is_repository() {
            return Ok(());
        }
        // A derived passphrase needs nothing stored; `destination_passphrase`
        // computes it from the master key.
        let source = destination
            .encryption
            .as_ref()
            .map(|e| e.passphrase_source)
            .unwrap_or(superbackup_core::model::PassphraseSource::Generated);
        if source == superbackup_core::model::PassphraseSource::DerivedFromMaster {
            return Ok(());
        }
        let Some(handle) = destination.passphrase_ref.clone() else {
            return Err(Error::Config(format!(
                "destination \"{}\" has no passphrase handle",
                destination.name
            )));
        };
        if store.secret(&handle)?.is_some() {
            return Ok(());
        }
        if source == superbackup_core::model::PassphraseSource::UserSupplied {
            return Err(Error::Config(format!(
                "\"{}\" is set to use a passphrase you supply, but none has been stored. Set it \
                 with `vault.set_secret` before creating the repository.",
                destination.name
            )));
        }
        // 32 random bytes, base64: 256 bits of entropy, and safe to pass
        // through an environment variable.
        let generated = superbackup_core::crypto::base64_for_upload(
            &superbackup_core::crypto::random_bytes(32)?,
        );
        store.put_secret(handle, Secret::from_string(generated))?;
        Ok(())
    }
}

/// Turn a kopia failure into the crate's error type for an IPC reply.
/// Map a driver failure onto the crate-wide error type.
///
/// For anything classified, the headline is the actionable sentence and
/// kopia's own words would only get in the way. For anything *un*classified it
/// is the reverse: `KopiaFailure::Unknown`'s headline is the literal string
/// "kopia reported an error", which tells nobody anything — and this function
/// used to pass exactly that and drop `detail` on the floor, so every
/// unrecognised failure reached the user as "kopia exited with status 1: kopia
/// reported an error." The one piece of information that would have explained
/// it was captured, carried all the way here, and then discarded.
/// A stand-in `RemoteConfigSource` for a document that came from a file.
///
/// `verify_pull_with` takes one because a pull always has a remote behind it.
/// An import does not, so this describes the only thing that is actually true:
/// nothing was fetched, and there is nowhere to push back to. Pinning is left
/// empty deliberately — a file cannot be pinned to a key the way a repository
/// can, and pretending it could would be a security claim we cannot honour.
fn imported_source() -> superbackup_core::model::RemoteConfigSource {
    superbackup_core::model::RemoteConfigSource {
        url: "file://imported".into(),
        branch: String::new(),
        path: String::new(),
        auth: superbackup_core::model::RemoteAuth::None,
        auto_pull: false,
        pull_interval_minutes: 0,
        allow_push: false,
        last_pull_at: None,
        last_known_commit: None,
        trusted_signers: Vec::new(),
    }
}

fn kopia_to_error(e: superbackup_core::kopia::KopiaError) -> Error {
    // Log the whole thing before narrowing it. The detail is already redacted
    // by the capture, and a failure nobody can explain afterwards is how a
    // bug report becomes unactionable.
    if let Some(detail) = &e.detail {
        tracing::warn!(
            command = %e.command,
            status = e.status.unwrap_or(-1),
            failure = ?e.failure,
            "kopia failed: {detail}"
        );
    } else {
        tracing::warn!(
            command = %e.command,
            status = e.status.unwrap_or(-1),
            failure = ?e.failure,
            "kopia failed and printed nothing that could be captured"
        );
    }

    let headline = match (&e.failure, &e.detail) {
        // Unclassified: kopia's own text is the only real information there
        // is, so it becomes the message rather than being hidden behind a
        // sentence that says nothing.
        (superbackup_core::kopia::KopiaFailure::Unknown, Some(detail)) => {
            format!("{} {detail}", e.message)
        }
        _ => e.message.clone(),
    };

    match e.failure.error_code() {
        ErrorCode::BadPassphrase => Error::BadPassphrase,
        ErrorCode::RepoNotConnected => Error::RepoNotConnected(headline),
        ErrorCode::RepoExists => Error::RepoExists(headline),
        ErrorCode::KopiaMissing => Error::KopiaMissing,
        ErrorCode::JobCancelled => Error::JobCancelled(headline),
        _ => Error::Kopia { status: e.status.unwrap_or(-1), stderr: headline },
    }
}

/// Can a folder be written to? Used by `dest.test` for folder mirrors, where
/// there is no repository to connect to.
async fn probe_directory(path: &std::path::Path) -> (bool, bool, Option<String>) {
    let path = path.to_path_buf();
    let result = tokio::task::spawn_blocking(move || {
        if let Err(e) = std::fs::create_dir_all(&path) {
            return (false, false, Some(format!("{e}")));
        }
        let probe = path.join(".superbackup-write-test");
        match std::fs::write(&probe, b"superbackup") {
            Ok(()) => {
                let _ = std::fs::remove_file(&probe);
                (true, true, None)
            }
            Err(e) => (true, false, Some(format!("{e}"))),
        }
    })
    .await;
    result.unwrap_or((false, false, Some("the write probe did not complete".into())))
}

/// Render a [`superbackup_core::remote::ConfigDiff`] as protocol changes.
fn describe_diff(diff: &superbackup_core::remote::ConfigDiff) -> Vec<ConfigChange> {
    let mut out = Vec::new();
    let sets = [
        ("job", &diff.jobs),
        ("destination", &diff.destinations),
        ("provider", &diff.providers),
        ("project", &diff.projects),
    ];
    for (entity, set) in sets {
        for (kind, changes) in [
            (ChangeKind::Added, &set.added),
            (ChangeKind::Removed, &set.removed),
            (ChangeKind::Modified, &set.modified),
        ] {
            for change in changes {
                out.push(ConfigChange {
                    kind,
                    entity: entity.to_string(),
                    id: Some(change.id),
                    name: change.name.clone(),
                    summary: match kind {
                        ChangeKind::Added => format!("{entity} \"{}\" would be added", change.name),
                        ChangeKind::Removed => {
                            format!("{entity} \"{}\" would be removed", change.name)
                        }
                        ChangeKind::Modified => {
                            format!("{entity} \"{}\" would change", change.name)
                        }
                    },
                });
            }
        }
    }
    if diff.machine_identity_changes {
        out.push(ConfigChange {
            kind: ChangeKind::Modified,
            entity: "settings".into(),
            id: None,
            name: "This machine".into(),
            summary: "The shared configuration describes a different machine identity; the local \
                      one is kept."
                .into(),
        });
    }
    out
}

/// An honest sentence about what a LocalSystem service can and cannot reach.
///
/// Shown after `service.install` rather than left for the user to discover
/// three days later when their OneDrive destination has never been written.
pub fn service_reach_summary(config: &superbackup_core::model::Config) -> String {
    let account = platform::service::ServiceAccount::LocalSystem;
    let mut unsupported = Vec::new();
    let mut degraded = Vec::new();
    for destination in &config.destinations {
        match platform::service::destination_support(
            &destination.kind,
            &account,
            ServiceScope::System,
        ) {
            platform::service::SupportLevel::Supported => {}
            platform::service::SupportLevel::Degraded { .. } => {
                degraded.push(destination.name.clone())
            }
            platform::service::SupportLevel::Unsupported { .. } => {
                unsupported.push(destination.name.clone())
            }
        }
    }
    if unsupported.is_empty() && degraded.is_empty() {
        return "Every destination is reachable from the service.".to_string();
    }
    let mut parts = Vec::new();
    if !unsupported.is_empty() {
        parts.push(format!(
            "The service cannot reach {}; back those up from the tray app instead.",
            unsupported.join(", ")
        ));
    }
    if !degraded.is_empty() {
        parts.push(format!("{} will work with caveats.", degraded.join(", ")));
    }
    parts.join(" ")
}

/// What to say when a destination exists but its repository does not yet.
///
/// Not an error: the user added a destination and has not yet run the one-time
/// step that initialises encrypted storage in it.
///
/// The wording has to carry three things, because the first version carried
/// none of them and the user quite reasonably asked what it meant. It must name
/// the right thing — a bucket is not a folder — say what a repository *is* in
/// terms of what it does for them, and say where the control lives, because
/// "use Create repository" is useless if you do not know which screen it is on.
pub(super) fn copy_no_repository_yet(kind: &DestinationKind, copy_of: Option<&str>) -> String {
    let place = match kind {
        DestinationKind::S3 { .. } => "bucket",
        DestinationKind::OneDrive { .. } => "OneDrive folder",
        DestinationKind::GoogleDrive { .. } => "Google Drive folder",
        _ => "folder",
    };
    // A copy has no "Create repository" step, and telling somebody to look for
    // one sends them to a button that is deliberately not there.
    //
    // Its repository is made by `sync-to` during the run of a job that backs
    // up the destination it copies from — so an empty one means no such run
    // has happened, which is a different fact with a different remedy.
    // Restoring from it said only "This destination is not connected to its
    // repository": true, unexplanatory, and leading nowhere.
    if let Some(source) = copy_of {
        return format!(
            "The {place} is reachable and empty. This destination is a copy of {source:?}, and a              copy is made while a job runs — there is nothing here until a job that backs up              {source:?} also includes this destination. Nothing has been copied yet, so there is              nothing to restore."
        );
    }
    format!(
        "The {place} is reachable, but it has no backup repository in it yet. A repository          is the encrypted store superbackup writes snapshots into, and it is created once          per destination. Open this destination from the Destinations list and choose          \"Create repository\" to set it up."
    )
}

/// The name of the destination this one copies from, when it copies from one.
pub(super) fn replica_source_name(
    config: &superbackup_core::model::Config,
    destination: &superbackup_core::model::Destination,
) -> Option<String> {
    let source = destination.replicate_from?;
    Some(
        config
            .destination(&source)
            .map(|d| d.name.clone())
            .unwrap_or_else(|| "its source".to_string()),
    )
}

/// What a successful credential check actually established.
///
/// Says "signed in" rather than "connected", because that is the stronger and
/// more useful claim: the endpoint verified a signature, so the key pair is
/// right and the clock is close enough. The bucket count is the evidence.
fn copy_buckets_visible(count: usize) -> String {
    match count {
        0 => "The credentials were accepted. This account owns no buckets yet.".to_string(),
        1 => "The credentials were accepted; 1 bucket is visible.".to_string(),
        n => format!("The credentials were accepted; {n} buckets are visible."),
    }
}

/// Is this path directly inside this account's SSH key folder?
///
/// The boundary for a key that is no longer on disk, where `ssh::discover`
/// cannot vouch for it. Compares the parent folder only, so nothing carrying a
/// `..` and nothing outside `~/.ssh` gets through.
fn in_key_folder(path: &std::path::Path) -> bool {
    let Some(folder) = superbackup_core::credentials::ssh::ssh_dir() else {
        return false;
    };
    path.parent().map(|p| p == folder).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names in a real repository — read off one on disk, not guessed —
    /// against the names that live beside it. `_superbackup` holds the machine
    /// identities and must outlive the repository next to it; a user's own
    /// folders must survive too.
    #[test]
    fn clearing_a_repository_leaves_what_is_not_kopias() {
        for kopias in [
            ".shards",
            "kopia.repository.f",
            "kopia.blobcfg.f",
            "kopia.maintenance.f",
            "p00",
            "q4e",
            "s3f",
            "xn0",
            "xe1",
            "_lo",
            "xe1.f",
            "xw1788377916.f",
        ] {
            assert!(is_kopia_blob_name(kopias), "{kopias} is kopia's own");
        }
        for theirs in [
            "_superbackup",
            "notes",
            "music",
            "photos",
            "projects",
            "node_modules",
            "package.json",
            "Documents",
            "README.txt",
            "",
        ] {
            assert!(!is_kopia_blob_name(theirs), "{theirs} is not kopia's to delete");
        }
    }

    /// The gate that makes this command safe to point at anything: without a
    /// `kopia.repository` in the folder it deletes nothing at all, so a
    /// destination misconfigured to a documents folder cannot empty it.
    #[tokio::test]
    async fn a_folder_that_is_not_a_repository_is_never_cleared() {
        let dir = scratch_dir("not-a-repo");
        // Shaped exactly like shard directories, and not to be touched.
        for name in ["pdf", "src", "q4e"] {
            std::fs::create_dir(dir.join(name)).expect("create");
        }
        let err = clear_repository_folder(&dir, false).await.expect_err("must refuse");
        assert!(matches!(err, Error::Validation(_)), "{err:?}");
        for name in ["pdf", "src", "q4e"] {
            assert!(dir.join(name).exists(), "{name} was deleted anyway");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// And inside a real repository root, the blobs go and everything else —
    /// the identity folder above all — stays and is named in the answer.
    #[tokio::test]
    async fn clearing_a_repository_reports_what_it_kept() {
        let dir = scratch_dir("clear-repo");
        std::fs::write(dir.join("kopia.repository.f"), b"{}").expect("write");
        std::fs::write(dir.join("xe1.f"), b"blob").expect("write");
        for name in ["p00", "q4e", "_lo"] {
            std::fs::create_dir(dir.join(name)).expect("create");
            std::fs::write(dir.join(name).join("84f"), b"blob").expect("write");
        }
        std::fs::create_dir(dir.join("_superbackup")).expect("create");
        std::fs::write(dir.join("_superbackup").join("README.txt"), b"hi").expect("write");

        // A rehearsal first: it must find exactly what the real run will
        // delete, and leave every one of them in place. A dry run that got
        // this wrong would be worse than none — it is the evidence the user
        // agrees on before the irreversible half.
        let rehearsal = clear_repository_folder(&dir, true).await.expect("dry run");
        assert_eq!(rehearsal.removed, 5, "the rehearsal counts what the real run would take");
        assert_eq!(rehearsal.preserved, vec!["_superbackup".to_string()]);
        assert!(dir.join("kopia.repository.f").exists(), "a dry run deletes nothing");
        assert!(dir.join("p00").exists(), "including directories");
        assert!(rehearsal.sample.contains(&"p00".to_string()), "{:?}", rehearsal.sample);

        let cleared = clear_repository_folder(&dir, false).await.expect("cleared");
        assert_eq!(cleared.removed, 5, "kopia.repository.f, xe1.f, p00, q4e, _lo");
        assert_eq!(cleared.preserved, vec!["_superbackup".to_string()]);
        assert!(dir.join("_superbackup/README.txt").exists(), "the identities survive");
        assert!(!dir.join("p00").exists());
        assert!(!dir.join("kopia.repository.f").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn scratch_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("sb-{tag}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("create scratch");
        dir
    }

    /// The restore browser addresses an *object*, and passing a manifest id
    /// is what stopped it ever listing anything: kopia answered `invalid
    /// content ID: "3e0f…" (17 vs 33)`. The two ids cannot be confused by
    /// shape, so telling them apart is exact rather than a guess.
    #[test]
    fn a_manifest_id_is_never_mistaken_for_an_object_id() {
        // What `snapshot.list` reports: 32 hex characters, no prefix.
        assert!(!is_object_id("3e0f129d2f627d3bffdbc03aed2c95e1"));
        // What `kopia show` wants: `k` and 64 hex characters.
        assert!(is_object_id("k631816d2e632adec48a21d05dfbc873cf4e1e9ec27eae3643582504d78eae2a4"));
        // Neither.
        assert!(!is_object_id(""));
        assert!(!is_object_id("k"));
        assert!(!is_object_id("knot-hex-at-all-but-quite-long-indeed-really"));
        // A manifest id that happens to begin with `k` is still too short.
        assert!(!is_object_id("k3e0f129d2f627d3bffdbc03aed2c95"));
    }

    #[test]
    fn browse_targets_are_built_without_letting_a_path_escape() {
        assert_eq!(browse_target("k123", "").ok(), Some("k123".to_string()));
        assert_eq!(browse_target("k123", "/src/main.rs").ok(), Some("k123/src/main.rs".into()));
        assert_eq!(browse_target("k123", "src\\lib").ok(), Some("k123/src/lib".into()));
        assert!(browse_target("k123", "../../etc/passwd").is_err());
        assert!(browse_target("k1/23", "x").is_err());
        assert!(browse_target("  ", "x").is_err());
    }

    #[test]
    fn conflict_policies_map_onto_flags_kopia_actually_has() {
        let skip = restore_options(ConflictPolicy::Skip).expect("skip");
        assert!(skip.skip_existing && !skip.overwrite_files);
        let over = restore_options(ConflictPolicy::Overwrite).expect("overwrite");
        assert!(over.overwrite_files && !over.skip_existing);
        let fail = restore_options(ConflictPolicy::Fail).expect("fail");
        assert!(!fail.overwrite_files && !fail.skip_existing);
        // Refused rather than approximated: see the function's documentation.
        assert!(restore_options(ConflictPolicy::KeepBoth).is_err());
    }

    #[test]
    fn paths_are_normalised_for_the_reply() {
        assert_eq!(normalised_path("/a//b/./c"), "a/b/c");
        assert_eq!(normalised_path(""), "");
        assert_eq!(normalised_path("a\\b"), "a/b");
    }

    #[test]
    fn a_service_summary_names_what_local_system_cannot_reach() {
        let mut config = superbackup_core::model::Config::default();
        config
            .destinations
            .push(superbackup_core::engine::testing::test_mirror("mapped", r"H:\backups"));
        let summary = service_reach_summary(&config);
        if cfg!(windows) {
            assert!(summary.contains("mapped"), "{summary}");
        }
    }
}
