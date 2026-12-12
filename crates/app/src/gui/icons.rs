//! The icon set: Lucide, drawn from its own SVG files as vectors.
//!
//! `DESIGN_SYSTEM.md` section 5 specifies Lucide. For most of this project's
//! life there was not a single Lucide file in the repository, and every icon
//! here was a redrawing by hand on the same grid: straight segments standing
//! in for curves, a cloud with sixteen corners, a gear made of eight spokes.
//! They looked like Lucide from across the room.
//!
//! They are now the real ones. `assets/icons/lucide/` holds the upstream SVGs
//! at a pinned release, `include_str!` puts them in the binary, [`svg`] turns
//! each into polylines the first time it is drawn, and `epaint` strokes them.
//!
//! # Why vectors and not an atlas
//!
//! The design system's first plan was to rasterise with `resvg` into a
//! texture atlas at five sizes and again on every DPI change. Polylines need
//! none of that: they are right at any size and any scale factor, tinting is
//! the stroke colour, the running mark turns by rotating points, and the whole
//! set is fifty kilobytes of text with no start-up cost. What it gives up is
//! that the stroking is `epaint`'s, which has no round joins or caps, and that
//! a scaled outline does not land on pixels by itself. `Run::paint` is what
//! is done about the first and [`hint`] about the second.
//!
//! # One list
//!
//! The `lucide!` table below is the only place an icon is declared. The enum,
//! [`Icon::ALL`], the file name and the `include_str!` all come out of it, so
//! a variant cannot exist without its file, or a file be loaded under the
//! wrong name. `assets/icons/lucide/README.md` says how to add one.
//!
//! # Names
//!
//! A variant is named after the Lucide glyph it draws, as that glyph was
//! called when the variant was added. Lucide renames things - `alert-triangle`
//! has been `triangle-alert` and is now `triangle-exclamation-point` - and
//! chasing that through every call site would be churn with no reader. The
//! table maps the old variant to the current file, and the aliases under it
//! let new code use whichever name it finds in the Lucide documentation.
//!
//! The concept -> icon mapping in section 5.4 is normative and lives in
//! [`Icon::for_destination_kind`] and friends, so one concept can never be two
//! icons in two places.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]
use std::sync::OnceLock;

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2};

pub mod hint;
pub mod svg;

/// Declares the icon set: one line per icon, variant on the left, the name of
/// its file under `assets/icons/lucide/` on the right.
macro_rules! lucide {
    ($( $(#[$attribute:meta])* $variant:ident => $file:literal, )+) => {
        /// Every icon the interface uses, named after the Lucide glyph it draws.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Icon {
            $( $(#[$attribute])* $variant, )+
        }

        impl Icon {
            /// Every icon, in declaration order. `ALL[i] as usize == i`.
            pub const ALL: &'static [Icon] = &[ $( Icon::$variant, )+ ];

            /// The name of the Lucide icon this draws, at the pinned release:
            /// the file name without its extension.
            pub const fn lucide_name(self) -> &'static str {
                match self {
                    $( Icon::$variant => $file, )+
                }
            }

            /// The SVG, as vendored.
            fn source(self) -> &'static str {
                match self {
                    $( Icon::$variant => include_str!(concat!(
                        "../../../../assets/icons/lucide/", $file, ".svg"
                    )), )+
                }
            }
        }
    };
}

lucide! {
    // Navigation
    LayoutDashboard => "layout-dashboard",
    Repeat => "repeat",
    HardDrive => "hard-drive",
    KeyRound => "key-round",
    /// Lucide `history`, renamed upstream to `rotate-ccw-clock`.
    History => "rotate-ccw-clock",
    List => "list",
    Settings => "settings",
    Info => "info",
    // Domain
    Cloud => "cloud",
    Database => "database",
    FolderSync => "folder-sync",
    Folder => "folder",
    FolderOpen => "folder-open",
    FileText => "file-text",
    /// Lucide `filter-x`, renamed upstream to `funnel-x`.
    FilterX => "funnel-x",
    Clock => "clock",
    Gauge => "gauge",
    Archive => "archive",
    Terminal => "terminal",
    GitBranch => "git-branch",
    Stethoscope => "stethoscope",
    Sparkles => "sparkles",
    Shield => "shield",
    // Actions
    Play => "play",
    Square => "square",
    Pause => "pause",
    Lock => "lock",
    LockOpen => "lock-open",
    PlugZap => "plug-zap",
    Copy => "copy",
    Eye => "eye",
    EyeOff => "eye-off",
    /// The bin with two lines on it: Lucide `trash-2`, which upstream has
    /// since made the plain `trash`.
    Trash => "trash",
    Pencil => "pencil",
    Plus => "plus",
    ExternalLink => "external-link",
    /// A repository's address on the web. Lucide `globe`.
    Globe => "globe",
    Download => "download",
    Printer => "printer",
    Search => "search",
    SearchX => "search-x",
    // Status
    /// Lucide `check-circle-2`, renamed upstream to `circle-check`.
    CheckCircle => "circle-check",
    /// Lucide `alert-triangle`, then `triangle-alert`, now
    /// `triangle-exclamation-point`.
    AlertTriangle => "triangle-exclamation-point",
    /// Lucide `x-octagon`, renamed upstream to `octagon-x`.
    XOctagon => "octagon-x",
    RefreshCw => "refresh-cw",
    /// Lucide `minus-circle`, renamed upstream to `circle-minus`.
    MinusCircle => "circle-minus",
    Clock4 => "clock-4",
    Circle => "circle",
    CircleDashed => "circle-dashed",
    // Chrome
    Check => "check",
    X => "x",
    ChevronDown => "chevron-down",
    ChevronUp => "chevron-up",
    ChevronRight => "chevron-right",
    ChevronLeft => "chevron-left",
    ArrowLeft => "arrow-left",
    /// Lucide `more-horizontal`, renamed upstream to `ellipsis`.
    MoreHorizontal => "ellipsis",
    /// Lucide `more-vertical`, renamed upstream to `ellipsis-vertical`.
    MoreVertical => "ellipsis-vertical",

    // Everything below was added for the redesign, and is named as Lucide
    // names it at the pinned release.

    // Window and layout
    House => "house",
    PanelLeft => "panel-left",
    PanelBottom => "panel-bottom",
    PanelRight => "panel-right",
    SquareTerminal => "square-terminal",
    Columns2 => "columns-2",
    Rows2 => "rows-2",
    Maximize2 => "maximize-2",
    Minimize2 => "minimize-2",
    LayoutGrid => "layout-grid",
    ListTree => "list-tree",
    GripVertical => "grip-vertical",
    SlidersHorizontal => "sliders-horizontal",
    Keyboard => "keyboard",
    // Appearance
    ALargeSmall => "a-large-small",
    Palette => "palette",
    Sun => "sun",
    Moon => "moon",
    Monitor => "monitor",
    Droplet => "droplet",
    // Files and folders
    File => "file",
    FileArchive => "file-archive",
    FolderInput => "folder-input",
    FolderOutput => "folder-output",
    FolderPlus => "folder-plus",
    FolderTree => "folder-tree",
    BookOpen => "book-open",
    Package => "package",
    Save => "save",
    // Storage and transfer
    Server => "server",
    Upload => "upload",
    CloudUpload => "cloud-upload",
    CloudDownload => "cloud-download",
    CloudOff => "cloud-off",
    HardDriveDownload => "hard-drive-download",
    HardDriveUpload => "hard-drive-upload",
    // Security
    ShieldCheck => "shield-check",
    /// Lucide `shield-alert`, renamed upstream.
    ShieldExclamationPoint => "shield-exclamation-point",
    LockKeyhole => "lock-keyhole",
    Key => "key",
    /// Lucide `fingerprint`, renamed upstream.
    FingerprintPattern => "fingerprint-pattern",
    User => "user",
    // Status and time
    /// Lucide `circle-alert`, renamed upstream.
    CircleExclamationPoint => "circle-exclamation-point",
    CircleX => "circle-x",
    CirclePlay => "circle-play",
    CircleStop => "circle-stop",
    /// Lucide `circle-help`, renamed upstream.
    CircleQuestionMark => "circle-question-mark",
    Bell => "bell",
    BellOff => "bell-off",
    Activity => "activity",
    Zap => "zap",
    Timer => "timer",
    Calendar => "calendar",
    // Actions
    RefreshCcw => "refresh-ccw",
    RotateCcw => "rotate-ccw",
    ScrollText => "scroll-text",
    Undo2 => "undo-2",
    Link => "link",
    /// Lucide `unlink`, renamed upstream.
    LinkBroken => "link-broken",
    Power => "power",
    Wrench => "wrench",
    Star => "star",
    Pin => "pin",
    Tag => "tag",
    Code => "code",
    ClipboardCopy => "clipboard-copy",
    ClipboardPaste => "clipboard-paste",
    Scissors => "scissors",
    Funnel => "funnel",
    // Version control
    GitCommitHorizontal => "git-commit-horizontal",
    GitPullRequest => "git-pull-request",
    GitMerge => "git-merge",
    // Chrome
    ArrowRight => "arrow-right",
    ArrowUp => "arrow-up",
    ArrowDown => "arrow-down",
    ArrowUpDown => "arrow-up-down",
    CornerDownRight => "corner-down-right",
    ChevronsUpDown => "chevrons-up-down",
    // Sections: the grouped sidebar and structured Settings
    // (`design/redesign/sections/SECTIONS_SPEC.md` §14).
    Container => "container",
    Layers => "layers",
    Disc3 => "disc-3",
    Network => "network",
    GalleryVerticalEnd => "gallery-vertical-end",
    KeySquare => "key-square",
    ServerCog => "server-cog",
    Plug => "plug",
    Unplug => "unplug",
    // The choosers and the job editor's sub-navigation (the same document,
    // §14.2 and §14.3).
    FolderCode => "folder-code",
    ScanSearch => "scan-search",
    CalendarClock => "calendar-clock",
    RotateCw => "rotate-cw",
    CopyCheck => "copy-check",
    Lightbulb => "lightbulb",
}

/// Other names for the same icons.
///
/// Lucide's own renames, in both directions: the current name for a variant
/// that predates it, and the previous name for a variant added after. They
/// are constants, not variants, so there is still exactly one icon per glyph
/// and [`Icon::ALL`] lists each once; they work wherever a variant does,
/// patterns included.
#[allow(non_upper_case_globals)]
impl Icon {
    pub const RotateCcwClock: Icon = Icon::History;
    pub const FunnelX: Icon = Icon::FilterX;
    pub const CircleCheck: Icon = Icon::CheckCircle;
    pub const TriangleExclamationPoint: Icon = Icon::AlertTriangle;
    pub const TriangleAlert: Icon = Icon::AlertTriangle;
    pub const OctagonX: Icon = Icon::XOctagon;
    pub const CircleMinus: Icon = Icon::MinusCircle;
    pub const Ellipsis: Icon = Icon::MoreHorizontal;
    pub const EllipsisVertical: Icon = Icon::MoreVertical;

    pub const ShieldAlert: Icon = Icon::ShieldExclamationPoint;
    pub const Fingerprint: Icon = Icon::FingerprintPattern;
    pub const CircleAlert: Icon = Icon::CircleExclamationPoint;
    pub const CircleHelp: Icon = Icon::CircleQuestionMark;
    pub const Unlink: Icon = Icon::LinkBroken;
}

/// The stroke width on the 24-unit grid (`DESIGN_SYSTEM.md` section 5.1).
/// Lucide ships at 2; this interface is drawn a little lighter.
const STROKE: f32 = 1.5;

/// The stroke width, in physical pixels, from which line ends and corners are
/// rounded off with discs. See [`Run::paint`] for why it is not zero.
const ROUND_FROM: f32 = 2.0;

/// How much smaller the solid icons are drawn than their outlines.
///
/// A filled shape carries several times the ink of its own outline, and
/// Lucide's `square` is eighteen units of a 24-unit grid: filled at full size
/// it is a slab that outweighs the label beside it. At three quarters the
/// solid three sit where the hand-drawn ones they replace did, and where a
/// transport control sits in any player.
const SOLID_SCALE: f32 = 0.75;

impl Icon {
    /// The icon for a destination kind (`DESIGN_SYSTEM.md` §5.4).
    pub fn for_destination_kind(kind: &superbackup_core::model::DestinationKind) -> Icon {
        use superbackup_core::model::DestinationKind as K;
        match kind {
            K::LocalRepository { .. } => Icon::HardDrive,
            K::OneDrive { .. } | K::GoogleDrive { .. } => Icon::Cloud,
            K::S3 { .. } => Icon::Database,
            K::LocalMirror { .. } => Icon::FolderSync,
        }
    }

    /// The status icon, chosen so the five states stay distinct in greyscale.
    pub fn for_status(status: superbackup_core::state::RunStatus) -> Icon {
        use superbackup_core::state::RunStatus as R;
        match status {
            R::Succeeded => Icon::CheckCircle,
            R::SucceededWithWarnings => Icon::AlertTriangle,
            R::Failed => Icon::XOctagon,
            R::Running | R::Preparing | R::Finalising => Icon::RefreshCw,
            R::Queued => Icon::Clock4,
            R::Cancelled | R::Skipped => Icon::MinusCircle,
        }
    }

    pub fn for_health(health: superbackup_core::state::Health) -> Icon {
        use superbackup_core::state::Health as H;
        match health {
            H::Idle => Icon::CheckCircle,
            H::Running => Icon::RefreshCw,
            H::Attention => Icon::AlertTriangle,
            H::Paused => Icon::Pause,
            H::Failed => Icon::XOctagon,
        }
    }

    pub fn for_severity(severity: superbackup_core::state::Severity) -> Icon {
        use superbackup_core::state::Severity as S;
        match severity {
            S::Debug => Icon::CircleDashed,
            S::Info => Icon::Circle,
            S::Warning => Icon::AlertTriangle,
            S::Error => Icon::XOctagon,
        }
    }

    /// Draw into `rect`, tinted `color`. `rect` is expected to be square; the
    /// shape is centred and scaled from the 24-unit design grid.
    pub fn paint(self, painter: &Painter, rect: Rect, color: Color32) {
        self.paint_rotated(painter, rect, color, 0.0);
    }

    /// The same, rotated by `turns` (0..1) about the centre. Used only by the
    /// running mark, which turns at 0.75 revolutions per second.
    ///
    /// An icon that is not turned is fitted to the pixel grid ([`hint`]); one
    /// that is turned is not, because nothing about it is axis-aligned any
    /// more and the fitting would change from frame to frame.
    pub fn paint_rotated(self, painter: &Painter, rect: Rect, color: Color32, turns: f32) {
        let size = rect.width().min(rect.height());
        if size <= 0.0 || color == Color32::TRANSPARENT {
            return;
        }
        let pixels_per_point = painter.pixels_per_point();
        let width = stroke_width(size, pixels_per_point);

        let glyph = self.glyph();
        let placement = if turns == 0.0 {
            Placement::fitted(&glyph.stems, rect.center(), size, width, pixels_per_point)
        } else {
            Placement::turned(rect.center(), size, turns)
        };
        let ink = Ink {
            stroke: Stroke::new(width, color),
            // A disc drawn over the end of a line is invisible when both are
            // opaque and a darker blot when they are not, so a translucent
            // icon keeps the plain ends `epaint` gives it.
            round: width * pixels_per_point >= ROUND_FROM
                && color.is_opaque()
                && painter.opacity() >= 1.0,
            solid: self.solid(),
            fill_below: (width + 1.0 / pixels_per_point) / placement.points_per_unit(),
            pixel: 1.0 / pixels_per_point,
        };

        let mut shapes = Vec::new();
        for run in &glyph.runs {
            run.paint(&placement, &ink, &mut shapes);
        }
        painter.extend(shapes);
    }

    /// Whether the outline is filled in rather than stroked.
    ///
    /// Lucide is an outline set, and these three are the exception this
    /// interface makes: run, stop and pause are transport controls, and the
    /// design system asks for a filled square for stop (section 5.4) so that
    /// it cannot be read as an unticked checkbox. The geometry is still
    /// Lucide's; only the inside is inked.
    fn solid(self) -> bool {
        matches!(self, Icon::Play | Icon::Square | Icon::Pause)
    }

    /// The icon's strokes on the 24-unit grid, parsed afresh from the
    /// vendored file. Painting uses a cached copy; this is for tests, which
    /// want the error.
    pub fn outline(self) -> Result<Vec<svg::Subpath>, svg::ParseError> {
        svg::parse(self.source())
    }

    /// The parsed icon, parsed once.
    ///
    /// A file that fails to parse cannot reach a release: every one is parsed
    /// by `every_icon_parses_and_stays_on_the_grid`. If it somehow does, the
    /// icon is drawn as a box with a stroke through it and the failure is
    /// logged, which is the opposite of what a blank space would do - an
    /// empty rectangle in a toolbar is not something anyone reports.
    fn glyph(self) -> &'static Glyph {
        static CACHE: [OnceLock<Glyph>; Icon::ALL.len()] =
            [const { OnceLock::new() }; Icon::ALL.len()];
        CACHE[self as usize].get_or_init(|| match self.outline() {
            Ok(mut subpaths) => {
                if self.solid() {
                    let centre = Pos2::new(svg::GRID / 2.0, svg::GRID / 2.0);
                    for point in subpaths.iter_mut().flat_map(|subpath| &mut subpath.points) {
                        *point = centre + (*point - centre) * SOLID_SCALE;
                    }
                }
                Glyph::new(subpaths)
            }
            Err(error) => {
                tracing::error!(icon = self.lucide_name(), %error, "a vendored icon did not parse");
                Glyph::missing()
            }
        })
    }
}

/// The stroke width, in points, for an icon `size` points across.
///
/// 1.5 units of the grid, with two adjustments, both for the sake of small
/// icons on ordinary displays.
///
/// It is never thinner than a point, nor than a physical pixel: below that
/// `epaint` keeps the line a pixel wide and fades it instead, and a 14-point
/// icon turns grey.
///
/// And a width within a quarter of a pixel of a whole number of pixels is
/// made that whole number. A 20-point icon at 1x asks for 1.25 pixels: the
/// quarter cannot be drawn as anything but a 25% grey line alongside the real
/// one, which adds no weight and takes the edge off every stroke in the icon.
/// A width of a pixel and a half is left alone - that is a real difference in
/// weight, and the fitting gives it one sharp edge.
fn stroke_width(size: f32, pixels_per_point: f32) -> f32 {
    let width = (STROKE * size / svg::GRID).max(1.0).max(1.0 / pixels_per_point);
    let pixels = width * pixels_per_point;
    let whole = pixels.round();
    if (pixels - whole).abs() <= 0.25 + 1e-4 {
        whole / pixels_per_point
    } else {
        width
    }
}

/// One icon, ready to be drawn at any size.
struct Glyph {
    runs: Vec<Run>,
    stems: hint::Stems,
}

impl Glyph {
    fn new(subpaths: Vec<svg::Subpath>) -> Glyph {
        let stems = hint::Stems::of(&subpaths);
        Glyph { runs: subpaths.into_iter().map(Run::new).collect(), stems }
    }

    /// What is drawn in place of an icon that could not be read.
    fn missing() -> Glyph {
        let box_ = [(5.0, 5.0), (19.0, 5.0), (19.0, 19.0), (5.0, 19.0)];
        let stroke = [(5.0, 19.0), (19.0, 5.0)];
        let points = |xy: &[(f32, f32)]| xy.iter().map(|(x, y)| Pos2::new(*x, *y)).collect();
        Glyph::new(vec![
            svg::Subpath { points: points(&box_), closed: true, filled: false },
            svg::Subpath { points: points(&stroke), closed: false, filled: false },
        ])
    }
}

/// One subpath, with what the painter needs to know about its shape worked
/// out in advance.
struct Run {
    /// On the 24-unit grid. One point is a dot.
    points: Vec<Pos2>,
    closed: bool,
    /// The file asks for this outline to be filled.
    filled: bool,
    /// Convex, which is the only kind of outline `epaint` can fill.
    convex: bool,
    /// Indices of the vertices where the path turns a corner, as opposed to
    /// following a flattened curve. Ascending.
    corners: Vec<usize>,
    /// For a closed outline, its sharpest corner if that is sharper than a
    /// right angle.
    acute: Option<usize>,
    /// The shorter side of the bounding box, in grid units.
    span: f32,
}

impl Run {
    fn new(subpath: svg::Subpath) -> Run {
        let svg::Subpath { points, closed, filled } = subpath;
        let n = points.len();
        let turn_at = |i: usize| {
            let before = points[i] - points[(i + n - 1) % n];
            let after = points[(i + 1) % n] - points[i];
            hint::turn(before, after)
        };
        // The two ends of an open path are not corners; every vertex of a
        // closed one might be.
        let candidates = if closed { 0..n } else { 1..n.saturating_sub(1) };
        let corners: Vec<usize> = candidates.filter(|i| turn_at(*i) > hint::SMOOTH_TURN).collect();
        let acute = corners
            .iter()
            .map(|i| (*i, turn_at(*i)))
            .filter(|(_, turn)| closed && *turn > std::f32::consts::FRAC_PI_2 + 0.05)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);

        let mut winding = 0.0_f32;
        let convex = closed
            && n >= 3
            && (0..n).all(|i| {
                let a = points[(i + 1) % n] - points[i];
                let b = points[(i + 2) % n] - points[(i + 1) % n];
                let cross = a.x * b.y - a.y * b.x;
                if cross.abs() < 1e-6 {
                    return true;
                }
                if winding == 0.0 {
                    winding = cross.signum();
                }
                cross.signum() == winding
            });

        let bounds = Rect::from_points(&points);
        let span = bounds.width().min(bounds.height());
        Run { points, closed, filled, convex, corners, acute, span }
    }

    /// Stroke this run into `out`.
    ///
    /// # Round caps and joins
    ///
    /// Lucide is drawn with round caps and round joins, and `epaint` has
    /// neither: it mitres the corners of a polyline and ends it square. At
    /// the sizes this interface mostly uses that is not a difference anyone
    /// can see. The stroke is a pixel or so wide, the square end's
    /// anti-aliasing already extends it by the half pixel a round cap would
    /// have, and a mitred right angle overshoots a round one by a fifth of a
    /// pixel. So below [`ROUND_FROM`] the polyline is handed over whole and
    /// comes back as one mesh, which is as sharp as it can be.
    ///
    /// From two pixels up it does show - a tick ends in two flat stumps - so
    /// the path is cut at its corners, each piece is stroked on its own, and
    /// a disc the width of the stroke is laid over every cut and every end.
    /// That is exactly a round join and a round cap, at the cost of a few
    /// overlapping shapes; which is why it is not done for thin strokes,
    /// where three anti-aliased edges stacked on one pixel would fill the
    /// inside of every corner in.
    fn paint(&self, placement: &Placement, ink: &Ink, out: &mut Vec<Shape>) {
        let color = ink.stroke.color;
        if let [dot] = self.points.as_slice() {
            let centre = placement.map(*dot);
            out.push(if ink.round || !placement.upright() {
                ink.disc(centre)
            } else {
                // A disc one pixel across never fills the pixel it sits on,
                // and comes out visibly fainter than the line beside it: the
                // bullets of a list were three grey specks. Below the size
                // where round can be told from square, the dot is drawn as
                // what the file says it is - a stroke with next to no length
                // - whose anti-aliased ends make a square the width of the
                // stroke. The fitting has already put it on the grid, so at
                // one pixel wide it is exactly one lit pixel.
                //
                // Not a rectangle shape: `epaint` turns a rectangle this
                // small into a line segment and then rounds that segment to
                // the pixel grid, where one a pixel long vanishes.
                let half = ((ink.stroke.width - ink.pixel) / 2.0).max(ink.pixel / 40.0);
                let reach = Vec2::new(half, 0.0);
                Shape::line(vec![centre - reach, centre + reach], ink.stroke)
            });
            return;
        }
        let points: Vec<Pos2> = self.points.iter().map(|p| placement.map(*p)).collect();
        let n = points.len();

        // Filled because the file says so, because the icon is one of the
        // solid three, or because the outline is so small that the stroke
        // meets itself in the middle: the three dots of an ellipsis are
        // circles of radius one, and stroking a circle narrower than the
        // stroke turns its inside edge into a knot.
        if self.closed && self.convex && (self.filled || ink.solid || self.span < ink.fill_below) {
            out.push(Shape::convex_polygon(points, color, ink.stroke));
            return;
        }

        if !ink.round {
            match (self.closed, self.acute) {
                (false, _) => out.push(Shape::line(points, ink.stroke)),
                (true, None) => out.push(Shape::closed_line(points, ink.stroke)),
                (true, Some(start)) => {
                    // `epaint` mitres every corner of a closed path however
                    // sharp, and a mitre on an acute corner is a spike. It
                    // bevels the sharp corners of an open one. So the outline
                    // is opened at its sharpest corner and drawn round to
                    // meet itself.
                    let mut ring = Vec::with_capacity(n + 1);
                    ring.extend_from_slice(&points[start..]);
                    ring.extend_from_slice(&points[..=start]);
                    out.push(Shape::line(ring, ink.stroke));
                }
            }
            return;
        }

        let disc = |at: Pos2| ink.disc(at);
        let (first, steps) = match (self.closed, self.corners.first()) {
            (false, _) => (0, n - 1),
            (true, Some(corner)) => (*corner, n),
            (true, None) => {
                // A closed curve with no corner has nowhere to be cut and
                // nothing to round.
                out.push(Shape::closed_line(points, ink.stroke));
                return;
            }
        };
        let mut piece = vec![points[first]];
        out.push(disc(points[first]));
        for step in 1..=steps {
            let index = (first + step) % n;
            piece.push(points[index]);
            let last = step == steps;
            if last || self.corners.binary_search(&index).is_ok() {
                out.push(Shape::line(
                    std::mem::replace(&mut piece, vec![points[index]]),
                    ink.stroke,
                ));
                // A closed path ends where it began, on a disc already drawn.
                if !(last && self.closed) {
                    out.push(disc(points[index]));
                }
            }
        }
    }
}

/// Everything about one paint call that is not geometry.
struct Ink {
    stroke: Stroke,
    /// Round the ends and the corners with discs.
    round: bool,
    /// Fill every closed outline.
    solid: bool,
    /// A closed outline narrower than this, in grid units, has no hole worth
    /// drawing: the stroke is as wide as the shape.
    fill_below: f32,
    /// The size of a physical pixel, in points.
    pixel: f32,
}

impl Ink {
    /// A disc the width of the stroke: a round cap, a round join, or a dot.
    ///
    /// Drawn as a polygon, not with `Shape::circle_filled`. `epaint` draws
    /// small filled circles from a pre-rasterised texture, whose soft edge is
    /// blended differently from the vertex-coloured edge of a line by any
    /// renderer that is not careful about it - and `render.rs`, which makes
    /// the screenshots this interface is reviewed from, is one: every cap
    /// showed as a faint ring on the end of its line. A polygon is
    /// anti-aliased the same way the line under it is, everywhere.
    fn disc(&self, centre: Pos2) -> Shape {
        let radius = self.stroke.width / 2.0;
        // Enough sides that the flats are under a tenth of a pixel deep.
        let pixels = (radius / self.pixel).max(0.5);
        let sides = (std::f32::consts::PI / (1.0 - 0.1 / pixels).acos()).ceil().clamp(8.0, 32.0);
        let points = (0..sides as usize)
            .map(|i| {
                let (sin, cos) = (i as f32 / sides * std::f32::consts::TAU).sin_cos();
                centre + Vec2::new(cos, sin) * radius
            })
            .collect();
        Shape::convex_polygon(points, self.stroke.color, Stroke::NONE)
    }
}

/// Where the 24-unit grid goes on the screen.
enum Placement {
    /// Upright, and fitted to the pixel grid one axis at a time.
    Fitted { x: hint::Warp, y: hint::Warp, pixels_per_point: f32, scale: f32 },
    /// Turned about the centre, and otherwise left alone. `scale` is points
    /// to the grid unit in both.
    Turned { centre: Pos2, scale: f32, sin: f32, cos: f32 },
}

impl Placement {
    fn fitted(
        stems: &hint::Stems,
        centre: Pos2,
        size: f32,
        width: f32,
        pixels_per_point: f32,
    ) -> Placement {
        // The box the icon is drawn in is moved to whole pixels and made a
        // whole number of them across, by at most half a pixel each. Without
        // the first, the same icon is sharp in one row of a table and soft in
        // the next; without the second, its left and right halves cannot both
        // be on the grid.
        let pixels = (size * pixels_per_point).round().max(1.0);
        let origin = (centre.to_vec2() * pixels_per_point - Vec2::splat(pixels / 2.0)).round();
        let middle = origin + Vec2::splat(pixels / 2.0);
        let scale = pixels / svg::GRID;
        let stroke = width * pixels_per_point;
        Placement::Fitted {
            x: hint::Warp::new(&stems.x, middle.x, scale, stroke),
            y: hint::Warp::new(&stems.y, middle.y, scale, stroke),
            pixels_per_point,
            scale: scale / pixels_per_point,
        }
    }

    fn turned(centre: Pos2, size: f32, turns: f32) -> Placement {
        let (sin, cos) = (turns * std::f32::consts::TAU).sin_cos();
        Placement::Turned { centre, scale: size / svg::GRID, sin, cos }
    }

    /// A point on the grid, in screen points.
    fn map(&self, point: Pos2) -> Pos2 {
        match self {
            Placement::Fitted { x, y, pixels_per_point, .. } => {
                Pos2::new(x.apply(point.x), y.apply(point.y)) / *pixels_per_point
            }
            Placement::Turned { centre, scale, sin, cos } => {
                let d = (point - Pos2::new(svg::GRID / 2.0, svg::GRID / 2.0)) * *scale;
                *centre + Vec2::new(d.x * cos - d.y * sin, d.x * sin + d.y * cos)
            }
        }
    }

    fn upright(&self) -> bool {
        matches!(self, Placement::Fitted { .. })
    }

    fn points_per_unit(&self) -> f32 {
        match self {
            Placement::Fitted { scale, .. } | Placement::Turned { scale, .. } => *scale,
        }
    }
}

/// The health mark — the tray icon, drawn live at any size
/// (`DESIGN_SYSTEM.md` §7). Shape carries the state in all five cases so the
/// mark survives greyscale and the macOS template treatment.
///
/// `spin` is the running animation phase in turns.
pub fn health_mark(
    painter: &Painter,
    rect: Rect,
    health: superbackup_core::state::Health,
    ink: Color32,
    pip: Option<(Color32, Color32)>,
    spin: f32,
) {
    use superbackup_core::state::Health as H;

    let size = rect.width().min(rect.height());
    let c = rect.center();

    // The same five badge silhouettes the tray draws.
    //
    // This used to be the retired ring-and-pip, so the window showed one mark
    // and the notification area a different one — for the same five states.
    // Shape carries the state here too: a filled disc, an open ring, a
    // triangle, two bars, a cross. None is distinguished by colour alone.
    let badge = pip.map(|(fill, _)| fill).unwrap_or(ink);
    let br = size * 0.36;
    let stroke_w = (br * 0.42).max(1.5);

    match health {
        H::Idle => {
            painter.circle_filled(c, br, badge);
        }
        H::Running => {
            // The only badge with a hole, and the only one that moves.
            let gap = 70.0_f32;
            let from = spin;
            let sweep = 360.0 - gap;
            let steps = 40;
            let rr = br - stroke_w / 2.0;
            let pts: Vec<Pos2> = (0..=steps)
                .map(|i| {
                    let a = (from + sweep * i as f32 / steps as f32).to_radians();
                    c + Vec2::new(rr * a.cos(), rr * a.sin())
                })
                .collect();
            painter.add(Shape::line(pts, Stroke::new(stroke_w, badge)));
        }
        H::Attention => {
            // The only badge with a flat base and a point.
            let t = [
                c + Vec2::new(0.0, -br),
                c + Vec2::new(br * 0.92, br * 0.72),
                c + Vec2::new(-br * 0.92, br * 0.72),
            ];
            painter.add(Shape::convex_polygon(t.to_vec(), badge, Stroke::NONE));
        }
        H::Paused => {
            // The only badge that is not a single shape.
            let w = br * 0.34;
            let h = br * 1.3;
            for dx in [-br * 0.42, br * 0.42] {
                painter.rect_filled(
                    Rect::from_center_size(c + Vec2::new(dx, 0.0), Vec2::new(w, h)),
                    w * 0.5,
                    badge,
                );
            }
        }
        H::Failed => {
            // The only badge with diagonals. A diagonal spreads across two
            // pixel columns, so it carries a slightly heavier stroke to weigh
            // the same as the others.
            let d = br * 0.62;
            let w = Stroke::new(stroke_w * 1.2, badge);
            painter.line_segment([c + Vec2::new(-d, -d), c + Vec2::new(d, d)], w);
            painter.line_segment([c + Vec2::new(d, -d), c + Vec2::new(-d, d)], w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::PathBuf;
    use superbackup_core::model::DestinationKind;
    use superbackup_core::state::RunStatus;

    #[test]
    fn destination_kinds_map_to_the_documented_icons() {
        assert_eq!(
            Icon::for_destination_kind(&DestinationKind::LocalRepository {
                path: PathBuf::from("/tmp")
            }),
            Icon::HardDrive
        );
        assert_eq!(
            Icon::for_destination_kind(&DestinationKind::LocalMirror {
                path: PathBuf::from("/tmp")
            }),
            Icon::FolderSync
        );
    }

    #[test]
    fn success_and_failure_have_different_silhouettes() {
        // The whole point of the octagon: greyscale still distinguishes them.
        assert_ne!(Icon::for_status(RunStatus::Succeeded), Icon::for_status(RunStatus::Failed));
        assert_eq!(Icon::for_status(RunStatus::Failed), Icon::XOctagon);
        assert_eq!(Icon::for_status(RunStatus::SucceededWithWarnings), Icon::AlertTriangle);
    }

    #[test]
    fn every_active_status_uses_the_same_running_mark() {
        for s in [RunStatus::Running, RunStatus::Preparing, RunStatus::Finalising] {
            assert_eq!(Icon::for_status(s), Icon::RefreshCw);
        }
    }

    fn outline(icon: Icon) -> Vec<svg::Subpath> {
        icon.outline().unwrap_or_else(|e| panic!("{}.svg: {e}", icon.lucide_name()))
    }

    fn bounds(subpaths: &[svg::Subpath]) -> Rect {
        let points: Vec<Pos2> = subpaths.iter().flat_map(|s| s.points.iter().copied()).collect();
        Rect::from_points(&points)
    }

    fn near(rect: Rect, left: f32, top: f32, right: f32, bottom: f32) -> bool {
        let close = |a: f32, b: f32| (a - b).abs() < 0.03;
        close(rect.left(), left)
            && close(rect.top(), top)
            && close(rect.right(), right)
            && close(rect.bottom(), bottom)
    }

    /// The test that stands between a vendored file and a blank space in a
    /// toolbar. At runtime a file that does not parse is drawn as a
    /// placeholder and logged; here it is a failure, with the file's name and
    /// the thing in it that was not understood.
    ///
    /// The bounds are the second half of it. Lucide keeps the centre of every
    /// stroke at least one unit inside its 24-unit square, so a point outside
    /// 1..23 is not a tight fit: it is a number read wrongly - a relative
    /// coordinate taken as absolute, two numbers run together, an arc swept
    /// the wrong way round its chord.
    #[test]
    fn every_icon_parses_and_stays_on_the_grid() {
        for icon in Icon::ALL {
            let subpaths = outline(*icon);
            assert!(!subpaths.is_empty(), "{} draws nothing", icon.lucide_name());
            for subpath in &subpaths {
                assert!(!subpath.points.is_empty(), "{} has an empty run", icon.lucide_name());
                for point in &subpath.points {
                    assert!(
                        (1.0 - 1e-3..=23.0 + 1e-3).contains(&point.x)
                            && (1.0 - 1e-3..=23.0 + 1e-3).contains(&point.y),
                        "{} has a point at ({}, {})",
                        icon.lucide_name(),
                        point.x,
                        point.y
                    );
                }
            }
            // And it is the parsed icon that gets painted, not the stand-in.
            assert_eq!(icon.glyph().runs.len(), subpaths.len(), "{}", icon.lucide_name());
        }
    }

    /// The table and the directory are the same list. A file nobody draws is
    /// fifty kilobytes of licence obligation for nothing, and it is how a
    /// vendored set quietly turns into a copy of upstream.
    #[test]
    fn the_table_and_the_directory_agree() {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons/lucide");
        let on_disk: BTreeSet<String> = std::fs::read_dir(&directory)
            .unwrap_or_else(|e| panic!("{}: {e}", directory.display()))
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().is_some_and(|extension| extension == "svg"))
            .filter_map(|path| path.file_stem().map(|stem| stem.to_string_lossy().into_owned()))
            .collect();
        let declared: BTreeSet<String> =
            Icon::ALL.iter().map(|icon| icon.lucide_name().to_string()).collect();
        assert_eq!(declared, on_disk);

        // One variant per file, and `ALL` in the order `glyph` indexes by.
        assert_eq!(declared.len(), Icon::ALL.len(), "two variants draw the same file");
        for (index, icon) in Icon::ALL.iter().enumerate() {
            assert_eq!(*icon as usize, index);
        }
        assert!(
            directory.join("LICENSE").is_file(),
            "the icons are vendored without their licence"
        );
    }

    /// `ChevronsUpDown` -> `chevrons-up-down`, `Clock4` -> `clock-4`.
    fn kebab(variant: &str) -> String {
        let mut out = String::new();
        let mut previous_digit = false;
        for c in variant.chars() {
            let digit = c.is_ascii_digit();
            if !out.is_empty() && (c.is_ascii_uppercase() || (digit && !previous_digit)) {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
            previous_digit = digit;
        }
        out
    }

    /// A variant's name is its glyph's name, so the Lucide documentation is
    /// the documentation for this enum. The exceptions are the icons Lucide
    /// has renamed since the variant was written, and they are listed here in
    /// full so that the list in `assets/icons/lucide/README.md` has something
    /// to be checked against - and so that a new variant cannot be pointed at
    /// an unrelated file by a slip of the hand.
    #[test]
    fn a_variant_is_named_for_its_glyph_unless_lucide_renamed_it() {
        let renamed = [
            (Icon::History, "rotate-ccw-clock"),
            (Icon::FilterX, "funnel-x"),
            (Icon::Trash, "trash"),
            (Icon::CheckCircle, "circle-check"),
            (Icon::AlertTriangle, "triangle-exclamation-point"),
            (Icon::XOctagon, "octagon-x"),
            (Icon::MinusCircle, "circle-minus"),
            (Icon::MoreHorizontal, "ellipsis"),
            (Icon::MoreVertical, "ellipsis-vertical"),
        ];
        for icon in Icon::ALL {
            let expected = match renamed.iter().find(|(variant, _)| variant == icon) {
                Some((_, file)) => (*file).to_string(),
                None => kebab(&format!("{icon:?}")),
            };
            assert_eq!(icon.lucide_name(), expected, "{icon:?}");
        }

        // The aliases are the other half of the same table: Lucide's current
        // name reaches the old variant, and its previous name the new one.
        for (alias, name) in [
            (Icon::RotateCcwClock, "rotate-ccw-clock"),
            (Icon::FunnelX, "funnel-x"),
            (Icon::CircleCheck, "circle-check"),
            (Icon::TriangleExclamationPoint, "triangle-exclamation-point"),
            (Icon::TriangleAlert, "triangle-exclamation-point"),
            (Icon::OctagonX, "octagon-x"),
            (Icon::CircleMinus, "circle-minus"),
            (Icon::Ellipsis, "ellipsis"),
            (Icon::EllipsisVertical, "ellipsis-vertical"),
            (Icon::ShieldAlert, "shield-exclamation-point"),
            (Icon::Fingerprint, "fingerprint-pattern"),
            (Icon::CircleAlert, "circle-exclamation-point"),
            (Icon::CircleHelp, "circle-question-mark"),
            (Icon::Unlink, "link-broken"),
        ] {
            assert_eq!(alias.lucide_name(), name);
        }
    }

    /// Path data from the vendored files, chosen because each is wrong in a
    /// visible way if one rule of the grammar is misread, and checked by
    /// where the ink ends up rather than by whether the parser returned.
    #[test]
    fn real_path_data_draws_where_it_should() {
        // `check.svg`, `M20 6 9 17l-5-5`: a pair after a moveto is a lineto,
        // and a relative command has two numbers with no space between them.
        let check = outline(Icon::Check);
        let points: Vec<(f32, f32)> = check[0].points.iter().map(|p| (p.x, p.y)).collect();
        assert_eq!(points, [(20.0, 6.0), (9.0, 17.0), (4.0, 12.0)]);

        // `moon.svg`, `a9 9 0 1 1-9.473-9.472`: both flags set and a negative
        // coordinate straight after them. With the large-arc flag misread
        // this is a sliver in the top right corner; read correctly the
        // crescent's back reaches the left and bottom of a radius-9 circle.
        let moon = bounds(&outline(Icon::Moon));
        assert!(near(moon, 3.0, 3.0, 21.0, 21.0), "the moon covers {moon:?}");

        // `database.svg`, `M3 5v14a9 3 0 0 0 18 0V5`: an elliptical arc with
        // unequal radii, swept anticlockwise, which from left to right means
        // through the bottom. Swept the other way the cylinder has a second
        // lid where its base should be, and stops at 19.
        let database = outline(Icon::Database);
        assert!(
            near(bounds(&database[1..2]), 3.0, 5.0, 21.0, 22.0),
            "{:?}",
            bounds(&database[1..2])
        );
        // The lid is an `<ellipse>`: closed, and three units either side of 5.
        assert!(database[0].closed);
        assert!(near(bounds(&database[0..1]), 3.0, 2.0, 21.0, 8.0));

        // `refresh-cw.svg`, `M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8`:
        // a second arc with no command letter of its own and different
        // radii, then an absolute lineto. Ends where the file says.
        let refresh = outline(Icon::RefreshCw);
        assert_eq!(refresh[0].points.last().map(|p| (p.x, p.y)), Some((21.0, 8.0)));
        assert!(near(bounds(&refresh[0..1]), 3.0, 3.0, 21.0, 12.0), "{:?}", bounds(&refresh[0..1]));

        // `eye.svg`: four arcs in one command, the small ones with radii
        // that only just reach. The lids meet at 5 and 19.
        let eye = outline(Icon::Eye);
        assert!(near(bounds(&eye[0..1]), 2.0, 5.0, 22.0, 19.0), "{:?}", bounds(&eye[0..1]));

        // `package.svg` has the set's one `<polyline>`, `timer.svg` a plain
        // `<line>`, `list.svg` three dots.
        let package = outline(Icon::Package);
        let fold: Vec<(f32, f32)> = package[2].points.iter().map(|p| (p.x, p.y)).collect();
        assert_eq!(fold, [(3.29, 7.0), (12.0, 12.0), (20.71, 7.0)]);
        assert!(!package[2].closed);
        let timer = outline(Icon::Timer);
        assert!(near(bounds(&timer[0..1]), 10.0, 2.0, 14.0, 2.0));
        let dots = outline(Icon::List).iter().filter(|subpath| subpath.is_dot()).count();
        assert_eq!(dots, 3);
    }

    /// A circle is the plainest test that arcs go round the right way: every
    /// point ten units from the centre, and all four sides reached.
    #[test]
    fn the_circle_is_round() {
        let circle = outline(Icon::Circle);
        assert_eq!(circle.len(), 1);
        assert!(circle[0].closed);
        assert_eq!(bounds(&circle), Rect::from_min_max(Pos2::new(2.0, 2.0), Pos2::new(22.0, 22.0)));
        for point in &circle[0].points {
            let radius = (*point - Pos2::new(12.0, 12.0)).length();
            assert!((radius - 10.0).abs() < 1e-4, "a point {radius} from the centre");
        }

        // `circle-dashed.svg` is the same circle as eight separate arcs, each
        // short and each given by its end points: all on the circle, none
        // closed, none taking the long way round.
        let dashed = outline(Icon::CircleDashed);
        assert_eq!(dashed.len(), 8);
        for dash in &dashed {
            assert!(!dash.closed);
            let length: f32 = dash.points.windows(2).map(|pair| (pair[1] - pair[0]).length()).sum();
            assert!((3.0..4.5).contains(&length), "a dash {length} units long");
            for point in &dash.points {
                let radius = (*point - Pos2::new(12.0, 12.0)).length();
                assert!((radius - 10.0).abs() < 0.01, "a point {radius} from the centre");
            }
        }
    }

    /// `epaint` fills a path as a fan of triangles from its first point,
    /// which is correct for a convex outline and draws ink outside a concave
    /// one. Everything this module fills - the pips Lucide marks with
    /// `fill`, and the three solid transport icons - has to be convex, or it
    /// is quietly stroked instead; this is where that is noticed.
    #[test]
    fn everything_that_is_filled_is_convex() {
        for icon in Icon::ALL {
            for run in &icon.glyph().runs {
                if run.filled || (icon.solid() && run.closed) {
                    assert!(run.convex, "{} fills a concave outline", icon.lucide_name());
                }
            }
        }
        // And the solid icons are outlines, with nothing left open to stroke.
        for icon in [Icon::Play, Icon::Square, Icon::Pause] {
            assert!(icon.glyph().runs.iter().all(|run| run.closed), "{icon:?}");
        }
    }

    /// Fitting moves strokes onto pixels; it must not move them out of the
    /// rectangle the caller laid out. At every size and scale factor the
    /// interface is likely to meet, every icon's centre line stays inside its
    /// box, give or take the half pixel the box itself is moved by.
    #[test]
    fn a_fitted_icon_stays_inside_its_rectangle() {
        for icon in Icon::ALL {
            let glyph = icon.glyph();
            for size in [14.0_f32, 16.0, 20.0, 24.0, 32.0, 48.0] {
                for pixels_per_point in [1.0_f32, 1.25, 1.5, 1.75, 2.0, 3.0] {
                    // Not on a whole pixel, as a centred widget rarely is.
                    let rect = Rect::from_min_size(Pos2::new(100.3, 40.7), Vec2::splat(size));
                    let width = stroke_width(size, pixels_per_point);
                    let placement = Placement::fitted(
                        &glyph.stems,
                        rect.center(),
                        size,
                        width,
                        pixels_per_point,
                    );
                    let allowed = rect.expand(0.75 / pixels_per_point);
                    for run in &glyph.runs {
                        for point in &run.points {
                            let at = placement.map(*point);
                            assert!(
                                allowed.contains(at),
                                "{} at {size}pt, {pixels_per_point}x: {point:?} went to {at:?}",
                                icon.lucide_name()
                            );
                        }
                    }
                }
            }
        }
    }

    /// The stand-in for an unreadable file is something, not nothing.
    #[test]
    fn the_placeholder_is_visible() {
        let missing = Glyph::missing();
        assert_eq!(missing.runs.len(), 2);
        assert!(missing.runs.iter().all(|run| run.points.len() >= 2));
    }
}
