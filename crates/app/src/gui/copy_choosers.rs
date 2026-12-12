//! The words of the two choosers and of the job editor's sub-navigation
//! (`design/redesign/sections/SECTIONS_SPEC.md` §11 and §12).
//!
//! Kept apart from [`copy`](super::copy) for the reason
//! [`copy_sections`](super::copy_sections) gives: these screens were written
//! together, from one document, and their words are easier to check against
//! it in one place. The voice rules are the same. `design/COPY.md`
//! §"Choosers and the job editor" lists them.

/// "What do you want to back up?" (S15).
pub mod new_job {
    pub const TITLE: &str = "New job";
    pub const HEADING: &str = "What do you want to back up?";
    pub const LEAD: &str =
        "One job backs up one kind of thing. You can make as many jobs as you like.";

    /// The three steps in the page's header.
    pub const STEPS: [&str; 3] = ["What", "Choose and include", "Where and when"];

    pub const GROUP_FILES: &str = "Files on this PC";
    pub const GROUP_CONTAINERS: &str = "Containers";
    pub const GROUP_WSL: &str = "WSL";

    /// `Containers · Docker on desktop-linux`.
    pub fn group_containers(context: &str) -> String {
        format!("Containers · Docker on {context}")
    }

    pub const FOLDERS: &str = "Folders";
    pub const FOLDERS_BODY: &str = "Any folders on this PC or an attached drive — documents, \
                                    pictures, a whole user folder.";
    pub const FOLDERS_FOUND: &str = "Nothing to set up. You pick the folders next.";

    pub const DEV: &str = "Dev workspace";
    /// Backticks set a name in mono.
    pub fn dev_body(more: usize) -> String {
        if more == 0 {
            "A folder of source code. Leaves out what can be rebuilt: `node_modules`, `target` \
             and `.venv`."
                .to_string()
        } else {
            format!(
                "A folder of source code. Leaves out what can be rebuilt: `node_modules`, \
                 `target`, `.venv` and {more} more."
            )
        }
    }
    pub fn dev_found(path: &str) -> String {
        format!("Found {path}.")
    }
    pub fn dev_found_in_job(path: &str, job: &str) -> String {
        format!("Found {path} — already in the job {job}.")
    }
    pub const DEV_NOT_FOUND: &str = "No source folder found. You pick it next.";

    pub const CONTAINERS: &str = "Docker containers";
    pub const CONTAINERS_BODY: &str = "Whole containers or a Compose project: how each is made, \
                                       its image and its volumes, in one snapshot.";
    pub fn containers_found(count: usize, running: usize) -> String {
        match count {
            0 => "No containers on this engine yet.".to_string(),
            // What was found, and no more. The line used to end "none is in
            // a job", written when no job could hold one; one can now.
            1 => format!("1 container found · {running} running."),
            n => format!("{n} containers found · {running} running."),
        }
    }

    pub const VOLUMES: &str = "Docker volumes";
    pub const VOLUMES_BODY: &str =
        "Only the data in named volumes, without the containers that use them.";
    pub fn volumes_found(count: usize) -> String {
        match count {
            0 => "No named volumes on this engine yet.".to_string(),
            1 => "1 volume found.".to_string(),
            n => format!("{n} volumes found."),
        }
    }

    pub const WSL: &str = "WSL distribution";
    pub const WSL_BODY: &str =
        "A whole Linux distribution: everything in it, exported as one file.";
    pub fn wsl_found(count: usize, running: usize) -> String {
        match count {
            0 => "WSL is installed, with no distribution yet.".to_string(),
            1 => format!("1 distribution found · {running} running."),
            n => format!("{n} distributions found · {running} running."),
        }
    }

    /// `Docker Desktop is not running — start it to choose containers.` The
    /// card is dashed and cannot be chosen; the way to start the engine is on
    /// the section's own screen and in the engine card.
    pub fn engine_off(engine: &str) -> String {
        format!("{engine} is not running — start it to choose from it.")
    }
    pub fn engine_denied(engine: &str) -> String {
        format!("{engine} is running, and this account may not talk to it.")
    }
    pub const NO_ENGINE: &str = "No Docker engine was found on this PC.";
    pub const NO_WSL: &str = "WSL is not installed on this PC.";

    pub const NOT_LISTED: &str = "Not listed here?";
    pub const NOT_LISTED_A: &str =
        "A kind appears when superbackup finds something of it on this PC. Turn ";
    pub const NOT_LISTED_WHAT_WINDOWS: &str = "Containers or WSL";
    pub const NOT_LISTED_WHAT: &str = "Containers";
    pub const NOT_LISTED_B: &str = " on by hand in ";
    pub const NOT_LISTED_SETTINGS: &str = "Settings → Containers & WSL";
    pub const NOT_LISTED_C: &str = ", or start from ";
    pub const NOT_LISTED_COPY: &str = "a copy of an existing job";
    pub const NOT_LISTED_D: &str = ".";

    // -- the right column ----------------------------------------------------

    pub const AFTER: &str = "What happens after Continue:";

    /// Title and sentence of each of the three steps, for the kinds that
    /// continue into the job editor.
    pub const FOLDERS_STEPS: [(&str, &str); 3] = [
        (
            "Choose the folders",
            "Pick them yourself, or start from Documents and Desktop, your whole user folder, or \
             superbackup's own vault.",
        ),
        ("What to leave out", "Presets for caches and build output, and patterns of your own."),
        ("Where and when", "Destinations, schedule, how long to keep."),
    ];
    pub const DEV_STEPS: [(&str, &str); 3] = [
        ("Check the folder", "The one found here is filled in. Change it or add others."),
        (
            "What to leave out",
            "The developer presets are already ticked. Untick any you want kept.",
        ),
        ("Where and when", "Destinations, schedule, how long to keep."),
    ];

    /// The same for the kinds that continue into a sheet. Nothing is made
    /// until the sheet's last button.
    pub const CONTAINERS_STEPS: [(&str, &str); 2] = [
        (
            "Choose and include",
            "Which containers or projects, what is kept of each, and what happens to them during \
             the copy. What a run would stop, and for how long, is shown before a job is made.",
        ),
        ("Where and when", "An encrypted destination and a schedule."),
    ];
    pub const VOLUMES_STEPS: [(&str, &str); 2] = [
        (
            "Choose the volumes",
            "Tick the ones to copy. How much room a run needs is shown before a job is made.",
        ),
        ("Where and when", "An encrypted destination and a schedule."),
    ];
    pub const WSL_STEPS: [(&str, &str); 2] = [
        (
            "Choose the distribution",
            "It is exported whole, which stops it. What a run would do, and for how long it would \
             be stopped, is shown before a job is made.",
        ),
        ("Where and when", "An encrypted destination and a schedule."),
    ];

    pub fn found_on(context: &str) -> String {
        format!("Found on {context}")
    }
    pub const FOUND_WSL: &str = "Found in WSL";
    pub const FOUND_HERE: &str = "Found on this PC";
    pub const IN_NO_JOB: &str = "in no job";
    pub fn in_job(job: &str) -> String {
        format!("in {job}")
    }

    pub fn count_containers(n: usize) -> String {
        if n == 1 {
            "1 container".to_string()
        } else {
            format!("{n} containers")
        }
    }
    pub fn count_volumes(n: usize) -> String {
        if n == 1 {
            "1 volume".to_string()
        } else {
            format!("{n} volumes")
        }
    }
    pub fn count_distributions(n: usize) -> String {
        if n == 1 {
            "1 distribution".to_string()
        } else {
            format!("{n} distributions")
        }
    }
    pub fn count_running(n: usize) -> String {
        format!("{n} running")
    }
    pub const ROW_CONTAINERS: &str = "Containers";
    pub const ROW_COMPOSE: &str = "Compose projects";
    pub const ROW_VOLUMES: &str = "Named volumes";
    pub const ROW_DISTRIBUTIONS: &str = "Distributions";
    pub const ROW_MANAGED: &str = "Managed by other apps";
    pub const ROW_SOURCE_FOLDER: &str = "Source folder";
    pub const NOT_FOUND: &str = "not found";
}

/// The job editor with sub-navigation (S16).
pub mod job {
    pub const SOURCES: &str = "Sources";
    pub const DESTINATIONS: &str = "Destinations";
    pub const SCHEDULE: &str = "Schedule";
    pub const EXCLUSIONS: &str = "Exclusions";
    pub const RETENTION: &str = "Retention";
    pub const RETRY: &str = "Retry";

    pub const SOURCES_LEAD: &str =
        "What this job backs up, and what it is called. A Folders job backs up the folders listed \
         here.";
    pub const SOURCES_LEAD_PREPARED: &str =
        "What this job backs up, and what it is called. This job has no folders: superbackup \
         puts its contents together at each run.";
    pub const SCHEDULE_LEAD: &str = "When this job runs on its own, and when it holds back.";
    pub const RETENTION_LEAD: &str = "How long this job's snapshots are kept.";
    pub const RETRY_LEAD: &str =
        "What happens when a run cannot finish: coming back for what it missed, how long it may \
         take, how much of the connection it may use, and what runs before and after it.";

    pub const DELETE: &str = "Delete job…";

    // -- value lines ---------------------------------------------------------

    pub const NO_FOLDERS: &str = "No folders yet";
    pub fn folders(n: usize) -> String {
        if n == 1 {
            "1 folder".to_string()
        } else {
            format!("{n} folders")
        }
    }
    pub const NO_DESTINATIONS: &str = "None chosen";
    pub fn destinations_more(first: &str, second: &str, more: usize) -> String {
        format!("{first} · {second} · {more} more")
    }
    pub const NO_EXCLUSIONS: &str = "Nothing left out";
    pub fn presets(n: usize) -> String {
        if n == 1 {
            "1 preset".to_string()
        } else {
            format!("{n} presets")
        }
    }
    pub fn patterns(n: usize) -> String {
        if n == 1 {
            "1 pattern".to_string()
        } else {
            format!("{n} patterns")
        }
    }
    pub const RETENTION_PER_DESTINATION: &str = "Each destination's own";
    pub const RETENTION_NOTHING: &str = "Keeps nothing";
    pub const RETRY_OFF: &str = "No more tries";
    pub fn retry(tries: u32, minutes: u32) -> String {
        match tries {
            0 => format!("Until it works, {minutes} min apart"),
            1 => format!("1 more try, after {minutes} min"),
            n => format!("{n} more tries, {minutes} min apart"),
        }
    }

    // -- the chip in the header ----------------------------------------------

    pub const CHIP_FOLDERS: &str = "Folders";
    pub const CHIP_DEV: &str = "Dev workspace";
    pub const CHIP_VAULT: &str = "Superbackup's vault";
    pub const CHIP_KEYS: &str = "SSH keys";
    pub const CHIP_CONTAINERS: &str = "Containers";
    pub const CHIP_WSL: &str = "WSL distribution";

    // -- the bar and the question --------------------------------------------

    pub const DISCARD: &str = "Discard";
    pub const SAVE: &str = "Save changes";
    pub const SAVE_HINT: &str = "Ctrl+S";
    pub const CREATE: &str = "Create job";

    /// `1 unsaved change in ` — the section's name follows, set strong.
    pub fn unsaved_in(n: usize) -> String {
        if n == 1 {
            "1 unsaved change in ".to_string()
        } else {
            format!("{n} unsaved changes in ")
        }
    }
    pub fn unsaved_across(n: usize, sections: usize) -> String {
        format!("{n} unsaved changes in {sections} sections: ")
    }

    pub const NEW_READY: &str = "Ready to create.";
    pub const NEW_NEEDS: &str = "Before this job can be created: ";
    pub const RUN_AFTER: &str = "Run it once created";
    pub const RUN_AFTER_TIP: &str =
        "The first run copies everything; later runs copy only what changed.";

    pub const NOTHING_OPEN: &str = "No job is being made";
    pub const NOTHING_OPEN_BODY: &str = "Start one by choosing what it backs up.";

    // -- presets inside Folders (a new job only) -----------------------------

    pub const START_FROM: &str = "Start from";
    pub const PRESET_OWN: &str = "Folders I choose";
    pub const PRESET_DOCUMENTS: &str = "Documents and Desktop";
    pub const PRESET_HOME: &str = "My whole user folder";
    pub const PRESET_VAULT: &str = "Superbackup's own vault";

    // -- what changed, by field ----------------------------------------------

    pub mod changed {
        pub const NAME: &str = "the name";
        pub const DESCRIPTION: &str = "the description";
        pub const PROJECT: &str = "the project";
        pub const TAGS: &str = "the tags";
        pub const FOLDERS: &str = "the folders";
        pub const COVERS: &str = "what the job covers";
        pub const DESTINATIONS: &str = "the destinations";
        pub const ON_FAILURE: &str = "what happens when a destination fails";
        pub const SCHEDULE: &str = "the schedule";
        pub const PRESETS: &str = "the presets";
        pub const PATTERNS: &str = "your own patterns";
        pub const OPTIONS: &str = "the options";
        pub const RETENTION: &str = "how long snapshots are kept";
        pub const RETRY: &str = "the retries";
        pub const TIMEOUT: &str = "the time limit";
        pub const BANDWIDTH: &str = "the bandwidth limit";
        pub const HOOKS: &str = "the commands around a run";
    }

    pub const TIMEOUT_GROUP: &str = "How long a run may take";
    pub const WORK_HOURS_CRON_NOTE: &str = "Hourly, 08:00 to 17:00, Monday to Friday.";
}

/// "Where should backups go?" (S17).
pub mod new_destination {
    pub const HEADING: &str = "Where should backups go?";
    pub const LEAD: &str =
        "Everything is encrypted before it leaves this PC, except a plain copy of the files, which says so. A job can send to several.";
    pub const BEFORE: &str = "Before you start";

    pub const GROUP_PC: &str = "On this PC";
    pub const GROUP_PC_TAG: &str = "Fast, and yours.";
    pub const GROUP_CLOUD: &str = "Cloud drive";
    pub const GROUP_CLOUD_TAG: &str = "A drive you already pay for.";
    pub const GROUP_OBJECT: &str = "Object storage";
    pub const GROUP_OBJECT_TAG: &str = "Built for backups; pay for what you use.";
    pub const GROUP_SECOND: &str = "Second copy";
    pub const GROUP_SECOND_TAG: &str = "For the copy that saves you.";

    pub const LOCAL: &str = "A folder on this PC or an external drive";
    pub const LOCAL_BODY: &str = "An internal disk, a USB drive or a network share.";
    pub const LOCAL_BEFORE: &str = "A folder with enough free space. Nothing to sign in to.";
    pub fn drive_free(drive: &str, free: &str) -> String {
        format!("{drive} has {free} free")
    }

    pub const ONEDRIVE: &str = "OneDrive";
    pub const ONEDRIVE_BODY: &str =
        "Written into your OneDrive folder; the OneDrive app uploads it.";
    pub const ONEDRIVE_BEFORE: &str = "OneDrive signed in on this PC.";
    pub fn onedrive_found(path: &str) -> String {
        format!("Found {path}")
    }
    pub const ONEDRIVE_NOT_FOUND: &str = "No OneDrive folder found — you can still type one";
    pub const ALREADY_A_DESTINATION: &str = "already a destination";
    pub fn free(free: &str) -> String {
        format!("{free} free")
    }

    pub const GOOGLE: &str = "Google Drive";
    pub const GOOGLE_BODY: &str =
        "Sign in with Google, or use the folder the Google Drive app keeps on this PC.";
    pub const GOOGLE_BEFORE: &str = "A Google account. Signing in opens your browser once; \
                                     superbackup can only see files it created.";
    pub const GOOGLE_SIGN_IN: &str = "Sign in with Google";
    pub const GOOGLE_APP_FOLDER: &str = "Use the Drive app's folder";
    pub const GOOGLE_APP_NOT_FOUND: &str = "Google Drive app not found — sign-in is the way here";
    pub fn google_app_found(path: &str) -> String {
        format!("Google Drive app found at {path}")
    }
    pub fn google_account_saved(n: usize) -> String {
        if n == 1 {
            "1 Google account already signed in".to_string()
        } else {
            format!("{n} Google accounts already signed in")
        }
    }

    pub const S3: &str = "S3-compatible storage";
    pub const S3_BODY: &str = "A bucket at any provider that speaks S3.";
    pub const S3_BEFORE: &str = "An access key and secret from the provider, and a bucket (or \
                                 permission to create one).";
    pub const S3_OTHER: &str = "Other…";
    pub fn s3_saved(provider: &str, used_by: usize) -> String {
        match used_by {
            0 => format!("Saved provider: {provider} — no destination uses it yet"),
            1 => format!("Saved provider: {provider} — 1 destination uses it"),
            n => format!("Saved provider: {provider} — {n} destinations use it"),
        }
    }
    pub fn s3_saved_many(n: usize) -> String {
        format!("{n} saved providers")
    }
    pub const S3_NONE_SAVED: &str = "No provider saved yet — you add one on the way";

    pub const COPY: &str = "A copy of another destination";
    pub const COPY_BODY: &str = "Keeps an identical second copy of a destination you already \
                                 have, brought up to date after each backup.";
    pub const COPY_BEFORE: &str =
        "An existing destination to copy from, and any of the kinds above to copy to.";
    pub fn copy_have(names: &str, n: usize) -> String {
        if n == 1 {
            format!("You have 1 destination that can be copied: {names}")
        } else {
            format!("You have {n} destinations that can be copied: {names}")
        }
    }
    pub const COPY_NONE: &str = "Add a first destination to copy it";
    pub const COPY_TO: &str =
        "Then choose where the copy goes — any kind below except a plain copy of the files.";
    pub fn copy_banner(source: &str) -> String {
        format!("The next destination you make will be a copy of {source}.")
    }
    pub const COPY_CANCEL: &str = "Not a copy";

    pub const MIRROR: &str = "A plain copy of the files";
    pub const MIRROR_BODY: &str = "The files as they are, in a folder you can open without \
                                   superbackup. Only the latest state of each.";
    pub const MIRROR_BEFORE: &str = "A folder with room for everything the job covers.";
    pub const MIRROR_WARNING: &str = "The one kind that is not encrypted, and it keeps no history";

    // -- the right column ----------------------------------------------------

    pub const HAVE: &str = "You already have";
    pub const HAVE_NONE: &str = "No destination yet. The first one is where every job starts.";
    pub const KIND_PC: &str = "On this PC";
    pub const KIND_CLOUD: &str = "Cloud drive";
    pub const KIND_OBJECT: &str = "Object storage";
    pub const KIND_MIRROR: &str = "Plain copy";
    pub fn copy_of(source: &str) -> String {
        format!("copy of {source}")
    }
    pub const VERIFIED: &str = "Verified";
    pub const NOT_VERIFIED: &str = "Not verified";
    pub const OFF: &str = "Off";

    pub const ADVICE_CLOUD: &str = "Both of your copies are in the cloud.";
    pub const ADVICE_CLOUD_ALL: &str = "All of your copies are in the cloud.";
    pub const ADVICE_CLOUD_ONE: &str = "Your only copy is in the cloud.";
    pub const ADVICE_CLOUD_BODY: &str = " A folder on a second disk or an external drive makes \
                                         restores fast and works with no internet.";
    pub const ADVICE_LOCAL: &str = "Everything is on this PC";
    pub const ADVICE_LOCAL_BODY: &str = " — add a copy somewhere else.";
    pub const ADVICE_GOOD: &str = "One copy on this PC and one elsewhere";
    pub const ADVICE_GOOD_BODY: &str = " — that is the set-up to have.";
    pub const ADVICE_FIRST: &str = "Two copies in two places";
    pub const ADVICE_FIRST_BODY: &str =
        " is the set-up to aim for: one on this PC for fast restores, one somewhere else.";

    pub const PROVIDERS_NOTE: &str = "Storage providers — saved access keys such as StorJ — are \
                                      now a tab inside Destinations.";

    // -- in the editor that follows ------------------------------------------

    pub const CHANGE_KIND: &str = "Choose another kind";
    pub const NOTHING_OPEN: &str = "No destination is being made";
    pub const NOTHING_OPEN_BODY: &str = "Start one by choosing where backups should go.";

    /// What the Name field suggests, by kind.
    pub const NAME_LOCAL: &str = "External drive";
    pub const NAME_ONEDRIVE: &str = "OneDrive";
    pub const NAME_S3: &str = "Offsite bucket";
    pub const NAME_MIRROR: &str = "Plain copy";
    pub const NAME_GOOGLE: &str = "Google Drive";
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing here may say that something is unfinished: a kind that cannot
    /// be used is not offered, and a kind that is offered leads somewhere.
    #[test]
    fn nothing_apologises_for_being_unfinished() {
        let text = include_str!("copy_choosers.rs");
        let (words, _tests) = text.split_once("#[cfg(test)]").unwrap();
        let lower = words.to_lowercase();
        for banned in ["not wired", "coming soon", "not yet available", "not implemented"] {
            assert!(!lower.contains(banned), "the words say {banned:?}");
        }
    }

    #[test]
    fn counts_agree_with_their_nouns() {
        assert_eq!(job::folders(1), "1 folder");
        assert_eq!(job::folders(3), "3 folders");
        assert_eq!(job::presets(12), "12 presets");
        assert_eq!(job::retry(2, 10), "2 more tries, 10 min apart");
        assert_eq!(job::retry(1, 30), "1 more try, after 30 min");
        assert_eq!(new_job::count_containers(1), "1 container");
        assert_eq!(
            new_destination::s3_saved("StorJ", 1),
            "Saved provider: StorJ — 1 destination uses it"
        );
    }
}
