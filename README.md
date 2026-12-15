<div align="center">

<img src="assets/icons/png/superbackup-256.png" width="96" height="96" alt="">

# superbackup

**Back up your development folders — locally, to OneDrive, and offsite —
without OneDrive choking on three million cache files.**

One Rust executable: tray, interface, scheduler, CLI.
[Kopia](https://kopia.io) underneath. Windows first, Linux second, macOS third.

[![CI](https://github.com/andreaswiren/superbackup/actions/workflows/ci.yml/badge.svg)](https://github.com/andreaswiren/superbackup/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

</div>

---

## Why

OneDrive cannot sync a developer's disk. Point it at a folder of Next.js
projects and it spends forever on `node_modules` and `.next/cache`, achieving
nothing but a spinning sync icon.

Git isn't the answer either — `.env` files, local databases, and the
half-finished thing you haven't committed all live outside it.

superbackup snapshots the folders you care about into deduplicated, encrypted
Kopia repositories: a fast local copy, one inside OneDrive that OneDrive can
actually handle (a few large blobs, not millions of files), and an offsite copy
in S3. It knows what a build cache is and skips it.

## What it does

- **Many destinations per job** — local disk, OneDrive, offsite bucket. One
  failing doesn't stop the others, and a partial success is never reported as
  success.
- **Reusable storage providers** — define "StorJ eu-1" once; every bucket and
  job shares it. Per-bucket key overrides supported.
- **OneDrive detection that works** — reads the real account registration, not
  a guess at `%USERPROFILE%\OneDrive`. Warns when Files On-Demand would
  dehydrate the repository.
- **Google Drive, two ways** — sign in with Google and back up straight to
  your Drive, with a permission that only reaches the files superbackup
  creates; or use the folder the Google Drive app already syncs. Signing in
  needs a Google client ID of your own, and the window walks you through
  creating one, page by page. See [Google Drive](docs/GOOGLE_DRIVE.md).
- **Developer-aware exclusions** — presets for `node_modules`, bundler caches,
  Rust `target`, virtualenvs, build output.
- **Per-PC layout** — a self-describing `_superbackup/` manifest so a human can
  tell whose backup is whose without this app.
- **Full encryption control** — Kopia's algorithm, hash, splitter and ECC
  settings, a generated 256-bit key, and a write-it-down step you can't skip.
- **Scheduling that behaves** — cron, daily, weekly, interval, or on-change.
  DST-correct. Catches up *once* after downtime, not once per missed interval.
- **Wakes the machine for a backup**, optionally — a wake alarm a minute
  before the run and a hold that keeps it up until the run finishes, then
  releases so it sleeps on its own. Covers sleep, not hibernation, and says so.
- **Bandwidth limits and pause** — a ceiling, a lower one during work hours,
  and "pause for 4 hours" in the tray.
- **Runs without you logged in** — Windows service, systemd unit, or launchd
  daemon, and it says which destinations still work in that mode.
- **It backs itself up** — two job types for the things a file backup cannot
  protect: the **vault** that opens every other backup you have, and your
  **SSH keys**. Both leave the machine encrypted, and both carry a plain-text
  `RESTORE.txt` saying how to put them back. See
  [Restoring the vault](#restoring-the-vault).
- **Encrypted config sync** — share job definitions across machines via Git.
  Only the sealed vault is pushed.
- **Docker containers and WSL distributions, in view** — every engine on the
  machine and what is in it: containers, Compose projects, volumes, images,
  networks, the end of a log; and start, stop and restart for one container
  at a time.
- **Containers and WSL distributions, backed up** — a job can be chosen
  containers, with or without their volumes and images, or one WSL
  distribution whole. A backup that copies a volume stops what writes to it,
  starts it again before anything is uploaded, and starts it again after a
  crash too. `containers plan` says what a run would stop, and for how long,
  before one is made.
- **And put back** — a containers backup is restored beside what is there,
  under new names, unless you say to replace; a WSL backup is imported as a
  new distribution. `restore-plan` says what a restore would create and what
  it would remove before anything is touched. From the command line in this
  release: the window does not offer it yet, and it has been tried against
  stand-ins for the engine and for `wsl.exe` only.
- **A CLI built for automation** — `--json` everywhere, meaningful exit codes,
  and a self-describing command schema.

## What it isn't

Not a sync tool, not file sharing, not a Kopia replacement. Kopia does the hard
part; this is the management layer a workstation deserves.

## Install

> **Status: in development.** See [CHANGELOG.md](CHANGELOG.md) for what is
> actually built. Not yet suitable as your only copy of anything.

```bash
git clone https://github.com/andreaswiren/superbackup.git
cd superbackup
cargo build --release
```

Self-contained binary — no runtime, no webview, no Node. On Linux:

```bash
sudo apt-get install libgtk-3-dev libxdo-dev libayatana-appindicator3-dev pkg-config
```

**Kopia** is installed for you on first run, fetched from the Kopia project's
GitHub releases with its SHA-256 verified before anything touches disk. A Kopia
already on your `PATH` is preferred, and one you pin explicitly is never
replaced. Updates default to *notifying* rather than installing — swapping the
binary that reads your repositories isn't a decision this app should make for
you.

## Getting started

Run it: the tray icon appears and the window walks you through a master
passphrase, OneDrive detection, and a first job. Or:

```bash
superbackup init
superbackup destination add --onedrive
superbackup job add --name dev --source ~/code --template developer
superbackup run dev
```

## Command line

A thin client — it asks the running instance rather than touching repositories
itself.

```bash
superbackup status              # health, running jobs, next run
superbackup run dev-code --wait # by name, id, or unambiguous prefix
superbackup stop --all
superbackup pause 4h
superbackup snapshots dev-code
superbackup restore dev-code --at 2026-08-29T14:00 --to ~/restored
superbackup watch               # live events as NDJSON
superbackup doctor              # diagnose; non-zero if broken
superbackup containers list     # Docker containers, with the id the next command takes
superbackup containers stop ID  # also start, restart, logs, inspect; one container, by id
superbackup wsl list            # WSL distributions
```

`containers` and `wsl` look and, for a container, start and stop. Apart from
`restore` (below) they remove nothing; they never show the value of an
environment variable, and there is no way to name more than one container at
a time. `superbackup containers --help` lists the rest: `engines`,
`projects`, `volumes`, `images`, `networks`, `sizes`, `terminal`, `plan`,
`restore-plan`, `restore`.

Backing containers or a WSL distribution up is a job like any other, made with
`job add` and run with `run`:

```bash
superbackup job add --name shop --compose-project shop -d nas   # also --container, --compose-service, --all-containers
superbackup containers plan shop    # which containers stop, in what order, for how long; changes nothing
superbackup run shop --wait
superbackup job add --name ubuntu --wsl Ubuntu -d nas
superbackup wsl plan ubuntu         # an export stops the distribution: what a run would do about that
```

`--volumes none` keeps how each container is made and nothing it stored;
`--images full` keeps each image itself, so a restore needs no registry;
`--while-copying pause|live` trades certainty for less interruption. A job of
either kind goes to a repository destination: a plain folder copy is refused,
because nothing written to one is encrypted and a container's description
holds its passwords. `run --dry-run` is refused for these jobs — the plan is
the rehearsal. The defaults a new job starts from are settings:
`superbackup config show` lists them under `containers.`.

Putting one back starts with a plan, which changes nothing:

```bash
superbackup containers restore-plan shop           # what would be created, what is in the way, what each way past it is
superbackup containers restore shop                # beside what is there: shop-db-1-restored, shop_db-restored; created stopped
superbackup containers restore shop --only shop-db-1 --start --port 5432:5433
superbackup containers restore shop --replace      # stops and removes the containers and DELETES their volumes, each copied to a file first
superbackup containers restore shop --volumes-only # also --image-only, --extract DIR (plain files, no engine needed)
superbackup wsl restore-plan ubuntu
superbackup wsl restore ubuntu --as Ubuntu-2       # a new distribution; --to DIR says where its disk goes
superbackup wsl restore ubuntu --replace           # exports the existing one to a file, unregisters it, imports the backup
```

`restore JOB` restores the job's latest backup; `--snapshot ID` names another.
By default a restore only adds: a name that is taken gets `-restored`, nothing
running is stopped, and containers are created stopped for you to look at.
`--replace` is the only way anything is removed. There is no "are you sure?":
the flag is the answer, the plan lists each thing that will go, and `restore`
prints that list again before it sends the request. A replaced volume is
first copied to a file in `volumes-replaced\` in superbackup's data folder,
and a replaced distribution exported to `wsl-replaced\` there — unencrypted,
never deleted by superbackup, and yours to delete — unless you pass
`--no-safety-copy`; if the copy cannot be made, nothing is removed. A
distribution that belongs to Docker Desktop is never replaced. The plan also
says what each container it would create is allowed that an ordinary one is
not — privileged mode, a folder of your computer, the engine's own socket —
read from the backup's description of it, and `restore` prints that again on
stderr before it sends the request. `superbackup stop RUN_ID` stops a restore;
one that only added removes what it had made, one that had already removed
something keeps what it restored and says what is there. **None of this has
yet been run against a real Docker engine or a real `wsl.exe`** — see the
notes for 0.12.0 in the changelog before you use `--replace` on anything you
care about.

**For agents:** every command takes `--json` and returns a stable envelope with
a machine-readable `error.code`. `superbackup schema --json` emits the entire
command surface, generated from the parser itself so it cannot drift.

## Restoring the vault

The vault (`config.sbvault`) holds the password of every repository you have.
Your file backups are intact without it, but nothing can read them — so it is
worth its own job, and the job is deliberately tiny: the vault is already
encrypted under your master passphrase, so the backup carries the file as it
sits, plus a `RESTORE.txt` written in plain text beside it.

Make the job from **Jobs → New job → Superbackup's vault**. Point it at
whichever destinations you already trust; it is a few kilobytes.

To put it back on a new machine:

```bash
superbackup restore superbackup-vault --to ~/vault-backup
superbackup vault restore --from ~/vault-backup --with-config
```

The second command replaces this machine's vault. Before it does, it refuses
while superbackup is running (a running instance would write its own vault back
over yours), asks for the master passphrase and checks that the backed-up file
actually opens with it, and keeps a dated copy of whatever was there before in
`vault-backups/`. List those copies with `superbackup vault backups`.

Then start superbackup and unlock it. Your destinations, jobs and stored
secrets are back.

**Your master passphrase is not in the backup and cannot be recovered.** Keep
it somewhere other than the folder holding the vault — a password manager, or
written down.

### SSH keys

The same idea, one layer up. Tick the keys you want protected on
**Credentials**, then make a **Jobs → New job → Your SSH keys** job. Every
ticked key is sealed into a single file under your master passphrase *before*
it leaves the process, so what lands in a bucket or in OneDrive is useless
without that passphrase. This is not a setting; there is no plaintext option.

To bring them back:

```bash
superbackup restore ssh-keys --to ~/keys-backup
superbackup cred unseal --from ~/keys-backup
```

Keys are written into `~/.ssh` with owner-only permissions, and files already
there are left alone unless you pass `--overwrite`.

## Security

superbackup holds every key that makes your backups recoverable.

- [Threat model](docs/compliance/THREAT_MODEL.md) — eight adversaries, each
  with its residual risk, and what's explicitly out of scope
- [Privacy](docs/compliance/PRIVACY.md) — every network call it can make
- [Security policy](SECURITY.md) — reporting a vulnerability

Secrets live in a vault sealed with XChaCha20-Poly1305 under an
Argon2id-derived key, never reach a subprocess command line, and are scrubbed
from anything logged. Backup contents are encrypted client-side by Kopia.

Three things worth knowing up front:

- **Folder mirrors are plain, unencrypted copies.** That's their purpose.
- **There is no passphrase recovery.** Lose it and the backups are gone.
- **Kopia's checksum proves integrity, not authenticity** — see
  [A8](docs/compliance/THREAT_MODEL.md).

## Documentation

| | |
|---|---|
| [Architecture](docs/ARCHITECTURE.md) | How it's built and why |
| [Roadmap](docs/ROADMAP.md) | What is being built now, and what has been put off |
| [Google Drive](docs/GOOGLE_DRIVE.md) | Both ways to back up to Drive, and the sign-in setup step by step |
| [UX specification](design/UX_SPEC.md) | Every screen, state and string |
| [Compliance](docs/compliance/) | Threat model, privacy, licences, EU CRA, SBOM |
| [Contributing](CONTRIBUTING.md) | The rules that don't bend |

## Credits

**[Kopia](https://github.com/kopia/kopia)** does the real work — deduplication,
chunking, encryption. Apache-2.0, © Jarek Kowalski and contributors. Invoked as
a separate process; none of its code is included. Not affiliated with or
endorsed by the Kopia project — report superbackup bugs here, not to them.

Scope owes a debt to [Rclone UI](https://github.com/rclone-ui/rclone-ui), and
interface quality to [Arq](https://www.arqbackup.com/) and
[Plakar](https://github.com/PlakarKorp/plakar). No code or assets from any of
them are used.

## Licence

MIT — see [LICENSE](LICENSE).
