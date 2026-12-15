# superbackup — Copy Deck

Version 1.0 · Every user-facing string in the application.

## How to use this file

- Keys are stable identifiers. They map to `const` items in
  `crates/app/src/copy.rs`, grouped by the module comments below.
- `{placeholders}` are substituted at runtime. Their types are noted where it is
  not obvious.
- Strings are shown in fenced blocks as `key = "value"` so they can be pasted
  and mechanically converted.
- Multi-line strings use `"""…"""`; the line breaks are literal paragraph
  breaks.

## Voice rules (enforced across this file)

1. **Plain English.** No "utilise", no "leverage", no "initialise". A backup is
   a backup, a folder is a folder.
2. **No exclamation marks.** Anywhere. Not in success messages, not in errors.
3. **Never blame the user.** Not "you entered an invalid path" but "that folder
   could not be found". The subject of a failure sentence is the thing, not the
   person.
4. **Say what happened, then what to do.** Errors are two clauses, in that
   order.
5. **Sentence case** for every label, button, heading and column header.
6. **Second person** for instructions ("Choose a folder"), **third person** for
   state ("The vault is locked").
7. **No jargon on the surface, exact terms in the detail.** "Skips build output"
   on the toggle; `DYNAMIC-2M-BUZHASH` in the field beside it.
8. **Numbers are specific.** "Kept for 14 days", not "kept for a while".
9. **No apologies.** "Sorry" appears nowhere in this file.
10. **British-neutral spelling**, matching the codebase (`normalise`,
    `behaviour`), except where a term is a proper noun or a `kopia` identifier.

---

## 1. Application-wide

```
app.name                  = "superbackup"
app.tagline               = "Backups for machines full of code."
app.window_title          = "superbackup — {health}"
app.window_title_running  = "superbackup — Backing up {job} ({percent}%)"

action.save               = "Save"
action.save_changes       = "Save changes"
action.cancel             = "Cancel"
action.back               = "Back"
action.continue           = "Continue"
action.done               = "Done"
action.close              = "Close"
action.delete             = "Delete"
action.remove             = "Remove"
action.edit               = "Edit"
action.duplicate          = "Duplicate"
action.add                = "Add"
action.browse             = "Browse…"
action.open_folder        = "Open folder"
action.copy               = "Copy"
action.copied             = "Copied"
action.retry              = "Retry"
action.verify             = "Verify"
action.verify_now         = "Verify now"
action.test_connection    = "Test connection"
action.run_now            = "Run now"
action.back_up_now        = "Back up now"
action.stop               = "Stop"
action.enable             = "Enable"
action.disable            = "Disable"
action.unlock             = "Unlock"
action.lock_now           = "Lock now"
action.show_details       = "Show technical details"
action.hide_details       = "Hide technical details"
action.copy_details       = "Copy details"
action.clear_filters      = "Clear filters"
action.learn_more         = "Learn more"

state.never               = "Never"
state.none                = "— none —"
state.unknown             = "Unknown"
state.calculating         = "Calculating…"
state.estimating          = "Estimating…"
state.loading             = "Loading…"
```

### 1.1 Status vocabulary

These mirror `RunStatus::title()` and `Health::title()` exactly. The GUI reads
them from the core rather than redefining them; they are listed here so writers
can see the full vocabulary in one place.

```
health.idle               = "Up to date"
health.running            = "Backing up"
health.attention          = "Needs attention"
health.paused             = "Paused"
health.failed             = "Backup failed"

run.queued                = "Queued"
run.preparing             = "Preparing"
run.running               = "Running"
run.finalising            = "Finalising"
run.succeeded             = "Succeeded"
run.warnings              = "Completed with warnings"
run.failed                = "Failed"
run.cancelled             = "Cancelled"
run.skipped               = "Skipped"

badge.warnings_short      = "Warnings"
badge.never_run           = "Never run"
badge.disabled            = "Disabled"

trigger.schedule          = "Schedule"
trigger.manual            = "Manual"
trigger.cli               = "Command line"
trigger.file_change       = "File change"
trigger.catch_up          = "Catch-up"
trigger.retry             = "Retry"

kind.local_repository     = "Local repository"
kind.onedrive             = "OneDrive repository"
kind.s3                   = "S3 bucket"
kind.mirror               = "Folder mirror"
```

---

## 2. Onboarding

### O-1 Welcome

```
onboarding.welcome.title      = "Welcome to superbackup"
onboarding.welcome.body       = "Set up encrypted, scheduled backups of the folders you work in. This takes about two minutes."

onboarding.welcome.f1.title   = "One job, many copies"
onboarding.welcome.f1.body    = "Send the same folders to a fast local disk, a folder you already sync, and offsite storage."
onboarding.welcome.f2.title   = "Skips what you can rebuild"
onboarding.welcome.f2.body    = "node_modules, build output and caches are left out, so backups stay small and finish quickly."
onboarding.welcome.f3.title   = "Encrypted before it leaves"
onboarding.welcome.f3.body    = "Everything is encrypted on this machine. Storage providers only ever see ciphertext."

onboarding.welcome.kopia      = "superbackup runs Kopia, an open-source backup engine. See kopia.io."
```

### O-2 Master passphrase

```
onboarding.pass.title         = "Create your master passphrase"
onboarding.pass.lead          = "This passphrase unlocks the vault that holds your repository encryption keys and storage keys. You will type it when you start superbackup, and when a backup needs to run unattended."
onboarding.pass.not_repo      = "This is not the passphrase of any single backup repository. It is the one that protects all of them."

onboarding.pass.field         = "Master passphrase"
onboarding.pass.confirm       = "Confirm passphrase"
onboarding.pass.suggest       = "Suggest a passphrase"
onboarding.pass.suggested     = "A six-word passphrase has been filled in. Save it before you continue."

onboarding.pass.req_length    = "At least 12 characters"
onboarding.pass.req_unique    = "Not a password you use anywhere else"
onboarding.pass.req_words     = "Four or more words is stronger than a short mix of symbols"

strength.too_weak             = "Too weak"
strength.weak                 = "Weak"
strength.good                 = "Good"
strength.strong               = "Strong"
strength.label                = "Passphrase strength: {level}"
```

### O-3 There is no recovery

```
onboarding.norecovery.title   = "There is no way to recover this"
onboarding.norecovery.body    = """
Your master passphrase encrypts the vault on this machine. It is never sent anywhere, and it is not stored in a form anyone can read.

That means there is no reset link, no backdoor and no support address that can open your vault for you. If the passphrase is lost, the repository keys inside are lost with it, and the backups they protect cannot be read again.

Put it in a password manager now, or write it down and keep the paper somewhere you would keep a spare key.
"""
onboarding.norecovery.copy    = "Copy passphrase to clipboard"
onboarding.norecovery.copied  = "Copied. The clipboard will be cleared in 60 seconds."
onboarding.norecovery.save    = "Save a recovery sheet…"
onboarding.norecovery.save_note = "The recovery sheet is a plain text file. Anyone who can read the file can read the passphrase."
onboarding.norecovery.ack     = "I have stored my master passphrase somewhere I can get to it. If I lose it, my backups cannot be recovered."
onboarding.weak_ack           = "I understand this passphrase is weak and I want to use it anyway."
```

### O-4 Scan

```
onboarding.scan.title         = "Checking this machine"
onboarding.scan.lead          = "Looking for the pieces superbackup can use."

onboarding.kopia.found        = "Kopia {version}"
onboarding.kopia.missing      = "Kopia was not found"
onboarding.kopia.missing_body = "superbackup uses Kopia to write and read backups. You can download a tested build now, or point superbackup at a copy you already have."
onboarding.kopia.download     = "Download Kopia"
onboarding.kopia.choose       = "Choose a file…"
onboarding.kopia.downloading  = "Downloading Kopia {version}…"
onboarding.kopia.verify       = "Checking the download…"
onboarding.kopia.skip_note    = "You can set this up later. Backups will not run until Kopia is available."

onboarding.onedrive.found     = "OneDrive — {account}"
onboarding.onedrive.create    = "Create a OneDrive destination here"
onboarding.onedrive.explain   = "A repository is a small number of large files, not the millions of small ones that make OneDrive struggle. superbackup also marks the folder so OneDrive keeps it on this disk instead of turning it into an online-only placeholder."
onboarding.onedrive.none      = "No OneDrive folder was found. That is fine — you can back up to a local disk or to object storage instead."

onboarding.disk.ok            = "{free} free on {drive}"
onboarding.disk.low           = "Only {free} free on {drive}. A first backup of a development folder is often several gigabytes."
```

### O-5 First job

```
onboarding.job.title          = "Your first backup job"
onboarding.job.lead           = "Pick a starting point. You can change everything afterwards."

template.dev.title            = "Development folder"
template.dev.body             = "Your code, without the parts that rebuild themselves."
template.dev.detail           = "Skips node_modules, build output, caches and virtualenvs. Applies 10 exclusion presets."
template.dev.eyebrow          = "Recommended for developers"
template.docs.title           = "Documents and desktop"
template.docs.body            = "The folders most people lose first."
template.docs.detail          = "Skips operating-system junk files and temporary files."
template.home.title           = "Whole user folder"
template.home.body            = "Everything under your home folder."
template.home.detail          = "Skips build output, caches and virtual machine images. Expect a large first run."
template.blank.title          = "Start from scratch"
template.blank.body           = "Choose the folders yourself."
template.blank.detail         = "No exclusions and no schedule until you add them."

onboarding.job.sources        = "Folders to back up"
onboarding.job.destinations   = "Where to keep the copies"
onboarding.job.later          = "Object storage such as StorJ or S3 can be added later, in Destinations."
onboarding.job.derived        = "The repository encryption key is worked out from your master passphrase, so there is only one secret to keep safe."
onboarding.job.derived_change = "Change…"
onboarding.job.name           = "Job name"
onboarding.job.review         = "Ready to create"
onboarding.job.estimate       = "About {size} in {files} files after exclusions"
onboarding.job.estimate_none  = "Size could not be estimated. The job will still work."
```

### O-6 Keep it running

```
onboarding.run.title          = "Keep it running"
onboarding.run.lead           = "Backups only help if they happen without you thinking about them."

onboarding.autostart.title    = "Start superbackup when I sign in"
onboarding.autostart.body     = "superbackup sits in the tray and runs your schedules."
onboarding.minimised.title    = "Start minimised to the tray"
onboarding.minimised.body     = "No window on sign-in. The tray icon shows the current state."

onboarding.service.title      = "Install the background service"
onboarding.service.body       = "The service runs backups even when nobody is signed in. To do that it needs the master passphrase without a person to type it, which means storing the key in this computer's credential store."
onboarding.service.keychain   = "Store the vault key in {keychain_name}"
onboarding.service.keychain_warn = "Anything that can run programs as you can then ask the credential store for the key."
onboarding.service.elevate    = "Installing the service asks for administrator permission."
onboarding.service.declined   = "The service was not installed. Backups will run while you are signed in."
```

### O-7 Done

```
onboarding.done.title         = "You are set up"
onboarding.done.summary       = "{jobs} · {destinations} · Next run {next}"
onboarding.done.tray          = "superbackup now lives in the tray. Closing the window does not stop backups — use Quit in the tray menu for that."
onboarding.done.primary       = "Back up now"
onboarding.done.secondary     = "Go to dashboard"
```

### Onboarding edge cases

```
onboarding.resume             = "Your master passphrase is already set. Continuing where you left off."
onboarding.orphan.title       = "The configuration is here, but the vault is missing"
onboarding.orphan.body        = "config.json refers to stored keys and passphrases that cannot be found. Restoring config.sbvault from a backup keeps everything as it was. Starting over keeps your jobs but needs every credential entered again."
onboarding.orphan.restore     = "Restore config.sbvault from a backup"
onboarding.orphan.startover   = "Start over and re-enter every credential"
onboarding.remote.found       = "Remote configuration found"
onboarding.remote.body        = "A shared configuration is set up at {url}. Pulling it brings this machine's jobs and destinations in line with it."
```

---

## 3. Vault and locking

```
vault.unlocked                = "Unlocked"
vault.locked                  = "Locked"
vault.locked_sub              = "Schedules are blocked"
vault.locks_in                = "Locks in {duration}"
vault.lock_menu.lock          = "Lock now"
vault.lock_menu.change        = "Change master passphrase…"
vault.lock_menu.settings      = "Auto-lock settings…"

vault.banner.title            = "The vault is locked"
vault.banner.body             = "Scheduled backups will not start, and destinations cannot be reached, until it is unlocked."
vault.banner.action           = "Unlock"

vault.unlock.title            = "Unlock superbackup"
vault.unlock.body             = "Your master passphrase decrypts the repository encryption keys and storage keys needed to run backups."
vault.unlock.field            = "Master passphrase"
vault.unlock.remember         = "Remember until I sign out"
vault.unlock.button           = "Unlock"
vault.unlock.busy             = "Unlocking…"
vault.unlock.wrong            = "That passphrase did not open the vault. Passphrases are case sensitive."
vault.unlock.no_recovery      = "There is no way to recover a lost master passphrase. If you have a recovery sheet, this is the moment for it."
vault.unlocked_toast          = "Vault unlocked"
vault.locked_toast            = "Vault locked"

vault.autolock.warning        = "superbackup will lock in one minute."
vault.autolock.stay           = "Stay unlocked"

locked.action_blocked         = "Unlock the vault to use this."
locked.inline.prompt          = "Unlock to enter credentials"
locked.restore.title          = "Unlock to browse your backups"
locked.restore.body           = "Listing snapshots needs the repository encryption key, which is kept in the vault."
locked.next_run               = "blocked while locked"
locked.paused_next_run        = "blocked while paused"
```

---

## 4. Empty states

```
empty.jobs.title              = "No backup jobs yet"
empty.jobs.body               = "A job is a set of folders, a schedule, and the places the copies go."
empty.jobs.primary            = "Create your first job"
empty.jobs.secondary          = "Import from another machine…"

empty.jobs.filtered.title     = "No jobs match those filters"
empty.jobs.filtered.body      = "Try a different search term, or clear the filters to see all {count} jobs."

empty.sources.title           = "No folders yet"
empty.sources.body            = "Add the folders this job should back up. You can drop folders onto the window as well."
empty.sources.primary         = "Add folder…"

empty.destinations.title      = "No destinations yet"
empty.destinations.body       = "A destination is a place backups are written to: a local disk, a folder you already sync, or object storage."
empty.destinations.primary    = "Add a destination"
empty.destinations.secondary  = "Learn about the kinds"

empty.destinations.injob.title = "This job has nowhere to go"
empty.destinations.injob.body = "Add a destination first, then choose it here."

empty.providers.title         = "No storage providers yet"
empty.providers.body          = "A provider holds what it takes to reach an account: the endpoint and keys of an object-storage account, or a Google sign-in. Define it once and reuse it for every destination. Local disks and synced folders do not need one."
empty.providers.primary       = "Add a storage provider"

empty.activity.title          = "Nothing has run yet"
empty.activity.body           = "Runs appear here as soon as a job starts, whether it was scheduled or you started it yourself."
empty.activity.primary        = "Back up now"

empty.activity.filtered.title = "No runs match those filters"
empty.activity.filtered.body  = "superbackup keeps the last 200 runs. Older activity is in the event log."

empty.events.title            = "No events recorded"
empty.events.body             = "Events are written as things happen: jobs starting, repositories being created, the vault being unlocked."

empty.restore.no_destinations.title = "Nothing to restore from yet"
empty.restore.no_destinations.body  = "Restoring needs a repository destination. Folder mirrors can be opened directly in your file manager instead."
empty.restore.no_destinations.primary = "Add a destination"

empty.restore.no_snapshots.title = "No snapshots yet"
empty.restore.no_snapshots.body  = "Once a job has run successfully, its snapshots appear here and you can browse them file by file."
empty.restore.no_snapshots.primary = "Back up now"

empty.restore.mirrors_only.title = "Your destinations are folder mirrors"
empty.restore.mirrors_only.body  = "A mirror is a plain copy of your files. Open the folder and copy what you need — there is no snapshot history to browse."

empty.snapshot.dir.title      = "This folder was empty in this snapshot"
empty.snapshot.dir.body       = "Try an earlier snapshot from the picker above."

empty.vault_backups.title     = "No vault backups yet"
empty.vault_backups.body      = "A copy of the vault is written here before every change to it."
```

---

## 5. Dashboard

```
dash.health.label             = "Overall health"
dash.health.idle.last         = "Last backup {relative}"
dash.health.idle.never        = "No backups yet"
dash.health.running           = "{count} running"
dash.health.paused_until      = "Paused until {time}"
dash.health.paused_forever    = "Paused until you resume"
dash.health.paused_reason     = "Paused until {time} — {reason}"
dash.health.failed            = "{job} failed {relative}"
dash.health.failed_more       = "{job} failed {relative}, and {count} others"
dash.health.att.locked        = "The vault is locked"
dash.health.att.kopia         = "Kopia was not found"
dash.health.att.stale         = "{count} jobs have not succeeded for {days} days"
dash.health.att.unverified    = "{count} destinations have never been verified"

dash.next.label               = "Next scheduled run"
dash.next.none                = "Not scheduled"
dash.next.none_action         = "Set up a schedule"
dash.next.value               = "{job} · {absolute}"

dash.week.label               = "Last 7 days"
dash.week.summary             = "{runs} runs, {failed} failed"
dash.week.day_tooltip         = "{date}: {succeeded} succeeded, {warned} with warnings, {failed} failed"
dash.week.none                = "Nothing has run in the last 7 days"

dash.running.title            = "Running now"
dash.running.stop_all         = "Stop all"
dash.running.started          = "Started {relative} · triggered by {trigger}"
dash.running.counts           = "{files_done} of {files_total} files · {bytes_done} of {bytes_total} · {rate}/s"
dash.running.counts_partial   = "{files_done} files · {bytes_done} · {rate}/s"
dash.running.eta              = "~{duration} left"
dash.running.scanning         = "Scanning {path}"
dash.running.cached_tooltip   = "{count} files unchanged since the last run"
dash.running.skipped          = "{count} files skipped"

dash.jobs.title               = "Jobs"
dash.jobs.run_all             = "Run all now"
dash.jobs.disable_all         = "Disable all jobs"
dash.jobs.new                 = "New job…"

card.meta.succeeded           = "Last run {relative} · {duration} · {bytes} uploaded"
card.meta.warnings            = "Last run {relative} · {duration} · {skipped} files skipped"
card.meta.failed              = "Failed {relative} · {ordinal} failure in a row"
card.meta.failed_first        = "Failed {relative}"
card.meta.running             = "Started {relative} · {trigger}"
card.meta.queued              = "Queued behind {job}"
card.meta.never               = "Never run · {sources} folders · next run {relative}"
card.meta.never_manual        = "Never run · {sources} folders · runs only when you ask"
card.meta.disabled            = "Disabled · last result {status} {relative}"
card.meta.stale               = "Last success {relative}"
card.action.view_error        = "View error"
```

---

## 6. Jobs

```
jobs.title                    = "Jobs"
jobs.new                      = "New job"
jobs.search                   = "Search jobs"
jobs.group_by                 = "Group by"
jobs.group.none               = "None"
jobs.group.project            = "Project"
jobs.group.schedule           = "Schedule"
jobs.filter                   = "Filter"
jobs.filter.all               = "All"
jobs.filter.enabled           = "Enabled"
jobs.filter.disabled          = "Disabled"
jobs.filter.failing           = "Failing"
jobs.filter.stale             = "Not backed up recently"
jobs.ungrouped                = "Ungrouped"
jobs.run_group                = "Run group"
jobs.selected                 = "{count} selected"

preview.action                = "Preview"
preview.title                 = "Preview of {job}"
preview.tooltip               = "See what this job would copy, without copying anything"
preview.nothing_written       = "Nothing was written. This was a rehearsal."
preview.nothing_written.body  = "No file was copied, no snapshot was created and nothing was deleted at any destination. The figures below are what a real run would have produced."
preview.running               = "Working out what would be copied..."
preview.started               = "Working out what \"{job}\" would copy. Nothing is being written."
preview.empty                 = "Run a preview and the result appears here, one card per destination."
preview.per_destination       = "One card per destination. superbackup never adds these together: a job that reached two destinations out of three has not backed up."
preview.files                 = "Files"
preview.total_size            = "Total size"
preview.would_copy            = "Would be copied"
preview.unchanged             = "Already up to date"
preview.unknown_split         = "kopia estimates the whole source and does not say how much of it is already stored, so the new-versus-unchanged split is not available for a repository."
preview.no_paths              = "Individual paths are not available"
preview.no_paths.repo         = "`kopia snapshot estimate` reports totals only; it does not list the files it counted."
preview.no_paths.mirror       = "The mirror rehearsal counts every file as it walks the tree but does not keep the list, so there is nothing to show."
preview.not_rehearsable       = "This destination could not be rehearsed"
preview.and_more              = "and {count} more"
preview.rerun                 = "Preview again"
preview.run_for_real          = "Back up now"

col.status                    = "Status"
col.name                      = "Name"
col.sources                   = "Folders"
col.destinations              = "Destinations"
col.schedule                  = "Schedule"
col.last_run                  = "Last run"
col.next_run                  = "Next run"
col.uploaded                  = "Uploaded"
col.location                  = "Location"
col.used_by                   = "Used by"
col.size                      = "Size"
col.last_verified             = "Last verified"
col.endpoint                  = "Endpoint"
col.started                   = "Started"
col.job                       = "Job"
col.trigger                   = "Started by"
col.duration                  = "Duration"
col.severity                  = "Severity"
col.time                      = "Time"
col.event                     = "Event"
col.message                   = "Message"
col.modified                  = "Modified"
col.when                      = "When"
col.files                     = "Files"
col.id                        = "Id"
```

### Job editor

```
job.tab.sources               = "Folders"
job.tab.destinations          = "Destinations"
job.tab.schedule              = "Schedule"
job.tab.exclusions            = "Exclusions"
job.tab.advanced              = "Advanced"

job.name                      = "Name"
job.name.placeholder          = "Dev code"
job.description               = "Description"
job.description.placeholder   = "What this job is for"
job.project                   = "Project"
job.project.new               = "New project…"
job.tags                      = "Tags"
job.tags.placeholder          = "Add a tag"

job.sources.title             = "Folders to back up"
job.sources.add               = "Add folder…"
job.sources.hint              = "Everything under each folder is included, minus your exclusions. You can also drop folders onto this window."
job.sources.follow_symlinks   = "Follow symbolic links"
job.sources.follow_tooltip    = "Off by default. Following links out of the folder is how a backup of one project quietly grows to cover the whole disk."
job.sources.one_filesystem    = "Stay on one filesystem"
job.sources.one_fs_tooltip    = "Do not cross into mounted drives or network shares found inside this folder."
job.sources.missing           = "This folder is not there at the moment. The job will skip it and record a warning."
job.sources.dup               = "That folder is already in this job."
job.sources.child             = "That folder is already covered by {parent}."
job.sources.parent            = "{path} contains {count} folders already in this job. Replace them with the parent folder?"
job.sources.parent_replace    = "Replace them"

job.dest.title                = "Send this backup to"
job.dest.lead                 = "Every destination you tick receives a complete copy. A failure at one does not stop the others."
job.dest.new                  = "New destination…"
job.dest.verified             = "Verified {relative}"
job.dest.never_verified       = "Never verified"
job.dest.unreachable          = "Unreachable"
job.dest.disabled_row         = "This destination is switched off, so jobs skip it."
job.dest.disabled_enable      = "Enable in Destinations"
job.dest.continue_on_error    = "Keep going to the other destinations"
job.dest.continue_body        = "With this off, the first destination that fails stops the run and the rest are recorded as cancelled."
job.dest.mixed_warning        = "This job writes to both a repository and a folder mirror. Mirrors hold one plain copy with no history, so retention and encryption settings do not apply to them."
job.err.no_destinations       = "Choose at least one destination. A job with nowhere to write cannot run."

job.schedule.manual           = "Manual only"
job.schedule.manual_body      = "Runs when you ask, or when the command line asks."
job.schedule.interval         = "Every so often"
job.schedule.interval_unit    = "minutes"
job.schedule.interval_warn    = "Running more often than every 15 minutes keeps the disk busy on large folders."
job.schedule.daily            = "Daily at"
job.schedule.weekly           = "Weekly on"
job.schedule.add_time         = "Add time…"
job.schedule.cron             = "Cron expression"
job.schedule.cron_help        = "Cron help"
job.schedule.cron_next        = "Next five runs: {times}"
job.schedule.onchange         = "When files change"
job.schedule.debounce         = "Wait for quiet"
job.schedule.debounce_unit    = "seconds"
job.schedule.min_interval     = "At most once every"
job.schedule.min_unit         = "minutes"
job.schedule.onchange_body    = "The job runs once the folders have been quiet for the waiting period, and never more often than the minimum interval."
job.schedule.onchange_large   = "One of these folders holds more than 50,000 files. Watching a tree that size uses noticeable memory."
job.schedule.next_five        = "Next five runs: {times}"
job.schedule.next_none        = "This job runs only when you ask."

job.conditions.title          = "Run conditions"
job.conditions.metered        = "Skip when on a metered connection"
job.conditions.battery        = "Skip when on battery"
job.conditions.using_global   = "Using the global setting"
job.conditions.overriding     = "Overriding the global setting"
job.conditions.reset          = "Reset"
job.timeout                   = "Stop the run after"
job.timeout.unit              = "minutes"
job.timeout.body              = "A run stopped by its timeout is recorded as failed, because something took longer than it should have."

job.excl.title                = "Exclusions"
job.excl.lead                 = "Leaving out files you can rebuild is what keeps a developer backup small enough to finish every night."
job.excl.select_defaults      = "Select developer defaults"
job.excl.clear_all            = "Clear all"
job.excl.defaults_applied     = "Developer defaults applied: 10 presets, {patterns} patterns."
job.excl.patterns_count       = "{count} patterns"
job.excl.risky                = "Excluding this can lose work that exists nowhere else."
job.excl.gitignore            = "Use .gitignore files found in the folders"
job.excl.gitignore_body       = "Honours each repository's own ignore rules. Slower on very large trees, because every directory is checked."
job.excl.cachedir             = "Skip folders tagged with CACHEDIR.TAG"
job.excl.cachedir_body        = "A standard marker that tools use to say a folder holds only regenerable cache."
job.excl.max_size             = "Skip files larger than"
job.excl.max_size_unit        = "MB"
job.excl.max_size_body        = "Files over this size are left out of every snapshot and listed in the run's warnings."
job.excl.custom               = "Your own patterns"
job.excl.custom_body          = "One pattern per line, in .gitignore syntax, relative to each folder you back up."
job.excl.custom_placeholder   = """
/**/*.psd
/**/coverage/
secrets.local.json
"""
job.excl.show_effective       = "Show all effective patterns ({count})"
job.excl.impact               = "These rules leave out about {size} in {files} files."
job.excl.impact_none          = "These rules do not match anything in the folders you chose."
job.excl.impact_failed        = "The size of the excluded files could not be worked out."

job.bandwidth.title           = "Bandwidth"
job.bandwidth.global          = "Use the global limit"
job.bandwidth.custom          = "Set a limit for this job"
job.bandwidth.upload          = "Upload limit"
job.bandwidth.download        = "Download limit"
job.bandwidth.unit            = "kB/s"
job.bandwidth.current_global  = "Global limit: {upload} up, {download} down"
job.bandwidth.unlimited       = "unlimited"
job.bandwidth.no_window       = "The daily window is a global setting, so two jobs can never disagree about it. Set it in Settings › Bandwidth."

job.retention.title           = "Retention"
job.retention.per_dest        = "Use each destination's policy"
job.retention.custom          = "Set a policy for this job"
job.retention.latest          = "Latest"
job.retention.hourly          = "Hourly"
job.retention.daily           = "Daily"
job.retention.weekly          = "Weekly"
job.retention.monthly         = "Monthly"
job.retention.annual          = "Annual"
job.retention.maintenance     = "Run maintenance every"
job.retention.maintenance_unit = "successful runs"
job.retention.summary         = "Keeps the {latest} most recent snapshots, then {hourly} hourly, {daily} daily, {weekly} weekly, {monthly} monthly and {annual} annual snapshots."
job.retention.mirror_note     = "Retention applies to repositories. A folder mirror always holds exactly one copy."
retention.err.all_zero        = "At least one of these needs to be above zero, or every snapshot would be removed as soon as it is written."

job.hooks.title               = "Hooks"
job.hooks.before              = "Before the backup"
job.hooks.after_success       = "After a successful backup"
job.hooks.after_failure       = "After a failed backup"
job.hooks.abort               = "Cancel the backup if this command fails"
job.hooks.warning             = "Hooks run as you, with your permissions. superbackup does not restrict what they can do."
job.hooks.env                 = "Available to the command: SUPERBACKUP_JOB_NAME, SUPERBACKUP_RUN_ID, SUPERBACKUP_STATUS, SUPERBACKUP_DESTINATIONS. Each command is stopped after 120 seconds, and its output is kept with the run."

job.danger.title              = "Danger zone"
job.danger.delete             = "Delete this job"
job.danger.body               = "Deleting removes the job definition from this machine. Snapshots already written to any destination are left exactly as they are."
job.unsaved.title             = "Save your changes to {job}?"
job.unsaved.body              = "You have unsaved changes in {sections}."
job.unsaved.discard           = "Discard"
```

---

## 7. Destinations

```
dest.title                    = "Destinations"
dest.new                      = "New destination"
dest.search                   = "Search destinations"
dest.filter.kind              = "Kind"
dest.auto_found               = "Found automatically"
dest.status.ready             = "Ready"
dest.status.not_connected     = "Not connected"
dest.status.unreachable       = "Unreachable"
dest.used_by                  = "{count} jobs"
dest.used_by_none             = "Not used yet"

dest.name                     = "Name"
dest.name.placeholder         = "Local repo"
dest.kind                     = "Kind"
dest.kind.locked              = "The kind is fixed once a destination exists. Create a new destination to use a different one."
dest.enabled                  = "Enabled"
dest.enabled.body             = "A switched-off destination is skipped by every job, without failing them."

dest.folder                   = "Folder"
dest.folder.will_create       = "This folder will be created."
dest.folder.free              = "{free} free of {total}"
dest.folder.low               = "Only {free} free. A first backup of a development folder is often several gigabytes."
dest.folder.removable         = "Removable drive — backups run only while it is connected."
dest.folder.network           = "Network location — backups depend on the share being reachable."
dest.folder.found_repo        = "There is already a repository here."
dest.folder.found_repo_action = "Connect to it"

dest.onedrive.account         = "Account"
dest.onedrive.account_body    = "A label for your own benefit. superbackup does not sign in to OneDrive and does not need to."
dest.onedrive.explain         = "The backup is written as a repository: a modest number of large files rather than the millions of small ones that make OneDrive struggle. That is the whole point of putting it here."
dest.onedrive.pin             = "Keep these files on this disk"
dest.onedrive.pin_body        = "Stops OneDrive turning the repository into online-only placeholders. With this off, a restore may have to download before it can read."
dest.onedrive.redetect        = "Check for OneDrive again"

dest.s3.provider              = "Storage provider"
dest.s3.provider_new          = "New provider…"
dest.s3.provider_edit         = "Edit provider"
dest.s3.bucket                = "Bucket"
dest.s3.list_buckets          = "List buckets"
dest.s3.prefix                = "Key prefix"
dest.s3.prefix_body           = "The default contains this machine's folder name, which is what keeps several computers and several jobs apart inside one bucket."
dest.s3.full_path             = "Full path: s3://{bucket}/{prefix}"
dest.s3.prefix_normalised     = "Saved as {prefix}"
dest.s3.creds                 = "Credentials for this bucket"
dest.s3.creds.inherit         = "Use the provider's credentials"
dest.s3.creds.inherit_body    = "Uses the keys stored on {provider}."
dest.s3.creds.own             = "Use a separate key pair for this bucket"
dest.s3.creds.own_body        = "A key that only reaches this bucket limits what a leaked credential can touch."

dest.mirror.explain           = "A mirror is a plain, readable copy of the newest version of each file. There are no snapshots, no history, no deduplication and no encryption — anyone who can read the folder can read your files."
dest.mirror.prune             = "Delete files in the mirror that no longer exist in the folders"
dest.mirror.prune_body        = "With this on, deleting a file removes it from the mirror on the next run, so the mirror stops protecting you from an accidental deletion."

dest.verify.checking_path     = "Checking the path…"
dest.verify.writing           = "Writing a test file…"
dest.verify.opening           = "Opening the repository…"
dest.verify.head              = "Reaching the bucket…"
dest.verify.ok                = "Verified. Everything needed is in place."
dest.verify.ok_toast          = "{name} verified"

dest.connect.title            = "Connect to this repository"
dest.connect.body             = "There is already a repository at this location. Its passphrase is needed once, and is then kept in your vault."
dest.connect.derive           = "Work it out from my master passphrase"
dest.connect.type             = "I will type it"
dest.connect.field            = "Repository encryption key"
dest.connect.wrong            = "That passphrase did not open this repository."
dest.connect.settings_note    = "These settings were chosen when the repository was created and cannot be changed."

dest.delete.title             = "Remove {name}?"
dest.delete.body              = "This removes the destination from superbackup. The data at the destination is not touched."
dest.delete.jobs              = "{count} jobs write here and will keep running to their other destinations: {names}"
dest.delete.orphans           = "These jobs would be left with nowhere to write and will be switched off: {names}"
dest.delete.also_files        = "Also delete the repository files at {path}"
dest.delete.also_files_warn   = "Every snapshot in this repository would be gone. There is no undo."
dest.delete.confirm_name      = "Type {name} to confirm"
dest.delete.button            = "Remove destination"
dest.delete.button_files      = "Delete destination and its files"
dest.delete.s3_note           = "Objects in a bucket are not deleted from here. Remove them with your provider's tools if you want the space back."
dest.delete.copy_prefix       = "Copy the prefix"
```

### Encryption panel

```
enc.title                     = "Encryption"
enc.lead                      = "These settings are fixed when the repository is created and cannot be changed afterwards."
enc.summary                   = "Recommended settings — AES-256-GCM, BLAKE2B-256, dynamic 4 MB blocks, no error correction."
enc.change                    = "Change…"

enc.algorithm                 = "Encryption"
enc.hash                      = "Hash"
enc.splitter                  = "Block splitter"
enc.recommended               = "Recommended"

enc.hash.blake2b256           = "Default. Fast and well studied."
enc.hash.blake2b256128        = "Half-length hashes. Slightly smaller indexes, slightly higher chance of a collision."
enc.hash.blake3256            = "Fastest on modern processors. Newer than the others."
enc.hash.blake2s256           = "Tuned for 32-bit processors."
enc.hash.hmacsha256           = "Widely audited. Slower than BLAKE2."
enc.hash.hmacsha256128        = "Half-length variant of HMAC-SHA256."

enc.splitter.body             = "How files are cut into blocks before they are stored. Smaller blocks deduplicate small files better and make the index larger."
enc.splitter.suggest          = "Your folders hold a lot of small files. DYNAMIC-2M-BUZHASH deduplicates them better."
enc.splitter.suggest_action   = "Use it"

enc.ecc                       = "Add error-correcting data"
enc.ecc.body                  = "Stores extra data so a repository survives a limited amount of corruption. It costs the overhead you choose in extra storage, and it does nothing about a whole disk failing. Most worth having on optical or archival media."
enc.ecc.overhead              = "Overhead"
enc.ecc.algorithm             = "Reed-Solomon with CRC32"

enc.pass.title                = "Repository encryption key"
enc.pass.generated            = "Generate one for me"
enc.pass.generated_body       = "superbackup generates 256 random bits and keeps them in your vault. You are shown the passphrase once and asked to save it."
enc.pass.supplied             = "I will choose it"
enc.pass.supplied_body        = "Use this if you also open this repository with the kopia command line."
enc.pass.derived              = "Work it out from my master passphrase"
enc.pass.derived_body         = "Nothing extra to store. If you lose your master passphrase, this repository is lost with it."

enc.create                    = "Create repository"
enc.create.step_check         = "Checking the location"
enc.create.step_create        = "Creating the repository"
enc.create.step_store         = "Storing the passphrase in your vault"
enc.create.step_policy        = "Applying the retention policy"
enc.create.step_manifest      = "Writing the machine record"
enc.create.manifest_body      = "A small folder called _superbackup is written alongside the data, so anyone browsing this drive later can tell which computer each backup belongs to."
enc.create.failed             = "The repository was not created."
enc.create.partial            = "Some files were written at {path} before this failed. Check the folder before trying again."
enc.create.change             = "Change settings"
```

### Write this down

```
repo.writedown.title          = "Write this down now"
repo.writedown.body           = """
This passphrase opens the repository at {location}. It is stored in your vault, so you will not normally be asked for it.

You will need it if you ever restore on a different computer, or if your vault is lost.
"""
repo.writedown.grouping       = "The passphrase is shown in groups only to make it easier to copy. The spaces are not part of it."
repo.writedown.copy           = "Copy"
repo.writedown.copied         = "Copied. The clipboard will be cleared in 60 seconds."
repo.writedown.save           = "Save to a file…"
repo.writedown.save_note      = "The file is plain text. Treat it the way you would treat the passphrase."
repo.writedown.print          = "Print…"
repo.writedown.ack            = "I have saved this passphrase somewhere safe."
repo.writedown.escape         = "If you skip this, the passphrase can still be exported later from Settings › Security, using your master passphrase."
repo.pass.cannot_show         = "It cannot be shown again."
repo.pass.stored              = "Generated, stored in your vault"
repo.pass.derived             = "Worked out from your master passphrase"
repo.pass.supplied            = "Chosen by you, stored in your vault"
```

---

## 8. Storage providers

```
prov.title                    = "Storage providers"
prov.new                      = "Add a storage provider"
prov.search                   = "Search providers"
prov.used_by                  = "{count} destinations"
prov.used_by_none             = "Not used yet"
prov.no_tls                   = "This provider is set to plain HTTP."

prov.name                     = "Name"
prov.name.placeholder         = "StorJ eu-1 (personal)"
prov.notes                    = "Notes"
prov.notes.body               = "What this account is for, so it still makes sense in a year."
prov.type                     = "Provider type"
prov.type.filled              = "Endpoint and region filled in for {flavour}. Change them if your account differs."
prov.endpoint                 = "Endpoint"
prov.endpoint.parsed          = "{scheme}://{host} — TLS {tls_state}, port {port}"
prov.region                   = "Region"
prov.region.required          = "Required for this provider."
prov.region.optional          = "Optional for this provider."
prov.tls                      = "Use TLS"
prov.tls.off_warning          = "Without TLS, your keys and your data travel unencrypted. Reasonable only for a server on this machine or your own network."
prov.path_style               = "Path-style addressing"
prov.path_style.body          = "Required by MinIO and some gateways. StorJ and Amazon S3 accept the default."
prov.path_style.from_flavour  = "Set automatically for {flavour}."

prov.creds.title              = "Credentials"
prov.access_key               = "Access key ID"
prov.secret_key               = "Secret access key"
prov.session_token            = "Session token"
prov.use_session_token        = "Use a session token"
prov.session_body             = "For temporary credentials issued by an identity service."
prov.creds.stored             = "Stored in your vault. Leave blank to keep it."
prov.creds.replace            = "Replace…"
prov.creds.footnote           = "Stored in your encrypted vault and handed to kopia through the environment, never on a command line."

prov.save                     = "Save provider"
prov.save_untested.title      = "Save without testing?"
prov.save_untested.body       = "Testing takes a few seconds and catches a wrong key before a backup does, at two in the morning."
prov.save_untested.test       = "Test first"
prov.save_untested.save       = "Save anyway"

prov.test.resolving           = "Resolving the endpoint"
prov.test.tls                 = "Negotiating TLS"
prov.test.signing             = "Signing a request"
prov.test.listing             = "Listing buckets"
prov.test.ok                  = "Connected. Found {count} buckets."
prov.test.ok_none             = "Connected. This account has no buckets yet."
prov.test.show_buckets        = "Show buckets"
prov.test.more_buckets        = "and {count} more"

prov.err.dns                  = "That endpoint could not be found. Check the address for a typo."
prov.err.tls                  = "The secure connection could not be established. {reason}"
prov.err.tls_action           = "Turn off TLS"
prov.err.auth                 = "The endpoint answered, but rejected these credentials."
prov.err.auth_action          = "Check the keys"
prov.err.no_list              = "These credentials work, but they are not allowed to list buckets. You can still use a bucket by typing its name."
prov.err.no_list_action       = "Continue anyway"
prov.err.timeout              = "The endpoint did not answer within 15 seconds."
prov.err.addressing           = "The endpoint answered but did not recognise the bucket path. Some gateways need path-style addressing."
prov.err.addressing_action    = "Turn on path-style addressing"
prov.err.clock                = "The endpoint rejected the request because this computer's clock is {skew} out. Signatures depend on the time being right."
prov.err.copy_diag            = "Copy diagnostic details"
prov.err.diag_note            = "Your keys are removed from the copied text."

prov.impact                   = "Used by {destinations} destinations across {jobs} jobs."
prov.impact.show              = "Show them"
prov.impact.unaffected        = "Not affected — these use their own key pair"

prov.rotate.title             = "Rotate the keys on {name}"
prov.rotate.lead              = "superbackup cannot create keys for you. Create a new key pair in your provider's console, enter it here, and it will be checked against every destination before anything is replaced."
prov.rotate.old_valid         = "Your old key keeps working until you revoke it yourself."
prov.rotate.new_creds         = "New credentials"
prov.rotate.verify            = "Verify against all destinations"
prov.rotate.verifying         = "Checking {name}…"
prov.rotate.pass              = "Reachable with the new key"
prov.rotate.fail              = "Not reachable with the new key: {reason}"
prov.rotate.blocked           = "Fix the failures above, or continue and accept that these destinations will fail on their next run."
prov.rotate.continue_anyway   = "Continue anyway"
prov.rotate.done.title        = "Keys replaced"
prov.rotate.done.body         = "Jobs will use the new key from their next run."
prov.rotate.done.revoke       = "Revoke this key in your provider's console when you are ready: {key_id}"
prov.rotate.atomic_fail       = "The vault could not be updated, so nothing was changed. Your old keys are still in place."

prov.delete.title             = "Delete {name}?"
prov.delete.body              = "The stored keys are removed from your vault. Nothing at the provider is changed."
prov.delete.in_use            = "{count} destinations use this provider. Remove or move them first."
prov.delete.goto              = "Go to destinations"
```

---

## 9. Activity

```
activity.title                = "Activity"
activity.tab.runs             = "Runs"
activity.tab.events           = "Events"
activity.search               = "Search activity"
activity.range.24h            = "Last 24 hours"
activity.range.7d             = "Last 7 days"
activity.range.30d            = "Last 30 days"
activity.range.all            = "All (200 runs)"
activity.history_note         = "superbackup keeps the last 200 runs. Older activity is in the event log."
activity.export               = "Export…"
activity.export.runs          = "Runs as CSV"
activity.export.events        = "Events as NDJSON"
activity.export.bundle        = "Diagnostic bundle…"
activity.export.note          = "Anything that looks like a credential is removed before the file is written."
activity.filter.job           = "Job: {name}"
activity.filter.status        = "Status: {status}"
activity.filter.destination   = "Destination: {name}"
activity.only_this_job        = "Show only this job"
activity.severity             = "Severity"
activity.severity.all         = "All"
activity.severity.info        = "Info and above"
activity.severity.warn        = "Warnings and errors"
activity.severity.error       = "Errors only"
activity.debug_note           = "Debug events are only recorded while the log level is Debug or Trace."
activity.dest_summary         = "{succeeded} of {total} succeeded"

run.detail.title              = "{job} — {started}"
run.detail.status             = "Status"
run.detail.partial            = "Some destinations did not complete. See below."
run.detail.trigger            = "Started by"
run.detail.duration           = "Duration"
run.detail.destinations       = "Destinations"
run.detail.started            = "Started"
run.detail.finished           = "Finished"
run.detail.run_id             = "Run id"
run.detail.job_id             = "Job id"
run.detail.snapshot           = "Snapshot"
run.detail.no_snapshot        = "No snapshot was created"
run.detail.browse             = "Browse this snapshot"
run.detail.files              = "{processed} processed · {cached} unchanged · {skipped} skipped"
run.detail.data               = "{read} read · {uploaded} uploaded"
run.detail.throughput         = "{rate}/s average"
run.detail.warnings           = "{count} warnings"
run.detail.error_code         = "Error code: {code} · {time}"
run.detail.redacted           = "Anything that looked like a credential has been removed from this output."
run.detail.retry              = "Retry this job"
run.detail.copy_summary       = "Copy run summary"

run.stop.title                = "Stop {job}?"
run.stop.body                 = "The partial snapshot is discarded, and the next run starts from where the last successful one left off."
run.stop.button               = "Stop backup"
run.stop_all.title            = "Stop {count} running backups?"
run.stop_all.body             = "These will be stopped: {names}. Partial snapshots are discarded."
run.stop_all.button           = "Stop all backups"
run.stopped_toast             = "{job} stopped. The partial snapshot was discarded."
```

---

## 10. Restore

```
restore.title                 = "Restore"
restore.sources               = "Restore from"
restore.snapshot_count        = "{count} snapshots"
restore.newest                = "newest {relative}"
restore.mirrors_group         = "Folder mirrors"
restore.mirrors_note          = "Open these in your file manager — there is nothing to restore from."
restore.retention_note        = "Retention keeps {latest} latest, {hourly} hourly, {daily} daily, {weekly} weekly, {monthly} monthly and {annual} annual snapshots."
restore.compare               = "Compare with previous"
restore.compare.result        = "{added} added · {changed} changed · {removed} removed"

restore.browse.filter         = "Filter files"
restore.browse.hidden         = "Show hidden files"
restore.browse.selected       = "{count} items selected · about {size}"
restore.browse.show_selection = "Show selection"
restore.browse.clear          = "Clear"
restore.browse.reading        = "Reading directory…"
restore.browse.snapshot       = "Snapshot"
restore.browse.moved_up       = "That folder does not exist in this snapshot. Showing {path} instead."
restore.browse.restore_n      = "Restore {count} items"
restore.browse.restore_one    = "Restore 1 item"
restore.browse.restore_this   = "Restore this…"
restore.browse.restore_to     = "Restore this to…"
restore.browse.copy_path      = "Copy path"
restore.browse.previous       = "Show in previous snapshot"

restore.options.title         = "Restore {count} items"
restore.options.what          = "{count} items · about {size} · from {snapshot}"
restore.options.where         = "Where should these go?"
restore.options.original      = "Back to the original location"
restore.options.elsewhere     = "To another folder"
restore.options.structure     = "Recreate the full folder structure"
restore.options.flat_warn     = "Without the folder structure, files with the same name from different folders will overwrite each other."
restore.options.conflict      = "If a file already exists there"
restore.options.skip          = "Skip it"
restore.options.skip_body     = "Leaves what is on disk untouched."
restore.options.overwrite     = "Overwrite it"
restore.options.overwrite_body = "Replaces the file on disk. This cannot be undone."
restore.options.keep_both     = "Keep both"
restore.options.keep_both_body = "Restores as “name (restored 12 Mar 14:02).ext”."
restore.options.also          = "Also restore"
restore.options.timestamps    = "File timestamps"
restore.options.permissions   = "Permissions and ownership"
restore.options.perms_windows = "Not restored on Windows, where these do not carry across usefully."
restore.options.free_space    = "{free} free at the destination."
restore.options.not_enough    = "There is not enough room: {needed} needed, {free} free."
restore.options.type_confirm  = "Type overwrite to confirm"
restore.options.button        = "Restore"
restore.options.button_danger = "Overwrite and restore"

restore.progress.counts       = "{files_done} of {files_total} files · {bytes_done} of {bytes_total} · {rate}/s"
restore.progress.current      = "Restoring {path}"
restore.progress.cancel       = "Cancel restore"
restore.cancel.title          = "Cancel this restore?"
restore.cancel.body           = "Files already written stay where they are. Nothing is put back."
restore.cancel.button         = "Cancel restore"

restore.done.title            = "Restore finished"
restore.done.body             = "Restored {count} items ({size}) to {path}"
restore.partial.title         = "Restore finished with problems"
restore.partial.body          = "Restored {done} of {total} items. The rest are listed below with the reason."
restore.partial.retry         = "Retry failed items"
restore.partial.copy          = "Copy the list"
restore.failed.title          = "Restore failed"
```

---

## 11. Settings

```
settings.title                = "Settings"
settings.saved                = "Saved"

settings.section.general      = "General"
settings.section.scheduling   = "Scheduling"
settings.section.bandwidth    = "Bandwidth"
settings.section.notifications = "Notifications"
settings.section.security     = "Security"
settings.section.kopia        = "Kopia binary"
settings.section.remote       = "Remote configuration"
settings.section.advanced     = "Advanced"
settings.section.reset        = "Reset"
```

### General

```
set.machine_label             = "Machine label"
set.machine_slug              = "Folder name: {slug}"
set.machine_slug_note         = "The folder name is fixed for this install and does not change when you rename the machine."
set.machine_id                = "Machine id"
set.hostname                  = "Host name"
set.os                        = "Operating system"
set.arch                      = "Architecture"
set.user                      = "User"
set.first_setup               = "First set up"
set.theme                     = "Theme"
set.theme.system              = "System"
set.theme.light               = "Light"
set.theme.dark                = "Dark"
set.autostart                 = "Start superbackup when I sign in"
set.start_minimised           = "Start minimised to the tray"
set.service                   = "Run backups as a background service"
set.service.installed_running = "Service: installed and running"
set.service.installed_stopped = "Service: installed, not running"
set.service.not_installed     = "Service: not installed"
set.service.install           = "Install"
set.service.start             = "Start"
set.service.uninstall         = "Uninstall"
set.parallel                  = "Maximum jobs running at once"
set.parallel.body             = "Kopia already uses many threads inside one backup. More than two at a time rarely helps and can make everything slower."
set.quit                      = "Quit superbackup"
set.quit.body                 = "Scheduled backups stop until superbackup is started again."

machines.setting              = "Leave a note next to the backups saying which computer wrote them"
machines.setting.body         = "Writes a small `_superbackup` folder at each destination holding this computer's label, host name, operating system and the date it last backed up, plus a plain-text README. It is what makes a shared drive readable during a recovery. It contains no file names and no keys."
machines.setting.s3           = "Object storage cannot hold it. A bucket has no folder superbackup can write to outside the repository kopia manages, so S3 and StorJ destinations get no note."
machines.title                = "Computers backing up here"
machines.empty                = "No computer has left a record at this destination yet."
machines.unsupported          = "Not recorded for object storage."
machines.this_pc              = "This computer"
machines.last_seen            = "Last backed up {when}"
machines.refresh              = "Look again"
machines.unreadable           = "That location could not be read from this window."
```

### Scheduling

```
set.catchup                   = "Run schedules that were missed while the computer was off"
set.catchup.body              = "Missed runs start shortly after superbackup does, and are recorded as catch-up runs."
set.metered                   = "Skip scheduled runs on a metered connection"
set.metered.body              = "Skipped runs are recorded as skipped, not failed. Individual jobs can override this."
set.battery                   = "Skip scheduled runs on battery"

set.pause.title               = "Pause backups"
set.pause.body                = "Pausing stops schedules. Backups you start yourself still run."
set.pause.1h                  = "1 hour"
set.pause.2h                  = "2 hours"
set.pause.4h                  = "4 hours"
set.pause.8h                  = "8 hours"
set.pause.forever             = "Until I resume"
set.pause.reason              = "Reason"
set.pause.reason_placeholder  = "On the road until Friday"
set.pause.active              = "Paused until {time}"
set.pause.active_forever      = "Paused until you resume"
set.pause.resume              = "Resume now"
set.pause.extend              = "Extend by 1 hour"

set.upcoming                  = "Upcoming runs"
set.upcoming.blocked_by       = "Blocked by"
set.upcoming.blocked.paused   = "Paused"
set.upcoming.blocked.locked   = "Vault locked"
set.upcoming.blocked.disabled = "Job disabled"
set.upcoming.none             = "Nothing is scheduled."
```

### Bandwidth

```
set.bw.upload                 = "Upload limit"
set.bw.download               = "Download limit"
set.bw.unit                   = "kB/s"
set.bw.approx                 = "≈ {mbits} Mbit/s"
set.bw.download_body          = "Downloads happen during restores and repository maintenance."
set.bw.window                 = "Use a different limit during part of the day"
set.bw.from                   = "From"
set.bw.to                     = "To"
set.bw.days                   = "Days"
set.bw.days_none              = "No days chosen, so the window applies every day."
set.bw.wraps                  = "This window runs past midnight into the next day."
set.bw.summary                = "Between {start} and {end} on {days}, uploads are limited to {window_up}. Outside that window, uploads are limited to {base_up}."
set.bw.per_destination        = "Limits are applied per destination, so two destinations running at once can each use the full limit."
```

### Notifications

```
set.notif.enabled             = "Show desktop notifications"
set.notif.on_failure          = "When a backup fails"
set.notif.on_success          = "When a backup succeeds"
set.notif.on_success_body     = "Most people prefer silence when everything works."
set.notif.stale               = "When a job has not succeeded for"
set.notif.stale_unit          = "days"
set.notif.stale_body          = "Set to 0 to turn this off, here and on the dashboard."
set.notif.service             = "When the background service has a problem"
set.notif.dedupe              = "Do not repeat the same problem within"
set.notif.dedupe_unit         = "minutes"
set.notif.test                = "Send a test notification"
set.notif.test_body           = "A test notification was sent. If nothing appeared, notifications may be switched off for superbackup in your system settings."
set.notif.blocked             = "Your system is not showing notifications from superbackup."
set.notif.blocked_action      = "Open system settings"
```

### Security

```
set.sec.vault                 = "Vault"
set.sec.autolock              = "Lock automatically after"
set.sec.autolock_unit         = "minutes"
set.sec.autolock_body         = "Set to 0 to lock as soon as the window is closed. Auto-lock never happens while a backup is running."
set.sec.autolock_conflict     = "With auto-lock set to 0 and the credential store switched off, no scheduled backup will ever run without you typing the passphrase first."
set.sec.keychain              = "Store the vault key in {keychain_name}"
set.sec.keychain.on_title     = "Store the vault key in {keychain_name}?"
set.sec.keychain.on_body      = "Unattended backups stop needing a person to type the passphrase. In exchange, anything that can run programs as you can ask the credential store for the key."
set.sec.keychain.confirm      = "Enter your master passphrase to confirm"
set.sec.keychain.off          = "The stored key has been removed from {keychain_name}."

set.sec.change                = "Change master passphrase…"
set.sec.change.current        = "Current passphrase"
set.sec.change.new            = "New passphrase"
set.sec.change.confirm        = "Confirm new passphrase"
set.sec.change.done_title     = "Master passphrase changed"
set.sec.change.done_body      = "The vault has been re-encrypted and a backup of the old one saved. Repository encryption keys worked out from the master passphrase have been recalculated, so no repository needs creating again."

set.sec.export                = "Export repository encryption keys…"
set.sec.export.title          = "Export repository encryption keys"
set.sec.export.body           = "This writes every repository encryption key to a plain text file you choose. The file is not encrypted. Treat it exactly as you would treat the passphrases."
set.sec.export.confirm        = "Enter your master passphrase to continue"
set.sec.export.button         = "Choose a file and export"

keys.check                    = "Check this key"
keys.check.stored             = "Check the stored key"
keys.checking                 = "Opening the repository..."
keys.check.ok                 = "The repository opened with this key."
keys.check.bad                = "The repository did not accept this key."
keys.check.none               = "There is no repository here yet, so there is nothing to check the key against."
keys.check.note               = "This is not a format check. superbackup opens the repository with the key and tells you what happened."

keys.export.title             = "Back up your encryption keys"
keys.export.lead              = "A repository encryption key that is lost cannot be recovered by anyone, including us. Write these somewhere safe."
keys.export.warn.title        = "This file is worth as much as the backups"
keys.export.warn.body         = "It is not encrypted. Anyone holding it can read your backups. A password manager, a safe, or paper - not Downloads, and not email."
keys.export.confirm           = "Enter your master passphrase to continue"
keys.export.save              = "Choose a file and save"
keys.export.copy              = "Copy as text instead"
keys.export.copied            = "Copied. Your clipboard now holds your encryption keys."
keys.export.cancelled         = "Nothing was saved."
keys.export.omitted           = "Not included"
keys.export.empty             = "There are no repository encryption keys to export yet. Create a repository first."
keys.export.preview           = "What the file will contain"
keys.export.not_shown         = "The keys are not shown here on purpose. They go straight into the file you choose, so they never appear on your screen."
keys.export.saved             = "Encryption keys written to {path}. Move it somewhere safe now."

set.sec.backups               = "Vault backups"
set.sec.backups.body          = "A copy is written here before every change to the vault."
set.sec.backups.restore       = "Restore a backup…"
set.sec.backups.restore_title = "Restore {file}?"
set.sec.backups.restore_body  = "The current vault will be replaced by this backup. Any credential added since {date} will be gone."
set.sec.backups.confirm       = "Type {file} to confirm"

set.sec.reset                 = "Reset the vault and start over"
set.sec.reset.title           = "Reset the vault?"
set.sec.reset.body            = "Every stored secret is destroyed: repository encryption keys, storage keys and tokens. Repositories whose passphrase was generated or worked out from your master passphrase cannot be opened again unless you have exported the passphrase."
set.sec.reset.affected        = "These repositories would become unreadable: {names}"
set.sec.reset.confirm         = "Type superbackup to confirm"
set.sec.reset.button          = "Reset the vault"
```

### Kopia binary

```
set.kopia.found               = "Kopia {version}"
set.kopia.auto                = "Find it automatically"
set.kopia.specific            = "Use a specific file"
set.kopia.check               = "Check again"
set.kopia.download            = "Download a tested build"
set.kopia.download_body       = "Version {version}, verified against SHA-256 {hash}, from {url}. It is placed in superbackup's own folder and no installer is run."
set.kopia.folders             = "superbackup keeps its own kopia configuration and cache, separate from any kopia you run yourself, so the two never fight over repository.config."
set.kopia.untested            = "This is Kopia {found}. superbackup is tested with {tested}. It will still try."

kopia.where.title             = "Which kopia is being used"
kopia.where.lead              = "superbackup does not do the backing up itself. Kopia does, and this is the exact copy of it being run."
kopia.path                    = "Full path"
kopia.version                 = "Version"
kopia.provenance              = "Found by"
kopia.banner                  = "Reports itself as"
kopia.minimum                 = "Minimum accepted"
kopia.reveal                  = "Show in folder"
kopia.reveal.failed           = "This system could not open a file browser at that folder."
kopia.not_found               = "No usable kopia was found"
kopia.not_found.body          = "Until one is available, repository destinations cannot be created, connected to, or backed up. Folder mirrors still work."
kopia.routes.title            = "Where superbackup looked"
kopia.routes.lead             = "In this order. The first one that produces a working kopia new enough to drive is the one used."
kopia.route.chosen            = "In use"
kopia.verify.title            = "Check it for yourself"
kopia.verify.lead             = "This runs kopia now and shows you everything it printed. Nothing is written and no backup is started."
kopia.verify.button           = "Run the checks"
kopia.verify.against          = "Check a repository as well"
kopia.verify.against.none     = "Version only"
kopia.verify.empty            = "Nothing has been run yet. Press the button and the exact command, its exit code and its output appear here."
kopia.command_line            = "Command"
kopia.command_line.note       = "Safe to show and safe to paste into a terminal: encryption keys and storage keys are passed to kopia through environment variables, never on the command line."
kopia.secret_env              = "Secrets passed in"
kopia.exit_code               = "Exit code"
kopia.stdout                  = "Output"
kopia.stderr                  = "Errors"
kopia.no_output               = "(nothing printed)"
kopia.not_attempted           = "Not run"
kopia.managed.title           = "The build superbackup manages"
kopia.managed.lead            = "When no kopia is installed, superbackup downloads one from Kopia's own releases and checks it against the SHA-256 published with it."
kopia.managed.path            = "Kept at"
kopia.managed.version         = "Installed version"
kopia.managed.none            = "Not installed"
kopia.update.policy           = "When a newer kopia is released"
kopia.update.off              = "Do nothing"
kopia.update.notify           = "Tell me, and let me decide"
kopia.update.automatic        = "Install it"
kopia.update.check            = "Check for an update now"
kopia.update.none             = "No update check has been made in this window yet."
kopia.update.available        = "kopia {version} is available."
kopia.prefer_system           = "Prefer a kopia already installed on this computer"
```

### Remote configuration

```
set.remote.lead               = "Several machines can share one configuration through a Git repository. The file kept in the repository is the sealed vault; the plain config.json is never pushed, and the vault is only opened in memory after you supply your master passphrase."
set.remote.enabled            = "Sync configuration from a Git repository"
set.remote.url                = "Repository URL"
set.remote.branch             = "Branch"
set.remote.path               = "File path in the repository"
set.remote.auth               = "Authentication"
set.remote.auth.none          = "None — public repository, or credentials your system git already has"
set.remote.auth.token         = "Personal access token"
set.remote.auth.token_scope   = "Read access to the repository is enough, unless you also publish from this machine."
set.remote.auth.ssh           = "SSH key"
set.remote.auth.ssh_body      = "The key is read from where it is. It is not copied into the vault."
set.remote.auto_pull          = "Check for changes automatically"
set.remote.interval           = "every"
set.remote.interval_unit      = "minutes"
set.remote.allow_push         = "Allow publishing from this machine"
set.remote.allow_push_body    = "Nothing is ever pushed automatically. Publishing is always something you do on purpose."
set.remote.signers            = "Trusted signers"
set.remote.signers.add        = "Add fingerprint…"
set.remote.signers.body       = "When this list is not empty, a pulled vault whose signature does not match one of these is rejected."
set.remote.signers.empty      = "With no fingerprints listed, any vault found at that address will be accepted."
set.remote.last_pull          = "Last pulled {relative}"
set.remote.commit             = "Commit {short}"
set.remote.up_to_date         = "Up to date"
set.remote.changes            = "{count} changes available"
set.remote.never              = "Never pulled"
set.remote.pull               = "Pull now"
set.remote.publish            = "Publish…"
set.remote.open               = "Open the repository"

set.remote.pull.fetching      = "Fetching…"
set.remote.pull.verifying     = "Checking the signature…"
set.remote.pull.signed_ok     = "Signed by {signer}, which is on your trusted list."
set.remote.pull.unsigned      = "This vault is not signed."
set.remote.pull.untrusted     = "This vault is signed by {signer}, which is not on your trusted list. It was not applied."
set.remote.pull.commit_info   = "{short} by {author}, {relative}"
set.remote.pull.review        = "Review changes"
set.remote.pull.added         = "Added"
set.remote.pull.changed       = "Changed"
set.remote.pull.removed       = "Removed"
set.remote.pull.no_changes    = "Nothing has changed since the last pull."
set.remote.pull.removes_used  = "This would remove {names}, which are still in use here."
set.remote.pull.local_changes = "Your local changes to {names} will be replaced."
set.remote.pull.save_copy     = "Save a copy of my configuration first"
set.remote.pull.apply         = "Apply changes"
set.remote.pull.keeps_local   = "Your run history and job state stay on this machine. Only configuration is replaced."
set.remote.pull.done          = "Configuration updated to {short}."
```

### Advanced and reset

```
set.adv.log_level             = "Log level"
set.adv.log_level_body        = "Debug and Trace write a lot, and can include the paths of files being backed up."
set.adv.log_days              = "Keep logs for"
set.adv.log_days_unit         = "days"
set.adv.locations             = "File locations"
set.adv.clear_cache           = "Clear the kopia cache"
set.adv.cache_size            = "Currently {size}."
set.adv.cache_body            = "The next run will be slower while the cache is rebuilt."
set.adv.bundle                = "Export a diagnostic bundle…"
set.adv.bundle.includes       = "Included: your configuration with every secret removed, the last 200 runs, the tail of the event log, the kopia version, your operating system details, and the last 2,000 log lines."
set.adv.bundle.excludes       = "Not included: any passphrase, key or token, the contents of any file you back up, and the names of files inside your folders."
set.adv.bundle.preview        = "Preview the bundle"
set.adv.bundle.write          = "Save the bundle…"

set.adv.doctor                = "Run diagnostics"
doctor.kopia                  = "Kopia is present and runs"
doctor.vault                  = "The vault can be read"
doctor.schema                 = "The configuration format is understood"
doctor.destinations           = "Every destination is reachable"
doctor.providers              = "Every provider has been verified"
doctor.space                  = "There is room at each local destination"
doctor.service                = "The background service is in the state you asked for"
doctor.ipc                    = "The daemon can be reached"
doctor.clock                  = "This computer's clock matches the storage endpoint"
doctor.fix                    = "Fix"
doctor.pass                   = "Passed"
doctor.warn                   = "Worth a look"
doctor.fail                   = "Needs fixing"

set.reset.settings            = "Reset all settings to their defaults"
set.reset.settings_body       = "Jobs, destinations, providers and the vault are left alone."
set.reset.all                 = "Remove all configuration and start over"
set.reset.all_body            = "Deletes every job, destination, provider and stored secret on this machine. Data already written to your destinations is not touched, and can be reached again by connecting to the repositories with their passphrases."
set.reset.all_confirm         = "Type superbackup to confirm"
```

---

## 12. About

```
about.tagline                 = "Backups for machines full of code."
about.version                 = "superbackup {version}"
about.build                   = "{os}-{arch} · built {date}"
about.kopia                   = "Kopia"
about.kopia_missing           = "Not found"
about.machine                 = "Machine"
about.schema                  = "Configuration format"
about.data_folder             = "Data folder"

about.licences                = "Licences"
about.licence.self            = "superbackup is released under the MIT licence."
about.licence.self_view       = "View licence"
about.licence.kopia           = "superbackup uses Kopia, which is released under the Apache Licence 2.0. Kopia is a separate program: superbackup runs it and does not modify it."
about.licence.kopia_view      = "View the Apache 2.0 licence"
about.licence.kopia_site      = "kopia.io"
about.licence.third_party     = "Third-party licences"
about.licence.fonts           = "Inter and JetBrains Mono are used under the SIL Open Font Licence 1.1. Icons are from Lucide, under the ISC licence."
about.licence.copy_all        = "Copy all licence text"

about.link.website            = "Website"
about.link.docs               = "Documentation"
about.link.issue              = "Report an issue"
about.link.kopia_docs         = "Kopia documentation"
about.link.releases           = "Release notes"
about.copyright               = "© 2026 Andreas Wiren"
```

---

## 13. Tray

```
tray.header.idle              = "superbackup — Up to date"
tray.header.running           = "superbackup — Backing up"
tray.header.attention         = "superbackup — Needs attention"
tray.header.paused            = "superbackup — Paused"
tray.header.failed            = "superbackup — Backup failed"
tray.header.not_running       = "superbackup — Not running"

tray.sub.last                 = "Last backup {relative}"
tray.sub.never                = "No backups yet"
tray.sub.next                 = "Next run {relative}"
tray.sub.running_one          = "{job} — {percent}% · {rate}/s · ~{eta} left"
tray.sub.running_many         = "{count} backups running — {percent}%"
tray.sub.paused_until         = "Paused until {time}"
tray.sub.paused_forever       = "Paused until you resume"
tray.sub.locked               = "The vault is locked"
tray.sub.stale                = "{job} has not succeeded for {days} days"
tray.sub.failed               = "{job} failed {relative}"
tray.sub.kopia_missing        = "Kopia was not found"

tray.back_up_now              = "Back up now"
tray.back_up                  = "Back up"
tray.stop_job                 = "Stop “{job}”"
tray.stop_job_pct             = "Stop “{job}” ({percent}%)"
tray.stop_all                 = "Stop all backups"
tray.pause                    = "Pause"
tray.pause_note               = "Current backups finish first"
tray.resume                   = "Resume backups"
tray.extend                   = "Extend"
tray.disable_all              = "Disable all jobs"
tray.unlock                   = "Unlock…"
tray.view_error               = "View the error…"
tray.fix_kopia                = "Fix in Settings…"
tray.start_service            = "Start the background service"
tray.open                     = "Open superbackup"
tray.activity                 = "Activity…"
tray.settings                 = "Settings…"
tray.quit                     = "Quit superbackup"

tray.suffix.running           = "(running)"
tray.suffix.already_running   = "(already running)"
tray.suffix.locked            = "(vault locked)"
tray.suffix.kopia_missing     = "(kopia not found)"

tray.quit_running.title       = "Quit and stop {count} backup?"
tray.quit_running.body        = "These are running: {names}. Their partial snapshots are discarded."
tray.quit_running.keep        = "Keep running"
tray.quit_running.quit        = "Quit and stop"

tray.first_hide               = "superbackup is still running in the tray. Use Quit in the tray menu to stop it completely."
```

---

## 14. Notifications

Titles are limited to 60 characters and bodies to 160, which is what the
narrowest supported platform shows without truncating.

```
notif.failed.title            = "Backup failed: {job}"
notif.failed.body             = "{message}"
notif.failed.action_retry     = "Retry"
notif.failed.action_details   = "Show details"

notif.partial.title           = "Backup finished with problems: {job}"
notif.partial.body            = "Succeeded to {ok} of {total} destinations. {failed_name} failed."

notif.success.title           = "Backup finished: {job}"
notif.success.body            = "{files} files · {bytes} uploaded · {duration}"

notif.recovered.title         = "Backup recovered: {job}"
notif.recovered.body          = "This job is working again after {count} failures."

notif.stale.title             = "{job} has not backed up for {days} days"
notif.stale.body              = "Last success {date}."
notif.stale.action            = "Back up now"

notif.service.title           = "superbackup service problem"
notif.service.body            = "{message}"

notif.kopia.title             = "Kopia was not found"
notif.kopia.body              = "Backups cannot run until this is fixed."

notif.locked.title            = "A backup was skipped"
notif.locked.body             = "{job} was due at {time}. Unlock superbackup to run it."
notif.locked.action           = "Unlock"

notif.restore.title           = "Restore finished"
notif.restore.body            = "{count} items restored to {folder}"

notif.remote.title            = "Configuration changes are available"
notif.remote.body             = "{count} changes on {branch}."

notif.summary.title           = "{count} backups need attention"
notif.summary.body            = "Open superbackup to see what happened."

notif.test.title              = "superbackup notifications are working"
notif.test.body               = "This is what a notification from superbackup looks like."
```

---

## 15. Errors

Each entry is the message shown to the user. The technical text from
`Error::to_string()` is kept in the details disclosure, never in the headline.

```
err.config                    = "The configuration file could not be read. {detail}"
err.io                        = "{operation} failed. {os_message}"
err.io.path                   = "That path cannot be used: {reason}"
err.locked                    = "The vault is locked."
err.bad_passphrase            = "That passphrase did not work. Passphrases are case sensitive."
err.vault_corrupt             = "The vault file is damaged or has been altered. Restore config.sbvault from a backup rather than overwriting it."
err.vault_version             = "This vault was written by a newer version of superbackup (format {found}; this build understands up to {supported})."
err.vault_version.action      = "Get the newer version"
err.crypto                    = "A cryptographic operation failed. {detail}"
err.kopia                     = "Kopia stopped with an error."
err.kopia_missing             = "Kopia was not found. superbackup needs it to read and write backups."
err.kopia_missing.action      = "Fix in Settings"
err.repo_not_connected        = "superbackup is not connected to the repository at {location} yet."
err.repo_not_connected.action = "Connect to this repository…"
err.repo_exists               = "There is already a repository at {location}."
err.repo_exists.action        = "Connect instead"
err.schedule                  = "That schedule could not be understood: {detail}"
err.job_not_found             = "That job no longer exists."
err.job_running               = "That job is already running."
err.job_running.action        = "Show it"
err.job_cancelled             = "The run was cancelled."
err.ipc                       = "superbackup lost contact with its background process."
err.daemon_unreachable        = "The superbackup background process is not running. Schedules will not fire until it is."
err.daemon_unreachable.action = "Start the background service"
err.service                   = "The background service could not be controlled. {detail}"
err.service.action            = "Reinstall the service"
err.platform                  = "Something the operating system provides did not work: {detail}"
err.remote                    = "The shared configuration could not be reached. {detail}"
err.internal                  = "Something went wrong inside superbackup."
err.internal.action           = "Export a diagnostic bundle"

err.disk_full                 = "There is no room left at {location}. {free} free, {needed} needed."
err.path_missing              = "{path} could not be found."
err.path_missing.create       = "Create the folder"
err.permission                = "superbackup is not allowed to read {path}."
err.source_missing            = "{path} was not there when the backup ran, so it was skipped."
err.dest_offline              = "{name} could not be reached."
err.timeout                   = "The run was stopped after {minutes} minutes."
err.hook_failed               = "The {phase} command exited with status {status}."
err.no_space_restore          = "There is not enough room to restore: {needed} needed, {free} free at {path}."
```

---

## 16. Validation messages

```
valid.job.name.empty          = "Give the job a name."
valid.job.name.long           = "Names can be up to 64 characters."
valid.job.name.dup            = "There is already a job called {name}."
valid.source.none             = "Add at least one folder."
valid.source.relative         = "Use a full path, starting from the drive or the root."
valid.source.dup              = "That folder is already in this job."
valid.source.nested           = "That folder is already covered by {parent}."
valid.source.in_destination   = "That folder is inside {destination}, so the backup would contain itself."
valid.schedule.interval       = "Choose between 1 minute and 7 days."
valid.schedule.times          = "Add at least one time. Up to 24 are allowed."
valid.schedule.times_dup      = "That time is already in the list."
valid.schedule.weekdays       = "Choose at least one day."
valid.schedule.cron           = "{parse_error}"
valid.schedule.debounce       = "Choose between 5 seconds and 1 hour."
valid.schedule.min_interval   = "Choose between 1 minute and 24 hours."
valid.timeout                 = "Choose between 1 minute and 24 hours."
valid.pattern.empty           = "Line {line} is empty."
valid.pattern.invalid         = "Line {line} could not be read as a pattern: {reason}"
valid.pattern.absolute        = "Line {line} looks like a full path. Patterns are matched relative to each folder you back up."
valid.max_file_size           = "Choose between 1 MB and 1,048,576 MB."
valid.maintenance             = "Choose between 0 and 1,000. Zero means maintenance never runs on a schedule."
valid.dest.name.empty         = "Give the destination a name."
valid.dest.name.dup           = "There is already a destination called {name}."
valid.dest.path.relative      = "Use a full path."
valid.dest.path.parent        = "{parent} does not exist, so this folder cannot be created."
valid.dest.path.inside_dest   = "That path is inside {other}. Two destinations cannot share a folder."
valid.dest.path.inside_source = "That path is inside {source}, which this job backs up. The backup would contain itself."
valid.bucket                  = "Bucket names are 3 to 63 characters, using lowercase letters, digits, dots and hyphens."
valid.bucket.ip               = "A bucket name cannot look like an IP address."
valid.prefix                  = "Saved as {normalised}."
valid.provider.name.empty     = "Give the provider a name."
valid.provider.name.dup       = "There is already a provider called {name}."
valid.endpoint.empty          = "Enter the endpoint for this account."
valid.endpoint.invalid        = "That does not look like a host or a URL."
valid.endpoint.insecure       = "This endpoint is not on this machine or a private network, and TLS is switched off."
valid.region                  = "Amazon S3 needs a region, for example us-east-1."
valid.credentials             = "Enter both the access key ID and the secret access key."
valid.master.short            = "Use at least 12 characters."
valid.master.mismatch         = "The two passphrases are different."
valid.repo_pass.short         = "Use at least 12 characters."
valid.repo_pass.mismatch      = "The two passphrases are different."
valid.bandwidth               = "Choose between 1 and 10,000,000 kB/s."
valid.bw_window               = "The start and end times need to be different."
valid.remote.url              = "That does not look like a Git address."
valid.signer                  = "A fingerprint is 16 to 128 characters of hex or base64."
valid.autolock                = "Choose between 0 and 1,440 minutes."
valid.stale                   = "Choose between 0 and 90 days."
valid.dedupe                  = "Choose between 0 and 1,440 minutes."
valid.parallel                = "Choose between 1 and 8."
valid.logdays                 = "Choose between 1 and 365 days."

valid.form.problems           = "{count} problems to fix"
valid.form.problem            = "1 problem to fix"
```

### Cross-field warnings (not blocking)

```
warn.mirror_only              = "This job's only destination is a folder mirror, so there is no history to go back to and nothing is encrypted."
warn.same_drive               = "Every destination for this job is on {drive}. If that drive fails, all the copies go with it."
warn.onchange_large           = "This job watches {files} files. Watching a tree that size uses noticeable memory."
warn.recursive                = "{source} is inside {destination}, so each backup would include the previous one."
warn.autolock_service         = "With auto-lock at 0 minutes and the credential store off, no scheduled backup will run without you first typing the passphrase."
warn.unverified_dest          = "{name} has never been verified, and a job is scheduled to write to it."
warn.retention_no_maintenance = "Every retention value is zero, so nothing would be kept."
```

---

## 17. Toasts

```
toast.job.created             = "{name} created"
toast.job.saved               = "{name} saved"
toast.job.deleted             = "{name} deleted"
toast.job.enabled             = "{name} enabled"
toast.job.disabled            = "{name} disabled"
toast.jobs.disabled_all       = "All jobs disabled"
toast.jobs.enabled_all        = "Jobs re-enabled"
toast.dest.created            = "{name} created"
toast.dest.saved              = "{name} saved"
toast.dest.removed            = "{name} removed"
toast.prov.created            = "{name} created"
toast.prov.saved              = "{name} saved"
toast.prov.removed            = "{name} removed"
toast.run.started             = "Backing up {name}"
toast.run.finished            = "{name} finished — {bytes} uploaded in {duration}"
toast.run.warnings            = "{name} finished with {count} warnings"
toast.run.failed              = "{name} failed — {message}"
toast.run.queued              = "{name} is queued behind {other}"
toast.copied.clipboard        = "Copied to the clipboard"
toast.copied.cleared          = "The clipboard has been cleared"
toast.paused                  = "Backups paused until {time}"
toast.resumed                 = "Backups resumed"
toast.settings.saved          = "Saved"
toast.repo.created            = "Repository created at {location}"
toast.maintenance.done        = "Maintenance finished on {name}"
toast.export.done             = "Saved to {path}"
```

---

## 18. Accessibility strings

Announcement text for `WidgetInfo` and live regions. `{…}` is substituted the
same way as elsewhere.

```
a11y.rail.item                = "{label}, section {index} of {total}"
a11y.rail.selected            = "{label}, section {index} of {total}, current"
a11y.rail.attention           = "{label}, needs attention"

a11y.vault.unlocked           = "Vault unlocked, locks in {duration}. Activate for vault options."
a11y.vault.locked             = "Vault locked, scheduled backups are blocked. Activate to unlock."

a11y.health                   = "Overall health: {health}. {reason}"
a11y.job_card                 = "{name}, {status}, last run {last}, next run {next}, {count} destinations"
a11y.job_card.running         = "{name}, running, {percent} percent complete"
a11y.job_card.disabled        = "{name}, disabled, {status} {last}"

a11y.progress                 = "Backing up {job} to {destination}, {percent} percent, {done} of {total} files"
a11y.progress.estimating      = "Backing up {job} to {destination}, still working out how much there is"
a11y.progress.restore         = "Restoring, {percent} percent, {done} of {total} files"

a11y.strength                 = "Passphrase strength: {level}"
a11y.exclusion                = "{title}, {checked}, {count} patterns. {rationale}"
a11y.exclusion.risky          = "{title}, {checked}, {count} patterns. {rationale} This one may lose data."
a11y.destination_row          = "{name}, {kind}, {status}, {checked}"
a11y.table                    = "{name} table, {rows} rows, {columns} columns"
a11y.table.sorted             = "Sorted by {column}, {direction}"
a11y.row                      = "{cells}"
a11y.disabled_locked          = "{label}, unavailable while the vault is locked"
a11y.busy                     = "{label}, busy"
a11y.dirty_tab                = "{label}, has unsaved changes"
a11y.form_invalid             = "{label}, {count} problems to fix"
a11y.toast                    = "{title}. {body}"
a11y.breadcrumb               = "Location: {path}, {items} items"
a11y.passphrase_block         = "Repository encryption key. Focus this and use your screen reader's character-by-character reading to hear it."

a11y.tray.name                = "superbackup, {health}"
a11y.tray.description         = "{reason}"
```

---

## 19. Formatting templates

Referenced by `DESIGN_SYSTEM.md` §10 so that the same value never appears in two
shapes.

```
fmt.bytes.small               = "{value} {unit}"          # 842 MB
fmt.rate                      = "{value} {unit}/s"        # 18.2 MB/s
fmt.duration.ms               = "{n}s"
fmt.duration.m                = "{m}m {s}s"
fmt.duration.h                = "{h}h {m:02}m"
fmt.duration.d                = "{d}d {h}h"
fmt.rel.now                   = "just now"
fmt.rel.minutes               = "{n} minutes ago"
fmt.rel.hours                 = "{n} hours ago"
fmt.rel.yesterday             = "yesterday {time}"
fmt.rel.absolute              = "{day} {month} {time}"
fmt.future.minutes            = "in {n} minutes"
fmt.future.hours              = "in {n} hours"
fmt.future.tomorrow           = "tomorrow {time}"
fmt.future.weekday            = "{weekday} {time}"
fmt.count.files               = "{n} files"
fmt.count.jobs                = "{n} jobs"
fmt.count.one_job             = "1 job"
fmt.count.destinations        = "{n} destinations"
fmt.count.one_destination     = "1 destination"
fmt.percent                   = "{n}%"
fmt.ordinal.2                 = "2nd"
fmt.ordinal.3                 = "3rd"
fmt.ordinal.n                 = "{n}th"
```

---

## 20. The grouped sidebar and the structured Settings

The strings of `design/redesign/sections/SECTIONS_SPEC.md` §2, §3 and §10 as
built. They live in `crates/app/src/gui/copy_sections.rs`; keys here are
`sections.<module>.<name>`. Where a line is assembled from parts, every
variant is listed, separated by `|`, with `{}` where a value goes.

Settings that moved keep the strings they had (section 11 above); only what
is new is listed here. `set.sec.*` is superseded by `sections.vault.*`, and
`settings.section.*` by the twelve category titles in `nav.rs`
(General, Appearance, Notifications, Updates, Vault & security, Bandwidth,
Backup engine, Containers & WSL, Terminal, Machine service, Advanced, About)
under the group labels App, Backups, Integrations and System.

### Sidebar

```
sections.nav.group_backup              = "Backup"
sections.nav.group_containers          = "Containers"
sections.nav.group_wsl                 = "WSL"
sections.nav.group_developer           = "Developer"
sections.nav.containers                = "Containers"
sections.nav.compose                   = "Compose"
sections.nav.images                    = "Images"
sections.nav.volumes                   = "Volumes"
sections.nav.networks                  = "Networks"
sections.nav.snapshots                 = "Snapshots"
sections.nav.distributions             = "Distributions"
sections.nav.chip_off                  = "off"
sections.nav.chip_off_tooltip          = "Engine is not running"
sections.nav.chip_context_tooltip      = "Docker context"
sections.nav.tooltip_count             = "{title} · {count}"
sections.nav.tooltip_attention         = "{title} · needs attention"
sections.nav.a11y_fold                 = "Fold {group}"
sections.nav.a11y_unfold               = "Unfold {group}"
sections.nav.tab_destinations          = "Destinations"
sections.nav.tab_providers             = "Storage providers"
```

### Top bar

```
sections.top.sidebar_hide              = "Hide sidebar labels (Ctrl+B)"
sections.top.sidebar_show              = "Show sidebar labels (Ctrl+B)"
sections.top.back                      = "Back (Alt+Left)"
sections.top.forward                   = "Forward (Alt+Right)"
```

### Engine card and status strip

```
sections.engine.docker                 = "Docker"
sections.engine.wsl                    = "WSL"
sections.engine.not_running            = "Engine is not running"
sections.engine.refused                = "The engine refused the connection"
sections.engine.start_it               = "Start it, then try again"
sections.engine.no_engine              = "No Docker engine was found"
sections.engine.no_engine_short        = "No engine was found"
sections.engine.no_wsl                 = "WSL is not installed"
sections.engine.no_wsl_short           = "not installed"
sections.engine.menu_follow            = "Follow the docker command's context"
sections.engine.menu_settings          = "Engine settings…"
sections.engine.switch                 = "Choose a Docker context"
sections.engine.running                = "{running} of {total} containers running"
sections.engine.wsl_running            = "{running} of {total} running"
sections.engine.start                  = "Start {engine}"
sections.engine.tooltip_docker         = "Docker: {context} — {running} of {total} running"
sections.engine.tooltip_docker_off     = "Docker: {context} — not running"
sections.engine.tooltip_wsl            = "WSL: {running} of {total} running"
sections.engine.status_docker          = "Docker: {context} · {running} running"
sections.engine.status_docker_off      = "Docker: {context} · not running"
sections.engine.status_wsl             = "WSL: {running} running"
sections.engine.status_running         = "Running"
sections.engine.status_not_running     = "Not running"
sections.engine.status_permission      = "Permission denied"
sections.engine.context_running        = "Running · 1 container" | "Running · {n} containers"
```

### Containers and WSL: the states with nothing to list

```
sections.state.no_engine_title         = "No Docker engine was found"
sections.state.no_engine_body          = "superbackup backs up containers from Docker Desktop, Rancher Desktop, Podman's Docker socket or Docker Engine. Install one, and its containers, volumes and images appear here."
sections.state.no_engine_foot          = "With the section set to Auto, it stays hidden until an engine is found."
sections.state.section_settings        = "Section settings"
sections.state.hide_containers         = "Hide the Containers section"
sections.state.off_title               = "{engine} is not running"
sections.state.off_body                = "The Docker context {context} is selected, but nothing answers at {endpoint}. Start {engine}, then try again."
sections.state.off_skipped             = "Scheduled container backups are skipped, not failed, while the engine is off"
sections.state.off_snapshots           = "1 snapshot can still be restored to a folder" | "{n} snapshots can still be restored to a folder"
sections.state.try_again               = "Try again"
sections.state.open_terminal           = "Open a terminal"
sections.state.denied_title_windows    = "Windows will not let superbackup talk to Docker"
sections.state.denied_title            = "superbackup is not allowed to talk to Docker"
sections.state.denied_body             = "docker-users" | "docker" | "The engine at {endpoint} is running but refused the connection. Your account is probably not in the {group} group."
sections.state.denied_foot             = "superbackup never asks for administrator rights to read containers."
sections.state.no_wsl_title            = "WSL is not installed on this PC"
sections.state.no_wsl_body             = "There are no Linux distributions to back up. WSL is a Windows feature; installing it needs administrator rights and a restart."
sections.state.hide_wsl                = "Hide the WSL section"
sections.state.containers_summary      = "{running} of {total} containers are running on {context}."
sections.state.count_on                = "{count} {what} on {context}."
sections.state.wsl_summary             = "{running} of {total} distributions are running under WSL {version}."
sections.state.snapshots_summary       = "1 snapshot is kept." | "{n} snapshots are kept."
```

### Settings: categories and cards

```
sections.settings.applies_immediately  = "Changes apply immediately"
sections.settings.group_app            = "App"
sections.settings.group_backups        = "Backups"
sections.settings.group_integrations   = "Integrations"
sections.settings.group_system         = "System"
sections.settings.updates              = "Updates"
sections.settings.vault                = "Vault & security"
sections.settings.engine               = "Backup engine"
sections.settings.containers           = "Containers & WSL"
sections.settings.terminal             = "Terminal"
sections.settings.service              = "Machine service"
sections.settings.about                = "About"
sections.settings.general_lead         = "This computer's name, how superbackup starts, and when scheduled backups are allowed to run."
sections.settings.appearance_lead      = "Light or dark, the theme for each, and the accent colour."
sections.settings.notifications_lead   = "What superbackup tells you about, and when a disk is too full to ignore."
sections.settings.updates_lead         = "The version that is running, and whether a newer one has been released."
sections.settings.vault_lead           = "Every passphrase and key superbackup uses. Locking stops backups and restores; it never hides what is already on this PC."
sections.settings.bandwidth_lead       = "How much of the connection backups may use, and at which hours."
sections.settings.engine_lead          = "Which kopia does the copying, why that one, and what it said when it was last run."
sections.settings.containers_lead      = "Which Docker engine superbackup talks to, how containers and distributions are copied safely, and where large exports are staged."
sections.settings.terminal_lead        = "The terminal panel under the content: its shell, its text, and what it asks before doing."
sections.settings.service_lead         = "A machine-wide service that backs up this computer while nobody is signed in."
sections.settings.advanced_lead        = "Logging, where files are kept, diagnostics, configuration kept in a git repository, and starting over."
sections.settings.about_lead           = "What this is, who made it, and what it is built on."
sections.settings.card_machine         = "This computer"
sections.settings.card_startup         = "Starting up"
sections.settings.card_manifest        = "At each destination"
sections.settings.card_scheduling      = "Scheduling"
sections.settings.card_scheduling_body = "When a scheduled run is allowed to start."
sections.settings.card_pause           = "Pause backups"
sections.settings.card_upcoming        = "Upcoming runs"
sections.settings.card_quit            = "Quit superbackup"
sections.settings.version              = "Version"
sections.settings.trigger_schedule     = "Schedule"
sections.settings.card_notify          = "Notifications"
sections.settings.notif_try            = "Try it"
sections.settings.notif_try_body       = "Sends one real notification, so you can see whether this computer shows them."
sections.settings.card_version         = "This version"
sections.settings.built_for            = "Built for"
sections.settings.card_update          = "New versions"
sections.settings.releases             = "Releases"
sections.settings.releases_body        = "Every released version, with what changed in each. Opens in your browser."
sections.settings.releases_open        = "Open the releases page"
sections.settings.daemon_build         = "The background service is running"
sections.settings.card_limits          = "Limits"
sections.settings.card_window          = "Daily window"
sections.settings.card_service         = "Machine service"
sections.settings.service_config       = "The service's own configuration"
sections.settings.service_no_platform  = "This platform has no machine-wide service."
sections.settings.card_logging         = "Logging"
sections.settings.locations_body       = "The background service owns these paths. superbackup doctor, on the command line, lists every one of them."
sections.settings.card_diagnostics     = "Diagnostics"
sections.settings.doctor_body          = "Checks the engine, the vault, the schedule and every destination, and says what it found."
sections.settings.card_remote          = "Remote configuration"
sections.settings.remote_cli           = "Remote configuration is set up from the command line in this build."
sections.settings.remote_cli_body      = "The background service does not yet publish the remote settings to this window, so it cannot show or change them."
sections.settings.card_reset           = "Reset"
sections.settings.reset_settings_action = "Reset settings…"
sections.settings.reset_all_action     = "Remove everything…"
sections.settings.card_about           = "superbackup"
```

### Settings: Vault & security

```
sections.vault.unlocked                = "The vault is unlocked"
sections.vault.locked                  = "The vault is locked"
sections.vault.lock_now                = "Lock now"
sections.vault.lock_key                = "Ctrl+L"
sections.vault.unlock                  = "Unlock…"
sections.vault.autolock                = "Lock automatically after"
sections.vault.autolock_body           = "Counted from the last time you used the window. 0 locks as soon as the window closes."
sections.vault.keychain                = "Store the vault key in {store}"
sections.vault.keychain_body           = "Lets scheduled backups run while the vault is locked. Anything running as you can then ask {owner} for the key."
sections.vault.passkeys                = "Passkeys"
sections.vault.passkeys_body           = "Unlock with a security key or your fingerprint instead of typing the passphrase. The passphrase always still works."
sections.vault.keys                    = "Master passphrase and keys"
sections.vault.passphrase              = "Master passphrase"
sections.vault.passphrase_body         = "Changing it re-wraps the vault. No repository needs re-creating."
sections.vault.change                  = "Change…"
sections.vault.export                  = "Encryption keys"
sections.vault.export_body             = "A file that opens your backups on another computer. It is not encrypted: keep it somewhere that is not this PC, as carefully as the passphrase."
sections.vault.export_action           = "Export encryption keys…"
sections.vault.passkey_added           = "Added {when}"
sections.vault.backups                 = "Vault backups"
sections.vault.backups_open            = "Open folder"
sections.vault.backups_body            = "None yet. They are written to {folder} whenever the vault changes." | "1 copy in {folder}" | "{n} copies in {folder}"
sections.vault.backups_unknown         = "Copies of the vault from before each change to it."
sections.vault.while_locked            = "While the vault is locked"
sections.vault.still_works             = "Still works"
sections.vault.needs_unlock            = "Needs unlocking"
sections.vault.still_works             = "Looking at jobs, containers, distributions and snapshots · starting and stopping containers · opening a terminal · editing a job" | "Looking at jobs and snapshots · opening a terminal · editing a job"
sections.vault.needs_unlock_list       = "Running a backup · restoring · testing a destination"
sections.vault.reset                   = "Reset the vault"
sections.vault.reset_body              = "Destroys every stored secret. Repositories whose passphrase was generated here cannot be opened again without an export."
sections.vault.reset_action            = "Reset and start over…"
```

### Settings: Containers & WSL

```
sections.containers.card_engine        = "Docker engine"
sections.containers.show               = "Show the Containers section"
sections.containers.show_body          = "Auto shows it when an engine is found on this PC."
sections.containers.auto               = "Auto"
sections.containers.always             = "Always"
sections.containers.never              = "Never"
sections.containers.follow             = "Follow the docker command's current context"
sections.containers.follow_body        = "When docker context use changes it, superbackup follows."
sections.containers.no_contexts        = "No Docker engine was found on this PC, so there are no contexts to choose between."
sections.containers.card_backups       = "Container backups"
sections.containers.mode               = "While a container's volumes are copied"
sections.containers.mode_body          = "The default for new jobs. Each job can choose its own."
sections.containers.mode_stop          = "Stop the container — safest"
sections.containers.mode_pause         = "Pause the container"
sections.containers.mode_live          = "Copy while it runs — may be inconsistent"
sections.containers.databases          = "Always stop known databases"
sections.containers.databases_body     = "postgres, mysql, mariadb, mongo, redis and 9 more."
sections.containers.timeout            = "Give a container this long to stop"
sections.containers.timeout_body       = "After that it is left running and the run reports it."
sections.containers.timeout            = "1 minute" | "{} minutes" | "{s} seconds"
sections.containers.images             = "In a backup, keep images as"
sections.containers.images_body        = "Images built on this PC are always kept in full."
sections.containers.images_reference   = "Reference only"
sections.containers.images_full        = "Full copy"
sections.containers.card_wsl           = "WSL"
sections.containers.show_wsl           = "Show the WSL section"
sections.containers.show_wsl_body      = "Auto shows it when WSL is installed. Windows only."
sections.containers.managed            = "Leave out distributions managed by other apps"
sections.containers.managed_none       = "Distributions that Docker Desktop and similar apps set up are listed, dimmed, and never backed up."
sections.containers.managed_body       = "Found: {}. They are listed, dimmed, and never backed up." | ", "
sections.containers.in_use             = "If a distribution is in use when a scheduled backup starts"
sections.containers.in_use_body        = "A whole-distribution backup has to stop it."
sections.containers.in_use_wait        = "Wait up to 30 min, then skip"
sections.containers.in_use_stop        = "Stop it anyway"
sections.containers.in_use_skip        = "Skip this run"
sections.containers.restart            = "Start it again afterwards"
sections.containers.restart_body       = "Only if it was running before the backup."
sections.containers.card_staging       = "Staging folder"
sections.containers.staging_change     = "Change…"
sections.containers.staging_default    = "The default folder, in this account's cache"
sections.containers.staging_body       = "Whole-distribution exports and full image copies are written here first, backed up, then deleted. It needs room for the largest one."
sections.containers.staging_inside_job = "That folder is inside a folder a job backs up. Choose one that no job copies."
sections.containers.staging_largest    = "Largest item: {size} ({name})"
sections.containers.staging_free       = "{size} free on {drive}"
sections.containers.staging_short      = "Not enough room for {name}"
sections.containers.staging_delete     = "Delete staging files after every run"
sections.containers.staging_delete_body = "Off keeps the last export, which makes the next run faster to compare."
```

### Settings: Terminal

```
sections.terminal.card_shell           = "Shell and text"
sections.terminal.shell                = "Default shell"
sections.terminal.shell_body           = "What a new terminal opens. Opening another shell from the terminal's own menu changes it."
sections.terminal.shell_looking        = "Open the terminal once and the shells found on this PC are listed here."
sections.terminal.font                 = "Font size"
sections.terminal.font_body            = "10 to 24. Ctrl+= and Ctrl+- change it in the terminal itself."
sections.terminal.font_unit            = "px"
sections.terminal.card_safety          = "Copying and pasting"
sections.terminal.copy_on_select       = "Copy a selection as soon as it is made"
sections.terminal.copy_on_select_body  = "It replaces whatever is on the clipboard, including a password copied a moment ago."
sections.terminal.confirm_paste        = "Confirm multi-line paste"
sections.terminal.confirm_paste_body   = "A paste with a line break in it runs the moment it lands. Into an administrator terminal the question is asked whatever this says."
sections.terminal.card_elevated        = "Administrator terminals"
sections.terminal.close_on_lock        = "Close administrator terminals when the vault locks"
sections.terminal.close_on_lock_body   = "Ordinary terminals are never closed by a lock; they only stop taking input."
```

## 21. Choosers and the job editor

The strings of `design/redesign/sections/SECTIONS_SPEC.md` §11 and §12 as
built. They live in `crates/app/src/gui/copy_choosers.rs`; keys here are
`choosers.<module>.<name>`. Where a line is assembled from parts or has a
singular and a plural, every variant is listed, separated by `|`.

The job editor's fields keep the strings they had (section 6 above). What is
superseded: `job.tab.*` by the six section names below (`Folders` became
`Sources`, and `Advanced` became `Retention` and `Retry`); `job.danger.*` by
`choosers.job.delete`; `template.*` titles, as cards, by the two Files cards
and the four `choosers.job.preset_*` choices; and `dest.name.placeholder` by
the five `choosers.new_destination.name_*` suggestions. Nothing here says
that a thing is unfinished. The container, volume and WSL cards say what
`Continue` opens: the sheet of "Backing up containers and distributions"
below.

Keys in the sections above whose string is no longer drawn anywhere have no
constant in `copy.rs` any more: `job.tab.*`, `job.dest.title`,
`job.excl.title`, the total line of the exclusions panel, the schedule
tooltips, `job.danger.title`, `dest.name.placeholder`, `onboarding.job.name`,
`template.dev.eyebrow`, and of the old Settings pages `set.theme*` and those of
`set.sec.*`, `set.remote.*` and the `settings.section.*` titles that the
rebuilt Settings replaced. They stay written down here as the record of what
the screens said.

### New job: what do you want to back up

```
choosers.new_job.title                 = "New job"
choosers.new_job.heading               = "What do you want to back up?"
choosers.new_job.lead                  = "One job backs up one kind of thing. You can make as many jobs as you like."
choosers.new_job.steps                 = "What" | "Choose and include" | "Where and when"
choosers.new_job.group_files           = "Files on this PC"
choosers.new_job.group_containers      = "Containers"
choosers.new_job.group_wsl             = "WSL"
choosers.new_job.group_containers      = "Containers · Docker on {context}"
choosers.new_job.folders               = "Folders"
choosers.new_job.folders_body          = "Any folders on this PC or an attached drive — documents, pictures, a whole user folder."
choosers.new_job.folders_found         = "Nothing to set up. You pick the folders next."
choosers.new_job.dev                   = "Dev workspace"
choosers.new_job.dev_body              = "A folder of source code. Leaves out what can be rebuilt: `node_modules`, `target` and `.venv`." | "A folder of source code. Leaves out what can be rebuilt: `node_modules`, `target`, `.venv` and {more} more."
choosers.new_job.dev_found             = "Found {path}."
choosers.new_job.dev_found_in_job      = "Found {path} — already in the job {job}."
choosers.new_job.dev_not_found         = "No source folder found. You pick it next."
choosers.new_job.containers            = "Docker containers"
choosers.new_job.containers_body       = "Whole containers or a Compose project: how each is made, its image and its volumes, in one snapshot."
choosers.new_job.containers_found      = "No containers on this engine yet." | "1 container found · {running} running." | "{n} containers found · {running} running."
choosers.new_job.volumes               = "Docker volumes"
choosers.new_job.volumes_body          = "Only the data in named volumes, without the containers that use them."
choosers.new_job.volumes_found         = "No named volumes on this engine yet." | "1 volume found." | "{n} volumes found."
choosers.new_job.wsl                   = "WSL distribution"
choosers.new_job.wsl_body              = "A whole Linux distribution: everything in it, exported as one file."
choosers.new_job.wsl_found             = "WSL is installed, with no distribution yet." | "1 distribution found · {running} running." | "{n} distributions found · {running} running."
choosers.new_job.engine_off            = "{engine} is not running — start it to choose from it."
choosers.new_job.engine_denied         = "{engine} is running, and this account may not talk to it."
choosers.new_job.no_engine             = "No Docker engine was found on this PC."
choosers.new_job.no_wsl                = "WSL is not installed on this PC."
choosers.new_job.not_listed            = "Not listed here?"
choosers.new_job.not_listed_a          = "A kind appears when superbackup finds something of it on this PC. Turn "
choosers.new_job.not_listed_what_windows = "Containers or WSL"
choosers.new_job.not_listed_what       = "Containers"
choosers.new_job.not_listed_b          = " on by hand in "
choosers.new_job.not_listed_settings   = "Settings → Containers & WSL"
choosers.new_job.not_listed_c          = ", or start from "
choosers.new_job.not_listed_copy       = "a copy of an existing job"
choosers.new_job.not_listed_d          = "."
choosers.new_job.after                 = "What happens after Continue:"
choosers.new_job.folders_steps         = "Choose the folders" | "Pick them yourself, or start from Documents and Desktop, your whole user folder, or superbackup's own vault." | "What to leave out" | "Presets for caches and build output, and patterns of your own." | "Where and when" | "Destinations, schedule, how long to keep."
choosers.new_job.dev_steps             = "Check the folder" | "The one found here is filled in. Change it or add others." | "What to leave out" | "The developer presets are already ticked. Untick any you want kept." | "Where and when" | "Destinations, schedule, how long to keep."
choosers.new_job.containers_steps      = "Choose and include" | "Which containers or projects, what is kept of each, and what happens to them during the copy. What a run would stop, and for how long, is shown before a job is made." | "Where and when" | "An encrypted destination and a schedule."
choosers.new_job.volumes_steps         = "Choose the volumes" | "Tick the ones to copy. How much room a run needs is shown before a job is made." | "Where and when" | "An encrypted destination and a schedule."
choosers.new_job.wsl_steps             = "Choose the distribution" | "It is exported whole, which stops it. What a run would do, and for how long it would be stopped, is shown before a job is made." | "Where and when" | "An encrypted destination and a schedule."
choosers.new_job.found_on              = "Found on {context}"
choosers.new_job.found_wsl             = "Found in WSL"
choosers.new_job.found_here            = "Found on this PC"
choosers.new_job.in_no_job             = "in no job"
choosers.new_job.in_job                = "in {job}"
choosers.new_job.count_containers      = "1 container" | "{n} containers"
choosers.new_job.count_volumes         = "1 volume" | "{n} volumes"
choosers.new_job.count_distributions   = "1 distribution" | "{n} distributions"
choosers.new_job.count_running         = "{n} running"
choosers.new_job.row_containers        = "Containers"
choosers.new_job.row_compose           = "Compose projects"
choosers.new_job.row_volumes           = "Named volumes"
choosers.new_job.row_distributions     = "Distributions"
choosers.new_job.row_managed           = "Managed by other apps"
choosers.new_job.row_source_folder     = "Source folder"
choosers.new_job.not_found             = "not found"
```

### Job editor: sections, value lines and the bar

```
choosers.job.sources                   = "Sources"
choosers.job.destinations              = "Destinations"
choosers.job.schedule                  = "Schedule"
choosers.job.exclusions                = "Exclusions"
choosers.job.retention                 = "Retention"
choosers.job.retry                     = "Retry"
choosers.job.sources_lead              = "What this job backs up, and what it is called. A Folders job backs up the folders listed here."
choosers.job.sources_lead_prepared     = "What this job backs up, and what it is called. This job has no folders: superbackup puts its contents together at each run."
choosers.job.schedule_lead             = "When this job runs on its own, and when it holds back."
choosers.job.retention_lead            = "How long this job's snapshots are kept."
choosers.job.retry_lead                = "What happens when a run cannot finish: coming back for what it missed, how long it may take, how much of the connection it may use, and what runs before and after it."
choosers.job.delete                    = "Delete job…"
choosers.job.no_folders                = "No folders yet"
choosers.job.folders                   = "1 folder" | "{n} folders"
choosers.job.no_destinations           = "None chosen"
choosers.job.destinations_more         = "{first} · {second} · {more} more"
choosers.job.no_exclusions             = "Nothing left out"
choosers.job.presets                   = "1 preset" | "{n} presets"
choosers.job.patterns                  = "1 pattern" | "{n} patterns"
choosers.job.retention_per_destination = "Each destination's own"
choosers.job.retention_nothing         = "Keeps nothing"
choosers.job.retry_off                 = "No more tries"
choosers.job.retry                     = "Until it works, {minutes} min apart" | "1 more try, after {minutes} min" | "{n} more tries, {minutes} min apart"
choosers.job.chip_folders              = "Folders"
choosers.job.chip_dev                  = "Dev workspace"
choosers.job.chip_vault                = "Superbackup's vault"
choosers.job.chip_keys                 = "SSH keys"
choosers.job.chip_containers           = "Containers"
choosers.job.chip_wsl                  = "WSL distribution"
choosers.job.discard                   = "Discard"
choosers.job.save                      = "Save changes"
choosers.job.save_hint                 = "Ctrl+S"
choosers.job.create                    = "Create job"
choosers.job.unsaved_in                = "1 unsaved change in " | "{n} unsaved changes in "
choosers.job.unsaved_across            = "{n} unsaved changes in {sections} sections: "
choosers.job.new_ready                 = "Ready to create."
choosers.job.new_needs                 = "Before this job can be created: "
choosers.job.run_after                 = "Run it once created"
choosers.job.run_after_tip             = "The first run copies everything; later runs copy only what changed."
choosers.job.nothing_open              = "No job is being made"
choosers.job.nothing_open_body         = "Start one by choosing what it backs up."
choosers.job.start_from                = "Start from"
choosers.job.preset_own                = "Folders I choose"
choosers.job.preset_documents          = "Documents and Desktop"
choosers.job.preset_home               = "My whole user folder"
choosers.job.preset_vault              = "Superbackup's own vault"
choosers.job.timeout_group             = "How long a run may take"
choosers.job.work_hours_cron_note      = "Hourly, 08:00 to 17:00, Monday to Friday."
choosers.job.changed.name              = "the name"
choosers.job.changed.description       = "the description"
choosers.job.changed.project           = "the project"
choosers.job.changed.tags              = "the tags"
choosers.job.changed.folders           = "the folders"
choosers.job.changed.covers            = "what the job covers"
choosers.job.changed.destinations      = "the destinations"
choosers.job.changed.on_failure        = "what happens when a destination fails"
choosers.job.changed.schedule          = "the schedule"
choosers.job.changed.presets           = "the presets"
choosers.job.changed.patterns          = "your own patterns"
choosers.job.changed.options           = "the options"
choosers.job.changed.retention         = "how long snapshots are kept"
choosers.job.changed.retry             = "the retries"
choosers.job.changed.timeout           = "the time limit"
choosers.job.changed.bandwidth         = "the bandwidth limit"
choosers.job.changed.hooks             = "the commands around a run"
```

### New destination: where should backups go

```
choosers.new_destination.heading       = "Where should backups go?"
choosers.new_destination.lead          = "Everything is encrypted before it leaves this PC, except a plain copy of the files, which says so. A job can send to several."
choosers.new_destination.before        = "Before you start"
choosers.new_destination.group_pc      = "On this PC"
choosers.new_destination.group_pc_tag  = "Fast, and yours."
choosers.new_destination.group_cloud   = "Cloud drive"
choosers.new_destination.group_cloud_tag = "A drive you already pay for."
choosers.new_destination.group_object  = "Object storage"
choosers.new_destination.group_object_tag = "Built for backups; pay for what you use."
choosers.new_destination.group_second  = "Second copy"
choosers.new_destination.group_second_tag = "For the copy that saves you."
choosers.new_destination.local         = "A folder on this PC or an external drive"
choosers.new_destination.local_body    = "An internal disk, a USB drive or a network share."
choosers.new_destination.local_before  = "A folder with enough free space. Nothing to sign in to."
choosers.new_destination.drive_free    = "{drive} has {free} free"
choosers.new_destination.onedrive      = "OneDrive"
choosers.new_destination.onedrive_body = "Written into your OneDrive folder; the OneDrive app uploads it."
choosers.new_destination.onedrive_before = "OneDrive signed in on this PC."
choosers.new_destination.onedrive_found = "Found {path}"
choosers.new_destination.onedrive_not_found = "No OneDrive folder found — you can still type one"
choosers.new_destination.already_a_destination = "already a destination"
choosers.new_destination.free          = "{free} free"
choosers.new_destination.google        = "Google Drive"
choosers.new_destination.google_body   = "Sign in with Google, or use the folder the Google Drive app keeps on this PC."
choosers.new_destination.google_before = "A Google account. Signing in opens your browser once; superbackup can only see files it created."
choosers.new_destination.google_sign_in = "Sign in with Google"
choosers.new_destination.google_app_folder = "Use the Drive app's folder"
choosers.new_destination.google_app_not_found = "Google Drive app not found — sign-in is the way here"
choosers.new_destination.google_app_found = "Google Drive app found at {path}"
choosers.new_destination.google_account_saved = "1 Google account already signed in" | "{n} Google accounts already signed in"
choosers.new_destination.s3            = "S3-compatible storage"
choosers.new_destination.s3_body       = "A bucket at any provider that speaks S3."
choosers.new_destination.s3_before     = "An access key and secret from the provider, and a bucket (or permission to create one)."
choosers.new_destination.s3_other      = "Other…"
choosers.new_destination.s3_saved      = "Saved provider: {provider} — no destination uses it yet" | "Saved provider: {provider} — 1 destination uses it" | "Saved provider: {provider} — {n} destinations use it"
choosers.new_destination.s3_saved_many = "{n} saved providers"
choosers.new_destination.s3_none_saved = "No provider saved yet — you add one on the way"
choosers.new_destination.copy          = "A copy of another destination"
choosers.new_destination.copy_body     = "Keeps an identical second copy of a destination you already have, brought up to date after each backup."
choosers.new_destination.copy_before   = "An existing destination to copy from, and any of the kinds above to copy to."
choosers.new_destination.copy_have     = "You have 1 destination that can be copied: {names}" | "You have {n} destinations that can be copied: {names}"
choosers.new_destination.copy_none     = "Add a first destination to copy it"
choosers.new_destination.copy_to       = "Then choose where the copy goes — any kind below except a plain copy of the files."
choosers.new_destination.copy_banner   = "The next destination you make will be a copy of {source}."
choosers.new_destination.copy_cancel   = "Not a copy"
choosers.new_destination.mirror        = "A plain copy of the files"
choosers.new_destination.mirror_body   = "The files as they are, in a folder you can open without superbackup. Only the latest state of each."
choosers.new_destination.mirror_before = "A folder with room for everything the job covers."
choosers.new_destination.mirror_warning = "The one kind that is not encrypted, and it keeps no history"
choosers.new_destination.have          = "You already have"
choosers.new_destination.have_none     = "No destination yet. The first one is where every job starts."
choosers.new_destination.kind_pc       = "On this PC"
choosers.new_destination.kind_cloud    = "Cloud drive"
choosers.new_destination.kind_object   = "Object storage"
choosers.new_destination.kind_mirror   = "Plain copy"
choosers.new_destination.copy_of       = "copy of {source}"
choosers.new_destination.verified      = "Verified"
choosers.new_destination.not_verified  = "Not verified"
choosers.new_destination.off           = "Off"
choosers.new_destination.advice_cloud  = "Both of your copies are in the cloud."
choosers.new_destination.advice_cloud_all = "All of your copies are in the cloud."
choosers.new_destination.advice_cloud_one = "Your only copy is in the cloud."
choosers.new_destination.advice_cloud_body = " A folder on a second disk or an external drive makes restores fast and works with no internet."
choosers.new_destination.advice_local  = "Everything is on this PC"
choosers.new_destination.advice_local_body = " — add a copy somewhere else."
choosers.new_destination.advice_good   = "One copy on this PC and one elsewhere"
choosers.new_destination.advice_good_body = " — that is the set-up to have."
choosers.new_destination.advice_first  = "Two copies in two places"
choosers.new_destination.advice_first_body = " is the set-up to aim for: one on this PC for fast restores, one somewhere else."
choosers.new_destination.providers_note = "Storage providers — saved access keys such as StorJ — are now a tab inside Destinations."
choosers.new_destination.change_kind   = "Choose another kind"
choosers.new_destination.nothing_open  = "No destination is being made"
choosers.new_destination.nothing_open_body = "Start one by choosing where backups should go."
choosers.new_destination.name_local    = "External drive"
choosers.new_destination.name_onedrive = "OneDrive"
choosers.new_destination.name_s3       = "Offsite bucket"
choosers.new_destination.name_mirror   = "Plain copy"
choosers.new_destination.name_google   = "Google Drive"

### Containers and WSL as built

What the two sections say now that they are drawn from the background
service. `sections.list.*` is the list every screen shares;
`sections.docker.*` and `sections.wsl.*` are the screens. A line with
several variants lists each, separated by `|`.

Nothing here offers to remove, prune, pull or pause: the background
service does none of them from the window, and a string for a button that
is not drawn would be a promise. Backing up is the section after this one,
and restoring the one after that.

#### Sidebar, engine card and status strip: additions

```
sections.nav.chip_refused              = "refused"
sections.engine.refused_short          = "Refused the connection"
sections.engine.not_allowed            = "This account is not allowed"
sections.engine.reading                = "Reading the engine…"
sections.engine.unseen                 = "Docker: the background service cannot see your engines"
sections.engine.unseen_short           = "Not visible to the service"
sections.engine.status_docker_reading  = "Docker: {context}"
sections.engine.tooltip_docker_reading = "Docker: {context}"
sections.engine.status_docker_refused  = "Docker: {context} · refused the connection"
```

#### The states with nothing to list: additions

```
sections.state.off_retry               = "It is tried again every 5 seconds, and the list comes back by itself."
sections.state.denied_fix              = "Add your account to the docker-users group, then sign out and in again" | "Add your account to the docker group, then sign out and in again"
```

#### Settings: Containers & WSL, the backup settings

These are the background service's settings (`settings.containers`), shown
and changed here; the lines that said "Not in use yet" are gone.

```
sections.containers.mode_body          = "What a new job starts from. Each job can choose its own."
sections.containers.timeout_body       = "After that its engine kills it. A container that sets its own stop period keeps it."
sections.containers.images_body        = "An image no registry has is always kept in full."
sections.containers.images_none        = "Not at all"
sections.containers.in_use_wait        = "Wait up to {minutes} min, then skip"
sections.containers.staging_default    = "The default, in superbackup's data folder"
sections.containers.staging_body       = "Volume copies, full image copies and whole-distribution exports are written here first, unencrypted, then backed up. It needs room for the largest run."
sections.containers.staging_delete_body = "Off keeps the last run's files, unencrypted, until the same job runs again."
```

#### The list pattern

```
sections.list.select_all               = "Select every row"
sections.list.select_row               = "Select this row"
sections.list.clear                    = "Clear  Esc"
sections.list.filter                   = "Filter"
sections.list.keys                     = "Space selects · Shift+click selects a range · Enter opens"
sections.list.keys_read                = "↑ ↓ move · Esc clears the filter"
sections.list.keys_plain               = "↑ ↓ move · Enter opens"
sections.list.clear_filter             = "Clear the filter"
sections.list.truncated                = "There are more than the background service lists at once. The filter only sees these."
sections.list.selected                 = "{count} selected"
sections.list.refreshed                = "{what} · refreshed {at}"
sections.list.not_refreshed            = "{what} · not refreshed since {at} — F5 tries again"
sections.list.waiting                  = "{what} · waiting for {context}…"
sections.list.failed                   = "{what} · could not be refreshed: {reason}"
sections.list.nothing_matches          = "Nothing matches “{query}”"
sections.list.none_in_filter           = "No {} {what}"
```

#### Containers: lists, the container page, actions

```
sections.docker.all                    = "All"
sections.docker.running                = "Running"
sections.docker.stopped                = "Stopped"
sections.docker.in_use                 = "In use"
sections.docker.unused                 = "Unused"
sections.docker.group_project          = "Group: Compose project"
sections.docker.group_none             = "Group: None"
sections.docker.group_tooltip          = "Group the containers by Compose project, or list them as one"
sections.docker.not_in_project         = "Not in a Compose project"
sections.docker.project_note           = "Compose project"
sections.docker.name                   = "Name"
sections.docker.image                  = "Image"
sections.docker.state                  = "State"
sections.docker.ports                  = "Ports"
sections.docker.volumes                = "Volumes"
sections.docker.actions                = "Actions"
sections.docker.compose                = "Compose"
sections.docker.repository             = "Repository"
sections.docker.tag                    = "Tag"
sections.docker.used_by                = "Used by"
sections.docker.id                     = "ID"
sections.docker.size                   = "Size"
sections.docker.driver                 = "Driver"
sections.docker.scope                  = "Scope"
sections.docker.subnet                 = "Subnet"
sections.docker.containers             = "Containers"
sections.docker.created                = "Created"
sections.docker.folder                 = "Folder"
sections.docker.services               = "Services"
sections.docker.start                  = "Start"
sections.docker.stop                   = "Stop"
sections.docker.restart                = "Restart"
sections.docker.logs                   = "Logs"
sections.docker.open_terminal          = "Open terminal"
sections.docker.start_key              = "Start  (S)"
sections.docker.stop_key               = "Stop  (S)"
sections.docker.restart_key            = "Restart  (Shift+R)"
sections.docker.logs_key               = "Logs  (L)"
sections.docker.terminal_key           = "Open terminal  (Ctrl+T)"
sections.docker.start_for_terminal     = "Start it to open a terminal"
sections.docker.start_to_restart       = "It is not running: start it instead"
sections.docker.no_docker_cli          = "The docker command was not found on this PC, and a terminal in a container is the docker command"
sections.docker.working                = "Working…"
sections.docker.none_to_start          = "None of these is stopped"
sections.docker.none_to_stop           = "None of these is running"
sections.docker.verb_start             = "start"
sections.docker.verb_stop              = "stop"
sections.docker.verb_restart           = "restart"
sections.docker.stop_body              = "Each is asked to exit, and is killed if it has not after its own timeout. Nothing is removed, and each can be started again."
sections.docker.stop_rm                = "created with --rm: its engine deletes it when it stops"
sections.docker.cancel                 = "Cancel"
sections.docker.go_volumes             = "Go to Volumes"
sections.docker.empty_compose_body     = "A project appears here while it has containers. One that is fully down has none, so its engine does not report it."
sections.docker.built_here             = "Built here"
sections.docker.built_here_tooltip     = "It has no registry digest, so it was built on this PC and cannot be pulled again"
sections.docker.not_in_use             = "not in use"
sections.docker.no_tag                 = "<none>"
sections.docker.built_in               = "Built in"
sections.docker.anonymous              = "anonymous"
sections.docker.networks_note          = "A network holds no data of its own: its engine makes it again from the container and Compose configuration."
sections.docker.open_project           = "Show this project's containers"
sections.docker.measure                = "Measure sizes"
sections.docker.measure_again          = "Measure again"
sections.docker.measure_tooltip        = "Has the engine walk every volume. On a large one that takes minutes, so it is done only when asked for"
sections.docker.measuring              = "Measuring…"
sections.docker.unmeasured             = "—"
sections.docker.unmeasured_tooltip     = "Not measured yet"
sections.docker.tab_overview           = "Overview"
sections.docker.tab_mounts             = "Mounts & volumes"
sections.docker.tab_env                = "Environment"
sections.docker.tab_logs               = "Logs"
sections.docker.card_details           = "Details"
sections.docker.card_env               = "Environment"
sections.docker.started                = "Started"
sections.docker.command                = "Command"
sections.docker.network                = "Network"
sections.docker.restart_policy         = "Restart policy"
sections.docker.platform               = "Platform"
sections.docker.written                = "Written outside volumes"
sections.docker.database               = "Database"
sections.docker.none                   = "none"
sections.docker.never_started          = "never"
sections.docker.auto_remove            = "Created with --rm: its engine deletes it when it stops."
sections.docker.copy_id                = "Copy the ID"
sections.docker.copy_name              = "Copy the name"
sections.docker.copied                 = "Copied"
sections.docker.type                   = "Type"
sections.docker.source                 = "Source"
sections.docker.mounted_at             = "Mounted at"
sections.docker.access                 = "Access"
sections.docker.read_write             = "read and write"
sections.docker.read_only              = "read only"
sections.docker.kind_volume            = "Volume"
sections.docker.kind_folder            = "Folder"
sections.docker.kind_tmpfs             = "tmpfs"
sections.docker.no_mounts              = "This container mounts nothing: all it has written is inside it."
sections.docker.env_note               = "Only the names are shown. The values never leave the background service — a container's environment is where its passwords are — so there is nothing here to reveal."
sections.docker.env_secret             = "looks like a secret"
sections.docker.no_env                 = "This container has no environment variables."
sections.docker.refresh                = "Refresh"
sections.docker.timestamps             = "Timestamps"
sections.docker.copy_all               = "Copy all"
sections.docker.logs_older             = "Older lines are not shown."
sections.docker.logs_empty             = "Nothing has been written to this container's log."
sections.docker.logs_reading           = "Reading the log…"
sections.docker.logs_note              = "A tail, not a stream: it is read when this tab opens and when you ask again."
sections.docker.page_gone_title        = "This container no longer exists"
sections.docker.back_to_list           = "Back to Containers"
sections.docker.reading                = "Reading the container…"
sections.docker.looking                = "Looking for a Docker engine…"
sections.docker.look_again             = "Look again"
sections.docker.unknown_title          = "The background service could not look for an engine"
sections.docker.service_title          = "The background service cannot see your Docker engines"
sections.docker.service_body           = "It is running as the machine service, under an account that does not have your Docker contexts. It looked at the usual addresses and found no engine there. Yours may well be running."
sections.docker.service_foot           = "Run superbackup as yourself rather than as the service and they are found."
sections.docker.service_settings       = "Machine service settings"
sections.docker.other_engines          = "The other engines on this PC:"
sections.docker.off_no_start           = "superbackup cannot start an engine for you"
sections.docker.reading_engine         = "Reading the engine…"
sections.docker.running_on             = "{running} running · context {context}"
sections.docker.on_context             = "context {context}"
sections.docker.count                  = "1 {one}" | "{n} {many}"
sections.docker.project_note           = "Compose project · {path}"
sections.docker.started                = "Started {name}"
sections.docker.stopped                = "Stopped {name}"
sections.docker.restarted              = "Restarted {name}"
sections.docker.already_running        = "{name} was already running"
sections.docker.already_stopped        = "{name} was not running"
sections.docker.stopped_and_gone       = "Stopped {name}. It was created with --rm, so its engine has removed it."
sections.docker.could_not              = "Could not {verb} {name}"
sections.docker.failed_tooltip         = "Could not {verb} it: {reason}"
sections.docker.gone                   = "{name} no longer exists on {context}"
sections.docker.terminal_failed        = "Could not open a terminal in {name}"
sections.docker.stop_title             = "Stop {count} containers?"
sections.docker.restart_title          = "Restart {count} containers?"
sections.docker.restart_count          = "Restart {count}"
sections.docker.stop_count             = "Stop {count}"
sections.docker.selection              = "{r} running" | "{s} stopped" | "{r} running · {s} stopped"
sections.docker.empty_title            = "No containers on {context} yet"
sections.docker.empty_body             = "Containers made with docker run or docker compose up appear here within a second or two. {} and {} are on this engine." | "image" | "images" | "volume" | "volumes"
sections.docker.empty_kind             = "No {what} on {context}"
sections.docker.services_running       = "{running} of {total} running"
sections.docker.measured               = "sizes measured {at}"
sections.docker.measure_failed         = "The sizes could not be measured: {reason}"
sections.docker.env_summary            = "variable" | "variables" | "{} · {n} look like secrets"
sections.docker.env_more               = "and {more} more"
sections.docker.logs_read              = "The last {} · read {at}" | "line" | "lines"
sections.docker.logs_failed            = "The log could not be read: {reason}"
sections.docker.page_gone_body         = "It was removed from {context}, or it was on another engine."
sections.docker.detail_failed          = "The container could not be read: {reason}"
sections.docker.unusable_title         = "superbackup cannot talk to {name}"
sections.docker.unusable_body          = "The engine at {endpoint} was found, but it is not one this version can use. {reason}"
sections.docker.use_engine             = "Use {name}"
sections.docker.listing_failed         = "{context} stopped answering"
```

#### WSL: the list and the distribution page

```
sections.wsl.name                      = "Name"
sections.wsl.version                   = "Version"
sections.wsl.state                     = "State"
sections.wsl.on_disk                   = "On disk"
sections.wsl.actions                   = "Actions"
sections.wsl.default                   = "Default"
sections.wsl.default_tooltip           = "What a bare wsl command starts"
sections.wsl.running                   = "Running"
sections.wsl.stopped                   = "Stopped"
sections.wsl.busy                      = "Busy"
sections.wsl.unknown                   = "Unknown"
sections.wsl.terminal                  = "Open terminal  (Ctrl+T)"
sections.wsl.terminal_starts           = "Open terminal — starts it, because it is stopped  (Ctrl+T)"
sections.wsl.name_unusable             = "Its name is not one superbackup will put on a command line, so it cannot be opened from here"
sections.wsl.managed_title             = "Managed by other apps"
sections.wsl.open_page                 = "Open the distribution's page  (Enter)"
sections.wsl.keys                      = "↑ ↓ move · Enter opens · Ctrl+T opens a terminal"
sections.wsl.managed_sub               = "listed only"
sections.wsl.managed_unknown           = "a container engine"
sections.wsl.managed_note              = "These hold a container engine's own files and are rebuilt by reinstalling it. Show them as ordinary distributions in Settings → Containers & WSL."
sections.wsl.looking                   = "Asking WSL for its distributions…"
sections.wsl.none_title                = "No distributions yet"
sections.wsl.none_body                 = "Install one with wsl --install -d Ubuntu."
sections.wsl.only_managed              = "None of your own. What is below belongs to a container engine."
sections.wsl.not_windows_title         = "WSL is part of Windows"
sections.wsl.not_windows_body          = "This computer is not running Windows, so there are no WSL distributions on it."
sections.wsl.service_title             = "The background service cannot see your distributions"
sections.wsl.service_body              = "It is running as the machine service. A WSL distribution belongs to the account that installed it, and that is not the service's account — so it sees none, which is not the same as there being none."
sections.wsl.failed_title              = "WSL did not answer"
sections.wsl.unknown_title             = "The background service could not ask WSL"
sections.wsl.card_details              = "Details"
sections.wsl.system                    = "System"
sections.wsl.default_user              = "Default user"
sections.wsl.disk                      = "On disk"
sections.wsl.disk_note                 = "The size of its virtual disk file. That is an upper bound on what it holds: the file does not shrink when files inside it are deleted."
sections.wsl.location                  = "Location"
sections.wsl.default_row               = "Default distribution"
sections.wsl.yes                       = "Yes"
sections.wsl.no                        = "No"
sections.wsl.managed_by                = "Managed by"
sections.wsl.not_said                  = "WSL does not say"
sections.wsl.page_gone_title           = "This distribution is no longer registered"
sections.wsl.page_gone_body            = "It was unregistered, or renamed, outside superbackup."
sections.wsl.back_to_list              = "Back to Distributions"
sections.wsl.page_note                 = "Starting and stopping a distribution is WSL's to do: opening a terminal starts it, and wsl --terminate in any terminal stops it."
sections.wsl.version_line              = "WSL {v} · kernel {k}" | "WSL {v}" | "kernel {k}"
sections.wsl.wsl_n                     = "WSL {version}"
sections.wsl.managed_count             = "1 managed by another app" | "{n} managed by other apps"
sections.wsl.managed_row               = "Managed by {by} — its containers are listed under Containers"
sections.wsl.terminal_failed           = "Could not open a terminal in {name}"
sections.wsl.uid                       = "uid {uid}"
```

### Backing up containers and distributions

The strings of the sheet that makes a containers or WSL job, of the job
editor's Sources for those jobs, of the Jobs list's `Backs up` column, of a
run of one, and of the two Snapshots pages. They live in `mod backup` of
`crates/app/src/gui/copy_sections.rs`; keys are `sections.backup.<name>`.

Three rules shaped them. What a run would do is the background service's
answer, so its sentences (a warning, a refusal, what a scheduled WSL run
does) are drawn as it wrote them and have no key here. Restoring has its
own section after this one: what is said here is that `Restore…` shows what
a restore would do first, and that each snapshot carries a `RESTORE.txt`.
And the names of how a container is held still (`Stop the container —
safest`, `Pause the container`, `Copy while it runs — may be inconsistent`)
are the ones Settings › Containers & WSL already uses, so that one choice
has one name.

#### The ways in

```
sections.backup.back_up                = "Back up…"
sections.backup.back_up_key            = "Back up…  (B)"
sections.backup.back_up_count          = "Back up {n}…"
sections.backup.back_up_project        = "Back up this project…"
sections.backup.name_unusable          = "Its name is not one superbackup will put on a command line, so it cannot be backed up from here"
```

#### The containers sheet (S7)

```
sections.backup.title_containers       = "Back up containers" | "Back up 1 container" | "Back up {n} containers"
sections.backup.title_volumes          = "Back up volumes" | "Back up 1 volume" | "Back up {n} volumes"
sections.backup.title_project          = "Back up the project {project}"
sections.backup.on_engine              = "On {engine}. The result is an ordinary job, and nothing runs until it is created."
sections.backup.steps                  = "What to include" | "Where and when"
sections.backup.which                  = "Which containers"
sections.backup.which_note             = "Tick a project to take every service in it, now and later. Tick containers to take exactly those: new ones are never added on their own."
sections.backup.every                  = "Every container on this engine"
sections.backup.every_note             = "now and later"
sections.backup.project_note           = "Compose project · all of it"
sections.backup.in_project             = "with its project"
sections.backup.in_every               = "with every container"
sections.backup.not_here               = "not on this engine now"
sections.backup.project_short          = "Compose project"
sections.backup.service_note           = "Compose service"
sections.backup.engine_off             = "The engine is not answering, so what is on it cannot be listed. What is chosen is shown as it stands."
sections.backup.database               = "database"
sections.backup.no_containers          = "This engine has no containers."
sections.backup.no_volumes             = "This engine has no volumes."
sections.backup.kept                   = "What is kept"
sections.backup.config                 = "Configuration"
sections.backup.config_body            = "How each container is made: its image, ports, environment, mounts and labels. Always kept."
sections.backup.images                 = "Images"
sections.backup.volumes                = "Named volumes"
sections.backup.volumes_body           = "The data. Untick it to keep only how each container is made, without what it has stored."
sections.backup.at                     = "at {path}"
sections.backup.no_named_volumes       = "The containers chosen use no named volume."
sections.backup.host_folders           = "Folders on this PC"
sections.backup.host_folders_body      = "Never part of a container backup. A folder job backs them up."
sections.backup.in_job                 = "in the job {job}"
sections.backup.compose_files          = "Compose files"
sections.backup.compose_files_body     = "A project's compose files, when they are on this PC."
sections.backup.own_volumes            = "Volumes on their own"
sections.backup.own_volumes_body       = "Only the data in the volumes ticked here. A running container that uses one is not stopped for it; what a run would do says how each copy is taken."
sections.backup.used_by                = "used by {names}"
sections.backup.not_used               = "not in use"
sections.backup.overrides_kept         = "This job has settings of their own for 1 container, made from a terminal. They are kept as they are." | "This job has settings of their own for {n} containers, made from a terminal. They are kept as they are."
sections.backup.while                  = "While a container's volumes are copied"
sections.backup.stop_body              = "It is stopped, its volumes are copied, and it is started again."
sections.backup.pause_body             = "Frozen while its volumes are copied. What it had not yet written to disk is not in the copy."
sections.backup.live_body              = "Nothing is interrupted. A file that changes during the copy can come out half written."
sections.backup.left_alone             = "A container that writes to none of the volumes being copied is left as it is, whichever is chosen."
sections.backup.whole_project          = "This job interrupts a whole Compose project at once, so its services are captured at the same moment. That was set from a terminal and is kept."
sections.backup.timeout_unit           = "seconds"
sections.backup.started_again          = "Whatever a run stops or pauses, it starts again as soon as the files are copied."
```

#### What a run would do: the plan

```
sections.backup.plan                   = "What a run would do"
sections.backup.plan_asking            = "Asking the background service…"
sections.backup.plan_nothing           = "Choose something and the background service says what a run of it would stop, and for how long."
sections.backup.plan_failed            = "The background service could not work this out: {reason}"
sections.backup.plan_failed_note       = "The job can still be created. A run looks again before it stops anything."
sections.backup.plan_again             = "Ask again"
sections.backup.refused                = "A run started now would stop before touching anything"
sections.backup.nothing_interrupted    = "Nothing is stopped or paused."
sections.backup.action_stop            = "stopped"
sections.backup.action_pause           = "paused"
sections.backup.action_none            = "left as it is"
sections.backup.up_to                  = "given up to {time} to exit"
sections.backup.down_none              = "Nothing is down at any point."
sections.backup.down_about             = "Down for about {time}"
sections.backup.down_between           = "Down for between {low} and {high}"
sections.backup.down_note              = "While the volumes are copied to this PC's disk. The upload comes afterwards, with everything running again."
sections.backup.at_least               = "At least: the engine did not say how large 1 part is." | "At least: the engine did not say how large {n} parts are."
sections.backup.staging                = "Needs {need} of room in {dir}"
sections.backup.staging_free           = "{free} is free there"
sections.backup.first_run              = "A first run adds at most {bytes} to a destination. Later runs add what changed."
sections.backup.plan_containers        = "Containers"
sections.backup.plan_volumes           = "Volumes copied"
sections.backup.plan_images            = "Images"
sections.backup.copied_stopped         = "copied while stopped"
sections.backup.copied_paused          = "copied while paused"
sections.backup.copied_live            = "copied while in use"
sections.backup.copied_unknown         = "how it is copied was not said"
sections.backup.image_full             = "full copy"
sections.backup.image_reference        = "reference only"
sections.backup.size_unknown           = "size not reported"
```

#### Where and when

```
sections.backup.name                   = "Job name"
sections.backup.name_every             = "Every container"
sections.backup.name_wsl               = "{distro} (WSL)"
sections.backup.name_service           = "{project} {service}"
sections.backup.name_containers        = "1 container" | "{n} containers"
sections.backup.name_volumes           = "1 volume" | "{n} volumes"
sections.backup.send_to                = "Send it to"
sections.backup.plain_refused          = "A plain copy is not encrypted, so it cannot hold this backup"
sections.backup.plain_ticked           = "{name} is a plain copy, and nothing written to it is encrypted. A run of this job stops before touching anything while it is ticked."
sections.backup.destination_off        = "This destination is turned off"
sections.backup.destination_gone       = "A destination that was chosen no longer exists"
sections.backup.no_destinations        = "There is no destination yet. Make one under Destinations, then come back."
sections.backup.no_repository          = "None of the destinations is encrypted, and this backup needs one that is. Make one under Destinations, then come back."
sections.backup.schedule               = "Schedule"
sections.backup.schedule_note          = "The job's editor has every other schedule."
sections.backup.keep                   = "Kept for as long as each destination keeps its snapshots. The job's editor can give this job a rule of its own."
sections.backup.encrypted              = "Encrypted on this PC before it is sent. Later runs upload only what changed."
sections.backup.restore_txt            = "Each snapshot carries a RESTORE.txt with the commands that put it back by hand."
sections.backup.cancel                 = "Cancel"
sections.backup.back                   = "Back"
sections.backup.continue               = "Continue — where and when"
sections.backup.create                 = "Create job"
sections.backup.create_and_run         = "Create and back up now"
sections.backup.unlock_to_run          = "Unlock the vault to run it"
sections.backup.service_gone           = "The background service is not answering, so the job cannot be made"
sections.backup.nothing_chosen         = "Nothing is chosen yet"
sections.backup.waiting_for_plan       = "Waiting to hear what a run would do"
sections.backup.refused_short          = "A run of this would stop at once: the reason is on the sheet"
sections.backup.no_destination_chosen  = "Choose where it goes"
sections.backup.creating               = "Creating the job…"
sections.backup.create_failed          = "The job was not created: {reason}"
```

#### The WSL sheet (S11)

```
sections.backup.title_wsl              = "Back up a distribution" | "Back up {name}"
sections.backup.wsl_line               = "WSL {v} distribution · {disk} on disk · {state}" | "WSL distribution · {state}"
sections.backup.wsl_result             = "The result is an ordinary job, and nothing runs until it is created."
sections.backup.distribution           = "Distribution"
sections.backup.no_distributions       = "There is no distribution of your own to back up."
sections.backup.what_wsl               = "What to back up"
sections.backup.whole                  = "The whole distribution"
sections.backup.whole_body             = "Everything in it, as one export. Later runs upload only the parts that changed."
sections.backup.must_stop              = "{name} has to be stopped while it is exported."
sections.backup.must_stop_body         = "Everything running in it ends: terminals, servers and editor sessions."
sections.backup.in_use                 = "If it is in use when a scheduled backup starts"
sections.backup.wait                   = "Wait for it this long"
sections.backup.wait_unit              = "minutes"
sections.backup.by_hand_note           = "A run you start yourself does not wait: it exports."
sections.backup.state_now              = "It is {state} now."
sections.backup.wsl_down_about         = "The export takes about {time}"
sections.backup.wsl_down_between       = "The export takes between {low} and {high}"
sections.backup.wsl_down_note          = "The distribution cannot be used for that long. An estimate from the size of its disk: no export of it has been timed."
sections.backup.wsl_down_unknown       = "How long the export takes is not known: the size of its disk was not read."
```

#### The Jobs list (S8)

```
sections.backup.col_backs_up           = "Backs up"
sections.backup.type_all               = "All"
sections.backup.type_folders           = "Folders"
sections.backup.type_containers        = "Containers"
sections.backup.type_wsl               = "WSL"
sections.backup.type_keys              = "SSH keys"
sections.backup.type_vault             = "Vault"
sections.backup.backs_up               = "{kind} · {what}"
sections.backup.folders                = "no folders" | "1 folder" | "{n} folders"
sections.backup.subject_all            = "every container"
sections.backup.subject_nothing        = "nothing chosen"
sections.backup.subject_and_more       = "{first} +{more}"
```

#### The job editor's Sources, for these two kinds (S16)

```
sections.backup.editor_engine          = "On {label}."
sections.backup.editor_engine_elsewhere = "On {label}. The window is showing {shown}, so what is on this job's engine is not listed here; what the job covers is shown as it was saved."
sections.backup.editor_engine_off      = "On {label}. It is not answering, so what is on it is not listed here; what the job covers is shown as it was saved."
```

#### While it runs (S8)

```
sections.backup.phase                  = "Looking at what is there" | "Recording how each container is made" | "Saving images" | "Stopping what has to be stopped" | "Copying volumes to this PC's disk" | "Starting things again" | "Writing down what was backed up" | "Exporting the distribution"
sections.backup.phase_upload           = "Sending it to the destinations"
sections.backup.step                   = "Step: {words}"
sections.backup.staged                 = "{done} of {total} copied to this PC's disk"
sections.backup.down_now               = "Down for this backup right now: {names}"
sections.backup.down_now_body          = "Each is started again as soon as its files are copied."
sections.backup.wsl_down_now           = "{name} is stopped for this backup right now"
sections.backup.wsl_down_now_body      = "Everything that was running in it has ended."
sections.backup.left_stopped           = "A backup stopped this and could not start it again: {names}"
sections.backup.left_stopped_containers = "Go to Containers"
sections.backup.left_stopped_wsl       = "Go to Distributions"
sections.backup.left_stopped_dismiss   = "Dismiss"
```

#### Snapshots

```
sections.backup.snap_job               = "Job"
sections.backup.snap_when              = "When"
sections.backup.snap_size              = "Size"
sections.backup.snap_holds             = "Holds"
sections.backup.snap_at                = "Destination"
sections.backup.snap_unknown           = "—"
sections.backup.snap_interrupted       = "interrupted"
sections.backup.snap_interrupted_tooltip = "The run that made it did not finish, so it is not a whole copy"
sections.backup.snapshots_locked       = "The vault is locked"
sections.backup.snapshots_locked_body  = "Listing snapshots reads the destinations, and that needs it unlocked."
sections.backup.snapshots_unlock       = "Unlock…"
sections.backup.snapshots_no_service   = "The background service is not answering"
sections.backup.snapshots_no_service_body = "It is what reads the destinations. The list comes back when it does."
sections.backup.snapshots_no_job_containers = "No job backs up containers yet"
sections.backup.snapshots_no_job_wsl   = "No job backs up a distribution yet"
sections.backup.snapshots_no_job_body  = "A snapshot is made each time such a job runs."
sections.backup.snapshots_none         = "No snapshots yet"
sections.backup.snapshots_none_body    = "1 job makes them, and it has not finished a run." | "{n} jobs make them, and none has finished a run."
sections.backup.snapshots_reading      = "Reading the destinations…"
sections.backup.snapshots_failed       = "{destination} could not be read: {reason}"
sections.backup.snapshots_again        = "Read again"
sections.backup.snapshots_count        = "1 snapshot" | "{n} snapshots"
sections.backup.snapshots_restore_note = "Restore… shows what a restore would do before anything is changed. Each snapshot also carries a RESTORE.txt with the commands that put it back by hand."
sections.backup.holds_containers       = "1 container: {names}" | "{n} containers: {names}"
```

### Restoring containers and distributions

The strings of the two restore pages (S9 and S12), of a restore while it
runs and of what it says when it is over. They live in `mod restore` of
`crates/app/src/gui/copy_sections.rs`; keys are `sections.restore.<name>`.
A line with several variants lists each, separated by `|`.

Four rules shaped them. What a restore would create, remove, start and
check is the background service's answer, so every row, step, check,
warning, note and refusal is drawn as it wrote it and has no key here; so
is each way past a check, whose words are the service's and become a
button only where the page has the control they name. What is removed is
never paraphrased: the red heading lists the service's own rows, and the
word to type is a name out of its plan, or `replace` where no one name
stands for the list. The safety copy of a replaced distribution is said
with its path, that it is not encrypted, and that superbackup never deletes
it, in the place where the removal is confirmed and again when it is over.
And nothing is said that is not built: there is no string for an engine's
free space, a registry check, how long it will take, restoring a Compose
project under another name, single files out of an export, or making a
distribution the default.

#### The ways in

```
sections.restore.restore             = "Restore…"
sections.restore.no_job              = "The job that made this snapshot no longer exists, so it cannot be restored from here"
```

#### The page

```
sections.restore.title_containers    = "Restore containers"
sections.restore.title_wsl           = "Restore a distribution"
sections.restore.title               = "{job} · {when}"
sections.restore.title_newest        = "{job} · newest snapshot"
sections.restore.nothing_open        = "No restore is open"
sections.restore.nothing_open_body   = "A restore starts from a snapshot. Choose one under Snapshots."
sections.restore.to_snapshots        = "Go to Snapshots"
```

#### Which snapshot

```
sections.restore.snapshot            = "Snapshot"
sections.restore.snapshot_note       = "What {job} has stored, newest first."
sections.restore.snapshot_line       = "{size} · {destination}"
sections.restore.newest              = "The newest snapshot"
sections.restore.newest_body         = "Of the job {job}. Which one that is, and when it was taken, is part of what the background service says about this restore."
```

#### What to restore: containers (S9)

```
sections.restore.what                = "What to restore"
sections.restore.only                = "Which containers"
sections.restore.only_note           = "Untick a container to leave it out of this restore."
sections.restore.only_none           = "Tick at least one container."
sections.restore.as_new              = "As new containers"
sections.restore.as_new_body         = "Creates what is in the snapshot beside what exists, with its own copies of the volumes. A name that is taken gets an ending. Nothing that exists is changed."
sections.restore.replace             = "Replace what is there"
sections.restore.replace_body        = "Stops and removes each container of the same name, deletes its volumes, and puts the snapshot in their place. Everything written since the snapshot was taken is lost. Asks you to type a name first."
sections.restore.destructive         = "Destructive"
sections.restore.volumes_only        = "Volumes only"
sections.restore.volumes_only_body   = "Puts the volumes back, into new volumes or over the ones that exist. No container is created."
sections.restore.volumes_new         = "Into new volumes"
sections.restore.volumes_over        = "Over the volumes that exist"
sections.restore.volumes_over_body   = "Deletes each existing volume of the same name first. Asks you to type a name first."
sections.restore.images_only         = "Images only"
sections.restore.images_only_body    = "Loads the images the snapshot holds back into the engine. No container or volume is created."
sections.restore.extract             = "Extract files to a folder"
sections.restore.extract_body        = "Writes the volume contents, the configuration and the compose files to a folder on this PC. Needs no Docker engine."
sections.restore.container_suffix    = "A container whose name is taken gets the ending"
sections.restore.volume_suffix       = "A volume whose name is taken gets the ending"
sections.restore.start               = "Start what was running when it was backed up"
sections.restore.start_note          = "Unticked, everything is created stopped, for you to look at first."
sections.restore.pull                = "Let the engine download an image that is not in the backup"
sections.restore.ports               = "Publish on other ports"
sections.restore.ports_note          = "A port as the snapshot recorded it, and the port to publish it on instead."
sections.restore.port_from           = "Port in the snapshot"
sections.restore.port_to             = "Publish it on"
sections.restore.port_add            = "Add a port"
sections.restore.port_remove         = "Remove this port"
sections.restore.port_not_number     = "A port is a number from 1 to 65535. A row is left out until both of its ports are."
sections.restore.folder              = "Folder"
sections.restore.folder_note         = "A new folder, or an empty one, given in full."
sections.restore.browse              = "Browse…"
sections.restore.engine              = "Restore onto"
sections.restore.engine_same         = "The engine it was backed up on"
```

#### What to restore: a distribution (S12)

```
sections.restore.wsl_as_new          = "As a new distribution"
sections.restore.wsl_as_new_body     = "Imports the snapshot under a name nothing has, in a folder of its own. What is installed now is not touched and keeps running."
sections.restore.wsl_replace         = "Replace the distribution"
sections.restore.wsl_replace_body    = "Unregisters the distribution of that name, which deletes its disk, and imports the snapshot in its place. Everything changed inside it since the snapshot was taken is deleted. Asks you to type its name first."
sections.restore.wsl_save            = "Save the export file"
sections.restore.wsl_save_body       = "Writes the snapshot's export, a tar file, to this PC, to import by hand or on another PC with wsl --import. Needs no WSL."
sections.restore.name                = "Name"
sections.restore.name_note           = "Left empty, the background service chooses one."
sections.restore.name_default        = "Left empty, it is {name}."
sections.restore.location            = "Folder for its disk"
sections.restore.location_note       = "Left empty, the background service chooses one."
sections.restore.location_default    = "Left empty, it is {location}."
sections.restore.default_user        = "Open it as the user it opened as when it was backed up"
sections.restore.default_user_note   = "An imported distribution opens as root otherwise."
sections.restore.wsl_start           = "Start it once when it is imported"
sections.restore.wsl_start_note      = "To see that it boots."
sections.restore.safety_copy         = "Export what is there now to a file first"
sections.restore.safety_copy_note    = "The file stays on this PC. It is not encrypted, and superbackup never deletes it."
sections.restore.safety_copy_off     = "Unticked, nothing is kept of what is there now."
sections.restore.volume_copy         = "Copy each volume to a file before it is deleted"
sections.restore.volume_copy_note    = "The files stay on this PC. They are not encrypted, and superbackup never deletes them."
sections.restore.volume_copy_off     = "Unticked, this backup is the only copy of what the volumes hold now."
sections.restore.volumes_kept        = "Kept, as the volumes were before"
sections.restore.volume_copies       = "Each volume is copied to a file in {folder} before it is deleted. Those files are not encrypted, and superbackup never deletes them."
sections.restore.volume_kept         = "{volume}, in {file}. Not encrypted, and superbackup never deletes it."
sections.restore.file                = "File to write"
sections.restore.file_note           = "A file that does not exist yet, in a folder that does, given in full."
```

#### What the background service says

```
sections.restore.what_is_restored    = "What is restored"
sections.restore.created             = "What will be created"
sections.restore.changed             = "What will be removed and created"
sections.restore.steps               = "What will happen"
sections.restore.checks              = "Checked before anything is written"
sections.restore.plan_asking         = "Asking the background service…"
sections.restore.plan_needs_folder   = "Choose a folder and the background service says what would be written there."
sections.restore.plan_needs_file     = "Choose a file and the background service says what would be written."
sections.restore.plan_failed         = "The background service could not say what this restore would do: {reason}"
sections.restore.plan_again          = "Ask again"
sections.restore.refused             = "This restore cannot be started"
sections.restore.locked              = "The vault is locked"
sections.restore.locked_body         = "A restore reads the destination, and that needs the vault unlocked."
sections.restore.unlock              = "Unlock…"
sections.restore.no_service          = "The background service is not answering"
sections.restore.no_service_body     = "It is what restores. What a restore would do is shown when it answers again."
sections.restore.holds               = "Holds {summary}."
sections.restore.taken               = "Taken {when}. Snapshot {snapshot}."
sections.restore.backed_up_on        = "Backed up on {engine}."
sections.restore.restoring_to        = "Restoring onto {engine}, the engine it was backed up on." | "Restoring onto {engine}, which is not the engine it was backed up on."
sections.restore.starts              = "Started when it is done: {names}."
sections.restore.left_stopped        = "Created and left stopped: {names}."
sections.restore.from                = "from {name}"
sections.restore.wsl_holds           = "Holds the distribution {distro}."
sections.restore.wsl_versions        = "Exported with WSL {then}. This PC has WSL {now}."
sections.restore.wsl_as              = "Registered as {name}."
sections.restore.wsl_disk            = "Its disk goes in {location}."
sections.restore.wsl_file            = "Written to {location}."
sections.restore.wsl_opens_as        = "Opens as {user}."
sections.restore.wsl_sizes           = "The export is {archive}. The disk it was made from held {disk}."
sections.restore.wsl_archive         = "The export is {archive}."
sections.restore.room                = "Needs {need} of room in {dir}"
sections.restore.room_free           = "{free} is free there"
sections.restore.safety_copy         = "What is there now is exported to {path} first. That file is not encrypted, and superbackup never deletes it."
```

#### Consent

```
sections.restore.removes             = "This restore removes what is there now"
sections.restore.removes_note        = "Exactly this, and there is no undo:"
sections.restore.confirm_word        = "replace"
sections.restore.type_to_confirm     = "Type {word} to confirm"
```

#### The bar

```
sections.restore.effect_as_new       = "This restore only adds. Nothing that exists is changed."
sections.restore.effect_replace      = "This restore removes what is there now, then puts the snapshot in its place."
sections.restore.effect_volumes      = "This restore adds volumes. Nothing that exists is changed."
sections.restore.effect_volumes_over = "This restore deletes the existing volumes of the same names, then puts the snapshot's in their place."
sections.restore.effect_images       = "This restore loads images. No container or volume is created or changed."
sections.restore.effect_extract      = "This restore writes files to a folder. Nothing on any engine is touched."
sections.restore.effect_wsl_as_new   = "This restore adds one distribution. What is installed now is not changed."
sections.restore.effect_wsl_replace  = "This restore unregisters the distribution that is there now, then imports the snapshot in its place."
sections.restore.effect_wsl_save     = "This writes one file. Nothing in WSL is touched."
sections.restore.cancel              = "Cancel"
sections.restore.go_as_new           = "Restore as new containers"
sections.restore.go_replace          = "Replace and restore"
sections.restore.go_volumes          = "Restore volumes"
sections.restore.go_volumes_over     = "Replace volumes"
sections.restore.go_images           = "Load images"
sections.restore.go_extract          = "Extract files"
sections.restore.go_wsl_as_new       = "Restore as a new distribution"
sections.restore.go_wsl_replace      = "Replace and restore"
sections.restore.go_wsl_save         = "Save the file"
sections.restore.service_gone        = "The background service is not answering, so nothing can be restored"
sections.restore.locked_short        = "Unlock the vault to restore"
sections.restore.waiting_for_plan    = "Waiting to hear what this restore would do"
sections.restore.no_plan             = "The background service has not said what this restore would do"
sections.restore.refused_short       = "This restore cannot be started: the reason is on the page"
sections.restore.unconfirmed         = "Type {word} under the red heading to confirm what is removed"
sections.restore.needs_folder        = "Choose a folder first"
sections.restore.needs_file          = "Choose the file to write first"
sections.restore.needs_container     = "Tick at least one container first"
sections.restore.starting            = "Starting…"
sections.restore.confirming          = "Waiting for the passphrase"
sections.restore.not_started         = "The restore was not started: {reason}"
```

#### While it runs

```
sections.restore.running             = "Restoring {job}"
sections.restore.running_note        = "The restore goes on if this page is left."
sections.restore.phase_starting      = "Starting"
sections.restore.phase_stage         = "Fetching the backup to this PC's disk"
sections.restore.phase_images        = "Loading images"
sections.restore.phase_networks      = "Creating networks"
sections.restore.phase_volumes       = "Filling volumes"
sections.restore.phase_containers    = "Creating containers"
sections.restore.phase_start         = "Starting what was running"
sections.restore.phase_import        = "Importing the distribution"
sections.restore.step                = "Step: {words}"
sections.restore.copied              = "{done} of {total}"
sections.restore.progress_a11y       = "How far the restore is"
sections.restore.stop                = "Stop"
sections.restore.stopping            = "Stopping…"
sections.restore.said                = "What it has said"
```

#### When it is over

```
sections.restore.done                = "Restored"
sections.restore.failed              = "The restore did not finish"
sections.restore.stopped             = "The restore was stopped"
sections.restore.made                = "Made"
sections.restore.removed             = "Removed"
sections.restore.images              = "Images loaded"
sections.restore.started             = "Started"
sections.restore.not_started         = "Not started"
sections.restore.warnings            = "Warnings"
sections.restore.notes               = "Notes"
sections.restore.left_made           = "Still there, made by this restore"
sections.restore.left_removed        = "Removed, and not put back"
sections.restore.undone              = "Everything this restore had made was taken away again."
sections.restore.not_undone          = "What this restore had made was not taken away again."
sections.restore.thing               = "{kind} {name}"
sections.restore.thing_from          = "{kind} {name}, from {from}"
sections.restore.not_started_row     = "{name}: {reason}"
sections.restore.written_to          = "Written to {folder}"
sections.restore.volume_written      = "The volume {name} is in {path}: {files}, {bytes}."
sections.restore.files               = "1 file" | "{n} files"
sections.restore.skipped             = "1 link, device or pipe in it was not written." | "{n} links, devices and pipes in it were not written."
sections.restore.unusable            = "1 name this PC's file system cannot hold was not written." | "{n} names this PC's file system cannot hold were not written."
sections.restore.other_files         = "Other files"
sections.restore.replaced            = "It replaced the distribution that was there."
sections.restore.safety_kept         = "What was there before is in {path}. That file is not encrypted, and superbackup never deletes it."
sections.restore.started_once        = "It was started once."
sections.restore.close               = "Close"
sections.restore.again               = "Run it again…"
sections.restore.finished_toast      = "The restore of {job} finished"
sections.restore.failed_toast        = "The restore of {job} did not finish"
```
