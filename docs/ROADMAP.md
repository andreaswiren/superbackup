# Roadmap

What is being built now, what comes after it, and what has been deliberately
put off. An entry under *Later* is a decision not to do it yet, not a promise
of when.

## Now

- **The redesign.** Themes (ten built in, plus custom ones), the grouped
  sidebar, structured settings, and the new-job and new-destination choosers —
  [`design/redesign/SPEC.md`](../design/redesign/SPEC.md) and
  [`design/redesign/sections/SECTIONS_SPEC.md`](../design/redesign/sections/SECTIONS_SPEC.md).
- **Containers.** See what is running, start and stop it, open a terminal in
  it, and back a container up with or without its volumes.
- **WSL distributions.** The same structure as containers: back up, snapshot
  and restore a distribution.
- **Terminal panel**, including elevated terminals, and the git, `gh` and `gt`
  cheatsheets beside it.
- **Google Drive through the Drive API**, with the setup guide inside the app.
- **Dual-pane restore**, dragging files out of a snapshot into place.

## Later

### Image-level backups

Whole-disk or whole-volume images, on Windows and Linux, to any destination a
job can already use. Postponed on 2026-12-10 in favour of the containers and
the redesign. What was worked out before it was put down, so nobody has to
work it out again:

- **Through kopia, not around it.** kopia has no disk-image feature, but it
  will snapshot a stream (`snapshot create --stdin-file`), so the image becomes
  an ordinary snapshot: encrypted, deduplicated, and stored wherever the
  repository is. Uploading an image straight to Drive or S3 would give up all
  three and make every run a full upload.
- **A consistent read needs privilege.** Windows: a Volume Shadow Copy, read as
  raw blocks — administrator rights, so the machine-scope service. Linux: an
  LVM, btrfs or ZFS snapshot — root. A plain ext4 partition has nothing to
  freeze it with.
- **Not a full scan every run.** The plan is changed-file tracking from the
  NTFS file table on Windows (compare this run's digest with the last one's and
  read only the blocks of files that changed), and the storage layer's own
  delta on Linux where it has one (`btrfs send`, `zfs send`, `thin_delta`). No
  kernel driver. A full scan stays as the fallback whenever tracking cannot
  vouch for itself — an unclean shutdown, a disk mounted elsewhere, a missing
  digest — and as a periodic verification.
- **Delta-only reads change the storage shape.** Either a restore walks a chain
  of a full image and its deltas, or the disk is presented to kopia as
  fixed-size pieces so unchanged ones are skipped unread and every snapshot is
  complete. The second is better and is more work.
- **Free space must be skipped**, per filesystem, or the first backup is the
  size of the disk rather than of the data.
- **Undecided: what restore means.** Mounting an image to pull files out, or
  writing it to a second disk, is modest. Rebuilding a dead machine needs a
  bootable recovery medium carrying superbackup and kopia, which is a project
  of its own. This question sets the scope and has not been answered.
- **Unmeasured.** None of the above has been tried. How well kopia
  deduplicates a streamed image is the number the whole design rests on.

### Housekeeping

- Move from `chrono` to `jiff` (with `croner` 5 and `notify-rust` 4.19); the
  advisory ignore in `deny.toml` is due for review on 2027-02-08.
- Code signing for the Windows binaries and installers.
