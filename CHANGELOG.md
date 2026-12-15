# Changelog

All notable changes to superbackup are recorded here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

While the version is `0.x`, the on-disk formats may change between minor
versions. Every such change ships with a forward migration, and the vault
format carries an explicit version so an older build refuses a newer file
rather than mangling it.

## [Unreleased]

Nothing yet.

## [0.13.0] - not yet released

### Added

- **A containers or WSL backup can be put back from the window.**
  `Restore…` at the end of each row of Containers › Snapshots and WSL ›
  Snapshots opens a page for that snapshot: the job's snapshots on the left,
  the ways of restoring in the middle, and on the right what the background
  service says this restore would do.

  **The plan is the service's, and it comes first.** Containers can be
  restored as new containers beside what is there, in place of what is
  there, as volumes only, as images only, or written out as files to a
  folder; a distribution as a new one, in place of one, or saved as its
  export file. For each, the page shows the same plan the command line
  prints — what will be created and removed, the steps, what was checked,
  what is in the way — in the service's own words. The window works none of
  it out. Under a check are the ways past it, and where the page has the
  control one of them names, it is a button that sets it: `Publish it on
  another port` opens the port row, `Replace what is there instead` changes
  the choice. The plan is asked for when the page opens and again shortly
  after a choice changes; a page left open asks nothing.

  **What a restore removes has to be typed.** A plan that removes anything
  lists exactly those things under a red heading, as the service named
  them, and the button stays shut until the name it asks for — the
  distribution, the container, or the word `replace` — is typed. Change a
  choice and it has to be typed again, under the new list. The request
  names each listed thing and no other, and the service still refuses one
  that would remove something it does not name. A plan the service refuses
  shows its reason and cannot be started. When a distribution is replaced
  the page says where what is there now is exported first, that the file is
  not encrypted, and that superbackup never deletes it. The service may ask
  for the passphrase before it starts a restore, as it does before a
  destination is removed.

  **While it runs** the page shows the step in plain words, the bytes
  copied so far, each line the service writes, and `Stop`. It goes on if
  you leave the page, and a notice says when it has ended. Afterwards: what was made,
  removed and started, what was created but not started and why, warnings
  and notes — or, when it did not finish, what is still there, what was
  removed and not put back, and whether what it had made was taken away
  again.

  Left out, because the background service has nothing behind them:
  restoring a Compose project under another project name, the engine's free
  space, a check that a registry can be reached, how long a restore will
  take, single files out of a distribution's export, making the restored
  distribution the default, and a check of the disk folder's file system.
  `Restore…` is on the Snapshots rows only, not yet on a container's or a
  distribution's own page.

- **A volume is copied before `--replace` deletes it.** Every container
  being replaced is stopped, then each volume that will be deleted is copied
  as it is to a file — `volumes-replaced\NAME-before-restore-TIME.tar` in
  superbackup's data folder — and only then is anything removed. If a copy
  cannot be made, or you stop the restore while it is being made, nothing is
  removed and what was stopped is started again. The plan shows the copy as
  a step, the file it goes to, how much room it needs and how much there is,
  and refuses with those two numbers when it does not fit. **The file is not
  encrypted, and superbackup never deletes it**, not even when the restore
  fails afterwards: the result and every later error say where it is, and it
  is yours to delete once you are sure of the restore. `--no-safety-copy`
  skips it; the plan then says that the backup is the only copy of what was
  there. A request from a program that does not mention the option gets the
  copy. In the window it is a tick box under `Replace what is there`, and
  under `Volumes only` when the volumes are written over — ticked to begin
  with. The red card says which folder the copies go to before you type the
  name, and the result lists each file, also when the restore did not
  finish.

- **The plan says what a container would be allowed.** A container is
  recreated from the description the backup holds of it, and a description
  can ask for more than an ordinary container has. The plan now reads each
  description and says so, one sentence each, naming the container:
  privileged mode; added capabilities; devices; the computer's own network,
  processes, shared memory, host name or users; confinement turned off; a
  folder of the computer it mounts; a volume or a network the backup does
  not hold; and, first and loudest, the engine's own socket, which lets
  whatever runs in the container do anything the engine can. `restore`
  prints these again on stderr before it sends anything, and neither
  `--quiet` nor `--json` silences them; the background service writes them
  into the activity log as the restore begins. They are warnings: your own
  containers have these things, and the restore goes ahead. What is refused
  is a description that is not of the container the backup's list names —
  another name, image or set of volumes — and a restore whose fetched
  description asks for something its plan did not say: nothing is created
  and nothing is changed. To read the descriptions a plan fetches them into
  a private folder for a moment; they hold the containers' environment
  values, and the folder is removed before the plan is shown.

### Changed

- **A restored container keeps three more settings it had.** Its own or the
  computer's host-name and user namespaces (`UTSMode`, `UsernsMode`) and its
  rules for whole kinds of device (`DeviceCgroupRules`) were dropped when a
  container was recreated from a backup, without a word. They are put back
  now, and the plan says so where one of them reaches into the computer.
  Still not put back: GPU requests, the cgroup namespace mode and a
  non-default runtime.

- **Starting, stopping and restarting a container says which one in the
  event's own fields**, as `name`, and not only in its sentence — for
  programs that follow the activity stream.

### Fixed

- **A restore plan said `created, not started` of a container it was about
  to start.** The row for a container the restore goes on to start now reads
  `created, then started`; one that is left stopped, by your choice or
  because its port is taken, still reads `created, not started`.

- **A request the background service could not read was never answered to
  whoever sent it.** The answer went back under no request's number, so the
  program that asked waited a minute and then said only that the service had
  not answered. It is now answered at once, under the request's own number,
  with what is wrong: "The `job.run` request could not be read: it has no
  `job`." The old answer also repeated the parser's own message, which
  quotes the request — and a request can hold a passphrase. The new one is
  built from names superbackup defines and never from what was sent, and a
  message that would contain any text of the request is not sent at all.

### Notes

- **Nothing in this version has been run against a real Docker engine or a
  real `wsl.exe`.** The copy of a volume kept before `--replace` deletes it,
  the reading of what a container would be allowed, and the window's restore pages were made and
  tested against stand-ins for an engine, for WSL and for the background
  service. The first restore against your own engine is yours: ask for the
  plan first, and restore beside what is there before you replace anything.

## [0.12.0] - 2026-12-15

### Added

- **Google Drive as a destination, by signing in with Google.** A repository
  can now live in your Google Drive without the Google Drive app: superbackup
  signs in as you and Kopia writes straight to Drive over HTTPS, so a backup
  is offsite when the run says it finished rather than whenever a sync client
  gets round to it. The permission asked for is `drive.file`, which reaches
  only the files superbackup creates — the rest of your Drive is invisible to
  it.

  Google only admits a program through an OAuth client that belongs to a
  Google Cloud project, and superbackup does not ship one: a client shared by
  every installation is one Google can suspend for all of them, with a secret
  anybody can read out of the binary. So you create your own, once per Google
  account, and **the window walks you through it**: an eight-step setup that
  opens each Google page for you, names the buttons to press, offers the
  values to type as click-to-copy chips, and says what the page should show
  when the step is done. It checks what you paste — the client secret in the
  client ID box is the commonest slip and is named as such — and it accepts
  Google's downloaded JSON file instead. When Google refuses a sign-in for a
  reason it tells superbackup (the Drive API is off, the secret is wrong), you
  are taken to the step that fixes it.

  One step is easy to skip and expensive to: a new Google app starts in
  "Testing", and Google cancels a Testing app's sign-ins after seven days. The
  setup says so before the instructions, and if Google puts an expiry on the
  sign-in anyway the last step shows the date and the way back.

  The client secret and the sign-in live in the vault and nowhere else. Kopia
  is given them through a file only your user can read that exists while
  Kopia runs, named in its environment — never on a command line — and any
  such file left by a crash is removed at start-up. The log scrubber knows
  the shape of Google's tokens.

  The long version of the setup is [docs/GOOGLE_DRIVE.md](docs/GOOGLE_DRIVE.md).
  From a terminal: `superbackup provider google-sign-in` and
  `superbackup destination add --google-drive NAME`.

- **One chooser for both Google Drive routes.** "Google Drive" is now a
  destination kind of its own. Choosing it asks how superbackup should reach
  Drive — sign in with Google, or use the folder the Google Drive app already
  syncs — with what each costs and gives beside it. The Drive app route is
  the one that existed before and works as it did. A Google account you have
  already set up is offered first, and choosing it skips the setup entirely.

- **Themes, and a page to choose them.** Settings has an Appearance page
  with ten built-in themes — seven dark, from Graphite to a high-contrast
  one, and three light — and eight accent colours to put on any of them, and
  it can follow the system's light or dark setting with a theme for each. A
  theme is twelve colours; everything else the window paints with — hover and
  pressed states, borders, the colours of success and failure — is worked out
  from those twelve, so a theme cannot leave a button unreadable. You can
  make your own in the theme editor, starting from any built-in one, and
  export or import a theme as a small JSON file. The choice is read before
  the first frame, so the lock screen already wears it. Until you choose,
  the window follows the old light/dark setting as before.

- **A terminal inside the window.** `` Ctrl+` `` or the Terminal button in
  the status bar folds a terminal up from the bottom: PowerShell, Windows
  PowerShell, Command Prompt and each WSL distribution on Windows, your
  own shell on Linux and macOS. Tabs, up to four panes side by side or
  stacked (`Ctrl+Shift+D`, `Ctrl+Shift+E`), find (`Ctrl+Shift+F`), text size
  (`Ctrl+=`, `Ctrl+-`, `Ctrl+0`), and a maximise that gives it the whole
  window. Hiding the dock never ends a shell; closing a pane always does,
  and stops everything it started.

- **Administrator terminals on Windows.** A new tab can be opened as
  administrator. Windows asks, as it does for anything elevated, and what
  it starts is a second copy of superbackup that runs exactly one shell and
  talks only to the window that asked for it. The pane is marked for as
  long as it lives, and the program never inserts text into it — only what
  you type or paste goes in. No real elevation prompt has been
  raised by the tests, which cannot press Yes: the first one is yours.

- **A grouped sidebar.** Dashboard, then Backup (Jobs, Destinations,
  Restore, Activity), Developer (Git, Credentials) and, when there is
  something to show in them, Containers and WSL; Settings is pinned at the
  bottom. A group's header folds it, and the fold is remembered. Rows carry a
  count, or a red dot when something there needs looking at. In a window
  narrower than 1100px the sidebar is a strip of icons, and `Ctrl+B` or the
  button in the top bar switches between the two at any width. The arrow
  keys walk the sidebar, `Left` and `Right` fold and unfold a group, and
  `Alt+Left` / `Alt+Right` go back and forward.
- **Settings in twelve categories.** General, Appearance, Notifications,
  Updates, Vault & security, Bandwidth, Backup engine, Containers & WSL,
  Terminal, Machine service, Advanced and About, each a page of cards.
  Nothing was removed: Scheduling is a card on General, Remote configuration
  and Reset are cards on Advanced, the machine-wide service has a page of
  its own, and the terminal's preferences — default shell, font size, copy
  on select, confirm multi-line paste — have a page for the first time.

- **The Containers and WSL sections of the window.** What the command line
  could already list is now on screen, from the same background service.

  *Containers* has five lists — Containers (grouped by Compose project, or
  flat), Compose, Images, Volumes and Networks — each with a filter, sortable
  columns and a count, and fast with hundreds of rows. A container's row
  opens its page: an overview, its mounts and volumes, the names of its
  environment variables, and the end of its log. *WSL* lists your
  distributions with their state and size on disk, keeps the ones Docker
  Desktop and its like made for themselves apart, and gives each of yours a
  page.

  **Start, stop and restart** a container from its row, its page, or the
  keyboard (`S`, `Shift+R`). One is done at once and says so; several ticked
  ones are named in a sheet first. The window waits as long as a slow stop
  needs, shows that it is waiting, and says why when the engine says no.

  **Open terminal** on a container or a distribution opens a tab in the
  terminal dock with a shell inside it (`Ctrl+T` on the focused row).

  **Environment variables are names, never values.** The names that look
  like secrets are marked. There is no button to reveal a value, because the
  window is never sent one.

  **Sizes are measured when you ask.** `Measure sizes` on Volumes has the
  engine walk every volume; until then a size is a dash, not a guess.

  **When there is nothing to list, it says which nothing:** no engine on
  this PC, an engine that is not running (tried again every five seconds, so
  starting it brings the list back), an engine that refuses your account,
  WSL not installed — and, when superbackup runs as the machine service,
  that the service cannot see your engines or distributions, which is not
  the same as there being none.

  **The list stays current only while you are looking at it.** A Containers
  screen follows the engine's changes; leave it and superbackup stops
  listening. A window on any other screen asks nothing about containers.

  Still not here: backing up or restoring a container or a distribution,
  removing anything, pulling, pruning, pausing, and stopping or starting a
  distribution. Nothing on screen offers them.

- **Docker containers and WSL distributions can be seen, and a container
  started and stopped.** superbackup now finds the Docker engines on the
  machine the way the `docker` command does — the environment, the current
  context, then the usual pipes and sockets — and lists what is in each:
  containers, Compose projects, volumes, images and networks, with sizes
  measured on request. It lists WSL distributions with their state, WSL
  version and disk size, and tells an engine's own distribution from one of
  yours. One container at a time can be started, stopped or restarted, and
  the end of its log read.

  This is the part below the window: the running instance, `doctor` and the
  command line. The window's part is the entry above.

  ```
  superbackup containers engines | list | projects | inspect ID
  superbackup containers volumes | images | networks | sizes
  superbackup containers start ID | stop ID | restart ID | logs ID
  superbackup containers terminal ID
  superbackup wsl list | terminal NAME
  ```

  **Nothing can be removed.** There is no delete, no prune, no pull and no
  exec. `terminal` prints the command that opens a shell and does not run it.

  **A container is named by its id and never by its name**, one at a time. A
  name can pass to a different container between looking at a list and
  pressing stop; an id cannot. There is no "all". The id is checked again
  against what the engine answers before anything is done.

  **The values of environment variables and labels are never read out.** An
  engine will hand over every password in a container's environment to
  whoever asks; superbackup takes the variables' *names* and the labels'
  *keys* and leaves the rest where it is. A log tail is bounded and passes
  through the credential scrubber, and is never written to superbackup's own
  logs.

  **An idle machine stays idle.** superbackup does not talk to an engine
  until something asks about containers, and follows an engine's events only
  while a window is showing them. Opening the window asks once, so that it
  knows whether to show the Containers group.

  `doctor` reports each engine found and whether it answers, whether the
  `docker` command is installed, and WSL's version. None of these can fail a
  check: not having Docker is not a fault. When superbackup runs as a Windows
  service under the system account it says that it cannot see that user's
  Docker contexts or WSL distributions from there, instead of reporting that
  there are none.

- **Containers and a WSL distribution can be backed up.** A job can now be
  "these containers" or "this WSL distribution" instead of folders. It is
  made, changed and run from the window (the entry after this one) or from
  the command line, and a job made in one is the same job in the other.

  ```
  superbackup job add --name shop --compose-project shop -d nas
  superbackup job add --name db   --container shop-db-1 --images full -d nas
  superbackup job add --name ubuntu --wsl Ubuntu --when-running skip -d nas
  superbackup containers plan shop      # what a run would stop, for how long
  superbackup wsl plan ubuntu
  superbackup run shop --wait
  ```

  *A containers job* keeps, for each container it selects — by name, Compose
  project or Compose service, never by id — the container exactly as the
  engine describes it, its named volumes, its Compose files where they can be
  read, and either its image or the image's name and digest. Folders of yours
  that a container mounts are named in the backup and not copied; a folder
  job backs those up.

  **A backup that copies a volume stops what writes to it.** Containers are
  stopped, whatever depends on another first; each volume is copied to a
  staging folder on this computer; and the containers are started again in
  the reverse order *before anything is uploaded*, so they are down for the
  copy and not for the upload. `--while-copying pause` freezes them instead.
  `--while-copying live` copies while they run: such a copy may not open,
  and both the plan and the backup's own record say which volumes were
  copied that way. A recognised database is stopped regardless, unless that
  is switched off in Settings. A container the job does not select is never
  stopped, even when it shares a volume with one that is: that volume is
  copied as it is and the run carries a warning.

  **`containers plan` is the rehearsal.** It reads the engine and says which
  containers would be stopped and in what order, how long each is given to
  exit, which volumes and images would be copied, how much local disk that
  needs and how much is free, and a range for how long things would be down.
  It changes nothing. `run --dry-run` is refused for these jobs and points
  here, because preparing the backup is the part that stops things.

  **What a backup stopped, it starts again — including after a crash.**
  Before each stop superbackup writes down what it is about to stop. A
  cancelled run, a run that hits its time limit and a run whose copy fails
  all start their containers again before they end. If superbackup or the
  computer dies mid-run, the next start reads what was written down — before
  any scheduled job runs — starts what is still stopped, and records the run
  as one that did not finish. When the engine is not up yet (superbackup
  usually starts before Docker Desktop at login) it tries again every minute
  for an hour, and before every containers backup. A container somebody has
  started or removed in the meantime is left alone. `doctor` shows anything
  still owed, and `doctor --fix` tries again.

  In the activity log a stop made by a backup reads "shop-db-1 was stopped by
  the backup shop" (`containers.stopped_for_backup`), and is a different kind
  from one you made yourself.

  *A WSL job* exports one distribution whole. **An export stops the
  distribution and everything running in it** — every terminal, server and
  editor session. So a scheduled run that finds it running waits for it to
  stop (thirty minutes unless told otherwise) and then skips; `--when-running
  skip` skips at once and `--when-running export` exports regardless. A run
  you start by hand exports. A distribution that was running is started
  again afterwards unless the job says not to — which boots it, and does not
  bring back what was running inside. Docker Desktop's and Rancher Desktop's
  own distributions are refused: exporting one would stop the engine.

  **A plain folder copy is refused as a destination** for both kinds of job.
  A container's description holds its environment variables, which is where
  its passwords are, and a distribution holds a whole home directory; a
  folder mirror encrypts nothing. These backups go to a repository.

  Volumes and exports are stored so that an unchanged one costs almost
  nothing the second time: each job stages at the same path on every run, and
  Kopia is told to cut these archives into small pieces and not to compress
  them. A run refuses to start, before stopping anything, when the staging
  folder's disk has less room than the copy needs, and says how much it needs
  and how much there is.

  Settings › Containers & WSL are now real settings of the background
  service — `superbackup config show` lists them under `containers.` — and a
  new job starts from them.

- **Containers and distributions are backed up from the window.** `Back up…`
  is on a container's row and page, on the bar that appears when several are
  ticked (`B` on the keyboard), on a Compose project's row, and on a
  distribution's row and page; New job's Docker containers, Docker volumes
  and WSL distribution cards open the same sheet.

  The sheet has what the job covers on one side and, on the other, **what a
  run would do**, asked of the background service for exactly what is ticked
  and asked again when that changes: which containers would be stopped and
  in what order, for how long things would be down, how much room the copy
  needs on this PC and how much is free, and what it warns about. When a run
  would refuse to start (too little room, say) the sheet says so in the
  service's words and the job cannot be created until that changes. A second
  step asks for a name, where it goes and when. A plain folder copy is
  listed there and cannot be ticked, with the reason beside it. Nothing
  happens until `Create job` or `Create and back up now`. `Esc` cancels,
  `Enter` is the main button, `Ctrl+Enter` is the main button from anywhere,
  and `Alt+1`…`Alt+3` pick an option.

  **The job editor edits these jobs.** Sources shows which containers or
  projects, whether volumes and images are kept, how a container is held
  still, the stop timeout — or, for a distribution, what a scheduled run
  does when it is in use, how long it waits, and whether it is started
  again — with what a run would do beside it. Choices made per container
  from the command line are not shown and are kept.

  **Jobs says what each job backs up**, with an icon for the kind, and has a
  pill for each kind of job you have once there is more than one.

  **A running containers or WSL job says which step it is at** — recording,
  saving images, stopping, copying, starting again, sending — and names what
  is down for it at that moment. If a backup stopped something and could not
  start it again, a red banner says so on every screen, with the reason,
  until it is started again or you dismiss it.

  **Containers › Snapshots and WSL › Snapshots** list what these jobs have
  stored: when, which job, where, how large, and which containers or which
  distribution each holds. The vault has to be unlocked, because the list is
  read from the destinations. There is no Restore button: restoring is
  done from a terminal in this version, and the page says with which
  commands.

  Left out, because the background service has nothing behind them: choices
  per container in the window, adding to an existing job, a folder job
  filled in from a container's host folders, measured copy speeds, and
  backing up chosen folders inside a distribution.

- **A containers or WSL backup can be put back, from the command line.**
  The window does not offer this yet.

  ```
  superbackup containers restore-plan shop      # what a restore would do; changes nothing
  superbackup containers restore shop           # beside what is there, under new names
  superbackup containers restore shop --replace # removes the containers and deletes their volumes first
  superbackup containers restore shop --extract D:\shop-files
  superbackup wsl restore-plan ubuntu
  superbackup wsl restore ubuntu --as Ubuntu-2
  ```

  **The plan comes first.** `containers restore-plan` and `wsl restore-plan`
  read the backup's index and the engine (or `wsl --list`) and say what a
  restore would create, what is already there and is used as it is, what is
  in the way and each way past it, how much room it needs and how much there
  is. They change nothing. `restore` makes the same plan, prints it, and
  goes on only if nothing in it is a refusal.

  **A restore adds; it removes only when told to.** Without `--replace`, a
  container or volume whose name is taken is restored as `NAME-restored`,
  what is there is not stopped or touched, and a volume that a container
  outside the restore is using is refused. Containers are created stopped
  unless `--start` is given; `--port OLD:NEW` moves a published port that is
  taken. With `--replace`, the containers of that name are stopped and
  removed and **their volumes deleted** before the backup's are put in their
  place; nothing keeps a copy of a deleted volume. There is no question to
  answer: the flag is the answer, the plan names each thing that will go,
  `restore` prints those names again before it sends anything, and the
  background service refuses a request that would remove something the
  request does not name.

  Also: `--volumes-only` (new volumes, no containers), `--image-only`,
  `--only NAME` to restore some of a backup's containers, `--pull` to let the
  engine download an image the backup kept by name only, and `--extract DIR`,
  which needs no engine: it writes the backup out as ordinary files — each
  container's description, each volume's files, the images — into a new or
  empty folder. That folder then holds the containers' environment
  variables, values and all, and the command says so.

  **A WSL backup is imported as a new distribution.** `--as NAME` says what
  to call it and `--to DIR` where its disk goes; it opens as the user it
  opened as when it was backed up, where the installed WSL can set that.
  `--replace` takes the place of the distribution of that name instead: it is
  exported first to a file under superbackup's data folder — its whole
  filesystem, unencrypted, kept until you delete it — then unregistered,
  which deletes its disk, then the backup is imported. `--no-safety-copy`
  skips the export. A distribution that belongs to Docker Desktop or another
  engine is never created or replaced. `--save FILE` writes the backup's
  export to a file and imports nothing.

  **When a restore does not finish.** `superbackup stop RUN_ID` stops one.
  A restore that only added removes what it had made — each thing only after
  the engine confirms it carries that restore's label — and says so. One
  that had already removed something keeps what it restored and says what is
  there and what is gone. Images it loaded are left. If superbackup itself
  is killed mid-restore, the next start starts again anything the restore
  had stopped, deletes what it had fetched from the staging folder, and says
  what it had made; `superbackup doctor --fix` removes those of them that
  still carry its label. A half-imported distribution is reported and never
  unregistered for you.

  Archives from a backup are treated as data that somebody else may have
  written. Before a volume or image archive is sent to an engine, every name
  in it is read, and none of it is sent if a name is absolute, climbs out
  with `..`, or lies beneath a link the archive itself makes. `--extract`
  writes ordinary files and folders only — no links, no devices, nothing
  outside the folder, nothing over an existing file.

- **Starting a job begins with one question.** `New job`, `Ctrl+N` and every
  other way of starting one open a page that asks what you want to back up:
  folders, or a dev workspace with what can be rebuilt already left out —
  and, when a Docker engine or WSL is found on the PC, containers, volumes
  and distributions, each card saying what was found. `Continue` on one of
  those three opens the sheet that makes the job, and the page says so
  beforehand. `Alt+1`…`Alt+5` pick a card, `Enter` continues, `Esc` cancels.

- **Adding a destination begins with one question too.** "Where should
  backups go?" lists the kinds in rows — a folder or drive, OneDrive, Google
  Drive by either route, S3-compatible storage with a preset per provider, a
  second copy of a destination you have, a plain copy of the files — each
  with what you need in hand before you start and what was found on this PC:
  free space, the OneDrive folder, the Drive app, the saved providers. Beside
  them is what you already have, and one line of advice about where your
  copies are. A provider preset you have no key for yet takes you to the
  provider form with its endpoint filled in, and back.

### Changed

- **The job editor has six sections instead of five tabs.** Sources,
  Destinations, Schedule, Exclusions, Retention and Retry are a list at the
  left, each with a line saying what it holds — "3 folders", "Daily at
  02:00" — and a dot when it has changes that are not saved. A bar under the
  page counts the changes and names them, with Discard and Save beside it;
  `Ctrl+S` saves from anywhere and `Ctrl+Up`/`Ctrl+Down` move between
  sections. Every field is where it was or one click from it: Advanced became
  Retention and Retry, and deleting the job is under the list.

- **The new-job wizard is gone.** A new job is made in the same editor as an
  existing one, and exists only once `Create job` is pressed. The wizard's
  templates are still there — Development is the Dev workspace card, and
  Documents, the whole user folder and superbackup's own vault are a "Start
  from" choice in Sources — and so is its "During work hours" schedule, which
  the editor did not have.

- **A destination's kind is chosen before its form, not inside it.** The
  form says which kind it is and links back to the page that chooses.

- **The window is redrawn.** One dark shell with the content as a panel
  floating in it, in place of the blue-accented layout, and the same on the
  lock screen and in setup. The colours are the theme's.

- **The icons are Lucide.** They used to be drawings made to look like
  Lucide's; now they are Lucide's own, and its licence (ISC) ships with the
  program and is listed in the third-party notices.

- **Storage providers is a tab of Destinations**, not a sidebar row, and
  **About is the last category of Settings**. `superbackup gui --screen
  providers` and `--screen about` still open them, and `--screen scheduling`,
  `remote` and `reset` open the card each of those pages became.
- The version number left the status strip, which had run out of room: it
  is on Settings → Updates, and in the tooltip of the background service's
  status.
- **Settings → Containers & WSL changes what a backup uses.** How a
  container is held still while it is copied, whether known databases are
  always stopped, the stop timeout, how images are kept, what a scheduled
  export does with a distribution in use, whether it is started again, the
  staging folder and whether it is emptied after a run: these are the
  background service's settings, the same ones `superbackup config set
  containers.…` changes, and a change on the page is sent as it is made.
  Showing the two groups, following `docker context`, choosing a context and
  leaving out managed distributions are the window's own, and the context
  list is the engines actually found.

### Fixed

- **A new Google Drive destination suggested the name "Local repo".** The
  empty Name field now suggests something that fits the kind.

- **The second "New destination" of a session opened on the first one's
  leftovers** — its name, its folder — and so did one opened after the first
  was saved. Each starts empty now.

- **Changing only the numbers of a job's own retention policy or bandwidth
  limit left nothing to save.** The editor noticed whether a job had one, not
  what was in it, so Save stayed off unless something else changed as well.

- **Discard left the exclusion patterns you had typed in the box**, though
  the job itself went back.

- **Leaving a job with unsaved changes did not ask.** The question existed
  and was never put: it is now, once, whichever way you leave.

- **The Linux packages.** 0.11.1 was published without its `.deb` and
  `.rpm`: the package description pointed at the desktop file and icons by
  a path that only resolved from a different folder than the one the tool
  looks in, the step was allowed to fail, and it did. The paths are right
  and every change is now checked by building both packages and looking
  inside them for the program, its desktop entry and its icons.

- **A finished backup could still be listed as running.** The daemon passed
  on the news that a run had ended a moment before it took the run off its
  own list, so a script that asked for the status as soon as it heard could
  be told the backup was still going. The news is now the last thing said
  about a run: after the list is right, the history is on disk and the
  destinations are marked as verified. That last part fixes a second thing
  you could see — a destination that had just taken a backup still saying it
  had never been verified. And each run appeared twice in Activity; now once.

- **A run whose ending the daemon missed stayed under "Running now" until
  restart.** If the daemon fell behind on its own events while busy, a run
  could be left on the list for good, which also held off auto-lock, the
  integrity check and shutdown. After falling behind, the daemon now checks
  its list against the history and the scheduler before telling anybody
  anything. This was found by reading the code, not reported from use.

- **A hook with a quotation mark in it failed on Windows.** A before or
  after command that named its program by a quoted path — the usual way to
  write `"C:\Program Files\App\stop.exe" --now` — was handed to `cmd` with
  its quotation marks rewritten in a form `cmd` does not read, and ended
  with "is not recognized as an internal or external command". Commands are
  now passed exactly as written.

- **Stopping a hook stops what the hook started.** A hook that ran past its
  time limit, or was stopped with the run, had only its shell killed; the
  program the shell was waiting for ran on to its own end, unseen, and could
  still be running when the job next started. The whole tree is stopped now,
  on Windows, Linux and macOS. A hook that finishes by itself still leaves
  running whatever it meant to leave running.

- **Running the tests, or a copy built from source, could change what this
  computer starts at login.** A background service started by a test, or run
  from a build folder, answers the same requests as the installed one, and the
  registry is not scoped by its temporary configuration. `doctor --fix` from
  such a copy re-pointed the start-at-login entry at a test program, and one
  test switched the entry off each time it ran. Such a copy now refuses to
  change what starts at login, the applications menu, the background service
  and the notification identity, and says why. Nobody running an installed
  release was affected. If you have built and tested superbackup on a machine
  where you also use it, switch **Start at login** off and on again once, or
  run `superbackup doctor --fix` from the installed copy.

- **A dry run could leave a folder at its destination.** Each run leaves a
  small record of which computer it came from in `_superbackup/` at a folder
  destination, and a rehearsal is meant to leave nothing. Whether the run
  was a rehearsal was looked up a moment later, by a separate task, and a
  dry run short enough to have ended by then was taken for a real backup.
  It is decided before that task starts now, and a run the daemon cannot
  place leaves nothing.

- **Installing Kopia could fail on Linux and macOS with "nothing usable".**
  The downloaded program is run once, to ask its version, before it replaces
  the old one. If superbackup happened to start another program at that
  instant (a backup, a hook), the system could refuse to run the new file as
  "busy", and a good download was thrown away. It is tried again for about a
  second now.

- **A job's own page was headed "Jobs" twice.** The line at the top read
  "Jobs › Jobs"; it now ends in the job's name.

- **A question that named a long folder was wider than its own buttons.**
  Removing a destination asks whether to delete the repository's files too,
  and names the folder; on one line that was wider than the sheet it was
  in, so the sheet's title, rule and buttons stopped short of its edge. A
  tick box's label now wraps.

### Notes

- The Containers and WSL sections have been run against a stand-in for the
  background service and its engine, not yet by hand against a real Docker
  engine: the first look at your own containers in the window is yours.
  What the window is told comes from the same requests the command line
  uses, and those were run against a real engine and real WSL, reading only.
- Which Docker context is chosen in Settings → Containers & WSL is
  remembered by the window, per user. The command line and the background
  service's own choice of engine do not read it.
- Kopia lists its Google Drive backend as not actively maintained. It works
  with the version superbackup installs; the Drive app's folder is the other
  route if that ever changes. Nobody has yet signed in to a real Google
  account with this build: the sign-in, the folder and the Kopia hand-over are
  tested against a stand-in for Google, and the first real sign-in is the
  owner's.

- **What has and has not been tried of container and WSL backups.** The whole
  path — plan, stop, copy, start, crash recovery, the export of a
  distribution — is tested against stand-ins for the engine and for
  `wsl.exe`, on Windows. On a real engine it has backed up one container and
  one small volume, both made for the purpose: stopped, copied, started
  again, with everything else on the engine checked to be untouched. Pausing,
  several containers at once, large volumes, saving an image, and a crash in
  the middle have been tried against the stand-in only. **No real WSL
  distribution has been exported by this
  code.** `wsl --export` is known from Microsoft's documentation and from
  what `wsl --help` prints; how long a real export takes, what a cancelled
  one leaves behind, and whether a distribution always boots again
  afterwards are not known from experience. The downtime `wsl plan` prints is
  an estimate from the size of the distribution's disk. Try a WSL job first
  on a distribution you can afford to have stopped. The sizes a second
  backup adds to a repository were measured for the design, with Kopia
  directly, and have not been measured through a job.
- **Restoring containers and distributions: what has and has not been
  tried.** It is in this version from the command line only; the window
  shows no restore for these backups yet. **None of it has been run against
  a real Docker engine or a real `wsl.exe`.** Every step — fetching, loading
  an image, creating a network, a volume and a container, filling a volume,
  replacing, starting, cancelling, a failure at each step, the journal and
  what `doctor --fix` removes — is tested against stand-ins for the engine
  and for `wsl.exe`, on Windows. `wsl --import`, `wsl --unregister` and
  `wsl --manage --set-default-user` have never been run by this code: what
  they do, how long an import takes, and what a cancelled one leaves behind
  are known from Microsoft's documentation only. What an engine does with a
  volume archive that carries device files or unusual ownership, whether a
  recreated container behaves as its original did, and restoring onto a
  different engine or another machine's Docker are likewise untried on real
  ones. Not built: restoring a Compose project as a project (its containers
  are recreated one by one; the compose files are in the backup and
  `--extract` writes them out), a volume's driver and driver options, and a
  copy of a volume kept before `--replace` deletes it. Try a restore first
  without `--replace` — it only adds, under new names — and look at what it
  made. Each snapshot still carries a `RESTORE.txt` saying what each file is
  and which `docker` and `wsl` commands put it back by hand.
- A containers backup leaves one thing on the engine: an empty image named
  `superbackup/helper:1`, which it builds there itself (nothing is
  downloaded) to make the never-started container it reads a volume
  through. That container is removed after each volume; the image is left,
  because superbackup removes no image.

## [0.11.1] - 2026-12-10

### Security

None of this is known to have been used against anybody, and most of it could
not have been. It is here because the audit that runs on every change had been
failing on all of it, and a release should say what it was built knowing.

- **A server could stop superbackup with a JSON response.** serde_json had a
  way round its own nesting limit (RUSTSEC-2026-0650): a crafted document
  overflowed the stack, which ends the process instead of returning an error.
  superbackup reads JSON from GitHub when it looks for releases, from a forge
  when it inspects a repository and from the host of a shared configuration, so
  any of those — or whatever answers in their place — could have stopped the
  daemon, and a stopped daemon runs no backups. Nothing could be read or
  changed this way. Updated to 1.0.157, which also closes two holes this
  program does not reach (RUSTSEC-2026-0649, -0659).

- **rustls 0.23.48 and rustls-webpki 0.103.17, for five advisories of which
  two applied.** Somebody on the network path could answer one connection
  attempt and so make later connections to the same server use the classical
  key exchange instead of the post-quantum hybrid one (RUSTSEC-2026-0349).
  Nothing becomes readable today; traffic recorded now would have X25519 alone
  between it and a future quantum computer. And certificate chains through a
  set of emSign intermediates whose private keys have become public were not
  refused (RUSTSEC-2026-0382), which matters on Linux, where this library is
  what decides whether a server is who it says; Windows and macOS ask the
  operating system. The other three need things this build does not have: a
  session store that logs its contents (-0346), Encrypted Client Hello
  (-0347), Brotli certificate compression (-0348).

- **The Ed25519 library, for a bug the released builds never contained.**
  curve25519-dalek's AVX-512 code could compute a wrong answer
  (RUSTSEC-2026-0620). In the version superbackup used, that code is compiled
  only by a nightly compiler, and every release has been built with a stable
  one. It is updated anyway — ed25519-dalek 3 on curve25519-dalek 5.1 —
  because "not compiled in" is an argument that has to be re-made at every
  build, and an upgrade does not. A vault's signer fingerprint and its
  signatures are unchanged: both are now pinned to the test vectors in
  RFC 8032, and the same test passed before the upgrade and after it. Nothing
  needs re-pinning.

- **The zip library, by four major versions, for seven advisories it could
  not have been reached through.** All of them are about the library unpacking
  an archive to disk — symbolic links that point outside the destination,
  setuid bits, AES entries, three legacy compression methods.
  superbackup reads one named executable out of a release archive into memory
  and writes it itself, and never asks the library to extract anything.
  Updated to 9.9.0 so that this stops being a thing that has to be argued.

- **tokio 1.53.3 and url 2.5.9.** An unsound constructor in tokio's Unix file
  descriptor support (RUSTSEC-2026-0386) and a stack overflow when asking a
  deeply nested `blob:` URL for its origin (RUSTSEC-2026-0592). Nothing in
  superbackup's own code calls either.

- **Six dependencies at versions their authors had withdrawn.** serde and its
  two companion crates at 1.0.229, pin-project-lite 0.2.17, async-executor
  1.14.0 and clipboard-win 5.4.1 had each been yanked from crates.io. They are
  at the releases that replaced them.

- **One dependency fewer.** `humantime` was declared unmaintained and was used
  for one thing: saying how much older a remote's copy of the vault is, in the
  message that refuses a rollback. That is a few lines of our own now, and reads
  `3 days 4 hours` where it used to read `3days 4h 12m 7s 123ms 456us 789ns`.

- **Four unmaintained crates that are still here, on purpose.** `chrono` was
  declared unmaintained in September. Every timestamp superbackup stores and
  every schedule it evaluates goes through it, no vulnerability is known in
  it, and replacing it is a migration for a minor release — to `jiff`, which
  its own maintainer recommends — and not something to do in a patch. The
  other three, `zvariant`, `zbus_names` and `zvariant_derive`, are Linux only,
  carry D-Bus messages for the keyring, notifications and accessibility, and
  were merged into `zbus` 6 and not abandoned. The full argument for each is
  in `deny.toml`, with what would change the answer and a review date of
  2027-02-08.

### Fixed

- **rustls updated for RUSTSEC-2026-0285.** TLS 1.3 handshake messages were
  accepted across encryption level boundaries. rustls is the transport for
  every S3 upload, every StorJ connection and every release download
  superbackup makes, so this is not a dependency it can be relaxed about.

- **Superbackup's alerts could not reach anybody on Windows.** It has had a
  job-failure alert and a locked-vault alert for a long time, both correct and
  both raised — and Windows attributes a toast from an unregistered desktop
  application to whichever process raised it, which for this one is PowerShell,
  and such a toast is easy not to see at all. Superbackup now claims a toast
  identity of its own at every start, with its name and its icon, needing no
  installer and no administrator. `doctor` reports whether notifications can
  actually be delivered rather than only printing the caveat. The check for a
  Start-menu shortcut also looked only at the top level and missed the one the
  installer creates inside a folder.

### Added

- **Notifications respect a full-screen game, a presentation, and Do Not
  Disturb.** A toast over a game is how an application's notifications get
  switched off entirely — after which it can no longer say that the backups
  have stopped, which is the one message it exists to deliver. On Windows it
  asks the system, which covers full-screen Direct3D, presentation mode and
  Focus Assist quiet hours in one call; macOS holds notifications itself during
  a Focus, and Linux has no standard to ask, so both are left to the platform.

  Nothing is discarded. A held notification is kept and raised when the moment
  passes: a failure at the start of a three-hour game is otherwise a failure
  nobody is ever told about. Repeats of the same problem collapse to the most
  recent one, so an evening of hourly failures produces one message rather than
  eleven.

- **An offsite copy that was complete, correct and unreadable.** `repository
  sync-to` runs from the *source's* driver and writes the copy's blobs without
  ever touching the copy's own kopia config file — and nothing else ever
  connected it. So a destination whose last run had succeeded an hour earlier
  could not list its snapshots, could not be restored from and could not be
  verified, every one of them answering "This destination is not connected to
  its repository". The data was there the whole time. A copy is connected as
  soon as it has been written, and any read of a destination nothing has opened
  connects it first — which also covers a repository copied here by another
  machine, and one whose config file a disk cleaner removed.

- **A restore error that read as nonsense.** "repository This destination is
  not connected to its repository. is not connected" — three error variants
  were written as though they carried a name (`repository {0} is not
  connected`) while one caller handed them a finished sentence. They carry the
  sentence now, and the caller that had only a name writes one.

- **And the sentence itself explained nothing.** A copy-to destination with
  nothing in it was reported as "not connected to its repository", which sent
  the reader to look for a "Create repository" button that is deliberately not
  there — a copy's repository is made by `sync-to` during a job's run. It now
  says which destination it is a copy of, and that nothing has been copied yet.

- **The background service was offered as the better way to run your own
  backups, which it cannot be.** It logs on as the computer, so it cannot read
  a user profile, a OneDrive folder or a mapped drive — the places a person's
  files actually are — and it keeps its own configuration, separate from yours.
  Installed on that understanding it starts, finds nothing set up for it, and
  copies nothing, with a toggle in Settings saying it is running. It is now
  presented as what it is: a way to back up folders belonging to the *machine*
  — system directories, service data, anything outside a profile — to S3 with
  nobody signed in. Starting at login is how superbackup normally runs, and the
  setting says so. Installing the service no longer asks for an account or a
  password, because the computer account needs neither; there is a link for the
  deployment that wants an account, and a button that opens the machine-wide
  configuration so the service has something to run.

- **"Start superbackup when I sign in" was switched on and did nothing.** The
  setting said on, the machine had no startup entry at all, and nothing ever
  compared the two — so superbackup silently never started at login while every
  screen insisted it would. The existing repair only covered an entry that
  exists and points at the wrong place; one that was never written, or that
  something removed, looks exactly like "the user turned it off" unless the
  setting is consulted, and it was not. The machine is now made to agree with
  the setting at every start, in both directions, and an entry superbackup did
  not write is reported and left alone rather than clobbered.

- **The throughput graph on the dashboard was a small box in a wide section.**
  It is the one thing on that screen whose shape carries the information — a
  rate that has flattened out against one that is merely low — and it was capped
  at 560px inside a card stretching the width of the window. It now uses the
  full width, and is taller to match.

### Added

- **Installers for all three platforms.** An MSI for Windows, `.deb` and
  `.rpm` for Linux, and a `.dmg` for macOS, built in the release workflow from
  the same binaries the archives carry — the same bytes packaged twice, not two
  builds that share a version number — and covered by the same checksums and
  build-provenance attestation. The MSI installs per-user into
  `%LOCALAPPDATA%\Programs\superbackup` and needs no administrator, which is
  what keeps the update button working: a copy under `%PROGRAMFILES%` cannot
  replace itself. None of them installs a service or an autostart entry — those
  are decisions superbackup asks about on first run, not ones an installer
  should make while somebody reads a progress bar — and none of them touches a
  vault, a configuration or a backup on the way out.

  The Windows installer was then taken through its whole life on a real
  machine: install, upgrade in place over an earlier version, and uninstall.
  One entry in Apps & features rather than two after the upgrade; the program
  folder, the Start-menu shortcut and the registration all gone after the
  uninstall; and the vault, the configuration and the backups untouched. It
  offers to start superbackup when it finishes, and the build script now fails
  when WiX fails — it had reported success while describing an MSI from a
  previous run.

  The macOS bundle carries the folder-access usage strings, without which the
  first run on a Mac fails with "Operation not permitted" on folders that are
  plainly readable in Finder. It is signed and notarised when the credentials
  are present and ad-hoc signed when they are not, and says which it did:
  without a Developer ID, Gatekeeper refuses the build on another Mac with a
  message claiming the file is damaged.

- **The background service can run as you rather than as the computer.** A
  service logged on as `LocalSystem` cannot read a OneDrive folder, a mapped
  drive, or the secrets Windows keeps for an account — and superbackup's own
  configuration is behind that last one, so it would have started, found a
  machine-wide configuration nobody had set up, and backed up nothing. The
  Install button now asks which account, defaulting to the one you are signed
  in as, and gives the service `--home` so it opens your vault and your jobs.
  The password goes to Windows' Service Control Manager and nowhere else: not
  the vault, not a file, and not a command line, which every process on the
  machine can read — the elevated installer collects it from a pipe whose
  access list admits only your account, SYSTEM and the administrators group.
  The account is also granted `SeServiceLogonRight` first, without which
  Windows creates the service and then refuses to start it with a "logon
  failure" that reads like a wrong password.

- **Superbackup can update itself, from About.** It says whether a newer
  release exists, shows what changed, and installs it: the archive is verified
  against the `SHA256SUMS` published with the release *in memory*, before a
  single byte is written where anything could run it, then the new binary is
  probed with `--version` before the old one is moved aside. The check is
  weekly, switchable off, and one unauthenticated GET of a public list — no
  machine id, no configuration, no job names, no telemetry. It refuses while a
  job is running, and it refuses for a copy apt, Homebrew or a macOS bundle
  owns, telling it how to update the way it was installed. The check also now
  uses the same allowlisted HTTP client as everything else, whose redirect
  policy will not follow a release download off GitHub.

- **A repository with no remote can be given one from the button next to the
  sentence that says it has none.** "No remote, so everything here exists only
  on this disk" was the whole of what superbackup had to say about a folder one
  disk failure from gone. Creating one is now offered there, on Gitea and
  Forgejo through `tea` and on GitLab through `glab` as well as GitHub through
  `gh` — the forge's own client, because it already holds a credential the user
  set up and can revoke in one place, so superbackup never holds a token.
  Committing and pushing stay plain `git`. Pushing is a second decision, off by
  default: creating an empty repository is reversible in one click and pushing
  a tree that turns out to hold a `.env` is not.

- **A job comes back for the files a run could not read.** Leaving an
  unreadable file out is what gets the snapshot made at all, and it leaves the
  snapshot genuinely missing that file. Retrying five seconds later never helps
  — the editor is still open — and half an hour later it usually does, because
  the build finished or the editor was closed. So a run that left files unread,
  or that had a destination fail, schedules another attempt on a timer: half an
  hour, four times, by default, and per job on the Schedule tab. The attempts
  are bounded because some files are never readable, and "retry until the files
  are backed up" would otherwise mean a full scan of a fifteen-gigabyte tree
  every half hour, all night, for a lock file that will still be there in the
  morning.

### Fixed

- **A copy destination read as configured while nothing copied to it.** The
  destination screen showed "Copied from another destination", named the
  source, and warned about the shared encryption key — a description of a
  relationship that is real in the configuration and that nothing performs.
  `sync-to` runs during a *job*, from the repository that job wrote, so a copy
  no job includes is never written to. An offsite copy can sit empty for days
  looking set up, which is the most dangerous state a backup destination can
  be in. It is now said in all three places it was missing from: on the
  destination, on the job whose run would have made the copy, and in the
  configuration warnings — each with a button that adds it to the job.

### Added

- **Superbackup can see its own releases.** The update module knew how to ask
  GitHub what the newest version was and how to verify an archive against the
  published `SHA256SUMS`; what it could not do was install one. It can now:
  the incoming binary is written beside the current one and run with
  `--version` *before* anything moves, so a build that will not start is found
  while the working one is still in place; the outgoing executable is renamed
  aside rather than deleted, which is both the rollback and the only reason
  replacing a running program works on Windows at all; and a failure to move
  the new one in puts the old one back. A copy installed by apt, dnf, Homebrew
  or as a macOS bundle is never overwritten — it is told how to update the way
  it was installed. Two of the six published targets were also missing from
  the asset table, so Windows on ARM was offered the emulated x64 build with a
  native one on the same release page, and ARM Linux was told nothing existed
  for it.

### Fixed

- **A job gave no sign that it had a second destination.** A copy-to
  destination is filled from another destination in the same job rather than
  from the sources, and the job row drew both as the same grey glyph — so a job
  with a copy looked exactly like a job without one. Copies now carry a mark
  and say what they are a copy of.

- **A destination no job includes looked like an ordinary row.** It showed a
  neutral "0 jobs" pill, which reads as a fact about the past rather than a
  problem in the present: nothing is ever written to such a destination, and a
  copy-to destination added on purpose can sit there for days receiving
  nothing. It is a warning now, and says what to do about it.

- **The pointer to your installation could be overwritten by a test.** The
  integration suite runs the real executable against a temporary root, and that
  root was being recorded as the installation to reopen — a folder deleted
  seconds later. The next launch found no vault there, fell back to the
  per-user default, and asked for a passphrase belonging to somewhere else:
  the exact fault the pointer exists to prevent, caused by the pointer. A root
  under the system temporary directory is never recorded now, whatever asks,
  and the suite keeps its own state folder as well.

- **Three locked files threw away a backup of a hundred and ten thousand.** A
  folder somebody is working in always has a few files another program holds
  open — an editor's lock file, a build's temporary output, a game engine's
  `Temp/UnityLockfile`. kopia treats a file it cannot open as fatal, so a
  workspace backup read fifteen gigabytes, processed 110,052 files, and kept
  nothing: "Found 3 fatal error(s) while snapshotting". The same outcome on
  every retry for as long as the editor stayed open. Unreadable files are now
  left out and counted, which is what "Leave out files that cannot be read" on
  a job controls; turn it off for a source where an unreadable file means the
  backup is not trustworthy.

- **And it was reported as a locked repository.** Windows says "the process
  cannot access the file because it is being used by another process" for a
  file another program holds open *and* for a repository another process is
  using. One phrase, two entirely different situations, and superbackup showed
  the wrong one — under a hint telling the user to wait for a backup that was
  not running and try again, which would never have helped. The two are told
  apart now, and the source case says which files and what to do about them.

- **The master passphrase stopped working.** It had not: the window was asking
  about a different installation. Superbackup opened the per-user default
  whenever it was started without `--home`, so a person with two installations
  — which is one accidental "Create a new vault…" away — got whichever one the
  shortcut happened to name. The two are identical from the outside: same icon,
  same window, same "Locked" screen, and the passphrase of one is simply wrong
  for the other. It now reopens the installation it was last pointed at, and
  falls back to the default only when that one is gone. The pointer is one line
  in `~/.superbackup`, outside every installation, because a pointer kept
  inside one of them is invisible from the other — `SUPERBACKUP_STATE_DIR`
  moves it.

- **The vault path could not tell two installations apart.** It was elided from
  the left, and every installation's configuration folder ends `\config`, so
  `…\AppData\Roaming\superbackup\superbackup\config` and
  `…\Superbackupwpc34-1fb8906e\config` rendered alike in the part that was
  kept and differed only in the part that was cut. It now shows the
  installation's own folder, elided from the middle, in full on hover, and
  opens it when clicked.

- **Installing the background service did nothing.** Accepting the
  administrator prompt started a second copy of superbackup with the rights to
  install a service — which then asked the *running daemon* to install it. The
  daemon has no such rights and refused, correctly. The prompt was raised,
  approved, and spent on a round trip to a refusal. The elevated copy now does
  the work itself.

- **The failure flashed past unreadably.** The elevated copy is a console
  program, so whatever it said was on screen for about a second and then closed
  with the process: "a short windows popup that we have no way of seeing what
  it says". It runs hidden now and writes down what it did; the window reads
  that and says it properly.

- **The service could be installed when it could not possibly run.** It starts
  a daemon against the machine-wide root, and a daemon opens a vault before it
  does anything else — so with no vault there it would have started, found
  nothing to unlock, and stopped, leaving a service in the Service Control
  Manager that looks like a superbackup fault rather than a step nobody has
  taken. The question is asked before the service exists rather than after.


## [0.11.0] - 2026-09-11

### Added

- **The Git table sorts.** By name, alphabetically, to begin with — which is
  what a list of two hundred folders needs and what it was not doing; it came
  out in whatever order the scan walked the disk. Every other column heading is
  a control too: state, branch, changes, last commit and host. Clicking the
  same one again reverses it.

  A column starts in the direction that makes it useful. Names ascending;
  changes and last commit descending, because the reason to sort by those is to
  find the extreme — the repository with the most uncommitted work, or the one
  nobody has touched — and that should be the first click, not the second. Ties
  fall back to the name, so a rescan does not shuffle rows that match.

- **One press backs up your keys.** The Credentials page listed the private
  keys it had found, explained that they are sealed before they leave the
  machine, and offered no way to copy them anywhere: the job that does it had
  to be assembled by hand in the wizard, from a template most people would
  never guess was the right one.

  There is now a button. It makes one job that backs up nothing but the keys,
  nightly, to every destination that is switched on — a key is small, and the
  reason to back one up is surviving the loss of a machine, so sending it to
  one place and not the others is a choice nobody makes on purpose.

  The job deliberately carries no folders. Its payload is built when the run
  starts, by sealing each key under your master passphrase into a bundle, and
  it is the bundle that reaches the destination. Adding `~/.ssh` to an ordinary
  backup would copy the keys as they are; this cannot.

- **The Git table fits hundreds of repositories.** One line each rather than
  two, at 28 pixels a row instead of 52. The folder is what tells two `api`
  checkouts apart, so it moves to the row's tooltip rather than disappearing —
  and "Show paths" puts it back under the name for anyone who would rather
  read than hover.

### Fixed

- **A copy-to destination could not be added.** A replica is the same kopia
  repository as the destination it copies from: it opens with that
  repository's passphrase and encryption settings, and the configuration is
  refused while it carries either. The editor knew that and sent neither — but
  a replica is still a repository, and the daemon minted a passphrase for
  exactly that reason, stored it, pointed at it, and then failed validation
  with a sentence explaining that this destination "cannot have its own".
  Every attempt, from a clean form, with nothing to change to get past it. The
  same destination could be produced by editing one that already existed,
  because that path had the rule; adding a new one never did.

- **Superbackup asked for the master passphrase twice.** The reply that opens
  the vault performed the action it had been holding back *before* recording
  that the vault was open, so that action met a gate which still believed it
  was shut and raised a second prompt on top of the one that had just worked —
  with the status strip in the corner already reading "Unlocked".

- **A StorJ provider saved without its credentials.** Creating a provider mints
  a fresh id on the daemon and re-derives the credential handles from it; the
  window was writing the access key and secret under handles derived from the
  draft's id, which had just been thrown away. They went into the vault under
  names nothing would ever look up, and the provider came back with no
  credentials at all.

- **Save was live on a destination the validator rejected.** Errors are held
  back until you have tried once, so a fresh form is not already red — but that
  was done by emptying the validation report, and the Save button read the same
  emptied report. A destination with no name saved, and the first thing to
  object was the daemon, as a wall of validator text. The provider editor had
  the same defect.

- **"Run backups as a background service" told you to restart as an
  administrator.** Installing a service needs rights the daemon cannot ask for:
  a UAC prompt needs a desktop and a daemon has not got one. The window has, so
  it raises the prompt itself — Windows' own elevation, a separate process, and
  no credential superbackup ever sees. First run raised it already but could
  not say what happened afterwards, because the call returns when the prompt
  appears rather than when the install finishes; it now says that, instead of
  reporting a success it cannot see.

- **"Create a new vault…" accepted the folder the backups go to.** A vault kept
  inside its own destination is copied into itself by every run and pushed to
  every device by the sync client. It is refused in both directions now: a
  folder inside a destination, and a folder that would contain one.

## [0.10.0] - 2026-09-10

The first release built for Linux and macOS, and the first one whose setup
wizard does what it says.

### Added

- **Unlock with a passkey.** A security key or Windows Hello, as an addition to
  your master passphrase rather than a replacement for it.

  A passkey signs a fresh random challenge, so there is nothing in a signature
  to derive a key from — an application that "unlocks" on a successful one has
  wrapped an `if` around its own decryption and encrypted nothing. What works
  is CTAP2's `hmac-secret`: the authenticator returns HMAC(a secret it never
  reveals, a salt), the same 32 bytes every time. That is a wrap key, and your
  passphrase is sealed under it exactly as the platform keychain seals it.

  User verification is required rather than preferred, so a stolen key is not a
  stolen backup. Your passphrase always still works, because an authenticator
  can be lost or factory-reset and a backup nobody can restore is not a backup.
  Changing your passphrase removes every enrolled passkey, since each one holds
  the old one. Windows for now; Settings says plainly where it is not available.

- **Backups are read back on a schedule, and now that means something.**
  Weekly, one destination at a time, never during a backup, never on battery or
  a metered connection.

  The check that existed did not read anything. It fetched blob statistics,
  multiplied the count by a sample percentage, and reported the product — so a
  repository that had lost half its contents to bit rot or a bucket lifecycle
  rule would have reported itself verified. Nothing ever called it, either.

  It now runs `kopia snapshot verify`: every snapshot's objects confirmed to
  exist in full, and a sample of file contents downloaded and rehashed, which
  is the only way to catch data that is present and wrong. A destination that
  fails stays due rather than being marked verified by the run that found the
  damage.

### Fixed

- **Linux and macOS releases, for the first time.** The test jobs were not
  failing, they were hanging: six hours, then killed by GitHub's ceiling, which
  reports as "cancelled". Three causes, all of them things a Windows machine
  cannot see. A single-instance test started a daemon that nothing would ever
  stop. A socket path exceeded macOS's `sun_path` limit of 104 bytes, so all
  thirty-two IPC tests failed at `bind` with an errno that says nothing about
  length. And a request sent after the daemon had gone waited out its full
  thirty-second timeout instead of failing, because writing to a closed Unix
  socket does not fail the way writing to a closed named pipe does.

  That last one was a real defect, not a test artefact: a command line that
  hangs for half a minute before admitting the daemon is gone.

- **Setting up superbackup now sets up superbackup.** Two audits of the first
  run found, among other things: the template card drawn as selected was not
  selected, so the ordinary path created no job at all; "Go to dashboard" threw
  every answer away; every message setup produced was rendered into a screen
  with nowhere to put it, so "the first backup job was not created" was
  formatted and discarded unseen; and there was no daemon at all between
  "setup finished" and "the window closed", so the last step's "Run now"
  reached nothing and the passphrase just chosen would not open anything.

- **A locked vault locks the application.** The lock screen was skipped when
  the daemon could not be reached — so a machine with nothing running showed
  the jobs, the destinations and the storage providers with a banner on top
  saying the vault was locked. It now treats "we do not know" as locked, and
  says which vault it is asking about, what is running behind it, and offers
  another vault, a new one, or About.

- **"Start superbackup when I sign in" now does.** Every autostart entry on
  every platform carried `--minimised`, which the command line did not accept,
  so the process exited 2 at every login.

- **The service Linux and macOS are offered is one they can run.** They were
  being given the system-scope variant: needs root, binds a socket in a
  directory `ProtectSystem=strict` forbids creating, and as root cannot see the
  OneDrive folder the same wizard just made. The user-scope one — no
  privileges, and it can see your files — was written, tested and reachable
  from nowhere.

- **"Save a recovery sheet…" saves one**, and the clipboard no longer promises
  to clear itself in sixty seconds when nothing clears it.

## [0.9.0] - 2026-09-09

### Added

- **Your backups no longer wait for you to type anything.** This machine can
  open its own vault when you log in, so scheduled runs happen whether or not
  anybody has signed in and unlocked superbackup today. On by default, and
  switchable off in Settings.

  The reason this is safe enough to default to is that an unlocked vault no
  longer means what it used to. It used to assert two things at once — the
  keys are available, and a person is present — and those are different facts
  on a machine that opens its own vault at 3am. They are now separate:

  | | Without typing anything | After typing your passphrase |
  |---|---|---|
  | Backups run | yes | yes |
  | Run, stop, pause, throttle, disable a job | yes | yes |
  | Read status, history, the configuration | yes | yes |
  | Add or change a job, destination or provider | **no** | yes |
  | Restore, git actions, credentials, settings | **no** | yes |
  | Change the master passphrase | **no** | yes |

  A confirmation lasts fifteen minutes of inactivity. When it lapses, the
  backups carry on and the next change asks. What counts as a change is derived
  from the command table rather than kept as a second list, by exclusion — so a
  command added without a thought about it requires the passphrase rather than
  quietly skipping it — and the short list of exceptions is enumerated in a test
  that fails if it changes.

  `THREAT_MODEL.md` §5 is rewritten around this, including what it does *not*
  protect: somebody with your logged-in account can still read what is in a
  backup. What they cannot do is redirect one, add a destination, or read out a
  saved credential.

  The old default was not free. On the author's own machine it cost 51
  consecutive scheduled runs, skipped because the vault had auto-locked and
  nobody had noticed.

### Fixed

- **Auto-lock no longer strands an unattended machine.** With the passphrase
  saved, the inactivity timer withdraws the confirmation rather than locking
  the vault: you are asked again before the next change, and the backups behind
  it never stopped. Without it, it locks as it always did.

- **The setup wizard's "store the vault key" switch did something.** It was
  nested under "install the background service", so it was invisible to
  everyone who did not install one — which is most people, since that needs
  administrator rights — and nothing read it afterwards in any case. It is now
  its own switch, on by default, and the answer is written down.

## [0.8.0] - 2026-09-09

A first run did almost nothing it said it would, and this release is mostly
about that.

### Fixed

- **Finishing setup now sets things up.** The wizard asked four things and
  acted on one of them. The passphrase made a vault, which worked. The
  OneDrive choice and the job template were stored on a struct and read by
  nothing at all. The Start-menu entry, "start at login" and "install the
  service" were sent to the daemon over IPC — during a first run, when the
  daemon does not exist, because it will not start until a vault exists and
  the wizard is what creates one. A request nobody is listening for fails
  quietly, so a user who ticked every box got a vault and nothing else, with
  no error to say so.

  The answers are now carried out in the process that collected them, and what
  happened is reported: a destination made, a job made, and a line for anything
  that did not work. A job that will not validate no longer costs the user
  their destination as well.

- **"Unlocking…" no longer waits for ever.** Pressing Unlock disabled the
  button and put "Unlocking…" on it, and exactly one line in the application
  turned that back off again: the arm for a wrong passphrase. Everything else
  left it on, including the case that mattered — a daemon that has only just
  been started and is not listening yet, which is precisely the state of the
  launch straight after a first run. The only way out was to kill the window.

  An unlock attempt now ends in one place, however it ends, and says why. An
  answer that never arrives at all ends it too.

- **The OneDrive folder is created, and it is the right one.** Backups go to
  `OneDrive/Superbackup/<machine>`: grouped, so opening OneDrive shows one
  folder rather than repository blobs loose among your documents, and per
  machine, because two PCs writing into one kopia repository directory is not
  a shared backup, it is a corrupted one. The folder is made during setup
  rather than left to the first backup at 2am.

- **Kopia is fetched during setup instead of after it.** The setup step that
  reports whether kopia is present asked the daemon, which does not exist
  during a first run — so it said "Kopia was not found" on every machine,
  including the ones that had it, and offered a button that opened a download
  page in a browser. It now looks for itself, and downloads and installs the
  newest supported release when there is none, with progress on the step.

### Added

- **Choose which OneDrive.** A machine signed in to more than one now gets
  asked which should hold the backup, with the free space and the path beside
  each. A personal and a work OneDrive are different places, with different
  quotas and different people able to read them, and picking one silently was
  the wrong answer.

- **The service asks for administrator rights rather than explaining them.**
  Almost nobody sets up a backup tool as an administrator, so "install the
  background service" was a tick box that produced a paragraph. It now raises
  the operating system's own elevation prompt. Superbackup never handles the
  credentials, and declining leaves a working installation minus the service.

### Note on releases

The `v0.7.0` tag was created one commit before the workflow fixes it was
supposed to carry. GitHub Actions takes the workflow from the tagged ref, so
the release run used the previous, broken version of it. This tag is cut at
the fixed workflow.

## [0.7.0] - 2026-09-08

### Added

- **Warn before a disk fills.** Superbackup watches the volumes its
  destinations are written to, and its own folder, every half hour. Two
  thresholds per level, because neither works alone: five per cent of a 4 TB
  drive is 200 GB and not worth a warning, while ten gigabytes free on a
  128 GB laptop genuinely is. Both adjustable, either set to zero to switch
  that rule off. The level is remembered per volume, so the log gets one line
  when a disk starts running out and one when it recovers rather than
  forty-eight a day. Buckets are not checked: they have no free space to read,
  and inventing a figure is worse than silence.

- **A job's page lists its own snapshots**, searchable by date, time or id,
  with a way into the restore browser for each. Restore starts from a
  destination and asks which of its snapshots belong to the job you had in
  mind; this is the other direction, which is the one you have in mind while
  looking at a job.

- **"Pull the ones behind"** on the Git page fast-forwards every repository
  whose remote has moved, one at a time. Only those: `git pull` in an
  up-to-date repository is a network round-trip to do nothing. Repositories
  with local changes, a diverged branch or no upstream are left alone, because
  choosing between a merge and a rebase is your decision and not a refresh
  button's.

- **A globe button on each repository row**, with the address as its tooltip.

- **The GitHub CLI installs from the dialog that wants it**, using winget,
  Homebrew or pacman. Not superbackup's own downloader, which exists for
  kopia: kopia is a private dependency in our own folder, while `gh` is your
  tool — it goes on your PATH, holds your credentials and needs updating, and
  a second copy invisible to `gh --version` in your terminal would be worse
  than none. Where the install would need a password it refuses and shows you
  the command, because a backup tool that asks for a root password is one to
  stop trusting.

- **Destinations can be marked as reachable from your other machines**, and
  those are offered as one-click choices for the key-sharing folder.

- **Release builds now cover ARM**: Linux `aarch64` and Windows `aarch64`
  alongside the existing x86-64 Windows and Linux and both macOS
  architectures. Built on native ARM runners rather than cross-compiled — the
  binary links GTK, libxdo and appindicator for the tray, and building where
  it runs is both shorter and the only version that has actually been run.

### Fixed

- **The test suite has never passed on Linux or macOS**, so the release
  workflow has never produced an artefact for either. Windows was the only
  platform anybody watched go green, and every release run has been red since
  the first one.

  Two causes. Fixtures in the key-export tests wrote `D:ackupsrchive`
  literals, which are *relative* paths on Linux and macOS, so configuration
  validation refused them — a helper that returns an absolute path for the
  running platform was already there and simply not used. And every test that
  binds an IPC endpoint failed on macOS: a Unix socket path lives in
  `sun_path`, which holds 104 bytes there, and a name built from a pid, a test
  tag and a full UUID under `/var/folders/xx/<28 characters>/T/` went past it.
  `bind` says nothing about length when it refuses. The names are now short,
  and still inside a private directory, because the directory is what
  `Server::bind` restricts to 0700 to keep other local users out — short *and*
  private, not short instead of private.

- **A locked vault produced a notification and a history row every hour.** A
  machine that is switched on but idle locks itself after the auto-lock timer,
  and every scheduled run from then until somebody types the passphrase is
  skipped — so one evening produced eight identical "Missed scheduled run"
  entries that crowded the real backups out of the list. It is now recorded
  once per locked stretch. `doctor` also warns when auto-lock is on and the key
  is not cached, because each setting is reasonable alone and the combination
  silently stops scheduled backups.

- **A skipped run said "0 of 0 succeeded"**, which is true, tells the reader
  nothing, and reads like a run that could not reach anything. It now says why
  it did not run.

- **Ten controls were drawn, clickable, and wired to nothing.** A discarded
  `Response` renders identically to a working button, so no rendering test
  would notice and `#[must_use]` cannot help — `let _ =` is exactly the syntax
  that suppresses it. Three were worse: the click was read into an empty body
  under a comment claiming something else handled it, which reads far more
  convincingly. Among them were both buttons on the first-run screen shown
  when kopia is missing, the dashboard's "View error" on a failed destination,
  and the only button on a job editor whose job had been deleted. There is now
  a test that fails on either shape.

- **"Run now" on a dashboard card opened the job instead of running it.** egui
  breaks a hit-test tie by taking the last widget registered, and the card's
  interaction covered the whole rect *after* its buttons were drawn — so it sat
  on top of them and the button never saw the press.

- **The Git page could not scroll.** It was the only screen without a scroll
  area, so with nineteen repositories the "Not in git" section sat below the
  window and could not be reached without maximising. That list is now the
  same data grid as the repositories above it rather than cards in a frame.

- **The Storage providers name column sat above its row**, and the previous
  fix was the cause: wrapping the name in a centred layout of its own replaced
  the table cell's own centred layout with one anchored to the top.

- **The recent-runs header did not line up with its columns.**
  `allocate_ui_with_layout` does not keep the size it is given, so every column
  collapsed to its own text.

- **The Credentials page ran off the right-hand edge.** A checkbox wraps its
  helper text to the width it is given, and in a plain row the first one is
  given everything — so its hint filled the card and "Share with my other
  machines" began past the edge.

- **Timestamps are ISO ordered and always carry their year.** `12 Mar` against
  a snapshot from 2024 read as this year's. Where a timestamp stands alone it
  now names its zone.

- Browsing a snapshot from a job's page reads it, rather than showing "Reading
  directory…" for ever while reading nothing.

- The About page's logo and version are left-aligned with the cards below them.


## [0.6.0] - 2026-09-07

### Superbackup backs itself up

- **Two new job types**, for the two things a file backup cannot protect.

  - **Superbackup's vault.** It holds the password of every repository you
    have. Your file backups survive without it and nothing can read them,
    and it could not be protected by an ordinary job because an ordinary job
    writes into a repository whose password is in the vault. The job carries
    the sealed file as it sits, plus a plain-text `RESTORE.txt` saying where
    it goes and how to put it back.

  - **Your SSH keys.** The keys ticked on the Credentials page are sealed
    into one file under your master passphrase *before* they leave the
    process, so what lands in a bucket or in OneDrive is useless without that
    passphrase. There is no setting that turns that off. Until now the tick
    recorded a choice that no job acted on, and the help text said so.

  Both are made from **Jobs -> New job**, build their payload into a folder
  that deletes itself when the run ends, and fail loudly rather than writing
  an empty snapshot when the vault is locked or nothing is ticked.

- **`superbackup vault restore --from <folder>`**, the other half of the vault
  backup. It refuses while superbackup is running — a running instance would
  write its own vault back over the restored one, which looks like it worked —
  checks the backed-up file actually opens with the passphrase before replacing
  anything, and keeps a dated copy of what was there. `superbackup vault
  backups` lists those copies.

- **`superbackup cred`**: `list`, `role`, `seal`, `unseal`. `cred unseal` is
  the command written into every key backup's `RESTORE.txt`.

### Waking the machine

- **Wake this computer when a backup is due** (Settings -> Scheduling, off by
  default). A desktop asleep at 02:00 never ran the 02:00 backup; the catch-up
  then ran it at 08:40 while you were working.

  It is two things, and doing only the first gives a machine that wakes, sits
  at a black screen for two minutes and sleeps again mid-copy: a wake alarm a
  minute before the run, and a request that holds the machine awake until the
  run finishes. Afterwards the request is released and the machine sleeps on
  its own timer — superbackup does not suspend it, because it cannot tell an
  idle machine from one you have just sat down at.

  Windows wakes from sleep, not from hibernation or a machine that is off, and
  the power plan must allow wake timers; the setting says so. Linux uses the
  kernel RTC alarm, which also covers hibernation but needs the system service.
  macOS reports that `pmset` is the way and does not pretend otherwise.

### Fixed

- **Five tray menu entries did nothing at all.** Activity, Settings, a job's
  own activity, "fix kopia" and Unlock all launch the window with `--screen`,
  and `gui` took no arguments — so the command line was rejected and the child
  exited before drawing anything. Nothing caught it because a process that
  exits 2 looks exactly like one that was never asked for much. The window now
  takes `--screen` and `--job`, and every command line the tray builds is
  asserted to parse.

- **The git repository dialog was unusable.** Its Branches, Working trees and
  Documents tabs did nothing, and so did its Close button. Two separate
  defects: the segmented control updated the selection but never reported the
  change, and the dialog only wrote the new tab back when the change was
  reported; and the Close button's click was discarded with `let _ =`. Four
  more buttons in other dialogs had the same defect and are fixed too.

  **Seven controls in total were drawn, clickable, and wired to nothing.** A
  discarded `Response` renders identically to a working button — it highlights
  on hover and does nothing — so no rendering test would ever have noticed, and
  `#[must_use]` cannot help because `let _ =` is exactly the syntax that
  suppresses it. There is now a test that scans the interface's source and
  fails on a discarded click.

- **A key opened automatically could not be closed again.** Loading a key into
  the agent was reversible only by restarting the agent, which on Windows means
  restarting a service. There is now a "Stop opening it" button, which also
  deletes the copy the Windows service agent keeps in the registry so the key
  is not reloaded at the next boot.

- **A key with its own passphrase can now be opened from the window**, by
  opening a terminal that runs `ssh-add` for it. The passphrase goes from your
  keyboard to `ssh-add` and reaches neither a command line nor superbackup,
  which is what makes this the safe way round. The terminal is opened by the
  window rather than the daemon: a service in session 0 would put it on a
  desktop nobody is looking at.

- **The dashboard's "View error" link did nothing** on a destination that had
  failed — the one moment somebody wants to know what went wrong. It now opens
  that run.

- **The first-run screen offered two buttons that did nothing** on a machine
  without kopia — "Download Kopia" and "Choose a file…" — at the one moment
  the user has no other way forward. Same defect as the dialog buttons above:
  drawn, clicked, discarded. Choosing a file now sets and saves the path so
  the probe above it turns green; Download opens Kopia's own releases page.

- **The Name column on Storage providers sat above the rest of its row.** The
  previous fix was the cause: wrapping the name in a layout of its own replaced
  the table cell's own centred layout with one anchored to the cell's top edge.
  Every other column lines up by doing nothing, and now so does this one.

### Added

- **Destinations can be marked as reachable from your other machines.** A
  label, not a mechanism — but nothing about a path says whether a second
  machine can open it, and it decides whether the shared key bundle lands
  somewhere useful. Marked destinations carry a badge in the list and are
  offered as one-click choices for the key-sharing folder.


## [0.5.0] - 2026-09-07

- **Make a new SSH key pair**, from the Credentials page. Ed25519 by default,
  RSA 4096 for a host too old to take one, with the public half kept on screen
  afterwards because pasting it into a forge is the very next thing anybody
  does.

  The key has **no passphrase**, and the dialog says so before you press the
  button. `ssh-keygen` accepts one only in an argument or from a terminal, and
  an argument is readable by every process on the machine — the same leak the
  kopia driver argv rule exists to prevent, and it would be strange to hold
  repository passphrases to that standard and not SSH keys. A key with no
  passphrase is also exactly what opening it at boot unattended requires. To
  add one, `ssh-keygen -p -f <key>` in your own terminal, once.

- **Open keys without being asked.** The Credentials page shows which agent is
  running, which of your keys it is holding — matched by fingerprint — and
  whether that survives a restart, with a button to load the ones that are not.

  On Windows this deliberately asks the `ssh-agent` **service** rather than
  whichever `ssh-add` is first on PATH. Git for Windows ships a second one
  talking to a different agent, both are on PATH, Git's is usually first, and
  they give opposite answers about the same key on the same machine. Only the
  service keeps keys across reboots, which is what "open it at every boot"
  means here.

  A key with its own passphrase is not loaded from the interface: superbackup
  will not put a passphrase on a command line, so the button says so and gives
  you the one command to run instead.

- **A Credentials page.** The SSH keys this machine signs in with, found in
  `~/.ssh` and reported from their *public* half, their name and their
  permissions — algorithm, comment, and the `SHA256:` fingerprint a forge
  shows in its settings, so a key here can be matched against a key on GitHub
  by eye. A private key file is never read, except a 128-byte header check
  that tells an encrypted key from an unencrypted one.

  The GitHub CLI appears as its own kind of credential when it is signed in:
  superbackup borrows it rather than holding a token, so there is nothing
  here to leak and you revoke it where you granted it.

- **Sharing keys between your machines, sealed.** Keys marked for sharing are
  written to a folder as one bundle, **encrypted under your master
  passphrase**, so what lands in OneDrive or a bucket is useless to whoever
  finds it. Another machine unseals it into its own `~/.ssh` with owner-only
  permissions. There is no plaintext option, because one would exist to be
  chosen by whoever is least able to judge the consequence.

  Both directions ask for the master passphrase again: an unlocked window is
  not consent to gather every private key on a machine into one portable
  file. A bundle from a newer build is refused whole rather than half-read,
  and a file name inside one that tries to escape the key folder stops the
  whole unsealing before anything is written.

- **Folders that are not in git.** The scan now reports the direct children
  of your sources that hold no repository — the most exposed thing on a
  developer disk is a project nobody ever ran `git init` in, and it was
  invisible to a list of repositories. Ones holding a manifest, a source
  folder or a README are marked as looking like real work and sorted first.

- **Start tracking, from that list.** `git init` on the chosen branch, a
  first commit including everything `.gitignore` does not exclude, and
  optionally a repository created on GitHub through the CLI. Private unless
  you turn that off, and **nothing is pushed**: creating an empty repository
  is reversible in one click and pushing a tree that turned out to hold a
  `.env` is not.


## [0.4.0] - 2026-09-07

### Added

- **The Git section is a repository manager.** Clicking a repository opens
  everything about it: every branch with its tracking state (and a plain
  "never pushed" where there is no upstream), every linked working tree,
  every remote with a link to its page, and how each remote authenticates.
  Branches are where unpushed work actually hides — one repository on the
  machine this was written on has two `aw/*` branches that were never pushed,
  which no list of "the current branch is fine" could ever have shown.

  Also `superbackup git show <PATH>`, which prints the same thing.

- **Mark a repository as External.** For a clone you read and will never
  commit to. It stays backed up; it stops being counted among the folders
  holding work you could lose, so "you have not pushed your changes" is no
  longer said about a checkout you have no changes in. Stored in
  superbackup's configuration, never written into the repository — writing
  into a checkout you asked us to leave alone is the one thing the setting
  says not to do. `superbackup git external <PATH>`, `--off` to undo.

- **Which credential each remote uses.** The *mechanism*, never the secret:
  `SSH · id_ed25519`, or `HTTPS · manager` naming the credential helper git
  will ask. A key's path is not secret — it is in your `~/.ssh/config` and in
  every `ssh -v` line — and it is exactly the thing that is hard to find out
  when a push starts failing. The key's contents, a token's value and a
  stored password are never read, displayed, or asked for. Where ssh's own
  config decides, it says so rather than guessing.

- **Read a repository's own documents in place.** README, CHANGELOG, LICENSE
  and CONTRIBUTING, when the root has them, shown rendered rather than raw —
  deciding whether a repository is yours or somebody else's usually starts
  with reading one. Never editable, never navigable, and no images or HTML:
  this displays a file out of a repository that may not be yours, and the
  safe thing for such a file to be able to do is nothing except be read.

- **Live progress on a job's status page.** The same per-destination bars,
  counts and throughput graph the dashboard shows, rather than a second
  lesser rendering of the same run — a job page that went quiet the moment
  the job started would be the one page you would want open at that moment.

### Fixed

- **Verify reported nothing when it worked.** The destinations list renders
  a probe's result in place for a failure and for "reachable but no
  repository yet", and returned nothing at all for plain success — while the
  toast that would have said so is suppressed on that very page on the
  grounds that the list shows it. Pressing Verify on a destination that was
  completely fine therefore blinked and reported nothing, which reads as a
  button that does not work.

- **"Last verified: never", forever.** `Destination::last_verified_at` was
  cleared on a key rotation and set by nothing at all, so every destination
  claimed it had never been checked however many times it had been —
  including ones a backup had just written to. A successful reach-and-write
  now records it, as the provider check already did.

- **A long label pushed the whole page off the left edge.** `kv` draws its
  label right-aligned in a fixed 160px column, so a destination named
  `onedrive-superbackup-awpc34` grew *leftwards* out of its box, out of its
  card, and under the navigation rail — taking the rest of the page with it.
  The label is elided to its column now, with the full text on hover.

- **The repository details panel opened where you could not see it.**
  Nineteen repositories is a table taller than the window, so clicking a row
  near the top appeared to do nothing: the answer was rendered thirteen
  hundred pixels below. The panel is scrolled into view when it opens.

- **Restores never finished, on screen.** The dialog said "Estimating…" and
  span for ever over a restore the daemon had already completed and logged.
  The daemon publishes progress and completion on the same stream a backup
  uses, keyed by the run id the request returns — and nothing was listening.
  The dialog now recognises its own run, shows real progress, and closes
  when it is done, saying where the files went.

- **Double-clicking a file to preview it always failed.** `kopia restore`
  writes a single file *at* the target path it is given, and it was given the
  cache directory — so it tried to replace the directory with the file and
  was refused: "cannot replace …\cache\preview with tempfile … Access is
  denied".

- **Restores were not in the activity log**, and are now — when they start,
  not only when they finish, so an attempt that hangs or is killed still
  leaves a trace. They are attributed to the job that writes the destination
  as well, because "did anyone ever restore from this?" is a question asked
  about a job.

- **The four job templates were four different heights.** Only one has a
  "Recommended for developers" line, and the card height was a floor rather
  than a height, so that one grew and the others sat at the minimum. Every
  card reserves the eyebrow's row now, so the titles line up too.

- **Cron schedules read as sentences.** `Cron: 0 8-17 * * 1-5` is exact and
  tells nobody when the job runs; it now reads "Hourly, 08:00 to 17:00,
  Monday to Friday", with the expression itself on hover. An expression whose
  shape cannot be paraphrased honestly is still shown as written — a wrong
  sentence about when a backup runs would be worse than no sentence.

- **The throughput graph was drawn with `convex_polygon`**, and a throughput
  curve is not convex — egui triangulates on the assumption that it is, which
  is where the crossing slabs and stray wedges came from. It is a triangle
  strip now, correct for any shape, with a gradient that fades downwards, a
  curve smoothed through the readings rather than straight between them, two
  faint gridlines to read the height against, and a dot on the latest value
  so the eye has somewhere to land. The smoothing passes through every
  measurement — these *are* the readings — and its overshoot is clamped, so a
  spike cannot draw a rate below zero or a line outside its own box.

- **The repository details are a dialog.** A panel under a table taller than
  the window is a panel nobody sees; scrolling to it helped and still meant
  losing your place in the list.

- **Clicking a job on the Jobs page** opens its status page, as it already
  did from the dashboard.

- **A real Markdown viewer.** Headings, bold, italic, inline code, fenced
  code with horizontal scroll (a wrapped command line is one you cannot
  copy), nested and numbered lists, block quotes, rules, pipe tables, and
  links that show their destination and open only when clicked.

  Written rather than pulled in, because what it displays is a file out of a
  repository that may not be yours: no HTML, no images, nothing fetched, and
  only `http`, `https` and `mailto` are treated as links at all — a
  `javascript:` URL in somebody else's README is not a link, it is an
  attempt. Eight tests, including that one.

- **Markdown from inside a backup.** Double-clicking a text file in the
  restore browser shows it in that viewer instead of handing it to the
  operating system, which used to open an editor over a copy in a cache
  directory — surprising, and easy to mistake for the live file.

- **The repository dialog is organised.** Overview, Branches, Working trees
  and Documents, each with a count. Branches are a table with tracking state
  and a banner naming how many have never been pushed; working trees say
  which is the main one, which are detached, and which git considers stale.

- **Usage on the storage providers page**: how much each account holds,
  when it was last written to and how much that wrote. A figure that has not
  been measured yet reads as "not measured" rather than as zero, and a
  partial total is marked with a `+`.

### Fixed

- **The three dashboard tiles were three different sizes.** Each was given
  the same box and then drew a card that sized itself to its own content, so
  none of them filled the width it was given and each was as tall as its own
  text needed.

- **The recent runs list was cards inside cards.** It is a table now, with
  the numbers right-aligned to each other, because runs are compared down a
  column — did it get slower, is it uploading less, when did the failures
  start. Failed destinations are named rather than counted.

- **The storage providers name column** sat above the row it belonged to.






## [0.3.0] - 2026-09-06

### Added

- **Git inventory.** A new Git section answers the question this whole program
  exists for: *which of the folders you back up hold work that exists nowhere
  but this disk?* It finds every git repository under your jobs' source
  folders and sorts them by how much of their work is only here - uncommitted
  changes first, then commits that were never pushed, then repositories with no
  remote at all. A repository that is committed and pushed is already safe on a
  forge; those sort last and are green.

  Buttons for the obvious next step, on the rows that need them: **Pull**,
  **Commit** and **Push**. Pull is always `--ff-only` - a branch that has
  diverged is left alone, because choosing between a merge and a rebase is your
  decision and not a backup tool's. Push asks first, being the only one of the
  three that sends code off the machine.

  Also available from the command line: `superbackup git list`, with
  `--at-risk` to show only what is unprotected, and `git pull`, `git commit`,
  `git push`.

- **Ask the remote where it actually is.** `ahead 0, behind 0` in `.git` means
  "in sync as of your last fetch", and a repository last fetched in March will
  cheerfully report itself up to date all summer. Turning on "Ask each remote
  where it is" queries each remote directly with `ls-remote`, which is a
  read-only call: no fetch, no ref update, nothing written into a repository
  you did not ask us to touch. Off by default, since it is the only part that
  uses the network.

- **Folders git refuses to read are now fixable.** Anything created from an
  administrator shell on Windows belongs to `Administrators`, and git will not
  open it - three of nineteen repositories on the machine this was written on.
  Those used to be dead rows reading "Unreadable"; they now say why, and offer
  a **Trust** button that does what git's own error message instructs. The
  dialog says plainly that this turns off a security check for that one folder,
  and why the check exists.

- **GitHub, GitLab, Gitea, Forgejo, Azure DevOps and Bitbucket** are
  recognised from a remote's URL, in every form git accepts - `https://`,
  `ssh://`, and the `git@host:owner/repo` form that is not a URL at all. A
  self-hosted host is reported as self-hosted rather than guessed at, because a
  GitLab and a Gitea at `git.company.com` are indistinguishable from here.

### Changed

- **Bandwidth limits are in Mbit/s everywhere, and the number boxes are number
  boxes.** Connections are sold in megabits and every speed test reports
  megabits, so "half of my 100/100 line" should be `50` - the kB/s the limit is
  stored in is now never shown. The value box was an egui `DragValue`, which
  silently changed its own value when the pointer was dragged across it;
  nothing on screen said so, and the number moved when you meant to select the
  text. It is now a plain field you type into, with the slider beside it for
  dragging.

- **The About page shows the superbackup logo** rather than the tray's idle
  status dot, which at 64px was a plain blue circle.

### Fixed

- **Clearing a destination could have deleted your own folders.** The new
  `dest.clear_repository` matched kopia's blob names by their first letter, so
  a `src`, `notes`, `music`, `photos` or `projects` folder sitting beside a
  repository matched too - and the clear deletes directories recursively. It
  now refuses to run at all unless the folder actually holds a
  `kopia.repository`, deletes only what matches kopia's real on-disk layout,
  and reports by name everything it chose to leave behind, including the
  `_superbackup` folder that carries your machine identities.

## [0.2.9] - 2026-09-03

### Fixed

- **Your own exclusions were reported as warnings.** A job that excluded
  `node_modules` said so through an amber "Warnings" badge on every single run,
  for the crime of honouring the rules you wrote - and buried the real warnings,
  unreadable files and genuine errors, in the same list. Exclusions are now a
  *note* rather than a warning: a run that excluded things and hit no problems
  is green, and the counts are shown on the run as information. Nothing is
  hidden - what the rules kept out is stated, it simply stops pretending to be
  a fault.

  This also answers the "let me suppress these warnings" ask by removing the
  warning: there is nothing left to suppress.

## [0.2.8] - 2026-09-03

### Fixed

- **No release had ever been published, and CI had never been green.** The
  Windows build succeeds and always has; the release job required *every*
  platform, so a clippy lint on macOS silently withheld a Windows artefact that
  had already compiled, tested and packaged. The release now publishes what
  built - and refuses outright if the Windows artefact is missing, because
  Windows is the priority platform and a release without it is not a release.
  Which platforms are present is stated in the job log rather than left to be
  inferred from the file list.
- **`shortcut.rs` did not compile on Linux at all.** Reading a desktop entry
  passed the whole argument vector where a path was wanted. Two constants were
  also dead on the platforms that do not use them, which fails a `-D warnings`
  clippy run. Both were introduced with the applications-menu work and were
  invisible here, because the only platform built locally is the one they
  happened to work on.

## [0.2.7] - 2026-09-02

### Fixed

- **Opening "New destination" froze the window.** The Google Drive detection
  added earlier walked `A:` to `Z:` and stat-ed every letter, and opening an
  empty floppy or optical drive blocks until the device times out. It now reads
  the mounted-letters bitmask, which answers which drives exist without
  touching any of them, and skips removable media. A test asserts detection
  finishes in well under a frame.
- **Buttons inside a table row did nothing visible.** Making rows clickable
  meant a click on a button inside one landed on the row as well, so "Verify"
  verified *and* navigated to the editor, and "Run now" on the dashboard ran
  the job *and* opened it - in both cases the navigation is what you saw, so
  the button looked broken. A control inside a row now wins.
- **A job name sat above the rest of its row.** The cell wrapped its content in
  a vertical layout, which lays out from the top and so opted out of the
  table's own centring; with no description that left a single line high.
- **`destination repository contains incompatible data` is explained.** It is
  what `sync-to` says when the destination already holds a *different*
  repository, which is the one failure that looks like a bug and is really a
  statement about what a copy is: a copy is the same repository in a second
  place, so it has to start empty. It now says so, and says what to do.

### Added

- **The encryption keys export as JSON as well as prose**, so they can be read
  back one at a time rather than retyped. Same keys, same sensitivity; the
  prose document is for a person and a safe, the JSON is for getting a machine
  back. Each entry carries the destination id, so an import can match a key to
  its destination even after a rename.

## [0.2.6] - 2026-09-02

### Fixed

- **The vault was never backed up before an ordinary change.** Rotation and
  remote-pull both took a copy first; `save` did not - and `save` is the path
  every stored secret goes through. So the directory the interface describes as
  "written before every change to the vault" stayed empty through every change
  that actually happened, and the one thing those copies exist for was missing
  exactly when it would have been needed.
- **A destination could never be turned into a copy of another.** A replica has
  no key of its own, so the configuration is invalid while it carries a
  passphrase handle - but the update path preserved that handle
  unconditionally, so the editor cleared it, the daemon put it back, and
  validation then rejected the result. Clearing is now allowed, which is the
  one change to a handle a client may legitimately make; repointing one at
  another destination's secret still is not.
- **The explanation of that error was redacted away.** `passphrase_ref` names
  *where* a secret is stored and never the secret, but "passphrase" is a
  redaction hint, so the message came out as
  `destinations[storj-s3].passphrase_ref: [redacted]` - the user was told there
  was a problem and not what it was. A `*_ref` key is a handle and is no longer
  masked; every key naming an actual credential still is, with a test pinning
  both directions.

### Added

- **Double-click a file in the restore browser** to restore a copy into a
  private cache and open it with whatever the system associates with it, so
  "is this the version I want?" can be answered without restoring over
  anything. Programs and scripts are shown in their folder rather than
  launched: restoring something from a backup is not consent to run it.
- **A restore queue below the browser**, listing everything marked wherever it
  was marked, with per-item removal and a clear-all. The selection accumulates
  across directories and used to be visible in full only in the confirmation
  dialog, after the choosing was over.

### Changed

- **Every destination kind is named for what it is, not where it sits.** Three
  read `... repository` and the fourth read `S3 bucket`, so an S3 destination
  looked like a container while the others looked like contents. A bucket is
  somewhere a repository is put, and holds one per key prefix - which is how
  several machines share one. `Folder mirror (no repository)` stays a mirror on
  purpose: it is the one destination that deliberately is not a repository, and
  that is why "destination" remains the umbrella word.

## [0.2.5] - 2026-09-02

### Fixed

- **No table row in the application was clickable.** egui tables sense hover
  unless told otherwise, and not one of them said otherwise - so
  `row.response().clicked()` was false on every row of every table, and every
  list that opens something by being clicked did nothing at all. Activity runs
  and events, Destinations, Jobs, Storage providers, the snapshot list and the
  restore file browser were all inert. Six screens, one line each.
- **Restore said "Loading..." for ever.** A destination with no *known*
  snapshots showed the loading label whether or not anything had ever been
  asked - so every unselected destination sat there loading permanently, and a
  destination that genuinely holds nothing looked identical to one still
  working. The three states are now told apart.

### Added

- **A folder button on each snapshot row** that opens the browser, and a
  **Repository column** showing where the snapshot physically lives. The row
  stays clickable, but a row that opens something with no affordance on it is
  a row nobody clicks.
- The **bandwidth slider now appears everywhere a limit is set** - the job
  editor and the destination editor had their own plain number boxes, and only
  Settings got the slider when it was added.

### Changed

- **Chained destinations are no longer a decision on every destination.** The
  choice was a mandatory two-way radio on a screen where almost nobody needs
  it. It is now a single opt-in, and appears only when there is something to
  copy from or the destination is already a copy. The relationship itself
  still lives on the destination rather than the job, because a replica *is*
  the same repository as its source permanently - `sync-to` copies the format
  blob - and two jobs cannot hold different opinions about that without one of
  them creating a separately-keyed repository where the other expects a copy.

## [0.2.4] - 2026-09-02

### Fixed

- **Clicking the tray icon did nothing.** The click was received and the
  interface was launched - and the launch failed every time, because the tray
  process detaches its console at startup, which leaves its own standard
  handles dangling, and `Command` hands those to `CreateProcess` by default.
  The log said "could not open the interface (os error 50)"; the user saw
  nothing at all. The child now inherits no handles, since a window has no use
  for a console. Reproduced in isolation - a process that allocates a console,
  frees it, then spawns with inherited stdio fails, and with null stdio
  succeeds.
- **The restore browser could never list anything.** `snapshot.list` reports a
  snapshot's *manifest* id, and that is what every client held and passed back
  - but `kopia show`, which is what browsing runs, addresses the *object* id of
  the snapshot's root directory and rejects a manifest id outright: `invalid
  content ID: "3e0f..." (17 vs 33)`. The daemon now resolves one to the other,
  so callers keep passing the id they know, and restoring a path inside a
  snapshot addresses the same object browsing does rather than the two
  disagreeing. The path is still validated before anything is opened, so a
  `..` is refused on its own terms.

## [0.2.3] - 2026-09-02

### Added

- **superbackup can put itself in the applications menu.** The Start menu on
  Windows (a real `.lnk`, written through the shell rather than hand-rolled),
  an XDG desktop entry on Linux - one file, read by GNOME, KDE, XFCE and LXQt
  alike - and a `~/Applications` link on macOS. Always under the user's own
  profile: the all-users location needs administrator rights, and asking for
  elevation to add a shortcut teaches people that elevation prompts are
  routine. New command `app.set_shortcut`, and the entry's state and path are
  reported alongside the service.
- **First run asks.** The setup flow now offers the menu entry, starting at
  login, and installing the background service - with a tooltip on the last
  one explaining what it buys: without a service superbackup runs only while
  you are signed in, so a machine at the login screen backs up nothing, while
  a service runs from boot whether or not anyone has logged in. The tray icon
  still appears and still manages everything either way. Being findable is
  defaulted on; running at login and installing a service are not, because
  those are impositions and have to be asked for.

### Fixed

- **The setup switches did nothing.** "Start superbackup when I sign in" and
  "Install the background service" were rendered, stored, and then dropped:
  nothing read either field, so a user who asked for both got neither - and no
  error either, because nothing had been attempted. They are now applied, each
  as its own request, so a refused elevation prompt for the service does not
  silently cost the menu entry as well.

## [0.2.2] - 2026-09-02

### Changed

- **A locked vault now locks the window.** It used to be announced in four
  places at once - a banner on the dashboard, a pill in the status strip,
  per-screen empty states, and a modal raised by the next action that needed a
  key - while the user could still walk through Jobs, Destinations and Storage
  providers. That is both nagging and backwards: repeating a message four times
  teaches people to dismiss it, and showing the configuration while the keys are
  locked protects the keys and publishes the map to them. There is now one lock
  screen, with one unlock control, and the only thing readable without a
  passphrase is the five most recent runs and how each ended - Completed,
  Completed with warnings, Error, Missed scheduled run. That is the one question
  worth answering while locked, and answering it needs nothing secret.

### Fixed

- **Scheduled runs piled up for ever against a locked vault.** A run is
  announced as active the moment it is queued, and the skip that follows carried
  no run id - so nothing could retire it. Every scheduler tick left another
  "Queued" card behind: seven of them, started an hour apart, sitting in
  "Running now" and unable to finish because none had started. The skip now
  names the run it retires, and a missed scheduled run is recorded in history as
  one instead of being dropped.
- A sentence in the new lock screen rendered with a gap in the middle of it -
  the same broken string continuation swept earlier. A test now scans `copy.rs`
  for runs of spaces mid-sentence, so the whole class fails the build rather
  than reaching a screen. Verified by injecting one.

## [0.2.1] - 2026-09-02

### Fixed

- **Restore could not find any snapshot to restore.** kopia prefixes every tag
  key with `tag:` when it stores it, so a snapshot created with
  `--tags=superbackup-job:<id>` comes back as `{"tag:superbackup-job": …}`.
  The lookup used the bare name, so a snapshot's job was always unknown — which
  made every job-filtered query empty. `superbackup restore Development`
  answered "Development has no snapshots to restore from" about a repository
  holding 134,833 files, and `superbackup snapshots Development` said none had
  ever been taken. Verified against kopia 0.23.1 by writing a tag and reading it
  back, and end to end by restoring a file out of the real 15.2 GB snapshot and
  byte-comparing it with the original.

## [0.2.0] - 2026-09-01

The release in which the backups actually run. 0.1.0 could not create a
repository on any platform: every kopia invocation carried a malformed boolean
flag, and the one error message that would have explained it was being discarded
before it reached anyone. Both are fixed, and a backup of 134,833 files to
OneDrive and a repository on StorJ were made with this code.

### Added

- **A live throughput graph** on each running job. A single "89 MB/s" reading
  cannot tell a slow backup from a stopped one — a number that stopped updating
  looks exactly like a healthy one — so the recent rate is now drawn as a
  shape, scaled to its own peak and labelled with it. The series is kept in the
  window, bounded, and dropped when the run ends.

- **Google Drive**, as a detected folder rather than an API integration.
  Google Drive for Desktop mounts your Drive as a filesystem, as you, against
  the storage you pay for; the destination editor now finds those mounts and
  offers them. kopia's own `gdrive` backend was deliberately not used: it is
  marked `[Not maintained]` upstream, and it authenticates as a *service
  account*, whose files are owned by that account and count against a quota a
  consumer Google plan does not grant it — so backing up "to Google Drive" that
  way would not use the storage the user bought. Streaming mode is detected and
  warned about, because a repository made of placeholders is read on every
  operation and will stall. Detection was written against Google's documented
  layouts and could not be exercised against a live client; every route
  degrades to "not found", leaving the path typeable by hand.

- **Export and import the configuration as a file**, for moving a setup between
  machines without a Git remote. `superbackup remote export FILE` writes the
  same sealed document `remote push` publishes — encrypted under the master
  passphrase — and `remote import FILE` verifies it and reports what applying
  it would change, through the *same* checks a pull goes through: signature,
  decryption, validation, the rollback guard and the different-vault guard. A
  file carried on a stick is not more trustworthy than a Git remote for having
  been carried by hand. Nothing is written until `remote apply`.
- **"New storage provider…" in the destination editor now works.** It set a
  flag nothing read, so choosing it did nothing at all. It now opens the
  provider editor, says why you are there, and on save returns to the
  destination with the new provider selected. The provider is still kept
  separately, so other destinations can use it.

- **Bandwidth limits have a slider**, marked off in 10 Mbit/s notches from 0 to
  1000, with upload and download on one shared label column so their boxes,
  units and Mbit readouts line up. The number box stays authoritative: dragging
  snaps to a notch, but a typed value is left exactly as typed rather than
  rounded to the nearest one.

- **Chained destinations have an interface.** A destination can now be filled
  by copying an existing repository from another destination instead of reading
  the job's folders a second time — back up to OneDrive, then copy that
  repository to StorJ, with the folders read once. The destination editor asks
  where the data comes from, offers only the destinations that would not form a
  loop, and states the one thing that must not be misunderstood: a copy **is
  the same repository in a second place**, opened with the source's passphrase.
  It has no separate key, because `kopia repository sync-to` copies the format
  blob. So the encryption panel is removed for a copy rather than shown
  disabled — a greyed-out algorithm picker would still imply a second key
  behind it. Ticking a copy in a job adds the destination it copies from as
  well, and says so, because a copy made from a source the same run did not
  update would replicate stale data and still report success. Runs show which
  destinations were copies, from where, and why a skipped one was skipped.
- **superbackup talks to S3 directly.** A small signed client
  (`crates/core/src/s3.rs`) implements Signature Version 4 — canonical request,
  string to sign, the four-step key derivation, `x-amz-content-sha256`,
  `x-amz-date` and the `Authorization` header — against AWS's own published
  test vectors, and reads `ListBuckets` and `ListObjectsV2` with a bounded
  parser written for those two shapes rather than a general XML library. No AWS
  SDK and no second TLS stack: it reuses the `reqwest`/rustls already in the
  tree. New IPC commands: `provider.list_buckets` and `provider.list_objects`.
- **Testing a storage provider works before any destination exists.**
  `provider.test` used to borrow the first destination that used the provider
  and go through kopia, so before the first bucket existed it could only answer
  "there is nothing to test against" — exactly when someone has just pasted a
  key pair. It now signs a real `ListBuckets`, which proves the endpoint
  resolves, TLS succeeds, the clock is close enough and both halves of the key
  are right, and it returns the bucket names.
- **A bucket picker in the destination editor**, populated from the provider,
  beside a manual field that is never disabled. Offline, a locked vault, a key
  scoped to one bucket, or a provider that has not been saved yet all leave the
  list unavailable with the reason shown — and none of them can stop a
  destination being created.
- **An optional administration-panel URL on a storage provider.** Where you log
  in to manage the account and rotate its keys, prefilled for StorJ and Amazon
  S3 and clearable, reachable from the provider editor and from any destination
  that uses it. Documentation only: nothing connects to it, and it is kept out
  of the plain-text key-export document.

- **A real Kopia page in Settings.** It shows the full resolved path of the
  binary in use, its version, and which of the four resolution routes produced
  it — with every route listed, chosen or not, so "why this kopia?" has an
  answer on screen. A "Run the checks" action executes `kopia --version` and
  `repository status` against a chosen destination and shows the exact command
  line, the exit code and both output streams verbatim. The command line is
  safe to display and worth displaying: secrets reach kopia through the
  environment and never through `argv`, and the names of those variables are
  shown while their values are not. New IPC command: `kopia.probe`.
- **Job preview (dry run) in the interface.** The engine has supported
  rehearsals end to end for some time and none of it was reachable from the
  window. A Preview action now exists on the jobs list, the job editor and the
  dashboard job card, and opens a screen with one card per destination — the
  fan-out is never flattened — showing what would be copied, what is already up
  to date, and, where a figure genuinely cannot be known, saying so instead of
  printing a zero. A rehearsal is recorded with its own `Trigger::Preview`, so
  the history can never mistake it for a backup.
- **Encryption keys: validate and export.** A "Check the stored key" action on
  a repository destination opens the repository with the key and reports what
  happened — a real connect attempt, not a format check (`dest.check_key`). An
  export writes every repository encryption key, its destination, location,
  algorithms and the `kopia repository connect` command that opens it, to a
  plain-text file the user chooses, so a repository can be recovered years
  later with the kopia CLI alone (`vault.export_keys`).
- **A machine manifest next to the backups.** Every run now writes or refreshes
  `_superbackup/machines/<id>.json` and a human-readable README at each
  destination with a local path, so a drive holding several computers' backups
  can be understood during a recovery. On by default, switchable off, and
  reported honestly as unavailable for object storage. The destination editor
  lists the computers that have backed up to a destination.

### Changed

- **The tray icon is the superbackup mark again.** It was an abstract ring with
  a status pip — good at encoding five states, and it looked nothing like the
  application, so the one place the program is seen all day did not say which
  program it was. Every tray mark is now the interlock from
  `assets/icons/superbackup.svg`, in one ink, with a status badge in a well
  knocked out of its bottom-right corner: a filled disc for `idle`, that same
  circle opened into a spinning ring for `running`, a triangle for `attention`,
  two bars for `paused`, a cross for `failed`. The state is carried by the
  badge's *silhouette*, so it survives greyscale and the macOS template where
  colour is discarded entirely, and the mark is identical in all five states so
  the set reads as one application. Drawn at the 16 px floor, which retires the
  separate large/small size profiles: it is now one drawing at every size.
  Every badge ink is variant-aware and clears WCAG 1.4.11 on the taskbar it is
  drawn on — the worst is 4.95:1, where the old `attention` pip was 1.92:1 on a
  light taskbar and the old `failed` pip 2.94:1 on a dark one.

- **"Can I reach this place?" and "is there a repository here?" are separate
  answers.** `dest.test` used to build a kopia driver, which needs the
  repository encryption key — which does not exist until the repository does —
  so a destination that had been added but not yet created reported as
  *unreachable* even though it was plainly reachable. Reachability is now
  established with no key at all (a signed `ListObjectsV2` plus a bounded write
  probe for S3; the directory probe for a folder), and repository presence is
  reported separately in a new `repository_present` field by *looking for*
  kopia's `kopia.repository` blob, never by opening it. Opening it with a key
  remains `dest.check_key`. A reachable destination with no repository yet is a
  success with a note, not a failure.
- Errors from an object store are distinguished rather than collapsed: a
  wrong access key, a wrong secret key, a clock more than fifteen minutes out,
  a key that is valid but not permitted to list buckets, a bucket that does not
  exist, a wrong region, DNS, TLS and connection failures, and an endpoint that
  answers but is not S3 each get their own sentence and their own next step.

- `vault.export_keys` is the first and only IPC command that returns secret
  material. It requires an unlocked vault *and* the master passphrase
  re-presented, is rate limited, is logged, and writes no file itself. The
  "no plaintext secret over IPC" rule in `THREAT_MODEL.md` §A7 has been
  rewritten to record the exception, its bounds and its residual risk rather
  than quietly ceasing to be true.
- The vault badge in the sidebar is sized to its content. It was a fixed 32px
  with two lines of text inside it, so "Locked / Schedules are blocked" ran to
  the edge and read as clipped.

### Fixed

- **The CLI could not find a daemon it had just started.** The IPC endpoint is
  named from a hash of the configuration directory, and the hash was taken over
  the raw path bytes — so `SUPERBACKUP_HOME=C:/x` and the same directory written
  with backslashes produced two different pipes, as did a difference in case on
  a filesystem that ignores case. Separators, trailing separators and (where
  the platform is case-insensitive) case are now normalised first. Genuinely
  different homes still get their own endpoint, which is the whole reason the
  tag exists.

- **Sentences broke apart mid-line across the interface.** Multi-line string
  literals had their `\` continuations collapsed into runs of literal spaces,
  which rendered as gaps in the middle of a sentence — "every repository key.
  &nbsp;&nbsp;&nbsp;&nbsp;Anyone who has both". 54 of them, in schedule
  descriptions, exclusion explanations, platform messages and CLI output.

- **Every kopia command was malformed.** Kopia's CLI is kingpin, which declares
  booleans as `--[no-]flag` — they take no value, so `--flag=false` parses as
  `--flag` plus a stray positional `false`. superbackup rendered the `=false`
  form, with a comment asserting it was "kingpin's", and put
  `--persist-credentials=false` on *every* invocation. So every real kopia
  operation died with `expected command but got "false"`, which the classifier
  could not recognise and reported as the useless "kopia reported an error".
  Creating a repository, connecting to one, restoring — none of it could ever
  have worked. Kopia genuinely uses both spellings (`maintenance set
  --enable-full=true` is a value flag), and a test now pins the two apart.
- **kopia's actual words were thrown away.** The driver captured stderr,
  classified it, carried it to the daemon — and then the mapping to the wire
  error passed the generic headline and dropped the detail. An unrecognised
  failure now carries kopia's own text, and every kopia failure is logged in
  full. Finding the bug above took one run once this was in place.
- **A repository destination was created with a passphrase reference pointing
  at nothing.** The handle was minted on the theory that something would store
  a passphrase against it later; nothing did. Every operation that needed it
  failed with "the vault has no entry for repo-passphrase:…" — verify, restore,
  and repository creation alike. The passphrase is now generated and stored
  first, and the handle written only once it resolves.
- A local repository that had just been created still reported "no backup
  repository here yet": kopia's filesystem backend suffixes blob names, so the
  format blob is on disk as `kopia.repository.f`, and only the bare name was
  looked for.
- **This machine never learned its own name.** `Config::default` minted a
  placeholder identity — label "this-pc", hostname "unknown" — and although
  `platform::identity::detect` and `refresh` both existed and were tested,
  nothing in the running application called either. A first run now detects the
  real machine before the first save, so the destination folder is named after
  it, and every start refreshes hostname, OS build and user. The slug is never
  touched: it is the folder name under every destination root, and moving it
  would leave repositories where kopia cannot find them.
- **The machine label could not be typed into.** The field rebuilt itself from
  the daemon's snapshot every frame, so each keystroke was discarded and the
  box snapped back — and there was no command behind it to save to anyway.
  There is now `machine.rename`, which changes the label and deliberately not
  the folder name.
- Verifying a destination reported the result twice: once as the banner the
  destinations list already draws, and again as a toast on top of it, once per
  destination. The toast is now only raised where the result is not already on
  screen.
- The empty state in the job wizard and job editor sat near the bottom of its
  box. It centres itself within the height it is given, and inside a layout
  that grows to fit, that height was the space left in the parent rather than
  the box — so the centring padding inflated the box it was centring in.

- **A fresh install did nothing at all.** The daemon refuses to start without a
  vault, and a vault needs a passphrase only a person can supply — so
  double-clicking the executable on a new machine printed "run `superbackup
  init`" to a console that had already been detached, and exited. No window, no
  tray icon, no message. The setup flow existed, was designed and was
  screenshot-tested, but nothing in the shipped application ever started it:
  its only caller was the screenshot harness. A first run now opens setup,
  which writes the vault itself — as `superbackup init` does, and for the same
  reason: the process that would answer an IPC request is the process that will
  not start — and the tray starts once there is a vault. Setup refuses to write
  over a vault that already exists.

- A multi-line code block rendered every line side by side rather than one per
  line: the block's scroll area inherited a horizontal layout from its parent.
- The activity table drew its card past the window's right edge at the minimum
  window size — its trailing column was not in the width budget the fit
  calculation adds up. The providers table had the same latent gap.
- `--json` errors lost the daemon's own hint, so a locked vault printed with no
  "run `superbackup unlock`" next to it.

## [0.1.0] - 2026-08-31

**First testing release.** Security updates until at least August 2031; see
[`docs/compliance/cra/SUPPORT_POLICY.md`](docs/compliance/cra/SUPPORT_POLICY.md).

> This is a pre-1.0 build published for testing. It has been exercised against a
> scriptable fake Kopia and, on Windows, against a real Kopia and a real
> repository — but **not** against a real StorJ bucket or a OneDrive folder
> holding millions of files, which is the load case it exists for. Linux and
> macOS compile in CI and are otherwise untested. Do not make it your only copy
> of anything yet.

### Added

**Backing up**

- Jobs that fan out to many destinations at once — a fast local repository, a
  Kopia repository inside OneDrive, and an offsite S3 bucket — where one
  destination failing does not stop the others, and a partial success is never
  reported as a clean success.
- Reusable storage providers: an endpoint, region and credential pair defined
  once and shared by every bucket and job that uses it, with per-bucket
  credential overrides and key prefixes.
- Kopia repositories on a local path, a network share, a detected OneDrive
  folder, or any S3-compatible bucket, plus plain unencrypted folder mirrors
  for when a readable copy is the point.
- OneDrive discovery that reads the real account registration rather than
  guessing at `%USERPROFILE%\OneDrive`, handles several personal and business
  accounts, and refuses to put a repository where Files On-Demand would
  dehydrate it.
- Exclusion presets aimed at developer folders — `node_modules`, framework and
  bundler caches, Rust `target`, Python virtualenvs, .NET, Java, Go, IDE state
  — each carrying the reason it is safe to skip.
- Scheduling by cron, daily, weekly, interval, or debounced file change, with
  DST handled in both directions and catch-up that fires **once** after the
  machine was off rather than once per missed interval.
- Bandwidth ceilings, a lower ceiling inside a daily window, and "pause for N
  hours" from the tray or the command line.
- Dry runs that genuinely write nothing: no directory is created, no file
  copied, no snapshot taken, while still reporting the counts that would have
  been produced.

**Trusting it**

- A vault sealed with XChaCha20-Poly1305 under an Argon2id-derived key, with
  the header authenticated so KDF parameters cannot be weakened and replayed.
- Ed25519 signing for shared configuration, with the signer fingerprint bound
  to the key that actually signs.
- Master passphrase rotation that enumerates the repositories it will affect
  *before* the user commits, and is resumable rather than a cliff.
- Optional OS keychain storage as a split secret: the platform store holds a
  random wrap key and nothing else, so reading the keychain alone yields noise.
- Credential redaction over everything that leaves the process, and secrets
  passed to Kopia through the environment rather than argv.

**Living with it**

- A tray icon whose five states are distinguished by shape rather than colour,
  so they survive greyscale and the macOS template renderer.
- A graphical interface covering onboarding through restore, which never
  flattens a job's fan-out into a single number.
- A CLI where every command accepts `--json`, exit codes distinguish "your
  backup failed" from "I could not reach the daemon", and `superbackup schema`
  emits the whole command surface generated from the parser itself.
- Runs without you logged in, as a Windows service, a systemd unit or a
  launchd daemon — and says honestly which destination kinds still work in
  that configuration.
- Kopia installed automatically on first run from the upstream releases, with
  its SHA-256 verified against the published checksum before anything touches
  disk.

**Documentation**

- A threat model with eight in-scope adversaries, each with its residual risk,
  and an explicit out-of-scope list.
- An EU Cyber Resilience Act package with an honest applicability analysis, a
  CycloneDX 1.5 SBOM, and a consolidated gap list.

### Known limitations

- Projects, remote-config settings and folder size estimates are **stubbed and
  say so on screen**; the CLI likewise refuses commands it cannot honestly
  implement rather than pretending.
- Kopia publishes a signature alongside its checksums but no key this project
  can pin, so the auto-installer proves **integrity, not authenticity**.
- An S3 destination gets no machine manifest, because there is no local path to
  write one to.
- Notifications on Windows need a Start-menu shortcut carrying an
  AppUserModelID to be attributed correctly.

[Unreleased]: https://github.com/andreaswiren/superbackup/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/andreaswiren/superbackup/releases/tag/v0.1.0
