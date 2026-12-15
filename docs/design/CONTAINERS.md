# Containers and WSL distributions: engineering design

Status: design for review, plus the core module it describes
(`crates/core/src/containers/`). Milestone 2 of [8.8](#88-milestones) is
built: the daemon, the IPC protocol, `doctor` and the command line list
containers and WSL distributions and start, stop and restart a container.
[8.9](#89-milestone-2-as-built) says what was built and where it departs
from 8.3 to 8.5. Nothing is wired into jobs or the window yet.

Written 2026-12-10 against: Windows 11 (26300), Docker CLI 28.5.2, the **Kiri**
engine 0.3.2 (reports itself as Docker 27.5.1, API 1.47, on WSL2), WSL 2.6.2,
kopia 0.23.1.

## How to read this

Every claim is one of three kinds, and says which:

- **Measured** — run on this machine, against throwaway resources labelled
  `superbackup.test=1` and named `sbtest-<random>-…`, all removed afterwards.
- **Read** — taken from source code (Kiri at commit `c5d1349`, WSL at tag
  `2.6.3`) or from a tool's own `--help` on this machine.
- **UNVERIFIED** — believed, from documentation or experience, and not checked
  here. Collected again in [section 10](#10-everything-unverified).

One thing shaped the evidence more than any other: **the engine on this
machine is not dockerd.** Kiri implements the Docker Engine API in Rust, from
scratch. Everything measured below is therefore measured against a
*compatible* engine, and where Kiri's own source shows it deviating from
Docker's documented behaviour, that is called out. Behaviour of real dockerd,
Docker Desktop, Podman, Colima and OrbStack is UNVERIFIED unless stated.

---

## 1. Reaching the engine

### 1.1 Discovery order

The same order the `docker` CLI uses, with one addition at the top:

1. **An endpoint saved with the job.** Always wins. The daemon may run as a
   different account than the person who made the job (see 1.5), so discovery
   happens once, in the GUI, under the user's own account, and the result is
   stored.
2. **`DOCKER_CONTEXT`** — a context name. Overrides `DOCKER_HOST`.
3. **`DOCKER_HOST`** — an endpoint URL.
4. **`currentContext`** in `$DOCKER_CONFIG/config.json` (default
   `~/.docker/config.json`). A value of `default`, or no value, means "no
   context".
5. **The platform default**, then the well-known alternatives below, probed
   with `GET /_ping` and a short timeout.

A context name is resolved by reading
`<config dir>/contexts/meta/<sha256(name)>/meta.json` and taking
`Endpoints.docker.Host`. **Measured:** this machine has contexts `kiri`
(current) and `desktop-linux`; their directories are exactly
`sha256("kiri")` = `80d76880…` and `sha256("desktop-linux")` = `fe9c6bd7…`, and
the files read

```json
{"Name":"kiri","Metadata":{"Description":"Kiri (WSL2)"},
 "Endpoints":{"docker":{"Host":"npipe:////./pipe/kiri","SkipTLSVerify":false}}}
```

`Metadata` carries arbitrary extra keys (Docker Desktop's has `otel`,
`GODEBUG`), so the parser must ignore what it does not know.

The Engines list in the GUI shows *every* endpoint that answers, not just the
current one: a machine with Docker Desktop and Kiri both installed has two
engines with different containers, and "which one" is the user's decision.

Well-known endpoints probed in step 5:

| Platform | Endpoint | Whose |
|---|---|---|
| Windows | `npipe:////./pipe/docker_engine` | dockerd, Docker Desktop, Rancher Desktop; Kiri also serves it when nobody else does (**Read**, `kiri-win/src/serve.rs`) |
| Windows | `npipe:////./pipe/dockerDesktopLinuxEngine` | Docker Desktop (**Measured**: context present, pipe absent because Desktop is not running) |
| Windows | `npipe:////./pipe/kiri` | Kiri (**Measured**) |
| Windows | `npipe:////./pipe/podman-machine-default` | Podman machine — UNVERIFIED |
| Linux | `unix:///var/run/docker.sock` | dockerd (rootful) |
| Linux | `unix://$XDG_RUNTIME_DIR/docker.sock` | dockerd rootless — UNVERIFIED |
| Linux | `unix://$XDG_RUNTIME_DIR/podman/podman.sock`, `unix:///run/podman/podman.sock` | Podman — UNVERIFIED |
| Linux | `unix:///run/kiri/docker.sock`, `unix://$HOME/.kiri/run/docker.sock` | Kiri (**Read**, `kiri/src/client.rs`) |
| macOS | `unix:///var/run/docker.sock` | whichever product owns the symlink |
| macOS | `unix://$HOME/.docker/run/docker.sock` | Docker Desktop — UNVERIFIED |
| macOS | `unix://$HOME/.colima/default/docker.sock` | Colima — UNVERIFIED |
| macOS | `unix://$HOME/.orbstack/run/docker.sock` | OrbStack — UNVERIFIED |
| macOS | `unix://$HOME/.rd/docker.sock` | Rancher Desktop — UNVERIFIED |
| macOS | `unix://$HOME/.kiri/run/docker.sock` | Kiri (**Read**) |

Discovery is a pure function of an environment map, a home directory and a
target OS, so it is unit-tested against fixture trees on every platform and
never reads the real `~/.docker` in a test.

### 1.2 Transports: what v1 supports and what it refuses

| Scheme | v1 | Why |
|---|---|---|
| `npipe://` | yes (Windows) | The normal case on Windows |
| `unix://` | yes (Linux, macOS) | The normal case everywhere else |
| `tcp://` to a loopback address, no TLS | yes | Costs nothing once the transport is abstract, and it is what the tests use. An unauthenticated engine on `127.0.0.1:2375` is the user's choice; we say so in the engine's detail row |
| `tcp://` to any other host | **refused** | "Backing up containers on another machine is not supported yet. Run superbackup on that machine instead." A remote engine's volumes would stream across the network in the clear, and stopping somebody's production containers from a laptop is not a v1 feature |
| a context with TLS material, or `DOCKER_TLS_VERIFY` | **refused** | "This Docker context uses TLS client certificates, which superbackup does not support yet." Doing TLS properly means loading the context's `ca.pem`/`cert.pem`/`key.pem` into rustls; possible later, not needed for a dev box |
| `ssh://` | **refused** | "This Docker context connects over SSH…" The CLI implements this by running `docker system dial-stdio` on the far side; that is a remote engine again |
| `http://`, `https://`, anything else | **refused** | Named in the message |

Refusals are typed (`EndpointError::Unsupported { scheme, .. }`), so the GUI
can show the engine in the list, greyed, with the reason, instead of
pretending it does not exist.

**Windows pipe detail.** Both go-winio (dockerd) and Kiri create the pipe in
*message* mode and treat a zero-length message as end-of-stream (**Read**,
`kiri-win/src/pipe.rs`). A client that opens it in the default byte read mode
works: the 2.6 GB of archive traffic in the experiments below went through
Python's plain `open(r'\\.\pipe\kiri', 'r+b')`. The client must retry
`ERROR_PIPE_BUSY` (231) for a moment; every instance being busy is ordinary.

### 1.3 API version negotiation

`GET /_ping` without a version prefix; read the `Api-Version` response header;
pin every later request to `/v{min(server, 1.47)}`. Refuse an engine below
**1.40** (Docker 19.03, 2019) with `ApiTooOld`. Nothing v1 calls is newer than
1.30; 1.40 is the floor because nothing older has been near a test.

**Measured on Kiri:** `/_ping` → `200`, `Api-Version: 1.47`, `Ostype: linux`,
`Builder-Version: 1`. `/v1.10/version` → `400` with Docker's own wording
("client version 1.10 is too old. Minimum supported API version is 1.24…").
`/v1.99/_ping` → `200`: **Kiri serves versions newer than it implements**,
where dockerd answers 400. So the client never sends a version above the one
the engine advertised, and never treats "it answered" as "it supports this".

An unknown route on Kiri is `404 {"message":"Kiri does not support GET /swarm
yet"}`. Error bodies are always `{"message": "…"}`, on Kiri as on Docker.

### 1.4 Client: decided

Three candidates.

**`bollard` 0.22** (Apache-2.0, passes `deny.toml`). **Measured:** it would add
seven crates to `Cargo.lock` that are not there today — `bollard`,
`bollard-stubs`, `hyper-named-pipe`, `hyperlocal`, `httpdate`,
`serde_urlencoded`, `utf_types` (plus `ryu`). Modest. The cost is elsewhere:

- `bollard-stubs` is a large generated model of Docker's swagger. Its types
  are strict where this engine is loose. Kiri omits fields dockerd always
  sends (`SizeRw`, volume `UsageData`), sends `null` where the schema says
  array (`"Mounts": null`), and adds two dozen `Kiri*` keys. A typed client is
  one missing field away from failing to list containers at all.
- A backup needs the inspect document **verbatim** — every field, including
  the ones a model written last year does not know. A typed round-trip is
  lossy by construction. We would be using bollard for transport and
  bypassing its types, which is paying for the part we do not want.

**Shelling out to the `docker` CLI.** Handles TLS, SSH and contexts for free.
Against it: a process per call, text parsing, a hard dependency on a CLI that
is not always installed (Kiri ships its own; Podman users may have none), and
a CLI/engine version pair we do not control. It stays in use for exactly two
things where there is no API: `docker exec -it` in the terminal panel (section
7) and `docker compose up` on restore (section 5).

**A thin client on `hyper`'s connection API** over our own transport. **Chosen.**
`hyper` 1.11, `hyper-util`, `http-body-util` and `bytes` are already in
`Cargo.lock` through `reqwest`, so this adds **no crate to the tree** — only
direct-dependency lines in `crates/core/Cargo.toml` (all MIT; `cargo deny
check` unchanged). The client is small because the surface is small: about
twenty calls, one connection per request, JSON in, JSON or a byte stream out.
Documents are kept as `serde_json::Value` and the few fields the planner needs
are read leniently, so an engine that adds or omits fields cannot break a
listing.

Consequence to act on: the SBOM check compares dependency *edges*, so
`superbackup-core → hyper` (and the other three) makes the committed
`sbom/superbackup-0.11.1.cdx.json` stale even though no component changed.
`python sbom/generate.py` must be run when this is merged or the version is
bumped. It has deliberately not been regenerated on this branch.

### 1.5 The daemon as a LocalSystem service

Said plainly:

- **Discovery does not work as LocalSystem.** `~/.docker` is the *service
  account's* profile, which has no contexts. That is why the endpoint is
  resolved in the GUI and saved with the job (1.1, step 1).
- **Whether the pipe can be opened depends on the engine's DACL.** Kiri's is
  `D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;<user SID>)` (**Read**,
  `kiri-win/src/pipe.rs`) — SYSTEM is listed, so a LocalSystem daemon can
  connect. dockerd's `docker_engine` grants Administrators, SYSTEM and the
  `docker-users` group — UNVERIFIED here. Docker Desktop's
  `dockerDesktopLinuxEngine` — UNVERIFIED.
- **The engine only exists while the user is logged in.** Kiri, Docker Desktop
  and Podman machine are all per-user programs running in the interactive
  session. A service that fires at 03:00 with nobody logged in finds no pipe.
  The run must be *skipped with a reason* ("the Kiri engine is not running"),
  not failed — the same treatment a metered network gets.
- **WSL does not work as LocalSystem at all.** Distributions are registered
  under the user's `HKCU`; `wsl.exe` as SYSTEM sees none of them. WSL backup
  needs the daemon to run as the user: the tray instance, or the service
  installed under a user account (which `platform::service` already supports).

The doctor check says which of these applies; see section 8.

---

## 2. What "a whole container" is

Seven parts. Each is captured separately, so a restore can take any subset.

### 2.1 The inspect document

`GET /containers/{id}/json`, stored **verbatim** as
`containers/<name>/inspect.json`. It is small, it is the engine's own
description, and it is the only thing that survives us misunderstanding a
field.

Fields a restore uses to rebuild the create request: `Name`; `Config.{Image,
Cmd, Entrypoint, Env, WorkingDir, User, Labels, ExposedPorts, Volumes, Tty,
OpenStdin, StopSignal, StopTimeout, Healthcheck, Hostname, Domainname}`;
`HostConfig.{Binds, Mounts, PortBindings, RestartPolicy, NetworkMode,
Privileged, CapAdd, CapDrop, ReadonlyRootfs, Tmpfs, ExtraHosts, Dns*, Init,
ShmSize, Memory, NanoCpus, LogConfig, SecurityOpt, PidMode, IpcMode, UTSMode,
UsernsMode, Links, VolumesFrom, Devices, DeviceCgroupRules, Ulimits,
Sysctls}`; and `NetworkSettings.Networks.*` for aliases and static addresses.
What each of the `HostConfig` fields lets a container do is said in the
restore plan (8.15). `HostConfig.DeviceRequests` and `CgroupnsMode` are not
replayed, and a restored container does not have them.

Fields that are host-specific and must **not** be replayed: `Id`, `Created`,
`State`, `Image` (the id — see 2.2), `LogPath`, `ResolvConfPath`,
`HostnamePath`, `HostsPath`, `GraphDriver`, `Mounts[].Source` for volumes (a
path inside the engine's VM), `NetworkSettings.{IPAddress, EndpointID,
SandboxID, MacAddress}`, `HostConfig.{MaskedPaths, ReadonlyPaths, Runtime}`,
and `Config.Hostname` when it is just the first twelve characters of the old
id (**Measured**: Kiri sets it to exactly that).

**`Config.Env` holds secrets** (`POSTGRES_PASSWORD=…`). The document goes into
the encrypted repository and nowhere else: never into a log line, an event,
or an IPC reply. See 8.6.

### 2.2 The image

Two modes.

- **Full**: `GET /images/{id}/get`, a docker-archive tar, stored as
  `images/<file>.tar`. **Measured on Kiri:** streamed with chunked encoding;
  byte-identical on two consecutive reads (same SHA-256), so an unchanged
  image deduplicates completely; contains `manifest.json` plus
  `blobs/sha256/<hex>` and no `index.json`/`oci-layout`. **The layer blobs are
  gzip-compressed** — Kiri stores what the registry sent. We do not compress
  further and cannot un-compress without changing the image, so layers shared
  between two images deduplicate only because their compressed bytes are
  identical, which they are (same blob, same digest). On dockerd's classic
  store layers are saved uncompressed — UNVERIFIED.
- **Reference only**: record `RepoTags` and `RepoDigests` and no bytes. Restore
  pulls by digest. Only honest when the image can be pulled again.

**Local-only images have no digest.** **Measured:** 2 of the 11 images on this
machine have `"RepoDigests": []` — the ones built here by compose. The planner
forces `Full` for any image with no repo digest, whatever the option says, and
adds a warning explaining why. An image with a digest from a *private*
registry is the remaining risk in reference-only mode; we cannot tell, so the
option's description says it.

**Layer sharing and size.** `/system/df` reports per-image `Size` and
`SharedSize` and a `LayersSize` total (**Measured:** 3.78 GB of unique layers
here, against image sizes that sum to more). One tar per image repeats shared
layers in *staging*; the repository stores them once. `GET
/images/get?names=a&names=b` puts shared blobs in one tar once (**Measured**),
but then one image cannot be restored or expired without the others. Decided:
**one tar per image**, and the size estimate shown to the user is the sum of
image sizes for staging and `LayersSize` for the repository.

**An image id does not reliably survive save and load.** **Measured on Kiri:**
a throwaway image had id `a14537cb…`; after `GET …/get`, delete, `POST
/images/load` it came back as `49007d3e…` with the same tag and labels. On
dockerd the id is the config digest and survives — UNVERIFIED. Restore
therefore never assumes the old id: it parses the load response (`Loaded
image: name:tag` / `Loaded image ID: sha256:…`) and creates the container from
whatever that names.

### 2.3 Named volumes

There is no API that reads a volume. Three ways to get at one were considered.

**(a) `GET /containers/{id}/archive?path=<mount destination>` on the container
that uses it.** Works, and **works on a stopped container**. **Measured on
Kiri:** the archive of `/data` from a running, a paused and a stopped
container was the same 67,934,208 bytes each time, byte-identical between
running and stopped.

**(b) A short-lived helper container that mounts the volume and is never
started**, then the same archive call on the helper. **Measured on Kiri:** a
container created with `--network none -v <vol>:/v:ro` and a command that does
not exist, left in state `created`, returned the same bytes. Asking for
`path=/v/.` roots every entry at `.` instead of at the directory name.

**(c) A helper that *runs* `tar`** and whose output is collected through
attach. Highest fidelity, needs an image containing GNU tar, runs code.

**Decided: (b), always.** One code path for a volume with a running owner, a
stopped owner, several owners, or none. The mount is read-only, so the backup
cannot write to the volume even by accident (**Measured:** `PUT …/archive`
into the read-only mount → `403 mounted volume is marked read-only`). Nothing
executes. The helper carries the labels `com.superbackup.role=helper` and
`com.superbackup.run=<run id>` and is removed as soon as its stream ends; a
crashed run's helpers are found by label and removed on the next start.

**Which image the helper uses.** It is never started, so *any* image works —
it needs no shell — and nothing is ever pulled. The first choice is one we
build from nothing, once per engine: `POST /images/create?fromSrc=-` with a
10 KB tar holding one empty directory, tagged `superbackup/helper:1`.
**Measured on Kiri:** that produced a 10,240-byte image, and a never-started
container from it read the volume to the same bytes as the alpine helper. No
network at any point.

An image that is already there (the image of a container that uses the volume
is certainly present) is the fallback, not the first choice, for one reason
found while building the client: an image that declares `VOLUME` makes the
engine create an **anonymous volume** for every container made from it —
including a helper that never runs. Database images all declare one. The
helper is therefore removed with `?force=1&v=1`, which takes the container's
anonymous volumes with it and leaves named ones alone. **Measured on Kiri**
with the Rust client: after removing a helper that way, the named volume it
had mounted was still there with its contents. That an anonymous volume
appears for a `VOLUME` image is Docker's documented behaviour and was not
separately measured.

**Restore goes the same way in reverse**: a helper with the volume mounted
read-write and a streamed `PUT …/archive` with no declared length (chunked).
**Measured on Kiri** with the Rust client: a 300 KB tar streamed in 64 KiB
pieces arrived whole, and the volume read back with contents, modes and
owners intact; the archive of that volume restored into a second volume read
back identical.

**Fidelity of the tar.** **Measured on Kiri** with a volume built to be
awkward, then confirmed against Kiri's source (`kiri-init/src/linux/copy.rs`):

| | In the archive | After `PUT` restore into a new volume |
|---|---|---|
| uid / gid (numeric) | kept (`1000:1001`, `70:70`) | kept |
| mode, incl. setuid `4755` and a `0700` directory | kept | kept |
| mtime | kept, **whole seconds only** (GNU header, no pax) | kept on files; **directories get the restore time** |
| symlinks, relative and absolute | kept | kept |
| names with spaces and non-ASCII | kept | kept |
| char device node | kept (major/minor) | **restored as an empty regular file** |
| FIFO | kept | **restored as an empty regular file** |
| hard links | **lost — each link is a full separate copy** | separate files |
| sparse files | **expanded** (a 64 MiB hole is 64 MiB of zeros) | dense |
| extended attributes (`user.*`, `security.capability`) | **lost** | lost |
| sockets | skipped | — |

dockerd's archive is believed better on two rows — it emits real hard-link
entries and carries `security.capability` — and the same on sparse files and
other xattrs. UNVERIFIED.

What that means in practice: database files, uploads, configuration and caches
— ordinary files with owners and modes — round-trip exactly. A volume holding
a pnpm store or anything else built on hard links is restored correctly but
larger. A volume whose binaries rely on file capabilities, or that holds
device nodes, is not restored faithfully **on Kiri**. The manifest records
`capture: "engine_archive"` and the engine, so a later, more exact method
(variant (c) with GNU tar, which is what Kiri's own `kiri import` uses for
exactly this reason) can be added without ambiguity about what an old snapshot
contains. The planner cannot see inside a volume, so these limits are stated
once in the UI's "what is included" text, not guessed per volume.

**Sizes.** Volume inspect has no `UsageData` on Kiri (**Read**); sizes come
only from `GET /system/df`, which took **2.7 s** here and, per Kiri's source,
wakes the engine VM and can take up to two minutes. It reports apparent size
(the sparse test volume showed 68 MB, matching its tar), which is the right
number for staging. A volume backed by driver options (NFS, a bind) reports
`-1`: size unknown, shown as such.

### 2.4 Bind mounts

Recorded, never copied. A bind mount is a folder on the host that the user
already has, and the right tool is a folder job with its own exclusions and
schedule.

`Mounts[].Source` is the path **as the engine sees it**. **Measured:** a
container started from `C:\…` on this machine reports `/mnt/c/…`, because the
engine lives in WSL. The manifest stores the engine's path and a best-effort
host path (`/mnt/<drive>/…` → `<Drive>:\…`; Docker Desktop's
`/run/desktop/mnt/host/c/…` likewise — UNVERIFIED), and the plan carries a
`BindMountNotIncluded` warning per mount so the GUI can offer "add this folder
to a job".

### 2.5 tmpfs

Skipped by definition. Recorded in the inspect document, recreated empty.

### 2.6 Networks

`GET /networks/{id}` for each **user-defined** network a selected container is
attached to, stored as `networks/<name>.json`. `bridge`, `host` and `none` are
never recorded or recreated. Restore creates a missing network from `Driver`,
`IPAM.Config`, `Internal`, `Attachable`, `EnableIPv6`, `Options`, `Labels`.
A subnet that now collides with another network is a restore conflict, and the
fallback is to create it without the fixed subnet and say so.

### 2.7 Compose

Compose leaves everything needed on each container's labels. **Measured** on
the compose project here (Compose 2.40.3):

```
com.docker.compose.project
com.docker.compose.service
com.docker.compose.project.working_dir     C:\…\…          (a Windows path)
com.docker.compose.project.config_files    C:\…\compose.yaml  (comma-separated)
com.docker.compose.depends_on              service:condition:restart[,…]
com.docker.compose.container-number        1
com.docker.compose.oneoff                  False
com.docker.compose.config-hash, .image, .version
```

`com.docker.compose.project.environment_file` appears when `--env-file` was
used (**Read**, Kiri's `ui/compose.rs`; not present here).

Containers are grouped by the project label. For each project the backup
copies the listed config files, the `.env` beside them if there is one, and
any `environment_file`, into `compose/<project>/files/`, and records the
originals' paths. Files that cannot be found are a warning, not a failure:
the containers and volumes are still worth having.

**When the files live inside WSL.** If compose was run from inside a
distribution, the labels hold Linux paths (`/home/me/app/compose.yaml`) that
mean nothing to a Windows process. They are reachable as
`\\wsl.localhost\<distro>\home\me\app\compose.yaml`, but the label does not
say which distribution. Kiri adds a `KiriWslDistro` key to each container row
(**Measured**); other engines give nothing. So: use that key when present;
otherwise try each *running* user distribution and take the path if exactly
one has the file; otherwise record "not found" with the reason. Reading a
handful of small files over 9P is fine. UNVERIFIED end to end — there is no
such project on this machine.

**`depends_on`** comes from the label, which is why the planner can order
stops and starts without parsing YAML.

### 2.8 The writable layer

Files a container changed outside its volumes. Two ways to get them:
`GET /containers/{id}/export` (the whole root filesystem, no volumes — the
size of the image again, every time) or `POST /commit` followed by an image
save (creates an image in the user's engine, pauses the container).

**Recommendation: do not capture it in v1.** A container that keeps state in
its writable layer loses it on `docker compose up --force-recreate`; such
state is already disposable by convention. **Measured:** the nine containers
here have writable layers between 8 KB and 2.8 MB. What v1 does instead is be
honest: `/system/df` gives `SizeRw` per container, and the plan warns when it
is large (default threshold 100 MB) — "this container has 1.2 GB of changes
outside its volumes, which are not backed up". If it turns out to matter, the
cheap implementation is `GET /containers/{id}/changes` plus an archive of the
changed paths, which creates nothing in the engine.

---

## 3. Consistency

### 3.1 The three modes

| | What happens | Guarantee | Cost | Risk |
|---|---|---|---|---|
| **Stop** (default) | `POST /stop?t=<timeout>`, copy, `POST /start` | Application-consistent: the process shut down cleanly and flushed | Downtime: stop time + local copy time + start time | The service is down for that long; a container that ignores SIGTERM takes the whole timeout and is then killed |
| **Pause** | `POST /pause` (cgroup freezer), copy, `POST /unpause` | Point-in-time, crash-consistent: as if power was cut. Databases with a journal recover; anything mid-write without one may not | Frozen for the copy; connections stall instead of dropping | Clients time out; a restore replays a crash recovery |
| **Live** | Copy while running | None. Files change under the reader | No downtime | A torn copy of anything being written. Kiri aborts the archive if a file is swapped mid-copy ("changed while it was copied") |

**Measured:** all three work against Kiri — the archive call succeeds on a
running, a paused and a stopped container. Kiri's pause is a real cgroup-v2
freeze (**Read**). Stopping a container whose PID 1 ignores SIGTERM with
`t=2` took 2.1 s.

**Only containers that need it are touched.** A selected container with no
volume being copied is not stopped at all: its image and inspect document do
not change while it runs. Images are exported *before* anything stops.

**The downtime is bounded by local disk, not by the upload.** This is the main
reason for staging (section 4): volumes are copied to a local folder, the
containers are started again, and only then does kopia begin talking to a
destination that may be a slow cloud.

**One group at a time.** Containers are not all stopped together. The planner
splits the selection into *quiesce groups* — containers that share a volume
being copied are one group, everything else is a group of one — and the run
does stop → copy that group's volumes → start, group after group. Each
container is down only for its own volumes. A job can ask for a whole Compose
project to be one group instead, when its services' volumes must agree with
each other to the second; that is an option, not the default, because it
turns "each service blinks" into "the whole stack is down for the sum".

**What `stop` means.** `POST /containers/{id}/stop?t=N` sends the container's
own stop signal, waits N seconds, **and then kills it**. There is no engine
call that means "ask, and leave it running if it does not comply". So a
container that will not stop in time is not "left running" — it is killed,
exactly as `docker stop` and `docker compose stop` would. The timeout is the
container's own `StopTimeout` when it has one (compose's
`stop_grace_period`), otherwise the job's setting.

**Containers that must not be stopped.** A container created with `--rm`
(`HostConfig.AutoRemove`) is *deleted* by the engine when it stops, and cannot
be started again. The planner never stops one: it is paused instead, with a
warning, whatever the job asked for.

**Databases.** A container whose image is in the database table (3.4) is
stopped for its copy whatever mode the job chose, unless the job overrides
that container explicitly. A paused or live copy of a database's files is the
one case where "may be inconsistent" most often means "will not open".

**Engines without pause.** Pause needs the cgroup freezer. A rootless engine
on cgroup v1 has none (`/info` reports `CgroupDriver: none`) and Windows
containers have no equivalent — UNVERIFIED. The planner takes "this engine can
pause" as an input and falls back to Stop, with a warning, when it cannot.

### 3.2 Ordering

Within a group: stop dependents before what they depend on; start in the
reverse order. Groups themselves run in a stable order (by the name of their
first container). Edges
come from, in order of trust: the compose `depends_on` label (within a
project); `HostConfig.NetworkMode = container:<x>`; `HostConfig.Links`;
`HostConfig.VolumesFrom`. Ties, and anything in a cycle, fall back to
`State.StartedAt` (most recently started stops first) and then to name, so the
plan is the same every time it is computed.

Start does **not** wait for health checks in v1. Compose's
`condition: service_healthy` is honoured only as an ordering edge. Waiting for
health is a later refinement with its own timeout question.

### 3.3 Volumes shared with containers the user did not select

**A container outside the selection is never stopped.** If it has a selected
volume mounted read-write and is running, that volume's copy is live with
respect to it, and the plan says so: `VolumeSharedWithUnselected { volume,
container }`. The GUI's response is one click: "add it to the selection".

A volume shared by two *selected* containers is copied once, with both
stopped.

### 3.4 Databases

A stopped Postgres is perfectly consistent. The reason to offer native dumps
is different: a dump is portable across versions and architectures, and it can
be taken **live**, with no downtime.

Detection is a table keyed on the image repository's last path segment, with
any registry and tag ignored:

| Image | Dump (run inside the container, as an exec) |
|---|---|
| `postgres`, `postgis`, `timescaledb`, `pgvector` | `pg_dumpall -U "$POSTGRES_USER"` |
| `mysql`, `percona` | `mysqldump --all-databases --single-transaction -uroot` (password from `MYSQL_ROOT_PASSWORD`, read inside the container) |
| `mariadb` | `mariadb-dump --all-databases --single-transaction -uroot` |
| `mongo` | `mongodump --archive` |
| `redis`, `valkey` | `redis-cli BGSAVE`, wait for `LASTSAVE` to move; the file is then in the volume |

Recognised as databases (and so stopped by default) but with no dump recipe
yet: `mssql`/`mssql-server`, `influxdb`, `elasticsearch`, `opensearch`,
`clickhouse`/`clickhouse-server`, `couchdb`, `cassandra`, `neo4j`, `etcd`,
`minio`. The list is data, and the design lets the user edit it.

Passwords are read from the container's own environment *by the command
running inside it* (`sh -c '… -p"$MYSQL_ROOT_PASSWORD"'`), so no secret ever
reaches our argv or our logs.

This is **optional and off by default**, offered as a suggestion when a
database image is detected. It requires running a process in the user's
container, with a timeout (default 10 minutes) and an output size we cannot
predict. The core module ships the detection table; the exec plumbing is
milestone 6. UNVERIFIED: none of these commands were run here — there is no
database container on this machine to try them on, and creating one would
mean pulling an image.

### 3.5 Timeouts

- Stop: the container's own `StopTimeout` if set, else the job's setting
  (30 s by default; the engine's own default is 10), passed explicitly as
  `?t=`; plus a client-side deadline of that + 30 s, after which the run
  fails *and the resume phase still runs*.
- Pause, unpause, start: 30 s each.
- Archive and image streams: no overall deadline; an idle timeout (no bytes
  for 5 minutes) instead, because a 40 GB volume legitimately takes a while.
- `/system/df`: 150 s (Kiri may take 120 to wake its VM).

### 3.6 A stopped container is always started again

The promise: **anything superbackup stopped or paused, it resumes — if the
backup fails, if it is cancelled, if the daemon is killed, if the machine
loses power.**

- Before each stop or pause, an entry is written to a **journal** on disk
  (atomic write, fsynced): engine endpoint, container id and name, what we are
  about to do, the run id. *Before*, not after — a crash between the two must
  err on the side of a harmless extra `start`.
- The resume phase runs on every exit path of the run and clears each entry
  after the engine confirms.
- **On daemon start**, `recover()` reads the journal. Anything still listed is
  a container we left down. For each: inspect it; if it is still
  `exited`/`paused`, resume it; log an event either way; clear the entry.
  Helper containers recorded there are removed.
- Resume is safe to repeat: starting a running container is `304`, as is
  stopping a stopped one (**Measured**); unpausing one that is not paused is
  `409` (**Measured**) and treated as done.
- **We never resume a container that was not running when we found it.** The
  journal records only what we changed.
- If the user started or removed it themselves in the meantime, there is
  nothing to do and that is not an error.
- A journal that cannot be parsed is never silently discarded: every line that
  does parse is honoured, the file is kept aside, and the user is told that
  containers may have been left stopped and which run it was.

---

## 4. Getting it into kopia

### 4.1 The three shapes

**(a) Extract volumes into a real file tree** and snapshot that. Best
deduplication (see the numbers), and files could be browsed individually. It
is not viable on Windows: NTFS has no uid/gid/mode, no device nodes, is
case-insensitive (`Makefile` and `makefile` collide), reserves names (`aux`,
`con`), and forbids `:` and trailing dots. A volume extracted to NTFS and
restored is not the volume. Making it work means a sidecar of metadata and an
escaping scheme — a custom archive format. Not for v1.

**(b) Stream each tar into `kopia snapshot create <virtual path>
--stdin-file <name>`.** No staging disk at all. **Measured** (kopia 0.23.1):
the flag exists; the snapshot is a directory holding one file; it lists under
the virtual path as its source; `kopia show <root object>/<name>` streams it
back out and `kopia restore <root object>/<name> <target>` writes it as a
file. Against it:

- one snapshot per part, so a container with three volumes and an image is
  four snapshots that retention may expire independently;
- **the containers stay stopped for the whole upload**, because the copy *is*
  the upload;
- it needs a change to `KopiaCommand`, which pins the child's stdin to null;
- with a small splitter it was unexpectedly slow: **33.6 s** for the 412 MB
  below at `DYNAMIC-128K-BUZHASH` through stdin, against **4.1 s** for the
  same bytes as a file. Cause not investigated.

**(c) Stage the parts in a folder, then snapshot the folder.** One ordinary
snapshot. Retention, browsing, restore and the mirror all work as they do for
any folder. Costs local disk equal to the size of the parts.

**Decided: (c).** It reuses the mechanism `engine::protected` already has for
the keys and vault jobs (`ContentProvider::stage` → a staging folder → the
runner backs it up → `Staging`'s `Drop` removes it), it bounds downtime by
local disk speed, and it serves several destinations from one copy. (b) is the
fallback for a machine without the disk, later.

### 4.2 Deduplication, measured

A 392 MB throwaway volume: 1,500 random 128 KiB files, one 96 MiB random
"database" file, 400 text files. Tar stream: **411.8 MB**. Snapshot; then a
small, realistic change — five files rewritten, three added, two deleted, one
grown at the front, twenty 8 KiB pages overwritten across the big file, ten
logs appended to (about **1.5 MB** of real change in 62 places) — and snapshot
again. Fresh throwaway repository per row, compression off, growth measured as
bytes on disk in the repository.

| Layout | Splitter | First snapshot | Growth for the change |
|---|---|---|---|
| tar on stdin | `DYNAMIC-4M-BUZHASH` (repository default) | 411.9 MB | **257.6 MB (62.5 %)** |
| tar as a staged file | 4M (default) | 411.9 MB | 257.6 MB — identical |
| extracted file tree | 4M (default) | 410.9 MB | 102.3 MB (24.9 %) |
| tar | 1M | 411.9 MB | 202.9 MB (49 %) |
| tar as a staged file | 512K, set by **policy** | 412.0 MB | 73.1 MB (17.8 %) |
| tar as a staged file | 256K, set by policy | 412.1 MB | 14.2 MB (3.5 %) |
| tar as a staged file | **128K, set by policy** | 412.3 MB | **10.3 MB (2.5 %)** |
| tar, re-snapshotted with **no** change | 4M | — | 5.6 KB |

Read honestly:

- **An unchanged volume or image costs nothing.** Most volumes on a dev box do
  not change between two nights, and images almost never do.
- **Kopia's default splitter is the wrong size for a tar.** A change anywhere
  costs the whole chunk it lands in, and a 4 MiB average chunk turns 62 small
  edits into most of the archive. That is not specific to tar — the extracted
  tree paid 96 MB for the same twenty pages in one big file — but tar makes
  every small file part of a big one.
- **The splitter can be overridden per source by policy**, without touching
  the repository: `kopia policy set <source> --splitter=DYNAMIC-128K-BUZHASH`.
  **Measured** in a repository created with the 4M default, and with
  `--override-source` supplying a stable source identity while the physical
  staging folder changed between runs: growth 10.3 MB, the same as a
  repository created at 128K outright. The first-snapshot overhead of the
  smaller chunks was 0.1 %.

**Decided:** the staged folder is snapshotted under a stable source identity
per job, and that source gets a `DYNAMIC-128K-BUZHASH` splitter policy and
`--compression=none`. Neither touches the repository's format or other jobs.
UNVERIFIED: the first kopia version with `policy set --splitter`. It works on
0.23.1; the driver's floor is 0.17. If it is absent the backup still works and
simply deduplicates worse, so this is a capability check, not a requirement.

**Never compress a tar before kopia sees it.** A compressed stream changes
everywhere when one byte changes; it would turn the 2.5 % above into 100 %.
(The gzip inside image layers is not ours to undo, and it is stable: 2.2.)

### 4.3 The layout inside the snapshot

Stable names, so restore and browse find parts without guessing:

```
manifest.json                       the index: schema "superbackup.containers", version 1
RESTORE.txt                         how to get these back with nothing but docker and tar
containers/<key>/inspect.json       the engine's inspect document, verbatim
images/<key>.tar                    docker-archive (GET /images/{id}/get)
volumes/<key>.tar                   the volume's contents, entries rooted at "."
networks/<key>.json                 network inspect, user-defined networks only
compose/<key>/project.json          labels, original paths, what was found
compose/<key>/files/<n>-<name>      the compose files and env files, as they were
```

`<key>` is the object's name made safe for every filesystem, followed by eight
hex digits of the SHA-256 of the *original* name: `my_db-data-3fa1c2d9`.
Deterministic, so the same volume has the same file name every night (which is
what makes kopia treat it as the same file); collision-free under Windows'
case-insensitivity and reserved names; and the manifest maps every original
name to its path, so nothing depends on parsing a key.

`manifest.json` is written **last**. A staged folder without one is an
incomplete run and is never snapshotted. WSL uses the same shape with schema
`superbackup.wsl` and `distros/<key>.tar`.

**Finding a snapshot without opening it.** A list of "everything that has ever
been backed up", including containers and distributions that no longer exist,
cannot afford one `kopia show` per snapshot. So the manifest also produces a
short summary — kind, engine label, and each item's name, project and service
— that the runner stores as the snapshot's **description** and tags
(`superbackup-kind:containers`). `kopia snapshot list --json` then answers the
whole list in one call. The summary is bounded (4 KB; "and 37 more" beyond
that) and holds names only.

**Looking inside a tar.** Kopia sees `volumes/<key>.tar` as one file; it cannot
browse into it. Each part may therefore carry an optional index beside it
(`volumes/<key>.index.jsonl`: path, type, size, mode, owner, mtime, byte
offset), written while the tar is staged. Browsing reads the small index;
extracting a file still has to stream the tar from the repository up to that
file. The manifest has the field for it now; writing the index is milestone 4.

`RESTORE.txt` is plain text for the same reason the vault job writes one: the
instructions must be readable without the program. `docker load -i`, `docker
volume create`, `docker run --rm -v vol:/v -v .:/b alpine tar -C /v -xf
/b/x.tar`.

### 4.4 Staging disk

Needed, free, on the volume holding superbackup's data directory:

```
sum of volume sizes (from /system/df; unknown sizes counted as a warning)
+ sum of image sizes for images in Full mode
+ 1 % and 64 MB for tar framing and the small files
```

Checked before anything is stopped, with `platform::disk`. Short of space is a
refusal with numbers in it ("needs 7.4 GB free on C:, 3.1 GB is available"),
not a failure halfway through with the containers down.

The staging folder is created by `Staging::create` (hardened: it holds
`inspect.json` with environment secrets and whatever is in the volumes) and
removed by its `Drop`. A run that died leaves a folder the next run clears.

Staged tars are new files every run, so kopia re-hashes them every time. That
is the price of (c): local read and hash of everything, every run, at roughly
100–250 MB/s (**Measured**: 412 MB staged file → 4.1 s at 128K into a local
repository). Upload is only what changed.

---

## 5. Restore

Restore is a **plan** first: computed from the manifest and the engine's
current state, shown to the user with every conflict, and only then executed.
Nothing destructive is in a plan unless the user chose "replace", and each
destructive step is marked so the GUI can require the strong confirmation.

### 5.1 Parts

**Volume.** `POST /volumes/create` (name, driver, driver options, labels);
create a never-started helper with the volume mounted read-write; `PUT
/containers/{helper}/archive?path=/superbackup/volume` with the tar as the
body; remove the helper. **Measured on Kiri:** restoring the test volume this
way reproduced every file's content, owner, mode and mtime; see the table in
2.3 for what did not survive (device nodes, FIFOs, directory mtimes). Kiri
accepts tar, gzip and zstd bodies and streams them at any size (**Read**).

**Image.** `POST /images/load` with the tar as the body; read the JSON-lines
reply for what was loaded (2.2). Skipped when an image with the same id is
already present. Reference-only images are pulled by digest, which needs the
network and the registry's credentials — the engine's, not ours.

**Container.** A create request rebuilt from the saved inspect document (2.1),
`POST /containers/create?name=…`, then connect additional networks, then
optionally start. Never started automatically in "as new" mode unless asked.

**Network.** Created if missing (2.6).

**Compose project.** Files are written back to a folder the user picks
(default: the original working directory if it is empty or absent); volumes
are restored under their original names — compose names them
`<project>_<volume>`, and they carry the `com.docker.compose.project` and
`.volume` labels compose looks for, which we restore — and then `docker
compose -p <project> --project-directory <dir> -f <files> up -d` is offered as
a command, run through the CLI. Compose recreates the containers itself; we do
not also recreate them from inspect documents.

### 5.2 "As new" and "replace"

**As new** (default). Nothing existing is touched. Every restored object gets
its original name if that is free, or the name plus a suffix (`-restored`,
then `-restored-2`). Published host ports that are already in use are a conflict
the user resolves one of two ways: the container is created with its ports as
they were and **left stopped** (the default — nothing is silently changed), or
the clashing ports are remapped to ones the user names.

**Replace.** The existing container is stopped and removed and the existing
volume is **deleted** and recreated. Each of those is a step marked
destructive; the plan is not executable without the user confirming, and the
executor (not this module) should take a safety backup of the volume first
unless told not to. (As built, 8.15: it copies the volume to a file.)

### 5.3 Conflicts the plan detects

| Conflict | Detected from | As new | Replace |
|---|---|---|---|
| Container name in use | container list | suffix | remove existing (destructive) |
| Volume name in use | volume list | suffix, and the container's mount is rewritten | remove existing (destructive) |
| Host port bound by another container | `Ports[].PublicPort` of running containers | leave the new container stopped, or remap | no conflict when the holder is the container being replaced |
| Network missing | network list | create from saved config | same |
| Network exists with another subnet | network inspect | use the existing one, warn | same |
| Image tag now points at a different image | image list | **do not load** (loading moves the tag); warn; the user decides | load |
| Image in reference-only mode, not present | image list | pull step | same |
| Volume referred to by a container that is not being replaced | container list (running or not) | n/a (new name) | **blocked**: the engine will not delete a volume a container refers to, and unpacking over what is there leaves stale files behind. Restore it under a new name, or include that container in the restore |
| Engine OS/architecture differs from the backup | `/version` | warn: images may not run | same |

A port held by a *non-container* process cannot be seen from the API; the
start simply fails with the engine's message. Stated, not solved.

### 5.4 Partial restores

- **Volumes only** — into new names; or, with Replace, in place of an existing
  volume that no container refers to (it is removed and made again, never
  unpacked over — see the table above).
- **One part to a file** — hand the user `volumes/<key>.tar` or
  `images/<key>.tar` in a folder they choose. This is the existing "restore a
  file from a snapshot" path, unchanged.
- **Files out of a volume** — extract the tar to a folder. On Windows this
  loses ownership and modes and may fail on names NTFS cannot hold; fine for
  "I need that one SQL file", wrong for anything else, and the UI says which.

---

## 6. WSL

### 6.1 Enumerating

Two sources, combined:

**`wsl.exe --list --verbose`.** **Measured:** UTF-16LE when piped, no BOM,
CRLF, a `*` in the first column marking the default; with `WSL_UTF8=1` in the
environment the same text arrives as UTF-8 (WSL ≥ 0.64, **Read**). The
headers were `NAME STATE VERSION` in English on this Swedish-language
installation, and WSL's source keeps them as untranslated literals — but the
inbox `wsl.exe` on older Windows is another program, so the parser goes by
shape, not by words: skip the first non-empty line; in each other line an
optional `*`, then the name, then a state word, then a version number, the
last two taken from the right. It decodes UTF-16LE or UTF-8 by inspection and
tolerates a BOM and stray NULs.

**The registry**, `HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss`.
**Measured** here: a `DefaultDistribution` GUID, and per `{GUID}` subkey
`DistributionName`, `BasePath`, `VhdFileName` (`ext4.vhdx`), `Version` (2),
`State` (1 = installed), `Flags` (`0xf`), `DefaultUid`, and on recent WSL
`Flavor` (`ubuntu`), `OsVersion` (`24.04`), `Modern`, `RunOOBE`. This gives
what the listing does not: where the disk is and so its **size on disk**
(`BasePath\VhdFileName`), the default user id, and the distribution's flavour
without starting it.

Size on disk is the vhdx file's size, which is an *upper bound* on an export:
a vhdx does not shrink when files are deleted. The real figure needs the
distribution running (`df` inside it). The UI shows the vhdx size, labelled
"up to".

### 6.2 Engine and utility distributions

Hidden by default, and **never exported**:

| Name | Whose |
|---|---|
| `docker-desktop`, `docker-desktop-data` | Docker Desktop |
| `kiri`, `kiri-*` | Kiri (**Read**: it imports `kiri`, or adopts an `Ubuntu*`) |
| `rancher-desktop`, `rancher-desktop-data` | Rancher Desktop |
| `podman-machine-*` | Podman |

This matters beyond tidiness: **exporting a distribution terminates it** (6.3),
so exporting `kiri` would take down the engine and every container in it. On
this machine the list is `Ubuntu`, `docker-desktop`, `proxyman-dev`, `kiri`,
`dev-ubuntu`, `test-ubuntu`; two of the six are engines.

Kiri can also be told to live inside an ordinary `Ubuntu*` distribution. Its
container rows carry `KiriWslDistro`, so a distribution named there is
classified as an engine host whatever it is called.

### 6.3 Export

`wsl.exe --export <Distro> <FileName> [--format <tar|tar.gz|tar.xz|vhd>]`.

**Read** from `wsl --help` on this machine (2.6.2): exactly that, with "the
file name can be `-` for stdout". `--vhd` is still accepted but no longer
listed. `--format` and gzip arrived in 2.4.4, xz in 2.5.1 (release notes); on
older versions only plain tar, and `--vhd`, exist.

**It was not run here**, by rule: an export of a real distribution takes
minutes and — as it turns out — kills its sessions. What follows is **Read**
from WSL's source at tag 2.6.3 (`LxssUserSession.cpp`, `WslCoreVm.cpp`,
`src/linux/init/main.cpp`).

- **Export does not require a stopped distribution. It stops it itself.**
  `ExportDistribution` calls `_ConversionBegin`, which calls
  `_TerminateInstanceInternal` with force — for tar and vhd alike, WSL 1 and
  2. Every shell, editor server and dev server in that distribution dies. The
  distribution is locked ("Exporting") until it finishes.
- The tar is made by `bsdtar` in WSL's own system distribution, against the
  distribution's disk mounted for the purpose: `-c --one-file-system --xattrs
  --numeric-owner`. So xattrs and numeric ownership **are** kept, hard links
  are kept (bsdtar's default), and sparse files are expanded. The
  distribution's own init does not run.
- WSL 1 uses a different bsdtar with `--xattrs` and no `--numeric-owner`.
- `--format vhd` copies the whole vhdx byte for byte, after the same forced
  stop. Its size is the vhdx's size, not the data's.
- Streaming to stdout works for every format by the source; in practice with
  `vhd` — UNVERIFIED.

**Speed and size** — UNVERIFIED, nobody publishes numbers. The tar is about the
size of the files in the distribution; a development Ubuntu with toolchains
and a few checkouts is typically 10–40 GB. The path is a tar inside a VM
relayed over a socket; expect about what a volume copy does here (hundreds of
MB/s on NVMe), so **minutes, not seconds**, with the distribution down
throughout.

**Deduplication between daily exports.** A tar stream again, so section 4.2
applies directly: unchanged regions cost nothing, each changed region costs
one chunk, and a distribution that has had `apt upgrade` or a build run in it
has changes scattered everywhere. With the 128K splitter policy this is good;
with the repository default it would re-upload a large fraction every day.
UNVERIFIED on a real export — the measurement in 4.2 is of a volume tar, and
bsdtar's ordering of a whole root filesystem may behave differently.

**Why not copy `ext4.vhdx`.** It needs the distribution *and* the VM off; a
live vhdx is locked or inconsistent. It is the size of the disk, not the data.
And ext4 scatters small metadata writes (journal, bitmaps, inode tables)
across the image, which is the worst case for the chunk-per-change arithmetic
above. It restores fastest (`--import-in-place`), which is its only merit.

**The two lighter alternatives**, for people who do not want a distribution
killed every night:

- **`tar` inside the distribution**, streamed out: `wsl.exe -d <Distro> -u
  root -e tar --numeric-owner --xattrs --one-file-system -C / -cf - <paths>`.
  Does not terminate anything (it *starts* the distribution if it is stopped).
  Keeps ownership, modes, xattrs, hard links. Live, so not point-in-time. Note
  `-e`, not `--`: after `--` wsl.exe hands the rest to the login shell, which
  expands `$` and quotes (**Read**, a comment in Kiri's `wslsync.rs`). With
  `<paths>` = `.` this is a whole-system backup without the downtime;
  restorable with `--import` like an export. UNVERIFIED: not run here.
- **Folders through `\\wsl.localhost\<Distro>\…`** as an ordinary folder job.
  9P: slow on many small files, and Windows sees no owners or modes. The
  result is a copy of documents, **not** something a system can be restored
  from. Fine for `~/projects`; the UI must not call it a WSL backup.

**Recommended.** Default mode **"Full export"**: `wsl --export … --format tar`
to the staging folder, with the pre-flight and the warning it deserves — "this
closes everything running in <name> for the duration" — and a per-job choice
of what to do when it is running: *skip this run* (default for scheduled
runs), or *export anyway*. Advanced mode **"Live archive"**: tar from inside,
no downtime, whole system or chosen folders. Folders over 9P stay a folder
job.

Staging for a full export is the size of the distribution, which is the one
place streaming into kopia's stdin (4.1 (b)) earns its complexity: there is
nothing to keep stopped once the export has begun, and 40 GB of free disk is a
lot to ask. Milestone 5 should start with staging and add streaming as the
low-disk option.

### 6.4 Restore

`wsl.exe --import <NewName> <InstallDir> <File|-> [--version 2] [--vhd]`, and
`wsl.exe --import-in-place <NewName> <File.vhdx>`. **Read** from `--help` here.
Import auto-detects gzip and xz; a name in use is refused
(`ERROR_ALREADY_EXISTS`); the tar must contain `/etc` or `/bin/sh` (≥ 2.5.7).

**As new** (default): import under a new name into a new folder
(`%LOCALAPPDATA%\superbackup\wsl\<name>` unless the user picks one). Touches
nothing.

**Replace**: `--unregister` the existing distribution, then import under the
old name. **Unregister deletes the vhdx** (**Read**: `DeleteFileW` on the
disk). There is no undo. So: the strongest confirmation the GUI has — typing
the distribution's name — and a **safety export of the current one first**, by
default, into the same repository, before anything is unregistered. If the
import then fails, the safety export is what the error message points at.

**The default user.** An import always comes back with root as the default
user: the registration is created with uid 0, and the registry's `DefaultUid`
is not in a tar (**Read**). Three cases:

1. `/etc/wsl.conf` in the tar has `[user] default=<name>` — WSL applies it at
   every start. Nothing to do.
2. WSL ≥ 2.4.4: `wsl.exe --manage <Distro> --set-default-user <name>`. It
   starts the distribution, resolves the name with `id -u`, writes the
   registry, and stops it again (**Read**).
3. Older: append the `[user]` section to `/etc/wsl.conf` inside the imported
   distribution.

The backup records the old `DefaultUid` from the registry and resolves it to a
name at backup time when the distribution is running (`getent passwd <uid>`);
when it is not, the uid is recorded and the name is resolved after import.

**systemd distributions.** Nothing special: `[boot] systemd=true` is in
`/etc/wsl.conf` and travels with the tar. The forced stop before an export is
a clean `systemctl poweroff` from 2.6.2 on (**Read**), and a hard stop before
— UNVERIFIED.

**A restored distribution is not a clone of the registration.** Its Start-menu
shortcut, Windows Terminal profile, `Flags` and the first-run experience are
not restored. `--import` does not re-run the distribution's OOBE (**Read**),
which is what you want from a backup.

### 6.5 Name validation

A distribution name reaches a command line, so it is held to WSL's own rule —
`^[a-zA-Z0-9._-]{1,255}$` (**Read**, `s_ValidateDistroName`) — minus a leading
dash, minus `.` and `..`, minus the reserved name `Legacy`. Anything else is
refused before an argv is built. Names are passed as separate arguments to
`CreateProcess`, never through a shell.

### 6.6 Version capabilities

| Capability | Since |
|---|---|
| `--export`, `--import`, tar | every version, including the inbox one |
| `--vhd` on import and export; `--import-in-place` | 0.58 |
| `WSL_UTF8=1` | 0.64 |
| `--manage <d> --set-sparse` | 2.0.0 |
| `--manage <d> --move` | 2.3.11 |
| `--export --format tar.gz`, `--manage <d> --set-default-user` | 2.4.4 |
| `--export --format tar.xz`, `--manage <d> --resize` | 2.5.1 |

From release notes. The inbox `wsl.exe` has no `--version` at all; failing to
parse one is treated as "inbox, assume the minimum".

---

## 7. Terminal

The terminal panel spawns a local process in a ConPTY (a PTY elsewhere). So
"open terminal" needs no new transport: it is a local process whose job is to
attach to the container.

**Container:**

```
docker --context <ctx> exec -it <container id> sh -c "command -v bash >/dev/null 2>&1 && exec bash; exec sh"
```

- One exec, not two probes. `sh` picks bash when the image has it and falls
  back to itself — the same trick Kiri's own "open terminal" uses (**Read**,
  `kiri-win/src/detail.rs`). An image with no shell at all (distroless) fails
  with the engine's own message in the terminal, which is the right place for
  it; the GUI can additionally grey the button when an exec probe says so.
- `--context <name>` when the engine was found through a context; otherwise
  `--host <endpoint>`. The container is addressed by **id**, validated as
  12–64 hex digits, so nothing user-typed is on the command line.
- Windows containers (`Ostype: windows` from `/_ping`): `cmd.exe` instead of
  the `sh -c` tail. UNVERIFIED — no Windows engine here.
- It needs the `docker` CLI. If `which docker` finds none, "open terminal" is
  disabled with a reason. Doing the exec over the API (an HTTP upgrade to a
  raw stream, resize calls) is possible later and removes the dependency; it
  is not worth it for v1.

**WSL:** `wsl.exe -d <name> --cd ~` (optionally `-u <user>`), name validated as
in 6.5.

**What the terminal engineers need to expose:** one entry point that opens a
tab from a ready-made command instead of a shell profile —

```rust
pub struct TerminalCommand { pub program: OsString, pub args: Vec<OsString>, pub title: String }
```

— spawned directly, **no shell in between**, in the PTY, with the tab titled
`title` and closed (or marked "exited") when the process ends.

**What this module provides:** `containers::term::container_shell(..)` and
`containers::term::wsl_shell(..)`, which validate their inputs and return
exactly that (`program`, `args`, `title`), or an error a person can read. They
build an argv, never a command string.

---

## 8. Integration plan

For the files this branch does not touch.

### 8.1 `model.rs`

`JobContent` is a `Copy` enum of unit variants, and a lot of code matches on
it. Keep it that way: add two unit variants and put the details beside them on
`Job`, optional and defaulted, so existing configs load unchanged.

```rust
pub enum JobContent { Files, Keys, Vault, Containers, Wsl }

pub struct Job {
    // …
    #[serde(default)] pub containers: Option<ContainerSource>,
    #[serde(default)] pub wsl: Option<WslSource>,
}

pub struct ContainerSource {
    pub engine: EngineRef,                 // { endpoint: String, context: Option<String>, label: String }
    pub select: Vec<ContainerSelector>,    // Name(String) | ComposeProject(String) | Label(String) | All
    pub images: ImageMode,                 // Full | ReferenceOnly | None
    pub volumes: VolumeMode,               // All | Only(Vec<String>) | None
    pub extra_volumes: Vec<String>,        // volumes with no selected container
    pub consistency: Consistency,          // Stop | Pause | Live
    pub always_stop_databases: bool,       // default true
    pub grouping: Grouping,                // SharedVolumes (default) | ComposeProject
    pub stop_timeout_secs: u32,            // default 30; a container's own StopTimeout wins
    pub include_compose_files: bool,
    pub overrides: BTreeMap<String, ContainerOverride>,   // per container name:
                                           // image, volumes, consistency — each optional
}

pub struct WslSource {
    pub distro: String,
    pub mode: WslMode,                     // FullExport | LiveArchive { paths: Vec<String> }
    pub when_running: WhenRunning,         // Skip | ExportAnyway
}
```

Selectors are by **name**, not id: ids change on every `compose up`. A
selector that matches nothing at run time is a warning on the run, and a run
whose selection is entirely empty is a failure ("none of the containers this
job backs up exist any more"), never a silent empty snapshot.

`containers::plan` already defines `ImageMode`, `VolumeMode` and `Consistency`
with serde; `model.rs` should re-export those rather than declare twins.

### 8.2 Executor phases

A containers job is a prepared job (`JobContent::is_prepared`), so it enters
through `Runner::stage_content`. The provider's `stage` for it does:

1. **Preflight.** Connect; list; resolve selectors; `plan::plan_backup`; check
   staging space; refuse a mirror destination (8.6).
2. **Record.** Inspect documents, networks, compose files → staging.
3. **Export images.** Running containers are untouched so far.
4. **Quiesce.** For each target in plan order: journal, then stop/pause.
5. **Copy volumes.** Helper per volume → `volumes/<key>.tar`.
6. **Resume.** Start/unpause in plan order; clear the journal. **Runs even
   when 4 or 5 failed or the run was cancelled.**
7. **Write `manifest.json`.**

and then returns to the runner, which snapshots the folder to each destination
with containers already running again.

Three things the runner needs that it does not have:

- a **stable source identity** for the staged folder. Today the staging path
  contains the run id, so every run is a new kopia source with no history.
  Either stage at `staging/containers-<job id>/`, or pass `--override-source`
  (**Measured**: works, and policies follow it). The second is cleaner and
  would fix the same latent issue for the keys and vault jobs.
- the **splitter policy**: `KopiaDriver::set_source_policy(source,
  splitter, compression)` → `kopia policy set <source> --splitter=… --compression=none`,
  applied before the first snapshot of that source.
- **cancellation that still resumes.** A cancel during phase 4 or 5 must run
  phase 6 before the run reports cancelled.

Phase names are reported as progress (8.4).

### 8.3 IPC

All replies are JSON; none carries environment values, command lines beyond a
truncated display string, or log content outside `containers.logs`.

| Request | Params | Reply |
|---|---|---|
| `containers.engines` | — | `[{ endpoint, context?, label, source, status: ok\|unreachable\|unsupported, reason?, version?, api_version?, os?, arch? }]` |
| `containers.list` | `engine` | `{ containers: [{ id, name, image, image_id, state, status, created, ports: [..], project?, service?, mounts: [{kind, name?, destination, rw}], database?: kind }], projects: [{ name, working_dir?, services: [..], container_ids: [..] }] }` |
| `containers.inspect` | `engine`, `id` | the summary above plus networks, restart policy, labels' *keys*, env var *names* |
| `containers.volumes` | `engine` | `[{ name, driver, size?, used_by: [names], labels }]` |
| `containers.images` | `engine` | `[{ id, refs, size, shared_size?, pullable: bool, used_by: [names] }]` |
| `containers.sizes` | `engine` | the `/system/df` numbers; slow, so separate and cached |
| `containers.start` / `.stop` / `.restart` / `.pause` / `.unpause` | `engine`, `id`, `timeout_secs?` | `{ state }` |
| `containers.logs` | `engine`, `id`, `tail`, `follow` | a stream of `{ stream: stdout\|stderr, line, time? }` events until closed |
| `containers.terminal` | `engine`, `id` | `{ program, args, title }` for the terminal panel |
| `containers.backup_plan` | a `ContainerSource` | `{ steps: [..], quiesce: [{ container, action, order }], staging_bytes, repository_bytes_estimate, downtime_estimate_secs, warnings: [..] }` |
| `containers.restore_plan` | `snapshot`, options | `{ steps: [..], conflicts: [..], destructive: bool }` |
| `wsl.list` | — | `[{ name, state, version, default: bool, kind: user\|engine, flavor?, os_version?, disk_path?, disk_bytes?, default_uid? }]` |
| `wsl.terminal` | `name` | `{ program, args, title }` |
| `wsl.capabilities` | — | `{ version?, export_formats: [..], set_default_user: bool, utf8: bool }` |

Start/stop from the GUI are the user's own action on their own container and
go straight through; they are **not** journalled (the journal is only for
stops the *backup* made).

The table above is the design. What the protocol carries today is in
[8.9](#89-milestone-2-as-built).

### 8.4 Events

- `containers.changed { engine }` — coalesced from the engine's `/events`
  stream (**Measured** shape: `{Type, Action, Actor:{ID, Attributes}, time,
  timeNano}` as JSON lines), at most once per 500 ms; the GUI re-lists. Kiri's
  own UI does this plus a 30 s re-list as a safety net (**Read**); do the same.
  A subscription is only held while a window showing containers is open.
- `job.phase { run, phase, detail }` for `preflight`, `images`, `quiesce`,
  `volumes`, `resume`, with byte progress for the two copying phases.
- `containers.resumed { container, reason: after_backup\|after_failure\|recovered_on_start }`
  and `containers.left_stopped { container, error }` — the second is an
  attention-level notification.

### 8.5 Doctor

- Docker engine: which endpoints were found, which answer, API version, and
  why any were refused.
- Docker CLI present (needed for terminals and compose restore).
- Running as a service account that cannot see the user's engine or WSL (1.5).
- WSL: version, and whether `--format` / `--set-default-user` exist.
- Journal: empty, or "N containers were left stopped by a run that did not
  finish" with a fix action.
- Kopia: `policy set --splitter` available.

### 8.6 Privacy and compliance documents

`docs/compliance/PRIVACY.md` lists every endpoint the binary talks to. Add,
under local endpoints:

- the Docker Engine socket or pipe the user selected — local IPC, no network;
- `wsl.exe`, as a child process;
- registry *reads* under `HKCU\…\Lxss`.

and say that container backups never contact a registry themselves: a
reference-only restore asks the *engine* to pull.

Two things belong in "what is readable at your destination":

- A container backup includes `inspect.json`, which contains the container's
  environment variables, and may include `.env` files. In an encrypted
  repository that is fine. **A folder-mirror destination is not encrypted**,
  so a containers job must refuse a mirror destination outright, at
  validation time — not warn.
- Volume contents are whatever the application stored.

`docs/compliance/THIRD_PARTY.md`: add `hyper`, `hyper-util`,
`http-body-util`, `bytes` to "notable direct dependencies" (already present
transitively; MIT). No Kiri code was copied — its source was read to learn how
its engine behaves, and the one idea taken from it (letting `sh` choose bash)
is a one-line shell idiom — so there is nothing to attribute. Regenerate the
SBOM (1.4).

`THREAT_MODEL.md`: the engine socket is root-equivalent on the engine's host.
superbackup already runs as the user who owns it, so this grants nothing new,
but the daemon now *uses* it: an IPC client that can call `containers.stop`
can stop the user's containers. Those requests need the same authentication
tier as starting a job, not the read-only tier.

### 8.7 What the UX should surface

- **Before a backup:** how much staging disk it needs and whether it is there;
  which containers will stop and for roughly how long; every warning from the
  plan (shared volumes, bind mounts not included, large writable layers,
  images forced to full copy).
- **Estimates.** Downtime ≈ stop time (up to the timeout per container that
  ignores SIGTERM, otherwise about a second) + volume bytes ÷ local copy speed
  + a few seconds to start. **Measured here:** 412 MB of volume to local disk
  in 1.0 s (NVMe), so the 3.3 GB of volumes on this machine is on the order of
  ten seconds. Assume 100–150 MB/s on an ordinary SSD under load when
  estimating; show a range, not a number.
- **Sizes on this machine**, as a realistic dev box: 9 containers, 14 volumes
  totalling about 3.4 GB (largest 1.1 GB), 11 images with 3.8 GB of unique
  layers. A first full backup stages roughly 8 GB and uploads about 7; a
  nightly one after that uploads megabytes unless images were rebuilt.

**The three questions, answered plainly.**

1. *Can a volume be copied while its container runs?* Yes — the copy works
   whether the container is running, paused or stopped (**Measured**). What
   you give up is consistency: a file being written during the copy may be
   torn. Default is a brief stop; "pause" and "live" are options.
2. *Must a WSL distribution be stopped to export it?* You do not have to stop
   it — `wsl --export` **stops it for you**, forcibly, and everything running
   in it ends (**Read** from WSL's source; not run here). A full export always
   means downtime for that distribution. The live alternative is a tar taken
   from inside it.
3. *How big and how slow?* Containers: seconds to a couple of minutes of
   downtime, single-digit gigabytes of temporary disk, on a typical dev box. A
   WSL distribution: its whole used size in temporary disk (commonly 10–40
   GB) and minutes of downtime per export — UNVERIFIED, estimated.

### 8.8 Milestones

1. **Core module** — this branch. Discovery, client, planner, manifest,
   journal, WSL parsing and argv builders, terminal argv. No wiring.
2. **Read-only wiring.** *Built — see [8.9](#89-milestone-2-as-built) for
   everything below the window and [8.11](#811-the-window-as-built) for the
   window.* `containers.engines/list/inspect/volumes/images`,
   `wsl.list`, the events subscription, doctor checks, the two list screens,
   and start/stop/restart/logs. "Open terminal" once the terminal panel has
   its open-with-argv entry point. Nothing here can lose data.
3. **Backup.** *Built, with whole-distribution WSL export brought forward
   from 5 — see [8.10](#810-milestone-3-as-built).* `model.rs` additions, the
   `ContentProvider` for containers,
   the journal recovery call at daemon start, stable source identity and
   splitter policy in the kopia driver, `containers.backup_plan`, the
   mirror-destination refusal, PRIVACY/THREAT_MODEL updates, SBOM.
4. **Restore, as new.** *Built below the window, with replace and with WSL
   import brought forward from 5 — see
   [8.13](#813-milestone-4-restore-as-built). The window does not offer it
   yet.* Volumes, images, containers, networks;
   `containers.restore_plan`; partial restores. Then "replace", behind the
   strong confirmation and a safety backup.
5. **WSL backup and restore.** Full export with staging; import as new; the
   default-user fix-up; replace with the safety export. Then live archive, and
   streaming into kopia for machines without the disk.
6. **Refinements.** Compose restore through the CLI; database dump hooks;
   health-aware start ordering; writable-layer capture; an exact (GNU tar)
   volume mode; TLS contexts.

### 8.9 Milestone 2 as built

Everything below the window. Run against the pretend engine in
`crates/core/tests/containers_support/`, and — reading only, plus one
throwaway container — against Kiri 27.5.1 and WSL 2.6.2 on this machine
(`crates/app/tests/daemon_containers.rs`, the ignored tests under
`on_the_real_machine`).

**Requests.** `PROTOCOL_VERSION` is unchanged: every one is an addition.

| Request | Params | Reply |
|---|---|---|
| `containers.engines` | — | `{ engines: [{ endpoint, context?, label, description?, product, product_label, source, current, status, reason?, version?, api_version?, os?, arch?, same_as? }], notes: [..], docker_cli, service_account }` |
| `containers.list` | `engine?` | `{ engine, containers: [{ id, name, image, image_id, command, state, status, created, ports, project?, service?, mounts, networks, database? }], projects: [{ name, working_dir?, config_files, services, container_ids, running }], truncated }` |
| `containers.inspect` | `engine?`, `id` | `{ engine, container: { ..the row.., platform?, running, paused, started_at?, restart_policy?, auto_remove, tty, stop_timeout_secs?, networks: [{ name, ip_address?, aliases }], network_mode?, label_keys, env: [{ name, secret_like }], size_rw? } }` |
| `containers.volumes` | `engine?` | `{ engine, volumes: [{ name, driver, anonymous, project?, label_keys, created_at?, size?, used_by }], sizes_measured_at?, truncated }` |
| `containers.images` | `engine?` | `{ engine, images: [{ id, refs, size, shared_size?, pullable, used_by }], truncated }` |
| `containers.networks` | `engine?` | `{ engine, networks: [{ id, name, driver, scope?, builtin, subnets, project?, containers }], truncated }` |
| `containers.sizes` | `engine?`, `refresh?` | `{ engine, measuring, measured_at?, sizes?: { layers_size?, volumes: [{ name, size? }], containers: [{ id, size_rw?, size_root_fs? }] }, error?, truncated }` |
| `containers.start` | `engine?`, `id` | `{ engine, id, name, action, changed, state }` |
| `containers.stop`, `containers.restart` | `engine?`, `id`, `timeout_secs?` | the same |
| `containers.logs` | `engine?`, `id`, `tail?`, `timestamps?` | `{ engine, id, name, lines: [{ stream: stdout\|stderr\|terminal, time?, text }], truncated }` |
| `containers.terminal` | `engine?`, `id` | `{ title, argv: [..], cwd? }` |
| `wsl.list` | — | `{ availability: ok\|not_installed\|service_account\|not_windows\|failed, reason?, version?, kernel?, capabilities?: { export_formats, set_default_user, utf8 }, distros: [{ name, state, state_text?, version?, default, kind: user\|engine, managed_by?, flavor?, os_version?, disk_path?, disk_bytes?, default_uid?, name_usable }], truncated }` |
| `wsl.terminal` | `name`, `user?` | `{ title, argv: [..], cwd? }` |

**Where this departs from 8.3, and why.**

- *`engine` is optional and is never an address.* Omitted, it is the engine
  the `docker` command would use. Given, it is matched against the endpoint,
  context and label of the engines discovery found; a string that matches none
  is refused. A daemon that may be running elevated must not be something a
  client can point at a socket.
- *An engine's status has five values*, `ok | not_running |
  permission_denied | unsupported | error`, not three. "Not running" and
  "refused you" need different words on screen, and the second is what a
  service account sees.
- *`same_as`.* Kiri serves both its own pipe and `docker_engine`
  (**Measured**); Docker Desktop and Rancher Desktop are believed to do the
  like (**UNVERIFIED**). Discovery lists each address, so one engine appeared
  twice. Each engine is asked for the `ID` in `/info`, and a later entry with
  the same id carries the earlier one's endpoint. A window should fold them.
- *`containers.networks` is new.* 8.3 has no request for them and section 2.6
  needs them shown.
- *`containers.volumes` has `label_keys` and `project`, not `labels`.* A
  volume's label values are as much the user's as a container's.
- *`containers.sizes` answers at once.* It returns the last measurement and
  `measuring: true` while the engine walks its volumes, and announces the
  result with `containers.changed`. `/system/df` can take minutes on a
  machine with large volumes (**UNVERIFIED** here: it was quick on this one);
  no request should be held that long.
- *There is no `.pause` or `.unpause`.* Milestone 2's own list in 8.8 is
  start, stop, restart and logs. Pausing is what the backup does (3.1), and
  comes with it.
- *`containers.logs` is a tail, with no `follow`.* The protocol's streaming is
  one subscription per connection, carrying events; a second kind of stream
  on it could not be added cleanly. A window that wants a live log asks for
  the tail again when `containers.changed` arrives or on a timer of its own
  while the log is on screen.
- *`containers.terminal` returns `{ title, argv, cwd? }`*, the three
  arguments of the terminal panel's `open_with_argv`, not `{ program, args,
  title }`.
- *`wsl.capabilities` is part of `wsl.list`.* Both come from the same two
  `wsl.exe` calls; a second request would run them again.
- *Start, stop and restart are recorded.* 8.3 says they are not journalled,
  and they are not: the journal is the backup's. They do add one line to the
  activity log each time something changed — `containers.started`,
  `.stopped`, `.restarted`, with the container's name and short id — because
  a request that can take something of the user's down, sent by any process
  that can reach the endpoint, should leave a trace the user can read.
- *A stop reports `state: removed`* for a container created with `--rm`,
  which its engine deletes when it stops.
- *`containers.backup_plan` and `containers.restore_plan`* belong to
  milestones 3 and 4.

**What crosses.** The wire types are built field by field in
`crates/core/src/containers/view.rs`; nothing is forwarded. Environment
variables cross as names with a `secret_like` flag, labels as keys. The
command line is cut to 96 characters after the redaction pass, with the word
after a secret-looking flag masked. A volume's path on the engine's disk does
not cross. Log text crosses only in `containers.logs`, redacted, and is never
logged or put in an event.

This is at odds with `design/redesign/sections/SECTIONS_SPEC.md` §5.2, which
draws an "eye" that reveals an environment variable's value. There is no
request that would serve it. If it is wanted it needs a request of its own,
with the treatment `vault.export_keys` gets, and not a field on
`containers.inspect`.

**Events (8.4).** `containers.changed` is delivered as an ordinary event of
that kind, with the engine's endpoint in `fields.engine`, on a topic of its
own, `containers`, which a client must ask for: it is not among the default
topics, it is never written to `events.ndjson`, and it is not in the recent
events a new subscriber is sent. It was not made a new variant of the stream
item because every client matches that type exhaustively.

Cadence, and what an idle machine costs:

- With no subscriber to `containers`, nothing: no connection to an engine and
  no timer. The watcher sleeps on a notification.
- With one, the daemon holds one `/events` connection per engine found. An
  engine with nothing happening sends nothing down it.
- Changes are announced at the leading edge and then at most once per 500 ms
  per engine.
- An engine that goes away is announced once and tried again every 5 s;
  coming back is announced too. Where the engines are is looked up again
  every 30 s, so that one installed or switched to meanwhile is found.
- When the last subscriber leaves, the connections are closed.

The 30 s safety re-list of 8.4 is left to the window, which knows whether the
list is on screen. An engine reachable at two addresses is followed at each,
and announces twice; the window keys its refresh on `same_as`.

`job.phase`, `containers.resumed` and `containers.left_stopped` belong to
milestone 3.

**Doctor (8.5).** None of these can fail a run.

| Check | States |
|---|---|
| `containers.account` | Present only for a service account, as a warning: what cannot be seen from there, and how to run as the user |
| `containers.engine` | Skipped, when no engine was found at all |
| `containers.engine.N` | One per engine found. Pass with product, version, API version, address, whether it is the one `docker` uses, and `same_as`. Skipped when it is not running. Warning with the reason when it refuses or is unsupported |
| `containers.discovery` | Warning, only when Docker's configuration could not be read cleanly |
| `containers.docker_cli` | Pass; a warning when an engine answers and there is no `docker` to open a terminal with; skipped when none answers |
| `wsl.present` | Windows only. Pass with version, kernel and count; skipped when not installed; warning for a service account or a `wsl.exe` that failed |
| `wsl.version` | Pass when compressed export and `--set-default-user` exist; otherwise a warning that names `wsl --update` |

The journal and splitter checks of 8.5 belong to milestone 3.

**Command line.** `superbackup containers engines | list | projects |
inspect | volumes | images | networks | sizes | start | stop | restart | logs
| terminal` and `superbackup wsl list | terminal`. `start`, `stop` and
`restart` raise the client's own wait to cover the daemon's 100 s, because a
stop with a 60 s grace period outlasts the 30 s a request is given by default.
**A window sending these requests must do the same.**

**Compliance documents (8.6).** PRIVACY.md and THREAT_MODEL.md have what
8.6 asks for as far as milestone 2 reaches. THIRD_PARTY.md lists `hyper` and
`hyper-util`, not the four crates 8.6 names: those two are what
`crates/core/Cargo.toml` declares, and `http-body-util` and `bytes` stayed
transitive. This milestone added no dependency, so the SBOM is unchanged.

**For milestone 3.**

- The daemon's engine access is `daemon::containers::Containers`. It owns
  discovery, the client per engine, the id rule and the watcher; a backup
  should take its engine from there and not discover again.
- The `Host` trait (`containers/host.rs`) is the seam every test uses. A
  test daemon gets `NoHost` unless it installs one, so no test reaches this
  machine's engine by accident.
- `run_read_only` refuses a `WslCommand` not marked read-only. Export and
  import need a second, separately named entry point; they should not be made
  to pass through this one.
- The stop the backup makes must go through the journal (3.6). The stop a
  user asks for does not, and the two must stay distinguishable in the
  activity log.
- The mirror-destination refusal and the "readable at your destination"
  entries of 8.6 are not written yet: nothing is backed up, so there is
  nothing at a destination. PRIVACY.md says so in as many words and must be
  changed when that stops being true.

All five are answered in [8.10](#810-milestone-3-as-built).

### 8.10 Milestone 3 as built

Backing up, without restoring. Containers jobs, and — brought forward from
milestone 5 — whole-distribution WSL export, because the journal, the staging
path and the refusal rules are the same work.

**How it was tested, so that nothing below is read as more than it is.**
Everything ran on Windows against the pretend engine
(`crates/core/tests/containers_support/`), the `Host` seam's pretend machine
and the scripted stand-in for kopia. **No real `wsl --export` has been run by
this code or by its tests; no test starts a `wsl.exe` process.** No real
kopia repository was written through a containers job: the machine this was
built on has no kopia on `PATH`, so the numbers in 4.2 remain the only
measurement, and they were made with kopia directly. Nothing here was run on
Linux or macOS.

One test meets a real engine, and is `#[ignore]`d
(`crates/core/tests/containers_backup_real.rs`). On Kiri 27.5.1 it created a
volume and a container named `sbtest-…` from the local `alpine` image, ran
the executor over them — stop, a never-started helper with the volume
mounted read-only, the archive, removal of the helper, start — and found the
file the container had written in `volumes/<key>.tar`, the container's
environment in `inspect.json` and nowhere else, the container up again with
a later start time, the journal empty and no helper left. It took four
seconds. The state of the 29 other containers, volumes and images on the
engine was recorded before and after and was identical. The helper was made
from `alpine`, so the one thing that run did **not** exercise is building
`superbackup/helper:1`.

#### Where it lives

| What | Where |
|---|---|
| The executor for containers: survey, plan, refuse, record, images, quiesce, volumes, resume, manifest | `crates/core/src/containers/backup.rs` |
| The executor for a distribution | `crates/core/src/containers/wsl_backup.rs` |
| Recovery (`recover`, `recover_except`) | `crates/core/src/containers/backup.rs` |
| The export and start entry points, and the predicates that guard all three | `crates/core/src/containers/host.rs` |
| The daemon side: staging path, events, plans, recovery at start, the doctor check | `crates/app/src/daemon/container_backup.rs` |
| The runner's "prepare a payload that interrupts things" | `crates/core/src/engine/{protected,runner}.rs` |
| Tests | `crates/core/tests/{containers_backup,containers_wsl_backup,config_containers,engine_staged}.rs`, `crates/app/tests/daemon_container_backup.rs` |

#### Departures from the design, and why

1. **The model (8.1).** As drawn, except: a selector is `all`,
   `container`, `compose_project` or `compose_service { project, service }` —
   there is no `label` selector, because nothing in the UX design offers one
   and a label match is the easiest way to select a container nobody meant;
   `WslSource` gained `wait_minutes` and `start_again`, and `WhenRunning` a
   third value, `wait_then_skip`, which is the default (6.3 describes the
   wait; 8.1 forgot it); `WslMode` has one value. **The schema version did
   not change** (it is 2). The repository's rule, written at
   `CONFIG_SCHEMA_VERSION`, is that a new enum value makes an older build
   refuse the document, which is the behaviour wanted, and that a version
   bump would lock an older build out of *every* configuration. A
   configuration with no such job is byte-for-byte what it was.
2. **Stable source identity (8.2): the staging path, not `--override-source`.**
   A job stages at `<staging>/containers-<job id>` or `<staging>/wsl-<job
   id>`, the same on every run. `--override-source` would have changed how
   the keys and vault jobs are identified in repositories that already hold
   them. Their sources still move every run; that is a few kilobytes and was
   left alone.
3. **A shared volume does not refuse the job (3.3).** The design says to
   offer two choices. A job cannot ask a question at two in the morning, so
   the rule is the conservative one, always: a container the job does not
   select is never stopped or paused; the volume is copied as it is, recorded
   as `live` in the manifest, and the run carries a warning naming the
   container that was left running. Selecting that container too is how to
   get a consistent copy, and the warning says so.
4. **What fails the run and what does not.** An image that cannot be saved
   fails the run *before anything is stopped*. A volume that cannot be read
   is left out, with a warning, and the rest of the backup is made: the
   containers are already stopped at that point and the other volumes are
   worth having. A container that will not start again is an error on the
   run and stays in the journal.
5. **Too little room is a refusal before the first stop**, with both numbers
   in the message. 4.4 says to check; it is the first thing checked after the
   plan.
6. **`dry_run` is refused** for both kinds with a pointer to the plan
   request. The runner's rehearsal prepares the payload, and preparing this
   payload is the stop.
7. **A `before` hook runs before the payload is prepared** for these jobs,
   not after as for keys and vault: a hook that drains a queue has to run
   while the container is still up.
8. **`when_running` applies to runs nobody is watching.** A run started from
   the tray, the window or the command line exports, whatever the job says
   about a running distribution: the person asking has just been told what
   it does. A schedule, a catch-up after sleep, a retry and an on-change
   trigger are unattended.
9. **There is no `Interrupted` run status.** A run that a crash cut short is
   recorded as `failed`, with a message that says what happened and what
   became of what it had stopped, and a `job.interrupted` event. A new
   status would have reached every match on `RunStatus`, including the
   window's, which two other pieces of work were changing at the time.
10. **Recovery is not only "at daemon start".** It runs at start before the
    scheduler; then — because at login the daemon is usually up before Docker
    Desktop is — every minute for up to an hour while something is still
    owed; before every containers or WSL backup; and on `doctor --fix`.
    Entries belonging to a run that is in progress *now* are never touched
    (`recover_except` with the set of live run ids).
11. **One containers backup stops things at a time.** Not in the design. Two
    jobs over the same engine would otherwise interleave their stops and
    starts. WSL jobs do not take the lock: one may sit in a thirty-minute
    wait.
12. **The helper image is built, never pulled.** `superbackup/helper:1` is
    imported from an empty archive (`POST /images/create?fromSrc=-`), before
    anything is stopped. It is left on the engine: there is no image removal.
13. **Doctor (8.5)** gained the journal check (`containers.journal`, with a
    fix). It did **not** gain "kopia: `policy set --splitter` available": a
    run whose policy cannot be set says so as a warning on that run and
    carries on with kopia's defaults.
14. **Events (8.4).** As designed, plus the two the brief for this milestone
    required: `containers.stopped_for_backup` / `containers.paused_for_backup`
    and `wsl.stopped_for_backup`, carrying `by: "backup"` and naming the job
    in the message, so a stop made by a backup cannot be read as one a person
    made (`containers.stopped`). `wsl.resumed` and `wsl.left_stopped` mirror
    the container pair. `job.phase` carries `phase` as one of `preflight`,
    `record`, `images`, `quiesce`, `volumes`, `resume`, `manifest`, `export`.
15. **Sizes in sentences are binary** (`48.0 MB` is 48 × 1024²), like every
    other sentence the daemon writes; the command line's tables are decimal.
    Both existed before this milestone; a plan now shows them side by side.

#### Requests

`PROTOCOL_VERSION` is unchanged: both are additions.

| Request | Params | Reply |
|---|---|---|
| `containers.backup_plan` | exactly one of `job` (id or unique name prefix) and `source` (a `ContainerSource`) | `{ engine, engine_label, steps: [{ kind, target, text }], containers: [{ name, id, action: stop\|pause\|none, order?, stop_timeout_secs? }], volumes: [{ name, bytes?, consistency, used_by }], images: [{ reference, archived, bytes? }], staging_bytes, staging_free_bytes?, staging_dir, unknown_sizes, repository_bytes_estimate, downtime_low_secs, downtime_high_secs, warnings, notes, refusal? }` |
| `wsl.backup_plan` | exactly one of `job` and `source` (a `WslSource`) | `{ distro, state, would_stop, starts_again, when_running, wait_minutes, scheduled, by_hand, disk_bytes?, staging_bytes?, staging_free_bytes?, staging_dir, downtime_low_secs?, downtime_high_secs?, warnings, refusal? }` |

The design's `downtime_estimate_secs` became a range, as 8.7 asks. For
containers: low is the time already known to be needed plus the volume bytes
at 150 MiB/s; high is every container using its whole stop timeout plus the
bytes at 100 MiB/s. For WSL it is the disk's size at 150 and at 60 MiB/s,
**and those two speeds are guesses**: no export has been timed.
`repository_bytes_estimate` is the staged bytes, an upper bound for a first
run.

Jobs are created and changed with the existing `job.create` / `job.update`;
settings with the existing `settings.get` / `settings.update`
(`settings.containers`: `consistency`, `always_stop_databases`,
`stop_timeout_secs`, `images`, `wsl_when_running`, `wsl_wait_minutes`,
`wsl_start_again`, `staging_dir`, `delete_staging_after_run`).

#### What restore needs to know

- A containers snapshot is the folder of 4.3: `manifest.json`, `RESTORE.txt`,
  `containers/<key>/inspect.json`, `volumes/<key>.tar`, `images/<key>.tar`,
  `networks/<key>.json`, `compose/<key>/…`. `<key>` is
  `manifest::part_key(name)`: the readable part of the name and eight hex
  digits, never the bare name. Read names from `manifest.json`, not from the
  file names.
- A WSL snapshot is `manifest.json`, `RESTORE.txt` and `distros/<key>.tar`,
  the file `wsl --export` wrote.
- Snapshots are tagged `superbackup-kind:containers` or `superbackup-kind:wsl`
  beside the job and run tags every snapshot has; the description is
  `superbackup: <job> (<manifest summary>)`.
- A volume the manifest lists was copied; one that could not be read is
  absent from it, not present and empty. Each carries the consistency it was
  copied with.
- `manifest.json` holds the label values of volumes and networks, and
  `inspect.json` every environment value. Neither may be shown, logged or
  returned over IPC by restore either.
- The tar files were written as the engine sent them and have never been
  opened. Restore is the first code to open them: entry names are hostile.
- `Host::export_distro` and `Host::start_distro` exist. `--import` and
  `--unregister` need entry points of their own, each with a predicate like
  `host::is_export`; do not widen an existing one.
- The journal has a `distro` entry kind. A restore that stops anything goes
  through the same journal.

### 8.11 The window, as built

The two list screens of milestone 2, and the pages behind their rows.
`design/UX_SPEC.md` §19 says what is on screen; this is how it is put
together and what the next engineer should know.

**Where things are.**

| File | Holds |
|---|---|
| `gui/engines.rs` | `Engines`: every answer the daemon gave about engines and WSL, and `tick`, which returns the requests that should go out now. No egui, no I/O; its rules are unit-tested without a window |
| `gui/list.rs` | The list every screen shares: toolbar, virtualised table, selection, keys, footer |
| `gui/screens/engines.rs` | The glue on `App`: what is visible, sending what `tick` asks, routing replies and failures, the states with nothing to list |
| `gui/screens/containers.rs` | The five lists and the container page |
| `gui/screens/wsl.rs` | The Distributions list and the distribution page |

`App::found` — what the sidebar, the engine card and the status strip draw —
is derived from `App::engines` every frame. Tests and the gallery set the
store with `App::show_machine`; a store set that way is frozen and asks
nothing.

**When the daemon is asked.** Once when the window opens (engines, the four
listings, WSL), on `F5`, when a screen that shows containers comes to the
front, 150 ms after a `containers.changed`, and every 30 s while such a
screen is in front (5 s while the engine in use does not answer). A window on
any other screen asks nothing and schedules no repaint; the strict idle test
covers it, and a second one covers a Containers screen on which nothing is
happening.

The first of those is the one cost that is not on demand: opening the window
makes the daemon look for engines once, because `Auto` cannot show or hide a
group without knowing. Nothing repeats it.

**The subscription** to `Topic::Containers` is a second stream beside the
window's own, opened by `Bridge::watch_engines(true)` and aborted by
`watch_engines(false)`. It is held only while a Containers list, the
container page or Settings → Containers & WSL is the current screen. Two
things follow:

- A window hidden to the tray on a Containers screen keeps it. The window
  has no "I am hidden" signal to hang the release on; if one appears, this is
  where it goes.
- The sidebar's counts on other screens are as old as the last listing. That
  is the price of the daemon not watching engines for a window nobody is
  reading.

**A doubled engine** (`same_as`) is folded in `engines::fold`: one `Engine`
with the other addresses in `also`. A change announced under either address
counts for it, and the two announcements that a doubled engine makes are one
listing, because the listing waits 150 ms after the first.

**Requests carry the engine and the id.** Every listing names the endpoint of
the engine in use, and a reply for another endpoint is dropped: the context
may have been switched while it was on its way. Start, stop and restart name
the container by its full id, send no timeout of their own, and wait 110 s
for the answer (`gui/daemon.rs`, `wait_for`); a log waits 60 s. They are
operational requests and ask for no passphrase.

**The terminal.** `containers.terminal` and `wsl.terminal` answer with
`{ title, argv, cwd }`, and the window passes exactly those to
`terminal::Panel::open_with_argv`. There is no string of a command line
anywhere on that path. The button is disabled when `docker_cli` is false.

**What is deliberately not there.** No pause, remove, prune, pull or exec:
the daemon has none. No value of an environment variable: the daemon sends
names. No `Start <engine>`: `DockerView::can_start` is always false. No
Snapshots rows: `ContainersPage::LISTED` and `WslPage::LISTED` are what the
sidebar draws, and `ALL` still has the two pages so that a route to them
says something true.

**For the backup engineer.**

- Settings → Containers & WSL edits `settings.containers` for everything
  about backing up (bound at the merge with 8.10; the window's
  `ContainerPrefs` keeps only which engine is shown and what is listed).
  `wsl_wait_minutes` is shown in the wait option and has no control.
- `Found::staging` is `None`, so the staging card shows the folder and no
  largest-item or free-space line.
- A `Last backed up` column, a `Never backed up` pill and the `Back up…`
  buttons are columns, a `Pill` and a `Do` variant away in
  `screens/containers.rs`; the list takes them without change.
- The Snapshots pages need only a row in `LISTED` once there is something to
  list.

### 8.12 Backing up from the window, as built

Making a containers or WSL job in the window, editing one, watching one run,
and listing what they stored. No request and no field was added for it: the
window uses `containers.backup_plan`, `wsl.backup_plan`, `job.create`,
`job.update`, `job.run` and `snapshot.list` as 8.9 and 8.10 left them. Where
8.11 says "No Snapshots rows" and that `Back up…` is "a `Do` variant away",
this section is what happened next; 8.11 is otherwise still how the lists
work.

**Where things are.**

| File | Holds |
|---|---|
| `gui/screens/backup.rs` | The sheet (`Sheet`), the question about a run (`Planner`, `Subject`, `Answer`), the editors a sheet and the job editor share (`edit_which`, `edit_kept`, `edit_own_volumes`, `edit_while`, `edit_stopping`, `wsl_what`, `edit_wsl_when`, `plan_panel`), what a run's events say (`story`, `stranded`), and the Snapshots pages |
| `gui/screens/job_editor.rs` | `job_covers`: the Sources section of a containers or WSL job, built from those editors |
| `gui/screens/jobs.rs` | The `Backs up` column (172 points, or 88 with the subject alone where that does not fit, which is so at the size the window opens at) and the pills by kind |
| `gui/screens/dashboard.rs` | `run_panel`: the step and what is down, for a run of these two kinds |
| `gui/copy_sections.rs` | `mod backup`: every string of the above |

**The sheet.** One `Sheet` in `Screens::backup`, drawn as a wide modal over
whatever screen opened it. `App::back_up_containers(names)`,
`back_up_project(name)`, `back_up_volumes(names)` and
`back_up_distribution(name)` open it; the Containers list (the selection
bar, the row's button, `B`), the container page, a Compose project's row,
the Distributions list and page, and three cards of New job call them. A
containers sheet has two steps, a WSL sheet one. Nothing is sent that
changes anything until `Create job` or `Create and back up now`: the first
sends one `job.create`, the second sends `job.run` for the id in the reply
to it, and only then. Running needs the vault open (`backup_can_run`)
and making the job does not; both need the service, and without it
`sheet_blocked` says so. A locked window is the lock screen and draws no
sheet, so the sheet's "unlock to run it" line and the Snapshots pages' "the
vault is locked" notice are guards that are not normally seen; tests reach
them by calling the functions.

The job a sheet makes is `Sheet::job()`: `content` is `containers` or `wsl`,
`sources` is empty, `containers` or `wsl` is the source exactly as the sheet
shows it, and the rest is what a new folder job starts with. A container is
selected by name, a project as `ComposeProject`, never by id.

**What a run would do.** `Planner` holds one question and one answer. It
asks when the thing on screen (`Subject`: the whole `ContainerSource` or
`WslSource`) differs from what it last asked about, 400 ms after the last
change (`DEBOUNCE`), and never otherwise: a sheet that is open and untouched
sends nothing and schedules no repaint, and a test holds it to that. An
answer to a question that has since been replaced is dropped by its sequence
number. While a question is out, the old answer is not shown beside the new
choice.

The window computes none of it. Downtime, the staging room needed and free,
the order containers are stopped in, the warnings and the `refusal` are the
daemon's, drawn as it sent them; the WSL plan's `scheduled` and `by_hand`
are its sentences, whole. A `refusal` is drawn in a box of its own and
blocks both Create buttons, with the reason beside them. A plan that could
not be had at all (the engine went away) does not block: a run plans again
before it stops anything.

**A plain-folder destination** is listed in step 2 with its tick box
disabled and the reason on a line under it. `backup::destination_refused`
is the one test, and `sheet_blocked` applies it again to what is ticked, so
a destination that became unfit while the sheet was open is not sent to be
refused. In the job editor a containers or WSL job can still be given a
plain copy on the Destinations page; the page then says, in a danger
banner, that a run would stop before touching anything, which is what the
daemon does (`container_backup.rs`, `plain_refusal`).

**The job editor.** The Sources section of these two kinds is `job_covers`:
the same editors as the sheet, on `draft.containers` / `draft.wsl`, with the
plan beside them from a second `Planner` (`Screens::backup.editor`) that
`backup_tick` feeds while the editor is the current screen. Saving is the
editor's ordinary `job.update` of the whole draft, so what the page does not
draw rides along untouched: `overrides`, `grouping`, `include_compose_files`
and the engine. When a job has `overrides`, the page says how many
containers have settings of their own and that they are kept. When the
engine in use is not the job's, or does not answer, the pickers are not
drawn from another engine's list: the page says so and shows the selection
as saved.

**A run.** `backup::story(events, run)` reads the events of one run: the
newest `job.phase` gives the step (`copy_sections::backup::phase` has words
for the eight the daemon sends, and an unknown one is given none);
`*.stopped_for_backup` and `*.paused_for_backup`, less `*.resumed` of the
same `name`, are what is down. `run_panel` shows `Step: …`, the daemon's own
`current_path` line under it, the bytes copied to this PC's disk while that
is what is being counted, and an amber banner naming what is down. The
window has no signal that the upload has begun: it takes it to have begun
when a destination of the run reports files or bytes, and says "Sending it
to the destinations" from then.

**Left stopped.** `backup::stranded(events)` is every `*.left_stopped` not
answered by a later `*.resumed` of the same name. `App::banners` draws it
first, on every screen, as a danger banner with the daemon's sentence, a
button to the list, and `Dismiss`. It also goes when the window itself
starts that container. It does not go when the container is started some
other way: the window does not read the `name` the daemon now puts on
`containers.started` (8.15), and the daemon says nothing about a start it
did not make. Dismissal is kept for the life
of the window, by event id, so the daemon saying it again brings it back.

**Snapshots.** Both rows are in `LISTED` again. The page sends one
`snapshot.list` for each job of its kind and each enabled repository
destination of that job, with `job` set, when it is opened and on `Read
again`; replies are merged under a generation number and a destination that
could not be read is named with the daemon's reason. It needs the vault
open, as Restore does. Each row is the job, when,
the size, the destination, and what the snapshot's tags say it holds
(`superbackup-containers`, `superbackup-count`, `superbackup-distros`).
There is no Restore button and no number beside the row in the sidebar: the
count is not known until the destinations have been read, and a zero there
would be a claim.

**What is deliberately not there.**

- Per-container choices (`ContainerOverride`): images per container, a
  database's own consistency, skipped volumes. They are kept when present
  and can be set from the command line.
- "Add these to an existing job", a prefilled folder job for a container's
  host folders, measured copy rates, per-destination upload time, the
  `Database` sheet, and "chosen folders inside a distribution": the daemon
  has none of them.
- Any promise of restore. The words used are that each snapshot carries a
  `RESTORE.txt` with the commands that put it back by hand.

**What the window would use if the daemon had it.**

- A `containers.resumed` when something that was left stopped is seen
  running. (`name` on the `containers.started` / `containers.restarted`
  events, which this list also asked for, is there since 8.15: the
  left-stopped banner could clear itself on it, and does not yet.)
- A phase, or a flag on `Progress`, for "the upload has begun" in a
  prepared run, in place of the inference above.
- A count of snapshots per job that does not need the destination read, for
  the sidebar.
- The destinations in a `backup_plan` asked with `source`, so that a plain
  copy ticked in the editor shows as the plan's `refusal` and not only as
  the page's own banner.

### 8.13 Milestone 4: restore, as built

Everything below the window: core, daemon, IPC, the command line. **The
window offers none of it yet**; the last subsection is what whoever builds
that needs. Sections 5 and 6.4 are the design this was built from; where
they and this section differ, this section is what the code does.

**What has been run, and against what.** Everything here was run against a
pretend engine (`FakeDocker`, an HTTP server in the test process), a pretend
machine (`FakeHost`, behind the `Host` seam) and a stand-in for kopia. **No
restore has been run against a real Docker engine, and `wsl --import`,
`--unregister` and `--manage --set-default-user` have never been executed by
this code or by hand.** Section 10, items 21 to 27, lists what that leaves
unknown.

#### Where it lives

| File | Holds |
|---|---|
| `core/containers/tarsafe.rs` | `scan` (read every header of an archive, write nothing) and `extract` (unpack into an empty folder, making directories and regular files only) |
| `core/containers/restore_body.rs` | A recorded `inspect.json` → a create request; a recorded network → a create request; `Redactor`, which strikes a container's own environment and label values out of what an engine says back |
| `core/containers/restore.rs` | The options, the plan as a reply (`outline`, `outline_extract`), the executor (`restore`), `extract_to_folder`, and what a killed restore left (`left_things`, `look_at_left`, `remove_left`) |
| `core/containers/wsl_restore.rs` | The same for one distribution: `outline`, `restore`, `settle_left` |
| `core/containers/host.rs`, `wsl.rs` | `Host::import_distro`, `unregister_distro`, `set_distro_user` and the predicates `is_import`, `is_unregister`, `is_set_user`; the argv builders `wsl::import`, `unregister`, `set_default_user` |
| `core/containers/journal.rs` | The `made` entry kind and `made_key` |
| `app/daemon/container_restore.rs` | Choosing the snapshot, fetching from the repository, the run, events, what is said at start, the doctor check |
| `app/cli/commands/container_restore.rs` | The four commands |

#### Requests

| Request | Flags | Reply |
|---|---|---|
| `containers.restore_plan { job?, destination?, snapshot?, engine?, only?, options? }` | `needs_unlock`, `elevated` | `container_restore_plan` |
| `containers.restore { …the same…, replaces? }` | `mutating`, `needs_unlock`, `elevated` | `started { run_id }` |
| `wsl.restore_plan { job?, destination?, snapshot?, distro?, options? }` | `needs_unlock`, `elevated` | `wsl_restore_plan` |
| `wsl.restore { …the same…, replaces? }` | `mutating`, `needs_unlock`, `elevated` | `started { run_id }` |

`PROTOCOL_VERSION` is still 1: these are additions. Neither restore is
`operational`, so both need the second tier — a person who has shown they
know the master passphrase — as deleting a job does. The plans need the vault
open because they read a repository.

- **Which backup.** `job` (id or unique prefix of a name) and its newest
  complete snapshot carrying that job's tag and `superbackup-kind`; or
  `snapshot` (an id or a unique prefix of one) to name another; or
  `destination` and `snapshot` with no job at all, for a repository connected
  to a machine that never had the job. `destination` defaults to the first of
  the job's destinations that is a repository. A snapshot whose
  `superbackup-kind` tag is not the kind asked for is refused before anything
  is fetched.
- **Which engine.** `engine` as `containers.list` takes it; else the engine
  the job backs up, if it is among those this machine has now; else, with no
  job, the one the `docker` command would use. It is matched against the
  engines the daemon found and never dialled.
- **`only`** is a list of container names as they were when backed up. A name
  the backup does not hold is an error that lists the names it does.
- **`options`** for containers:
  `{ choice: as_new|replace|volumes_only|images_only|extract,
  container_suffix, volume_suffix, start, ports: [{from, to}],
  replace_volumes, pull, target, safety_copy }`. Everything has a default and
  the defaults remove nothing and start nothing (`safety_copy` is on by
  default and matters only where a volume is deleted: 8.15). `ports` is a list and not an object keyed
  by port: a request is an internally tagged enum, and serde cannot read a
  number-keyed map back through one.
- **`options`** for WSL:
  `{ choice: as_new|replace|save_export, name, location, default_user,
  start, safety_copy, target }`.
- **`replaces`** is the consent. A plan's `replaces` lists
  `{ key, text }` for each thing it would remove — `container:NAME`,
  `volume:NAME`, `distro:NAME` — and is empty unless `choice` is `replace`
  (or `volumes_only` with `replace_volumes`). The restore must carry every
  one of those keys back. Choosing `replace` without the keys is refused;
  sending keys without choosing `replace` is refused; and the executor makes
  the plan again when it runs and refuses if *that* plan would remove
  something the request did not name, so an engine that changed between plan
  and restore cannot widen what was agreed to.

The plan reply (`RestorePlanReply`): `choice`, `snapshot`, `taken_at`,
`summary`, `backed_up_on` and `restoring_to` (label, endpoint, context, os,
arch, version) with `same_engine`; `items` — one row per thing with `sign`
(`+` made, `-` removed, `=` there already and used), `kind`, `name`, `from`
(its name in the backup, when different), `detail`, `bytes`; `steps` in
order (`kind`, `target`, `text`); `checks`, each `{ code, level:
ok|info|warning|destructive|blocked, target, text, choices: [{ option, text
}] }`; `replaces`; `starts`; `left_stopped`; `staging_bytes`,
`staging_free_bytes`, `staging_dir`, `engine_bytes`, `unknown_sizes`;
`safety_copies`, `safety_free_bytes` (8.15); `warnings`; `notes`; `refusal`.
No field can hold an environment or label value: the plan is built from
`manifest.json`, which records variable *names*, from the engine's lists,
and — for what a container would be allowed — from each container's
`inspect.json`, out of which only paths, capability, device, container,
volume and network names are repeated (8.15).

The checks a containers plan makes, and the choices it gives for each:

| Found | `code` / `level` | As new | Choices offered |
|---|---|---|---|
| A container of that name exists | `name` / `info` | restored as `NAME-restored` (then `-restored-2`…) | `choice=replace` |
| A volume of that name exists | `volume` / `info` | restored as `NAME-restored`, and the new container's mount is pointed at it | `choice=replace` |
| With `replace`: the container, the volume | `name`, `volume` / `destructive` | — | `choice=as_new` |
| A published port is held by a running container | `port` / `warning` | created, **not started**, listed in `left_stopped` | `ports`, `start=false` |
| With `replace`: a volume another container uses | `volume` / `blocked` | — | `choice=as_new` |
| A container uses a volume the backup does not hold and the engine has | `volume` / `blocked` | — | `choice=replace` |
| An image the backup holds by name only, not on the engine | `image` / `blocked` | — | `pull=true` |
| An image neither in the backup nor at a registry | `image` / `blocked` | — | none |
| The image's name now points at another image | `image` / `warning` | the saved image is **not** loaded; the container is made from the image that has the name | `choice=replace` |
| A network exists with another address range | `network` / `warning` | used as it is | none |
| The engine's OS or architecture differs | `engine` / `warning` | goes ahead | none |
| A volume was copied while in use | `consistency` / `warning` | goes ahead | none |
| A folder of the computer the container mounts | `folder` / `info` or `warning` | never restored; said whether it exists here | none |
| Room in the staging folder | `space` / `ok`, `info` or `blocked` | — | none |
| Something a container would be allowed that an ordinary one is not (8.15) | `privilege` / `warning` | goes ahead | none |
| A container's description is missing, unreadable, or of another container than the index says (8.15) | `description` / `blocked` | — | `choice=volumes_only` |
| With a volume deleted: room for the copy of it (8.15) | `space` / `ok`, `info` or `blocked` | — | `safety_copy=false` |

`refusal` is set when any check is `blocked`. A refused plan is still a whole
plan: it says what else would happen.

#### What a containers restore does, in order

1. **Before a run exists** (in the request, so the caller gets an error and
   not a run id): the vault is open; the snapshot is found and is of the
   right kind; `manifest.json` is fetched into a private folder and parsed;
   the engine is read; when containers would be created, their descriptions
   are fetched and read (8.15); the plan is made; a refusal in it, an
   unnamed removal or names without `replace` end it here. Nothing has been
   touched.
2. `restore.started`. A private folder `staging/restore-<run id>` is made
   under the staging folder with the rules a backup's has (private to the
   account, removed when the run ends however it ends).
3. **`stage`.** The engine is read again and the plan made again; the parts
   *that plan's steps read* are listed (a volume that will not be restored is
   not fetched); free space is checked against their sizes; each part is
   fetched with the existing kopia restore, one at a time, with byte
   progress. *Cancel, timeout or failure here: nothing has been asked of the
   engine; the folder is removed; `restore.failed` says "Nothing was
   changed."*
4. The run takes the lock that backups take before they stop anything, so a
   restore and a backup never interleave their stops and starts.
5. The executor reads the engine a third time and makes the plan a third
   time — this is the one it carries out — and refuses if it would remove
   something the request did not name. It then reads the staged
   `inspect.json` of every container it will create and refuses if one is
   not of the container the index names, or asks for something the plan of
   step 1 did not say (8.15); and, where a volume will be deleted and a copy
   kept, if there is not room for the copy.
6. **`images`.** Each image archive is scanned (below) and sent to
   `POST /images/load`; an image kept by name only is pulled by the engine if
   `pull` was chosen. A name in the archive that the backup's index does not
   list for that image is reported as a warning. *Images are never removed
   again by an undo: an engine shares layers between images and a loaded
   image is not marked as this run's.*
7. **`networks`.** A missing network is created from its recorded
   configuration, labelled `com.superbackup.restore=<run id>`. If the engine
   refuses its address range it is created without one, with a warning.
8. **What a replace removes** — only with `replace`. First every container
   it replaces is stopped: a `stopped` journal entry, then stop (its own
   stop timeout). Then, unless `safety_copy` is off, each volume it will
   delete is copied to a file (8.15); if a copy fails, nothing is removed.
   Then each container is inspected again **by id** and must still have the
   name the plan gave it; a `made` entry under its name with `replacing:
   true`; then removed. For each volume: the same marker, then
   `DELETE /volumes/NAME`; an engine's "in use" is reported and the volume
   is untouched.
9. **`volumes`.** For each: the name must not exist (looked for again); a
   `made` entry is written; `POST /volumes/create` with the recorded labels
   and this run's label; **the volume that comes back must carry this run's
   label** — an engine answers "created" for a volume that already exists,
   and one that does is not this run's to fill. Then the archive is scanned,
   a helper container is made (never started, the volume mounted read-write,
   journalled as a backup's helper is), the archive is sent to
   `PUT /containers/HELPER/archive`, and the helper is removed.
   A volume's driver and driver options are **not** put back: it becomes an
   ordinary local volume, with a warning.
10. **`containers`.** A create request is built from the `inspect.json`
    that step 5 read and judged (`restore_body.rs`), with volumes and ports
    as the plan mapped them; a
    `made` entry; `POST /containers/create`; further networks are attached.
    What the engine says about a failure passes through `Redactor` before it
    is repeated.
11. **`start`**, only when asked: each container that was running when backed
    up and whose ports are free. A container that will not start is *not* a
    failed restore: it is in `not_started` with the engine's reason.
12. The run's `made` entries are cleared; `containers.restored` carries
    `result` (`made`, `images`, `removed`, `started`, `not_started`,
    `warnings`, `notes`, `safety_copies`), then `restore.finished`. The
    staging folder is removed.

**When it stops part-way** (failure, `job.stop`, `job.stop_all`, the daemon
shutting down, or an engine call timing out):

- Anything it stopped and has not removed is started again.
- *Nothing existing had been removed* (always the case without `replace`):
  what the run made is removed in reverse order, each only after the engine
  confirms it carries this run's label. The engine is as it was, apart from
  loaded images. `restore.failed` has `left.undone = true`.
- *Something existing had been removed*: what was restored so far is **kept**
  — it is now the only copy of that data on the engine — and
  `containers.restore_left` and `restore.failed` list what was made and what
  was removed. Running the same restore again finishes it.
- A call that timed out may have been carried out, so its journal entry is
  kept rather than cleared.

**When the daemon is killed.** The journal holds a `made` line for each thing
the run was about to make and a `stopped` line for each container it stopped.
At the next start: the existing recovery starts what a `stopped` line names
(as for a backup); `containers.restore_left` says, once per run, what the
journal says it made. Nothing is removed from an engine at start. `doctor`
lists each leftover and whether it is there and carries that run's label;
`doctor --fix` removes those that do, and only those. It does not remove
anything a `replace` recorded, and it removes no image.

What *is* removed at start, before the endpoint is bound, is what a killed
restore had fetched: every folder in the staging folder named exactly
`restore-<32 hex digits>` or `restore-index-<32 hex digits>` (a link of that
name is left, not followed), with one `restore.staging_cleared` event. It is
a backup, unencrypted, and nothing else would ever delete it.

**"Extract to a folder"** asks nothing of any engine. The target must be
given in full and be new or empty. The parts are fetched as above, then:
`manifest.json`, `RESTORE.txt`, each `inspect.json`, network and compose
file is copied; each volume archive is unpacked by `tarsafe::extract` into
`volumes/<key>/`; image archives are copied as they are. The reply
(`extracted`) says, per volume, how many files were written and how many
entries were not (links, devices, names this file system cannot hold). The
folder then holds every environment value the containers had.

#### What a WSL restore does, in order

1. Before a run exists: as above, with `wsl --list --verbose`,
   `wsl --version` and the registry read in place of an engine. The name is
   parsed (`DistroName`) before anything else looks at it. Refused here: an
   invalid name; a name that is taken, without `replace`; a name or an
   existing distribution that belongs to a container engine
   (`docker-desktop`, `rancher-desktop`, …), with or without `replace`; a
   distribution WSL is installing or converting; a daemon running as the
   system account; a location that is not empty or holds another
   distribution's disk; a backup that is not a whole distribution; too
   little room.
2. `stage`: the one export file is fetched. Cancel or failure: nothing
   changed.
3. The plan is made again. With `replace`, the request must have named
   `distro:NAME`.
4. With `replace` and `safety_copy` (the default): the existing distribution
   is exported to `wsl-replaced/NAME-before-restore-<time>.tar` under the data
   directory —
   **which stops it**. If that fails or is cancelled, nothing is
   unregistered. Then a `made` entry (`replacing: true`, the folder, the
   safety copy's path), `wsl --unregister NAME`, and `wsl --list` must no
   longer show it.
5. Without `replace`: a `made` entry.
6. `import`: `wsl --import NAME FOLDER FILE`. The export file goes to
   `wsl.exe` as it came; superbackup does not open it.
7. The default user is set (`wsl --manage NAME --set-default-user USER`,
   where the WSL version has it); failing that is a warning, not a failure.
   With `start`, it is started once.
8. `wsl.restored` carries `result` (`distro`, `name`, `location`, `replaced`,
   `safety_copy`, `opens_as`, `started`, `warnings`, `notes`).

A failed or cancelled import of a *new* name removes the disk file and the
folder if this run made the folder and WSL does not list the name. **Nothing
is ever unregistered to tidy up**: a distribution a failed import left
registered is reported with the command that removes it. After a `replace`
has unregistered the old one, every error names the safety copy and the
command that imports it back. A killed restore is said at the next start
(`wsl.restore_left`) and its entry cleared; `doctor --fix` does the same and
unregisters nothing.

`save_export` writes the export file to `target` (which must not exist) and
runs no `wsl.exe` at all, so it works on any platform.

#### Tar safety

Three kinds of archive come out of a repository, and superbackup has never
looked inside any of them.

- **A volume's archive is unpacked by the engine**, inside a helper
  container's file system, at the volume's mount. Before a byte is sent,
  `tarsafe::scan` reads every header and refuses the whole archive — nothing
  of it is sent — for: a name that is absolute (leading `/` or `\`, a drive
  letter) or has a `..` component; a hard link whose target is either; any
  entry beneath a symbolic or hard link that the same archive makes
  (`x → /etc`, then `x/passwd`); a sparse entry; an entry that ends past the
  end of the file; more than fifty million entries or four million links.
  What is *not* refused, because a real volume holds them: symbolic links
  whatever they say, device nodes and pipes (counted, with a warning),
  setuid files, any owner. A link inside a volume is inert until a container
  follows it, as it was before the backup. Whether an engine's own unpacking
  confines a hostile archive is not relied on, and for dockerd is unverified
  (section 10).
- **An image archive is loaded by the engine** (`POST /images/load`), after
  the same scan. An image is a program: loading one that was tampered with
  is running somebody's program the next time its container starts, and no
  scan changes that. What protects it is the repository's encryption. An
  image archive also names its own tags, and loading it gives those names to
  it; a name the backup's index does not list is reported as a warning after
  the fact, not prevented.
- **`extract` is the only code of superbackup's that unpacks an archive
  onto this computer.** It is not `tar x`. It makes directories and regular
  files and nothing else, each at a path built one vetted component at a
  time under a folder that was empty when it began, with `create_new`; so
  there is no link in the folder to follow, because it never makes one.
  Names that Windows cannot hold (reserved device names, trailing dots,
  `:`), links, devices and pipes are counted and skipped. The total written
  is capped at the archive's own length.
- **A WSL export is handed to `wsl.exe --import`** unopened. What `wsl.exe`
  does with a hostile tar is WSL's; it unpacks into a new virtual disk.

`inspect.json`, network and manifest documents are parsed as JSON with a
size cap; a parse error reports a line and column and never the text.

#### Events

All carry the run id. None carries a value of an environment variable or a
label: a test plants one in every place a container keeps one and searches
every reply, every event, the journal and everything the daemon wrote.

| Kind | When | Fields |
|---|---|---|
| `restore.started` | The request was accepted | — |
| `containers.restore_allows` (warning) | Right after it, once for each `privilege` check of the plan the run is held to (8.15) | `name` |
| `restore.phase` | Each step | `phase`: `stage`, `images`, `networks`, `volumes`, `containers`, `start`, `import` |
| `containers.stopped_for_restore` | A replace stopped a container | `name` |
| `containers.removed_for_restore`, `wsl.removed_for_restore` (warning) | Something existing was removed | `kind`, `name` |
| `containers.restore_made`, `wsl.restore_made` | Something was made | `kind`, `name` |
| `containers.started_by_restore`, `wsl.started_by_restore` | Started | `name` |
| `restore.warning` (warning) | Each warning of a finished restore | — |
| `containers.restored`, `wsl.restored` | It is done | `result`, or `extracted` for an extract |
| `containers.restore_left`, `wsl.restore_left` (warning) | A restore that did not finish left something; also at start, for one that was killed | `left`: `made`, `removed`, `undone` — names and ids |
| `restore.failed` (error) | It did not finish | `cancelled`, `left` |
| `restore.finished` | It finished | — |
| `containers.restore_cleaned` | `doctor --fix` removed a leftover | — |
| `restore.staging_cleared` | At start: what a killed restore had fetched was deleted from the staging folder | — |

Byte progress is a `progress` stream item with `run_id` and, as for a
restore of files, `job_id` set to the run id. **A restore is not in
`status.active_runs` and leaves no row in the run history**, exactly as a
restore of files does not: its record is these events. `job.stop { run_id }`
and `job.stop_all` cancel it.

#### The command line

`superbackup containers restore-plan JOB`, `containers restore JOB`,
`wsl restore-plan JOB`, `wsl restore JOB`, each with `--json`. `restore`
asks for the plan, prints it, and then sends the restore with the plan's
`replaces` keys; a plan with a refusal is not sent. Before a restore that
removes anything is sent, what it removes is printed to stderr, where
neither `--quiet` nor `--json` silences it; so is what a container would be
allowed, and where a deleted volume is copied first (8.15). There is no
prompt: `--replace`
(or `--replace-volumes`) is the consent, and without it the plan lists
nothing to remove. `wsl restore` needs `--as NEWNAME` unless `--replace` or
`--save` is given. `superbackup stop RUN_ID` stops a restore.

#### What the design had that was not built

- **Compose restore** (5.1): files written back and `docker compose up`
  offered. Containers of a project are recreated from their inspect
  documents like any other, with their Compose labels, under their own
  names; under a `-restored` name they are *not* part of the project and a
  note says so. The compose files are in the snapshot and `extract` writes
  them out.
- **A safety backup of a volume, or the safety export of a distribution,
  into the repository** (5.2, 6.4). Each is a file under the data
  directory, unencrypted, and superbackup never deletes it. (The copy of a
  volume was not built at all when this section was written: 8.15.)
- **A volume's driver and options** (5.1) are recorded and not restored.
- **`--import-in-place`, `--vhd`**, and appending to `/etc/wsl.conf` on WSL
  older than `--set-default-user` (6.4, case 3): a warning says what to put
  there.
- **"One part to a file"** (5.4) is `extract`, which writes all of them.

(A check of a container's description against the backup's index, and a plan
that says what a container would be allowed, were on this list. Both are
built: 8.15.)

#### What the window needs to know

- **Ask for the plan on every change of an option, and send the restore with
  the same `options`, `only` and `engine`.** The daemon plans again; if the
  engine changed in between so that the restore would now remove something
  else, it refuses and the window should show the new plan.
- **S9's five options are `options.choice`.** "As a new container" →
  `as_new`; "Replace" → `replace`; "Volumes only" → `volumes_only` (its
  "replace the volumes" toggle is `replace_volumes`); "Image only" →
  `images_only`; "Extract files to a folder" → `extract` with `target`.
- **"What will be created"** is `items`: draw `+`, `-` and `=` rows as they
  come; `from` is the name in the backup when it differs. **Pre-flight** is
  `checks`: `level` picks the mark, `choices[].option` says which control
  fixes it (`choice=replace`, `choice=as_new`, `ports`, `start=false`,
  `pull=true`, `name`). A plan with `refusal` cannot be started; show the
  sentence as it is.
- **The strong confirmation is the window's to draw and the daemon's to
  enforce.** Show `replaces[].text`; send `replaces[].key` only once the
  person has confirmed that list. Never construct a key.
- **Follow a restore by its events**, keyed by `run_id`: subscribe to
  `events` and `progress` *before* sending the request; `restore.phase` moves
  the step list (`fields.phase`); the end is `restore.finished` or
  `restore.failed`. It will not appear in `status.active_runs`.
- **On `restore.failed`,** `fields.left` says what is still on the engine
  (`made`), what is gone (`removed`), and whether everything was undone.
  When `removed` is not empty the right button is "run it again", not
  "undo".
- **Names from a backup are untrusted text.** Draw them as text; do not
  interpret escapes.
- **S12** (WSL): the name field is `options.name`, checked by the plan on
  every keystroke's worth of change (the `name` check is `blocked` with the
  reason); "where to put it" is `location`; the safety-copy toggle is
  `safety_copy`; the reply's `safety_copy` is the path to show afterwards.

What S9 and S12 draw that nothing backs:

| The design shows | Why there is nothing behind it |
|---|---|
| S9 "as a new Compose project" / "replace the project" | Compose restore was not built; see above |
| Free space on the engine | An engine does not report it. `engine_bytes` is what will be written; the check says it is not compared with anything |
| Whether a registry still has an image | Not asked: a plan uses no network. `pull=true` finds out when it runs |
| "Restore the folder too, from job …" for a bind mount | A containers backup never holds a mounted folder, and nothing links one to a files job |
| Time and download estimates | Not computed. `staging_bytes` is the size |
| S12 "Copy single files out of it" | Not built for WSL. `save_export` writes the whole tar |
| S12 "Make it the default distribution" | `wsl --set-default` is not run by anything |
| S12 "the location is on NTFS" | Not checked; `wsl --import` refuses what it cannot use |
| One figure for "disk needed" | Staging and the target are checked separately; when they are on the same disk the two are not added together |

### 8.14 Restoring from the window, as built

Screens S9 and S12, the run and the result. No request, field or event was
added for them: the window uses `containers.restore_plan`,
`containers.restore`, `wsl.restore_plan`, `wsl.restore`, `job.stop` and the
events of 8.13 as they are. This section is what the window does with them,
and what it does without.

**Where things are.**

| File | Holds |
|---|---|
| `gui/screens/engine_restore.rs` | Everything: what is asked about (`Subject`), the answer (`Answer`), when to ask (`Planner`), the two forms (`ContainersForm`, `DistroForm`), a started restore (`Run`), the open page (`Open`), and the drawing |
| `gui/screens/backup.rs` | The `Restore…` button of each Snapshots row |
| `gui/nav.rs` | `Route::ContainerRestore`, `Route::WslRestore`: pages under the two Snapshots screens |
| `gui/daemon.rs` | `Intent::RestorePlan(n)`, `Intent::StartRestore`; `RESTORE_WAIT` |
| `gui/app.rs` | The hooks: replies, failures, progress, the tick, the request sent again after the passphrase |
| `gui/copy_sections.rs` | `mod restore`: every string |

**One page at a time.** `Screens::engine_restore.open` is the one restore
the window knows about: its job, the job's snapshots as the Snapshots page
listed them, the picked one, the two forms, the planner, what was typed,
and the run once there is one. `App::open_engine_restore(snapshot)` makes
it. While a run on it has not been closed, that run's page is shown instead
of a new one. A snapshot whose job is gone opens nothing.

**What is asked, and when.** A `Subject` is the whole question: job,
destination, snapshot, engine, `only`, and the options built from the form.
`ContainersForm::options()` and `DistroForm::options()` send a value only
when its control is on screen for the chosen `choice`; anything else goes as
its default, so a hidden value is never what a restore is refused for.
`only` is `None` when every container is ticked. `Planner::tick` sends the
first subject at once and a changed one 400 ms after the change
(`backup::DEBOUNCE`); an answer is kept only for the question it answered
(`Intent::RestorePlan(n)` carries the number), and the plan is drawn only
while its subject is the one on screen — between a change and its answer
the page shows that it is asking, not the old plan. A subject that still
lacks a value the daemon would refuse for (`extract` without `target`,
`save_export` without `target`, an empty `only`) is not sent. The tick runs
only while the page is in front, the service is there, the vault is
unlocked and no run is open; an untouched page sends nothing and asks for
no repaint. The window waits `RESTORE_WAIT` (180 s, what the command line
waits) for these four requests, because a plan reads the backup's index out
of its repository.

**What is drawn.** `items`, `steps`, `checks`, `replaces`, `warnings`,
`notes`, `refusal`, `starts`, `left_stopped`, the engines, and the staging
figures, as they came. `level_mark` picks a check's mark from `level` and
from nothing else; an unknown level is drawn as `info`. Nothing switches on
a check's `code` or a step's `kind`, so `privilege` and `safety_copy`, and
whatever comes after them, are drawn like the rest. `staging_bytes` /
`staging_free_bytes` are drawn as a line of their own only when no check's
`target` is the staging folder (the real daemon's `space` check already
says it); `engine_bytes` is left to the daemon's check. Text from a backup
goes through the same `shown` as everywhere in these sections.

**Ways past a check.** `Open::control_for(option)` reads `name=value`:

| `choices[].option` | Becomes |
|---|---|
| `choice=<one of the five>` / `choice=<one of the three>` | a button that sets the choice, unless it is already the choice |
| `start=true|false` | a button that sets Start, where the choice makes containers and it differs |
| `pull=true|false` | a button that sets the download tick box, where it is shown and differs |
| `replace_volumes=true|false` | a button, under Volumes only |
| `ports` | a button that adds a row to the port editor and puts the cursor in it |
| `name` | a button that puts the cursor in Name (WSL) |
| `default_user=…`, `start=…`, `safety_copy=…` (WSL) | a button that sets the tick box, where it is shown and differs |
| `safety_copy=true|false` (containers) | a button that sets `Copy each volume to a file before it is deleted`, where volumes are deleted (Replace, or Volumes only written over) and it differs |
| anything else | the words, and no button |

A choice that would change nothing is words too: a button that does nothing
is not drawn.

**Consent.** `Answer::replaces()` is the list; when it is not empty the
danger card lists each `text` and nothing else, plus the WSL plan's
`safety_copy` path in a sentence. `Answer::confirm_word()` is what must be
typed: the WSL plan's `name`; for containers the name of the one `-`
container item, else of the one `-` item, else the word `replace`.
`App::restore_blocked_for` keeps the button shut until `typed` equals it.
`restore_tick` clears `typed` whenever the keys of the plan on screen are
not the keys it was typed under — which includes the moment a choice
changes, because then no plan is on screen. `engine_restore_start` takes
the keys from the answer that is on screen for the current subject, in the
same call that builds the request, and from nowhere else; there is no
stored copy of an older plan's keys to send by mistake. `replaces` is sent
as `None` when the plan removes nothing.

**The second tier.** `containers.restore` and `wsl.restore` are sent like
any request. If the daemon answers `NeedsConfirmation`, the window's
existing passphrase prompt opens (`confirm_then`), exactly as for removing
a destination; the page shows `Waiting for the passphrase`. After
`vault.unlock` the same request is sent again under
`Intent::StartRestore`, so its `Started` reply reaches the page. Closing
the prompt forgets the request.

**The run.** `Reply::Started` makes a `Run` with the `run_id`. From then
on `restore_tick` copies every event with that `run_id` from
`Data::events` into it (once each, by id), and `restore_progress` keeps the
latest `StreamItem::Progress` for it. The window subscribes to every topic
when it starts, so nothing is missed between the reply and the first
event. `restore.phase`'s `fields.phase` picks the step's words;
`restore.finished` or `restore.failed` ends it. `containers.restored`'s
`fields.result` (`Restored`) or `fields.extracted` (`ExtractedReply`),
`wsl.restored`'s `fields.result` (`WslRestored`), and `restore.failed`'s
`fields.cancelled` and `fields.left` (`Left`) are read with serde and drawn;
a result the window cannot read leaves the daemon's sentence and the
warnings it sent as events. `Stop` sends `job.stop { run_id }` once; if the
daemon does not take it, it can be pressed again. After a failure `Run it
again…` is the first button only when `left.removed` is not empty.

**What the window does without.** Nothing was added to the daemon for it,
so:

- **The port editor starts empty.** A `port` check says which port is taken
  in a sentence; the plan carries no list of the ports a container
  publishes, so the row a `ports` choice opens has to be filled in by hand.
- **`Which containers` is offered only when the snapshot's tag names them
  all.** The tag `superbackup-containers` is cut short with ` (+N)` for a
  long list, and a plan does not list the backup's containers apart from
  the `items` of the chosen ones. With a shortened tag the picker is not
  drawn and all containers are restored.
- **The engine picker lists the engines the window's own engine list
  knows**, by endpoint; the plan's `restoring_to` says what the daemon made
  of it.
- **No entry point on a container's or a distribution's page.** Nothing
  says which snapshots hold a given container without reading the
  destinations; the Snapshots rows are where that has been read.
- **Sizes in the daemon's sentences and sizes the window formats differ in
  form** (`1.1 GB` from the daemon's `human`, the window's own form for
  `bytes` fields). Both are drawn as they are.
- **A containers `safety_copy`** has no control: the option does not exist
  in `ContainerRestoreOptions` as of this section. A `safety_copy=…` choice
  on a containers check is drawn as words until it does.
- Everything in 8.13's table "What S9 and S12 draw that nothing backs" is
  not drawn.

**Tested** against the `Scripted` stand-in only (`gui_app.rs`, `mod
containers_and_wsl`, and the unit tests in `engine_restore.rs`), on Windows:
no Docker engine, no `wsl.exe`. Each of these was seen to fail with the
code broken that way: the request carries exactly the on-screen plan's
keys; an unconfirmed or refused restore is not sent; what was typed does
not outlive its list; a change is asked about after the pause and an
untouched page asks nothing and keeps the window asleep; a page not in
front, or with no service, asks nothing; `job.stop` carries the run's id;
another run's events are not this run's; a failure shows `left`; the
request sent again after the passphrase still opens the run.

### 8.15 Restore safety, as built

Four things 8.13 and 8.12 left open, closed below the window: core, daemon,
IPC and the command line. **The window shows the copy and the warnings, and
nothing else of it** (added where the two were merged: the tick box and its
way out, the folder on the red card, the files on the result and on what a
failed restore left; the privilege lines arrive as ordinary checks). As with all of 8.13,
everything here was run against the pretend engine and the stand-in for
kopia, and against no real engine (section 10, item 28).

Nothing was renamed or removed: every request, reply field, event and check
code of 8.13 is as it was, and `PROTOCOL_VERSION` is still 1. A request
written before this section parses as before.

#### What a container would be allowed

*The gap.* A plan was made from `manifest.json` and a container was created
from its `inspect.json`, and the two were never compared. A snapshot could
list an ordinary container and describe a privileged one that mounts the
engine's socket, and nothing said so before it existed.

**How the plan learns it: it reads the descriptions.** When a plan would
create containers (`as_new` or `replace`, and at least one container chosen),
the daemon makes one more `kopia restore`, of the snapshot's `containers/`
folder, into a private folder `staging/restore-index-<32 hex>`, reads each
chosen container's `inspect.json`, and removes the folder before the plan is
returned. Recording a summary in the manifest was the other way, and was not
taken: it would cover only backups made from now on, and it would be a second
statement of what a container is allowed, written by whoever wrote the
snapshot, beside the description the container is actually created from.
Reading the description itself covers every snapshot there is and cannot
disagree with what is sent.

What that costs: one more kopia call per plan, for a few small files; and
the descriptions, **which hold every environment value**, are on this
computer unencrypted for as long as it takes to read them — in a plan now,
where before only a restore put them there. The folder is private to the
account, is removed on every path that returns, and is among those the
daemon deletes at start if a process was killed (8.13). A plan for
`volumes_only`, `images_only` or `extract` fetches no description.

**What is read out of a description is the create request, not the
document.** `powers::powers` builds the request `restore_body.rs` would send
and reads *that*, so a field a restore does not replay cannot be a power, and
a field it does replay cannot be missed: a test
(`every_field_a_restore_replays_is_one_this_file_has_an_answer_for`) fails
for any `HostConfig` key the create request carries that `powers.rs` lists
neither as examined nor as harmless. Three fields the create request used to
drop without a word are now replayed, so that a restored container has what
its original had and the plan can say so: `UTSMode`, `UsernsMode`,
`DeviceCgroupRules`. Still not replayed, so a restored container does not
have them: `DeviceRequests` (GPUs), `CgroupnsMode`, `Runtime`.

Each of these is one check, `code: privilege`, `level: warning`, `target` the
name the container would be given, no `choices`. `text` is that name and one
sentence. A container that mounts the engine's socket has that row first.

| What the create request holds | The sentence, after the container's name |
|---|---|
| `Privileged: true` | is created privileged: whatever runs in it can do anything on the computer the engine runs on that the engine itself can. |
| `CapAdd` | is created with added capabilities (SYS_ADMIN, …): whatever runs in it may do things to the computer the engine runs on that a container is normally kept from. |
| `Devices` | is given devices of the computer the engine runs on (/dev/…): whatever runs in it can read and write them directly. |
| `DeviceCgroupRules` | is allowed whole kinds of device (…): whatever runs in it can reach every device of the computer the engine runs on that such a rule matches. |
| `NetworkMode: host` | uses the network of the computer the engine runs on, not one of its own: whatever runs in it can listen on any of that computer's ports and reach everything that computer can. |
| `PidMode: host` | sees every process on the computer the engine runs on, not only its own: whatever runs in it can watch them and, with the right to, signal them. |
| `IpcMode: host` | shares memory and message queues with the computer the engine runs on: whatever runs in it can read and change what that computer's programs keep there. |
| `UTSMode: host` | shares the host name of the computer the engine runs on: whatever runs in it, with the right to, can change that computer's name. |
| `UsernsMode: host` | runs as the real users of the computer the engine runs on, its administrator included, where the engine may otherwise stand in powerless ones for them. |
| any of those five as `container:NAME` | shares the network (processes, shared memory, host name, users) of the container NAME: whatever runs in it can reach what that container has there. |
| `SecurityOpt` with `seccomp=unconfined`, `apparmor=unconfined`, `label=disable` or `systempaths=unconfined` | is created with … turned off (seccomp=unconfined): … — one sentence each, saying what is no longer kept from it. |
| any other `SecurityOpt` but `no-new-privileges` (a profile of its own) | is created with a security setting of its own (seccomp) in place of the engine's usual one: superbackup cannot tell what that setting allows. The profile is not quoted. |
| A bind mount, or a `Mounts` entry of type `bind` or `npipe`, of the engine's socket: a file called `docker.sock`, `docker.sock.raw`, `docker.raw.sock`, `podman.sock` or `containerd.sock`, or a pipe with `docker`, `podman` or `containerd` in its name | mounts the engine's own socket (PATH): whatever runs in it can tell the engine to create, read, stop and remove any container and volume, and through the engine can do anything on the computer it runs on. |
| The same of a folder a socket is in: `/`, `/var`, `/run`, `/var/run`, `/run/docker`, `/run/podman`, `/run/containerd`, `/run/user`, `/run/user/N`, `/run/user/N/podman` | mounts PATH, where the engine's own socket is: … (the same). |
| Any other bind mount of a path | mounts the folder PATH of the computer the engine runs on: whatever runs in it can read and change everything in that folder. ("can read everything" when it is mounted read-only.) |
| A `Mounts` volume with a driver that is not `local`, or with driver options | mounts a volume made with settings of its own at TARGET: such settings can point a volume at any folder of the computer the engine runs on. |
| A `Mounts` entry of a type other than `bind`, `npipe`, `volume`, `tmpfs` | has a mount of a kind superbackup does not know (TYPE) at TARGET: what it gives the container cannot be told from here. |
| `VolumesFrom` | takes every mount of the container NAME: it is given whatever that container mounts when this one is created, folders of the computer included. |
| A named volume `manifest.json` does not list | uses the volume NAME, which this backup does not hold: it is given whatever a volume of that name on the engine holds, or a new and empty one. |
| A network `manifest.json` does not list, other than `bridge`, `host`, `none`, `default`, `nat` | joins the network NAME, which this backup does not hold: it can reach whatever is on a network of that name on the engine. |

What is repeated from a description is a path, a capability, a device, a
name: never a value of `Env` or `Labels`, and each without control
characters and cut at 120 characters. The existing `folder` check, made from
the index, is still there beside these.

**A description that is not of that container is not a warning.** The plan
carries `code: description`, `level: blocked` — so it has a `refusal` — with
the choice `choice=volumes_only`, when a description cannot be fetched or is
not JSON (the line and column are given, never the text), or when it
disagrees with the index about: the container's name; its id; the id of the
image it was made from; or its named volumes, in either direction (a
container with `VolumesFrom` may have fewer in its own description). The
sentence is "NAME cannot be created from this backup: …". The image a
container is created from was already, and still is, the one the index names
and never the one its description names.

**The executor is held to the plan the daemon made for that request.** No
field was added to the request: these are warnings, and saying them is the
client's work. What the daemon does is refuse to do more than it said. When
it accepts a restore it makes the plan as always (8.13, step 1), now
including this reading, and keeps *which* powers that plan listed for each
container. Once the backup is staged, and before the first step, the
executor reads every `inspect.json` it is about to use — the staged ones,
fetched by a second kopia call — judges them the same way, and compares:

- a description that fails the comparison with the index ends the run:
  "Nothing was changed. NAME was not created: …";
- a power the plan did not list ends the run: "Nothing was changed. The
  backup's description of NAME asks for what the plan for this restore did
  not say: NAME is created privileged: … Ask for the plan again and read
  what it says of NAME."

Both are true as said: it is before any image is loaded and before anything
is stopped. The container is then created from the document that was judged,
not from a second read of the file. So a repository that answers one way for
the plan and another for the restore cannot add a power. **What this does
not do:** it does not know what a person was shown. The plan a client asked
for earlier is a different fetch from the one the daemon makes when it
accepts the restore; if the repository changed between the two, the restore
goes by the daemon's. The daemon therefore says it itself: each `privilege`
check of the plan a run is held to is a warning event,
`containers.restore_allows`, with `name`, right after `restore.started`.

**The command line** prints the `privilege` checks to stderr before it sends
the restore — "This restore creates containers that are allowed more than an
ordinary container is:" and one line each — where neither `--quiet` nor
`--json` silences them, as it does with what is removed. They are also rows
of the plan it prints first.

#### A replaced volume is copied first

*The gap.* `replace` deleted a volume and nothing kept what was in it
(5.2 asked for a copy; 8.13 did not build one).

`options.safety_copy` for containers, **default `true`**; a request without
the field keeps a copy. It means something only where a volume is deleted:
`replace`, and `volumes_only` with `replace_volumes`.

- **The plan** has a step of kind `safety_copy` per deleted volume ("Copy
  the volume NAME as it is now to FILE, unencrypted"), after every `stop`
  and before the first `remove_container` or `remove_volume`;
  `safety_copies: [{ volume, file, bytes }]`, where `bytes` is the size the
  engine reports for the volume, when it reports one; `safety_free_bytes`;
  a second `space` check, "Keeping a copy of the volume NAME before deleting
  needs about X in DIR; Y is free." (`info` when the engine did not say how
  large a volume is); the volume's row reads "copied to a file on this
  computer, then deleted"; and a note: "Before a volume is deleted it is
  copied, as it is now, to a file in DIR. That file is not encrypted, and
  superbackup never deletes it: delete it yourself once you are sure of the
  restore."
- **Too little room** is `space` / `blocked`, with the numbers — "Keeping a
  copy of the volume NAME before deleting needs about X in DIR and Y is free
  there." — and the choice `safety_copy=false`. The executor makes the same
  check before its first step and refuses the same way.
- **With `safety_copy: false`** there is no such step, `safety_copies` is
  empty, and the plan warns: "No copy is kept of the volume NAME before
  deleting. Once that is done, this backup is the only copy of what was
  there."
- **Where.** `<data dir>/volumes-replaced/<volume>-before-restore-<UTC
  time>.tar`, beside `wsl-replaced`. As for a replaced distribution, the
  time in a plan's file name is the time of that plan; the result names the
  file that was written.

**What the executor does.** A replace now stops *every* container it
replaces before it removes any (the planner's order changed: all `stop`,
then all `remove_container`, then `remove_volume`). After the last stop and
before the first removal, each volume to be deleted is copied: a helper
container is made with the volume mounted **read-only**, is never started,
`GET /containers/HELPER/archive` is streamed to the file, and the helper is
removed — the path a backup reads a volume by. The file is made with
`create_new`, in a folder private to the account, and is flushed and synced
before anything is removed; a file of that name that is already there is
never written over, and that is a failure. Nothing opens the archive: it is
the engine's own archive of the person's own volume, and superbackup neither
scans nor unpacks it.

- **A copy that fails, stalls or is cancelled removes nothing.** No
  container has been removed and no volume deleted at that point; what was
  stopped is started again; a half-written file is deleted (never one this
  run did not make). The error: "The volume NAME could not be copied to FILE
  first, so it was not deleted and nothing was removed: …".
- **A volume is not deleted without its copy.** `remove_volume` refuses a
  volume for which this run holds no copy — "The volume NAME was not
  deleted: no copy of it had been made first." — unless the engine says the
  volume is not there.
- **A finished copy is never deleted by superbackup**, whatever happens
  next. The result (`containers.restored`, `result.safety_copies`) and the
  `left` of every failure after it (`left.safety_copies`) name it, and the
  sentence of either ends: "A copy of the volume NAME is at FILE, as it was
  before this restore: it is not encrypted, and superbackup does not delete
  it."

**The command line.** `--no-safety-copy` (with `--replace` or
`--replace-volumes`; a usage error elsewhere). Before the restore is sent,
with what is removed and likewise not silenced: "Each volume is copied to a
file first. The file is not encrypted, and superbackup never deletes it:"
and `VOLUME -> FILE` for each; or "No copy of a deleted volume is kept
(--no-safety-copy): this backup is then the only copy of what was in it."
Afterwards a `Safety copy` line per file.

To put a copy back by hand: the file is made the way a backup's
`volumes/NAME.tar` is, and goes back the way every snapshot's `RESTORE.txt`
says one does — `docker volume create NAME`, `docker container create --name
sb-restore -v NAME:/v IMAGE`, `docker cp - sb-restore:/v < FILE`, `docker rm
sb-restore`. **Unverified** on a real engine, like the copy itself.

#### A request the daemon cannot read

*The gap.* A line that did not parse as a request was answered under id 0
with the parser's own sentence. The client matches replies by id, logged
that one and dropped it, and the caller waited sixty seconds to be told the
daemon had not answered. And the parser's sentence quotes the request —
`invalid type: string "…", expected u16` — which can hold a passphrase.

The daemon now reads such a line a second time, as loose JSON, for its `id`,
and answers under it (`ipc/unread.rs`). The error is `ipc`, with the hint
"Send `{"cmd":"schema"}` for the accepted requests.", and its message is
built from fixed sentences and from names this build defines:

| The line | The message |
|---|---|
| Not JSON | The request could not be read: the line is not JSON, from its character N on. (Or: it ends before it is complete.) Under id 0: there is no id to read. |
| JSON, not an object | The request could not be read: the line is JSON, but not a JSON object. |
| No or wrong `type`, `id`, `protocol`, `body`, `cmd` | … it has no `type`, which is `request` or `cancel` / its `id` is not a whole number that is 0 or more / its `body` is not a JSON object / … |
| A command this build does not have | The request could not be read: it names a command this daemon does not know. The name is not repeated. |
| A known command that does not fit | The `job.run` request could not be read: it has no `job`. / … it holds text where a boolean was expected. / … it holds a word that is not one of the choices there are (`as_new`, `replace`, …). |

Of the parser's sentence only two things are used: the name of a field a
type requires (written by the type), and what was expected (likewise); never
what was found. As a last check, a message that would contain any text value
of the request three characters or longer is replaced by "The request could
not be read: it does not have the form this daemon expects." The client now
logs only the code of an error that names no request. Nothing logs the line.

Not changed: an unreadable line still costs nothing against the connection's
rate limit, as before.

#### `name` on the lifecycle events

`containers.started`, `containers.stopped` and `containers.restarted` — the
events of the `containers.start`, `.stop` and `.restart` requests — carry
`name`, the container's name as the engine gave it, without control
characters and cut at 80. The window's "left stopped" notice can clear
itself on a later `containers.started` or `containers.restarted` of that
name; it does not yet.

#### What the window needs from this

- Draw `privilege` checks as what they are before the confirmation, the
  socket first as it comes; they have no control that makes them go away.
  A `description` check blocks, and its choice is `choice=volumes_only`.
- The safety copy is a toggle on `options.safety_copy`, on by default, shown
  only when `replaces` holds a `volume:` key. Show `safety_copies[].file`
  and the note; after the run, `result.safety_copies[].file`. On
  `restore.failed`, `fields.left.safety_copies`.
- `containers.restore_allows` events of a run are the daemon's own record
  of the same warnings.
- The mock (`MockHandler`) shows one `privilege` check in its `as_new` and
  `replace` plans, and the `safety_copy` step, `safety_copies` and the
  second `space` check in its `replace` plan.

---

## 9. Answers to the design's assumptions

The UX design (`design/redesign/sections/SECTIONS_SPEC.md`, §19.1–19.2) lists
what it assumed about Docker and WSL. Each gets a verdict here: **CONFIRMED**,
**WRONG** (with what is true), **PARTLY**, or **UNVERIFIED**. Numbers follow
that document.

### 9.1 Its fifteen assumptions (§19.1)

| # | Assumption | Verdict |
|---|---|---|
| 1 | A named volume can be read while its container runs, through a read-only mount into a short-lived helper; the copy is only crash-consistent; hence Stop / Pause / Copy while it runs | **CONFIRMED on Kiri** (Measured, 2.3: identical bytes from a running, paused and stopped owner and from a never-started read-only helper). One refinement: the helper is never *started*, so it runs no code and needs no particular image. "Crash-consistent" is right for Pause; for a live copy it is weaker than that — files can be torn. Other engines: UNVERIFIED, see 9.2 q1 |
| 2 | Pause stops writes but does not flush application buffers; may be unavailable on some engines | **CONFIRMED.** Kiri's pause is a real cgroup-v2 freeze (Read) and the archive works on a paused container (Measured). The planner takes "can pause" per engine and falls back to Stop with a warning. Rootless-cgroup-v1 and Windows containers lacking it: UNVERIFIED |
| 3 | Stop and start by API are reliable; Compose order can be reproduced | **CONFIRMED**, with one trap. Order comes from the `com.docker.compose.depends_on` label (Measured: present, `service:condition:restart`), so no compose file is needed. Stop/start are idempotent: `304` when already in that state (Measured). **The trap:** a `--rm` container is deleted when stopped and cannot be started again — the planner pauses those instead (3.1) |
| 4 | A container stopped by a run is always restarted, even if superbackup dies | **CONFIRMED as a design, built in this branch**: the journal (3.6) is written and fsynced *before* each stop, and `recover()` on the next daemon start returns what to resume. What it cannot cover: the daemon never starting again (uninstalled, machine off), or the engine being down at recovery — the entry is kept and retried, and the Dashboard alert the design describes ("left stopped by a failed backup" with a `Start` button) is still needed for those. Keep the alert; the promise in the banner holds |
| 5 | A WSL 2 distribution must be stopped for a consistent whole export; exporting a running one terminates it or is inconsistent | **CONFIRMED, and stronger:** `wsl --export` **force-terminates the distribution itself**, for tar and vhd, WSL 1 and 2 (Read from WSL 2.6.3 source, 6.3; not executed). There is no "live whole export". The amber note stays; "it will be stopped" is literally what WSL does |
| 6 | Export runs at 60–80 MB/s; export size is close to "used inside", not the vhdx size | Size: **CONFIRMED** (Read: the tar is bsdtar over the mounted filesystem; `--format vhd` is the whole vhdx). Speed: **UNVERIFIED** — no export was run and nothing published gives a number. 60–80 MB/s is a reasonable conservative first guess; replace it with the measured rate after the first run, as the design already intends |
| 7 | Exports and full image copies go through a staging folder; staging needs room for the largest item; a restore needs staging + imported size at once | **CONFIRMED as the v1 design, and a little worse than assumed.** Streaming into kopia *works* (Measured: `snapshot create --stdin-file`), but staging is still the right default — see 9.2 q2 for why. **Correction:** staging needs room for **everything one run stages together**, not the largest item: a containers job stages all its volumes and full images, then snapshots the folder once. (A WSL job with several distributions can export, snapshot and delete one at a time, so there "largest item" is right.) Restore: confirmed, both exist at once |
| 8 | Weekly tar exports deduplicate well | **WRONG with kopia's defaults, CONFIRMED with one policy change.** Measured (4.2): 62 small edits to a 412 MB volume tar cost **257.6 MB (62 %)** under the repository's default 4 MiB splitter, and **10.3 MB (2.5 %)** with a `DYNAMIC-128K-BUZHASH` splitter set by policy on that source alone. With the policy, "later runs upload only what changed" is true to within a few percent. Measured on a volume tar; a real distribution export is UNVERIFIED. Tar vs VHD: 9.2 q3 |
| 9 | `wsl --import` resets the default user to root; `[user] default=` in `/etc/wsl.conf` restores it | **CONFIRMED** (Read: import registers with uid 0; `wsl.conf` is applied at every start). `wsl --manage <d> --set-default-user` exists from 2.4.4 and is the cleaner fix where available; writing `wsl.conf` works everywhere. If the tar already has the `[user]` section, nothing needs doing |
| 10 | A whole-distribution snapshot can be browsed for single files | **WRONG as stored.** The export is one tar file in the snapshot; kopia cannot look inside it. What is possible: an index written beside the tar at backup time (4.3) makes *browsing* instant, but *extracting* one file means streaming the tar out of the repository up to that file — for a 31 GB export on a cloud destination, most of a full download. Recommendation: keep "Copy single files out of it" only with the honest cost in its body ("downloads the export first"), or drop it for whole-distribution snapshots and point at a folders job, which is the same trade the design already describes. The same applies to files inside a volume, where it matters less because volumes are small |
| 11 | Utility distributions can be recognised by name | **CONFIRMED** for `docker-desktop*`, `kiri`, `rancher-desktop*`, `podman-machine-*` (6.2), with two additions: Kiri can live inside an ordinary `Ubuntu*` distribution (recognisable from `KiriWslDistro` on its containers), and Kiri's *machines* (`kiri machine create dev`) are ordinary user distributions with user data — they must **not** be hidden. The per-distribution `Treat as managed` switch is worth having |
| 12 | An image without `RepoDigests` was built locally | **CONFIRMED in the direction that matters.** Measured: the 2 of 11 images here with no digest are the two built by compose. The reverse does not hold — an image pulled and then *loaded* from a tar also has none — but "kept in full" is the right outcome for both |
| 13 | Volume sizes are obtainable in a second or two without walking them | **PARTLY.** `GET /system/df` gives every volume's size in one call: **2.7 s** here (Measured). But on Kiri it wakes the engine VM and may take up to 120 s (Read), volume *inspect* has no size at all, and driver-backed volumes report `-1`. Show `…`, fetch once, cache, and say "at least" when any is unknown — as the design already allows |
| 14 | Compose projects are discoverable from labels, with config paths readable from Windows even when started inside WSL | **CONFIRMED** for projects started from Windows (Measured: `working_dir` and `config_files` are Windows paths). **UNVERIFIED** for projects started inside a distribution: the labels then hold Linux paths and do not say which distribution (2.7). `\\wsl.localhost\<distro>\…` works when the distribution can be identified. **And a project that is fully down cannot be discovered from containers**: `compose down` removes them. Its *name* survives on its volumes and networks (Measured: 4 volumes and 1 network here carry `com.docker.compose.project`), but not its files or working directory. `compose stop` leaves the containers and everything stays discoverable |
| 15 | Restoring a volume is writing files into a fresh volume through a helper, preserving owners and modes | **CONFIRMED** (Measured, 5.1): owners, modes, mtimes, symlinks survive. On Kiri, device nodes and FIFOs come back as empty files, hard links as separate files, xattrs not at all (2.3) |

### 9.2 Its twelve questions (§19.2)

**1. Which consistency modes work on which engine?**

| Engine | Stop | Pause | Copy while it runs |
|---|---|---|---|
| Kiri 0.3.2 | yes — Measured | yes — Measured | yes — Measured |
| Docker Desktop, dockerd on Linux, Rancher Desktop (dockerd) | yes | yes | yes — all UNVERIFIED here; these are long-standing Docker behaviours |
| dockerd rootless | yes | only with cgroup v2 — UNVERIFIED | yes — UNVERIFIED |
| Podman (compat socket) | yes — UNVERIFIED | rootless needs cgroup v2 — UNVERIFIED | UNVERIFIED: whether its archive call reads volumes of a never-started container is the thing to test first |
| Windows containers | not supported in v1 | no | no |

The planner hides nothing itself; it reports per engine whether pause is
available, and the sheet should hide the option on that.

**2. Can a volume and a `wsl --export` be streamed into kopia?** Plainly: **yes,
it works, and staging is still the right default for containers.** Measured:
`docker cp … - | kopia snapshot create <virtual path> --stdin-file volume.tar`
produced a restorable snapshot at about 250 MB/s. Three reasons not to build
on it first: the containers stay stopped for the whole *upload* instead of a
local copy; each stream is its own snapshot, so one backup becomes several
that retention can separate; and with the small splitter that makes tars
deduplicate, stdin was eight times slower than a file (33.6 s against 4.1 s
for 412 MB). For **WSL** the balance is different — nothing is waiting to be
restarted once an export has begun, and 30 GB of free disk is a lot to ask —
so streaming is worth adding there as the low-disk mode (milestone 5). The
Staging card stays; its text should say "room for everything one backup
stages", and it could later grow a "stream instead when there is not enough
room" switch for WSL.

**3. Tar or VHD for WSL exports?** **Tar.** Not measured (no export was run),
but the reasoning is not close: a vhdx is the size of the disk rather than the
data, ext4 scatters small metadata writes across it (the worst case for
chunk-per-change deduplication), and both formats stop the distribution
anyway. VHD's one merit is the fastest restore (`--import-in-place`, no
unpacking). Offer tar only.

**4. What can the daemon guarantee about restarting what it stopped?** See
assumption 4. For distributions: an export leaves the distribution *stopped*
and "starting it again" only boots it — the terminals and servers that were
running are gone and are not brought back. The promise for WSL is "it is
started again", not "it is as it was".

**5. How long does `docker stop` take; is 30 s right; per container?** A
well-behaved container stops in about a second; one whose PID 1 ignores
SIGTERM takes the full timeout and is then **killed** (Measured: `t=2` → 2.1
s). 30 s is a sensible default — more generous than Docker's own 10. Yes, per
container: honour `StopTimeout` when the container has one (that is compose's
`stop_grace_period`), and the stop *signal* is honoured by the engine without
our help. **One wording in the design is wrong:** "after that it is left
running and the run reports it" — the engine has no such operation. After the
timeout the container is killed, like `docker stop`. Suggested wording: "If it
has not stopped after 30 s it is stopped forcibly, as `docker stop` does."

**6. Database dumps as a fourth mode?** Yes, later (milestone 6). The detection
table ships now and already drives "always stop known databases"; recipes
exist for Postgres, MySQL, MariaDB, MongoDB and Redis and have not been run
(3.4). A fourth card shown only for those images is the right shape.

**7. Does anything need administrator rights?** **No**, with caveats. Measured:
every engine call in this document — list, stop, pause, archive, create,
remove, image save and load — and every WSL read ran from a non-elevated
process. Kiri's pipe grants the current user (Read). Docker Desktop's pipe
needs membership of `docker-users`, which its installer arranges — UNVERIFIED.
`wsl --export`, `--import`, `--unregister` act on the user's own registrations
under `HKCU` and need no elevation — UNVERIFIED by execution. The one thing
that does not work is the *opposite* of elevation: a LocalSystem service
cannot see the user's distributions or contexts (1.5).

**8. What identifies "the same container" across recreations?** Not the id —
it changes on every `compose up`. For a Compose container: **project +
service + container number**. Otherwise: **name**. Both within an engine. The
manifest stores id, name, project, service and number for every container, and
exposes one stable key built that way, which is what *Last backed up* and
snapshot history should join on. The design's assumption is right.

**9. Is the context name enough to identify an engine in a job?** **No — store
the endpoint.** A context name is an entry in one account's `~/.docker`, it
can be re-pointed, and the daemon may run as an account that has no such file.
The job stores the endpoint and keeps the context name beside it for display
and for `docker --context` in terminals. An engine *id* does not help: Kiri's
`/info` reports the constant `"kiri"` (Read). "Follow the docker command's
current context" is fine as a GUI setting for what the *screens* show; a job
must not follow it.

**10. Can superbackup start an engine, and how does it know whose a context
is?** Ownership is inferable three ways, all cheap: the endpoint
(`//./pipe/kiri`, `dockerDesktopLinuxEngine`), the context's name and
description (`"Kiri (WSL2)"`, `"Docker Desktop"` — Measured), and, when it is
running, `/version`'s `Platform.Name` (`"Kiri"` — Measured). The core module
classifies engines this way. Starting one means launching that product's own
program — `kiri start` exists (Read, Kiri's README); Docker Desktop has its
executable and, in recent versions, `docker desktop start` — UNVERIFIED, and
not attempted. Feasible for the two known products; "Start it, then try
again" for the rest is the right fallback.

**11. Windows containers?** **Not supported in v1**, as assumed. They are
detectable (`Ostype: windows` on `/_ping`; `Platform` on a container) and the
planner excludes them with a reason the list can show.

**12. Can a container be recreated faithfully from `docker inspect`?** Closely,
not perfectly. Recreated: image, command, entrypoint, environment, working
directory, user, labels, ports, mounts, restart policy, networks with aliases
and static addresses, capabilities, privileged, resource limits, ulimits,
sysctls, devices, device requests (GPUs), healthcheck (it is in
`Config.Healthcheck` when the container overrides the image's), log driver,
stop signal and timeout. **Lost or different:**

- the **id**, so anything that referred to it by id;
- the **writable layer** — files changed outside volumes (2.8);
- **logs** and exit history;
- **anonymous volumes** get new names unless captured and remapped;
- IP and MAC addresses unless they were fixed;
- **Swarm secrets and configs** — not ordinary container state at all; compose
  `secrets:` on a plain engine are just bind mounts and are recorded as such;
- a `container:<id>` network or PID mode must be rewritten to the new id;
- environment values that came from the *host* when the container was made
  are kept as the values they had, which is what you want from a backup but
  not the same as re-running compose.

For a Compose service the faithful way is not inspect at all: restore the
files and volumes and let `docker compose up` create it (5.1). Inspect-based
recreation is for containers that have no compose file.

### 9.3 Two things the design could not have known

- **"Space on the engine" (§8.4) cannot be checked.** The Engine API has no
  free-space figure for the engine's disk. Short of running `df` in a helper
  — which would be the only place this feature runs code in a container — the
  check has to be dropped, or reduced to the host drive that holds the
  engine's virtual disk on WSL-based engines.
- **A containers job must refuse a folder-mirror destination** (8.6). The
  mirror is not encrypted, and `inspect.json` holds every environment variable
  of the container. The "Send it to" list should show mirror destinations
  disabled, with that reason.

---

## 10. Everything UNVERIFIED

Collected, so none of it is mistaken for fact.

1. Behaviour of real **dockerd**, Docker Desktop, Podman, Colima, OrbStack and
   Rancher Desktop on every point measured against Kiri: archive on a stopped
   or never-started container, archive fidelity (hard links, xattrs), image
   save format and whether layers are compressed, image id surviving
   save/load, `304`/`409` status codes, events shape.
2. The socket and pipe paths of every engine other than Kiri and Docker
   Desktop's context entry (table in 1.1).
3. The DACLs of `docker_engine` and `dockerDesktopLinuxEngine`, and so whether
   a LocalSystem service can open them.
4. Podman's reported API version and whether its compat API implements the
   archive calls on a never-started container.
5. Windows containers: `cmd.exe` as the shell; archive semantics.
6. Docker Desktop's bind-mount path form (`/run/desktop/mnt/host/c/…`).
7. Compose projects whose files live inside WSL (2.7): the lookup was designed
   and not exercised.
8. The database dump commands in 3.4: not run.
9. The first kopia version with `policy set --splitter`; and why stdin
   snapshots were eight times slower than file snapshots at 128K.
10. Every `wsl --export` / `--import` / `--unregister` / `--manage` behaviour:
    read from source and help text, never executed. In particular export
    speed, export size, stdout with `--format vhd`, deduplication of real
    exports from day to day, and whether a distribution can be started while
    it is being exported. **This is still true now that the export path is
    built (8.10):** the code that runs `wsl --export NAME FILE` and
    `wsl --distribution NAME --exec true` has only ever been given a pretend
    machine. Unverified on a real one, specifically: that the export's exit
    status is zero on success and not otherwise; what a killed export leaves
    in the file and whether the distribution is left stopped; that `--exec
    true` boots a stopped distribution and returns; how long any of it
    takes; and that `wsl --list` shows the distribution as stopped once the
    export begins, which is what the "wait for it to stop" option reads.
11. `tar` from inside a distribution as a whole-system backup: not run.
12. The inbox (pre-Store) `wsl.exe`: its listing format, name rules and flags.
13. The forced stop before export on WSL older than 2.6.2 (hard stop assumed).
14. The state words of `wsl --list --verbose` in languages other than
    English. The parser goes by shape and treats a word it does not know as
    "might be running", so a translation costs a needless warning, not a
    wrong backup.
15. From building the client (`crates/core/src/containers`): the streamed
    (chunked) `PUT …/archive` and `POST /images/load`, and helper creation
    with `HostConfig.Binds`, on any engine but Kiri; building the
    `superbackup/helper:1` image through the Rust client on a real engine
    (the request was run by hand in section 2.3; the client's version of it
    is tested against a pretend engine only, because the real-engine tests
    create nothing that is not named `sbtest-…`); that an engine refuses to
    delete a volume a stopped container refers to (assumed by the restore
    planner, which blocks instead of trying); and the anonymous volume a
    `VOLUME`-declaring image gives a never-started helper.
16. From building the backup (8.10): the executor on any real engine but
    Kiri, and on Kiri anything but the one path the ignored test takes — one
    container stopped, one small volume read through a helper, started
    again. Still answered only by the pretend engine: pause and unpause;
    several containers stopped in order; `GET /images/get` for an image of
    real size, read to disk with a stall timeout; a volume of real size; a
    cancel, a timeout or a crash in the middle; that a paused container's
    volume reads through a helper while it is paused; and the
    `POST /images/create?fromSrc=-` import through the Rust client (item 15).
17. A containers or WSL job through a real kopia: that `policy set <path>
    --splitter=DYNAMIC-128K-BUZHASH --compression=none` is accepted for the
    staging path by the kopia version superbackup installs, and what a second
    run of an unchanged job adds to a repository. The stand-in for kopia
    records that the command was issued, before the snapshot, for the right
    path; it cannot say what kopia does with it. 4.2's figures were measured
    with kopia directly on volume archives, not through a job.
18. The two download speeds behind a WSL plan's downtime range (60 and
    150 MiB/s), and the two behind a containers plan's (100 and 150 MiB/s):
    chosen, not measured.
19. Recovery when the engine comes up late: the one-minute retry was tested
    by calling the recovery pass again after the pretend engine appeared, not
    by waiting on the timer.
20. Anything in 8.10 on Linux or macOS. It was written to be portable — WSL
    is behind `cfg(windows)` and the `Host` seam, paths are built with
    `Path`, no test runs a shell — and was run on Windows only.
21. From building restore (8.13): **every restore on a real engine.** No
    container, volume, network or image has been restored onto a real
    Docker engine by this code; all of 8.13 was run against a pretend one.
    Specifically unverified: that `POST /volumes/create` returns the labels
    of a volume that already existed (the check that a volume is this run's
    to fill depends on it; Kiri and dockerd are both believed to); that a
    create request rebuilt from a real `inspect` document is accepted, for
    the fields a real engine fills in that the pretend one does not; that
    `PUT …/archive` on a never-started helper writes into the mounted
    volume and keeps owners and modes when driven by this client (measured
    by hand on Kiri in 2.3, never through `restore`); `POST /images/load`
    of an archive of real size; and how long any of it takes.
22. What a real engine does with a hostile archive. `tarsafe::scan` refuses
    the shapes listed in 8.13 before an engine sees them, and is tested
    hard. Whether dockerd's own unpacking (believed to run chrooted into
    the container's file system) confines an archive that got past a
    scanner is not known here and not relied on.
23. Pulling: `POST /images/create?fromImage=…` by digest through this
    client, the way a reference is split into name and tag or digest, and
    what an engine answers when the registry wants a sign-in.
24. That an engine refuses a network whose address range is taken with the
    status this client treats as "try without the range" (a refusal or a
    conflict), and that the network it then makes is usable.
25. **Every `wsl.exe` command a restore runs**: `--import NAME FOLDER
    FILE`, `--unregister NAME`, `--manage NAME --set-default-user USER`.
    None has been executed, by this code or by hand, on any machine. The
    argument lists are built from the help text and the WSL source and are
    tested as lists. Unverified: exit codes; that `--unregister` deletes
    the disk and that `wsl --list` no longer shows the name immediately
    afterwards (a restore refuses to import if it still does); what a
    killed `--import` leaves registered; that an import into a folder that
    held the old disk succeeds once the old one is unregistered; that the
    safety export of a running distribution is complete; and the default
    user's name being resolvable from what the backup recorded.
26. Recovery after a real crash. Killing a restore was simulated by
    dropping the run at each step with the journal on disk, not by killing
    a process; "what a timed-out call left" by an engine that carries out
    a request and never answers.
27. Anything in 8.13 on Linux or macOS. Written to be portable in the same
    way as 8.10 and run on Windows only; the WSL restore is refused there
    by the plan, and `save_export` and `extract` are plain file writes.
28. From building 8.15, all of it against the pretend engine and the
    stand-in for kopia only. Unverified on a real engine: that
    `GET …/archive` of a volume mounted read-only in a never-started helper
    gives the whole volume when driven by `restore` (a backup reads a volume
    the same way; item 16); that the file it gives goes back with
    `docker cp -` as a backup's does; that `/system/df` reports a volume's
    size, which is what the room for a copy is checked against (an engine
    that does not gets an `info` check and no refusal); that a create
    request carrying `UTSMode`, `UsernsMode` or `DeviceCgroupRules` is
    accepted as replayed; that the list of names an engine's socket goes by
    (8.15) is complete — a socket under another name is said as an ordinary
    folder of the computer, not as the socket; what a real `inspect`
    document holds in `Mounts[].VolumeOptions` and `SecurityOpt` beyond the
    shapes tested; and that one `kopia restore` of a snapshot's
    `containers/` folder is as quick against a remote repository as it is
    small. Unverified anywhere: a container created stopped with a restart
    policy of `always` is believed to be started by the engine when the
    engine next starts, whatever a restore left it as.

## 11. Evidence log

Throwaway resources created for this document, all labelled
`superbackup.test=1`, all named `sbtest-19569632-…`, all removed by id:
containers `-run`, `-helper`, `-put`, `-gen`, `-log`, `-scratch`; volumes
`-vol`, `-vol2`, `-big`; image `-img:1`. Final `docker ps -a`, `docker volume
ls` and `docker images` filtered on the label were empty.

No existing container, volume, image or network was stopped, changed or
removed. Read-only calls against the engine: `/_ping`, `/version`, `/info`,
`/containers/json`, `/images/json`, `/volumes`, `/networks`, `/system/df`, and
`GET /images/alpine/get`. WSL: `--version`, `--help`, `--list` and a registry
read; nothing else.

The client's own tests against the real engine
(`crates/core/tests/containers_real_engine.rs`, all `#[ignore]`d) were run
against Kiri and passed. Each run creates, under a fresh `sbtest-<random>`
name and the same label, two volumes, three never-started helpers and one
never-started bystander container (the volume round trip), or one container
that is started, paused, resumed and stopped (the lifecycle test), and removes
exactly those by id. The listings filtered on the label were empty afterwards,
and the engine's containers (with their states), volumes and images were
compared before and after and were identical.

Kopia: the managed binary, run with a throwaway password against repositories
under the session's temporary directory with their own `--config-file`,
cache and log directories. No existing repository or config was opened.
