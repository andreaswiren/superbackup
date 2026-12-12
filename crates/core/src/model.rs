//! The configuration domain model.
//!
//! This is the shared contract between the GUI, the CLI, the scheduler and the
//! Kopia driver. It is serialised to `config.json` (non-secret) and, for the
//! fields marked as secret, into the encrypted vault (`config.sbvault`).
//!
//! Invariant: **no secret material ever appears in this module.** Anything that
//! would be a password, key, or token is stored here as a [`SecretRef`] — a
//! stable handle that is resolved against the unlocked vault at use time.
//!
//! Shape of the world:
//!
//! ```text
//! StorageProvider  (credentials + endpoint, e.g. "StorJ eu-1")
//!        |  1..n
//! Destination      (provider + bucket + prefix, or a local path)
//!        |  n..n
//! Job              (sources -> many destinations, schedule, exclusions)
//!        |  n..1
//! Project          (grouping only)
//! ```
//!
//! A provider is defined once and reused by every destination that lives on
//! it. A destination pins a bucket and a key prefix, and may override the
//! provider credentials when that particular bucket uses its own key pair.
//!
//! # Chained destinations
//!
//! A destination may declare itself a **replica** of another
//! ([`Destination::replicate_from`]): instead of the job's sources being read,
//! chunked and encrypted a second time, the source destination's repository is
//! copied blob-for-blob with `kopia repository sync-to`. See
//! [`Destination::replicate_from`] for the constraints that fall out of how
//! kopia implements that, the most important of which is that **a replica is
//! the same repository, with the same encryption key and the same
//! passphrase** — it is not, and cannot be, independently keyed.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use uuid::Uuid;

/// Bump when a breaking change lands in the on-disk shapes below. The loader
/// migrates forward and refuses to load anything newer than it understands.
///
/// * 1 — first versioned schema.
/// * 2 — [`Destination::replicate_from`]. The bump is deliberate even though
///   the field has a serde default: an older build would silently drop it and
///   then *create a separate, independently keyed repository* at a destination
///   the user believes is a replica. Refusing to open the document is the only
///   safe way for an older build to behave, and refusing is exactly what the
///   version check makes it do.
///
/// Not every added field earns a bump, and the difference is what an older
/// build would *do* with the field missing, not whether the field is new.
/// [`ProviderKind::S3::admin_url`] is documentation: an older build that drops
/// it loses a bookmark and behaves identically in every other respect, so it
/// is a plain `#[serde(default)]` addition and the version stays at 2. The
/// test is always "would an older build act wrongly?", and for a link nobody
/// connects to the answer is no.
///
/// [`ProviderKind::GoogleDrive`] and [`DestinationKind::GoogleDrive`] did not
/// earn one either, by the same test. They are new *variants* rather than new
/// fields, so an older build cannot drop them and carry on: it fails to parse
/// the document at all, which is a refusal — the safe behaviour — reached
/// without a bump. Bumping would have bought a tidier sentence for that
/// refusal at the price of locking every older build out of every
/// configuration this one saves, including the ones with no Google Drive in
/// them.
///
/// [`JobContent::Containers`] and [`JobContent::Wsl`] are the same case again
/// and get the same answer. A job of either kind carries a variant an older
/// build does not know, so that build refuses the whole document rather than
/// loading the job as an empty files job. The two fields that came with them,
/// [`Job::containers`] and [`Job::wsl`], are `None` for every other job and
/// are not written at all when they are, so a configuration with no such job
/// is what it was and still opens in an older build.
/// [`Settings::containers`] is defaults and a folder: an older build that
/// drops it backs up exactly as before, because it backs up no containers.
pub const CONFIG_SCHEMA_VERSION: u32 = 2;

/// How many `replicate_from` hops a chain may have.
///
/// Kopia places no limit — a replica is byte-identical to its source, so a
/// replica of a replica is well defined and works. The cap exists so a
/// malformed or hostile document cannot make chain resolution walk a very long
/// list, and so the run order of one job stays comprehensible to the person
/// reading it. Eight is far beyond any real topology.
pub const MAX_REPLICATION_DEPTH: usize = 8;

// ---------------------------------------------------------------------------
// Secret handles
// ---------------------------------------------------------------------------

/// A stable reference to a secret held in the encrypted vault.
///
/// The plaintext never touches `config.json`, log output, IPC responses, or
/// crash reports. Resolving a `SecretRef` requires an unlocked vault.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretRef(pub String);

impl SecretRef {
    pub fn new(kind: &str, owner: &Uuid) -> Self {
        SecretRef(format!("{kind}:{owner}"))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for SecretRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

// ---------------------------------------------------------------------------
// Top-level configuration
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Identity of this machine; drives per-PC destination folder naming.
    pub machine: MachineIdentity,
    #[serde(default)]
    pub settings: Settings,
    /// Reusable credential + endpoint definitions. Referenced by destinations.
    #[serde(default)]
    pub providers: Vec<StorageProvider>,
    #[serde(default)]
    pub destinations: Vec<Destination>,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub jobs: Vec<Job>,
    #[serde(default)]
    pub remote: Option<RemoteConfigSource>,
    #[serde(default)]
    pub updated_at: Option<DateTime<Utc>>,
}

fn default_schema_version() -> u32 {
    CONFIG_SCHEMA_VERSION
}

impl Default for Config {
    fn default() -> Self {
        Config {
            schema_version: CONFIG_SCHEMA_VERSION,
            machine: MachineIdentity::default(),
            settings: Settings::default(),
            providers: Vec::new(),
            destinations: Vec::new(),
            projects: Vec::new(),
            jobs: Vec::new(),
            remote: None,
            updated_at: None,
        }
    }
}

impl Config {
    pub fn job(&self, id: &Uuid) -> Option<&Job> {
        self.jobs.iter().find(|j| &j.id == id)
    }
    pub fn job_mut(&mut self, id: &Uuid) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| &j.id == id)
    }
    pub fn destination(&self, id: &Uuid) -> Option<&Destination> {
        self.destinations.iter().find(|d| &d.id == id)
    }
    pub fn provider(&self, id: &Uuid) -> Option<&StorageProvider> {
        self.providers.iter().find(|p| &p.id == id)
    }
    pub fn project(&self, id: &Uuid) -> Option<&Project> {
        self.projects.iter().find(|p| &p.id == id)
    }

    /// Every destination that sits on a given provider.
    pub fn destinations_using(&self, provider_id: &Uuid) -> Vec<&Destination> {
        self.destinations.iter().filter(|d| d.kind.provider_id() == Some(provider_id)).collect()
    }

    /// Every job that writes to a given destination.
    pub fn jobs_using(&self, destination_id: &Uuid) -> Vec<&Job> {
        self.jobs.iter().filter(|j| j.destination_ids.contains(destination_id)).collect()
    }

    /// The destination a replica is synchronised from, if it is one and the
    /// source still exists.
    pub fn replication_source(&self, destination: &Destination) -> Option<&Destination> {
        self.destination(destination.replicate_from.as_ref()?)
    }

    /// Every destination that replicates *from* this one, in configuration
    /// order. Direct dependants only, not the whole subtree.
    pub fn replicas_of(&self, destination_id: &Uuid) -> Vec<&Destination> {
        self.destinations
            .iter()
            .filter(|d| d.replicate_from.as_ref() == Some(destination_id))
            .collect()
    }

    /// Walk `destination` up its chain to the destination that is actually
    /// backed up from sources.
    ///
    /// This is the destination whose repository — and therefore whose
    /// encryption key and passphrase — the whole chain shares, which is why
    /// every secret lookup for a replica has to start here rather than at the
    /// replica itself.
    ///
    /// Returns `None` when the chain is broken (a dangling `replicate_from`)
    /// or cyclic. Both are rejected by [`crate::config::validate`], so a caller
    /// holding a validated config may treat `None` as "not a replica"; a
    /// caller holding a leniently loaded one must handle it, which is why this
    /// returns an `Option` rather than looping forever or panicking.
    pub fn replication_root<'a>(&'a self, destination: &'a Destination) -> Option<&'a Destination> {
        let mut current = destination;
        let mut seen: Vec<Uuid> = vec![current.id];
        for _ in 0..MAX_REPLICATION_DEPTH {
            let Some(parent_id) = current.replicate_from else { return Some(current) };
            if seen.contains(&parent_id) {
                return None;
            }
            seen.push(parent_id);
            current = self.destination(&parent_id)?;
        }
        None
    }

    /// `destination`'s chain from its root down to itself, root first.
    ///
    /// Empty when the chain is broken or cyclic, for the reasons given on
    /// [`Config::replication_root`].
    pub fn replication_chain<'a>(&'a self, destination: &'a Destination) -> Vec<&'a Destination> {
        let mut chain: Vec<&Destination> = Vec::new();
        let mut current = destination;
        for _ in 0..=MAX_REPLICATION_DEPTH {
            chain.push(current);
            let Some(parent_id) = current.replicate_from else {
                chain.reverse();
                return chain;
            };
            if chain.iter().any(|d| d.id == parent_id) {
                return Vec::new();
            }
            match self.destination(&parent_id) {
                Some(parent) => current = parent,
                None => return Vec::new(),
            }
        }
        Vec::new()
    }

    /// Resolve a job by UUID, by exact name, or by unambiguous name prefix.
    /// This is what makes `superbackup run dev-code` work from the CLI.
    pub fn resolve_job(&self, needle: &str) -> Option<&Job> {
        resolve_by_name(needle, self.jobs.iter(), |j| (&j.id, &j.name))
    }
    pub fn resolve_destination(&self, needle: &str) -> Option<&Destination> {
        resolve_by_name(needle, self.destinations.iter(), |d| (&d.id, &d.name))
    }
    pub fn resolve_provider(&self, needle: &str) -> Option<&StorageProvider> {
        resolve_by_name(needle, self.providers.iter(), |p| (&p.id, &p.name))
    }
}

/// Shared UUID / exact-name / unambiguous-prefix lookup used by the CLI.
/// An ambiguous prefix returns `None` so the caller can report the ambiguity
/// rather than silently acting on the wrong object.
fn resolve_by_name<'a, T, I, F>(needle: &str, items: I, key: F) -> Option<&'a T>
where
    I: Iterator<Item = &'a T> + Clone,
    F: Fn(&'a T) -> (&'a Uuid, &'a String),
{
    if let Ok(id) = Uuid::parse_str(needle) {
        return items.clone().find(|t| key(t).0 == &id);
    }
    if let Some(hit) = items.clone().find(|t| key(t).1.eq_ignore_ascii_case(needle)) {
        return Some(hit);
    }
    let lower = needle.to_ascii_lowercase();
    let mut matches = items.filter(|t| key(t).1.to_ascii_lowercase().starts_with(&lower));
    let first = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    Some(first)
}

// ---------------------------------------------------------------------------
// Machine identity
// ---------------------------------------------------------------------------

/// Identifies this PC inside a shared destination that may hold backups from
/// many machines. Written to `<destination>/_superbackup/machines/<id>.json`
/// so that a human (or another install) opening the destination can tell at a
/// glance which folder belongs to which computer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MachineIdentity {
    /// Stable random v4 UUID generated on first run. Deliberately *not*
    /// derived from hardware serials, so it cannot be used to fingerprint the
    /// machine beyond this application.
    pub id: Uuid,
    /// Human-friendly label, defaults to the hostname, editable in Settings.
    pub label: String,
    pub hostname: String,
    pub os: String,
    pub os_version: String,
    pub arch: String,
    pub username: String,
    /// `<sanitised-label>-<first 8 of id>` — the on-disk folder name used
    /// under every destination root. Stable for the life of the install.
    pub slug: String,
    pub created_at: DateTime<Utc>,
}

impl MachineIdentity {
    /// Is this the identity `Default` mints, rather than one detected from the
    /// machine it is running on?
    ///
    /// Used to decide whether adopting the real hostname as the label is a
    /// correction or would be overwriting a name the user chose. `"this-pc"`
    /// and `"unknown"` are the two literals below and nothing else produces
    /// them together: `detect` sets both from the host, and a user who renames
    /// the machine changes `label` alone.
    pub fn is_placeholder(&self) -> bool {
        self.label == "this-pc" && self.hostname == "unknown"
    }
}

impl Default for MachineIdentity {
    fn default() -> Self {
        let id = Uuid::new_v4();
        MachineIdentity {
            id,
            label: "this-pc".into(),
            hostname: "unknown".into(),
            os: std::env::consts::OS.into(),
            os_version: String::new(),
            arch: std::env::consts::ARCH.into(),
            username: String::new(),
            slug: format!("this-pc-{}", &id.simple().to_string()[..8]),
            created_at: Utc::now(),
        }
    }
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Explicit path to the kopia executable. `None` means "discover it".
    ///
    /// When set, superbackup uses exactly this binary and never manages it —
    /// a user who has pinned their own build has said something deliberate,
    /// and silently replacing it would be wrong.
    pub kopia_path: Option<PathBuf>,
    #[serde(default)]
    pub kopia: KopiaManagement,
    /// How superbackup looks for its own updates. See
    /// [`crate::update::SelfUpdateSettings`].
    #[serde(default)]
    pub self_update: crate::update::SelfUpdateSettings,
    /// Repository folders the user has marked as somebody else's code: a
    /// clone they read and never commit to.
    ///
    /// Stored as absolute paths in the configuration rather than as a marker
    /// file inside the repository, because writing into a checkout we were
    /// asked to leave alone is exactly what this setting says not to do.
    #[serde(default)]
    pub external_git_repos: Vec<PathBuf>,
    /// SSH keys included in the key backup: copied into your own encrypted
    /// repositories along with everything else.
    #[serde(default)]
    pub backed_up_keys: Vec<PathBuf>,
    /// SSH keys sealed into the shared bundle, so another machine can have
    /// them. Sealed under the master passphrase — see
    /// [`crate::credentials::KeyBundle`] for why that is not optional.
    #[serde(default)]
    pub synced_keys: Vec<PathBuf>,
    /// Where the sealed bundle is written. A folder inside OneDrive, or one a
    /// destination mirrors to a bucket.
    #[serde(default)]
    pub key_sync_folder: Option<PathBuf>,
    pub start_at_login: bool,
    pub start_minimised: bool,
    pub run_as_service: bool,
    pub theme: Theme,
    pub notifications: NotificationSettings,
    pub bandwidth: BandwidthSettings,
    /// Global scheduling suppression, set by "Pause for X hours" in the tray.
    pub pause: PauseState,
    /// Do not start scheduled jobs while on a metered connection.
    pub skip_on_metered: bool,
    /// Do not start scheduled jobs while running on battery.
    pub skip_on_battery: bool,
    /// Warn when a volume superbackup writes to is running out of room.
    /// See [`crate::platform::disk`].
    #[serde(default)]
    pub disk_space: crate::platform::disk::DiskSpaceSettings,
    /// Read the backups back, now and then, and check they are still readable.
    #[serde(default)]
    pub integrity: IntegritySettings,
    /// Run schedules that elapsed while the PC was asleep or powered off.
    pub run_missed_on_start: bool,
    /// Wake this machine from sleep when a scheduled job is due, and hold it
    /// awake until the run finishes.
    ///
    /// Off by default. Waking somebody's machine at two in the morning is a
    /// surprising thing for a program to do, and a surprise is not a sensible
    /// default however useful it is once asked for. See
    /// [`crate::platform::wake`] for what it can and cannot reach.
    #[serde(default)]
    pub wake_for_backups: bool,
    /// Keep the vault key in memory for this long after the last GUI action.
    /// 0 = lock immediately when the window closes.
    pub auto_lock_minutes: u32,
    /// Remember the master passphrase so this machine can open its own vault
    /// at login and run its backups unattended.
    ///
    /// **On by default**, which it was not before, and the reason is the
    /// second tier rather than a change of mind about the trade. Previously an
    /// unlocked vault meant "a person is present" as well as "the keys are
    /// here", so remembering the passphrase handed the whole configuration to
    /// anyone who reached the logged-in account — and it was rightly off.
    ///
    /// Now the two are separate. Opening the vault this way runs backups and
    /// nothing else: changing a job, a destination, a credential or a setting
    /// asks for the passphrase, every time, whatever is in the keychain. See
    /// [`crate::ipc::protocol::flag::operational`] for exactly where the line
    /// falls, and `docs/compliance/THREAT_MODEL.md` §5 for what it costs.
    ///
    /// The alternative default is worse than it sounds. A backup tool that
    /// silently stops backing up whenever nobody has typed a passphrase today
    /// is a backup tool that is not there on the morning it is needed: on the
    /// author's own machine this cost 51 consecutive scheduled runs.
    ///
    /// What is stored is never the passphrase itself. See
    /// `crates/app/src/daemon/keychain.rs`.
    pub use_os_keychain: bool,
    pub log_level: LogLevel,
    pub log_retention_days: u32,
    /// Concurrent job executions. Kopia parallelises within a single snapshot.
    pub max_parallel_jobs: u32,
    /// Write a small identifying manifest next to the backups at every
    /// destination that has a local path.
    ///
    /// On by default. It costs a few hundred bytes and it is the difference,
    /// during a disaster recovery, between a drive full of opaque folders and
    /// a drive that says which computer each folder came from and when it was
    /// last written. See
    /// [`crate::platform::identity::write_manifest`].
    ///
    /// It contains no secret and no file names — a label, a hostname, an OS
    /// version, and timestamps — but it is *identifying*, which is why it can
    /// be switched off.
    #[serde(default = "default_true")]
    pub write_machine_manifest: bool,
    /// Backing up containers and WSL distributions: what a new job starts
    /// out with, and where a run puts things before they are uploaded.
    #[serde(default)]
    pub containers: ContainerSettings,
}

/// Settings › Containers & WSL.
///
/// Two kinds of thing live here, and the difference matters to whoever reads
/// them:
///
/// - **Defaults for jobs that do not exist yet.** `consistency`,
///   `always_stop_databases`, `stop_timeout_secs`, `images`,
///   `wsl_when_running`, `wsl_wait_minutes` and `wsl_start_again` are what
///   the window's sheets and `superbackup job create` start a new job with.
///   A job that exists carries its own values ([`ContainerSource`],
///   [`WslSource`]) and changing these does not change it.
/// - **What every run uses.** `staging_dir` and `delete_staging_after_run`
///   are read by the run itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContainerSettings {
    /// What happens to a container while its volumes are copied.
    pub consistency: Consistency,
    /// Stop recognised database images whatever `consistency` says.
    pub always_stop_databases: bool,
    /// Seconds a container is given to stop before its engine kills it. A
    /// container that declares its own (`stop_grace_period`) keeps it.
    pub stop_timeout_secs: u32,
    /// How images are kept. An image no registry has is kept in full
    /// whatever this says.
    pub images: ImageMode,
    /// What a scheduled whole-distribution backup does when the distribution
    /// is running. An export force-stops it; see [`WhenRunning`].
    pub wsl_when_running: WhenRunning,
    /// How long [`WhenRunning::WaitThenSkip`] waits.
    pub wsl_wait_minutes: u32,
    /// Start a distribution again after its export, if it was running.
    pub wsl_start_again: bool,
    /// Where a run writes volume copies, image archives and distribution
    /// exports before they are backed up. `None` is a folder under
    /// superbackup's own data directory.
    ///
    /// It holds what a snapshot will hold — a container's environment, a
    /// distribution's whole disk — unencrypted, for the length of a run. The
    /// folder a run makes inside it is private to this account.
    pub staging_dir: Option<PathBuf>,
    /// Remove what was staged as soon as the run ends. Off keeps the last
    /// run's files until the next run of the same job replaces them.
    pub delete_staging_after_run: bool,
}

impl Default for ContainerSettings {
    fn default() -> Self {
        ContainerSettings {
            consistency: Consistency::Stop,
            always_stop_databases: true,
            stop_timeout_secs: DEFAULT_STOP_TIMEOUT_SECS,
            images: ImageMode::ReferenceOnly,
            wsl_when_running: WhenRunning::WaitThenSkip,
            wsl_wait_minutes: DEFAULT_WSL_WAIT_MINUTES,
            wsl_start_again: true,
            staging_dir: None,
            delete_staging_after_run: true,
        }
    }
}

/// Seconds a container gets to stop when nothing says otherwise. More
/// generous than Docker's own ten.
pub const DEFAULT_STOP_TIMEOUT_SECS: u32 = 30;
/// The longest a job may ask a container to be waited for. Past an hour the
/// setting is a mistake, not a preference.
pub const MAX_STOP_TIMEOUT_SECS: u32 = 3600;
/// Minutes a scheduled export waits for a distribution to stop being used.
pub const DEFAULT_WSL_WAIT_MINUTES: u32 = 30;
/// The longest that wait may be set to: a day.
pub const MAX_WSL_WAIT_MINUTES: u32 = 24 * 60;

/// How often, and how hard, to check that the backups can still be read.
///
/// # Why this is not simply "on, nightly, in full"
///
/// Because a check that costs as much as the backup is a check people turn
/// off. Verifying every object of every snapshot means downloading the entire
/// repository from the destination — for an S3 bucket that is the whole
/// archive over the network, and a bill, every time.
///
/// So the two halves are separated. The structural check is cheap and always
/// runs: it walks every snapshot and confirms that every object it references
/// exists and that the index agrees. Reading content back is what costs, and
/// only a sample of it is read — enough that a destination which has started
/// losing data says so within a few cycles, long before anybody needs it.
///
/// The default cadence is weekly. Bit rot and a bucket quietly dropping
/// objects are slow failures; the thing that matters is noticing at all, and
/// noticing on Tuesday rather than Monday costs nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IntegritySettings {
    /// Check at all. On: a backup nobody has ever read back is a hope rather
    /// than a backup.
    pub enabled: bool,
    /// Days between checks of one destination. Never more than once a day —
    /// see the type's own documentation for why.
    pub interval_days: u32,
    /// Percentage of file contents to download and rehash, 0 to check
    /// structure only.
    pub sample_percent: f32,
    /// Skip while the machine is on battery or a metered connection.
    ///
    /// The check is deliberately unnoticeable, and downloading a slice of a
    /// repository over somebody's phone tether is the opposite of that.
    pub only_when_convenient: bool,
}

impl Default for IntegritySettings {
    fn default() -> IntegritySettings {
        IntegritySettings {
            enabled: true,
            interval_days: 7,
            // Two per cent of a 50 GB repository is a gigabyte, which is a
            // real download and a real check; the structural half covers
            // everything else and costs almost nothing.
            sample_percent: 2.0,
            only_when_convenient: true,
        }
    }
}

impl IntegritySettings {
    /// The shortest gap this will ever run at.
    ///
    /// A floor rather than a validation error, because the setting is a
    /// preference and not a promise: somebody who types 0 means "as often as
    /// possible", and as often as possible is once a day.
    pub const MINIMUM_INTERVAL_DAYS: u32 = 1;

    /// Is this destination due?
    ///
    /// `last` is when it was last verified. A destination that has never been
    /// verified is due immediately — that is the first check, and the one most
    /// likely to find a destination that never worked at all.
    pub fn due(&self, last: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
        if !self.enabled {
            return false;
        }
        let Some(last) = last else {
            return true;
        };
        let days = self.interval_days.max(IntegritySettings::MINIMUM_INTERVAL_DAYS) as i64;
        now >= last + chrono::Duration::days(days)
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            external_git_repos: Vec::new(),
            backed_up_keys: Vec::new(),
            synced_keys: Vec::new(),
            key_sync_folder: None,
            kopia_path: None,
            kopia: KopiaManagement::default(),
            self_update: crate::update::SelfUpdateSettings::default(),
            start_at_login: true,
            start_minimised: true,
            run_as_service: false,
            theme: Theme::System,
            notifications: NotificationSettings::default(),
            bandwidth: BandwidthSettings::default(),
            pause: PauseState::default(),
            skip_on_metered: true,
            skip_on_battery: false,
            run_missed_on_start: true,
            disk_space: Default::default(),
            wake_for_backups: false,
            integrity: IntegritySettings::default(),
            auto_lock_minutes: 30,
            use_os_keychain: true,
            log_level: LogLevel::Info,
            log_retention_days: 30,
            max_parallel_jobs: 1,
            write_machine_manifest: true,
            containers: ContainerSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    System,
    Light,
    Dark,
}

/// How superbackup looks after the `kopia` binary it depends on.
///
/// Kopia is a hard prerequisite: without it, repository destinations cannot
/// work at all. Rather than presenting a new user with an installation errand,
/// superbackup fetches a verified build from Kopia's own GitHub releases on
/// first run and keeps it current.
///
/// That convenience is also a supply-chain decision, so it is bounded: the
/// download must come from the pinned upstream repository, its SHA-256 must
/// match the checksum file published with the same release, and the binary is
/// only moved into place after verification. See
/// `docs/compliance/THREAT_MODEL.md` §A8.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct KopiaManagement {
    /// Download and install kopia automatically when it is missing.
    ///
    /// On by default: a backup tool that cannot back up until the user has
    /// completed a separate installation is a backup tool that does not run.
    pub auto_install: bool,
    /// Check GitHub for a newer kopia release and offer or apply the upgrade.
    pub auto_update: UpdatePolicy,
    /// Minimum hours between update checks. Prevents a machine that restarts
    /// often from hammering the GitHub API, which is rate-limited per IP.
    pub check_interval_hours: u32,
    /// Upstream repository, as `owner/name`. Configurable so an organisation
    /// can point at an internal mirror, but any change moves the trust anchor
    /// and the interface says so.
    pub source_repo: String,
    /// Accept pre-release builds. Off by default.
    pub allow_prerelease: bool,
    /// Refuse to run against a kopia older than this. Guards against a
    /// downgrade attack and against genuinely incompatible old releases.
    pub minimum_version: String,
    /// Pin an exact version and stop tracking latest, for reproducible
    /// deployments.
    pub pinned_version: Option<String>,
    /// Prefer a kopia already on `PATH` over the managed one.
    ///
    /// True by default: if the user has installed kopia themselves, that is
    /// the one they expect to be used.
    pub prefer_system_binary: bool,
    /// When the last update check happened, so `check_interval_hours` can be
    /// honoured across restarts.
    pub last_check_at: Option<DateTime<Utc>>,
    /// The version currently installed under superbackup's own directory.
    pub managed_version: Option<String>,
}

impl Default for KopiaManagement {
    fn default() -> Self {
        KopiaManagement {
            auto_install: true,
            auto_update: UpdatePolicy::Notify,
            check_interval_hours: 24,
            source_repo: "kopia/kopia".into(),
            allow_prerelease: false,
            // Kopia's snapshot JSON output and repository flags settled by
            // 0.17; below that the driver's parsers cannot be relied upon.
            minimum_version: "0.17.0".into(),
            pinned_version: None,
            prefer_system_binary: true,
            last_check_at: None,
            managed_version: None,
        }
    }
}

/// What to do when a newer kopia release exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdatePolicy {
    /// Never check.
    Off,
    /// Check, and tell the user. Nothing is replaced without a decision.
    ///
    /// The default. Kopia is the component that reads and writes the
    /// repository, so swapping it underneath a working setup without asking
    /// is not a decision superbackup should make on the user's behalf.
    #[default]
    Notify,
    /// Check and install, but never while a job is running.
    Automatic,
}

impl UpdatePolicy {
    pub fn checks_for_updates(&self) -> bool {
        !matches!(self, UpdatePolicy::Off)
    }
    pub fn title(&self) -> &'static str {
        match self {
            UpdatePolicy::Off => "Never check",
            UpdatePolicy::Notify => "Tell me when an update is available",
            UpdatePolicy::Automatic => "Install updates automatically",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl LogLevel {
    pub fn as_filter(&self) -> &'static str {
        match self {
            LogLevel::Error => "error",
            LogLevel::Warn => "warn",
            LogLevel::Info => "info",
            LogLevel::Debug => "debug",
            LogLevel::Trace => "trace",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationSettings {
    pub enabled: bool,
    pub on_failure: bool,
    pub on_success: bool,
    /// Warn when a job has not completed successfully for this many days.
    pub stale_after_days: u32,
    pub on_service_error: bool,
    /// Suppress repeats of the same failure within this window.
    pub dedupe_minutes: u32,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        NotificationSettings {
            enabled: true,
            on_failure: true,
            on_success: false,
            stale_after_days: 3,
            on_service_error: true,
            dedupe_minutes: 60,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BandwidthSettings {
    /// Upload ceiling in kilobytes per second. `None` = unlimited.
    pub upload_kbps: Option<u32>,
    pub download_kbps: Option<u32>,
    /// Optional lower ceiling applied inside a daily window (e.g. work hours).
    pub schedule: Option<BandwidthWindow>,
}

impl BandwidthSettings {
    pub fn is_unlimited(&self) -> bool {
        self.upload_kbps.is_none() && self.download_kbps.is_none() && self.schedule.is_none()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BandwidthWindow {
    /// Minutes past local midnight.
    pub start_minute: u32,
    pub end_minute: u32,
    pub upload_kbps: Option<u32>,
    pub download_kbps: Option<u32>,
    /// 0 = Monday .. 6 = Sunday. Empty = every day.
    #[serde(default)]
    pub weekdays: Vec<u8>,
}

/// Global pause. Set by the tray "Pause for 1/2/4/8 hours" menu, by
/// `superbackup pause 4h`, or indefinitely.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PauseState {
    pub paused: bool,
    /// `None` while `paused` means "paused until explicitly resumed".
    pub until: Option<DateTime<Utc>>,
    pub reason: Option<String>,
}

impl PauseState {
    pub fn is_active(&self, now: DateTime<Utc>) -> bool {
        match (self.paused, self.until) {
            (false, _) => false,
            (true, None) => true,
            (true, Some(until)) => now < until,
        }
    }
}

// ---------------------------------------------------------------------------
// Storage providers
// ---------------------------------------------------------------------------

/// A reusable remote-storage account: endpoint, region, and credentials.
///
/// Defined once, referenced by any number of [`Destination`]s. Rotating a key
/// here rotates it for every bucket and every job that uses this provider —
/// unless a destination has pinned its own credential override.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageProvider {
    pub id: Uuid,
    /// Display name, e.g. "StorJ eu-1 (personal)".
    pub name: String,
    pub kind: ProviderKind,
    #[serde(default)]
    pub notes: String,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub last_verified_at: Option<DateTime<Utc>>,
}

impl StorageProvider {
    /// Every secret handle this provider owns, for vault garbage collection
    /// and for the "what will I delete?" confirmation in the GUI.
    pub fn secret_refs(&self) -> Vec<&SecretRef> {
        match &self.kind {
            ProviderKind::S3 { credentials, .. } => credentials.refs(),
            ProviderKind::GoogleDrive { client_secret_ref, refresh_token_ref, .. } => {
                vec![client_secret_ref, refresh_token_ref]
            }
        }
    }

    /// The S3 connection settings, when this is an S3 provider.
    ///
    /// Every S3 code path used to bind `let ProviderKind::S3 { .. } = &kind`
    /// irrefutably, which was sound while the enum had one variant and stopped
    /// compiling the day it had two. This is what those sites ask instead, so
    /// "this is a Google account, not a bucket host" is a case each of them
    /// answers on purpose rather than one the compiler had to point out.
    pub fn s3(&self) -> Option<S3Settings<'_>> {
        match &self.kind {
            ProviderKind::S3 {
                endpoint,
                region,
                credentials,
                tls,
                path_style,
                flavour,
                admin_url,
            } => Some(S3Settings {
                endpoint,
                region,
                credentials,
                tls: *tls,
                path_style: *path_style,
                flavour: *flavour,
                admin_url: admin_url.as_deref(),
            }),
            ProviderKind::GoogleDrive { .. } => None,
        }
    }

    /// The Google sign-in this provider holds, when it is one.
    pub fn google(&self) -> Option<GoogleAccount<'_>> {
        match &self.kind {
            ProviderKind::GoogleDrive {
                client_id,
                client_secret_ref,
                refresh_token_ref,
                account_email,
                account_name,
                signed_in_at,
                sign_in_expires_at,
            } => Some(GoogleAccount {
                client_id,
                client_secret_ref,
                refresh_token_ref,
                account_email: account_email.as_deref(),
                account_name: account_name.as_deref(),
                signed_in_at: *signed_in_at,
                sign_in_expires_at: *sign_in_expires_at,
            }),
            ProviderKind::S3 { .. } => None,
        }
    }

    /// One line saying where this provider's storage is, for lists and pickers:
    /// the endpoint for S3, the signed-in address for Google.
    pub fn location_summary(&self) -> String {
        match &self.kind {
            ProviderKind::S3 { endpoint, .. } => endpoint.clone(),
            ProviderKind::GoogleDrive { account_email, .. } => match account_email {
                Some(email) if !email.trim().is_empty() => format!("Google Drive · {email}"),
                _ => "Google Drive · not signed in".to_string(),
            },
        }
    }
}

/// A borrowed view of [`ProviderKind::S3`]. See [`StorageProvider::s3`].
#[derive(Debug, Clone, Copy)]
pub struct S3Settings<'a> {
    pub endpoint: &'a str,
    pub region: &'a str,
    pub credentials: &'a S3Credentials,
    pub tls: bool,
    pub path_style: bool,
    pub flavour: S3Flavour,
    pub admin_url: Option<&'a str>,
}

/// A borrowed view of [`ProviderKind::GoogleDrive`]. See
/// [`StorageProvider::google`].
#[derive(Debug, Clone, Copy)]
pub struct GoogleAccount<'a> {
    pub client_id: &'a str,
    pub client_secret_ref: &'a SecretRef,
    pub refresh_token_ref: &'a SecretRef,
    pub account_email: Option<&'a str>,
    pub account_name: Option<&'a str>,
    pub signed_in_at: Option<DateTime<Utc>>,
    pub sign_in_expires_at: Option<DateTime<Utc>>,
}

impl GoogleAccount<'_> {
    /// Has a sign-in been completed and stored?
    ///
    /// A provider exists from the moment its client ID is saved, which is
    /// before anybody has approved anything in a browser. The e-mail address
    /// is read back from Google at the end of a successful sign-in and at no
    /// other time, so its presence is the record that one happened.
    pub fn is_signed_in(&self) -> bool {
        self.account_email.is_some_and(|e| !e.trim().is_empty())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProviderKind {
    /// Any S3-compatible endpoint. StorJ is the tested default; AWS,
    /// Backblaze B2's S3 API, Wasabi and MinIO are all reachable here.
    S3 {
        /// Host, with or without scheme, e.g. `https://gateway.storjshare.io`.
        endpoint: String,
        region: String,
        credentials: S3Credentials,
        #[serde(default = "default_true")]
        tls: bool,
        /// Request path-style addressing (`host/bucket/key`) rather than
        /// virtual-hosted style.
        ///
        /// **Honoured by superbackup's own S3 client; still ignored by
        /// kopia.** Kopia's S3 backend is minio-go, which selects path-style
        /// automatically for endpoints that need it, and `cli/storage_s3.go`
        /// exposes no flag to override that choice — so backups are unaffected
        /// by this field and `KopiaDriver::unsupported_options()` still
        /// reports it as inert for them.
        ///
        /// [`crate::s3::S3Endpoint::uses_path_style`] does honour it, for the
        /// bucket and object listings this application makes itself. It
        /// applies the same rule minio-go does — path style for everything
        /// that is not `*.amazonaws.com`, and for any bucket name that cannot
        /// be a DNS label — so the two agree about where an object lives even
        /// though only one of them reads the flag. The interface must keep
        /// saying so rather than implying the flag changes how a backup is
        /// written.
        #[serde(default)]
        path_style: bool,
        #[serde(default)]
        flavour: S3Flavour,
        /// Where a human goes to administer this account: StorJ's console,
        /// the AWS console, a MinIO web UI.
        ///
        /// **Documentation only.** Nothing connects to it, nothing validates
        /// that it resolves, and an empty value must never block saving a
        /// provider or creating a destination. It exists because "which
        /// console do I log into to rotate this key?" is a real question at
        /// 2am and the answer is otherwise in the user's head.
        ///
        /// It belongs to the *provider* rather than to a destination because
        /// it is an account-level fact: one StorJ account with three buckets
        /// has one console. A destination reaches it through its provider,
        /// which is the whole point of the provider/destination split.
        ///
        /// Not a secret, so it lives in `config.json` beside the endpoint —
        /// but it can carry a tenant or account identifier, so it is kept out
        /// of the plain-text key-export document, which is meant to be
        /// printed. The published (remote) copy of the configuration is
        /// sealed inside the vault, so it travels there with the same
        /// protection as the endpoint itself.
        #[serde(default)]
        admin_url: Option<String>,
    },
    /// A Google account, signed in to through the user's **own** OAuth client.
    ///
    /// # Why a provider, and not fields on the destination
    ///
    /// Because it is the same kind of thing an S3 provider is: an account and
    /// the credentials for it, set up once and then pointed at by any number
    /// of destinations. Setting up a Google OAuth client is ten minutes in a
    /// cloud console; a second Drive destination — another machine's folder, a
    /// copy-to target — must cost a click, not those ten minutes again. And
    /// when Google revokes a sign-in, there is one thing to sign in to again
    /// rather than one per destination.
    ///
    /// # What is here and what is not
    ///
    /// The client ID is not a secret — it appears in the address bar of every
    /// sign-in — so it is stored in the clear, like an S3 endpoint. The client
    /// secret and the refresh token are vault handles and nothing else. Google
    /// documents a desktop client's secret as not confidential, but it is half
    /// of what turns a stolen refresh token into access, and "not
    /// confidential" is not "publish it".
    ///
    /// There is no access token here at all. One lasts an hour; superbackup
    /// asks for a fresh one when it needs one and keeps it in memory.
    ///
    /// See [`crate::google`] for the sign-in itself and for how kopia is given
    /// these credentials.
    GoogleDrive {
        /// `<project number>-<random>.apps.googleusercontent.com`.
        client_id: String,
        client_secret_ref: SecretRef,
        refresh_token_ref: SecretRef,
        /// The address Google reported for the account that approved the
        /// sign-in. Display only: nothing authenticates with it. `None` until
        /// a sign-in has completed.
        #[serde(default)]
        account_email: Option<String>,
        #[serde(default)]
        account_name: Option<String>,
        #[serde(default)]
        signed_in_at: Option<DateTime<Utc>>,
        /// When Google said this sign-in stops working, if it said so.
        ///
        /// Google's token response carries `refresh_token_expires_in` when the
        /// refresh token has a finite life. In practice that is an OAuth
        /// consent screen still in "Testing", which gives every sign-in seven
        /// days — after which backups to Drive stop, with nothing on Google's
        /// side to say so. Recording the date is what lets the interface say
        /// it a week early instead.
        ///
        /// `None` means Google set no expiry, which is the state to be in.
        #[serde(default)]
        sign_in_expires_at: Option<DateTime<Utc>>,
    },
}

impl ProviderKind {
    /// A short name for the kind, for lists that mix them.
    pub fn title(&self) -> &'static str {
        match self {
            ProviderKind::S3 { flavour, .. } => flavour.title(),
            ProviderKind::GoogleDrive { .. } => "Google Drive",
        }
    }

    pub fn is_google(&self) -> bool {
        matches!(self, ProviderKind::GoogleDrive { .. })
    }

    /// The vault handles a Google provider with this id owns.
    ///
    /// Minted by the daemon, never by a client, for the reason
    /// [`S3Credentials::for_provider`] exists: a handle names the provider
    /// that owns it, so it can only be made once the id is known.
    pub fn google_secret_refs(provider_id: &Uuid) -> (SecretRef, SecretRef) {
        (
            SecretRef(format!("google.client-secret:{provider_id}")),
            SecretRef(format!("google.refresh-token:{provider_id}")),
        )
    }
}

fn default_true() -> bool {
    true
}

/// Access-key pair, held as vault handles only.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct S3Credentials {
    pub access_key_ref: SecretRef,
    pub secret_key_ref: SecretRef,
    /// Session token, for temporary STS-style credentials.
    #[serde(default)]
    pub session_token_ref: Option<SecretRef>,
}

impl S3Credentials {
    pub fn for_provider(provider_id: &Uuid) -> Self {
        S3Credentials {
            access_key_ref: SecretRef(format!("s3.access:{provider_id}")),
            secret_key_ref: SecretRef(format!("s3.secret:{provider_id}")),
            session_token_ref: None,
        }
    }
    pub fn for_destination(destination_id: &Uuid) -> Self {
        S3Credentials {
            access_key_ref: SecretRef(format!("s3.access.dest:{destination_id}")),
            secret_key_ref: SecretRef(format!("s3.secret.dest:{destination_id}")),
            session_token_ref: None,
        }
    }
    pub fn refs(&self) -> Vec<&SecretRef> {
        let mut v = vec![&self.access_key_ref, &self.secret_key_ref];
        if let Some(t) = &self.session_token_ref {
            v.push(t);
        }
        v
    }
}

/// Known S3 dialects. Only used to pick sensible defaults and to write
/// accurate help text — the transport is identical.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum S3Flavour {
    #[default]
    Storj,
    AwsS3,
    BackblazeB2,
    Wasabi,
    MinIo,
    Cloudflare,
    Other,
}

impl S3Flavour {
    pub fn all() -> &'static [S3Flavour] {
        use S3Flavour::*;
        &[Storj, AwsS3, BackblazeB2, Wasabi, MinIo, Cloudflare, Other]
    }
    pub fn title(&self) -> &'static str {
        use S3Flavour::*;
        match self {
            Storj => "StorJ",
            AwsS3 => "Amazon S3",
            BackblazeB2 => "Backblaze B2",
            Wasabi => "Wasabi",
            MinIo => "MinIO",
            Cloudflare => "Cloudflare R2",
            Other => "Other S3-compatible",
        }
    }
    /// Endpoint and region prefilled when the user picks this flavour.
    pub fn default_endpoint(&self) -> Option<&'static str> {
        use S3Flavour::*;
        match self {
            Storj => Some("https://gateway.storjshare.io"),
            AwsS3 => Some("https://s3.amazonaws.com"),
            Wasabi => Some("https://s3.wasabisys.com"),
            _ => None,
        }
    }
    pub fn default_region(&self) -> Option<&'static str> {
        match self {
            S3Flavour::Storj => Some("eu-1"),
            S3Flavour::AwsS3 => Some("us-east-1"),
            S3Flavour::Cloudflare => Some("auto"),
            _ => None,
        }
    }
    pub fn wants_path_style(&self) -> bool {
        matches!(self, S3Flavour::MinIo)
    }
    /// The console a user of this flavour most likely administers from.
    ///
    /// A *prefill*, never a value the user is stuck with: a self-hosted MinIO
    /// or an S3-compatible provider nobody has heard of has no obvious
    /// answer, and even StorJ users on a custom deployment must be able to
    /// clear it. Only the two flavours with one unambiguous console get one.
    pub fn default_admin_url(&self) -> Option<&'static str> {
        match self {
            S3Flavour::Storj => Some("https://storj.io/login"),
            S3Flavour::AwsS3 => Some("https://console.aws.amazon.com/s3/"),
            _ => None,
        }
    }
}

/// Check an administration-panel URL without connecting to it.
///
/// Deliberately minimal. This is a bookmark, so the only things worth
/// refusing are the ones that could *do* something: a `javascript:` or `file:`
/// URL that a click would execute or open locally. Everything else — a typo, a
/// host that no longer exists, a redirect — is the user's own note to
/// themselves and is none of our business. An empty value is always valid,
/// because the field is optional and an optional field that can block a save
/// is not optional.
pub fn validate_admin_url(input: &str) -> Result<(), &'static str> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err("Enter a full web address, starting with https://.");
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err("Only http:// and https:// addresses are allowed here.");
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.trim().is_empty() {
        return Err("Enter a full web address, starting with https://.");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Destinations
// ---------------------------------------------------------------------------

/// Where backups land. A destination owns at most one Kopia repository; plain
/// mirror destinations own none.
///
/// Many jobs may share one destination, and one job may fan out to many.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Destination {
    pub id: Uuid,
    pub name: String,
    pub kind: DestinationKind,
    /// Set for repository destinations. `None` for [`DestinationKind::LocalMirror`].
    #[serde(default)]
    pub encryption: Option<EncryptionSettings>,
    /// Handle to the repository passphrase inside the vault.
    #[serde(default)]
    pub passphrase_ref: Option<SecretRef>,
    #[serde(default)]
    pub retention: RetentionPolicy,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// True when superbackup created this destination automatically (OneDrive
    /// discovery). Kept so the GUI can mark it and offer to re-detect.
    #[serde(default)]
    pub auto_discovered: bool,
    /// This destination is reachable from more than one of your machines.
    ///
    /// A label, not a mechanism: nothing behaves differently because of it.
    /// What it does is let the interface tell apart the destinations only this
    /// PC can see — a local disk, a folder on this machine — from the ones
    /// another machine could also open: a OneDrive folder that syncs
    /// everywhere, a bucket, a network share.
    ///
    /// That distinction is invisible from a path. `D:\backups` and
    /// `C:\Users\me\OneDrive\backups` look equally local, and only their owner
    /// knows which of them the laptop can also reach. It matters wherever the
    /// point of the destination is that a *second* machine gets what is
    /// written there — the shared key bundle above all, which is useless in a
    /// place only the machine that wrote it can read.
    #[serde(default)]
    pub shared: bool,
    /// Per-destination bandwidth ceiling, overriding the global setting.
    #[serde(default)]
    pub bandwidth: Option<BandwidthSettings>,
    /// When set, this destination is a **replica** of the destination with
    /// this id: its contents are produced by `kopia repository sync-to` from
    /// that repository, not by reading the job's sources a second time.
    ///
    /// # What kopia actually does, and what follows from it
    ///
    /// `repository sync-to` is *blob-level replication*. It compares the two
    /// storage locations' blob lists and copies what is missing — including
    /// the `kopia.repository` format blob, which it writes to an empty
    /// destination before anything else. If the destination already holds a
    /// repository with a different unique id, kopia refuses outright with
    /// `destination repository contains incompatible data`
    /// (`ensureRepositoriesHaveSameFormatBlob` in `cli/command_repository_sync.go`).
    ///
    /// So a replica is not "another backup of the same data": it *is* the same
    /// repository, at a second address. Three consequences, all load-bearing:
    ///
    /// 1. **The encryption key is not independent.** The replica has the
    ///    source's format blob, so it has the source's master key and opens
    ///    with the source's passphrase. A replica must therefore carry no
    ///    `encryption` and no `passphrase_ref` of its own — the validator
    ///    rejects a document where it does, because a user who believes the
    ///    offsite copy has its own key has a false belief about the only thing
    ///    that matters if the source machine is compromised.
    /// 2. **A replica is never created.** Running `repository create` against
    ///    it would mint a *different* unique id and every later sync would
    ///    fail. The engine connects rather than creates.
    /// 3. **The source must be a repository.** A
    ///    [`DestinationKind::LocalMirror`] is a plain file copy with no blobs
    ///    and no format blob, so there is nothing for kopia to replicate.
    ///
    /// Chains deeper than one hop are allowed (see [`MAX_REPLICATION_DEPTH`]):
    /// a replica is byte-identical to its source, so replicating *it* onward is
    /// the same operation again. Cycles are not, and are rejected at
    /// validation.
    #[serde(default)]
    pub replicate_from: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub last_verified_at: Option<DateTime<Utc>>,
}

impl Destination {
    /// True when this destination is filled by replication rather than by
    /// backing up the job's sources.
    pub fn is_replica(&self) -> bool {
        self.replicate_from.is_some()
    }

    pub fn secret_refs(&self) -> Vec<&SecretRef> {
        let mut v = Vec::new();
        if let Some(p) = &self.passphrase_ref {
            v.push(p);
        }
        if let DestinationKind::S3 { credential_override: Some(c), .. } = &self.kind {
            v.extend(c.refs());
        }
        v
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DestinationKind {
    /// Kopia repository on a local disk, external drive, or UNC share.
    LocalRepository { path: PathBuf },
    /// Kopia repository inside a detected OneDrive folder. Behaves like
    /// `LocalRepository` but is tracked separately so the GUI can explain the
    /// OneDrive interaction and set the right sync exclusions.
    OneDrive { path: PathBuf, account: Option<String> },
    /// Kopia repository in a bucket on a reusable [`StorageProvider`].
    S3 {
        /// The provider supplying endpoint, region and default credentials.
        provider_id: Uuid,
        bucket: String,
        /// Object-key prefix inside the bucket. Defaults to
        /// `superbackup/<machine-slug>/`, which is what keeps several PCs and
        /// several jobs apart inside one bucket.
        #[serde(default)]
        prefix: String,
        /// Credentials scoped to this bucket, when it does not use the
        /// provider-level key pair. `None` = inherit from the provider.
        #[serde(default)]
        credential_override: Option<S3Credentials>,
    },
    /// Kopia repository in a Google Drive folder, written through the Drive
    /// API as the user signed in to a [`ProviderKind::GoogleDrive`].
    ///
    /// Not to be confused with a `LocalRepository` whose path happens to be
    /// inside a Google Drive for Desktop mount (see
    /// [`crate::platform::gdrive`]): that one writes ordinary files and leaves
    /// the uploading to Google's own app. This one needs no app, and a backup
    /// is finished when kopia says it is, not when a sync client gets round to
    /// it.
    GoogleDrive {
        /// The provider holding the sign-in.
        provider_id: Uuid,
        /// Drive's id for the folder the repository lives in.
        ///
        /// An id, not a path, because that is what both Drive and kopia's
        /// `--folder-id` address by — a Drive folder can be renamed or moved
        /// without its id changing, and two folders may share one name.
        ///
        /// The folder is always one superbackup **created itself**, with the
        /// same OAuth client. The scope kopia asks for is `drive.file`, under
        /// which a client can see only what it made; a folder the user picked
        /// out of their existing Drive would be invisible to it.
        folder_id: String,
        /// Where that folder is, as a person would say it:
        /// `Superbackup/awpc34-3d27b710`. Display only, recorded when the
        /// folder was created and never used to find it again.
        #[serde(default)]
        folder_path: String,
    },
    /// Straight file mirror — no repository, no encryption, no dedup. This is
    /// the "I want a plain readable copy" mode.
    LocalMirror { path: PathBuf },
}

impl DestinationKind {
    pub fn label(&self) -> &'static str {
        match self {
            // Named for what the destination *is*, never for where it sits.
            // `S3 bucket` was the odd one out: a bucket is somewhere a
            // repository can be put — and holds one per key prefix, which is
            // how several machines share a single bucket — so naming the place
            // made an S3 destination read as a container while the others read
            // as contents.
            DestinationKind::LocalRepository { .. } => "Repository in a local folder",
            DestinationKind::OneDrive { .. } => "Repository in OneDrive",
            DestinationKind::S3 { .. } => "Repository in an S3 bucket",
            DestinationKind::GoogleDrive { .. } => "Repository in Google Drive",
            // The one destination that deliberately is not a repository.
            DestinationKind::LocalMirror { .. } => "Folder mirror (no repository)",
        }
    }
    /// Mirror destinations are plain copies; everything else is a Kopia repo.
    pub fn is_repository(&self) -> bool {
        !matches!(self, DestinationKind::LocalMirror { .. })
    }
    /// Local filesystem root, when there is one.
    pub fn local_path(&self) -> Option<&PathBuf> {
        match self {
            DestinationKind::LocalRepository { path }
            | DestinationKind::OneDrive { path, .. }
            | DestinationKind::LocalMirror { path } => Some(path),
            DestinationKind::S3 { .. } | DestinationKind::GoogleDrive { .. } => None,
        }
    }
    pub fn provider_id(&self) -> Option<&Uuid> {
        match self {
            DestinationKind::S3 { provider_id, .. }
            | DestinationKind::GoogleDrive { provider_id, .. } => Some(provider_id),
            _ => None,
        }
    }
    /// True for a destination reached over the network with stored
    /// credentials, rather than through a folder on this machine.
    pub fn is_remote(&self) -> bool {
        matches!(self, DestinationKind::S3 { .. } | DestinationKind::GoogleDrive { .. })
    }
    /// The credentials to use for this destination, given its provider.
    pub fn effective_credentials<'a>(
        &'a self,
        provider: Option<&'a StorageProvider>,
    ) -> Option<&'a S3Credentials> {
        match self {
            DestinationKind::S3 { credential_override: Some(c), .. } => Some(c),
            DestinationKind::S3 { .. } => match provider.map(|p| &p.kind) {
                Some(ProviderKind::S3 { credentials, .. }) => Some(credentials),
                // An S3 destination pointed at a Google account has no key
                // pair to inherit. The validator reports the mismatch; this
                // must simply not invent credentials for it.
                Some(ProviderKind::GoogleDrive { .. }) | None => None,
            },
            _ => None,
        }
    }
}

/// Normalise a user-typed prefix into a trailing-slashed, leading-slash-free
/// key segment. Empty input yields the empty prefix (bucket root).
pub fn normalise_prefix(input: &str) -> String {
    let trimmed = input.trim().trim_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    let cleaned: Vec<&str> =
        trimmed.split('/').filter(|seg| !seg.is_empty() && *seg != "." && *seg != "..").collect();
    if cleaned.is_empty() {
        return String::new();
    }
    format!("{}/", cleaned.join("/"))
}

/// The default prefix for a new S3 destination on this machine.
pub fn default_s3_prefix(machine_slug: &str) -> String {
    format!("superbackup/{machine_slug}/")
}

/// The folder at the top of a Drive that every superbackup folder sits in.
pub const GOOGLE_DRIVE_ROOT_FOLDER: &str = "Superbackup";

/// The default Drive folder for this machine, as the two names to create:
/// `Superbackup` and, inside it, the machine's own folder.
///
/// The same per-machine name the OneDrive and S3 destinations use
/// ([`MachineIdentity::slug`]), so one person's three destinations for one PC
/// are recognisably the same PC wherever they look.
pub fn default_google_drive_folder(machine_slug: &str) -> [String; 2] {
    [GOOGLE_DRIVE_ROOT_FOLDER.to_string(), sanitise_drive_folder_name(machine_slug)]
}

/// Make a name safe to use as one Drive folder.
///
/// Drive itself accepts almost anything, including `/`, which is exactly the
/// problem: `folder_path` is shown as `Superbackup/<name>`, and a name with a
/// slash in it would read as a folder that does not exist. Control characters
/// go for the same reason they go everywhere. An empty result falls back to
/// `this-pc` rather than creating a folder with no name.
pub fn sanitise_drive_folder_name(input: &str) -> String {
    let cleaned: String = input
        .trim()
        .chars()
        .map(|c| if c == '/' || c == '\\' || c.is_control() { '-' } else { c })
        .collect();
    let cleaned = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_string();
    if cleaned.is_empty() {
        "this-pc".to_string()
    } else {
        cleaned.chars().take(120).collect()
    }
}

// ---------------------------------------------------------------------------
// Encryption
// ---------------------------------------------------------------------------

/// Mirrors the knobs Kopia exposes at `repository create` time. Defaults match
/// Kopia's own recommended defaults, which we do not silently override.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EncryptionSettings {
    pub algorithm: EncryptionAlgorithm,
    pub hash: HashAlgorithm,
    pub splitter: Splitter,
    pub ecc: Option<EccAlgorithm>,
    /// Percentage of error-correction overhead when `ecc` is set.
    pub ecc_overhead_percent: u8,
    /// How the repository passphrase was produced.
    pub passphrase_source: PassphraseSource,
}

impl Default for EncryptionSettings {
    fn default() -> Self {
        EncryptionSettings {
            algorithm: EncryptionAlgorithm::Aes256GcmHmacSha256,
            hash: HashAlgorithm::Blake2b256,
            splitter: Splitter::Dynamic4mBuzhash,
            ecc: None,
            ecc_overhead_percent: 0,
            passphrase_source: PassphraseSource::Generated,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EncryptionAlgorithm {
    #[serde(rename = "AES256-GCM-HMAC-SHA256")]
    Aes256GcmHmacSha256,
    #[serde(rename = "CHACHA20-POLY1305-HMAC-SHA256")]
    Chacha20Poly1305HmacSha256,
}

impl EncryptionAlgorithm {
    /// The exact token kopia expects for `--encryption`.
    pub fn kopia_id(&self) -> &'static str {
        match self {
            EncryptionAlgorithm::Aes256GcmHmacSha256 => "AES256-GCM-HMAC-SHA256",
            EncryptionAlgorithm::Chacha20Poly1305HmacSha256 => "CHACHA20-POLY1305-HMAC-SHA256",
        }
    }
    pub fn all() -> &'static [EncryptionAlgorithm] {
        &[EncryptionAlgorithm::Aes256GcmHmacSha256, EncryptionAlgorithm::Chacha20Poly1305HmacSha256]
    }
    pub fn describe(&self) -> &'static str {
        match self {
            EncryptionAlgorithm::Aes256GcmHmacSha256 => {
                "Hardware-accelerated on virtually every modern x86 and ARM CPU. Recommended."
            }
            EncryptionAlgorithm::Chacha20Poly1305HmacSha256 => {
                "Faster on CPUs without AES instructions. Equally strong."
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HashAlgorithm {
    #[serde(rename = "BLAKE2B-256")]
    Blake2b256,
    #[serde(rename = "BLAKE2B-256-128")]
    Blake2b256128,
    #[serde(rename = "BLAKE2S-256")]
    Blake2s256,
    #[serde(rename = "BLAKE3-256")]
    Blake3256,
    #[serde(rename = "HMAC-SHA256")]
    HmacSha256,
    #[serde(rename = "HMAC-SHA256-128")]
    HmacSha256128,
}

impl HashAlgorithm {
    pub fn kopia_id(&self) -> &'static str {
        match self {
            HashAlgorithm::Blake2b256 => "BLAKE2B-256",
            HashAlgorithm::Blake2b256128 => "BLAKE2B-256-128",
            HashAlgorithm::Blake2s256 => "BLAKE2S-256",
            HashAlgorithm::Blake3256 => "BLAKE3-256",
            HashAlgorithm::HmacSha256 => "HMAC-SHA256",
            HashAlgorithm::HmacSha256128 => "HMAC-SHA256-128",
        }
    }
    pub fn all() -> &'static [HashAlgorithm] {
        &[
            HashAlgorithm::Blake2b256,
            HashAlgorithm::Blake2b256128,
            HashAlgorithm::Blake3256,
            HashAlgorithm::Blake2s256,
            HashAlgorithm::HmacSha256,
            HashAlgorithm::HmacSha256128,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Splitter {
    #[serde(rename = "DYNAMIC-4M-BUZHASH")]
    Dynamic4mBuzhash,
    #[serde(rename = "DYNAMIC-8M-BUZHASH")]
    Dynamic8mBuzhash,
    #[serde(rename = "DYNAMIC-2M-BUZHASH")]
    Dynamic2mBuzhash,
    #[serde(rename = "FIXED-4M")]
    Fixed4m,
}

impl Splitter {
    pub fn kopia_id(&self) -> &'static str {
        match self {
            Splitter::Dynamic4mBuzhash => "DYNAMIC-4M-BUZHASH",
            Splitter::Dynamic8mBuzhash => "DYNAMIC-8M-BUZHASH",
            Splitter::Dynamic2mBuzhash => "DYNAMIC-2M-BUZHASH",
            Splitter::Fixed4m => "FIXED-4M",
        }
    }
    pub fn all() -> &'static [Splitter] {
        &[
            Splitter::Dynamic4mBuzhash,
            Splitter::Dynamic8mBuzhash,
            Splitter::Dynamic2mBuzhash,
            Splitter::Fixed4m,
        ]
    }
    /// Millions of tiny files (node_modules, .next/cache) dedup better with a
    /// smaller average block. The GUI surfaces this as a one-click preset.
    pub fn recommended_for_many_small_files() -> Splitter {
        Splitter::Dynamic2mBuzhash
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EccAlgorithm {
    #[serde(rename = "REED-SOLOMON-CRC32")]
    ReedSolomonCrc32,
}

impl EccAlgorithm {
    pub fn kopia_id(&self) -> &'static str {
        "REED-SOLOMON-CRC32"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PassphraseSource {
    /// 256 bits from the OS CSPRNG, stored only in the vault. The user is
    /// forced through a "write this down" screen before the repo is created.
    Generated,
    /// Typed by the user. Strength-checked before acceptance.
    UserSupplied,
    /// Deterministically derived from the master key + destination id, so the
    /// vault alone can reconstruct it. Convenient, still never leaves the vault.
    DerivedFromMaster,
}

// ---------------------------------------------------------------------------
// Retention
// ---------------------------------------------------------------------------

/// Maps 1:1 onto `kopia policy set --keep-*`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RetentionPolicy {
    pub keep_latest: u32,
    pub keep_hourly: u32,
    pub keep_daily: u32,
    pub keep_weekly: u32,
    pub keep_monthly: u32,
    pub keep_annual: u32,
    /// Run `kopia maintenance run` after this many successful snapshots.
    pub maintenance_every_n_runs: u32,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        RetentionPolicy {
            keep_latest: 10,
            keep_hourly: 24,
            keep_daily: 14,
            keep_weekly: 8,
            keep_monthly: 12,
            keep_annual: 3,
            maintenance_every_n_runs: 20,
        }
    }
}

// ---------------------------------------------------------------------------
// Projects and jobs
// ---------------------------------------------------------------------------

/// A grouping of jobs, purely organisational — "Development", "Documents".
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub colour: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// What a job puts into its destinations.
///
/// Almost every job backs up files the user named, and that is [`Files`]. Two
/// do not, and both exist because of the same observation: the things you need
/// *first* after losing a machine are not files.
///
/// - The vault holds every repository password. Without it, a perfect backup
///   of every file is a directory of blobs nobody can open. Backing it up with
///   an ordinary job does not work, because an ordinary job needs a
///   destination whose password is in the vault.
/// - SSH keys get you back into the forges, the servers and the deploy
///   targets. They are small, they cannot be regenerated, and re-keying every
///   host by hand is the part of losing a laptop that actually costs a week.
///
/// Both are prepared into a staging folder at run time rather than read from
/// the source list, which is why [`Job::sources`] is empty for them.
///
/// [`Files`]: JobContent::Files
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobContent {
    /// The folders in [`Job::sources`]. What almost every job is.
    #[default]
    Files,
    /// The keys marked "back up" on the Credentials page, sealed into one
    /// encrypted bundle before they leave this process.
    ///
    /// Never the key files themselves. A destination can be a plain folder
    /// mirror, and a plain folder mirror of `~/.ssh` is a private key written
    /// somewhere in the clear.
    Keys,
    /// The vault file, which is already sealed under the master passphrase,
    /// plus a written restore procedure.
    Vault,
    /// Docker containers, with their configuration and, as chosen, their
    /// images and named volumes. What exactly is in [`Job::containers`].
    ///
    /// Staged like the two above, and unlike them in one way that matters:
    /// **making the payload interrupts things.** Containers are stopped or
    /// paused while their volumes are copied, and started again before
    /// anything is uploaded. See `docs/design/CONTAINERS.md`.
    Containers,
    /// One WSL distribution, exported whole. What exactly is in
    /// [`Job::wsl`]. Windows only; an export force-stops the distribution.
    Wsl,
}

impl JobContent {
    /// The name shown in lists.
    pub fn label(self) -> &'static str {
        match self {
            Self::Files => "Files",
            Self::Keys => "SSH keys",
            Self::Vault => "Vault",
            Self::Containers => "Containers",
            Self::Wsl => "WSL distribution",
        }
    }

    /// The same, for the middle of a sentence: "a containers backup", "a WSL
    /// distribution backup". Not the label lower-cased, which would write
    /// "wsl".
    pub fn noun(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Keys => "SSH keys",
            Self::Vault => "vault",
            Self::Containers => "containers",
            Self::Wsl => "WSL distribution",
        }
    }

    /// True when preparing this job's payload stops or pauses something of
    /// the user's.
    ///
    /// The runner asks, for two things: a `before` hook runs ahead of the
    /// staging rather than after it (a hook that puts a service into
    /// maintenance mode is no use once the service has been stopped and
    /// started again), and a rehearsal is refused, because there is no way
    /// to rehearse a stop.
    pub fn interrupts_services(self) -> bool {
        matches!(self, Self::Containers | Self::Wsl)
    }

    /// True when the staged payload must only ever go into an encrypted
    /// repository.
    ///
    /// A keys or vault payload is sealed before it is staged, so a plain
    /// folder mirror of it gives nothing away. A container's inspect document
    /// holds its environment variables — where its passwords are — and a
    /// distribution's export holds every file in it; both are staged as they
    /// are, and encryption is the repository's.
    pub fn needs_encrypted_destination(self) -> bool {
        matches!(self, Self::Containers | Self::Wsl)
    }

    /// True when the run builds its own payload instead of reading
    /// [`Job::sources`].
    ///
    /// Everything that treats `sources` as "what this job protects" has to ask
    /// this first, or a keys job reads as a job that backs up nothing.
    pub fn is_prepared(self) -> bool {
        !matches!(self, Self::Files)
    }

    /// One sentence saying what the job will contain, for the interface.
    pub fn summary(self) -> &'static str {
        match self {
            Self::Files => "The folders listed as sources.",
            Self::Keys => {
                "The keys ticked for backup on the Credentials page, sealed into one encrypted \
                 bundle. Opening it needs your master passphrase."
            }
            Self::Vault => {
                "Superbackup's vault, which holds every repository password and stored token. \
                 It is already encrypted; the backup carries the file as-is, plus the steps to \
                 put it back."
            }
            Self::Containers => {
                "The chosen containers: how each is made, and, as chosen, its image and its \
                 named volumes. Folders on this computer that a container uses are not \
                 included; back those up with a folder job."
            }
            Self::Wsl => {
                "One WSL distribution, exported whole: everything installed in it and every \
                 user's files."
            }
        }
    }
}

pub use crate::containers::plan::{
    Consistency, ContainerOverride, Grouping, ImageMode, Selector, VolumeMode,
};

/// Which Docker engine a containers job is about.
///
/// The address, not the context name: a context is an entry in one account's
/// Docker configuration, it can be re-pointed, and the daemon may run as an
/// account that has no such file. The name and label are kept for showing.
///
/// The address is **matched, never dialled**. A run looks for the engine the
/// way `containers.engines` does and uses the one whose address this is; an
/// address nothing on this machine was found at is "the engine is not here",
/// and the run is skipped. A job cannot make the daemon open a pipe or port
/// of the job's choosing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EngineRef {
    /// As `containers.engines` reports it.
    pub endpoint: String,
    /// The Docker context it was found through, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// What the engine was called when the job was made.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

impl EngineRef {
    /// How to name this engine to a person.
    pub fn display(&self) -> &str {
        if !self.label.is_empty() {
            &self.label
        } else if let Some(context) = self.context.as_deref().filter(|c| !c.is_empty()) {
            context
        } else {
            &self.endpoint
        }
    }
}

/// What a [`JobContent::Containers`] job backs up, and how.
///
/// Containers are chosen by **name**, compose project or compose service,
/// never by id: an id changes every time a container is recreated. A selector
/// that matches nothing when the job runs is a warning on that run, and a run
/// whose whole selection is gone fails rather than making an empty snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerSource {
    pub engine: EngineRef,
    pub select: Vec<Selector>,
    /// What to keep of each image.
    #[serde(default)]
    pub images: ImageMode,
    /// Which named volumes to copy. [`VolumeMode::None`] is "without their
    /// volumes": how each container is made, and nothing it stored.
    #[serde(default)]
    pub volumes: VolumeMode,
    /// Volumes to copy that no selected container mounts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_volumes: Vec<String>,
    /// What happens to a container while its volumes are copied.
    #[serde(default)]
    pub consistency: Consistency,
    /// Stop recognised database images whatever `consistency` says.
    #[serde(default = "default_true")]
    pub always_stop_databases: bool,
    /// Which containers are interrupted together.
    #[serde(default)]
    pub grouping: Grouping,
    /// Seconds a container gets to stop before its engine kills it, unless
    /// the container declares its own.
    #[serde(default = "default_stop_timeout")]
    pub stop_timeout_secs: u32,
    #[serde(default = "default_true")]
    pub include_compose_files: bool,
    /// Different choices for single containers, keyed by compose identity
    /// (`project/service/1`) or name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: BTreeMap<String, ContainerOverride>,
}

fn default_stop_timeout() -> u32 {
    DEFAULT_STOP_TIMEOUT_SECS
}

impl ContainerSource {
    /// A source with the given defaults and nothing selected yet.
    pub fn with_defaults(engine: EngineRef, defaults: &ContainerSettings) -> ContainerSource {
        ContainerSource {
            engine,
            select: Vec::new(),
            images: defaults.images,
            volumes: VolumeMode::All,
            extra_volumes: Vec::new(),
            consistency: defaults.consistency,
            always_stop_databases: defaults.always_stop_databases,
            grouping: Grouping::default(),
            stop_timeout_secs: defaults.stop_timeout_secs,
            include_compose_files: true,
            overrides: BTreeMap::new(),
        }
    }

    /// A job's settings as the planner takes them.
    pub fn options(&self) -> crate::containers::plan::BackupOptions {
        crate::containers::plan::BackupOptions {
            select: self.select.clone(),
            extra_volumes: self.extra_volumes.clone(),
            images: self.images,
            volumes: self.volumes.clone(),
            consistency: self.consistency,
            always_stop_databases: self.always_stop_databases,
            grouping: self.grouping,
            stop_timeout_secs: self.stop_timeout_secs,
            include_compose_files: self.include_compose_files,
            overrides: self.overrides.clone(),
            ..crate::containers::plan::BackupOptions::default()
        }
    }

    /// One line saying what is selected, for a list.
    pub fn subject(&self) -> String {
        let mut parts: Vec<String> = self
            .select
            .iter()
            .map(|selector| match selector {
                Selector::All => "every container".to_string(),
                Selector::Container(name) => name.clone(),
                Selector::ComposeProject(project) => format!("project {project}"),
                Selector::ComposeService { project, service } => format!("{project}/{service}"),
            })
            .collect();
        parts.extend(self.extra_volumes.iter().map(|v| format!("volume {v}")));
        if parts.is_empty() {
            "nothing".to_string()
        } else {
            parts.join(", ")
        }
    }
}

/// What a scheduled whole-distribution backup does when the distribution is
/// running.
///
/// `wsl --export` **force-stops the distribution**: every terminal, server
/// and editor session in it ends. So a run that starts at two in the morning
/// has to decide what to do about one that is in use, and that decision is
/// the job's. A run a person started by hand has made it already and exports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhenRunning {
    /// Wait for it to stop, up to [`WslSource::wait_minutes`], then skip the
    /// run.
    #[default]
    WaitThenSkip,
    /// Skip the run at once.
    Skip,
    /// Export it, closing everything running in it.
    ExportAnyway,
}

/// How a distribution is captured. One way so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WslMode {
    /// `wsl --export` to an uncompressed tar: the whole distribution, in the
    /// form `wsl --import` takes back. Stops the distribution.
    #[default]
    FullExport,
}

/// What a [`JobContent::Wsl`] job backs up, and how.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WslSource {
    /// The distribution's name, as `wsl --list` gives it.
    pub distro: String,
    #[serde(default)]
    pub mode: WslMode,
    #[serde(default)]
    pub when_running: WhenRunning,
    #[serde(default = "default_wsl_wait")]
    pub wait_minutes: u32,
    /// Start the distribution again after the export, if it was running
    /// before. That boots it; whatever was running inside is not brought
    /// back.
    #[serde(default = "default_true")]
    pub start_again: bool,
}

fn default_wsl_wait() -> u32 {
    DEFAULT_WSL_WAIT_MINUTES
}

impl WslSource {
    pub fn with_defaults(distro: impl Into<String>, defaults: &ContainerSettings) -> WslSource {
        WslSource {
            distro: distro.into(),
            mode: WslMode::default(),
            when_running: defaults.wsl_when_running,
            wait_minutes: defaults.wsl_wait_minutes,
            start_again: defaults.wsl_start_again,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub project_id: Option<Uuid>,
    #[serde(default)]
    pub description: String,
    /// What this job backs up. Almost always the folders in `sources`; see
    /// [`JobContent`] for the two that are not.
    #[serde(default)]
    pub content: JobContent,
    /// The folders this job protects. Empty for a job whose
    /// [`content`](Job::content) is prepared at run time instead.
    pub sources: Vec<Source>,
    /// Which containers, and how. Present exactly when `content` is
    /// [`JobContent::Containers`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub containers: Option<ContainerSource>,
    /// Which distribution, and how. Present exactly when `content` is
    /// [`JobContent::Wsl`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wsl: Option<WslSource>,
    /// One job fans out to every destination listed here — typically a fast
    /// local repo, a OneDrive repo, and an offsite S3 bucket.
    pub destination_ids: Vec<Uuid>,
    #[serde(default)]
    pub schedule: Schedule,
    #[serde(default)]
    pub exclusions: ExclusionSet,
    /// Run the job again, later, when a run did not get everything.
    #[serde(default)]
    pub retry: RetrySettings,
    /// Per-job override of the global bandwidth ceiling.
    #[serde(default)]
    pub bandwidth: Option<BandwidthSettings>,
    /// Per-job override of the destination retention policy.
    #[serde(default)]
    pub retention: Option<RetentionPolicy>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Abort a run that exceeds this many minutes. `None` = no limit.
    #[serde(default)]
    pub timeout_minutes: Option<u32>,
    #[serde(default)]
    pub hooks: JobHooks,
    /// Keep going to the remaining destinations when one fails, instead of
    /// failing the whole job at the first broken destination.
    #[serde(default = "default_true")]
    pub continue_on_destination_error: bool,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub path: PathBuf,
    /// Follow symlinks out of the source tree. Off by default — following them
    /// is how a "back up my project" job accidentally swallows the whole disk.
    #[serde(default)]
    pub follow_symlinks: bool,
    /// Stay on one filesystem while walking.
    #[serde(default)]
    pub one_filesystem: bool,
}

impl Source {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Source { path: path.into(), follow_symlinks: false, one_filesystem: false }
    }
}

/// Coming back for the files a run could not read.
///
/// Distinct from the retry policy inside a run, which re-sends one request
/// seconds after it failed. This one is about the run as a whole and about a
/// miss that seconds do not fix: a file another program holds open is still
/// held open five seconds later, and is very often free half an hour later,
/// once the build finished or the editor was closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RetrySettings {
    /// Try again after a run that left files unread or a destination failed.
    pub enabled: bool,
    /// Minutes to wait. Floored at one by the scheduler: a zero-minute retry
    /// is a job that starts again the instant it finishes.
    pub after_minutes: u32,
    /// Extra attempts before waiting for the ordinary schedule instead.
    ///
    /// `0` means "keep trying until the next scheduled run", which is its own
    /// bound. A limit matters because some files are never readable — a lock
    /// file that lives as long as its application, a pagefile, a socket — and
    /// "retry until the files are backed up" would otherwise mean a full scan
    /// of the source tree every half hour for ever.
    pub max_attempts: u32,
}

impl Default for RetrySettings {
    fn default() -> Self {
        // Half an hour, four times: about two hours of patience, which covers
        // a build finishing or an editor being closed over lunch, and stops
        // well short of scanning a fifteen-gigabyte tree all night for a lock
        // file that will still be there in the morning.
        RetrySettings { enabled: true, after_minutes: 30, max_attempts: 4 }
    }
}

/// Ignore rules. `presets` expand into concrete globs at run time so that the
/// stored config stays readable and the preset list can grow between releases.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ExclusionSet {
    pub presets: Vec<ExclusionPreset>,
    /// Raw `.gitignore`-style patterns handed to `kopia policy set --add-ignore`.
    pub patterns: Vec<String>,
    /// Honour `.gitignore` files found inside the source tree.
    pub use_gitignore: bool,
    /// Skip files larger than this many megabytes.
    pub max_file_size_mb: Option<u64>,
    /// Skip directories tagged with `CACHEDIR.TAG`.
    pub respect_cachedir_tag: bool,
    /// Leave out a file that cannot be read, instead of failing the backup.
    ///
    /// On by default, and the default is the whole point. A development folder
    /// being backed up is a folder somebody is *working in*: an editor holds
    /// its lock file open, a build writes to a temporary file, a game engine
    /// keeps `Temp/UnityLockfile` open with sharing denied. kopia treats a file
    /// it cannot open as fatal, so three such files out of a hundred and ten
    /// thousand produced "Found 3 fatal error(s) while snapshotting" and no
    /// snapshot at all — fifteen gigabytes read, nothing kept, and the same
    /// outcome on every retry for as long as the editor stayed open.
    ///
    /// A snapshot of 110,049 files is worth incomparably more than no snapshot,
    /// so the unreadable ones are left out and counted, and the run says how
    /// many and which. Turn it off for a source where a file that cannot be
    /// read means the backup is not trustworthy — a database directory, say.
    pub skip_unreadable_files: bool,
}

impl Default for ExclusionSet {
    fn default() -> Self {
        ExclusionSet {
            presets: Vec::new(),
            patterns: Vec::new(),
            use_gitignore: false,
            max_file_size_mb: None,
            respect_cachedir_tag: false,
            skip_unreadable_files: true,
        }
    }
}

impl ExclusionSet {
    /// The preset that makes a dev-folder job survivable, applied by the
    /// "Development folder" template in the new-job wizard.
    pub fn developer_defaults() -> Self {
        use ExclusionPreset::*;
        ExclusionSet {
            presets: vec![
                NodeModules,
                NextCache,
                RustTarget,
                PythonCaches,
                DotnetBuild,
                JavaBuild,
                GoBuild,
                IdeMetadata,
                OsJunk,
                LogsAndTemp,
            ],
            respect_cachedir_tag: true,
            ..ExclusionSet::default()
        }
    }

    /// Fully expanded pattern list, presets first then user patterns.
    pub fn effective_patterns(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for p in &self.presets {
            out.extend(p.patterns().iter().map(|s| s.to_string()));
        }
        out.extend(self.patterns.iter().cloned());
        out.sort();
        out.dedup();
        out
    }
}

/// Curated ignore bundles. These exist because the whole reason this tool
/// exists is that OneDrive drowns in `node_modules` and `.next/cache`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExclusionPreset {
    NodeModules,
    NextCache,
    RustTarget,
    PythonCaches,
    DotnetBuild,
    JavaBuild,
    GoBuild,
    IdeMetadata,
    OsJunk,
    VirtualMachineImages,
    LogsAndTemp,
    GitObjects,
}

impl ExclusionPreset {
    pub fn all() -> &'static [ExclusionPreset] {
        use ExclusionPreset::*;
        &[
            NodeModules,
            NextCache,
            RustTarget,
            PythonCaches,
            DotnetBuild,
            JavaBuild,
            GoBuild,
            IdeMetadata,
            OsJunk,
            VirtualMachineImages,
            LogsAndTemp,
            GitObjects,
        ]
    }

    pub fn title(&self) -> &'static str {
        use ExclusionPreset::*;
        match self {
            NodeModules => "node_modules",
            NextCache => "Next.js / bundler caches",
            RustTarget => "Rust target directories",
            PythonCaches => "Python caches and venvs",
            DotnetBuild => ".NET build output",
            JavaBuild => "Java / Gradle / Maven output",
            GoBuild => "Go build cache",
            IdeMetadata => "Editor scratch files",
            OsJunk => "Recycle Bin and thumbnail files",
            VirtualMachineImages => "Virtual machine images",
            LogsAndTemp => "Logs and temporary files",
            GitObjects => "Git packfiles",
        }
    }

    /// Expanded `.gitignore`-syntax patterns.
    pub fn patterns(&self) -> &'static [&'static str] {
        use ExclusionPreset::*;
        match self {
            NodeModules => &["/**/node_modules/", "/**/.pnpm-store/", "/**/.yarn/cache/"],
            NextCache => &[
                "/**/.next/cache/",
                "/**/.turbo/",
                "/**/.parcel-cache/",
                "/**/.vite/",
                "/**/.nuxt/",
                "/**/.svelte-kit/",
                "/**/.astro/",
                "/**/.angular/cache/",
                "/**/.webpack/",
            ],
            RustTarget => &["/**/target/debug/", "/**/target/release/", "/**/target/tmp/"],
            PythonCaches => &[
                "/**/__pycache__/",
                "/**/*.pyc",
                "/**/.pytest_cache/",
                "/**/.mypy_cache/",
                "/**/.ruff_cache/",
                "/**/.tox/",
                "/**/.venv/",
                "/**/venv/",
            ],
            DotnetBuild => &["/**/bin/Debug/", "/**/bin/Release/", "/**/obj/"],
            JavaBuild => &["/**/.gradle/", "/**/build/tmp/", "/**/.m2/repository/"],
            GoBuild => &["/**/.cache/go-build/", "/**/pkg/mod/cache/"],
            IdeMetadata => &["/**/.idea/shelf/", "/**/.vs/", "/**/*.iml"],
            OsJunk => &[
                "/**/.DS_Store",
                "/**/Thumbs.db",
                "/**/desktop.ini",
                "/**/$RECYCLE.BIN/",
                "/**/System Volume Information/",
            ],
            VirtualMachineImages => {
                &["/**/*.vmdk", "/**/*.vdi", "/**/*.vhdx", "/**/*.qcow2", "/**/*.iso"]
            }
            LogsAndTemp => &["/**/*.log", "/**/tmp/", "/**/temp/", "/**/*.tmp"],
            GitObjects => &["/**/.git/objects/pack/", "/**/.git/lfs/"],
        }
    }

    /// What this actually matches, in plain words.
    ///
    /// The patterns are shown too, but a glob list is not an answer to "what
    /// will this delete from my backup" for most people. A preset called
    /// "OS junk files" told the user nothing at all, and the honest response to
    /// not knowing what a checkbox does is to leave it alone — which is how a
    /// backup ends up carrying millions of cache files.
    pub fn matches_description(&self) -> &'static str {
        use ExclusionPreset::*;
        match self {
            NodeModules => "Installed npm packages, and the pnpm and Yarn download caches.",
            NextCache => {
                "Build caches written by Next.js, Turbo, Vite, Nuxt, SvelteKit, Astro, Angular, Parcel and webpack. Not your source, and not your build output."
            }
            RustTarget => "Compiled Rust artefacts under target/debug, target/release and target/tmp.",
            PythonCaches => {
                "Compiled .pyc files, __pycache__, pytest/mypy/ruff caches, and virtualenv directories named .venv or venv."
            }
            DotnetBuild => "Compiled output under bin/Debug, bin/Release and obj.",
            JavaBuild => "The Gradle cache, Gradle build temporaries, and your local Maven repository.",
            GoBuild => "The Go build cache and the downloaded module cache.",
            IdeMetadata => {
                "JetBrains shelved changes, Visual Studio's .vs folder, and .iml project files. Your editor settings and .vscode are NOT excluded."
            }
            OsJunk => {
                "macOS .DS_Store, Windows Thumbs.db and desktop.ini, the Recycle Bin, and System Volume Information."
            }
            VirtualMachineImages => "Disk images: .vmdk, .vdi, .vhdx, .qcow2 and .iso files, wherever they are.",
            LogsAndTemp => "Files ending .log or .tmp, and folders named tmp or temp.",
            GitObjects => {
                "Packed git objects under .git/objects/pack and Git LFS storage. Your working files and git history metadata are still backed up."
            }
        }
    }

    /// One line explaining the trade-off, shown in the GUI next to the toggle.
    pub fn rationale(&self) -> &'static str {
        use ExclusionPreset::*;
        match self {
            NodeModules => "Reinstallable from your lockfile. Usually the single largest win.",
            NextCache => "Regenerated on the next build. Pure churn otherwise.",
            RustTarget => "Rebuildable. Keeps repository maintenance fast.",
            PythonCaches => "Byte-code and virtualenvs are reproducible from requirements.",
            DotnetBuild => "Rebuildable from source.",
            JavaBuild => "Rebuildable; the local Maven cache mirrors Central.",
            GoBuild => "Module cache is re-downloadable.",
            IdeMetadata => "Machine-local editor state. Excludes shelf and scratch only.",
            OsJunk => "Filesystem noise that changes constantly and restores nothing.",
            VirtualMachineImages => "Huge block-level churn. Back these up deliberately instead.",
            LogsAndTemp => "Append-only churn with no restore value.",
            GitObjects => "Packfiles are recoverable from your remote — if you have one.",
        }
    }

    /// `true` when excluding this could genuinely lose work, so the GUI shows
    /// a caution marker rather than recommending it by default.
    pub fn is_risky(&self) -> bool {
        matches!(self, ExclusionPreset::GitObjects | ExclusionPreset::VirtualMachineImages)
    }
}

/// Commands run around a job.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct JobHooks {
    pub before: Option<String>,
    pub after_success: Option<String>,
    pub after_failure: Option<String>,
    pub abort_on_before_failure: bool,
}

// ---------------------------------------------------------------------------
// Scheduling
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Schedule {
    /// Only ever runs when a human or the CLI asks.
    Manual,
    /// Every N minutes, measured from the daemon's start time.
    Interval { minutes: u32 },
    /// At fixed times of day, local time.
    Daily { times: Vec<TimeOfDay> },
    /// At fixed times on selected weekdays. 0 = Monday.
    Weekly { weekdays: Vec<u8>, times: Vec<TimeOfDay> },
    /// Five-field cron, evaluated in local time.
    Cron { expression: String },
    /// Debounced filesystem watching — run once the tree goes quiet.
    OnChange { debounce_seconds: u32, min_interval_minutes: u32 },
}

impl Default for Schedule {
    fn default() -> Self {
        Schedule::Daily { times: vec![TimeOfDay { hour: 2, minute: 0 }] }
    }
}

impl Schedule {
    pub fn is_automatic(&self) -> bool {
        !matches!(self, Schedule::Manual)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TimeOfDay {
    pub hour: u8,
    pub minute: u8,
}

impl TimeOfDay {
    pub fn minutes_from_midnight(&self) -> u32 {
        self.hour as u32 * 60 + self.minute as u32
    }
}

impl std::fmt::Display for TimeOfDay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:02}:{:02}", self.hour, self.minute)
    }
}

// ---------------------------------------------------------------------------
// Remote (GitHub) configuration source
// ---------------------------------------------------------------------------

/// Pulls `config.sbvault` from a Git repository so several machines can share
/// one definition. The file in the repo is always the sealed vault: the plain
/// `config.json` is never pushed, and the vault is opened only in memory after
/// the user supplies the master passphrase.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteConfigSource {
    pub url: String,
    #[serde(default = "default_branch")]
    pub branch: String,
    /// Path to the sealed vault inside the repository.
    #[serde(default = "default_vault_path")]
    pub path: String,
    #[serde(default)]
    pub auth: RemoteAuth,
    #[serde(default)]
    pub auto_pull: bool,
    #[serde(default = "default_pull_interval")]
    pub pull_interval_minutes: u32,
    /// Never push automatically. Publishing config is always an explicit act.
    #[serde(default)]
    pub allow_push: bool,
    #[serde(default)]
    pub last_pull_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_known_commit: Option<String>,
    /// Pinned signing-key fingerprints; when non-empty, a pulled vault whose
    /// embedded signature does not verify against one of these is rejected.
    #[serde(default)]
    pub trusted_signers: Vec<String>,
}

fn default_branch() -> String {
    "main".into()
}
fn default_vault_path() -> String {
    "config.sbvault".into()
}
fn default_pull_interval() -> u32 {
    60
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RemoteAuth {
    /// Public repository, or credentials already available to the system git.
    #[default]
    None,
    /// Personal access token held in the vault.
    Token { token_ref: SecretRef },
    /// SSH key path; the key itself stays where the user put it.
    Ssh { key_path: PathBuf },
}

// ---------------------------------------------------------------------------
// On-destination layout
// ---------------------------------------------------------------------------

/// Reserved directory / key-prefix segment used inside every destination root.
pub const MANIFEST_DIR: &str = "_superbackup";

/// The layout written under every destination root. It is deliberately
/// self-describing, so that someone browsing a shared drive or an S3 bucket
/// can tell whose backup is whose without this application:
///
/// ```text
/// <destination-root>/
///   _superbackup/
///     machines/<machine-uuid>.json    <- label, host, OS, first/last seen
///     README.txt                      <- human-readable explanation
///   <machine-slug>/
///     repository/                     <- the kopia repository
///     mirror/<job-slug>/              <- plain folder mirrors
/// ```
pub fn machine_folder(slug: &str) -> String {
    slug.to_string()
}

/// Sanitise an arbitrary label into something safe on NTFS, ext4, APFS and as
/// an S3 key segment.
pub fn slugify(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_dash = false;
    for ch in input.chars() {
        // Everything that is not a safe filename character collapses to a
        // single dash. Dropping separators instead of collapsing them would
        // turn `../../etc/passwd` into `etcpasswd`, silently gluing unrelated
        // path segments together.
        let mapped = match ch {
            'a'..='z' | '0'..='9' => Some(ch),
            'A'..='Z' => Some(ch.to_ascii_lowercase()),
            _ => Some('-'),
        };
        match mapped {
            Some('-') => {
                if !last_dash && !out.is_empty() {
                    out.push('-');
                    last_dash = true;
                }
            }
            Some(c) => {
                out.push(c);
                last_dash = false;
            }
            None => {}
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        out.push_str("machine");
    }
    out.truncate(48);
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Extra metadata written alongside a machine record; kept open-ended so that
/// future releases can add fields without breaking older readers.
pub type Extra = BTreeMap<String, serde_json::Value>;

#[cfg(test)]
mod tests {
    use super::*;

    fn job(name: &str) -> Job {
        Job {
            content: crate::model::JobContent::Files,
            containers: None,
            wsl: None,
            id: Uuid::new_v4(),
            name: name.into(),
            project_id: None,
            description: String::new(),
            sources: vec![],
            destination_ids: vec![],
            schedule: Schedule::Manual,
            exclusions: ExclusionSet::default(),
            retry: RetrySettings::default(),
            bandwidth: None,
            retention: None,
            enabled: true,
            timeout_minutes: None,
            hooks: JobHooks::default(),
            continue_on_destination_error: true,
            created_at: Utc::now(),
            tags: vec![],
        }
    }

    #[test]
    fn slugify_handles_hostile_input() {
        assert_eq!(slugify("Andreas' Work PC!"), "andreas-work-pc");
        assert_eq!(slugify("   "), "machine");
        assert_eq!(slugify("../../etc/passwd"), "etc-passwd");
        assert!(slugify(&"x".repeat(200)).len() <= 48);
    }

    #[test]
    fn prefix_normalisation_strips_traversal() {
        assert_eq!(normalise_prefix("/foo/bar/"), "foo/bar/");
        assert_eq!(normalise_prefix(""), "");
        assert_eq!(normalise_prefix("   /  "), "");
        assert_eq!(normalise_prefix("a/../../b"), "a/b/");
        assert_eq!(normalise_prefix("a//b"), "a/b/");
    }

    #[test]
    fn pause_state_expires() {
        let now = Utc::now();
        let p = PauseState {
            paused: true,
            until: Some(now - chrono::Duration::hours(1)),
            reason: None,
        };
        assert!(!p.is_active(now));
        let p = PauseState { paused: true, until: None, reason: None };
        assert!(p.is_active(now));
    }

    #[test]
    fn resolve_job_rejects_ambiguous_prefix() {
        let mut cfg = Config::default();
        cfg.jobs.push(job("dev-code"));
        cfg.jobs.push(job("dev-docs"));
        assert!(cfg.resolve_job("dev").is_none(), "ambiguous prefix must not resolve");
        assert!(cfg.resolve_job("dev-code").is_some());
        let id = cfg.jobs[0].id;
        assert!(cfg.resolve_job(&id.to_string()).is_some());
    }

    #[test]
    fn destination_inherits_provider_credentials() {
        let pid = Uuid::new_v4();
        let provider = StorageProvider {
            id: pid,
            name: "StorJ".into(),
            kind: ProviderKind::S3 {
                endpoint: "https://gateway.storjshare.io".into(),
                region: "eu-1".into(),
                credentials: S3Credentials::for_provider(&pid),
                tls: true,
                path_style: false,
                flavour: S3Flavour::Storj,
                admin_url: None,
            },
            notes: String::new(),
            created_at: Utc::now(),
            last_verified_at: None,
        };
        let inherited = DestinationKind::S3 {
            provider_id: pid,
            bucket: "backups".into(),
            prefix: "superbackup/pc-1/".into(),
            credential_override: None,
        };
        assert_eq!(
            inherited.effective_credentials(Some(&provider)).unwrap().access_key_ref,
            S3Credentials::for_provider(&pid).access_key_ref
        );

        let did = Uuid::new_v4();
        let overridden = DestinationKind::S3 {
            provider_id: pid,
            bucket: "other".into(),
            prefix: String::new(),
            credential_override: Some(S3Credentials::for_destination(&did)),
        };
        assert_eq!(
            overridden.effective_credentials(Some(&provider)).unwrap().access_key_ref,
            S3Credentials::for_destination(&did).access_key_ref
        );
    }

    #[test]
    fn exclusion_presets_expand_and_dedupe() {
        let set = ExclusionSet::developer_defaults();
        let pats = set.effective_patterns();
        assert!(pats.iter().any(|p| p.contains("node_modules")));
        assert!(pats.iter().any(|p| p.contains(".next/cache")));
        let mut sorted = pats.clone();
        sorted.dedup();
        assert_eq!(sorted.len(), pats.len(), "patterns must be deduplicated");
    }

    #[test]
    fn config_round_trips_through_json() {
        let cfg = Config::default();
        let s = serde_json::to_string_pretty(&cfg).unwrap();
        let back: Config = serde_json::from_str(&s).unwrap();
        assert_eq!(back.schema_version, CONFIG_SCHEMA_VERSION);
    }
}
