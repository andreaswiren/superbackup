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
    pub const NO_ENGINE: &str = "No Docker engine was found";
    pub const NO_ENGINE_SHORT: &str = "No engine was found";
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
    pub fn needs_unlock(engines: bool) -> &'static str {
        if engines {
            "Running a backup · restoring · testing a destination · showing a hidden environment value"
        } else {
            "Running a backup · restoring · testing a destination"
        }
    }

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
    pub const JOBS_REMEMBER: &str = "Jobs remember the context they were made on.";

    pub const CARD_BACKUPS: &str = "Container backups";
    pub const MODE: &str = "While a container's volumes are copied";
    pub const MODE_BODY: &str = "The default for new jobs. Each job can choose its own.";
    pub const MODE_STOP: &str = "Stop the container — safest";
    pub const MODE_PAUSE: &str = "Pause the container";
    pub const MODE_LIVE: &str = "Copy while it runs — may be inconsistent";
    pub const DATABASES: &str = "Always stop known databases";
    pub const DATABASES_BODY: &str = "postgres, mysql, mariadb, mongo, redis and 9 more.";
    pub const TIMEOUT: &str = "Give a container this long to stop";
    pub const TIMEOUT_BODY: &str = "After that it is left running and the run reports it.";
    pub fn timeout(seconds: u32) -> String {
        match seconds {
            60 => "1 minute".to_string(),
            s if s >= 60 && s % 60 == 0 => format!("{} minutes", s / 60),
            s => format!("{s} seconds"),
        }
    }
    pub const IMAGES: &str = "In a backup, keep images as";
    pub const IMAGES_BODY: &str = "Images built on this PC are always kept in full.";
    pub const IMAGES_REFERENCE: &str = "Reference only";
    pub const IMAGES_FULL: &str = "Full copy";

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
    pub const IN_USE_WAIT: &str = "Wait up to 30 min, then skip";
    pub const IN_USE_STOP: &str = "Stop it anyway";
    pub const IN_USE_SKIP: &str = "Skip this run";
    pub const RESTART: &str = "Start it again afterwards";
    pub const RESTART_BODY: &str = "Only if it was running before the backup.";

    pub const CARD_STAGING: &str = "Staging folder";
    pub const STAGING_CHANGE: &str = "Change…";
    pub const STAGING_DEFAULT: &str = "The default folder, in this account's cache";
    pub const STAGING_BODY: &str = "Whole-distribution exports and full image copies are written here first, backed up, then deleted. It needs room for the largest one.";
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
        "Off keeps the last export, which makes the next run faster to compare.";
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
