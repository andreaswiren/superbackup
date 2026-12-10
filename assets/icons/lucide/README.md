# Lucide icons

The interface's icons: 144 SVG files copied, unmodified, from
[Lucide](https://lucide.dev) — <https://github.com/lucide-icons/lucide>.

| | |
|---|---|
| Pinned release | **1.89.0** |
| Commit | `e284334dbe0a2d4ec1d6656f829b9c86355b9d8a` |
| Source | `https://raw.githubusercontent.com/lucide-icons/lucide/1.89.0/icons/<name>.svg` |
| Licence | ISC, with an MIT portion for icons derived from Feather — see [`LICENSE`](LICENSE) |

Every file here comes from that one tag. Do not mix releases: Lucide redraws
icons between versions, and a set taken from two of them has two hands in it.

Nothing in this directory is generated and nothing here is edited. The stroke
width, the colour and the size are decided where the icon is drawn, in
`crates/app/src/gui/icons.rs`; the `stroke-width="2"` in each file is ignored
on purpose (the interface draws at 1.5 — `design/DESIGN_SYSTEM.md` §5.1).

## How they are used

`crates/app/src/gui/icons.rs` embeds each file with `include_str!`, and
`crates/app/src/gui/icons/svg.rs` parses it into polylines the first time the
icon is drawn. There is no SVG library behind this: the parser understands
exactly what Lucide writes — `path`, `circle`, `ellipse`, `rect`, `line`,
`polyline`, `polygon` on a `0 0 24 24` view box — and refuses anything else.
A file it cannot read is a failing test (`every_icon_parses_and_stays_on_the_grid`),
not a blank space in the interface.

## Adding an icon

1. Find it at <https://lucide.dev/icons> and check that it exists **at the
   pinned tag**, under the name the tag uses. The website shows the newest
   release, which may have renamed it since.
2. Download it into this directory, from the tag and not from `main`:

   ```bash
   curl -fsSLo assets/icons/lucide/<name>.svg \
     https://raw.githubusercontent.com/lucide-icons/lucide/1.89.0/icons/<name>.svg
   ```

   It is data. Nothing in it is run, and nothing else from the Lucide
   repository is needed — no package, no build step.
3. Add one line to the `lucide!` table in `crates/app/src/gui/icons.rs`:
   the variant on the left, the file name without `.svg` on the right. The
   variant is the file name in CamelCase (`folder-plus` → `FolderPlus`); a
   test holds new variants to that.
4. Run the icon tests and draw the sheet:

   ```bash
   cargo test -p superbackup --bin superbackup icons
   cargo test -p superbackup --test gui_app -- --ignored icon_sheets
   ```

   and **look at** `design/screenshots/icons.png` (a 2x display) and
   `design/screenshots/icons-1x.png` (an ordinary one). The tests know that
   an icon parsed and stayed on the grid. Only an eye knows that an arc bent
   the right way.

A file that is here and not in the table, or in the table and not here, fails
`the_table_and_the_directory_agree` (or the build).

## Moving to a newer release

Replace **every** file and `LICENSE` from the new tag, update the tag and
commit above and in `docs/compliance/THIRD_PARTY.md`, then run the steps under
"Adding an icon" from 4. Expect renames: a file that has gone has usually
moved, and Lucide's `icons/<name>.json` at the new tag lists the previous
names under `aliases`. Change the right-hand side of the table and leave the
variant alone.

## Names that have moved

The enum in `icons.rs` predates these files, and Lucide has renamed a number
of icons over the years. Where a variant's name and its file's name differ,
this is why. The variant is kept so that no call site had to change; the
current name is also available as an alias (`Icon::CircleCheck` is
`Icon::CheckCircle`).

| Variant | Name it was written against | File at 1.89.0 |
|---|---|---|
| `History` | `history` | `rotate-ccw-clock` |
| `FilterX` | `filter-x` | `funnel-x` |
| `Trash` | `trash-2` | `trash` |
| `CheckCircle` | `check-circle-2` | `circle-check` |
| `AlertTriangle` | `alert-triangle`, later `triangle-alert` | `triangle-exclamation-point` |
| `XOctagon` | `x-octagon` | `octagon-x` |
| `MinusCircle` | `minus-circle` | `circle-minus` |
| `MoreHorizontal` | `more-horizontal` | `ellipsis` |
| `MoreVertical` | `more-vertical` | `ellipsis-vertical` |

Icons added after the files arrived are named for the file, and where the
name people still search for is an older one, that is the alias:

| Asked for as | File at 1.89.0 | Variant | Alias |
|---|---|---|---|
| `home` | `house` | `House` | |
| `shield-alert` | `shield-exclamation-point` | `ShieldExclamationPoint` | `ShieldAlert` |
| `fingerprint` | `fingerprint-pattern` | `FingerprintPattern` | `Fingerprint` |
| `circle-alert` | `circle-exclamation-point` | `CircleExclamationPoint` | `CircleAlert` |
| `circle-help` | `circle-question-mark` | `CircleQuestionMark` | `CircleHelp` |
| `unlink` | `link-broken` | `LinkBroken` | `Unlink` |

## Three that are drawn filled

`play`, `square` and `pause` are outlines here like every other file, and are
painted solid, at three quarters of their size: `DESIGN_SYSTEM.md` §5.4 asks
for "Filled square, not a circle-x" for Stop, and a transport control that is
an outline reads as disabled. That is a decision in `icons.rs`
(`Icon::solid`, `SOLID_SCALE`), not a change to the files.
