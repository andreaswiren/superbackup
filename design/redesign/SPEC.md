# superbackup — Redesign specification

Version 2.0 draft · Target: `egui` / `eframe` · Supersedes the parts of `design/DESIGN_SYSTEM.md` named in §14
Companions: `themes.json` (seed values), `mockups/index.html` (twelve frames, referred to below as **M1 … M12**),
`sections/SECTIONS_SPEC.md` (information architecture — the source of truth for what is in the sidebar and menus)

This document is what gets built. Every size is in logical pixels. Every colour is a token; hex values appear
only in the token tables. Where this document and `DESIGN_SYSTEM.md` disagree, this one wins; everything it
does not mention (tray icons, formatting rules, AccessKit rules, the component states in §8 of the old
document) stays as it is.

**Licence boundary.** The visual direction is "in the spirit of" a dark, floating-panel file manager that the
owner likes. That application is AGPL-3.0 and superbackup is MIT, so nothing here was taken from its source,
theme files or icon files: the layout was worked out from screenshots, every colour value below was chosen for
this project and derived by the rules in §4, the icons are Lucide (ISC), and neither its name nor its logo
appears anywhere. Implementers must keep to the same rule: build from this document, not from that program.

---

## 1. Shell layout

The window is one dark **shell** (`bg_rail`) with no internal dividing lines. The top bar, the sidebar and the
status bar are drawn directly on it. Content lives in **floating panels** (`bg_canvas`, 1px `border_subtle`,
radius 10) that sit on the shell with gaps between them. There are at most three: the content panel, the
terminal dock under it, and the cheatsheet to its right. (M1, M5, M6)

```
┌──────────────────────────────────────────────────────────────────────────────┐
│ top bar 40                                                       ─  □  ✕     │
├───────────┬──────────────────────────────────────────────┬───────────────────┤
│ sidebar   │ ╭ content panel ───────────────────────────╮ │ ╭ cheatsheet ───╮ │
│ 232       │ │ header 48                                │ │ │ 340           │ │
│           │ │ body, padding 20                         │6│ │               │ │
│           │ ╰──────────────────────────────────────────╯ │ │               │ │
│           │   gap 6 = drag divider                       │ │               │ │
│           │ ╭ terminal dock ───────────────────────────╮ │ │               │ │
│           │ ╰──────────────────────────────────────────╯ │ ╰───────────────╯ │8
├───────────┴──────────────────────────────────────────────┴───────────────────┤
│ status bar 26                                    [Cheatsheet] [Terminal]     │
└──────────────────────────────────────────────────────────────────────────────┘
```

### 1.1 Regions

| Region | Size | Fill | Notes |
|---|---|---|---|
| Top bar | height **40** | `bg_rail` | See §1.2 |
| Sidebar | width **232**; **56** when window width < 1000 | `bg_rail` | No right-hand divider line. Padding 2 top, 8 left/right, 8 bottom |
| Main column | remainder | `bg_rail` | Right padding **8**. Holds the content panel and, when open, the dock |
| Content panel | fills the main column | `bg_canvas`, 1px `border_subtle`, radius **10** | Top edge touches the top bar's bottom edge; bottom edge touches the status bar's top edge (the two bars supply the visual margin) |
| Gap between panels | **6** vertical (content ↔ dock), **6** horizontal (main ↔ cheatsheet) | `bg_rail` | Each gap is a resize handle, §8.2 and §9.1 |
| Cheatsheet | width **340** (resizable 280–480) | as content panel | Right margin 8. §9 |
| Status bar | height **26** | `bg_rail` | §1.4 |

Constants to change in `theme::size`: `RAIL 208→232`, `RAIL_COLLAPSED 64→56`, `HEADER 56→48`,
`STATUS_STRIP 28→26`, `CONTENT_PAD 32→20`, `CONTENT_PAD_NARROW 24→16`, `RAIL_ITEM_H 36→30`,
`TABLE_HEADER_H 36→30`, `TABLE_ROW_H 42→36`. New: `TOPBAR 40`, `PANEL_GAP 8`, `DOCK_GAP 6`,
`DOCK_BAR 34`, `PANE_HEADER 24`, `FILE_ROW 28`, `CHEAT_W 340`, `DETAILS_W 388`.
New in `theme::radius`: `PANEL = 10`, `PANE = 8` (restore panes, option cards). `CONTROL 6`, `CARD 10`,
`MODAL 14`, `BADGE 5` are unchanged.

Default window 1100 × 720 and minimum 900 × 600 are unchanged. The mockups are drawn at 1440 × 900.

### 1.2 Top bar (40px)

Three zones laid out left / centre / right; the centre zone is centred on the window, not on the space left
over.

| Zone | Contents |
|---|---|
| Left, from x = 14 | Application mark, 15px, tinted `accent` · the word `superbackup` in `SmallStrong` `text_primary` · 28px icon button `panel-left` that collapses/expands the sidebar |
| Centre | **Search field**, 440 × 28, radius 7, fill `bg_raised`, 1px `border_subtle`, 14px `search` icon, placeholder in `Body` `text_muted`, `Ctrl+F` key cap at the right. It is the *current screen's* filter moved here — "Search jobs", "Filter files in workspace", "Search repositories", "Search settings". On a screen with nothing to filter it is hidden, not disabled. Focused: 2px `border_focus` inset |
| Right | **Vault chip**, 26px tall: 14px `lock-open` in `success.mark` + "Unlocked · locks in 30 min" in `Small` `text_secondary`; click locks now (same as Ctrl+L). Then the three window buttons, each 46 × 40: `minus`, `square` (12px), `x`. Hover: fill `lerp(bg_rail, text_primary, 8%)`; the close button hovers to `danger_fill` with white glyph |

The empty parts of the top bar drag the window; double-click toggles maximise.

**Window chrome, two stages.** Stage 1 keeps native decorations and paints the same 40px bar *below* the
native caption, without the mark and without the window buttons; on Windows 11 the caption is tinted to
`bg_rail` (`DWMWA_CAPTION_COLOR`) and its text to `text_primary`, so the two read as one surface. Stage 2
removes decorations (`ViewportBuilder::with_decorations(false)`) and draws the bar exactly as in the mockups.
Stage 2 costs the Windows 11 snap-layout flyout on the maximise button and needs its own resize borders; see
§15.3 before committing to it. Everything else in this document is identical in both stages.

### 1.3 Sidebar (232px)

> **The item list below is provisional.** Which sections exist, how they are grouped (group headers with
> counts, the new Containers and WSL sections, the structure of Settings and of the new-job and
> new-destination choosers) is owned by `design/redesign/sections/SECTIONS_SPEC.md`, which is the source of
> truth for information architecture. What this section fixes is the *geometry and states* of the sidebar —
> width, row and header heights, fills, icon size, selected and hover treatment — and those apply to whatever
> items that document lists. Where that document gives a group header a count, the count sits right-aligned in
> `MonoSmall` `text_muted`, 8px from the row edge, like a row's trailing badge; if it asks for capitals, they are
> plain `Micro` capitals (egui cannot track letters). The mockups here show the item list as it stood when they
> were drawn.

Top to bottom, as drawn in M1:

1. **Machine block**, 46px tall, padding 4 × 8: host name `BodyStrong`/600 `text_primary`; machine id
   `MonoSmall` `text_muted`. 4px gap below.
2. **Dashboard** row.
3. Section header **Backup** → Jobs · Destinations · Storage providers · Restore · Activity.
4. Section header **Developer** → Git · Credentials.
5. Flexible space.
6. **Settings**, **About** — pinned to the bottom, 8px above the status bar.

| Part | Spec |
|---|---|
| Row | height **30**, radius 6, padding 0 × 8, 2px gap between rows. 16px icon, 10px gap, label `Body` |
| Row, rest | no fill; label `text_secondary`; icon `text_muted` |
| Row, hover | fill `lerp(bg_rail, text_primary, 5%)`; label `text_primary` |
| Row, selected | fill `rail_selected_bg`; label `BodyStrong` `text_primary`; icon `rail_selected_marker` (= accent). **No left-edge bar** — the 3px marker of the old rail is gone |
| Row, focused | 2px `border_focus` ring, inset 2px |
| Section header | height **28**, text bottom-aligned at 4px, padding-left 8, `Micro` (11/500) `text_muted`, sentence case, not uppercase (no letter-spacing in egui) |
| Trailing badge | status dot 6px (`danger.mark`) or a count in `MonoSmall` `text_muted`, right-aligned 8px from the row edge. Activity: unread failures. Git: repositories at risk |
| Collapsed (56px) | icon centred in a 40 × 30 row; section headers become a 1px `border_subtle` rule with 8px vertical margin; machine block shows nothing; every row has a tooltip |

The vault state that used to sit at the bottom of the rail moved to the top bar (§1.2).

### 1.4 Status bar (26px)

`Small` `text_muted`, left padding 14. Items left to right, separated by a 1 × 12px `border_subtle` rule with
10px either side: `● Daemon running` (6px dot in the state's mark colour) · `Service: installed and running`
· `superbackup <version>` · `Kopia <version>` · `● <last event>`.

Right-aligned, 8px from the edge, two **panel toggles**, each 20px tall, radius 5, padding 0 × 8, 14px icon:

| Toggle | Icon | Label | Shortcut shown | On state |
|---|---|---|---|---|
| Cheatsheet | `book-open` | Cheatsheet | `Ctrl+Shift+/` | fill `rail_selected_bg`, label `text_primary`, icon `accent` |
| Terminal | `square-terminal` | Terminal | `` Ctrl+` `` | same. With the dock collapsed and sessions alive, a count follows the label (`Terminal 2`); if any of them is elevated the icon is `shield-alert` in `danger.mark` |

Both toggles are hidden on the Locked screen and during onboarding.

### 1.5 Content panel

| Part | Spec |
|---|---|
| Header | height **48**, padding-left 20, padding-right 14. Screen title in **`H2`** (16/600) — not `H1` as before. Sub-screens show a breadcrumb instead: 24px `arrow-left` button, ancestors in `Body` `text_muted` separated by 12px `chevron-right`, current page in `H2`. Actions right-aligned, 8px apart, primary last |
| Body | padding 4 top, 20 sides and bottom (16 when window width < 1000) |
| Scrolling | the body scrolls; the header does not. No header divider line — the header shares the panel fill |
| Cards inside | `bg_surface`, 1px `border_subtle`, radius 10, padding 16 (unchanged) |
| Section header inside | height 32, 18px above: title `H2` + count pill + right-aligned ghost action |

**Rounded-corner clipping.** egui clips to rectangles. Content that scrolls to a panel edge would show square
corners poking through the radius. After painting a panel's contents, paint four corner masks in `bg_rail` and
re-stroke the 1px border on top. This applies to all three panels.

### 1.6 Details pane (new pattern, M2)

List screens may show a **details pane** at the right of the content panel instead of navigating away:
width **388**, 12px gap from the list, `bg_surface`, 1px `border_subtle`, radius 10, padding 16. It shows the
selected row: title row (18px kind icon in `accent`, name `H2`, status badge, 24px `x` to close), actions row
(compact buttons), a key/value block (label column 92px `text_muted`), and a short history list. `Enter` on
the row or "Open" in the pane goes to the full page as today. Below window width 1180 the pane is not offered
and a click navigates as before. Used by Jobs first; Destinations and Activity can adopt it later.

---

## 2. Density and type

### 2.1 Type

No new type styles. The twelve in `theme::Type` are the whole scale; what changes is where they are used.

| Style | Size / line | Weight | Used for in the redesign |
|---|---|---|---|
| `Display` | 24 / 32 | 600 | Machine name on the lock card; onboarding headlines |
| `H1` | 20 / 28 | 600 | Onboarding step titles only. **No longer used for screen titles** |
| `H2` | 16 / 24 | 600 | Screen title in the panel header, card titles, modal titles, panel titles |
| `H3` | 14 / 20 | 600 | Field labels, sub-section headers |
| `Body` | 14 / 20 | 400 | Default. Sidebar labels, table cells, menu items, search field |
| `BodyStrong` | 14 / 20 | 500 | Button labels, selected sidebar row, names in tables |
| `Small` | 12 / 16 | 400 | Meta lines, helper text, status bar, cheatsheet explanations, tooltips |
| `SmallStrong` | 12 / 16 | 500 | Badges, compact buttons, segmented controls, tab labels, the word "superbackup" |
| `Micro` | 11 / 14 | 500 | Column headers, sidebar and menu section headers, eyebrow labels |
| `Mono` | 13 / 20 | 400 | Paths in forms; **terminal text at the default size** |
| `MonoStrong` | 13 / 20 | 500 | Unchanged |
| `MonoSmall` | 12 / 16 | 400 | Numeric cells, snapshot ids, pane headers, cheatsheet commands, timestamps in file lists |

There is deliberately no 13px proportional size. The terminal is the one place a font size is not from this
table: it is user-set, §8.7.

Fonts are what `theme::fonts()` already loads (Inter, falling back to Segoe UI / SF / DejaVu; JetBrains Mono,
falling back to Consolas / Menlo / DejaVu Sans Mono). The mockups use the system stack and will look a shade
wider than Inter.

### 2.2 Heights

| Element | Height | Was |
|---|---|---|
| Button, input, combo | 30 (compact 26, onboarding 36) | same |
| Icon button | 28 × 28 in headers and toolbars; 24 × 24 in dock bar, pane toolbars and row actions | 30 |
| Sidebar row | 30 | 36 |
| Table header row | 30, **no fill**, `Micro` `text_muted`, 1px `border_subtle` below | 36, `bg_raised` fill |
| Table row | 36 (34 on Git, where rows are single-line) | 42 |
| File-list row (restore) | 28 | 28 |
| Menu item | 28, radius 6, inside a 4px-padded popup of radius 10 | 28 |
| Tab (dock) | 26 inside a 34 bar | new |
| Badge | 20 | same |
| Chip | 24 | same |
| Job card | 96 | same |

Minimum hit target stays 24 × 24 for icon buttons inside dense toolbars and 30px tall elsewhere.

### 2.3 Spacing and radii

The spacing scale (`2, 4, 6, 8, 12, 16, 20, 24, 32, 40, 48, 64`) is unchanged. Radii: controls 6, badges 5,
panes and option cards 8, cards and panels 10, menus and popovers 10 (was 14), modals 14.

Borders: 1px everywhere. A 2px stroke means one of three things only: keyboard focus, a selected card
(theme card, kind card, option card), or a drop target.

---

## 3. Colour — the Graphite theme

Graphite is the default dark theme. **Every surface, border and text colour has R = G = B**: there is no hue
in the neutrals at all, so no blue cast is possible. The only chromatic colours are one accent (copper,
`#E08A5C`, hue 21°) and four status hues. Blue appears nowhere in the interface chrome; "information /
running" is teal.

Contrast figures are WCAG 2.1 ratios computed with the formula already in `theme::contrast`. Requirements:
text ≥ 4.5; control boundaries, focus rings and status marks ≥ 3.0.

### 3.1 Surfaces

| `Tokens` field | Hex | Use |
|---|---|---|
| `bg_rail` | `#161616` | The shell: top bar, sidebar, status bar, gaps |
| `bg_canvas` | `#1E1E1E` | Floating panels |
| `bg_surface` | `#262626` | Cards, tables, panes, modals |
| `bg_surface_hover` | `#303030` | Row and card hover |
| `bg_raised` | `#2F2F2F` | Secondary buttons, chips, menus, popovers, search field, selected tab |
| `bg_input` | `#151515` | Text fields, combos, breadcrumb bars |
| `bg_code` | `#191919` | Code blocks and **terminal background** |
| `bg_scrim` | `#000000` @ 62% | Modal scrim |
| `bg_selected` | `#4B3A31` | Selected rows (surface mixed 20% with accent) |

### 3.2 Lines

| Field | Hex | Contrast | Use |
|---|---|---|---|
| `border_subtle` | `#383838` | 1.29 : surface (decorative) | Panel and card outlines, row rules |
| `border_strong` | `#515151` | 1.91 : surface (decorative) | Window outline, menu and modal outlines, separators |
| `border_control` | `#787878` | **3.43** surface · 3.03 raised · 4.14 input · 3.78 canvas | Every interactive control boundary |
| `border_focus` | `#E08A5C` | **6.32** canvas · 6.86 shell · 5.74 surface | Focus ring, focused-pane outline, drop target |

### 3.3 Text

| Field | Hex | shell / canvas / surface / raised |
|---|---|---|
| `text_primary` | `#EDEDED` | 15.46 / 14.24 / 12.93 / **11.44** |
| `text_secondary` | `#C0C0C0` | 9.95 / 9.16 / 8.32 / **7.36** |
| `text_muted` | `#9C9C9C` | 6.59 / 6.07 / 5.51 / **4.88** |
| `text_disabled` | `#606060` | 2.13 on raised — deliberately below AA |
| `text_oncolor` | `#111111` | 7.16 on `accent_fill` — **dark ink, not white** (see §3.7) |
| `text_link` | `#E08A5C` | 5.74 on surface |

On `bg_selected`, `text_primary` is 9.20 and `text_secondary` 5.92, but `text_muted` is only 3.93 — so
anything drawn in `text_muted` is promoted to `text_secondary` on a selected row. On `bg_surface_hover`,
`text_muted` is 4.81.

### 3.4 Accent

| Field | Hex | Contrast |
|---|---|---|
| `accent` | `#E08A5C` | 6.32 canvas · 5.74 surface · 5.07 raised |
| `accent_fill` | `#E08A5C` | label (`text_oncolor`) 7.16; boundary against surface 5.74 |
| `accent_fill_hover` | `#E3966C` | label 7.95 |
| `accent_fill_active` | `#CF8056` | label 6.18 |
| `accent_fill_border` | `#E7A480` | — |

### 3.5 Status

| State | `mark` | on surface | `tint_bg` | `tint_text` | text on tint |
|---|---|---|---|---|---|
| `success` | `#5FBF77` | 6.63 | `#304235` | `#8ACD9A` | **5.77** |
| `warning` | `#E2B341` | 7.75 | `#483F2B` | `#E5C475` | **6.18** |
| `danger` | `#F26D6D` | 5.18 | `#4B3333` | `#F09393` | **5.11** |
| `info` | `#56B9B0` | 6.46 | `#2F403F` | `#83C9C2` | **5.76** |
| `neutral` | `#9C9C9C` | 5.51 | `#2F2F2F` | `#C0C0C0` | **7.36** |

Copper (21°), amber (43°) and red (0°) are neighbours on the wheel. They never carry meaning alone: every
status has its own icon shape and a word (unchanged rule), the accent is never used for a status, and a
warning is never drawn in the accent.

### 3.6 Fills and miscellany

| Field | Hex | Note |
|---|---|---|
| `danger_fill` / `_hover` / `_active` | `#964444` / `#A05757` / `#843C3C` | white label 6.55 / 5.26 / 7.80 |
| `danger_fill_border` | `#B67C7C` | 4.44 : surface |
| `progress_track` | `#404040` | |
| `progress_fill` | `#E08A5C` | 3.93 : track |
| `progress_fill_warn` / `_error` | `#E2B341` / `#F26D6D` | |
| `rail_selected_bg` | `#2C2C2C` | `text_primary` 11.93, `text_secondary` 7.68 |
| `rail_selected_marker` | `#E08A5C` | now tints the selected row's icon |
| `overlay_locked` | `#1E1E1E` @ 70% | |

### 3.7 Two things that change in code because of this palette

1. **Labels on accent fills are dark.** A bright accent with a near-black label is 7:1; the same accent
   darkened until white text passes would be a muddy brown. Everything that hard-codes white on an accent fill
   — primary buttons, the checkbox tick, the toggle knob, the count pill on the drag ghost — must read
   `text_oncolor`. The test `white_on_filled_buttons_meets_aa` becomes "`text_oncolor` on accent fills, white
   on danger fills". Light themes resolve `text_oncolor` to white (§4.3).
2. **"Running" is two colours by role.** Progress bars and the running spinner use the accent (it is the thing
   the user is watching); the *badge* that says "Running" uses the `info` tint like every other status badge.

### 3.8 Tokens that are computed, not stored

These are used by new components and are always `theme::lerp` / `theme::alpha` of existing tokens — do not add
fields for them:

| Use | Formula | Graphite |
|---|---|---|
| Menu item hover, tab hover | `lerp(bg_raised, text_primary, 0.08)` | `#3E3E3E` |
| Sidebar row hover, window-button hover | `lerp(bg_rail, text_primary, 0.05)` / `0.08` | `#212121` |
| Drop-target wash | `lerp(bg_canvas, accent, 0.10)` | `#312924` |
| Selected option card fill | `lerp(bg_surface, accent, 0.14)` | `#40342E` |
| Search-match highlight | `warning.tint_bg` under `warning.tint_text` | |

### 3.9 One new field: the terminal palette

`Tokens` gains `ansi: [Color32; 8]` (normal intensities; the bright set is each colour mixed 25% toward
`text_primary`). Terminal background is `bg_code`, default foreground `text_primary`, cursor `text_primary`,
selection `bg_selected`.

| Index | Name | Source | Graphite | on `bg_code` |
|---|---|---|---|---|
| 0 | black | `bg_code` in dark themes, `text_primary` in light | `#191919` | — |
| 1 | red | `danger.mark` | `#F26D6D` | 6.01 |
| 2 | green | `success.mark` | `#5FBF77` | 7.71 |
| 3 | yellow | `warning.mark` | `#E2B341` | 9.01 |
| 4 | blue | fixed `#6F9FE8` (dark) / `#2F5FB8` (light), nudged to 4.5 | `#6F9FE8` | 6.53 |
| 5 | magenta | fixed `#C58BE0` (dark) / `#8B3FB0` (light), nudged to 4.5 | `#C58BE0` | 6.82 |
| 6 | cyan | `info.mark` | `#56B9B0` | 7.50 |
| 7 | white | `text_secondary` (dark) / `text_muted` (light) | `#C0C0C0` | 9.66 |

Blue and magenta are the only two colours in the system that do not come from a seed: programs that print
"blue" expect something blue, in every theme, and it appears only inside terminal output.

---

## 4. Theme model

### 4.1 Twelve seeds

A theme is **twelve colours and one flag**. Everything in `Tokens` is derived from them.

| Seed | Meaning | Becomes directly |
|---|---|---|
| `shell` | The outer window: top bar, sidebar, status bar | `bg_rail` |
| `canvas` | Floating panels | `bg_canvas` |
| `surface` | Cards, tables, panes, modals | `bg_surface` |
| `raised` | Buttons, chips, menus | `bg_raised` |
| `border` | Hairlines | `border_subtle` |
| `text` | Body text | `text_primary` |
| `text_muted` | Labels, timestamps | `text_muted` |
| `accent` | Selection, focus, primary buttons | `accent` |
| `success` | Succeeded | `success.mark` |
| `warning` | Warnings | `warning.mark` |
| `danger` | Failed, destructive, administrator | `danger.mark` |
| `info` | Running, information | `info.mark` |

Flag: `dark: bool`. Optional flag: `high_contrast: bool` (raises the thresholds in §4.3 from 4.5 / 3.0 to
7.0 / 4.5).

### 4.2 Derivation rules

`mix(a, b, p)` is `theme::lerp(a, b, p)` — a straight per-channel blend in sRGB bytes, rounded.
`K` = `#000000`, `W` = `#FFFFFF`, `INK` = `#111111`. "D ? x : y" means x for dark themes, y for light.

| Token | Rule |
|---|---|
| `bg_canvas`, `bg_rail`, `bg_surface`, `bg_raised` | the seeds |
| `bg_surface_hover` | `mix(surface, text, 5%)` |
| `bg_input` | D ? `mix(canvas, K, 30%)` : `mix(surface, W, 50%)` |
| `bg_code` | D ? `mix(canvas, K, 18%)` : `mix(canvas, text, 3%)` |
| `bg_scrim` | D ? `K` @ 62% : `text` @ 42% |
| `bg_selected` | `mix(surface, accent, D ? 20% : 16%)` |
| `border_subtle` | `border` |
| `border_strong` | `mix(border, text, 14%)` |
| `border_control` | `mix(border, text, 30%)`, then **nudged** (§4.3, neutral) until ≥ 3.0 on `bg_surface`, `bg_raised`, `bg_input` and `bg_canvas` |
| `text_primary` | `text` |
| `text_muted` | `text_muted`, nudged (neutral) until ≥ 4.5 on shell, canvas, surface and raised |
| `text_secondary` | `mix(text_muted, text, 45%)` — computed from the nudged `text_muted` |
| `text_disabled` | `mix(text_muted, raised, 55%)` |
| `accent` | the accent in force (§4.4), nudged (chromatic) until ≥ 4.5 on canvas, surface and raised |
| `text_link` | `accent` |
| `border_focus` | `accent`, nudged (chromatic) until ≥ 3.0 on shell, canvas, surface and raised |
| `text_oncolor` | whichever of `W` and `INK` has the higher contrast against `accent` |
| `accent_fill` | `accent`; if the label would fall below 4.5 on any of rest / hover / active, move the fill away from the label colour in 4% steps until all three pass |
| `accent_fill_hover`, `accent_fill_active` | label is `INK`: `mix(fill, W, 10%)`, `mix(fill, INK, 8%)`. Label is `W`: `mix(fill, K, 10%)`, `mix(fill, K, 18%)` |
| `accent_fill_border` | `mix(accent_fill, D ? W : K, 22%)` |
| `<status>.mark` | the seed, nudged (chromatic) until ≥ 3.0 on canvas, surface, raised and shell |
| `<status>.tint_bg` | `mix(surface, seed, D ? 18% : 13%)` |
| `<status>.tint_text` | `mix(seed, text, D ? 30% : 45%)`, nudged (neutral, 5% steps) until ≥ 4.5 on its `tint_bg` |
| `neutral` | `mark` = `text_muted`, `tint_bg` = `bg_raised`, `tint_text` = `text_secondary` |
| `danger_fill` | `mix(danger, K, D ? 38% : 20%)`, darkened in 4% steps until white is ≥ 4.5 on rest, hover and active |
| `danger_fill_hover`, `_active` | `mix(fill, W, 10%)`, `mix(fill, K, 12%)` |
| `danger_fill_border` | D ? `mix(fill, W, 30%)` : `mix(fill, K, 12%)`, nudged to ≥ 3.0 on surface |
| `progress_track` | `mix(surface, text, 13%)` |
| `progress_fill` | `accent`, nudged (chromatic) until ≥ 3.0 on the track |
| `progress_fill_warn`, `_error` | `warning.mark`, `danger.mark` |
| `rail_selected_bg` | `mix(shell, text, D ? 10% : 8%)` |
| `rail_selected_marker` | `accent` |
| `overlay_locked` | `canvas` @ D ? 70% : 72% |
| `ansi[0..8]` | §3.9 |

### 4.3 Nudging — why a theme can never be unreadable

A derived colour that misses its contrast threshold is moved, in small steps, until it passes. There are two
kinds of step:

- **Neutral nudge** (greys and tint text): `mix(colour, text, t)` with `t` rising by the stated step
  (3% for `text_muted`, 2% for `border_control`, 5% for tint text).
- **Chromatic nudge** (accent, focus, status marks, progress fill, ANSI blue/magenta): convert to HSL, keep
  hue and saturation, move **lightness** by 2 percentage points per step toward the lightness of `text`.
  Mixing a saturated colour toward near-black text turns it brown; stepping lightness keeps it the colour the
  user picked.

Thresholds: text 4.5, boundaries and marks 3.0; with `high_contrast` 7.0 and 4.5. The loop always terminates
(at `t` = 100% or lightness 0 / 100%). The ten built-in themes need **no** nudging at all — their seeds
already pass — so the nudge only ever acts on custom themes and on accent overrides. When it does act, the
theme editor says so (§6.3).

`Tokens::from_seeds(seeds, dark, high_contrast, accent_override) -> Tokens` is the single entry point. The
existing `Tokens::dark()` stays as a `const` fallback equal to Graphite, so a component drawn before `install`
still renders. Appendix A lists the expected output for all ten themes — use it as the test vector for the
Rust port.

### 4.4 Accent override

Independent of the theme, the user may pick an accent. It replaces the theme's `accent` seed in every theme
until set back to "Theme default".

- Eight named swatches ship in `themes.json` (`accents`). Each has a `dark` and a `light` value; the one
  matching the active theme's `dark` flag is used. Both values were chosen to pass without nudging on Graphite
  and Paper; on the other themes they pass or are nudged by at most a few lightness steps.
- A custom accent is one `#RRGGBB` from the colour picker; it is nudged per theme by the chromatic rule.
- Stored as `accent: null | "<swatch id>" | "#RRGGBB"`.

| id | Name | Dark | Light |
|---|---|---|---|
| `copper` | Copper | `#E08A5C` | `#B04E25` |
| `gold` | Gold | `#D9B24C` | `#8A6500` |
| `rose` | Rose | `#E57C93` | `#B83B5E` |
| `orchid` | Orchid | `#C792EA` | `#8E44B8` |
| `iris` | Iris | `#9D8CF0` | `#5F4BC9` |
| `azure` | Azure | `#5B9BFF` | `#1F62C7` |
| `teal` | Teal | `#45B8AC` | `#0F766E` |
| `fern` | Fern | `#7BBF6A` | `#3E7B2F` |

### 4.5 Settings model

`superbackup_core::model::Theme { Light, Dark, System }` keeps its meaning as the **mode**. Three fields are
added beside it:

```
appearance.mode         = "system" | "light" | "dark"     (existing Theme)
appearance.dark_theme   = "graphite"                       (theme id; built-in or custom)
appearance.light_theme  = "paper"
appearance.accent       = null | "copper" | "#RRGGBB"
```

The tokens in force are `from_seeds(theme_for(mode, system_is_dark), accent)`. An id that no longer resolves
(a deleted custom theme) falls back to `graphite` / `paper`.

### 4.6 Custom theme files

One file per theme in `<config dir>/superbackup/themes/<slug>.json`
(Windows: `%APPDATA%\superbackup\themes\`), the same shape as one entry of `themes.json`:

```json
{
  "schema": "superbackup.theme/1",
  "id": "graphite-warm",
  "name": "Graphite Warm",
  "dark": true,
  "based_on": "graphite",
  "seeds": { "shell": "#181614", "canvas": "#201E1B", "...": "ten more" }
}
```

Loading rules: all twelve seeds must be present and parse as `#RRGGBB` (case-insensitive; `#RGB` is not
accepted); unknown keys are ignored; `high_contrast` is honoured if present; a file that fails is skipped
and listed under "Your themes" as a red row with the reason. An imported theme whose id collides gets
`-2`, `-3`… The folder is watched only while the Appearance screen is open. This is the **one** place runtime
hex parsing is allowed; the CI grep that confines `Color32` literals to `theme.rs` stays.

---

## 5. The ten built-in themes

Seven dark, three light. Seed values are in `themes.json`; the table repeats them.

| # | Theme | Kind | Character |
|---|---|---|---|
| 1 | **Graphite** | dark · default | Pure neutral dark gray, copper accent. No colour cast in any surface |
| 2 | **Ash** | dark | A lighter, softer gray for bright rooms; less contrast between shell and panels; sand accent |
| 3 | **Carbon** | dark · OLED | True black. Shell and panels are both `#000000`; panels are told apart by hairlines only |
| 4 | **Umber** | dark | Warm brown-gray, like a dim desk lamp; terracotta accent |
| 5 | **Plum** | dark | Aubergine-tinted, orchid accent |
| 6 | **Slate** | dark | The previous superbackup palette, blue-tinted with a blue accent. **The only blue-leaning theme** |
| 7 | **Contrast** | dark · high contrast | Black surfaces, white text, a visible border on everything, yellow accent. All text ≥ 7:1, boundaries ≥ 4.5:1 |
| 8 | **Paper** | light · default light | Neutral: gray shell, white panels, dark copper accent |
| 9 | **Sand** | light | Cream panels on a linen shell, rust accent |
| 10 | **Sage** | light | Pale gray-green, deep green accent |

| id | Name | Kind | `shell` | `canvas` | `surface` | `raised` | `border` | `text` | `text_muted` | `accent` | `success` | `warning` | `danger` | `info` |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| `graphite` | Graphite | dark | `#161616` | `#1E1E1E` | `#262626` | `#2F2F2F` | `#383838` | `#EDEDED` | `#9C9C9C` | `#E08A5C` | `#5FBF77` | `#E2B341` | `#F26D6D` | `#56B9B0` |
| `ash` | Ash | dark | `#272727` | `#2F2F2F` | `#383838` | `#424242` | `#4D4D4D` | `#EBEBEB` | `#B0B0B0` | `#D8B483` | `#6CC784` | `#E6BC55` | `#F58080` | `#66C2BA` |
| `carbon` | Carbon | dark | `#000000` | `#000000` | `#0D0D0D` | `#1A1A1A` | `#2A2A2A` | `#F2F2F2` | `#9E9E9E` | `#F0935F` | `#5FCB7C` | `#EDBB45` | `#FF7373` | `#57C4BA` |
| `umber` | Umber | dark | `#1A1613` | `#221D19` | `#2B2520` | `#352E28` | `#413831` | `#F0E9E1` | `#A99C90` | `#E3826A` | `#7DBE6E` | `#E5B549` | `#F0696B` | `#5FB8A8` |
| `plum` | Plum | dark | `#18141B` | `#201B24` | `#29232E` | `#332C39` | `#3F3747` | `#EEE9F2` | `#A49AAD` | `#C792EA` | `#62C482` | `#E3B548` | `#F56F7C` | `#5CBFC0` |
| `slate` | Slate | dark | `#101318` | `#14171C` | `#1B1F26` | `#232833` | `#2A303B` | `#E8ECF2` | `#8A94A1` | `#5B9BFF` | `#4FBF6B` | `#E0A83A` | `#FF6B72` | `#69AEFF` |
| `contrast` | Contrast | dark HC | `#000000` | `#000000` | `#0A0A0A` | `#161616` | `#8F8F8F` | `#FFFFFF` | `#D6D6D6` | `#FFD21F` | `#5CFF95` | `#FFB833` | `#FF8080` | `#66E5E5` |
| `paper` | Paper | light | `#E9E9E9` | `#F6F6F6` | `#FFFFFF` | `#EFEFEF` | `#DCDCDC` | `#1B1B1B` | `#666666` | `#B04E25` | `#1B7A3D` | `#8A5B00` | `#C1292F` | `#0E7470` |
| `sand` | Sand | light | `#E8E1D5` | `#F5F0E6` | `#FFFCF6` | `#EEE8DC` | `#DAD2C3` | `#2A2520` | `#6B6257` | `#A44A1C` | `#2F7436` | `#855600` | `#B92F2F` | `#1D726B` |
| `sage` | Sage | light | `#E1E7DF` | `#F0F4EE` | `#FBFDFA` | `#E8EEE5` | `#D1D9CE` | `#1D241F` | `#5C675E` | `#2A7658` | `#2B7A3B` | `#845700` | `#BC2E35` | `#256E86` |

### 5.1 Measured contrast, all ten

Worst case over the surfaces each token is used on (shell, canvas, surface, raised for text; surface, raised,
input, canvas for control borders). "Seeds nudged: none" means the seed values are used exactly as written.

| Theme | Body text (worst surface) | Secondary | Muted | Control border | Accent as text | Text on accent fill | Badge text on tint (worst) | Status mark (worst) | Seeds nudged |
|---|---|---|---|---|---|---|---|---|---|
| Graphite | 11.44 | 7.36 | 4.88 | 3.03 | 5.07 | 6.18 (dark ink) | 5.11 | 4.58 | none |
| Ash | 8.43 | 6.19 | 4.63 | 3.07 | 5.16 | 8.33 (dark ink) | 4.60 | 3.96 | none |
| Carbon | 15.55 | 9.98 | 6.50 | 3.03 | 7.50 | 7.04 (dark ink) | 7.28 | 6.59 | none |
| Umber | 11.09 | 7.37 | 4.99 | 3.05 | 4.87 | 5.98 (dark ink) | 5.01 | 4.41 | none |
| Plum | 11.26 | 7.44 | 5.00 | 3.08 | 5.59 | 6.80 (dark ink) | 5.22 | 4.77 | none |
| Slate | 12.45 | 7.69 | 4.80 | 3.10 | 5.33 | 5.92 (dark ink) | 5.72 | 5.34 | none |
| Contrast | 18.10 | 14.77 | 12.45 | 8.44 | 12.49 | 11.14 (dark ink) | 8.20 | 7.46 | none |
| Paper | 14.19 | 8.02 | 4.73 | 3.00 | 4.61 | 5.30 (white) | 7.97 | 4.44 | none |
| Sand | 11.68 | 7.04 | 4.60 | 3.07 | 4.81 | 5.87 (white) | 7.45 | 4.40 | none |
| Sage | 12.61 | 7.42 | 4.69 | 3.01 | 4.64 | 5.48 (white) | 7.33 | 4.23 | none |

All eight accent swatches were also run through every theme; every combination passes the same checks.

Notes for implementers:

- **Carbon**: shell = canvas, so the "floating" panels are defined by their 1px border alone. Do not add a fill
  difference; that is the point of an OLED theme.
- **Contrast**: `border` is `#8F8F8F`, so every card, row rule and panel outline is clearly visible, and
  `border_control` derives to `#B1B1B1` (8.4:1).
- **Slate** reuses the old `Tokens::dark()` seed values, but its derived tokens are not byte-identical to the
  old hand-written table (for example `bg_selected` is now a 20% accent mix). It is "the old look", not the
  old struct.
- Light themes: `text_oncolor` resolves to white, hover and pressed both darken.

---

## 6. Settings → Appearance (M8, M9)

Settings gains an inner navigation column (184px, rows as in the sidebar, selected row filled `bg_surface`):
General · **Appearance** · Security · Bandwidth · **Terminal** · Kopia. (The list of settings pages is
provisional in the same way as the sidebar — see the note in §1.3.) The Light/Dark/System control that is on
General today moves to Appearance. Settings here are toggles in the old sense: they apply immediately and
there is no Save button.

### 6.1 Cards on the Appearance page

Each is a settings card: `bg_surface`, 1px `border_subtle`, radius 10, padding 14 × 16, 12px apart; an 18px
icon in `text_secondary`, title `BodyStrong`, one line of `Small` `text_secondary`.

1. **Mode** — segmented control `Light` / `Dark` / `System` (icons `sun`, `moon`, `monitor`), right-aligned.
   The description states what System currently resolves to: "Windows is dark right now."
2. **Dark theme** — a row of theme cards, one per dark theme (seven built-in, then the user's dark themes).
   Picking one sets `appearance.dark_theme`.
3. **Light theme** — the same for light themes; sets `appearance.light_theme`.
   Whichever of 2 and 3 is driving the window right now carries an `info` badge "In use now". Picking a theme
   in the *other* group changes nothing visible, and that is intended: it is the choice for when the mode or
   the OS flips.
4. **Your themes** — custom themes as cards (a 12px `moon` or `sun` before the name says which kind), a dashed
   "New theme…" tile, and two buttons: "Import theme file…" and "Open themes folder". A custom theme also
   appears in group 2 or 3 according to its kind.
5. **Accent colour** — a row of 28px round swatches, 10px apart: first "Theme default" (drawn half accent,
   half `bg_raised`), then the eight swatches of §4.4, then a dashed swatch with `pipette` that opens the
   colour picker for a custom value. The selected swatch has a 2px `text_primary` ring at 2px distance. A text
   label after the row names the selection: "Theme default — Copper".

**Theme card**: 120 × 96. Top 68px is a live miniature — shell fill, four sidebar bars (one in accent), a
panel with a title bar, a card with a progress bar, an accent button — painted with that theme's own derived
tokens (about twelve rectangles; no texture). Bottom 28px: name in `SmallStrong`, and a 14px `check` in accent
when selected. Rest: 1px `border_control`. Hover: border `border_focus` at 60%. Selected: 2px `accent`.
Keyboard: arrow keys move within a group, Space/Enter selects. A change repaints the whole window in the same
frame; there is no transition.

**New theme…** opens a small modal: "Start from" (combo of all themes, defaulting to the one in use) and
"Name" → creates the file and opens the editor.

### 6.2 Custom theme editor (M9)

A sub-screen: breadcrumb `Settings › Appearance › Edit theme`. Header actions: `Delete` (danger ghost),
`Import…`, `Export…`, then `Cancel` and primary `Save theme`. It is a form, so nothing is written until Save;
leaving with unsaved changes asks once.

Left column, 470px:

- **Name** (text, max 40) and **Kind** (segmented Light / Dark — sets `dark`, which flips the derivation
  rules, so the preview changes at once). Under it, `Small` `text_muted`: "Copied from Graphite · saved as
  graphite-warm.json in the themes folder".
- **Seed list**, one card, twelve rows of 36px: a 26px swatch (radius 6, 1px `border_control`, click opens the
  picker) · the seed name in `MonoSmall` · what it colours, in `Small` `text_muted` · a hex field (96px,
  `MonoSmall`, accepts `#RRGGBB` or `RRGGBB`, invalid input shows the field error state and is not applied) ·
  a 24px `rotate-ccw` button that restores this seed to the value in the theme it was copied from.
- **Colour picker popover** (248px, `bg_raised`, radius 10, shadow 1), anchored under the row's hex field: a
  224 × 140 saturation/value square, a 12px hue slider, the swatch + hex field, and one line of feedback for
  the seed being edited (for `accent`: "On buttons: dark text, 9.4 : 1"). egui's built-in colour picker
  supplies the square and slider. There is no pick-from-screen eyedropper.

Right column, remainder:

- **Live preview**: the real shell fragment (top bar, four sidebar rows, a panel with a header button, a
  running job card with progress, three badges, a link) painted with `from_seeds` of the values being edited.
  It updates on every change.
- **Readability** card: six rows, each a measured ratio — body text on cards, labels on buttons
  (`text_muted` on `bg_raised`), control outlines, accent as text, text on accent buttons, status marks
  (worst of the four). A row whose colour had to be nudged shows `triangle-alert` in `warning.mark` and reads
  "Accent as text — adjusted from #7A4A2E to #B4683F to reach 4.5 : 1". The header badge is "All checks pass"
  or "3 colours adjusted". A theme can always be saved: adjusted is not an error.

**Export** writes the JSON of §4.6 through the native save dialog. **Import** reads one, validates it, adds it
under "Your themes" and opens it in the editor. **Delete** asks in a small destructive modal; if the theme was
in use, the slot falls back to Graphite or Paper.

Built-in themes cannot be edited or deleted; "Edit" on one offers "Make a copy to edit".

---

## 7. Restore — dual pane (M3, M4)

Restore becomes two file panes side by side: **left is the backup, right is this computer.** You restore by
moving things from left to right.

### 7.1 Layout

Panel header (48px): title `Restore` · toggle "Show hidden files" · primary split button
**`Restore N items to <folder>`** with key cap `F5`. The button is disabled (with a tooltip saying why) when
nothing is selected on the left or the right pane is at the drive list. Its dropdown holds "Restore to the
original location (`C:\Users\Andreas\workspace`)".

Below it, two panes share the width equally with an 8px gap; the gap is a splitter (drag; each pane ≥ 320;
double-click equalises). Each pane: `bg_surface`, 1px `border_subtle`, radius 8.

| Row | Left pane — snapshot | Right pane — this computer |
|---|---|---|
| Toolbar 1, 40px | Destination combo (kind icon + name) · Snapshot combo (fills the rest: `history` icon, "Today 00:35 · Workspace"; the list is grouped by day and shows time, job, size and "latest") · tag `lock` **Snapshot · read-only** | Tag `monitor` **This PC** · drive buttons as a segmented control (`C:` `D:` `E:`; more than five collapse into a combo; on Linux/macOS this is Home / `/` / mounted volumes) · right-aligned compact button `folder-plus` **New folder** |
| Toolbar 2, 36px | `arrow-left` (history back) · `arrow-up` (parent) · **breadcrumb bar** (28px, `bg_input`, 1px `border_subtle`, radius 6: drive icon, segments in `text_muted` separated by 12px `chevron-right`, last segment `BodyStrong` `text_primary`; click a segment to go there; click the empty part or press Ctrl+L to type a path) · `refresh-cw` | the same |
| Column header, 28px | Name (remainder, sortable) · Size (76, right, mono) · Modified (112, mono) | the same |
| List | virtualised (`ScrollArea::show_rows`), rows 28px with 4px side inset and radius 5; 16px icon + 9px gap + name | the same |
| Status line, 28px, top rule | "10 items · **3 selected · 1.2 GB**" … "Snapshot 2 of 31" | "4 items" … "D: · 412 GB free of 1.8 TB" |

Icons: folders `folder` in `accent`; files in `text_muted` — `file-text` (text, documents), `file-code`
(source, scripts, config), `file-archive`, `image`, otherwise `file`. No per-type colours.

### 7.2 Focus and selection

- Exactly one pane has focus. The focused pane's border is **2px `accent`**; the other keeps 1px
  `border_subtle`. `Tab` or `F6` switches pane; clicking anywhere in a pane focuses it.
- Selection per pane: click selects one; Ctrl+click toggles; Shift+click extends from the anchor; Ctrl+A all;
  ↑/↓ move the cursor row, Shift+↑/↓ extend, Space toggles the cursor row, Esc clears. Selected rows are
  `bg_selected`. The checkboxes of the old browser are gone; the status line always states the count and total
  size of the selection.
- `Enter` or double-click opens a folder. `Backspace` / `Alt+↑` goes to the parent. `Alt+←/→` walk history.
- The top-bar search filters the focused pane's current folder ("Filter files in workspace").
- The old "items will be restored" basket is removed. A selection lives in one folder of one snapshot;
  restoring from two folders is two restores.

### 7.3 Dragging left → right

1. Press on a selected row (or any row — it becomes the selection) and move more than 6px: a drag starts.
2. A **drag ghost** follows the pointer at offset (16, 16): 40px tall, `bg_raised`, 1px `border_control`,
   radius 8, shadow 1 — an 18px `files` icon in accent, up to three names ("superbackup, website, todo.txt",
   then "+ 4 more"), and a count pill in `accent_fill` / `text_oncolor`. The dragged rows stay in place at
   45% opacity.
3. The **right pane becomes a drop target** the moment the drag starts, wherever the pointer is: border
   **2px dashed `accent`** (dash 6, gap 4), fill washed with `lerp(bg_canvas, accent, 10%)`, and a pill
   centred 44px above its bottom edge — `accent_fill`, `download` icon, "Drop to restore 3 items into
   D:\Restore".
4. Pointer over a **folder row** in the right pane: that row gets `bg_selected` and a 1px `accent` outline and
   the pill reads "…into D:\Restore\old-laptop". Over a file row or empty space the target is the pane's
   current folder. Folders do not spring open.
5. Release over the right pane → the confirmation sheet (§7.5). Release anywhere else, or `Esc`, cancels; the
   ghost disappears without animation.
6. The right pane at the drive list is not a target: no dashed outline, cursor `NotAllowed`, and the pill
   position shows "Open a folder to restore into" in `bg_raised` / `text_secondary`.

### 7.4 Right → left is not possible, and says so

A snapshot is immutable. This is communicated in four ways, none of them an error dialog:

- The left pane permanently carries the `lock` tag **Snapshot · read-only**.
- Rows in the right pane are **not drag sources**. Press-and-move on them only changes the selection.
- The left pane never shows a drop outline — not for an internal drag, and not for files dragged in from the
  OS file manager.
- If the user tries anyway (a press-and-move of more than 24px that starts on a right-pane row and crosses the
  splitter, or an OS drop on the left pane), an informational tooltip appears at the pointer for 4 seconds:
  "A snapshot can't be changed. To back this folder up, add it to a job." with the link **New job…**.

### 7.5 Confirmation sheet (M4)

A medium modal (620px), opened by a drop, by the header button, or by `F5`. Nothing is written before it is
confirmed.

- **Title**: `history` icon + "Restore 3 items".
- **From**: destination icon and name · snapshot time · snapshot id (first 12, `MonoSmall`) · the source
  folder path.
- **To**: the target path in `Mono`, with a **Change…** link (native folder dialog).
- **Items**: up to five rows (icon, name, file count for folders, size); more collapse to "and 12 more".
- **Totals line**, `Small`: "20,515 files · 1.2 GB to download · D: has 412 GB free". While kopia is still
  counting, the line reads "Counting…" with a spinner, and the primary button stays enabled.
- **Collision banner** (warning tint), only when the pre-flight check finds existing names in the target:
  "2 of these already exist in D:\Restore: todo.txt and the folder website (14 files inside differ)."
  If there is not enough free space the banner is the danger kind and the primary button is disabled.
- **If a file already exists** — three option cards (radio; radius 8; selected = 1px accent + 14% accent
  fill): **Skip** (default) "Keep what is on disk. Only missing files are written." · **Overwrite** "Replace
  with the snapshot's version." · **Keep both** "Restored copy is named 'name (restored)'." The group is shown
  even when no collision was found, because the check covers top-level names and a sample, not every file.
- Checkbox, on by default: "Restore modified times and permissions".
- **Footer**: left, `Small` `text_muted`: "Nothing in the snapshot is changed by restoring." Right: `Cancel`,
  primary **Restore 3 items** (focused on open). Choosing Overwrite turns the primary button into the Danger
  variant reading "Overwrite and restore".

### 7.6 Progress and completion

On confirm the sheet closes and the right pane's status line grows to a **40px progress strip**: a 6px bar, a
`MonoSmall` line "412 of 20,515 files · 310 MB of 1.2 GB · 18 MB/s", and a compact `Stop` button. Restored
items appear in the right-hand list as they land and carry a 6px `success.mark` dot until the folder is left.
Completion: a success toast "Restored 3 items to D:\Restore" with the action **Open folder**; a failure is a
danger toast that does not auto-dismiss, plus the run in Activity. Restores run one at a time; a second one
queues and the strip says "1 more waiting". Navigating to another screen does not stop a restore; the sidebar
Restore row shows the rotating `refresh-cw` while one runs.

### 7.7 Keyboard

| Key | Action |
|---|---|
| `F5` | Restore the left selection into the right pane's folder (opens the sheet). On this screen only, this replaces the global "refresh status" meaning of F5 |
| `F6`, `Tab` | Switch pane |
| `F7` | New folder (right pane) |
| `Enter` / `Backspace` | Open folder / parent |
| `Alt+←` `Alt+→` `Alt+↑` | Back / forward / parent |
| `Ctrl+L` | Type a path in the focused pane's breadcrumb |
| `Ctrl+A`, `Space`, `Shift+↑/↓`, `Esc` | Selection |
| `Ctrl+R` | Refresh the focused pane |

Dragging is never the only way: the header button and F5 do the same thing, and are what AccessKit exposes.

### 7.8 Empty, loading and blocked states

All use the standard empty state (32px icon in `text_muted`, `H2`, one `Body` line, at most one button),
centred in the pane.

| Where | When | Icon · title · body · action |
|---|---|---|
| Left | No destination has a snapshot | `history` · "Nothing to restore yet" · "Snapshots appear here after the first backup." · **Run a backup** |
| Left | Reading a snapshot | six skeleton rows (`bg_surface_hover` bars) and "Reading snapshot…" in the status line; the snapshot combo stays usable |
| Left | Destination unreachable | `cloud-off` in `danger.mark` · "Can't reach OneDrive" · the error's first line · **Try again** |
| Left | Empty folder | `folder-open` · "This folder was empty in this snapshot" |
| Left | **This destination's key is not in the vault** | `lock` · "This destination is locked" · "Its encryption key isn't in your vault on this machine." · **Add the key…** The right pane stays fully usable; the header button is disabled with the tooltip "Unlock the destination first" |
| Either | Filter matches nothing | `search-x` · "Nothing matches 'xyz'" · **Clear filter** |
| Right | Empty folder | `folder-open` · "Empty folder" · "Drop here, or press F5, to restore into it." |
| Right | No permission | `ban` · "Windows won't let superbackup read this folder" |
| Right | Drive list | a list of drives with a capacity bar and free space; not a drop target |

**Locked vault.** Locking is a state of the whole window (§13, M11), so the Restore screen is never visible
while the vault is locked. If the vault locks while a drag is in progress the drag is cancelled; a restore
already running continues in the daemon and shows up under "Recent backups" on the lock screen. The one
locked state *inside* Restore is the per-destination one in the table above.

---

## 8. Terminal panel (M5, M6)

A dock under the content panel that hosts real shells. It is opened from the status bar and stays out of the
way otherwise.

### 8.1 Opening and closing

- Status-bar toggle **Terminal**, or `` Ctrl+` ``, shows and hides the dock. Hiding never ends a shell.
- Opening the dock when no terminal exists shows the **empty state** (§8.10); it does not start a process.
- **Open a terminal here** — a 24px `square-terminal` button — appears on Git rows (M5), on a job's source
  folders, and in the right restore pane's toolbar; it opens the dock with a new tab of the default shell in
  that folder.
- The dock is hidden while the vault is locked and during onboarding.

### 8.2 Geometry

| Part | Spec |
|---|---|
| Dock | A floating panel like the content panel (`bg_canvas`, 1px `border_subtle`, radius 10), as wide as the content panel |
| Divider | The 6px gap between the two panels. Hit area 10px (the gap plus 2px into each panel), cursor `ResizeVertical`. On hover or drag a 36 × 2px handle in `border_strong` shows in the middle of the gap. Double-click resets to the default height |
| Height | default **280**; minimum **160**; maximum = main column height − 120 (the content panel never goes below its header plus 72px). Remembered across restarts |
| Maximise | The dock takes the whole main column and the content panel is not drawn; the button becomes `minimize-2` and restores the previous height. `Ctrl+Shift+M` |
| Collapse | The `chevron-down` button, the status-bar toggle, or `` Ctrl+` `` |
| Dock bar | 34px, on the panel fill. Left: tabs, then `+`. Right: the tool buttons of §8.4 |
| Panes | Below the bar, separated from it by a 1px `border_subtle` rule; fill `bg_code` |

### 8.3 Tabs and the new-terminal menu

**Tab**: 26px tall, radius 6, padding-left 10, 14px shell icon, label `SmallStrong`, 18px close `x` (visible
on the selected tab and on hover). Width 96–200, the label ellipsises. Rest: no fill, `text_secondary`.
Selected: `bg_raised`, `text_primary`. Middle-click closes. Tabs can be reordered by dragging. When tabs
overflow, a `chevron-down` button after the last visible tab lists the rest. The label is the focused pane's
shell name; a tab with more than one pane appends the count ("PowerShell 7 · 2").

**`+` button** (24px, directly after the last tab). Click opens the menu; `Ctrl+Shift+T` opens the default
shell without the menu.

Menu, 292px wide, items 28px (M5):

```
 >_  PowerShell 7                         Ctrl+Shift+T
 >_  Windows PowerShell
 [>] Command Prompt
 WSL
 ▤   WSL · Ubuntu
 ▤   WSL · dev-ubuntu
 ─────────────────────────────────────────────────────
 Run as administrator — Windows asks first
 ⛨   PowerShell 7 (Administrator)
 ⛨   Windows PowerShell (Administrator)
 ⛨   Command Prompt (Administrator)
```

- Only shells that exist are listed. PowerShell 7 is the default when installed, otherwise Windows PowerShell;
  the default can be changed in Settings → Terminal.
- The **WSL** section lists every installed distribution (`wsl.exe -l -q`) under a `Micro` header and is
  absent when there are none.
- The administrator section is separated by a rule and its own header; its items use `shield-alert` in
  `danger.mark`. WSL distributions have no administrator variant (use `sudo` inside).

### 8.4 Tool buttons (right side of the dock bar)

24px icon buttons, in this order, with 1 × 16px `border_strong` rules between the groups:

| Icon | Action | Shortcut |
|---|---|---|
| `columns-2` | Split the focused pane **side by side** | `Ctrl+Shift+D` |
| `rows-2` | Split the focused pane **stacked** | `Ctrl+Shift+E` |
| — | | |
| `search` | Find in the focused pane | `Ctrl+Shift+F` |
| `a-large-small` | Font size popover (§8.7) | |
| — | | |
| `book-open` | Toggle the cheatsheet (mirrors the status-bar toggle; shows the on state) | `Ctrl+Shift+/` |
| — | | |
| `maximize-2` / `minimize-2` | Maximise / restore the dock | `Ctrl+Shift+M` |
| `chevron-down` | Collapse the dock | `` Ctrl+` `` |

### 8.5 Splits

- A tab holds **one to four panes**. The allowed layouts are: one; two side by side; two stacked; three (one
  of two split again in the other direction); four as a 2 × 2 grid. No deeper nesting.
- Minimum pane size 240 × 96. A split button is disabled, with the tooltip "Up to four panes in a tab" or
  "Not enough room to split", when the result would break either limit.
- A new pane starts the **same shell** as the pane it was split from, in the same folder when that is known.
  **Elevation is never inherited**: splitting an administrator pane gives a normal pane.
- Panes are separated by a 1px `border_subtle` line with a 7px hit area; drag to resize, double-click to
  equalise.
- `Alt+←/→/↑/↓` moves focus between panes. `Ctrl+Shift+W` closes the focused pane; closing the last pane
  closes the tab; closing the last tab leaves the dock open on its empty state.
- When a shell exits by itself its pane shows "[process exited with code 0]" in `text_muted` and stays until
  closed or until `Enter` restarts it.

### 8.6 Panes

- **Pane header**, 24px: the shell's executable path in `MonoSmall` `text_muted`, middle-elided
  (`C:\Program Files\PowerShell\7\pwsh.exe`; `wsl.exe -d Ubuntu`), then the window title the shell sets, if
  any, after " — "; an 18px `x` at the right.
- **Focus**: the focused pane has a 1px `accent` frame drawn inside its bounds. When keyboard focus is
  elsewhere in the window the frame of the last-focused pane is `border_strong` instead.
- **Text area**: padding 4 × 10; `bg_code`; `Mono` at the size of §8.7; block cursor in `text_primary`
  (hollow when the pane is not focused); scrollback 10,000 lines (Settings → Terminal); the floating
  scrollbar of the rest of the app.
- Bell: the tab's icon turns `warning.mark` until the tab is selected. No sound.

### 8.7 Font size

`a-large-small` opens a small popover: `−` · the size · `+` · **Reset**. Range **10–24 px**, step 1, default
**13**; line height is the size × 1.38, rounded. `Ctrl+=`, `Ctrl+-` and `Ctrl+0` do the same while a terminal
has focus, as does Ctrl + mouse wheel. One size applies to every pane and is remembered.

### 8.8 Copy, paste, search

- Select with the mouse (drag; double-click a word; triple-click a line; Shift+click extends). Selection fill
  `bg_selected`.
- `Ctrl+Shift+C` copies; `Ctrl+Shift+V` pastes. `Ctrl+C` copies **when there is a selection** and otherwise
  goes to the shell as an interrupt. `Ctrl+V` pastes. Right-click pastes when there is no selection and copies
  when there is one (can be switched to a context menu in Settings → Terminal).
- Pastes use bracketed paste when the shell asks for it. A paste of more than one line asks first ("Paste 4
  lines?" with a preview); into an **administrator** pane every paste of more than one line asks, and that
  cannot be turned off.
- **Find** (`Ctrl+Shift+F`): a 280px bar at the top right of the focused pane — field, "3 of 12", previous /
  next (`Shift+Enter` / `Enter`), an `Aa` case toggle, `Esc` closes. Matches are highlighted with
  `warning.tint_bg`; the current match with `accent_fill` / `text_oncolor`.

### 8.9 Elevated (administrator) terminals

Anything typed in one has administrator rights, so it must be impossible to open one by accident or to
mistake one for a normal pane.

**Opening.** Only through the "Run as administrator" section of the `+` menu. Windows shows its own UAC
prompt; if that is declined nothing opens and a neutral toast says "Administrator terminal was not opened."
There is no shortcut, no "reopen as administrator", no setting that makes elevated the default, and elevated
panes are never restored when the app starts.

**Marking, for the pane's whole life** (M5, right-hand pane):

| Where | Treatment |
|---|---|
| Pane header | Fill `danger.tint_bg`; a 2px `danger.mark` stripe along its top edge; `shield-alert` 14px in `danger.mark`; the word **Administrator** in `SmallStrong` `danger.tint_text`; then " · " and the path in `danger.tint_text`. The close `x` is `danger.mark` |
| Pane frame | A permanent 1px `danger.mark` frame inside the pane bounds. When the pane also has focus the 1px `accent` focus frame is drawn *inside* that, so both are visible |
| Tab | `shield-alert` in `danger.mark` replaces the shell icon whenever **any** pane in the tab is elevated; the label is `danger.tint_text`; the selected tab's fill is `danger.tint_bg` |
| Status bar | With the dock collapsed, the Terminal toggle's icon becomes `shield-alert` in `danger.mark` while an elevated shell is alive |
| Words | The shell's first line is superbackup's own: "Administrator terminal — commands here run with administrator rights." in `danger.tint_text` |

The marking uses the `danger` status, never the accent, so it reads the same in every theme and under any
accent override. It is carried by shape and words as well as colour.

**Guard rails.** The cheatsheet's "insert into terminal" is disabled while the focused pane is elevated
(§9.4). Multi-line pastes always confirm (§8.8). By default administrator terminals are closed when the vault
locks (Settings → Terminal, on). Closing an elevated pane ends its process tree.

See §15.2 — hosting an elevated shell inside an unelevated window is a real security trade-off that the owner
should decide on knowingly.

### 8.10 Empty state

Dock open, no terminal: centred in the dock — 32px `square-terminal` in `text_muted`; `H2` "No terminal
open"; `Body` `text_secondary` "Shells start in C:\Users\Andreas."; primary button **New PowerShell 7** (the
default shell's name) and ghost **Choose a shell…** (opens the `+` menu). The dock bar still shows `+` and the
collapse button; the split, search and font buttons are disabled.

### 8.11 Linux and macOS

Same dock, same splits, same shortcuts (Cmd replaces Ctrl on macOS where the platform expects it).

- The `+` menu lists the user's login shell first (from `$SHELL`), then the other entries of `/etc/shells`
  that exist (bash, zsh, fish…). There is **no WSL section**.
- There is **no administrator section**. In its place, under a rule, one non-interactive line in `Small`
  `text_muted`: "Need root? Run `sudo` inside a terminal." Nothing is ever marked elevated, because the app
  cannot know what a shell has become.
- The pane header shows the shell path (`/usr/bin/zsh`).

### 8.12 Settings → Terminal

Default shell (combo) · Font size (10–24) · Scrollback lines · Cursor blink (toggle, default on) ·
Right-click (Paste/copy or Context menu) · Start in (Home folder, or a path) · Confirm multi-line paste
(toggle, default on) · Close administrator terminals when the vault locks (toggle, default on).

---

## 9. Cheatsheet panel (M6, M7)

### 9.1 Where it lives, and why

A **window-level panel on the right**, the full height between the top bar and the status bar, 340px wide,
6px from the main column (the gap resizes it, 280–480). It is *not* inside the terminal dock, for three
reasons:

1. A reference list needs height. In a 280px dock it would show five entries; at full height it shows twenty.
2. It is useful with the dock collapsed — copying a command for a terminal somewhere else.
3. Inside the dock it would take width from the panes exactly when two are side by side.

The price is that the content panel gets narrower. Below a window width of 1180 the cheatsheet therefore
**overlays** the right edge of the main column (shadow 2, no scrim) instead of pushing it.

It is opened by **one button**: the status-bar toggle **Cheatsheet** (`Ctrl+Shift+/`). The `book-open` button
in the dock bar is the same toggle, repeated where the hands already are. `Esc` closes it when it has focus.

### 9.2 Layout

| Part | Spec |
|---|---|
| Header, 48px | 18px `book-open` in accent · "Cheatsheet" `H2` · 28px close `x` |
| Tabs | A full-width segmented control: **git** · **gh** · **gt**. Remembered |
| Search, 30px | "Search git commands". Focused on open. Matches the command, its explanation and the group name, within the current tab. While a query is typed: the count ("8 of 86") at the right of the field, then a clear `x` |
| List | Scrolls. Group header 28px: name in `Micro` `text_muted`, entry count right-aligned in `MonoSmall` |
| Entry | Padding 6 × 10, radius 6, two lines: the command in `MonoSmall` `text_primary` (ellipsised; full text in the tooltip), and one sentence in `Small` `text_secondary`. Placeholders such as `<name>` stay literal |
| Entry, hover or focus | Fill `bg_surface`; two 24px buttons appear at the right: `copy` and `corner-down-left` |
| Match highlight | The matched substring on `warning.tint_bg` in `warning.tint_text`, radius 2 |
| Footer, 30px, top rule | `Small` `text_muted`: "Click an entry to copy it · ↵ inserts it at the prompt" |

### 9.3 Content

Shipped as data, not code: `assets/cheatsheets/git.toml`, `gh.toml`, `gt.toml` — groups, each a list of
`{ cmd, text }`. Target size: git ≈ 85 commands, gh ≈ 45, gt ≈ 40.

| Tab | Groups |
|---|---|
| git | Start · Stage and commit · Branches · Remotes · Stash · Look around · Undo · Rebase and merge · Tags · Settings |
| gh | Sign in · Repositories · Pull requests · Issues · Actions · Releases · Search · API |
| gt | Sign in · Repositories · Pull requests · Issues · Releases · Actions · Notifications |

The **gt** tab opens with a permanent one-line note (info tint, `info` icon): "gt is Gitea's official command
line client. It replaces tea, which Gitea has archived." The gt command names in the mockup are placeholders:
the shipped list must be written against `gt --help` of the pinned version.

### 9.4 Copy and insert

- **Click** an entry, press `Ctrl+C` on it, or use its `copy` button → the command is on the clipboard and the
  button shows a `check` for 1.2 seconds. No toast.
- **Insert** — the `corner-down-left` button, or `Enter` on a focused entry — writes the command into the
  **focused terminal pane's input, without a trailing newline**. It appears at the prompt as if typed, can be
  edited, and runs only when the user presses Enter there. The dock opens if it was collapsed, and keyboard
  focus moves to that pane. Tooltip: "Insert into terminal — does not run it".
- Insert is **disabled**, with the reason in its tooltip, when: no terminal is open ("Open a terminal
  first"); the focused pane is elevated ("Not into an administrator terminal — copy it instead"); or the tool
  is not installed.
- ↑/↓ move between entries; `/` or `Ctrl+F` returns to the search field.

### 9.5 Nothing matches

Icon `search-x`, "Nothing in git matches 'xyz'", and — when the other tabs do have matches — links
"gh: 2 matches" / "gt: 1 match" that switch tab and keep the query.

### 9.6 When gh or gt is not installed (M7)

Detected when the panel opens and after an install attempt (look the executable up on the PATH the app's
terminals use). git itself missing is handled by the Git screen and shows the same kind of card with
"Install git from git-scm.com".

The card sits above the list: `bg_surface`, 1px `border_subtle`, radius 10, padding 14, `package` icon in
`warning.mark`. The list below stays readable — commands in `text_secondary`, copy works, insert is disabled.

**gh — winget.**

> **GitHub CLI is not installed**
> gh commands will not work in a terminal until it is. Windows Package Manager can install it:
> `winget install --id GitHub.cli -e`
> [ **Install with winget** ]  [ Copy ]
> Opens a terminal tab and runs the command above, so you can watch it. Windows may ask for permission.

"Install with winget" opens the dock with a new normal (not elevated) tab and runs exactly the command shown.
When it finishes the card is replaced by a success card: "GitHub CLI is installed. Sign in once with
`gh auth login`." If winget itself is missing, the button is replaced by "Open the GitHub CLI download page".
On macOS and Linux the card shows the command for the package manager found (`brew install gh`,
`sudo apt install gh`, `sudo dnf install gh`) with **Copy** only.

**gt — verified download.** gt is not in winget, so there is no winget button.

> **Gitea CLI (gt) is not installed**
> gt is not in winget. superbackup can download the official Windows build from gitea.com, check it against
> the checksums published with the release, and put it where its terminals can find it.
> Source  `gitea.com/gitea/cli` · Version `2.1.0 · Windows x64` · Saved to `%LOCALAPPDATA%\superbackup\bin\gt.exe`
> [ **Download gt** ]  [ Release page ]
> Nothing is installed if the checksum does not match.

States of the card:

| State | What it shows |
|---|---|
| Idle | as above |
| Downloading | a 6px progress bar, "6.1 of 14.2 MB", and **Cancel** |
| Verifying | spinner, "Checking the download against the release's checksums…" |
| Installed | success outline; `circle-check` "gt 2.1.0 is installed"; rows: Download "14.2 MB from gitea.com" · Checksum `shield-check` "SHA-256 matches the release's checksum file" · Saved to …; "New terminals find it straight away. Sign in once with `gt auth login`." |
| Checksum mismatch | danger outline; "The download did not match the published checksum, so it was deleted. Nothing was installed." · **Try again** · Release page |
| Offline / not found | danger outline; the error's first line · **Try again** · Release page |

The app prepends its own `bin` folder to the `PATH` of the terminals it starts; it does not change the system
or user `PATH`. The pinned version and the release URL live in one constant. On macOS and Linux the same flow
downloads that platform's build into `~/.local/share/superbackup/bin`. (The file size and file names in the
mockup are illustrative.)

---

## 10. Google Drive destination — Sign in with Google (M12)

The destination editor's **Kind** row becomes five option cards (64px tall, 18px icon over the name, selected
= 2px accent): Local repository · OneDrive · **Google Drive** · S3-compatible · Folder mirror. (How a new
destination is *chosen* is being restructured in `sections/SECTIONS_SPEC.md`; this section specifies the
Google connection card, which is the same wherever it ends up.)

For Google Drive, **How to connect** is a card with two radio options, both always visible:

1. **Sign in with Google** — badge "Recommended". "superbackup writes to your Drive directly. Nothing else
   needs to be installed."
2. **Google Drive for Desktop folder** — the option that exists today, unchanged: "Use the folder Google's own
   app keeps in sync on this machine (for example G:\My Drive). No sign-in here; Google's app does the
   uploading." Choosing it shows today's folder picker.

Under option 1, an inset area (`bg_canvas`, 1px `border_subtle`, radius 8, padding 14) shows one of these:

| State | Contents |
|---|---|
| **Signed out** | Button **Sign in with Google** and, beside it, `Small`: "Opens your browser at accounts.google.com. superbackup never sees your Google password." |
| **Waiting** | 22px spinner in accent · **Waiting for Google…** · "Finish signing in in your browser. This window carries on by itself." · button **Cancel**. Second row, `Small`: "Browser did not open?" · link **Copy the sign-in link** · right-aligned countdown "gives up in 4:32" (five minutes) |
| **Signed in** | Row 1: a 32px initial tile · "**Signed in as** andreas@example.com" with `circle-check` · "Google account · signed in just now" · ghost **Switch account** · **Sign out**. Rule. Row 2: `folder` · "Folder `My Drive › Superbackup › AWPC34`" · "Created by superbackup just now. Backups for this machine go here." · link **Open in browser**. Row 3: `shield-check` in `success.mark` and the sentence **"superbackup can only see files and folders it created itself.** It cannot read, change or delete anything else in your Google Drive." followed by Google's own name for the permission |
| **Cancelled / denied** | Back to Signed out, with an inline neutral line: "Sign-in was cancelled. Nothing was changed." |
| **Timed out / failed** | Back to Signed out, with an inline danger line carrying the reason and **Try again** |

Beneath the inset, always, a collapsed disclosure: `chevron-right` **Use my own Google client ID** — "for
organisations that require their own OAuth app". Expanded it shows Client ID and Client secret fields and a
link to instructions, and the Sign in button then uses them.

Behaviour: the browser is the system browser (never an embedded view); the redirect is a loopback address on a
random port with PKCE; the only scope requested is `drive.file`; tokens are stored in the vault, sealed like
every other credential. The folder is `Superbackup/<machine name>`; if the app finds one it created earlier
it reuses it and says "Found the folder from 3 Nov". **Sign out** revokes the token and leaves the backups in
Drive. Test connection and Save are disabled until signed in. The rest of the editor (name, encryption, test
connection) is unchanged.

The button in production must follow Google's sign-in branding guidelines (their mark, their wording, their
colours). The mockup uses a neutral button on purpose, and no Google artwork is in this repository.

---

## 11. Icons

Lucide, ISC. 24 × 24 grid, **1.5px stroke**, round caps and joins, no fill, tinted at draw time. Sizes: 12
(chevrons in breadcrumbs, close on tabs), 14 (badges, status bar, inline), 16 (sidebar, buttons, tables, file
rows), 18 (card and settings-card headers), 22–24 (modal headers), 32 (empty states).

Names below are current Lucide names. Five of the existing ones were renamed upstream and are listed by their
new name: `circle-check` (was `check-circle-2`), `triangle-alert` (`alert-triangle`), `octagon-x`
(`x-octagon`), `ellipsis` (`more-horizontal`), `circle-minus` (`minus-circle`).

**Pipeline.** Today `gui/icons.rs` draws about sixty icons by hand with `epaint`, because no SVGs are
vendored. This redesign adds about forty. Vendor the needed Lucide SVGs under `assets/lucide/` with Lucide's
`LICENSE`, and rasterise them at start-up into an atlas (the pipeline `DESIGN_SYSTEM.md` L8 always described)
instead of hand-drawing forty more. Until then, hand-drawn shapes must match the Lucide geometry.

### 11.1 Navigation

Provisional, like the sidebar itself (§1.3): sections added by `sections/SECTIONS_SPEC.md` choose their icons
there, from Lucide, at the sizes above.

| Item | Icon |
|---|---|
| Dashboard | `layout-dashboard` |
| Jobs | `repeat` |
| Destinations | `hard-drive` |
| Storage providers | `key-round` |
| Restore | `history` |
| Activity | `list` |
| Git | `git-branch` |
| Credentials | `key-square` (was `key-round`, the same as Storage providers) |
| Settings | `settings` |
| About | `info` |
| Settings › General / Appearance / Security / Bandwidth / Terminal / Kopia | `sliders-horizontal` / `palette` / `shield` / `gauge` / `square-terminal` / `archive` |

### 11.2 Shell and window

| Action | Icon |
|---|---|
| Application mark | superbackup's own mark (`assets/icons/superbackup-mono.svg`), not a Lucide icon |
| Collapse / expand sidebar | `panel-left` |
| Search | `search` |
| Vault unlocked / locked | `lock-open` / `lock` |
| Minimise / maximise / close window | `minus` / `square` / `x` |
| Back (sub-screen) | `arrow-left` |
| Breadcrumb separator | `chevron-right` |
| More actions | `ellipsis` |
| Cheatsheet toggle | `book-open` |
| Terminal toggle | `square-terminal` |

### 11.3 Jobs, destinations, runs

| Concept | Icon |
|---|---|
| Local repository / OneDrive, Google Drive / S3 bucket / Folder mirror | `hard-drive` / `cloud` / `database` / `folder-sync` |
| Run now · Stop · Pause | `play` · `square` · `pause` |
| New | `plus` |
| Edit · Delete · Preview | `pencil` · `trash-2` · `eye` |
| Succeeded · Warnings · Failed · Running · Skipped · Queued | `circle-check` · `triangle-alert` · `octagon-x` · `refresh-cw` · `circle-minus` · `clock-4` |
| Test connection | `plug-zap` |
| Open (go to) | `arrow-right` |
| Sort indicator | `chevron-up` / `chevron-down` |

### 11.4 Restore

| Concept | Icon |
|---|---|
| Snapshot | `history` |
| Read-only | `lock` |
| This PC | `monitor` |
| Drive | `hard-drive` |
| Folder · file · text · code · archive · image | `folder` · `file` · `file-text` · `file-code` · `file-archive` · `image` |
| Up · back · refresh | `arrow-up` · `arrow-left` · `refresh-cw` |
| New folder | `folder-plus` |
| Restore (button, drop pill) | `arrow-right`, `download` |
| Drag ghost | `files` |
| Destination unreachable · no permission · no match | `cloud-off` · `ban` · `search-x` |

### 11.5 Terminal and cheatsheet

| Concept | Icon |
|---|---|
| PowerShell (both) | `terminal` |
| Command Prompt | `square-chevron-right` |
| WSL distribution, Unix shell | `server` |
| Administrator | `shield-alert` |
| New terminal | `plus` |
| Split side by side · stacked | `columns-2` · `rows-2` |
| Find · font size | `search` · `a-large-small` |
| Maximise · restore · collapse | `maximize-2` · `minimize-2` · `chevron-down` |
| Close tab / pane | `x` |
| Copy · insert into terminal · copied | `copy` · `corner-down-left` · `check` |
| Tool not installed · install · release page | `package` · `download` · `external-link` |
| Checksum verified | `shield-check` |

### 11.6 Appearance and Google

| Concept | Icon |
|---|---|
| Mode: light · dark · system | `sun` · `moon` · `monitor` |
| Mode card · accent card · your themes | `contrast` · `droplet` · `swatch-book` |
| Custom accent | `pipette` |
| Reset a seed | `rotate-ccw` |
| Import · export · open folder | `upload` · `download` · `folder-open` |
| Sign in · waiting | `log-in` · `loader-circle` |
| Limited access | `shield-check` |
| Open in browser | `external-link` |
| Disclosure | `chevron-right` / `chevron-down` |

---

## 12. Motion

egui repaints on demand; an idle window must cost nothing. Motion is therefore short, rare, and never a loop
unless something is actually happening.

| What | Duration | Curve | Notes |
|---|---|---|---|
| Hover and press colour | 110 ms | linear (`animate_bool_with_time`) | unchanged |
| Focus ring, selection, drop-target outline | 0 ms | — | never animated |
| **Dock fold-in / fold-out** | 120 ms | ease-out cubic on the height | `ctx.animate_value_with_time`; the content panel resizes with it |
| **Cheatsheet fold-in / fold-out** | 120 ms | ease-out cubic on the width | same |
| Dock maximise / restore | 0 ms | — | a jump; animating a terminal reflow is wasted work |
| Menus, popovers, tooltips | 0 ms | — | |
| Theme change | 0 ms | — | one repaint |
| Drag ghost | follows the pointer | — | pointer movement already repaints |
| Progress value | 220 ms lerp | linear | unchanged |
| Spinners (`refresh-cw`, `loader-circle`) | 0.75 rev/s | linear | only while the thing they describe is running |
| Terminal cursor blink | 530 ms on / 530 ms off | — | only in the focused pane of a focused window; schedule the next repaint with `request_repaint_after` rather than repainting continuously. Off entirely under "reduce motion" or when disabled in settings |
| Terminal output | — | — | the reader thread requests a repaint when bytes arrive, coalesced to at most one per 16 ms |
| Toasts | 140 ms in, 180 ms out | unchanged | |

This amends `DESIGN_SYSTEM.md` §6.2 ("no slide-in panels"): the two fold-in panels are the only exceptions.
Under the OS "reduce motion" setting both collapse to 0 ms.

Shadows are unchanged — level 1 for menus, popovers, tooltips and the drag ghost; level 2 for modals and the
overlaid cheatsheet. Panels and cards have none; the shell/panel fill difference does that work. There is no
blur, acrylic or translucency anywhere in the design.

---

## 13. What changes per screen

"Restyle" means: new tokens, new shell, title in `H2` in a 48px panel header, 36px table rows with unfilled
headers, per-screen search moved to the top bar — and nothing else. Screens and sections introduced by
`sections/SECTIONS_SPEC.md` (Containers, WSL, the job and destination choosers, the settings sub-navigation)
are scoped there and follow the same restyle rules.

| Screen | Change | Size |
|---|---|---|
| **App shell** (`app.rs`, `render.rs`, `nav.rs`) | New top bar; sidebar with section headers and bottom-pinned Settings/About (item list per SECTIONS_SPEC); floating content panel with corner masks; status bar with two toggles; vault chip moves to the top bar; main column learns to host the dock and the cheatsheet | Large |
| **Theme** (`theme.rs`) | `Tokens::from_seeds`; ten built-ins from `themes.json`; accent override; `ansi`; `text_oncolor` honoured everywhere; contrast tests run over all ten themes × nine accents | Large |
| **Icons** (`icons.rs`) | About forty new icons; move to vendored Lucide SVGs | Medium |
| **Dashboard** | Restyle. Summary cards 88px. Running card keeps its content; progress and spinner in accent, badge in info. Job cards unchanged at 96px | Small |
| **Jobs** | Restyle + the details pane (§1.6). "Group by" and "Filter" stay in the panel header; search moves to the top bar | Medium |
| **Job detail, Job editor, Preview** | Restyle; breadcrumb header. Source folders gain "Open a terminal here" | Small |
| **Destinations** | Restyle | Small |
| **Destination editor** | Restyle; Kind becomes option cards; **Google Drive sign-in** (§10) | Medium |
| **Storage providers, Provider editor** | Restyle | Small |
| **Git** | Restyle; rows 34px; each row gains "Open a terminal here"; the existing "install gh" card adopts the card of §9.6 | Small |
| **Credentials** | Restyle; icon becomes `key-square` | Small |
| **Restore** | **Rewritten** as the dual pane (§7). The destination list, the folder-mirror note, the checkbox column and the basket go; the confirmation sheet and progress strip are new | Large |
| **Activity, Run detail** | Restyle. Log blocks use `bg_code` | Small |
| **Settings** | Inner navigation column; new **Appearance** page and **theme editor** (§6); new **Terminal** page (§8.12); theme control leaves General | Large |
| **About** | Restyle. Add Lucide (ISC) and the terminal crates to the licence list | Small |
| **Locked** (M11) | Restyle only; still the whole window. Bare top bar (mark, name, window buttons), no sidebar, no search, no panel toggles. The unlock card (420px) and "Recent backups" card (340px) float side by side on the shell, top-aligned 150px below the top bar; below window width 1000 they stack. Lock mark in a 48px `bg_raised` tile, icon in accent | Small |
| **Onboarding, wizard, write-it-down** | Restyle. Bare top bar as on Locked; content on one centred floating panel, max width 640 | Small |
| **Modals** | Restyle. Radius 14 kept; popup menus drop to radius 10 | Small |
| **Toasts** | Restyle. They anchor to the bottom right of the *content panel*, above the dock | Small |
| **Terminal dock** | New (§8) | Very large |
| **Cheatsheet** | New (§9) | Medium |
| **Tray icons, tray menu** | Unchanged. Tray inks are not themed | — |

---

## 14. What this replaces in `DESIGN_SYSTEM.md`

| Old section | Status |
|---|---|
| §0 principle 5 "Inter and a single blue" | Replaced: one accent per theme, copper by default |
| §2 Colour tokens (both palettes) | Replaced by §3–§5 here. The token *names* are unchanged |
| §3 Typography | Kept; usage changes in §2.1 |
| §4.2 egui spacing | Kept |
| §4.3 Window frame, §4.4 Reflow | Replaced by §1. Reflow rule 5 (two-pane screens) no longer applies to Restore |
| §4.5 Radii | Kept, plus `PANEL` and `PANE`; menus 14 → 10 |
| §5.4 Icon map | Extended by §11 |
| §6.2 Motion | Amended by §12 |
| §7 Tray icons | Kept untouched |
| §8.6 Card "selected" (3px left bar), §8.15 Navigation rail item | Replaced by §1.3; cards select with a 2px accent outline |
| §8.7 Table | Header fill and heights change (§2.2); the rest kept |
| §9.1 Keyboard map | Kept, plus the terminal, cheatsheet and restore keys here. `Ctrl+F` focuses the top-bar search. `F5` is overridden on Restore |
| §11 Theming notes | Replaced by §4.3–§4.6 |

---

## 15. Things engineers should know before starting

### 15.1 The terminal is most of the work

egui has no terminal widget. The dock needs a pseudo-terminal per pane (ConPTY on Windows, a pty elsewhere —
`portable-pty`, MIT), a VT state machine (`alacritty_terminal`, Apache-2.0, or `vt100`, MIT), and a custom
painter that draws the visible rows of the cell grid with the monospace font: one galley per row with colour
runs, plus background rectangles, cursor and selection. Things that are easy to underestimate: double-width
CJK and emoji cells, IME composition, bracketed paste, mouse reporting, alternate screen, resize reflow, and
keeping `request_repaint` coalesced so a `cargo build` scrolling past does not pin a core. Font ligatures and
colour emoji are out of scope. Budget this as a project of its own, behind a feature flag.

### 15.2 An elevated shell inside a normal window is a trade-off

Windows Terminal refuses to mix elevated and normal tabs in one window, on purpose: a window running at
normal integrity can be driven by any other normal-integrity program (synthetic input, automation APIs), so an
elevated shell hosted in it is an administrator prompt that unelevated code can type into. The design in §8.9
does what was asked and marks such panes unmistakably, and its guard rails (no programmatic insert, no
inheritance, no restore, paste confirmation, closed on lock) narrow the gap; they do not close it.

Also, an unelevated process cannot attach a ConPTY to an elevated child. It needs a small elevated helper
(started through UAC) that owns the pty and talks to the GUI over a pipe restricted to the same user and
session, with a per-session secret.

The safer alternative, if the owner prefers it: "Run as administrator" opens a **separate, elevated
superbackup terminal window** (same look, red title bar) rather than a pane. The visual language in §8.9
carries over unchanged.

### 15.3 Custom title bar

Stage 2 of §1.2 (no native decorations) gives the look in the mockups but: Windows 11's snap-layout flyout on
the maximise button is lost; resize borders and the drop shadow must be re-created
(`ViewportCommand::BeginResize`, DWM corner preference); the three caption buttons need AccessKit labels.
macOS can keep its traffic lights with a full-size content view. Stage 1 (tinted native caption) costs 32px
of height and none of those problems. Ship stage 1 first.

### 15.4 Other egui realities the design already accounts for

- **No blur, acrylic or translucency** is used. Shadows appear only on popups, modals, the drag ghost and the
  overlaid cheatsheet.
- **Rounded clipping** does not exist: corner masks, §1.5.
- **Dashed strokes**: `Shape::dashed_line` handles straight runs. Draw the drop outline as four dashed edges
  that stop 8px short of each corner plus four solid quarter-arcs; nobody will see the difference.
- **No letter-spacing**: section headers are sentence case in `Micro`, not tracked capitals.
- **Drag and drop inside the window** is ordinary egui (`dnd_drag_source` / `dnd_drop_zone`, or pointer state
  by hand). **Dragging out of the window into Explorer, and dragging between two OS windows, is not
  available** without per-platform shell integration; the design does not rely on it.
- **Colour picker**: egui's own. No screen eyedropper.
- **Theme cards** are a dozen painted rectangles each; ten of them cost nothing.
- **Runtime themes** break two old rules — "tokens are `const`" and "no runtime hex parsing". The first
  becomes "tokens are built once per theme change and cached"; the second becomes "hex is parsed in the theme
  loader only".
- **`Tokens` stays `Copy`**: twelve seeds in, the same struct out, plus `ansi: [Color32; 8]`.
- **`wsl.exe -l -q` prints UTF-16LE**; decode it as such or the distro names come out with NULs between
  letters.

### 15.5 Restore

- `kopia restore` can skip or overwrite existing files. **"Keep both" is not a kopia mode**: it needs a
  restore into a temporary sibling folder followed by a rename pass. It can ship after the other two; until
  then hide the third option card rather than disabling it.
- The collision pre-flight is cheap for top-level names and expensive for everything inside folders. The sheet
  wording ("14 files inside differ") assumes a bounded comparison; if that is too slow, the banner falls back
  to "website already exists; files inside may be replaced".
- `F5` is "refresh status" everywhere else (old §9.1). On Restore it restores. That is deliberate — it is the
  key file managers with two panes use — but it is an inconsistency someone will notice.

### 15.6 gt and Google

- The gt download needs: a pinned version, the release's checksum file fetched over TLS from the same host,
  SHA-256 over the download, atomic move into place, and nothing left behind on mismatch. Decide whether the
  checksum file alone is enough or whether the expected hash should also be compiled into superbackup for the
  pinned version (stronger: a compromised release page cannot serve a matching pair).
- The gt cheatsheet content cannot be written from memory; it has to come from the pinned version's help.
- Google sign-in needs a loopback HTTP listener, PKCE, and a client ID published by the project. Until Google
  has verified the OAuth consent screen, users see Google's "unverified app" interstitial, which the design
  cannot remove; that is one reason "Use my own Google client ID" exists. Check that kopia's Google Drive
  backend can be driven with a user OAuth token limited to `drive.file`; if it only takes service-account
  credentials, the storage layer needs work that no screen can paper over.

---

## Appendix A — Derived tokens for all ten themes (test vectors)

Output of the rules in §4.2 for the seeds in `themes.json`, no accent override. A Rust
`Tokens::from_seeds` should reproduce this table exactly.

| Token | Graphite | Ash | Carbon | Umber | Plum | Slate | Contrast | Paper | Sand | Sage |
|---|---|---|---|---|---|---|---|---|---|---|
| `bg_canvas` | `#1E1E1E` | `#2F2F2F` | `#000000` | `#221D19` | `#201B24` | `#14171C` | `#000000` | `#F6F6F6` | `#F5F0E6` | `#F0F4EE` |
| `bg_rail` | `#161616` | `#272727` | `#000000` | `#1A1613` | `#18141B` | `#101318` | `#000000` | `#E9E9E9` | `#E8E1D5` | `#E1E7DF` |
| `bg_surface` | `#262626` | `#383838` | `#0D0D0D` | `#2B2520` | `#29232E` | `#1B1F26` | `#0A0A0A` | `#FFFFFF` | `#FFFCF6` | `#FBFDFA` |
| `bg_surface_hover` | `#303030` | `#414141` | `#181818` | `#352F2A` | `#332D38` | `#252930` | `#161616` | `#F4F4F4` | `#F4F1EB` | `#F0F2EF` |
| `bg_raised` | `#2F2F2F` | `#424242` | `#1A1A1A` | `#352E28` | `#332C39` | `#232833` | `#161616` | `#EFEFEF` | `#EEE8DC` | `#E8EEE5` |
| `bg_input` | `#151515` | `#212121` | `#000000` | `#181412` | `#161319` | `#0E1014` | `#000000` | `#FFFFFF` | `#FFFEFA` | `#FDFEFC` |
| `bg_code` | `#191919` | `#272727` | `#000000` | `#1C1814` | `#1A161E` | `#101317` | `#000000` | `#EFEFEF` | `#EFEAE0` | `#EAEEE8` |
| `bg_scrim` | `#000000 @ 62%` | `#000000 @ 62%` | `#000000 @ 62%` | `#000000 @ 62%` | `#000000 @ 62%` | `#000000 @ 62%` | `#000000 @ 62%` | `#1B1B1B @ 42%` | `#2A2520 @ 42%` | `#1D241F @ 42%` |
| `text_primary` | `#EDEDED` | `#EBEBEB` | `#F2F2F2` | `#F0E9E1` | `#EEE9F2` | `#E8ECF2` | `#FFFFFF` | `#1B1B1B` | `#2A2520` | `#1D241F` |
| `text_muted` | `#9C9C9C` | `#B0B0B0` | `#9E9E9E` | `#A99C90` | `#A49AAD` | `#8A94A1` | `#D6D6D6` | `#666666` | `#6B6257` | `#5C675E` |
| `text_secondary` | `#C0C0C0` | `#CBCBCB` | `#C4C4C4` | `#C9BFB4` | `#C5BECC` | `#B4BCC5` | `#E8E8E8` | `#444444` | `#4E473E` | `#404942` |
| `text_disabled` | `#606060` | `#747474` | `#555555` | `#696057` | `#665E6D` | `#515964` | `#6C6C6C` | `#B1B1B1` | `#B3ACA0` | `#A9B1A8` |
| `border_subtle` | `#383838` | `#4D4D4D` | `#2A2A2A` | `#413831` | `#3F3747` | `#2A303B` | `#8F8F8F` | `#DCDCDC` | `#DAD2C3` | `#D1D9CE` |
| `border_strong` | `#515151` | `#636363` | `#464646` | `#5A514A` | `#58505F` | `#454A55` | `#9F9F9F` | `#C1C1C1` | `#C1BAAC` | `#B8C0B6` |
| `border_control` | `#787878` | `#8E8E8E` | `#666666` | `#807770` | `#7E7684` | `#6E737C` | `#B1B1B1` | `#8A8A8A` | `#8A8379` | `#828A81` |
| `accent` | `#E08A5C` | `#D8B483` | `#F0935F` | `#E3826A` | `#C792EA` | `#5B9BFF` | `#FFD21F` | `#B04E25` | `#A44A1C` | `#2A7658` |
| `text_link` | `#E08A5C` | `#D8B483` | `#F0935F` | `#E3826A` | `#C792EA` | `#5B9BFF` | `#FFD21F` | `#B04E25` | `#A44A1C` | `#2A7658` |
| `border_focus` | `#E08A5C` | `#D8B483` | `#F0935F` | `#E3826A` | `#C792EA` | `#5B9BFF` | `#FFD21F` | `#B04E25` | `#A44A1C` | `#2A7658` |
| `text_oncolor` | `#111111` | `#111111` | `#111111` | `#111111` | `#111111` | `#111111` | `#111111` | `#FFFFFF` | `#FFFFFF` | `#FFFFFF` |
| `accent_fill` | `#E08A5C` | `#D8B483` | `#F0935F` | `#E3826A` | `#C792EA` | `#5B9BFF` | `#FFD21F` | `#B04E25` | `#A44A1C` | `#2A7658` |
| `accent_fill_hover` | `#E3966C` | `#DCBC8F` | `#F29E6F` | `#E68E79` | `#CD9DEC` | `#6BA5FF` | `#FFD635` | `#9E4621` | `#944319` | `#266A4F` |
| `accent_fill_active` | `#CF8056` | `#C8A77A` | `#DE8959` | `#D27963` | `#B888D9` | `#5590EC` | `#ECC31E` | `#90401E` | `#863D17` | `#226148` |
| `accent_fill_border` | `#E7A480` | `#E1C49E` | `#F3AB82` | `#E99E8B` | `#D3AAEF` | `#7FB1FF` | `#FFDC50` | `#893D1D` | `#803A16` | `#215C45` |
| `bg_selected` | `#4B3A31` | `#585147` | `#3A281D` | `#50382F` | `#493954` | `#283851` | `#3B320E` | `#F2E3DC` | `#F0E0D3` | `#DAE7E0` |
| `success.mark` | `#5FBF77` | `#6CC784` | `#5FCB7C` | `#7DBE6E` | `#62C482` | `#4FBF6B` | `#5CFF95` | `#1B7A3D` | `#2F7436` | `#2B7A3B` |
| `success.tint_bg` | `#304235` | `#415246` | `#1C2F21` | `#3A412E` | `#33403D` | `#243C32` | `#193623` | `#E1EEE6` | `#E4EADD` | `#E0ECE1` |
| `success.tint_text` | `#8ACD9A` | `#92D2A3` | `#8BD79F` | `#A0CB90` | `#8CCFA4` | `#7DCC94` | `#8DFFB5` | `#1B4F2E` | `#2D502C` | `#25532E` |
| `warning.mark` | `#E2B341` | `#E6BC55` | `#EDBB45` | `#E5B549` | `#E3B548` | `#E0A83A` | `#FFB833` | `#8A5B00` | `#855600` | `#845700` |
| `warning.tint_bg` | `#483F2B` | `#57503D` | `#352C17` | `#4C3F27` | `#4A3D33` | `#3E382A` | `#362911` | `#F0EADE` | `#EFE6D6` | `#ECE7DA` |
| `warning.tint_text` | `#E5C475` | `#E8CA82` | `#EECC79` | `#E8C577` | `#E6C57B` | `#E2BC71` | `#FFCD70` | `#583E0C` | `#5C400E` | `#56400E` |
| `danger.mark` | `#F26D6D` | `#F58080` | `#FF7373` | `#F0696B` | `#F56F7C` | `#FF6B72` | `#FF8080` | `#C1292F` | `#B92F2F` | `#BC2E35` |
| `danger.tint_bg` | `#4B3333` | `#5A4545` | `#391F1F` | `#4E312E` | `#4E313C` | `#442D34` | `#361F1F` | `#F7E3E4` | `#F6E1DC` | `#F3E2E0` |
| `danger.tint_text` | `#F09393` | `#F1A8A8` | `#FB9999` | `#F08F8E` | `#F3949F` | `#F89298` | `#FFA6A6` | `#762326` | `#792A28` | `#742A2B` |
| `info.mark` | `#56B9B0` | `#66C2BA` | `#57C4BA` | `#5FB8A8` | `#5CBFC0` | `#69AEFF` | `#66E5E5` | `#0E7470` | `#1D726B` | `#256E86` |
| `info.tint_bg` | `#2F403F` | `#40514F` | `#1A2E2C` | `#343F38` | `#323F48` | `#29394D` | `#1B3131` | `#E0EDEC` | `#E2EAE4` | `#DFEAEB` |
| `info.tint_text` | `#83C9C2` | `#8ECEC9` | `#86D2CB` | `#8AC7B9` | `#88CCCF` | `#8FC1FB` | `#94EDED` | `#144C4A` | `#234F49` | `#214D58` |
| `neutral.mark` | `#9C9C9C` | `#B0B0B0` | `#9E9E9E` | `#A99C90` | `#A49AAD` | `#8A94A1` | `#D6D6D6` | `#666666` | `#6B6257` | `#5C675E` |
| `neutral.tint_bg` | `#2F2F2F` | `#424242` | `#1A1A1A` | `#352E28` | `#332C39` | `#232833` | `#161616` | `#EFEFEF` | `#EEE8DC` | `#E8EEE5` |
| `neutral.tint_text` | `#C0C0C0` | `#CBCBCB` | `#C4C4C4` | `#C9BFB4` | `#C5BECC` | `#B4BCC5` | `#E8E8E8` | `#444444` | `#4E473E` | `#404942` |
| `danger_fill` | `#964444` | `#984F4F` | `#9E4747` | `#954142` | `#98454D` | `#9E4247` | `#6B3636` | `#9A2126` | `#942626` | `#96252A` |
| `danger_fill_hover` | `#A05757` | `#A26161` | `#A85959` | `#A05455` | `#A2585F` | `#A85559` | `#7A4A4A` | `#A4373C` | `#9F3C3C` | `#A03B3F` |
| `danger_fill_active` | `#843C3C` | `#864646` | `#8B3E3E` | `#83393A` | `#863D44` | `#8B3A3E` | `#5E3030` | `#881D21` | `#822121` | `#842125` |
| `danger_fill_border` | `#B67C7C` | `#B78484` | `#BB7E7E` | `#B57A7B` | `#B77D82` | `#BB7B7E` | `#977272` | `#881D21` | `#822121` | `#842125` |
| `progress_track` | `#404040` | `#4F4F4F` | `#2B2B2B` | `#453E39` | `#433D47` | `#363A41` | `#2A2A2A` | `#E1E1E1` | `#E3E0DA` | `#DEE1DE` |
| `progress_fill` | `#E08A5C` | `#D8B483` | `#F0935F` | `#E3826A` | `#C792EA` | `#5B9BFF` | `#FFD21F` | `#B04E25` | `#A44A1C` | `#2A7658` |
| `progress_fill_warn` | `#E2B341` | `#E6BC55` | `#EDBB45` | `#E5B549` | `#E3B548` | `#E0A83A` | `#FFB833` | `#8A5B00` | `#855600` | `#845700` |
| `progress_fill_error` | `#F26D6D` | `#F58080` | `#FF7373` | `#F0696B` | `#F56F7C` | `#FF6B72` | `#FF8080` | `#C1292F` | `#B92F2F` | `#BC2E35` |
| `rail_selected_bg` | `#2C2C2C` | `#3B3B3B` | `#181818` | `#2F2B28` | `#2D2930` | `#26292E` | `#1A1A1A` | `#D9D9D9` | `#D9D2C7` | `#D1D7D0` |
| `rail_selected_marker` | `#E08A5C` | `#D8B483` | `#F0935F` | `#E3826A` | `#C792EA` | `#5B9BFF` | `#FFD21F` | `#B04E25` | `#A44A1C` | `#2A7658` |
| `overlay_locked` | `#1E1E1E @ 70%` | `#2F2F2F @ 70%` | `#000000 @ 70%` | `#221D19 @ 70%` | `#201B24 @ 70%` | `#14171C @ 70%` | `#000000 @ 70%` | `#F6F6F6 @ 72%` | `#F5F0E6 @ 72%` | `#F0F4EE @ 72%` |
| `ansi[0]` | `#191919` | `#272727` | `#000000` | `#1C1814` | `#1A161E` | `#101317` | `#000000` | `#1B1B1B` | `#2A2520` | `#1D241F` |
| `ansi[1]` | `#F26D6D` | `#F58080` | `#FF7373` | `#F0696B` | `#F56F7C` | `#FF6B72` | `#FF8080` | `#C1292F` | `#B92F2F` | `#BC2E35` |
| `ansi[2]` | `#5FBF77` | `#6CC784` | `#5FCB7C` | `#7DBE6E` | `#62C482` | `#4FBF6B` | `#5CFF95` | `#1B7A3D` | `#2F7436` | `#2B7A3B` |
| `ansi[3]` | `#E2B341` | `#E6BC55` | `#EDBB45` | `#E5B549` | `#E3B548` | `#E0A83A` | `#FFB833` | `#8A5B00` | `#855600` | `#845700` |
| `ansi[4]` | `#6F9FE8` | `#6F9FE8` | `#6F9FE8` | `#6F9FE8` | `#6F9FE8` | `#6F9FE8` | `#6F9FE8` | `#2F5FB8` | `#2F5FB8` | `#2F5FB8` |
| `ansi[5]` | `#C58BE0` | `#C58BE0` | `#C58BE0` | `#C58BE0` | `#C58BE0` | `#C58BE0` | `#C58BE0` | `#8B3FB0` | `#8B3FB0` | `#8B3FB0` |
| `ansi[6]` | `#56B9B0` | `#66C2BA` | `#57C4BA` | `#5FB8A8` | `#5CBFC0` | `#69AEFF` | `#66E5E5` | `#0E7470` | `#1D726B` | `#256E86` |
| `ansi[7]` | `#C0C0C0` | `#CBCBCB` | `#C4C4C4` | `#C9BFB4` | `#C5BECC` | `#B4BCC5` | `#E8E8E8` | `#666666` | `#6B6257` | `#5C675E` |
