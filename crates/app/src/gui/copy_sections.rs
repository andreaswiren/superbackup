//! The words of the grouped sidebar, the shell around it, and structured
//! Settings.
//!
//! A module of its own rather than a section of [`copy`](super::copy) so the
//! redesign's several strands do not all edit one file. The strings are from
//! `design/redesign/sections/SECTIONS_SPEC.md` and its mockups, frames S1,
//! S13, S14, S18 and S19; where a string has a value in it, it is a function,
//! as in `copy`. `design/COPY.md` §"Sections" lists them.

#![allow(dead_code)]

/// The sidebar: group headers and the rows the two new groups add.
pub mod nav {
    pub const GROUP_BACKUP: &str = "Backup";
    pub const GROUP_CONTAINERS: &str = "Containers";
    pub const GROUP_WSL: &str = "WSL";
    pub const GROUP_DEVELOPER: &str = "Developer";

    pub const CONTAINERS: &str = "Containers";
    pub const COMPOSE: &str = "Compose";
    pub const IMAGES: &str = "Images";
    pub const VOLUMES: &str = "Volumes";
    pub const NETWORKS: &str = "Networks";
    pub const SNAPSHOTS: &str = "Snapshots";
    pub const DISTRIBUTIONS: &str = "Distributions";

    /// On the CONTAINERS header while the engine is not answering.
    pub const CHIP_OFF: &str = "off";
    pub const CHIP_REFUSED: &str = "refused";
    pub const CHIP_OFF_TOOLTIP: &str = "Engine is not running";
    pub const CHIP_CONTEXT_TOOLTIP: &str = "Docker context";

    /// The collapsed sidebar's tooltip for a row with a count.
    pub fn tooltip_count(title: &str, count: u32) -> String {
        format!("{title} · {count}")
    }
    pub fn tooltip_attention(title: &str) -> String {
        format!("{title} · needs attention")
    }

    pub fn a11y_fold(group: &str) -> String {
        format!("Fold {group}")
    }
    pub fn a11y_unfold(group: &str) -> String {
        format!("Unfold {group}")
    }

    /// Destinations' two tabs.
    pub const TAB_DESTINATIONS: &str = "Destinations";
    pub const TAB_PROVIDERS: &str = "Storage providers";
}

/// The top bar's new buttons.
pub mod top {
    pub const SIDEBAR_HIDE: &str = "Hide sidebar labels (Ctrl+B)";
    pub const SIDEBAR_SHOW: &str = "Show sidebar labels (Ctrl+B)";
    pub const BACK: &str = "Back (Alt+Left)";
    pub const FORWARD: &str = "Forward (Alt+Right)";
}

/// The engine card at the foot of the sidebar, and the status bar's two
/// engine segments.
pub mod engine {
    pub const DOCKER: &str = "Docker";
    pub const WSL: &str = "WSL";
    pub const NOT_RUNNING: &str = "Engine is not running";
    pub const REFUSED: &str = "The engine refused the connection";
    pub const START_IT: &str = "Start it, then try again";
    pub const REFUSED_SHORT: &str = "Refused the connection";
    pub const NOT_ALLOWED: &str = "This account is not allowed";
    /// Between an engine being found and its first listing arriving.
    pub const READING: &str = "Reading the engine…";
    pub fn status_docker_reading(context: &str) -> String {
        format!("Docker: {context}")
    }
    pub fn tooltip_docker_reading(context: &str) -> String {
        format!("Docker: {context}")
    }
    pub const NO_ENGINE: &str = "No Docker engine was found";
    pub const NO_ENGINE_SHORT: &str = "No engine was found";
    pub const UNSEEN: &str = "Docker: the background service cannot see your engines";
    pub const UNSEEN_SHORT: &str = "Not visible to the service";
    pub const NO_WSL: &str = "WSL is not installed";
    pub const NO_WSL_SHORT: &str = "not installed";
    pub const MENU_FOLLOW: &str = "Follow the docker command's context";
    pub const MENU_SETTINGS: &str = "Engine settings…";
    pub const SWITCH: &str = "Choose a Docker context";

    pub fn running(running: u32, total: u32) -> String {
        format!("{running} of {total} containers running")
    }
    pub fn wsl_running(running: u32, total: u32) -> String {
        format!("{running} of {total} running")
    }
    pub fn start(engine: &str) -> String {
        format!("Start {engine}")
    }
    pub fn tooltip_docker(context: &str, running: u32, total: u32) -> String {
        format!("Docker: {context} — {running} of {total} running")
    }
    pub fn tooltip_docker_off(context: &str) -> String {
        format!("Docker: {context} — not running")
    }
    pub fn tooltip_wsl(running: u32, total: u32) -> String {
        format!("WSL: {running} of {total} running")
    }
    /// The status bar.
    pub fn status_docker(context: &str, running: u32) -> String {
        format!("Docker: {context} · {running} running")
    }
    pub fn status_docker_refused(context: &str) -> String {
        format!("Docker: {context} · refused the connection")
    }
    pub fn status_docker_off(context: &str) -> String {
        format!("Docker: {context} · not running")
    }
    pub fn status_wsl(running: u32) -> String {
        format!("WSL: {running} running")
    }
    pub const STATUS_RUNNING: &str = "Running";
    pub const STATUS_NOT_RUNNING: &str = "Not running";
    pub const STATUS_PERMISSION: &str = "Permission denied";
    pub fn context_running(containers: u32) -> String {
        match containers {
            1 => "Running · 1 container".to_string(),
            n => format!("Running · {n} containers"),
        }
    }
}

/// What the Containers and WSL screens say when there is nothing to list
/// (`SECTIONS_SPEC.md` §13, S18).
pub mod state {
    pub const NO_ENGINE_TITLE: &str = "No Docker engine was found";
    pub const NO_ENGINE_BODY: &str = "superbackup backs up containers from Docker Desktop, Rancher Desktop, Podman's Docker socket or Docker Engine. Install one, and its containers, volumes and images appear here.";
    pub const NO_ENGINE_FOOT: &str =
        "With the section set to Auto, it stays hidden until an engine is found.";
    pub const SECTION_SETTINGS: &str = "Section settings";
    pub const HIDE_CONTAINERS: &str = "Hide the Containers section";

    pub fn off_title(engine: &str) -> String {
        format!("{engine} is not running")
    }
    pub fn off_body(context: &str, endpoint: &str, engine: &str) -> String {
        format!(
            "The Docker context {context} is selected, but nothing answers at {endpoint}. Start {engine}, then try again."
        )
    }
    pub const OFF_SKIPPED: &str =
        "Scheduled container backups are skipped, not failed, while the engine is off";
    pub fn off_snapshots(count: u32) -> String {
        match count {
            1 => "1 snapshot can still be restored to a folder".to_string(),
            n => format!("{n} snapshots can still be restored to a folder"),
        }
    }
    pub const TRY_AGAIN: &str = "Try again";
    /// Under an engine that is off: the window keeps trying.
    pub const OFF_RETRY: &str =
        "It is tried again every 5 seconds, and the list comes back by itself.";
    pub fn denied_fix() -> &'static str {
        if cfg!(windows) {
            "Add your account to the docker-users group, then sign out and in again"
        } else {
            "Add your account to the docker group, then sign out and in again"
        }
    }
    pub const OPEN_TERMINAL: &str = "Open a terminal";

    pub const DENIED_TITLE_WINDOWS: &str = "Windows will not let superbackup talk to Docker";
    pub const DENIED_TITLE: &str = "superbackup is not allowed to talk to Docker";
    pub fn denied_body(endpoint: &str) -> String {
        let group = if cfg!(windows) { "docker-users" } else { "docker" };
        format!(
            "The engine at {endpoint} is running but refused the connection. Your account is probably not in the {group} group."
        )
    }
    pub const DENIED_FOOT: &str =
        "superbackup never asks for administrator rights to read containers.";

    pub const NO_WSL_TITLE: &str = "WSL is not installed on this PC";
    pub const NO_WSL_BODY: &str = "There are no Linux distributions to back up. WSL is a Windows feature; installing it needs administrator rights and a restart.";
    pub const HIDE_WSL: &str = "Hide the WSL section";

    /// An engine that answers, on a page whose list is drawn elsewhere.
    pub fn containers_summary(running: u32, total: u32, context: &str) -> String {
        format!("{running} of {total} containers are running on {context}.")
    }
    pub fn count_on(count: u32, what: &str, context: &str) -> String {
        format!("{count} {what} on {context}.")
    }
    pub fn wsl_summary(running: u32, total: u32, version: u32) -> String {
        format!("{running} of {total} distributions are running under WSL {version}.")
    }
    pub fn snapshots_summary(count: u32) -> String {
        match count {
            1 => "1 snapshot is kept.".to_string(),
            n => format!("{n} snapshots are kept."),
        }
    }
}

/// Settings: its groups, the categories this redesign added, the sentence
/// under each title, and the cards.
pub mod settings {
    pub const APPLIES_IMMEDIATELY: &str = "Changes apply immediately";

    pub const GROUP_APP: &str = "App";
    pub const GROUP_BACKUPS: &str = "Backups";
    pub const GROUP_INTEGRATIONS: &str = "Integrations";
    pub const GROUP_SYSTEM: &str = "System";

    pub const UPDATES: &str = "Updates";
    pub const VAULT: &str = "Vault & security";
    pub const ENGINE: &str = "Backup engine";
    pub const CONTAINERS: &str = "Containers & WSL";
    pub const TERMINAL: &str = "Terminal";
    pub const SERVICE: &str = "Machine service";
    pub const ABOUT: &str = "About";

    pub const GENERAL_LEAD: &str = "This computer's name, how superbackup starts, and when scheduled backups are allowed to run.";
    pub const APPEARANCE_LEAD: &str = "Light or dark, the theme for each, and the accent colour.";
    pub const NOTIFICATIONS_LEAD: &str =
        "What superbackup tells you about, and when a disk is too full to ignore.";
    pub const UPDATES_LEAD: &str =
        "The version that is running, and whether a newer one has been released.";
    pub const VAULT_LEAD: &str = "Every passphrase and key superbackup uses. Locking stops backups and restores; it never hides what is already on this PC.";
    pub const BANDWIDTH_LEAD: &str =
        "How much of the connection backups may use, and at which hours.";
    pub const ENGINE_LEAD: &str =
        "Which kopia does the copying, why that one, and what it said when it was last run.";
    pub const CONTAINERS_LEAD: &str = "Which Docker engine superbackup talks to, how containers and distributions are copied safely, and where large exports are staged.";
    pub const TERMINAL_LEAD: &str =
        "The terminal panel under the content: its shell, its text, and what it asks before doing.";
    pub const SERVICE_LEAD: &str =
        "A machine-wide service that backs up this computer while nobody is signed in.";
    pub const ADVANCED_LEAD: &str = "Logging, where files are kept, diagnostics, configuration kept in a git repository, and starting over.";
    pub const ABOUT_LEAD: &str = "What this is, who made it, and what it is built on.";

    // -- General ------------------------------------------------------------
    pub const CARD_MACHINE: &str = "This computer";
    pub const CARD_STARTUP: &str = "Starting up";
    pub const CARD_MANIFEST: &str = "At each destination";
    pub const CARD_SCHEDULING: &str = "Scheduling";
    pub const CARD_SCHEDULING_BODY: &str = "When a scheduled run is allowed to start.";
    pub const CARD_PAUSE: &str = "Pause backups";
    pub const CARD_UPCOMING: &str = "Upcoming runs";
    pub const CARD_QUIT: &str = "Quit superbackup";
    pub const VERSION: &str = "Version";
    /// The Upcoming runs table: what will start the run.
    pub const TRIGGER_SCHEDULE: &str = "Schedule";

    // -- Notifications ------------------------------------------------------
    pub const CARD_NOTIFY: &str = "Notifications";
    pub const NOTIF_TRY: &str = "Try it";
    pub const NOTIF_TRY_BODY: &str =
        "Sends one real notification, so you can see whether this computer shows them.";

    // -- Updates ------------------------------------------------------------
    pub const CARD_VERSION: &str = "This version";
    pub const BUILT_FOR: &str = "Built for";
    pub const CARD_UPDATE: &str = "New versions";
    pub const RELEASES: &str = "Releases";
    pub const RELEASES_BODY: &str =
        "Every released version, with what changed in each. Opens in your browser.";
    pub const RELEASES_OPEN: &str = "Open the releases page";
    pub const DAEMON_BUILD: &str = "The background service is running";

    // -- Bandwidth ----------------------------------------------------------
    pub const CARD_LIMITS: &str = "Limits";
    pub const CARD_WINDOW: &str = "Daily window";

    // -- Machine service ----------------------------------------------------
    pub const CARD_SERVICE: &str = "Machine service";
    pub const SERVICE_CONFIG: &str = "The service's own configuration";
    pub const SERVICE_NO_PLATFORM: &str = "This platform has no machine-wide service.";

    // -- Advanced -----------------------------------------------------------
    pub const CARD_LOGGING: &str = "Logging";
    pub const LOCATIONS_BODY: &str = "The background service owns these paths. superbackup doctor, on the command line, lists every one of them.";
    pub const CARD_DIAGNOSTICS: &str = "Diagnostics";
    pub const DOCTOR_BODY: &str =
        "Checks the engine, the vault, the schedule and every destination, and says what it found.";
    pub const CARD_REMOTE: &str = "Remote configuration";
    pub const REMOTE_CLI: &str =
        "Remote configuration is set up from the command line in this build.";
    pub const REMOTE_CLI_BODY: &str = "The background service does not yet publish the remote settings to this window, so it cannot show or change them.";
    pub const CARD_RESET: &str = "Reset";
    pub const RESET_SETTINGS_ACTION: &str = "Reset settings…";
    pub const RESET_ALL_ACTION: &str = "Remove everything…";

    // -- About --------------------------------------------------------------
    pub const CARD_ABOUT: &str = "superbackup";
}

/// Settings › Vault & security (S14).
pub mod vault {
    pub const UNLOCKED: &str = "The vault is unlocked";
    pub const LOCKED: &str = "The vault is locked";
    pub const LOCK_NOW: &str = "Lock now";
    pub const LOCK_KEY: &str = "Ctrl+L";
    pub const UNLOCK: &str = "Unlock…";

    pub const AUTOLOCK: &str = "Lock automatically after";
    pub const AUTOLOCK_BODY: &str =
        "Counted from the last time you used the window. 0 locks as soon as the window closes.";
    pub fn keychain(store: &str) -> String {
        format!("Store the vault key in {store}")
    }
    /// `owner` is who hands the key out afterwards: "Windows".
    pub fn keychain_body(owner: &str) -> String {
        format!(
            "Lets scheduled backups run while the vault is locked. Anything running as you can then ask {owner} for the key."
        )
    }

    pub const PASSKEYS: &str = "Passkeys";
    pub const PASSKEYS_BODY: &str = "Unlock with a security key or your fingerprint instead of typing the passphrase. The passphrase always still works.";

    pub const KEYS: &str = "Master passphrase and keys";
    pub const PASSPHRASE: &str = "Master passphrase";
    pub const PASSPHRASE_BODY: &str =
        "Changing it re-wraps the vault. No repository needs re-creating.";
    pub const CHANGE: &str = "Change…";
    pub const EXPORT: &str = "Encryption keys";
    // The mockup calls the file sealed. It is not: the export is plain
    // text, and saying otherwise here would be the one place it is believed.
    pub const EXPORT_BODY: &str = "A file that opens your backups on another computer. It is not encrypted: keep it somewhere that is not this PC, as carefully as the passphrase.";
    pub const EXPORT_ACTION: &str = "Export encryption keys…";
    pub fn passkey_added(when: &str) -> String {
        format!("Added {when}")
    }
    pub const BACKUPS: &str = "Vault backups";
    pub const BACKUPS_OPEN: &str = "Open folder";
    pub fn backups_body(count: usize, folder: &str) -> String {
        match count {
            0 => format!("None yet. They are written to {folder} whenever the vault changes."),
            1 => format!("1 copy in {folder}"),
            n => format!("{n} copies in {folder}"),
        }
    }
    pub const BACKUPS_UNKNOWN: &str = "Copies of the vault from before each change to it.";

    pub const WHILE_LOCKED: &str = "While the vault is locked";
    pub const STILL_WORKS: &str = "Still works";
    pub const NEEDS_UNLOCK: &str = "Needs unlocking";
    /// `engines`: the Containers section is on screen, so its verbs are real.
    pub fn still_works(engines: bool) -> &'static str {
        if engines {
            "Looking at jobs, containers, distributions and snapshots · starting and stopping containers · opening a terminal · editing a job"
        } else {
            "Looking at jobs and snapshots · opening a terminal · editing a job"
        }
    }
    /// The same with and without an engine: a container's environment is
    /// shown as names only, so there is no hidden value for a lock to guard.
    pub const NEEDS_UNLOCK_LIST: &str = "Running a backup · restoring · testing a destination";

    pub const RESET: &str = "Reset the vault";
    pub const RESET_BODY: &str = "Destroys every stored secret. Repositories whose passphrase was generated here cannot be opened again without an export.";
    pub const RESET_ACTION: &str = "Reset and start over…";
}

/// Settings › Containers & WSL (S13).
pub mod containers {
    pub const CARD_ENGINE: &str = "Docker engine";
    pub const SHOW: &str = "Show the Containers section";
    pub const SHOW_BODY: &str = "Auto shows it when an engine is found on this PC.";
    pub const AUTO: &str = "Auto";
    pub const ALWAYS: &str = "Always";
    pub const NEVER: &str = "Never";
    pub const FOLLOW: &str = "Follow the docker command's current context";
    pub const FOLLOW_BODY: &str = "When docker context use changes it, superbackup follows.";
    pub const NO_CONTEXTS: &str =
        "No Docker engine was found on this PC, so there are no contexts to choose between.";
    /// Above the settings nothing reads yet.
    pub const CARD_BACKUPS: &str = "Container backups";
    pub const MODE: &str = "While a container's volumes are copied";
    pub const MODE_BODY: &str = "What a new job starts from. Each job can choose its own.";
    pub const MODE_STOP: &str = "Stop the container — safest";
    pub const MODE_PAUSE: &str = "Pause the container";
    pub const MODE_LIVE: &str = "Copy while it runs — may be inconsistent";
    pub const DATABASES: &str = "Always stop known databases";
    pub const DATABASES_BODY: &str = "postgres, mysql, mariadb, mongo, redis and 9 more.";
    pub const TIMEOUT: &str = "Give a container this long to stop";
    pub const TIMEOUT_BODY: &str =
        "After that its engine kills it. A container that sets its own stop period keeps it.";
    pub fn timeout(seconds: u32) -> String {
        match seconds {
            60 => "1 minute".to_string(),
            s if s >= 60 && s % 60 == 0 => format!("{} minutes", s / 60),
            s => format!("{s} seconds"),
        }
    }
    pub const IMAGES: &str = "In a backup, keep images as";
    pub const IMAGES_BODY: &str = "An image no registry has is always kept in full.";
    pub const IMAGES_REFERENCE: &str = "Reference only";
    pub const IMAGES_FULL: &str = "Full copy";
    pub const IMAGES_NONE: &str = "Not at all";

    pub const CARD_WSL: &str = "WSL";
    pub const SHOW_WSL: &str = "Show the WSL section";
    pub const SHOW_WSL_BODY: &str = "Auto shows it when WSL is installed. Windows only.";
    pub const MANAGED: &str = "Leave out distributions managed by other apps";
    pub const MANAGED_NONE: &str =
        "Distributions that Docker Desktop and similar apps set up are listed, dimmed, and never backed up.";
    pub fn managed_body(found: &[String]) -> String {
        if found.is_empty() {
            MANAGED_NONE.to_string()
        } else {
            format!("Found: {}. They are listed, dimmed, and never backed up.", found.join(", "))
        }
    }
    pub const IN_USE: &str = "If a distribution is in use when a scheduled backup starts";
    pub const IN_USE_BODY: &str = "A whole-distribution backup has to stop it.";
    /// The wait is the background service's number; the page shows it and
    /// does not change it (`superbackup config set containers.wsl_wait_minutes`).
    pub fn in_use_wait(minutes: u32) -> String {
        format!("Wait up to {minutes} min, then skip")
    }
    pub const IN_USE_STOP: &str = "Stop it anyway";
    pub const IN_USE_SKIP: &str = "Skip this run";
    pub const RESTART: &str = "Start it again afterwards";
    pub const RESTART_BODY: &str = "Only if it was running before the backup.";

    pub const CARD_STAGING: &str = "Staging folder";
    pub const STAGING_CHANGE: &str = "Change…";
    pub const STAGING_DEFAULT: &str = "The default, in superbackup's data folder";
    pub const STAGING_BODY: &str = "Volume copies, full image copies and whole-distribution exports are written here first, unencrypted, then backed up. It needs room for the largest run.";
    pub const STAGING_INSIDE_JOB: &str =
        "That folder is inside a folder a job backs up. Choose one that no job copies.";
    pub fn staging_largest(size: &str, name: &str) -> String {
        format!("Largest item: {size} ({name})")
    }
    pub fn staging_free(size: &str, drive: &str) -> String {
        format!("{size} free on {drive}")
    }
    pub fn staging_short(name: &str) -> String {
        format!("Not enough room for {name}")
    }
    pub const STAGING_DELETE: &str = "Delete staging files after every run";
    pub const STAGING_DELETE_BODY: &str =
        "Off keeps the last run's files, unencrypted, until the same job runs again.";
}

/// Settings › Terminal (`SPEC.md` §8.12).
pub mod terminal {
    pub const CARD_SHELL: &str = "Shell and text";
    pub const SHELL: &str = "Default shell";
    pub const SHELL_BODY: &str =
        "What a new terminal opens. Opening another shell from the terminal's own menu changes it.";
    pub const SHELL_LOOKING: &str =
        "Open the terminal once and the shells found on this PC are listed here.";
    pub const FONT: &str = "Font size";
    pub const FONT_BODY: &str = "10 to 24. Ctrl+= and Ctrl+- change it in the terminal itself.";
    pub const FONT_UNIT: &str = "px";

    pub const CARD_SAFETY: &str = "Copying and pasting";
    pub const COPY_ON_SELECT: &str = "Copy a selection as soon as it is made";
    pub const COPY_ON_SELECT_BODY: &str =
        "It replaces whatever is on the clipboard, including a password copied a moment ago.";
    pub const CONFIRM_PASTE: &str = "Confirm multi-line paste";
    pub const CONFIRM_PASTE_BODY: &str = "A paste with a line break in it runs the moment it lands. Into an administrator terminal the question is asked whatever this says.";

    pub const CARD_ELEVATED: &str = "Administrator terminals";
    pub const CLOSE_ON_LOCK: &str = "Close administrator terminals when the vault locks";
    pub const CLOSE_ON_LOCK_BODY: &str =
        "Ordinary terminals are never closed by a lock; they only stop taking input.";
}

/// The list pattern (`SECTIONS_SPEC.md` §4): what every list says.
pub mod list {
    pub const SELECT_ALL: &str = "Select every row";
    pub const SELECT_ROW: &str = "Select this row";
    pub const CLEAR: &str = "Clear  Esc";
    pub const FILTER: &str = "Filter";
    pub fn selected(count: usize) -> String {
        format!("{count} selected")
    }
    /// `6 containers · refreshed 14:02:07`. A time and not "2 s ago": a
    /// counter that ticks would redraw an idle window once a second.
    pub fn refreshed(what: &str, at: &str) -> String {
        format!("{what} · refreshed {at}")
    }
    pub fn not_refreshed(what: &str, at: &str) -> String {
        format!("{what} · not refreshed since {at} — F5 tries again")
    }
    pub fn waiting(what: &str, context: &str) -> String {
        format!("{what} · waiting for {context}…")
    }
    pub fn failed(what: &str, reason: &str) -> String {
        format!("{what} · could not be refreshed: {reason}")
    }
    pub const KEYS: &str = "Space selects · Shift+click selects a range · Enter opens";
    /// Under a list whose rows open nothing.
    pub const KEYS_READ: &str = "↑ ↓ move · Esc clears the filter";
    pub const KEYS_PLAIN: &str = "↑ ↓ move · Enter opens";
    pub fn nothing_matches(query: &str) -> String {
        format!("Nothing matches \u{201c}{query}\u{201d}")
    }
    /// `No stopped containers`.
    pub fn none_in_filter(filter: &str, what: &str) -> String {
        format!("No {} {what}", filter.to_lowercase())
    }
    pub const CLEAR_FILTER: &str = "Clear the filter";
    pub const TRUNCATED: &str =
        "There are more than the background service lists at once. The filter only sees these.";
    pub const NEVER: &str = "\u{2014}";
}

/// The Containers screens (`SECTIONS_SPEC.md` §5, frames S2 to S6).
pub mod docker {
    pub fn running_on(running: usize, context: &str) -> String {
        format!("{running} running · context {context}")
    }
    pub fn on_context(context: &str) -> String {
        format!("context {context}")
    }
    pub fn count(n: usize, one: &str, many: &str) -> String {
        match n {
            1 => format!("1 {one}"),
            n => format!("{n} {many}"),
        }
    }

    pub const ALL: &str = "All";
    pub const RUNNING: &str = "Running";
    pub const STOPPED: &str = "Stopped";
    pub const IN_USE: &str = "In use";
    pub const UNUSED: &str = "Unused";

    pub const GROUP_PROJECT: &str = "Group: Compose project";
    pub const GROUP_NONE: &str = "Group: None";
    pub const GROUP_TOOLTIP: &str = "Group the containers by Compose project, or list them as one";
    pub const NOT_IN_PROJECT: &str = "Not in a Compose project";
    pub fn project_note(path: &str) -> String {
        format!("Compose project · {path}")
    }
    pub const PROJECT_NOTE: &str = "Compose project";

    pub const NAME: &str = "Name";
    pub const IMAGE: &str = "Image";
    pub const STATE: &str = "State";
    pub const PORTS: &str = "Ports";
    pub const VOLUMES: &str = "Volumes";
    pub const ACTIONS: &str = "Actions";
    pub const COMPOSE: &str = "Compose";
    pub const REPOSITORY: &str = "Repository";
    pub const TAG: &str = "Tag";
    pub const USED_BY: &str = "Used by";
    pub const ID: &str = "ID";
    pub const SIZE: &str = "Size";
    pub const DRIVER: &str = "Driver";
    pub const SCOPE: &str = "Scope";
    pub const SUBNET: &str = "Subnet";
    pub const CONTAINERS: &str = "Containers";
    pub const CREATED: &str = "Created";
    pub const FOLDER: &str = "Folder";
    pub const SERVICES: &str = "Services";

    pub const START: &str = "Start";
    pub const STOP: &str = "Stop";
    pub const RESTART: &str = "Restart";
    pub const LOGS: &str = "Logs";
    pub const OPEN_TERMINAL: &str = "Open terminal";
    pub const START_KEY: &str = "Start  (S)";
    pub const STOP_KEY: &str = "Stop  (S)";
    pub const RESTART_KEY: &str = "Restart  (Shift+R)";
    pub const LOGS_KEY: &str = "Logs  (L)";
    pub const TERMINAL_KEY: &str = "Open terminal  (Ctrl+T)";
    pub const START_FOR_TERMINAL: &str = "Start it to open a terminal";
    pub const START_TO_RESTART: &str = "It is not running: start it instead";
    pub const NO_DOCKER_CLI: &str = "The docker command was not found on this PC, and a terminal in a container is the docker command";
    pub const WORKING: &str = "Working…";
    pub const NONE_TO_START: &str = "None of these is stopped";
    pub const NONE_TO_STOP: &str = "None of these is running";

    pub fn started(name: &str) -> String {
        format!("Started {name}")
    }
    pub fn stopped(name: &str) -> String {
        format!("Stopped {name}")
    }
    pub fn restarted(name: &str) -> String {
        format!("Restarted {name}")
    }
    pub fn already_running(name: &str) -> String {
        format!("{name} was already running")
    }
    pub fn already_stopped(name: &str) -> String {
        format!("{name} was not running")
    }
    /// A container made with `--rm` is deleted by its engine when it stops.
    pub fn stopped_and_gone(name: &str) -> String {
        format!("Stopped {name}. It was created with --rm, so its engine has removed it.")
    }
    pub fn could_not(verb: &str, name: &str) -> String {
        format!("Could not {verb} {name}")
    }
    pub fn failed_tooltip(verb: &str, reason: &str) -> String {
        format!("Could not {verb} it: {reason}")
    }
    pub const VERB_START: &str = "start";
    pub const VERB_STOP: &str = "stop";
    pub const VERB_RESTART: &str = "restart";
    pub fn gone(name: &str, context: &str) -> String {
        format!("{name} no longer exists on {context}")
    }
    pub fn terminal_failed(name: &str) -> String {
        format!("Could not open a terminal in {name}")
    }

    pub fn stop_title(count: usize) -> String {
        format!("Stop {count} containers?")
    }
    pub const STOP_BODY: &str = "Each is asked to exit, and is killed if it has not after its own timeout. Nothing is removed, and each can be started again.";
    pub const STOP_RM: &str = "created with --rm: its engine deletes it when it stops";
    pub fn restart_title(count: usize) -> String {
        format!("Restart {count} containers?")
    }
    pub fn restart_count(count: usize) -> String {
        format!("Restart {count}")
    }
    pub fn stop_count(count: usize) -> String {
        format!("Stop {count}")
    }
    pub const CANCEL: &str = "Cancel";
    pub fn selection(running: usize, total: usize) -> String {
        let stopped = total - running;
        match (running, stopped) {
            (r, 0) => format!("{r} running"),
            (0, s) => format!("{s} stopped"),
            (r, s) => format!("{r} running · {s} stopped"),
        }
    }

    pub fn empty_title(context: &str) -> String {
        format!("No containers on {context} yet")
    }
    pub fn empty_body(images: usize, volumes: usize) -> String {
        format!(
            "Containers made with docker run or docker compose up appear here within a second or two. {} and {} are on this engine.",
            count(images, "image", "images"),
            count(volumes, "volume", "volumes"),
        )
    }
    pub const GO_VOLUMES: &str = "Go to Volumes";
    pub fn empty_kind(what: &str, context: &str) -> String {
        format!("No {what} on {context}")
    }
    pub const EMPTY_COMPOSE_BODY: &str = "A project appears here while it has containers. One that is fully down has none, so its engine does not report it.";

    pub const BUILT_HERE: &str = "Built here";
    pub const BUILT_HERE_TOOLTIP: &str =
        "It has no registry digest, so it was built on this PC and cannot be pulled again";
    pub const NOT_IN_USE: &str = "not in use";
    pub const NO_TAG: &str = "<none>";
    pub const BUILT_IN: &str = "Built in";
    pub const ANONYMOUS: &str = "anonymous";
    pub const NETWORKS_NOTE: &str = "A network holds no data of its own: its engine makes it again from the container and Compose configuration.";
    pub fn services_running(running: usize, total: usize) -> String {
        format!("{running} of {total} running")
    }
    pub const OPEN_PROJECT: &str = "Show this project's containers";

    pub const MEASURE: &str = "Measure sizes";
    pub const MEASURE_AGAIN: &str = "Measure again";
    pub const MEASURE_TOOLTIP: &str = "Has the engine walk every volume. On a large one that takes minutes, so it is done only when asked for";
    pub const MEASURING: &str = "Measuring…";
    pub const UNMEASURED: &str = "\u{2014}";
    pub fn measured(at: &str) -> String {
        format!("sizes measured {at}")
    }
    pub fn measure_failed(reason: &str) -> String {
        format!("The sizes could not be measured: {reason}")
    }
    pub const UNMEASURED_TOOLTIP: &str = "Not measured yet";

    // -- the container page (S3) -------------------------------------------
    pub const TAB_OVERVIEW: &str = "Overview";
    pub const TAB_MOUNTS: &str = "Mounts & volumes";
    pub const TAB_ENV: &str = "Environment";
    pub const TAB_LOGS: &str = "Logs";
    pub const CARD_DETAILS: &str = "Details";
    pub const CARD_ENV: &str = "Environment";
    pub const STARTED: &str = "Started";
    pub const COMMAND: &str = "Command";
    pub const NETWORK: &str = "Network";
    pub const RESTART_POLICY: &str = "Restart policy";
    pub const PLATFORM: &str = "Platform";
    pub const WRITTEN: &str = "Written outside volumes";
    pub const DATABASE: &str = "Database";
    pub const NONE: &str = "none";
    pub const NEVER_STARTED: &str = "never";
    pub const AUTO_REMOVE: &str = "Created with --rm: its engine deletes it when it stops.";
    pub const COPY_ID: &str = "Copy the ID";
    pub const COPY_NAME: &str = "Copy the name";
    pub const COPIED: &str = "Copied";
    pub const TYPE: &str = "Type";
    pub const SOURCE: &str = "Source";
    pub const MOUNTED_AT: &str = "Mounted at";
    pub const ACCESS: &str = "Access";
    pub const READ_WRITE: &str = "read and write";
    pub const READ_ONLY: &str = "read only";
    pub const KIND_VOLUME: &str = "Volume";
    pub const KIND_FOLDER: &str = "Folder";
    pub const KIND_TMPFS: &str = "tmpfs";
    pub const NO_MOUNTS: &str = "This container mounts nothing: all it has written is inside it.";
    pub const ENV_NOTE: &str = "Only the names are shown. The values never leave the background service — a container's environment is where its passwords are — so there is nothing here to reveal.";
    pub const ENV_SECRET: &str = "looks like a secret";
    pub const NO_ENV: &str = "This container has no environment variables.";
    pub fn env_summary(total: usize, secret: usize) -> String {
        match secret {
            0 => count(total, "variable", "variables"),
            n => format!("{} · {n} look like secrets", count(total, "variable", "variables")),
        }
    }
    pub fn env_more(more: usize) -> String {
        format!("and {more} more")
    }
    pub const REFRESH: &str = "Refresh";
    pub const TIMESTAMPS: &str = "Timestamps";
    pub const COPY_ALL: &str = "Copy all";
    pub fn logs_read(lines: usize, at: &str) -> String {
        format!("The last {} · read {at}", count(lines, "line", "lines"))
    }
    pub const LOGS_OLDER: &str = "Older lines are not shown.";
    pub const LOGS_EMPTY: &str = "Nothing has been written to this container's log.";
    pub const LOGS_READING: &str = "Reading the log…";
    pub const LOGS_NOTE: &str =
        "A tail, not a stream: it is read when this tab opens and when you ask again.";
    pub fn logs_failed(reason: &str) -> String {
        format!("The log could not be read: {reason}")
    }
    pub const PAGE_GONE_TITLE: &str = "This container no longer exists";
    pub fn page_gone_body(context: &str) -> String {
        format!("It was removed from {context}, or it was on another engine.")
    }
    pub const BACK_TO_LIST: &str = "Back to Containers";
    pub const READING: &str = "Reading the container…";
    pub fn detail_failed(reason: &str) -> String {
        format!("The container could not be read: {reason}")
    }

    // -- states the spec's §13 does not word ---------------------------------
    pub const LOOKING: &str = "Looking for a Docker engine…";
    pub const LOOK_AGAIN: &str = "Look again";
    pub const UNKNOWN_TITLE: &str = "The background service could not look for an engine";
    pub fn unusable_title(name: &str) -> String {
        format!("superbackup cannot talk to {name}")
    }
    pub fn unusable_body(endpoint: &str, reason: &str) -> String {
        format!(
            "The engine at {endpoint} was found, but it is not one this version can use. {reason}"
        )
    }
    pub const SERVICE_TITLE: &str = "The background service cannot see your Docker engines";
    pub const SERVICE_BODY: &str = "It is running as the machine service, under an account that does not have your Docker contexts. It looked at the usual addresses and found no engine there. Yours may well be running.";
    pub const SERVICE_FOOT: &str =
        "Run superbackup as yourself rather than as the service and they are found.";
    pub const SERVICE_SETTINGS: &str = "Machine service settings";
    pub const OTHER_ENGINES: &str = "The other engines on this PC:";
    pub fn use_engine(name: &str) -> String {
        format!("Use {name}")
    }
    pub const OFF_NO_START: &str = "superbackup cannot start an engine for you";
    pub fn listing_failed(context: &str) -> String {
        format!("{context} stopped answering")
    }
    pub const READING_ENGINE: &str = "Reading the engine…";

    pub const SNAPSHOTS_BACK: &str = "Go to Containers";
}

/// The WSL screens (`SECTIONS_SPEC.md` §9, frame S10).
pub mod wsl {
    pub fn version_line(version: Option<&str>, kernel: Option<&str>) -> String {
        match (version, kernel) {
            (Some(v), Some(k)) => format!("WSL {v} · kernel {k}"),
            (Some(v), None) => format!("WSL {v}"),
            (None, Some(k)) => format!("kernel {k}"),
            (None, None) => String::new(),
        }
    }
    pub const NAME: &str = "Name";
    pub const VERSION: &str = "Version";
    pub const STATE: &str = "State";
    pub const ON_DISK: &str = "On disk";
    pub const ACTIONS: &str = "Actions";
    pub const DEFAULT: &str = "Default";
    pub const DEFAULT_TOOLTIP: &str = "What a bare wsl command starts";
    pub fn wsl_n(version: u8) -> String {
        format!("WSL {version}")
    }
    pub const RUNNING: &str = "Running";
    pub const STOPPED: &str = "Stopped";
    pub const BUSY: &str = "Busy";
    pub const UNKNOWN: &str = "Unknown";
    pub const TERMINAL: &str = "Open terminal  (Ctrl+T)";
    pub const TERMINAL_STARTS: &str = "Open terminal — starts it, because it is stopped  (Ctrl+T)";
    pub const NAME_UNUSABLE: &str =
        "Its name is not one superbackup will put on a command line, so it cannot be opened from here";
    pub const MANAGED_TITLE: &str = "Managed by other apps";
    pub const OPEN_PAGE: &str = "Open the distribution's page  (Enter)";
    pub const KEYS: &str = "↑ ↓ move · Enter opens · Ctrl+T opens a terminal";
    pub const MANAGED_SUB: &str = "listed only";
    pub fn managed_count(count: usize) -> String {
        match count {
            1 => "1 managed by another app".to_string(),
            n => format!("{n} managed by other apps"),
        }
    }
    pub fn managed_row(by: &str) -> String {
        format!("Managed by {by} — its containers are listed under Containers")
    }
    pub const MANAGED_UNKNOWN: &str = "a container engine";
    pub const MANAGED_NOTE: &str = "These hold a container engine's own files and are rebuilt by reinstalling it. Show them as ordinary distributions in Settings → Containers & WSL.";
    pub fn terminal_failed(name: &str) -> String {
        format!("Could not open a terminal in {name}")
    }

    pub const LOOKING: &str = "Asking WSL for its distributions…";
    pub const NONE_TITLE: &str = "No distributions yet";
    pub const NONE_BODY: &str = "Install one with wsl --install -d Ubuntu.";
    pub const ONLY_MANAGED: &str = "None of your own. What is below belongs to a container engine.";
    pub const NOT_WINDOWS_TITLE: &str = "WSL is part of Windows";
    pub const NOT_WINDOWS_BODY: &str =
        "This computer is not running Windows, so there are no WSL distributions on it.";
    pub const SERVICE_TITLE: &str = "The background service cannot see your distributions";
    pub const SERVICE_BODY: &str = "It is running as the machine service. A WSL distribution belongs to the account that installed it, and that is not the service's account — so it sees none, which is not the same as there being none.";
    pub const FAILED_TITLE: &str = "WSL did not answer";
    pub const UNKNOWN_TITLE: &str = "The background service could not ask WSL";

    pub const CARD_DETAILS: &str = "Details";
    pub const SYSTEM: &str = "System";
    pub const DEFAULT_USER: &str = "Default user";
    pub fn uid(uid: u32) -> String {
        format!("uid {uid}")
    }
    pub const DISK: &str = "On disk";
    pub const DISK_NOTE: &str = "The size of its virtual disk file. That is an upper bound on what it holds: the file does not shrink when files inside it are deleted.";
    pub const LOCATION: &str = "Location";
    pub const DEFAULT_ROW: &str = "Default distribution";
    pub const YES: &str = "Yes";
    pub const NO: &str = "No";
    pub const MANAGED_BY: &str = "Managed by";
    pub const NOT_SAID: &str = "WSL does not say";
    pub const PAGE_GONE_TITLE: &str = "This distribution is no longer registered";
    pub const PAGE_GONE_BODY: &str = "It was unregistered, or renamed, outside superbackup.";
    pub const BACK_TO_LIST: &str = "Back to Distributions";
    pub const PAGE_NOTE: &str = "Starting and stopping a distribution is WSL's to do: opening a terminal starts it, and wsl --terminate in any terminal stops it.";

    pub const SNAPSHOTS_BACK: &str = "Go to Distributions";
}

/// Making and seeing container and WSL backups from the window
/// (`SECTIONS_SPEC.md` §6, §7, §9.3 and §11.2; frames S7, S8, S11 and S16).
///
/// What a run would stop, for how long and how much room it needs is never
/// worded here from the window's own sums: those lines carry the numbers the
/// background service gave, and its sentences are shown as it wrote them.
pub mod backup {
    use super::docker::count;

    // -- the ways in ---------------------------------------------------------
    pub const BACK_UP: &str = "Back up…";
    pub const BACK_UP_KEY: &str = "Back up…  (B)";
    pub fn back_up_count(n: usize) -> String {
        format!("Back up {n}…")
    }
    pub const BACK_UP_PROJECT: &str = "Back up this project…";
    pub const NAME_UNUSABLE: &str =
        "Its name is not one superbackup will put on a command line, so it cannot be backed up from here";

    // -- the containers sheet (S7) -------------------------------------------
    pub const TITLE_CONTAINERS: &str = "Back up containers";
    pub const TITLE_VOLUMES: &str = "Back up volumes";
    pub fn title_containers(n: usize) -> String {
        format!("Back up {}", count(n, "container", "containers"))
    }
    pub fn title_project(project: &str) -> String {
        format!("Back up the project {project}")
    }
    pub fn title_volumes(n: usize) -> String {
        format!("Back up {}", count(n, "volume", "volumes"))
    }
    /// Under the title: which engine, and what is being made.
    pub fn on_engine(engine: &str) -> String {
        format!("On {engine}. The result is an ordinary job, and nothing runs until it is created.")
    }
    pub const STEPS: [&str; 2] = ["What to include", "Where and when"];

    pub const WHICH: &str = "Which containers";
    pub const WHICH_NOTE: &str =
        "Tick a project to take every service in it, now and later. Tick containers to take exactly those: new ones are never added on their own.";
    pub const EVERY: &str = "Every container on this engine";
    pub const EVERY_NOTE: &str = "now and later";
    pub const PROJECT_NOTE: &str = "Compose project · all of it";
    pub const IN_PROJECT: &str = "with its project";
    pub const IN_EVERY: &str = "with every container";
    pub const NOT_HERE: &str = "not on this engine now";
    pub const PROJECT_SHORT: &str = "Compose project";
    pub const SERVICE_NOTE: &str = "Compose service";
    pub const ENGINE_OFF: &str =
        "The engine is not answering, so what is on it cannot be listed. What is chosen is shown as it stands.";
    pub const DATABASE: &str = "database";
    pub const NO_CONTAINERS: &str = "This engine has no containers.";
    pub const NO_VOLUMES: &str = "This engine has no volumes.";

    pub const KEPT: &str = "What is kept";
    pub const CONFIG: &str = "Configuration";
    pub const CONFIG_BODY: &str =
        "How each container is made: its image, ports, environment, mounts and labels. Always kept.";
    pub const IMAGES: &str = "Images";
    pub const VOLUMES: &str = "Named volumes";
    pub const VOLUMES_BODY: &str =
        "The data. Untick it to keep only how each container is made, without what it has stored.";
    pub fn at(path: &str) -> String {
        format!("at {path}")
    }
    pub const NO_NAMED_VOLUMES: &str = "The containers chosen use no named volume.";
    pub const HOST_FOLDERS: &str = "Folders on this PC";
    pub const HOST_FOLDERS_BODY: &str =
        "Never part of a container backup. A folder job backs them up.";
    pub fn in_job(job: &str) -> String {
        format!("in the job {job}")
    }
    pub const COMPOSE_FILES: &str = "Compose files";
    pub const COMPOSE_FILES_BODY: &str = "A project's compose files, when they are on this PC.";
    pub const OWN_VOLUMES: &str = "Volumes on their own";
    pub const OWN_VOLUMES_BODY: &str =
        "Only the data in the volumes ticked here. A running container that uses one is not stopped for it; what a run would do says how each copy is taken.";
    pub fn used_by(names: &str) -> String {
        format!("used by {names}")
    }
    pub const NOT_USED: &str = "not in use";
    pub fn overrides_kept(n: usize) -> String {
        format!(
            "This job has settings of their own for {}, made from a terminal. They are kept as they are.",
            count(n, "container", "containers")
        )
    }

    pub const WHILE: &str = "While a container's volumes are copied";
    pub const STOP_BODY: &str = "It is stopped, its volumes are copied, and it is started again.";
    pub const PAUSE_BODY: &str =
        "Frozen while its volumes are copied. What it had not yet written to disk is not in the copy.";
    pub const LIVE_BODY: &str =
        "Nothing is interrupted. A file that changes during the copy can come out half written.";
    pub const LEFT_ALONE: &str =
        "A container that writes to none of the volumes being copied is left as it is, whichever is chosen.";
    pub const WHOLE_PROJECT: &str =
        "This job interrupts a whole Compose project at once, so its services are captured at the same moment. That was set from a terminal and is kept.";
    pub const TIMEOUT_UNIT: &str = "seconds";
    pub const STARTED_AGAIN: &str =
        "Whatever a run stops or pauses, it starts again as soon as the files are copied.";

    // -- what a run would do: the plan ----------------------------------------
    pub const PLAN: &str = "What a run would do";
    pub const PLAN_ASKING: &str = "Asking the background service…";
    pub const PLAN_NOTHING: &str = "Choose something and the background service says what a run of it would stop, and for how long.";
    pub fn plan_failed(reason: &str) -> String {
        format!("The background service could not work this out: {reason}")
    }
    pub const PLAN_FAILED_NOTE: &str =
        "The job can still be created. A run looks again before it stops anything.";
    pub const PLAN_AGAIN: &str = "Ask again";
    pub const REFUSED: &str = "A run started now would stop before touching anything";
    pub const NOTHING_INTERRUPTED: &str = "Nothing is stopped or paused.";
    pub const ACTION_STOP: &str = "stopped";
    pub const ACTION_PAUSE: &str = "paused";
    pub const ACTION_NONE: &str = "left as it is";
    pub fn up_to(time: &str) -> String {
        format!("given up to {time} to exit")
    }
    pub const DOWN_NONE: &str = "Nothing is down at any point.";
    pub fn down_about(time: &str) -> String {
        format!("Down for about {time}")
    }
    pub fn down_between(low: &str, high: &str) -> String {
        format!("Down for between {low} and {high}")
    }
    pub const DOWN_NOTE: &str = "While the volumes are copied to this PC's disk. The upload comes afterwards, with everything running again.";
    pub fn at_least(parts: u32) -> String {
        match parts {
            1 => "At least: the engine did not say how large 1 part is.".to_string(),
            n => format!("At least: the engine did not say how large {n} parts are."),
        }
    }
    pub fn staging(need: &str, dir: &str) -> String {
        format!("Needs {need} of room in {dir}")
    }
    pub fn staging_free(free: &str) -> String {
        format!("{free} is free there")
    }
    pub fn first_run(bytes: &str) -> String {
        format!("A first run adds at most {bytes} to a destination. Later runs add what changed.")
    }
    pub const PLAN_CONTAINERS: &str = "Containers";
    pub const PLAN_VOLUMES: &str = "Volumes copied";
    pub const PLAN_IMAGES: &str = "Images";
    pub const COPIED_STOPPED: &str = "copied while stopped";
    pub const COPIED_PAUSED: &str = "copied while paused";
    pub const COPIED_LIVE: &str = "copied while in use";
    pub const COPIED_UNKNOWN: &str = "how it is copied was not said";
    pub const IMAGE_FULL: &str = "full copy";
    pub const IMAGE_REFERENCE: &str = "reference only";
    pub const SIZE_UNKNOWN: &str = "size not reported";

    // -- where and when --------------------------------------------------------
    pub const NAME: &str = "Job name";
    /// The names a sheet proposes, until the person types one.
    pub const NAME_EVERY: &str = "Every container";
    pub fn name_wsl(distro: &str) -> String {
        format!("{distro} (WSL)")
    }
    pub fn name_service(project: &str, service: &str) -> String {
        format!("{project} {service}")
    }
    pub fn name_containers(n: usize) -> String {
        count(n, "container", "containers")
    }
    pub fn name_volumes(n: usize) -> String {
        count(n, "volume", "volumes")
    }
    pub const SEND_TO: &str = "Send it to";
    pub const PLAIN_REFUSED: &str = "A plain copy is not encrypted, so it cannot hold this backup";
    /// On the job editor's Destinations page, for a containers or WSL job.
    pub fn plain_ticked(name: &str) -> String {
        format!(
            "{name} is a plain copy, and nothing written to it is encrypted. A run of this job stops before touching anything while it is ticked."
        )
    }
    pub const DESTINATION_OFF: &str = "This destination is turned off";
    pub const DESTINATION_GONE: &str = "A destination that was chosen no longer exists";
    pub const NO_DESTINATIONS: &str =
        "There is no destination yet. Make one under Destinations, then come back.";
    pub const NO_REPOSITORY: &str =
        "None of the destinations is encrypted, and this backup needs one that is. Make one under Destinations, then come back.";
    pub const SCHEDULE: &str = "Schedule";
    pub const SCHEDULE_NOTE: &str = "The job's editor has every other schedule.";
    pub const KEEP: &str =
        "Kept for as long as each destination keeps its snapshots. The job's editor can give this job a rule of its own.";
    pub const ENCRYPTED: &str =
        "Encrypted on this PC before it is sent. Later runs upload only what changed.";
    pub const RESTORE_TXT: &str =
        "Each snapshot carries a RESTORE.txt with the commands that put it back by hand.";

    pub const CANCEL: &str = "Cancel";
    pub const BACK: &str = "Back";
    pub const CONTINUE: &str = "Continue — where and when";
    pub const CREATE: &str = "Create job";
    pub const CREATE_AND_RUN: &str = "Create and back up now";
    pub const UNLOCK_TO_RUN: &str = "Unlock the vault to run it";
    pub const SERVICE_GONE: &str =
        "The background service is not answering, so the job cannot be made";

    pub const NOTHING_CHOSEN: &str = "Nothing is chosen yet";
    pub const WAITING_FOR_PLAN: &str = "Waiting to hear what a run would do";
    pub const REFUSED_SHORT: &str = "A run of this would stop at once: the reason is on the sheet";
    pub const NO_DESTINATION_CHOSEN: &str = "Choose where it goes";
    pub const CREATING: &str = "Creating the job…";
    pub fn create_failed(reason: &str) -> String {
        format!("The job was not created: {reason}")
    }

    // -- the WSL sheet (S11) -----------------------------------------------------
    pub const TITLE_WSL: &str = "Back up a distribution";
    pub fn title_wsl(name: &str) -> String {
        format!("Back up {name}")
    }
    /// `WSL 2 distribution · 6.2 GB on disk · stopped`.
    pub fn wsl_line(version: Option<u8>, disk: Option<&str>, state: &str) -> String {
        let mut parts = vec![match version {
            Some(v) => format!("WSL {v} distribution"),
            None => "WSL distribution".to_string(),
        }];
        if let Some(disk) = disk {
            parts.push(format!("{disk} on disk"));
        }
        parts.push(state.to_lowercase());
        parts.join(" · ")
    }
    pub const WSL_RESULT: &str =
        "The result is an ordinary job, and nothing runs until it is created.";
    pub const DISTRIBUTION: &str = "Distribution";
    pub const NO_DISTRIBUTIONS: &str = "There is no distribution of your own to back up.";
    pub const WHAT_WSL: &str = "What to back up";
    pub const WHOLE: &str = "The whole distribution";
    pub const WHOLE_BODY: &str =
        "Everything in it, as one export. Later runs upload only the parts that changed.";
    pub fn must_stop(name: &str) -> String {
        format!("{name} has to be stopped while it is exported.")
    }
    pub const MUST_STOP_BODY: &str =
        "Everything running in it ends: terminals, servers and editor sessions.";
    pub const IN_USE: &str = "If it is in use when a scheduled backup starts";
    pub const WAIT: &str = "Wait for it this long";
    pub const WAIT_UNIT: &str = "minutes";
    pub const BY_HAND_NOTE: &str = "A run you start yourself does not wait: it exports.";
    pub fn state_now(state: &str) -> String {
        format!("It is {state} now.")
    }
    pub fn wsl_down_about(time: &str) -> String {
        format!("The export takes about {time}")
    }
    pub fn wsl_down_between(low: &str, high: &str) -> String {
        format!("The export takes between {low} and {high}")
    }
    pub const WSL_DOWN_NOTE: &str =
        "The distribution cannot be used for that long. An estimate from the size of its disk: no export of it has been timed.";
    pub const WSL_DOWN_UNKNOWN: &str =
        "How long the export takes is not known: the size of its disk was not read.";

    // -- the Jobs list (S8) --------------------------------------------------------
    pub const COL_BACKS_UP: &str = "Backs up";
    pub const TYPE_ALL: &str = "All";
    pub const TYPE_FOLDERS: &str = "Folders";
    pub const TYPE_CONTAINERS: &str = "Containers";
    pub const TYPE_WSL: &str = "WSL";
    pub const TYPE_KEYS: &str = "SSH keys";
    pub const TYPE_VAULT: &str = "Vault";
    pub fn backs_up(kind: &str, what: &str) -> String {
        format!("{kind} · {what}")
    }
    pub fn folders(count: usize) -> String {
        match count {
            0 => "no folders".to_string(),
            1 => "1 folder".to_string(),
            n => format!("{n} folders"),
        }
    }
    /// A containers job that takes every container on its engine.
    pub const SUBJECT_ALL: &str = "every container";
    /// A containers job whose selection has been emptied.
    pub const SUBJECT_NOTHING: &str = "nothing chosen";
    pub fn subject_and_more(first: &str, more: usize) -> String {
        format!("{first} +{more}")
    }

    // -- the job editor's Sources, for these two kinds (S16) -----------------------
    pub fn editor_engine(label: &str) -> String {
        format!("On {label}.")
    }
    pub fn editor_engine_elsewhere(label: &str, shown: &str) -> String {
        format!(
            "On {label}. The window is showing {shown}, so what is on this job's engine is not listed here; what the job covers is shown as it was saved."
        )
    }
    pub fn editor_engine_off(label: &str) -> String {
        format!(
            "On {label}. It is not answering, so what is on it is not listed here; what the job covers is shown as it was saved."
        )
    }

    // -- while it runs (S8) ---------------------------------------------------------
    pub fn phase(phase: &str) -> Option<&'static str> {
        Some(match phase {
            "preflight" => "Looking at what is there",
            "record" => "Recording how each container is made",
            "images" => "Saving images",
            "quiesce" => "Stopping what has to be stopped",
            "volumes" => "Copying volumes to this PC's disk",
            "resume" => "Starting things again",
            "manifest" => "Writing down what was backed up",
            "export" => "Exporting the distribution",
            _ => return None,
        })
    }
    pub const PHASE_UPLOAD: &str = "Sending it to the destinations";
    pub fn step(words: &str) -> String {
        format!("Step: {words}")
    }
    /// While a volume is copied to the staging folder: how far along.
    pub fn staged(done: &str, total: &str) -> String {
        format!("{done} of {total} copied to this PC's disk")
    }
    pub fn down_now(names: &str) -> String {
        format!("Down for this backup right now: {names}")
    }
    pub const DOWN_NOW_BODY: &str = "Each is started again as soon as its files are copied.";
    pub fn wsl_down_now(name: &str) -> String {
        format!("{name} is stopped for this backup right now")
    }
    pub const WSL_DOWN_NOW_BODY: &str = "Everything that was running in it has ended.";

    pub fn left_stopped(names: &str) -> String {
        format!("A backup stopped this and could not start it again: {names}")
    }
    pub const LEFT_STOPPED_CONTAINERS: &str = "Go to Containers";
    pub const LEFT_STOPPED_WSL: &str = "Go to Distributions";
    pub const LEFT_STOPPED_DISMISS: &str = "Dismiss";

    // -- snapshots -------------------------------------------------------------------
    pub const SNAP_JOB: &str = "Job";
    pub const SNAP_WHEN: &str = "When";
    pub const SNAP_SIZE: &str = "Size";
    pub const SNAP_HOLDS: &str = "Holds";
    pub const SNAP_AT: &str = "Destination";
    /// A size or a content the snapshot does not say.
    pub const SNAP_UNKNOWN: &str = "—";
    pub const SNAP_INTERRUPTED: &str = "interrupted";
    pub const SNAP_INTERRUPTED_TOOLTIP: &str =
        "The run that made it did not finish, so it is not a whole copy";
    pub const SNAPSHOTS_LOCKED: &str = "The vault is locked";
    pub const SNAPSHOTS_LOCKED_BODY: &str =
        "Listing snapshots reads the destinations, and that needs it unlocked.";
    pub const SNAPSHOTS_UNLOCK: &str = "Unlock…";
    pub const SNAPSHOTS_NO_SERVICE: &str = "The background service is not answering";
    pub const SNAPSHOTS_NO_SERVICE_BODY: &str =
        "It is what reads the destinations. The list comes back when it does.";
    pub const SNAPSHOTS_NO_JOB_CONTAINERS: &str = "No job backs up containers yet";
    pub const SNAPSHOTS_NO_JOB_WSL: &str = "No job backs up a distribution yet";
    pub const SNAPSHOTS_NO_JOB_BODY: &str = "A snapshot is made each time such a job runs.";
    pub const SNAPSHOTS_NONE: &str = "No snapshots yet";
    pub fn snapshots_none_body(jobs: usize) -> String {
        match jobs {
            1 => "1 job makes them, and it has not finished a run.".to_string(),
            n => format!("{n} jobs make them, and none has finished a run."),
        }
    }
    pub const SNAPSHOTS_READING: &str = "Reading the destinations…";
    pub fn snapshots_failed(destination: &str, reason: &str) -> String {
        format!("{destination} could not be read: {reason}")
    }
    pub const SNAPSHOTS_AGAIN: &str = "Read again";
    pub fn snapshots_count(n: usize) -> String {
        count(n, "snapshot", "snapshots")
    }
    pub const SNAPSHOTS_RESTORE_NOTE: &str = "Restore… shows what a restore would do before anything is changed. Each snapshot also carries a RESTORE.txt with the commands that put it back by hand.";
    pub fn holds_containers(n: &str, names: &str) -> String {
        match n {
            "1" => format!("1 container: {names}"),
            n => format!("{n} containers: {names}"),
        }
    }
}

/// Putting a containers or WSL backup back from the window
/// (`SECTIONS_SPEC.md` §8 and §9.4; frames S9 and S12).
///
/// What a restore would create, remove, start and check is the background
/// service's answer and is drawn in its words: none of it has a string here.
/// What is here is the page around it: the choices, the headings, why the
/// button cannot be pressed, and the names of the steps of a run.
pub mod restore {
    // -- the ways in ---------------------------------------------------------
    pub const RESTORE: &str = "Restore…";
    pub const NO_JOB: &str =
        "The job that made this snapshot no longer exists, so it cannot be restored from here";

    // -- the page ------------------------------------------------------------
    pub const TITLE_CONTAINERS: &str = "Restore containers";
    pub const TITLE_WSL: &str = "Restore a distribution";
    pub fn title(job: &str, when: &str) -> String {
        format!("{job} · {when}")
    }
    pub fn title_newest(job: &str) -> String {
        format!("{job} · newest snapshot")
    }
    pub const NOTHING_OPEN: &str = "No restore is open";
    pub const NOTHING_OPEN_BODY: &str =
        "A restore starts from a snapshot. Choose one under Snapshots.";
    pub const TO_SNAPSHOTS: &str = "Go to Snapshots";

    // -- which snapshot --------------------------------------------------------
    pub const SNAPSHOT: &str = "Snapshot";
    pub fn snapshot_note(job: &str) -> String {
        format!("What {job} has stored, newest first.")
    }
    pub fn snapshot_line(size: &str, destination: &str) -> String {
        format!("{size} · {destination}")
    }
    pub const NEWEST: &str = "The newest snapshot";
    pub fn newest_body(job: &str) -> String {
        format!("Of the job {job}. Which one that is, and when it was taken, is part of what the background service says about this restore.")
    }

    // -- what to restore: containers (S9) ------------------------------------
    pub const WHAT: &str = "What to restore";
    pub const ONLY: &str = "Which containers";
    pub const ONLY_NOTE: &str = "Untick a container to leave it out of this restore.";
    pub const ONLY_NONE: &str = "Tick at least one container.";
    pub const AS_NEW: &str = "As new containers";
    pub const AS_NEW_BODY: &str = "Creates what is in the snapshot beside what exists, with its own copies of the volumes. A name that is taken gets an ending. Nothing that exists is changed.";
    pub const REPLACE: &str = "Replace what is there";
    pub const REPLACE_BODY: &str = "Stops and removes each container of the same name, deletes its volumes, and puts the snapshot in their place. Everything written since the snapshot was taken is lost. Asks you to type a name first.";
    pub const DESTRUCTIVE: &str = "Destructive";
    pub const VOLUMES_ONLY: &str = "Volumes only";
    pub const VOLUMES_ONLY_BODY: &str =
        "Puts the volumes back, into new volumes or over the ones that exist. No container is created.";
    pub const VOLUMES_NEW: &str = "Into new volumes";
    pub const VOLUMES_OVER: &str = "Over the volumes that exist";
    pub const VOLUMES_OVER_BODY: &str =
        "Deletes each existing volume of the same name first. Asks you to type a name first.";
    pub const IMAGES_ONLY: &str = "Images only";
    pub const IMAGES_ONLY_BODY: &str =
        "Loads the images the snapshot holds back into the engine. No container or volume is created.";
    pub const EXTRACT: &str = "Extract files to a folder";
    pub const EXTRACT_BODY: &str = "Writes the volume contents, the configuration and the compose files to a folder on this PC. Needs no Docker engine.";
    pub const CONTAINER_SUFFIX: &str = "A container whose name is taken gets the ending";
    pub const VOLUME_SUFFIX: &str = "A volume whose name is taken gets the ending";
    pub const START: &str = "Start what was running when it was backed up";
    pub const START_NOTE: &str =
        "Unticked, everything is created stopped, for you to look at first.";
    pub const PULL: &str = "Let the engine download an image that is not in the backup";
    pub const PORTS: &str = "Publish on other ports";
    pub const PORTS_NOTE: &str =
        "A port as the snapshot recorded it, and the port to publish it on instead.";
    pub const PORT_FROM: &str = "Port in the snapshot";
    pub const PORT_TO: &str = "Publish it on";
    pub const PORT_ADD: &str = "Add a port";
    pub const PORT_REMOVE: &str = "Remove this port";
    pub const PORT_NOT_NUMBER: &str =
        "A port is a number from 1 to 65535. A row is left out until both of its ports are.";
    pub const FOLDER: &str = "Folder";
    pub const FOLDER_NOTE: &str = "A new folder, or an empty one, given in full.";
    pub const BROWSE: &str = "Browse…";
    pub const ENGINE: &str = "Restore onto";
    pub const ENGINE_SAME: &str = "The engine it was backed up on";

    // -- what to restore: a distribution (S12) -------------------------------
    pub const WSL_AS_NEW: &str = "As a new distribution";
    pub const WSL_AS_NEW_BODY: &str = "Imports the snapshot under a name nothing has, in a folder of its own. What is installed now is not touched and keeps running.";
    pub const WSL_REPLACE: &str = "Replace the distribution";
    pub const WSL_REPLACE_BODY: &str = "Unregisters the distribution of that name, which deletes its disk, and imports the snapshot in its place. Everything changed inside it since the snapshot was taken is deleted. Asks you to type its name first.";
    pub const WSL_SAVE: &str = "Save the export file";
    pub const WSL_SAVE_BODY: &str = "Writes the snapshot's export, a tar file, to this PC, to import by hand or on another PC with wsl --import. Needs no WSL.";
    pub const NAME: &str = "Name";
    pub const NAME_NOTE: &str = "Left empty, the background service chooses one.";
    pub fn name_default(name: &str) -> String {
        format!("Left empty, it is {name}.")
    }
    pub const LOCATION: &str = "Folder for its disk";
    pub const LOCATION_NOTE: &str = "Left empty, the background service chooses one.";
    pub fn location_default(location: &str) -> String {
        format!("Left empty, it is {location}.")
    }
    pub const DEFAULT_USER: &str = "Open it as the user it opened as when it was backed up";
    pub const DEFAULT_USER_NOTE: &str = "An imported distribution opens as root otherwise.";
    pub const WSL_START: &str = "Start it once when it is imported";
    pub const WSL_START_NOTE: &str = "To see that it boots.";
    pub const SAFETY_COPY: &str = "Export what is there now to a file first";
    pub const SAFETY_COPY_NOTE: &str =
        "The file stays on this PC. It is not encrypted, and superbackup never deletes it.";
    pub const SAFETY_COPY_OFF: &str = "Unticked, nothing is kept of what is there now.";
    pub const VOLUME_COPY: &str = "Copy each volume to a file before it is deleted";
    pub const VOLUME_COPY_NOTE: &str =
        "The files stay on this PC. They are not encrypted, and superbackup never deletes them.";
    pub const VOLUME_COPY_OFF: &str =
        "Unticked, this backup is the only copy of what the volumes hold now.";
    pub const VOLUMES_KEPT: &str = "Kept, as the volumes were before";
    pub fn volume_copies(folder: &str) -> String {
        format!("Each volume is copied to a file in {folder} before it is deleted. Those files are not encrypted, and superbackup never deletes them.")
    }
    pub fn volume_kept(volume: &str, file: &str) -> String {
        format!("{volume}, in {file}. Not encrypted, and superbackup never deletes it.")
    }
    pub const FILE: &str = "File to write";
    pub const FILE_NOTE: &str =
        "A file that does not exist yet, in a folder that does, given in full.";

    // -- what the background service says -------------------------------------
    pub const WHAT_IS_RESTORED: &str = "What is restored";
    pub const CREATED: &str = "What will be created";
    pub const CHANGED: &str = "What will be removed and created";
    pub const STEPS: &str = "What will happen";
    pub const CHECKS: &str = "Checked before anything is written";
    pub const PLAN_ASKING: &str = "Asking the background service…";
    pub const PLAN_NEEDS_FOLDER: &str =
        "Choose a folder and the background service says what would be written there.";
    pub const PLAN_NEEDS_FILE: &str =
        "Choose a file and the background service says what would be written.";
    pub fn plan_failed(reason: &str) -> String {
        format!("The background service could not say what this restore would do: {reason}")
    }
    pub const PLAN_AGAIN: &str = "Ask again";
    pub const REFUSED: &str = "This restore cannot be started";
    pub const LOCKED: &str = "The vault is locked";
    pub const LOCKED_BODY: &str =
        "A restore reads the destination, and that needs the vault unlocked.";
    pub const UNLOCK: &str = "Unlock…";
    pub const NO_SERVICE: &str = "The background service is not answering";
    pub const NO_SERVICE_BODY: &str =
        "It is what restores. What a restore would do is shown when it answers again.";
    pub fn holds(summary: &str) -> String {
        format!("Holds {summary}.")
    }
    pub fn taken(when: &str, snapshot: &str) -> String {
        format!("Taken {when}. Snapshot {snapshot}.")
    }
    pub fn backed_up_on(engine: &str) -> String {
        format!("Backed up on {engine}.")
    }
    pub fn restoring_to(engine: &str, same: bool) -> String {
        if same {
            format!("Restoring onto {engine}, the engine it was backed up on.")
        } else {
            format!("Restoring onto {engine}, which is not the engine it was backed up on.")
        }
    }
    pub fn starts(names: &str) -> String {
        format!("Started when it is done: {names}.")
    }
    pub fn left_stopped(names: &str) -> String {
        format!("Created and left stopped: {names}.")
    }
    pub fn from(name: &str) -> String {
        format!("from {name}")
    }
    pub fn wsl_holds(distro: &str) -> String {
        format!("Holds the distribution {distro}.")
    }
    pub fn wsl_versions(then: &str, now: &str) -> String {
        format!("Exported with WSL {then}. This PC has WSL {now}.")
    }
    pub fn wsl_as(name: &str) -> String {
        format!("Registered as {name}.")
    }
    pub fn wsl_disk(location: &str) -> String {
        format!("Its disk goes in {location}.")
    }
    pub fn wsl_file(location: &str) -> String {
        format!("Written to {location}.")
    }
    pub fn wsl_opens_as(user: &str) -> String {
        format!("Opens as {user}.")
    }
    pub fn wsl_sizes(archive: &str, disk: &str) -> String {
        format!("The export is {archive}. The disk it was made from held {disk}.")
    }
    pub fn wsl_archive(archive: &str) -> String {
        format!("The export is {archive}.")
    }
    pub fn room(need: &str, dir: &str) -> String {
        format!("Needs {need} of room in {dir}")
    }
    pub fn room_free(free: &str) -> String {
        format!("{free} is free there")
    }
    pub fn safety_copy(path: &str) -> String {
        format!("What is there now is exported to {path} first. That file is not encrypted, and superbackup never deletes it.")
    }

    // -- consent ---------------------------------------------------------------
    pub const REMOVES: &str = "This restore removes what is there now";
    pub const REMOVES_NOTE: &str = "Exactly this, and there is no undo:";
    /// What is typed when no one name stands for what is removed.
    pub const CONFIRM_WORD: &str = "replace";
    pub fn type_to_confirm(word: &str) -> String {
        format!("Type {word} to confirm")
    }

    // -- the bar -----------------------------------------------------------------
    pub const EFFECT_AS_NEW: &str = "This restore only adds. Nothing that exists is changed.";
    pub const EFFECT_REPLACE: &str =
        "This restore removes what is there now, then puts the snapshot in its place.";
    pub const EFFECT_VOLUMES: &str = "This restore adds volumes. Nothing that exists is changed.";
    pub const EFFECT_VOLUMES_OVER: &str = "This restore deletes the existing volumes of the same names, then puts the snapshot's in their place.";
    pub const EFFECT_IMAGES: &str =
        "This restore loads images. No container or volume is created or changed.";
    pub const EFFECT_EXTRACT: &str =
        "This restore writes files to a folder. Nothing on any engine is touched.";
    pub const EFFECT_WSL_AS_NEW: &str =
        "This restore adds one distribution. What is installed now is not changed.";
    pub const EFFECT_WSL_REPLACE: &str = "This restore unregisters the distribution that is there now, then imports the snapshot in its place.";
    pub const EFFECT_WSL_SAVE: &str = "This writes one file. Nothing in WSL is touched.";
    pub const CANCEL: &str = "Cancel";
    pub const GO_AS_NEW: &str = "Restore as new containers";
    pub const GO_REPLACE: &str = "Replace and restore";
    pub const GO_VOLUMES: &str = "Restore volumes";
    pub const GO_VOLUMES_OVER: &str = "Replace volumes";
    pub const GO_IMAGES: &str = "Load images";
    pub const GO_EXTRACT: &str = "Extract files";
    pub const GO_WSL_AS_NEW: &str = "Restore as a new distribution";
    pub const GO_WSL_REPLACE: &str = "Replace and restore";
    pub const GO_WSL_SAVE: &str = "Save the file";
    pub const SERVICE_GONE: &str =
        "The background service is not answering, so nothing can be restored";
    pub const LOCKED_SHORT: &str = "Unlock the vault to restore";
    pub const WAITING_FOR_PLAN: &str = "Waiting to hear what this restore would do";
    pub const NO_PLAN: &str = "The background service has not said what this restore would do";
    pub const REFUSED_SHORT: &str = "This restore cannot be started: the reason is on the page";
    pub fn unconfirmed(word: &str) -> String {
        format!("Type {word} under the red heading to confirm what is removed")
    }
    pub const NEEDS_FOLDER: &str = "Choose a folder first";
    pub const NEEDS_FILE: &str = "Choose the file to write first";
    pub const NEEDS_CONTAINER: &str = "Tick at least one container first";
    pub const STARTING: &str = "Starting…";
    pub const CONFIRMING: &str = "Waiting for the passphrase";
    pub fn not_started(reason: &str) -> String {
        format!("The restore was not started: {reason}")
    }

    // -- while it runs -------------------------------------------------------------
    pub fn running(job: &str) -> String {
        format!("Restoring {job}")
    }
    pub const RUNNING_NOTE: &str = "The restore goes on if this page is left.";
    pub const PHASE_STARTING: &str = "Starting";
    pub const PHASE_STAGE: &str = "Fetching the backup to this PC's disk";
    pub const PHASE_IMAGES: &str = "Loading images";
    pub const PHASE_NETWORKS: &str = "Creating networks";
    pub const PHASE_VOLUMES: &str = "Filling volumes";
    pub const PHASE_CONTAINERS: &str = "Creating containers";
    pub const PHASE_START: &str = "Starting what was running";
    pub const PHASE_IMPORT: &str = "Importing the distribution";
    pub fn step(words: &str) -> String {
        format!("Step: {words}")
    }
    pub fn copied(done: &str, total: &str) -> String {
        format!("{done} of {total}")
    }
    pub const PROGRESS_A11Y: &str = "How far the restore is";
    pub const STOP: &str = "Stop";
    pub const STOPPING: &str = "Stopping…";
    pub const SAID: &str = "What it has said";

    // -- when it is over -------------------------------------------------------------
    pub const DONE: &str = "Restored";
    pub const FAILED: &str = "The restore did not finish";
    pub const STOPPED: &str = "The restore was stopped";
    pub const MADE: &str = "Made";
    pub const REMOVED: &str = "Removed";
    pub const IMAGES: &str = "Images loaded";
    pub const STARTED: &str = "Started";
    pub const NOT_STARTED: &str = "Not started";
    pub const WARNINGS: &str = "Warnings";
    pub const NOTES: &str = "Notes";
    pub const LEFT_MADE: &str = "Still there, made by this restore";
    pub const LEFT_REMOVED: &str = "Removed, and not put back";
    pub const UNDONE: &str = "Everything this restore had made was taken away again.";
    pub const NOT_UNDONE: &str = "What this restore had made was not taken away again.";
    pub fn thing(kind: &str, name: &str) -> String {
        format!("{kind} {name}")
    }
    pub fn thing_from(kind: &str, name: &str, from: &str) -> String {
        format!("{kind} {name}, from {from}")
    }
    pub fn not_started_row(name: &str, reason: &str) -> String {
        format!("{name}: {reason}")
    }
    pub fn written_to(folder: &str) -> String {
        format!("Written to {folder}")
    }
    pub fn volume_written(name: &str, path: &str, files: &str, bytes: &str) -> String {
        format!("The volume {name} is in {path}: {files}, {bytes}.")
    }
    pub fn files(n: u64) -> String {
        match n {
            1 => "1 file".to_string(),
            n => format!("{n} files"),
        }
    }
    pub fn skipped(n: u64) -> String {
        match n {
            1 => "1 link, device or pipe in it was not written.".to_string(),
            n => format!("{n} links, devices and pipes in it were not written."),
        }
    }
    pub fn unusable(n: u64) -> String {
        match n {
            1 => "1 name this PC's file system cannot hold was not written.".to_string(),
            n => format!("{n} names this PC's file system cannot hold were not written."),
        }
    }
    pub const OTHER_FILES: &str = "Other files";
    pub const REPLACED: &str = "It replaced the distribution that was there.";
    pub fn safety_kept(path: &str) -> String {
        format!("What was there before is in {path}. That file is not encrypted, and superbackup never deletes it.")
    }
    pub const STARTED_ONCE: &str = "It was started once.";
    pub const CLOSE: &str = "Close";
    pub const AGAIN: &str = "Run it again…";
    pub fn finished_toast(job: &str) -> String {
        format!("The restore of {job} finished")
    }
    pub fn failed_toast(job: &str) -> String {
        format!("The restore of {job} did not finish")
    }
}
