//! The command-line surface.
//!
//! Two audiences use this, and they want opposite things:
//!
//! - **A person** at a terminal wants short commands, tolerant argument
//!   parsing (a job by name or by prefix, not a UUID), and readable output.
//! - **An automation agent** wants a stable contract: predictable JSON on
//!   stdout, machine-readable error codes rather than English prose, and
//!   meaningful exit codes.
//!
//! Both are served by the same definitions. `--json` is accepted on every
//! command rather than existing on some and not others, because a caller that
//! has to remember which subcommands support it will get it wrong.
//!
//! The CLI is a **thin client**. It never opens a repository or touches the
//! vault; it asks the running instance over IPC. Only one process is ever
//! allowed to drive a Kopia repository, and two would risk corrupting it.

use std::path::PathBuf;

use clap::{ArgAction, Args, Parser, Subcommand, ValueEnum};

/// Exit codes. Stable across releases: a script may branch on them.
///
/// Anything above 2 says something specific about *why*, so a caller can
/// distinguish "your backup failed" from "I could not reach the daemon"
/// without parsing text.
pub mod exit {
    /// The command did what was asked.
    pub const OK: i32 = 0;
    /// The command ran and the answer was "no" — a job failed, a check did
    /// not pass, `doctor` found a problem.
    pub const FAILED: i32 = 1;
    /// Bad usage: unknown job, malformed argument, contradictory flags.
    pub const USAGE: i32 = 2;
    /// No superbackup instance is listening.
    pub const DAEMON_UNREACHABLE: i32 = 3;
    /// The vault is locked and this command needs it open.
    pub const LOCKED: i32 = 4;
    /// The user (or a signal) cancelled the operation.
    pub const CANCELLED: i32 = 5;
}

#[derive(Debug, Parser)]
#[command(
    name = "superbackup",
    version,
    about = "Back up your folders locally, to OneDrive, and offsite.",
    long_about = "superbackup manages Kopia repositories and folder mirrors for \
                  developer machines.\n\n\
                  With no arguments it starts the tray icon and scheduler. With a \
                  subcommand it talks to the already-running instance.\n\n\
                  Every command accepts --json. Run `superbackup schema --json` for \
                  a machine-readable description of this entire surface.",
    propagate_version = true,
    disable_help_subcommand = true
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,

    #[command(flatten)]
    pub global: GlobalArgs,
}

#[derive(Debug, Args, Clone)]
pub struct GlobalArgs {
    /// Emit JSON on stdout instead of formatted text.
    ///
    /// The envelope is stable: `{"ok":true,"data":…}` or
    /// `{"ok":false,"error":{"code":…,"message":…,"hint":…}}`.
    #[arg(long, global = true)]
    pub json: bool,

    /// Suppress progress and informational output. Errors still print.
    #[arg(long, short = 'q', global = true, conflicts_with = "verbose")]
    pub quiet: bool,

    /// Increase log verbosity. Repeat for more (-vv, -vvv).
    #[arg(long, short = 'v', global = true, action = ArgAction::Count)]
    pub verbose: u8,

    /// Never prompt. Commands that would ask for confirmation fail instead.
    ///
    /// Set this in scripts and agents: without it, a destructive command
    /// waiting on a prompt looks exactly like a hang.
    #[arg(long, global = true)]
    pub no_input: bool,

    /// Use this configuration root instead of the default location.
    #[arg(long, global = true, env = "SUPERBACKUP_HOME", value_name = "DIR")]
    pub home: Option<PathBuf>,

    /// Talk to the machine-wide service instance rather than the user one.
    #[arg(long, global = true)]
    pub service: bool,

    /// Seconds to wait for the daemon before giving up.
    #[arg(long, global = true, default_value = "30", value_name = "SECS")]
    pub timeout: u64,

    /// Start without opening a window: the tray only.
    ///
    /// Written into every autostart entry by
    /// [`platform::autostart`](superbackup_core::platform::autostart) — and
    /// accepted by nothing, until now. `clap` rejected the unknown flag and
    /// exited 2, so a user who ticked "start superbackup when I sign in" got a
    /// process that died at every login, silently on Linux and macOS and with
    /// a console flash on Windows.
    #[arg(long, global = true)]
    pub minimised: bool,

    /// Colour output. Defaults to auto-detecting a terminal.
    #[arg(long, global = true, value_enum, default_value = "auto")]
    pub color: ColorChoice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ColorChoice {
    Auto,
    Always,
    Never,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    // -- Everyday ---------------------------------------------------------
    /// Show overall health, running jobs, and what runs next.
    #[command(visible_alias = "st")]
    Status(StatusArgs),

    /// Run a job now.
    Run(RunArgs),

    /// Stop a running job.
    Stop(StopArgs),

    /// Pause all scheduled backups for a while.
    Pause(PauseArgs),

    /// Resume scheduled backups after a pause.
    Resume,

    /// Stream events as they happen, one JSON object per line.
    Watch(WatchArgs),

    // -- Objects ----------------------------------------------------------
    /// Create, inspect and edit backup jobs.
    #[command(subcommand)]
    Job(JobCommand),

    /// Manage where backups are written.
    #[command(subcommand, visible_alias = "dest")]
    Destination(DestinationCommand),

    /// Manage reusable storage accounts (endpoint, region, credentials).
    #[command(subcommand)]
    Provider(ProviderCommand),

    /// Group jobs together.
    #[command(subcommand)]
    Project(ProjectCommand),

    /// See which backed-up folders are git repositories, and whether their
    /// work exists anywhere but this disk.
    #[command(subcommand)]
    Git(GitCommand),

    /// The SSH keys and tokens this machine signs in with.
    #[command(subcommand)]
    Cred(CredCommand),

    // -- Containers and WSL -------------------------------------------------
    /// Docker containers on this machine: what is there, starting or
    /// stopping one, and putting a backup of them back.
    ///
    /// Everything here but `start`, `stop`, `restart` and `restore` only
    /// reads, and those three act on one container, named by its id.
    /// `restore` adds to an engine beside what is there; it removes
    /// something only when run with `--replace` or `--replace-volumes`, and
    /// says what before it does.
    #[command(subcommand, visible_alias = "container")]
    Containers(ContainersCommand),

    /// WSL distributions on this machine, and importing a backup of one.
    ///
    /// Backing one up is a job: `superbackup job add --name NAME --wsl
    /// DISTRO`, and `wsl plan` says what running it would do. Nothing here
    /// changes a distribution but `restore`, which imports a backup under a
    /// new name and unregisters one only when run with `--replace`.
    #[command(subcommand)]
    Wsl(WslCommand),

    // -- Data -------------------------------------------------------------
    /// List snapshots taken by a job.
    Snapshots(SnapshotsArgs),

    /// Restore files from a snapshot.
    Restore(RestoreArgs),

    /// Browse the contents of a snapshot without restoring.
    Browse(BrowseArgs),

    // -- Vault ------------------------------------------------------------
    /// Unlock the vault so scheduled backups can run.
    Unlock(UnlockArgs),

    /// Lock the vault. Scheduled backups will not run until it is unlocked.
    Lock,

    /// Change the master passphrase.
    ChangePassphrase,

    /// Put a backed-up vault back. The other half of the vault backup job.
    #[command(subcommand)]
    Vault(VaultCommand),

    // -- Setup ------------------------------------------------------------
    /// Set up superbackup on this machine.
    Init(InitArgs),

    /// Install, remove, or inspect the background service.
    #[command(subcommand)]
    Service(ServiceCommand),

    /// Control whether superbackup starts when you log in.
    #[command(subcommand)]
    Autostart(AutostartCommand),

    /// Read and write settings.
    #[command(subcommand)]
    Config(ConfigCommand),

    /// Pull or publish shared configuration from a Git repository.
    #[command(subcommand)]
    Remote(RemoteCommand),

    // -- Meta -------------------------------------------------------------
    /// Check that everything is set up correctly and report what is not.
    Doctor(DoctorArgs),

    /// Open the graphical interface.
    Gui(GuiArgs),

    /// Run the scheduler in the foreground without a tray icon.
    Daemon(DaemonArgs),

    /// Print a machine-readable description of every command.
    ///
    /// Generated from the same definitions the parser uses, so it cannot
    /// drift from what the program actually accepts. This is the intended
    /// entry point for an automation agent discovering the surface.
    Schema,

    /// Print version and build information.
    Version,

    /// Print the passphrase in `SUPERBACKUP_ASKPASS` and exit.
    ///
    /// Not for people. `ssh-keygen` and `ssh-add` will run an *askpass helper*
    /// named by `SSH_ASKPASS` and read one line from its output, and this
    /// makes superbackup that helper — so a key passphrase reaches ssh-keygen
    /// through the child's environment rather than through an argument list
    /// that every process on the machine can read.
    #[command(hide = true)]
    Askpass,

    // -- terminal dock ------------------------------------------------------
    /// Host one administrator terminal for the window that asked for it.
    ///
    /// Not for people. The terminal dock asks Windows to start this behind
    /// the elevation prompt. It takes the name of the channel that window is
    /// listening on and the id of a shell from a fixed list, which it looks
    /// up for itself — there is deliberately no way to hand it a command
    /// line. See `cli::pty_host`.
    #[cfg(windows)]
    #[command(hide = true, name = "pty-host")]
    PtyHost(PtyHostArgs),
}

/// See [`Command::PtyHost`].
#[cfg(windows)]
#[derive(Debug, Args)]
pub struct PtyHostArgs {
    /// The channel the window is listening on. A name, not a secret.
    #[arg(long, value_name = "CHANNEL")]
    pub handover: String,

    /// Which shell to run: one of a fixed set of ids.
    #[arg(long, value_name = "ID")]
    pub profile: String,
}

// ---------------------------------------------------------------------------
// Everyday
// ---------------------------------------------------------------------------

#[derive(Debug, Args)]
pub struct StatusArgs {
    /// Limit to one job.
    #[arg(value_name = "JOB")]
    pub job: Option<String>,

    /// Include the recent activity log.
    #[arg(long)]
    pub events: bool,

    /// How many recent events to include.
    #[arg(long, default_value = "20", value_name = "N")]
    pub events_limit: usize,

    /// Repeat every N seconds until interrupted.
    #[arg(long, value_name = "SECS")]
    pub watch: Option<u64>,
}

#[derive(Debug, Args)]
pub struct RunArgs {
    /// Job to run: a name, an id, or an unambiguous name prefix.
    #[arg(value_name = "JOB", required_unless_present = "all")]
    pub job: Option<String>,

    /// Run every enabled job.
    #[arg(long, conflicts_with = "job")]
    pub all: bool,

    /// Only write to these destinations, by name or id. Repeatable.
    #[arg(long = "destination", short = 'd', value_name = "DEST")]
    pub destinations: Vec<String>,

    /// Report what would be backed up without writing anything.
    #[arg(long)]
    pub dry_run: bool,

    /// Wait for the run to finish and exit non-zero if it failed.
    ///
    /// Without this the command queues the run and returns immediately, which
    /// is rarely what a script wants.
    #[arg(long, short = 'w')]
    pub wait: bool,

    /// Run even if the schedule would normally be skipped — paused, on
    /// battery, or on a metered connection.
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
pub struct StopArgs {
    /// Job or run id to stop.
    #[arg(value_name = "JOB", required_unless_present = "all")]
    pub job: Option<String>,

    /// Stop every running job.
    #[arg(long, conflicts_with = "job")]
    pub all: bool,
}

#[derive(Debug, Args)]
pub struct PauseArgs {
    /// How long to pause: `30m`, `4h`, `2h30m`.
    #[arg(value_name = "DURATION", required_unless_present = "until_resumed")]
    pub duration: Option<String>,

    /// Pause indefinitely, until `superbackup resume`.
    #[arg(long, conflicts_with = "duration")]
    pub until_resumed: bool,

    /// A note shown in the interface explaining why.
    #[arg(long, value_name = "TEXT")]
    pub reason: Option<String>,
}

#[derive(Debug, Args)]
pub struct WatchArgs {
    /// Only events for this job.
    #[arg(value_name = "JOB")]
    pub job: Option<String>,

    /// Event kinds to include, e.g. `job.failed`. Repeatable. Default: all.
    #[arg(long = "kind", value_name = "KIND")]
    pub kinds: Vec<String>,

    /// Include live progress updates as well as discrete events.
    #[arg(long)]
    pub progress: bool,

    /// Exit after this many events.
    #[arg(long, value_name = "N")]
    pub limit: Option<usize>,
}

// ---------------------------------------------------------------------------
// Jobs
// ---------------------------------------------------------------------------

#[derive(Debug, Subcommand)]
pub enum JobCommand {
    /// List jobs and their last result.
    #[command(visible_alias = "ls")]
    List(JobListArgs),

    /// Show one job in full.
    Show {
        #[arg(value_name = "JOB")]
        job: String,
    },

    /// Create a job.
    Add(JobAddArgs),

    /// Change an existing job.
    Edit(JobEditArgs),

    /// Delete a job. Backups already taken are not touched.
    Remove(JobRemoveArgs),

    /// Allow a job to run on its schedule.
    Enable {
        #[arg(value_name = "JOB")]
        job: String,
    },

    /// Stop a job running on its schedule. Does not delete anything.
    Disable {
        #[arg(value_name = "JOB")]
        job: String,
    },

    /// Show what a job would include and exclude, without backing up.
    Preview(JobPreviewArgs),
}

#[derive(Debug, Args)]
pub struct JobListArgs {
    /// Only jobs in this project.
    #[arg(long, value_name = "PROJECT")]
    pub project: Option<String>,

    /// Only jobs whose last run failed.
    #[arg(long)]
    pub failed: bool,

    /// Only enabled jobs.
    #[arg(long)]
    pub enabled: bool,
}

#[derive(Debug, Args)]
pub struct JobAddArgs {
    /// Name for the job. Used to refer to it everywhere else.
    #[arg(long, short = 'n', value_name = "NAME")]
    pub name: String,

    /// Folder to back up. Repeatable.
    ///
    /// Required unless the job backs up containers (`--compose-project`,
    /// `--compose-service`, `--container`, `--all-containers`) or a WSL
    /// distribution (`--wsl`) instead.
    #[arg(
        long = "source",
        short = 's',
        value_name = "PATH",
        required_unless_present_any = [
            "compose_projects", "compose_services", "containers", "all_containers", "wsl"
        ]
    )]
    pub sources: Vec<PathBuf>,

    #[command(flatten)]
    pub select: ContainerSelectArgs,

    #[command(flatten)]
    pub how: ContainerHowArgs,

    /// Back up this WSL distribution, whole, instead of folders. Its name as
    /// `wsl list` prints it.
    ///
    /// Exporting a distribution stops it and everything running in it.
    /// `superbackup wsl plan JOB` says what a run would do before one is made.
    #[arg(
        long,
        value_name = "DISTRO",
        help_heading = "A WSL distribution instead of folders",
        conflicts_with_all = [
            "sources", "compose_projects", "compose_services", "containers", "all_containers"
        ]
    )]
    pub wsl: Option<String>,

    #[command(flatten)]
    pub wsl_how: WslHowArgs,

    /// Where to write, by destination name or id. Repeatable.
    ///
    /// Omit to be prompted, or to attach destinations later with `job edit`.
    #[arg(long = "destination", short = 'd', value_name = "DEST")]
    pub destinations: Vec<String>,

    /// A starting point for exclusions and schedule. Folders only.
    #[arg(long, value_enum, default_value = "developer")]
    pub template: JobTemplate,

    /// When to run: `manual`, `hourly`, `daily@02:00`, `weekly@mon,thu@09:00`,
    /// `every 30m`, `on-change`, or a five-field cron expression.
    #[arg(long, value_name = "SPEC")]
    pub schedule: Option<String>,

    /// Extra ignore pattern, gitignore syntax. Repeatable.
    #[arg(long = "exclude", short = 'x', value_name = "PATTERN")]
    pub excludes: Vec<String>,

    /// Group this job under a project.
    #[arg(long, value_name = "PROJECT")]
    pub project: Option<String>,

    /// Free-text description.
    #[arg(long, value_name = "TEXT")]
    pub description: Option<String>,

    /// Create it disabled.
    #[arg(long)]
    pub disabled: bool,
}

/// Which containers a job backs up. Any of these makes it a containers job.
///
/// Containers are chosen by name, Compose project or Compose service and
/// never by id: an id changes every time a container is recreated.
#[derive(Debug, Args, Clone, Default)]
#[command(next_help_heading = "Containers instead of folders")]
pub struct ContainerSelectArgs {
    /// Back up every container of this Compose project, including services
    /// added to it later. Repeatable.
    #[arg(long = "compose-project", value_name = "PROJECT", conflicts_with = "sources")]
    pub compose_projects: Vec<String>,

    /// Back up one Compose service, as PROJECT/SERVICE. Repeatable.
    #[arg(long = "compose-service", value_name = "PROJECT/SERVICE", conflicts_with = "sources")]
    pub compose_services: Vec<String>,

    /// Back up one container, by name. Repeatable.
    #[arg(long = "container", value_name = "NAME", conflicts_with = "sources")]
    pub containers: Vec<String>,

    /// Back up every container the engine has, including ones made later.
    #[arg(long, conflicts_with = "sources")]
    pub all_containers: bool,

    /// The Docker engine, by context name or address, as `containers
    /// engines` lists them. Default: the one the `docker` command would use.
    #[arg(long, value_name = "ENGINE")]
    pub engine: Option<String>,
}

/// How a containers job copies what it selected. Each one left out takes its
/// value from Settings (`superbackup config show`, the `containers.` keys).
#[derive(Debug, Args, Clone, Default)]
#[command(next_help_heading = "Containers instead of folders")]
pub struct ContainerHowArgs {
    /// Which named volumes are copied: `all` of those the chosen containers
    /// use, or `none`, which keeps how each container is made and nothing it
    /// stored.
    #[arg(long, value_enum, value_name = "WHICH")]
    pub volumes: Option<VolumesChoice>,

    /// What is kept of each image: `full` is the image itself, so a restore
    /// needs no network; `reference` is its name and digest, so a restore
    /// pulls it; `none` is nothing.
    #[arg(long, value_enum, value_name = "HOW")]
    pub images: Option<ImagesChoice>,

    /// What happens to a container while its volumes are copied: `stop` it
    /// and start it again, `pause` it, or copy it `live`. Only `stop` gives a
    /// copy that is certain to open. A recognised database is stopped
    /// whatever this says.
    #[arg(long, value_enum, value_name = "HOW")]
    pub while_copying: Option<ConsistencyChoice>,

    /// Seconds a container is given to stop before its engine kills it,
    /// unless the container declares its own.
    #[arg(long, value_name = "SECONDS")]
    pub stop_timeout: Option<u32>,
}

/// How a WSL job behaves around the export, which stops the distribution.
#[derive(Debug, Args, Clone, Default)]
#[command(next_help_heading = "A WSL distribution instead of folders")]
pub struct WslHowArgs {
    /// What a scheduled run does when it finds the distribution running:
    /// `wait` for it to stop and then skip the run, `skip` at once, or
    /// `export` it anyway, closing everything running in it. A run asked for
    /// by hand always exports.
    #[arg(long, value_enum, value_name = "WHAT")]
    pub when_running: Option<WhenRunningChoice>,

    /// How long `--when-running wait` waits.
    #[arg(long, value_name = "MINUTES")]
    pub wait_minutes: Option<u32>,

    /// Whether a distribution that was running is started again after the
    /// export. Starting it boots it; what was running inside does not come
    /// back.
    #[arg(long, value_name = "true|false", action = clap::ArgAction::Set)]
    pub start_again: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum VolumesChoice {
    All,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ImagesChoice {
    Full,
    Reference,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ConsistencyChoice {
    Stop,
    Pause,
    Live,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum WhenRunningChoice {
    Wait,
    Skip,
    Export,
}

/// Starting points offered by `job add`, matching the wizard in the interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum JobTemplate {
    /// Excludes build caches, `node_modules`, virtualenvs and IDE state. The
    /// reason this application exists.
    Developer,
    /// Excludes only OS junk. Everything else is backed up.
    Documents,
    /// No exclusions at all.
    Everything,
}

#[derive(Debug, Args)]
pub struct JobEditArgs {
    #[arg(value_name = "JOB")]
    pub job: String,

    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,

    /// Add a source folder. Repeatable.
    #[arg(long = "add-source", value_name = "PATH")]
    pub add_sources: Vec<PathBuf>,

    /// Containers job: also back up this container, by name. Repeatable.
    #[arg(long = "add-container", value_name = "NAME", help_heading = "Containers jobs")]
    pub add_containers: Vec<String>,

    /// Containers job: stop backing up this container. Repeatable.
    #[arg(long = "remove-container", value_name = "NAME", help_heading = "Containers jobs")]
    pub remove_containers: Vec<String>,

    /// Containers job: also back up this Compose project. Repeatable.
    #[arg(long = "add-compose-project", value_name = "PROJECT", help_heading = "Containers jobs")]
    pub add_compose_projects: Vec<String>,

    /// Containers job: stop backing up this Compose project. Repeatable.
    #[arg(
        long = "remove-compose-project",
        value_name = "PROJECT",
        help_heading = "Containers jobs"
    )]
    pub remove_compose_projects: Vec<String>,

    #[command(flatten)]
    pub how: ContainerHowArgs,

    #[command(flatten)]
    pub wsl_how: WslHowArgs,

    /// Remove a source folder. Repeatable.
    #[arg(long = "remove-source", value_name = "PATH")]
    pub remove_sources: Vec<PathBuf>,

    /// Add a destination. Repeatable.
    #[arg(long = "add-destination", value_name = "DEST")]
    pub add_destinations: Vec<String>,

    /// Remove a destination. Repeatable.
    #[arg(long = "remove-destination", value_name = "DEST")]
    pub remove_destinations: Vec<String>,

    #[arg(long, value_name = "SPEC")]
    pub schedule: Option<String>,

    /// Add an ignore pattern. Repeatable.
    #[arg(long = "add-exclude", value_name = "PATTERN")]
    pub add_excludes: Vec<String>,

    /// Remove an ignore pattern. Repeatable.
    #[arg(long = "remove-exclude", value_name = "PATTERN")]
    pub remove_excludes: Vec<String>,

    /// Upload ceiling in KB/s for this job. `0` means unlimited.
    #[arg(long, value_name = "KBPS")]
    pub upload_limit: Option<u32>,

    /// Abort a run that exceeds this many minutes. `0` removes the limit.
    #[arg(long, value_name = "MINUTES")]
    pub timeout_minutes: Option<u32>,
}

#[derive(Debug, Args)]
pub struct JobRemoveArgs {
    #[arg(value_name = "JOB")]
    pub job: String,

    /// Do not ask for confirmation.
    #[arg(long, short = 'y')]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct JobPreviewArgs {
    #[arg(value_name = "JOB")]
    pub job: String,

    /// Also list the paths that would be excluded, and by which rule. This
    /// answers "why is my folder not being backed up?".
    #[arg(long)]
    pub show_excluded: bool,

    /// Stop after examining this many files.
    #[arg(long, default_value = "100000", value_name = "N")]
    pub limit: usize,
}

// ---------------------------------------------------------------------------
// Destinations
// ---------------------------------------------------------------------------

#[derive(Debug, Subcommand)]
pub enum DestinationCommand {
    /// List destinations, their kind, and whether they are reachable.
    #[command(visible_alias = "ls")]
    List,

    /// Show one destination in full, including its encryption settings.
    Show {
        #[arg(value_name = "DEST")]
        destination: String,
    },

    /// Add a destination and, for repositories, create or connect to it.
    Add(DestinationAddArgs),

    /// Change a destination's name, prefix, or bandwidth ceiling.
    Edit(DestinationEditArgs),

    /// Remove a destination from the configuration.
    ///
    /// This never deletes the repository or its contents — only superbackup's
    /// record of it. Deleting the data is a deliberate act you perform on the
    /// storage itself.
    Remove(DestinationRemoveArgs),

    /// Check that the destination is reachable and the credentials work.
    Test {
        #[arg(value_name = "DEST")]
        destination: String,
    },

    /// Erase the repository stored at a destination.
    ///
    /// THIS DESTROYS EVERY BACKUP THERE, and there is no undo. Its one
    /// intended use is a destination that is to become a copy of another:
    /// `repository sync-to` refuses a location that already holds a different
    /// repository, and this is how you empty it.
    ///
    /// Rehearse it first with --dry-run, which lists what would go and deletes
    /// nothing.
    #[command(name = "clear-repository")]
    ClearRepository(DestinationClearArgs),

    /// Connect to a repository that already exists.
    Connect {
        #[arg(value_name = "DEST")]
        destination: String,
    },

    /// Report how much space the repository occupies.
    Stats {
        #[arg(value_name = "DEST")]
        destination: String,
    },

    /// Run Kopia maintenance to reclaim space from expired snapshots.
    Maintain(DestinationMaintainArgs),

    /// List the machines that have written to this destination.
    Machines {
        #[arg(value_name = "DEST")]
        destination: String,
    },
}

#[derive(Debug, Args)]
pub struct DestinationAddArgs {
    #[arg(long, short = 'n', value_name = "NAME")]
    pub name: Option<String>,

    /// A Kopia repository in a local folder, on an external drive, or on a
    /// network share.
    #[arg(long, value_name = "PATH", group = "kind")]
    pub local: Option<PathBuf>,

    /// A Kopia repository inside a detected OneDrive folder.
    ///
    /// With no value, uses the OneDrive account superbackup detects. Pass an
    /// account name when you have more than one.
    #[arg(long, value_name = "ACCOUNT", num_args = 0..=1, default_missing_value = "", group = "kind")]
    pub onedrive: Option<String>,

    /// A Kopia repository in a bucket on a configured storage provider.
    /// Requires --bucket.
    #[arg(long, value_name = "PROVIDER", group = "kind", requires = "bucket")]
    pub s3: Option<String>,

    /// Bucket name, with `--s3`.
    #[arg(long, value_name = "BUCKET")]
    pub bucket: Option<String>,

    /// A Kopia repository in the Drive of a Google account you have signed
    /// in to with `provider google-sign-in`.
    ///
    /// Superbackup makes the folder itself, `Superbackup/<machine>`, because
    /// its sign-in can only see folders it created.
    #[arg(long, value_name = "PROVIDER", group = "kind")]
    pub google_drive: Option<String>,

    /// Key prefix inside the bucket. Defaults to `superbackup/<machine>/`,
    /// which is what keeps several machines apart in one bucket.
    #[arg(long, value_name = "PREFIX")]
    pub prefix: Option<String>,

    /// A plain, unencrypted folder copy. No repository, no deduplication.
    ///
    /// Anyone who can read the folder can read your files. Use this when you
    /// want a copy you can open without any tooling.
    #[arg(long, value_name = "PATH", group = "kind")]
    pub mirror: Option<PathBuf>,

    /// Mark this destination as reachable from your other machines.
    ///
    /// A label, not a mechanism. It exists because nothing about a path says
    /// whether a second machine can open it, and that decides whether a shared
    /// key bundle lands somewhere useful.
    #[arg(long)]
    pub shared: bool,

    /// Encryption algorithm for a new repository.
    #[arg(long, value_name = "ALGO")]
    pub encryption: Option<String>,

    /// Content hash algorithm for a new repository.
    #[arg(long, value_name = "ALGO")]
    pub hash: Option<String>,

    /// Object splitter for a new repository. Smaller averages deduplicate
    /// millions of tiny files better.
    #[arg(long, value_name = "ALGO")]
    pub splitter: Option<String>,

    /// Where the repository passphrase comes from.
    #[arg(long, value_enum, default_value = "generated")]
    pub passphrase: PassphraseMode,

    /// Connect to an existing repository instead of creating one.
    #[arg(long)]
    pub connect_existing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PassphraseMode {
    /// 256 bits from the system random number generator. You are shown it
    /// once and told to write it down.
    Generated,
    /// Typed by you, and checked for strength.
    Prompt,
    /// Derived from your master passphrase and this destination's id, so any
    /// machine sharing your vault can reconstruct it.
    Derived,
}

#[derive(Debug, Args)]
pub struct DestinationEditArgs {
    #[arg(value_name = "DEST")]
    pub destination: String,

    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,

    #[arg(long, value_name = "PREFIX")]
    pub prefix: Option<String>,

    /// Upload ceiling in KB/s for this destination. `0` means unlimited.
    #[arg(long, value_name = "KBPS")]
    pub upload_limit: Option<u32>,

    #[arg(long)]
    pub enable: bool,

    #[arg(long, conflicts_with = "enable")]
    pub disable: bool,
}

#[derive(Debug, Args)]
pub struct DestinationRemoveArgs {
    #[arg(value_name = "DEST")]
    pub destination: String,

    #[arg(long, short = 'y')]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct DestinationMaintainArgs {
    #[arg(value_name = "DEST")]
    pub destination: String,

    /// Run full maintenance, which is slower but reclaims more.
    #[arg(long)]
    pub full: bool,
}

// ---------------------------------------------------------------------------
// Providers
// ---------------------------------------------------------------------------

#[derive(Debug, Subcommand)]
pub enum GitCommand {
    /// List the git repositories under the folders jobs back up.
    ///
    /// Reads only. Nothing is fetched and nothing in any repository is
    /// written.
    #[command(visible_alias = "ls")]
    List(GitListArgs),

    /// Fast-forward a repository from its remote.
    ///
    /// Never merges and never rebases: a branch that has diverged is refused,
    /// because choosing between the two is your decision.
    Pull(GitPathArgs),

    /// Stage and commit everything in a repository. Does not push.
    Commit(GitCommitArgs),

    /// Push the current branch. THIS SENDS CODE OFF THIS MACHINE.
    Push(GitPathArgs),

    /// Everything known about one repository: branches, working trees,
    /// remotes, and how each one authenticates.
    Show(GitPathArgs),

    /// Mark a repository as somebody else's code, or unmark it.
    ///
    /// For a clone you read and will never commit to. It stays backed up; it
    /// just stops being counted among the folders holding work you could lose.
    External(GitExternalArgs),

    /// Let git read a folder owned by another account.
    ///
    /// Adds it to git's `safe.directory`, which turns off a security check for
    /// that one folder. Only for folders you recognise.
    Trust(GitPathArgs),
}

#[derive(Debug, Args)]
pub struct DestinationClearArgs {
    #[arg(value_name = "DEST")]
    pub destination: String,

    /// The destination's exact name, typed back. Anything else is refused.
    ///
    /// Required even with --dry-run, so that turning a rehearsal into the real
    /// thing is one flag removed rather than one flag added.
    #[arg(long, value_name = "NAME")]
    pub confirm: String,

    /// List what would be erased and delete nothing.
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, Args)]
pub struct GitListArgs {
    /// Only look under this job's sources. Default: every job's.
    #[arg(long, value_name = "JOB")]
    pub job: Option<String>,

    /// Ask each remote where it actually is, instead of trusting the last
    /// fetch. One network call per repository.
    #[arg(long)]
    pub check_remotes: bool,

    /// Only show repositories holding work that exists nowhere else.
    #[arg(long)]
    pub at_risk: bool,

    /// How many folder levels below each source to search.
    #[arg(long, value_name = "N")]
    pub depth: Option<u32>,
}

#[derive(Debug, Args)]
pub struct GitPathArgs {
    /// The repository's root folder. Must be inside a folder a job backs up.
    #[arg(value_name = "PATH")]
    pub path: String,
}

#[derive(Debug, Args)]
pub struct GitExternalArgs {
    /// The repository root folder. Must be inside a folder a job backs up.
    #[arg(value_name = "PATH")]
    pub path: String,

    /// Treat it as your own work again.
    #[arg(long)]
    pub off: bool,
}

#[derive(Debug, Args)]
pub struct GitCommitArgs {
    /// The repository's root folder. Must be inside a folder a job backs up.
    #[arg(value_name = "PATH")]
    pub path: String,

    /// The commit message. Omit it to be shown a suggested one to edit.
    #[arg(short, long, value_name = "MESSAGE")]
    pub message: Option<String>,

    /// Leave files git has never seen out of the commit. They are included by
    /// default, because that is usually where new work is.
    #[arg(long)]
    pub tracked_only: bool,
}

#[derive(Debug, Subcommand)]
pub enum ProviderCommand {
    /// List storage accounts and how many destinations use each.
    #[command(visible_alias = "ls")]
    List,

    /// Show one provider. Credentials are never printed.
    Show {
        #[arg(value_name = "PROVIDER")]
        provider: String,
    },

    /// Add a storage account that destinations can reuse.
    Add(ProviderAddArgs),

    /// Change a provider's name, endpoint, or region.
    Edit(ProviderEditArgs),

    /// Remove a provider. Fails if destinations still use it, unless forced.
    Remove(ProviderRemoveArgs),

    /// Check the endpoint and credentials.
    Test {
        #[arg(value_name = "PROVIDER")]
        provider: String,
    },

    /// Replace the access key pair. Affects every destination that inherits
    /// these credentials.
    Rotate {
        #[arg(value_name = "PROVIDER")]
        provider: String,
    },

    /// List destinations and jobs that depend on this provider.
    UsedBy {
        #[arg(value_name = "PROVIDER")]
        provider: String,
    },

    /// Sign in to Google Drive with your own Google client, and keep the
    /// sign-in as a provider that destinations can use.
    ///
    /// Prints an address to open in a browser, waits for you to approve the
    /// request there, and stores the result in the vault. The client has to
    /// be created in Google Cloud first: docs/GOOGLE_DRIVE.md walks through
    /// it, and so does the window's "Set up Google sign-in".
    GoogleSignIn(ProviderGoogleSignInArgs),
}

#[derive(Debug, Args)]
pub struct ProviderAddArgs {
    #[arg(long, short = 'n', value_name = "NAME")]
    pub name: String,

    /// Which S3-compatible service. Prefills endpoint and region.
    #[arg(long, value_enum, default_value = "storj")]
    pub flavour: ProviderFlavour,

    /// S3 endpoint, e.g. `https://gateway.storjshare.io`.
    #[arg(long, value_name = "URL")]
    pub endpoint: Option<String>,

    /// Region, e.g. `eu-1`.
    #[arg(long, value_name = "REGION")]
    pub region: Option<String>,

    /// Access key. Omit to be prompted — passing a key on the command line
    /// puts it in your shell history and in the process list.
    #[arg(long, value_name = "KEY")]
    pub access_key: Option<String>,
    // Deliberately no `--path-style`. Kopia's S3 backend selects path-style
    // addressing automatically and exposes no flag to override it, so offering
    // the switch would mean shipping a control that does nothing. The property
    // still exists on `ProviderKind::S3` for future backends; it is simply not
    // presented as something the user can act on.
}

#[derive(Debug, Args)]
pub struct ProviderGoogleSignInArgs {
    /// Sign in again to a Google account superbackup already has, with the
    /// client it was set up with. Nothing has to be typed.
    #[arg(long, value_name = "PROVIDER", conflicts_with_all = ["client_id", "client_file"])]
    pub provider: Option<String>,

    /// The file Google's "Download JSON" button gives you for a Desktop app
    /// client. Holds the client ID and its secret, so neither is typed.
    #[arg(long, value_name = "PATH", conflicts_with = "client_id")]
    pub client_file: Option<PathBuf>,

    /// The client ID, ending in `.apps.googleusercontent.com`. The secret
    /// that goes with it is asked for and never taken from the command line,
    /// which would put it in your shell history and in the process list.
    #[arg(long, value_name = "ID")]
    pub client_id: Option<String>,

    /// What to call the account in `provider list`. Defaults to
    /// "Google Drive".
    #[arg(long, short = 'n', value_name = "NAME")]
    pub name: Option<String>,

    /// Print the address and do not try to open a browser. The address
    /// still has to be opened on this machine: Google sends its answer to
    /// the browser's own computer.
    #[arg(long)]
    pub no_browser: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ProviderFlavour {
    Storj,
    Aws,
    BackblazeB2,
    Wasabi,
    Minio,
    Cloudflare,
    Other,
}

#[derive(Debug, Args)]
pub struct ProviderEditArgs {
    #[arg(value_name = "PROVIDER")]
    pub provider: String,

    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,

    #[arg(long, value_name = "URL")]
    pub endpoint: Option<String>,

    #[arg(long, value_name = "REGION")]
    pub region: Option<String>,
}

#[derive(Debug, Args)]
pub struct ProviderRemoveArgs {
    #[arg(value_name = "PROVIDER")]
    pub provider: String,

    #[arg(long, short = 'y')]
    pub yes: bool,

    /// Remove even though destinations still reference it.
    #[arg(long)]
    pub force: bool,
}

// ---------------------------------------------------------------------------
// Projects
// ---------------------------------------------------------------------------

#[derive(Debug, Subcommand)]
pub enum ProjectCommand {
    /// List projects and how many jobs each contains.
    #[command(visible_alias = "ls")]
    List,
    /// Create a project to group jobs under.
    Add {
        #[arg(long, short = 'n', value_name = "NAME")]
        name: String,
        #[arg(long, value_name = "TEXT")]
        description: Option<String>,
    },
    /// Delete a project. Its jobs are kept and become ungrouped.
    Remove {
        #[arg(value_name = "PROJECT")]
        project: String,
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

// ---------------------------------------------------------------------------
// Snapshots and restore
// ---------------------------------------------------------------------------

#[derive(Debug, Args)]
pub struct SnapshotsArgs {
    #[arg(value_name = "JOB")]
    pub job: String,

    /// Only snapshots at this destination.
    #[arg(long, short = 'd', value_name = "DEST")]
    pub destination: Option<String>,

    #[arg(long, default_value = "20", value_name = "N")]
    pub limit: usize,

    /// Include snapshots from other machines writing to the same destination.
    #[arg(long)]
    pub all_machines: bool,
}

#[derive(Debug, Args)]
pub struct RestoreArgs {
    #[arg(value_name = "JOB")]
    pub job: String,

    /// Where to write the restored files.
    #[arg(long, value_name = "PATH", required = true)]
    pub to: PathBuf,

    /// Restore the snapshot nearest this time. Accepts `2026-08-29T14:00`,
    /// `yesterday`, or `3 days ago`. Defaults to the most recent.
    #[arg(long, value_name = "WHEN", conflicts_with = "snapshot")]
    pub at: Option<String>,

    /// Restore this exact snapshot id.
    #[arg(long, value_name = "ID")]
    pub snapshot: Option<String>,

    /// Restore only this path within the snapshot. Repeatable.
    #[arg(long = "path", short = 'p', value_name = "PATH")]
    pub paths: Vec<String>,

    #[arg(long, short = 'd', value_name = "DEST")]
    pub destination: Option<String>,

    /// What to do when a file already exists at the target.
    #[arg(long, value_enum, default_value = "skip")]
    pub on_conflict: ConflictPolicy,

    /// Report what would be restored without writing anything.
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ConflictPolicy {
    /// Leave the existing file alone.
    Skip,
    /// Replace the existing file.
    Overwrite,
    /// Write alongside it with a suffix.
    KeepBoth,
    /// Stop the restore.
    Fail,
}

#[derive(Debug, Args)]
pub struct BrowseArgs {
    #[arg(value_name = "JOB")]
    pub job: String,

    /// Directory within the snapshot. Defaults to the root.
    #[arg(value_name = "PATH", default_value = "/")]
    pub path: String,

    #[arg(long, value_name = "ID")]
    pub snapshot: Option<String>,

    #[arg(long, value_name = "WHEN")]
    pub at: Option<String>,

    #[arg(long, short = 'd', value_name = "DEST")]
    pub destination: Option<String>,

    /// Descend into subdirectories.
    #[arg(long, short = 'r')]
    pub recursive: bool,
}

// ---------------------------------------------------------------------------
// Vault
// ---------------------------------------------------------------------------

/// Where the window should open.
///
/// # Why this exists
///
/// The tray has always launched the window with `--screen activity`,
/// `--screen settings` and `--screen unlock`, and `gui` took no arguments at
/// all — so clap rejected the command line and the child exited before it drew
/// anything. From the user's side, five tray entries did nothing whatever:
/// Activity, Settings, a job's own activity, "fix kopia", and Unlock. A tray
/// that silently does nothing is worse than one with the entries removed, and
/// it went unnoticed because the one entry with no arguments — Open
/// superbackup — worked perfectly.
///
/// An unknown screen name is *not* an error here. This is a message from one
/// half of this program to the other, and the failure mode of being strict
/// about it is the one that just cost us: no window at all. An unrecognised
/// name opens the dashboard.
#[derive(Debug, Args, Default)]
pub struct GuiArgs {
    /// Open on this screen: `dashboard`, `jobs`, `destinations`, `providers`,
    /// `git`, `credentials`, `restore`, `activity`, `settings`, or `unlock`.
    #[arg(long, value_name = "SCREEN")]
    pub screen: Option<String>,

    /// Show this job, with `--screen activity` or `--screen jobs`.
    #[arg(long, value_name = "ID")]
    pub job: Option<String>,
}

// ---------------------------------------------------------------------------
// Containers and WSL
// ---------------------------------------------------------------------------

/// Which engine a `containers` command talks to.
#[derive(Debug, Args, Clone, Default)]
pub struct EngineArg {
    /// The Docker engine to ask, by context name or address, as `containers
    /// engines` lists them. Default: the one the `docker` command would use.
    #[arg(long, value_name = "ENGINE")]
    pub engine: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum ContainersCommand {
    /// List the Docker engines found on this machine and whether each
    /// answers.
    Engines,

    /// List containers, running or not.
    #[command(visible_alias = "ls")]
    List(ContainersListArgs),

    /// List Compose projects, worked out from the containers' labels.
    Projects(EngineArg),

    /// Show one container.
    ///
    /// Environment variables are shown by name and labels by key. Their
    /// values are never read out of the engine.
    Inspect(ContainerIdArgs),

    /// List volumes.
    Volumes(EngineArg),

    /// List images.
    Images(EngineArg),

    /// List networks.
    Networks(EngineArg),

    /// Show how much disk volumes and images use.
    ///
    /// Measuring walks every volume and can take a while on a large engine,
    /// so it runs in the background: the first call starts it and says so.
    Sizes(ContainersSizesArgs),

    /// Start one container.
    Start(ContainerIdArgs),

    /// Stop one container.
    ///
    /// The container is asked to stop and given time to: as long as
    /// `--grace` says, else as long as the container itself asks for, else
    /// ten seconds. After that the engine kills it.
    Stop(ContainerStopArgs),

    /// Restart one container.
    Restart(ContainerStopArgs),

    /// Print the end of one container's log.
    ///
    /// A bounded tail, not a live view: there is no `--follow`. Anything in
    /// it that looks like a credential is masked before it is printed.
    Logs(ContainerLogsArgs),

    /// Print the command that opens a shell inside one running container.
    ///
    /// Prints it; does not run it. One argument per line, to be run as it
    /// stands with no shell in between; `--json` gives the same list as
    /// `argv`.
    Terminal(ContainerIdArgs),

    /// Say what backing up a containers job would do, and do none of it.
    ///
    /// Which containers would be stopped or paused and in what order, which
    /// volumes and images would be copied, how much local disk that needs,
    /// and for roughly how long things would be down. Reads the engine;
    /// changes nothing. This is the rehearsal for a containers job: `run
    /// --dry-run` is refused for one, because preparing it is the part that
    /// stops things.
    ///
    /// Make the job with `superbackup job add --name NAME --compose-project
    /// PROJECT -d DEST`, run it with `superbackup run NAME`.
    Plan(BackupPlanArgs),

    /// Say what restoring a containers backup would do, and do none of it.
    ///
    /// What would be created and under which names, what is already there
    /// and used as it is, what would be removed if you asked for that, and
    /// everything that stands in the way with the options that get past it.
    /// Reads the backup's description from the repository and reads the
    /// engine; changes nothing on either.
    ///
    /// Takes the same options as `containers restore`, so the plan is for
    /// exactly the restore you would run.
    RestorePlan(ContainersRestoreArgs),

    /// Put a containers backup back onto an engine.
    ///
    /// By default beside what is there: nothing that exists is stopped,
    /// removed or written over, and a name that is taken gets `-restored`
    /// added. Containers are created stopped unless `--start` is given.
    ///
    /// `--replace` removes the containers and volumes of the same names
    /// first, and `--volumes-only --replace-volumes` the volumes. Either
    /// prints what it removes before it does, and there is no question to
    /// answer: the option is the consent. Run `containers restore-plan` with
    /// the same options first to see it without doing it.
    ///
    /// Values of environment variables and labels go from the backup to the
    /// engine and are never printed. `--extract` is the exception by its
    /// nature: it writes the backup's own files, values and all, into a
    /// folder you name.
    Restore(ContainersRestoreArgs),
}

/// Which backup of a containers or WSL job.
#[derive(Debug, Args, Clone)]
pub struct WhichBackupArgs {
    /// The job, by name, unique prefix or id.
    #[arg(value_name = "JOB")]
    pub job: String,

    /// This snapshot instead of the job's newest finished one: its id, or
    /// the start of it, as `superbackup snapshots JOB` prints it.
    #[arg(long, value_name = "ID")]
    pub snapshot: Option<String>,

    /// The destination to read the backup from. Default: the first of the
    /// job's destinations that keeps snapshots.
    #[arg(long, short = 'd', value_name = "DEST")]
    pub destination: Option<String>,
}

#[derive(Debug, Args, Clone)]
pub struct ContainersRestoreArgs {
    #[command(flatten)]
    pub backup: WhichBackupArgs,

    /// The Docker engine to restore onto, by context name or address, as
    /// `containers engines` lists them. Default: the engine the job backs
    /// up.
    #[arg(long, value_name = "ENGINE")]
    pub engine: Option<String>,

    /// Only this container, by the name it was backed up under, with the
    /// volumes, images and networks it needs. Repeatable. Default:
    /// everything in the backup.
    #[arg(long = "only", value_name = "NAME")]
    pub only: Vec<String>,

    /// Remove the existing containers and volumes of the same names and
    /// put the backup in their place. What they hold now is lost.
    #[arg(
        long,
        help_heading = "What to restore",
        conflicts_with_all = ["volumes_only", "image_only", "extract"]
    )]
    pub replace: bool,

    /// Restore the volumes and nothing else, under new names.
    #[arg(
        long,
        help_heading = "What to restore",
        conflicts_with_all = ["image_only", "extract"]
    )]
    pub volumes_only: bool,

    /// With `--volumes-only`: delete the existing volumes of the same names
    /// and make them again from the backup. Refused for a volume a
    /// container uses.
    #[arg(long, help_heading = "What to restore", requires = "volumes_only")]
    pub replace_volumes: bool,

    /// With `--replace` or `--replace-volumes`: do not copy each volume to
    /// a file on this computer before it is deleted. Without this a copy
    /// is kept, unencrypted, in superbackup's data folder, and superbackup
    /// never deletes it.
    #[arg(long, help_heading = "What to restore")]
    pub no_safety_copy: bool,

    /// Load the images and nothing else.
    #[arg(
        long,
        visible_alias = "images-only",
        help_heading = "What to restore",
        conflicts_with = "extract"
    )]
    pub image_only: bool,

    /// Touch no engine: write the backup's files into this folder, which
    /// must be new or empty. Volumes are unpacked as plain files and
    /// folders; links, devices, owners and modes are not kept.
    #[arg(long, value_name = "DIR", help_heading = "What to restore")]
    pub extract: Option<PathBuf>,

    /// Start the containers that were running when they were backed up.
    /// Without this everything is created stopped.
    #[arg(long, conflicts_with_all = ["volumes_only", "image_only", "extract"])]
    pub start: bool,

    /// Publish a container's port OLD on the computer's port NEW instead,
    /// for a port something else already holds. Repeatable.
    #[arg(long = "port", value_name = "OLD:NEW")]
    pub ports: Vec<String>,

    /// Let the engine download an image the backup holds only by name.
    /// Uses the network and the engine's own registry sign-in.
    #[arg(long)]
    pub pull: bool,

    /// What is added to a name that is taken. Default: `-restored`.
    #[arg(long, value_name = "SUFFIX", allow_hyphen_values = true)]
    pub suffix: Option<String>,
}

/// The job a plan is for.
#[derive(Debug, Args)]
pub struct BackupPlanArgs {
    /// The job, by name, unique prefix or id.
    #[arg(value_name = "JOB")]
    pub job: String,
}

#[derive(Debug, Args)]
pub struct ContainersListArgs {
    #[command(flatten)]
    pub engine: EngineArg,

    /// Only containers that are running.
    #[arg(long)]
    pub running: bool,

    /// Only containers of this Compose project.
    #[arg(long, value_name = "NAME")]
    pub project: Option<String>,
}

/// One container, by id.
#[derive(Debug, Args)]
pub struct ContainerIdArgs {
    /// The container's id, as `containers list` prints it: 12 to 64 hex
    /// digits. Not a name, and never more than one.
    #[arg(value_name = "ID")]
    pub id: String,

    #[command(flatten)]
    pub engine: EngineArg,
}

#[derive(Debug, Args)]
pub struct ContainerStopArgs {
    /// The container's id, as `containers list` prints it: 12 to 64 hex
    /// digits. Not a name, and never more than one.
    #[arg(value_name = "ID")]
    pub id: String,

    #[command(flatten)]
    pub engine: EngineArg,

    /// Seconds to give it to stop before the engine kills it. At most 60.
    #[arg(long, value_name = "SECONDS")]
    pub grace: Option<u32>,
}

#[derive(Debug, Args)]
pub struct ContainerLogsArgs {
    /// The container's id, as `containers list` prints it: 12 to 64 hex
    /// digits. Not a name, and never more than one.
    #[arg(value_name = "ID")]
    pub id: String,

    #[command(flatten)]
    pub engine: EngineArg,

    /// How many lines from the end. At most 2000.
    #[arg(long, short = 'n', value_name = "LINES", default_value_t = 200)]
    pub tail: u32,

    /// Prefix each line with the time the engine recorded for it.
    #[arg(long, short = 't')]
    pub timestamps: bool,
}

#[derive(Debug, Args)]
pub struct ContainersSizesArgs {
    #[command(flatten)]
    pub engine: EngineArg,

    /// Measure again instead of showing the last measurement.
    #[arg(long)]
    pub refresh: bool,

    /// Wait for the measurement to finish instead of returning at once.
    #[arg(long)]
    pub wait: bool,
}

#[derive(Debug, Subcommand)]
pub enum WslCommand {
    /// List the WSL distributions this account can see.
    ///
    /// Runs `wsl --list --verbose` and `wsl --version`, and nothing else.
    #[command(visible_alias = "ls")]
    List,

    /// Print the command that opens a shell in one distribution.
    ///
    /// Prints it; does not run it. One argument per line; `--json` gives the
    /// same list as `argv`.
    Terminal(WslTerminalArgs),

    /// Say what backing up a WSL job would do, and do none of it.
    ///
    /// Whether the distribution is running now, what a scheduled run and a
    /// run by hand would each do about that, how much local disk the export
    /// needs, and for roughly how long it would be down. Runs `wsl --list`
    /// and nothing else.
    ///
    /// Make the job with `superbackup job add --name NAME --wsl DISTRO -d
    /// DEST`, run it with `superbackup run NAME`.
    Plan(BackupPlanArgs),

    /// Say what importing a WSL backup would do, and do none of it.
    ///
    /// The name it would be registered under, where its disk would go, how
    /// much room that needs, the user it would open as, and anything that
    /// stands in the way. Reads the backup's description from the
    /// repository and runs `wsl --list` and `wsl --version`; changes
    /// nothing.
    ///
    /// Takes the same options as `wsl restore`.
    RestorePlan(WslRestoreArgs),

    /// Import a WSL backup as a distribution.
    ///
    /// Under a new name, given with `--as`: nothing that exists is touched,
    /// and a name that is taken is refused.
    ///
    /// `--replace` unregisters the existing distribution of that name first,
    /// which deletes its disk and everything on it. It is exported to a
    /// file beforehand unless `--no-safety-copy` is given, and what is about
    /// to be unregistered is printed before it happens. There is no question
    /// to answer: the option is the consent. A distribution that belongs to
    /// Docker Desktop or another engine is never replaced.
    Restore(WslRestoreArgs),
}

#[derive(Debug, Args, Clone)]
pub struct WslRestoreArgs {
    #[command(flatten)]
    pub backup: WhichBackupArgs,

    /// Which distribution of the backup, when it holds more than one.
    #[arg(long, value_name = "NAME")]
    pub distro: Option<String>,

    /// The name to register it under. `restore` needs it unless `--replace`
    /// or `--save` is given; `restore-plan` proposes the backed-up name
    /// with `-restored` when it is left out.
    #[arg(long = "as", value_name = "NEWNAME")]
    pub name: Option<String>,

    /// The folder for its disk. Default: a folder of its own under
    /// superbackup's data folder; for `--replace`, where the old one was.
    #[arg(long, value_name = "DIR", conflicts_with = "save")]
    pub to: Option<PathBuf>,

    /// Unregister the existing distribution of that name and import the
    /// backup in its place. Without `--as`, the name it was backed up
    /// under.
    #[arg(long, conflicts_with = "save")]
    pub replace: bool,

    /// With `--replace`: do not export the existing distribution to a file
    /// first.
    #[arg(long, requires = "replace")]
    pub no_safety_copy: bool,

    /// Leave it opening as root, as every import does, instead of as the
    /// user it opened as when it was backed up.
    #[arg(long, conflicts_with = "save")]
    pub as_root: bool,

    /// Start it once after the import, to see that it boots.
    #[arg(long, conflicts_with = "save")]
    pub start: bool,

    /// Import nothing: write the export, the file `wsl --export` made, to
    /// this path, which must not exist.
    #[arg(long, value_name = "FILE", conflicts_with = "name")]
    pub save: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct WslTerminalArgs {
    /// The distribution's name, as `wsl list` prints it.
    #[arg(value_name = "NAME")]
    pub name: String,

    /// Open the shell as this user instead of the distribution's default.
    #[arg(long, value_name = "USER")]
    pub user: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum CredCommand {
    /// List the keys and tokens found on this machine.
    ///
    /// Reads public halves, names and permissions. A private key is never
    /// read, and no key material is ever printed.
    #[command(visible_alias = "ls")]
    List,

    /// Choose whether a key is backed up, shared with your other machines,
    /// or neither.
    Role(CredRoleArgs),

    /// Write the keys marked for sharing into a sealed bundle in a folder.
    ///
    /// The bundle is encrypted under your master passphrase. That is not
    /// optional: a private key written in the clear into a shared folder is a
    /// private key given to every device that folder reaches.
    Seal(CredFolderArgs),

    /// Read a sealed bundle and write its keys into this machine's key folder.
    ///
    /// This is the procedure written into every key backup as RESTORE.txt.
    Unseal(CredUnsealArgs),
}

#[derive(Debug, Args)]
pub struct CredRoleArgs {
    /// The private key's path, as `cred list` reported it.
    pub path: String,

    /// Include it in the key backup job.
    #[arg(long)]
    pub backup: bool,

    /// Include it in the bundle your other machines can open.
    #[arg(long)]
    pub sync: bool,
}

#[derive(Debug, Args)]
pub struct CredFolderArgs {
    /// The shared folder: inside OneDrive, or one a destination mirrors.
    #[arg(long, value_name = "PATH")]
    pub to: PathBuf,

    #[arg(long, value_name = "FILE")]
    pub passphrase_file: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct CredUnsealArgs {
    /// The folder holding the bundle.
    #[arg(long, value_name = "PATH")]
    pub from: PathBuf,

    /// Replace keys that already exist here.
    ///
    /// Off by default: the likeliest mistake is unsealing an old bundle over
    /// the key this machine is using now.
    #[arg(long)]
    pub overwrite: bool,

    #[arg(long, value_name = "FILE")]
    pub passphrase_file: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub enum VaultCommand {
    /// Put a vault from a backup into place on this machine.
    ///
    /// This is step 2 of the procedure written into every vault backup as
    /// RESTORE.txt. It replaces this machine's vault, so it asks for the
    /// passphrase first and keeps a copy of whatever was there before.
    Restore(VaultRestoreArgs),

    /// List the copies superbackup keeps of your vault before each change.
    Backups,
}

#[derive(Debug, Args)]
pub struct VaultRestoreArgs {
    /// The restored backup folder, or the `config.sbvault` file itself.
    #[arg(long, value_name = "PATH")]
    pub from: PathBuf,

    /// Read the passphrase from this file, or from stdin when given `-`.
    ///
    /// The passphrase is needed to prove the file opens before this machine's
    /// vault is replaced. There is deliberately no flag that takes it
    /// directly: see [`UnlockArgs`].
    #[arg(long, value_name = "FILE")]
    pub passphrase_file: Option<PathBuf>,

    /// Also put back the `config.json` beside it, if the backup has one.
    #[arg(long)]
    pub with_config: bool,

    /// Do not ask for confirmation.
    #[arg(long, short = 'y')]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct UnlockArgs {
    /// Read the passphrase from this file, or from stdin when given `-`.
    ///
    /// There is deliberately no `--passphrase` flag: a passphrase in `argv`
    /// is visible to every other process on the machine and lands in shell
    /// history.
    #[arg(long, value_name = "FILE")]
    pub passphrase_file: Option<PathBuf>,

    /// Also cache the key in the OS keychain so the service can run
    /// unattended. Read the security note before enabling this.
    #[arg(long)]
    pub remember: bool,
}

// ---------------------------------------------------------------------------
// Setup
// ---------------------------------------------------------------------------

#[derive(Debug, Args)]
pub struct InitArgs {
    /// Accept every default without prompting. Requires `--passphrase-file`.
    #[arg(long)]
    pub non_interactive: bool,

    #[arg(long, value_name = "FILE")]
    pub passphrase_file: Option<PathBuf>,

    /// Name for this machine. Defaults to the hostname.
    #[arg(long, value_name = "NAME")]
    pub machine_name: Option<String>,

    /// Do not look for OneDrive.
    #[arg(long)]
    pub skip_onedrive: bool,

    /// Do not register to start at login.
    #[arg(long)]
    pub skip_autostart: bool,
}

#[derive(Debug, Subcommand)]
pub enum ServiceCommand {
    /// Install the background service. Requires administrator privileges.
    Install(ServiceInstallArgs),
    /// Remove the background service.
    Uninstall {
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Start the installed service.
    Start,
    /// Stop the running service. Scheduled backups will not run until it is
    /// started again.
    Stop,
    /// Report whether the service is installed and running.
    Status,
    /// Service entry point. Invoked by the operating system, not by you.
    #[command(hide = true)]
    Run,
}

#[derive(Debug, Args)]
pub struct ServiceInstallArgs {
    /// Run the service as this account rather than the system account.
    ///
    /// Needed for OneDrive destinations and mapped network drives, which a
    /// system account cannot see.
    #[arg(long, value_name = "USER")]
    pub user: Option<String>,

    /// Start it immediately after installing.
    #[arg(long, default_value = "true")]
    pub start: bool,

    /// Install a per-user unit rather than a system one. Linux only.
    #[arg(long)]
    pub user_scope: bool,

    /// The handover channel `--user`'s password is waiting on.
    ///
    /// Not a password, and never one: a channel name. The window that has the
    /// password opens a pipe whose DACL admits only this account, SYSTEM and
    /// the administrators group, and passes the name here. A password on a
    /// command line is readable by every process on the machine, which is why
    /// there is no flag that takes one.
    #[arg(long, value_name = "CHANNEL", hide = true)]
    pub handover: Option<String>,

    /// The configuration root the installed service should open.
    ///
    /// Without it a service running as a user account resolves that account's
    /// per-user default, which is right for most people and wrong for anyone
    /// who runs superbackup with `--home`.
    #[arg(long, value_name = "DIR")]
    pub service_home: Option<std::path::PathBuf>,
}

#[derive(Debug, Subcommand)]
pub enum AutostartCommand {
    /// Start superbackup automatically when you log in.
    Enable,
    /// Stop starting superbackup at login. Scheduled backups will not run
    /// unless the service is installed.
    Disable,
    /// Report whether it is registered, and whether it points at this binary.
    Status,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Print the whole configuration. Secrets are never included.
    Show,
    /// Read one setting.
    Get {
        #[arg(value_name = "KEY")]
        key: String,
    },
    /// Write one setting.
    Set {
        #[arg(value_name = "KEY")]
        key: String,
        #[arg(value_name = "VALUE")]
        value: String,
    },
    /// Check the configuration for problems without changing anything.
    Validate,
    /// Write the configuration to a file. Secrets are never included.
    Export {
        #[arg(long, value_name = "FILE")]
        to: PathBuf,
    },
    /// Reload the configuration from disk.
    Reload,
}

#[derive(Debug, Subcommand)]
pub enum RemoteCommand {
    /// Point at a Git repository holding shared configuration.
    Set(RemoteSetArgs),
    /// Fetch the shared configuration and show what would change.
    Pull(RemotePullArgs),
    /// Show the difference between local and shared configuration.
    Diff,
    /// Publish local configuration. Always explicit, never automatic.
    Push(RemotePushArgs),
    /// Show which repository is configured and when it was last pulled.
    Status,
    /// Write the sealed configuration to a file, to carry to another machine.
    ///
    /// The file is encrypted under your master passphrase and contains every
    /// repository key, so it is exactly as sensitive as the vault itself — and
    /// exactly as useless to anyone without the passphrase.
    Export(RemoteExportArgs),
    /// Read a file written by `remote export` and show what it would change.
    ///
    /// Nothing is applied. Review the changes, then run `remote apply`.
    Import(RemoteImportArgs),
    /// Apply the configuration that was last pulled or imported.
    Apply,
}

#[derive(Debug, Args)]
pub struct RemoteExportArgs {
    /// Where to write it. Use `-` for stdout.
    #[arg(value_name = "FILE")]
    pub file: PathBuf,
    /// Overwrite the file if it already exists.
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
pub struct RemoteImportArgs {
    /// The file to read. Use `-` for stdin.
    #[arg(value_name = "FILE")]
    pub file: PathBuf,
    /// Accept a configuration sealed *before* the one on this machine.
    ///
    /// Off by default: applying an older one undoes everything changed since,
    /// which may include a rotated credential or a deleted destination.
    #[arg(long)]
    pub allow_rollback: bool,
}

#[derive(Debug, Args)]
pub struct RemoteSetArgs {
    #[arg(value_name = "URL")]
    pub url: String,

    #[arg(long, default_value = "main", value_name = "BRANCH")]
    pub branch: String,

    #[arg(long, default_value = "config.sbvault", value_name = "PATH")]
    pub path: String,

    /// Only accept a vault signed by one of these key fingerprints.
    /// Repeatable. Strongly recommended for any shared repository.
    #[arg(long = "trust", value_name = "FINGERPRINT")]
    pub trusted_signers: Vec<String>,
}

#[derive(Debug, Args)]
pub struct RemotePullArgs {
    /// Apply the changes. Without this, only the difference is shown.
    #[arg(long)]
    pub apply: bool,

    #[arg(long, short = 'y')]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct RemotePushArgs {
    #[arg(long, value_name = "TEXT")]
    pub message: Option<String>,

    #[arg(long, short = 'y')]
    pub yes: bool,
}

// ---------------------------------------------------------------------------
// Meta
// ---------------------------------------------------------------------------

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Fix what can be fixed safely: download a pinned kopia, repair a stale
    /// autostart entry, recreate missing directories.
    #[arg(long)]
    pub fix: bool,

    /// Also verify that every destination is reachable. Slower, and makes
    /// network requests.
    #[arg(long)]
    pub check_destinations: bool,
}

#[derive(Debug, Args)]
pub struct DaemonArgs {
    /// Start without a tray icon even on a desktop session.
    #[arg(long)]
    pub no_tray: bool,

    /// Exit rather than starting if another instance is already running.
    #[arg(long)]
    pub fail_if_running: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn definition_is_internally_consistent() {
        // Catches conflicting flags, duplicate short options, and bad
        // argument groups at test time rather than at a user's terminal.
        Cli::command().debug_assert();
    }

    #[test]
    fn json_is_accepted_on_every_subcommand() {
        // An agent should never have to remember which commands support
        // --json. Sample a few across different subcommand shapes.
        for argv in [
            vec!["superbackup", "status", "--json"],
            vec!["superbackup", "job", "list", "--json"],
            vec!["superbackup", "destination", "test", "d1", "--json"],
            vec!["superbackup", "provider", "used-by", "storj", "--json"],
            vec!["superbackup", "doctor", "--json"],
            vec!["superbackup", "schema", "--json"],
        ] {
            let cli =
                Cli::try_parse_from(&argv).unwrap_or_else(|e| panic!("{argv:?} should parse: {e}"));
            assert!(cli.global.json, "--json did not take effect for {argv:?}");
        }
    }

    #[test]
    fn no_command_takes_a_passphrase_as_an_argument() {
        // A passphrase in argv is readable by every other process on the
        // machine and is written to shell history. If this test ever fails,
        // someone has added a flag that must not exist.
        //
        // This test was previously VACUOUS and passed without checking
        // anything. `Cli::command()` returns an *unbuilt* command, where
        // `get_num_args()` is `None` for every derive-generated argument — so
        // `takes_value` was always false and the assertion body never ran. The
        // exact same `.build()` omission was found and fixed in `schema.rs`,
        // and not carried across to here. A security test that cannot fail is
        // worse than no test, because it reads as coverage.
        //
        // Assert the precondition explicitly so it can never silently regress
        // into doing nothing again.
        fn walk(cmd: &clap::Command, path: &mut Vec<String>, checked: &mut usize) {
            for arg in cmd.get_arguments() {
                let id = arg.get_id().as_str();
                let takes_value = arg.get_num_args().map(|r| r.takes_values()).unwrap_or(false);
                if !takes_value {
                    continue;
                }
                *checked += 1;
                // `--passphrase-file` names a file, not a secret.
                if id.ends_with("_file") {
                    continue;
                }
                // A closed set of choices cannot smuggle a secret:
                // `destination add --passphrase generated|prompt|derived`.
                if !arg.get_possible_values().is_empty() {
                    continue;
                }
                assert!(
                    !(id.contains("passphrase")
                        || id.contains("password")
                        || id.contains("secret")
                        || id.contains("token")),
                    "`{}` in `{}` accepts a secret on the command line",
                    id,
                    path.join(" ")
                );
            }
            for sub in cmd.get_subcommands() {
                path.push(sub.get_name().to_string());
                walk(sub, path, checked);
                path.pop();
            }
        }

        let mut cmd = Cli::command();
        cmd.build();
        let mut checked = 0usize;
        walk(&cmd, &mut vec!["superbackup".into()], &mut checked);
        assert!(
            checked > 30,
            "only {checked} value-taking arguments were examined — the command \
             was probably not built, and this test is passing vacuously again"
        );
    }

    #[test]
    fn every_command_has_help_text() {
        // The schema output is generated from these strings, so an
        // undocumented command is an undocumented API.
        fn walk(cmd: &clap::Command, path: &str) {
            for sub in cmd.get_subcommands() {
                let full = format!("{path} {}", sub.get_name());
                if !sub.is_hide_set() {
                    assert!(
                        sub.get_about().is_some(),
                        "`{full}` has no description; an agent reading the schema would be guessing"
                    );
                }
                walk(sub, &full);
            }
        }
        walk(&Cli::command(), "superbackup");
    }

    #[test]
    fn job_can_be_named_by_prefix_without_quoting_gymnastics() {
        let cli = Cli::try_parse_from(["superbackup", "run", "dev", "--wait"]).unwrap();
        match cli.command {
            Some(Command::Run(a)) => {
                assert_eq!(a.job.as_deref(), Some("dev"));
                assert!(a.wait);
            }
            other => panic!("parsed as {other:?}"),
        }
    }

    #[test]
    fn run_requires_a_job_or_all() {
        assert!(Cli::try_parse_from(["superbackup", "run"]).is_err());
        assert!(Cli::try_parse_from(["superbackup", "run", "--all"]).is_ok());
        assert!(Cli::try_parse_from(["superbackup", "run", "x", "--all"]).is_err());
    }

    #[test]
    fn destination_kinds_are_mutually_exclusive() {
        assert!(Cli::try_parse_from([
            "superbackup",
            "destination",
            "add",
            "--local",
            "/tmp/a",
            "--mirror",
            "/tmp/b"
        ])
        .is_err());
    }

    #[test]
    fn s3_destination_requires_a_bucket() {
        assert!(
            Cli::try_parse_from(["superbackup", "destination", "add", "--s3", "storj"]).is_err()
        );
        assert!(Cli::try_parse_from([
            "superbackup",
            "destination",
            "add",
            "--s3",
            "storj",
            "--bucket",
            "backups"
        ])
        .is_ok());
    }

    #[test]
    fn no_arguments_means_run_the_tray() {
        let cli = Cli::try_parse_from(["superbackup"]).unwrap();
        assert!(cli.command.is_none());
    }

    /// Every command line the tray builds, parsed.
    ///
    /// `gui` took no arguments while the tray had always launched it with
    /// `--screen`, so clap rejected the line and the child exited before
    /// drawing anything: five tray entries silently did nothing. Nothing
    /// caught it because the tray spawns a *process*, and a process that exits
    /// 2 looks exactly like a process that was never asked for much.
    ///
    /// So this asserts the contract between the two halves directly. The
    /// literal strings are duplicated from `tray::mod::handle` on purpose:
    /// sharing a constant would make them agree with each other while both
    /// disagreed with the parser, which is the failure being prevented.
    #[test]
    fn every_command_line_the_tray_builds_actually_parses() {
        let lines: [&[&str]; 6] = [
            &["gui"],
            &["gui", "--screen", "activity"],
            &["gui", "--screen", "settings"],
            &["gui", "--screen", "activity", "--job", "3f2504e0-4f89-11d3-9a0c-0305e82c3301"],
            &["gui", "--screen", "unlock"],
            // With the --home the tray always passes, which is where the
            // window finds the configuration this daemon is serving.
            &["gui", "--home", "C:\\tmp\\sb", "--screen", "settings"],
        ];
        for line in lines {
            let mut argv = vec!["superbackup"];
            argv.extend_from_slice(line);
            let cli = Cli::try_parse_from(&argv)
                .unwrap_or_else(|e| panic!("the tray sends {line:?}, which must parse: {e}"));
            assert!(matches!(cli.command, Some(Command::Gui(_))), "{line:?} must open the window");
        }
    }

    /// A screen name the parser does not know must still open a window.
    ///
    /// It is taken as a free string rather than an enum precisely so that a
    /// rename on one side degrades to the wrong screen instead of no screen.
    #[test]
    fn an_unknown_screen_name_is_not_a_parse_error() {
        let cli = Cli::try_parse_from(["superbackup", "gui", "--screen", "nonsense"])
            .expect("must not be rejected");
        match cli.command {
            Some(Command::Gui(args)) => assert_eq!(args.screen.as_deref(), Some("nonsense")),
            other => panic!("{other:?}"),
        }
    }
}
