# Privacy and Data Handling

Version 2, for superbackup 0.1.x.

## The short version

superbackup has no servers. It sends nothing to us, because there is no "us"
to send it to. There is no telemetry, no analytics, no crash reporting, and no
account.

It does ask GitHub whether a newer version has been published — weekly by
default, and switchable off. That request carries nothing about your
installation, and it is described in full below rather than buried: an earlier
version of this document claimed there was "no update check that phones home",
and once the check existed that sentence had to go rather than be quietly
reinterpreted.

Your data goes exactly where you configure it to go, and nowhere else.

---

## What leaves your machine

Only these, and only because you configured them:

| Destination | What goes there | Encrypted in transit | Encrypted at rest |
|---|---|---|---|
| A Kopia repository (local disk, external drive, network share, OneDrive folder) | Your file contents and metadata | N/A (local) or SMB | **Yes** — Kopia encrypts client-side |
| An S3 bucket (StorJ, AWS, Backblaze, Wasabi, MinIO, R2) | Your file contents and metadata | **Yes** — HTTPS | **Yes** — Kopia encrypts client-side |
| A folder in your Google Drive, by signing in with Google | Your file contents and metadata | **Yes** — HTTPS | **Yes** — Kopia encrypts client-side |
| A folder mirror | Your files, **as plain readable copies** | N/A (local) | **No — by design** |
| A shared config Git repository | Only the sealed vault file | **Yes** — HTTPS | **Yes** — the vault is encrypted |

Network connections superbackup makes at all:

1. **To your configured S3 endpoint**, by Kopia, when a job runs.
2. **To your configured Git host**, when you pull or push shared config.
3. **To GitHub's releases API for the Kopia project**, to fetch and verify the
   `kopia` binary — on first run, and when checking whether a newer Kopia
   exists.
4. **To GitHub's releases API for superbackup itself**, to see whether a newer
   version has been published. Once a week by default, and whenever you press
   "Check for updates".
5. **To Google**, only if you add a Google Drive destination by signing in —
   see [What a Google sign-in discloses](#what-a-google-sign-in-discloses).
   A Google Drive destination that uses the Drive app's folder makes no
   connection at all from superbackup; the Drive app does its own.

That is the complete list. There is no sixth.

### What an update check discloses

Connections 3 and 4 are unauthenticated `GET` requests for a public list of
releases. They send **no information about your installation**: no machine
identifier, no configuration, no job or folder names, no version history, no
telemetry. There is no account and nothing is correlated across checks.

What they unavoidably reveal to GitHub is what any HTTP request reveals: your
IP address, roughly when superbackup was running, and — from the `User-Agent`
— that it was superbackup and which version. Over time that is enough for
GitHub to infer that a machine at your address runs this software.

If that matters to you, both are switchable:

- Turn off **Settings → Check for updates** to stop connection 4 entirely.
- Set the Kopia update policy to **Never check**, and install Kopia through
  your platform's package manager, to stop connection 3.

Neither affects backups. superbackup never installs an update by itself: it
tells you one exists and you decide. Replacing the binary that is holding your
repository keys, possibly mid-backup, is not a decision this application makes
on your behalf.

### What a Google sign-in discloses

Nothing is sent to Google until you press **Sign in with Google**, and nothing
ever is if you do not add a Google Drive destination that way. The sign-in
uses an OAuth client **you** create in your own Google Cloud project; there is
no client, project or server belonging to superbackup in between, and nobody
but you and Google is party to it.

Three Google hosts are contacted, and no others:

| Host | When | What is sent |
|---|---|---|
| `accounts.google.com` | Your **browser** opens it when you sign in | Your client ID, the one permission being asked for (`drive.file`), a one-time challenge, and the local address to answer to (`http://127.0.0.1:<port>`). Your Google password goes from your browser to Google and never passes through superbackup. |
| `oauth2.googleapis.com` | Once at sign-in, then whenever a short-lived access token is needed | Your client ID and client secret, with either the one-time code from the sign-in or the stored refresh token |
| `www.googleapis.com` (Drive API) | At sign-in, when a destination is tested, and by Kopia during every backup, restore and check | An access token, and: a request for the signed-in account's e-mail address, display name and storage quota; the names `Superbackup` and your machine's folder name, to find or create the folder; and the encrypted repository files themselves |

What Google can therefore know: that a client you own reads and writes files
in one folder of your Drive, how much, and when — plus the folder's name,
which contains this machine's name. What it cannot know is what you back up:
every file Kopia uploads is encrypted on this machine first.

superbackup asks for the `drive.file` permission and no other. With it, a
program can reach only the files and folders it created itself. The rest of
your Drive is not visible to superbackup, to Kopia, or to anyone who obtained
the stored sign-in.

The client secret and the refresh token are stored in the vault. While Kopia
is running against a Drive destination they are also in a file in
superbackup's data directory that only your user account can read; the file
is deleted when Kopia exits, and any left behind by a crash is deleted at the
next start. They are never placed on a command line, in the configuration
file, or in a log.

You can end the arrangement from Google's side at any time, at
<https://myaccount.google.com/linkedapps>.

---

## The folder mirror is not encrypted

`LocalMirror` destinations are plain file copies. That is what they are for: a
readable copy you can open without any special tooling, on a drive you can hand
to someone.

Anyone with access to that folder has your files. superbackup says so in the
interface at the point where you choose the destination type, and repeats it
when the destination is a removable or network drive. It is called out here
because it is the one place where the obvious assumption ("a backup tool
encrypts things") is wrong.

---

## What is readable at your destination

Kopia encrypts your file contents and names. Some things are still visible to
anyone who can read the destination:

- **The `_superbackup/` manifest folder.** Machine label, hostname, OS and
  version, architecture, an application-scoped UUID, and first/last-seen
  timestamps — for every machine writing there. This is intentional: it is what
  lets a person open a shared drive and work out which folder belongs to which
  PC. If several people share a destination, they can see each other's machine
  names.
- **Volume and timing.** Object sizes and write times reveal roughly how much
  you change and when you work, even though the contents are unreadable.

If either matters to you, use a destination only you can read.

### Vault and SSH key backups

Two job types back up superbackup's own vault and your SSH keys. Both are
encrypted **before** they reach the destination, and independently of it — so
they are ciphertext even in a folder mirror, which is otherwise a plain copy:

- The vault (`config.sbvault`) is already sealed under your master passphrase
  and is carried as it sits.
- Your keys are sealed together into `superbackup-keys.sbkeys` under the same
  passphrase. **The private keys are never written anywhere in the clear**, and
  there is no setting that changes this.

Each also carries a `RESTORE.txt` in plain text, on purpose. It says where the
file belongs and how to put it back; it discloses nothing, because the
procedure it describes still needs your passphrase. Instructions you need a
working superbackup to read are instructions you cannot use.

The keys are gathered into a folder under superbackup's own data directory,
sealed there, and that folder is deleted when the run ends — including runs
that are cancelled or fail.

---

## What stays on your machine

| File | Contents | Protection |
|---|---|---|
| `config.json` | Job definitions, folder paths, schedules, bucket names, endpoints; for a Google sign-in, the client ID, the account's e-mail address and the Drive folder's ID — **no secrets** | Filesystem permissions (`0700` on Unix) |
| `config.sbvault` | Every repository passphrase, S3 key pair, and token, including a Google client secret and refresh token | Encrypted with your master passphrase |
| `google-adc/` | A Google sign-in in the form Kopia reads, **only while a Kopia process is using it** | Readable by your user account only (`0600` on Unix, the profile's ACL on Windows); deleted when Kopia exits and swept at start-up |
| `state.json` | Run history, timings, byte counts | Filesystem permissions |
| `events.ndjson` | Activity log | Filesystem permissions; rotated per `log_retention_days` |
| Kopia cache | Content indexes for speed | Filesystem permissions |

Logs record file **counts and sizes**, and paths only when a specific file
fails. Everything written to a log passes through credential redaction first.

## Containers and WSL

superbackup can list the Docker containers and WSL distributions on this
machine, show the end of a container's log, and start, stop and restart a
container. All of that is local and none of it leaves the machine.

It can also **back them up**, when you make a job that says so: chosen
containers with their named volumes and, if you ask, their images; or one WSL
distribution, whole. What such a backup holds, where it goes and what it does
to what is running is under [What a container or WSL backup
holds](#what-a-container-or-wsl-backup-holds) below. Without such a job,
nothing from a container or a distribution is at any destination.

Such a backup can be put back: onto an engine, as a new WSL distribution, or
into a folder as plain files. That is under [What a restore of containers or
a distribution does](#what-a-restore-of-containers-or-a-distribution-does).

### What is looked at, and when

| What | When | How |
|---|---|---|
| `DOCKER_HOST`, `DOCKER_CONTEXT`, `DOCKER_CONFIG`, and Docker's configuration folder (`config.json` and the contexts beside it) | When something asks about containers, and by `doctor` | Read, the way the `docker` command reads them, to find where engines are. Never written |
| A Docker engine's named pipe or socket | The same; and held open for as long as a window showing containers is, so that the list stays current | Local IPC with the engine. An engine on another machine is refused: only a named pipe, a Unix socket, or `tcp://` on the loopback interface is spoken to, and a context that needs TLS keys is refused rather than used |
| `wsl.exe --list --verbose` and `wsl.exe --version` | When WSL is listed, by `doctor`, and when a WSL backup is planned or run | Run as child processes, with no window. The function that runs them refuses any command that is not one of these before a process is started |
| `wsl.exe --export DISTRO FILE` | Only by a run of a WSL job | **Stops the distribution and everything running in it**, and writes its whole filesystem to a file in the staging folder. It has its own entry point, which runs an export and nothing else |
| `wsl.exe --distribution DISTRO --exec true` | After an export, when the distribution was running before it and the job says to start it again; and when a run that died during an export is cleaned up after | Boots the distribution. It runs `true` in it and nothing else: what was running inside before is not brought back |
| A container's stop, pause, start and unpause; a volume's contents; an image | Only by a run of a containers job, for what the job selects | See below |
| A repository's snapshot of containers or of a distribution | When a restore of one is planned (its index, `manifest.json`, only) and when one is run (the parts that restore needs) | Fetched with Kopia into a private folder under the staging folder, which is removed when the plan or the restore ends. See [What a restore does](#what-a-restore-of-containers-or-a-distribution-does) |
| Creating volumes, networks and containers on an engine, loading an image, writing a volume's files; and, only when the restore was asked to replace, stopping and removing a container and deleting a volume | Only by a restore, for what its plan listed | See below |
| `wsl.exe --import NAME FOLDER FILE` | Only by a restore of a WSL backup | Registers a new distribution and writes its disk in the folder. Its own entry point, which runs an import and nothing else |
| `wsl.exe --unregister NAME` | Only by a restore that was asked, by name, to replace that distribution | **Deletes the distribution's disk and everything on it.** Its own entry point; refused for a distribution that belongs to a container engine |
| `wsl.exe --manage NAME --set-default-user USER` | After an import, to make the distribution open as the user it opened as when it was backed up | Its own entry point. Starts the distribution briefly, as that command does |
| The registry under `HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss`, and the size of each distribution's disk file | When WSL is listed | Read. Nothing is written, and no distribution is started by being looked at |
| `PATH`, for a `docker` command | With the above | Looked up. Not run |

A running superbackup that nobody is looking at containers through does not
talk to an engine at all: it holds no connection and no timer for them. The
connection opens when a window asks to be told about changes and closes when
the last such window does.

### What is taken out of an engine, and what is not

An engine will tell whoever asks everything about a container, including the
passwords in its environment. superbackup takes less than it is offered, and
the list is short enough to state in full:

- **Passed on to the window and the command line:** a container's name, id,
  image, state, ports, networks, Compose project and service; what it mounts
  (a volume by name, a folder of yours by its path); the *names* of its
  environment variables, each with a flag for "this name looks like a
  secret"; the *keys* of its labels; and the start of its command line, after
  the same credential redaction every log line gets and with the word after
  a flag such as `--requirepass` masked.
- **Never passed on, logged or stored:** the value of any environment
  variable; the value of any label; where on its own disk an engine keeps a
  volume. They are read into memory with the rest of the engine's answer and
  dropped there. There is no request that returns them and no setting that
  would add one.
- **A container's log** is read only when you ask for that container's log.
  You get a bounded tail — at most 2000 lines and half a megabyte — after
  the credential redaction pass. superbackup writes none of it to a file:
  not to its own log, not to the activity log.

### What a container or WSL backup holds

A containers job copies, for each container it selects:

- **The container as the engine describes it** (`docker inspect`), whole.
  That includes **the value of every environment variable and every label**,
  which is where a container's passwords usually are. This is the one place
  superbackup keeps them, and it is deliberate: a container cannot be made
  again without them.
- **Its named volumes**, each as one archive, unless the job says "without
  volumes". Folders of yours that a container mounts are *not* copied: they
  are named in the backup, and backing them up is a folder job's work.
- **Its image**, if the job says to keep images whole; otherwise the image's
  name and digest. An image no registry has is kept whole either way.
- **Its Compose files**, where the project says they are and they can be
  read, with the environment files the project records having been started
  with.

A WSL job copies **one distribution's entire filesystem**: everything
installed in it and every user's files, including whatever keys and
credentials are kept there.

Where it goes, and what protects it:

| Where | What is there | Protected by |
|---|---|---|
| The staging folder — `staging/` in the data directory, or the folder set under Settings › Containers & WSL | Everything above, **unencrypted**, from the moment it is copied until the run ends | Filesystem permissions. Deleted at the end of every run, whether it succeeded or not, unless "delete staged files after each run" is switched off. A run that is killed outright leaves it behind; the next run of the same job clears it before it starts |
| The destination | The same, inside a Kopia repository | The repository's encryption. **A destination that is a plain folder copy is refused for these jobs**, when the job is saved and again when it runs, because nothing written to one is encrypted |
| `containers/journal.jsonl` in the data directory | While a run is in progress: the name and id of each container it has stopped or paused and of each distribution it is exporting, the engine's address, the job's name. Emptied as each is started again | Filesystem permissions. No environment value or label is ever written to it |
| `events.ndjson` and `state.json` | That a backup stopped and started a container or a distribution, by name; byte counts; warnings | Filesystem permissions |

Environment values and label values go to the staging folder and from there
into the encrypted repository, and nowhere else: not to a log, not to the
activity log, not into a reply to the window or the command line, not onto
Kopia's command line. A snapshot's description and tags carry counts and
names — "2 containers (shop), 1 volume", a distribution's name — and no
values. Tests hold each of these.

**What a backup does to what is running.** A containers job stops or pauses
the containers that write to a volume while that volume is copied, and starts
them again before anything is uploaded. A WSL export stops the distribution.
`superbackup containers plan JOB` and `superbackup wsl plan JOB` say what a
run would stop, and for roughly how long, without touching anything. Before
each stop superbackup writes down what it is about to stop; if it or the
computer dies mid-run, the next start reads that and starts them again.

**What a backup leaves on the engine.** To read a volume, superbackup creates
a container that is never started, with the volume mounted read-only, and
removes it when the copy is done. It is labelled `com.superbackup.role=helper`
and removed only after the engine confirms that label. The image that
container is made from is an empty one superbackup builds on the engine
itself, with no registry involved, named `superbackup/helper:1`. That image
stays: superbackup removes no image. A backup contacts no registry and never
asks the engine to pull anything; the only thing it talks to is the engine's
own pipe or socket.

### What a restore of containers or a distribution does

Nothing here happens unless you run a restore: from the command line in this
version (`superbackup containers restore`, `superbackup wsl restore`); the
window does not offer it yet.

**It asks first, and changes nothing by asking.** `containers restore-plan`
and `wsl restore-plan` fetch one small file from the repository — the
backup's index, which holds names, sizes and the *names* of environment
variables, not their values — read the engine or `wsl --list`, and say what a
restore would create, what is already there, and what it would remove if you
asked it to. A restore makes the same plan again before it does anything.

A plan that would create containers also fetches each container's recorded
description, to say what that container would be allowed that an ordinary
one is not: privileged mode, added capabilities, devices, the computer's own
network, folders of the computer and the engine's own socket. **A
description holds the container's environment values**, so for as long as it
takes to read them those are in a private folder on this computer,
unencrypted (the first row below). Nothing of a value is put in the plan:
what a plan repeats from a description is a path, or the name of a
capability, a device, a container, a volume or a network.

**By default it only adds.** A container or volume whose name is taken is
restored under that name with `-restored` added; what is there is not
stopped, removed or written into. Containers are created stopped unless you
ask for them to be started. A distribution is imported under a new name.

**It removes only what you named.** Replacing a container, a volume or a
distribution needs the option that says so on the command line, and the
request that reaches the background service must repeat the name of each
thing the plan said would go; the service makes the plan once more and
refuses if anything else would be removed. A replaced volume is deleted,
with what it held; **it is copied to a file on this computer first** (below)
unless you say not to with `--no-safety-copy`, and if that copy cannot be
made nothing is removed. A replaced
distribution is exported to a file first (below) unless you say not to. A
distribution that belongs to Docker Desktop or another engine is never
replaced.

Where a restore puts things, and what protects them:

| Where | What is there | Protected by |
|---|---|---|
| `staging/restore-<id>/` in the staging folder | The parts of the backup the restore needs — container descriptions with their environment values, volume archives, images, or a distribution's whole export — **unencrypted**, from the moment they are fetched until the restore ends. For a plan (`staging/restore-index-<id>/`): the backup's index and, when containers would be created, their descriptions, for as long as it takes to read them | A folder private to your account, removed when the restore ends however it ends, or before a plan is returned. A restore or a plan that is killed outright leaves it, and the next time superbackup starts it removes every such folder before it does anything else, and says in the activity log that it did. Until then the files are there |
| The engine | New volumes, networks and containers, each labelled `com.superbackup.restore=<id>`; loaded images. A recreated container has the environment it had, values and all — that is what restoring it means | The engine |
| `wsl/<name>/` in the data directory, or the folder you name | The imported distribution's disk | Filesystem permissions |
| `wsl-replaced/<name>-before-restore-<time>.tar` in the data directory | When a distribution was replaced: **its whole filesystem as it was, unencrypted** | Filesystem permissions. **superbackup never deletes this file.** Delete it yourself once you are sure of the restore |
| `volumes-replaced/<volume>-before-restore-<time>.tar` in the data directory | When a volume was replaced, unless you said `--no-safety-copy`: **everything the volume held as it was, unencrypted** — a database's files, for a database's volume. It is the engine's own archive of the volume; superbackup writes it and does not open it | A folder private to your account. **superbackup never deletes this file**, also not when the restore fails afterwards, and does not remind you of it. The plan names the file before the restore, and the result names it after. Delete it yourself once you are sure of the restore |
| The folder you name, for "extract to a folder" | The backup's own files: every container description with its environment values, every volume's files, the images | Whatever protects that folder. The command says so when it writes it |
| `containers/journal.jsonl` in the data directory | While a restore runs: the name of each thing it is about to make or has stopped, the engine's address, the folder of a distribution being imported. Cleared when the restore ends; kept if it is killed, so that the next start can say what was left | Filesystem permissions. No environment value or label value is written to it |
| `events.ndjson` | That a restore ran, what it made, removed and started, by name and id | Filesystem permissions |

Environment values and label values go from the repository to the staging
folder and from there to the engine, and nowhere else: not into a plan, not
into the activity log, not into superbackup's own log, not into a reply to
the command line or the window, not into the journal. When an engine's
refusal to create a container quotes one back, it is struck out before the
message is repeated. Tests hold each of these with a marker planted in a
container's environment.

**Archives from a backup are read as data.** A volume's archive is unpacked
by the engine, inside the volume; before it is sent, superbackup reads every
name in it and sends none of it if any name is absolute, climbs out with
`..`, or would land beneath a link the archive itself makes. "Extract to a
folder" is the only case in which superbackup unpacks an archive onto this
computer, and it writes ordinary files and folders only — never a link, a
device or a file outside the folder you named, which must be new or empty. A
WSL export is handed to `wsl --import` unopened.

**A restore contacts a registry only if you allow it.** An image the backup
kept by name only is downloaded by the engine, with the engine's own
sign-in, when the restore is run with `--pull`; otherwise the restore stops
before touching anything and says which image is missing.

**After a restore that did not finish.** A restore beside what is there
removes what it made, after the engine confirms each thing carries that
restore's label. One that had already removed something keeps what it
restored and says what is there and what is gone. If superbackup was killed
mid-restore, the next start says what the journal shows it made; `doctor
--fix` removes those things that still carry the label, and nothing else.
superbackup never unregisters a WSL distribution to tidy up.

### What is written down

Starting, stopping or restarting a container *through superbackup* adds one
line to the activity log (`events.ndjson`) with the container's name and the
first twelve characters of its id, and one line to superbackup's own log with
the engine's address, the short id and what was asked. Listing and inspecting
write nothing. A container or distribution stopped *by a backup* is recorded
under a different kind (`containers.stopped_for_backup`,
`wsl.stopped_for_backup`), naming the job, so the two can be told apart
afterwards.

### As a service

A Windows service running under the system account has no Docker contexts of
its own and is shown no WSL distributions, whatever the person at the keyboard
has. superbackup says so — `doctor` and the lists report "cannot be seen from
this account", not "there are none" — and does not go looking in another
user's profile to get round it.

## The machine identifier

superbackup generates a random UUID on first run to name your machine's folder
at each destination. It is **not** derived from any hardware serial, MAC
address, or disk ID — deliberately, so that it cannot be correlated with
anything outside this application. It identifies a superbackup installation and
nothing else. Delete the config directory and it is gone.

---

## Your master passphrase

- It is never stored anywhere in any form you could recover it from.
- It is never transmitted.
- It exists in memory only while the vault is unlocked, and is erased on lock
  and on exit. That erasure is best-effort: an operating system that pages
  memory to disk, hibernates, or writes a crash dump can still persist it. We
  state this rather than claim memory hygiene we cannot guarantee.
- **There is no recovery.** If you lose it, your backups are unrecoverable.
  This is a property of the design, not an oversight.

If you enable the optional OS keychain integration, a derived key is stored in
Windows Credential Manager, macOS Keychain, or the Linux Secret Service so that
scheduled backups can run when you are not logged in. This is on by default,
because a backup that only happens on days you signed in is not a backup. What
it grants is the ability to *run* backups: changing a job, adding a
destination, or reading out a credential asks for your master passphrase every
time, however long the machine has been unlocked. You can switch it off in
Settings, and the interface explains the trade-off in both directions.

---

## Regulatory notes

superbackup is a local tool, not a service. There is no controller, no
processor, and no transfer to us, because we receive nothing.

If you back up personal data belonging to other people, **you** are the
controller for it, and your destination provider (StorJ, AWS, Microsoft) is
your processor. Your obligations under the GDPR or equivalent law are between
you and them. superbackup helps in two concrete ways: contents are encrypted
client-side before reaching any provider, and you choose the storage region —
`eu-1` for StorJ, for example — so data residency is under your control.

Right-to-erasure requests reach a Kopia repository through snapshot deletion
and maintenance. Note that retention policy may keep older snapshots containing
the data until they expire; set retention accordingly if this matters to you.

---

## Verifying these claims

You do not have to take our word for it.

```bash
# Every outbound connection the binary makes
superbackup doctor --json

# Watch it live: on Windows use Resource Monitor or Process Monitor,
# on Linux `ss -tp` or strace, on macOS Little Snitch or `lsof -i`.
```

The source is public. Searching it for HTTP clients will find `reqwest` used
for exactly the connections listed above and nothing else: `remote.rs` and
`git/forge.rs` (shared config and your Git host), `s3.rs` (listing buckets on
your S3 endpoint), `kopia/install.rs` (fetching and verifying the Kopia
binary), `update.rs` (the release check), and `google/` (the Google sign-in
and the Drive folder). There is no analytics dependency in `Cargo.toml`, and
`cargo deny` would flag one arriving transitively.

---

Last reviewed: 2026-08-31. Questions: open an issue.
