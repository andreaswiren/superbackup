# superbackup — Threat Model

Version 2, for superbackup 0.1.x.

This document states what superbackup defends against, what it does not, and
why. It is written to be falsifiable: every claim below should be checkable
against the code, and a claim that stops being true is a bug report.

Backup software occupies an unusually sharp position. It reads everything the
user owns, holds the keys that make it recoverable, and writes it somewhere the
user does not fully control. A vague security posture is not acceptable here,
so the awkward parts are stated plainly rather than omitted.

---

## 1. What we are protecting

| Asset | Why it matters | Where it lives |
|---|---|---|
| **Master passphrase** | Unlocks everything below. Not recoverable. | The user's head; transiently in process memory |
| **Master key** | Argon2id output; encrypts the vault | Process memory only, while unlocked |
| **Repository passphrases** | Decrypt Kopia repositories — i.e. the backups themselves | Vault |
| **S3 access/secret keys** | Read, write and *delete* the offsite copy | Vault |
| **GitHub token** | Read/write the shared config repository | Vault |
| **Backup contents** | The user's source code and documents | Kopia repositories, at rest at the destination |
| **Configuration** | Job definitions, paths, schedules | `config.json`, plaintext, local |
| **Machine identity** | Which folder belongs to which PC | Destination manifests, plaintext by design |

The configuration and the machine manifests are deliberately *not* secret.
They contain folder paths, hostnames, and an application-scoped UUID. Making
them readable is the feature that lets a human open a shared drive and work out
whose backup is whose. A user who considers their folder paths sensitive should
treat the destination as sensitive.

---

## 2. Adversaries in scope

### A1 — Someone who obtains the sealed vault file

The realistic case, and the one the design is built around. `config.sbvault`
is intended to be committable to a Git repository, which means assuming it will
end up somewhere more public than intended.

**Defence.** The vault is sealed with XChaCha20-Poly1305 under a key derived
from the master passphrase by Argon2id with memory-hard parameters recorded in
the header. The header is authenticated as associated data, so an attacker
cannot weaken the KDF parameters and re-present the file — tampering makes it
fail to open rather than open cheaply.

**Residual risk.** The whole scheme reduces to the passphrase. A weak
passphrase is offline-crackable and Argon2id only raises the price. This is why
the UI meters strength, refuses to treat a common passphrase as acceptable, and
states plainly at creation time that there is no recovery path.

**What we do not claim.** We do not claim resistance to a well-funded attacker
holding the vault *and* a passphrase drawn from a small space.

### A2 — Another local user on a shared machine

**Defence.** Config and data directories are `0700` on Unix. The vault is
useless without the passphrase regardless of file permissions. The IPC endpoint
is restricted to the owning user — a named pipe with a restrictive DACL and
remote clients rejected on Windows, a `0600` socket in a `0700` directory with
peer-UID verification on Unix. Secrets are never passed to child processes in
`argv`, because `argv` is readable by other users through `/proc` on Linux and
through WMI on Windows; they go through the environment and stdin instead.

**The argv rule extends to `ssh-keygen` and `ssh-add`.** Both take a passphrase
only from a terminal or from an askpass helper, never from an argument. Key
generation therefore supplies one through `SSH_ASKPASS` plus the child's
environment; and where a terminal is genuinely required — adding a
passphrase-protected key to the agent — superbackup opens a real terminal
window and lets `ssh-add` ask there, so the passphrase travels from the
keyboard to `ssh-add` and enters neither a command line nor this process.
`platform::terminal` takes only `OsStr` arguments, has no stdin or environment
parameter by design, and refuses an argument that looks like a passphrase, so
it cannot be turned into a way to pass one.

Superbackup will not run `ssh-add` on a protected key non-interactively, and
that refusal is not a limitation to be worked around later.

**The one secret that is written to disk in the clear: a Google sign-in, while
Kopia is using it.** Kopia's Google Drive backend cannot be handed a sign-in
through its environment or stdin; it finds one through Google's Application
Default Credentials, which is a *file* named by
`GOOGLE_APPLICATION_CREDENTIALS`. For a Drive destination superbackup
therefore writes the client ID, client secret and refresh token to a file in
its data directory — created `0600` on Unix, never created wide and narrowed
afterwards; under the user-scoped ACL the directory inherits on Windows —
keeps it for the life of the Kopia driver, and deletes it when the driver is
dropped. A daemon that is killed runs no destructors, so the directory is
swept at every start, before any driver exists. Only the file's *path* is in
the child's environment. `--embed-credentials`, which would have Kopia store
the credentials permanently in its own config file, is never used. What the
file exposes if read is bounded by the `drive.file` scope: the files this
client created in that Drive, and nothing else in the account.

**Residual risk.** A local administrator or root can read another process's
memory. Nothing in userspace prevents this and we do not pretend otherwise.

### A3 — Someone who obtains the destination

A stolen external drive, a compromised OneDrive account, leaked StorJ
credentials, or an S3 bucket accidentally made public.

**Defence.** Repository destinations are Kopia repositories: content is
encrypted client-side before it leaves the machine. The destination holds
ciphertext. Kopia's encryption is the guarantee here, not ours — see
[§7](#7-what-we-inherit-from-kopia).

**Explicit exception.** `DestinationKind::LocalMirror` is a **plain, unencrypted
file copy**. That is its entire purpose — a readable copy you can open without
any tooling. Anyone with the mirror has the files. The UI must never let a user
believe a mirror is encrypted, and the copy in `design/COPY.md` says so at the
point of choice.

**Also unencrypted at the destination:** the `_superbackup/` manifest directory
(machine labels, hostnames, OS versions, timestamps) and, inherently, object
sizes and write timing. An observer of the bucket learns roughly how much
changes and when, even though they cannot read what changed.

**Vault and key backups are encrypted before the destination sees them, and
independently of the destination.** These two job types (`JobContent::Vault`,
`JobContent::Keys`) exist to protect the vault and the machine's SSH keys, and
a `LocalMirror` destination would otherwise write both in the clear.

So the staging step in `engine::protected` seals *before* handing anything to
any destination:

| Job | What lands | Sealed by |
|---|---|---|
| Vault | `config.sbvault` | already the output of `Vault::seal` — copied, not re-encrypted |
| Keys | `superbackup-keys.sbkeys` | `KeyBundle::seal`, under the master passphrase |

A private key is therefore never written to a destination as it sits on disk,
whatever the destination is, and there is no setting that changes that. A
plaintext option would exist to be chosen by the person least able to judge the
consequence. Both jobs also write a plain-text `RESTORE.txt`, which is
deliberate and discloses nothing: it describes a procedure that still requires
the passphrase.

The staging folder lives under the data directory — not the system temp folder,
which is swept by tools that do not ask and is the sort of place a sync client
may be pointed at — is created with owner-only permissions, and is removed by
`Drop` on every exit path a run has, including cancellation and a panicking
driver.

### A4 — A malicious or compromised shared config repository

Config can be pulled from GitHub. A repository the user does not solely control
is an input channel from a potential attacker.

**Defence.** A pulled vault is treated as an untrusted encrypted blob. It is
never written over the local vault until it has decrypted successfully under a
passphrase the user supplied in this session. When `trusted_signers` is
populated, the vault's detached Ed25519 signature must verify against a pinned
key or the pull is rejected. The local vault is backed up before replacement.
Pulls never happen silently in a way that changes what gets backed up without
the user seeing a diff first. Push is always explicit.

**Residual risk.** A user who pins no signers and shares a passphrase with a
colleague has extended trust to that colleague — correctly, since they can
already read everything. Config-level mischief (redirecting a job to an
attacker's bucket) is possible for anyone who can both write the repository and
knows the passphrase. Pinned signers are the mitigation, and the UI should
encourage them for any repository with more than one writer.

### A5 — A hostile filesystem being backed up

Source trees contain symlinks, junctions, reparse points, cycles, and
adversarially long paths — especially in `node_modules`.

**Defence.** Symlinks are not followed out of the source tree unless the user
opts in per source. The mirror engine refuses to write above its own root,
rejects a destination nested inside its own source, and is long-path safe on
Windows. Destination paths are validated against the job's own sources at save
time, because a destination inside a source is an unbounded-growth footgun that
should never reach the scheduler.

### A6 — Hostile output from a subprocess

Kopia's stderr, a Git transport error, and an S3 SDK message are all
third-party text that we display, log, and put in notifications. Such text has
historically echoed credentials back.

**Defence.** `redact::scrub` runs over everything before it can reach a log, an
event, an IPC response, or a notification. It masks URL userinfo and
credential-shaped assignments. It is deliberately over-eager: a redacted
diagnostic is a nuisance, a leaked repository key is unrecoverable. It is a
safety net behind the primary control (secrets never enter `argv`), not a
substitute for it.

### A7 — A malicious local process talking to the IPC endpoint

**Defence.** The endpoint is restricted to the owning user, rejects remote
clients, caps line length so a client cannot exhaust memory, caps concurrent
connections, and rate-limits per connection. **The daemon returns no plaintext
secret over IPC except through one explicit, bounded command** — there is no
`GetSecret`, and no way to ask for a secret by handle. Reading a credential out
of superbackup is not a thing the protocol offers.

#### The one exception: `vault.export_keys`

Repository encryption keys — and only those — can be exported as a single
plain-text document, so a user can print them or put them in a password
manager. This is a deliberate weakening of the rule above and is recorded here
because a security document that quietly stops being true is worse than none.

**Why the rule is not absolute.** A repository encryption key that is lost is a
backup that no longer exists; that irrecoverability is the property the
encryption is *for*. A product that seals a user's only copy of their data
behind a key it will not let them write down has not protected them, and the
behaviour it actually produces is worse for this very threat: users photograph
the "write it down" dialog, or keep the master passphrase in a text file.

**What the exception does not cover.** Object-store access keys, session
tokens, the master passphrase, and any other vault entry. There is still no
request that names a secret and returns it.

**The bounds, all enforced in code:**

| Bound | Where |
|---|---|
| Vault must be unlocked | `DaemonHandler::require_unlocked` |
| Master passphrase re-presented and verified against the sealed vault — reaching the socket is not enough, which matters because the daemon may run as SYSTEM while the caller does not | `export_encryption_keys`, via `Vault::unlock` on `sealed_bytes` |
| Key-derivation gate: at most `MAX_CONCURRENT_KDF` process-wide, one per connection, delayed failure | the `kdf` command flag |
| Rate limited to one export per 60 s per daemon | `Runtime::export_cooldown_remaining` |
| Logged as an event and a `warn` span: that it happened and how many repositories it covered, never any part of the document | `export_encryption_keys` |
| The daemon writes no file. It returns the document; the *caller* saves it where the user chose | no path parameter exists |
| The reply is excluded from `Reply::sanitise`, deliberately and with a comment, because redaction would silently destroy the keys | `crates/core/src/ipc/protocol.rs` |

**Residual risk.** A local process that already holds the master passphrase can
obtain every repository key through this command. That process could equally
unlock the vault and read the backups directly, so the command does not widen
what such an attacker can reach; it changes only how fast. The rate limit and
the event-log entry exist so that use of it is slow and visible rather than
silent. The absence of a path parameter is what keeps it from being an
arbitrary-file-write primitive in an elevated daemon, which would have been a
materially worse hole than the disclosure.

The GUI writes the file through `paths::write_atomic`, which creates it with
owner-only permissions before any byte is written. On Windows the file inherits
the ACL of the directory the user chose; superbackup does not tighten it
further, and the interface says in plain words that the file is equivalent to
the backups themselves.

**Residual risk.** A process running as the same user can already read the
user's files directly; the endpoint does not meaningfully widen that. It does
grant the ability to *trigger* operations, which is why destructive requests
(delete a snapshot, change a passphrase) require the vault to be unlocked.

On Windows, peer identity is pid-only — `interprocess` exposes no caller token
or SID, and pid-based lookup races with pid reuse. **The DACL is therefore the
only access control on Windows**, which is why `bind` fails outright rather
than falling back to a default-permissioned pipe if the descriptor cannot be
constructed.

One residual copy of a passphrase exists by construction: `Request` is an
internally-tagged enum, so `serde` buffers the frame before dispatching on the
command name, and `vault.unlock`'s passphrase transiently exists in that
buffer. It never lands in a `String` field, never appears in `Debug`, never
reaches a log, and is never returned; the socket read buffer is zeroed after
every frame. Removing the copy entirely would require adjacent tagging
(`{"cmd":…,"params":{…}}`), at the cost of a wire format a human can type by
hand — which for a protocol whose debuggability is a stated design goal was
judged the worse trade.

#### Containers: what a client of the endpoint can now do

Since 0.12.0 the daemon talks to the Docker engine, and three requests change
something outside superbackup: `containers.start`, `containers.stop` and
`containers.restart`. A process that can reach the endpoint can stop the
user's containers through them.

That grants nothing the same process did not have. The endpoint admits the
daemon's own user (and, on Windows, SYSTEM and Administrators); the engine's
pipe or socket admits that same user, and is root-equivalent on the engine's
host. Anything that can ask superbackup to stop a container can ask the engine
directly, and for a great deal more.

What the daemon does not do is make the engine's whole surface reachable
through itself, which matters in the one case where the daemon holds more
than its caller — a daemon running elevated or as a service:

| Bound | Where |
|---|---|
| The three requests are flagged `mutating` and `operational`: the tier of `job.run`, not of a read. They work with the vault locked, as running a job does, because stopping a container needs no secret; the full list of `operational` commands is pinned in a test so that adding to it is a visible change | `crates/core/src/ipc/protocol.rs`, `crates/core/tests/ipc_protocol.rs` |
| **One container, named by id.** 12 to 64 hex digits and nothing else: not a name, not a pattern, not a list, not "all". The engine's answer is checked to be a container whose id begins with what was asked — an engine resolves names too, and twelve hex digits can be somebody's container name — and the full id is what is acted on | `daemon::containers::{container_id, same_container}` |
| **An engine is one the daemon found**, by reading this machine's Docker configuration. What a client sends as `engine` is matched against that list and is never dialled as an address, so the endpoint cannot be used to make an elevated daemon connect to a socket of the caller's choosing | `daemon::containers::pick` |
| Nothing removes, creates, executes in, pulls or prunes. Those requests do not exist | the protocol table |
| Each start, stop or restart that changed something is an activity-log line | `DaemonHandler::container_action` |
| The grace period before a kill is capped at 60 s, and the whole request at 100 s | `MAX_STOP_TIMEOUT`, `LIFECYCLE_WAIT` |

`containers.terminal` and `wsl.terminal` run nothing. They return an argument
list for whoever owns a terminal to run directly, with no shell in between;
the builder accepts a container only by hex id and a distribution only by a
name that cannot be read as an option, and puts nothing a client sent
anywhere but in a single argument.

#### Container and WSL backups: what a job can now do

A job can now be "these containers" or "this WSL distribution". Running one
stops things: a containers job stops or pauses the containers that write to a
volume while it is copied, and a WSL job's export stops the distribution and
everything in it. Two requests are involved, and they sit in different tiers:

- **Making or changing such a job** is `job.create` / `job.update`, which
  need a person — a vault opened with the passphrase, not one opened
  automatically at login. Nothing a process can do unattended turns a files
  job into one that stops a database every night.
- **Running one** is `job.run`, `operational` like every other run. A process
  that can reach the endpoint can run a containers job that already exists,
  and so stop what that job stops for as long as the copy takes. As with
  `containers.stop`, that is nothing the same process could not do to the
  engine directly.

`containers.backup_plan` and `wsl.backup_plan` read and change nothing. A
`job.run` with `dry_run` is refused for these jobs rather than rehearsed,
because the rehearsal would be the stop.

| Bound | Where |
|---|---|
| **A job's engine is matched, never dialled.** A job stores an engine's address; a run looks among the engines the daemon itself finds and uses the one at that address. An address nothing was found at is "not here", and the run is skipped or fails. A job cannot make an elevated daemon open a pipe or port of the job's choosing | `daemon::containers::Containers::engine_for` |
| **Only what the job selects is interrupted.** A container the selection does not include is never stopped or paused, including one that shares a volume with a selected container; that volume is copied as it is and the run says so | `containers::plan::plan_backup`, `containers_backup.rs` |
| **What is stopped is written down first.** A journal entry is on disk before each stop, pause and export is asked for, and is removed when the container or distribution is running again. At start, before the scheduler, the daemon starts whatever the journal says a dead run left stopped — only what is still stopped or paused when the engine is asked, so that a container a person has since started or removed is left alone | `containers::journal`, `containers::backup::recover_except`, `daemon::container_backup::recover_at_start` |
| **The journal's engine address is matched too.** Recovery resolves it among discovered engines exactly as a run does. Whoever can write the journal can therefore make the daemon start a stopped container on an engine the user already has, and nothing else; they can also reach that engine themselves | `containers::backup::Engines` |
| **The only things created on an engine** are one helper container per volume — never started, the volume mounted read-only, labelled `com.superbackup.role=helper` — and one empty image, `superbackup/helper:1`, imported from an empty archive with no registry involved. The helper is removed by id after the engine confirms the label. No volume, image or network is removed by a backup; nothing is pulled; nothing is pruned | `containers::backup`, `docker::client::{ensure_helper_image, remove_labelled_container}` |
| **`wsl.exe` is run through three entry points, each of which accepts one shape of command**: read-only (`--list`, `--status`, `--version`), export (`--export NAME FILE`), start (`--distribution NAME --exec true`). The check is on the arguments, not on a label the caller attaches. A distribution's name that could be read as an option is refused before a command is built. A backup reaches no other; a restore has three more of its own (below). There is no path at all to `--terminate`, `--shutdown`, `--set-default` or `--set-version` | `containers::host::{is_read_only, is_export, is_start}`, `containers::wsl` |
| **An engine's own distribution is not exported** (`docker-desktop`, `rancher-desktop` and the like): stopping one stops the engine and every container | `containers::wsl_backup::engine_refusal` |
| **One containers backup stops things at a time.** Two jobs cannot interleave their stops and starts | `daemon::containers::Containers::interrupting` |

**A new secret at rest, for the length of a run.** A container's `inspect`
document carries its environment, and a WSL export carries a whole home
directory. Both are written, unencrypted, to the staging folder before Kopia
reads them. The folder is created with the same hardening as the staging
folder for key backups, removed when the run ends on every path that returns
(success, failure, cancellation, timeout, panic), and replaced at the start of
the next run of the same job. Two cases leave it on disk: a process that is
killed outright, until that job next runs; and the setting "delete staged
files after each run" switched off, which is the user's choice and is
described as such. A destination that does not encrypt (a folder mirror) is
refused for these jobs, in validation and again in the run, so the staging
folder is the only place the unencrypted copy exists.

**What is not written anywhere else.** Environment and label values are not
in any IPC reply, event, log line, journal entry, snapshot description or
tag, or Kopia argument. `crates/core/tests/containers_backup.rs` and
`crates/app/tests/daemon_container_backup.rs` plant a marker in a container's
environment and search every reply, every event and every file under the
daemon's home for it after a run.

**Archives are stored, not opened.** A volume and an image arrive from the
engine as tar streams and are written to disk as they arrive; superbackup
does not unpack them during a backup, so a hostile archive has nothing to
traverse. Restore is the first code to read them, and treats every entry
name as hostile: see [Restoring containers and a WSL
distribution](#restoring-containers-and-a-wsl-distribution-what-a-restore-can-now-do)
below.

**Residual risk.** A run that dies between a stop and its journal entry being
removed leaves a container down until the daemon next starts, or until the
engine is reachable again — recovery retries every minute for an hour after
start, runs before every containers backup, and `doctor --fix` runs it on
demand, but a machine whose superbackup is not running is not recovering
anything. A container that will not start again is reported as an error and
stays in the journal; superbackup does not force it. The export path of WSL
has been exercised only against a stand-in for `wsl.exe`: no real
distribution has been exported by this code, and its behaviour on a real one
(timing, what a cancelled export leaves behind, whether the start-again
command behaves as documented) is unverified.

#### Restoring containers and a WSL distribution: what a restore can now do

A restore is the first thing in superbackup that **creates and removes**
things outside itself: volumes, networks and containers on an engine, a WSL
distribution and its disk. It is also the first code to read the archives a
backup stored. Four requests: `containers.restore_plan` and
`wsl.restore_plan`, which read; `containers.restore` and `wsl.restore`, which
act. The command line sends them in this version; the window does not.

Two attackers matter. A process that can reach the endpoint, as in the rest
of A7. And whoever can write to the repository: a restore trusts a snapshot
to be the backup it says it is, and a snapshot is data that may have been
somewhere else since.

**What a client of the endpoint gains.** With `containers.restore` and
`replace`, the removal of the user's containers and the deletion of their
volumes; with `wsl.restore` and `replace`, the deletion of a distribution's
disk. That is more than `containers.stop` gave it and it is not recoverable,
so these two requests are *not* in the tier of `job.run`:

| Bound | Where |
|---|---|
| **Flagged `mutating` and not `operational`**, and they need the vault unlocked. A client that is not the user's own session-confirmed one is refused, as for editing a job. The two plans are reads, need the vault unlocked (they open the repository), and change nothing on an engine, in WSL or in the journal | `ipc::protocol::command_flags`; `crates/core/tests/ipc_protocol.rs` |
| **A request that cannot be read is answered without being repeated.** A line that does not parse as a request can still hold a passphrase. The daemon answers it under the id it carried, so the caller is told at once, and in sentences built from names this build defines and from what its types expected — never from what the line held, and never the parser's own message, which quotes it. A message that would contain any text of the request is replaced by one that says nothing. Neither side logs the line; the client logs only the code of an error that names no request | `ipc::unread`; `crates/core/tests/ipc_server.rs` |
| **Nothing is removed that the request did not name.** A restore that removes anything must carry, in `replaces`, the key of every thing its plan said would go (`container:NAME`, `volume:NAME`, `distro:NAME`). The daemon makes the plan again and refuses, before fetching anything, if the plan would remove something the request does not name, or if the request names things while choosing not to replace. The executor checks the same list again against the engine as it is at that moment, and removes a container only by the id it resolved | `daemon::container_restore`, `containers::restore::unnamed_refusal`, `containers::restore::Request::consented` |
| **The default removes nothing.** `as_new` restores beside what is there under a new name; a name that is taken is never reused, a volume in use by a container the restore does not replace is refused, and nothing running is stopped | `containers::restore::outline` |
| **A volume is copied before it is deleted**, unless the request says not to (`safety_copy: false`). Every container being replaced is stopped first; each volume is then read out through a helper that mounts it read-only and is never started, into a new file under the data directory; only then is anything removed. A copy that fails or is cancelled removes nothing, and a volume for which the run holds no copy is not deleted | `containers::restore` (`keep_all`, `remove_volume`); `crates/core/tests/containers_restore.rs` |
| **A container is not created with more than the plan said.** The plan reads each container's recorded description and lists what it would be allowed beyond an ordinary container; the executor reads the staged descriptions before its first step and creates nothing if one asks for something the plan made for that request did not list, or is not of the container the backup's index names | `containers::powers`, `containers::restore::restore` |
| **An engine's own distribution is never created or replaced** (`docker-desktop`, `rancher-desktop` and the like), whatever the request says | `containers::wsl_restore::engine_refusal` |
| **A distribution's name is checked before a command exists.** `--import`, `--unregister` and `--manage … --set-default-user` each have their own entry point, which refuses any other shape of command before a process is made. A user name from a backup's index is accepted only if it is a plain Unix account name | `containers::host::{is_import, is_unregister, is_set_user}`, `containers::wsl` |
| **A snapshot is restored only as what it is tagged.** A containers restore refuses a snapshot whose tag says WSL, and the other way round, before anything is fetched | `daemon::container_restore` |
| **An engine is matched, never dialled**, as for a backup: `engine` selects among the engines the daemon found | `daemon::containers` |
| **One restore or containers backup interrupts things at a time** | `daemon::containers::Containers::interrupting` |
| **What it is about to stop, and what it is about to make, is written down first**, in the journal a backup uses. Everything it makes carries `com.superbackup.restore=<run>`. After a failure, and in `doctor --fix` after a crash, a thing is removed only once the engine has said again that it carries that label for that run; something else that has since taken the name is left. Nothing a `replace` recorded is removed by tidying, no image is ever removed, and no distribution is ever unregistered to tidy up | `containers::restore::{look_at_left, remove_left}`, `containers::wsl_restore::settle_left` |

**What a hostile snapshot can and cannot do.** Everything in a snapshot is
read as data that may have been written by somebody else.

| What is read | By what | What a hostile one can do |
|---|---|---|
| `manifest.json`, `inspect.json`, a network's description | superbackup, as JSON | Ask for a container to be created with what any `docker run` can ask for: a bind mount of a host path or of the engine's own socket, privileged mode, added capabilities, devices, the host's network and other namespaces, confinement turned off, a volume that already exists on the engine under a name the backup does not hold. **This is the real exposure**, and it is the same as running somebody's compose file. A restore does not refuse any of these, because the user's own containers have them; **it says each of them before anything is made.** The plan reads every description it would create a container from, works out the create request, and carries one warning for each such thing, naming the container and what it lets whatever runs in it do; the engine's socket is said first and as what it is. The command line prints those warnings before it sends the restore, where `--quiet` does not silence them, and the daemon writes them into the activity log when the run begins. A description that is not of the container the index names — another name, id, image or set of volumes — or that cannot be read, blocks the plan. The executor then reads the descriptions it actually staged and creates nothing if one asks for something the plan it is held to did not list, so a repository that answers differently the second time cannot add to what was said. Only fields the create request really carries are looked at, and a test fails if a field is ever replayed that nothing has an answer for. Containers are created stopped unless the request asks for them to be started. Names from the index reach the engine percent-encoded in a path or as JSON, never as part of a command; a volume name that is not one is refused before a request is made |
| `volumes/<key>.tar` | Scanned by superbackup, **unpacked by the engine** into the new volume, through a helper container that is never started | Nothing outside the volume, on an engine that confines an archive to the path it is given, which is what the engine's API documents. superbackup does not rely on that alone: it reads every header first and sends nothing of an archive in which any name is absolute, contains `..`, is a hard link to such a name, or lies beneath a link the archive itself creates; nor one with sparse entries, or that is damaged. Inside the volume it can do what a tar can: links pointing anywhere (they are followed only by whatever later runs with that volume), device nodes and setuid files (the plan's result says when an archive carried devices). A volume is filled only after the engine has said it carries this run's label, so an archive is never unpacked into somebody else's volume |
| `images/<key>.tar` | Scanned by superbackup the same way, **loaded by the engine** | Be a different image than its name says: an image archive names itself, and a restored container then runs it. Nothing below the repository's own encryption prevents that. superbackup compares the names the engine reports after loading with the names the backup's index has for that image, and the restore's result carries a warning for any other; it cannot take a name back. An archive can also give one of its images a name the engine already uses for another image, which moves that name |
| `distros/<key>.tar` | **Not opened by superbackup.** Handed to `wsl --import` | Whatever a root filesystem can: it becomes a distribution the user then runs. That is what importing a distribution is. What WSL does with hostile entry names in an import is Microsoft's code and is not something superbackup checks |
| Any of the above, for "extract to a folder" | **superbackup itself**, with a reader of its own | Nothing outside the folder. Only directories and new regular files are written, each opened so that an existing file is never replaced, into a folder that must be new or empty; links, devices and pipes are counted and not written, so no later entry can be written through one; names Windows cannot hold are skipped and counted; the total is capped at the archive's own length. The tests in `containers::tarsafe` hold this with archives built to climb out by `..`, by absolute names, by a link and a file beneath it, by a hard link, by a sparse entry, by claiming more than they hold, and by names Windows reserves; `crates/core/tests/containers_restore.rs` holds that such an archive is not sent to an engine |

**The same secret at rest, in more places.** A restore's staging folder
(`staging/restore-<run>`) holds what a backup's did, unencrypted, for the
length of the restore, and is removed on every path that returns. One left by
a process that was killed is removed when the daemon next starts, before
anything else runs; only folders named exactly as a restore names them are
removed, and one that is a link is left. A *plan* for a restore that would
create containers now puts their descriptions — with every environment
value — in such a folder too (`staging/restore-index-<id>`), for as long as
it takes to read them; it is removed before the plan is returned, and by the
same sweep at start if the process was killed. Three places are not removed
by superbackup at all: the file a replaced distribution is exported to first
(`wsl-replaced/…-before-restore-….tar` in the data directory: a whole
filesystem, unencrypted, kept until the user deletes it); the file a
replaced volume is copied to first
(`volumes-replaced/…-before-restore-….tar`, likewise: everything the volume
held, unencrypted, in a folder private to the account, kept until the user
deletes it); and the folder of "extract to a folder", which holds every
environment value because that is what was asked for. Each is said when it
is written, and the plan says the first two before anything is.

**What is not written anywhere else** holds for a restore as for a backup: no
environment or label value is in a plan, a reply, an event, a log line or the
journal. An engine's refusal to create a container can quote the request
back; the values this restore sent are struck out of the message before it
is repeated. `crates/core/tests/containers_restore.rs` and
`crates/app/tests/daemon_container_restore.rs` plant a marker and search
every reply, event and file under the daemon's home; the command line's
tests search what it prints.

**Residual risk.**

- *Nothing here has been run against a real engine or a real `wsl.exe`.*
  Every statement above about what the engine does with an archive, what a
  timed-out create leaves, and what `wsl --import`, `--unregister` and
  `--manage --set-default-user` do, comes from documentation and from
  stand-ins written from it.
- A replaced volume is deleted. By default it is first copied to a file;
  with `safety_copy: false` it is gone, and the plan says so in as many
  words. The copy is the engine's own archive of the volume as it was with
  its containers stopped; that it is complete, and goes back as a backup's
  archive does, has been tried against a stand-in only.
- The safety copy of a replaced distribution or volume is the user's to
  delete, and until then is a complete unencrypted copy of it: a database's
  files, with whatever they hold, readable by anything that runs as the
  user. superbackup does not remind anyone that it is there.
- A restore killed between removing something and recreating it leaves it
  removed. The journal says what had been made; it cannot bring back what
  was deleted. A `replace` should be preceded by a backup the user trusts.
- A half-imported distribution left by a killed restore is reported and not
  removed: superbackup cannot tell a broken import from a distribution the
  user registered under that name a moment later, and unregistering deletes
  a disk.
- A bind mount in a restored container points wherever the backup says. On a
  different machine that path may be somebody else's data. The plan says
  each one, from the description the container is created from.
- **What a container would be allowed is a warning, not a refusal.** A
  snapshot written by somebody who holds the repository's password can
  describe a privileged container that mounts the engine's socket, and be
  consistent about it; a person who reads past the warning, or a client
  that does not show it, creates that container. The request carries no
  acknowledgement of the warnings, so the daemon cannot tell a client that
  showed them from one that did not: the command line prints them, the
  daemon records them when the run begins, and the window does not offer
  restore yet. What the daemon holds itself to is the plan *it* made when it
  accepted the request; a plan a client fetched earlier is another reading
  of the repository.
- The engine's socket is recognised by its usual names and the usual folders
  it lives in. One mounted from somewhere else, or under another name, is
  said as "a folder of the computer", which is true and is not the whole of
  it.
- What is compared between a description and the index is the container's
  name, its id, its image's id and its named volumes. A description that
  agrees on those and differs in something the index does not record — its
  command, its environment — is created as the description says. That is
  what the description is for; it is also something only the repository's
  encryption stands behind.
- An unreadable request is answered at the cost of reading its line twice,
  and such a line is not counted against the connection's rate limit, as it
  was not before. The line's length is capped like any other.

### A8 — A malicious `kopia` binary

**This was out of scope until superbackup started installing Kopia itself.**
Earlier versions of this document said the mitigation was operational — "pin
and verify the binary you install". Once the application downloads and executes
that binary on first run, the verification is our responsibility, not the
user's, and the honest position has to change with it.

**Defence.** The download is fetched over TLS from a pinned upstream repository
(`kopia/kopia` by default), restricted to GitHub hosts with redirects off
GitHub refused before a connection is made. The archive is held **in memory**
and its SHA-256 compared against the `checksums.txt` published with the same
release *before anything touches disk*, so a mismatch has nothing to clean up.
Every archive member is checked for path traversal even after the wanted
executable has been found. Installation is temp-file → `--version` probe →
atomic rename, so a partially written executable is never left where the
resolver would find it. A version floor is enforced and downgrades are refused.
A binary the user installed themselves — via `Settings::kopia_path` or on
`PATH` — is never replaced.

**Residual risk, stated plainly.** Kopia publishes `checksums.txt.sig`, but not
a signing key in a form this project can pin, so **the signature is not
verified**. The checksum proves the download matches what that release
published; it does not prove who published it. Authenticity therefore rests on
TLS to `github.com` and on GitHub itself. Anyone able to publish a release to
`kopia/kopia` — or to compromise GitHub — defeats this. That is the same
exposure as `curl | tar x`, and no worse, but it is not the same as a verified
signature and must not be described as one.

This is surfaced in the API rather than buried here:
`InstallOutcome::signature_verified` is `false`, so the interface states the
guarantee accurately. Users wanting a stronger chain should install Kopia
through their platform's package manager, which does verify signatures, and
point `Settings::kopia_path` at it. Auto-install can be turned off entirely.

**Also note:** superbackup hands repository passphrases to whatever binary it
resolves. A substituted Kopia has those keys by construction. `doctor` reports
the resolved path, version, and whether the binary is the managed one, so a
substitution is at least visible.

### A9 — What runs in a container, and the engine itself

Everything a container engine says is third-party text: a container's name,
its labels, its command line, and above all its log, which is whatever the
program inside chose to print. A container the user started from somebody
else's image is, for this purpose, somebody else. So is an "engine" that is
really another program listening on the pipe an engine would use.

**What it could try.** Put a secret where superbackup will repeat it; send a
megabyte-long name or an endless log to exhaust the daemon or overrun the IPC
frame limit; print terminal escape sequences to rewrite what the user sees;
have a container named so that it is acted on in place of another.

**Defence.**

- *Nothing crosses by default.* The types that travel over IPC are built
  field by field in one file from the engine's documents; they are not the
  engine's documents with fields removed. A field an engine adds tomorrow is
  not passed on until somebody writes the line that passes it. Environment
  values and label values have no field to travel in, which a test checks by
  planting one secret in every place an engine keeps one and searching every
  reply, every stream item, the activity log and the daemon's log for it
  (`crates/core/src/containers/view.rs`, `crates/app/tests/daemon_containers.rs`).
- *Everything is bounded.* A listing is cut to fit half the IPC frame and
  says that it was; a log tail is at most 2000 lines and 512 KiB, with each
  line cut at 8 KiB; an engine that does not answer is given up on in seconds.
- *Log text is treated as hostile on the way out.* It passes through
  `redact::scrub` like every other reply (A6), it is never written to a log
  or an event, and the command line replaces control characters before
  printing so that a container cannot drive the user's terminal. A graphical
  client must do the same and must not interpret escapes in it.
- *Names do not select.* See the bounds under A7: a container is acted on by
  id, and the engine's answer is checked against the question.
- *Only this machine.* A remote engine address is refused when it is parsed.

**Residual risk.** Redaction is pattern matching. A secret a container prints
in a shape the scrubber does not know — a bare password on a line of its own —
reaches whoever asked for that container's log, which is the person who could
have run `docker logs`. It does not reach a file. A command line is passed
through the same scrubber, with the word after a secret-looking flag masked;
a secret given positionally with nothing to mark it would be shown in the
first 96 characters of the command, exactly as `docker ps` shows it.

---

## 3. Adversaries out of scope

Stated so the boundary is honest rather than implied:

- **Malware running as the user with the vault unlocked.** It can read process
  memory, keystrokes, and the files directly. No userspace design survives this.
- **A compromised operating system, firmware, or hypervisor.**
- **Physical attacks** — cold boot, DMA, a debugger on a live process.
- **A compromise of the Kopia project or of GitHub itself.** See
  [A8](#a8--a-malicious-kopia-binary): we verify the download's checksum but
  cannot verify its signature, so a release published by an attacker with
  upstream access is not detected.
- **Traffic analysis of the destination.** Sizes and timing leak.
- **The user losing their passphrase.** By design there is no recovery. This is
  a property, not a gap — but it is the single most likely way a real user loses
  their data, so the UI treats passphrase creation as a serious moment.

---

## 4. Cryptographic design

| Purpose | Primitive | Rationale |
|---|---|---|
| Passphrase → key | Argon2id | Memory-hard; the current standard for password hashing. Parameters live in the file header so they can be raised without breaking old vaults. |
| Vault encryption | XChaCha20-Poly1305 | AEAD with a 192-bit nonce, so random nonces are safe without a counter. Authenticates the header as AAD. |
| Subkey derivation | HKDF-SHA256 | Purpose-separated subkeys. The master key is never used directly for two different jobs. |
| Config signing | Ed25519 | Small, fast, misuse-resistant signatures for the shared-config trust path. |
| Random material | OS CSPRNG | Generated passphrases are 256 bits from the OS. |

**Design rules the code is expected to hold to:**

1. `Secret` is never `Serialize`d, `Display`ed, or `Debug`-printed in a form
   that reveals its contents. It implements none of those in a revealing way,
   and tests assert it.

   **One deliberate exception, stated because an absolute claim here would be
   false.** `ipc::protocol::SecretString` — the wrapper that carries a
   passphrase from a client to the daemon — *does* serialise its plaintext.
   It has to: a client cannot send an unlock request otherwise. The exception
   is bounded to that direction of travel: only clients serialise a `Request`,
   the daemon never does, `Debug` is still redacted, and no reply type carries
   secret material at all. An earlier version of this document asserted rule 1
   without qualification, which adversarial review correctly identified as a
   claim the code did not support.
2. Secret buffers are zeroed on drop. This is best-effort: paging, hibernation
   and crash dumps can still persist plaintext, and we say so rather than
   claiming memory hygiene we cannot deliver on a general-purpose OS.
3. Comparisons of secret values are constant-time — enforced by the type
   system rather than by discipline. Neither `Secret` nor `SecretString`
   implements `PartialEq`, so `a == b` does not compile and `ct_eq` is the
   only way to compare them. Deriving equality would have made the
   variable-time path the one an author reaches for by default.
4. A wrong passphrase and a corrupt file are the same class of failure, and
   neither partially applies a change.
5. Nothing is rolled by hand. Every primitive above comes from an established,
   audited crate.

---

## 5. Key handling and the unattended problem

There is a genuine tension between *"schedules must run without the user"* and
*"the key must not sit on disk"*. We resolve it by splitting what an unlocked
vault used to mean.

### 5.1 Two tiers

An unlocked vault used to assert two different things at once: **the daemon
holds the keys**, and **a person is present**. Those are separate facts, and
conflating them is what made unattended running unsafe — a machine that
remembers its passphrase so it can back up at 3am has the first true
permanently and the second true almost never.

So there are two states:

| State | Means | Grants |
|---|---|---|
| **Unlocked** | The daemon holds the keys. | Backups run. Status, history and the configuration can be read. The tray can start, stop, pause and throttle a job. |
| **Confirmed** | Somebody typed the master passphrase in this session. | Everything else: creating or editing a job, destination, provider or credential; restoring; changing settings; git actions; rotating the passphrase. |

Confirmation lasts fifteen minutes of inactivity and is granted by exactly one
thing: a `vault.unlock` a human answered. Restoring the passphrase from the
platform keychain unlocks and does **not** confirm.

The boundary is derived from the IPC command table rather than kept as a second
list, by *exclusion*: a command that changes persistent state requires
confirmation unless it is explicitly marked `operational`. A command added
without a thought about it therefore lands on the safe side. The exception list
is short, is enumerated in a test that fails if it changes, and contains
nothing that reads a backup, redirects one, or reaches a credential.

### 5.2 What this changes about the trade

`use_os_keychain` is now **on by default**, which reverses the previous
position. The reason is 5.1 and not a reassessment of the underlying risk:
caching still moves part of the boundary from "something the user knows" to
"something the machine holds", and an attacker with the logged-in account still
reaches the *data* in a backup by reading the repository.

What they no longer reach is the *configuration*: they cannot point a job at a
destination of their own, cannot add a destination, cannot read out a stored
credential, and cannot change the passphrase — none of it, without the
passphrase, whatever is in the keychain.

Against that, the cost of the old default was not theoretical. A backup tool
that silently stops backing up whenever nobody has typed a passphrase today is
a backup tool that is absent on the morning it is needed: on the author's own
machine, 51 consecutive scheduled runs were skipped for exactly this reason
before anybody noticed.

Turning it off restores the previous behaviour in full, including the auto-lock
timer locking the vault rather than merely withdrawing the confirmation.

### 5.3 What is actually stored

Never the passphrase. The platform keychain (DPAPI-backed Credential Manager,
Keychain, Secret Service) holds a random 256-bit wrap key; the passphrase lives
beside it in a sealed vault of superbackup's own format, in `data_dir`.
Recovering it needs both halves, so a credential-enumerating process that reads
the keychain gets 32 bytes of noise, and a copy of the configuration root — the
thing people e-mail when asking for help — contains only ciphertext. Both
halves are destroyed on `vault.lock`, on withdrawal of the setting, on
passphrase rotation, and whenever the cached passphrase fails to open the
vault. See `crates/app/src/daemon/keychain.rs`.

### 5.4 Auto-lock

`auto_lock_minutes` now means different things in the two configurations, and
deliberately so:

- **With the passphrase saved**, idleness withdraws the *confirmation*. The
  keys stay available, the backups keep running, and coming back to the window
  means typing the passphrase before anything can be changed.
- **Without it**, idleness locks the vault, exactly as before. There is no
  unattended running to protect, so there is nothing to trade against.

### 5.5 Service caveat

A Windows service running as `LocalSystem` cannot read the user's
DPAPI-protected credentials and cannot see the user's OneDrive folder. That is
a platform fact, not a bug; the service installer must surface which
destination kinds work in which account configuration.

---

## 6. Data flow

```
  user passphrase
        │  Argon2id (params from vault header, header authenticated as AAD)
        ▼
   master key ──HKDF──┬─► vault key ──XChaCha20-Poly1305──► config.sbvault
                      ├─► repo-passphrase derivation (per destination UUID)
                      └─► Ed25519 signing key (shared-config trust)

  vault (unlocked, in memory)
        │  environment variables + stdin — never argv
        ▼
   kopia child process ──client-side encryption──► destination
        │
        └─ stdout/stderr ──redact::scrub──► logs, events, IPC, notifications
```

---

## 7. What we inherit from Kopia

superbackup does not implement backup encryption. Kopia does. The
confidentiality of backed-up content is Kopia's property, under the algorithms
selected at repository creation (AES-256-GCM-HMAC-SHA256 by default).

This means Kopia's security posture is ours. We manage that dependency by
enforcing a documented minimum version at startup, refusing downgrades,
verifying the checksum of any build we install ourselves, and reporting the
resolved binary path and version in `doctor` so a substituted binary is
visible. The limits of that verification are set out in
[A8](#a8--a-malicious-kopia-binary) — in particular, we check integrity but
not authenticity. Kopia is Apache-2.0; see [`THIRD_PARTY.md`](THIRD_PARTY.md).

---

## 8. Reporting

Security issues: see [`SECURITY.md`](../../SECURITY.md) in the repository root.
Please do not open a public issue for a vulnerability.

## 9. Review

This document is reviewed when the crypto design changes, when a new
destination kind or credential type is added, when the IPC surface gains a
request that returns sensitive data, and at each minor release.

| Version | Date | Change |
|---|---|---|
| 1 | 2026-08-30 | Initial model for 0.1.0. |
| 2 | 2026-08-31 | Added A8 (Kopia binary integrity) after auto-install moved that verification from the user to this application. Recorded the Windows pid-only peer identity and the transient passphrase copy in serde's buffer under A7. |
| 4 | 2026-12-10 | Containers and WSL (0.12.0). Under A7: what an IPC client can do to the user's containers, and the bounds on it. Added A9: text from a container and from the engine is hostile input. |
| 5 | 2026-12-10 | Container and WSL backups (0.12.0). Under A7: what a job can now stop, the journal and its recovery, what is created on an engine, the three `wsl.exe` entry points, and the unencrypted staging folder as a secret at rest for the length of a run. |
| 7 | 2026-12-15 | Restore safety (0.12.0). Under A7: the plan now says what a container would be allowed and the executor is held to it; a description is compared with the index; a replaced volume is copied to an unencrypted file first, which superbackup never deletes; a plan now puts container descriptions at rest for as long as it reads them; a request that cannot be read is answered under its id without any of its text. Still against stand-ins only. |
| 6 | 2026-12-12 | Restoring containers and WSL distributions (0.12.0, command line only). Under A7: the four requests and their tier, the rule that nothing is removed that the request did not name, what is written down and what tidying may remove, three more `wsl.exe` entry points, what a hostile snapshot can do through each kind of archive and who unpacks it, and the new unencrypted files at rest. None of it has been run against a real engine or a real `wsl.exe`. |
| 3 | 2026-08-31 | Recorded the `vault.export_keys` exception to "no plaintext secret over IPC" under A7, with its bounds and residual risk. The rule was previously stated as absolute and would have stopped being true silently. |
